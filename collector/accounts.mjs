/**
 * Accounts: which agent products the island tracks, and with which home folder each.
 *
 * Every product is optional. An account is one home folder of one product: Claude Code and Codex
 * keep a separate login per folder (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`), so one person can have
 * several accounts of the same product. Antigravity keeps one login per WSL user.
 *
 * Standard homes are detected on every start. The user's own choices (accounts added by hand,
 * detected ones they removed, names, the two pinned to the pill) live in
 * `~/.config/win-dynamic-island/accounts.json`, inside WSL, since every path here is a WSL path.
 */
import fs from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';

export const PRODUCTS = ['claude', 'codex', 'antigravity'];
export const PRODUCT_NAMES = { claude: 'Claude', codex: 'Codex', antigravity: 'Antigravity' };
/** Products with one login per home folder, so an extra account can be added by folder. */
export const MULTI_ACCOUNT_PRODUCTS = new Set(['claude', 'codex']);
export const MAX_PINNED = 2;
const MAX_LABEL = 32;

// Files whose presence shows the product was set up in a folder. Only their existence is checked:
// credentials are never read here.
const HOME_MARKERS = {
  claude: ['.credentials.json', 'projects', 'settings.json'],
  codex: ['auth.json', 'sessions', 'config.toml'],
  antigravity: ['brain', 'settings.json'],
};

export function defaultHome(product, { env = process.env, homeDir = os.homedir() } = {}) {
  if (product === 'claude') return env.CLAUDE_CONFIG_DIR || path.join(homeDir, '.claude');
  if (product === 'codex') return env.CODEX_HOME || path.join(homeDir, '.codex');
  return path.join(homeDir, '.gemini', 'antigravity-cli');
}

export function accountsConfigPath({ env = process.env, homeDir = os.homedir() } = {}) {
  const base = env.XDG_CONFIG_HOME || path.join(homeDir, '.config');
  return path.join(base, 'win-dynamic-island', 'accounts.json');
}

/** `~/x` and `~` expand to the WSL home; anything else must already be absolute. */
export function expandHome(input, homeDir = os.homedir()) {
  const raw = String(input ?? '').trim();
  if (raw === '~') return homeDir;
  if (raw.startsWith('~/')) return path.join(homeDir, raw.slice(2));
  return raw;
}

/** `/home/me/.claude-work` -> `~/.claude-work`, for display. */
export function displayHome(home, homeDir = os.homedir()) {
  if (home === homeDir) return '~';
  if (home.startsWith(`${homeDir}/`)) return `~/${home.slice(homeDir.length + 1)}`;
  return home;
}

async function exists(p) {
  try {
    await fs.access(p);
    return true;
  } catch {
    return false;
  }
}

export async function homeLooksValid(product, home) {
  for (const marker of HOME_MARKERS[product] ?? []) {
    if (await exists(path.join(home, marker))) return true;
  }
  return false;
}

/** The agy CLI can exist before its data folder does (installed, not used yet). */
async function agyInstalled({ env, homeDir }) {
  const candidates = [env.AGY_BIN, path.join(homeDir, '.local', 'bin', 'agy'), '/usr/local/bin/agy'];
  // Windows folders on PATH (/mnt/c/...) are slow to probe over 9P and never hold the WSL CLI.
  for (const dir of String(env.PATH || '').split(':')) {
    if (dir && !dir.startsWith('/mnt/')) candidates.push(path.join(dir, 'agy'));
  }
  for (const c of candidates) {
    if (c && (await exists(c))) return true;
  }
  return false;
}

export function emptyAccountsConfig() {
  return { version: 1, custom: [], hidden: [], labels: {}, pinned: [] };
}

