import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';

const execFileAsync = promisify(execFile);
const DEFAULT_AGY_TTL_MS = 2 * 60 * 1000;
const MIN_ERROR_BACKOFF_MS = 30 * 1000; // 30s -> 60s -> 120s -> pollInterval
const MODEL_DIST_CADENCE_MS = 60 * 1000; // 7-day model distribution scan every 60s (P3)

let cachedUsage = {
  fetchedAt: 0,
  lastAttemptAt: 0,
  backoffUntil: 0,
  consecutiveErrors: 0,
  parsed: null,
  error: null,
};

let settingsFileCache = {
  filePath: '',
  mtimeMs: -1,
  size: -1,
  defaultModel: null,
};

// path -> { mtimeMs, size, models: string[], latestModel: string | null }
const agyTranscriptCache = new Map();

let cachedModelDist = {
  scannedAt: 0,
  models: [],
  latestModel: null,
};

const ioStats = {
  transcriptReads: 0,
  settingsReads: 0,
  usageExecs: 0,
};

export function getAntigravityDebugIoStats() {
  return { ...ioStats };
}

export function resetAntigravityCollectorCache() {
  cachedUsage = {
    fetchedAt: 0,
    lastAttemptAt: 0,
    backoffUntil: 0,
    consecutiveErrors: 0,
    parsed: null,
    error: null,
  };
  settingsFileCache = { filePath: '', mtimeMs: -1, size: -1, defaultModel: null };
  agyTranscriptCache.clear();
  cachedModelDist = { scannedAt: 0, models: [], latestModel: null };
  ioStats.transcriptReads = 0;
  ioStats.settingsReads = 0;
  ioStats.usageExecs = 0;
}

