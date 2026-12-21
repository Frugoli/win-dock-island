#!/usr/bin/env node
/**
 * Safe, idempotent installer of the island's lifecycle hooks, one account at a time:
 *   Claude Code  <home>/settings.json          (home: ~/.claude or a CLAUDE_CONFIG_DIR)
 *   Codex        <home>/hooks.json             (home: ~/.codex or a CODEX_HOME)
 *   Antigravity  ~/.gemini/config/hooks.json   (one per WSL user)
 * Each command carries `--account=<id>` so the island knows which account a task belongs to.
 * Creates .bak backups before modifying existing configuration files.
 */
import fs from 'node:fs/promises';
import path from 'node:path';
import os from 'node:os';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const HOOK_NOTIFY_PATH = path.join(__dirname, 'hook-notify.mjs');
const MARKER = 'hook-notify.mjs';

const EVENTS = [
  'UserPromptSubmit',
  'PreToolUse',
  'PostToolUse',
  'PostToolUseFailure',
  'PermissionDenied',
  'Stop',
  'StopFailure',
  'SessionEnd',
  'Notification',
];
const CLAUDE_TOOL_EVENTS = new Set(['PreToolUse', 'PostToolUse', 'PostToolUseFailure', 'PermissionDenied']);
// Antigravity has no UserPromptSubmit: PreInvocation (before every model call) marks the turn as running.
// SessionStart is left out: it can fire with no turn behind it, leaving a "running" task with no Stop.
const AGY_EVENTS = ['PreInvocation', 'PreToolUse', 'PostToolUse', 'Stop'];
// Only tool events take the `{ matcher, hooks: [...] }` wrapper in Antigravity; the others are a flat
// list of handlers. A wrapped entry there makes agy reject the whole hooks.json when a turn starts.
const AGY_GROUPED_EVENTS = new Set(['PreToolUse', 'PostToolUse']);
// Codex (developers.openai.com/codex/hooks): PermissionRequest is the approval prompt and Interrupt
// a user cancel. An empty stdout keeps Codex's normal approval flow. Every entry is a matcher group;
// no matcher means every tool. New hooks only run after the user trusts them once in `/hooks`.
const CODEX_EVENTS = [
  'UserPromptSubmit',
  'PreToolUse',
  'PermissionRequest',
  'PostToolUse',
  'Stop',
  'Interrupt',
  'SessionEnd',
];
const CODEX_GROUPED_EVENTS = new Set(CODEX_EVENTS);

/** The accounts the island had before accounts existed: standard Claude and Antigravity homes. */
function defaultAccounts() {
  const home = os.homedir();
  return [
    { id: 'claude', product: 'claude', home: path.join(home, '.claude') },
    { id: 'antigravity', product: 'antigravity', home: path.join(home, '.gemini', 'antigravity-cli') },
  ];
}

/** Folder whose absence means the product is not set up, and the hooks file inside it. */
export function hookConfigFor(account) {
  if (account.product === 'claude') {
    return { dir: account.home, file: path.join(account.home, 'settings.json') };
  }
  if (account.product === 'codex') {
    return { dir: account.home, file: path.join(account.home, 'hooks.json') };
  }
  // agy keeps its data in ~/.gemini/antigravity-cli and its hooks in ~/.gemini/config.
  const geminiDir = path.dirname(account.home);
  return { dir: geminiDir, file: path.join(geminiDir, 'config', 'hooks.json') };
}

/** Handlers of one hooks.json entry: grouped (`{ hooks: [...] }`) or flat (the handler itself). */
function entryHandlers(entry) {
  if (Array.isArray(entry?.hooks)) return entry.hooks;
  return typeof entry?.command === 'string' ? [entry] : [];
}

/** Every folder and file `getHooksStatus` reads, for change detection by mtime. */
export function getHooksConfigPaths(accounts = defaultAccounts()) {
  return accounts.flatMap((a) => {
    const { dir, file } = hookConfigFor(a);
    return [dir, file];
  });
}

async function dirExists(dirPath) {
  try {
    const st = await fs.stat(dirPath);
    return st.isDirectory();
  } catch {
    return false;
  }
}

function classifyEventsMap(eventsMap, requiredEvents, groupedEvents = null, accountId = null) {
  if (!eventsMap || typeof eventsMap !== 'object' || Array.isArray(eventsMap)) {
    return 'missing';
  }

  let foundCount = 0;
  let upToDateCount = 0;

  for (const event of requiredEvents) {
    const groups = Array.isArray(eventsMap[event]) ? eventsMap[event] : [];
    const ourHooks = [];
    for (const group of groups) {
      for (const h of entryHandlers(group)) {
        if (typeof h?.command === 'string' && h.command.includes(MARKER)) {
          ourHooks.push(h.command);
        }
      }
    }
    // An Antigravity entry in the wrong shape breaks the whole file: report it as outdated.
    const wrongShape =
      groupedEvents !== null &&
      groups.some((g) => Array.isArray(g?.hooks) !== groupedEvents.has(event));
    if (ourHooks.length > 0) {
      foundCount++;
      if (wrongShape) continue;
      const current = (cmd) =>
        cmd.includes(HOOK_NOTIFY_PATH) && (accountId == null || cmd.includes(`--account=${accountId} `));
      if (ourHooks.some(current)) {
        upToDateCount++;
      }
    }
  }

  if (foundCount === 0) {
    for (const val of Object.values(eventsMap)) {
      if (!Array.isArray(val)) continue;
      for (const group of val) {
        if (entryHandlers(group).some((h) => typeof h?.command === 'string' && h.command.includes(MARKER))) {
          return 'partial';
        }
      }
    }
    return 'missing';
  }

  if (foundCount < requiredEvents.length) {
    return 'partial';
  }

  if (upToDateCount < requiredEvents.length) {
    return 'outdated';
  }

  return 'installed';
}

