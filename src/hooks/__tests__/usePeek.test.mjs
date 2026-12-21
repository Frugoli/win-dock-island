import test from 'node:test';
import assert from 'node:assert/strict';
import { detectPeekEvent } from '../usePeek.ts';

function makeSnapshot({
  claudeSessionPct = 40,
  agySessionPct = 30,
  workSessionPct = 10,
  tasks = [],
  timestamp = '2026-12-18T00:00:00.000Z',
} = {}) {
  const account = (id, provider, label, tone, pct, windowId) => ({
    id,
    provider,
    name: label,
    label,
    home: `~/.${id}`,
    custom: false,
    tone,
    status: 'connected',
    sessionLimit: {
      id: windowId,
      label: 'Sessão (5h)',
      usedPercent: pct,
      remainingPercent: 100 - pct,
      resetsAt: '2026-12-18T05:00:00.000Z',
    },
    weeklyLimit: null,
    extraBuckets: [],
    models: [],
    lastUpdatedAt: timestamp,
  });
  return {
    timestamp,
    environment: 'wsl2',
    hookServerOnline: true,
    accounts: [
      account('claude', 'claude', 'Claude', 0, claudeSessionPct, 'five_hour'),
      account('antigravity', 'antigravity', 'Antigravity', 0, agySessionPct, 'five_hour_quota'),
      account('claude-trabalho', 'claude', 'Trabalho', 1, workSessionPct, 'five_hour'),
    ],
    tasks,
  };
}

test('detectPeekEvent: returns null on initial load or when nothing changed', () => {
  const s1 = makeSnapshot();
  assert.equal(detectPeekEvent(null, s1), null);
  assert.equal(detectPeekEvent(s1, makeSnapshot()), null);
});

test('detectPeekEvent: detects task finished (running -> idle)', () => {
  const prev = makeSnapshot({
    tasks: [
      {
        id: 'hook-claude-s1',
        provider: 'claude',
        title: 'Executando Bash',
        project: 'win-dynamic-island',
        status: 'running',
        startedAt: '2026-12-18T00:00:00.000Z',
        updatedAt: '2026-12-18T00:00:10.000Z',
        source: 'hook',
      },
    ],
  });
  const next = makeSnapshot({
    tasks: [
      {
        id: 'hook-claude-s1',
        provider: 'claude',
        title: 'Turno concluído',
        project: 'win-dynamic-island',
        status: 'idle',
        startedAt: '2026-12-18T00:00:00.000Z',
        updatedAt: '2026-12-18T00:00:20.000Z',
        source: 'hook',
      },
    ],
  });

  const ev = detectPeekEvent(prev, next);
  assert.ok(ev);
  assert.equal(ev.kind, 'task-finished');
  assert.equal(ev.provider, 'claude');
  assert.equal(ev.message, 'Claude terminou · win-dynamic-island');
  assert.equal(ev.title, 'Tarefa concluída');
  assert.equal(ev.subtitle, 'win-dynamic-island');
  assert.equal(ev.severity, 'info');
});

test('detectPeekEvent: detects limit crossing 80% once and marks >=95% as danger', () => {
  const s78 = makeSnapshot({ claudeSessionPct: 78, timestamp: '2026-12-18T00:01:00.000Z' });
  const s82 = makeSnapshot({ claudeSessionPct: 82, timestamp: '2026-12-18T00:02:00.000Z' });
  const s85 = makeSnapshot({ claudeSessionPct: 85, timestamp: '2026-12-18T00:03:00.000Z' });

  const crossed = detectPeekEvent(s78, s82);
  assert.ok(crossed);
  assert.equal(crossed.kind, 'limit-warning');
  assert.equal(crossed.provider, 'claude');
  assert.equal(crossed.message, 'Limite Claude 82%');
  assert.equal(crossed.severity, 'warning');

  // Staying above 80% should NOT re-trigger
  assert.equal(detectPeekEvent(s82, s85), null);

  // Direct jump across 80% to 96% reports danger
  const s96 = makeSnapshot({ claudeSessionPct: 96, timestamp: '2026-12-18T00:04:00.000Z' });
  const danger = detectPeekEvent(s78, s96);
  assert.ok(danger);
  assert.equal(danger.severity, 'danger');
  assert.equal(danger.message, 'Limite Claude 96%');
});

