import crypto from 'node:crypto';
import { createReadStream } from 'node:fs';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';
import { StringDecoder } from 'node:string_decoder';
import { computeUsageCostUSD, normalizeModelId } from './pricing.mjs';
import { formatClaudeModelName } from './claudeCollector.mjs';
import { formatAntigravityModelName } from './antigravityCollector.mjs';
import { formatCodexModelName } from './codexCollector.mjs';

const WINDOW_DAYS = 91;
const STALE_DEDUP_MS = 24 * 60 * 60 * 1000;
const DEFAULT_CHUNK_BYTES = 256 * 1024; // 256 KB reusable read buffer to keep V8 RSS peaks low
const YIELD_EVERY_LINES = 300;
const PROGRESS_INTERVAL_MS = 200;

function yieldLoop() {
  return new Promise((resolve) => setImmediate(resolve));
}

function createDayFormatter(timeZone) {
  let resolvedTz = timeZone || process.env.TZ || Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
  let fmt;
  let hourFmt;
  try {
    fmt = new Intl.DateTimeFormat('en-CA', {
      timeZone: resolvedTz,
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
    });
    hourFmt = new Intl.DateTimeFormat('en-US', { timeZone: resolvedTz, hour: 'numeric', hourCycle: 'h23' });
  } catch {
    resolvedTz = 'UTC';
    fmt = new Intl.DateTimeFormat('en-CA', {
      timeZone: 'UTC',
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
    });
    hourFmt = new Intl.DateTimeFormat('en-US', { timeZone: 'UTC', hour: 'numeric', hourCycle: 'h23' });
  }
  return {
    timeZone: resolvedTz,
    formatDay(ms) {
      return fmt.format(ms);
    },
    /** Local hour of day, 0..23. */
    formatHour(ms) {
      const h = Number.parseInt(hourFmt.format(ms), 10);
      return Number.isFinite(h) ? h % 24 : 0;
    },
  };
}

function parseYmd(ymd) {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(ymd);
  if (!m) return null;
  return { y: Number(m[1]), mo: Number(m[2]), d: Number(m[3]) };
}

function buildDayKeys(todayYmd, count = WINDOW_DAYS) {
  const parsed = parseYmd(todayYmd);
  if (!parsed) return [];
  const keys = new Array(count);
  for (let i = 0; i < count; i++) {
    const dt = new Date(Date.UTC(parsed.y, parsed.mo - 1, parsed.d - (count - 1 - i)));
    const y = dt.getUTCFullYear();
    const mo = String(dt.getUTCMonth() + 1).padStart(2, '0');
    const d = String(dt.getUTCDate()).padStart(2, '0');
    keys[i] = `${y}-${mo}-${d}`;
  }
  return keys;
}

function normalizeProjectName(rawPath, homeDir) {
  if (!rawPath || typeof rawPath !== 'string') return '—';
  let cleaned = rawPath.trim();
  if (!cleaned) return '—';
  if (cleaned.startsWith('file://')) {
    try {
      cleaned = decodeURIComponent(new URL(cleaned).pathname);
    } catch {
      // keep raw cleaned string
    }
  }
  const resolved = path.resolve(cleaned);
  const resolvedHome = homeDir ? path.resolve(homeDir) : '';
  if (resolvedHome && resolved === resolvedHome) return '~';
  const base = path.basename(resolved);
  return base || '—';
}

function createEmptyTotals() {
  return {
    costUSD: 0,
    pricedTokens: 0,
    unpricedTokens: 0,
    inputTokens: 0,
    outputTokens: 0,
    cacheReadTokens: 0,
    cacheWriteTokens: 0,
  };
}

function addIntoTotals(target, delta, sign = 1) {
  target.costUSD += sign * (delta.costUSD ?? 0);
  target.pricedTokens += sign * (delta.pricedTokens ?? 0);
  target.unpricedTokens += sign * (delta.unpricedTokens ?? 0);
  target.inputTokens += sign * (delta.inputTokens ?? 0);
  target.outputTokens += sign * (delta.outputTokens ?? 0);
  target.cacheReadTokens += sign * (delta.cacheReadTokens ?? 0);
  target.cacheWriteTokens += sign * (delta.cacheWriteTokens ?? 0);
}

function ensureMap(parent, key) {
  let m = parent.get(key);
  if (!m) {
    m = new Map();
    parent.set(key, m);
  }
  return m;
}

function modelDisplayName(product, modelId) {
  if (product === 'claude') return formatClaudeModelName(modelId);
  if (product === 'codex') return formatCodexModelName(modelId);
  return formatAntigravityModelName(modelId);
}

const PRODUCT_STAT_KEYS = { claude: 'claude', antigravity: 'agy', codex: 'codex' };

async function statSafe(filePath) {
  try {
    return await fs.stat(filePath);
  } catch {
    return null;
  }
}

