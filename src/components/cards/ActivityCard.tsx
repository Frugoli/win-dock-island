import React, { useMemo } from 'react';
import { Flame, Grid3x3 } from 'lucide-react';
import { ActivityDay, UsageSummary } from '../../types/telemetry';
import {
  formatCompactTokens,
  formatShortDatePtBR,
  formatUSD,
} from '../../utils/formatters';
import { Card } from './Card';

const HEAT_COLORS = [
  'rgba(255, 255, 255, 0.06)', // level 0 (inactive)
  '#3a3a3c', // level 1
  '#5e5e61', // level 2
  '#9a9a9e', // level 3
  '#e8e8ea', // level 4
];

function computeQuantileThresholds(days: ActivityDay[]): [number, number, number] {
  const activeVals = days
    .filter((d) => d.tokens > 0 || d.costUSD > 0)
    .map((d) => (d.costUSD > 0 ? d.costUSD : 0.0001))
    .sort((a, b) => a - b);
  if (activeVals.length === 0) return [0, 0, 0];
  const pick = (q: number) => activeVals[Math.min(activeVals.length - 1, Math.floor(q * activeVals.length))];
  return [pick(0.25), pick(0.5), pick(0.75)];
}

function getHeatLevel(day: ActivityDay, thresholds: [number, number, number]): number {
  if (day.tokens <= 0 && day.costUSD <= 0) return 0;
  const val = day.costUSD > 0 ? day.costUSD : 0.0001;
  const [q1, q2, q3] = thresholds;
  if (val >= q3 && q3 > 0) return 4;
  if (val >= q2 && q2 > 0) return 3;
  if (val >= q1 && q1 > 0) return 2;
  return 1;
}

function getDayOfWeek(dateKey: string): number {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateKey);
  if (!m) return 0;
  return new Date(Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]))).getUTCDay();
}

interface ActivityCardProps {
  usage?: UsageSummary;
  compact?: boolean;
}

