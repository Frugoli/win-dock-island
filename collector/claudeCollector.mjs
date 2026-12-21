import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';

const OAUTH_USAGE_URL = 'https://api.anthropic.com/api/oauth/usage';
// Same endpoint/client Claude Code itself uses to renew its OAuth session
const OAUTH_TOKEN_URL = 'https://platform.claude.com/v1/oauth/token';
const OAUTH_CLIENT_ID = '9d1c250a-e61b-44d9-88ed-5944d1962f5e';
// Running Claude Code instances renew ~5 min before expiry; we only step in once the
// token is (almost) expired, i.e. when no Claude Code is around to do it.
const OAUTH_REFRESH_MARGIN_MS = 60 * 1000;
const DEFAULT_OAUTH_TTL_MS = 3 * 60 * 1000; // 3 minutes to avoid 429 rate-limits
const MIN_ERROR_BACKOFF_MS = 30 * 1000; // 30s -> 60s -> 120s -> pollInterval

function freshOAuthCache() {
  return {
    fetchedAt: 0,
    lastAttemptAt: 0,
    backoffUntil: 0,
    rateLimitedUntil: 0,
    consecutiveErrors: 0,
    data: null,
    error: null,
    planLabel: undefined,
  };
}

/**
 * Caches of one Claude account (one config folder): OAuth usage with its backoff, the stats file
 * and the model seen in each transcript. Each account gets its own, so one account's 429 backoff
 * or token never leaks into another's.
 */
export function createClaudeCollectorState() {
  return {
    oauth: freshOAuthCache(),
    stats: { filePath: '', mtimeMs: -1, size: -1, parsed: null },
    // path -> { mtimeMs, size, model }
    transcriptModels: new Map(),
  };
}

let defaultState = createClaudeCollectorState();

const ioStats = {
  transcriptReads: 0,
  statsReads: 0,
};

export function getClaudeDebugIoStats() {
  return { ...ioStats };
}

export function resetClaudeCollectorCache() {
  defaultState = createClaudeCollectorState();
  ioStats.transcriptReads = 0;
  ioStats.statsReads = 0;
}

function computeBackoffMs(consecutiveErrors, maxMs) {
  const cap = Math.max(MIN_ERROR_BACKOFF_MS, maxMs);
  return Math.min(cap, MIN_ERROR_BACKOFF_MS * Math.pow(2, Math.max(0, consecutiveErrors - 1)));
}

export function formatClaudeModelName(modelId) {
  if (!modelId) return 'Claude';
  const lower = String(modelId)
    .toLowerCase()
    .replace(/\[[^\]]+\]/g, '')
    .replace(/-\d{8}$/, '')
    .trim();

  // Family 5.x (ordered longest match first)
  if (lower.includes('fable-5-2') || lower.includes('fable-5.2')) return 'Fable 5.2';
  if (lower.includes('fable-5-1') || lower.includes('fable-5.1')) return 'Fable 5.1';
  if (lower.includes('fable-5')) return 'Fable 5';
  if (lower.includes('opus-5-5') || lower.includes('opus-5.5')) return 'Opus 5.5';
  if (lower.includes('opus-5')) return 'Opus 5';
  if (lower.includes('sonnet-5-5') || lower.includes('sonnet-5.5')) return 'Sonnet 5.5';
  if (lower.includes('sonnet-5')) return 'Sonnet 5';
  if (lower.includes('haiku-5-5') || lower.includes('haiku-5.5')) return 'Haiku 5.5';
  if (lower.includes('haiku-5')) return 'Haiku 5';

  // Family 4.x & 3.x (without "Claude " prefix for compact cards)
  if (lower.includes('opus-4-8') || lower.includes('opus-4.8')) return 'Opus 4.8';
  if (lower.includes('opus-4-7') || lower.includes('opus-4.7')) return 'Opus 4.7';
  if (lower.includes('opus-4-6') || lower.includes('opus-4.6')) return 'Opus 4.6';
  if (lower.includes('opus-4-5') || lower.includes('opus-4.5')) return 'Opus 4.5';
  if (lower.includes('opus-4-1') || lower.includes('opus-4.1')) return 'Opus 4.1';
  if (lower.includes('opus-4')) return 'Opus 4';
  if (lower.includes('sonnet-4-6') || lower.includes('sonnet-4.6')) return 'Sonnet 4.6';
  if (lower.includes('sonnet-4-5') || lower.includes('sonnet-4.5')) return 'Sonnet 4.5';
  if (lower.includes('sonnet-4')) return 'Sonnet 4';
  if (lower.includes('haiku-4-5') || lower.includes('haiku-4.5')) return 'Haiku 4.5';
  if (lower.includes('haiku-3-5') || lower.includes('3-5-haiku')) return 'Haiku 3.5';
  if (lower.includes('3-7-sonnet')) return 'Sonnet 3.7';
  if (lower.includes('3-5-sonnet')) return 'Sonnet 3.5';

  return lower
    .replace(/^claude-/, '')
    .replace(/-/g, ' ')
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

