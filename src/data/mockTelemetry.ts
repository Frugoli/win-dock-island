import {
  AccountCommand,
  AccountSnapshot,
  ActivityDay,
  CommandResult,
  HourlyBucket,
  SpendRange,
  TelemetrySnapshot,
  UsageModelEntry,
  UsageProjectEntry,
  UsageRangeSummary,
  UsageTotals,
} from '../types/telemetry';

function buildDemoHourly(nowMs: number): HourlyBucket[] {
  // Deterministic workday curve (no activity before 08h, nothing after the current hour).
  // Only Claude accounts are priced; Codex and Antigravity count tokens alone.
  const personal = [0, 0, 0, 0, 0, 0, 0, 0, 0.1, 0.9, 1.2, 1.4, 0.5, 1.1, 1.8, 1.0, 0.8, 1.0, 0.4, 0.3, 0.1, 0, 0, 0];
  const work = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0.3, 0.4, 0.4, 0.2, 0.4, 0.7, 0.3, 0.3, 0.4, 0.2, 0, 0, 0, 0, 0];
  const currentHour = new Date(nowMs).getHours();
  return personal.map((c, hour) => {
    const active = hour <= currentHour;
    const byAccount: Record<string, number> = {};
    if (active && c > 0) byAccount.claude = c;
    if (active && work[hour] > 0) byAccount['claude-trabalho'] = work[hour];
    const usd = Object.values(byAccount).reduce((a, b) => a + b, 0);
    return { hour, byAccount, tokens: Math.round(usd * 480_000) };
  });
}

function totals(costUSD: number, tokens: number, priced: boolean): UsageTotals {
  const inputTokens = Math.round(tokens * 0.07);
  const outputTokens = Math.round(tokens * 0.03);
  const cacheWriteTokens = priced ? Math.round(tokens * 0.03) : 0;
  return {
    costUSD,
    pricedTokens: priced ? tokens : 0,
    unpricedTokens: priced ? 0 : tokens,
    inputTokens,
    outputTokens,
    cacheReadTokens: tokens - inputTokens - outputTokens - cacheWriteTokens,
    cacheWriteTokens,
  };
}

function sumTotals(list: UsageTotals[]): UsageTotals {
  const out = totals(0, 0, true);
  for (const t of list) {
    for (const k of Object.keys(out) as Array<keyof UsageTotals>) out[k] += t[k];
  }
  out.costUSD = Math.round(out.costUSD * 100) / 100;
  return out;
}

/** Per account: [costUSD, tokens] for today, 7 days and 30 days. */
const DEMO_SPEND: Record<string, Record<SpendRange, [number, number]>> = {
  claude: { today: [9.6, 4_700_000], '7d': [84.2, 30_100_000], '30d': [318.4, 115_700_000] },
  'claude-trabalho': { today: [3.82, 1_800_000], '7d': [34.2, 12_000_000], '30d': [128.4, 46_700_000] },
  codex: { today: [0, 2_400_000], '7d': [0, 15_800_000], '30d': [0, 61_000_000] },
  antigravity: { today: [0, 3_100_000], '7d': [0, 19_400_000], '30d': [0, 78_200_000] },
};

const DEMO_MODELS: Record<SpendRange, UsageModelEntry[]> = {
  today: [
    { provider: 'claude', modelId: 'claude-opus-5-5', displayName: 'Opus 5.5', costUSD: 10.9, tokens: 4_090_000 },
    { provider: 'claude', modelId: 'claude-sonnet-5-5', displayName: 'Sonnet 5.5', costUSD: 2.36, tokens: 2_100_000 },
    { provider: 'antigravity', modelId: 'gemini-4-neon-high', displayName: 'Gemini 4 Neon', costUSD: null, tokens: 3_100_000 },
    { provider: 'codex', modelId: 'gpt-6.3-astra', displayName: 'GPT-6.3 Astra', costUSD: null, tokens: 2_400_000 },
  ],
  '7d': [
    { provider: 'claude', modelId: 'claude-opus-5-5', displayName: 'Opus 5.5', costUSD: 84.2, tokens: 28_600_000 },
    { provider: 'claude', modelId: 'claude-sonnet-5-5', displayName: 'Sonnet 5.5', costUSD: 32.1, tokens: 11_800_000 },
    { provider: 'antigravity', modelId: 'gemini-4-neon-high', displayName: 'Gemini 4 Neon', costUSD: null, tokens: 14_200_000 },
    { provider: 'codex', modelId: 'gpt-6.3-astra', displayName: 'GPT-6.3 Astra', costUSD: null, tokens: 15_800_000 },
  ],
  '30d': [
    { provider: 'claude', modelId: 'claude-opus-5-5', displayName: 'Opus 5.5', costUSD: 320.4, tokens: 108_400_000 },
    { provider: 'claude', modelId: 'claude-sonnet-5-5', displayName: 'Sonnet 5.5', costUSD: 118.9, tokens: 47_600_000 },
    { provider: 'antigravity', modelId: 'gemini-4-neon-high', displayName: 'Gemini 4 Neon', costUSD: null, tokens: 58_400_000 },
    { provider: 'codex', modelId: 'gpt-6.3-astra', displayName: 'GPT-6.3 Astra', costUSD: null, tokens: 61_000_000 },
  ],
};

