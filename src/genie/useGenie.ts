import { RefObject, useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { animate, AnimationPlaybackControls, MotionValue, useMotionValue, useMotionValueEvent } from 'framer-motion';
import { GenieAxis, Rect } from './geometry';
import { GenieRenderer } from './renderer';
import { capturePanelSnapshot, GenieSnapshot, ShadowMargins } from './snapshot';

/*
 * Open: a spring whose small overshoot shows as a stretch past the panel's far
 * edge (see GENIE_TUNING.overshootStretch), settling as soon as the residual
 * motion is below half a pixel so control returns to the real DOM quickly.
 */
export const GENIE_OPEN_SPRING = {
  type: 'spring' as const,
  visualDuration: 0.5,
  bounce: 0.24,
  restDelta: 0.003,
  restSpeed: 0.08,
};

/** A snapshot request may be pushed back by later DOM changes for at most this long. */
const SNAPSHOT_MAX_WAIT_MS = 2500;

/*
 * Close: a timed curve rather than a spring. A zero-velocity spring is an
 * ease-out, which spends its last ~400ms crawling through the thin-bar phase
 * and then snaps to the pill; suction wants a slow start (the bend), a fast
 * middle (the slide) and a landing that ends on time.
 */
export const GENIE_CLOSE_DURATION = 0.44;
export const GENIE_CLOSE_EASE = [0.45, 0.05, 0.25, 1] as const;

function closeTransition(fromProgress: number) {
  // A close that interrupts an opening starts part of the way in: keep its speed.
  const distance = clamp01(fromProgress);
  return {
    type: 'tween' as const,
    duration: GENIE_CLOSE_DURATION * Math.max(0.45, distance),
    ease: GENIE_CLOSE_EASE as unknown as [number, number, number, number],
  };
}

interface GenieDebugHandle {
  readonly available: boolean;
  readonly active: boolean;
  readonly mode: 'genie' | 'spring';
  readonly snapshotCount: number;
  readonly lastSnapshotMs: number;
  readonly progress: number;
  readonly lastDrawNonEmpty: boolean;
  readonly drawCount: number;
  readonly hasSnapshot: boolean;
  readonly sourceRect: Rect | null;
  readonly targetRect: Rect | null;
  verifyPixels?: boolean;
  holdBeforeHandoff?: boolean;
  onHandoffReady?: (() => void) | null;
  releaseHandoff?: Promise<void> | null;
  renderAtQ?: (q: number, customTarget?: Rect) => boolean;
  endDebugRender?: () => void;
  captureNow?: () => Promise<boolean>;
}

declare global {
  interface Window {
    __genieDebug?: GenieDebugHandle;
  }
}

export interface UseGenieOptions {
  axis: GenieAxis;
  enabled: boolean;
  expanded: boolean;
  expandedLayerRef: RefObject<HTMLDivElement | null>;
  shellRef: RefObject<HTMLDivElement | null>;
  snapshotKeyBase: string;
  getExpandedShellRect: () => Rect;
  getTargetRect: () => Rect;
  freezeTargetOnOpen?: boolean;
  margins: ShadowMargins;
  shellClassName: string;
  borderRadiusCss: string;
  onJumpShellToFinal: () => void;
}

export interface UseGenieResult {
  canvasRef: RefObject<HTMLCanvasElement>;
  genieAvailable: boolean;
  genieActive: boolean;
  overlayOpacity: MotionValue<number>;
  overlayRect: Rect | null;
  interactiveExpanded: boolean;
  /** Runs synchronously inside layout effect when `expanded` changes; returns true if genie claimed the transition. */
  triggerIfExpandedChanged: (prevExpanded: boolean, nextExpanded: boolean) => boolean;
  /** Captures a fresh snapshot now (e.g. when the pointer leaves, just before a hover close). */
  prime: () => void;
}

function isDebugLogEnabled(): boolean {
  try {
    return typeof window !== 'undefined' && window.localStorage.getItem('island.debug') === '1';
  } catch {
    return false;
  }
}

function clamp01(value: number): number {
  return value < 0 ? 0 : value > 1 ? 1 : value;
}

function scheduleIdle(fn: () => void): { cancel: () => void } {
  const win = window as Window & {
    requestIdleCallback?: (cb: () => void, opts?: { timeout?: number }) => number;
    cancelIdleCallback?: (id: number) => void;
  };
  if (typeof win.requestIdleCallback === 'function') {
    const id = win.requestIdleCallback(fn, { timeout: 1500 });
    return { cancel: () => win.cancelIdleCallback?.(id) };
  }
  const id = window.setTimeout(fn, 16);
  return { cancel: () => window.clearTimeout(id) };
}

function useReactiveDpr(): number {
  const [dpr, setDpr] = useState<number>(() =>
    typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1
  );

  useEffect(() => {
    if (typeof window === 'undefined') return;
    let mq: MediaQueryList | null = null;

    const update = () => {
      const next = window.devicePixelRatio || 1;
      setDpr((prev) => (prev === next ? prev : next));
      watch();
    };

    const watch = () => {
      if (mq) mq.removeEventListener?.('change', update);
      if (typeof window.matchMedia === 'function') {
        mq = window.matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`);
        mq.addEventListener?.('change', update);
      }
    };

    watch();
    window.addEventListener('resize', update);
    return () => {
      if (mq) mq.removeEventListener?.('change', update);
      window.removeEventListener('resize', update);
    };
  }, []);

  return dpr;
}

export function useGenie(opts: UseGenieOptions): UseGenieResult {
  const {
    axis,
    enabled,
    expanded,
    expandedLayerRef,
    shellRef,
    snapshotKeyBase,
    getExpandedShellRect,
    getTargetRect,
    freezeTargetOnOpen = false,
    margins,
    shellClassName,
    borderRadiusCss,
    onJumpShellToFinal,
  } = opts;

  const cols = axis === 'top' ? 16 : 64;
  const rows = axis === 'top' ? 64 : 16;

  const dpr = useReactiveDpr();
  const snapshotKey = `${snapshotKeyBase}|dpr=${dpr}`;

  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const rendererRef = useRef<GenieRenderer | null>(null);
  const snapshotRef = useRef<GenieSnapshot | null>(null);
  const animControlsRef = useRef<AnimationPlaybackControls | null>(null);

  const progress = useMotionValue(expanded ? 1 : 0);
  const overlayOpacity = useMotionValue(expanded ? 0 : 1);

  const [genieAvailable, setGenieAvailable] = useState<boolean>(true);
  const [genieActive, setGenieActive] = useState<boolean>(false);
  const [overlayRect, setOverlayRect] = useState<Rect | null>(null);
  const [interactiveExpanded, setInteractiveExpanded] = useState<boolean>(expanded);

  const isAnimatingRef = useRef(false);
  const genieActiveRef = useRef(false);
  const genieAvailableRef = useRef(true);
  const lastModeRef = useRef<'genie' | 'spring'>('spring');
  const animIdRef = useRef(0);
  const frozenTargetRef = useRef<Rect | null>(null);
  const currentTargetRef = useRef<Rect | null>(null);

  const debounceTimerRef = useRef<number | null>(null);
  const firstPendingAtRef = useRef<number | null>(null);
  const idleHandleRef = useRef<{ cancel: () => void } | null>(null);
  const capturingRef = useRef(false);
  const fadeTimerRef = useRef<number | null>(null);
  const settleTimerRef = useRef<number | null>(null);
  const watchdogTimerRef = useRef<number | null>(null);

  const snapshotCountRef = useRef(0);
  const lastSnapshotMsRef = useRef(0);
  const drawCountRef = useRef(0);

  // Keep latest callbacks/values in refs for timers and observers
  const latestRef = useRef({
    axis,
    enabled,
    expanded,
    snapshotKey,
    dpr,
    margins,
    shellClassName,
    borderRadiusCss,
    getExpandedShellRect,
    getTargetRect,
    freezeTargetOnOpen,
    onJumpShellToFinal,
  });
  latestRef.current = {
    axis,
    enabled,
    expanded,
    snapshotKey,
    dpr,
    margins,
    shellClassName,
    borderRadiusCss,
    getExpandedShellRect,
    getTargetRect,
    freezeTargetOnOpen,
    onJumpShellToFinal,
  };

  const cancelPendingSnapshot = useCallback(() => {
    if (debounceTimerRef.current !== null) {
      window.clearTimeout(debounceTimerRef.current);
      debounceTimerRef.current = null;
    }
    if (idleHandleRef.current) {
      idleHandleRef.current.cancel();
      idleHandleRef.current = null;
    }
    firstPendingAtRef.current = null;
  }, []);

  const clearAnimTimers = useCallback(() => {
    if (fadeTimerRef.current !== null) {
      window.clearTimeout(fadeTimerRef.current);
      fadeTimerRef.current = null;
    }
    if (settleTimerRef.current !== null) {
      window.clearTimeout(settleTimerRef.current);
      settleTimerRef.current = null;
    }
    if (watchdogTimerRef.current !== null) {
      window.clearTimeout(watchdogTimerRef.current);
      watchdogTimerRef.current = null;
    }
  }, []);

  const forceRestoreShell = useCallback(() => {
    const shell = shellRef.current;
    if (shell) shell.style.opacity = '1';
    const canvas = canvasRef.current;
    if (canvas) {
      canvas.style.transition = 'none';
      canvas.style.opacity = '0';
      canvas.style.visibility = 'hidden';
    }
    genieActiveRef.current = false;
    isAnimatingRef.current = false;
    setGenieActive(false);
  }, [shellRef]);

  const runSnapshot = useCallback(
    async (reason: string): Promise<boolean> => {
      if (isAnimatingRef.current || capturingRef.current) return false;
      const renderer = rendererRef.current;
      const expandedEl = expandedLayerRef.current;
      if (!renderer || !renderer.isAvailable() || !expandedEl) return false;

      const cur = latestRef.current;
      const shellRect = cur.getExpandedShellRect();
      if (shellRect.w <= 0 || shellRect.h <= 0) return false;

      capturingRef.current = true;
      try {
        const snap = await capturePanelSnapshot({
          expandedEl,
          shellRect,
          margins: cur.margins,
          shellClassName: cur.shellClassName,
          borderRadiusCss: cur.borderRadiusCss,
          dpr: cur.dpr,
          key: cur.snapshotKey,
        });

        // Never mutate state or upload texture if an animation started while decoding
        if (isAnimatingRef.current) {
          return false;
        }
        if (rendererRef.current !== renderer || !renderer.isAvailable()) {
          return false;
        }

        const uploaded = renderer.uploadTexture(snap.image);
        if (!uploaded) return false;

        snapshotRef.current = snap;
        snapshotCountRef.current += 1;
        lastSnapshotMsRef.current = snap.durationMs;

        if (isDebugLogEnabled()) {
          console.info(
            `[genie] snapshot #${snapshotCountRef.current} (${reason}) ${snap.width}x${snap.height} in ${snap.durationMs}ms`
          );
        }
        return true;
      } catch (err) {
        if (isDebugLogEnabled()) {
          console.warn(`[genie] snapshot failed (${reason}):`, err);
        }
        return false;
      } finally {
        capturingRef.current = false;
      }
    },
    [expandedLayerRef]
  );

  const scheduleSnapshot = useCallback(
    (reason: string, delayMs?: number) => {
      if (isAnimatingRef.current) return;
      if (!rendererRef.current?.isAvailable()) return;
      // Debounce, but a stream of DOM changes (live telemetry while a task runs) may not
      // postpone the capture forever: the close would then use a stale or missing snapshot.
      const now = performance.now();
      const firstAt = firstPendingAtRef.current ?? now;
      cancelPendingSnapshot();
      firstPendingAtRef.current = firstAt;
      const desired = delayMs ?? (latestRef.current.expanded ? 2000 : 400);
      const wait = Math.max(0, Math.min(desired, SNAPSHOT_MAX_WAIT_MS - (now - firstAt)));
      debounceTimerRef.current = window.setTimeout(() => {
        debounceTimerRef.current = null;
        firstPendingAtRef.current = null;
        if (isAnimatingRef.current) return;
        idleHandleRef.current = scheduleIdle(() => {
          idleHandleRef.current = null;
          if (!isAnimatingRef.current) {
            void runSnapshot(reason);
          }
        });
      }, wait);
    },
    [cancelPendingSnapshot, runSnapshot]
  );

  const drawForProgress = useCallback(
    (p: number, customTarget?: Rect): boolean => {
      const renderer = rendererRef.current;
      const snap = snapshotRef.current;
      if (!renderer || !snap) return false;

      const cur = latestRef.current;
      const target = customTarget ?? frozenTargetRef.current ?? cur.getTargetRect();
      currentTargetRef.current = target;

      const q = 1 - p;
      // The live pill fades in over the last stretch of the landing (and out as an opening leaves it).
      const a = clamp01((q - 0.78) / 0.22);
      const overlayAlpha = a * a * (3 - 2 * a);
      overlayOpacity.set(overlayAlpha);

      const verify = Boolean(window.__genieDebug?.verifyPixels);
      const ok = renderer.draw(
        {
          q,
          source: snap.sourceRect,
          target,
          axis: cur.axis,
        },
        verify
      );
      if (ok) drawCountRef.current += 1;
      return ok;
    },
    [overlayOpacity]
  );

  // Initialize WebGL2 renderer and resize listener
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas) return;

    const renderer = new GenieRenderer(canvas, cols, rows, {
      onAvailabilityChange: (avail) => {
        genieAvailableRef.current = avail;
        setGenieAvailable(avail);
        if (!avail) {
          cancelPendingSnapshot();
          clearAnimTimers();
          forceRestoreShell();
        }
      },
      onContextRestored: () => {
        snapshotRef.current = null;
        scheduleSnapshot('context-restored', 120);
      },
    });
    rendererRef.current = renderer;
    const avail = renderer.isAvailable();
    genieAvailableRef.current = avail;
    setGenieAvailable(avail);

    const handleResize = () => {
      renderer.resize(window.innerWidth, window.innerHeight, window.devicePixelRatio || 1);
    };
    handleResize();
    window.addEventListener('resize', handleResize);

    if (avail) {
      scheduleSnapshot('mount', 250);
    }

    return () => {
      window.removeEventListener('resize', handleResize);
      animControlsRef.current?.stop();
      animControlsRef.current = null;
      cancelPendingSnapshot();
      clearAnimTimers();
      renderer.dispose();
      rendererRef.current = null;
    };
  }, [cols, rows, cancelPendingSnapshot, clearAnimTimers, forceRestoreShell, scheduleSnapshot]);

  // Keep canvas backing buffer matched to DPR changes
  useEffect(() => {
    rendererRef.current?.resize(window.innerWidth, window.innerHeight, dpr);
  }, [dpr]);

  // Invalidate snapshot when layout key / anchor / height / DPR changes
  useEffect(() => {
    if (!genieAvailableRef.current) return;
    if (snapshotRef.current && snapshotRef.current.key !== snapshotKey) {
      snapshotRef.current = null;
    }
    if (!isAnimatingRef.current) {
      scheduleSnapshot('key-change', 250);
    }
  }, [snapshotKey, scheduleSnapshot]);

  // Observe DOM mutations and scroll events inside expandedLayerRef
  useEffect(() => {
    const el = expandedLayerRef.current;
    if (!el || !genieAvailable) return;

    const mo = new MutationObserver(() => {
      if (!isAnimatingRef.current) {
        scheduleSnapshot('mutation');
      }
    });
    mo.observe(el, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
    });

    const onScroll = () => {
      if (!isAnimatingRef.current) {
        scheduleSnapshot('scroll', 250);
      }
    };
    el.addEventListener('scroll', onScroll, { capture: true, passive: true });

    return () => {
      mo.disconnect();
      el.removeEventListener('scroll', onScroll, { capture: true });
    };
  }, [expandedLayerRef, genieAvailable, scheduleSnapshot]);

  // Draw on every progress change while animating
  useMotionValueEvent(progress, 'change', (p) => {
    if (!isAnimatingRef.current) return;
    drawForProgress(p);
  });

  // Expose lightweight debug & test inspection handle
  useEffect(() => {
    const existing = window.__genieDebug;
    const handle: GenieDebugHandle = {
      get available() {
        return genieAvailableRef.current;
      },
      get active() {
        return genieActiveRef.current;
      },
      get mode() {
        return lastModeRef.current;
      },
      get snapshotCount() {
        return snapshotCountRef.current;
      },
      get lastSnapshotMs() {
        return lastSnapshotMsRef.current;
      },
      get progress() {
        return progress.get();
      },
      get lastDrawNonEmpty() {
        return rendererRef.current?.lastDrawNonEmpty ?? false;
      },
      get drawCount() {
        return drawCountRef.current;
      },
      get hasSnapshot() {
        return Boolean(snapshotRef.current && snapshotRef.current.key === latestRef.current.snapshotKey);
      },
      get sourceRect() {
        return snapshotRef.current?.sourceRect ?? null;
      },
      get targetRect() {
        return currentTargetRef.current ?? latestRef.current.getTargetRect();
      },
      verifyPixels: existing?.verifyPixels ?? false,
      holdBeforeHandoff: existing?.holdBeforeHandoff ?? false,
      onHandoffReady: existing?.onHandoffReady ?? null,
      releaseHandoff: existing?.releaseHandoff ?? null,
      renderAtQ: (q: number, customTarget?: Rect) => {
        const renderer = rendererRef.current;
        const canvas = canvasRef.current;
        const shell = shellRef.current;
        if (!renderer || !canvas || !snapshotRef.current) return false;
        const t = customTarget ?? latestRef.current.getTargetRect();
        setOverlayRect(t);
        setGenieActive(true);
        genieActiveRef.current = true;
        if (shell) shell.style.opacity = '0';
        canvas.style.transition = 'none';
        canvas.style.opacity = '1';
        canvas.style.visibility = 'visible';
        return drawForProgress(1 - q, t);
      },
      endDebugRender: () => {
        forceRestoreShell();
      },
      captureNow: () => runSnapshot('debug'),
    };
    window.__genieDebug = handle;
    return () => {
      if (window.__genieDebug === handle) {
        delete window.__genieDebug;
      }
    };
  }, [canvasRef, shellRef, progress, drawForProgress, forceRestoreShell, runSnapshot]);

  // Trigger helper called synchronously from the component's useLayoutEffect
  const triggerIfExpandedChanged = useCallback(
    (prevExpanded: boolean, nextExpanded: boolean): boolean => {
      if (prevExpanded === nextExpanded) return genieActiveRef.current;

      const cur = latestRef.current;
      const renderer = rendererRef.current;
      const canvas = canvasRef.current;
      const shell = shellRef.current;
      const snap = snapshotRef.current;
      const hasValidSnap =
        Boolean(snap) &&
        snap?.key === cur.snapshotKey &&
        Boolean(renderer?.hasUploadedTexture());

      const canGenie =
        cur.enabled &&
        genieAvailableRef.current &&
        Boolean(renderer?.isAvailable()) &&
        Boolean(canvas) &&
        Boolean(shell) &&
        hasValidSnap;

      if (!canGenie) {
        lastModeRef.current = 'spring';
        animControlsRef.current?.stop();
        animControlsRef.current = null;
        clearAnimTimers();
        if (genieActiveRef.current || isAnimatingRef.current) {
          forceRestoreShell();
        }
        progress.jump(nextExpanded ? 1 : 0);

        // Normal spring interactivity timing (380ms open / 300ms close)
        settleTimerRef.current = window.setTimeout(() => {
          settleTimerRef.current = null;
          setInteractiveExpanded(nextExpanded);
        }, nextExpanded ? 380 : 300);

        if (cur.enabled && genieAvailableRef.current) {
          scheduleSnapshot('missing-snap', 150);
        }
        return false;
      }

      try {
        lastModeRef.current = 'genie';
        const myAnimId = ++animIdRef.current;
        const wasAnimating = isAnimatingRef.current;

        cancelPendingSnapshot();
        clearAnimTimers();
        animControlsRef.current?.stop();
        animControlsRef.current = null;

        isAnimatingRef.current = true;
        genieActiveRef.current = true;

        // Capture peek target when opening from a peek; otherwise allow dynamic pill width tracking
        if (!wasAnimating) {
          const initialTarget = cur.getTargetRect();
          frozenTargetRef.current = nextExpanded && cur.freezeTargetOnOpen ? initialTarget : null;
          setOverlayRect(initialTarget);
          progress.jump(nextExpanded ? 0 : 1);
        } else if (!currentTargetRef.current) {
          setOverlayRect(cur.getTargetRect());
        }

        // Jump real shell immediately to final size/radius for hit-testing & mouseleave defense
        cur.onJumpShellToFinal();

        // Hide real DOM shell and show pre-drawn WebGL canvas in the exact same frame
        shell!.style.opacity = '0';
        canvas!.style.transition = 'none';
        canvas!.style.opacity = '1';
        canvas!.style.visibility = 'visible';

        const drew = drawForProgress(progress.get());
        if (!drew) {
          throw new Error('Genie initial draw returned false');
        }

        setGenieActive(true);

        // Watchdog: never leave the island invisible for more than 1200ms
        watchdogTimerRef.current = window.setTimeout(() => {
          watchdogTimerRef.current = null;
          if (shellRef.current && shellRef.current.style.opacity === '0') {
            forceRestoreShell();
            setInteractiveExpanded(latestRef.current.expanded);
          }
        }, 1200);

        // Safety upper bound on interactivity switch (700ms)
        settleTimerRef.current = window.setTimeout(() => {
          settleTimerRef.current = null;
          if (myAnimId === animIdRef.current) {
            setInteractiveExpanded(nextExpanded);
          }
        }, 700);

        const finishHandoff = () => {
          if (myAnimId !== animIdRef.current) return;
          if (watchdogTimerRef.current !== null) {
            window.clearTimeout(watchdogTimerRef.current);
            watchdogTimerRef.current = null;
          }
          if (settleTimerRef.current !== null) {
            window.clearTimeout(settleTimerRef.current);
            settleTimerRef.current = null;
          }

          if (shellRef.current) shellRef.current.style.opacity = '1';
          setInteractiveExpanded(nextExpanded);

          if (nextExpanded) {
            if (canvasRef.current) {
              canvasRef.current.style.transition = 'opacity 80ms linear';
              canvasRef.current.style.opacity = '0';
            }
            fadeTimerRef.current = window.setTimeout(() => {
              fadeTimerRef.current = null;
              if (myAnimId !== animIdRef.current) return;
              if (canvasRef.current) {
                canvasRef.current.style.transition = 'none';
                canvasRef.current.style.visibility = 'hidden';
              }
              frozenTargetRef.current = null;
              genieActiveRef.current = false;
              isAnimatingRef.current = false;
              setGenieActive(false);
            }, 90);
          } else {
            if (canvasRef.current) {
              canvasRef.current.style.transition = 'none';
              canvasRef.current.style.opacity = '0';
              canvasRef.current.style.visibility = 'hidden';
            }
            frozenTargetRef.current = null;
            genieActiveRef.current = false;
            isAnimatingRef.current = false;
            setGenieActive(false);
          }
        };

        const controls = animate(
          progress,
          nextExpanded ? 1 : 0,
          nextExpanded ? GENIE_OPEN_SPRING : closeTransition(progress.get())
        );
        animControlsRef.current = controls;

        controls.then(() => {
          if (myAnimId !== animIdRef.current) return;
          drawForProgress(nextExpanded ? 1 : 0);

          const dbg = window.__genieDebug;
          if (dbg?.holdBeforeHandoff) {
            dbg.onHandoffReady?.();
            const release = dbg.releaseHandoff;
            if (release) {
              void release.then(() => finishHandoff());
              return;
            }
          }
          finishHandoff();
        });

        return true;
      } catch (err) {
        if (isDebugLogEnabled()) {
          console.warn('[genie] fallback to spring due to error:', err);
        }
        lastModeRef.current = 'spring';
        clearAnimTimers();
        forceRestoreShell();
        progress.jump(nextExpanded ? 1 : 0);
        settleTimerRef.current = window.setTimeout(() => {
          settleTimerRef.current = null;
          setInteractiveExpanded(nextExpanded);
        }, nextExpanded ? 380 : 300);
        return false;
      }
    },
    [
      canvasRef,
      shellRef,
      progress,
      cancelPendingSnapshot,
      clearAnimTimers,
      forceRestoreShell,
      drawForProgress,
      scheduleSnapshot,
    ]
  );

  // If `enabled` becomes false while mid-animation, restore shell immediately
  useLayoutEffect(() => {
    if (!enabled && genieActiveRef.current) {
      animControlsRef.current?.stop();
      animControlsRef.current = null;
      clearAnimTimers();
      forceRestoreShell();
      setInteractiveExpanded(expanded);
    }
  }, [enabled, expanded, clearAnimTimers, forceRestoreShell]);

  const prime = useCallback(() => {
    if (!latestRef.current.enabled || isAnimatingRef.current) return;
    if (!rendererRef.current?.isAvailable()) return;
    cancelPendingSnapshot();
    void runSnapshot('prime');
  }, [cancelPendingSnapshot, runSnapshot]);

  return {
    prime,
    canvasRef,
    genieAvailable,
    genieActive,
    overlayOpacity,
    overlayRect,
    interactiveExpanded,
    triggerIfExpandedChanged,
  };
}
