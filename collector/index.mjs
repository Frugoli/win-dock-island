#!/usr/bin/env node
/**
 * Persistent WSL2/Linux telemetry daemon for Win Dynamic Island.
 * Emits NDJSON snapshots to stdout and reads JSON commands from stdin.
 */
import crypto from 'node:crypto';
import fs from 'node:fs/promises';
import path from 'node:path';
import readline from 'node:readline';
import { fileURLToPath } from 'node:url';
import {
  accountsConfigPath,
  applyAccountCommand,
  displayHome,
  emptyAccountsConfig,
  loadAccountsConfig,
  resolveAccounts,
  saveAccountsConfig,
} from './accounts.mjs';
import { collectClaudeSnapshot, createClaudeCollectorState } from './claudeCollector.mjs';
import { collectAntigravitySnapshot } from './antigravityCollector.mjs';
import { collectCodexSnapshot, createCodexCollectorState } from './codexCollector.mjs';
import { HookTaskTracker, startHookServer } from './hookServer.mjs';
import { getHooksConfigPaths, getHooksStatus, installAllHooks } from './install-hooks.mjs';
import { createUsageLedger } from './usageLedger.mjs';

const __filename = fileURLToPath(import.meta.url);
const HOOK_PORT = Number(process.env.ISLAND_HOOK_PORT || 47822);
const FAST_TICK_MS = 5_000; // Local tasks & transcripts refresh every 5s
const HOOKS_CHECK_MS = 60_000; // Slow hooks status check cadence (60s, mtime-cached)
const LEDGER_SCAN_MS = 60_000; // Incremental transcript ledger scan cadence (60s)
const LEDGER_HOOK_DEBOUNCE_MS = 3_000; // Debounced ledger scan after Stop/PostToolUse
const HOOK_SUPPRESS_TRANSCRIPT_MS = 10 * 60 * 1000; // Suppress transcript fallback for 10 min after any hook event (A7)
const EMIT_THROTTLE_MS = 200; // P1: trailing throttle (<= 5 snapshots/s under hook bursts)
const HEARTBEAT_MS = 45_000; // P1: lightweight timestamp refresh every 45s when idle
const ACCOUNTS_DETECT_MS = 60_000; // Re-detect standard homes (a product installed later shows up)
const ACCOUNTS_FILE = accountsConfigPath();

let quotaIntervalMs = Number(process.env.ISLAND_POLL_MS || 180_000);
let hookServerOnline = false;
let lastHooksStatus = null;
let lastHooksCheckedAt = 0;
let lastHooksMtimeKey = null;
let accountsConfig = emptyAccountsConfig();
let accounts = []; // resolved: [{ id, product, label, home, custom, tone }]
let hiddenAccounts = [];
let pinnedAccounts = [];
let lastAccountsDetectedAt = 0;
// account id -> { product, home, caches, snapshot, transcriptTasks, latestTranscriptMtimeMs }
const accountRuntime = new Map();
let collectedOnce = false;
let collectInFlight = false;
let pendingForce = false;
let lastLedgerScannedAt = 0;
let lastEmittedUsageHash = '';
let ledgerDebounceTimer = null;

const usageLedger = createUsageLedger({
  accounts: () => accounts,
  onProgress: () => {
    emitCurrentSnapshot();
  },
});

function scheduleLedgerScan(delayMs = LEDGER_HOOK_DEBOUNCE_MS) {
  if (ledgerDebounceTimer) clearTimeout(ledgerDebounceTimer);
  ledgerDebounceTimer = setTimeout(() => {
    ledgerDebounceTimer = null;
    lastLedgerScannedAt = Date.now();
    void usageLedger.scan().then(() => {
      emitCurrentSnapshot();
    });
  }, delayMs);
  if (typeof ledgerDebounceTimer.unref === 'function') ledgerDebounceTimer.unref();
}

function triggerLedgerScanIfDue(force = false) {
  const now = Date.now();
  if (!force && now - lastLedgerScannedAt < LEDGER_SCAN_MS) return;
  lastLedgerScannedAt = now;
  void usageLedger.scan().then(() => {
    emitCurrentSnapshot();
  });
}

async function statSig(p) {
  try {
    const st = await fs.stat(p);
    return `${st.mtimeMs}:${st.size}`;
  } catch {
    return 'none';
  }
}

