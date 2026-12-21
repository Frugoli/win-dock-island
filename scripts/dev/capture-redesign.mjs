#!/usr/bin/env node
/**
 * Captures Phase 2 redesign screenshots via CDP into scripts/dev/out/redesign/
 * and checks horizontal overflow (scrollWidth === clientWidth) on "Visão geral"
 * across top-island and side-panel modes, plus RangeMenu Escape/stay-open behavior.
 *
 * Requires serve-headless.sh running on PAGE_PORT/CDP_PORT.
 */
import fs from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { openPage, sleep, PAGE_URL } from './cdp.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const OUT_DIR = path.join(__dirname, 'out', 'redesign');
await fs.mkdir(OUT_DIR, { recursive: true });

async function saveShot(page, name) {
  const res = await page.send('Page.captureScreenshot', { format: 'png' });
  const buf = Buffer.from(res.result.data, 'base64');
  await fs.writeFile(path.join(OUT_DIR, name), buf);
  console.log(`SHOT  ${name} (${Math.round(buf.length / 1024)} KB)`);
}

async function checkOverflow(page, label) {
  const info = await page.evaluate(`(() => {
    const offenders = [];
    const scrollers = [];
    for (const el of document.querySelectorAll('.island-scroll')) {
      const cs = getComputedStyle(el);
      if (cs.display === 'none') continue;
      const r = el.getBoundingClientRect();
      if (r.width === 0) continue;
      scrollers.push({ w: el.clientWidth, sw: el.scrollWidth, h: el.clientHeight, sh: el.scrollHeight });
      if (el.scrollWidth > el.clientWidth + 1) {
        offenders.push('.island-scroll ' + el.scrollWidth + '>' + el.clientWidth);
      }
    }
    for (const el of [document.documentElement, document.body, ...document.querySelectorAll('*')]) {
      const cs = getComputedStyle(el);
      const scrollsX = el === document.documentElement || el === document.body || /auto|scroll/.test(cs.overflowX);
      if (scrollsX && cs.display !== 'none' && el.scrollWidth > el.clientWidth + 1) {
        offenders.push(el.tagName + ' ' + el.scrollWidth + '>' + el.clientWidth);
      }
    }
    const shell = document.querySelector('.side-panel-shell') || document.querySelector('.island-shell');
    const sr = shell ? shell.getBoundingClientRect() : null;
    const shellOverflow = shell && shell.scrollWidth > shell.clientWidth + 1;
    if (shellOverflow) {
      offenders.push('shell ' + shell.scrollWidth + '>' + shell.clientWidth);
    }
    return {
      offenders,
      scrollers,
      shellW: sr ? Math.round(sr.width) : 0,
      shellH: sr ? Math.round(sr.height) : 0,
      shellClientW: shell ? shell.clientWidth : 0,
      shellScrollW: shell ? shell.scrollWidth : 0,
    };
  })()`);
  const sc = info.scrollers[0];
  const ok = info.offenders.length === 0;
  console.log(
    `${ok ? 'PASS' : 'FAIL'}  ${label}: shell=${info.shellW}×${info.shellH} (sw/cw=${info.shellScrollW}/${info.shellClientW})` +
      (sc ? `, .island-scroll sw/cw=${sc.sw}/${sc.w}, sh/ch=${sc.sh}/${sc.h}` : '') +
      (ok ? '' : ` | offenders: ${info.offenders.join(', ')}`)
  );
  return { ok, info };
}

let failed = 0;

// 1. Top island: overview top, overview bottom, models, RangeMenu open
const topPage = await openPage({
  settings: { displayMode: 'top-island', expandOnHover: false },
});
await topPage.send('Emulation.setDeviceMetricsOverride', { width: 620, height: 540, deviceScaleFactor: 2, mobile: false });
await topPage.evaluate(`localStorage.setItem('island.spendRange', 'today'); true`);
await topPage.send('Page.navigate', { url: PAGE_URL });
await sleep(1200);
await topPage.evaluate(`document.querySelector('.island-shell button').click()`);
await sleep(800);