/**
 * Formats only the short plan badge label from the OAuth credentials block.
 * Never reads or returns tokens or any other sensitive credential fields.
 */
export function formatClaudePlanLabel(oauthBlock) {
  if (!oauthBlock || typeof oauthBlock !== 'object') return undefined;
  const tier = typeof oauthBlock.rateLimitTier === 'string' ? oauthBlock.rateLimitTier.toLowerCase() : '';
  if (tier.includes('max_20x')) return 'Max 20×';
  if (tier.includes('max_5x')) return 'Max 5×';
  const sub = typeof oauthBlock.subscriptionType === 'string' ? oauthBlock.subscriptionType.trim() : '';
  if (!sub) return undefined;
  return sub.charAt(0).toUpperCase() + sub.slice(1).toLowerCase();
}

function clampPercent(value) {
  const num = Number(value);
  if (!Number.isFinite(num)) return 0;
  return Math.max(0, Math.min(100, Math.round(num * 10) / 10));
}

function normalizeResetIso(value) {
  if (!value || typeof value !== 'string') return null;
  const d = new Date(value);
  if (Number.isNaN(d.getTime()) || d.getUTCFullYear() <= 1971) return null;
  return d.toISOString();
}

export function parseClaudeOAuthUsage(json) {
  if (!json || typeof json !== 'object') {
    return { sessionLimit: null, weeklyLimit: null, extraBuckets: [], extraCredits: null };
  }

  const toWindow = (id, label, raw, groupName) => {
    if (!raw || typeof raw !== 'object' || raw.utilization == null) return null;
    const used = clampPercent(raw.utilization);
    const resetsAt = normalizeResetIso(raw.resets_at ?? raw.resetsAt);
    return {
      id,
      label,
      usedPercent: used,
      remainingPercent: clampPercent(100 - used),
      resetsAt,
      isUnused: used === 0 && !resetsAt,
      groupName,
    };
  };

  const sessionLimit = toWindow('five_hour', 'Sessão (5h)', json.five_hour, 'Todos os modelos');
  const weeklyLimit = toWindow('seven_day', 'Semanal (7d)', json.seven_day, 'Todos os modelos');

  const extraBuckets = [];
  const opus = toWindow('seven_day_opus', 'Opus (7d)', json.seven_day_opus, 'Opus');
  const sonnet = toWindow('seven_day_sonnet', 'Sonnet (7d)', json.seven_day_sonnet, 'Sonnet');
  if (opus) extraBuckets.push(opus);
  if (sonnet) extraBuckets.push(sonnet);

  let extraCredits = null;
  if (json.extra_usage && typeof json.extra_usage === 'object') {
    extraCredits = {
      enabled: Boolean(json.extra_usage.is_enabled),
      used: json.extra_usage.used_credits ?? null,
      limit: json.extra_usage.monthly_limit ?? null,
      utilization: json.extra_usage.utilization ?? null,
    };
  }

  return { sessionLimit, weeklyLimit, extraBuckets, extraCredits };
}

