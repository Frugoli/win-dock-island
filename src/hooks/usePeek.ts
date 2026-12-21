import { useEffect, useRef, useState } from 'react';
import type { ProviderId, ProviderSnapshot, QuotaWindow, TelemetrySnapshot } from '../types/telemetry';
import { accountColor, PRODUCT_NAMES, taskAccount, taskColor } from '../utils/accounts.ts';

export type PeekEventKind = 'task-finished' | 'limit-warning' | 'notification';
export type PeekSeverity = 'info' | 'warning' | 'danger';

export interface PeekEvent {
  id: string;
  kind: PeekEventKind;
  taskId?: string;
  provider: ProviderId;
  accountId: string;
  /** The account's name, shown colored on the banner's second line. */
  accountLabel: string;
  /** The account's color. */
  color: string;
  /** Full sentence for screen readers, account included. */
  message: string;
  /** What happened, without the provider name (the banner shows the provider apart). */
  title: string;
  /** Context line: project or quota window. */
  subtitle?: string;
  severity: PeekSeverity;
  timestamp: number;
}

const LIMIT_WARNING_THRESHOLD = 80;
const LIMIT_DANGER_THRESHOLD = 95;

export function providerDisplayName(provider: ProviderId): string {
  return PRODUCT_NAMES[provider] ?? provider;
}

function collectProviderWindows(providerSnap: ProviderSnapshot | null | undefined): QuotaWindow[] {
  if (!providerSnap) return [];
  const out: QuotaWindow[] = [];
  if (providerSnap.sessionLimit) out.push(providerSnap.sessionLimit);
  if (providerSnap.weeklyLimit) out.push(providerSnap.weeklyLimit);
  if (Array.isArray(providerSnap.extraBuckets)) {
    out.push(...providerSnap.extraBuckets);
  }
  return out;
}

/**
 * Pure detector comparing the previous and current telemetry snapshots to decide
 * whether the side-panel handle should peek.
 *
 * Triggers on:
 *  - Task finishing (`running` -> `idle`), except turns the user canceled
 *  - Limit crossing 80% (`< 80` -> `>= 80`, with `>= 95` marked `danger`)
 *  - Notification arriving (task entering or updating `waiting` state)
 *
 * When multiple events happen in the same snapshot diff, returns only the most recent one.
 */
