// Samples the side-panel shell every frame during expand / collapse and verifies:
//  - no scale transform on the shell
//  - height is smoothly interpolated (no jump > 60px, >= 6 distinct heights)
//  - left borderRadius stays within [20, 22]px and right borderRadius stays 0px
//  - right edge stays anchored (variation <= 1px across all frames)
//  - expanded panel content height does not reflow during width animation
//
// Needs serve-headless.sh running. Usage: node scripts/dev/side-frames.mjs [--verbose]
import { openPage, sleep, ACTIONS, PAGE_URL } from './cdp.mjs';

const VERBOSE = process.argv.includes('--verbose');
const page = await openPage();

// Resize viewport to side-panel window dimensions and enable side-panel mode via localStorage
await page.send('Emulation.setDeviceMetricsOverride', {
  width: 440,
  height: 636,
  deviceScaleFactor: 1,
  mobile: false,
});

await page.evaluate(`(() => {
  localStorage.setItem('win-dynamic-island:settings', JSON.stringify({
    displayMode: 'side-panel',
    sideAnchor: 'bottom-right',
   
    expandOnHover: true,
  }));
  return true;
})()`);

await page.send('Page.navigate', { url: PAGE_URL });
await sleep(1200);

await page.evaluate(`
window.__sampleSide = (ms, action) => new Promise((res) => {
  const shell = document.querySelector('.side-panel-shell');
  const frames = [];
  let t0 = performance.now();
  const snap = () => {
    const t = performance.now() - t0;
    const r = shell.getBoundingClientRect();
    const closeBtn = shell.querySelector('button[title="Recolher"]');
    let layer = closeBtn;
    while (layer && layer.parentElement !== shell) layer = layer.parentElement;
    const cs = getComputedStyle(shell);
    frames.push({
      t: Math.round(t),
      w: Math.round(r.width),
      h: Math.round(r.height),
      right: +r.right.toFixed(2),
      scaleY: +(r.height / shell.offsetHeight).toFixed(3),
      transform: cs.transform,
      rTL: parseFloat(cs.borderTopLeftRadius),
      rBL: parseFloat(cs.borderBottomLeftRadius),
      rTR: parseFloat(cs.borderTopRightRadius),
      rBR: parseFloat(cs.borderBottomRightRadius),
      expandedMounted: Boolean(closeBtn),
      panelH: layer ? layer.offsetHeight : null,
    });
    return t;
  };
  snap();
  action();
  t0 = performance.now();
  const tick = () => { if (snap() < ms) requestAnimationFrame(tick); else res(frames); };
  requestAnimationFrame(tick);
});
true;`);

const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  (${detail})` : ''}`);
};

function report(label, frames, { expectHeightChange, checkPanelStable }) {
  console.log(`\n=== ${label}: ${frames.length} frames ===`);
  if (VERBOSE) {
    let prev = '';
    for (const f of frames) {
      const line = `w=${f.w} h=${f.h} right=${f.right} scaleY=${f.scaleY} rL=${f.rTL} rR=${f.rTR} panelH=${f.panelH}`;
      if (line !== prev) console.log(`t=${String(f.t).padStart(4)}ms ${line}`);
      prev = line;
    }
  }

  const scaled = frames.filter(
    (f) => Math.abs(f.scaleY - 1) > 0.005 || /matrix\((?!1, 0, 0, 1,)/.test(f.transform)
  );
  check(
    `${label}: sem scale no shell`,
    scaled.length === 0,
    scaled.length ? `${scaled.length} frames, scaleY min ${Math.min(...frames.map((f) => f.scaleY))}` : ''
  );

  const badLeftR = frames.filter((f) => f.rTL < 19.5 || f.rTL > 22.5 || f.rBL < 19.5 || f.rBL > 22.5);
  const badRightR = frames.filter((f) => f.rTR > 0.5 || f.rBR > 0.5);
  check(
    `${label}: raio esquerdo entre 20 e 22px e direito = 0px`,
    badLeftR.length === 0 && badRightR.length === 0,
    badLeftR.length || badRightR.length
      ? `rTL=${frames[0].rTL}..${frames.at(-1).rTL}, rTR max=${Math.max(...frames.map((f) => f.rTR))}`
      : ''
  );

  const rights = frames.map((f) => f.right);
  const rightSpread = +(Math.max(...rights) - Math.min(...rights)).toFixed(2);
  check(
    `${label}: borda direita fixa (variação <= 1px)`,
    rightSpread <= 1,
    `variação ${rightSpread}px (min ${Math.min(...rights)}, max ${Math.max(...rights)})`
  );

  let maxJump = 0;
  for (let i = 1; i < frames.length; i++) {
    maxJump = Math.max(maxJump, Math.abs(frames[i].h - frames[i - 1].h));
  }
  const distinct = new Set(frames.map((f) => f.h)).size;
  const totalDelta = Math.abs(frames.at(-1).h - frames[0].h);
  check(`${label}: altura sem salto > 60px entre frames`, maxJump <= 60, `maior salto ${maxJump}px`);
  if (expectHeightChange && totalDelta >= 8) {
    const need = totalDelta >= 60 ? 6 : 4;
    check(
      `${label}: altura interpolada`,
      distinct >= need,
      `${distinct} alturas distintas para Δ${totalDelta}px, mínimo ${need}`
    );
  }

  if (checkPanelStable) {
    const hs = frames.map((f) => f.panelH).filter((h) => h != null);
    const spread = hs.length ? Math.max(...hs) - Math.min(...hs) : 0;
    check(`${label}: altura do painel estável durante a largura animada`, spread <= 2, `variação ${spread}px`);
  }
}

report(
  'SIDE EXPAND',
  await page.evaluate(`__sampleSide(900, () => ${ACTIONS.expand})`),
  { expectHeightChange: true, checkPanelStable: true }
);
await sleep(500);
report(
  'SIDE COLLAPSE',
  await page.evaluate(`__sampleSide(900, () => ${ACTIONS.collapse})`),
  { expectHeightChange: true, checkPanelStable: true }
);

// Clean up localStorage before closing
await page.evaluate(`localStorage.removeItem('win-dynamic-island:settings'); true;`);
page.close();

const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed}/${results.length} verificações passaram.`);
process.exit(failed ? 1 : 0);
