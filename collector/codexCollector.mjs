/**
 * OpenAI Codex CLI collector, one instance per Codex home (`CODEX_HOME`, default ~/.codex).
 *
 * Codex writes each session to `sessions/YYYY/MM/DD/rollout-<start>-<uuid>.jsonl`. Every model
 * response appends an `event_msg` of type `token_count` carrying the account's `rate_limits`
 * (5h and weekly windows, plan). Those lines are the only source read here: no network, and
 * `auth.json` is never opened. The limits are therefore as fresh as Codex's last response.
 */
import fs from 'node:fs/promises';
import path from 'node:path';

const ACTIVE_WINDOW_MS = 90 * 1000; // rollout written in the last 90s => session likely running
const SCAN_DAY_DIRS = 14; // sessions are filed by start date; older day folders are not walked
const TAIL_BYTES = 256 * 1024;
const HEAD_BYTES = 64 * 1024;
const ROLLOUT_RE = /^rollout-.*?([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\.jsonl$/i;

export function createCodexCollectorState() {
  // path -> { mtimeMs, size, rateLimits, observedAtMs, model, cwd }
  return { files: new Map() };
}

function clampPercent(value) {
  const num = Number(value);
  if (!Number.isFinite(num)) return 0;
  return Math.max(0, Math.min(100, Math.round(num * 10) / 10));
}

function windowLabel(minutes) {
  if (!Number.isFinite(minutes) || minutes <= 0) return 'Janela';
  if (minutes % (24 * 60) === 0) return `Janela (${minutes / (24 * 60)}d)`;
  if (minutes % 60 === 0) return `Janela (${minutes / 60}h)`;
  return `Janela (${minutes}min)`;
}

export function formatCodexPlanLabel(planType) {
  if (typeof planType !== 'string' || !planType.trim()) return undefined;
  const p = planType.trim().toLowerCase();
  return p.charAt(0).toUpperCase() + p.slice(1);
}

export function formatCodexModelName(modelId) {
  if (!modelId || typeof modelId !== 'string') return 'Codex';
  return modelId
    .replace(/^gpt-/i, 'GPT-')
    .split('-')
    .map((part, i) => (i === 0 ? part : part.charAt(0).toUpperCase() + part.slice(1)))
    .join(' ')
    .replace(/^GPT /, 'GPT-');
}

/**
 * `rate_limits` of a `token_count` event -> quota windows. A window whose reset time has passed
 * since Codex reported it has rolled over: nothing is used in the new one yet.
 */
export function parseCodexRateLimits(rateLimits, nowMs = Date.now()) {
  if (!rateLimits || typeof rateLimits !== 'object') return null;
  const windows = [];
  for (const key of ['primary', 'secondary']) {
    const w = rateLimits[key];
    if (!w || typeof w !== 'object') continue;
    const minutes = Number(w.window_minutes);
    const resetsMs = Number(w.resets_at) * 1000;
    let usedPercent = clampPercent(w.used_percent);
    let resetsAt = Number.isFinite(resetsMs) && resetsMs > 0 ? new Date(resetsMs).toISOString() : null;
    const rolledOver = resetsAt != null && resetsMs <= nowMs;
    if (rolledOver) {
      usedPercent = 0;
      resetsAt = null;
    }
    const kind = minutes > 0 && minutes <= 6 * 60 ? 'session' : minutes >= 6 * 24 * 60 ? 'weekly' : 'other';
    windows.push({
      id: `codex-${key}`,
      label: kind === 'session' ? 'Sessão (5h)' : kind === 'weekly' ? 'Semanal (7d)' : windowLabel(minutes),
      usedPercent,
      remainingPercent: clampPercent(100 - usedPercent),
      resetsAt,
      isUnused: rolledOver || (usedPercent === 0 && !resetsAt),
      kind,
    });
  }
  if (windows.length === 0) return null;
  const strip = (w) => {
    if (!w) return null;
    const { kind, ...rest } = w;
    return rest;
  };
  const session = windows.find((w) => w.kind === 'session') ?? null;
  const weekly = windows.find((w) => w.kind === 'weekly') ?? null;
  return {
    planLabel: formatCodexPlanLabel(rateLimits.plan_type),
    sessionLimit: strip(session),
    weeklyLimit: strip(weekly),
    extraBuckets: windows.filter((w) => w !== session && w !== weekly).map(strip),
    limitReached: Boolean(rateLimits.rate_limit_reached_type),
  };
}

async function readSlice(filePath, start, length) {
  const fh = await fs.open(filePath, 'r');
  try {
    const buf = Buffer.alloc(length);
    const { bytesRead } = await fh.read(buf, 0, length, start);
    return buf.subarray(0, bytesRead).toString('utf8');
  } finally {
    await fh.close();
  }
}

/** Latest rate limits, model and working folder of one rollout file (tail + head reads). */
export async function readRolloutSummary(filePath, size) {
  let rateLimits = null;
  let observedAtMs = 0;
  let model = null;
  let cwd = null;

  try {
    const tailStart = Math.max(0, size - TAIL_BYTES);
    const lines = (await readSlice(filePath, tailStart, Math.min(size, TAIL_BYTES))).split('\n');
    if (tailStart > 0) lines.shift(); // first line is cut mid-way
    for (let i = lines.length - 1; i >= 0 && (!rateLimits || !model); i--) {
      const line = lines[i].trim();
      if (!line.startsWith('{')) continue;
      const isCount = !rateLimits && line.includes('"rate_limits"');
      const isContext = !model && (line.includes('"turn_context"') || line.includes('"token_usage_record"'));
      if (!isCount && !isContext) continue;
      let obj;
      try {
        obj = JSON.parse(line);
      } catch {
        continue;
      }
      const p = obj?.payload;
      if (isCount && p?.type === 'token_count' && p.rate_limits) {
        rateLimits = p.rate_limits;
        observedAtMs = Date.parse(obj.timestamp) || 0;
      }
      if (isContext && typeof p?.model === 'string') {
        model = p.model;
        if (!cwd && typeof p.cwd === 'string') cwd = p.cwd;
      }
    }

    if (!cwd) {
      const head = await readSlice(filePath, 0, Math.min(size, HEAD_BYTES));
      const first = head.split('\n')[0];
      try {
        const meta = JSON.parse(first);
        if (typeof meta?.payload?.cwd === 'string') cwd = meta.payload.cwd;
      } catch {
        cwd = head.match(/"cwd":"((?:[^"\\]|\\.)*)"/)?.[1] ?? null;
      }
    }
  } catch {
    // unreadable or rotated mid-read: keep what was found
  }
  return { rateLimits, observedAtMs, model, cwd };
}

