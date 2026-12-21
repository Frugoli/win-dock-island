import React from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { AccountSnapshot, TelemetrySnapshot } from '../types/telemetry';
import { getUsageStrokeColor, getUsageTextClass, shortWaitingLabel } from '../utils/formatters';
import { accountColor, pillAccounts, taskAccountLabel, taskColor } from '../utils/accounts';
import { useStableValue } from '../hooks/useStableValue';

interface MiniRingProps {
  percent: number | null;
  color: string;
  isActive: boolean;
}

const MiniRing: React.FC<MiniRingProps> = ({ percent, color, isActive }) => {
  const radius = 8;
  const circumference = 2 * Math.PI * radius;
  const clamped = percent == null ? 0 : Math.max(0, Math.min(100, percent));
  const offset = circumference - (clamped / 100) * circumference;
  const stroke = percent == null ? 'rgba(255,255,255,0.22)' : getUsageStrokeColor(clamped, color);

  return (
    <div className="relative flex items-center justify-center w-5 h-5">
      <svg className="w-5 h-5 -rotate-90" viewBox="0 0 22 22">
        <circle
          cx="11"
          cy="11"
          r={radius}
          fill="none"
          stroke="rgba(255,255,255,0.12)"
          strokeWidth="2.4"
        />
        <circle
          cx="11"
          cy="11"
          r={radius}
          fill="none"
          stroke={stroke}
          strokeWidth="2.4"
          strokeDasharray={circumference}
          strokeDashoffset={offset}
          strokeLinecap="round"
          className="transition-[stroke-dashoffset,stroke] duration-500"
        />
      </svg>
      <span
        className={`absolute w-1.5 h-1.5 rounded-full ${isActive ? 'animate-ping' : 'opacity-80'}`}
        style={{ backgroundColor: color }}
      />
      <span className="absolute w-1.5 h-1.5 rounded-full" style={{ backgroundColor: color }} />
    </div>
  );
};

const PctLabel: React.FC<{ percent: number | null }> = ({ percent }) => (
  <span
    className={`text-[12px] font-semibold tabular-nums leading-none tracking-tight ${
      percent == null ? 'text-zinc-600' : getUsageTextClass(percent)
    }`}
  >
    {percent == null ? '--' : Math.round(percent)}
    <span className="text-[9px] font-medium opacity-55">%</span>
  </span>
);

interface PillSlotProps {
  account: AccountSnapshot | undefined;
  side: 'left' | 'right';
  isActive: boolean;
}

/** One account on the pill: ring + session %. An empty slot keeps the pill symmetric. */
const PillSlot: React.FC<PillSlotProps> = ({ account, side, isActive }) => {
  if (!account) return <div className="shrink-0 w-[58px]" aria-hidden="true" />;
  const pct = account.sessionLimit?.usedPercent ?? null;
  const ring = <MiniRing percent={pct} color={accountColor(account)} isActive={isActive} />;
  return (
    <div
      className={`flex items-center gap-1.5 shrink-0 w-[58px] ${side === 'right' ? 'justify-end' : ''}`}
      title={`${account.label} · sessão 5h`}
    >
      {side === 'left' ? (
        <>
          {ring}
          <PctLabel percent={pct} />
        </>
      ) : (
        <>
          <PctLabel percent={pct} />
          {ring}
        </>
      )}
    </div>
  );
};

interface CollapsedPillProps {
  snapshot: TelemetrySnapshot | null;
  width: number;
  onExpand: () => void;
}

export const CollapsedPill: React.FC<CollapsedPillProps> = React.memo(({ snapshot, width, onExpand }) => {
  const tasks = snapshot?.tasks ?? [];
  const runningTasks = tasks.filter((t) => t.status === 'running');
  // A task blocked on the user (permission prompt, question) outranks running ones: once the
  // peek banner is gone, this chip is the only cue on the collapsed island.
  const waitingTasks = tasks.filter((t) => t.status === 'waiting' && t.blocking !== false);
  const waitingTask = waitingTasks[0] ?? null;
  const [left, right] = pillAccounts(snapshot);
  const isRunning = (account: AccountSnapshot | undefined) =>
    account != null && runningTasks.some((t) => (t.accountId ?? t.provider) === account.id);
  const noAccounts = snapshot != null && snapshot.accounts.length === 0;

  const primaryTask = waitingTask ?? runningTasks[0] ?? null;
  const otherTaskCount = runningTasks.length + waitingTasks.length - 1;
  const rawTaskLabel = waitingTask
    ? shortWaitingLabel(waitingTask.title)
    : primaryTask
      ? primaryTask.toolName || primaryTask.project || primaryTask.title
      : null;
  const stableTaskLabel = useStableValue(rawTaskLabel, 600);
  const primaryColor = primaryTask ? taskColor(snapshot, primaryTask) : undefined;

  return (
    <button
      type="button"
      onClick={onExpand}
      style={{ width }}
      className="flex items-center justify-between h-full px-3 gap-2.5 text-left cursor-pointer focus:outline-none group"
      title={
        waitingTask
          ? `${taskAccountLabel(snapshot, waitingTask)} aguardando: ${waitingTask.title}. Clique para abrir o painel`
          : noAccounts
            ? 'Nenhuma conta encontrada. Clique para abrir o painel'
            : 'Clique para expandir o painel de limites e tasks'
      }
    >
      {!noAccounts && <PillSlot account={left} side="left" isActive={isRunning(left)} />}

      {/* Center: waiting-on-you cue, live task equalizer, or subtle divider */}
      <div className="flex items-center justify-center min-w-0 flex-1 px-1">
        {primaryTask ? (
          <div
            className={`flex items-center gap-1.5 w-[132px] px-2 py-0.5 rounded-full border overflow-hidden ${
              waitingTask ? 'bg-amber-400/[0.1] border-amber-400/25' : 'bg-white/[0.06] border-white/[0.08]'
            }`}
          >
            {waitingTask ? (
              <span className="w-1.5 h-1.5 rounded-full bg-amber-400 animate-pulse shrink-0" aria-hidden="true" />
            ) : (
              <div className="flex items-end gap-[2px] h-2.5 shrink-0">
                {['animate-eq-1', 'animate-eq-2', 'animate-eq-3'].map((anim) => (
                  <span
                    key={anim}
                    className={`w-[2px] h-full rounded-full ${anim}`}
                    style={{ backgroundColor: primaryColor }}
                  />
                ))}
              </div>
            )}
            <div className="relative flex-1 min-w-0 h-[14px] flex items-center overflow-hidden">
              <AnimatePresence mode="popLayout" initial={false}>
                <motion.span
                  key={stableTaskLabel ?? ''}
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0 }}
                  transition={{ duration: 0.12 }}
                  className={`text-[10px] truncate font-medium block w-full ${
                    waitingTask ? 'text-amber-200' : 'text-zinc-200'
                  }`}
                >
                  {stableTaskLabel}
                </motion.span>
              </AnimatePresence>
            </div>
            {otherTaskCount > 0 && (
              <span className="text-[9px] font-mono text-zinc-400 shrink-0">
                +{otherTaskCount}
              </span>
            )}
          </div>
        ) : noAccounts ? (
          <span className="text-[10.5px] font-medium text-zinc-500 truncate">Nenhuma conta encontrada</span>
        ) : (
          <div className="w-8 h-[3px] rounded-full bg-white/[0.12] group-hover:bg-white/[0.24] transition-colors" />
        )}
      </div>

      {!noAccounts && <PillSlot account={right} side="right" isActive={isRunning(right)} />}
    </button>
  );
});