const DEMO_PROJECTS: Record<SpendRange, UsageProjectEntry[]> = {
  today: [
    { name: 'api-server', costUSD: 9.8, tokens: 4_400_000, providers: ['claude', 'antigravity'] },
    { name: 'design-system', costUSD: 3.62, tokens: 3_100_000, providers: ['claude', 'codex'] },
    { name: 'landing-page', costUSD: 0, tokens: 1_600_000, providers: ['antigravity'] },
  ],
  '7d': [
    { name: 'api-server', costUSD: 62.5, tokens: 30_200_000, providers: ['claude', 'antigravity'] },
    { name: 'design-system', costUSD: 38.4, tokens: 20_800_000, providers: ['claude', 'codex'] },
    { name: 'landing-page', costUSD: 17.5, tokens: 10_500_000, providers: ['antigravity'] },
  ],
  '30d': [
    { name: 'api-server', costUSD: 238.1, tokens: 121_400_000, providers: ['claude', 'antigravity'] },
    { name: 'design-system', costUSD: 141.2, tokens: 79_200_000, providers: ['claude', 'codex'] },
    { name: 'landing-page', costUSD: 67.5, tokens: 40_000_000, providers: ['antigravity'] },
  ],
};

function buildRange(range: SpendRange, accountIds: string[]): UsageRangeSummary {
  const byAccount: Record<string, UsageTotals> = {};
  for (const id of accountIds) {
    const [cost, tokens] = DEMO_SPEND[id]?.[range] ?? [0, 0];
    byAccount[id] = totals(cost, tokens, cost > 0);
  }
  const present = new Set(accountIds.map((id) => (id.startsWith('claude') ? 'claude' : id)));
  return {
    total: sumTotals(Object.values(byAccount)),
    byAccount,
    models: DEMO_MODELS[range].filter((m) => present.has(m.provider)),
    // Only Claude is priced: without a Claude account the projects keep their tokens, not dollars.
    projects: DEMO_PROJECTS[range]
      .filter((p) => p.providers.some((pr) => present.has(pr)))
      .map((p) => (present.has('claude') ? p : { ...p, costUSD: 0, providers: p.providers.filter((pr) => present.has(pr)) })),
  };
}