function sanitizeConfig(raw) {
  const cfg = emptyAccountsConfig();
  if (!raw || typeof raw !== 'object') return cfg;
  if (Array.isArray(raw.custom)) {
    const seen = new Set();
    for (const c of raw.custom) {
      if (!c || typeof c !== 'object') continue;
      const id = String(c.id ?? '');
      if (!id || seen.has(id) || !MULTI_ACCOUNT_PRODUCTS.has(c.product)) continue;
      if (typeof c.home !== 'string' || !path.isAbsolute(c.home)) continue;
      seen.add(id);
      cfg.custom.push({ id, product: c.product, label: String(c.label ?? '').slice(0, MAX_LABEL), home: c.home });
    }
  }
  if (Array.isArray(raw.hidden)) cfg.hidden = raw.hidden.filter((id) => PRODUCTS.includes(id));
  if (raw.labels && typeof raw.labels === 'object') {
    for (const [id, label] of Object.entries(raw.labels)) {
      if (typeof label === 'string' && label.trim()) cfg.labels[id] = label.trim().slice(0, MAX_LABEL);
    }
  }
  if (Array.isArray(raw.pinned)) cfg.pinned = raw.pinned.filter((id) => typeof id === 'string').slice(0, MAX_PINNED);
  return cfg;
}

export async function loadAccountsConfig(file) {
  try {
    return sanitizeConfig(JSON.parse(await fs.readFile(file, 'utf8')));
  } catch {
    return emptyAccountsConfig();
  }
}

export async function saveAccountsConfig(file, cfg) {
  await fs.mkdir(path.dirname(file), { recursive: true });
  const tmp = `${file}.tmp.${process.pid}.${Date.now()}`;
  try {
    await fs.writeFile(tmp, `${JSON.stringify(cfg, null, 2)}\n`, 'utf8');
    await fs.rename(tmp, file);
  } catch (err) {
    await fs.rm(tmp, { force: true }).catch(() => {});
    throw err;
  }
}

/**
 * Detected standard homes (minus the ones the user removed) followed by the accounts added by hand.
 * `tone` numbers the accounts of one product (0, 1, ...) so the UI can shade their color apart.
 * `hidden` lists the detected accounts the user removed, so Settings can offer them back.
 */
export async function resolveAccounts(cfg, { env = process.env, homeDir = os.homedir() } = {}) {
  const accounts = [];
  const hidden = [];
  for (const product of PRODUCTS) {
    const home = defaultHome(product, { env, homeDir });
    const detected =
      product === 'antigravity'
        ? (await exists(home)) || (await agyInstalled({ env, homeDir }))
        : await homeLooksValid(product, home);
    if (!detected) continue;
    const account = {
      id: product,
      product,
      label: cfg.labels[product] || PRODUCT_NAMES[product],
      home,
      custom: false,
    };
    if (cfg.hidden.includes(product)) hidden.push(account);
    else accounts.push(account);
  }
  for (const c of cfg.custom) {
    accounts.push({
      id: c.id,
      product: c.product,
      label: cfg.labels[c.id] || c.label || PRODUCT_NAMES[c.product],
      home: c.home,
      custom: true,
    });
  }
  const perProduct = {};
  for (const a of accounts) {
    a.tone = perProduct[a.product] ?? 0;
    perProduct[a.product] = a.tone + 1;
  }
  const ids = new Set(accounts.map((a) => a.id));
  return { accounts, hidden, pinned: cfg.pinned.filter((id) => ids.has(id)) };
}

function slugify(label) {
  return String(label)
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 24);
}

function uniqueId(product, label, taken) {
  const base = `${product}-${slugify(label) || 'conta'}`;
  let id = base;
  for (let n = 2; taken.has(id); n++) id = `${base}-${n}`;
  return id;
}

async function samePath(a, b) {
  const [ra, rb] = await Promise.all([fs.realpath(a).catch(() => a), fs.realpath(b).catch(() => b)]);
  return ra === rb;
}

const fail = (message) => ({ ok: false, message });

/**
 * Applies one account command from the UI to a copy of the config.
 * Returns `{ ok, message, config?, id? }`; `config` is set only when something changed.
 *   add     { product, home, label }  adds a Claude or Codex account by folder
 *   remove  { id }                    custom: deleted; detected: hidden until restored
 *   restore { id }                    brings back a detected account that was removed
 *   rename  { id, label }             empty label goes back to the default name
 *   pin     { id, pinned }            up to MAX_PINNED: pinning a third unpins the oldest
 */
