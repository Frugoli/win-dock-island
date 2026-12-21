import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
  classifyNotification,
  classifyTranscriptProgress,
  describeNotification,
  describeStop,
  HookTaskTracker,
} from '../hookServer.mjs';
import { compactPayload, parseHookInput } from '../hook-notify.mjs';

test('describeNotification: Claude messages lose the self-reference', () => {
  assert.equal(
    describeNotification({ message: 'Claude is waiting for your input', notification_type: 'idle_prompt' }),
    'Aguardando sua resposta'
  );
  assert.equal(describeNotification({ message: 'Claude is waiting for your input' }), 'Aguardando sua resposta');
  assert.equal(
    describeNotification({ message: 'Claude needs your permission to use Bash', notification_type: 'permission_prompt' }),
    'Permissão para usar Bash'
  );
  assert.equal(describeNotification({ notification_type: 'permission_prompt' }), 'Aguardando sua aprovação');
  assert.equal(describeNotification({ notification_type: 'elicitation_dialog', message: 'Claude Code needs your input' }), 'Tem uma pergunta para você');
  assert.equal(describeNotification({ message: 'Claude Code needs your attention' }), 'Precisa da sua atenção');
  assert.equal(describeNotification({ message: 'Claude Code: something new happened' }), 'Something new happened');
  assert.equal(describeNotification({}), 'Precisa da sua atenção');
});

test('HookTaskTracker: Notification sets a clean waiting title', () => {
  const tracker = new HookTaskTracker();
  tracker.ingest({
    provider: 'claude',
    event: 'Notification',
    payload: { session_id: 's1', cwd: '/home/x/proj', message: 'Claude needs your permission to use Edit' },
  });
  const [task] = tracker.getActiveTasks();
  assert.equal(task.status, 'waiting');
  assert.equal(task.title, 'Permissão para usar Edit');
  assert.equal(task.project, 'proj');
});

test('classifyNotification: permission prompts and questions block the agent, idle prompts do not', () => {
  assert.equal(classifyNotification({ notification_type: 'permission_prompt' }).blocking, true);
  assert.equal(classifyNotification({ message: 'Claude needs your permission to use Bash' }).blocking, true);
  assert.equal(classifyNotification({ notification_type: 'elicitation_dialog' }).blocking, true);
  assert.equal(classifyNotification({ notification_type: 'idle_prompt' }).blocking, false);
  assert.equal(classifyNotification({}).blocking, false);
});

test('describeStop: Antigravity termination reasons are not all a normal finish', () => {
  assert.deepEqual(describeStop('Stop', {}), { outcome: 'done', title: 'Turno concluído' });
  assert.deepEqual(describeStop('Stop', { terminationReason: 'NO_TOOL_CALL' }), { outcome: 'done', title: 'Turno concluído' });
  assert.equal(describeStop('Stop', { terminationReason: 'TERMINAL_STEP_TYPE' }).outcome, 'done');
  assert.equal(describeStop('Stop', { terminationReason: 'ERROR', error: 'boom' }).outcome, 'error');
  assert.equal(describeStop('Stop', { terminationReason: 'USER_CANCELED' }).outcome, 'canceled');
  assert.equal(describeStop('Stop', { terminationReason: 'MAX_INVOCATIONS' }).outcome, 'limit');
  assert.equal(describeStop('Stop', { terminationReason: 'MAX_FORCED_INVOCATIONS' }).outcome, 'limit');
  assert.equal(describeStop('Stop', { terminationReason: 'MAX_TOKEN_BUDGET_EXCEEDED' }).outcome, 'limit');
  // Unknown reason but an error message: still an error.
  assert.equal(describeStop('Stop', { terminationReason: 'SOMETHING_NEW', error: 'quota' }).outcome, 'error');
  assert.equal(describeStop('Stop', { error: '' }).outcome, 'done');
  // Claude: SessionEnd while the turn still runs was cut short; after a Stop it is a plain end.
  assert.equal(describeStop('SessionEnd', { reason: 'prompt_input_exit' }, true).outcome, 'canceled');
  assert.equal(describeStop('SessionEnd', { reason: 'prompt_input_exit' }, false).outcome, 'done');
});