async function getHooksMtimeKey() {
  const sigs = await Promise.all(getHooksConfigPaths(accounts).map(statSig));
  return `${accounts.map((a) => a.id).join(',')}|${sigs.join('|')}`;
}

async function refreshHooksStatus({ force = false } = {}) {
  const now = Date.now();
  if (!force && lastHooksStatus && now - lastHooksCheckedAt < HOOKS_CHECK_MS) {
    return lastHooksStatus;
  }
  const mtimeKey = await getHooksMtimeKey();
  if (!force && lastHooksStatus && mtimeKey === lastHooksMtimeKey) {
    lastHooksCheckedAt = now;
    return lastHooksStatus;
  }
  try {
    lastHooksStatus = await getHooksStatus(accounts);
    lastHooksMtimeKey = mtimeKey;
    lastHooksCheckedAt = now;
  } catch {
    // Keep previous hooks status if inspection fails unexpectedly
  }
  return lastHooksStatus;
}

function emit(obj) {
  process.stdout.write(`${JSON.stringify(obj)}\n`);
}

const PERF_EMIT_LOG = /^(1|true|yes)$/i.test(process.env.ISLAND_PERF_EMIT || '');
const PERF_MEM_LOG = /^(1|true|yes)$/i.test(process.env.ISLAND_PERF_MEM || '');

if (PERF_MEM_LOG) {
  const memTimer = setInterval(() => {
    const m = process.memoryUsage();
    const mb = (n) => (n / (1024 * 1024)).toFixed(1);
    process.stderr.write(
      `[collector:mem] ${new Date().toISOString()} rss=${mb(m.rss)}MB heapUsed=${mb(m.heapUsed)}MB heapTotal=${mb(m.heapTotal)}MB external=${mb(m.external)}MB\n`
    );
  }, 60_000);
  if (typeof memTimer.unref === 'function') memTimer.unref();
}

export function hashSnapshotContent(data, usageHash = null) {
  if (!data || typeof data !== 'object') return '';
  const stripProvider = (p) => {
    if (!p || typeof p !== 'object') return p;
    const { lastUpdatedAt, ...rest } = p;
    return rest;
  };
  const { timestamp, accounts: accountList, usage, ...rest } = data;
  const canonicalUsage =
    usageHash != null
      ? usageHash
      : usage && typeof usage === 'object'
        ? { ...usage, generatedAt: undefined }
        : undefined;
  const canonical = JSON.stringify({
    ...rest,
    accounts: Array.isArray(accountList) ? accountList.map(stripProvider) : accountList,
    ...(canonicalUsage !== undefined ? { usage: canonicalUsage } : {}),
  });
  return crypto.createHash('sha1').update(canonical).digest('hex');
}

export function createSnapshotEmitter({
  emitFn,
  throttleMs = EMIT_THROTTLE_MS,
  heartbeatMs = HEARTBEAT_MS,
  heartbeatMode = 'snapshot',
  usageHashFn = null,
  onSnapshotEmitted = null,
  nowFn = Date.now,
}) {
  let lastHash = null;
  let lastEmitAt = 0;
  let trailingTimer = null;
  let pendingBuilder = null;
  let pendingForceEmit = false;

  const flush = (builder, forceEmit) => {
    const data = builder();
    if (!data) return false;
    const now = nowFn();
    const usageHash = typeof usageHashFn === 'function' ? usageHashFn() : null;
    const hash = hashSnapshotContent(data, usageHash);
    const changed = hash !== lastHash;
    const heartbeatDue = lastEmitAt === 0 || now - lastEmitAt >= heartbeatMs;

    if (!changed && !heartbeatDue && !forceEmit) {
      return false;
    }

    lastEmitAt = now;
    if (!changed && !forceEmit && heartbeatMode === 'lightweight') {
      if (PERF_EMIT_LOG) {
        process.stderr.write(`[collector:emit] ${new Date(now).toISOString()} heartbeat\n`);
      }
      emitFn({ type: 'heartbeat', timestamp: data.timestamp ?? new Date(now).toISOString() });
      return true;
    }

    lastHash = hash;
    if (PERF_EMIT_LOG) {
      const reason = forceEmit ? 'forced' : changed ? 'changed' : 'heartbeat-snapshot';
      process.stderr.write(`[collector:emit] ${new Date(now).toISOString()} snapshot (${reason})\n`);
    }
    if (typeof onSnapshotEmitted === 'function') {
      onSnapshotEmitted(usageHash);
    }
    emitFn({ type: 'snapshot', data });
    return true;
  };

  const requestEmit = (builder, { forceEmit = false } = {}) => {
    const now = nowFn();
    const elapsed = lastEmitAt === 0 ? throttleMs : now - lastEmitAt;

    if (elapsed >= throttleMs) {
      if (trailingTimer) {
        clearTimeout(trailingTimer);
        trailingTimer = null;
      }
      pendingBuilder = null;
      pendingForceEmit = false;
      return flush(builder, forceEmit);
    }

    pendingBuilder = builder;
    if (forceEmit) pendingForceEmit = true;

    if (!trailingTimer) {
      const waitMs = Math.max(1, throttleMs - elapsed);
      trailingTimer = setTimeout(() => {
        trailingTimer = null;
        const nextBuilder = pendingBuilder;
        const nextForce = pendingForceEmit;
        pendingBuilder = null;
        pendingForceEmit = false;
        if (nextBuilder) {
          flush(nextBuilder, nextForce);
        }
      }, waitMs);
    }
    return false;
  };

  const dispose = () => {
    if (trailingTimer) {
      clearTimeout(trailingTimer);
      trailingTimer = null;
    }
    pendingBuilder = null;
    pendingForceEmit = false;
  };

  return { requestEmit, dispose };
}

