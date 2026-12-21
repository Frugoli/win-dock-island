#!/usr/bin/env node
/**
 * Independent read-only crosscheck comparing real ~/.claude and ~/.gemini transcripts
 * against collector/usageLedger.mjs, plus initial/incremental timing and event-loop delay.
 *
 * Usage: node scripts/dev/ledger-crosscheck.mjs
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { monitorEventLoopDelay } from 'node:perf_hooks';
import { computeUsageCostUSD, normalizeModelId } from '../../collector/pricing.mjs';
import { createUsageLedger } from '../../collector/usageLedger.mjs';

const homeDir = os.homedir();
const claudeDir = process.env.CLAUDE_CONFIG_DIR || path.join(homeDir, '.claude');
const agyBase = path.join(homeDir, '.gemini', 'antigravity-cli');
const timeZone = process.env.TZ || Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC';
const nowMs = Date.now();

const dayFmt = new Intl.DateTimeFormat('en-CA', {
  timeZone,
  year: 'numeric',
  month: '2-digit',
  day: '2-digit',
});

function buildDays(count) {
  const today = dayFmt.format(nowMs);
  const [y, m, d] = today.split('-').map(Number);
  const set = new Set();
  for (let i = 0; i < count; i++) {
    const dt = new Date(Date.UTC(y, m - 1, d - i));
    set.add(
      `${dt.getUTCFullYear()}-${String(dt.getUTCMonth() + 1).padStart(2, '0')}-${String(dt.getUTCDate()).padStart(2, '0')}`
    );
  }
  return set;
}

const days1 = buildDays(1);
const days7 = buildDays(7);
const days30 = buildDays(30);
const days91 = buildDays(91);

function walk(dir, out = []) {
  try {
    for (const ent of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, ent.name);
      if (ent.isDirectory()) walk(full, out);
      else if (ent.isFile() && ent.name.endsWith('.jsonl')) out.push(full);
    }
  } catch {}
  return out;
}

// --- Independent naive pass ---
const claudeDedup = new Map();
let claudeRawLines = 0;
const unpricedModels = new Set();

for (const file of walk(path.join(claudeDir, 'projects'))) {
  const lines = fs.readFileSync(file, 'utf8').split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (!line.startsWith('{')) continue;
    let obj;
    try {
      obj = JSON.parse(line);
    } catch {
      continue;
    }
    if (obj?.type !== 'assistant' || !obj?.message?.usage) continue;
    const rawModel = obj.message.model;
    if (!rawModel || rawModel === '<synthetic>') continue;
    const tsMs = obj.timestamp ? Date.parse(obj.timestamp) : NaN;
    if (!Number.isFinite(tsMs)) continue;
    const day = dayFmt.format(tsMs);
    if (!days91.has(day)) continue;
    claudeRawLines += 1;

    const u = obj.message.usage;
    const inputTokens = Number(u.input_tokens ?? 0) || 0;
    const cacheReadTokens = Number(u.cache_read_input_tokens ?? 0) || 0;
    const outputTokens = Number(u.output_tokens ?? 0) || 0;
    const cc = u.cache_creation;
    const cw5m =
      cc && typeof cc === 'object' && (cc.ephemeral_5m_input_tokens != null || cc.ephemeral_1h_input_tokens != null)
        ? Number(cc.ephemeral_5m_input_tokens ?? 0) || 0
        : Number(u.cache_creation_input_tokens ?? 0) || 0;
    const cw1h =
      cc && typeof cc === 'object' && (cc.ephemeral_5m_input_tokens != null || cc.ephemeral_1h_input_tokens != null)
        ? Number(cc.ephemeral_1h_input_tokens ?? 0) || 0
        : 0;
    const modelId = normalizeModelId(rawModel);
    const costUSD = computeUsageCostUSD({
      provider: 'claude',
      modelId,
      inputTokens,
      cacheWrite5mTokens: cw5m,
      cacheWrite1hTokens: cw1h,
      cacheReadTokens,
      outputTokens,
      speed: u.speed ?? obj.speed,
      inferenceGeo: u.inference_geo ?? obj.inference_geo,
    });
    if (costUSD == null) unpricedModels.add(`claude:${modelId}`);
    const key = obj.message.id && obj.requestId ? `${obj.message.id}:${obj.requestId}` : `${file}:${i}`;
    const prev = claudeDedup.get(key);
    if (!prev || outputTokens >= prev.outputTokens) {
      claudeDedup.set(key, {
        day,
        modelId,
        inputTokens,
        cacheReadTokens,
        cacheWriteTokens: cw5m + cw1h,
        outputTokens,
        costUSD: costUSD ?? 0,
        hasPrice: costUSD != null,
      });
    }
  }
}

const agyDedup = new Map();
let agyRawLines = 0;
try {
  for (const ent of fs.readdirSync(path.join(agyBase, 'brain'), { withFileTypes: true })) {
    if (!ent.isDirectory()) continue;
    const tp = path.join(agyBase, 'brain', ent.name, '.system_generated', 'logs', 'transcript.jsonl');
    if (!fs.existsSync(tp)) continue;
    const lines = fs.readFileSync(tp, 'utf8').split('\n');
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim();
      if (!line.startsWith('{')) continue;
      let obj;
      try {
        obj = JSON.parse(line);
      } catch {
        continue;
      }
      if (obj?.type !== 'PLANNER_RESPONSE' || !obj.model) continue;
      const tsMs = obj.created_at ? Date.parse(obj.created_at) : NaN;
      if (!Number.isFinite(tsMs)) continue;
      const day = dayFmt.format(tsMs);
      if (!days91.has(day)) continue;
      agyRawLines += 1;

      const modelId = normalizeModelId(obj.model);
      const inputTokens = Number(obj.input_tokens ?? 0) || 0;
      const cacheReadTokens = Number(obj.cache_read_tokens ?? 0) || 0;
      const outputTokens = Number(obj.output_tokens ?? 0) || 0;
      const costUSD = computeUsageCostUSD({
        provider: 'antigravity',
        modelId,
        inputTokens,
        cacheReadTokens,
        outputTokens,
      });
      if (costUSD == null) unpricedModels.add(`antigravity:${modelId}`);
      const key = `${ent.name}:${obj.step_index ?? i}`;
      const prev = agyDedup.get(key);
      if (!prev || outputTokens >= prev.outputTokens) {
        agyDedup.set(key, {
          day,
          modelId,
          inputTokens,
          cacheReadTokens,
          cacheWriteTokens: 0,
          outputTokens,
          costUSD: costUSD ?? 0,
          hasPrice: costUSD != null,
        });
      }
    }
  }
} catch {}

function sumNaive(map, daySet) {
  let tokens = 0;
  let costUSD = 0;
  for (const e of map.values()) {
    if (!daySet.has(e.day)) continue;
    tokens += e.inputTokens + e.outputTokens + e.cacheReadTokens + e.cacheWriteTokens;
    costUSD += e.costUSD;
  }
  return { tokens, costUSD };
}

// --- Ledger pass with event-loop delay monitor ---
const hist = monitorEventLoopDelay({ resolution: 10 });
hist.enable();

const ledger = createUsageLedger({ claudeDir, agyBase, homeDir, timeZone, nowFn: () => nowMs });
const tInit0 = performance.now();
const summary = await ledger.scan();
const initialMs = performance.now() - tInit0;

hist.disable();
const maxLagMs = hist.max / 1e6;

const tInc0 = performance.now();
await ledger.scan();
const incMs = performance.now() - tInc0;

const stats = ledger.getStats();
console.log('=== LEDGER CROSSCHECK ===');
console.log(`Timezone: ${summary.timeZone}`);
console.log(`Claude lines vs unique: ${claudeRawLines} vs ${claudeDedup.size} (ledger: ${stats.claudeLines} vs ${stats.claudeUnique})`);
console.log(`Agy    lines vs unique: ${agyRawLines} vs ${agyDedup.size} (ledger: ${stats.agyLines} vs ${stats.agyUnique})`);
console.log(`Initial scan: ${initialMs.toFixed(1)}ms | Incremental scan: ${incMs.toFixed(1)}ms | Max event-loop delay: ${maxLagMs.toFixed(1)}ms`);
console.log(`Activity (91d): total=$${summary.activity.totalUSD.toFixed(2)}, activeDays=${summary.activity.activeDays}, streak=${summary.activity.streak}, busiest=${summary.activity.busiestDay ? `${summary.activity.busiestDay.date} ($${summary.activity.busiestDay.costUSD.toFixed(2)})` : 'none'}`);
console.log(`Unpriced models: ${unpricedModels.size ? [...unpricedModels].sort().join(', ') : 'none'}`);

let failed = 0;
const check = (name, ok, detail) => {
  if (!ok) failed++;
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}  (${detail})`);
};

for (const [label, daySet] of [
  ['today', days1],
  ['7d', days7],
  ['30d', days30],
]) {
  const nc = sumNaive(claudeDedup, daySet);
  const na = sumNaive(agyDedup, daySet);
  const lc = summary.ranges[label].byAccount.claude;
  const la = summary.ranges[label].byAccount.antigravity;
  const lcTok = lc.pricedTokens + lc.unpricedTokens;
  const laTok = la.pricedTokens + la.unpricedTokens;
  const cTokDiff = Math.abs(lcTok - nc.tokens);
  const aTokDiff = Math.abs(laTok - na.tokens);
  const cCostDiff = Math.abs(lc.costUSD - nc.costUSD);
  const aCostDiff = Math.abs(la.costUSD - na.costUSD);
  check(
    `claude ${label}`,
    cTokDiff === 0 && cCostDiff < 0.01,
    `tokens=${lcTok} (diff ${cTokDiff}), cost=$${lc.costUSD.toFixed(4)} vs $${nc.costUSD.toFixed(4)} (diff $${cCostDiff.toFixed(4)})`
  );
  check(
    `antigravity ${label}`,
    aTokDiff === 0 && aCostDiff < 0.01,
    `tokens=${laTok} (diff ${aTokDiff}), cost=$${la.costUSD.toFixed(4)} vs $${na.costUSD.toFixed(4)} (diff $${aCostDiff.toFixed(4)})`
  );
}

check('incremental scan < 30ms', incMs < 30, `${incMs.toFixed(1)}ms`);
check('event-loop max delay < 50ms', maxLagMs < 50, `${maxLagMs.toFixed(1)}ms`);

console.log('\nTop projects (30d):', summary.ranges['30d'].projects.slice(0, 5).map((p) => `${p.name} ($${p.costUSD.toFixed(2)}, ${p.tokens} tok, [${p.providers.join(',')}])`).join(' | '));
process.exit(failed ? 1 : 0);