function buildDemoActivityDays(nowMs: number): {
  days: ActivityDay[];
  totalUSD: number;
  activeDays: number;
  busiestDay: ActivityDay;
  streak: number;
} {
  // 91 local YYYY-MM-DD keys ending today (deterministic pattern with 49 active days,
  // total $1,182, streak 12, and busiest day $41.96).
  const today = new Date(nowMs);
  const y = today.getFullYear();
  const m = today.getMonth();
  const d = today.getDate();

  const fmt = (dt: Date) =>
    `${dt.getFullYear()}-${String(dt.getMonth() + 1).padStart(2, '0')}-${String(dt.getDate()).padStart(2, '0')}`;

  // Active indices among 0..90: last 12 days (79..90) active for streak=12, plus 37 earlier days => 49 total.
  const activeIndices = new Set<number>([
    2, 5, 6, 9, 10, 12, 13, 14, 16, 17, 19, 20, 21, 24, 25, 28, 30, 31, 32,
    34, 37, 38, 41, 44, 45, 48, 51, 52, 55, 58, 60, 62, 65, 66, 69, 72, 74,
    79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90,
  ]);
  const busiestIdx = 32; // fixed peak day ($41.96)
  const targetTotal = 1182;
  const busiestUSD = 41.96;

  // Assign relative weights to the remaining 48 active days so total sums cleanly to $1,182.
  const weights = new Map<number, number>();
  let weightSum = 0;
  for (const idx of activeIndices) {
    if (idx === busiestIdx) continue;
    const w = 0.4 + (((idx * 17 + 13) % 19) / 19) * 1.4;
    weights.set(idx, w);
    weightSum += w;
  }
  const remainingUSD = targetTotal - busiestUSD;

  const days: ActivityDay[] = [];
  let runningTotal = 0;
  const activeArr = Array.from(activeIndices).filter((i) => i !== busiestIdx).sort((a, b) => a - b);
  const lastActiveIdx = activeArr[activeArr.length - 1];

  let busiestDay: ActivityDay = { date: fmt(today), costUSD: busiestUSD, tokens: 2_100_000 };

  for (let i = 0; i < 91; i++) {
    const dt = new Date(y, m, d - (90 - i));
    const date = fmt(dt);
    if (!activeIndices.has(i)) {
      days.push({ date, costUSD: 0, tokens: 0 });
      continue;
    }
    if (i === busiestIdx) {
      busiestDay = { date, costUSD: busiestUSD, tokens: 2_100_000 };
      days.push(busiestDay);
      continue;
    }
    let cost: number;
    if (i === lastActiveIdx) {
      cost = Math.round((remainingUSD - runningTotal) * 100) / 100;
    } else {
      cost = Math.round(((weights.get(i)! / weightSum) * remainingUSD) * 100) / 100;
      runningTotal += cost;
    }
    const tokens = Math.round(cost * 520_000);
    days.push({ date, costUSD: cost, tokens });
  }

  return {
    days,
    totalUSD: targetTotal,
    activeDays: activeIndices.size,
    busiestDay,
    streak: 12,
  };
}

function getDemoStateOverride(): string | null {
  if (typeof window === 'undefined') return null;
  try {
    return new URLSearchParams(window.location.search).get('demoState');
  } catch {
    return null;
  }
}

