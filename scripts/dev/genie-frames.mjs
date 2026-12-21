// Verifies all Section 6.4 Genie acceptance criteria in top-island and side-panel modes.
// Connects to serve-headless.sh PAGE_URL. If CDP_PORT lacks WebGL2 (due to --disable-gpu
// without --enable-unsafe-swiftshader), spawns a temporary chrome-headless-shell with
// --enable-unsafe-swiftshader on port 9336 without modifying serve-headless.sh.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { PAGE_URL, sleep } from './cdp.mjs';
import { decodePng, compareRegions } from './png.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const CDP_PORT = Number(process.env.CDP_PORT || 9333);
const FALLBACK_CDP_PORT = 9336;
const CHROME_BIN =
  process.env.CHROME_BIN ||
  path.join(
    process.env.HOME || '',
    '.cache/ms-playwright/chromium_headless_shell-1259/chrome-headless-shell-linux64/chrome-headless-shell'
  );

const results = [];
const check = (name, ok, detail = '') => {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  (${detail})` : ''}`);
};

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
  throw new Error(`CDP port ${port} did not become ready in ${timeoutMs}ms`);
}

async function probeWebGL2(port) {
  const tab = await openTab(port);
  try {
    await tab.send('Page.enable');
    await tab.send('Page.navigate', { url: 'about:blank' });
    return await tab.evaluate(`(() => {
      const c = document.createElement('canvas');
      const gl = c.getContext('webgl2', { failIfMajorPerformanceCaveat: true });
      return Boolean(gl);
    })()`);
  } finally {
    tab.close();
  }
}

async function ensureWebGL2Cdp() {
  const hasGl = await probeWebGL2(CDP_PORT).catch(() => false);
  if (hasGl) {
    console.log(`INFO  Using existing CDP server on port ${CDP_PORT} (WebGL2 OK)`);
    return { port: CDP_PORT, cleanup: async () => {} };
  }

  console.log(`INFO  CDP port ${CDP_PORT} lacks WebGL2; launching temporary chrome-headless-shell with --enable-unsafe-swiftshader on port ${FALLBACK_CDP_PORT}`);
  const profileDir = fs.mkdtempSync('/tmp/genie-frames-chrome-');
  const env = { ...process.env };
  if (process.env.CHROME_LIBS) {
    env.LD_LIBRARY_PATH = env.LD_LIBRARY_PATH
      ? `${process.env.CHROME_LIBS}:${env.LD_LIBRARY_PATH}`
      : process.env.CHROME_LIBS;
  }
  const proc = spawn(
    CHROME_BIN,
    [
      '--headless',
      '--no-sandbox',
      '--disable-gpu',
      '--enable-unsafe-swiftshader',
      '--hide-scrollbars',
      `--remote-debugging-port=${FALLBACK_CDP_PORT}`,
      `--user-data-dir=${profileDir}`,
      'about:blank',
    ],
    { env, stdio: ['ignore', 'ignore', 'ignore'] }
  );
  await waitForCdp(FALLBACK_CDP_PORT);
  return {
    port: FALLBACK_CDP_PORT,
    cleanup: async () => {
      try { proc.kill('SIGTERM'); } catch { /* ignore */ }
      await sleep(200);
      try { fs.rmSync(profileDir, { recursive: true, force: true }); } catch { /* ignore */ }
    },
  };
}

async function preparePage(port, settings, viewport) {
  const tab = await openTab(port);
  await tab.send('Emulation.setDeviceMetricsOverride', {
    ...viewport,
    deviceScaleFactor: 1,
    mobile: false,
  });
  await tab.send('Page.enable');
  await tab.send('Page.navigate', { url: PAGE_URL });
  await sleep(300);
  await tab.evaluate(`localStorage.setItem('win-dynamic-island:settings', ${JSON.stringify(JSON.stringify(settings))}); true`);
  await tab.send('Page.navigate', { url: PAGE_URL });
  await sleep(1400);
  return tab;
}