export function mergeTasks(hookTasks, transcriptTasks, trackerRef = null) {
  const result = [...hookTasks];
  const accountOf = (t) => t.accountId ?? t.provider;
  const accountsWithHooks = new Set(hookTasks.map(accountOf));
  for (const t of transcriptTasks) {
    // Prefer real-time hooks when present or when hooks were active recently for this account (A7)
    const suppressedByRecentHook =
      trackerRef && typeof trackerRef.hasRecentHook === 'function'
        ? trackerRef.hasRecentHook(accountOf(t), HOOK_SUPPRESS_TRANSCRIPT_MS)
        : false;
    if (!accountsWithHooks.has(accountOf(t)) && !suppressedByRecentHook) {
      result.push(t);
    }
  }
  return result.sort((a, b) => new Date(b.updatedAt).getTime() - new Date(a.updatedAt).getTime());
}

function buildLastActivityAt() {
  const ledgerMs = usageLedger.getLastActivityMs();
  const out = {};
  for (const a of accounts) {
    const ms = Math.max(
      ledgerMs[a.id] || 0,
      tracker.getLastActivityMs(a.id) || 0,
      accountRuntime.get(a.id)?.latestTranscriptMtimeMs || 0
    );
    if (ms > 0) out[a.id] = new Date(ms).toISOString();
  }
  return out;
}

/** One account as the UI sees it: its quota snapshot plus who it is. */
function buildAccountSnapshot(account) {
  const runtime = accountRuntime.get(account.id);
  const base = runtime?.snapshot ?? {
    provider: account.product,
    name: account.label,
    status: 'offline',
    statusMessage: 'Lendo dados da conta...',
    sessionLimit: null,
    weeklyLimit: null,
    extraBuckets: [],
    models: [],
    lastUpdatedAt: null,
  };
  return {
    ...base,
    id: account.id,
    provider: account.product,
    label: account.label,
    home: displayHome(account.home),
    custom: account.custom,
    tone: account.tone,
    hooks: lastHooksStatus?.[account.id] ?? undefined,
  };
}

function buildSnapshotData() {
  if (!collectedOnce) return null;
  const isWsl = Boolean(process.env.WSL_DISTRO_NAME);
  const usageHash = usageLedger.getVersionHash();
  const includeUsage = usageHash !== lastEmittedUsageHash;
  const usage = includeUsage ? usageLedger.getSummary() : undefined;
  return {
    timestamp: new Date().toISOString(),
    environment: isWsl ? 'wsl2' : 'linux',
    wslDistro: process.env.WSL_DISTRO_NAME || undefined,
    hookServerOnline,
    accounts: accounts.map(buildAccountSnapshot),
    hiddenAccounts: hiddenAccounts.map((a) => ({
      id: a.id,
      provider: a.product,
      label: a.label,
      home: displayHome(a.home),
    })),
    pinned: pinnedAccounts,
    tasks: mergeTasks(
      tracker.getActiveTasks().filter((t) => accountRuntime.has(t.accountId)),
      accounts.flatMap((a) => accountRuntime.get(a.id)?.transcriptTasks ?? []),
      tracker
    ),
    lastActivityAt: buildLastActivityAt(),
    ...(usage ? { usage } : {}),
  };
}

