import React, { useCallback, useState } from 'react';
import {
  Monitor,
  TerminalSquare,
  Wrench,
  ShieldAlert,
  Check,
  CheckCircle2,
  AlertTriangle,
  PanelRight,
  Dock,
} from 'lucide-react';
import {
  AccountCommand,
  CommandResult,
  DisplayInfo,
  DisplayMode,
  HookProviderState,
  IslandSettings,
  OpenAnimation,
  SideAnchor,
  TelemetrySnapshot,
} from '../types/telemetry';
import { MenuSelect } from './MenuSelect';
import { AccountsSettings } from './AccountsSettings';

interface SettingsViewProps {
  settings: IslandSettings;
  displays: DisplayInfo[];
  isDesktopApp: boolean;
  snapshot: TelemetrySnapshot | null;
  genieAvailable?: boolean;
  onUpdate: (partial: Partial<IslandSettings>) => Promise<void>;
  onInstallHooks: () => Promise<{ ok: boolean; message: string }>;
  onAccountCommand: (command: AccountCommand) => Promise<CommandResult>;
  /** Keeps the panel open while one of the dropdowns is open. */
  onMenuOpenChange?: (open: boolean) => void;
}

const POLL_INTERVAL_OPTIONS = [
  { value: 120, label: 'A cada 2 min' },
  { value: 180, label: 'A cada 3 min (recomendado)' },
  { value: 300, label: 'A cada 5 min' },
  { value: 600, label: 'A cada 10 min' },
] as const;

function renderProviderHookChip(label: string, state: HookProviderState) {
  if (state === 'installed') {
    return (
      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md bg-emerald-500/15 border border-emerald-500/25 text-emerald-300 text-[10px]">
        <Check className="w-2.5 h-2.5" />
        {label}
      </span>
    );
  }
  if (state === 'not-applicable') {
    return (
      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md bg-white/[0.04] border border-white/[0.08] text-zinc-400 text-[10px]">
        {label}: não instalado
      </span>
    );
  }
  if (state === 'partial' || state === 'outdated' || state === 'unknown') {
    const suffix =
      state === 'partial'
        ? 'parcial'
        : state === 'outdated'
          ? 'desatualizado'
          : 'JSON inválido';
    return (
      <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md bg-amber-500/15 border border-amber-500/25 text-amber-300 text-[10px]">
        {label}: {suffix}
      </span>
    );
  }
  return (
    <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-md bg-white/[0.05] border border-white/[0.08] text-zinc-300 text-[10px]">
      {label}: pendente
    </span>
  );
}