export async function applyAccountCommand(cfg, msg, { env = process.env, homeDir = os.homedir() } = {}) {
  const next = sanitizeConfig(JSON.parse(JSON.stringify(cfg)));
  const op = String(msg?.op ?? '');
  const { accounts, hidden } = await resolveAccounts(next, { env, homeDir });
  const byId = new Map(accounts.map((a) => [a.id, a]));

  if (op === 'add') {
    const product = String(msg.product ?? '');
    if (!PRODUCTS.includes(product)) return fail('Produto desconhecido.');
    if (!MULTI_ACCOUNT_PRODUCTS.has(product)) {
      return fail('O Antigravity guarda uma conta só por usuário do WSL: ela já é detectada sozinha.');
    }
    const home = path.normalize(expandHome(msg.home, homeDir));
    if (!home || !path.isAbsolute(home)) return fail('Informe a pasta como caminho do WSL, por exemplo ~/.claude-trabalho.');
    let st = null;
    try {
      st = await fs.stat(home);
    } catch {
      // handled below
    }
    if (!st?.isDirectory()) return fail(`Pasta não encontrada no WSL: ${displayHome(home, homeDir)}`);
    if (!(await homeLooksValid(product, home))) {
      const envVar = product === 'claude' ? 'CLAUDE_CONFIG_DIR' : 'CODEX_HOME';
      return fail(
        `${displayHome(home, homeDir)} não parece uma pasta do ${PRODUCT_NAMES[product]}. ` +
          `Faça login uma vez com ${envVar}=${displayHome(home, homeDir)}.`
      );
    }
    for (const a of [...accounts, ...hidden]) {
      if (a.product === product && (await samePath(a.home, home))) {
        return fail(`Essa pasta já é a conta "${a.label}".`);
      }
    }
    const label = String(msg.label ?? '').trim().slice(0, MAX_LABEL) || `${PRODUCT_NAMES[product]} ${
      accounts.filter((a) => a.product === product).length + 1
    }`;
    const taken = new Set([...accounts, ...hidden].map((a) => a.id));
    const id = uniqueId(product, label, taken);
    next.custom.push({ id, product, label, home });
    return { ok: true, message: `Conta "${label}" adicionada.`, config: next, id };
  }

  const id = String(msg?.id ?? '');

  if (op === 'restore') {
    if (!next.hidden.includes(id)) return fail('Essa conta não está oculta.');
    next.hidden = next.hidden.filter((h) => h !== id);
    return { ok: true, message: 'Conta restaurada.', config: next, id };
  }

  const account = byId.get(id);
  if (!account) return fail('Conta não encontrada.');

  if (op === 'remove') {
    if (account.custom) next.custom = next.custom.filter((c) => c.id !== id);
    else if (!next.hidden.includes(id)) next.hidden.push(id);
    next.pinned = next.pinned.filter((p) => p !== id);
    if (account.custom) delete next.labels[id];
    return { ok: true, message: `Conta "${account.label}" removida da ilha.`, config: next, id };
  }

  if (op === 'rename') {
    const label = String(msg.label ?? '').trim().slice(0, MAX_LABEL);
    if (account.custom) {
      const entry = next.custom.find((c) => c.id === id);
      entry.label = label || PRODUCT_NAMES[account.product];
      delete next.labels[id];
    } else if (label && label !== PRODUCT_NAMES[account.product]) {
      next.labels[id] = label;
    } else {
      delete next.labels[id];
    }
    return { ok: true, message: 'Nome atualizado.', config: next, id };
  }

  if (op === 'pin') {
    const pinned = next.pinned.filter((p) => p !== id && byId.has(p));
    if (msg.pinned !== false) {
      pinned.push(id);
      while (pinned.length > MAX_PINNED) pinned.shift();
    }
    next.pinned = pinned;
    return { ok: true, message: msg.pinned === false ? 'Conta desafixada.' : 'Conta fixada na pílula.', config: next, id };
  }

  return fail('Comando de conta desconhecido.');
}
