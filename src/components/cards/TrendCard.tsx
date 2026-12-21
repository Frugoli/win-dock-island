import React, { useMemo } from 'react';
import { BarChart3 } from 'lucide-react';
import { AccountSnapshot, HourlyBucket, UsageSummary } from '../../types/telemetry';
import { formatCompactTokens, formatUSD } from '../../utils/formatters';
import { accountColor } from '../../utils/accounts';
import { Card } from './Card';

const CHART_HEIGHT = 56;
const MIN_ACTIVE_BAR_PX = 3;
const SEGMENT_GAP_PX = 2;
const OTHER_COLOR = '#71717a';

const pad2 = (n: number) => String(n).padStart(2, '0');

interface TrendCardProps {
  accounts: AccountSnapshot[];
  usage?: UsageSummary;
  nowMs: number;
}

interface Series {
  id: string;
  label: string;
  color: string;
}

const bucketTotal = (h: HourlyBucket) => Object.values(h.byAccount ?? {}).reduce((a, b) => a + b, 0);

export const TrendCard: React.FC<TrendCardProps> = React.memo(({ accounts, usage, nowMs }) => {
  const isScanning = !usage || Boolean(usage.scanning);
  const currentHour = new Date(nowMs).getHours();

  const hours: HourlyBucket[] = useMemo(() => {
    const src = usage?.hourly ?? [];
    return Array.from({ length: 24 }, (_, hour) => {
      const b = src.find((x) => x.hour === hour);
      return b ?? { hour, byAccount: {}, tokens: 0 };
    });
  }, [usage?.hourly]);

  // Stacked bottom-up in account order; cost from an account that is gone shows as "Outras".
  const series: Series[] = useMemo(() => {
    const known = accounts.map((a) => ({ id: a.id, label: a.label, color: accountColor(a) }));
    const ids = new Set(known.map((s) => s.id));
    const hasOther = hours.some((h) => Object.keys(h.byAccount ?? {}).some((id) => !ids.has(id)));
    return hasOther ? [...known, { id: '__other', label: 'Outras', color: OTHER_COLOR }] : known;
  }, [accounts, hours]);

  const costOf = (h: HourlyBucket, s: Series) => {
    if (s.id !== '__other') return h.byAccount?.[s.id] ?? 0;
    return Object.entries(h.byAccount ?? {})
      .filter(([id]) => !series.some((x) => x.id === id))
      .reduce((acc, [, v]) => acc + v, 0);
  };

  const maxUSD = useMemo(() => hours.reduce((acc, h) => Math.max(acc, bucketTotal(h)), 0), [hours]);

  const todayUSD = usage?.ranges.today.total.costUSD ?? hours.reduce((acc, h) => acc + bucketTotal(h), 0);

  const activeSeries = series.filter((s) => hours.some((h) => costOf(h, s) > 0));

  const ariaLabel = isScanning
    ? 'Tendência: lendo histórico'
    : `Tendência por hora: ${formatUSD(todayUSD)} hoje`;

  const right = !isScanning ? (
    <span className="text-[11px] text-zinc-400 tabular-nums leading-none">
      Hoje · <span className="font-semibold text-zinc-200">{formatUSD(todayUSD)}</span>
    </span>
  ) : null;

  return (
    <Card
      ariaLabel={ariaLabel}
      icon={<BarChart3 className="w-[14px] h-[14px] text-zinc-400" />}
      title="Tendência"
      right={right}
    >
      {isScanning ? (
        <div className="space-y-1.5">
          <div className="rounded-md bg-white/[0.05] animate-pulse" style={{ height: CHART_HEIGHT }} />
          <div className="text-[11px] text-zinc-500 tabular-nums">
            {usage?.scanning
              ? `Lendo histórico… ${usage.scanning.filesDone}/${usage.scanning.filesTotal}`
              : 'Lendo histórico…'}
          </div>
        </div>
      ) : (
        <div className="min-w-0">
          <div
            className="flex items-end gap-[3px] min-w-0"
            style={{ height: CHART_HEIGHT }}
            aria-hidden="true"
          >
            {hours.map((h) => {
              const total = bucketTotal(h);
              const future = h.hour > currentHour;
              const parts = series
                .map((s) => ({ s, usd: costOf(h, s) }))
                .filter((p) => p.usd > 0);
              const tooltip =
                `${pad2(h.hour)}h · ${formatUSD(total)}` +
                (total > 0
                  ? ` (${parts.map((p) => `${p.s.label} ${formatUSD(p.usd)}`).join(' · ')}) · ${formatCompactTokens(h.tokens)} tokens`
                  : '');

              if (total <= 0 || maxUSD <= 0) {
                return (
                  <div key={h.hour} title={tooltip} className="flex-1 min-w-0 h-full flex items-end">
                    <div
                      className={`w-full h-[2px] rounded-full ${future ? 'bg-white/[0.04]' : 'bg-white/[0.09]'}`}
                    />
                  </div>
                );
              }

              const barPx = Math.max(MIN_ACTIVE_BAR_PX, (total / maxUSD) * CHART_HEIGHT);
              // A 2px gap of card surface between stacked segments, taken from the bar's own height.
              const gaps = Math.max(0, parts.length - 1) * SEGMENT_GAP_PX;
              const fillPx = Math.max(parts.length, barPx - gaps);
              return (
                <div key={h.hour} title={tooltip} className="flex-1 min-w-0 h-full flex items-end">
                  <div
                    className="w-full flex flex-col-reverse overflow-hidden rounded-t-[3px] rounded-b-[1px]"
                    style={{ height: fillPx + gaps, rowGap: SEGMENT_GAP_PX }}
                  >
                    {parts.map((p) => (
                      <div
                        key={p.s.id}
                        style={{ height: Math.max(1, (p.usd / total) * fillPx), backgroundColor: p.s.color }}
                      />
                    ))}
                  </div>
                </div>
              );
            })}
          </div>

          <div className="mt-1.5 flex justify-between text-[9.5px] text-zinc-600 tabular-nums leading-none">
            <span>00h</span>
            <span>12h</span>
            <span>23h</span>
          </div>

          {activeSeries.length >= 2 && (
            <div className="mt-2 flex items-center gap-x-3 gap-y-1 flex-wrap text-[10.5px] text-zinc-400 leading-none">
              {activeSeries.map((s) => (
                <span key={s.id} className="inline-flex items-center gap-1">
                  <span className="w-1.5 h-1.5 rounded-full shrink-0" style={{ backgroundColor: s.color }} />
                  {s.label}
                </span>
              ))}
            </div>
          )}
        </div>
      )}
    </Card>
  );
});