async function readDirNames(dir) {
  try {
    return (await fs.readdir(dir, { withFileTypes: true }))
      .filter((e) => e.isDirectory())
      .map((e) => e.name)
      .sort()
      .reverse();
  } catch {
    return [];
  }
}

/** Rollout files of the newest `SCAN_DAY_DIRS` day folders, with their stats. */
export async function listRecentRollouts(sessionsDir, maxDayDirs = SCAN_DAY_DIRS) {
  const out = [];
  let dayDirs = 0;
  for (const y of await readDirNames(sessionsDir)) {
    for (const m of await readDirNames(path.join(sessionsDir, y))) {
      for (const d of await readDirNames(path.join(sessionsDir, y, m))) {
        if (dayDirs >= maxDayDirs) return out;
        dayDirs++;
        const dir = path.join(sessionsDir, y, m, d);
        let entries = [];
        try {
          entries = await fs.readdir(dir, { withFileTypes: true });
        } catch {
          continue;
        }
        for (const e of entries) {
          if (!e.isFile() || !e.name.endsWith('.jsonl')) continue;
          const filePath = path.join(dir, e.name);
          try {
            out.push({ filePath, name: e.name, stat: await fs.stat(filePath) });
          } catch {
            // vanished
          }
        }
      }
    }
  }
  return out;
}

