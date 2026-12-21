import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { computeUsageCostUSD, AGY_PRICES } from '../pricing.mjs';
import { formatClaudePlanLabel, formatClaudeModelName } from '../claudeCollector.mjs';
import { createUsageLedger } from '../usageLedger.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = path.join(__dirname, 'fixtures', 'ledger');

async function withTempRoots(fn) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'wdi-ledger-'));
  const claudeDir = path.join(root, '.claude');
  const agyBase = path.join(root, '.gemini', 'antigravity-cli');
  await fs.mkdir(path.join(claudeDir, 'projects', '-home-tester-api-server', 'sess-1', 'subagents'), { recursive: true });
  await fs.mkdir(path.join(agyBase, 'brain', 'conv-1', '.system_generated', 'logs'), { recursive: true });
  try {
    await fn({ root, claudeDir, agyBase });
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
}

test('pricing: Opus 5.5 documentation example equals $0.348', () => {
  const cost = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-opus-5-5-20260601[1m]',
    inputTokens: 10_000,
    cacheReadTokens: 40_000,
    outputTokens: 15_000,
  });
  assert.ok(Math.abs(cost - 0.348) < 1e-9, `expected 0.348, got ${cost}`);
});

test('pricing: Haiku 5.5 prompt tier <= 100k vs > 100k', () => {
  const small = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-haiku-5-5',
    inputTokens: 100_000,
    cacheReadTokens: 0,
    cacheWrite5mTokens: 0,
    cacheWrite1hTokens: 0,
    outputTokens: 10_000,
  });
  // (100k * 0.10 + 10k * 0.50) / 1e6 = 0.015
  assert.ok(Math.abs(small - 0.015) < 1e-9, `expected 0.015, got ${small}`);

  const large = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-haiku-5-5',
    inputTokens: 100_001,
    cacheReadTokens: 0,
    cacheWrite5mTokens: 0,
    cacheWrite1hTokens: 0,
    outputTokens: 10_000,
  });
  // Entire request uses >100k tier: (100_001 * 0.50 + 10_000 * 2.50) / 1e6 = 0.0750005
  assert.ok(Math.abs(large - 0.0750005) < 1e-9, `expected 0.0750005, got ${large}`);
});

test('pricing: fast mode overrides and inference_geo "us" 1.1x multiplier', () => {
  const opusFast = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-opus-5-5',
    inputTokens: 100_000,
    cacheWrite5mTokens: 100_000,
    cacheWrite1hTokens: 100_000,
    cacheReadTokens: 100_000,
    outputTokens: 100_000,
    speed: 'fast',
  });
  // (8 + 10 + 16 + 0.4 + 40) * 0.1 = 7.44
  assert.ok(Math.abs(opusFast - 7.44) < 1e-9, `expected 7.44, got ${opusFast}`);

  const fableFastUs = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-fable-5-2',
    inputTokens: 1_000_000,
    outputTokens: 1_000_000,
    speed: 'fast',
    inferenceGeo: 'us',
  });
  // (16 + 80) * 1.1 = 105.6
  assert.ok(Math.abs(fableFastUs - 105.6) < 1e-9, `expected 105.6, got ${fableFastUs}`);

  const opus5Fast = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-opus-5',
    inputTokens: 1_000_000,
    cacheReadTokens: 1_000_000,
    outputTokens: 1_000_000,
    speed: 'fast',
  });
  // 10 + 1 + 50 = 61
  assert.ok(Math.abs(opus5Fast - 61) < 1e-9, `expected 61, got ${opus5Fast}`);

  // Prefix ordering: claude-opus-5-5 must match before claude-opus-5
  const opus55Std = computeUsageCostUSD({
    provider: 'claude',
    modelId: 'claude-opus-5-5',
    inputTokens: 1_000_000,
    outputTokens: 0,
  });
  assert.equal(opus55Std, 4);
});

