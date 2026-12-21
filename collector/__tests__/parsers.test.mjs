import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs/promises';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  parseClaudeOAuthUsage,
  parseClaudeStatsCache,
  formatClaudeModelName,
  fetchClaudeOAuth,
  collectClaudeSnapshot,
  getClaudeDebugIoStats,
  resetClaudeCollectorCache,
} from '../claudeCollector.mjs';
import {
  parseAgyUsageOutput,
  extractJsonFromOutput,
  formatAntigravityModelName,
  fetchAgyUsage,
  scanAntigravityLocalActivity,
  getAntigravityDebugIoStats,
  resetAntigravityCollectorCache,
} from '../antigravityCollector.mjs';
import { HookTaskTracker, startHookServer } from '../hookServer.mjs';
import {
  mergeTasks,
  createSnapshotEmitter,
  createCollectionRunner,
} from '../index.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT_DIR = path.resolve(__dirname, '../..');

test('parseClaudeOAuthUsage parses 5h, 7d, model buckets and extra usage', () => {
  const payload = {
    five_hour: { utilization: 42.5, resets_at: '2026-12-18T02:00:00Z' },
    seven_day: { utilization: 28.0, resets_at: '2026-12-22T00:00:00Z' },
    seven_day_opus: { utilization: 15.0, resets_at: '2026-12-22T00:00:00Z' },
    seven_day_sonnet: null,
    extra_usage: { is_enabled: true, monthly_limit: 50, used_credits: 4.5, utilization: 9 },
  };

  const res = parseClaudeOAuthUsage(payload);
  assert.equal(res.sessionLimit.usedPercent, 42.5);
  assert.equal(res.sessionLimit.remainingPercent, 57.5);
  assert.equal(res.weeklyLimit.usedPercent, 28);
  assert.equal(res.extraBuckets.length, 1);
  assert.equal(res.extraBuckets[0].id, 'seven_day_opus');
  assert.equal(res.extraCredits.enabled, true);
  assert.equal(res.extraCredits.used, 4.5);
});

test('parseClaudeStatsCache extracts sorted models and today activity', () => {
  const today = new Date().toISOString().slice(0, 10);
  const res = parseClaudeStatsCache({
    dailyActivity: [{ date: today, messageCount: 44, sessionCount: 3 }],
    modelUsage: {
      'claude-sonnet-4-6-20260201': {
        inputTokens: 100_000,
        outputTokens: 25_000,
        cacheReadInputTokens: 400_000,
        cacheCreationInputTokens: 50_000,
        costUSD: 1.85,
      },
      'claude-opus-4-6-20260201': {
        inputTokens: 200_000,
        outputTokens: 60_000,
        cacheReadInputTokens: 900_000,
        cacheCreationInputTokens: 80_000,
        costUSD: 6.42,
      },
    },
  });

  assert.equal(res.todayMessages, 44);
  assert.equal(res.todaySessions, 3);
  assert.equal(res.models.length, 2);
  assert.equal(res.models[0].displayName, 'Opus 4.6');
  assert.equal(res.models[1].displayName, 'Sonnet 4.6');
  assert.equal(formatClaudeModelName('claude-haiku-4-5-20251001'), 'Haiku 4.5');
  assert.equal(formatClaudeModelName('claude-opus-5-5'), 'Opus 5.5');
  assert.equal(formatClaudeModelName('claude-sonnet-5-5[1m]'), 'Sonnet 5.5');
  assert.equal(formatClaudeModelName('claude-haiku-5-5'), 'Haiku 5.5');
  assert.equal(formatClaudeModelName('claude-fable-5-2'), 'Fable 5.2');
});