export const ActivityCard: React.FC<ActivityCardProps> = React.memo(({ usage, compact = false }) => {
  const isScanning = !usage || Boolean(usage.scanning);
  const activity = usage?.activity;

  const gridData = useMemo(() => {
    const days = activity?.days ?? [];
    if (days.length === 0) {
      return { cells: [] as Array<{ day: ActivityDay | null; level: number; future: boolean; today: boolean }> };
    }
    const lastDay = days[days.length - 1];
    const lastDow = getDayOfWeek(lastDay.date); // 0=Sun..6=Sat
    const thresholds = computeQuantileThresholds(days);

    // Build 13 columns x 7 rows (Sun->Sat) anchored so lastDay is in column 12 at row lastDow.
    const futureCount = 6 - lastDow;
    const totalSlots = 13 * 7; // 91
    const neededDays = totalSlots - futureCount;
    const aligned = days.slice(-neededDays);

    const cells: Array<{ day: ActivityDay | null; level: number; future: boolean; today: boolean }> = [];
    // CSS grid with grid-flow-col fills col 0 rows 0..6, col 1 rows 0..6, ...
    const leadingBlanks = Math.max(0, neededDays - aligned.length);
    for (let i = 0; i < leadingBlanks; i++) {
      cells.push({ day: null, level: 0, future: true, today: false });
    }
    for (let i = 0; i < aligned.length; i++) {
      const d = aligned[i];
      cells.push({
        day: d,
        level: getHeatLevel(d, thresholds),
        future: false,
        today: i === aligned.length - 1,
      });
    }
    for (let i = 0; i < futureCount; i++) {
      cells.push({ day: null, level: 0, future: true, today: false });
    }
    return { cells };
  }, [activity?.days]);

  const totalUSD = activity?.totalUSD ?? 0;
  const activeDays = activity?.activeDays ?? 0;
  const streak = activity?.streak ?? 0;
  const busiest = activity?.busiestDay ?? null;

  const ariaLabel = isScanning
    ? 'Atividade: lendo histórico'
    : `Atividade: ${formatUSD(totalUSD)} em 13 semanas, ${activeDays} dias ativos, sequência de ${streak} dias`;

  const streakBadge = !isScanning ? (
    <span
      className="inline-flex items-center gap-0.5 text-[11px] font-semibold text-amber-400 tabular-nums leading-none"
      title={`Sequência atual: ${streak} ${streak === 1 ? 'dia' : 'dias'}`}
    >
      <Flame className="w-3 h-3 text-amber-400 fill-amber-400/20" />
      {streak}
    </span>
  ) : null;

  return (
    <Card
      ariaLabel={ariaLabel}
      icon={<Grid3x3 className="w-[14px] h-[14px] text-zinc-400" />}
      title="Atividade"
      right={streakBadge}
    >
      {isScanning ? (
        <div className="flex items-center gap-4 py-1 min-w-0">
          <div className="h-[88px] w-[166px] shrink-0 rounded-md bg-white/[0.05] animate-pulse" />
          <div className="flex-1 min-w-0 space-y-2">
            <div className="h-[26px] w-24 rounded-md bg-white/[0.05] animate-pulse" />
            <div className="h-3 w-full rounded bg-white/[0.05] animate-pulse" />
            <div className="text-[11px] text-zinc-500 tabular-nums">
              {usage?.scanning
                ? `Lendo histórico… ${usage.scanning.filesDone}/${usage.scanning.filesTotal}`
                : 'Lendo histórico…'}
            </div>
          </div>
        </div>
      ) : (
        <div className={`flex items-stretch ${compact ? 'gap-3' : 'gap-4'} min-w-0`}>
          {/* Left: 13x7 grayscale heatmap (166px wide) */}
          <div
            className="grid grid-rows-7 grid-flow-col gap-[3px] shrink-0 self-center"
            style={{ width: 166 }}
            aria-hidden="true"
          >
            {gridData.cells.map((cell, idx) => {
              if (cell.future || !cell.day) {
                return (
                  <div
                    key={idx}
                    className="w-[10px] h-[10px] rounded-[2px] opacity-0 pointer-events-none"
                  />
                );
              }
              const tooltip = `${formatShortDatePtBR(cell.day.date)} · ${formatUSD(cell.day.costUSD)} · ${formatCompactTokens(cell.day.tokens)} tokens`;
              return (
                <div
                  key={cell.day.date}
                  title={tooltip}
                  className={`w-[10px] h-[10px] rounded-[2px] ${
                    cell.today ? 'ring-1 ring-white/40' : ''
                  }`}
                  style={{ backgroundColor: HEAT_COLORS[cell.level] }}
                />
              );
            })}
          </div>

          {/* Right: hero total + key/value stats */}
          <div className="flex-1 min-w-0 flex flex-col justify-between gap-2">
            <div className="min-w-0">
              <div className="text-[26px] font-bold tracking-tight text-zinc-50 tabular-nums leading-none truncate">
                {formatUSD(totalUSD)}
              </div>
              <div className="text-[11px] text-zinc-400 mt-1 leading-none">
                13 semanas
              </div>
            </div>

            <div className="space-y-1 min-w-0">
              <div className="flex items-baseline justify-between gap-x-2 min-w-0">
                <span className="text-[11px] text-zinc-400 shrink-0">Dias ativos</span>
                <span className="text-[11px] font-semibold text-zinc-100 tabular-nums">
                  {activeDays}
                </span>
              </div>
              <div className="flex items-baseline justify-between gap-x-2 gap-y-0.5 flex-wrap min-w-0">
                <span className="text-[11px] text-zinc-400 shrink-0">Dia mais intenso</span>
                <span className="text-[11px] font-semibold text-zinc-100 tabular-nums text-right truncate">
                  {busiest
                    ? `${formatShortDatePtBR(busiest.date)} · ${formatUSD(busiest.costUSD)}`
                    : '—'}
                </span>
              </div>
            </div>
          </div>
        </div>
      )}
    </Card>
  );
});
