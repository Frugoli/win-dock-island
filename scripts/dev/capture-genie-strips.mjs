// Captures 8-frame filmstrips for top-island and side-panel (bottom-right & middle-right)
// open and close genie animations into scripts/dev/out/genie/.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PAGE_URL, sleep } from './cdp.mjs';
import { decodePng, encodePng } from './png.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.join(__dirname, 'out', 'genie');
const CDP_PORT = 9337;
const CHROME_BIN =
  process.env.CHROME_BIN ||
  path.join(
    process.env.HOME || '',
    '.cache/ms-playwright/chromium_headless_shell-1259/chrome-headless-shell-linux64/chrome-headless-shell'
  );

async function openTab(port) {
  const res = await fetch(`http://127.0.0.1:${port}/json/new?about:blank`, { method: 'PUT' });
  const target = await res.json();
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener('open', r, { once: true }));
  let id = 0;
  const pending = new Map();
  ws.addEventListener('message', (ev) => {
    const msg = JSON.parse(ev.data);
    if (msg.id && pending.has(msg.id)) {
      pending.get(msg.id)(msg);
      pending.delete(msg.id);
    }
  });
  const send = (method, params = {}) =>
    new Promise((resolve) => {
      const mid = ++id;
      pending.set(mid, resolve);
      ws.send(JSON.stringify({ id: mid, method, params }));
    });
  const evaluate = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails));
    return r.result?.result?.value;
  };
  return { send, evaluate, close: () => ws.close() };
}

async function waitForCdp(port, timeoutMs = 8000) {
  const t0 = Date.now();
  while (Date.now() - t0 < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (res.ok) return;
    } catch {
      // retry
    }
    await sleep(100);
  }
  throw new Error(`CDP port ${port} did not become ready`);
}

function stitchHorizontal(images, gap = 8) {
  const frameW = images[0].width;
  const frameH = images[0].height;
  const totalW = images.length * frameW + (images.length - 1) * gap;
  const rgba = new Uint8Array(totalW * frameH * 4);
  // Subtle dark slate backdrop so transparent shadows read cleanly
  for (let i = 0; i < rgba.length; i += 4) {
    rgba[i] = 16;
    rgba[i + 1] = 22;
    rgba[i + 2] = 36;
    rgba[i + 3] = 255;
  }
  for (let idx = 0; idx < images.length; idx++) {
    const img = images[idx];
    const xOff = idx * (frameW + gap);
    for (let y = 0; y < frameH; y++) {
      for (let x = 0; x < frameW; x++) {
        const s = (y * frameW + x) * 4;
        const d = (y * totalW + xOff + x) * 4;
        const a = img.rgba[s + 3] / 255;
        rgba[d] = Math.round(img.rgba[s] * a + rgba[d] * (1 - a));
        rgba[d + 1] = Math.round(img.rgba[s + 1] * a + rgba[d + 1] * (1 - a));
        rgba[d + 2] = Math.round(img.rgba[s + 2] * a + rgba[d + 2] * (1 - a));
        rgba[d + 3] = 255;
      }
    }
  }
  return encodePng(totalW, frameH, rgba);
}