export function parseClaudeStatsCache(json) {
  if (!json || typeof json !== 'object') {
    return { models: [], todayMessages: 0, todaySessions: 0 };
  }

  const models = [];
  const usageMap = json.modelUsage && typeof json.modelUsage === 'object' ? json.modelUsage : {};
  for (const [modelId, stats] of Object.entries(usageMap)) {
    if (!stats || typeof stats !== 'object') continue;
    const inputTokens = Number(stats.inputTokens ?? 0) || 0;
    const outputTokens = Number(stats.outputTokens ?? 0) || 0;
    const cacheReadTokens = Number(stats.cacheReadInputTokens ?? 0) || 0;
    const cacheCreationTokens = Number(stats.cacheCreationInputTokens ?? 0) || 0;
    const totalTokens = inputTokens + outputTokens + cacheReadTokens + cacheCreationTokens;
    models.push({
      provider: 'claude',
      modelId,
      displayName: formatClaudeModelName(modelId),
      inputTokens,
      outputTokens,
      cacheReadTokens,
      cacheCreationTokens,
      totalTokens,
      costUSD: typeof stats.costUSD === 'number' ? stats.costUSD : undefined,
    });
  }
  models.sort((a, b) => b.totalTokens - a.totalTokens);

  const todayStr = new Date().toISOString().slice(0, 10);
  let todayMessages = 0;
  let todaySessions = 0;
  if (Array.isArray(json.dailyActivity)) {
    const todayEntry = json.dailyActivity.find((d) => d?.date === todayStr);
    if (todayEntry) {
      todayMessages = Number(todayEntry.messageCount ?? 0) || 0;
      todaySessions = Number(todayEntry.sessionCount ?? 0) || 0;
    }
  }

  return { models, todayMessages, todaySessions };
}

async function readJsonSafe(filePath) {
  try {
    const raw = await fs.readFile(filePath, 'utf8');
    return JSON.parse(raw);
  } catch {
    return null;
  }
}

async function readClaudeStatsCached(statsPath, st = defaultState) {
  let stat;
  try {
    stat = await fs.stat(statsPath);
  } catch {
    if (st.stats.filePath === statsPath) {
      st.stats = { filePath: '', mtimeMs: -1, size: -1, parsed: null };
    }
    return null;
  }

  if (
    st.stats.filePath === statsPath &&
    st.stats.mtimeMs === stat.mtimeMs &&
    st.stats.size === stat.size
  ) {
    return st.stats.parsed;
  }

  ioStats.statsReads += 1;
  const parsed = await readJsonSafe(statsPath);
  st.stats = {
    filePath: statsPath,
    mtimeMs: stat.mtimeMs,
    size: stat.size,
    parsed,
  };
  return parsed;
}

export async function fetchClaudeOAuth(
  claudeDir,
  force = false,
  ttlMs = DEFAULT_OAUTH_TTL_MS,
  { fetchFn = fetch, nowFn = Date.now, state: st = defaultState } = {}
) {
  const now = nowFn();

  // P4: even manual refresh (`force`) respects active backoffUntil (especially 429)
  if (st.oauth.backoffUntil > now) {
    const remainingSec = Math.max(1, Math.ceil((st.oauth.backoffUntil - now) / 1000));
    const isRateLimit = st.oauth.rateLimitedUntil > now;
    const error =
      force || isRateLimit
        ? `Aguardando limite da API (${remainingSec}s)`
        : st.oauth.error;
    return {
      data: st.oauth.data,
      error,
      planLabel: st.oauth.planLabel,
      cached: true,
    };
  }

  if (!force && st.oauth.data && now - st.oauth.fetchedAt < ttlMs) {
    return {
      data: st.oauth.data,
      error: null,
      planLabel: st.oauth.planLabel,
      cached: true,
    };
  }

  st.oauth.lastAttemptAt = now;

  const credsPath = path.join(claudeDir, '.credentials.json');
  const creds = await readJsonSafe(credsPath);
  const oauthBlock = readOAuthBlock(creds);
  let accessToken = oauthBlock?.accessToken ?? null;

  if (!accessToken) {
    st.oauth.consecutiveErrors += 1;
    st.oauth.backoffUntil = now + computeBackoffMs(st.oauth.consecutiveErrors, ttlMs);
    st.oauth.planLabel = formatClaudePlanLabel(oauthBlock);
    st.oauth.error = `Credenciais OAuth não encontradas em ${path.join(claudeDir, '.credentials.json').replace(os.homedir(), '~')}`;
    return {
      data: null,
      error: st.oauth.error,
      planLabel: st.oauth.planLabel,
    };
  }

  const planLabel = formatClaudePlanLabel(oauthBlock);
  st.oauth.planLabel = planLabel;

  const authFailed = (message) => {
    st.oauth.consecutiveErrors += 1;
    st.oauth.backoffUntil = now + 2 * 60 * 1000;
    st.oauth.error = message;
    return { data: st.oauth.data, error: st.oauth.error, planLabel };
  };

  // Expired token (e.g. PC was off overnight): renew it ourselves instead of asking for `claude`
  let refreshed = false;
  const expiresAt = Number(readOAuthBlock(creds)?.expiresAt) || 0;
  if (expiresAt && expiresAt - now <= OAUTH_REFRESH_MARGIN_MS) {
    const r = await refreshClaudeOAuthToken(credsPath, { fetchFn, nowFn });
    if (!r.ok) return authFailed(r.error);
    accessToken = r.accessToken;
    refreshed = true;
  }

  try {
    let res = await requestOAuthUsage(accessToken, fetchFn);

    if ((res.status === 401 || res.status === 403) && !refreshed) {
      // Token rejected before its expiry date (revoked/rotated elsewhere): try one renewal
      const r = await refreshClaudeOAuthToken(credsPath, { fetchFn, nowFn });
      if (!r.ok) return authFailed(r.error);
      res = await requestOAuthUsage(r.accessToken, fetchFn);
    }

    if (res.status === 429) {
      st.oauth.consecutiveErrors += 1;
      st.oauth.rateLimitedUntil = now + 5 * 60 * 1000;
      st.oauth.backoffUntil = st.oauth.rateLimitedUntil;
      st.oauth.error = 'Aguardando limite da API (429) — usando último cache';
      return { data: st.oauth.data, error: st.oauth.error, planLabel };
    }
    if (res.status === 401 || res.status === 403) {
      return authFailed('Sessão do Claude recusada pela API — tentando de novo em 2 min');
    }
    if (!res.ok) {
      st.oauth.consecutiveErrors += 1;
      st.oauth.backoffUntil = now + computeBackoffMs(st.oauth.consecutiveErrors, ttlMs);
      st.oauth.error = `HTTP ${res.status} ao consultar uso`;
      return { data: st.oauth.data, error: st.oauth.error, planLabel };
    }

    const json = await res.json();
    st.oauth = {
      fetchedAt: now,
      lastAttemptAt: now,
      backoffUntil: 0,
      rateLimitedUntil: 0,
      consecutiveErrors: 0,
      data: json,
      error: null,
      planLabel,
    };
    return { data: json, error: null, planLabel };
  } catch (err) {
    st.oauth.consecutiveErrors += 1;
    st.oauth.backoffUntil = now + computeBackoffMs(st.oauth.consecutiveErrors, ttlMs);
    st.oauth.error =
      err?.name === 'AbortError'
        ? 'Timeout na API OAuth'
        : `Erro de rede: ${err?.message || 'desconhecido'}`;
    return { data: st.oauth.data, error: st.oauth.error, planLabel };
  }
}