export function detectPeekEvent(
  prev: TelemetrySnapshot | null,
  next: TelemetrySnapshot | null,
  nowMs = Date.now()
): PeekEvent | null {
  if (!prev || !next) return null;

  const candidates: Array<{ sortTs: number; event: PeekEvent }> = [];

  // 1. Task finished: running -> idle. A turn the user canceled needs no banner; one that failed
  // or hit a limit must not read as done.
  const prevRunningById = new Map(
    (prev.tasks ?? [])
      .filter((t) => t.status === 'running')
      .map((t) => [t.id, t])
  );
  for (const task of next.tasks ?? []) {
    if (task.status !== 'idle' || !prevRunningById.has(task.id)) continue;
    if (task.outcome === 'canceled') continue;
    const ts = Date.parse(task.updatedAt) || nowMs;
    const account = taskAccount(next, task);
    const label = account?.label ?? providerDisplayName(task.provider);
    const suffix = task.project ? ` · ${task.project}` : '';
    const { title, verb, severity } =
      task.outcome === 'error'
        ? { title: 'Tarefa falhou', verb: 'falhou', severity: 'danger' as const }
        : task.outcome === 'limit'
          ? { title: task.title || 'Limite atingido', verb: 'parou no limite', severity: 'warning' as const }
          : { title: 'Tarefa concluída', verb: 'terminou', severity: 'info' as const };
    candidates.push({
      sortTs: ts,
      event: {
        id: `finish:${task.id}:${task.updatedAt}`,
        kind: 'task-finished',
        provider: task.provider,
        accountId: account?.id ?? task.accountId ?? task.provider,
        accountLabel: label,
        color: taskColor(next, task),
        message: `${label} ${verb}${suffix}`,
        title,
        subtitle: task.project,
        severity,
        timestamp: ts,
      },
    });
  }

  // 2. Notification arrived: task entered `waiting` or updated while `waiting`
  const prevById = new Map((prev.tasks ?? []).map((t) => [t.id, t]));
  for (const task of next.tasks ?? []) {
    if (task.status !== 'waiting') continue;
    const prevTask = prevById.get(task.id);
    const isNewNotification =
      !prevTask ||
      prevTask.status !== 'waiting' ||
      prevTask.updatedAt !== task.updatedAt ||
      prevTask.title !== task.title;
    if (isNewNotification) {
      const account = taskAccount(next, task);
      const label = account?.label ?? providerDisplayName(task.provider);
      const ts = Date.parse(task.updatedAt) || nowMs;
      const title = task.title || 'Precisa da sua atenção';
      const suffix = task.project ? ` · ${task.project}` : '';
      candidates.push({
        sortTs: ts,
        event: {
          id: `notif:${task.id}:${task.updatedAt}`,
          kind: 'notification',
          taskId: task.id,
          provider: task.provider,
          accountId: account?.id ?? task.accountId ?? task.provider,
          accountLabel: label,
          color: taskColor(next, task),
          message: `${label}: ${title}${suffix}`,
          title,
          subtitle: task.project,
          severity: 'warning',
          timestamp: ts,
        },
      });
    }
  }

  // 3. Usage limit crossed 80%, per account (an account added just now has no previous value)
  const prevAccounts = new Map((prev.accounts ?? []).map((a) => [a.id, a]));
  const snapTs = Date.parse(next.timestamp) || nowMs;
  for (const nextProv of next.accounts ?? []) {
    const prevProv = prevAccounts.get(nextProv.id);
    if (!prevProv) continue;
    const prevWindows = new Map(collectProviderWindows(prevProv).map((w) => [w.id, w]));
    for (const nextWin of collectProviderWindows(nextProv)) {
      const prevWin = prevWindows.get(nextWin.id);
      if (!prevWin) continue;
      if (
        prevWin.usedPercent < LIMIT_WARNING_THRESHOLD &&
        nextWin.usedPercent >= LIMIT_WARNING_THRESHOLD
      ) {
        const label = nextProv.label;
        const pct = Math.round(nextWin.usedPercent);
        candidates.push({
          sortTs: snapTs,
          event: {
            id: `limit:${nextProv.id}:${nextWin.id}:${pct}`,
            kind: 'limit-warning',
            provider: nextProv.provider,
            accountId: nextProv.id,
            accountLabel: label,
            color: accountColor(nextProv),
            message: `Limite ${label} ${pct}%`,
            title: `Limite em ${pct}%`,
            subtitle: nextWin.label,
            severity: nextWin.usedPercent >= LIMIT_DANGER_THRESHOLD ? 'danger' : 'warning',
            timestamp: snapTs,
          },
        });
      }
    }
  }

  if (candidates.length === 0) return null;

  // Pick the most recent event (last in stable sort on tie)
  candidates.sort((a, b) => a.sortTs - b.sortTs);
  return candidates[candidates.length - 1].event;
}

export interface UsePeekOptions {
  expanded: boolean;
  isHovered: boolean;
  durationMs?: number;
}

export function usePeek(
  snapshot: TelemetrySnapshot | null,
  { expanded, isHovered, durationMs = 3500 }: UsePeekOptions
): PeekEvent | null {
  const prevSnapshotRef = useRef<TelemetrySnapshot | null>(null);
  const dismissTimerRef = useRef<number | null>(null);
  const [activePeek, setActivePeek] = useState<PeekEvent | null>(null);

  const clearDismissTimer = () => {
    if (dismissTimerRef.current != null) {
      window.clearTimeout(dismissTimerRef.current);
      dismissTimerRef.current = null;
    }
  };

  useEffect(() => {
    const prev = prevSnapshotRef.current;
    prevSnapshotRef.current = snapshot;

    if (expanded) {
      clearDismissTimer();
      setActivePeek(null);
      return;
    }

    const detected = detectPeekEvent(prev, snapshot);
    if (detected) {
      setActivePeek(detected);
      return;
    }

    setActivePeek((current) => {
      if (current?.kind === 'notification' && current.taskId) {
        const stillWaiting = (snapshot?.tasks ?? []).some(
          (t) => t.id === current.taskId && t.status === 'waiting'
        );
        if (!stillWaiting) return null;
      }
      return current;
    });
  }, [snapshot, expanded]);

  // Never peek while expanded
  useEffect(() => {
    if (expanded) {
      clearDismissTimer();
      setActivePeek(null);
    }
  }, [expanded]);

  // Auto-dismiss after durationMs unless hovered
  useEffect(() => {
    clearDismissTimer();
    if (!activePeek || expanded || isHovered) {
      return;
    }
    dismissTimerRef.current = window.setTimeout(() => {
      dismissTimerRef.current = null;
      setActivePeek(null);
    }, durationMs);
    return clearDismissTimer;
  }, [activePeek, expanded, isHovered, durationMs]);

  return expanded ? null : activePeek;
}
