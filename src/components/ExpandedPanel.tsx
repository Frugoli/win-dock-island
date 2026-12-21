import React, { useCallback, useMemo, useState } from 'react';
import { AnimatePresence, motion } from 'framer-motion';
import { Cpu, Folder, RefreshCw, Settings, UserPlus, X } from 'lucide-react';
import {
  AccountCommand,
  CommandResult,
  DisplayInfo,
  IslandSettings,
  SpendRange,
  TelemetrySnapshot,
} from '../types/telemetry';
import { QuotaCard } from './cards/QuotaCard';
import { SpendCard } from './cards/SpendCard';
import { NowCard } from './cards/NowCard';
import { TopListCard } from './cards/TopListCard';
import { ActivityCard } from './cards/ActivityCard';
import { CreditsCard } from './cards/CreditsCard';
import { TrendCard } from './cards/TrendCard';
import { SettingsView } from './SettingsView';

const SPEND_RANGE_STORAGE_KEY = 'island.spendRange';

function loadInitialSpendRange(): SpendRange {
  if (typeof window === 'undefined') return 'today';
  try {
    const raw = window.localStorage.getItem(SPEND_RANGE_STORAGE_KEY);
    if (raw === 'today' || raw === '7d' || raw === '30d') return raw;
  } catch {
    // ignore
  }
  return 'today';
}

type ViewId = 'overview' | 'settings';

interface ExpandedPanelProps {
  snapshot: TelemetrySnapshot | null;
  settings: IslandSettings;
  displays: DisplayInfo[];
  isDesktopApp: boolean;
  isRefreshing: boolean;
  nowMs: number;
  width?: number;
  height?: number;
  maxBodyHeight?: number;
  compactLayout?: boolean;
  isVisible?: boolean;
  onRefresh: () => void;
  onCollapse: () => void;
  onUpdateSettings: (partial: Partial<IslandSettings>) => Promise<void>;
  onInstallHooks: () => Promise<{ ok: boolean; message: string }>;
  onAccountCommand: (command: AccountCommand) => Promise<CommandResult>;
  onMenuOpenChange?: (open: boolean) => void;
  genieAvailable?: boolean;
}