const topCheck = await checkOverflow(topPage, 'Top island (Visão geral)');
if (!topCheck.ok) failed++;
if (topCheck.info.shellH > 464) {
  console.log(`FAIL  Top island height <= 464px (got ${topCheck.info.shellH}px)`);
  failed++;
} else {
  console.log(`PASS  Top island height <= 464px (${topCheck.info.shellH}px)`);
}
await saveShot(topPage, 'top-overview-top.png');

await topPage.evaluate(`(() => { const s = document.querySelector('.island-scroll'); if (s) s.scrollTop = s.scrollHeight; })()`);
await sleep(250);
await saveShot(topPage, 'top-overview-bottom.png');

await topPage.evaluate(`(() => { const s = document.querySelector('.island-scroll'); if (s) s.scrollTop = 0; })()`);
await sleep(200);

// Open RangeMenu and verify screenshot + Escape closes menu without collapsing island
await topPage.evaluate(`document.querySelector('button[aria-haspopup="listbox"]').click()`);
await sleep(200);
await saveShot(topPage, 'top-rangemenu-open.png');
const menuOpen = await topPage.evaluate(`Boolean(document.querySelector('[role="listbox"]'))`);
await topPage.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
await sleep(300);
const afterEsc = await topPage.evaluate(`(() => ({
  menuOpen: Boolean(document.querySelector('[role="listbox"]')),
  panelOpen: document.querySelector('[data-open]')?.getAttribute('data-open') === 'true'
}))()`);
const escOk = menuOpen && !afterEsc.menuOpen && afterEsc.panelOpen;
if (!escOk) failed++;
console.log(`${escOk ? 'PASS' : 'FAIL'}  RangeMenu Escape closes menu and keeps island open (${JSON.stringify({ menuOpen, ...afterEsc })})`);

// Settings view (the gear in the header; there are no tabs)
await topPage.evaluate(`document.querySelector('.island-shell button[title="Configurações"]').click()`);
await sleep(600);
const settingsCheck = await checkOverflow(topPage, 'Top island (Config)');
if (!settingsCheck.ok) failed++;
await saveShot(topPage, 'top-settings.png');
topPage.close();

// 2. Top island: scanning (skeleton)
const scanPage = await openPage({
  settings: { displayMode: 'top-island', expandOnHover: false },
});
await scanPage.send('Emulation.setDeviceMetricsOverride', { width: 620, height: 540, deviceScaleFactor: 2, mobile: false });
await scanPage.send('Page.navigate', { url: `${PAGE_URL}?demoState=scanning` });
await sleep(1200);
await scanPage.evaluate(`document.querySelector('.island-shell button').click()`);
await sleep(800);
await saveShot(scanPage, 'top-scanning.png');
scanPage.close();

// 3. Top island: offline/partial provider
const offPage = await openPage({
  settings: { displayMode: 'top-island', expandOnHover: false },
});
await offPage.send('Emulation.setDeviceMetricsOverride', { width: 620, height: 540, deviceScaleFactor: 2, mobile: false });
await offPage.send('Page.navigate', { url: `${PAGE_URL}?demoState=offline` });
await sleep(1200);
await offPage.evaluate(`document.querySelector('.island-shell button').click()`);
await sleep(800);
await saveShot(offPage, 'top-offline.png');
offPage.close();

// 4. Side panel (380px): overview top & bottom
const sidePage = await openPage({
  settings: { displayMode: 'side-panel', sideAnchor: 'bottom-right', expandOnHover: false },
});
await sidePage.send('Emulation.setDeviceMetricsOverride', { width: 440, height: 636, deviceScaleFactor: 2, mobile: false });
await sidePage.send('Page.navigate', { url: PAGE_URL });
await sleep(1200);
await sidePage.evaluate(`document.querySelector('.side-panel-shell button').click()`);
await sleep(800);
const sideCheck = await checkOverflow(sidePage, 'Side panel (Visão geral)');
if (!sideCheck.ok) failed++;
await saveShot(sidePage, 'side-overview-top.png');

await sidePage.evaluate(`(() => { const s = document.querySelector('.island-scroll'); if (s) s.scrollTop = s.scrollHeight; })()`);
await sleep(250);
await saveShot(sidePage, 'side-overview-bottom.png');
sidePage.close();

console.log(failed === 0 ? '\nAll redesign capture checks passed.' : `\n${failed} check(s) FAILED.`);
process.exit(failed ? 1 : 0);