async function inspectProviderHooks(dirPath, filePath, extractMap, requiredEvents, groupedEvents = null, accountId = null) {
  if (!(await dirExists(dirPath))) {
    return 'not-applicable';
  }

  let raw;
  try {
    raw = await fs.readFile(filePath, 'utf8');
  } catch (err) {
    if (err && err.code === 'ENOENT') {
      return 'missing';
    }
    return 'unknown';
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch {
    return 'unknown';
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    return 'unknown';
  }

  return classifyEventsMap(extractMap(parsed), requiredEvents, groupedEvents, accountId);
}

function inspectAccountHooks(account) {
  const { dir, file } = hookConfigFor(account);
  if (account.product === 'claude') {
    return inspectProviderHooks(dir, file, (data) => data.hooks, EVENTS, null, account.id);
  }
  if (account.product === 'codex') {
    return inspectProviderHooks(dir, file, (data) => data.hooks, CODEX_EVENTS, CODEX_GROUPED_EVENTS, account.id);
  }
  return inspectProviderHooks(
    dir,
    file,
    (data) => data['win-dynamic-island'],
    AGY_EVENTS,
    AGY_GROUPED_EVENTS,
    account.id
  );
}

/**
 * Read-only inspection of whether the island's hooks are installed, per account id.
 * Never writes or modifies any file.
 */
export async function getHooksStatus(accounts = defaultAccounts()) {
  const states = await Promise.all(accounts.map((a) => inspectAccountHooks(a)));
  return Object.fromEntries(accounts.map((a, i) => [a.id, states[i]]));
}

async function readJsonOrDefault(filePath, fallback) {
  let raw;
  try {
    raw = await fs.readFile(filePath, 'utf8');
  } catch (err) {
    if (err && err.code === 'ENOENT') {
      return { data: fallback, existed: false };
    }
    throw new Error(`Não foi possível ler ${filePath}: ${err?.message || err}`);
  }

  let parsed;
  try {
    parsed = JSON.parse(raw);
  } catch (err) {
    throw new Error(
      `JSON inválido em ${filePath} (arquivo mantido intacto para não perder configurações): ${err?.message || err}`
    );
  }

  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new Error(
      `Estrutura JSON inesperada em ${filePath} (esperado objeto; arquivo mantido intacto).`
    );
  }

  return { data: parsed, existed: true };
}

async function writeJsonWithBackup(filePath, data, existed) {
  const dir = path.dirname(filePath);
  await fs.mkdir(dir, { recursive: true });
  if (existed) {
    await fs.copyFile(filePath, `${filePath}.bak`);
  }
  const tmpPath = path.join(
    dir,
    `.${path.basename(filePath)}.tmp.${process.pid}.${Date.now()}`
  );
  const content = `${JSON.stringify(data, null, 2)}\n`;
  try {
    await fs.writeFile(tmpPath, content, 'utf8');
    await fs.rename(tmpPath, filePath);
  } catch (err) {
    await fs.unlink(tmpPath).catch(() => {});
    throw err;
  }
}

function buildCommand(provider, accountId, event) {
  return `node "${HOOK_NOTIFY_PATH}" --account=${accountId} --provider=${provider} --event=${event}`;
}

export async function installClaudeHooks({ uninstall = false, account = defaultAccounts()[0] } = {}) {
  const settingsPath = hookConfigFor(account).file;
  const { data, existed } = await readJsonOrDefault(settingsPath, {});
  if (!data.hooks || typeof data.hooks !== 'object' || Array.isArray(data.hooks)) {
    data.hooks = {};
  }

  // Remove previous win-dynamic-island hook entries from every event first.
  for (const [event, list] of Object.entries(data.hooks)) {
    if (!Array.isArray(list)) continue;
    const cleaned = list.filter(
      (group) => !entryHandlers(group).some((h) => typeof h?.command === 'string' && h.command.includes(MARKER))
    );
    if (cleaned.length > 0) data.hooks[event] = cleaned;
    else delete data.hooks[event];
  }

  if (!uninstall) {
    for (const event of EVENTS) {
      const list = Array.isArray(data.hooks[event]) ? data.hooks[event] : [];
      const entry = {
        hooks: [
          {
            type: 'command',
            command: buildCommand('claude', account.id, event),
            timeout: 3,
          },
        ],
      };
      if (CLAUDE_TOOL_EVENTS.has(event)) {
        entry.matcher = '*';
      }
      list.push(entry);
      data.hooks[event] = list;
    }
  }

  await writeJsonWithBackup(settingsPath, data, existed);
  return settingsPath;
}