export const SettingsView: React.FC<SettingsViewProps> = ({
  settings,
  displays,
  isDesktopApp,
  snapshot,
  genieAvailable = true,
  onUpdate,
  onInstallHooks,
  onAccountCommand,
  onMenuOpenChange,
}) => {
  const [distroDraft, setDistroDraft] = useState(settings.wslDistro);
  // Open dropdowns and the account editor each hold the panel open; it may close when neither does.
  const [, setLocks] = useState({ menu: false, accounts: false });
  const setLock = useCallback(
    (key: 'menu' | 'accounts', on: boolean) => {
      setLocks((prev) => {
        if (prev[key] === on) return prev;
        const next = { ...prev, [key]: on };
        onMenuOpenChange?.(next.menu || next.accounts);
        return next;
      });
    },
    [onMenuOpenChange]
  );
  const onMenuLock = useCallback((open: boolean) => setLock('menu', open), [setLock]);
  const onAccountsLock = useCallback((editing: boolean) => setLock('accounts', editing), [setLock]);
  const accounts = snapshot?.accounts ?? [];
  const [hookStatus, setHookStatus] = useState<{ ok: boolean; message: string } | null>(null);
  const [installing, setInstalling] = useState(false);

  const handleInstallHooks = async () => {
    setInstalling(true);
    try {
      const res = await onInstallHooks();
      setHookStatus(res);
    } finally {
      setInstalling(false);
    }
  };

  return (
    <div className="space-y-2 text-[11px] min-w-0">
      <AccountsSettings snapshot={snapshot} onAccountCommand={onAccountCommand} onEditingChange={onAccountsLock} />

      {/* Display Mode & Side Anchor */}
      <div className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <span className="flex items-center gap-2 text-zinc-200 shrink-0">
            <PanelRight className="w-3.5 h-3.5 text-antigravity" />
            Modo de exibição
          </span>
          <div
            role="radiogroup"
            aria-label="Modo de exibição"
            className="flex items-center gap-1 bg-white/[0.04] p-0.5 rounded-xl border border-white/[0.06]"
          >
            {(
              [
                { id: 'top-island', label: 'Ilha no topo' },
                { id: 'side-panel', label: 'Painel lateral' },
              ] as Array<{ id: DisplayMode; label: string }>
            ).map((opt) => {
              const active = settings.displayMode === opt.id;
              return (
                <button
                  key={opt.id}
                  type="button"
                  role="radio"
                  aria-checked={active}
                  onClick={() => onUpdate({ displayMode: opt.id })}
                  className={`px-2 py-1 rounded-lg text-[10.5px] font-medium transition-all ${
                    active
                      ? 'bg-white/[0.12] text-white shadow-sm'
                      : 'text-zinc-400 hover:text-zinc-200'
                  }`}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
        </div>

        {settings.displayMode === 'side-panel' && (
          <div className="flex items-center justify-between gap-2 pt-0.5 border-t border-white/[0.05]">
            <span className="text-zinc-300 shrink-0">Posição lateral</span>
            <div
              role="radiogroup"
              aria-label="Posição lateral"
              className="flex items-center gap-1 bg-white/[0.04] p-0.5 rounded-xl border border-white/[0.06]"
            >
              {(
                [
                  { id: 'bottom-right', label: 'Inferior direito' },
                  { id: 'middle-right', label: 'Centro direito' },
                ] as Array<{ id: SideAnchor; label: string }>
              ).map((opt) => {
                const active = settings.sideAnchor === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() => onUpdate({ sideAnchor: opt.id })}
                    className={`px-2 py-1 rounded-lg text-[10.5px] font-medium transition-all ${
                      active
                        ? 'bg-white/[0.12] text-white shadow-sm'
                        : 'text-zinc-400 hover:text-zinc-200'
                    }`}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
        )}

        <div className="space-y-1.5 pt-2 border-t border-white/[0.05]">
          <div className="flex items-center justify-between gap-2 min-w-0">
            <span className="text-zinc-300 truncate">Animação ao abrir/fechar</span>
            <div
              role="radiogroup"
              aria-label="Animação ao abrir/fechar"
              className="flex items-center gap-1 bg-white/[0.04] p-0.5 rounded-xl border border-white/[0.06] shrink-0"
            >
              {(
                [
                  { id: 'genie', label: 'Gênio' },
                  { id: 'spring', label: 'Mola' },
                  { id: 'instant', label: 'Sem' },
                ] as Array<{ id: OpenAnimation; label: string }>
              ).map((opt) => {
                const disabled = opt.id === 'genie' && !genieAvailable;
                const chosen = settings.openAnimation ?? 'genie';
                const effective = chosen === 'genie' && !genieAvailable ? 'spring' : chosen;
                const active = effective === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    disabled={disabled}
                    onClick={() => {
                      if (!disabled) onUpdate({ openAnimation: opt.id });
                    }}
                    className={`px-2 py-1 rounded-lg text-[10.5px] font-medium transition-all ${
                      disabled
                        ? 'text-zinc-600 opacity-50 cursor-not-allowed'
                        : active
                          ? 'bg-white/[0.12] text-white shadow-sm'
                          : 'text-zinc-400 hover:text-zinc-200'
                    }`}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
          {!genieAvailable && (
            <p className="text-[10px] text-zinc-500">
              Indisponível neste PC (sem aceleração de GPU)
            </p>
          )}
        </div>
      </div>

      {/* Win Dock Island: the Dock runs with the island (default on) */}
      {isDesktopApp && (
        <div className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 space-y-2.5">
          <label className="flex items-center justify-between cursor-pointer">
            <span className="flex items-center gap-2 text-zinc-200">
              <Dock className="w-3.5 h-3.5 text-antigravity" />
              Dock estilo macOS
            </span>
            <input
              type="checkbox"
              checked={settings.dockEnabled}
              onChange={(e) => onUpdate({ dockEnabled: e.target.checked })}
              className="accent-blue-500 w-3.5 h-3.5 rounded"
            />
          </label>
          <div className="flex items-center justify-between gap-2">
            <span className="text-[10px] text-zinc-500 pl-5">
              Com a Dock, a ilha fica na faixa do topo, ao lado da pílula de status.
            </span>
            <button
              type="button"
              disabled={!settings.dockEnabled}
              onClick={() => {
                void window.islandAPI?.openDockSettings();
              }}
              className="shrink-0 px-2 py-1 rounded-lg bg-white/10 hover:bg-white/15 text-zinc-100 text-[10.5px] transition-colors disabled:opacity-40 disabled:cursor-not-allowed"
            >
              Ajustes do Dock…
            </button>
          </div>
        </div>
      )}

      {/* Behavior toggles */}
      <div className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 space-y-2.5">
        <label className="flex items-center justify-between cursor-pointer">
          <span className="flex items-center gap-2 text-zinc-200">
            <ShieldAlert className="w-3.5 h-3.5 text-amber-400" />
            Auto-ocultar em jogos / vídeos fullscreen
          </span>
          <input
            type="checkbox"
            checked={settings.autoHideFullscreen}
            onChange={(e) => onUpdate({ autoHideFullscreen: e.target.checked })}
            className="accent-blue-500 w-3.5 h-3.5 rounded"
          />
        </label>

        <label className="flex items-center justify-between cursor-pointer">
          <span className="text-zinc-200 pl-5">Expandir automaticamente no hover</span>
          <input
            type="checkbox"
            checked={settings.expandOnHover}
            onChange={(e) => onUpdate({ expandOnHover: e.target.checked })}
            className="accent-blue-500 w-3.5 h-3.5 rounded"
          />
        </label>
      </div>

      {/* WSL2 & Polling */}
      <div className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 space-y-2.5">
        <div className="flex items-center justify-between gap-2">
          <span className="flex items-center gap-2 text-zinc-300 shrink-0">
            <TerminalSquare className="w-3.5 h-3.5 text-claude" />
            Distro WSL2
          </span>
          <div className="flex items-center gap-1.5 min-w-0">
            <input
              type="text"
              value={distroDraft}
              onChange={(e) => setDistroDraft(e.target.value)}
              placeholder="Padrão (ex: Ubuntu)"
              className="w-32 sm:w-36 min-w-0 bg-black/50 border border-white/10 rounded-lg px-2 py-1 text-[11px] text-zinc-100 placeholder-zinc-600 focus:outline-none focus:border-antigravity"
            />
            <button
              type="button"
              onClick={() => onUpdate({ wslDistro: distroDraft.trim() })}
              className="shrink-0 px-2 py-1 rounded-lg bg-white/10 hover:bg-white/15 text-zinc-100 transition-colors"
              title="Salvar distro WSL2"
            >
              <Check className="w-3.5 h-3.5" />
            </button>
          </div>
        </div>

        <div className="flex items-center justify-between gap-2 min-w-0">
          <span className="text-zinc-300 shrink-0">Intervalo de limites</span>
          <MenuSelect<number>
            variant="field"
            ariaLabel="Intervalo de limites"
            value={settings.pollIntervalSec}
            options={POLL_INTERVAL_OPTIONS}
            onChange={(next) => onUpdate({ pollIntervalSec: next })}
            onOpenChange={onMenuLock}
          />
        </div>

        {displays.length > 0 && (
          <div className="flex items-center justify-between gap-2 min-w-0">
            <span className="flex items-center gap-2 text-zinc-300 shrink-0">
              <Monitor className="w-3.5 h-3.5 text-zinc-400" />
              Monitor
            </span>
            <MenuSelect<number>
              variant="field"
              ariaLabel="Monitor"
              className="max-w-[180px]"
              value={settings.displayIndex}
              options={displays.map((d) => ({
                value: d.index,
                label: `${d.label} (${d.width}×${d.height})${d.isPrimary ? ' ★' : ''}`,
              }))}
              onChange={(next) => onUpdate({ displayIndex: next })}
              onOpenChange={onMenuLock}
            />
          </div>
        )}
      </div>

      {/* Real-time Hooks Installer / Status */}
      <div className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 space-y-2">
        {(() => {
          const withHooks = accounts.filter((a) => a.hooks != null);
          const states = withHooks.map((a) => a.hooks as HookProviderState);
          const unknown = withHooks.filter((a) => a.hooks === 'unknown');
          const relevant = states.filter((st) => st !== 'not-applicable');
          const allConfigured = relevant.length > 0 && relevant.every((st) => st === 'installed');
          const needsUpdate = states.some((st) => st === 'partial' || st === 'outdated');
          const hasCodex = accounts.some((a) => a.provider === 'codex' && a.hooks === 'installed');

          const chips = (
            <div className="flex flex-wrap items-center gap-1.5">
              {withHooks.map((a) => (
                <React.Fragment key={a.id}>{renderProviderHookChip(a.label, a.hooks as HookProviderState)}</React.Fragment>
              ))}
            </div>
          );
          const codexNote = hasCodex ? (
            <p className="text-[10px] text-zinc-500 leading-snug">
              No Codex, rode <code className="font-mono text-zinc-400">/hooks</code> uma vez e confie nos hooks da
              ilha: até lá ele não os executa.
            </p>
          ) : null;

          if (unknown.length > 0) {
            return (
              <div className="space-y-2">
                <div className="flex items-start gap-2 rounded-lg px-2.5 py-2 bg-amber-500/10 border border-amber-500/25 text-amber-300 text-[10.5px] leading-snug">
                  <AlertTriangle className="w-3.5 h-3.5 shrink-0 mt-0.5" />
                  <span>
                    Não foi possível ler a configuração de hooks de {unknown.map((a) => `${a.label} (${a.home})`).join(' e ')}{' '}
                    (JSON inválido). Corrija manualmente.
                  </span>
                </div>
                {chips}
              </div>
            );
          }

          if (allConfigured) {
            return (
              <div className="space-y-2">
                <p className="text-zinc-100 font-medium flex items-center gap-1.5">
                  <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                  Hooks configurados
                </p>
                {chips}
                {codexNote}
              </div>
            );
          }

          const ctaLabel = needsUpdate
            ? installing
              ? 'Atualizando...'
              : 'Atualizar hooks'
            : installing
              ? 'Configurando...'
              : 'Configurar hooks';

          return (
            <div className="space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div className="space-y-0.5 min-w-0">
                  <p className="text-zinc-100 font-medium flex items-center gap-1.5">
                    <Wrench className="w-3.5 h-3.5 text-emerald-400 shrink-0" />
                    Hooks em Tempo Real (WSL2)
                  </p>
                  <p className="text-[10px] text-zinc-500">
                    Mostram tarefas e pedidos de aprovação na hora. Configura cada conta (com backup .bak).
                  </p>
                </div>
                <button
                  type="button"
                  disabled={installing || accounts.length === 0}
                  onClick={handleInstallHooks}
                  className="shrink-0 px-2.5 py-1.5 rounded-lg bg-antigravity/20 hover:bg-antigravity/30 border border-antigravity/30 text-antigravity font-medium transition-colors disabled:opacity-50"
                >
                  {ctaLabel}
                </button>
              </div>
              {chips}
              {codexNote}
            </div>
          );
        })()}

        {hookStatus && (
          <p
            className={`text-[10px] rounded-lg px-2 py-1.5 border ${
              hookStatus.ok
                ? 'bg-emerald-500/10 border-emerald-500/25 text-emerald-300'
                : 'bg-amber-500/10 border-amber-500/25 text-amber-300'
            }`}
          >
            {hookStatus.message}
          </p>
        )}

        {!isDesktopApp && (
          <p className="text-[10px] text-zinc-500">
            Visualização web ativa — para monitorar o WSL2 no desktop, abra o app Win Dynamic Island no Windows 11.
          </p>
        )}
      </div>
    </div>
  );
};
