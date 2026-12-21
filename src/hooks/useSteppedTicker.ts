import { useEffect, useState } from 'react';

function readPrefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
}

function readDocumentHidden(): boolean {
  if (typeof document === 'undefined') return false;
  return Boolean(document.hidden);
}

/**
 * Low-frequency stepped animation clock driven by `setInterval` rather than CSS infinite
 * animations. Avoids waking Chromium's compositor at monitor refresh rate (e.g. 159 Hz) for
 * tiny ambient indicators. Automatically stops when disabled, hidden, or under reduced motion.
 */
export function useSteppedTicker(fps: number, enabled: boolean): number {
  const [step, setStep] = useState(0);
  const [docHidden, setDocHidden] = useState(readDocumentHidden);
  const [reducedMotion, setReducedMotion] = useState(readPrefersReducedMotion);

  useEffect(() => {
    if (typeof document === 'undefined') return;
    const onVis = () => setDocHidden(document.hidden);
    document.addEventListener('visibilitychange', onVis);
    return () => document.removeEventListener('visibilitychange', onVis);
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia('(prefers-reduced-motion: reduce)');
    const onChange = (e: MediaQueryListEvent) => setReducedMotion(e.matches);
    mq.addEventListener?.('change', onChange);
    return () => mq.removeEventListener?.('change', onChange);
  }, []);

  const shouldRun = enabled && !docHidden && !reducedMotion && fps > 0;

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
