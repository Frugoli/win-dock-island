import React from 'react';
import { useSteppedOpacity, useSteppedTicker } from '../hooks/useSteppedTicker';

/**
 * 8-frame stepped bar heights with staggered phases across the 3 equalizer bars.
 * Applied inline with `scaleY` and no CSS transition so WebView2 only composites ~8 times/s
 * instead of every display vsync.
 */
const EQ_FRAMES: readonly [number, number, number][] = [
  [0.42, 0.96, 0.56],
  [0.74, 0.64, 0.34],
  [0.98, 0.36, 0.68],
  [0.62, 0.72, 1.0],
  [0.34, 1.0, 0.76],
  [0.58, 0.76, 0.4],
  [0.9, 0.42, 0.84],
  [0.68, 0.6, 0.94],
];

const STATIC_BARS: readonly [number, number, number] = [0.55, 0.9, 0.48];

interface EqualizerProps {
  color?: string;
  active?: boolean;
}

export const Equalizer: React.FC<EqualizerProps> = React.memo(({ color, active = true }) => {
  const step = useSteppedTicker(8, active);
  const heights = active ? EQ_FRAMES[step % EQ_FRAMES.length] : STATIC_BARS;

  return (
    <span className="flex items-end gap-[2px] h-2.5 shrink-0" aria-hidden="true">
      {heights.map((scale, idx) => (
        <span
          key={idx}
          className="w-[2px] h-full rounded-full"
          style={{
            backgroundColor: color,
            transform: `scaleY(${scale})`,
            transformOrigin: 'bottom',
          }}
        />
      ))}
    </span>
  );
});

interface PulseDotProps {
  color?: string;
  className: string;
  active?: boolean;
}

/** Low-rate stepped pulsing dot (~4 fps, no CSS animation or transition). */
export const PulseDot: React.FC<PulseDotProps> = React.memo(({ color, className, active = true }) => {
  const opacity = useSteppedOpacity(active, 4);
  return (
    <span
      className={className}
      style={{
        ...(color ? { backgroundColor: color } : undefined),
        opacity,
      }}
      aria-hidden="true"
    />
  );
});

const HALO_STEPS: readonly { scale: number; opacity: number }[] = [
  { scale: 1.0, opacity: 0.75 },
  { scale: 1.45, opacity: 0.45 },
  { scale: 1.9, opacity: 0.16 },
  { scale: 1.0, opacity: 0.0 },
];

interface ActivityHaloProps {
  color: string;
  active: boolean;
}

/** Replaces Tailwind `animate-ping` on active account rings with a 4 fps stepped halo. */
export const ActivityHalo: React.FC<ActivityHaloProps> = React.memo(({ color, active }) => {
  const step = useSteppedTicker(4, active);
  if (!active) {
    return (
      <span
        className="absolute w-1.5 h-1.5 rounded-full opacity-80"
        style={{ backgroundColor: color }}
      />
    );
  }
  const frame = HALO_STEPS[step % HALO_STEPS.length];
  return (
    <span
      className="absolute w-1.5 h-1.5 rounded-full"
      style={{
        backgroundColor: color,
        transform: `scale(${frame.scale})`,
        opacity: frame.opacity,
      }}
    />
  );
});