export const ExpandedPanel: React.FC<ExpandedPanelProps> = React.memo(({
  snapshot,
  settings,
  displays,
  isDesktopApp,
  isRefreshing,
  nowMs,
  width = 524,
  height,
  maxBodyHeight = 362,
  compactLayout = false,
  isVisible = true,
  onRefresh,
  onCollapse,
  onUpdateSettings,
  onInstallHooks,
  onAccountCommand,
  onMenuOpenChange,
  genieAvailable = true,
}) => {
  const [view, setView] = useState<ViewId>('overview');
  const settingsOpen = view === 'settings';
  const [spendRange, setSpendRange] = useState<SpendRange>(loadInitialSpendRange);

  const handleSpendRangeChange = useCallback((next: SpendRange) => {
    setSpendRange(next);
    try {
      window.localStorage.setItem(SPEND_RANGE_STORAGE_KEY, next);
    } catch {
      // ignore
    }
  }, []);

  const activeRangeSummary = snapshot?.usage?.ranges[spendRange];
  const isLedgerScanning = !snapshot?.usage || Boolean(snapshot.usage.scanning);

  const modelItems = useMemo(
    () =>
      (activeRangeSummary?.models ?? []).map((m) => ({
        key: `${m.provider}:${m.modelId}`,
        label: m.displayName,
        costUSD: m.costUSD,
        tokens: m.tokens,
        provider: m.provider,
      })),
    [activeRangeSummary?.models]
  );

  const projectItems = useMemo(
    () =>
      (activeRangeSummary?.projects ?? []).map((p) => ({
        key: p.name,
        label: p.name,
        costUSD: p.costUSD,
        tokens: p.tokens,
      })),
    [activeRangeSummary?.projects]
  );

  const compactStatusLabel = !snapshot
    ? 'Conectando...'
    : snapshot.environment === 'demo'
      ? 'Demo'
      : snapshot.environment === 'wsl2'
        ? `WSL2${snapshot.wslDistro ? ` · ${snapshot.wslDistro}` : ''}`
        : 'Linux local';

  const compactStatusDotClass = !snapshot
    ? 'bg-zinc-500 animate-pulse'
    : snapshot.environment === 'demo'
      ? 'bg-violet-400'
      : snapshot.accounts.some((a) => a.status === 'connected')
        ? 'bg-emerald-400'
        : 'bg-amber-400';

  const accounts = snapshot?.accounts ?? [];
  // Grid slots after the quota cards keep counting from there for the reveal stagger.
  const afterQuota = accounts.length + 1;

  const actionControls = (
    <div className="flex items-center gap-1 shrink-0">
      <button
        type="button"
        onClick={onRefresh}
        className="p-1.5 rounded-lg text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.08] transition-colors"
        title="Atualizar limites agora"
      >
        <RefreshCw className={`w-3.5 h-3.5 ${isRefreshing ? 'animate-spin text-antigravity' : ''}`} />
      </button>
      <button
        type="button"
        onClick={() => setView(settingsOpen ? 'overview' : 'settings')}
        className={`p-1.5 rounded-lg transition-colors ${
          settingsOpen
            ? 'bg-antigravity/20 text-antigravity'
            : 'text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.08]'
        }`}
        title={settingsOpen ? 'Voltar à visão geral' : 'Configurações'}
        aria-pressed={settingsOpen}
      >
        <Settings className="w-3.5 h-3.5" />
      </button>
      <button
        type="button"
        onClick={onCollapse}
        className="p-1.5 rounded-lg text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.08] transition-colors"
        title="Recolher"
      >
        <X className="w-3.5 h-3.5" />
      </button>
    </div>
  );

  return (
    <div
      style={height != null ? { width, height } : { width }}
      className="p-3.5 flex flex-col gap-2.5 overflow-hidden"
    >
      {/* Fixed Header: status on the left, actions on the right */}
      <div
        className="reveal-item shrink-0 flex items-center justify-between gap-2 min-w-0"
        style={{ '--i': 0 } as React.CSSProperties}
      >
        <div className="flex items-center gap-2 min-w-0 pl-1">
          <span className={`w-2 h-2 rounded-full shrink-0 ${compactStatusDotClass}`} />
          <span className="text-[11px] font-medium text-zinc-200 truncate">
            {settingsOpen ? 'Configurações' : compactStatusLabel}
          </span>
        </div>
        {actionControls}
      </div>

      {/* Scrollable Body (single vertical scroll host) */}
      <div
        style={height == null ? { maxHeight: maxBodyHeight } : undefined}
        className="flex-1 min-h-0 overflow-y-auto overflow-x-hidden island-scroll pr-0.5"
      >
        <div className="relative min-w-0">
          <AnimatePresence mode="popLayout" initial={false}>
            <motion.div
              key={!snapshot ? 'loading' : view}
              initial={{ opacity: 0, y: 4 }}
              animate={{ opacity: 1, y: 0 }}
              exit={{ opacity: 0, y: -3 }}
              transition={{ duration: 0.16, ease: [0.22, 1, 0.36, 1] }}
              className="min-w-0"
            >
              {!snapshot ? (
                <div className="py-10 text-center space-y-2">
                  <RefreshCw className="w-5 h-5 text-antigravity animate-spin mx-auto" />
                  <p className="text-xs text-zinc-300">Conectando ao coletor WSL2...</p>
                  <p className="text-[10px] text-zinc-500">Procurando suas contas de IA no WSL2</p>
                </div>
              ) : view === 'overview' ? (
                <div
                  className={`grid ${compactLayout ? 'grid-cols-1' : 'grid-cols-2'} gap-2 items-stretch min-w-0 pb-0.5`}
                >
                  {accounts.length === 0 && (
                    <div
                      className={`reveal-item min-w-0 ${compactLayout ? '' : 'col-span-2'}`}
                      style={{ '--i': 1 } as React.CSSProperties}
                    >
                      <section className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3.5 flex items-center justify-between gap-3 min-w-0">
                        <div className="space-y-1 min-w-0">
                          <p className="text-[12.5px] font-semibold text-zinc-100">Nenhuma conta encontrada</p>
                          <p className="text-[11px] text-zinc-400 leading-snug">
                            Faça login no Claude Code, no Codex ou no Antigravity dentro do WSL2, ou adicione a
                            pasta de uma conta.
                          </p>
                        </div>
                        <button
                          type="button"
                          onClick={() => setView('settings')}
                          className="shrink-0 inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg bg-white/[0.08] hover:bg-white/[0.12] text-zinc-100 text-[11px] font-medium transition-colors"
                        >
                          <UserPlus className="w-3.5 h-3.5" />
                          Adicionar conta
                        </button>
                      </section>
                    </div>
                  )}
                  {accounts.map((account, idx) => (
                    <div
                      key={account.id}
                      // An odd count would leave a hole in the 2-column grid: the last card spans it.
                      className={`reveal-item min-w-0 ${
                        !compactLayout && accounts.length % 2 === 1 && idx === accounts.length - 1 ? 'col-span-2' : ''
                      }`}
                      style={{ '--i': idx + 1 } as React.CSSProperties}
                    >
                      <QuotaCard data={account} nowMs={nowMs} />
                    </div>
                  ))}
                  <div className="reveal-item min-w-0" style={{ '--i': afterQuota } as React.CSSProperties}>
                    <SpendCard
                      accounts={accounts}
                      usage={snapshot.usage}
                      range={spendRange}
                      onRangeChange={handleSpendRangeChange}
                      onMenuOpenChange={onMenuOpenChange}
                    />
                  </div>
                  <div className="reveal-item min-w-0" style={{ '--i': afterQuota + 1 } as React.CSSProperties}>
                    <NowCard
                      accounts={accounts}
                      tasks={snapshot.tasks}
                      lastActivityAt={snapshot.lastActivityAt}
                      nowMs={nowMs}
                      active={isVisible && view === 'overview'}
                    />
                  </div>
                  <div
                    className={`reveal-item min-w-0 ${compactLayout ? '' : 'col-span-2'}`}
                    style={{ '--i': afterQuota + 2 } as React.CSSProperties}
                  >
                    <TrendCard accounts={accounts} usage={snapshot.usage} nowMs={nowMs} />
                  </div>
                  <div className="reveal-item min-w-0" style={{ '--i': afterQuota + 3 } as React.CSSProperties}>
                    <TopListCard
                      icon={<Cpu className="w-[14px] h-[14px] text-zinc-400" />}
                      title="Modelos"
                      items={modelItems}
                      barTone="provider"
                      loading={isLedgerScanning}
                      scanning={snapshot.usage?.scanning}
                    />
                  </div>
                  <div className="reveal-item min-w-0" style={{ '--i': afterQuota + 4 } as React.CSSProperties}>
                    <TopListCard
                      icon={<Folder className="w-[14px] h-[14px] text-zinc-400" />}
                      title="Projetos"
                      items={projectItems}
                      barTone="neutral"
                      loading={isLedgerScanning}
                      scanning={snapshot.usage?.scanning}
                    />
                  </div>
                  <div
                    className={`reveal-item min-w-0 ${compactLayout ? '' : 'col-span-2'}`}
                    style={{ '--i': afterQuota + 5 } as React.CSSProperties}
                  >
                    <ActivityCard usage={snapshot.usage} compact={compactLayout} />
                  </div>
                  {accounts.some((a) => a.extraCredits?.enabled) && (
                    <div
                      className={`reveal-item min-w-0 ${compactLayout ? '' : 'col-span-2'}`}
                      style={{ '--i': afterQuota + 6 } as React.CSSProperties}
                    >
                      <CreditsCard accounts={accounts} />
                    </div>
                  )}
                </div>
              ) : (
                <SettingsView
                  settings={settings}
                  displays={displays}
                  isDesktopApp={isDesktopApp}
                  snapshot={snapshot}
                  genieAvailable={genieAvailable}
                  onUpdate={onUpdateSettings}
                  onInstallHooks={onInstallHooks}
                  onAccountCommand={onAccountCommand}
                  onMenuOpenChange={onMenuOpenChange}
                />
              )}
            </motion.div>
          </AnimatePresence>
        </div>
      </div>

      {/* Fixed Footer */}
      {snapshot && (
        <div
          className="reveal-item shrink-0 flex items-center justify-between gap-2 text-[9.5px] text-zinc-600 px-1 min-w-0"
          style={{ '--i': 4 } as React.CSSProperties}
        >
          <span className="truncate">
            {snapshot.environment === 'wsl2'
              ? `WSL2${snapshot.wslDistro ? ` · ${snapshot.wslDistro}` : ''}`
              : snapshot.environment === 'demo'
                ? 'Modo Preview'
                : 'Linux local'}
          </span>
          <span className="tabular-nums shrink-0">
            {new Date(snapshot.timestamp).toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' })}
          </span>
        </div>
      )}
    </div>
  );
});