function readOAuthBlock(creds) {
  return creds?.claudeAiOauth ?? creds?.oauth ?? null;
}

async function fetchWithTimeout(fetchFn, url, init, timeoutMs = 8000) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), timeoutMs);
  try {
    return await fetchFn(url, { ...init, signal: controller.signal });
  } finally {
    clearTimeout(timeout);
  }
}

function requestOAuthUsage(accessToken, fetchFn) {
  return fetchWithTimeout(fetchFn, OAUTH_USAGE_URL, {
    method: 'GET',
    headers: {
      Authorization: `Bearer ${accessToken}`,
      'anthropic-beta': 'oauth-2025-04-20',
      'Content-Type': 'application/json',
      'User-Agent': 'claude-code/2.1.0',
    },
  });
}

/**
 * Renews the Claude Code OAuth session with its refresh token and writes the new tokens
 * back to ~/.claude/.credentials.json (same format Claude Code uses, so running/future
 * `claude` sessions simply pick up the new token).
 */
export async function refreshClaudeOAuthToken(credsPath, { fetchFn = fetch, nowFn = Date.now } = {}) {
  const creds = await readJsonSafe(credsPath);
  const block = readOAuthBlock(creds);
  const blockKey = creds?.claudeAiOauth ? 'claudeAiOauth' : 'oauth';
  const refreshToken = block?.refreshToken;
  if (!refreshToken) {
    return { ok: false, error: 'Sessão do Claude expirada e sem refresh token — faça login com "claude" uma vez' };
  }

  let res;
  try {
    res = await fetchWithTimeout(fetchFn, OAUTH_TOKEN_URL, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'User-Agent': 'claude-code/2.1.0' },
      body: JSON.stringify({
        grant_type: 'refresh_token',
        refresh_token: refreshToken,
        client_id: OAUTH_CLIENT_ID,
      }),
    });
  } catch (err) {
    return {
      ok: false,
      error: err?.name === 'AbortError'
        ? 'Timeout ao renovar sessão do Claude'
        : `Erro de rede ao renovar sessão do Claude: ${err?.message || 'desconhecido'}`,
    };
  }

  if (!res.ok) {
    // Another process may have rotated the refresh token at the same time: use its result
    const latest = readOAuthBlock(await readJsonSafe(credsPath));
    if (latest?.accessToken && latest.accessToken !== block.accessToken &&
        Number(latest.expiresAt) > nowFn() + OAUTH_REFRESH_MARGIN_MS) {
      return { ok: true, accessToken: latest.accessToken };
    }
    if (res.status === 400 || res.status === 401) {
      return { ok: false, error: 'Sessão do Claude revogada — faça login com "claude" uma vez' };
    }
    return { ok: false, error: `HTTP ${res.status} ao renovar sessão do Claude` };
  }

  let json;
  try {
    json = await res.json();
  } catch {
    return { ok: false, error: 'Resposta inválida ao renovar sessão do Claude' };
  }
  if (!json?.access_token) {
    return { ok: false, error: 'Resposta inválida ao renovar sessão do Claude' };
  }

  // Re-read right before writing so fields changed meanwhile are preserved
  const fresh = (await readJsonSafe(credsPath)) ?? creds;
  const freshBlock = fresh[blockKey] ?? {};
  fresh[blockKey] = {
    ...freshBlock,
    accessToken: json.access_token,
    refreshToken: json.refresh_token || refreshToken,
    expiresAt: nowFn() + Math.max(60, Number(json.expires_in) || 3600) * 1000,
    ...(typeof json.scope === 'string' && json.scope.trim()
      ? { scopes: json.scope.trim().split(/\s+/) }
      : {}),
  };

  const tmpPath = `${credsPath}.island-${process.pid}.tmp`;
  try {
    await fs.writeFile(tmpPath, JSON.stringify(fresh), { mode: 0o600 });
    await fs.rename(tmpPath, credsPath);
  } catch (err) {
    await fs.rm(tmpPath, { force: true }).catch(() => {});
    // The token is still valid in memory for this round even if persisting failed
    return { ok: true, accessToken: json.access_token, warning: err?.message };
  }
  return { ok: true, accessToken: json.access_token };
}

