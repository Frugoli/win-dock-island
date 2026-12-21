/** The agent product behind an account, task or model. */
export type ProviderId = 'claude' | 'antigravity' | 'codex';

export type ConnectionStatus = 'connected' | 'partial' | 'offline' | 'error';

export interface QuotaWindow {
  id: string;
  label: string;
  usedPercent: number; // 0 to 100
  remainingPercent: number; // 0 to 100
  resetsAt: string | null; // ISO timestamp or null if unused/not applicable
  isUnused?: boolean;
  groupName?: string;
}

export interface ModelUsageEntry {
  provider: ProviderId;
  modelId: string;
  displayName: string;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
  totalTokens: number;
  costUSD?: number;
  messageCount?: number;
  lastUsedAt?: string | null;
}

export interface RunningTask {
  id: string;
  provider: ProviderId;
  /** Account the task runs in (one product can have several). Missing on old collectors. */
  accountId?: string;
  title: string;
  toolName?: string;
  project?: string;
  model?: string;
  status: 'running' | 'waiting' | 'idle';
  /** True when waiting on a user approval/question that blocks the agent; false for transient info notices. */
  blocking?: boolean;
  /** How the last turn ended, on `idle` tasks from hooks. Missing means a normal finish. */
  outcome?: 'done' | 'canceled' | 'error' | 'limit';
  startedAt: string;
  updatedAt: string;
  source: 'hook' | 'server' | 'transcript' | 'process';
}

export interface ProviderSnapshot {
  provider: ProviderId;
  name: string;
  status: ConnectionStatus;
  statusMessage?: string;
  planLabel?: string;
  sessionLimit: QuotaWindow | null;
  weeklyLimit: QuotaWindow | null;
  extraBuckets: QuotaWindow[];
  extraCredits?: {
    enabled: boolean;
    used?: number | null;
    limit?: number | null;
    utilization?: number | null;
  } | null;
  models: ModelUsageEntry[];
  activeModel?: string | null;
  todayMessages?: number;
  todaySessions?: number;
  /** When the limits were last reported, for sources that only see them on use (Codex). */
  limitsObservedAt?: string | null;
  lastUpdatedAt: string | null;
  sourceLabel?: string;
}

/**
 * One account: a product plus the folder holding its login (Claude Code and Codex can keep
 * several, via CLAUDE_CONFIG_DIR / CODEX_HOME). Every product, Claude included, is optional.
 */
export interface AccountSnapshot extends ProviderSnapshot {
  id: string;
  /** Name shown in the UI: the product's by default, or the one the user gave. */
  label: string;
  /** WSL folder, shortened for display (`~/.claude`). */
  home: string;
  /** Added by hand in Settings (vs. detected from a standard folder). */
  custom: boolean;
  /** 0, 1, ... among the accounts of the same product: picks the color shade. */
  tone: number;
  hooks?: HookProviderState;
}

/** A detected account the user removed from the island; Settings can bring it back. */
export interface HiddenAccount {
  id: string;
  provider: ProviderId;
  label: string;
  home: string;
}

export type AccountCommand =
  | { op: 'add'; product: ProviderId; home: string; label?: string }
  | { op: 'remove' | 'restore'; id: string }
  | { op: 'rename'; id: string; label: string }
  | { op: 'pin'; id: string; pinned: boolean };

export interface CommandResult {
  ok: boolean;
  message: string;
  id?: string;
}

export type HookProviderState =
  | 'installed'
  | 'partial'
  | 'outdated'
  | 'missing'
  | 'not-applicable'
  | 'unknown';

export type SpendRange = 'today' | '7d' | '30d';

export interface UsageTotals {
  costUSD: number; // only priced portion
  pricedTokens: number;
  unpricedTokens: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
}

export interface UsageModelEntry {
  provider: ProviderId;
  modelId: string;
  displayName: string;
  costUSD: number | null;
  tokens: number;
  inputTokens?: number;
  outputTokens?: number;
  cacheReadTokens?: number;
  cacheWriteTokens?: number;
}

