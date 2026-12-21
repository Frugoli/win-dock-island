// T1: guarantees that showing limits never spends model tokens.
//  1. Network: the collector only talks to the read-only OAuth usage endpoint and to localhost.
//     No inference endpoints (/v1/messages, generateContent, ...) anywhere in collector/.
//  2. CLIs: the only agy subcommand executed is `usage`; `claude` is never executed.
//  3. Hooks: every installed hook is `type: "command"` (no prompt/agent hooks) and
//     hook-notify.mjs prints NOTHING to stdout. Claude Code injects stdout of
//     UserPromptSubmit/SessionStart hooks into the model context, which would cost tokens.
// Usage: node scripts/dev/token-safety-check.mjs
import { readFileSync, readdirSync, mkdtempSync, rmSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const COLLECTOR = path.join(ROOT, 'collector');
let failed = 0;
const check = (name, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  (${detail})` : ''}`);
};

const files = readdirSync(COLLECTOR).filter((f) => f.endsWith('.mjs'));
const sources = Object.fromEntries(files.map((f) => [f, readFileSync(path.join(COLLECTOR, f), 'utf8')]));

// 1. Network
const ALLOWED_URL = [/^https:\/\/api\.anthropic\.com\/api\/oauth\/usage$/, /^http:\/\/127\.0\.0\.1[:/]/];
const urls = [];
for (const [f, src] of Object.entries(sources)) {
  for (const m of src.matchAll(/https?:\/\/[^\s'"`)]+/g)) urls.push({ f, url: m[0].replace(/\$\{[^}]*\}.*/, '') });
}
const badUrls = urls.filter(({ url }) => !ALLOWED_URL.some((re) => re.test(url)));
check('coletor só acessa /api/oauth/usage e 127.0.0.1', badUrls.length === 0, badUrls.map((u) => `${u.f}: ${u.url}`).join(', '));

const INFERENCE = /\/v1\/messages|\/v1\/complete|generateContent|streamGenerateContent|\/chat\/completions/;
const inf = Object.entries(sources).filter(([, src]) => INFERENCE.test(src)).map(([f]) => f);
check('nenhum endpoint de inferência no coletor', inf.length === 0, inf.join(', '));

const oauthGet = /OAUTH_USAGE_URL[\s\S]{0,120}method:\s*'GET'/.test(sources['claudeCollector.mjs'] || '');
check('consulta OAuth do Claude é GET sem corpo', oauthGet && !/OAUTH_USAGE_URL[\s\S]{0,300}body:/.test(sources['claudeCollector.mjs'] || ''));

// 2. CLIs executed
const execCalls = [];
for (const [f, src] of Object.entries(sources)) {
  for (const m of src.matchAll(/(?:execFn|execFile|execFileAsync|spawn)\(\s*([^,]+),\s*\[([^\]]*)\]/g)) execCalls.push({ f, bin: m[1].trim(), args: m[2].trim() });
}
const badExec = execCalls.filter(({ args }) => !/^'usage',\s*'--json'$/.test(args));
check("só executa 'agy usage --json'", badExec.length === 0, badExec.length ? badExec.map((e) => `${e.f}: ${e.bin} [${e.args}]`).join(', ') : `${execCalls.length} chamada(s) encontrada(s)`);
const runsClaude = Object.entries(sources).filter(([, src]) => /(?:execFile|spawn|exec)\w*\(\s*['"`]claude['"`]/.test(src)).map(([f]) => f);
check('nunca executa o CLI claude', runsClaude.length === 0, runsClaude.join(', '));

// 3. Hooks
const installer = sources['install-hooks.mjs'] || '';
const hookTypes = [...installer.matchAll(/type:\s*'([a-z]+)'/g)].map((m) => m[1]);
check("instalador só cria hooks type: 'command'", hookTypes.length > 0 && hookTypes.every((t) => t === 'command'), `tipos: ${[...new Set(hookTypes)].join(', ')}`);

const tmp = mkdtempSync(path.join(tmpdir(), 'island-hook-'));
try {
  for (const [provider, event] of [
    ['claude', 'UserPromptSubmit'],
    ['claude', 'SessionStart'],
    ['claude', 'PreToolUse'],
    ['claude', 'Stop'],
    ['antigravity', 'UserPromptSubmit'],
    ['codex', 'PermissionRequest'],
    ['codex', 'Stop'],
  ]) {
    const t0 = Date.now();
    const r = spawnSync(process.execPath, [path.join(COLLECTOR, 'hook-notify.mjs'), `--provider=${provider}`, `--event=${event}`], {
      input: JSON.stringify({ session_id: 'test', prompt: 'hello', cwd: tmp }),
      env: { ...process.env, ISLAND_HOOK_PORT: '1' }, // closed port: receiver offline
      encoding: 'utf8',
      timeout: 5000,
    });
    const ms = Date.now() - t0;
    // Antigravity parses every hook's stdout as JSON and needs `{}` (its no-op); for the others an
    // empty stdout keeps the normal flow (Codex: the approval prompt still shows).
    const expected = provider === 'antigravity' ? '{}\n' : '';
    const what = provider === 'antigravity' ? 'stdout {}' : 'stdout vazio';
    check(`hook-notify ${provider}/${event}: ${what}, exit 0, < 1s`, r.status === 0 && r.stdout === expected && ms < 1000, `exit=${r.status} stdout=${JSON.stringify(r.stdout.slice(0, 40))} ${ms}ms`);
  }
} finally {
  rmSync(tmp, { recursive: true, force: true });
}

process.exit(failed ? 1 : 0);