function computeBackoffMs(consecutiveErrors, maxMs) {
  const cap = Math.max(MIN_ERROR_BACKOFF_MS, maxMs);
  return Math.min(cap, MIN_ERROR_BACKOFF_MS * Math.pow(2, Math.max(0, consecutiveErrors - 1)));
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

export function formatAntigravityModelName(modelId) {
  if (!modelId) return 'Gemini';
  const lower = modelId.toLowerCase();
  if (lower.includes('neon')) return 'Gemini 4 Neon';
  if (lower.includes('carbon')) return 'Gemini 4 Carbon';
  if (lower.includes('hydrogen')) return 'Gemini 4 Hydrogen';
  if (lower.includes('helium')) return 'Gemini Helium';
  if (lower.includes('orchestrator')) return 'Orchestrator';
  if (lower.includes('gemini-3') || lower.includes('gemini 3')) return 'Gemini 3 Pro';
  if (lower.includes('gemini-2.5-pro')) return 'Gemini 2.5 Pro';
  if (lower.includes('gemini-2.5-flash')) return 'Gemini 2.5 Flash';
  if (lower.includes('claude')) return modelId;
  return modelId;
}

/**
 * Extracts a JSON object from `agy usage --json` output even if Go glog lines
 * are printed before or after the JSON payload.
 */
export function extractJsonFromOutput(rawText) {
  if (!rawText || typeof rawText !== 'string') return null;
  const trimmed = rawText.trim();

  // Direct parse
  try {
    return JSON.parse(trimmed);
  } catch {
    // continue
  }

  // Try NDJSON lines from bottom up
  const lines = trimmed.split('\n').map((l) => l.trim()).filter(Boolean);
  for (let i = lines.length - 1; i >= 0; i--) {
    if (lines[i].startsWith('{') && lines[i].endsWith('}')) {
      try {
        return JSON.parse(lines[i]);
      } catch {
        // continue
      }
    }
  }

  // Try extracting largest {...} block
  const firstBrace = trimmed.indexOf('{');
  const lastBrace = trimmed.lastIndexOf('}');
  if (firstBrace !== -1 && lastBrace > firstBrace) {
    try {
      return JSON.parse(trimmed.slice(firstBrace, lastBrace + 1));
    } catch {
      return null;
    }
  }

  return null;
}

function classifyBucketWindow(bucket) {
  const haystack = `${bucket.id ?? ''} ${bucket.label ?? ''} ${bucket.window ?? ''} ${bucket.description ?? ''}`.toLowerCase();
  if (haystack.includes('5h') || haystack.includes('5_hour') || haystack.includes('five_hour') || haystack.includes('short') || haystack.includes('session') || haystack.includes('hourly')) {
    return 'session';
  }
  if (haystack.includes('week') || haystack.includes('7d') || haystack.includes('seven_day') || haystack.includes('7_day')) {
    return 'weekly';
  }
  // Heuristic via reset_time delta from now: <= 6h => session, > 6h => weekly
  const resetIso = normalizeResetIso(bucket.reset_time ?? bucket.resetTime ?? bucket.resets_at);
  if (resetIso) {
    const diffHours = (new Date(resetIso).getTime() - Date.now()) / (1000 * 60 * 60);
    if (diffHours > 0 && diffHours <= 6.5) return 'session';
    if (diffHours > 6.5) return 'weekly';
  }
  return 'other';
}

export function parseAgyUsageOutput(rawText) {
  const json = typeof rawText === 'string' ? extractJsonFromOutput(rawText) : rawText;
  if (!json || typeof json !== 'object') {
    return null;
  }

  const root =
    json?.command?.data ??
    json?.data ??
    json?.result?.command?.data ??
    json;

  const planLabel =
    root?.plan?.name ??
    root?.planName ??
    root?.plan_name ??
    root?.tier ??
    json?.command?.plan ??
    undefined;

  const groups = Array.isArray(root?.groups)
    ? root.groups
    : Array.isArray(root?.quotaGroups)
      ? root.quotaGroups
      : Array.isArray(root?.quota_groups)
        ? root.quota_groups
        : [];

  const allBuckets = [];

  for (let gIdx = 0; gIdx < groups.length; gIdx++) {
    const group = groups[gIdx];
    const groupName =
      group?.display_name ??
      group?.displayName ??
      group?.name ??
      group?.label ??
      group?.description ??
      (gIdx === 0 ? 'Gemini Models' : `Grupo ${gIdx + 1}`);

    const buckets = Array.isArray(group?.buckets)
      ? group.buckets
      : Array.isArray(group?.quota_buckets)
        ? group.quota_buckets
        : [];

    for (let bIdx = 0; bIdx < buckets.length; bIdx++) {
      const b = buckets[bIdx];
      const remainingFraction = b?.remaining_fraction ?? b?.remainingFraction;
      const usedFraction = b?.used_fraction ?? b?.usedFraction;
      let remainingPercent = 100;
      let usedPercent = 0;

      if (remainingFraction != null && Number.isFinite(Number(remainingFraction))) {
        const rf = Number(remainingFraction);
        remainingPercent = clampPercent(rf <= 1 ? rf * 100 : rf);
        usedPercent = clampPercent(100 - remainingPercent);
      } else if (usedFraction != null && Number.isFinite(Number(usedFraction))) {
        const uf = Number(usedFraction);
        usedPercent = clampPercent(uf <= 1 ? uf * 100 : uf);
        remainingPercent = clampPercent(100 - usedPercent);
      } else if (b?.utilization != null) {
        usedPercent = clampPercent(b.utilization);
        remainingPercent = clampPercent(100 - usedPercent);
      }

      const resetIso = normalizeResetIso(b?.reset_time ?? b?.resetTime ?? b?.resets_at);
      const kind = classifyBucketWindow(b);
      const label =
        kind === 'session'
          ? 'Sessão (5h)'
          : kind === 'weekly'
            ? 'Semanal (7d)'
            : b?.label ?? b?.id ?? `Bucket ${bIdx + 1}`;

      allBuckets.push({
        id: String(b?.id ?? `${gIdx}-${bIdx}`),
        label,
        usedPercent,
        remainingPercent,
        resetsAt: resetIso,
        isUnused: usedPercent === 0 && !resetIso,
        groupName,
        _kind: kind,
        _groupIndex: gIdx,
      });
    }
  }

  // Pick primary sessionLimit and weeklyLimit from first group (or overall highest priority)
  let sessionLimit =
    allBuckets.find((b) => b._groupIndex === 0 && b._kind === 'session') ??
    allBuckets.find((b) => b._kind === 'session') ??
    null;

  let weeklyLimit =
    allBuckets.find((b) => b._groupIndex === 0 && b._kind === 'weekly') ??
    allBuckets.find((b) => b._kind === 'weekly') ??
    null;

  // If buckets had ambiguous ids (neither matched session nor weekly), map first two buckets cleanly
  if (!sessionLimit && !weeklyLimit && allBuckets.length > 0) {
    sessionLimit = { ...allBuckets[0], label: allBuckets[0].label || 'Sessão (5h)' };
    if (allBuckets.length > 1) {
      weeklyLimit = { ...allBuckets[1], label: allBuckets[1].label || 'Semanal (7d)' };
    }
  }

  const stripInternal = (b) => {
    if (!b) return null;
    const { _kind, _groupIndex, ...rest } = b;
    return rest;
  };

  const chosenIds = new Set([sessionLimit?.id, weeklyLimit?.id].filter(Boolean));
  const extraBuckets = allBuckets
    .filter((b) => !chosenIds.has(b.id))
    .map(stripInternal);

  let extraCredits = null;
  const creditsRaw = root?.ai_credits ?? root?.aiCredits ?? root?.credits ?? null;
  if (creditsRaw && typeof creditsRaw === 'object') {
    extraCredits = {
      enabled: Boolean(creditsRaw.enabled ?? creditsRaw.overages_enabled ?? true),
      used: creditsRaw.used ?? null,
      limit: creditsRaw.balance ?? creditsRaw.limit ?? null,
      utilization: null,
    };
  }

  return {
    planLabel,
    sessionLimit: stripInternal(sessionLimit),
    weeklyLimit: stripInternal(weeklyLimit),
    extraBuckets,
    extraCredits,
  };
}

async function resolveAgyBinary() {
  const candidates = [
    process.env.AGY_BIN,
    path.join(os.homedir(), '.local', 'bin', 'agy'),
    '/usr/local/bin/agy',
    'agy',
  ].filter(Boolean);

  for (const candidate of candidates) {
    if (candidate === 'agy') return candidate;
    try {
      await fs.access(candidate);
      return candidate;
    } catch {
      // try next
    }
  }
  return 'agy';
}

export async function fetchAgyUsage(
  force = false,
  ttlMs = DEFAULT_AGY_TTL_MS,
  { execFn = execFileAsync, nowFn = Date.now } = {}
) {
  const now = nowFn();

  // P4: respect exponential backoff even on manual refresh (`force`)
  if (cachedUsage.backoffUntil > now) {
    const remainingSec = Math.max(1, Math.ceil((cachedUsage.backoffUntil - now) / 1000));
    return {
      parsed: cachedUsage.parsed,
      error: force ? `Aguardando limite da API (${remainingSec}s)` : cachedUsage.error,
      cached: true,
    };
  }

  if (!force && cachedUsage.parsed && now - cachedUsage.fetchedAt < ttlMs) {
    return { parsed: cachedUsage.parsed, error: null, cached: true };
  }

  cachedUsage.lastAttemptAt = now;
  ioStats.usageExecs += 1;

  const bin = await resolveAgyBinary();
  try {
    const { stdout, stderr } = await execFn(bin, ['usage', '--json'], {
      timeout: 15_000,
      maxBuffer: 2 * 1024 * 1024,
      env: { ...process.env, NO_COLOR: '1' },
    });

    const parsed = parseAgyUsageOutput(stdout || stderr);
    const hasQuotaData = Boolean(
      parsed && (parsed.sessionLimit || parsed.weeklyLimit || parsed.extraBuckets?.length)
    );
    if (!hasQuotaData) {
      cachedUsage.consecutiveErrors += 1;
      cachedUsage.backoffUntil = now + computeBackoffMs(cachedUsage.consecutiveErrors, ttlMs);
      cachedUsage.error = 'Saída de "agy usage --json" sem dados de quota';
      return {
        parsed: cachedUsage.parsed,
        error: cachedUsage.error,
      };
    }

    cachedUsage = {
      fetchedAt: now,
      lastAttemptAt: now,
      backoffUntil: 0,
      consecutiveErrors: 0,
      parsed,
      error: null,
    };
    return { parsed, error: null };
  } catch (err) {
    const msg = err?.code === 'ENOENT'
      ? 'CLI "agy" não encontrado no WSL2'
      : (err?.stderr || err?.message || 'Erro ao executar agy usage').split('\n')[0].slice(0, 120);
    cachedUsage.consecutiveErrors += 1;
    cachedUsage.backoffUntil = now + computeBackoffMs(cachedUsage.consecutiveErrors, ttlMs);
    cachedUsage.error = msg;
    return { parsed: cachedUsage.parsed, error: msg };
  }
}

async function readAgySettingsCached(settingsPath) {
  let stat;
  try {
    stat = await fs.stat(settingsPath);
  } catch {
    if (settingsFileCache.filePath === settingsPath) {
      settingsFileCache = { filePath: '', mtimeMs: -1, size: -1, defaultModel: null };
    }
    return null;
  }

  if (
    settingsFileCache.filePath === settingsPath &&
    settingsFileCache.mtimeMs === stat.mtimeMs &&
    settingsFileCache.size === stat.size
  ) {
    return settingsFileCache.defaultModel;
  }

  ioStats.settingsReads += 1;
  let defaultModel = null;
  try {
    const raw = await fs.readFile(settingsPath, 'utf8');
    const settings = JSON.parse(raw);
    if (settings?.model) {
      defaultModel = formatAntigravityModelName(settings.model);
    }
  } catch {
    // ignore
  }

  settingsFileCache = {
    filePath: settingsPath,
    mtimeMs: stat.mtimeMs,
    size: stat.size,
    defaultModel,
  };
  return defaultModel;
}

async function readAgyTranscriptCached(transcriptPath, stat) {
  const cached = agyTranscriptCache.get(transcriptPath);
  if (cached && cached.mtimeMs === stat.mtimeMs && cached.size === stat.size) {
    return cached;
  }

  ioStats.transcriptReads += 1;
  const seenInConv = new Set();
  let latestModel = null;

  try {
    const fh = await fs.open(transcriptPath, 'r');
    try {
      const readLen = Math.min(stat.size, 24_576);
      const buf = Buffer.alloc(readLen);
      await fh.read(buf, 0, readLen, Math.max(0, stat.size - readLen));
      const text = buf.toString('utf8');
      const modelMatches =
        text.match(/Gemini 4 (?:Neon|Carbon|Hydrogen)|Orchestrator|gemini-[\w.-]+|claude-[\w.-]+/gi) || [];
      for (const match of modelMatches) {
        const nice = formatAntigravityModelName(match);
        seenInConv.add(nice);
        latestModel = nice;
      }
    } finally {
      await fh.close();
    }
  } catch {
    // ignore read errors
  }

  const entry = {
    mtimeMs: stat.mtimeMs,
    size: stat.size,
    models: Array.from(seenInConv),
    latestModel,
  };
  agyTranscriptCache.set(transcriptPath, entry);
  return entry;
}

export async function scanAntigravityLocalActivity({
  agyBase: customAgyBase,
  force = false,
  nowFn = Date.now,
} = {}) {
  const agyBase = customAgyBase || path.join(os.homedir(), '.gemini', 'antigravity-cli');
  const brainDir = path.join(agyBase, 'brain');
  const activeTasks = [];
  const now = nowFn();

  const defaultModel = await readAgySettingsCached(path.join(agyBase, 'settings.json'));
  const shouldRefreshModelDist =
    force || cachedModelDist.scannedAt === 0 || now - cachedModelDist.scannedAt >= MODEL_DIST_CADENCE_MS;

  let latestModel = cachedModelDist.latestModel ?? defaultModel;
  let models = cachedModelDist.models;
  let latestTranscriptMtimeMs = 0;

  try {
    const convDirs = await fs.readdir(brainDir, { withFileTypes: true });
    const ACTIVE_WINDOW_MS = 90 * 1000;
    const SEVEN_DAYS_MS = 7 * 24 * 60 * 60 * 1000;

    // Phase 1: stat-only discovery
    const sevenDayCandidates = [];
    const activeCandidates = [];
    let newestCandidate = null;
    const seenPaths = new Set();

    for (const dir of convDirs) {
      if (!dir.isDirectory()) continue;
      const transcriptPath = path.join(brainDir, dir.name, '.system_generated', 'logs', 'transcript.jsonl');
      let stat;
      try {
        stat = await fs.stat(transcriptPath);
      } catch {
        continue;
      }

      seenPaths.add(transcriptPath);

      if (!newestCandidate || stat.mtimeMs > newestCandidate.stat.mtimeMs) {
        newestCandidate = { dirName: dir.name, transcriptPath, stat };
      }

      if (now - stat.mtimeMs <= SEVEN_DAYS_MS) {
        sevenDayCandidates.push({ dirName: dir.name, transcriptPath, stat });
      }

      if (now - stat.mtimeMs <= ACTIVE_WINDOW_MS) {
        activeCandidates.push({ dirName: dir.name, transcriptPath, stat });
      }
    }

    if (newestCandidate) {
      latestTranscriptMtimeMs = newestCandidate.stat.mtimeMs;
    }

    // Prune deleted transcripts from cache
    for (const cachedPath of agyTranscriptCache.keys()) {
      if (!seenPaths.has(cachedPath)) {
        agyTranscriptCache.delete(cachedPath);
      }
    }

    // Phase 2a: 7-day model distribution on slow cadence (60s), using mtime+size cache
    if (shouldRefreshModelDist) {
      const modelCounts = new Map();
      let newestMtime = 0;
      let newestDetectedModel = defaultModel;

      for (const item of sevenDayCandidates) {
        const parsed = await readAgyTranscriptCached(item.transcriptPath, item.stat);
        for (const nice of parsed.models) {
          const prev = modelCounts.get(nice) || { messages: 0, lastUsedAt: 0 };
          prev.messages += 1;
          prev.lastUsedAt = Math.max(prev.lastUsedAt, item.stat.mtimeMs);
          modelCounts.set(nice, prev);
        }
        if (parsed.latestModel && item.stat.mtimeMs >= newestMtime) {
          newestMtime = item.stat.mtimeMs;
          newestDetectedModel = parsed.latestModel;
        }
      }

      models = Array.from(modelCounts.entries())
        .map(([displayName, info]) => ({
          provider: 'antigravity',
          modelId: displayName.toLowerCase().replace(/\s+/g, '-'),
          displayName,
          inputTokens: 0,
          outputTokens: 0,
          cacheReadTokens: 0,
          cacheCreationTokens: 0,
          totalTokens: 0,
          messageCount: info.messages,
          lastUsedAt: info.lastUsedAt ? new Date(info.lastUsedAt).toISOString() : null,
        }))
        .sort((a, b) => (b.messageCount ?? 0) - (a.messageCount ?? 0));

      latestModel = newestDetectedModel;
      cachedModelDist = {
        scannedAt: now,
        models,
        latestModel,
      };
    } else if (newestCandidate) {
      // Between 60s model scans, only check the newest transcript via cache
      const newestParsed = await readAgyTranscriptCached(
        newestCandidate.transcriptPath,
        newestCandidate.stat
      );
      if (newestParsed.latestModel) {
        latestModel = newestParsed.latestModel;
      }
    }

    // Phase 2b: active tasks each use their own transcript's model (P3)
    for (const item of activeCandidates) {
      const parsed = await readAgyTranscriptCached(item.transcriptPath, item.stat);
      activeTasks.push({
        id: `agy-brain-${item.dirName.slice(0, 8)}`,
        provider: 'antigravity',
        title: 'Conversa Antigravity ativa',
        project: item.dirName.slice(0, 8),
        model: parsed.latestModel ?? defaultModel ?? undefined,
        status: 'running',
        startedAt: new Date(item.stat.birthtimeMs || item.stat.mtimeMs).toISOString(),
        updatedAt: new Date(item.stat.mtimeMs).toISOString(),
        source: 'transcript',
      });
    }
  } catch {
    // brain dir not readable or absent
  }

  return { activeTasks, models, activeModel: latestModel ?? defaultModel, latestTranscriptMtimeMs };
}

export async function collectAntigravitySnapshot({
  force = false,
  pollIntervalMs = DEFAULT_AGY_TTL_MS,
  agyBase,
  execFn = execFileAsync,
  nowFn = Date.now,
} = {}) {
  const [usageRes, localActivity] = await Promise.all([
    fetchAgyUsage(force, Math.max(60_000, pollIntervalMs), { execFn, nowFn }),
    scanAntigravityLocalActivity({ agyBase, force, nowFn }),
  ]);

  const hasQuota = Boolean(
    usageRes.parsed &&
      (usageRes.parsed.sessionLimit || usageRes.parsed.weeklyLimit || usageRes.parsed.extraBuckets?.length)
  );
  const hasLocal = localActivity.models.length > 0 || Boolean(localActivity.activeModel);

  let status = 'offline';
  let statusMessage = usageRes.error || 'Antigravity CLI não detectado';
  if (hasQuota) {
    status = usageRes.error ? 'partial' : 'connected';
    statusMessage = usageRes.error || 'agy usage --json ao vivo';
  } else if (hasLocal) {
    status = 'partial';
    statusMessage = usageRes.error || 'Sessões locais detectadas';
  }

  return {
    snapshot: {
      provider: 'antigravity',
      name: 'Antigravity',
      status,
      statusMessage,
      planLabel:
        typeof usageRes.parsed?.planLabel === 'string' && usageRes.parsed.planLabel.trim()
          ? usageRes.parsed.planLabel.trim()
          : undefined,
      sessionLimit: usageRes.parsed?.sessionLimit ?? null,
      weeklyLimit: usageRes.parsed?.weeklyLimit ?? null,
      extraBuckets: usageRes.parsed?.extraBuckets ?? [],
      extraCredits: usageRes.parsed?.extraCredits ?? null,
      models: localActivity.models.slice(0, 6),
      activeModel: localActivity.activeModel,
      lastUpdatedAt: new Date(nowFn()).toISOString(),
      sourceLabel: hasQuota ? 'agy usage --json' : hasLocal ? '~/.gemini/antigravity-cli' : 'Não encontrado',
    },
    transcriptTasks: localActivity.activeTasks,
    latestTranscriptMtimeMs: localActivity.latestTranscriptMtimeMs ?? 0,
  };
}
