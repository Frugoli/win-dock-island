export function formatCountdown(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return 'Sem janela ativa';
  const target = new Date(iso).getTime();
  if (Number.isNaN(target)) return '—';
  const diffSec = Math.max(0, Math.floor((target - nowMs) / 1000));
  if (diffSec === 0) return 'Resetando...';

  const days = Math.floor(diffSec / 86400);
  const hours = Math.floor((diffSec % 86400) / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);

  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${mins}m`;
  const secs = diffSec % 60;
  return mins > 0 ? `${mins}m ${secs}s` : `${secs}s`;
}

export function formatElapsed(startedIso: string, nowMs: number): string {
  const start = new Date(startedIso).getTime();
  if (Number.isNaN(start)) return '00:00';
  const diffSec = Math.max(0, Math.floor((nowMs - start) / 1000));
  const mins = Math.floor(diffSec / 60);
  const secs = diffSec % 60;
  return `${String(mins).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
}

export function formatCompactTokens(tokens: number): string {
  if (!tokens || tokens <= 0) return '0';
  if (tokens >= 1_000_000_000) return `${(tokens / 1_000_000_000).toFixed(2)}B`;
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(1)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(1)}K`;
  return String(tokens);
}

/** Ring stroke: red/amber past the thresholds, otherwise the account's own color. */
export function getUsageStrokeColor(usedPercent: number, accountColor: string): string {
  if (usedPercent >= 85) return '#ef4444';
  if (usedPercent >= 65) return '#f59e0b';
  return accountColor;
}

/** Text colour for a used-percentage figure (same thresholds as the bars). */
export function getUsageTextClass(usedPercent: number): string {
  if (usedPercent >= 85) return 'text-red-400';
  if (usedPercent >= 65) return 'text-amber-300';
  return 'text-zinc-50';
}

/** "Sessão (5h)" -> "Sessão 5h", "Opus (7d)" -> "Opus 7d". */
export function shortWindowLabel(label: string): string {
  return label.replace(/[()]/g, '').replace(/\s+/g, ' ').trim();
}

/** Compact countdown without seconds when more than an hour away ("2h 6m", "3d 3h", "42m"). */
export function formatResetShort(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return '—';
  const target = new Date(iso).getTime();
  if (Number.isNaN(target)) return '—';
  const diffSec = Math.max(0, Math.floor((target - nowMs) / 1000));
  if (diffSec === 0) return 'agora';
  const days = Math.floor(diffSec / 86400);
  const hours = Math.floor((diffSec % 86400) / 3600);
  const mins = Math.floor((diffSec % 3600) / 60);
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${mins}m`;
  if (mins > 0) return `${mins}m`;
  return `${diffSec}s`;
}

export const SESSION_WINDOW_MS = 5 * 60 * 60 * 1000;
export const WEEKLY_WINDOW_MS = 7 * 24 * 60 * 60 * 1000;

const USD_DECIMALS = new Intl.NumberFormat('en-US', {
  style: 'currency',
  currency: 'USD',
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});

const USD_WHOLE = new Intl.NumberFormat('en-US', {
  style: 'currency',
  currency: 'USD',
  minimumFractionDigits: 0,
  maximumFractionDigits: 0,
});

/** Always formats USD in en-US style (`$18.42`, `$1,182`). No cents above $1,000. */
export function formatUSD(amount: number): string {
  if (!Number.isFinite(amount)) return '$0.00';
  return Math.abs(amount) >= 1000 ? USD_WHOLE.format(amount) : USD_DECIMALS.format(amount);
}

/**
 * Computes percentage of quota window time already elapsed: (duration - remaining) / duration.
 * Returns null if resetsAt is absent or invalid.
 */
