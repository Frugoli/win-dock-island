import React, { useEffect, useRef, useState } from 'react';
import { Check, Pencil, Pin, PinOff, Plus, RotateCcw, Trash2, Users, X } from 'lucide-react';
import type {
  AccountCommand,
  AccountSnapshot,
  CommandResult,
  ProviderId,
  TelemetrySnapshot,
} from '../types/telemetry';
import { accountColor, MAX_PINNED, MULTI_ACCOUNT_PRODUCTS, PRODUCT_NAMES, productColor } from '../utils/accounts';
import { ProductIcon } from './ProductIcon';

interface AccountsSettingsProps {
  snapshot: TelemetrySnapshot | null;
  onAccountCommand: (command: AccountCommand) => Promise<CommandResult>;
  /** Keeps the panel open while a field is being edited (same lock as an open dropdown). */
  onEditingChange?: (editing: boolean) => void;
}

const ENV_VARS: Partial<Record<ProviderId, string>> = { claude: 'CLAUDE_CONFIG_DIR', codex: 'CODEX_HOME' };
const LOGIN_COMMANDS: Partial<Record<ProviderId, string>> = { claude: 'claude', codex: 'codex login' };
const HOME_PLACEHOLDERS: Partial<Record<ProviderId, string>> = {
  claude: '~/.claude-trabalho',
  codex: '~/.codex-trabalho',
};

const iconButton =
  'p-1 rounded-md text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.08] transition-colors disabled:opacity-40';

/** Escape cancels the edit instead of collapsing the island. */
function stopEscape(e: React.KeyboardEvent, cancel: () => void) {
  if (e.key === 'Escape') {
    e.stopPropagation();
    cancel();
  }
}