test('HookTaskTracker: agy Stop keeps the termination outcome on the idle task', () => {
  const tracker = new HookTaskTracker();
  const payload = { conversationId: 'c1', cwd: '/home/x/proj' };
  tracker.ingest({ provider: 'antigravity', event: 'PreInvocation', payload: { ...payload, invocationNum: 0 } });
  tracker.ingest({ provider: 'antigravity', event: 'Stop', payload: { ...payload, terminationReason: 'USER_CANCELED' } });
  const [task] = tracker.getActiveTasks();
  assert.equal(task.status, 'idle');
  assert.equal(task.outcome, 'canceled');
  assert.equal(task.title, 'Turno cancelado');

  // The next turn starts clean.
  tracker.ingest({ provider: 'antigravity', event: 'PreInvocation', payload: { ...payload, invocationNum: 0 } });
  const [next] = tracker.getActiveTasks();
  assert.equal(next.status, 'running');
  assert.equal(next.outcome, undefined);
});

test('HookTaskTracker: a permission prompt outlives the 5-minute stale window', () => {
  const tracker = new HookTaskTracker();
  const realNow = Date.now;
  const t0 = realNow();
  try {
    Date.now = () => t0;
    tracker.ingest({
      provider: 'claude',
      event: 'Notification',
      payload: { session_id: 'blocked', message: 'Claude needs your permission to use Bash' },
    });
    tracker.ingest({
      provider: 'claude',
      event: 'Notification',
      payload: { session_id: 'idle', message: 'Claude is waiting for your input' },
    });
    Date.now = () => t0 + 6 * 60 * 1000;
    const ids = tracker.getActiveTasks().map((t) => t.id);
    assert.deepEqual(ids, ['hook-claude-blocked']);
  } finally {
    Date.now = realNow;
  }
});

test('HookTaskTracker: Codex PermissionRequest waits on the user and Interrupt is a cancel', () => {
  const tracker = new HookTaskTracker(() => {});
  const send = (event, payload = {}) =>
    tracker.ingest({ provider: 'codex', account: 'codex', event, payload: { session_id: 'cx1', cwd: '/home/t/dev/api', ...payload } });

  send('UserPromptSubmit');
  assert.equal(tracker.getActiveTasks()[0].status, 'running');
  send('PermissionRequest', { tool_name: 'Bash' });
  let [task] = tracker.getActiveTasks();
  assert.equal(task.status, 'waiting');
  assert.equal(task.title, 'Permissão para usar Bash');
  assert.equal(task.provider, 'codex');
  assert.equal(task.accountId, 'codex');
  send('PostToolUse', { tool_name: 'Bash' });
  assert.equal(tracker.getActiveTasks()[0].status, 'running');
  send('Interrupt');
  [task] = tracker.getActiveTasks();
  assert.equal(task.status, 'idle');
  assert.equal(task.outcome, 'canceled');
});

test('HookTaskTracker: two accounts of one product are tracked apart', () => {
  const tracker = new HookTaskTracker(() => {});
  tracker.ingest({ provider: 'claude', account: 'claude', event: 'UserPromptSubmit', payload: { session_id: 's' } });
  tracker.ingest({ provider: 'claude', account: 'claude-trabalho', event: 'UserPromptSubmit', payload: { session_id: 's' } });
  // Hooks from before accounts existed (no account) belong to the default account.
  tracker.ingest({ provider: 'claude', event: 'Stop', payload: { session_id: 's' } });
  const byAccount = Object.fromEntries(tracker.getActiveTasks().map((t) => [t.accountId, t.status]));
  assert.deepEqual(byAccount, { claude: 'idle', 'claude-trabalho': 'running' });
  assert.equal(tracker.hasRecentHook('claude-trabalho'), true);
  assert.equal(tracker.hasRecentHook('codex'), false);
  // Junk account ids fall back to the product.
  tracker.ingest({ provider: 'codex', account: '../../etc', event: 'UserPromptSubmit', payload: { session_id: 'z' } });
  assert.ok(tracker.getActiveTasks().some((t) => t.accountId === 'codex'));
});

