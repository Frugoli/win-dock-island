import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import {
  applyAccountCommand,
  emptyAccountsConfig,
  loadAccountsConfig,
  resolveAccounts,
  saveAccountsConfig,
} from '../accounts.mjs';
import { getHooksStatus, installCodexHooks, installClaudeHooks } from '../install-hooks.mjs';
import { collectCodexSnapshot, parseCodexRateLimits } from '../codexCollector.mjs';

async function withHome(fn) {
  const homeDir = await fs.mkdtemp(path.join(os.tmpdir(), 'island-accounts-'));
  // No PATH: agy detection must come from the folders made by each test only.
  const env = { PATH: '' };
  try {
    await fn({ homeDir, env, ctx: { env, homeDir } });
  } finally {
    await fs.rm(homeDir, { recursive: true, force: true });
  }
}

test('accounts: nothing installed means zero accounts; standard homes are detected', async () => {
  await withHome(async ({ homeDir, ctx }) => {
    assert.deepEqual((await resolveAccounts(emptyAccountsConfig(), ctx)).accounts, []);

    await fs.mkdir(path.join(homeDir, '.codex', 'sessions'), { recursive: true });
    // An empty ~/.claude (no credentials, projects or settings) is not an account.
    await fs.mkdir(path.join(homeDir, '.claude'), { recursive: true });
    const { accounts } = await resolveAccounts(emptyAccountsConfig(), ctx);
    assert.deepEqual(accounts.map((a) => a.id), ['codex']);
    assert.equal(accounts[0].label, 'Codex');
    assert.equal(accounts[0].tone, 0);
  });
});

test('accounts: add a second Claude by folder, rename, pin up to two, remove and restore', async () => {
  await withHome(async ({ homeDir, ctx }) => {
    await fs.mkdir(path.join(homeDir, '.claude', 'projects'), { recursive: true });
    await fs.mkdir(path.join(homeDir, '.codex', 'sessions'), { recursive: true });
    await fs.mkdir(path.join(homeDir, '.claude-work', 'projects'), { recursive: true });
    await fs.mkdir(path.join(homeDir, 'empty'), { recursive: true });
    let cfg = emptyAccountsConfig();

    const missing = await applyAccountCommand(cfg, { op: 'add', product: 'claude', home: '~/nope', label: 'X' }, ctx);
    assert.equal(missing.ok, false);
    assert.match(missing.message, /Pasta não encontrada/);

    const notClaude = await applyAccountCommand(cfg, { op: 'add', product: 'claude', home: '~/empty' }, ctx);
    assert.equal(notClaude.ok, false);
    assert.match(notClaude.message, /CLAUDE_CONFIG_DIR=~\/empty/);

    const dup = await applyAccountCommand(cfg, { op: 'add', product: 'claude', home: '~/.claude' }, ctx);
    assert.equal(dup.ok, false);

    const agy = await applyAccountCommand(cfg, { op: 'add', product: 'antigravity', home: '~/.claude-work' }, ctx);
    assert.equal(agy.ok, false);

    const added = await applyAccountCommand(cfg, { op: 'add', product: 'claude', home: '~/.claude-work', label: 'Trabalho' }, ctx);
    assert.equal(added.ok, true);
    assert.equal(added.id, 'claude-trabalho');
    cfg = added.config;

    let resolved = await resolveAccounts(cfg, ctx);
    assert.deepEqual(resolved.accounts.map((a) => [a.id, a.tone]), [
      ['claude', 0],
      ['codex', 0],
      ['claude-trabalho', 1],
    ]);
    assert.equal(resolved.accounts[2].home, path.join(homeDir, '.claude-work'));

    cfg = (await applyAccountCommand(cfg, { op: 'rename', id: 'claude', label: 'Pessoal' }, ctx)).config;
    assert.equal((await resolveAccounts(cfg, ctx)).accounts[0].label, 'Pessoal');
    // Back to the default name: no override is kept.
    cfg = (await applyAccountCommand(cfg, { op: 'rename', id: 'claude', label: '' }, ctx)).config;
    assert.deepEqual(cfg.labels, {});

    for (const id of ['claude', 'codex', 'claude-trabalho']) {
      cfg = (await applyAccountCommand(cfg, { op: 'pin', id, pinned: true }, ctx)).config;
    }
    assert.deepEqual(cfg.pinned, ['codex', 'claude-trabalho']); // the oldest pin made room
    cfg = (await applyAccountCommand(cfg, { op: 'pin', id: 'codex', pinned: false }, ctx)).config;
    assert.deepEqual(cfg.pinned, ['claude-trabalho']);

    // A detected account is hidden, not deleted; a custom one is deleted.
    cfg = (await applyAccountCommand(cfg, { op: 'remove', id: 'claude' }, ctx)).config;
    cfg = (await applyAccountCommand(cfg, { op: 'remove', id: 'claude-trabalho' }, ctx)).config;
    resolved = await resolveAccounts(cfg, ctx);
    assert.deepEqual(resolved.accounts.map((a) => a.id), ['codex']);
    assert.deepEqual(resolved.hidden.map((a) => a.id), ['claude']);
    assert.deepEqual(resolved.pinned, []);

    cfg = (await applyAccountCommand(cfg, { op: 'restore', id: 'claude' }, ctx)).config;
    assert.deepEqual((await resolveAccounts(cfg, ctx)).accounts.map((a) => a.id), ['claude', 'codex']);

    // Round trip through the file, and garbage in it is dropped.
    const file = path.join(homeDir, '.config', 'win-dynamic-island', 'accounts.json');
    await saveAccountsConfig(file, { ...cfg, custom: [{ id: 'x', product: 'antigravity', home: '/tmp' }], pinned: ['a', 'b', 'c'] });
    const loaded = await loadAccountsConfig(file);
    assert.deepEqual(loaded.custom, []);
    assert.deepEqual(loaded.pinned, ['a', 'b']);
  });
});