const snapshotEmitter = createSnapshotEmitter({
  emitFn: emit,
  heartbeatMode: 'lightweight',
  usageHashFn: () => usageLedger.getVersionHash(),
  onSnapshotEmitted: (usageHash) => {
    if (usageHash != null) {
      lastEmittedUsageHash = usageHash;
    }
  },
});

function emitCurrentSnapshot({ forceEmit = false } = {}) {
  if (!collectedOnce) return;
  snapshotEmitter.requestEmit(buildSnapshotData, { forceEmit });
}

const tracker = new HookTaskTracker((info) => {
  emitCurrentSnapshot();
  if (info && (info.event === 'Stop' || info.event === 'PostToolUse')) {
    scheduleLedgerScan(LEDGER_HOOK_DEBOUNCE_MS);
  }
});

export function createCollectionRunner(collectFn) {
  let inFlight = false;
  let queuedForce = false;

  const run = async (force = false) => {
    if (inFlight) {
      if (force) queuedForce = true;
      return;
    }
    inFlight = true;
    try {
      await collectFn(force);
    } finally {
      inFlight = false;
      if (queuedForce) {
        queuedForce = false;
        void run(true);
      }
    }
  };

  return { run };
}

function runtimeFor(account) {
  let rt = accountRuntime.get(account.id);
  if (!rt || rt.product !== account.product || rt.home !== account.home) {
    rt = {
      product: account.product,
      home: account.home,
      caches:
        account.product === 'claude'
          ? createClaudeCollectorState()
          : account.product === 'codex'
            ? createCodexCollectorState()
            : null,
      snapshot: null,
      transcriptTasks: [],
      latestTranscriptMtimeMs: 0,
    };
    accountRuntime.set(account.id, rt);
  }
  return rt;
}

async function collectAccount(account, force) {
  const rt = runtimeFor(account);
  let res;
  if (account.product === 'claude') {
    res = await collectClaudeSnapshot({
      force,
      pollIntervalMs: quotaIntervalMs,
      claudeDir: account.home,
      state: rt.caches,
    });
  } else if (account.product === 'codex') {
    res = await collectCodexSnapshot({ codexHome: account.home, state: rt.caches });
  } else {
    res = await collectAntigravitySnapshot({ force, pollIntervalMs: quotaIntervalMs, agyBase: account.home });
  }
  rt.snapshot = res.snapshot;
  rt.transcriptTasks = res.transcriptTasks.map((t) => ({ ...t, accountId: account.id }));
  rt.latestTranscriptMtimeMs = res.latestTranscriptMtimeMs || 0;
}

/** Reads accounts.json and re-detects standard homes; drops caches of accounts that left. */
async function reloadAccounts() {
  accountsConfig = await loadAccountsConfig(ACCOUNTS_FILE);
  const resolved = await resolveAccounts(accountsConfig);
  accounts = resolved.accounts;
  hiddenAccounts = resolved.hidden;
  pinnedAccounts = resolved.pinned;
  lastAccountsDetectedAt = Date.now();
  const ids = new Set(accounts.map((a) => a.id));
  for (const id of accountRuntime.keys()) {
    if (!ids.has(id)) accountRuntime.delete(id);
  }
}