test('parseAgyUsageOutput handles noisy glog prefix, remaining_fraction and 1970 placeholder', () => {
  const noisyOutput = `
I1217 21:41:53.699667 67 server.go:3790] Starting language server
{"command":{"data":{"plan":{"name":"Google AI Pro"},"groups":[{"display_name":"Gemini 4","buckets":[{"id":"five_hour_quota","remaining_fraction":0.64,"reset_time":"2026-12-18T03:00:00Z"},{"id":"weekly_quota","remaining_fraction":0.82,"reset_time":"2026-12-24T00:00:00Z"}]},{"display_name":"Third-Party Models","buckets":[{"id":"third_party_weekly","remaining_fraction":1.0,"reset_time":"1970-01-01T00:00:00Z"}]}]}}}
`;

  const extracted = extractJsonFromOutput(noisyOutput);
  assert.ok(extracted);

  const parsed = parseAgyUsageOutput(noisyOutput);
  assert.equal(parsed.planLabel, 'Google AI Pro');
  assert.equal(parsed.sessionLimit.usedPercent, 36);
  assert.equal(parsed.sessionLimit.remainingPercent, 64);
  assert.equal(parsed.weeklyLimit.usedPercent, 18);
  assert.equal(parsed.extraBuckets.length, 1);
  assert.equal(parsed.extraBuckets[0].isUnused, true);
  assert.equal(parsed.extraBuckets[0].resetsAt, null);
  assert.equal(formatAntigravityModelName('gemini-4-neon-high'), 'Gemini 4 Neon');
});

test('HookTaskTracker tracks PreToolUse -> PostToolUse -> Stop transitions', () => {
  let changes = 0;
  const tracker = new HookTaskTracker(() => {
    changes += 1;
  });

  tracker.ingest({
    provider: 'claude',
    event: 'PreToolUse',
    payload: { session_id: 's1', cwd: '/home/henri/dev/win-dynamic-island', tool_name: 'Bash' },
  });
  let active = tracker.getActiveTasks();
  assert.equal(active.length, 1);
  assert.equal(active[0].status, 'running');
  assert.equal(active[0].toolName, 'Bash');
  assert.equal(active[0].project, 'win-dynamic-island');

  // A6: PostToolUse preserves last toolName until next PreToolUse/Stop
  tracker.ingest({
    provider: 'claude',
    event: 'PostToolUse',
    payload: { session_id: 's1', cwd: '/home/henri/dev/win-dynamic-island' },
  });
  active = tracker.getActiveTasks();
  assert.equal(active.length, 1);
  assert.equal(active[0].status, 'running');
  assert.equal(active[0].toolName, 'Bash');

  tracker.ingest({
    provider: 'claude',
    event: 'Stop',
    payload: { session_id: 's1', cwd: '/home/henri/dev/win-dynamic-island' },
  });
  active = tracker.getActiveTasks();
  assert.equal(active.length, 1);
  assert.equal(active[0].status, 'idle');
  assert.equal(active[0].toolName, undefined);
  assert.equal(changes, 3);

  // A7: After hook task expires, transcript fallback for the same provider stays suppressed
  tracker.tasks.clear();
  assert.equal(tracker.hasRecentHook('claude'), true);
  const merged = mergeTasks(
    tracker.getActiveTasks(),
    [
      {
        id: 'claude-transcript-s1',
        provider: 'claude',
        title: 'win-dynamic-island',
        status: 'running',
        startedAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
        source: 'transcript',
      },
    ],
    tracker
  );
  assert.equal(merged.length, 0);
});

test('P1: createSnapshotEmitter skips unchanged idle snapshots and throttles bursts with trailing emit', async () => {
  let fakeNow = 10_000;
  const emitted = [];
  const emitter = createSnapshotEmitter({
    emitFn: (msg) => emitted.push(msg.data),
    throttleMs: 200,
    heartbeatMs: 45_000,
    nowFn: () => fakeNow,
  });

  const makeSnap = (count) => ({
    timestamp: new Date(fakeNow).toISOString(),
    environment: 'wsl2',
    hookServerOnline: true,
    accounts: [
      { id: 'claude', provider: 'claude', status: 'connected', lastUpdatedAt: new Date(fakeNow).toISOString() },
      { id: 'codex', provider: 'codex', status: 'connected', lastUpdatedAt: new Date(fakeNow).toISOString() },
    ],
    tasks: [{ id: 't1', title: `step-${count}` }],
  });

  // Initial emit
  emitter.requestEmit(() => makeSnap(0));
  assert.equal(emitted.length, 1);

  // Idle ticks every 5s for 40s with identical content (only timestamps change) => 0 extra emits
  for (let i = 1; i <= 8; i++) {
    fakeNow += 5_000;
    emitter.requestEmit(() => makeSnap(0));
  }
  assert.equal(emitted.length, 1);

  // Heartbeat at +45s emits once
  fakeNow += 5_000;
  emitter.requestEmit(() => makeSnap(0));
  assert.equal(emitted.length, 2);

  // Burst of 10 changing events spaced 100ms apart (real timers, 200ms throttle)
  emitter.dispose();
  const burstEmitted = [];
  const burstEmitter = createSnapshotEmitter({
    emitFn: (msg) => burstEmitted.push(msg.data),
    throttleMs: 200,
    heartbeatMs: 45_000,
  });
  for (let i = 0; i < 10; i++) {
    const idx = i;
    burstEmitter.requestEmit(() => ({
      timestamp: new Date().toISOString(),
      accounts: [{ id: 'claude', lastUpdatedAt: new Date().toISOString() }],
      tasks: [{ id: 't1', title: `burst-${idx}` }],
    }));
    await new Promise((r) => setTimeout(r, 95));
  }
  await new Promise((r) => setTimeout(r, 260));
  burstEmitter.dispose();

  // At most 6 emissions for 10 events across ~1s, and final state delivered
  assert.ok(burstEmitted.length >= 2 && burstEmitted.length <= 6, `expected <=6 emits, got ${burstEmitted.length}`);
  assert.equal(burstEmitted.at(-1).tasks[0].title, 'burst-9');
});