async function summaryCached(state, item) {
  const cached = state.files.get(item.filePath);
  if (cached && cached.mtimeMs === item.stat.mtimeMs && cached.size === item.stat.size) return cached;
  const summary = await readRolloutSummary(item.filePath, item.stat.size);
  const entry = { mtimeMs: item.stat.mtimeMs, size: item.stat.size, ...summary };
  state.files.set(item.filePath, entry);
  return entry;
}

export async function collectCodexSnapshot({
  codexHome,
  state = createCodexCollectorState(),
  nowFn = Date.now,
} = {}) {
  const now = nowFn();
  const rollouts = (await listRecentRollouts(path.join(codexHome, 'sessions'))).sort(
    (a, b) => b.stat.mtimeMs - a.stat.mtimeMs
  );

  const seen = new Set(rollouts.map((r) => r.filePath));
  for (const p of state.files.keys()) if (!seen.has(p)) state.files.delete(p);

  // Newest rollout that reported limits (a session that just started may not have yet).
  let limits = null;
  let observedAtMs = 0;
  let activeModel = null;
  for (const item of rollouts.slice(0, 6)) {
    const s = await summaryCached(state, item);
    if (!activeModel && s.model) activeModel = formatCodexModelName(s.model);
    if (s.rateLimits) {
      limits = parseCodexRateLimits(s.rateLimits, now);
      observedAtMs = s.observedAtMs || item.stat.mtimeMs;
      break;
    }
  }

  const transcriptTasks = [];
  for (const item of rollouts) {
    if (now - item.stat.mtimeMs > ACTIVE_WINDOW_MS) break; // sorted newest first
    const s = await summaryCached(state, item);
    const sessionId = item.name.match(ROLLOUT_RE)?.[1] ?? item.name.replace(/\.jsonl$/, '');
    transcriptTasks.push({
      id: `codex-rollout-${sessionId}`,
      provider: 'codex',
      title: 'Sessão Codex ativa',
      project: s.cwd ? path.basename(s.cwd) : undefined,
      model: s.model ? formatCodexModelName(s.model) : undefined,
      status: 'running',
      startedAt: new Date(item.stat.birthtimeMs || item.stat.mtimeMs).toISOString(),
      updatedAt: new Date(item.stat.mtimeMs).toISOString(),
      source: 'transcript',
    });
  }

  const hasQuota = Boolean(limits && (limits.sessionLimit || limits.weeklyLimit));
  let status = 'offline';
  let statusMessage = 'Nenhuma sessão do Codex nesta pasta ainda';
  if (hasQuota) {
    status = 'connected';
    statusMessage = limits.limitReached ? 'Limite do Codex atingido' : 'Limites da última resposta do Codex';
  } else if (rollouts.length > 0) {
    status = 'partial';
    statusMessage = 'Sessões encontradas, ainda sem dados de limite';
  }

  return {
    snapshot: {
      provider: 'codex',
      name: 'Codex',
      status,
      statusMessage,
      planLabel: limits?.planLabel,
      sessionLimit: limits?.sessionLimit ?? null,
      weeklyLimit: limits?.weeklyLimit ?? null,
      extraBuckets: limits?.extraBuckets ?? [],
      extraCredits: null,
      models: [],
      activeModel,
      limitsObservedAt: observedAtMs ? new Date(observedAtMs).toISOString() : null,
      lastUpdatedAt: new Date(now).toISOString(),
      sourceLabel: hasQuota ? 'sessions/*.jsonl' : 'Não encontrado',
    },
    transcriptTasks,
    latestTranscriptMtimeMs: rollouts[0]?.stat.mtimeMs ?? 0,
  };
}
