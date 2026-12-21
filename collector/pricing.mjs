/**
 * Local API-equivalent pricing table (USD per 1M tokens).
 * Reference: platform.claude.com/docs/en/about-claude/pricing (checked 2026-12-18).
 *
 * Zero network access: this module only performs pure local arithmetic.
 */

const HAIKU_5_5_THRESHOLD = 100_000;

/**
 * Claude model pricing entries keyed by model ID prefix.
 * Sorted automatically longest-prefix-first before lookup.
 */
export const CLAUDE_PRICES = {
  'claude-fable-5-2': {
    input: 8,
    cacheWrite5m: 10,
    cacheWrite1h: 16,
    cacheRead: 0.2,
    output: 40,
    fast: {
      input: 16,
      cacheWrite5m: 20,
      cacheWrite1h: 32,
      cacheRead: 0.4,
      output: 80,
    },
  },
  'claude-fable-5-1': {
    input: 10,
    cacheWrite5m: 12.5,
    cacheWrite1h: 20,
    cacheRead: 0.25,
    output: 50,
  },
  'claude-fable-5': {
    input: 10,
    cacheWrite5m: 12.5,
    cacheWrite1h: 20,
    cacheRead: 1.0,
    output: 50,
  },
  'claude-opus-5-5': {
    input: 4,
    cacheWrite5m: 5,
    cacheWrite1h: 8,
    cacheRead: 0.2,
    output: 20,
    fast: {
      input: 8,
      cacheWrite5m: 10,
      cacheWrite1h: 16,
      cacheRead: 0.4,
      output: 40,
    },
  },
  'claude-opus-5': {
    input: 5,
    cacheWrite5m: 6.25,
    cacheWrite1h: 10,
    cacheRead: 0.5,
    output: 25,
    fast: {
      input: 10,
      cacheWrite5m: 12.5,
      cacheWrite1h: 20,
      cacheRead: 1.0,
      output: 50,
    },
  },
  'claude-opus-4-8': {
    input: 5,
    cacheWrite5m: 6.25,
    cacheWrite1h: 10,
    cacheRead: 0.5,
    output: 25,
  },
  'claude-opus-4-7': {
    input: 5,
    cacheWrite5m: 6.25,
    cacheWrite1h: 10,
    cacheRead: 0.5,
    output: 25,
  },
  'claude-opus-4-6': {
    input: 5,
    cacheWrite5m: 6.25,
    cacheWrite1h: 10,
    cacheRead: 0.5,
    output: 25,
  },
  'claude-opus-4-5': {
    input: 5,
    cacheWrite5m: 6.25,
    cacheWrite1h: 10,
    cacheRead: 0.5,
    output: 25,
  },
  'claude-sonnet-5-5': {
    input: 2,
    cacheWrite5m: 2.5,
    cacheWrite1h: 4,
    cacheRead: 0.1,
    output: 10,
  },
  'claude-sonnet-5': {
    input: 2,
    cacheWrite5m: 2.5,
    cacheWrite1h: 4,
    cacheRead: 0.2,
    output: 10,
  },
  'claude-sonnet-4-6': {
    input: 3,
    cacheWrite5m: 3.75,
    cacheWrite1h: 6,
    cacheRead: 0.3,
    output: 15,
  },
  'claude-sonnet-4-5': {
    input: 3,
    cacheWrite5m: 3.75,
    cacheWrite1h: 6,
    cacheRead: 0.3,
    output: 15,
  },
  'claude-haiku-5-5': {
    input: 0.1,
    cacheWrite5m: 0.125,
    cacheWrite1h: 0.2,
    cacheRead: 0.01,
    output: 0.5,
    longPrompt: {
      threshold: HAIKU_5_5_THRESHOLD,
      input: 0.5,
      cacheWrite5m: 0.625,
      cacheWrite1h: 1.0,
      cacheRead: 0.05,
      output: 2.5,
    },
  },
  'claude-haiku-4-5': {
    input: 1,
    cacheWrite5m: 1.25,
    cacheWrite1h: 2,
    cacheRead: 0.1,
    output: 5,
  },
};

/**
 * Antigravity pricing table intentionally left empty:
 * no public per-token API pricing exists for Gemini Neon/Carbon/Hydrogen/Helium.
 * Users may fill entries here with the same shape as CLAUDE_PRICES if desired.
 */
export const AGY_PRICES = {};

/**
 * Codex (OpenAI) pricing table intentionally left empty: the models Codex runs are billed through
 * the ChatGPT plan, and no per-token price is checked in here yet. Tokens still count. Fill entries
 * with the same shape as CLAUDE_PRICES (input = uncached input, cacheRead = cached input).
 */
export const CODEX_PRICES = {};

const PRICE_TABLES = { claude: CLAUDE_PRICES, antigravity: AGY_PRICES, codex: CODEX_PRICES };
const SORTED_PREFIXES = Object.fromEntries(
  Object.entries(PRICE_TABLES).map(([product, table]) => [
    product,
    Object.keys(table).sort((a, b) => b.length - a.length),
  ])
);

/**
 * Normalizes a model ID by lowercasing, trimming, stripping bracket suffixes
 * like `[1m]` and trailing date suffixes like `-20251001`.
 */
export function normalizeModelId(modelId) {
  if (!modelId || typeof modelId !== 'string') return '';
  return modelId
    .trim()
    .toLowerCase()
    .replace(/\[[^\]]+\]/g, '')
    .replace(/-\d{8}$/, '')
    .trim();
}

function findPriceEntry(provider, normalizedId) {
  if (!normalizedId) return null;
  const table = PRICE_TABLES[provider];
  if (!table) return null;
  for (const prefix of SORTED_PREFIXES[provider]) {
    if (normalizedId.startsWith(prefix)) return table[prefix];
  }
  return null;
}

/**
 * Computes API-equivalent cost in USD for a single deduplicated usage event.
 * Returns `null` when no price entry matches (tokens still count separately).
 */
export function computeUsageCostUSD({
  provider,
  modelId,
  inputTokens = 0,
  cacheWrite5mTokens = 0,
  cacheWrite1hTokens = 0,
  cacheReadTokens = 0,
  outputTokens = 0,
  speed,
  inferenceGeo,
}) {
  const normalized = normalizeModelId(modelId);
  const entry = findPriceEntry(provider, normalized);
  if (!entry) return null;

  const inTok = Number(inputTokens) || 0;
  const cw5mTok = Number(cacheWrite5mTokens) || 0;
  const cw1hTok = Number(cacheWrite1hTokens) || 0;
  const readTok = Number(cacheReadTokens) || 0;
  const outTok = Number(outputTokens) || 0;

  let rates = entry;
  const totalPrompt = inTok + readTok + cw5mTok + cw1hTok;
  if (entry.longPrompt && totalPrompt > entry.longPrompt.threshold) {
    rates = entry.longPrompt;
  }
  if (speed === 'fast' && entry.fast) {
    rates = entry.fast;
  }

  const geoMult = inferenceGeo === 'us' ? 1.1 : 1;
  const rawUSD =
    (inTok * rates.input +
      cw5mTok * rates.cacheWrite5m +
      cw1hTok * rates.cacheWrite1h +
      readTok * rates.cacheRead +
      outTok * rates.output) /
    1_000_000;

  return rawUSD * geoMult;
}
