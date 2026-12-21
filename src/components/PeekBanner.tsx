import React from 'react';
import { AlertTriangle, Bell, Check, ShieldQuestion, X } from 'lucide-react';
import { PeekEvent } from '../hooks/usePeek';
import { PulseDot } from './Equalizer';

interface PeekBannerProps {
  peek: PeekEvent;
  /** `side`: 320x64 card at the screen edge. `top`: Dynamic Island live-activity pill. */
  layout: 'side' | 'top';
  width: number;
  active?: boolean;
  onExpand: () => void;
}

function peekIcon(peek: PeekEvent) {
  if (peek.kind === 'limit-warning') {
    return {
      Icon: AlertTriangle,
      tone: peek.severity === 'danger' ? 'text-red-400 bg-red-500/15' : 'text-amber-300 bg-amber-400/15',
    };
  }
  if (peek.kind === 'notification') {
    const isPermission = /permiss|aprova/i.test(peek.title);
    return { Icon: isPermission ? ShieldQuestion : Bell, tone: 'text-amber-300 bg-amber-400/15' };
  }
  if (peek.severity === 'danger') return { Icon: X, tone: 'text-red-400 bg-red-500/15' };
  if (peek.severity === 'warning') return { Icon: AlertTriangle, tone: 'text-amber-300 bg-amber-400/15' };
  return { Icon: Check, tone: 'text-emerald-400 bg-emerald-400/15' };
}

/**
 * Transient notification shown in place of the collapsed handle/pill. The title says what happened
 * without the account name; the account appears once, in its color, on the second line.
 */
export const PeekBanner: React.FC<PeekBannerProps> = React.memo(({ peek, layout, width, active = true, onExpand }) => {
  const { Icon, tone } = peekIcon(peek);
  const isTop = layout === 'top';

  return (
    <button
      type="button"
      onClick={onExpand}
      style={{ width }}
      className={`h-full flex items-center gap-3 text-left cursor-pointer focus:outline-none hover:bg-white/[0.04] transition-colors ${
        isTop ? 'pl-2.5 pr-4' : 'pl-3 pr-3'
      }`}
      title="Clique para abrir o painel"
      aria-label={`Abrir painel: ${peek.message}`}
      data-peek-kind={peek.kind}
    >
      <span
        className={`shrink-0 flex items-center justify-center rounded-full ${tone} ${
          isTop ? 'w-8 h-8' : 'w-7 h-7'
        }`}
      >
        <Icon className="w-4 h-4" strokeWidth={2.4} />
      </span>

      <span className="flex flex-col justify-center gap-[3px] min-w-0 flex-1">
        <span className="text-[12.5px] font-semibold text-zinc-50 truncate leading-tight">
          {peek.title}
        </span>
        <span className="text-[10.5px] text-zinc-400 truncate leading-tight">
          <span className="font-medium" style={{ color: peek.color }}>
            {peek.accountLabel}
          </span>
          {peek.subtitle ? <span> · {peek.subtitle}</span> : null}
        </span>
      </span>

      {!isTop && (
        <span
          className={`w-[3px] h-8 rounded-full shrink-0 ${
            peek.severity === 'danger' ? 'bg-red-500' : peek.severity === 'warning' ? 'bg-amber-400' : ''
          }`}
          style={peek.severity === 'info' ? { backgroundColor: peek.color } : undefined}
        />
      )}
      {isTop &&
        (peek.kind === 'notification' ? (
          <PulseDot className="w-2 h-2 rounded-full shrink-0" color={peek.color} active={active} />
        ) : (
          <span
            className="w-2 h-2 rounded-full shrink-0"
            style={{ backgroundColor: peek.color }}
          />
        ))}
    </button>
  );
});
