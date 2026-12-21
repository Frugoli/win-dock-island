import React from 'react';
import { CircleDollarSign } from 'lucide-react';
import { AccountSnapshot, SpendRange, UsageSummary } from '../../types/telemetry';
import { accountColor } from '../../utils/accounts';
import {
  computeCacheHitPercent,
  formatCompactTokens,
  formatUSD,
} from '../../utils/formatters';
import { Card } from './Card';
import { RangeMenu } from './RangeMenu';

interface SpendCardProps {
  accounts: AccountSnapshot[];
  usage?: UsageSummary;
  range: SpendRange;
  onRangeChange: (next: SpendRange) => void;
  onMenuOpenChange?: (open: boolean) => void;
}

export const SpendCard: React.FC<SpendCardProps> = React.memo(({
  accounts,
  usage,
  range,
  onRangeChange,
  onMenuOpenChange,
}) => {
  const isScanning = !usage || Boolean(usage.scanning);
  const summary = usage?.ranges[range];

  const totalCost = summary?.total.costUSD ?? 0;
  const totalTokens = summary
    ? summary.total.pricedTokens + summary.total.unpricedTokens
    : 0;
  const cachePct = summary ? computeCacheHitPercent(summary.total) : null;

  // Account order, not cost order: a segment keeps its place and color as the numbers change.
  const segments = accounts
    .map((a) => ({ id: a.id, label: a.label, cost: summary?.byAccount?.[a.id]?.costUSD ?? 0, color: accountColor(a) }))
    .filter((seg) => seg.cost > 0);
  const segSum = segments.reduce((acc, s) => acc + s.cost, 0);

  const rangeLabel = range === 'today' ? 'hoje' : range === '7d' ? '7 dias' : '30 dias';
  const ariaLabel = isScanning
    ? 'Gastos: lendo histórico'
    : `Gastos ${rangeLabel}: ${formatUSD(totalCost)} valor em API, ${formatCompactTokens(totalTokens)} tokens`;

  return (
    <Card
      ariaLabel={ariaLabel}
      className="justify-between h-full"
      icon={<CircleDollarSign className="w-[14px] h-[14px] text-zinc-400" />}
      title="Gastos"
      right={
        <RangeMenu
          value={range}
          onChange={onRangeChange}
          onOpenChange={onMenuOpenChange}
        />
      }
    >
      {isScanning ? (
        <div className="space-y-2.5 py-0.5">
          <div className="flex items-baseline gap-2">
            <div className="h-[26px] w-24 rounded-md bg-white/[0.05] animate-pulse" />
            <div className="h-3 w-16 rounded bg-white/[0.05] animate-pulse" />
          </div>
          <div className="h-2 w-full rounded-full bg-white/[0.05] animate-pulse" />
          <div className="text-[11px] text-zinc-500 tabular-nums">
            {usage?.scanning
              ? `Lendo histórico… ${usage.scanning.filesDone}/${usage.scanning.filesTotal}`
              : 'Lendo histórico…'}
          </div>
        </div>
      ) : (
        <div className="flex flex-col gap-2 min-w-0">
          <div className="flex items-baseline gap-1.5 min-w-0 flex-wrap">
            <span className="text-[26px] font-bold tracking-tight text-zinc-50 tabular-nums leading-none">
              {formatUSD(totalCost)}
            </span>
            <span
              className="text-[11px] text-zinc-400 leading-none"
              title="Quanto esses tokens custariam na API (não é o valor cobrado no seu plano)."
            >
              valor em API
            </span>
          </div>

          {/* Segmented 8px bar (only providers with priced cost) */}
          <div className="flex items-center gap-[3px] h-2 w-full">
            {segments.length === 0 ? (
              <div className="h-2 w-full rounded-full bg-white/[0.08]" />
            ) : (
              segments.map((seg) => (
                <div
                  key={seg.id}
                  title={`${seg.label} · ${formatUSD(seg.cost)}`}
                  className="h-2 rounded-full transition-[flex-grow] duration-500"
                  style={{
                    flexGrow: segSum > 0 ? seg.cost / segSum : 1,
                    minWidth: '6px',
                    backgroundColor: seg.color,
                  }}
                />
              ))
            )}
          </div>

          {segments.length >= 2 && (
            <div className="flex items-center gap-x-2.5 gap-y-1 flex-wrap min-w-0 text-[10.5px] text-zinc-400 leading-none">
              {segments.map((seg) => (
                <span key={seg.id} className="inline-flex items-center gap-1 min-w-0 max-w-full">
                  <span className="w-1.5 h-1.5 rounded-full shrink-0" style={{ backgroundColor: seg.color }} />
                  <span className="truncate">{seg.label}</span>
                  <span className="tabular-nums text-zinc-500">{formatUSD(seg.cost)}</span>
                </span>
              ))}
            </div>
          )}

          <div className="text-[11px] text-zinc-500 tabular-nums leading-tight truncate">
            {formatCompactTokens(totalTokens)} tokens
            {cachePct != null ? ` · ${cachePct}% do cache` : ''}
          </div>
        </div>
      )}
    </Card>
  );
});
