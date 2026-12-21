import { useEffect, useState } from 'react';

function readDocumentHidden(): boolean {
  if (typeof document === 'undefined') return false;
  return Boolean(document.hidden);
}

/**
 * Low-frequency stepped animation clock driven by `setInterval` rather than CSS infinite
 * animations. Avoids waking Chromium's compositor at monitor refresh rate (e.g. 159 Hz) for
 * tiny ambient indicators. Automatically stops when disabled or hidden.
 *
 * The OS `prefers-reduced-motion` flag is deliberately not used (same rule as
 * `useIslandInteraction`): WebView2 raises it whenever Windows "Animation effects" is off, which
 * froze the equalizer, the waiting pulse and the activity halo, the cues that an agent is working.
 */
export function useSteppedTicker(fps: number, enabled: boolean): number {
  const [step, setStep] = useState(0);
  const [docHidden, setDocHidden] = useState(readDocumentHidden);

  useEffect(() => {
    if (typeof document === 'undefined') return;
    const onVis = () => setDocHidden(document.hidden);
    document.addEventListener('visibilitychange', onVis);
    return () => document.removeEventListener('visibilitychange', onVis);
  }, []);

  const shouldRun = enabled && !docHidden && fps > 0;

  useEffect(() => {
    if (!shouldRun) return;
    const intervalMs = Math.max(50, Math.round(1000 / fps));
    const timer = window.setInterval(() => {
      setStep((s) => (s + 1) & 0xffff);
    }, intervalMs);
    return () => window.clearInterval(timer);
  }, [shouldRun, fps]);

  return shouldRun ? step : 0;
}

const PULSE_OPACITIES = [1, 0.72, 0.42, 0.72] as const;

/** Stepped pulse opacity at ~4 fps (no CSS transition) for waiting/notification indicators. */
export function useSteppedOpacity(enabled: boolean, fps = 4): number {
  const step = useSteppedTicker(fps, enabled);
  if (!enabled) return 1;
  return PULSE_OPACITIES[step % PULSE_OPACITIES.length];
}
