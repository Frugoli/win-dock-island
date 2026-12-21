// Samples the island shell every frame during expand / view switch / collapse and checks
// the acceptance criteria A1, A2, A4 and A5 of RELATORIO-ANIMACAO-PERFORMANCE.md.
// Needs serve-headless.sh running. Usage: node scripts/dev/anim-frames.mjs [--verbose]
import { openPage, sleep, ACTIONS } from './cdp.mjs';

const VERBOSE = process.argv.includes('--verbose');
const page = await openPage({ settings: { displayMode: 'top-island', expandOnHover: false } });

await page.evaluate(`
window.__sample = (ms, action) => new Promise((res) => {
  const shell = document.querySelector('.island-shell');
  const frames = [];
  let t0 = performance.now();
  const snap = () => {
    const t = performance.now() - t0;
    const r = shell.getBoundingClientRect();
    const closeBtn = shell.querySelector('button[title="Recolher"]');
    let layer = closeBtn;
    while (layer && layer.parentElement !== shell) layer = layer.parentElement;
    const tr = getComputedStyle(shell).transform;
    frames.push({
      t: Math.round(t),
      w: Math.round(r.width), h: Math.round(r.height),
      boxH: shell.offsetHeight,
      scaleY: +(r.height / shell.offsetHeight).toFixed(3),
      transform: tr,
      radius: parseFloat(getComputedStyle(shell).borderTopLeftRadius),
      expandedMounted: Boolean(closeBtn),
      panelH: layer ? layer.offsetHeight : null,
      layers: shell.children.length,
    });
    return t;
  };
  snap(); // state before the action, so a jump on the very first frame is caught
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
      const line = `w=${f.w} h=${f.h} scaleY=${f.scaleY} r=${f.radius} expanded=${f.expandedMounted} panelH=${f.panelH} layers=${f.layers}`;
      if (line !== prev) console.log(`t=${String(f.t).padStart(4)}ms ${line}`);
      prev = line;
    }
  }
  const scaled = frames.filter((f) => Math.abs(f.scaleY - 1) > 0.005 || /matrix\((?!1, 0, 0, 1,)/.test(f.transform));
  check(`${label}: sem scale no shell (A1)`, scaled.length === 0, scaled.length ? `${scaled.length} frames, scaleY min ${Math.min(...frames.map((f) => f.scaleY))}` : '');

  const radii = frames.map((f) => f.radius);
  const badR = radii.filter((r) => r < 18.5 || r > 28.5);
  check(`${label}: raio entre 19 e 28px (A5)`, badR.length === 0, badR.length ? `fora da faixa: ${[...new Set(badR.map(Math.round))].slice(0, 6).join(', ')}px` : '');

  let maxJump = 0;
  for (let i = 1; i < frames.length; i++) maxJump = Math.max(maxJump, Math.abs(frames[i].h - frames[i - 1].h));
  const distinct = new Set(frames.map((f) => f.h)).size;
  const totalDelta = Math.abs(frames.at(-1).h - frames[0].h);
  check(`${label}: altura sem salto > 60px entre frames (A2)`, maxJump <= 60, `maior salto ${maxJump}px`);
  if (expectHeightChange && totalDelta >= 8) {
    const need = totalDelta >= 60 ? 6 : 4;
    check(`${label}: altura interpolada (A2)`, distinct >= need, `${distinct} alturas distintas para Δ${totalDelta}px, mínimo ${need}`);
  }

  if (checkPanelStable) {
    const hs = frames.map((f) => f.panelH).filter((h) => h != null);
    const spread = hs.length ? Math.max(...hs) - Math.min(...hs) : 0;
    check(`${label}: altura do painel estável durante a largura animada (A4)`, spread <= 2, `variação ${spread}px`);
  }
}

report('EXPAND', await page.evaluate(`__sample(900, () => ${ACTIONS.expand})`), { expectHeightChange: true, checkPanelStable: true });
await sleep(500);
report('VIEW Visão geral→Config', await page.evaluate(`__sample(700, () => ${ACTIONS.view('settings')})`), { expectHeightChange: true });
await sleep(400);
report('VIEW Config→Visão geral', await page.evaluate(`__sample(700, () => ${ACTIONS.view('overview')})`), { expectHeightChange: true });
await sleep(400);
report('COLLAPSE', await page.evaluate(`__sample(900, () => ${ACTIONS.collapse})`), { expectHeightChange: true, checkPanelStable: true });

page.close();
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed}/${results.length} verificações passaram.`);
process.exit(failed ? 1 : 0);