test('hooks: Codex hooks.json keeps foreign entries; status is per account and wants --account', async () => {
  await withHome(async ({ homeDir }) => {
    const codexHome = path.join(homeDir, '.codex');
    await fs.mkdir(codexHome, { recursive: true });
    const file = path.join(codexHome, 'hooks.json');
    await fs.writeFile(file, JSON.stringify({ hooks: { Stop: [{ hooks: [{ type: 'command', command: 'other-tool' }] }] } }));
    const account = { id: 'codex', product: 'codex', home: codexHome };

    assert.equal((await getHooksStatus([account])).codex, 'missing');
    await installCodexHooks({ account });
    await installCodexHooks({ account }); // idempotent
    const data = JSON.parse(await fs.readFile(file, 'utf8'));
    assert.deepEqual(Object.keys(data.hooks).sort(), [
      'Interrupt',
      'PermissionRequest',
      'PostToolUse',
      'PreToolUse',
      'SessionEnd',
      'Stop',
      'UserPromptSubmit',
    ]);
    assert.equal(data.hooks.Stop.length, 2);
    assert.equal(data.hooks.Stop[0].hooks[0].command, 'other-tool');
    const ours = data.hooks.PermissionRequest[0];
    assert.equal(ours.matcher, undefined);
    assert.match(ours.hooks[0].command, /--account=codex --provider=codex --event=PermissionRequest$/);
    assert.ok(ours.hooks[0].timeout <= 3);
    assert.equal((await getHooksStatus([account])).codex, 'installed');

    // A Claude hook written before accounts (no --account) reads as outdated, and all lifecycle events install.
    const claudeHome = path.join(homeDir, '.claude-work');
    await fs.mkdir(claudeHome, { recursive: true });
    const claude = { id: 'claude-trabalho', product: 'claude', home: claudeHome };
    await installClaudeHooks({ account: claude });
    assert.equal((await getHooksStatus([claude]))['claude-trabalho'], 'installed');
    const settingsPath = path.join(claudeHome, 'settings.json');
    const claudeData = JSON.parse(await fs.readFile(settingsPath, 'utf8'));
    assert.deepEqual(Object.keys(claudeData.hooks).sort(), [
      'Notification',
      'PermissionDenied',
      'PostToolUse',
      'PostToolUseFailure',
      'PreToolUse',
      'SessionEnd',
      'Stop',
      'StopFailure',
      'UserPromptSubmit',
    ]);
    for (const ev of ['PreToolUse', 'PostToolUse', 'PostToolUseFailure', 'PermissionDenied']) {
      assert.equal(claudeData.hooks[ev][0].matcher, '*');
    }
    for (const ev of ['UserPromptSubmit', 'Stop', 'StopFailure', 'SessionEnd', 'Notification']) {
      assert.equal(claudeData.hooks[ev][0].matcher, undefined);
    }
    const settings = await fs.readFile(settingsPath, 'utf8');
    await fs.writeFile(settingsPath, settings.replaceAll('--account=claude-trabalho ', ''));
    assert.equal((await getHooksStatus([claude]))['claude-trabalho'], 'outdated');
  });
});

