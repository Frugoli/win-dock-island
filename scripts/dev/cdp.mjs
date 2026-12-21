// Minimal CDP client shared by anim-frames.mjs and anim-cost.mjs (Node >= 22, global WebSocket).
export const PAGE_URL = process.env.PAGE_URL || `http://127.0.0.1:${process.env.PAGE_PORT || 5288}/`;
const CDP_PORT = process.env.CDP_PORT || 9333;

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// settings: written to the web-preview localStorage before the page loads, so every
// script pins its own display mode instead of inheriting it from the previous run.
export async function openPage({ settings } = {}) {
  const res = await fetch(`http://127.0.0.1:${CDP_PORT}/json/new?about:blank`, { method: 'PUT' });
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
  const metrics = async () =>
    Object.fromEntries((await send('Performance.getMetrics')).result.metrics.map((m) => [m.name, m.value]));

  await send('Emulation.setDeviceMetricsOverride', { width: 560, height: 480, deviceScaleFactor: 1, mobile: false });
  await send('Page.enable');
  await send('Performance.enable');
  if (!settings || settings.openAnimation === undefined) {
    await send('Page.addScriptToEvaluateOnNewDocument', {
      source: `(() => {
        const KEY = 'win-dynamic-island:settings';
        const origSet = Storage.prototype.setItem;
        Storage.prototype.setItem = function (k, v) {
          if (k === KEY && typeof v === 'string') {
            try {
              const parsed = JSON.parse(v);
              if (parsed && typeof parsed === 'object' && parsed.openAnimation === undefined) {
                parsed.openAnimation = 'spring';
                v = JSON.stringify(parsed);
              }
            } catch {}
          }
          return origSet.call(this, k, v);
        };
      })();`,
    });
  }
  await send('Page.navigate', { url: PAGE_URL });
  await sleep(settings ? 300 : 1500);
  if (settings) {
    const resolvedSettings =
      settings.openAnimation === undefined
        ? { openAnimation: 'spring', ...settings }
        : settings;
    await evaluate(`localStorage.setItem('win-dynamic-island:settings', ${JSON.stringify(JSON.stringify(resolvedSettings))}); true`);
    await send('Page.navigate', { url: PAGE_URL });
    await sleep(1500);
  }

  return { send, evaluate, metrics, close: () => ws.close() };
}

// Selectors used by both scripts. Update here if the markup changes.
// The panel has no tabs: the gear in the header switches between the overview and Settings,
// and its title says where it leads.
export const VIEW_BUTTON_TITLES = {
  settings: 'Configurações',
  overview: 'Voltar à visão geral',
};
export const ACTIONS = {
  expand: `document.querySelector('.island-shell button').click()`,
  collapse: `document.querySelector('button[title="Recolher"]').click()`,
  view: (name) =>
    `document.querySelector('.island-shell button[title=${JSON.stringify(VIEW_BUTTON_TITLES[name])}]').click()`,
};