test('I3: lightweight heartbeat avoids full snapshot emissions and omits usage oscillation', () => {
  let fakeNow = 10_000;
  let usageVersion = 'v1';
  let lastUsageSent = '';
  const messages = [];
  const emitter = createSnapshotEmitter({
    emitFn: (msg) => messages.push(msg),
    throttleMs: 200,
    heartbeatMs: 45_000,
    heartbeatMode: 'lightweight',
    usageHashFn: () => usageVersion,
    onSnapshotEmitted: (h) => {
      if (h != null) lastUsageSent = h;
    },
    nowFn: () => fakeNow,
  });

  const build = () => {
    const includeUsage = usageVersion !== lastUsageSent;
    return {
      timestamp: new Date(fakeNow).toISOString(),
      environment: 'wsl2',
      hookServerOnline: true,
      accounts: [{ id: 'claude', status: 'connected', lastUpdatedAt: new Date(fakeNow).toISOString() }],
      tasks: [],
      ...(includeUsage ? { usage: { generatedAt: new Date(fakeNow).toISOString(), totalCostUSD: 1.5 } } : {}),
    };
  };

  // Initial emit includes usage
  emitter.requestEmit(build);
  assert.equal(messages.length, 1);
  assert.equal(messages[0].type, 'snapshot');
  assert.ok(messages[0].data.usage);

  // Next tick omits usage (same version): must NOT oscillate and re-emit a second snapshot
  fakeNow += 5_000;
  emitter.requestEmit(build);
  assert.equal(messages.length, 1);

  // At +45s idle: emits lightweight heartbeat instead of a full snapshot
  fakeNow += 45_000;
  emitter.requestEmit(build);
  assert.equal(messages.length, 2);
  assert.equal(messages[1].type, 'heartbeat');

  // When usage version changes: emits a real snapshot again
  fakeNow += 5_000;
  usageVersion = 'v2';
  emitter.requestEmit(build);
  assert.equal(messages.length, 3);
  assert.equal(messages[2].type, 'snapshot');
  emitter.dispose();
});