async function runCollection(force = false) {
  if (collectInFlight) {
    if (force) pendingForce = true;
    return;
  }
  collectInFlight = true;
  try {
    if (force || Date.now() - lastAccountsDetectedAt >= ACCOUNTS_DETECT_MS) {
      await reloadAccounts();
    }
    // One failing account must not hide the others.
    await Promise.all([
      ...accounts.map((a) =>
        collectAccount(a, force).catch((err) => {
          const rt = runtimeFor(a);
          rt.snapshot = {
            ...(rt.snapshot ?? {}),
            provider: a.product,
            name: a.label,
            status: 'error',
            statusMessage: String(err?.message || 'Falha ao ler a conta').slice(0, 120),
            sessionLimit: rt.snapshot?.sessionLimit ?? null,
            weeklyLimit: rt.snapshot?.weeklyLimit ?? null,
            extraBuckets: rt.snapshot?.extraBuckets ?? [],
            models: rt.snapshot?.models ?? [],
            lastUpdatedAt: new Date().toISOString(),
          };
        })
      ),
      refreshHooksStatus({ force }),
    ]);
    collectedOnce = true;
    triggerLedgerScanIfDue(force);
    emitCurrentSnapshot({ forceEmit: force });
  } catch (err) {
    emit({ type: 'error', message: err?.message || 'Collection failed' });
  } finally {
    collectInFlight = false;
    if (pendingForce) {
      pendingForce = false;
      void runCollection(true);
    }
  }
}

/** `accounts` command from the UI: change accounts.json, then show the result right away. */
async function handleAccountCommand(msg) {
  const res = await applyAccountCommand(accountsConfig, msg);
  if (res.config) {
    await saveAccountsConfig(ACCOUNTS_FILE, res.config);
    await reloadAccounts();
    await Promise.all(
      accounts.filter((a) => !accountRuntime.get(a.id)?.snapshot).map((a) => collectAccount(a, false).catch(() => {}))
    );
    await refreshHooksStatus({ force: true });
    triggerLedgerScanIfDue(true);
    emitCurrentSnapshot({ forceEmit: true });
  }
  return { ok: res.ok, message: res.message, id: res.id };
}

async function main() {
  const hookRes = await startHookServer({
    port: HOOK_PORT,
    tracker,
    retryMs: 3000,
    onStatusChange: (online) => {
      hookServerOnline = online;
      emitCurrentSnapshot({ forceEmit: true });
    },
  });
  hookServerOnline = hookRes.online;

  const shutdown = () => {
    if (ledgerDebounceTimer) {
      clearTimeout(ledgerDebounceTimer);
      ledgerDebounceTimer = null;
    }
    snapshotEmitter.dispose();
    hookRes.stop?.();
    process.exit(0);
  };

  // Listen to stdin commands from the desktop host (Tauri); exit promptly when stdin closes (R2)
  const rl = readline.createInterface({ input: process.stdin, terminal: false });
  rl.on('close', shutdown);
  process.stdin.on('end', shutdown);
  rl.on('line', async (line) => {
    const trimmed = line.trim();
    if (!trimmed) return;
    try {
      const msg = JSON.parse(trimmed);
      if (msg.cmd === 'refresh') {
        await runCollection(true);
      } else if (msg.cmd === 'setInterval' && Number.isFinite(Number(msg.seconds))) {
        quotaIntervalMs = Math.max(60, Number(msg.seconds)) * 1000;
      } else if (msg.cmd === 'accounts') {
        let res;
        try {
          res = await handleAccountCommand(msg);
        } catch (err) {
          res = { ok: false, message: err?.message || 'Falha ao alterar contas' };
        }
        emit({ type: 'commandResult', requestId: msg.requestId ?? null, ...res });
      } else if (msg.cmd === 'installHooks') {
        try {
          const res = await installAllHooks({ uninstall: Boolean(msg.uninstall), accounts });
          await refreshHooksStatus({ force: true });
          emitCurrentSnapshot({ forceEmit: true });
          emit({ type: 'hookInstallResult', ...res });
        } catch (err) {
          emit({ type: 'hookInstallResult', ok: false, message: err?.message || 'Falha ao instalar hooks' });
        }
      }
    } catch {
      // ignore malformed commands
    }
  });

  // Initial collection (ledger scan starts asynchronously so quota emits promptly)
  lastLedgerScannedAt = Date.now();
  void usageLedger.scan().then(() => {
    emitCurrentSnapshot();
  });
  await runCollection(true);

  // Fast loop: refreshes local transcripts & checks cached quota TTLs
  setInterval(() => {
    const pruned = tracker.prune();
    void tracker
      .reconcileWaitingTasks()
      .catch(() => false)
      .then((reconciled) => {
        if (pruned || reconciled) {
          emitCurrentSnapshot();
        }
      });
    runCollection(false);
  }, FAST_TICK_MS);
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename)) {
  main();
}
