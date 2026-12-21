// UX checks for the side panel (and the top island) using REAL mouse events via CDP,
// so mouseenter/mouseleave behave like in the app. Covers U1–U3 of PROMPT-AGY.md:
//  U1  handle (puxador) is not squeezed: >= 40px wide and >= 120px tall
//  U2  no horizontal scrollbar anywhere, in both views, in both display modes
//  U3  hovering the panel and switching views (the header gear) never collapses it, and the
//      cursor stays inside the shell after the switch settles; picking a value in a Settings
//      dropdown keeps the panel open too
//  U4  with hooks installed (demo snapshot), no "Instalar/Configurar hooks" button
// Needs serve-headless.sh running. Usage: node scripts/dev/side-ux-check.mjs [--verbose]
import { openPage, sleep, PAGE_URL, VIEW_BUTTON_TITLES } from './cdp.mjs';

const VERBOSE = process.argv.includes('--verbose');
// The panel has no tabs: the gear in the header leads to Settings, then back to the overview.
const VIEWS = [
  { name: 'Config', buttonTitle: VIEW_BUTTON_TITLES.settings },
  { name: 'Visão geral', buttonTitle: VIEW_BUTTON_TITLES.overview },
];
const results = [];
const check = (name, ok, detail) => {
  results.push({ name, ok });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  (${detail})` : ''}`);
};