test('P3: zero transcript/stats reads on unchanged tick and per-session model attribution', async () => {
  const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'wdi-p3-'));
  try {
    resetClaudeCollectorCache();
    resetAntigravityCollectorCache();

    // Setup fake Claude dir with 2 active sessions using distinct models
    const claudeDir = path.join(tmpDir, 'claude');
    const projA = path.join(claudeDir, 'projects', '-home-u-projA');
    const projB = path.join(claudeDir, 'projects', '-home-u-projB');
    await fs.mkdir(projA, { recursive: true });
    await fs.mkdir(projB, { recursive: true });
    await fs.writeFile(
      path.join(claudeDir, 'stats-cache.json'),
      JSON.stringify({ dailyActivity: [], modelUsage: {} })
    );
    await fs.writeFile(
      path.join(projA, 'sA.jsonl'),
      `${JSON.stringify({ message: { model: 'claude-opus-4-6-20260201' } })}\n`
    );
    await fs.writeFile(
      path.join(projB, 'sB.jsonl'),
      `${JSON.stringify({ message: { model: 'claude-haiku-4-5-20251001' } })}\n`
    );

    const claude1 = await collectClaudeSnapshot({
      claudeDir,
      fetchFn: async () => ({ ok: false, status: 500 }),
    });
    const byId = Object.fromEntries(claude1.transcriptTasks.map((t) => [t.id, t]));
    assert.equal(byId['claude-jsonl-sA'].model, 'Opus 4.6');
    assert.equal(byId['claude-jsonl-sB'].model, 'Haiku 4.5');

    const beforeClaudeIo = getClaudeDebugIoStats();
    assert.ok(beforeClaudeIo.transcriptReads >= 2);
    assert.equal(beforeClaudeIo.statsReads, 1);

    // Second tick with no modified files => 0 new reads
    await collectClaudeSnapshot({
      claudeDir,
      fetchFn: async () => ({ ok: false, status: 500 }),
    });
    const afterClaudeIo = getClaudeDebugIoStats();
    assert.equal(afterClaudeIo.transcriptReads - beforeClaudeIo.transcriptReads, 0);
    assert.equal(afterClaudeIo.statsReads - beforeClaudeIo.statsReads, 0);

    // Setup fake Antigravity dir with 2 active sessions using distinct models
    const agyBase = path.join(tmpDir, 'agy');
    const conv1 = path.join(agyBase, 'brain', 'conv1111', '.system_generated', 'logs');
    const conv2 = path.join(agyBase, 'brain', 'conv2222', '.system_generated', 'logs');
    await fs.mkdir(conv1, { recursive: true });
    await fs.mkdir(conv2, { recursive: true });
    await fs.writeFile(path.join(agyBase, 'settings.json'), JSON.stringify({ model: 'gemini-4-hydrogen' }));
    await fs.writeFile(path.join(conv1, 'transcript.jsonl'), '{"model":"Gemini 4 Neon"}\n');
    await fs.writeFile(path.join(conv2, 'transcript.jsonl'), '{"model":"Gemini 4 Carbon"}\n');

    const agy1 = await scanAntigravityLocalActivity({ agyBase });
    const agyById = Object.fromEntries(agy1.activeTasks.map((t) => [t.id, t]));
    assert.equal(agyById['agy-brain-conv1111'].model, 'Gemini 4 Neon');
    assert.equal(agyById['agy-brain-conv2222'].model, 'Gemini 4 Carbon');

    const beforeAgyIo = getAntigravityDebugIoStats();
    assert.equal(beforeAgyIo.transcriptReads, 2);
    assert.equal(beforeAgyIo.settingsReads, 1);

    // Second tick with no modified files => 0 new reads
    await scanAntigravityLocalActivity({ agyBase });
    const afterAgyIo = getAntigravityDebugIoStats();
    assert.equal(afterAgyIo.transcriptReads - beforeAgyIo.transcriptReads, 0);
    assert.equal(afterAgyIo.settingsReads - beforeAgyIo.settingsReads, 0);
  } finally {
    resetClaudeCollectorCache();
    resetAntigravityCollectorCache();
    await fs.rm(tmpDir, { recursive: true, force: true });
  }
});

