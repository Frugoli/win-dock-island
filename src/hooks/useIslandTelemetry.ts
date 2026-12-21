import { useCallback, useEffect, useRef, useState } from 'react';
import {
  AccountCommand,
  CommandResult,
  DisplayInfo,
  IslandSettings,
  TelemetrySnapshot,
} from '../types/telemetry';
import { applyDemoAccountCommand, createDemoSnapshot } from '../data/mockTelemetry';

const WEB_SETTINGS_STORAGE_KEY = 'win-dynamic-island:settings';

const DEFAULT_SETTINGS: IslandSettings = {
  wslDistro: '',
  displayIndex: 0,
  autoHideFullscreen: true,
  expandOnHover: true,
  pollIntervalSec: 180,
  topOffsetPx: 8,
  displayMode: 'top-island',
  sideAnchor: 'bottom-right',
  openAnimation: 'genie',
  dockEnabled: true,
};

function loadInitialSettings(): IslandSettings {
  if (window.islandAPI) return DEFAULT_SETTINGS;
  try {
    const raw = window.localStorage.getItem(WEB_SETTINGS_STORAGE_KEY);
    if (!raw) return DEFAULT_SETTINGS;
    return { ...DEFAULT_SETTINGS, ...JSON.parse(raw) };
  } catch {
    return DEFAULT_SETTINGS;
  }
}

function snapshotVisualKey(snap: TelemetrySnapshot): string {
  const accounts = snap.accounts.map(({ lastUpdatedAt: _ts, ...rest }) => rest);
  const usage = snap.usage ? { ...snap.usage, generatedAt: undefined } : undefined;
  return JSON.stringify({
    environment: snap.environment,
    wslDistro: snap.wslDistro,
    hookServerOnline: snap.hookServerOnline,
    accounts,
    hiddenAccounts: snap.hiddenAccounts,
    pinned: snap.pinned,
    tasks: snap.tasks,
    lastActivityAt: snap.lastActivityAt,
    usage,
  });
}

export function useIslandTelemetry() {
  const isDesktopApp = Boolean(window.islandAPI);
  const [liveSnapshot, setLiveSnapshot] = useState<TelemetrySnapshot | null>(null);
  const [demoSnapshot, setDemoSnapshot] = useState<TelemetrySnapshot>(() => createDemoSnapshot());
  const [settings, setSettings] = useState<IslandSettings>(loadInitialSettings);
  const [displays, setDisplays] = useState<DisplayInfo[]>([]);
  const [isRefreshing, setIsRefreshing] = useState(false);
  const lastVisualKeyRef = useRef<string>('');

  useEffect(() => {
    const api = window.islandAPI;
    if (!api) return;

    api.getSettings().then((s) => {
      if (s) setSettings(s);
    });
    api.getDisplays().then((d) => {
      if (Array.isArray(d)) setDisplays(d);
    });
    const mergeSnapshot = (prev: TelemetrySnapshot | null, next: TelemetrySnapshot): TelemetrySnapshot => {
      const merged = next.usage !== undefined || !prev?.usage ? next : { ...next, usage: prev.usage };
      const key = snapshotVisualKey(merged);
      if (prev && key === lastVisualKeyRef.current) {
        return prev;
      }
      lastVisualKeyRef.current = key;
      return merged;
    };

    api.getSnapshot().then((snap) => {
      if (snap) setLiveSnapshot((prev) => mergeSnapshot(prev, snap));
    });

    const unsub = api.onTelemetry((snap) => {
      setLiveSnapshot((prev) => mergeSnapshot(prev, snap));
      setIsRefreshing((r) => (r ? false : r));
    });
    const unsubSettings = api.onSettingsChanged((nextSettings) => {
      if (nextSettings) setSettings(nextSettings);
    });

    return () => {
      unsub();
      unsubSettings();
    };
  }, []);

  useEffect(() => {
    if (isDesktopApp) return;
    window.__islandDemo = { update: (fn) => setDemoSnapshot((prev) => fn(prev)) };
    return () => {
      delete window.__islandDemo;
    };
  }, [isDesktopApp]);

  const refreshNow = useCallback(async () => {
    setIsRefreshing(true);
    if (!window.islandAPI) {
      setDemoSnapshot(createDemoSnapshot());
      setTimeout(() => setIsRefreshing(false), 500);
      return;
    }
    try {
      await window.islandAPI.refreshNow();
    } finally {
      setTimeout(() => setIsRefreshing(false), 800);
    }
  }, []);

  const updateSettings = useCallback(async (partial: Partial<IslandSettings>) => {
    setSettings((prev) => {
      const merged = { ...prev, ...partial };
      if (!window.islandAPI) {
        try {
          window.localStorage.setItem(WEB_SETTINGS_STORAGE_KEY, JSON.stringify(merged));
        } catch {
          // ignore storage errors
        }
      }
      return merged;
    });
    if (window.islandAPI) {
      const updated = await window.islandAPI.updateSettings(partial);
      setSettings(updated);
    }
  }, []);

  const installHooks = useCallback(async () => {
    if (!window.islandAPI) {
      return {
        ok: false,
        message: 'Execute "npm run hooks:install" dentro do WSL2 para configurar os hooks.',
      };
    }
    return window.islandAPI.installHooks();
  }, []);

  // Latest demo snapshot, so a demo account command can answer right away.
  const demoRef = useRef(demoSnapshot);
  demoRef.current = demoSnapshot;

  const accountCommand = useCallback(async (command: AccountCommand): Promise<CommandResult> => {
    if (window.islandAPI) return window.islandAPI.accountCommand(command);
    const applied = applyDemoAccountCommand(demoRef.current, command);
    demoRef.current = applied.snapshot;
    setDemoSnapshot(applied.snapshot);
    return applied.result;
  }, []);

  // Example data only when the page runs in a browser without the desktop app (dev preview).
  const snapshot = isDesktopApp ? liveSnapshot : demoSnapshot;

  return {
    snapshot,
    settings,
    displays,
    isDesktopApp,
    isRefreshing,
    refreshNow,
    updateSettings,
    installHooks,
    accountCommand,
  };
}
