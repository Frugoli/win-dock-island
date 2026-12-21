import React from 'react';
import { Wallet } from 'lucide-react';
import { AccountSnapshot } from '../../types/telemetry';
import { formatUSD } from '../../utils/formatters';
import { accountColor } from '../../utils/accounts';
import { ProductIcon } from '../ProductIcon';
import { Card } from './Card';
import { UsageBar } from './UsageBar';

interface CreditsCardProps {
  accounts: AccountSnapshot[];
}

/**
 * Conditional read-only card rendered only when at least one account has
 * extraCredits enabled. Contains no action buttons.
 */
export const CreditsCard: React.FC<CreditsCardProps> = React.memo(({ accounts }) => {
  const entries = accounts.filter((a) => a.extraCredits?.enabled);
  if (entries.length === 0) return null;

  return (
    <Card
      ariaLabel="Créditos extras habilitados"
      icon={<Wallet className="w-[14px] h-[14px] text-zinc-400" />}
      title="Créditos extras"
    >
      <div className="space-y-2.5 min-w-0">
        {entries.map((a) => {
          const color = accountColor(a);
          const used = Number(a.extraCredits?.used ?? 0) || 0;
          const limit = a.extraCredits?.limit != null ? Number(a.extraCredits.limit) : null;
          const pct =
            a.extraCredits?.utilization != null
              ? Number(a.extraCredits.utilization)
              : limit && limit > 0
                ? (used / limit) * 100
                : 0;

          return (
            <div key={a.id} className="space-y-1.5 min-w-0">
              <div className="flex items-center justify-between gap-2 min-w-0 leading-none">
                <span className="flex items-center gap-1.5 min-w-0">
                  <ProductIcon product={a.provider} color={color} size={12} />
                  <span className="text-[11.5px] font-semibold text-zinc-100 truncate">{a.label}</span>
                </span>
                <span className="font-mono text-[11px] text-zinc-400 tabular-nums shrink-0">
                  {formatUSD(used)}
                  {limit != null ? ` / ${formatUSD(limit)}` : ''}
                </span>
              </div>
              <UsageBar
                usedPercent={pct}
                hasData={limit != null || a.extraCredits?.utilization != null}
                color={color}
                tone={pct >= 95 ? 'red' : pct >= 80 ? 'amber' : 'normal'}
              />
            </div>
          );
        })}
      </div>
    </Card>
  );
});
