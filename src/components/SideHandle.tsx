import React from 'react';
import { AccountSnapshot, RunningTask, TelemetrySnapshot } from '../types/telemetry';
import { PeekEvent } from '../hooks/usePeek';
import { accountColor, accountMaxPercent, pillAccounts, taskAccountLabel } from '../utils/accounts';
import { PeekBanner } from './PeekBanner';
import { PulseDot } from './Equalizer';

interface SideHandleProps {
  snapshot: TelemetrySnapshot | null;
  peek: PeekEvent | null;
  isHovered?: boolean;
  active?: boolean;
  onExpand: () => void;
}

function getMeterFill(pct: number, color: string): string {
  if (pct > 95) return '#ef4444';
  if (pct > 80) return '#f59e0b';
  return color;
}

function buildHandleAriaLabel(
  snapshot: TelemetrySnapshot | null,
  shown: AccountSnapshot[],
  runningCount: number,
  waitingTask: RunningTask | null
): string {
  if (!snapshot) return 'Abrir painel lateral';
  if (snapshot.accounts.length === 0) return 'Abrir painel: nenhuma conta encontrada';
  const parts: string[] = shown.map((a) => {
    const pct = accountMaxPercent(a);
    return pct != null ? `${a.label} ${Math.round(pct)}%` : `${a.label} sem dados`;
  });
  if (waitingTask) {
    parts.push(`${taskAccountLabel(snapshot, waitingTask)} aguardando: ${waitingTask.title}`);
  }
  if (runningCount === 1) {
    parts.push('1 tarefa rodando');
  } else if (runningCount > 1) {
    parts.push(`${runningCount} tarefas rodando`);
  }
  return `Abrir painel: ${parts.join(', ')}`;
}

export const SideHandle: React.FC<SideHandleProps> = React.memo(({
  snapshot,
  peek,
  isHovered = false,
  active = true,
  onExpand,
}) => {
  const runningTasks = (snapshot?.tasks ?? []).filter((t) => t.status === 'running');
  // Blocked on the user (permission prompt, question): the only cue left once the peek is gone.
  const waitingTask = (snapshot?.tasks ?? []).find((t) => t.status === 'waiting' && t.blocking !== false) ?? null;
  const shown = pillAccounts(snapshot);

  if (peek) {
    return <PeekBanner peek={peek} layout="side" width={320} active={active} onExpand={onExpand} />;
  }

  const ariaLabel = buildHandleAriaLabel(snapshot, shown, runningTasks.length, waitingTask);

  const renderMeter = (account: AccountSnapshot | null, key: string) => {
    const pct = accountMaxPercent(account);
    const hasData = pct != null;
    const clamped = hasData ? Math.max(0, Math.min(100, pct)) : 0;
    const fillHeight = hasData && clamped > 0 ? Math.max(6, clamped) : 0;

    return (
      <div
        key={key}
        className={`w-[5px] h-[76px] rounded-full bg-white/[0.12] flex flex-col justify-end overflow-hidden transition-opacity ${
          hasData ? 'opacity-100' : 'opacity-30'
        }`}
      >
        {hasData && (
          <div
            className="w-full rounded-full transition-all duration-500"
            style={{ height: `${fillHeight}%`, backgroundColor: getMeterFill(clamped, accountColor(account)) }}
          />
        )}
      </div>
    );
  };

  // Always two bars, so the handle keeps its shape with one account or none.
  const meters = [shown[0] ?? null, shown[1] ?? null];

  return (
    <button
      type="button"
      onClick={onExpand}
      className={`w-full h-full flex items-center justify-center cursor-pointer focus:outline-none transition-colors group ${
        isHovered ? 'bg-white/[0.04]' : 'hover:bg-white/[0.04]'
      }`}
      title={ariaLabel}
      aria-label={ariaLabel}
    >
      <div className="relative flex flex-col items-center">
        {waitingTask && (
          <PulseDot
            className="absolute -top-[14px] w-2 h-2 rounded-full bg-amber-400"
            active={active}
          />
        )}
        {/* One vertical bar per account shown on the pill */}
        <div className="flex items-end justify-center gap-[7px]">
          {meters.map((a, i) => renderMeter(a, a?.id ?? `empty-${i}`))}
        </div>
      </div>
    </button>
  );
});