export function createDemoSnapshot(): TelemetrySnapshot {
  const now = Date.now();
  const demoState = getDemoStateOverride();
  const iso = (offsetMs: number) => new Date(now + offsetMs).toISOString();
  const H = 3_600_000;
  const M = 60_000;

  const activity = buildDemoActivityDays(now);
  const base = { extraBuckets: [], extraCredits: null, models: [], lastUpdatedAt: iso(0), sourceLabel: 'Demo Preview' };

  const claude: AccountSnapshot = {
    ...base,
    id: 'claude',
    provider: 'claude',
    name: 'Claude Code',
    label: 'Claude',
    home: '~/.claude',
    custom: false,
    tone: 0,
    hooks: 'installed',
    status: 'connected',
    statusMessage: 'OAuth ao vivo (Demo)',
    planLabel: 'Max 5×',
    sessionLimit: { id: 'five_hour', label: 'Sessão (5h)', usedPercent: 63, remainingPercent: 37, resetsAt: iso(2 * H + 6 * M) },
    weeklyLimit: { id: 'seven_day', label: 'Semanal (7d)', usedPercent: 42, remainingPercent: 58, resetsAt: iso(75 * H) },
    extraBuckets: [
      { id: 'seven_day_opus', label: 'Opus (7d)', usedPercent: 54, remainingPercent: 46, resetsAt: iso(75 * H) },
    ],
    activeModel: 'Opus 5.5',
  };
  const codex: AccountSnapshot = {
    ...base,
    id: 'codex',
    provider: 'codex',
    name: 'Codex',
    label: 'Codex',
    home: '~/.codex',
    custom: false,
    tone: 0,
    hooks: 'installed',
    status: 'connected',
    statusMessage: 'Limites da última resposta do Codex',
    planLabel: 'Plus',
    sessionLimit: { id: 'codex-primary', label: 'Sessão (5h)', usedPercent: 34, remainingPercent: 66, resetsAt: iso(3 * H + 40 * M) },
    weeklyLimit: { id: 'codex-secondary', label: 'Semanal (7d)', usedPercent: 21, remainingPercent: 79, resetsAt: iso(4 * 24 * H) },
    limitsObservedAt: iso(-12 * M),
    activeModel: 'GPT-6.3 Astra',
  };
  const antigravity: AccountSnapshot = {
    ...base,
    id: 'antigravity',
    provider: 'antigravity',
    name: 'Antigravity',
    label: 'Antigravity',
    home: '~/.gemini/antigravity-cli',
    custom: false,
    tone: 0,
    hooks: 'installed',
    status: 'connected',
    statusMessage: 'agy usage --json (Demo)',
    planLabel: 'Google AI Pro',
    sessionLimit: { id: 'five_hour_quota', label: 'Sessão (5h)', usedPercent: 78, remainingPercent: 22, resetsAt: iso(3 * H + 33 * M) },
    weeklyLimit: { id: 'weekly_quota', label: 'Semanal (7d)', usedPercent: 17, remainingPercent: 83, resetsAt: iso(121 * H) },
    activeModel: 'Gemini 4 Neon',
  };
  const work: AccountSnapshot = {
    ...base,
    id: 'claude-trabalho',
    provider: 'claude',
    name: 'Claude Code',
    label: 'Trabalho',
    home: '~/.claude-trabalho',
    custom: true,
    tone: 1,
    hooks: 'installed',
    status: 'connected',
    statusMessage: 'OAuth ao vivo (Demo)',
    planLabel: 'Pro',
    sessionLimit: { id: 'five_hour', label: 'Sessão (5h)', usedPercent: 18, remainingPercent: 82, resetsAt: iso(4 * H + 10 * M) },
    weeklyLimit: { id: 'seven_day', label: 'Semanal (7d)', usedPercent: 55, remainingPercent: 45, resetsAt: iso(2 * 24 * H) },
    activeModel: 'Sonnet 5.5',
  };

  let accounts: AccountSnapshot[] = [claude, codex, antigravity, work];
  if (demoState === 'empty') accounts = [];
  else if (demoState === 'single') accounts = [codex];

  const ids = accounts.map((a) => a.id);
  const snapshot: TelemetrySnapshot = {
    timestamp: iso(0),
    environment: 'demo',
    wslDistro: 'Ubuntu-24.04',
    hookServerOnline: true,
    accounts,
    hiddenAccounts: [],
    pinned: [],
    lastActivityAt: Object.fromEntries(
      [
        ['claude', iso(-5 * M)],
        ['codex', iso(-12 * M)],
        ['antigravity', iso(-50_000)],
        ['claude-trabalho', iso(-2 * H)],
      ].filter(([id]) => ids.includes(id))
    ),
    usage: {
      generatedAt: iso(0),
      timeZone: 'America/Sao_Paulo',
      hourly: buildDemoHourly(now).map((h) => ({
        ...h,
        byAccount: Object.fromEntries(Object.entries(h.byAccount).filter(([id]) => ids.includes(id))),
      })),
      ranges: {
        today: buildRange('today', ids),
        '7d': buildRange('7d', ids),
        '30d': buildRange('30d', ids),
      },
      activity,
    },
    tasks: [
      {
        id: 'demo-task-1',
        provider: 'antigravity',
        accountId: 'antigravity',
        title: 'Executando write_file',
        toolName: 'write_file',
        project: 'api-server',
        model: 'Gemini 4 Neon',
        status: 'running',
        startedAt: iso(-47_000),
        updatedAt: iso(-2_000),
        source: 'hook',
      },
      {
        id: 'demo-task-2',
        provider: 'claude',
        accountId: 'claude',
        title: 'Turno concluído',
        project: 'design-system',
        model: 'Opus 5.5',
        status: 'idle',
        startedAt: iso(-340_000),
        updatedAt: iso(-300_000),
        source: 'hook',
      },
    ].filter((t) => ids.includes(t.accountId)) as TelemetrySnapshot['tasks'],
  };

  if (demoState === 'scanning' && snapshot.usage) {
    snapshot.usage = { ...snapshot.usage, scanning: { filesDone: 12, filesTotal: 40 } };
  } else if (demoState === 'waiting') {
    // Claude blocked on a permission prompt (the peek banner has already gone).
    snapshot.tasks = [
      {
        id: 'demo-task-waiting',
        provider: 'claude',
        accountId: 'claude',
        title: 'Permissão para usar Bash',
        project: 'win-dynamic-island',
        model: 'Opus 5.5',
        status: 'waiting',
        startedAt: iso(-90_000),
        updatedAt: iso(-20_000),
        source: 'hook',
      },
      ...snapshot.tasks,
    ];
  } else if (demoState === 'offline') {
    snapshot.accounts = snapshot.accounts.map((a) =>
      a.id === 'claude'
        ? {
            ...a,
            status: 'offline',
            statusMessage: 'Credenciais OAuth não encontradas em ~/.claude/.credentials.json',
            planLabel: undefined,
            sessionLimit: null,
            weeklyLimit: null,
            extraBuckets: [],
          }
        : a.id === 'antigravity'
          ? { ...a, status: 'partial', statusMessage: 'Usando cache local' }
          : a
    );
    snapshot.tasks = [];
    snapshot.lastActivityAt = { antigravity: iso(-12 * M) };
  }

  return snapshot;
}