const WAIT_SNAPSHOT = `new Promise((res) => {
  const t0 = performance.now();
  const poll = () => {
    if (window.__genieDebug?.hasSnapshot) return res(true);
    if (performance.now() - t0 > 4000) return res(false);
    setTimeout(poll, 50);
  };
  poll();
})`;

const SAMPLE_ANIM = (actionJs, durationMs = 750, verifyPixels = false) => `(async () => {
  const dbg = window.__genieDebug;
  const shell = document.querySelector('.side-panel-shell') || document.querySelector('.island-shell');
  const canvas = document.querySelector('[data-genie-canvas]');
  dbg.verifyPixels = ${verifyPixels};
  const snapBefore = dbg.snapshotCount;
  const frames = [];
  const ts = [];
  const t0 = performance.now();
  ${actionJs};
  return await new Promise((resolve) => {
    const tick = (now) => {
      ts.push(now);
      const canvasVis = canvas ? getComputedStyle(canvas).visibility === 'visible' : false;
      const shellOp = shell ? parseFloat(getComputedStyle(shell).opacity) : 1;
      frames.push({
        t: Math.round(now - t0),
        active: Boolean(dbg.active),
        progress: +dbg.progress.toFixed(4),
        canvasVis,
        nonEmpty: ${verifyPixels} ? Boolean(dbg.lastDrawNonEmpty) : true,
        shellOp,
        snapCount: dbg.snapshotCount,
      });
      if (now - t0 < ${durationMs}) {
        requestAnimationFrame(tick);
      } else {
        dbg.verifyPixels = false;
        const gaps = ts.slice(1).map((x, i) => +(x - ts[i]).toFixed(2));
        resolve({
          snapBefore,
          snapAfter: dbg.snapshotCount,
          mode: dbg.mode,
          frames,
          maxGapMs: gaps.length ? Math.max(...gaps) : 0,
        });
      }
    };
    requestAnimationFrame(tick);
  });
})()`;

async function clickCdp(tab, x, y) {
  await tab.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
  await tab.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
  await tab.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
}

