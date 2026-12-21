import type { AccountSnapshot, ProviderId, ProviderSnapshot, RunningTask, TelemetrySnapshot } from '../types/telemetry';

/**
 * Product colors with one darker shade for a second account of the same product. Validated with
 * the dataviz palette checker on the card surface #151517 (lightness band, chroma, CVD and
 * normal-vision separation, 3:1 contrast). A third account of one product repeats a shade: its
 * name, always shown beside the color, tells it apart.
 */
const PRODUCT_COLORS: Record<ProviderId, readonly [string, string]> = {
  claude: ['#d97757', '#a04c2c'],
  antigravity: ['#7c8cf8', '#4b5bd0'],
  codex: ['#00b08e', '#007d62'],
};

export const PRODUCT_NAMES: Record<ProviderId, string> = {
  claude: 'Claude',
  antigravity: 'Antigravity',
  codex: 'Codex',
};

/** Products the user can add a second account of, by folder. */
export const MULTI_ACCOUNT_PRODUCTS: ProviderId[] = ['claude', 'codex'];

export const MAX_PINNED = 2;

const FALLBACK_COLOR = '#a1a1aa';

export function productColor(product: ProviderId | undefined): string {
  return (product && PRODUCT_COLORS[product]?.[0]) || FALLBACK_COLOR;
}

export function accountColor(account: Pick<AccountSnapshot, 'provider' | 'tone'> | null | undefined): string {
  if (!account) return FALLBACK_COLOR;
  const shades = PRODUCT_COLORS[account.provider];
  if (!shades) return FALLBACK_COLOR;
  return shades[(account.tone ?? 0) % shades.length];
}

/** The account a task belongs to; tasks from collectors without accounts map by product. */
export function taskAccount(snapshot: TelemetrySnapshot | null, task: RunningTask): AccountSnapshot | null {
  const accounts = snapshot?.accounts ?? [];
  const id = task.accountId ?? task.provider;
  return accounts.find((a) => a.id === id) ?? accounts.find((a) => a.provider === task.provider) ?? null;
}

export function taskAccountLabel(snapshot: TelemetrySnapshot | null, task: RunningTask): string {
  return taskAccount(snapshot, task)?.label ?? PRODUCT_NAMES[task.provider] ?? task.provider;
}

export function taskColor(snapshot: TelemetrySnapshot | null, task: RunningTask): string {
  const account = taskAccount(snapshot, task);
  return account ? accountColor(account) : productColor(task.provider);
}

/** Highest of the session and weekly usage, or null with no quota data. */
export function accountMaxPercent(account: ProviderSnapshot | null | undefined): number | null {
  if (!account) return null;
  const values: number[] = [];
  if (account.sessionLimit) values.push(account.sessionLimit.usedPercent);
  if (account.weeklyLimit) values.push(account.weeklyLimit.usedPercent);
  return values.length > 0 ? Math.max(...values) : null;
}

/**
 * The (up to) two accounts on the collapsed pill and side handle: the ones the user pinned, in
 * pin order; without pins, the two closest to a limit (ties keep the account order). A pinned
 * account that no longer exists is skipped, and the free slot falls back to usage.
 */
export function pillAccounts(snapshot: TelemetrySnapshot | null): AccountSnapshot[] {
  const accounts = snapshot?.accounts ?? [];
  const byId = new Map(accounts.map((a) => [a.id, a]));
  const pinned = (snapshot?.pinned ?? []).map((id) => byId.get(id)).filter(Boolean) as AccountSnapshot[];
  if (pinned.length >= MAX_PINNED) return pinned.slice(0, MAX_PINNED);
  const rest = accounts
    .filter((a) => !pinned.includes(a))
    .map((a, index) => ({ a, index, pct: accountMaxPercent(a) ?? -1 }))
    .sort((x, y) => y.pct - x.pct || x.index - y.index)
    .map((x) => x.a);
  return [...pinned, ...rest].slice(0, MAX_PINNED);
}