test('detectPeekEvent: detects incoming Notification and picks most recent when multiple arrive together', () => {
  const prev = makeSnapshot({
    claudeSessionPct: 75,
    tasks: [
      {
        id: 'hook-claude-s1',
        provider: 'claude',
        title: 'Executando Edit',
        project: 'win-dynamic-island',
        status: 'running',
        startedAt: '2026-12-18T00:00:00.000Z',
        updatedAt: '2026-12-18T00:00:05.000Z',
        source: 'hook',
      },
    ],
    timestamp: '2026-12-18T00:00:05.000Z',
  });

  const next = makeSnapshot({
    claudeSessionPct: 81,
    tasks: [
      {
        id: 'hook-claude-s1',
        provider: 'claude',
        title: 'Turno concluído',
        project: 'win-dynamic-island',
        status: 'idle',
        startedAt: '2026-12-18T00:00:00.000Z',
        updatedAt: '2026-12-18T00:00:10.000Z',
        source: 'hook',
      },
      {
        id: 'hook-agy-n1',
        provider: 'antigravity',
        title: 'Aguardando aprovação',
        status: 'waiting',
        startedAt: '2026-12-18T00:00:15.000Z',
        updatedAt: '2026-12-18T00:00:15.000Z',
        source: 'hook',
      },
    ],
    timestamp: '2026-12-18T00:00:12.000Z',
  });

  // Notification has the newest timestamp (00:00:15 > 00:00:12 > 00:00:10)
  const ev = detectPeekEvent(prev, next);
  assert.ok(ev);
  assert.equal(ev.kind, 'notification');
  assert.equal(ev.taskId, 'hook-agy-n1');
  assert.equal(ev.provider, 'antigravity');
  assert.equal(ev.message, 'Antigravity: Aguardando aprovação');
  // The banner shows the provider apart, so the title never repeats it.
  assert.equal(ev.title, 'Aguardando aprovação');
});

test('detectPeekEvent: notification PeekEvent triggers for both blocking and non-blocking waiting tasks', () => {
  const prev = makeSnapshot();
  for (const blocking of [true, false]) {
    const next = makeSnapshot({
      tasks: [
        {
          id: `hook-claude-${blocking}`,
          provider: 'claude',
          title: blocking ? 'Permissão para usar Bash' : 'Aguardando sua resposta',
          status: 'waiting',
          blocking,
          startedAt: '2026-12-18T00:00:10.000Z',
          updatedAt: '2026-12-18T00:00:10.000Z',
          source: 'hook',
        },
      ],
    });
    const ev = detectPeekEvent(prev, next);
    assert.ok(ev);
    assert.equal(ev.kind, 'notification');
    assert.equal(ev.taskId, `hook-claude-${blocking}`);
  }
});

test('detectPeekEvent: canceled turns do not peek, failed and limited turns do not read as done', () => {
  const running = {
    id: 'hook-antigravity-c1',
    provider: 'antigravity',
    title: 'Executando run_command',
    project: 'proj',
    status: 'running',
    startedAt: '2026-12-18T00:00:00.000Z',
    updatedAt: '2026-12-18T00:00:10.000Z',
    source: 'hook',
  };
  const prev = makeSnapshot({ tasks: [running] });
  const stopped = (outcome, title) =>
    makeSnapshot({
      tasks: [{ ...running, status: 'idle', outcome, title, updatedAt: '2026-12-18T00:00:20.000Z' }],
    });

  assert.equal(detectPeekEvent(prev, stopped('canceled', 'Turno cancelado')), null);

  const failed = detectPeekEvent(prev, stopped('error', 'Turno falhou'));
  assert.equal(failed.kind, 'task-finished');
  assert.equal(failed.title, 'Tarefa falhou');
  assert.equal(failed.severity, 'danger');
  assert.equal(failed.message, 'Antigravity falhou · proj');

  const limited = detectPeekEvent(prev, stopped('limit', 'Limite de passos atingido'));
  assert.equal(limited.title, 'Limite de passos atingido');
  assert.equal(limited.severity, 'warning');

  const done = detectPeekEvent(prev, stopped('done', 'Turno concluído'));
  assert.equal(done.title, 'Tarefa concluída');
  assert.equal(done.severity, 'info');
});

test('detectPeekEvent: names the account and uses its shade, not just the product', () => {
  const task = (status, title) => ({
    id: 'hook-claude-trabalho-s1',
    provider: 'claude',
    accountId: 'claude-trabalho',
    title,
    status,
    startedAt: '2026-12-18T00:00:00.000Z',
    updatedAt: status === 'idle' ? '2026-12-18T00:00:20.000Z' : '2026-12-18T00:00:10.000Z',
    source: 'hook',
  });
  const ev = detectPeekEvent(
    makeSnapshot({ tasks: [task('running', 'Executando Bash')] }),
    makeSnapshot({ tasks: [task('idle', 'Turno concluído')] })
  );
  assert.equal(ev.accountId, 'claude-trabalho');
  assert.equal(ev.accountLabel, 'Trabalho');
  assert.equal(ev.color, '#a04c2c');
  assert.equal(ev.message, 'Trabalho terminou');

  // Limit crossings are per account: the second Claude account crossing 80% says so.
  const crossed = detectPeekEvent(makeSnapshot({ workSessionPct: 70 }), makeSnapshot({ workSessionPct: 85 }));
  assert.equal(crossed.accountId, 'claude-trabalho');
  assert.equal(crossed.id, 'limit:claude-trabalho:five_hour:85');
});
