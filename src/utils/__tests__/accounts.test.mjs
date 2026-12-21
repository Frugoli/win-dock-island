import test from 'node:test';
import assert from 'node:assert/strict';
import { accountColor, pillAccounts, taskAccountLabel } from '../accounts.ts';

const acc = (id, provider, tone, session, weekly = null) => ({
  id,
  provider,
  label: id,
  tone,
  sessionLimit: session == null ? null : { id: 's', usedPercent: session },
  weeklyLimit: weekly == null ? null : { id: 'w', usedPercent: weekly },
});

test('pillAccounts: pinned first, then the accounts closest to a limit', () => {
  const accounts = [acc('claude', 'claude', 0, 20), acc('codex', 'codex', 0, 10, 90), acc('agy', 'antigravity', 0, 50)];
  assert.deepEqual(pillAccounts({ accounts }).map((a) => a.id), ['codex', 'agy']);
  assert.deepEqual(pillAccounts({ accounts, pinned: ['claude'] }).map((a) => a.id), ['claude', 'codex']);
  assert.deepEqual(pillAccounts({ accounts, pinned: ['agy', 'claude'] }).map((a) => a.id), ['agy', 'claude']);
  // A pin to an account that is gone frees its slot.
  assert.deepEqual(pillAccounts({ accounts, pinned: ['gone', 'claude'] }).map((a) => a.id), ['claude', 'codex']);
  assert.deepEqual(pillAccounts({ accounts: [acc('only', 'codex', 0, null)] }).map((a) => a.id), ['only']);
  assert.deepEqual(pillAccounts({ accounts: [] }), []);
  assert.deepEqual(pillAccounts(null), []);
});

test('accountColor: product color, darker shade for the second account, repeats after that', () => {
  assert.equal(accountColor(acc('a', 'claude', 0)), '#d97757');
  assert.equal(accountColor(acc('b', 'claude', 1)), '#a04c2c');
  assert.equal(accountColor(acc('c', 'claude', 2)), '#d97757');
  assert.equal(accountColor(acc('x', 'codex', 0)), '#00b08e');
});

test('taskAccountLabel: by account id, then by product for tasks without one', () => {
  const snapshot = { accounts: [{ ...acc('claude-w', 'claude', 0), label: 'Trabalho' }] };
  assert.equal(taskAccountLabel(snapshot, { provider: 'claude', accountId: 'claude-w' }), 'Trabalho');
  assert.equal(taskAccountLabel(snapshot, { provider: 'claude' }), 'Trabalho');
  assert.equal(taskAccountLabel(snapshot, { provider: 'codex' }), 'Codex');
});