async function runModeSuite(port, label, settings, viewport) {
  console.log(`\n=== ${label} ===`);
  const tab = await preparePage(port, settings, viewport);
  try {
    const shellSel = settings.displayMode === 'side-panel' ? '.side-panel-shell' : '.island-shell';
    const hasGl = await tab.evaluate('Boolean(window.__genieDebug?.available)');
    check(`${label}: WebGL2 disponível`, hasGl);
    if (!hasGl) return;

    // 1. First open (allowed to be spring or genie)
    const first = await tab.evaluate(SAMPLE_ANIM(`document.querySelector('${shellSel} button').click()`, 800));
    check(`${label}: 1ª abertura sem erro (modo=${first.mode})`, first.frames.every((f) => (f.canvasVis && f.nonEmpty) || f.shellOp > 0.5));
    await tab.evaluate(`document.querySelector('button[title="Recolher"]').click()`);
    await sleep(750);

    // Ensure snapshot is ready before cycles 2..6
    const snapReady = await tab.evaluate(WAIT_SNAPSHOT);
    const snapMs = await tab.evaluate('window.__genieDebug?.lastSnapshotMs ?? 0');
    check(`${label}: snapshot pronto após 1º ciclo`, snapReady, `${snapMs}ms`);

    // 2a. Verify non-empty WebGL pixels (separate from CPU 4x timing to avoid SwiftShader readPixels stall)
    const pixOpen = await tab.evaluate(SAMPLE_ANIM(`document.querySelector('${shellSel} button').click()`, 750, true));
    await sleep(250);
    const pixClose = await tab.evaluate(SAMPLE_ANIM(`document.querySelector('button[title="Recolher"]').click()`, 650, true));
    await sleep(250);
    const anyEmptyPix =
      pixOpen.frames.some((f) => !(f.canvasVis && f.nonEmpty) && f.shellOp <= 0.5) ||
      pixClose.frames.some((f) => !(f.canvasVis && f.nonEmpty) && f.shellOp <= 0.5);

    // 2b. Cycles 2..6 at CPU 4x: canvas visible, no pauses >33ms, no snapshots during animation
    await tab.send('Emulation.setCPUThrottlingRate', { rate: 4 });
    let worstOpenGap = 0;
    let worstCloseGap = 0;
    let anyCanvasMissingOpen = false;
    let anyCanvasMissingClose = false;
    let anySnapDuringAnim = false;

    for (let cycle = 2; cycle <= 6; cycle++) {
      const op = await tab.evaluate(SAMPLE_ANIM(`document.querySelector('${shellSel} button').click()`, 750, false));
      worstOpenGap = Math.max(worstOpenGap, op.maxGapMs);
      if (!op.frames.some((f) => f.canvasVis)) anyCanvasMissingOpen = true;
      if (op.snapAfter !== op.snapBefore) anySnapDuringAnim = true;
      await sleep(250);

      const cl = await tab.evaluate(SAMPLE_ANIM(`document.querySelector('button[title="Recolher"]').click()`, 650, false));
      worstCloseGap = Math.max(worstCloseGap, cl.maxGapMs);
      if (!cl.frames.some((f) => f.canvasVis)) anyCanvasMissingClose = true;
      if (cl.snapAfter !== cl.snapBefore) anySnapDuringAnim = true;
      await sleep(250);
    }
    await tab.send('Emulation.setCPUThrottlingRate', { rate: 1 });

    check(`${label}: canvas visível em abrir/fechar (ciclos 2..6)`, !anyCanvasMissingOpen && !anyCanvasMissingClose);
    check(`${label}: CPU 4x sem pausas > 33ms (abrir)`, Math.round(worstOpenGap) <= 33, `maxGap=${Math.round(worstOpenGap)}ms (raw ${worstOpenGap}ms)`);
    check(`${label}: CPU 4x sem pausas > 33ms (fechar)`, Math.round(worstCloseGap) <= 33, `maxGap=${Math.round(worstCloseGap)}ms (raw ${worstCloseGap}ms)`);
    check(`${label}: nenhum frame vazio (abrir/fechar)`, !anyEmptyPix);
    check(`${label}: nenhuma foto durante animação`, !anySnapDuringAnim);

    // 3. Seamless handoff check (<= 6/255 mean channel diff between last canvas frame and settled DOM)
    await tab.evaluate(WAIT_SNAPSHOT);
    const handoffReadyPromise = tab.evaluate(`new Promise((resolve) => {
      const dbg = window.__genieDebug;
      let releaseFn;
      dbg.holdBeforeHandoff = true;
      dbg.releaseHandoff = new Promise((r) => { releaseFn = r; });
      window.__releaseHandoff = releaseFn;
      dbg.onHandoffReady = () => {
        const sr = dbg.sourceRect;
        resolve(sr);
      };
      document.querySelector('${shellSel} button').click();
    })`);
    const sourceRect = await handoffReadyPromise;
    await sleep(60);
    const glShot = await tab.send('Page.captureScreenshot', { format: 'png' });
    await tab.evaluate(`window.__genieDebug.holdBeforeHandoff = false; window.__releaseHandoff?.(); true;`);
    await sleep(220);
    const domShot = await tab.send('Page.captureScreenshot', { format: 'png' });

    const imgGl = decodePng(Buffer.from(glShot.result.data, 'base64'));
    const imgDom = decodePng(Buffer.from(domShot.result.data, 'base64'));
    const cmpRect = sourceRect || { x: 0, y: 0, w: viewport.width, h: viewport.height };
    const cmp = compareRegions(imgGl, imgDom, cmpRect);
    const handoffOk = cmp.meanR <= 6 && cmp.meanG <= 6 && cmp.meanB <= 6 && cmp.meanA <= 6;
    check(
      `${label}: troca foto→DOM <= 6/255`,
      handoffOk,
      `MAE R/G/B/A=${cmp.meanR}/${cmp.meanG}/${cmp.meanB}/${cmp.meanA} (avg ${cmp.meanAll})`
    );

    // 4. Interactivity immediately after open completes (click "Recolher" within <= 50ms)
    const closeBtnPos = await tab.evaluate(`(() => {
      const b = document.querySelector('button[title="Recolher"]');
      const r = b.getBoundingClientRect();
      return { x: r.x + r.width / 2, y: r.y + r.height / 2, inert: Boolean(b.closest('[inert]')) };
    })()`);
    const tClick0 = Date.now();
    await clickCdp(tab, closeBtnPos.x, closeBtnPos.y);
    const clickReactMs = await tab.evaluate(`new Promise((res) => {
      const t0 = performance.now();
      const poll = () => {
        if (window.__genieDebug.active && window.__genieDebug.progress < 0.999) return res(Math.round(performance.now() - t0));
        if (performance.now() - t0 > 300) return res(-1);
        requestAnimationFrame(poll);
      };
      requestAnimationFrame(poll);
    })`);
    const clickTotalMs = Date.now() - tClick0;
    check(
      `${label}: "Recolher" responde em <= 50ms`,
      !closeBtnPos.inert && clickReactMs >= 0 && clickReactMs <= 50,
      `react=${clickReactMs}ms total=${clickTotalMs}ms inert=${closeBtnPos.inert}`
    );

    // 5. During close, click in old expanded panel area does NOT switch views or trigger anything
    await sleep(80);
    const deadClickPt = settings.displayMode === 'side-panel'
      ? { x: 140, y: settings.sideAnchor === 'middle-right' ? 200 : 180 }
      : { x: viewport.width / 2, y: 260 };
    await clickCdp(tab, deadClickPt.x, deadClickPt.y);
    await sleep(550);
    const afterClose = await tab.evaluate(`(() => ({
      panelOpen: document.querySelector('[data-open]')?.getAttribute('data-open') === 'true',
      // The gear reads "Voltar à visão geral" only while Settings is shown.
      settingsShown: Boolean(document.querySelector('${shellSel} button[title="Voltar à visão geral"]')),
    }))()`);
    check(
      `${label}: cliques durante fechamento não acionam nada`,
      !afterClose.panelOpen && !afterClose.settingsShown,
      `open=${afterClose.panelOpen} settings=${afterClose.settingsShown}`
    );

    // 6. Mid-flight reversal: open, wait, start close, at 150ms re-open
    await tab.evaluate(`document.querySelector('${shellSel} button').click()`);
    await sleep(750);
    const rev = await tab.evaluate(`(async () => {
      const dbg = window.__genieDebug;
      const samples = [];
      let flipped = false;
      let flipIdx = -1;
      const t0 = performance.now();
      document.querySelector('button[title="Recolher"]').click();
      return await new Promise((resolve) => {
        const tick = (now) => {
          samples.push(dbg.progress);
          if (!flipped && now - t0 >= 150) {
            flipped = true;
            flipIdx = samples.length - 1;
            document.querySelector('${shellSel} button').click();
          }
          if (now - t0 < 1050) {
            requestAnimationFrame(tick);
          } else {
            let peakStep = 0;
            let peakStepIdx = -1;
            for (let i = 1; i < samples.length; i++) {
              const st = Math.abs(samples[i] - samples[i - 1]);
              if (st > peakStep) { peakStep = st; peakStepIdx = i; }
            }
            const flipStep = flipIdx >= 0 && flipIdx + 1 < samples.length
              ? +Math.abs(samples[flipIdx + 1] - samples[flipIdx]).toFixed(4)
              : 0;
            let maxFlipDelta = 0;
            for (let i = Math.max(2, flipIdx); i <= Math.min(samples.length - 1, flipIdx + 3); i++) {
              const dPrev = samples[i - 1] - samples[i - 2];
              const dCurr = samples[i] - samples[i - 1];
              maxFlipDelta = Math.max(maxFlipDelta, Math.abs(dCurr - dPrev));
            }
            const closeBtn = document.querySelector('button[title="Recolher"]');
            resolve({
              peakStep: +peakStep.toFixed(4),
              peakStepIdx,
              flipIdx,
              flipStep,
              maxFlipDelta: +maxFlipDelta.toFixed(4),
              finalOpen: document.querySelector('[data-open]')?.getAttribute('data-open') === 'true',
              finalInteractive: Boolean(closeBtn && !closeBtn.closest('[inert]')),
              samples: samples.length,
            });
          }
        };
        requestAnimationFrame(tick);
      });
    })()`);
    check(
      `${label}: inversão aos 150ms sem salto > 0.05 e final interativo`,
      rev.flipStep <= 0.05 && rev.maxFlipDelta <= 0.05 && rev.finalOpen && rev.finalInteractive,
      `flipStep=${rev.flipStep}@${rev.flipIdx} maxFlipDelta=${rev.maxFlipDelta} peakStep=${rev.peakStep}@${rev.peakStepIdx} open=${rev.finalOpen} interactive=${rev.finalInteractive}`
    );

    // 7. Opening from a peek banner leaves from the banner, not from the pill/handle
    await tab.evaluate(`document.querySelector('button[title="Recolher"]').click()`);
    await sleep(800);
    const peekShown = await tab.evaluate(`(async () => {
      const task = { id: 'genie-peek-test', provider: 'claude', title: 'Executando Bash', project: 'proj',
        status: 'running', startedAt: new Date().toISOString(), updatedAt: new Date().toISOString(), source: 'hook' };
      window.__islandDemo.update((s) => ({ ...s, tasks: [task] }));
      await new Promise((r) => setTimeout(r, 300));
      window.__islandDemo.update((s) => ({ ...s, tasks: [{ ...task, status: 'idle', title: 'Turno concluído', updatedAt: new Date().toISOString() }] }));
      await new Promise((r) => setTimeout(r, 900));
      return Boolean(document.querySelector('${shellSel} [data-peek-kind]'));
    })()`);
    await tab.evaluate(WAIT_SNAPSHOT);
    const fromPeek = peekShown ? await tab.evaluate(`(async () => {
      const shell = document.querySelector('${shellSel}');
      const r = shell.getBoundingClientRect();
      const banner = { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height) };
      document.querySelector('${shellSel} [data-peek-kind]').click();
      await new Promise((res) => requestAnimationFrame(() => requestAnimationFrame(res)));
      const dbg = window.__genieDebug;
      const t = dbg.targetRect;
      // The neck overlay is the fixed element drawn above the canvas while the genie runs.
      const neck = [...document.querySelectorAll('[aria-hidden="true"]')].find((el) => el.style.position === 'fixed' && el.style.zIndex === '50');
      return { banner, target: t && { x: Math.round(t.x), y: Math.round(t.y), w: Math.round(t.w), h: Math.round(t.h) },
        mode: dbg.mode, neckHasPeek: Boolean(neck?.querySelector('[data-peek-kind]')) };
    })()`) : null;
    const near = (a, b) => a && b && ['x', 'y', 'w', 'h'].every((k) => Math.abs(a[k] - b[k]) <= 1);
    check(
      `${label}: abrir pelo aviso parte do aviso (alvo e pescoço)`,
      Boolean(fromPeek) && fromPeek.mode === 'genie' && near(fromPeek.target, fromPeek.banner) && fromPeek.neckHasPeek,
      fromPeek ? `banner=${JSON.stringify(fromPeek.banner)} alvo=${JSON.stringify(fromPeek.target)} mode=${fromPeek.mode} pescoço=${fromPeek.neckHasPeek}` : 'aviso não apareceu'
    );
  } finally {
    tab.close();
  }
}