export function computePacePercent(
  resetsAt: string | null | undefined,
  windowMs: number,
  nowMs: number
): number | null {
  if (!resetsAt || windowMs <= 0) return null;
  const target = Date.parse(resetsAt);
  if (Number.isNaN(target)) return null;
  const remaining = Math.max(0, Math.min(windowMs, target - nowMs));
  const elapsedPct = ((windowMs - remaining) / windowMs) * 100;
  return Math.max(0, Math.min(100, elapsedPct));
}

export type QuotaTone = 'normal' | 'amber' | 'red';

/**
 * Quota bar & percentage alert rule (Round 3):
 *  - red (#ef4444): used >= 95%
 *  - amber (#f59e0b, text-amber-400): used >= 80%, OR pace projects exhaustion:
 *      elapsed >= 10% AND used > elapsed + 15 AND used / elapsed >= 1.25
 *  - normal: the account's color (src/utils/accounts.ts), white percentage text
 */
export function getQuotaTone(usedPercent: number, pacePercent?: number | null): QuotaTone {
  if (usedPercent >= 95) return 'red';
  if (usedPercent >= 80) return 'amber';
  if (
    pacePercent != null &&
    pacePercent >= 10 &&
    usedPercent > pacePercent + 15 &&
    usedPercent / pacePercent >= 1.25
  ) {
    return 'amber';
  }
  return 'normal';
}

export function getQuotaBarFillColor(tone: QuotaTone, accountColor: string): string {
  if (tone === 'red') return '#ef4444';
  if (tone === 'amber') return '#f59e0b';
  return accountColor;
}

export function getQuotaTextClass(tone: QuotaTone): string {
  if (tone === 'red') return 'text-red-400';
  if (tone === 'amber') return 'text-amber-400';
  return 'text-zinc-50';
}

/** Short pt-BR relative activity label: "agora", "há 50 s", "há 5 min", "há 2 h", "há 3 d", or "—". */
export function formatRelativeActivity(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return '—';
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return '—';
  const diffSec = Math.max(0, Math.floor((nowMs - ts) / 1000));
  if (diffSec < 15) return 'agora';
  if (diffSec < 60) return `há ${diffSec} s`;
  const mins = Math.floor(diffSec / 60);
  if (mins < 60) return `há ${mins} min`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `há ${hours} h`;
  const days = Math.floor(hours / 24);
  return `há ${days} d`;
}

const PT_MONTHS_SHORT = ['jan', 'fev', 'mar', 'abr', 'mai', 'jun', 'jul', 'ago', 'set', 'out', 'nov', 'dez'];

/** Formats a YYYY-MM-DD local date key as "21 out" without timezone shift. */
export function formatShortDatePtBR(dateKey: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateKey);
  if (!m) return dateKey;
  const monthIdx = Number(m[2]) - 1;
  const day = Number(m[3]);
  const month = PT_MONTHS_SHORT[monthIdx] ?? m[2];
  return `${day} ${month}`;
}

/** Cache hit ratio across input tokens only: cacheRead / (input + cacheRead + cacheWrite). */
export function computeCacheHitPercent(totals: {
  inputTokens?: number;
  cacheReadTokens?: number;
  cacheWriteTokens?: number;
}): number | null {
  const inp = totals.inputTokens ?? 0;
  const read = totals.cacheReadTokens ?? 0;
  const write = totals.cacheWriteTokens ?? 0;
  const denom = inp + read + write;
  if (denom <= 0) return null;
  return Math.round((read / denom) * 100);
}

/**
 * Short form of a waiting task's title for tight spots (the pill chip, the "Agora" row), where
 * "Permissão para usar Bash" truncates before the tool name. The full title stays in tooltips.
 */
export function shortWaitingLabel(title: string): string {
  const tool = title.match(/^Permissão para usar\s+(.+)$/)?.[1];
  if (tool) return `Aprovar ${tool}`;
  if (title === 'Aguardando sua aprovação') return 'Aprovação pendente';
  if (title === 'Tem uma pergunta para você') return 'Pergunta para você';
  if (title === 'Aguardando sua resposta') return 'Aguardando você';
  return title;
}
