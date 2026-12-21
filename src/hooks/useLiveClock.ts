import { useEffect, useRef, useState } from 'react';

/**
 * 1-second clock that only ticks while `active` is true (i.e. panel expanded).
 * Refreshes synchronously the moment `active` turns true so the very first
 * expanded frame renders fresh countdowns with zero extra render, and never
 * fires mid-animation during open (first tick at t=1000ms) or close (cleared immediately).
 */
export function useLiveClock(active: boolean): number {
  const [, setTick] = useState(0);
  const nowRef = useRef<number>(Date.now());
  const prevActiveRef = useRef<boolean>(active);

  if (active && !prevActiveRef.current) {
    nowRef.current = Date.now();
  }
  prevActiveRef.current = active;

  useEffect(() => {
    if (!active) return;
    const id = window.setInterval(() => {
      nowRef.current = Date.now();
      setTick((t) => (t + 1) & 0xffff);
    }, 1000);
    return () => window.clearInterval(id);
  }, [active]);

  return nowRef.current;
}