async function runFallbackSuite(port) {
  console.log('\n=== FALLBACK (getContext => null) ===');
  const tab = await openTab(port);
  try {
    await tab.send('Emulation.setDeviceMetricsOverride', { width: 620, height: 540, deviceScaleFactor: 1, mobile: false });
    await tab.send('Page.enable');
    await tab.send('Page.addScriptToEvaluateOnNewDocument', {
      source: `HTMLCanvasElement.prototype.getContext = () => null;`,
    });
    await tab.send('Page.navigate', { url: PAGE_URL });
    await sleep(300);
    await tab.evaluate(`localStorage.setItem('win-dynamic-island:settings', JSON.stringify({ displayMode: 'top-island', expandOnHover: false, openAnimation: 'genie' })); true`);
    await tab.send('Page.navigate', { url: PAGE_URL });
    await sleep(1200);

    const openFrames = await tab.evaluate(`new Promise((res) => {
      const shell = document.querySelector('.island-shell');
      const frames = [];
      const t0 = performance.now();
      document.querySelector('.island-shell button').click();
      const tick = () => {
        const r = shell.getBoundingClientRect();
        frames.push({
          h: Math.round(r.height),
          scaleY: +(r.height / shell.offsetHeight).toFixed(3),
          canvasVis: getComputedStyle(document.querySelector('[data-genie-canvas]')).visibility === 'visible',
        });
        if (performance.now() - t0 < 800) requestAnimationFrame(tick);
        else res(frames);
      };
      requestAnimationFrame(tick);
    })`);
    const distinctH = new Set(openFrames.map((f) => f.h)).size;
    let maxJump = 0;
    for (let i = 1; i < openFrames.length; i++) {
      maxJump = Math.max(maxJump, Math.abs(openFrames[i].h - openFrames[i - 1].h));
    }
    const noScale = openFrames.every((f) => Math.abs(f.scaleY - 1) <= 0.005);
    const canvasHidden = openFrames.every((f) => !f.canvasVis);

    check('Fallback: abre em modo mola (sem canvas, sem scale, interpolado)', noScale && canvasHidden && distinctH >= 6 && maxJump <= 60, `distinctH=${distinctH} maxJump=${maxJump}px`);

    await sleep(300);
    await tab.evaluate(`document.querySelector('.island-shell button[title="Configurações"]').click()`);
    await sleep(400);
    const settingsInfo = await tab.evaluate(`(() => {
      const genieBtn = [...document.querySelectorAll('[aria-label="Animação ao abrir/fechar"] button')].find(b => b.textContent.includes('Gênio'));
      const note = document.body.innerText.includes('Indisponível neste PC (sem aceleração de GPU)');
      return { disabled: Boolean(genieBtn?.disabled), note };
    })()`);
    check('Fallback: Config desabilita Gênio e exibe nota', settingsInfo.disabled && settingsInfo.note, JSON.stringify(settingsInfo));
  } finally {
    tab.close();
  }
}

const cdp = await ensureWebGL2Cdp();
try {
  await runModeSuite(
    cdp.port,
    'ILHA NO TOPO (genie)',
    { displayMode: 'top-island', expandOnHover: false, openAnimation: 'genie' },
    { width: 620, height: 540 }
  );
  await runModeSuite(
    cdp.port,
    'PAINEL LATERAL bottom-right (genie)',
    { displayMode: 'side-panel', sideAnchor: 'bottom-right', expandOnHover: false, openAnimation: 'genie' },
    { width: 440, height: 636 }
  );
  await runModeSuite(
    cdp.port,
    'PAINEL LATERAL middle-right (genie)',
    { displayMode: 'side-panel', sideAnchor: 'middle-right', expandOnHover: false, openAnimation: 'genie' },
    { width: 440, height: 636 }
  );
  await runFallbackSuite(cdp.port);
} finally {
  await cdp.cleanup();
}

const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed}/${results.length} verificações passaram.`);
process.exit(failed ? 1 : 0);
