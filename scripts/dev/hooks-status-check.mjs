// U4: contract for detecting whether the real-time hooks are already configured.
// install-hooks.mjs must export `getHooksStatus()` (read-only, never writes) returning
//   { claude: State, antigravity: State }
// State = 'installed' | 'partial' | 'outdated' | 'missing' | 'not-applicable' | 'unknown'
//   not-applicable: the tool's config dir does not exist (~/.claude or ~/.gemini)
//   missing:        dir exists, none of our hooks
//   partial:        some of our events are missing
//   outdated:       our hooks exist but point to a hook-notify.mjs path other than the current one
//   unknown:        config file exists but cannot be parsed (file must stay untouched)
// Runs everything in a temp HOME. Usage: node scripts/dev/hooks-status-check.mjs
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const mod = await import(path.join(ROOT, 'collector/install-hooks.mjs'));
let failed = 0;
const check = (name, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? `  (${detail})` : ''}`);
};

if (typeof mod.getHooksStatus !== 'function') {
  check('install-hooks.mjs exporta getHooksStatus()', false, 'função não encontrada');
  process.exit(1);
}

const realHome = process.env.HOME;
const home = mkdtempSync(path.join(tmpdir(), 'island-hooks-status-'));
process.env.HOME = home;
const claudeFile = path.join(home, '.claude', 'settings.json');
const agyFile = path.join(home, '.gemini', 'config', 'hooks.json');
const status = async () => mod.getHooksStatus();

try {
  let s = await status();
  check('sem ~/.claude e ~/.gemini → not-applicable', s.claude === 'not-applicable' && s.antigravity === 'not-applicable', JSON.stringify(s));

  mkdirSync(path.dirname(claudeFile), { recursive: true });
  mkdirSync(path.dirname(agyFile), { recursive: true });
  writeFileSync(claudeFile, JSON.stringify({ model: 'opus' }));
  s = await status();
  check('diretórios sem nossos hooks → missing', s.claude === 'missing' && s.antigravity === 'missing', JSON.stringify(s));

  await mod.installAllHooks();
  s = await status();
  check('depois de installAllHooks() → installed', s.claude === 'installed' && s.antigravity === 'installed', JSON.stringify(s));

  const claudeJson = JSON.parse(readFileSync(claudeFile, 'utf8'));
  const firstEvent = Object.keys(claudeJson.hooks)[0];
  delete claudeJson.hooks[firstEvent];
  writeFileSync(claudeFile, JSON.stringify(claudeJson));
  s = await status();
  check(`sem o evento ${firstEvent} → partial`, s.claude === 'partial', JSON.stringify(s));

  await mod.installAllHooks();
  writeFileSync(claudeFile, readFileSync(claudeFile, 'utf8').replaceAll(path.join(ROOT, 'collector'), '/caminho/antigo/collector'));
  s = await status();
  check('hooks apontando para outro caminho → outdated', s.claude === 'outdated', JSON.stringify(s));

  const broken = '{ "model": "opus", }';
  writeFileSync(claudeFile, broken);
  s = await status();
  check('settings.json inválido → unknown', s.claude === 'unknown', JSON.stringify(s));
  check('getHooksStatus() não altera o arquivo inválido', readFileSync(claudeFile, 'utf8') === broken);
} finally {
  process.env.HOME = realHome;
  rmSync(home, { recursive: true, force: true });
}

process.exit(failed ? 1 : 0);