test('P4: exponential backoff on agy/claude failures and force respects backoffUntil', async () => {
  resetAntigravityCollectorCache();
  resetClaudeCollectorCache();

  let fakeNow = 100_000;
  let agyExecs = 0;
  const failingExec = async () => {
    agyExecs += 1;
    throw new Error('not logged in');
  };

  // Attempt 1 fails -> sets 30s backoff
  const r1 = await fetchAgyUsage(false, 180_000, { execFn: failingExec, nowFn: () => fakeNow });
  assert.equal(agyExecs, 1);
  assert.ok(r1.error);

  // 5s later normal tick -> skipped by backoff
  fakeNow += 5_000;
  await fetchAgyUsage(false, 180_000, { execFn: failingExec, nowFn: () => fakeNow });
  assert.equal(agyExecs, 1);

  // 6s later manual force -> still respects backoffUntil and informs user
  fakeNow += 1_000;
  const rForce = await fetchAgyUsage(true, 180_000, { execFn: failingExec, nowFn: () => fakeNow });
  assert.equal(agyExecs, 1);
  assert.match(rForce.error, /Aguardando limite da API/i);

  // After 30s expires -> attempt 2 executes and doubles backoff to 60s
  fakeNow += 25_000;
  await fetchAgyUsage(false, 180_000, { execFn: failingExec, nowFn: () => fakeNow });
  assert.equal(agyExecs, 2);

  // 45s later -> still inside 60s backoff window
  fakeNow += 45_000;
  await fetchAgyUsage(false, 180_000, { execFn: failingExec, nowFn: () => fakeNow });
  assert.equal(agyExecs, 2);

  // Claude OAuth 429: manual force respects 5-min backoffUntil
  const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'wdi-p4-'));
  try {
    await fs.writeFile(
      path.join(tmpDir, '.credentials.json'),
      JSON.stringify({ claudeAiOauth: { accessToken: 'tok-test', subscriptionType: 'max' } })
    );
    let claudeFetches = 0;
    const rateLimitedFetch = async () => {
      claudeFetches += 1;
      return { ok: false, status: 429 };
    };
    const c1 = await fetchClaudeOAuth(tmpDir, false, 180_000, { fetchFn: rateLimitedFetch, nowFn: () => fakeNow });
    assert.equal(claudeFetches, 1);
    assert.match(c1.error, /429/);

    fakeNow += 10_000;
    const c2 = await fetchClaudeOAuth(tmpDir, true, 180_000, { fetchFn: rateLimitedFetch, nowFn: () => fakeNow });
    assert.equal(claudeFetches, 1);
    assert.match(c2.error, /Aguardando limite da API/i);
  } finally {
    resetAntigravityCollectorCache();
    resetClaudeCollectorCache();
    await fs.rm(tmpDir, { recursive: true, force: true });
  }
});

test('A1: expired Claude OAuth token is renewed automatically and persisted', async () => {
  resetClaudeCollectorCache();
  const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'wdi-a1-'));
  const credsPath = path.join(tmpDir, '.credentials.json');
  const now = 1_000_000_000;
  try {
    await fs.writeFile(
      credsPath,
      JSON.stringify({
        claudeAiOauth: {
          accessToken: 'old-access',
          refreshToken: 'old-refresh',
          expiresAt: now - 60_000,
          subscriptionType: 'max',
          accountUuid: 'keep-me',
        },
        otherField: 42,
      })
    );
    const calls = [];
    const fetchFn = async (url, init) => {
      calls.push({ url, init });
      if (url.includes('/v1/oauth/token')) {
        const body = JSON.parse(init.body);
        assert.equal(body.grant_type, 'refresh_token');
        assert.equal(body.refresh_token, 'old-refresh');
        return { ok: true, status: 200, json: async () => ({ access_token: 'new-access', refresh_token: 'new-refresh', expires_in: 28800 }) };
      }
      assert.equal(init.headers.Authorization, 'Bearer new-access');
      return { ok: true, status: 200, json: async () => ({ five_hour: { utilization: 10 } }) };
    };

    const r = await fetchClaudeOAuth(tmpDir, false, 180_000, { fetchFn, nowFn: () => now });
    assert.equal(r.error, null);
    assert.equal(calls.length, 2);

    const saved = JSON.parse(await fs.readFile(credsPath, 'utf8'));
    assert.equal(saved.claudeAiOauth.accessToken, 'new-access');
    assert.equal(saved.claudeAiOauth.refreshToken, 'new-refresh');
    assert.equal(saved.claudeAiOauth.expiresAt, now + 28800 * 1000);
    assert.equal(saved.claudeAiOauth.accountUuid, 'keep-me');
    assert.equal(saved.otherField, 42);
    const leftovers = (await fs.readdir(tmpDir)).filter((f) => f.endsWith('.tmp'));
    assert.deepEqual(leftovers, []);
  } finally {
    resetClaudeCollectorCache();
    await fs.rm(tmpDir, { recursive: true, force: true });
  }
});