async function captureSequence(port, name, settings, viewport, qValues) {
  const tab = await openTab(port);
  try {
    await tab.send('Emulation.setDeviceMetricsOverride', { ...viewport, deviceScaleFactor: 1, mobile: false });
    await tab.send('Page.enable');
    await tab.send('Page.navigate', { url: PAGE_URL });
    await sleep(300);
    await tab.evaluate(`localStorage.setItem('win-dynamic-island:settings', ${JSON.stringify(JSON.stringify(settings))}); true`);
    await tab.send('Page.navigate', { url: PAGE_URL });
    await sleep(1400);

    const ready = await tab.evaluate(`new Promise((res) => {
      const t0 = performance.now();
      const poll = () => {
        if (window.__genieDebug?.hasSnapshot) return res(true);
        if (performance.now() - t0 > 4000) return res(false);
        setTimeout(poll, 50);
      };
      poll();
    })`);
    if (!ready) throw new Error(`Snapshot not ready for ${name}`);

    const decodedFrames = [];
    for (let i = 0; i < qValues.length; i++) {
      const q = qValues[i];
      await tab.evaluate(`window.__genieDebug.renderAtQ(${q}); true;`);
      await sleep(50);
      const shot = await tab.send('Page.captureScreenshot', { format: 'png' });
      const buf = Buffer.from(shot.result.data, 'base64');
      const file = path.join(OUT_DIR, `${name}-${String(i + 1).padStart(2, '0')}.png`);
      fs.writeFileSync(file, buf);
      decodedFrames.push(decodePng(buf));
    }
    await tab.evaluate('window.__genieDebug.endDebugRender(); true;');

    const stripBuf = stitchHorizontal(decodedFrames);
    const stripFile = path.join(OUT_DIR, `${name}-strip.png`);
    fs.writeFileSync(stripFile, stripBuf);
    console.log(`STRIP ${name}-strip.png (${Math.round(stripBuf.length / 1024)} KB, 8 frames)`);
  } finally {
    tab.close();
  }
}

fs.mkdirSync(OUT_DIR, { recursive: true });
const profileDir = fs.mkdtempSync('/tmp/genie-strips-chrome-');
const env = { ...process.env };
if (process.env.CHROME_LIBS) {
  env.LD_LIBRARY_PATH = env.LD_LIBRARY_PATH ? `${process.env.CHROME_LIBS}:${env.LD_LIBRARY_PATH}` : process.env.CHROME_LIBS;
}
const proc = spawn(
  CHROME_BIN,
  [
    '--headless',
    '--no-sandbox',
    '--disable-gpu',
    '--enable-unsafe-swiftshader',
    '--hide-scrollbars',
    `--remote-debugging-port=${CDP_PORT}`,
    `--user-data-dir=${profileDir}`,
    'about:blank',
  ],
  { env, stdio: ['ignore', 'ignore', 'ignore'] }
);

const OPEN_QS = [1.0, 0.88, 0.72, 0.56, 0.4, 0.24, 0.08, 0.0];
const CLOSE_QS = [0.0, 0.14, 0.28, 0.42, 0.56, 0.72, 0.86, 1.0];

try {
  await waitForCdp(CDP_PORT);
  await captureSequence(
    CDP_PORT,
    'top-open',
    { displayMode: 'top-island', expandOnHover: false, openAnimation: 'genie' },
    { width: 620, height: 540 },
    OPEN_QS
  );
  await captureSequence(
    CDP_PORT,
    'top-close',
    { displayMode: 'top-island', expandOnHover: false, openAnimation: 'genie' },
    { width: 620, height: 540 },
    CLOSE_QS
  );
  await captureSequence(
    CDP_PORT,
    'side-bottom-open',
    { displayMode: 'side-panel', sideAnchor: 'bottom-right', expandOnHover: false, openAnimation: 'genie' },
    { width: 440, height: 636 },
    OPEN_QS
  );
  await captureSequence(
    CDP_PORT,
    'side-bottom-close',
    { displayMode: 'side-panel', sideAnchor: 'bottom-right', expandOnHover: false, openAnimation: 'genie' },
    { width: 440, height: 636 },
    CLOSE_QS
  );
  await captureSequence(
    CDP_PORT,
    'side-middle-open',
    { displayMode: 'side-panel', sideAnchor: 'middle-right', expandOnHover: false, openAnimation: 'genie' },
    { width: 440, height: 636 },
    OPEN_QS
  );
  await captureSequence(
    CDP_PORT,
    'side-middle-close',
    { displayMode: 'side-panel', sideAnchor: 'middle-right', expandOnHover: false, openAnimation: 'genie' },
    { width: 440, height: 636 },
    CLOSE_QS
  );
} finally {
  try { proc.kill('SIGTERM'); } catch { /* ignore */ }
  await sleep(200);
  try { fs.rmSync(profileDir, { recursive: true, force: true }); } catch { /* ignore */ }
}