async function readClaudeTranscriptModelCached(filePath, stat, st = defaultState) {
  const cached = st.transcriptModels.get(filePath);
  if (cached && cached.mtimeMs === stat.mtimeMs && cached.size === stat.size) {
    return cached.model;
  }

  let model = null;
  ioStats.transcriptReads += 1;
  try {
    const fh = await fs.open(filePath, 'r');
    try {
      const size = stat.size;
      const readLen = Math.min(size, 16384);
      const buf = Buffer.alloc(readLen);
      await fh.read(buf, 0, readLen, Math.max(0, size - readLen));
      const lines = buf.toString('utf8').split('\n').reverse();
      for (const line of lines) {
        if (!line.trim().startsWith('{')) continue;
        try {
          const obj = JSON.parse(line);
          const m = obj?.message?.model ?? obj?.model;
          if (m && typeof m === 'string') {
            model = formatClaudeModelName(m);
            break;
          }
        } catch {
          // ignore partial line
        }
      }
    } finally {
      await fh.close();
    }
  } catch {
    // ignore read errors
  }

  st.transcriptModels.set(filePath, {
    mtimeMs: stat.mtimeMs,
    size: stat.size,
    model,
  });
  return model;
}

export async function scanRecentClaudeSessions(claudeDir, { nowFn = Date.now, state: st = defaultState } = {}) {
  const projectsDir = path.join(claudeDir, 'projects');
  const activeTasks = [];
  let latestModel = null;
  let latestTranscriptMtimeMs = 0;

  try {
    const dirs = await fs.readdir(projectsDir, { withFileTypes: true });
    const now = nowFn();
    const ACTIVE_WINDOW_MS = 90 * 1000; // modified in last 90s => likely active

    // Phase 1: stat-only discovery (zero file reads inside the loop)
    let latestCandidate = null;
    const activeCandidates = [];
    const seenPaths = new Set();

    for (const dir of dirs) {
      if (!dir.isDirectory()) continue;
      const fullDir = path.join(projectsDir, dir.name);
      let entries;
      try {
        entries = await fs.readdir(fullDir, { withFileTypes: true });
      } catch {
        continue;
      }

      for (const entry of entries) {
        if (!entry.isFile() || !entry.name.endsWith('.jsonl')) continue;
        const filePath = path.join(fullDir, entry.name);
        let stat;
        try {
          stat = await fs.stat(filePath);
        } catch {
          continue;
        }

        seenPaths.add(filePath);

        if (!latestCandidate || stat.mtimeMs > latestCandidate.stat.mtimeMs) {
          latestCandidate = { filePath, stat };
        }

        if (now - stat.mtimeMs <= ACTIVE_WINDOW_MS) {
          activeCandidates.push({
            filePath,
            stat,
            dirName: dir.name,
            entryName: entry.name,
          });
        }
      }
    }

    // Prune cache entries for deleted files
    for (const cachedPath of st.transcriptModels.keys()) {
      if (!seenPaths.has(cachedPath)) {
        st.transcriptModels.delete(cachedPath);
      }
    }

    // Phase 2: read tail ONLY for newest file and active sessions (cached by mtimeMs+size)
    if (latestCandidate) {
      latestTranscriptMtimeMs = latestCandidate.stat.mtimeMs;
      latestModel = await readClaudeTranscriptModelCached(
        latestCandidate.filePath,
        latestCandidate.stat,
        st
      );
    }

    for (const item of activeCandidates) {
      const taskModel = await readClaudeTranscriptModelCached(item.filePath, item.stat, st);
      const projectName = item.dirName.replace(/^-/, '').split('-').slice(-2).join('/');
      activeTasks.push({
        id: `claude-jsonl-${item.entryName.replace(/\.jsonl$/, '')}`,
        provider: 'claude',
        title: 'Sessão Claude Code ativa',
        project: projectName || item.dirName,
        model: taskModel ?? undefined,
        status: 'running',
        startedAt: new Date(item.stat.birthtimeMs || item.stat.mtimeMs).toISOString(),
        updatedAt: new Date(item.stat.mtimeMs).toISOString(),
        source: 'transcript',
      });
    }
  } catch {
    // ~/.claude/projects does not exist yet
  }

  return { activeTasks, latestModel, latestTranscriptMtimeMs };
}