test('pricing: unknown model and Antigravity models return null', () => {
  assert.deepEqual(AGY_PRICES, {});
  assert.equal(
    computeUsageCostUSD({
      provider: 'claude',
      modelId: 'claude-future-9',
      inputTokens: 1000,
      outputTokens: 1000,
    }),
    null
  );
  assert.equal(
    computeUsageCostUSD({
      provider: 'antigravity',
      modelId: 'gemini-4-neon-high',
      inputTokens: 100_000,
      outputTokens: 50_000,
    }),
    null
  );
});

test('planLabel and displayName formatting follow Round 3 spec', () => {
  assert.equal(formatClaudePlanLabel({ rateLimitTier: 'default_claude_max_20x', subscriptionType: 'max' }), 'Max 20×');
  assert.equal(formatClaudePlanLabel({ rateLimitTier: 'default_claude_max_5x', subscriptionType: 'max' }), 'Max 5×');
  assert.equal(formatClaudePlanLabel({ rateLimitTier: 'default_claude_ai', subscriptionType: 'pro' }), 'Pro');
  assert.equal(formatClaudePlanLabel({ subscriptionType: 'team' }), 'Team');
  assert.equal(formatClaudePlanLabel({}), undefined);
  assert.equal(formatClaudeModelName('claude-opus-5-5'), 'Opus 5.5');
  assert.equal(formatClaudeModelName('claude-sonnet-5-5'), 'Sonnet 5.5');
  assert.equal(formatClaudeModelName('claude-haiku-5-5'), 'Haiku 5.5');
  assert.equal(formatClaudeModelName('claude-fable-5-2'), 'Fable 5.2');
});

test('ledger: deduplication, synthetic ignore, subagent reading, and agy dedup + workspace', async () => {
  await withTempRoots(async ({ root, claudeDir, agyBase }) => {
    const sessPath = path.join(claudeDir, 'projects', '-home-tester-api-server', 'sess-1.jsonl');
    const subPath = path.join(claudeDir, 'projects', '-home-tester-api-server', 'sess-1', 'subagents', 'agent-1.jsonl');
    const agyPath = path.join(agyBase, 'brain', 'conv-1', '.system_generated', 'logs', 'transcript.jsonl');

    await fs.copyFile(path.join(FIXTURES_DIR, 'claude-session.jsonl'), sessPath);
    await fs.copyFile(path.join(FIXTURES_DIR, 'subagent.jsonl'), subPath);
    await fs.copyFile(path.join(FIXTURES_DIR, 'agy-transcript.jsonl'), agyPath);
    await fs.writeFile(
      path.join(agyBase, 'history.jsonl'),
      `${JSON.stringify({ conversationId: 'conv-1', workspace: '/home/tester/dev/my-agy-app' })}\n`
    );

    const ledger = createUsageLedger({
      claudeDir,
      agyBase,
      homeDir: root,
      timeZone: 'UTC',
      nowFn: () => Date.parse('2026-12-18T18:00:00Z'),
    });

    const summary = await ledger.scan();
    const today = summary.ranges.today;

    // Claude session (Opus 5.5 deduped 3->1: 10k in + 40k read + 15k out = $0.348, synthetic ignored)
    // + Subagent (Sonnet 5.5: 100k*2 + 200k*0.1 + 50k*2.5 + 20k*10) / 1e6 = $0.545
    assert.ok(Math.abs(today.byAccount.claude.costUSD - 0.893) < 1e-6, `got ${today.byAccount.claude.costUSD}`);
    assert.equal(today.byAccount.claude.inputTokens, 110_000);
    assert.equal(today.byAccount.claude.cacheReadTokens, 240_000);
    assert.equal(today.byAccount.claude.cacheWriteTokens, 50_000);
    assert.equal(today.byAccount.claude.outputTokens, 35_000);

    // Antigravity: step 1 deduped (output 800 wins) + step 2 => 15k in + 20k cache + 1100 out = 36_100 unpriced
    assert.equal(today.byAccount.antigravity.costUSD, 0);
    assert.equal(today.byAccount.antigravity.unpricedTokens, 36_100);
    assert.equal(today.byAccount.antigravity.pricedTokens, 0);

    // Models ordering: priced first (Sonnet 5.5 $0.545, Opus 5.5 $0.348), unpriced last
    assert.equal(today.models[0].displayName, 'Sonnet 5.5');
    assert.equal(today.models[1].displayName, 'Opus 5.5');
    assert.equal(today.models[2].costUSD, null);
    assert.equal(today.models[3].costUSD, null);

    // Projects: api-server, design-system, my-agy-app
    const projNames = today.projects.map((p) => p.name);
    assert.ok(projNames.includes('api-server'));
    assert.ok(projNames.includes('design-system'));
    assert.ok(projNames.includes('my-agy-app'));

    const stats = ledger.getStats();
    assert.equal(stats.claudeLines, 4);
    assert.equal(stats.claudeUnique, 2);
    assert.equal(stats.agyLines, 3);
    assert.equal(stats.agyUnique, 2);
  });
});