const DEMO_NAMES = { claude: 'Claude', codex: 'Codex', antigravity: 'Antigravity' } as const;

/**
 * Browser preview of the collector's account commands (collector/accounts.mjs), applied to the
 * demo snapshot. Folders are not checked: any non-empty path is taken.
 */
export function applyDemoAccountCommand(
  snapshot: TelemetrySnapshot,
  command: AccountCommand
): { snapshot: TelemetrySnapshot; result: CommandResult } {
  const accounts = [...snapshot.accounts];
  const hidden = [...(snapshot.hiddenAccounts ?? [])];
  let pinned = [...(snapshot.pinned ?? [])];
  const fail = (message: string) => ({ snapshot, result: { ok: false, message } });
  const done = (message: string, id?: string) => {
    const perProduct: Record<string, number> = {};
    const toned = accounts.map((a) => {
      const tone = perProduct[a.provider] ?? 0;
      perProduct[a.provider] = tone + 1;
      return { ...a, tone };
    });
    const ids = new Set(toned.map((a) => a.id));
    return {
      snapshot: { ...snapshot, accounts: toned, hiddenAccounts: hidden, pinned: pinned.filter((p) => ids.has(p)) },
      result: { ok: true, message, id },
    };
  };

  if (command.op === 'add') {
    if (command.product === 'antigravity') return fail('O Antigravity guarda uma conta só por usuário do WSL.');
    const home = command.home.trim();
    if (!home) return fail('Informe a pasta como caminho do WSL, por exemplo ~/.claude-trabalho.');
    if (accounts.some((a) => a.home === home)) return fail('Essa pasta já é uma conta.');
    const label = command.label?.trim() || `${DEMO_NAMES[command.product]} ${accounts.filter((a) => a.provider === command.product).length + 1}`;
    const slug = label.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
    let id = `${command.product}-${slug || 'conta'}`;
    for (let n = 2; accounts.some((a) => a.id === id); n++) id = `${command.product}-${slug}-${n}`;
    accounts.push({
      id,
      provider: command.product,
      name: DEMO_NAMES[command.product],
      label,
      home,
      custom: true,
      tone: 0,
      hooks: 'missing',
      status: 'partial',
      statusMessage: 'Conta nova (Demo)',
      sessionLimit: null,
      weeklyLimit: null,
      extraBuckets: [],
      models: [],
      lastUpdatedAt: new Date().toISOString(),
    });
    return done(`Conta "${label}" adicionada.`, id);
  }

  if (command.op === 'restore') {
    const idx = hidden.findIndex((h) => h.id === command.id);
    if (idx < 0) return fail('Essa conta não está oculta.');
    const [h] = hidden.splice(idx, 1);
    accounts.unshift({
      id: h.id,
      provider: h.provider,
      name: h.label,
      label: h.label,
      home: h.home,
      custom: false,
      tone: 0,
      status: 'partial',
      statusMessage: 'Restaurada (Demo)',
      sessionLimit: null,
      weeklyLimit: null,
      extraBuckets: [],
      models: [],
      lastUpdatedAt: new Date().toISOString(),
    });
    return done('Conta restaurada.', h.id);
  }

  const idx = accounts.findIndex((a) => a.id === command.id);
  if (idx < 0) return fail('Conta não encontrada.');
  const account = accounts[idx];

  if (command.op === 'remove') {
    accounts.splice(idx, 1);
    if (!account.custom) hidden.push({ id: account.id, provider: account.provider, label: account.label, home: account.home });
    pinned = pinned.filter((p) => p !== account.id);
    return done(`Conta "${account.label}" removida da ilha.`, account.id);
  }
  if (command.op === 'rename') {
    accounts[idx] = { ...account, label: command.label.trim() || DEMO_NAMES[account.provider] };
    return done('Nome atualizado.', account.id);
  }
  if (command.op !== 'pin') return fail('Comando de conta desconhecido.');
  pinned = pinned.filter((p) => p !== account.id);
  if (command.pinned) {
    pinned.push(account.id);
    while (pinned.length > 2) pinned.shift();
  }
  return done(command.pinned ? 'Conta fixada na pílula.' : 'Conta desafixada.', account.id);
}
