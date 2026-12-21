import React from 'react';
import { getQuotaBarFillColor, QuotaTone } from '../../utils/formatters';

interface UsageBarProps {
  usedPercent: number;
  hasData: boolean;
  /** The account's color, used while the quota is in its normal tone. */
  color: string;
  tone?: QuotaTone;
  pacePercent?: number | null;
}

/**
 * Solid 8px quota bar with optional centered 2x12px white pace marker.
 * Animates only width via CSS transition (zero framer-motion cost).
 */
export const UsageBar: React.FC<UsageBarProps> = ({
  usedPercent,
  hasData,
  color,
  tone = 'normal',
  pacePercent = null,
}) => {
  const clamped = hasData ? Math.max(0, Math.min(100, usedPercent)) : 0;
  const fillWidth = hasData && clamped > 0 ? Math.max(2, clamped) : 0;
  const fillColor = getQuotaBarFillColor(tone, color);
  const clampedPace =
    pacePercent != null && Number.isFinite(pacePercent)
      ? Math.max(1, Math.min(99, pacePercent))
      : null;

  return (
    <div className="relative h-2 w-full flex items-center">
      <div className="h-2 w-full rounded-full bg-white/[0.08] overflow-hidden">
        <div
          className="h-full rounded-full transition-[width] duration-500 ease-[cubic-bezier(0.22,1,0.36,1)]"
          style={{
            width: `${fillWidth}%`,
            backgroundColor: fillColor,
          }}
        />
      </div>
      {clampedPace != null && (
        <span
          aria-hidden="true"
          className="absolute top-1/2 -translate-y-1/2 -translate-x-1/2 w-[2px] h-3 rounded-full bg-white/90 pointer-events-none"
          style={{ left: `${clampedPace}%` }}
        />
      )}
    </div>
  );
};