test('ledger: incremental append, partial trailing line, and truncation reset', async () => {
  await withTempRoots(async ({ root, claudeDir, agyBase }) => {
    const file = path.join(claudeDir, 'projects', '-home-tester-api-server', 'inc.jsonl');
    const line1 = JSON.stringify({
      type: 'assistant',
      requestId: 'r1',
      timestamp: '2026-12-18T12:00:00Z',
      cwd: root, // homeDir -> '~'
      message: { id: 'm1', model: 'claude-opus-5-5', usage: { input_tokens: 10_000, cache_read_input_tokens: 0, output_tokens: 1_000 } },
    });
    const line2 = JSON.stringify({
      type: 'assistant',
      requestId: 'r2',
      timestamp: '2026-12-18T12:05:00Z',
      cwd: root,
      message: { id: 'm2', model: 'claude-opus-5-5', usage: { input_tokens: 20_000, cache_read_input_tokens: 0, output_tokens: 2_000 } },
    });

    // Write line1 complete + first half of line2 (no newline)
    const half = Math.floor(line2.length / 2);
    await fs.writeFile(file, `${line1}\n${line2.slice(0, half)}`);

    const ledger = createUsageLedger({
      claudeDir,
      agyBase,
      homeDir: root,
      timeZone: 'UTC',
      nowFn: () => Date.parse('2026-12-18T18:00:00Z'),
    });

    let s = await ledger.scan();
    assert.equal(s.ranges.today.total.inputTokens, 10_000);
    assert.equal(s.ranges.today.projects[0].name, '~');

    // Append remainder of line2 + newline
    await fs.appendFile(file, `${line2.slice(half)}\n`);
    s = await ledger.scan();
    assert.equal(s.ranges.today.total.inputTokens, 30_000);
    assert.equal(s.ranges.today.total.outputTokens, 3_000);

    // Truncate file to only line2 (smaller size) => recompute cleanly without double-counting
    await fs.writeFile(file, `${line2}\n`);
    s = await ledger.scan();
    assert.equal(s.ranges.today.total.inputTokens, 20_000);
    assert.equal(s.ranges.today.total.outputTokens, 2_000);
  });
});

