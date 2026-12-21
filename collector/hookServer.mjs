import fs from 'node:fs/promises';
import http from 'node:http';
import path from 'node:path';

const STALE_TASK_MS = 5 * 60 * 1000; // 5 minutes without updates => expire
const IDLE_GRACE_MS = 12 * 1000; // keep finished task visible for 12s
const NON_BLOCKING_NOTIFICATION_MS = 12 * 1000; // idle/info notifications are transient
// A permission prompt or a question blocks the agent until the user answers, so it stays
// visible longer than a stale running task. The next hook event (or transcript update) replaces it.
const BLOCKED_TASK_MS = 10 * 60 * 1000;
const NOTIFICATION_RACE_GUARD_MS = 2500;
const TRANSCRIPT_READ_CAP_BYTES = 65_536;
const RESOLVING_EVENTS = new Set([
  'PostToolUse',
  'PostToolUseFailure',
  'PermissionDenied',
  'Stop',
  'StopFailure',
  'Interrupt',
  'SessionEnd',
  'UserPromptSubmit',
  'PreInvocation',
]);

/**
 * Short Portuguese title for a Claude Code `Notification` hook, plus whether the agent is blocked
 * on the user. Claude sends English text that already names itself ("Claude is waiting for your
 * input", "Claude needs your permission to use Bash"), so the raw message read "Claude: Claude is
 * waiting..." on the island.
 */
export function classifyNotification(payload = {}) {
  const type = String(payload.notification_type ?? payload.notificationType ?? '');
  const message = String(payload.message ?? '').trim();

  const tool = message.match(/permission to use\s+([^\s.,!?]+)/i)?.[1];
  if (type === 'permission_prompt' || /permission/i.test(message)) {
    return { title: tool ? `Permissão para usar ${tool}` : 'Aguardando sua aprovação', blocking: true };
  }
  if (type === 'idle_prompt' || /waiting for your input/i.test(message)) {
    return { title: 'Aguardando sua resposta', blocking: false };
  }
  if (type === 'elicitation_dialog' || /needs your input|question/i.test(message)) {
    return { title: 'Tem uma pergunta para você', blocking: true };
  }
  if (type === 'auth_success' || /auth|logged in|login/i.test(message)) {
    return { title: 'Login concluído', blocking: false };
  }
  if (/attention/i.test(message)) return { title: 'Precisa da sua atenção', blocking: false };

  // Unknown text: drop the self-reference ("Claude Code ...") and keep the rest.
  const stripped = message.replace(/^(claude( code)?|antigravity|agy)\s*[:,-]?\s*/i, '').trim();
  if (!stripped) return { title: 'Precisa da sua atenção', blocking: false };
  return { title: stripped.charAt(0).toUpperCase() + stripped.slice(1), blocking: false };
}

export function describeNotification(payload = {}) {
  return classifyNotification(payload).title;
}

// Antigravity's Stop payload says why the turn ended (hooks.md, `terminationReason`).
const STOP_OUTCOMES = {
  ERROR: { outcome: 'error', title: 'Turno falhou' },
  USER_CANCELED: { outcome: 'canceled', title: 'Turno cancelado' },
  MAX_INVOCATIONS: { outcome: 'limit', title: 'Limite de passos atingido' },
  MAX_FORCED_INVOCATIONS: { outcome: 'limit', title: 'Limite de passos atingido' },
  MAX_TOKEN_BUDGET_EXCEEDED: { outcome: 'limit', title: 'Orçamento de tokens esgotado' },
};

/**
 * How a turn ended. Claude's Stop carries no reason and means a normal finish. Antigravity's
 * `terminationReason` tells errors, cancels and limits apart from a normal finish (NO_TOOL_CALL,
 * TERMINAL_STEP_TYPE, ...). A session that ends while the task still runs was cut short.
 */