/** Every `.jsonl` below `dir` (Claude projects, Codex sessions), tagged with its account. */
async function walkJsonlFiles(dir, account, out = []) {
  let entries;
  try {
    entries = await fs.readdir(dir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const ent of entries) {
    const full = path.join(dir, ent.name);
    if (ent.isDirectory()) {
      await walkJsonlFiles(full, account, out);
    } else if (ent.isFile() && ent.name.endsWith('.jsonl')) {
      out.push({ filePath: full, account: account.id, product: account.product, convId: null });
    }
  }
  return out;
}

async function discoverAgyTranscripts(agyBase, account, out = []) {
  const brainDir = path.join(agyBase, 'brain');
  let entries;
  try {
    entries = await fs.readdir(brainDir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const ent of entries) {
    if (!ent.isDirectory()) continue;
    const filePath = path.join(brainDir, ent.name, '.system_generated', 'logs', 'transcript.jsonl');
    const st = await statSafe(filePath);
    if (st && st.isFile()) {
      out.push({ filePath, account: account.id, product: 'antigravity', convId: ent.name, stat: st });
    }
  }
  return out;
}

/**
 * Antigravity workspace/project mapping:
 * Inside `~/.gemini/antigravity-cli/brain/<convId>/`, no file stores the conversation's
 * workspace/cwd. The CLI stores it in two sibling sources under `agyBase`:
 *   1. `conversation_summaries.db` -> table `conversation_summaries`, column `workspace_uris`
 *      (JSON array of `file://` URIs), read via `node:sqlite` in read-only mode.
 *   2. `history.jsonl` -> lines with `conversationId` and `workspace` (used as fallback).
 * If neither exists or matches a conversation, project falls back to `'—'`.
 */
function createAgyProjectLookup(agyBase, homeDir) {
  let dbSig = 'none';
  let histSig = 'none';
  let map = new Map();
  let sqliteLoader = null;

  const getSig = async (p) => {
    const st = await statSafe(p);
    return st ? `${st.ino}:${st.mtimeMs}:${st.size}` : 'none';
  };

  return {
    async refresh() {
      const dbPath = path.join(agyBase, 'conversation_summaries.db');
      const histPath = path.join(agyBase, 'history.jsonl');
      const [nextDbSig, nextHistSig] = await Promise.all([getSig(dbPath), getSig(histPath)]);
      if (nextDbSig === dbSig && nextHistSig === histSig) return map;

      const nextMap = new Map();

      // Fallback first so conversation_summaries.db takes precedence when present.
      if (nextHistSig !== 'none') {
        try {
          const stream = createReadStream(histPath, { encoding: 'utf8', highWaterMark: 64 * 1024 });
          const rl = readline.createInterface({ input: stream, crlfDelay: Infinity });
          try {
            for await (const line of rl) {
              if (!line.startsWith('{')) continue;
              try {
                const obj = JSON.parse(line);
                if (obj?.conversationId && typeof obj.workspace === 'string' && obj.workspace.trim()) {
                  nextMap.set(String(obj.conversationId), normalizeProjectName(obj.workspace, homeDir));
                }
              } catch {
                // ignore malformed history line
              }
            }
          } finally {
            rl.close();
            stream.destroy();
          }
        } catch {
          // ignore unreadable history.jsonl
        }
      }

      if (nextDbSig !== 'none') {
        try {
          if (!sqliteLoader) {
            sqliteLoader = await import('node:sqlite').catch(() => null);
          }
          if (sqliteLoader?.DatabaseSync) {
            const db = new sqliteLoader.DatabaseSync(dbPath, { readOnly: true });
            try {
              const rows = db
                .prepare('SELECT conversation_id, workspace_uris FROM conversation_summaries')
                .all();
              for (const row of rows) {
                const cid = row?.conversation_id ? String(row.conversation_id) : '';
                if (!cid || typeof row.workspace_uris !== 'string') continue;
                let uri = '';
                try {
                  const arr = JSON.parse(row.workspace_uris);
                  if (Array.isArray(arr) && arr.length > 0 && typeof arr[0] === 'string') {
                    uri = arr[0];
                  }
                } catch {
                  uri = row.workspace_uris;
                }
                if (uri) {
                  nextMap.set(cid, normalizeProjectName(uri, homeDir));
                }
              }
            } finally {
              db.close();
            }
          }
        } catch {
          // node:sqlite unavailable or db locked/unreadable; keep history.jsonl fallback
        }
      }

      dbSig = nextDbSig;
      histSig = nextHistSig;
      map = nextMap;
      return map;
    },
    get(convId) {
      if (!convId) return '—';
      return map.get(convId) || '—';
    },
  };
}

/**
 * `accounts`: `[{ id, product, home }]` whose transcripts are read, or a function returning it
 * (accounts change at runtime). Without it, the standard Claude and Antigravity homes are used,
 * as `claudeDir` and `agyBase` say.
 */
export function createUsageLedger({
  accounts,
  claudeDir = process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude'),
  agyBase = path.join(os.homedir(), '.gemini', 'antigravity-cli'),
  homeDir = os.homedir(),
  timeZone,
  nowFn = Date.now,
  chunkBytes = DEFAULT_CHUNK_BYTES,
  onProgress,
  debug = process.env.ISLAND_DEBUG === '1',
} = {}) {
  const tz = createDayFormatter(timeZone);
  const defaultAccounts = [
    { id: 'claude', product: 'claude', home: claudeDir },
    { id: 'antigravity', product: 'antigravity', home: agyBase },
  ];
  let accountsSource = accounts ?? defaultAccounts;
  const listAccounts = () => {
    const list = typeof accountsSource === 'function' ? accountsSource() : accountsSource;
    return Array.isArray(list) ? list : [];
  };
  // agy home -> project lookup (conversation id -> workspace)
  const agyProjectLookups = new Map();
  const agyProjectsFor = (home) => {
    let lookup = agyProjectLookups.get(home);
    if (!lookup) {
      lookup = createAgyProjectLookup(home, homeDir);
      agyProjectLookups.set(home, lookup);
    }
    return lookup;
  };

  // Per-file incremental state: filePath -> state
  const files = new Map();

  // Global 91-day aggregates:
  // day -> account -> modelId -> { product, inputTokens, outputTokens, cacheReadTokens, cacheWriteTokens, pricedTokens, unpricedTokens, costUSD, hasPrice }
  const modelAgg = new Map();
  // day -> project -> { costUSD, tokens, products: { [product]: tokens } }
  const projectAgg = new Map();
  // day -> { byAccount: Map(account -> Float64Array(24) cost), tokens: Float64Array(24) }
  const hourAgg = new Map();

  let hasCompletedInitialScan = false;
  let scanningState = null; // { filesDone, filesTotal } | null
  let scanPromise = null;
  let lastVersionHash = 'init';
  let lastSummary = null;
  let lastSummaryToday = '';
  let lastSummaryVersion = '';
  // account -> newest event timestamp (ms)
  const lastActivityMs = new Map();
  let lastScanStats = {
    initialScanMs: 0,
    lastScanMs: 0,
    claudeLines: 0,
    claudeUnique: 0,
    agyLines: 0,
    agyUnique: 0,
    codexLines: 0,
    codexUnique: 0,
  };

  function noteActivity(account, tsMs) {
    if (tsMs > (lastActivityMs.get(account) ?? 0)) lastActivityMs.set(account, tsMs);
  }

  function recomputeVersionHash() {
    const h = crypto.createHash('sha1');
    h.update(tz.formatDay(nowFn()));
    h.update(scanningState ? `:scan:${scanningState.filesDone}/${scanningState.filesTotal}` : ':ready');

    const days = Array.from(modelAgg.keys()).sort();
    for (const day of days) {
      h.update(`|${day}`);
      const accMap = modelAgg.get(day);
      for (const acc of Array.from(accMap?.keys() ?? []).sort()) {
        for (const [mid, m] of accMap.get(acc).entries()) {
          h.update(`:${acc}:${mid}:${m.inputTokens}:${m.outputTokens}:${m.cacheReadTokens}:${m.cacheWriteTokens}:${m.costUSD.toFixed(6)}`);
        }
      }
      const pMap = projectAgg.get(day);
      if (pMap) {
        for (const [proj, p] of pMap.entries()) {
          h.update(`:p:${proj}:${p.tokens}:${p.costUSD.toFixed(6)}`);
        }
      }
    }
    lastVersionHash = h.digest('hex');
  }

  function applyHourDelta(entry, sign) {
    const { day, hour, account } = entry;
    if (!Number.isInteger(hour) || hour < 0 || hour > 23) return;
    let h = hourAgg.get(day);
    if (!h) {
      if (sign < 0) return;
      h = { byAccount: new Map(), tokens: new Float64Array(24) };
      hourAgg.set(day, h);
    }
    let costs = h.byAccount.get(account);
    if (!costs) {
      costs = new Float64Array(24);
      h.byAccount.set(account, costs);
    }
    const tokens = entry.inputTokens + entry.outputTokens + entry.cacheReadTokens + entry.cacheWriteTokens;
    costs[hour] += sign * (entry.costUSD ?? 0);
    h.tokens[hour] += sign * tokens;
  }

  function applyGlobalDelta(entry, sign) {
    applyHourDelta(entry, sign);
    const {
      day,
      account,
      product,
      modelId,
      project,
      inputTokens,
      outputTokens,
      cacheReadTokens,
      cacheWriteTokens,
      pricedTokens,
      unpricedTokens,
      costUSD,
      hasPrice,
    } = entry;

    // Model aggregate
    const provMap = ensureMap(modelAgg, day);
    const mMap = ensureMap(provMap, account);
    let m = mMap.get(modelId);
    if (!m) {
      if (sign < 0) return;
      m = {
        product,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        pricedTokens: 0,
        unpricedTokens: 0,
        costUSD: 0,
        hasPrice: false,
      };
      mMap.set(modelId, m);
    }
    m.inputTokens += sign * inputTokens;
    m.outputTokens += sign * outputTokens;
    m.cacheReadTokens += sign * cacheReadTokens;
    m.cacheWriteTokens += sign * cacheWriteTokens;
    m.pricedTokens += sign * pricedTokens;
    m.unpricedTokens += sign * unpricedTokens;
    m.costUSD += sign * (costUSD ?? 0);
    if (sign > 0 && hasPrice) m.hasPrice = true;

    const totalDelta = inputTokens + outputTokens + cacheReadTokens + cacheWriteTokens;
    if (m.inputTokens <= 0 && m.outputTokens <= 0 && m.cacheReadTokens <= 0 && m.cacheWriteTokens <= 0) {
      mMap.delete(modelId);
      if (mMap.size === 0) provMap.delete(account);
      if (provMap.size === 0) modelAgg.delete(day);
    }

    // Project aggregate
    if (project && project !== '—') {
      const pMap = ensureMap(projectAgg, day);
      let p = pMap.get(project);
      if (!p) {
        if (sign < 0) return;
        p = { costUSD: 0, tokens: 0, products: {} };
        pMap.set(project, p);
      }
      p.costUSD += sign * (costUSD ?? 0);
      p.tokens += sign * totalDelta;
      p.products[product] = (p.products[product] ?? 0) + sign * totalDelta;
      if (p.tokens <= 0 && p.costUSD <= 1e-9) {
        pMap.delete(project);
        if (pMap.size === 0) projectAgg.delete(day);
      }
    }
  }

  function applyFileAggDelta(state, entry, sign) {
    const key = `${entry.day}\0${entry.hour}\0${entry.account}\0${entry.modelId}\0${entry.project}`;
    let bucket = state.fileAgg.get(key);
    if (!bucket) {
      if (sign < 0) return;
      bucket = {
        day: entry.day,
        hour: entry.hour,
        account: entry.account,
        product: entry.product,
        modelId: entry.modelId,
        project: entry.project,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        pricedTokens: 0,
        unpricedTokens: 0,
        costUSD: 0,
        hasPrice: entry.hasPrice,
      };
      state.fileAgg.set(key, bucket);
    }
    bucket.inputTokens += sign * entry.inputTokens;
    bucket.outputTokens += sign * entry.outputTokens;
    bucket.cacheReadTokens += sign * entry.cacheReadTokens;
    bucket.cacheWriteTokens += sign * entry.cacheWriteTokens;
    bucket.pricedTokens += sign * entry.pricedTokens;
    bucket.unpricedTokens += sign * entry.unpricedTokens;
    bucket.costUSD += sign * (entry.costUSD ?? 0);
    if (sign > 0 && entry.hasPrice) bucket.hasPrice = true;

    if (
      bucket.inputTokens <= 0 &&
      bucket.outputTokens <= 0 &&
      bucket.cacheReadTokens <= 0 &&
      bucket.cacheWriteTokens <= 0
    ) {
      state.fileAgg.delete(key);
    }
  }

  function subtractFileFromGlobal(state) {
    for (const bucket of state.fileAgg.values()) {
      applyGlobalDelta(bucket, -1);
    }
    state.fileAgg.clear();
  }

  function pruneOldDays(minDayKey) {
    for (const day of modelAgg.keys()) {
      if (day < minDayKey) modelAgg.delete(day);
    }
    for (const day of projectAgg.keys()) {
      if (day < minDayKey) projectAgg.delete(day);
    }
    for (const day of hourAgg.keys()) {
      if (day < minDayKey) hourAgg.delete(day);
    }
    for (const state of files.values()) {
      for (const [k, bucket] of state.fileAgg.entries()) {
        if (bucket.day < minDayKey) state.fileAgg.delete(k);
      }
      if (state.dedup) {
        for (const [dk, entry] of state.dedup.entries()) {
          if (entry.day < minDayKey) state.dedup.delete(dk);
        }
      }
    }
  }

  function parseEventLine(line, state, minDayKey, fallbackLineNo) {
    if (!line || line[0] !== '{') return null;
    let obj;
    try {
      obj = JSON.parse(line);
    } catch {
      return null;
    }

    if (state.product === 'codex') return parseCodexLine(obj, state, minDayKey, fallbackLineNo);

    if (state.product === 'claude') {
      if (obj?.type !== 'assistant') return null;
      const usage = obj?.message?.usage;
      const rawModel = obj?.message?.model;
      if (!usage || !rawModel || rawModel === '<synthetic>') return null;

      const tsMs = obj.timestamp ? Date.parse(obj.timestamp) : NaN;
      if (!Number.isFinite(tsMs)) return null;
      noteActivity(state.account, tsMs);

      const day = tz.formatDay(tsMs);
      if (day < minDayKey) return null;
      const hour = tz.formatHour(tsMs);

      const inputTokens = Number(usage.input_tokens ?? 0) || 0;
      const cacheReadTokens = Number(usage.cache_read_input_tokens ?? 0) || 0;
      const outputTokens = Number(usage.output_tokens ?? 0) || 0;

      const cc = usage.cache_creation;
      let cacheWrite5mTokens = 0;
      let cacheWrite1hTokens = 0;
      if (
        cc &&
        typeof cc === 'object' &&
        (cc.ephemeral_5m_input_tokens != null || cc.ephemeral_1h_input_tokens != null)
      ) {
        cacheWrite5mTokens = Number(cc.ephemeral_5m_input_tokens ?? 0) || 0;
        cacheWrite1hTokens = Number(cc.ephemeral_1h_input_tokens ?? 0) || 0;
      } else {
        cacheWrite5mTokens = Number(usage.cache_creation_input_tokens ?? 0) || 0;
        cacheWrite1hTokens = 0;
      }
      const cacheWriteTokens = cacheWrite5mTokens + cacheWrite1hTokens;
      const totalTokens = inputTokens + outputTokens + cacheReadTokens + cacheWriteTokens;

      const speed = usage.speed ?? obj.speed;
      const inferenceGeo = usage.inference_geo ?? obj.inference_geo;
      const modelId = normalizeModelId(rawModel);

      const costUSD = computeUsageCostUSD({
        provider: 'claude',
        modelId,
        inputTokens,
        cacheWrite5mTokens,
        cacheWrite1hTokens,
        cacheReadTokens,
        outputTokens,
        speed,
        inferenceGeo,
      });

      const hasPrice = costUSD != null;
      const msgId = obj.message.id ? String(obj.message.id) : '';
      const reqId = obj.requestId ? String(obj.requestId) : '';
      const dedupKey = msgId && reqId ? `${msgId}:${reqId}` : `${msgId || obj.uuid || 'c'}:${reqId || fallbackLineNo}`;
      const project = normalizeProjectName(obj.cwd, homeDir);

      return {
        dedupKey,
        day,
        hour,
        account: state.account,
        product: 'claude',
        modelId,
        project,
        inputTokens,
        outputTokens,
        cacheReadTokens,
        cacheWriteTokens,
        pricedTokens: hasPrice ? totalTokens : 0,
        unpricedTokens: hasPrice ? 0 : totalTokens,
        costUSD: hasPrice ? costUSD : 0,
        hasPrice,
      };
    }

    // Antigravity transcript (`PLANNER_RESPONSE`)
    if (obj?.type !== 'PLANNER_RESPONSE') return null;
    const rawModel = obj?.model;
    if (!rawModel || typeof rawModel !== 'string') return null;

    const tsMs = obj.created_at ? Date.parse(obj.created_at) : NaN;
    if (!Number.isFinite(tsMs)) return null;
    noteActivity(state.account, tsMs);

    const day = tz.formatDay(tsMs);
    if (day < minDayKey) return null;
    const hour = tz.formatHour(tsMs);

    const inputTokens = Number(obj.input_tokens ?? 0) || 0;
    const cacheReadTokens = Number(obj.cache_read_tokens ?? 0) || 0;
    const outputTokens = Number(obj.output_tokens ?? 0) || 0;
    const cacheWriteTokens = 0;
    const totalTokens = inputTokens + outputTokens + cacheReadTokens;

    const modelId = normalizeModelId(rawModel);
    const costUSD = computeUsageCostUSD({
      provider: 'antigravity',
      modelId,
      inputTokens,
      cacheWrite5mTokens: 0,
      cacheWrite1hTokens: 0,
      cacheReadTokens,
      outputTokens,
    });

    const hasPrice = costUSD != null;
    const stepIdx = obj.step_index != null ? String(obj.step_index) : String(fallbackLineNo);
    const dedupKey = `${state.convId || 'agy'}:${stepIdx}`;
    const project = agyProjectsFor(state.home).get(state.convId);

    return {
      dedupKey,
      day,
      hour,
      account: state.account,
      product: 'antigravity',
      modelId,
      project,
      inputTokens,
      outputTokens,
      cacheReadTokens,
      cacheWriteTokens,
      pricedTokens: hasPrice ? totalTokens : 0,
      unpricedTokens: hasPrice ? 0 : totalTokens,
      costUSD: hasPrice ? costUSD : 0,
      hasPrice,
    };
  }

  /**
   * Codex rollout: one `token_usage_record` per model response (`response_id` dedups replays).
   * Its `input_tokens` include the cached ones, as in the OpenAI API; `output_tokens` include
   * reasoning. The working folder comes from `session_meta` / `turn_context` earlier in the file.
   */
  function parseCodexLine(obj, state, minDayKey, fallbackLineNo) {
    const type = obj?.type;
    if (type === 'session_meta' || type === 'turn_context') {
      if (typeof obj.payload?.cwd === 'string') state.cwd = obj.payload.cwd;
      return null;
    }
    if (type !== 'token_usage_record') return null;
    const p = obj.payload;
    const u = p?.usage;
    if (!u || typeof p.model !== 'string' || !p.model) return null;

    const tsMs = obj.timestamp ? Date.parse(obj.timestamp) : NaN;
    if (!Number.isFinite(tsMs)) return null;
    noteActivity(state.account, tsMs);
    const day = tz.formatDay(tsMs);
    if (day < minDayKey) return null;
    const hour = tz.formatHour(tsMs);

    const cachedTokens = Number(u.cached_input_tokens ?? 0) || 0;
    const inputTokens = Math.max(0, (Number(u.input_tokens ?? 0) || 0) - cachedTokens);
    const cacheReadTokens = cachedTokens;
    const cacheWriteTokens = Number(u.cache_write_input_tokens ?? 0) || 0;
    const outputTokens = Number(u.output_tokens ?? 0) || 0;
    const totalTokens = inputTokens + cacheReadTokens + cacheWriteTokens + outputTokens;

    const modelId = normalizeModelId(p.model);
    const costUSD = computeUsageCostUSD({
      provider: 'codex',
      modelId,
      inputTokens,
      cacheWrite5mTokens: cacheWriteTokens,
      cacheWrite1hTokens: 0,
      cacheReadTokens,
      outputTokens,
    });
    const hasPrice = costUSD != null;

    return {
      dedupKey: p.response_id ? String(p.response_id) : `${p.turn_id || 'cx'}:${fallbackLineNo}`,
      day,
      hour,
      account: state.account,
      product: 'codex',
      modelId,
      project: normalizeProjectName(state.cwd, homeDir),
      inputTokens,
      outputTokens,
      cacheReadTokens,
      cacheWriteTokens,
      pricedTokens: hasPrice ? totalTokens : 0,
      unpricedTokens: hasPrice ? 0 : totalTokens,
      costUSD: hasPrice ? costUSD : 0,
      hasPrice,
    };
  }

  function commitEntry(state, entry) {
    state.linesWithUsage += 1;
    if (!state.dedup) {
      state.dedup = new Map();
    }
    const prev = state.dedup.get(entry.dedupKey);
    if (prev) {
      // Keep the record with the highest outputTokens (last wins on tie).
      if (entry.outputTokens < prev.outputTokens) {
        return;
      }
      applyGlobalDelta(prev, -1);
      applyFileAggDelta(state, prev, -1);
    } else {
      state.uniqueMessages += 1;
    }
    state.dedup.set(entry.dedupKey, entry);
    applyGlobalDelta(entry, 1);
    applyFileAggDelta(state, entry, 1);
  }

  async function processFile(filePath, candidate, stat, minDayKey, nowMs) {
    const { account, product, convId, home } = candidate;
    let state = files.get(filePath);
    const needsReset =
      !state ||
      state.account !== account ||
      stat.ino !== state.ino ||
      stat.size < state.size ||
      (state.dedup === null && stat.size > state.size);

    if (needsReset) {
      if (state) {
        subtractFileFromGlobal(state);
      }
      state = {
        account,
        product,
        home,
        convId,
        cwd: null,
        ino: stat.ino,
        size: 0,
        mtimeMs: stat.mtimeMs,
        offset: 0,
        partialLine: '',
        dedup: new Map(),
        fileAgg: new Map(),
        linesWithUsage: 0,
        uniqueMessages: 0,
      };
      files.set(filePath, state);
    } else {
      state.convId = convId;
      // Unchanged file: zero reads.
      if (stat.size === state.size && stat.mtimeMs === state.mtimeMs) {
        if (state.dedup && nowMs - stat.mtimeMs > STALE_DEDUP_MS) {
          state.dedup = null;
        }
        return false;
      }
      // File grew: ensure dedup map exists (handled by needsReset above if evicted).
      if (stat.size === state.size) {
        state.mtimeMs = stat.mtimeMs;
        if (state.dedup && nowMs - stat.mtimeMs > STALE_DEDUP_MS) {
          state.dedup = null;
        }
        return false;
      }
    }

    let modified = false;
    let fh;
    try {
      fh = await fs.open(filePath, 'r');
      const decoder = new StringDecoder('utf8');
      const readBuf = Buffer.allocUnsafe(Math.min(chunkBytes, Math.max(1, stat.size - state.offset)));
      let pos = state.offset;
      let carry = state.partialLine;
      let linesSinceYield = 0;

      while (pos < stat.size) {
        const toRead = Math.min(readBuf.length, stat.size - pos);
        const { bytesRead } = await fh.read(readBuf, 0, toRead, pos);
        if (bytesRead <= 0) break;
        pos += bytesRead;

        const text = carry + decoder.write(readBuf.subarray(0, bytesRead));
        let lineStart = 0;
        let lineIdx = 0;
        let nl = text.indexOf('\n', lineStart);
        while (nl !== -1) {
          const line = text.slice(lineStart, nl).trim();
          lineStart = nl + 1;
          if (line) {
            const entry = parseEventLine(line, state, minDayKey, `${pos}:${lineIdx}`);
            if (entry) {
              commitEntry(state, entry);
              modified = true;
            }
          }
          lineIdx += 1;
          linesSinceYield += 1;
          if (linesSinceYield >= YIELD_EVERY_LINES) {
            linesSinceYield = 0;
            await yieldLoop();
          }
          nl = text.indexOf('\n', lineStart);
        }
        carry = lineStart < text.length ? text.slice(lineStart) : '';

        if (pos < stat.size) {
          await yieldLoop();
        }
      }

      // Preserve undecoded trailing multi-byte UTF-8 sequence plus any partial line without '\n'.
      state.partialLine = carry + decoder.end();
      state.offset = pos;
      state.size = stat.size;
      state.mtimeMs = stat.mtimeMs;
    } catch {
      // ignore transient read errors (file rotated/deleted mid-scan)
    } finally {
      if (fh) await fh.close().catch(() => {});
    }

    if (state.dedup && nowMs - stat.mtimeMs > STALE_DEDUP_MS) {
      state.dedup = null;
    }
    return modified;
  }

  function refreshAggregateStats() {
    for (const key of Object.values(PRODUCT_STAT_KEYS)) {
      lastScanStats[`${key}Lines`] = 0;
      lastScanStats[`${key}Unique`] = 0;
    }
    for (const s of files.values()) {
      const key = PRODUCT_STAT_KEYS[s.product];
      if (!key) continue;
      lastScanStats[`${key}Lines`] += s.linesWithUsage;
      lastScanStats[`${key}Unique`] += s.uniqueMessages;
    }
  }

  async function runScan() {
    const t0 = performance.now();
    const nowMs = nowFn();
    const todayYmd = tz.formatDay(nowMs);
    const dayKeys = buildDayKeys(todayYmd, WINDOW_DAYS);
    const minDayKey = dayKeys[0] || todayYmd;

    pruneOldDays(minDayKey);

    const candidates = [];
    for (const account of listAccounts()) {
      const before = candidates.length;
      if (account.product === 'claude') {
        await walkJsonlFiles(path.join(account.home, 'projects'), account, candidates);
      } else if (account.product === 'codex') {
        await walkJsonlFiles(path.join(account.home, 'sessions'), account, candidates);
        await walkJsonlFiles(path.join(account.home, 'archived_sessions'), account, candidates);
      } else if (account.product === 'antigravity') {
        await agyProjectsFor(account.home).refresh();
        await discoverAgyTranscripts(account.home, account, candidates);
      }
      for (let i = before; i < candidates.length; i++) candidates[i].home = account.home;
    }

    const seenPaths = new Set();
    let changed = false;

    for (const c of candidates) {
      seenPaths.add(c.filePath);
    }

    // Remove deleted files and subtract their contributions.
    for (const [trackedPath, trackedState] of Array.from(files.entries())) {
      if (!seenPaths.has(trackedPath)) {
        subtractFileFromGlobal(trackedState);
        files.delete(trackedPath);
        changed = true;
      }
    }

    const isInitial = !hasCompletedInitialScan;
    if (isInitial) {
      scanningState = { filesDone: 0, filesTotal: candidates.length };
      recomputeVersionHash();
      onProgress?.();
    }

    let lastProgressAt = performance.now();
    for (let i = 0; i < candidates.length; i++) {
      const c = candidates[i];
      const st = c.stat ?? (await statSafe(c.filePath));
      if (st && st.isFile()) {
        const didModify = await processFile(c.filePath, c, st, minDayKey, nowMs);
        if (didModify) changed = true;
      }
      if (isInitial) {
        scanningState.filesDone = i + 1;
        const elapsedSinceProgress = performance.now() - lastProgressAt;
        if (i + 1 === candidates.length || (i + 1) % 4 === 0 || elapsedSinceProgress >= PROGRESS_INTERVAL_MS) {
          lastProgressAt = performance.now();
          recomputeVersionHash();
          onProgress?.();
        }
      }
      await yieldLoop();
    }

    if (isInitial) {
      hasCompletedInitialScan = true;
      scanningState = null;
      lastScanStats.initialScanMs = Math.round((performance.now() - t0) * 10) / 10;
    }
    lastScanStats.lastScanMs = Math.round((performance.now() - t0) * 10) / 10;

    refreshAggregateStats();
    recomputeVersionHash();

    if (debug) {
      process.stderr.write(
        `[usageLedger] ${isInitial ? 'initial' : 'incremental'} scan ${lastScanStats.lastScanMs}ms ` +
          `files=${candidates.length} changed=${changed} ` +
          `claude=${lastScanStats.claudeUnique}/${lastScanStats.claudeLines} ` +
          `agy=${lastScanStats.agyUnique}/${lastScanStats.agyLines} ` +
          `codex=${lastScanStats.codexUnique}/${lastScanStats.codexLines}\n`
      );
    }

    return getSummary();
  }

  function buildRangeSummary(dayKeysSlice) {
    const total = createEmptyTotals();
    // Every current account appears, at zero when it has no usage in the range.
    const byAccount = {};
    for (const a of listAccounts()) byAccount[a.id] = createEmptyTotals();
    // The same model used from two accounts of one product is one entry in the top list.
    const modelMap = new Map();
    const projMap = new Map();

    for (const day of dayKeysSlice) {
      const accMap = modelAgg.get(day);
      if (accMap) {
        for (const [accountId, mMap] of accMap.entries()) {
          if (!byAccount[accountId]) byAccount[accountId] = createEmptyTotals();
          for (const [modelId, m] of mMap.entries()) {
            addIntoTotals(total, m, 1);
            addIntoTotals(byAccount[accountId], m, 1);

            const mKey = `${m.product}\0${modelId}`;
            let acc = modelMap.get(mKey);
            if (!acc) {
              acc = {
                provider: m.product,
                modelId,
                displayName: modelDisplayName(m.product, modelId),
                costUSD: 0,
                hasPrice: false,
                tokens: 0,
                inputTokens: 0,
                outputTokens: 0,
                cacheReadTokens: 0,
                cacheWriteTokens: 0,
              };
              modelMap.set(mKey, acc);
            }
            const tok = m.inputTokens + m.outputTokens + m.cacheReadTokens + m.cacheWriteTokens;
            acc.tokens += tok;
            acc.inputTokens += m.inputTokens;
            acc.outputTokens += m.outputTokens;
            acc.cacheReadTokens += m.cacheReadTokens;
            acc.cacheWriteTokens += m.cacheWriteTokens;
            acc.costUSD += m.costUSD;
            if (m.hasPrice) acc.hasPrice = true;
          }
        }
      }

      const pDayMap = projectAgg.get(day);
      if (pDayMap) {
        for (const [name, p] of pDayMap.entries()) {
          let acc = projMap.get(name);
          if (!acc) {
            acc = { name, costUSD: 0, tokens: 0, products: {} };
            projMap.set(name, acc);
          }
          acc.costUSD += p.costUSD;
          acc.tokens += p.tokens;
          for (const [product, tokens] of Object.entries(p.products)) {
            acc.products[product] = (acc.products[product] ?? 0) + tokens;
          }
        }
      }
    }

    const models = Array.from(modelMap.values())
      .map((m) => ({
        provider: m.provider,
        modelId: m.modelId,
        displayName: m.displayName,
        costUSD: m.hasPrice ? Math.round(m.costUSD * 10_000) / 10_000 : null,
        tokens: m.tokens,
        inputTokens: m.inputTokens,
        outputTokens: m.outputTokens,
        cacheReadTokens: m.cacheReadTokens,
        cacheWriteTokens: m.cacheWriteTokens,
      }))
      .sort((a, b) => {
        const aPriced = a.costUSD != null;
        const bPriced = b.costUSD != null;
        if (aPriced !== bPriced) return aPriced ? -1 : 1;
        if (aPriced && bPriced && b.costUSD !== a.costUSD) return b.costUSD - a.costUSD;
        return b.tokens - a.tokens;
      })
      .slice(0, 10);

    const projects = Array.from(projMap.values())
      .map((p) => {
        const providers = Object.entries(p.products)
          .filter(([, tokens]) => tokens > 0)
          .map(([product]) => product);
        return {
          name: p.name,
          costUSD: Math.round(p.costUSD * 10_000) / 10_000,
          tokens: p.tokens,
          providers,
        };
      })
      .sort((a, b) => {
        if (b.costUSD !== a.costUSD) return b.costUSD - a.costUSD;
        return b.tokens - a.tokens;
      })
      .slice(0, 10);

    total.costUSD = Math.round(total.costUSD * 10_000) / 10_000;
    for (const totals of Object.values(byAccount)) {
      totals.costUSD = Math.round(totals.costUSD * 10_000) / 10_000;
    }

    return { total, byAccount, models, projects };
  }

  function getSummary() {
    const nowMs = nowFn();
    const todayYmd = tz.formatDay(nowMs);
    if (lastSummary && lastSummaryToday === todayYmd && lastSummaryVersion === lastVersionHash) {
      return lastSummary;
    }

    const dayKeys = buildDayKeys(todayYmd, WINDOW_DAYS);
    const ranges = {
      today: buildRangeSummary(dayKeys.slice(-1)),
      '7d': buildRangeSummary(dayKeys.slice(-7)),
      '30d': buildRangeSummary(dayKeys.slice(-30)),
    };

    const days = [];
    let totalUSD = 0;
    let activeDays = 0;
    let busiestDay = null;

    for (const date of dayKeys) {
      let costUSD = 0;
      let tokens = 0;
      const provMap = modelAgg.get(date);
      if (provMap) {
        for (const mMap of provMap.values()) {
          for (const m of mMap.values()) {
            costUSD += m.costUSD;
            tokens += m.inputTokens + m.outputTokens + m.cacheReadTokens + m.cacheWriteTokens;
          }
        }
      }
      costUSD = Math.round(costUSD * 10_000) / 10_000;
      const dayObj = { date, costUSD, tokens };
      days.push(dayObj);
      totalUSD += costUSD;
      if (tokens > 0 || costUSD > 0) {
        activeDays += 1;
        if (
          !busiestDay ||
          costUSD > busiestDay.costUSD ||
          (costUSD === busiestDay.costUSD && tokens > busiestDay.tokens)
        ) {
          busiestDay = dayObj;
        }
      }
    }

    // Streak: today counts if active; otherwise end at yesterday.
    let streak = 0;
    let idx = days.length - 1;
    if (idx >= 0 && !(days[idx].tokens > 0 || days[idx].costUSD > 0)) {
      idx -= 1;
    }
    while (idx >= 0 && (days[idx].tokens > 0 || days[idx].costUSD > 0)) {
      streak += 1;
      idx -= 1;
    }

    const todayHours = hourAgg.get(todayYmd);
    const round4 = (v) => Math.max(0, Math.round(v * 10_000) / 10_000);
    const hourly = new Array(24);
    for (let hour = 0; hour < 24; hour++) {
      const byAccount = {};
      for (const [accountId, costs] of todayHours?.byAccount ?? []) {
        const usd = round4(costs[hour]);
        if (usd > 0) byAccount[accountId] = usd;
      }
      hourly[hour] = {
        hour,
        byAccount,
        tokens: todayHours ? Math.max(0, Math.round(todayHours.tokens[hour])) : 0,
      };
    }

    const summary = {
      generatedAt: new Date(nowMs).toISOString(),
      timeZone: tz.timeZone,
      ranges,
      hourly,
      activity: {
        days,
        totalUSD: Math.round(totalUSD * 10_000) / 10_000,
        activeDays,
        busiestDay,
        streak,
      },
      ...(scanningState ? { scanning: { ...scanningState } } : {}),
    };

    lastSummary = summary;
    lastSummaryToday = todayYmd;
    lastSummaryVersion = lastVersionHash;
    return summary;
  }

  return {
    scan() {
      if (scanPromise) return scanPromise;
      scanPromise = runScan().finally(() => {
        scanPromise = null;
      });
      return scanPromise;
    },
    getSummary,
    getVersionHash() {
      return lastVersionHash;
    },
    /** account id -> newest usage event (ms). */
    getLastActivityMs() {
      return Object.fromEntries(lastActivityMs);
    },
    /** Replaces the account list; the next scan drops files of removed accounts. */
    setAccounts(next) {
      accountsSource = next;
    },
    getStats() {
      return { ...lastScanStats };
    },
    isScanning() {
      return Boolean(scanningState);
    },
  };
}