export const AccountsSettings: React.FC<AccountsSettingsProps> = ({ snapshot, onAccountCommand, onEditingChange }) => {
  const accounts = snapshot?.accounts ?? [];
  const hidden = snapshot?.hiddenAccounts ?? [];
  const pinned = snapshot?.pinned ?? [];

  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<CommandResult | null>(null);
  const [renaming, setRenaming] = useState<{ id: string; draft: string } | null>(null);
  const [adding, setAdding] = useState<{ product: ProviderId; home: string; label: string } | null>(null);
  const [confirmRemove, setConfirmRemove] = useState<string | null>(null);
  const homeInputRef = useRef<HTMLInputElement>(null);

  const editing = renaming != null || adding != null;
  useEffect(() => {
    onEditingChange?.(editing);
  }, [editing, onEditingChange]);
  useEffect(() => () => onEditingChange?.(false), [onEditingChange]);
  useEffect(() => {
    if (adding) homeInputRef.current?.focus();
  }, [adding?.product]); // eslint-disable-line react-hooks/exhaustive-deps

  const run = async (command: AccountCommand): Promise<boolean> => {
    setBusy(true);
    try {
      const res = await onAccountCommand(command);
      setResult(res);
      return res.ok;
    } finally {
      setBusy(false);
    }
  };

  const submitRename = async () => {
    if (!renaming) return;
    if (await run({ op: 'rename', id: renaming.id, label: renaming.draft })) setRenaming(null);
  };

  const submitAdd = async () => {
    if (!adding) return;
    const ok = await run({ op: 'add', product: adding.product, home: adding.home.trim(), label: adding.label.trim() });
    if (ok) setAdding(null);
  };

  const togglePin = (account: AccountSnapshot) =>
    run({ op: 'pin', id: account.id, pinned: !pinned.includes(account.id) });

  return (
    <div className="rounded-[16px] bg-island-card ring-1 ring-white/[0.04] p-3 space-y-2.5">
      <div className="flex items-center justify-between gap-2">
        <span className="flex items-center gap-2 text-zinc-200 font-medium">
          <Users className="w-3.5 h-3.5 text-zinc-400" />
          Contas
        </span>
        {!adding && (
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              setResult(null);
              setAdding({ product: 'claude', home: '', label: '' });
            }}
            className="inline-flex items-center gap-1 px-2 py-1 rounded-lg bg-white/[0.06] hover:bg-white/[0.1] text-zinc-200 text-[10.5px] font-medium transition-colors"
          >
            <Plus className="w-3 h-3" />
            Adicionar
          </button>
        )}
      </div>

      {accounts.length === 0 ? (
        <p className="text-[10.5px] text-zinc-500 leading-snug">
          Nenhuma conta encontrada no WSL2. A ilha procura ~/.claude, ~/.codex e o Antigravity sozinha; use
          Adicionar para uma pasta fora do padrão.
        </p>
      ) : (
        <ul className="space-y-1" aria-label="Contas acompanhadas">
          {accounts.map((account) => {
            const color = accountColor(account);
            const isPinned = pinned.includes(account.id);
            const isRenaming = renaming?.id === account.id;
            const askingRemove = confirmRemove === account.id;
            return (
              <li key={account.id} className="flex items-center gap-2 min-w-0 rounded-lg px-1.5 py-1 hover:bg-white/[0.03]">
                <ProductIcon product={account.provider} color={color} size={13} />
                {isRenaming ? (
                  <input
                    autoFocus
                    value={renaming.draft}
                    maxLength={32}
                    aria-label={`Novo nome para ${account.label}`}
                    onChange={(e) => setRenaming({ id: account.id, draft: e.target.value })}
                    onKeyDown={(e) => {
                      stopEscape(e, () => setRenaming(null));
                      if (e.key === 'Enter') void submitRename();
                    }}
                    className="flex-1 min-w-0 bg-black/50 border border-white/10 rounded-md px-1.5 py-0.5 text-[11px] text-zinc-100 focus:outline-none focus:border-white/30"
                  />
                ) : (
                  <span className="flex-1 min-w-0 flex items-baseline gap-1.5">
                    <span className="text-[11.5px] font-semibold text-zinc-100 truncate">{account.label}</span>
                    <span className="text-[10px] text-zinc-500 truncate" title={account.home}>
                      {account.label !== PRODUCT_NAMES[account.provider] ? `${PRODUCT_NAMES[account.provider]} · ` : ''}
                      {account.home}
                    </span>
                  </span>
                )}

                {isRenaming ? (
                  <>
                    <button type="button" className={iconButton} disabled={busy} onClick={submitRename} title="Salvar nome">
                      <Check className="w-3.5 h-3.5" />
                    </button>
                    <button type="button" className={iconButton} onClick={() => setRenaming(null)} title="Cancelar">
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </>
                ) : askingRemove ? (
                  <>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={async () => {
                        await run({ op: 'remove', id: account.id });
                        setConfirmRemove(null);
                      }}
                      className="px-1.5 py-0.5 rounded-md bg-red-500/15 hover:bg-red-500/25 text-red-300 text-[10px] font-medium"
                    >
                      Remover
                    </button>
                    <button type="button" className={iconButton} onClick={() => setConfirmRemove(null)} title="Cancelar">
                      <X className="w-3.5 h-3.5" />
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      className={`${iconButton} ${isPinned ? 'text-zinc-100 bg-white/[0.08]' : ''}`}
                      disabled={busy}
                      onClick={() => togglePin(account)}
                      title={isPinned ? 'Tirar da pílula' : `Fixar na pílula (até ${MAX_PINNED})`}
                      aria-pressed={isPinned}
                    >
                      {isPinned ? <Pin className="w-3.5 h-3.5" /> : <PinOff className="w-3.5 h-3.5" />}
                    </button>
                    <button
                      type="button"
                      className={iconButton}
                      onClick={() => setRenaming({ id: account.id, draft: account.label })}
                      title="Renomear"
                    >
                      <Pencil className="w-3.5 h-3.5" />
                    </button>
                    <button
                      type="button"
                      className={iconButton}
                      onClick={() => setConfirmRemove(account.id)}
                      title={account.custom ? 'Remover conta' : 'Remover da ilha (pode restaurar depois)'}
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                    </button>
                  </>
                )}
              </li>
            );
          })}
        </ul>
      )}

      {accounts.length > 0 && (
        <p className="text-[10px] text-zinc-500 leading-snug">
          {pinned.length > 0
            ? `Fixadas na pílula: ${accounts
                .filter((a) => pinned.includes(a.id))
                .map((a) => a.label)
                .join(' e ')}.`
            : `A pílula mostra as ${Math.min(MAX_PINNED, accounts.length)} contas mais perto do limite. Fixe até ${MAX_PINNED} para escolher.`}
        </p>
      )}

      {hidden.length > 0 && (
        <div className="space-y-1 pt-1.5 border-t border-white/[0.05]">
          {hidden.map((h) => (
            <div key={h.id} className="flex items-center gap-2 min-w-0 px-1.5">
              <ProductIcon product={h.provider} color={productColor(h.provider)} size={12} className="opacity-50" />
              <span className="flex-1 min-w-0 text-[10.5px] text-zinc-500 truncate">
                {h.label} · {h.home} (removida)
              </span>
              <button
                type="button"
                disabled={busy}
                onClick={() => run({ op: 'restore', id: h.id })}
                className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded-md text-zinc-300 hover:bg-white/[0.08] text-[10px]"
              >
                <RotateCcw className="w-3 h-3" />
                Restaurar
              </button>
            </div>
          ))}
        </div>
      )}

      {adding && (
        <form
          className="space-y-2 pt-2 border-t border-white/[0.05]"
          onSubmit={(e) => {
            e.preventDefault();
            void submitAdd();
          }}
          onKeyDown={(e) => stopEscape(e, () => setAdding(null))}
        >
          <div className="flex items-center justify-between gap-2">
            <span className="text-zinc-300">Produto</span>
            <div
              role="radiogroup"
              aria-label="Produto da conta"
              className="flex items-center gap-1 bg-white/[0.04] p-0.5 rounded-xl border border-white/[0.06]"
            >
              {MULTI_ACCOUNT_PRODUCTS.map((product) => {
                const active = adding.product === product;
                return (
                  <button
                    key={product}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    onClick={() => setAdding({ ...adding, product })}
                    className={`inline-flex items-center gap-1 px-2 py-1 rounded-lg text-[10.5px] font-medium transition-all ${
                      active ? 'bg-white/[0.12] text-white shadow-sm' : 'text-zinc-400 hover:text-zinc-200'
                    }`}
                  >
                    <ProductIcon product={product} color={productColor(product)} size={11} />
                    {PRODUCT_NAMES[product]}
                  </button>
                );
              })}
            </div>
          </div>
          <label className="flex items-center justify-between gap-2 min-w-0">
            <span className="text-zinc-300 shrink-0">Pasta no WSL</span>
            <input
              ref={homeInputRef}
              value={adding.home}
              onChange={(e) => setAdding({ ...adding, home: e.target.value })}
              placeholder={HOME_PLACEHOLDERS[adding.product]}
              spellCheck={false}
              className="w-44 min-w-0 bg-black/50 border border-white/10 rounded-lg px-2 py-1 text-[11px] text-zinc-100 placeholder-zinc-600 font-mono focus:outline-none focus:border-white/30"
            />
          </label>
          <label className="flex items-center justify-between gap-2 min-w-0">
            <span className="text-zinc-300 shrink-0">Nome</span>
            <input
              value={adding.label}
              maxLength={32}
              onChange={(e) => setAdding({ ...adding, label: e.target.value })}
              placeholder="Trabalho"
              className="w-44 min-w-0 bg-black/50 border border-white/10 rounded-lg px-2 py-1 text-[11px] text-zinc-100 placeholder-zinc-600 focus:outline-none focus:border-white/30"
            />
          </label>
          <p className="text-[10px] text-zinc-500 leading-snug">
            Cada conta do {PRODUCT_NAMES[adding.product]} vive numa pasta própria. Para criar uma, faça login com{' '}
            <code className="font-mono text-zinc-400">
              {ENV_VARS[adding.product]}={adding.home.trim() || HOME_PLACEHOLDERS[adding.product]}{' '}
              {LOGIN_COMMANDS[adding.product]}
            </code>
            .
          </p>
          <div className="flex items-center justify-end gap-1.5">
            <button
              type="button"
              onClick={() => setAdding(null)}
              className="px-2.5 py-1 rounded-lg text-zinc-400 hover:text-zinc-100 hover:bg-white/[0.06] transition-colors"
            >
              Cancelar
            </button>
            <button
              type="submit"
              disabled={busy || !adding.home.trim()}
              className="px-2.5 py-1 rounded-lg bg-white/[0.1] hover:bg-white/[0.15] text-zinc-100 font-medium transition-colors disabled:opacity-40"
            >
              {busy ? 'Adicionando...' : 'Adicionar conta'}
            </button>
          </div>
        </form>
      )}

      {result && (
        <p
          role="status"
          className={`text-[10px] rounded-lg px-2 py-1.5 border ${
            result.ok
              ? 'bg-emerald-500/10 border-emerald-500/25 text-emerald-300'
              : 'bg-amber-500/10 border-amber-500/25 text-amber-300'
          }`}
        >
          {result.message}
        </p>
      )}
    </div>
  );
};
