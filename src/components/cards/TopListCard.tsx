import React from 'react';
import { ProviderId } from '../../types/telemetry';
import { formatCompactTokens, formatUSD } from '../../utils/formatters';
import { productColor } from '../../utils/accounts';
import { Card } from './Card';

export interface TopListItem {
  key: string;
  label: string;
  costUSD: number | null;
  tokens: number;
  provider?: ProviderId;
}

interface TopListCardProps {
  icon: React.ReactNode;
  title: string;
  items: TopListItem[];
  barTone: 'provider' | 'neutral';
  scanning?: { filesDone: number; filesTotal: number };
  loading?: boolean;
  emptyLabel?: string;
}

export const TopListCard: React.FC<TopListCardProps> = React.memo(({
  icon,
  title,
  items,
  barTone,
  scanning,
  loading = false,
  emptyLabel = 'Sem uso no período',
}) => {
  const visible = items.slice(0, 3);
  const pricedMax = Math.max(
    0,
    ...visible.map((i) => (i.costUSD != null && i.costUSD > 0 ? i.costUSD : 0))
  );
  const tokenMax = Math.max(0, ...visible.map((i) => i.tokens));

  const ariaLabel = loading
    ? `${title}: lendo histórico`
    : `${title}: ${visible.map((i) => i.label).join(', ') || emptyLabel}`;

  return (
    <Card ariaLabel={ariaLabel} className="h-full" icon={icon} title={title}>
      {loading ? (
        <div className="space-y-2 py-0.5">
          {[0, 1, 2].map((i) => (
            <div key={i} className="flex items-center justify-between gap-2">
              <div className="h-3 w-20 rounded bg-white/[0.05] animate-pulse" />
              <div className="h-3 w-12 rounded bg-white/[0.05] animate-pulse" />
            </div>
          ))}
          {scanning && (
            <div className="text-[10px] text-zinc-500 tabular-nums">
              Lendo histórico… {scanning.filesDone}/{scanning.filesTotal}
            </div>
          )}
        </div>
      ) : visible.length === 0 ? (
        <div className="text-[11px] text-zinc-500 py-2 flex-1 flex items-center">
          {emptyLabel}
        </div>
      ) : (
        <div className="space-y-2 min-w-0">
          {visible.map((item, idx) => {
            const hasCost = item.costUSD != null && item.costUSD > 0;
            const ratio = hasCost && pricedMax > 0
              ? item.costUSD! / pricedMax
              : tokenMax > 0
                ? item.tokens / tokenMax
                : 0;
            const widthPx = Math.max(4, Math.round(ratio * 56));
            const valueText = hasCost
              ? formatUSD(item.costUSD!)
              : `${formatCompactTokens(item.tokens)} tok`;

            const barBg = barTone === 'provider' ? '' : idx === 0 ? 'bg-zinc-200' : 'bg-zinc-400';
            const barColor = barTone === 'provider' ? productColor(item.provider) : undefined;

            return (
              <div key={item.key} className="flex items-center gap-1.5 min-w-0">
                <span
                  className="text-[11px] font-semibold text-zinc-100 truncate flex-1 min-w-0"
                  title={item.label}
                >
                  {item.label}
                </span>
                <div className="w-[56px] shrink-0 flex items-center justify-start">
                  <div
                    className={`h-[4px] rounded-full ${barBg}`}
                    style={{ width: `${widthPx}px`, backgroundColor: barColor }}
                  />
                </div>
                <span className="font-mono text-[10.5px] text-zinc-400 tabular-nums shrink-0 text-right min-w-[44px]">
                  {valueText}
                </span>
              </div>
            );
          })}
        </div>
      )}
    </Card>
  );
});
