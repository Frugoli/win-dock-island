// Measures main-thread cost and the worst gap between frames during expand/collapse,
// with the CPU throttled 4x. Acceptance A3: max gap <= 33ms on every expand.
// Needs serve-headless.sh running. Usage: node scripts/dev/anim-cost.mjs [--rate 4]
import { openPage, sleep, ACTIONS } from './cdp.mjs';

const rateArg = process.argv.indexOf('--rate');
const RATE = rateArg > 0 ? Number(process.argv[rateArg + 1]) : 4;
const MAX_GAP_MS = 33;

const page = await openPage({ settings: { displayMode: 'top-island', expandOnHover: false } });
await page.send('Emulation.setCPUThrottlingRate', { rate: RATE });
await page.evaluate(`window.__frames = (ms) => new Promise(r => {
  const ts = []; const t0 = performance.now();
  const f = (t) => { ts.push(t); if (t - t0 < ms) requestAnimationFrame(f); else {
    const gaps = ts.slice(1).map((x, i) => x - ts[i]);
    r({ frames: ts.length, maxGapMs: Math.round(Math.max(...gaps)), over20ms: gaps.filter(g => g > 20).length });
  } };
  requestAnimationFrame(f);
}); true`);

const keys = ['LayoutCount', 'LayoutDuration', 'RecalcStyleCount', 'RecalcStyleDuration', 'ScriptDuration'];
const diff = (a, b) => Object.fromEntries(keys.map((k) => [k, +(b[k] - a[k]).toFixed(4)]));

let failed = 0;
for (const [label, action] of [
  ['expand #1', ACTIONS.expand],
  ['collapse #1', ACTIONS.collapse],
  ['expand #2', ACTIONS.expand],
  ['collapse #2', ACTIONS.collapse],
]) {
  const a = await page.metrics();
  const fr = await page.evaluate(`(() => { const p = __frames(600); ${action}; return p; })()`);
  const b = await page.metrics();
  const ok = fr.maxGapMs <= MAX_GAP_MS;
  if (label.startsWith('expand') && !ok) failed++;
  console.log(`${label.startsWith('expand') ? (ok ? 'PASS' : 'FAIL') : 'INFO'}  ${label} (CPU ${RATE}x): maxGap=${fr.maxGapMs}ms, frames>20ms=${fr.over20ms}`, diff(a, b));
  await sleep(600);
}

page.close();
process.exit(failed ? 1 : 0);