export async function collectClaudeSnapshot({
  force = false,
  pollIntervalMs = DEFAULT_OAUTH_TTL_MS,
  claudeDir: customClaudeDir,
  fetchFn = fetch,
  nowFn = Date.now,
  state = defaultState,
} = {}) {
  const claudeDir = customClaudeDir || process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude');

  const [oauthRes, statsRaw, recent] = await Promise.all([
    fetchClaudeOAuth(claudeDir, force, Math.max(60_000, pollIntervalMs), { fetchFn, nowFn, state }),
    readClaudeStatsCached(path.join(claudeDir, 'stats-cache.json'), state),
    scanRecentClaudeSessions(claudeDir, { nowFn, state }),
  ]);

  const parsedUsage = parseClaudeOAuthUsage(oauthRes.data);
  const parsedStats = parseClaudeStatsCache(statsRaw);

  const hasQuota = Boolean(parsedUsage.sessionLimit || parsedUsage.weeklyLimit);
  const hasStats = parsedStats.models.length > 0;

  let status = 'offline';
  let statusMessage = oauthRes.error || 'Claude Code não detectado neste WSL2';
  if (hasQuota) {
    status = oauthRes.error ? 'partial' : 'connected';
    statusMessage = oauthRes.error || 'OAuth ao vivo';
  } else if (hasStats) {
    status = 'partial';
    statusMessage = oauthRes.error || 'Apenas stats locais (sem OAuth)';
  }

  const activeModel = recent.latestModel ?? parsedStats.models[0]?.displayName ?? null;

  return {
    snapshot: {
      provider: 'claude',
      name: 'Claude Code',
      status,
      statusMessage,
      planLabel: oauthRes.planLabel,
      sessionLimit: parsedUsage.sessionLimit,
      weeklyLimit: parsedUsage.weeklyLimit,
      extraBuckets: parsedUsage.extraBuckets,
      extraCredits: parsedUsage.extraCredits,
      models: parsedStats.models.slice(0, 6),
      activeModel,
      todayMessages: parsedStats.todayMessages,
      todaySessions: parsedStats.todaySessions,
      lastUpdatedAt: new Date(nowFn()).toISOString(),
      sourceLabel: hasQuota ? 'OAuth + stats-cache' : hasStats ? 'stats-cache.json' : 'Não encontrado',
    },
    transcriptTasks: recent.activeTasks,
    latestTranscriptMtimeMs: recent.latestTranscriptMtimeMs ?? 0,
  };
}
