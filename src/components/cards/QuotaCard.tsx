import React from 'react';
import { Clock, RotateCcw } from 'lucide-react';
import { AccountSnapshot, QuotaWindow } from '../../types/telemetry';
import {
  computePacePercent,
  formatRelativeActivity,
  formatResetShort,
  getQuotaTextClass,
  getQuotaTone,
  SESSION_WINDOW_MS,
  WEEKLY_WINDOW_MS,
} from '../../utils/formatters';
import { accountColor, PRODUCT_NAMES } from '../../utils/accounts';
import { ProductIcon } from '../ProductIcon';
import { Card } from './Card';
import { UsageBar } from './UsageBar';

// Codex reports its limits only on use: past this age the card says when they were seen.
const STALE_LIMITS_MS = 30 * 60 * 1000;

interface QuotaRowProps {
  label: string;
  windowData: QuotaWindow | null;
  windowMs: number;
  color: string;
  nowMs: number;
}

const QuotaRow: React.FC<QuotaRowProps> = ({
  label,
  windowData,
  windowMs,
  color,
  nowMs,
}) => {
  const hasData = windowData != null;
  const used = windowData?.usedPercent ?? 0;
  const pace = hasData && !windowData.isUnused ? computePacePercent(windowData.resetsAt, windowMs, nowMs) : null;
  const tone = hasData ? getQuotaTone(used, pace) : 'normal';
  const resetText =
    hasData && !windowData.isUnused && windowData.resetsAt
      ? formatResetShort(windowData.resetsAt, nowMs)
      : null;

  return (
    <div className="space-y-1.5 min-w-0">
      <div className="flex items-center justify-between gap-2 leading-none min-w-0">
        <div className="flex items-center gap-1.5 min-w-0">
          <span className="text-[11.5px] font-semibold text-zinc-100 shrink-0">{label}</span>
          {resetText && (
            <span className="inline-flex items-center gap-1 text-[11px] text-zinc-400 tabular-nums truncate">
              <RotateCcw className="w-[11px] h-[11px] text-zinc-500 shrink-0" />
              <span>{resetText}</span>
            </span>
          )}
        </div>
        <span
          className={`text-[13px] font-semibold tabular-nums shrink-0 ${
            hasData ? getQuotaTextClass(tone) : 'text-zinc-500'
          }`}
        >
          {hasData ? `${Math.round(used)}%` : '--'}
        </span>
      </div>
      <UsageBar
        usedPercent={used}
        hasData={hasData}
        color={color}
        tone={tone}
        pacePercent={pace}
      />
    </div>
  );
};

interface QuotaCardProps {
  data: AccountSnapshot;
  nowMs: number;
}

const QuotaCardInner: React.FC<QuotaCardProps> = ({ data, nowMs }) => {
  const color = accountColor(data);
  const productName = PRODUCT_NAMES[data.provider] ?? data.name;
  // A renamed account still says which product it is.
  const showProduct = data.label !== productName;

  const observedMs = data.limitsObservedAt ? Date.parse(data.limitsObservedAt) : NaN;
  const staleLimits = Number.isFinite(observedMs) && nowMs - observedMs > STALE_LIMITS_MS;

  const statusDot =
    data.status === 'partial' ? (
      <span
        className="w-1.5 h-1.5 rounded-full bg-amber-400 shrink-0"
        title={data.statusMessage || 'Dados parciais'}
      />
    ) : data.status === 'offline' || data.status === 'error' ? (
      <span
        className="w-1.5 h-1.5 rounded-full bg-zinc-500 shrink-0"
        title={data.statusMessage || 'Offline'}
      />
    ) : null;

  const staleHint = staleLimits ? (
    <span
      className="inline-flex items-center gap-0.5 text-[10px] text-zinc-500 tabular-nums shrink-0"
      title={`Limites vistos na última resposta do ${productName}, ${formatRelativeActivity(
        data.limitsObservedAt,
        nowMs
      )}. Atualizam quando você volta a usar.`}
    >
      <Clock className="w-[10px] h-[10px]" />
      {formatRelativeActivity(data.limitsObservedAt, nowMs).replace(/^há /, '')}
    </span>
  ) : null;

  const badge = data.planLabel ? (
    <span
      className="text-[10px] font-semibold px-1.5 py-0.5 rounded-md leading-none text-zinc-100"
      style={{ backgroundColor: `${color}26` }}
    >
      {data.planLabel}
    </span>
  ) : null;

  const ariaSummary = [
    showProduct ? `${data.label} (${productName})` : data.label,
    data.sessionLimit ? `Sessão ${Math.round(data.sessionLimit.usedPercent)}%` : 'Sessão sem dados',
    data.weeklyLimit ? `Semana ${Math.round(data.weeklyLimit.usedPercent)}%` : 'Semana sem dados',
  ].join(': ');

  return (
    <Card
      ariaLabel={ariaSummary}
      className="justify-between gap-2.5 h-full"
      icon={<ProductIcon product={data.provider} color={color} />}
      title={
        <span className="flex items-baseline gap-1.5 min-w-0" title={`${data.label} · ${data.home}`}>
          <span className="truncate">{data.label}</span>
          {showProduct && <span className="text-[10px] font-medium text-zinc-500 shrink-0">{productName}</span>}
        </span>
      }
      right={
        <>
          {staleHint}
          {statusDot}
          {badge}
        </>
      }
    >
      <div className="space-y-2.5 min-w-0">
        <QuotaRow
          label="Sessão"
          windowData={data.sessionLimit}
          windowMs={SESSION_WINDOW_MS}
          color={color}
          nowMs={nowMs}
        />
        <QuotaRow
          label="Semana"
          windowData={data.weeklyLimit}
          windowMs={WEEKLY_WINDOW_MS}
          color={color}
          nowMs={nowMs}
        />
      </div>
    </Card>
  );
};

function quotaEqual(a: QuotaWindow | null, b: QuotaWindow | null): boolean {
  if (a === b) return true;
  if (!a || !b) return false;
  return (
    a.id === b.id &&
    a.usedPercent === b.usedPercent &&
    a.resetsAt === b.resetsAt &&
    a.isUnused === b.isUnused
  );
}

function hasActiveCountdown(w: QuotaWindow | null | undefined): boolean {
  return Boolean(w?.resetsAt && !w.isUnused);
}

export const QuotaCard = React.memo(QuotaCardInner, (prev, next) => {
  const ticking =
    hasActiveCountdown(next.data.sessionLimit) ||
    hasActiveCountdown(next.data.weeklyLimit) ||
    Boolean(next.data.limitsObservedAt);
  // Update countdown/pace once per minute unless quota values changed.
  if (ticking && Math.floor(prev.nowMs / 30_000) !== Math.floor(next.nowMs / 30_000)) {
    return false;
  }
  const a = prev.data;
  const b = next.data;
  return (
    a.id === b.id &&
    a.provider === b.provider &&
    a.label === b.label &&
    a.tone === b.tone &&
    a.status === b.status &&
    a.statusMessage === b.statusMessage &&
    a.planLabel === b.planLabel &&
    a.limitsObservedAt === b.limitsObservedAt &&
    quotaEqual(a.sessionLimit, b.sessionLimit) &&
    quotaEqual(a.weeklyLimit, b.weeklyLimit)
  );
});