export interface UsageProjectEntry {
  name: string;
  costUSD: number;
  tokens: number;
  providers: ProviderId[];
}

export interface UsageRangeSummary {
  total: UsageTotals;
  /** Per account id. */
  byAccount: Record<string, UsageTotals>;
  models: UsageModelEntry[]; // desc, top 10
  projects: UsageProjectEntry[]; // desc, top 10
}

export interface ActivityDay {
  date: string; // YYYY-MM-DD local
  costUSD: number;
  tokens: number;
}

export interface HourlyBucket {
  hour: number; // 0..23 local
  /** USD per account id; accounts with no priced usage that hour are left out. */
  byAccount: Record<string, number>;
  tokens: number;
}

export interface UsageSummary {
  generatedAt: string;
  timeZone: string;
  ranges: Record<SpendRange, UsageRangeSummary>;
  hourly?: HourlyBucket[]; // today, 24 entries (00h..23h)
  activity: {
    days: ActivityDay[]; // 91 days, oldest -> newest, zeros included
    totalUSD: number;
    activeDays: number;
    busiestDay: ActivityDay | null;
    streak: number;
  };
  scanning?: {
    filesDone: number;
    filesTotal: number;
  };
}

export interface TelemetrySnapshot {
  timestamp: string;
  environment: 'wsl2' | 'linux' | 'demo';
  wslDistro?: string;
  hookServerOnline: boolean;
  /** Zero or more, in a stable order (detected first, then the ones added by hand). */
  accounts: AccountSnapshot[];
  hiddenAccounts?: HiddenAccount[];
  /** Up to 2 account ids the user pinned to the pill and side handle. */
  pinned?: string[];
  tasks: RunningTask[];
  usage?: UsageSummary;
  /** Per account id. */
  lastActivityAt?: Record<string, string>;
}

export type DisplayMode = 'top-island' | 'side-panel';
export type SideAnchor = 'bottom-right' | 'middle-right';
export type OpenAnimation = 'genie' | 'spring' | 'instant';

export interface IslandSettings {
  wslDistro: string; // "" = default WSL distro
  displayIndex: number; // 0 = primary monitor
  autoHideFullscreen: boolean;
  expandOnHover: boolean;
  pollIntervalSec: number; // quota refresh interval in seconds (default 180)
  topOffsetPx: number;
  displayMode: DisplayMode;
  sideAnchor: SideAnchor;
  openAnimation: OpenAnimation;
  /** Win Dock Island: the macOS-style Dock runs together with the island (default true). */
  dockEnabled: boolean;
}

export interface DisplayInfo {
  index: number;
  id: number;
  label: string;
  width: number;
  height: number;
  isPrimary: boolean;
}

export interface IslandBridgeAPI {
  onTelemetry: (callback: (snapshot: TelemetrySnapshot) => void) => () => void;
  onSettingsChanged: (callback: (settings: IslandSettings) => void) => () => void;
  getSnapshot: () => Promise<TelemetrySnapshot | null>;
  refreshNow: () => Promise<void>;
  setIgnoreMouseEvents: (ignore: boolean) => void;
  getSettings: () => Promise<IslandSettings>;
  updateSettings: (partial: Partial<IslandSettings>) => Promise<IslandSettings>;
  getDisplays: () => Promise<DisplayInfo[]>;
  installHooks: () => Promise<{ ok: boolean; message: string }>;
  accountCommand: (command: AccountCommand) => Promise<CommandResult>;
  /** Opens "Ajustes do Dock" (false when the Dock is not running). */
  openDockSettings: () => Promise<boolean>;
  quitApp: () => void;
}

declare global {
  interface Window {
    islandAPI?: IslandBridgeAPI;
    /** Browser demo only (no desktop bridge): lets scripts/dev drive the snapshot, e.g. to raise a peek. */
    __islandDemo?: {
      update: (fn: (prev: TelemetrySnapshot) => TelemetrySnapshot) => void;
    };
  }
}