test('ledger: timezone rollover (01:30 UTC in America/Sao_Paulo lands on previous day)', async () => {
  await withTempRoots(async ({ root, claudeDir, agyBase }) => {
    const file = path.join(claudeDir, 'projects', '-home-tester-api-server', 'tz.jsonl');
    const event = {
      type: 'assistant',
      requestId: 'r-tz',
      timestamp: '2026-12-18T01:30:00Z', // 2026-12-17 22:30 in America/Sao_Paulo (UTC-3)
      cwd: '/home/tester/tz-proj',
      message: { id: 'm-tz', model: 'claude-opus-5-5', usage: { input_tokens: 5_000, output_tokens: 1_000 } },
    };
    await fs.writeFile(file, `${JSON.stringify(event)}\n`);

    const ledger = createUsageLedger({
      claudeDir,
      agyBase,
      homeDir: root,
      timeZone: 'America/Sao_Paulo',
      nowFn: () => Date.parse('2026-12-18T15:00:00Z'),
    });

    const s = await ledger.scan();
    assert.equal(s.timeZone, 'America/Sao_Paulo');
    assert.equal(s.ranges.today.total.inputTokens, 0);
    assert.equal(s.ranges['7d'].total.inputTokens, 5_000);
    const dec17 = s.activity.days.find((d) => d.date === '2026-12-17');
    const dec18 = s.activity.days.find((d) => d.date === '2026-12-18');
    assert.equal(dec17.tokens, 6_000);
    assert.equal(dec18.tokens, 0);
    // Streak counts through yesterday when today has no usage yet
    assert.equal(s.activity.streak, 1);
  });
});

test('ledger: streak calculation with and without usage today', async () => {
  await withTempRoots(async ({ root, claudeDir, agyBase }) => {
    const file = path.join(claudeDir, 'projects', '-home-tester-api-server', 'streak.jsonl');
    const mkLine = (id, day) =>
      JSON.stringify({
        type: 'assistant',
        requestId: `req-${id}`,
        timestamp: `${day}T12:00:00Z`,
        cwd: '/home/tester/proj',
        message: { id: `msg-${id}`, model: 'claude-opus-5-5', usage: { input_tokens: 1000, output_tokens: 100 } },
      });

    await fs.writeFile(file, [mkLine(1, '2026-12-15'), mkLine(2, '2026-12-16'), mkLine(3, '2026-12-17')].join('\n') + '\n');

    const ledger = createUsageLedger({
      claudeDir,
      agyBase,
      homeDir: root,
      timeZone: 'UTC',
      nowFn: () => Date.parse('2026-12-18T12:00:00Z'),
    });

    // Without today: streak ends yesterday => 3
    let s = await ledger.scan();
    assert.equal(s.activity.streak, 3);
    assert.equal(s.activity.activeDays, 3);

    // Append today => streak becomes 4
    await fs.appendFile(file, `${mkLine(4, '2026-12-18')}\n`);
    s = await ledger.scan();
    assert.equal(s.activity.streak, 4);
    assert.equal(s.activity.activeDays, 4);
  });
});

test('ledger: hourly buckets for today split by provider in local time', async () => {
  await withTempRoots(async ({ root, claudeDir, agyBase }) => {
    const file = path.join(claudeDir, 'projects', '-home-tester-api-server', 'hourly.jsonl');
    const mkLine = (id, iso) =>
      JSON.stringify({
        type: 'assistant',
        requestId: `req-${id}`,
        timestamp: iso,
        cwd: '/home/tester/proj',
        message: { id: `msg-${id}`, model: 'claude-opus-5-5', usage: { input_tokens: 1000, output_tokens: 100 } },
      });

    // 13:10Z and 13:50Z => 10h in Sao Paulo (UTC-3); 03:30Z => 00h local; yesterday local ignored.
    await fs.writeFile(
      file,
      [
        mkLine(1, '2026-12-18T13:10:00Z'),
        mkLine(2, '2026-12-18T13:50:00Z'),
        mkLine(3, '2026-12-18T03:30:00Z'),
        mkLine(4, '2026-12-18T02:30:00Z'),
      ].join('\n') + '\n'
    );

    const ledger = createUsageLedger({
      claudeDir,
      agyBase,
      homeDir: root,
      timeZone: 'America/Sao_Paulo',
      nowFn: () => Date.parse('2026-12-18T15:00:00Z'),
    });

    const s = await ledger.scan();
    assert.equal(s.hourly.length, 24);
    assert.equal(s.hourly[10].tokens, 2200);
    assert.equal(s.hourly[0].tokens, 1100);
    assert.equal(s.hourly[23].tokens, 0);
    assert.ok(s.hourly[10].byAccount.claude > 0);
    assert.equal(s.hourly[10].byAccount.antigravity, undefined);
    const hourlySum = s.hourly.reduce(
      (a, h) => a + Object.values(h.byAccount).reduce((x, y) => x + y, 0),
      0
    );
    assert.ok(Math.abs(hourlySum - s.ranges.today.total.costUSD) < 1e-3);
  });
});