export async function installAntigravityHooks({ uninstall = false, account = defaultAccounts()[1] } = {}) {
  const hooksPath = hookConfigFor(account).file;
  const { data, existed } = await readJsonOrDefault(hooksPath, {});

  if (uninstall) {
    delete data['win-dynamic-island'];
  } else {
    const group = {};
    for (const event of AGY_EVENTS) {
      const handler = {
        type: 'command',
        command: buildCommand('antigravity', account.id, event),
        timeout: 3,
      };
      group[event] = AGY_GROUPED_EVENTS.has(event) ? [{ matcher: '.*', hooks: [handler] }] : [handler];
    }
    data['win-dynamic-island'] = group;
  }

  await writeJsonWithBackup(hooksPath, data, existed);
  return hooksPath;
}

export async function installCodexHooks({ uninstall = false, account } = {}) {
  const hooksPath = hookConfigFor(account).file;
  const { data, existed } = await readJsonOrDefault(hooksPath, {});
  if (!data.hooks || typeof data.hooks !== 'object' || Array.isArray(data.hooks)) {
    data.hooks = {};
  }

  // Our entries are removed from every event, then added back to the current ones.
  for (const [event, list] of Object.entries(data.hooks)) {
    if (!Array.isArray(list)) continue;
    const cleaned = list.filter(
      (group) => !entryHandlers(group).some((h) => typeof h?.command === 'string' && h.command.includes(MARKER))
    );
    if (cleaned.length > 0) data.hooks[event] = cleaned;
    else delete data.hooks[event];
  }

  if (!uninstall) {
    for (const event of CODEX_EVENTS) {
      const list = Array.isArray(data.hooks[event]) ? data.hooks[event] : [];
      // Interrupt allows at most 3s; the notifier exits in well under one.
      list.push({ hooks: [{ type: 'command', command: buildCommand('codex', account.id, event), timeout: 3 }] });
      data.hooks[event] = list;
    }
  }

  await writeJsonWithBackup(hooksPath, data, existed);
  return hooksPath;
}

const PRODUCT_LABELS = { claude: 'Claude', codex: 'Codex', antigravity: 'Antigravity' };

export async function installAccountHooks(account, { uninstall = false } = {}) {
  if (account.product === 'claude') return installClaudeHooks({ uninstall, account });
  if (account.product === 'codex') return installCodexHooks({ uninstall, account });
  return installAntigravityHooks({ uninstall, account });
}

/**
 * Installs (or removes) the hooks of every account. A Claude account whose folder is gone, or an
 * agy one with no ~/.gemini, is skipped: its hooks would point at nothing.
 */
export async function installAllHooks({ uninstall = false, accounts = defaultAccounts() } = {}) {
  const results = [];
  const errors = [];
  const installedCodex = [];

  for (const account of accounts) {
    const label = account.label || PRODUCT_LABELS[account.product] || account.id;
    try {
      const st = await fs.stat(hookConfigFor(account).dir).catch(() => null);
      if (!st?.isDirectory()) continue;
      const file = await installAccountHooks(account, { uninstall });
      results.push(`${label}: ${file.replace(os.homedir(), '~')}`);
      if (account.product === 'codex' && !uninstall) installedCodex.push(label);
    } catch (err) {
      errors.push(`${label}: ${err?.message || err}`);
    }
  }

  if (errors.length > 0) {
    const parts = [];
    if (results.length > 0) {
      parts.push(`Atualizados: ${results.join(' | ')}`);
    }
    parts.push(`Erros: ${errors.join(' | ')}`);
    return {
      ok: false,
      message: parts.join(' — '),
    };
  }

  if (results.length === 0) {
    return { ok: false, message: 'Nenhuma conta com pasta encontrada para configurar.' };
  }

  const codexNote =
    installedCodex.length > 0
      ? ' No Codex, rode /hooks uma vez e confie nos hooks da ilha: até lá ele não os executa.'
      : '';
  return {
    ok: true,
    message: uninstall
      ? `Hooks removidos com sucesso (${results.join(' | ')})`
      : `Hooks instalados com sucesso (${results.join(' | ')}).${codexNote}`,
  };
}

// Run when invoked directly via CLI
if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename)) {
  const uninstall = process.argv.includes('--uninstall');
  installAllHooks({ uninstall })
    .then((res) => {
      if (res.ok) {
        console.log(res.message);
        process.exit(0);
      } else {
        console.error(res.message);
        process.exit(1);
      }
    })
    .catch((err) => {
      console.error('Erro ao configurar hooks:', err?.message || err);
      process.exit(1);
    });
}