export function describeStop(event, payload = {}, wasActive = false) {
  // Codex fires Interrupt when the user stops a running turn (its Stop says nothing of why).
  if (event === 'Interrupt') return { outcome: 'canceled', title: 'Turno interrompido' };
  if (event === 'StopFailure') return STOP_OUTCOMES.ERROR;
  const reason = String(payload.terminationReason ?? '').toUpperCase();
  if (STOP_OUTCOMES[reason]) return STOP_OUTCOMES[reason];
  if (typeof payload.error === 'string' && payload.error.trim()) return STOP_OUTCOMES.ERROR;
  if (event === 'SessionEnd' && wasActive) return { outcome: 'canceled', title: 'Sessão encerrada' };
  return { outcome: 'done', title: 'Turno concluído' };
}

function extractUserContentText(content) {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content
    .map((item) => {
      if (typeof item === 'string') return item;
      if (item && typeof item === 'object') {
        if (typeof item.text === 'string') return item.text;
        if (typeof item.content === 'string') return item.content;
      }
      return '';
    })
    .join('\n');
}

/**
 * Inspect newly appended JSONL transcript lines for a signal that a blocked/waiting
 * turn was answered, denied, interrupted, or completed even if a hook was missed.
 */
export function classifyTranscriptProgress(text) {
  if (typeof text !== 'string' || !text.trim()) return null;
  let signal = null;
  for (const rawLine of text.split('\n')) {
    const line = rawLine.trim();
    if (!line.startsWith('{')) continue;
    let obj;
    try {
      obj = JSON.parse(line);
    } catch {
      continue;
    }
    if (!obj || typeof obj !== 'object') continue;

    if (obj.type === 'user') {
      const contentText = extractUserContentText(obj.message?.content);
      if (/\[Request interrupted by user/i.test(contentText)) {
        signal = 'canceled';
      } else {
        signal = 'running';
      }
    } else if (obj.type === 'assistant' && obj.message?.stop_reason === 'end_turn') {
      signal = 'done';
    } else if (obj.type === 'event_msg' && obj.payload && typeof obj.payload === 'object') {
      const pt = obj.payload.type;
      if (pt === 'turn_aborted') signal = 'canceled';
      else if (pt === 'task_complete') signal = 'done';
      else if (pt === 'user_message') signal = 'running';
    } else if (obj.type === 'response_item' && obj.payload && typeof obj.payload === 'object') {
      const pt = obj.payload.type;
      if (
        pt === 'function_call_output' ||
        pt === 'custom_tool_call_output' ||
        (pt === 'message' && obj.payload.role === 'user')
      ) {
        signal = 'running';
      }
    }
  }
  return signal;
}

const PRODUCTS = new Set(['claude', 'antigravity', 'codex']);

/**
 * Hook tasks, keyed by account: two accounts of one product (two Claude config folders) are
 * tracked apart. `provider` on a task is the product; `accountId` says which account.
 */
export class HookTaskTracker {
  constructor(onChange) {
    this.tasks = new Map();
    this.lastHookEventAt = new Map();
    this.onChange = onChange;
  }

  hasRecentHook(accountId, windowMs = 10 * 60 * 1000, now = Date.now()) {
    const last = this.lastHookEventAt.get(accountId);
    if (!last) return false;
    return now - last < windowMs;
  }

  getLastActivityMs(accountId) {
    let maxMs = this.lastHookEventAt.get(accountId) || 0;
    for (const task of this.tasks.values()) {
      if (task.accountId !== accountId || !task.updatedAt) continue;
      const t = Date.parse(task.updatedAt);
      if (Number.isFinite(t) && t > maxMs) maxMs = t;
    }
    return maxMs;
  }

  async _primeTranscriptOffset(taskId, waitingAt, transcriptPath) {
    try {
      const stat = await fs.stat(transcriptPath);
      const current = this.tasks.get(taskId);
      if (
        current &&
        current.status === 'waiting' &&
        current._waitingAt === waitingAt &&
        current._transcriptPath === transcriptPath &&
        current._transcriptOffset == null
      ) {
        current._transcriptOffset = stat.size;
      }
    } catch {
      // File may not exist or be unreadable yet; reconcileWaitingTasks will retry.
    }
  }

  ingest(message) {
    const provider = PRODUCTS.has(message?.provider) ? message.provider : 'claude';
    const accountId =
      typeof message?.account === 'string' && /^[a-z0-9-]{1,48}$/.test(message.account) ? message.account : provider;
    const event = String(message?.event || message?.payload?.hook_event_name || 'unknown');
    const payload = message?.payload && typeof message.payload === 'object' ? message.payload : {};

    const now = Date.now();
    this.lastHookEventAt.set(accountId, now);

    const explicitSessionId = payload.session_id ?? payload.conversation_id ?? payload.conversationId;
    const hasExplicitSessionId = Boolean(explicitSessionId);
    const cwd = typeof payload.cwd === 'string' && payload.cwd ? payload.cwd : undefined;
    const sessionId = String(explicitSessionId ?? cwd ?? 'default');
    const taskId = `hook-${accountId}-${sessionId}`;
    const nowIso = new Date(now).toISOString();
    const project = cwd ? path.basename(cwd) : undefined;
    // Claude sends snake_case; Antigravity sends camelCase (toolCall.name, modelName).
    const toolName = payload.tool_name ?? payload.toolName ?? payload.toolCall?.name ?? undefined;
    const model = payload.model ?? payload.modelName ?? undefined;
    const isNotificationEvent = event === 'Notification' || event === 'PermissionRequest';

    // When a real session event arrives, clear any orphaned fallback task for the same account.
    if (hasExplicitSessionId && !isNotificationEvent) {
      const defaultFallbackId = `hook-${accountId}-default`;
      for (const [id, task] of this.tasks.entries()) {
        if (task.accountId !== accountId || !task._isFallbackSession || id === taskId) continue;
        if (id === defaultFallbackId || (cwd && task._cwd === cwd)) {
          this.tasks.delete(id);
        }
      }
    }

    const existing = this.tasks.get(taskId);
    const commonMeta = {
      _lastEvent: event,
      _lastEventAt: now,
      _cwd: cwd ?? existing?._cwd,
      _isFallbackSession: !hasExplicitSessionId,
    };

    if (event === 'Stop' || event === 'StopFailure' || event === 'SessionEnd' || event === 'Interrupt') {
      if (existing) {
        const { outcome, title } = describeStop(
          event,
          payload,
          existing.status === 'running' || existing.status === 'waiting'
        );
        this.tasks.set(taskId, {
          ...existing,
          status: 'idle',
          toolName: undefined,
          blocking: undefined,
          title,
          outcome,
          updatedAt: nowIso,
          _expireAt: now + IDLE_GRACE_MS,
          _waitingAt: undefined,
          _transcriptPath: undefined,
          _transcriptOffset: undefined,
          ...commonMeta,
        });
      }
    } else if (event === 'PostToolUseFailure') {
      if (payload.is_interrupt === true) {
        if (existing) {
          this.tasks.set(taskId, {
            ...existing,
            status: 'idle',
            toolName: undefined,
            blocking: undefined,
            title: 'Turno interrompido',
            outcome: 'canceled',
            updatedAt: nowIso,
            _expireAt: now + IDLE_GRACE_MS,
            _waitingAt: undefined,
            _transcriptPath: undefined,
            _transcriptOffset: undefined,
            ...commonMeta,
          });
        }
      } else {
        this.tasks.set(taskId, {
          id: taskId,
          provider,
          accountId,
          title: 'Pensando próximo passo...',
          toolName: toolName ?? existing?.toolName,
          project: project ?? existing?.project,
          model: model ?? existing?.model,
          status: 'running',
          blocking: undefined,
          outcome: undefined,
          startedAt: existing?.startedAt ?? nowIso,
          updatedAt: nowIso,
          source: 'hook',
          _expireAt: now + STALE_TASK_MS,
          _waitingAt: undefined,
          _transcriptPath: undefined,
          _transcriptOffset: undefined,
          ...commonMeta,
        });
      }
    } else if (event === 'PermissionDenied') {
      this.tasks.set(taskId, {
        id: taskId,
        provider,
        accountId,
        title: 'Pensando próximo passo...',
        toolName: undefined,
        project: project ?? existing?.project,
        model: model ?? existing?.model,
        status: 'running',
        blocking: undefined,
        outcome: undefined,
        startedAt: existing?.startedAt ?? nowIso,
        updatedAt: nowIso,
        source: 'hook',
        _expireAt: now + STALE_TASK_MS,
        _waitingAt: undefined,
        _transcriptPath: undefined,
        _transcriptOffset: undefined,
        ...commonMeta,
      });
    } else if (event === 'PreToolUse') {
      const title = toolName ? `Executando ${toolName}` : 'Executando ferramenta';
      this.tasks.set(taskId, {
        id: taskId,
        provider,
        accountId,
        title,
        toolName,
        project: project ?? existing?.project,
        model: model ?? existing?.model,
        status: 'running',
        blocking: undefined,
        outcome: undefined,
        startedAt: existing?.startedAt ?? nowIso,
        updatedAt: nowIso,
        source: 'hook',
        _expireAt: now + STALE_TASK_MS,
        _waitingAt: undefined,
        _transcriptPath: undefined,
        _transcriptOffset: undefined,
        ...commonMeta,
      });
    } else if (event === 'PostToolUse') {
      this.tasks.set(taskId, {
        id: taskId,
        provider,
        accountId,
        title: 'Pensando próximo passo...',
        toolName: toolName ?? existing?.toolName,
        project: project ?? existing?.project,
        model: model ?? existing?.model,
        status: 'running',
        blocking: undefined,
        outcome: undefined,
        startedAt: existing?.startedAt ?? nowIso,
        updatedAt: nowIso,
        source: 'hook',
        _expireAt: now + STALE_TASK_MS,
        _waitingAt: undefined,
        _transcriptPath: undefined,
        _transcriptOffset: undefined,
        ...commonMeta,
      });
    } else if (
      event === 'UserPromptSubmit' ||
      event === 'PreInvocation' ||
      event === 'SessionStart' ||
      event === 'Notification' ||
      event === 'PermissionRequest'
    ) {
      // Antigravity's PreInvocation runs before every model call of the turn; only the first is the prompt.
      // Codex's PermissionRequest is its approval prompt: the turn is blocked on the user.
      const notification =
        event === 'Notification'
          ? classifyNotification(payload)
          : event === 'PermissionRequest'
            ? { title: toolName ? `Permissão para usar ${toolName}` : 'Aguardando sua aprovação', blocking: true }
            : null;

      // Guard against Claude Code's async Notification arriving after the state has moved on.
      if (event === 'Notification' && notification) {
        if (!notification.blocking) {
          if (existing?.status === 'running') {
            this.prune();
            if (this.onChange) this.onChange({ provider, accountId, event });
            return;
          }
          if (existing?.status === 'waiting' && existing.blocking) {
            this.prune();
            if (this.onChange) this.onChange({ provider, accountId, event });
            return;
          }
        } else if (
          existing &&
          RESOLVING_EVENTS.has(existing._lastEvent) &&
          now - (existing._lastEventAt ?? 0) < NOTIFICATION_RACE_GUARD_MS
        ) {
          this.prune();
          if (this.onChange) this.onChange({ provider, accountId, event });
          return;
        }
      }

      const title = notification
        ? notification.title
        : event === 'SessionStart'
          ? 'Sessão iniciada'
          : event === 'PreInvocation' && Number(payload.invocationNum) > 0
            ? 'Pensando próximo passo...'
            : 'Processando prompt...';
      const transcriptPath =
        notification?.blocking && typeof payload.transcript_path === 'string' && payload.transcript_path
          ? payload.transcript_path
          : undefined;
      this.tasks.set(taskId, {
        id: taskId,
        provider,
        accountId,
        title,
        toolName: undefined,
        blocking: notification ? Boolean(notification.blocking) : undefined,
        outcome: undefined,
        project: project ?? existing?.project,
        model: model ?? existing?.model,
        status: notification ? 'waiting' : 'running',
        startedAt: existing?.startedAt ?? nowIso,
        updatedAt: nowIso,
        source: 'hook',
        _expireAt:
          now +
          (notification
            ? notification.blocking
              ? BLOCKED_TASK_MS
              : NON_BLOCKING_NOTIFICATION_MS
            : STALE_TASK_MS),
        _waitingAt: notification ? now : undefined,
        _transcriptPath: transcriptPath,
        _transcriptOffset: undefined,
        ...commonMeta,
      });
      if (transcriptPath) {
        void this._primeTranscriptOffset(taskId, now, transcriptPath);
      }
    }

    this.prune();
    if (this.onChange) this.onChange({ provider, accountId, event });
  }

  /**
   * Safety-net check for blocking waiting tasks: inspects bytes appended to `transcript_path`
   * after the notification arrived so missed Esc/denial/resume hooks still clear the prompt.
   */
  async reconcileWaitingTasks() {
    let changed = false;
    const candidates = [];
    for (const [taskId, task] of this.tasks.entries()) {
      if (task.status === 'waiting' && task.blocking && task._transcriptPath) {
        candidates.push({
          taskId,
          waitingAt: task._waitingAt,
          transcriptPath: task._transcriptPath,
          offset: task._transcriptOffset,
        });
      }
    }

    for (const candidate of candidates) {
      let stat;
      try {
        stat = await fs.stat(candidate.transcriptPath);
      } catch {
        continue;
      }

      const currentBefore = this.tasks.get(candidate.taskId);
      if (
        !currentBefore ||
        currentBefore.status !== 'waiting' ||
        currentBefore._waitingAt !== candidate.waitingAt
      ) {
        continue;
      }

      if (candidate.offset == null) {
        currentBefore._transcriptOffset = stat.size;
        continue;
      }

      if (stat.size <= candidate.offset) {
        continue;
      }

      const readLen = Math.min(stat.size - candidate.offset, TRANSCRIPT_READ_CAP_BYTES);
      const start = Math.max(candidate.offset, stat.size - TRANSCRIPT_READ_CAP_BYTES);
      let appended = '';
      try {
        const fh = await fs.open(candidate.transcriptPath, 'r');
        try {
          const buf = Buffer.alloc(readLen);
          const { bytesRead } = await fh.read(buf, 0, readLen, start);
          appended = buf.subarray(0, bytesRead).toString('utf8');
        } finally {
          await fh.close();
        }
      } catch {
        continue;
      }

      const current = this.tasks.get(candidate.taskId);
      if (!current || current.status !== 'waiting' || current._waitingAt !== candidate.waitingAt) {
        continue;
      }

      current._transcriptOffset = stat.size;
      const signal = classifyTranscriptProgress(appended);
      if (!signal) continue;

      const now = Date.now();
      const nowIso = new Date(now).toISOString();
      if (signal === 'canceled') {
        this.tasks.set(candidate.taskId, {
          ...current,
          status: 'idle',
          outcome: 'canceled',
          title: 'Turno interrompido',
          toolName: undefined,
          blocking: undefined,
          updatedAt: nowIso,
          _expireAt: now + IDLE_GRACE_MS,
          _waitingAt: undefined,
          _transcriptPath: undefined,
          _transcriptOffset: undefined,
          _lastEvent: 'TranscriptCanceled',
          _lastEventAt: now,
        });
        changed = true;
      } else if (signal === 'done') {
        this.tasks.set(candidate.taskId, {
          ...current,
          status: 'idle',
          outcome: 'done',
          title: 'Turno concluído',
          toolName: undefined,
          blocking: undefined,
          updatedAt: nowIso,
          _expireAt: now + IDLE_GRACE_MS,
          _waitingAt: undefined,
          _transcriptPath: undefined,
          _transcriptOffset: undefined,
          _lastEvent: 'TranscriptDone',
          _lastEventAt: now,
        });
        changed = true;
      } else if (signal === 'running') {
        this.tasks.set(candidate.taskId, {
          ...current,
          status: 'running',
          outcome: undefined,
          title: 'Pensando próximo passo...',
          blocking: undefined,
          updatedAt: nowIso,
          _expireAt: now + STALE_TASK_MS,
          _waitingAt: undefined,
          _transcriptPath: undefined,
          _transcriptOffset: undefined,
          _lastEvent: 'TranscriptRunning',
          _lastEventAt: now,
        });
        changed = true;
      }
    }

    if (changed) this.prune();
    return changed;
  }

  prune() {
    const now = Date.now();
    let changed = false;
    for (const [id, task] of this.tasks.entries()) {
      if (task._expireAt && task._expireAt <= now) {
        this.tasks.delete(id);
        changed = true;
      }
    }
    return changed;
  }

  getActiveTasks() {
    this.prune();
    return Array.from(this.tasks.values()).map((task) => {
      const clean = {};
      for (const [key, value] of Object.entries(task)) {
        if (!key.startsWith('_') && value !== undefined) {
          clean[key] = value;
        }
      }
      return clean;
    });
  }
}

export function startHookServer({ port = 47822, tracker, retryMs = 3000, onStatusChange } = {}) {
  let stopped = false;
  let retryTimer = null;
  let activeServer = null;
  let resolvedInitial = false;

  const stop = () => {
    stopped = true;
    if (retryTimer) {
      clearTimeout(retryTimer);
      retryTimer = null;
    }
    if (activeServer) {
      try {
        activeServer.close();
      } catch {
        // ignore
      }
      activeServer = null;
    }
  };

  return new Promise((resolve) => {
    const createHttpServer = () =>
      http.createServer((req, res) => {
        if (req.method === 'GET' && req.url === '/health') {
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ ok: true }));
          return;
        }

        if (req.method === 'POST' && req.url === '/event') {
          let body = '';
          req.on('data', (chunk) => {
            body += chunk;
            if (body.length > 256_000) req.destroy();
          });
          req.on('end', () => {
            try {
              const parsed = JSON.parse(body || '{}');
              tracker.ingest(parsed);
              res.writeHead(200, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: true }));
            } catch {
              res.writeHead(400, { 'Content-Type': 'application/json' });
              res.end(JSON.stringify({ ok: false }));
            }
          });
          return;
        }

        res.writeHead(404);
        res.end();
      });

    const attemptListen = () => {
      if (stopped) return;
      const server = createHttpServer();

      server.on('error', () => {
        try {
          server.close();
        } catch {
          // ignore
        }
        if (!resolvedInitial) {
          resolvedInitial = true;
          resolve({ server: null, online: false, port, stop });
        }
        if (!stopped && !retryTimer) {
          retryTimer = setTimeout(() => {
            retryTimer = null;
            attemptListen();
          }, retryMs);
          if (typeof retryTimer.unref === 'function') retryTimer.unref();
        }
      });

      server.listen(port, '127.0.0.1', () => {
        if (stopped) {
          server.close();
          return;
        }
        activeServer = server;
        if (!resolvedInitial) {
          resolvedInitial = true;
          resolve({ server, online: true, port, stop });
        } else if (typeof onStatusChange === 'function') {
          onStatusChange(true, server);
        }
      });
    };

    attemptListen();
  });
}