test('ledger: Codex rollouts count per account, dedup by response_id, cached input split out', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'island-ledger-codex-'));
  try {
    const homeA = path.join(root, '.codex');
    const homeB = path.join(root, '.codex-work');
    const rec = (id, iso, usage, model = 'gpt-6.3-astra') =>
      JSON.stringify({ timestamp: iso, type: 'token_usage_record', payload: { response_id: id, model, usage } });
    const meta = (cwd) => JSON.stringify({ timestamp: '2026-12-18T10:00:00Z', type: 'session_meta', payload: { cwd } });
    const write = async (home, name, lines) => {
      const dir = path.join(home, 'sessions', '2026', '12', '18');
      await fs.mkdir(dir, { recursive: true });
      await fs.writeFile(path.join(dir, name), lines.join('\n') + '\n');
    };
    const u = (input, cached, output) => ({
      input_tokens: input,
      cached_input_tokens: cached,
      cache_write_input_tokens: 0,
      output_tokens: output,
      total_tokens: input + output,
    });
    await write(homeA, 'rollout-a.jsonl', [
      meta('/home/tester/dev/api'),
      rec('resp_1', '2026-12-18T10:01:00Z', u(10_000, 8_000, 200)),
      rec('resp_1', '2026-12-18T10:01:00Z', u(10_000, 8_000, 200)), // replayed line
      rec('resp_2', '2026-12-18T10:02:00Z', u(12_000, 10_000, 300)),
    ]);
    await write(homeB, 'rollout-b.jsonl', [meta('/home/tester/dev/web'), rec('resp_9', '2026-12-18T11:00:00Z', u(5_000, 0, 100))]);

    const ledger = createUsageLedger({
      accounts: [
        { id: 'codex', product: 'codex', home: homeA },
        { id: 'codex-trabalho', product: 'codex', home: homeB },
      ],
      homeDir: root,
      timeZone: 'UTC',
      nowFn: () => Date.parse('2026-12-18T18:00:00Z'),
    });
    const today = (await ledger.scan()).ranges.today;

    const a = today.byAccount.codex;
    assert.equal(a.inputTokens, 4_000); // (10k - 8k) + (12k - 10k)
    assert.equal(a.cacheReadTokens, 18_000);
    assert.equal(a.outputTokens, 500);
    assert.equal(a.unpricedTokens, 22_500);
    assert.equal(a.costUSD, 0);
    assert.equal(today.byAccount['codex-trabalho'].unpricedTokens, 5_100);

    // One model entry across both accounts of the product.
    assert.equal(today.models.length, 1);
    assert.equal(today.models[0].provider, 'codex');
    assert.equal(today.models[0].displayName, 'GPT-6.3 Astra');
    assert.equal(today.models[0].tokens, 27_600);
    assert.deepEqual(today.projects.map((p) => p.name).sort(), ['api', 'web']);
    assert.deepEqual(today.projects[0].providers, ['codex']);

    const last = ledger.getLastActivityMs();
    assert.equal(last.codex, Date.parse('2026-12-18T10:02:00Z'));
    assert.equal(last['codex-trabalho'], Date.parse('2026-12-18T11:00:00Z'));
    assert.equal(ledger.getStats().codexUnique, 3);

    // Removing an account drops its usage on the next scan.
    ledger.setAccounts([{ id: 'codex', product: 'codex', home: homeA }]);
    const after = (await ledger.scan()).ranges.today;
    assert.equal(after.byAccount['codex-trabalho'], undefined);
    assert.equal(after.total.unpricedTokens, 22_500);
  } finally {
    await fs.rm(root, { recursive: true, force: true });
  }
});
