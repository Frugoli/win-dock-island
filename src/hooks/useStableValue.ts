import { useEffect, useRef, useState } from 'react';

/**
 * Holds each non-null value visible for at least `minHoldMs` before switching
 * to a newer value, preventing rapid UI label flicker during burst tool calls.
 */
export function useStableValue<T>(value: T, minHoldMs = 600): T {
  const [displayed, setDisplayed] = useState<T>(value);
  const lastChangedAtRef = useRef<number>(value != null ? Date.now() : 0);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    if (timerRef.current != null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }

    if (Object.is(value, displayed)) {
      return;
    }

    // Show immediately when entering from empty or clearing to empty
    if (displayed == null || value == null) {
      setDisplayed(value);
      lastChangedAtRef.current = value != null ? Date.now() : 0;
      return;
    }

    const elapsed = Date.now() - lastChangedAtRef.current;
    if (elapsed >= minHoldMs) {
      setDisplayed(value);
      lastChangedAtRef.current = Date.now();
      return;
    }

    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      setDisplayed(value);
      lastChangedAtRef.current = Date.now();
    }, minHoldMs - elapsed);

    return () => {
      if (timerRef.current != null) {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
    };
  }, [value, displayed, minHoldMs]);

  return displayed;
}
