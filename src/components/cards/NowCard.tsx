import React from 'react';
import { Activity, Bell, ShieldQuestion } from 'lucide-react';
import { AccountSnapshot, RunningTask } from '../../types/telemetry';
import { formatRelativeActivity, shortWaitingLabel } from '../../utils/formatters';
import { accountColor } from '../../utils/accounts';
import { ProductIcon } from '../ProductIcon';
import { Equalizer } from '../Equalizer';
import { useSteppedOpacity } from '../../hooks/useSteppedTicker';
import { Card } from './Card';

interface NowCardProps {
  accounts: AccountSnapshot[];
  tasks: RunningTask[];
  lastActivityAt?: Record<string, string>;
  nowMs: number;
  active?: boolean;
}

const ownedBy = (account: AccountSnapshot) => (t: RunningTask) => (t.accountId ?? t.provider) === account.id;

/**
 * Per account: the task waiting on the user (a permission prompt or a question) wins over a
 * running one, because the agent is blocked until the user acts and the peek banner is gone.
 */
function accountState(tasks: RunningTask[], account: AccountSnapshot) {
  const mine = tasks.filter(ownedBy(account));
  const waiting = mine.find((t) => t.status === 'waiting' && t.blocking !== false) ?? null;
  const running = mine.some((t) => t.status === 'running');
  return { waiting, running };
}

function stateKey(accounts: AccountSnapshot[], tasks: RunningTask[]): string {
  return accounts
    .map((a) => {
      const { waiting, running } = accountState(tasks, a);
      const state = waiting ? `w:${waiting.title}:${waiting.project ?? ''}` : running ? 'r' : '-';
      return `${a.id}:${a.label}:${a.tone}:${state}`;
    })
    .join('|');
}

export const NowCard: React.FC<NowCardProps> = React.memo(({ accounts, tasks, lastActivityAt, nowMs, active = true }) => {
  const rows = accounts.map((account) => ({ account, ...accountState(tasks, account) }));
  const hasWaiting = rows.some((r) => r.waiting != null);
  const waitOpacity = useSteppedOpacity(active && hasWaiting, 4);

  const summary =
    rows.length === 0
      ? 'nenhuma conta'
      : rows
          .map(({ account, waiting, running }) => {
            if (waiting) return `${account.label} aguardando: ${waiting.title}`;
            if (running) return `${account.label} rodando`;
            return `${account.label} ${formatRelativeActivity(lastActivityAt?.[account.id], nowMs)}`;
          })
          .join(', ');

  return (
    <Card
      ariaLabel={`Agora: ${summary}`}
      className="h-full"
      icon={<Activity className="w-[14px] h-[14px] text-zinc-400" />}
      title="Agora"
    >
      <div className="flex flex-col justify-center gap-2.5 flex-1 min-w-0">
        {rows.length === 0 && <span className="text-[11px] text-zinc-500">Nenhuma conta para acompanhar</span>}
        {rows.map(({ account, waiting, running: isRunning }) => {
          const color = accountColor(account);
          const relText = formatRelativeActivity(lastActivityAt?.[account.id], nowMs);
          const WaitIcon = waiting && /permiss|aprova/i.test(waiting.title) ? ShieldQuestion : Bell;

          return (
            <div key={account.id} className="flex items-center justify-between gap-2 min-w-0">
              <span className="flex items-center gap-1.5 min-w-0" title={`${account.label} · ${account.home}`}>
                <ProductIcon product={account.provider} color={color} size={13} />
                <span className="text-[11.5px] font-semibold text-zinc-100 truncate">{account.label}</span>
              </span>

              {waiting ? (
                <span
                  className="inline-flex items-center gap-1 min-w-0 text-[11px] text-amber-300 font-medium"
                  title={waiting.project ? `${waiting.title} · ${waiting.project}` : waiting.title}
                >
                  <WaitIcon
                    className="w-3 h-3 shrink-0"
                    style={{ opacity: waitOpacity }}
                    strokeWidth={2.4}
                  />
                  <span className="truncate">{shortWaitingLabel(waiting.title)}</span>
                </span>
              ) : isRunning ? (
                <span className="inline-flex items-center gap-1.5 text-[11px] text-zinc-200 font-medium shrink-0">
                  <Equalizer color={color} active={active} />
                  rodando
                </span>
              ) : (
                <span className="text-[11px] text-zinc-400 tabular-nums shrink-0">{relText}</span>
              )}
            </div>
          );
        })}
      </div>
    </Card>
  );
}, (prev, next) => {
  if ((prev.active ?? true) !== (next.active ?? true)) return false;
  if (Math.floor(prev.nowMs / 10_000) !== Math.floor(next.nowMs / 10_000)) return false;
  for (const a of next.accounts) {
    if (prev.lastActivityAt?.[a.id] !== next.lastActivityAt?.[a.id]) return false;
  }
  return stateKey(prev.accounts, prev.tasks) === stateKey(next.accounts, next.tasks);
});