test('codex: rate limits map to 5h/7d windows; a window past its reset reads as unused', () => {
  const now = Date.parse('2026-12-19T12:00:00Z');
  const parsed = parseCodexRateLimits(
    {
      primary: { used_percent: 49, window_minutes: 300, resets_at: Date.parse('2026-12-19T10:00:00Z') / 1000 },
      secondary: { used_percent: 21, window_minutes: 10080, resets_at: Date.parse('2026-12-21T00:00:00Z') / 1000 },
      plan_type: 'plus',
    },
    now
  );
  assert.equal(parsed.planLabel, 'Plus');
  assert.equal(parsed.sessionLimit.label, 'Sessão (5h)');
  assert.equal(parsed.sessionLimit.usedPercent, 0);
  assert.equal(parsed.sessionLimit.isUnused, true);
  assert.equal(parsed.weeklyLimit.usedPercent, 21);
  assert.equal(parsed.weeklyLimit.resetsAt, '2026-12-21T00:00:00.000Z');
  assert.equal(parseCodexRateLimits(null), null);
});

test('codex: collector reads the newest rollout that has limits and lists running sessions', async () => {
  await withHome(async ({ homeDir }) => {
    const codexHome = path.join(homeDir, '.codex');
    const dir = path.join(codexHome, 'sessions', '2026', '12', '19');
    await fs.mkdir(dir, { recursive: true });
    const now = Date.now();
    const iso = (ms) => new Date(ms).toISOString();
    const count = (used) =>
      JSON.stringify({
        timestamp: iso(now - 60_000),
        type: 'event_msg',
        payload: {
          type: 'token_count',
          rate_limits: {
            primary: { used_percent: used, window_minutes: 300, resets_at: Math.floor((now + 3_600_000) / 1000) },
            secondary: { used_percent: 10, window_minutes: 10080, resets_at: Math.floor((now + 86_400_000) / 1000) },
            plan_type: 'pro',
          },
        },
      });
    const meta = JSON.stringify({ type: 'session_meta', payload: { cwd: '/home/t/dev/api' } });
    const ctxLine = JSON.stringify({ type: 'turn_context', payload: { model: 'gpt-6.3-astra', cwd: '/home/t/dev/api' } });
    const older = path.join(dir, 'rollout-2026-12-19T08-00-00-00000000-0000-0000-0000-000000000001.jsonl');
    const newest = path.join(dir, 'rollout-2026-12-19T11-00-00-00000000-0000-0000-0000-000000000002.jsonl');
    await fs.writeFile(older, [meta, ctxLine, count(42)].join('\n') + '\n');
    await fs.utimes(older, new Date(now - 3_600_000), new Date(now - 3_600_000));
    await fs.writeFile(newest, [meta, ctxLine].join('\n') + '\n'); // just started: no limits yet

    const res = await collectCodexSnapshot({ codexHome });
    assert.equal(res.snapshot.status, 'connected');
    assert.equal(res.snapshot.planLabel, 'Pro');
    assert.equal(res.snapshot.sessionLimit.usedPercent, 42);
    assert.equal(res.snapshot.activeModel, 'GPT-6.3 Astra');
    assert.equal(res.transcriptTasks.length, 1);
    assert.equal(res.transcriptTasks[0].id, 'codex-rollout-00000000-0000-0000-0000-000000000002');
    assert.equal(res.transcriptTasks[0].project, 'api');
  });
});