test('HookTaskTracker: non-blocking notifications set blocking=false and expire after 12s', () => {
  const tracker = new HookTaskTracker();
  const realNow = Date.now;
  const t0 = realNow();
  try {
    Date.now = () => t0;
    tracker.ingest({
      provider: 'claude',
      event: 'Notification',
      payload: { session_id: 'idle1', notification_type: 'idle_prompt', message: 'Claude is waiting for your input' },
    });
    tracker.ingest({
      provider: 'claude',
      event: 'Notification',
      payload: { session_id: 'auth1', notification_type: 'auth_success', message: 'Logged in' },
    });
    tracker.ingest({
      provider: 'claude',
      event: 'Notification',
      payload: { session_id: 'perm1', notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' },
    });
    const byId = Object.fromEntries(tracker.getActiveTasks().map((t) => [t.id, t]));
    assert.equal(byId['hook-claude-idle1'].blocking, false);
    assert.equal(byId['hook-claude-auth1'].blocking, false);
    assert.equal(byId['hook-claude-perm1'].blocking, true);

    // At +13s non-blocking notifications are gone; blocking prompt stays.
    Date.now = () => t0 + 13_000;
    assert.deepEqual(tracker.getActiveTasks().map((t) => t.id), ['hook-claude-perm1']);
  } finally {
    Date.now = realNow;
  }
});

test('HookTaskTracker: PostToolUseFailure, PermissionDenied, StopFailure and SessionEnd clear waiting', () => {
  const tracker = new HookTaskTracker();
  const send = (sessionId, event, payload = {}) =>
    tracker.ingest({ provider: 'claude', event, payload: { session_id: sessionId, ...payload } });
  const get = (sessionId) => tracker.getActiveTasks().find((t) => t.id === `hook-claude-${sessionId}`);

  // PostToolUseFailure with is_interrupt: true -> idle/canceled
  send('f1', 'Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
  assert.equal(get('f1').status, 'waiting');
  send('f1', 'PostToolUseFailure', { tool_name: 'Bash', is_interrupt: true });
  let task = get('f1');
  assert.equal(task.status, 'idle');
  assert.equal(task.outcome, 'canceled');
  assert.equal(task.blocking, undefined);

  // PostToolUseFailure without interrupt -> running
  send('f2', 'Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
  send('f2', 'PostToolUseFailure', { tool_name: 'Bash', is_interrupt: false });
  task = get('f2');
  assert.equal(task.status, 'running');
  assert.equal(task.blocking, undefined);

  // PermissionDenied -> running
  send('f3', 'Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Write' });
  send('f3', 'PermissionDenied', { tool_name: 'Write' });
  task = get('f3');
  assert.equal(task.status, 'running');
  assert.equal(task.blocking, undefined);

  // StopFailure -> idle/error
  send('f4', 'Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
  send('f4', 'StopFailure', { error: 'API overloaded' });
  task = get('f4');
  assert.equal(task.status, 'idle');
  assert.equal(task.outcome, 'error');
  assert.equal(task.blocking, undefined);

  // SessionEnd while waiting -> idle/canceled
  send('f5', 'Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
  send('f5', 'SessionEnd', { reason: 'prompt_input_exit' });
  task = get('f5');
  assert.equal(task.status, 'idle');
  assert.equal(task.outcome, 'canceled');
  assert.equal(task.title, 'Sessão encerrada');
  assert.equal(task.blocking, undefined);
});

test('HookTaskTracker: async Notification race guards ignore stale notifications', () => {
  const tracker = new HookTaskTracker();
  const realNow = Date.now;
  let now = realNow();
  try {
    Date.now = () => now;
    const send = (event, payload = {}) =>
      tracker.ingest({ provider: 'claude', event, payload: { session_id: 'r1', ...payload } });

    // Late permission_prompt right after PostToolUse is ignored.
    send('PostToolUse', { tool_name: 'Bash' });
    now += 500;
    send('Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
    assert.equal(tracker.getActiveTasks()[0].status, 'running');

    // Late permission_prompt right after Stop is ignored.
    now += 500;
    send('Stop');
    now += 1000;
    send('Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
    assert.equal(tracker.getActiveTasks()[0].status, 'idle');

    // Late permission_prompt right after PostToolUseFailure is ignored.
    now += 3000;
    send('PostToolUseFailure', { tool_name: 'Bash', is_interrupt: false });
    now += 800;
    send('Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
    assert.equal(tracker.getActiveTasks()[0].status, 'running');

    // After the 2.5s window, a real permission_prompt is accepted.
    now += 3000;
    send('Notification', { notification_type: 'permission_prompt', message: 'Claude needs your permission to use Bash' });
    assert.equal(tracker.getActiveTasks()[0].status, 'waiting');
    assert.equal(tracker.getActiveTasks()[0].blocking, true);

    // Non-blocking idle_prompt does not downgrade an active blocking prompt.
    send('Notification', { notification_type: 'idle_prompt', message: 'Claude is waiting for your input' });
    assert.equal(tracker.getActiveTasks()[0].status, 'waiting');
    assert.equal(tracker.getActiveTasks()[0].blocking, true);

    // Non-blocking idle_prompt does not overwrite a running task.
    now += 1000;
    send('UserPromptSubmit');
    send('Notification', { notification_type: 'idle_prompt', message: 'Claude is waiting for your input' });
    assert.equal(tracker.getActiveTasks()[0].status, 'running');
  } finally {
    Date.now = realNow;
  }
});

test('HookTaskTracker: reconcileWaitingTasks clears waiting from appended transcript lines', async () => {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), 'island-reconcile-'));
  try {
    const transcriptPath = path.join(dir, 'session.jsonl');
    await fs.writeFile(transcriptPath, JSON.stringify({ type: 'assistant', message: { stop_reason: 'tool_use' } }) + '\n');

    const tracker = new HookTaskTracker();
    const wait = () =>
      tracker.ingest({
        provider: 'claude',
        event: 'Notification',
        payload: {
          session_id: 't1',
          transcript_path: transcriptPath,
          notification_type: 'permission_prompt',
          message: 'Claude needs your permission to use Bash',
        },
      });

    // 1. Prime offset and ensure no change when file unchanged or assistant tool_use appended.
    wait();
    assert.equal(await tracker.reconcileWaitingTasks(), false);
    await fs.appendFile(transcriptPath, JSON.stringify({ type: 'assistant', message: { stop_reason: 'tool_use' } }) + '\n');
    assert.equal(await tracker.reconcileWaitingTasks(), false);
    assert.equal(tracker.getActiveTasks()[0].status, 'waiting');

    // 2. Claude [Request interrupted by user] -> idle/canceled.
    await fs.appendFile(
      transcriptPath,
      JSON.stringify({ type: 'user', message: { content: '[Request interrupted by user for tool use]' } }) + '\n'
    );
    assert.equal(await tracker.reconcileWaitingTasks(), true);
    let [task] = tracker.getActiveTasks();
    assert.equal(task.status, 'idle');
    assert.equal(task.outcome, 'canceled');
    assert.equal(task.blocking, undefined);

    // 3. Claude user tool_result -> running.
    wait();
    // Ensure async offset priming settles.
    await new Promise((r) => setTimeout(r, 20));
    await fs.appendFile(
      transcriptPath,
      JSON.stringify({ type: 'user', message: { content: [{ type: 'tool_result', content: 'ok' }] } }) + '\n'
    );
    assert.equal(await tracker.reconcileWaitingTasks(), true);
    [task] = tracker.getActiveTasks();
    assert.equal(task.status, 'running');
    assert.equal(task.blocking, undefined);

    // 4. Codex turn_aborted -> idle/canceled.
    wait();
    await new Promise((r) => setTimeout(r, 20));
    await fs.appendFile(transcriptPath, JSON.stringify({ type: 'event_msg', payload: { type: 'turn_aborted' } }) + '\n');
    assert.equal(await tracker.reconcileWaitingTasks(), true);
    [task] = tracker.getActiveTasks();
    assert.equal(task.status, 'idle');
    assert.equal(task.outcome, 'canceled');

    // 5. Codex function_call_output -> running.
    wait();
    await new Promise((r) => setTimeout(r, 20));
    await fs.appendFile(
      transcriptPath,
      JSON.stringify({ type: 'response_item', payload: { type: 'function_call_output', output: 'done' } }) + '\n'
    );
    assert.equal(await tracker.reconcileWaitingTasks(), true);
    assert.equal(tracker.getActiveTasks()[0].status, 'running');

    // 6. Codex task_complete -> idle/done.
    wait();
    await new Promise((r) => setTimeout(r, 20));
    await fs.appendFile(transcriptPath, JSON.stringify({ type: 'event_msg', payload: { type: 'task_complete' } }) + '\n');
    assert.equal(await tracker.reconcileWaitingTasks(), true);
    [task] = tracker.getActiveTasks();
    assert.equal(task.status, 'idle');
    assert.equal(task.outcome, 'done');

    // 7. Claude assistant end_turn -> idle/done.
    wait();
    await new Promise((r) => setTimeout(r, 20));
    await fs.appendFile(transcriptPath, JSON.stringify({ type: 'assistant', message: { stop_reason: 'end_turn' } }) + '\n');
    assert.equal(await tracker.reconcileWaitingTasks(), true);
    [task] = tracker.getActiveTasks();
    assert.equal(task.status, 'idle');
    assert.equal(task.outcome, 'done');

    // Internal _ fields are never leaked.
    assert.ok(Object.keys(task).every((k) => !k.startsWith('_')));

    assert.equal(classifyTranscriptProgress(JSON.stringify({ type: 'progress', data: {} })), null);
  } finally {
    await fs.rm(dir, { recursive: true, force: true });
  }
});

test('hook-notify: compactPayload and parseHookInput strip huge blobs and salvage session_id', () => {
  const big = 'x'.repeat(400_000);
  const compacted = compactPayload({
    session_id: 's-big',
    hook_event_name: 'PostToolUse',
    cwd: '/home/u/proj',
    transcript_path: '/home/u/.claude/s.jsonl',
    tool_name: 'Read',
    tool_input: { content: big },
    tool_response: { stdout: big },
    toolCall: { name: 'Bash', args: { cmd: big } },
    message: 'm'.repeat(900),
    error: 'e'.repeat(600),
    reason: 'r'.repeat(300),
    is_interrupt: true,
    invocationNum: 2,
  });
  assert.equal(compacted.session_id, 's-big');
  assert.equal(compacted.tool_name, 'Read');
  assert.deepEqual(compacted.toolCall, { name: 'Bash' });
  assert.equal(compacted.tool_input, undefined);
  assert.equal(compacted.tool_response, undefined);
  assert.equal(compacted.message.length, 500);
  assert.equal(compacted.error.length, 300);
  assert.equal(compacted.reason.length, 120);
  assert.equal(compacted.is_interrupt, true);
  assert.equal(compacted.invocationNum, 2);

  // Truncated JSON still salvages session_id and key fields.
  const truncated = `{"session_id":"salvaged-1","hook_event_name":"PostToolUseFailure","is_interrupt":true,"cwd":"/tmp/app","tool_response":"${big}`;
  const salvaged = parseHookInput(truncated);
  assert.equal(salvaged.session_id, 'salvaged-1');
  assert.equal(salvaged.hook_event_name, 'PostToolUseFailure');
  assert.equal(salvaged.is_interrupt, true);
  assert.equal(salvaged.cwd, '/tmp/app');
  assert.equal(salvaged.tool_response, undefined);
});
