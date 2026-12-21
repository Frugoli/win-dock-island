import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  CommandResult,
  DisplayInfo,
  IslandBridgeAPI,
  IslandSettings,
  TelemetrySnapshot,
} from '../types/telemetry';
import { createCursorGate, type CursorGate } from './cursorGate';

/** Elements that count as "the island" for the click-through hit test. */
const HIT_SELECTOR = '[data-island-hit]';

interface CursorPayload {
  x: number;
  y: number;
  inside: boolean;
}

/**
 * `listen()` is async but the bridge contract returns the unsubscribe synchronously:
 * if it is called before `listen()` resolves, unlisten as soon as it does.
 */
function subscribe<T>(event: string, callback: (payload: T) => void): () => void {
  let unlisten: UnlistenFn | null = null;
  let disposed = false;
  listen<T>(event, (e) => callback(e.payload))
    .then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    })
    .catch(() => {});
  return () => {
    disposed = true;
    unlisten?.();
    unlisten = null;
  };
}

function isOverIsland(x: number, y: number): boolean {
  const el = document.elementFromPoint(x, y);
  return Boolean(el?.closest(HIT_SELECTOR));
}

/**
 * Emulates Electron's `setIgnoreMouseEvents(true, { forward: true })` (see src-tauri/src/click_through.rs).
 */
function startCursorFeed(
  setIgnore: (ignore: boolean) => void,
  isIgnoring: () => boolean,
  gate: CursorGate
) {
  subscribe<CursorPayload>('island:cursor', ({ x, y, inside }) => {
    if (!inside) {
      gate.reset();
      document.documentElement.dispatchEvent(new MouseEvent('mouseleave'));
      return;
    }
    // Keeps `lastPointerRef` in useIslandInteraction fed, like Electron's forwarded mousemove.
    window.dispatchEvent(new PointerEvent('pointermove', { clientX: x, clientY: y }));
    // The gate ignores a cursor the island grew under (a peek banner appearing beneath it).
    if (isIgnoring() && gate.sample(x, y, isOverIsland)) {
      setIgnore(false);
    }
  });

  // Guard: the feed turned click-through off but the first real move already landed outside the
  // shell (no mouseenter/mouseleave fires), which would leave the transparent area blocking clicks.
  window.addEventListener(
    'pointermove',
    (e) => {
      if (!e.isTrusted || isIgnoring()) return;
      if (!isOverIsland(e.clientX, e.clientY)) setIgnore(true);
    },
    { passive: true }
  );
}

function blockBrowserChrome() {
  // WebView2 shows its native context menu and browser shortcuts; Electron did not.
  window.addEventListener('contextmenu', (e) => e.preventDefault());
  window.addEventListener(
    'keydown',
    (e) => {
      const key = e.key.toLowerCase();
      const ctrl = e.ctrlKey || e.metaKey;
      const blocked =
        key === 'f5' ||
        key === 'f3' ||
        (ctrl && (key === 'r' || key === 'p' || key === 'f' || key === 'g')) ||
        (ctrl && e.shiftKey && key === 'i');
      if (blocked) e.preventDefault();
    },
    true
  );
}

export function isTauri(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

/** Installs `window.islandAPI` backed by the Tauri host. No-op outside Tauri. */
export function installTauriBridge(): void {
  if (!isTauri() || window.islandAPI) return;

  let ignoring = true;
  const gate = createCursorGate();
  const setIgnore = (ignore: boolean) => {
    if (ignore === ignoring) return;
    ignoring = ignore;
    // Real mouse events take over: the feed's last sample goes stale.
    if (!ignore) gate.reset();
    invoke('set_ignore_mouse', { ignore }).catch(() => {});
  };

  const api: IslandBridgeAPI = {
    onTelemetry: (callback) => subscribe<TelemetrySnapshot>('island:telemetry', callback),
    onSettingsChanged: (callback) => subscribe<IslandSettings>('island:settings-changed', callback),
    getSnapshot: () => invoke<TelemetrySnapshot | null>('get_snapshot'),
    refreshNow: () => invoke<void>('refresh_now'),
    setIgnoreMouseEvents: (ignore) => setIgnore(Boolean(ignore)),
    getSettings: () => invoke<IslandSettings>('get_settings'),
    updateSettings: (partial) => invoke<IslandSettings>('update_settings', { partial }),
    getDisplays: () => invoke<DisplayInfo[]>('get_displays'),
    installHooks: () =>
      invoke<{ ok: boolean; message: string }>('install_hooks').catch((err: unknown) => ({
        ok: false,
        message: String(err),
      })),
    accountCommand: (command) =>
      invoke<CommandResult>('collector_command', { payload: { cmd: 'accounts', ...command } }).catch(
        (err: unknown) => ({ ok: false, message: String(err) })
      ),
    openDockSettings: () => invoke<boolean>('open_dock_settings').catch(() => false),
    quitApp: () => {
      invoke('quit_app').catch(() => {});
    },
  };

  window.islandAPI = api;
  startCursorFeed(setIgnore, () => ignoring, gate);
  if (import.meta.env.PROD) blockBrowserChrome();
}