const page = await openPage();
const mouse = (type, x, y) =>
  page.send('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: 1 });
// Moves in small steps so the browser fires enter/leave like a real pointer would.
let cur = { x: 0, y: 0 };
async function moveTo(x, y, steps = 8) {
  for (let i = 1; i <= steps; i++) {
    await mouse('mouseMoved', cur.x + ((x - cur.x) * i) / steps, cur.y + ((y - cur.y) * i) / steps);
    await sleep(8);
  }
  cur = { x, y };
}
async function click(x, y) {
  await moveTo(x, y);
  await mouse('mousePressed', x, y);
  await mouse('mouseReleased', x, y);
}

const STATE = (shellSel) => `(() => {
  const shell = document.querySelector(${JSON.stringify(shellSel)});
  const r = shell.getBoundingClientRect();
  const close = shell.querySelector('button[title="Recolher"]');
  let layer = close; while (layer && layer.parentElement !== shell) layer = layer.parentElement;
  const expanded = Boolean(layer) && !layer.inert && getComputedStyle(layer).pointerEvents !== 'none' && parseFloat(getComputedStyle(layer).opacity) > 0.5;
  // Horizontal overflow: any scroll container (or the page) wider than its box.
  const offenders = [];
  const all = [document.documentElement, document.body, ...document.querySelectorAll('*')];
  for (const el of all) {
    const cs = getComputedStyle(el);
    const scrollsX = el === document.documentElement || el === document.body || /auto|scroll/.test(cs.overflowX);
    if (scrollsX && el.scrollWidth > el.clientWidth + 1 && cs.display !== 'none') {
      offenders.push((el.className && typeof el.className === 'string' ? el.className.split(' ').slice(0, 3).join('.') : el.tagName) + ' ' + el.scrollWidth + '>' + el.clientWidth);
    }
  }
  const viewButtons = {};
  for (const b of shell.querySelectorAll('button[title]')) {
    if (${JSON.stringify(VIEWS.map((v) => v.buttonTitle))}.includes(b.title)) { const br = b.getBoundingClientRect(); viewButtons[b.title] = { x: br.x + br.width / 2, y: br.y + br.height / 2 }; }
  }
  const firstBtn = shell.querySelector('button');
  const hb = firstBtn.getBoundingClientRect();
  return { rect: { x: r.x, y: r.y, w: r.width, h: r.height }, expanded, offenders, viewButtons, handle: { x: hb.x + hb.width / 2, y: hb.y + hb.height / 2, w: hb.width, h: hb.height }, shellW: r.width, shellH: r.height };
})()`;

const inside = (p, r) => p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h;

// Opens the "Intervalo de limites" dropdown, moves onto its last option and picks it. A native
// <select> popup would leave the shell here and collapse the panel (U3).
async function checkSettingsMenu(label, shellSel) {
  const trigger = await page.evaluate(`(() => {
    const b = document.querySelector(${JSON.stringify(shellSel)} + ' button[aria-label^="Intervalo de limites"]');
    if (!b) return null;
    // Settings opens with the accounts on top: scroll to the menu as a person would.
    b.scrollIntoView({ block: 'center' });
    const r = b.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2, label: b.textContent.trim() };
  })()`);
  if (!trigger) {
    check(`${label}: menu "Intervalo de limites" encontrado`, false);
    return;
  }
  await click(trigger.x, trigger.y);
  await sleep(200);
  const option = await page.evaluate(`(() => {
    const opts = [...document.querySelectorAll(${JSON.stringify(shellSel)} + ' [role="listbox"] [role="option"]')];
    const o = opts.at(-1);
    if (!o) return null;
    const r = o.getBoundingClientRect();
    return { x: r.x + r.width / 2, y: r.y + r.height / 2, label: o.textContent.trim() };
  })()`);
  if (!option) {
    check(`${label}: menu "Intervalo de limites" abre dentro do painel`, false);
    return;
  }
  await moveTo(option.x, option.y);
  await sleep(500); // > hoverCloseDelayMs
  await click(option.x, option.y);
  await sleep(400);
  const after = await page.evaluate(STATE(shellSel));
  const picked = await page.evaluate(`document.querySelector(${JSON.stringify(shellSel)} + ' button[aria-label^="Intervalo de limites"]')?.textContent.trim()`);
  check(`${label}: escolher no menu de Config mantém o painel aberto (U3)`, after.expanded, `cursor=(${Math.round(cur.x)},${Math.round(cur.y)})`);
  check(`${label}: menu de Config aplica o valor escolhido`, picked === option.label, `${trigger.label} → ${picked}, esperado ${option.label}`);
}

async function runMode(label, { settings, viewport, shellSel, checkHandle }) {
  console.log(`\n=== ${label} ===`);
  await page.send('Emulation.setDeviceMetricsOverride', { ...viewport, deviceScaleFactor: 1, mobile: false });
  await page.evaluate(`localStorage.setItem('win-dynamic-island:settings', ${JSON.stringify(JSON.stringify(settings))}); true`);
  await page.send('Page.navigate', { url: PAGE_URL });
  await sleep(1500);
  cur = { x: 2, y: 2 };
  await mouse('mouseMoved', 2, 2);

  let s = await page.evaluate(STATE(shellSel));
  if (checkHandle) {
    const { w, h } = { w: Math.round(s.shellW), h: Math.round(s.shellH) };
    check(`${label}: puxador com área útil (>= 40×120px) (U1)`, w >= 40 && h >= 120, `${w}×${h}px`);
  }
  check(`${label}: sem scroll horizontal recolhido (U2)`, s.offenders.length === 0, s.offenders.slice(0, 3).join(' | '));

  // Hover to open (expandOnHover), like the user does.
  await moveTo(s.handle.x, s.handle.y);
  await sleep(900);
  s = await page.evaluate(STATE(shellSel));
  check(`${label}: abre com hover`, s.expanded, s.expanded ? '' : 'não expandiu');
  if (!s.expanded) return;

  for (const { name: tab, buttonTitle } of VIEWS) {
    const before = await page.evaluate(STATE(shellSel));
    const pos = before.viewButtons[buttonTitle];
    if (!pos) {
      check(`${label}: botão para "${tab}" encontrado`, false, Object.keys(before.viewButtons).join(','));
      continue;
    }
    await click(pos.x, pos.y);
    await sleep(900); // > hoverCloseDelayMs + spring settle
    const after = await page.evaluate(STATE(shellSel));
    const stillInside = inside(cur, after.rect);
    if (VERBOSE) console.log(`  ${tab}: h ${Math.round(before.rect.h)}→${Math.round(after.rect.h)} y ${Math.round(before.rect.y)}→${Math.round(after.rect.y)} cursor=(${Math.round(cur.x)},${Math.round(cur.y)}) inside=${stillInside} expanded=${after.expanded}`);
    check(`${label}: trocar para "${tab}" mantém o painel aberto (U3)`, after.expanded, `altura ${Math.round(before.rect.h)}→${Math.round(after.rect.h)}px`);
    check(`${label}: cursor continua dentro do painel após "${tab}" (U3)`, stillInside, `topo do painel ${Math.round(before.rect.y)}→${Math.round(after.rect.y)}, cursor y=${Math.round(cur.y)}`);
    check(`${label}: sem scroll horizontal em "${tab}" (U2)`, after.offenders.length === 0, after.offenders.slice(0, 3).join(' | '));
    if (tab === 'Config') {
      // The demo snapshot reports hooks as installed, so no install/configure CTA may show.
      const cta = await page.evaluate(`[...document.querySelectorAll(${JSON.stringify(shellSel)} + ' button')].filter((b) => b.offsetParent && /instalar hooks|configurar hooks/i.test(b.textContent)).map((b) => b.textContent.trim())`);
      check(`${label}: sem botão de configurar hooks em "${tab}" com hooks instalados (U4)`, cta.length === 0, cta.join(', '));
      if (after.expanded) await checkSettingsMenu(label, shellSel);
    }
    if (!after.expanded) {
      await moveTo(after.handle.x, after.handle.y);
      await sleep(900);
    }
  }
}

await runMode('PAINEL LATERAL (inferior direito)', {
  settings: { displayMode: 'side-panel', sideAnchor: 'bottom-right', expandOnHover: true },
  viewport: { width: 440, height: 636 },
  shellSel: '.side-panel-shell',
  checkHandle: true,
});
await runMode('PAINEL LATERAL (centro direito)', {
  settings: { displayMode: 'side-panel', sideAnchor: 'middle-right', expandOnHover: true },
  viewport: { width: 440, height: 636 },
  shellSel: '.side-panel-shell',
  checkHandle: false,
});
await runMode('ILHA NO TOPO', {
  settings: { displayMode: 'top-island', expandOnHover: true },
  viewport: { width: 620, height: 540 },
  shellSel: '.island-shell',
  checkHandle: false,
});

page.close();
const failed = results.filter((r) => !r.ok).length;
console.log(`\n${results.length - failed}/${results.length} verificações passaram.`);
process.exit(failed ? 1 : 0);