test('A2: 401 on a not-yet-expired token triggers one renewal; dead refresh token reports login', async () => {
  resetClaudeCollectorCache();
  const tmpDir = await fs.mkdtemp(path.join(os.tmpdir(), 'wdi-a2-'));
  const credsPath = path.join(tmpDir, '.credentials.json');
  const now = 1_000_000_000;
  try {
    await fs.writeFile(
      credsPath,
      JSON.stringify({ claudeAiOauth: { accessToken: 'a', refreshToken: 'r', expiresAt: now + 3_600_000 } })
    );
    let usageCalls = 0;
    const okRefresh = async (url, init) => {
      if (url.includes('/v1/oauth/token')) {
        return { ok: true, status: 200, json: async () => ({ access_token: 'b', expires_in: 3600 }) };
      }
      usageCalls += 1;
      if (init.headers.Authorization === 'Bearer a') return { ok: false, status: 401 };
      return { ok: true, status: 200, json: async () => ({}) };
    };
    const r = await fetchClaudeOAuth(tmpDir, true, 180_000, { fetchFn: okRefresh, nowFn: () => now });
    assert.equal(r.error, null);
    assert.equal(usageCalls, 2);
    const saved = JSON.parse(await fs.readFile(credsPath, 'utf8'));
    assert.equal(saved.claudeAiOauth.accessToken, 'b');
    assert.equal(saved.claudeAiOauth.refreshToken, 'r'); // kept when not rotated

    resetClaudeCollectorCache();
    await fs.writeFile(
      credsPath,
      JSON.stringify({ claudeAiOauth: { accessToken: 'x', refreshToken: 'dead', expiresAt: now - 1 } })
    );
    const deadRefresh = async (url) => {
      if (url.includes('/v1/oauth/token')) return { ok: false, status: 400 };
      throw new Error('usage must not be called with an expired token');
    };
    const r2 = await fetchClaudeOAuth(tmpDir, true, 180_000, { fetchFn: deadRefresh, nowFn: () => now });
    assert.match(r2.error, /login/i);
    const unchanged = JSON.parse(await fs.readFile(credsPath, 'utf8'));
    assert.equal(unchanged.claudeAiOauth.refreshToken, 'dead');
  } finally {
    resetClaudeCollectorCache();
    await fs.rm(tmpDir, { recursive: true, force: true });
  }
});

test('P5: forced refresh requested during in-flight collection queues a follow-up forced run', async () => {
  const calls = [];
  let releaseFirst;
  const firstDone = new Promise((r) => {
    releaseFirst = r;
  });

  const runner = createCollectionRunner(async (force) => {
    calls.push(force);
    if (calls.length === 1) {
      await firstDone;
    }
  });

  const p1 = runner.run(false);
  await runner.run(true); // requested while first is in-flight
  assert.deepEqual(calls, [false]);

  releaseFirst();
  await p1;
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(calls, [false, true]);
});

test('R2: collector exits in <1s when stdin closes, and startHookServer retries EADDRINUSE until port frees', async () => {
  // Part 1: startHookServer recovers after EADDRINUSE when port is freed
  const blocker = net.createServer();
  const port = await new Promise((resolve, reject) => {
    blocker.once('error', reject);
    blocker.listen(0, '127.0.0.1', () => resolve(blocker.address().port));
  });

  const tracker = new HookTaskTracker();
  let becameOnline = false;
  let resolveOnline;
  const onlinePromise = new Promise((r) => {
    resolveOnline = r;
  });

  const hookRes = await startHookServer({
    port,
    tracker,
    retryMs: 80,
    onStatusChange: (online) => {
      becameOnline = online;
      if (online) resolveOnline(true);
    },
  });
  assert.equal(hookRes.online, false);

  // Release port and verify retry succeeds
  await new Promise((r) => blocker.close(r));
  await Promise.race([
    onlinePromise,
    new Promise((_, rej) => setTimeout(() => rej(new Error('hookServer did not recover')), 2000)),
  ]);
  assert.equal(becameOnline, true);
  hookRes.stop();

  // Part 2: collector process exits in <1s when stdin closes
  const collectorProc = spawn(process.execPath, [path.join(ROOT_DIR, 'collector/index.mjs')], {
    stdio: ['pipe', 'pipe', 'pipe'],
    env: { ...process.env, ISLAND_HOOK_PORT: '0', AGY_BIN: '/nonexistent/agy' },
  });
  await new Promise((r) => setTimeout(r, 200));
  const t0 = Date.now();
  collectorProc.stdin.end();
  const exitCode = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      collectorProc.kill('SIGKILL');
      reject(new Error('collector did not exit within 1s after stdin close'));
    }, 1000);
    collectorProc.once('exit', (code) => {
      clearTimeout(timer);
      resolve(code);
    });
  });
  const elapsed = Date.now() - t0;
  assert.equal(exitCode, 0);
  assert.ok(elapsed < 1000, `expected exit < 1000ms, got ${elapsed}ms`);
});

test('HookTaskTracker: Antigravity turn without tools goes PreInvocation -> Stop (idle)', () => {
  const tracker = new HookTaskTracker();
  const common = { conversationId: 'c1', cwd: '/home/henri/dev/proj-agy', modelName: 'gemini-4-neon' };
  tracker.ingest({ provider: 'antigravity', event: 'PreInvocation', payload: { ...common, invocationNum: 0 } });
  let [task] = tracker.getActiveTasks();
  assert.equal(task.id, 'hook-antigravity-c1');
  assert.equal(task.status, 'running');
  assert.equal(task.title, 'Processando prompt...');
  assert.equal(task.project, 'proj-agy');
  assert.equal(task.model, 'gemini-4-neon');

  tracker.ingest({
    provider: 'antigravity',
    event: 'PreToolUse',
    payload: { ...common, toolCall: { id: 't1', name: 'run_command', args: {} } },
  });
  [task] = tracker.getActiveTasks();
  assert.equal(task.toolName, 'run_command');

  tracker.ingest({ provider: 'antigravity', event: 'PreInvocation', payload: { ...common, invocationNum: 1 } });
  [task] = tracker.getActiveTasks();
  assert.equal(task.title, 'Pensando próximo passo...');

  tracker.ingest({ provider: 'antigravity', event: 'Stop', payload: { ...common, terminationReason: 'NO_TOOL_CALL' } });
  [task] = tracker.getActiveTasks();
  assert.equal(task.id, 'hook-antigravity-c1');
  assert.equal(task.status, 'idle');
});

test('installAntigravityHooks writes the shape agy accepts and getHooksStatus reads it back', async () => {
  const { installAntigravityHooks, getHooksStatus } = await import('../install-hooks.mjs');
  const home = await fs.mkdtemp(path.join(os.tmpdir(), 'island-agy-home-'));
  const prevHome = process.env.HOME;
  process.env.HOME = home;
  try {
    const file = path.join(home, '.gemini', 'config', 'hooks.json');
    await fs.mkdir(path.dirname(file), { recursive: true });
    // Old wrapped layout, the one agy rejects ("command hook must specify 'command'").
    const wrapped = (e) => [{ hooks: [{ type: 'command', command: `node "/x/hook-notify.mjs" --event=${e}` }] }];
    await fs.writeFile(
      file,
      JSON.stringify({ other: { Stop: [{ command: 'keep-me' }] }, 'win-dynamic-island': { Stop: wrapped('Stop'), SessionStart: wrapped('SessionStart') } })
    );
    assert.notEqual((await getHooksStatus()).antigravity, 'installed');

    await installAntigravityHooks();
    const data = JSON.parse(await fs.readFile(file, 'utf8'));
    const ours = data['win-dynamic-island'];
    assert.deepEqual(Object.keys(ours).sort(), ['PostToolUse', 'PreInvocation', 'PreToolUse', 'Stop']);
    for (const e of ['PreInvocation', 'Stop']) {
      assert.equal(ours[e].length, 1);
      assert.equal(ours[e][0].hooks, undefined, `${e} must be flat`);
      assert.match(ours[e][0].command, new RegExp(`--provider=antigravity --event=${e}$`));
    }
    for (const e of ['PreToolUse', 'PostToolUse']) {
      assert.equal(ours[e][0].matcher, '.*');
      assert.match(ours[e][0].hooks[0].command, new RegExp(`--event=${e}$`));
    }
    assert.deepEqual(data.other, { Stop: [{ command: 'keep-me' }] });
    assert.equal((await getHooksStatus()).antigravity, 'installed');
  } finally {
    process.env.HOME = prevHome;
    await fs.rm(home, { recursive: true, force: true });
  }
});
