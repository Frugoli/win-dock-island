import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { AnimatePresence, animate, motion, useMotionValue, useTransform } from 'framer-motion';
import { DisplayInfo, IslandSettings, TelemetrySnapshot, AccountCommand, CommandResult } from '../types/telemetry';
import { useIslandInteraction } from '../hooks/useIslandInteraction';
import { useLiveClock } from '../hooks/useLiveClock';
import { usePeek } from '../hooks/usePeek';
import { useGenie } from '../genie/useGenie';
import { TOP_MARGINS } from '../genie/snapshot';
import { CollapsedPill } from './CollapsedPill';
import { ExpandedPanel } from './ExpandedPanel';
import { PeekBanner } from './PeekBanner';

interface DynamicIslandProps {
  snapshot: TelemetrySnapshot | null;
  settings: IslandSettings;
  displays: DisplayInfo[];
  isDesktopApp: boolean;
  isRefreshing: boolean;
  onRefresh: () => void;
  onUpdateSettings: (partial: Partial<IslandSettings>) => Promise<void>;
  onInstallHooks: () => Promise<{ ok: boolean; message: string }>;
  onAccountCommand: (command: AccountCommand) => Promise<CommandResult>;
}

const COLLAPSED_HEIGHT = 38;
const EXPANDED_WIDTH = 524;
const HOVER_SWELL_PX = 10;

// Notification "live activity": the pill grows into a taller banner for a few seconds.
const PEEK_WIDTH = 368;
const PEEK_HEIGHT = 56;
const PEEK_RADIUS = 28;

const APPLE_EASE_OUT = [0.22, 1, 0.36, 1] as const;
const APPLE_EASE_IN = [0.4, 0, 1, 1] as const;

/*
 * SwiftUI-style springs (response ≈ visualDuration, dampingFraction ≈ 1 - bounce).
 * Open: width leads, height follows ~40ms behind with a touch of overshoot, like the
 * iPhone Dynamic Island. Close: height tucks up first, width follows, no bounce, so the
 * island never "re-opens" while docking. All three share the same family so the
 * morph reads as one gesture instead of three independent tweens.
 */
const spring = (visualDuration: number, bounce: number, restDelta = 0.3) => ({
  type: 'spring' as const,
  visualDuration,
  bounce,
  restDelta,
  restSpeed: 4,
});

const OPEN_W = spring(0.36, 0.22);
const OPEN_H = spring(0.4, 0.2);
const OPEN_R = spring(0.32, 0, 0.05);

const CLOSE_W = spring(0.3, 0.12);
const CLOSE_H = spring(0.26, 0.1);
const CLOSE_R = spring(0.26, 0, 0.05);

// Tab height changes and hover swell
const TAB_H = spring(0.34, 0.08);
const HOVER_W = spring(0.28, 0.3);
// Peek in/out: a livelier bounce so the banner reads as an arrival, like iOS live activities.
const PEEK_IN = spring(0.42, 0.3);
const PEEK_OUT = spring(0.32, 0.12);

export const DynamicIsland: React.FC<DynamicIslandProps> = React.memo(({
  snapshot,
  settings,
  displays,
  isDesktopApp,
  isRefreshing,
  onRefresh,
  onUpdateSettings,
  onInstallHooks,
  onAccountCommand,
}) => {
  const shellRef = useRef<HTMLDivElement | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const {
    expanded,
    isHovered,
    prefersReducedMotion,
    handleExpand,
    handleCollapse,
    handleMouseEnter,
    handleMouseLeave,
  } = useIslandInteraction({
    expandOnHover: settings.expandOnHover,
    shellRef,
    lockOpen: menuOpen,
    reducedMotion: settings.openAnimation === 'instant',
  });
  const nowMs = useLiveClock(expanded);
  const activePeek = usePeek(snapshot, { expanded, isHovered, durationMs: 4500 });
  const isPeeking = !expanded && activePeek != null;
  const [expandedHeight, setExpandedHeight] = useState<number>(392);

  const collapsedLayerRef = useRef<HTMLDivElement | null>(null);
  const expandedLayerRef = useRef<HTMLDivElement | null>(null);
  // The peek on screen when the panel opened: the genie leaves from it, not from the pill.
  const overlayPeekRef = useRef<typeof activePeek>(null);

  // Running or blocked on the user: either one shows the center chip, which needs the wide pill.
  const hasActiveTask = (snapshot?.tasks ?? []).some(
    (t) => t.status === 'running' || (t.status === 'waiting' && t.blocking !== false)
  );
  const baseCollapsedWidth = hasActiveTask ? 316 : 238;
  const collapsedWidth = isPeeking
    ? PEEK_WIDTH
    : !expanded && isHovered
      ? baseCollapsedWidth + HOVER_SWELL_PX
      : baseCollapsedWidth;
  const collapsedLayerWidth = isPeeking ? PEEK_WIDTH : baseCollapsedWidth;
  const collapsedLayerHeight = isPeeking ? PEEK_HEIGHT : COLLAPSED_HEIGHT;

  // Measure the always-mounted expanded panel untransformed layout height via ResizeObserver
  useLayoutEffect(() => {
    const el = expandedLayerRef.current;
    if (!el) return;

    const updateHeight = (entry?: ResizeObserverEntry) => {
      const borderBoxH = entry?.borderBoxSize?.[0]?.blockSize;
      const next = Math.ceil(borderBoxH ?? el.offsetHeight);
      if (next > 0) {
        setExpandedHeight((prev) => (prev === next ? prev : next));
      }
    };

    updateHeight();

    if (typeof ResizeObserver === 'undefined') return;
    const ro = new ResizeObserver((entries) => updateHeight(entries[0]));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const targetWidth = expanded ? EXPANDED_WIDTH : collapsedWidth;
  const targetHeight = expanded ? expandedHeight : collapsedLayerHeight;
  const targetRadius = expanded || isPeeking ? PEEK_RADIUS : 19;

  // Velocity-preserving MotionValues driven by directional springs.
  // Rounding width/height eliminates subpixel edge shimmer and guarantees scaleY === 1.000.
  const widthMv = useMotionValue(targetWidth);
  const heightMv = useMotionValue(targetHeight);
  const radiusMv = useMotionValue(targetRadius);
  const roundedWidth = useTransform(widthMv, (v) => Math.round(v));
  const roundedHeight = useTransform(heightMv, (v) => Math.round(v));
  const clampedRadius = useTransform(radiusMv, (v) => Math.max(19, Math.min(28, v)));

  const getExpandedShellRect = useCallback(() => {
    const top = Math.round(shellRef.current?.getBoundingClientRect().top ?? 20);
    return {
      x: Math.round((window.innerWidth - EXPANDED_WIDTH) / 2),
      y: top,
      w: EXPANDED_WIDTH,
      h: expandedHeight,
    };
  }, [expandedHeight]);

  const getTargetRect = useCallback(() => {
    const top = Math.round(shellRef.current?.getBoundingClientRect().top ?? 20);
    // On the render that opens the panel `isPeeking` is already false (usePeek hides the peek
    // once expanded), so the opening reads the peek captured in the layout effect below.
    const fromPeek = expanded ? overlayPeekRef.current != null : isPeeking;
    const w = fromPeek ? PEEK_WIDTH : baseCollapsedWidth;
    const h = fromPeek ? PEEK_HEIGHT : COLLAPSED_HEIGHT;
    return {
      x: Math.round((window.innerWidth - w) / 2),
      y: top,
      w,
      h,
    };
  }, [baseCollapsedWidth, expanded, isPeeking]);

  const jumpShellToFinal = useCallback(() => {
    widthMv.jump(targetWidth);
    heightMv.jump(targetHeight);
    radiusMv.jump(targetRadius);
  }, [widthMv, heightMv, radiusMv, targetWidth, targetHeight, targetRadius]);

  const genie = useGenie({
    axis: 'top',
    enabled: (settings.openAnimation ?? 'genie') === 'genie' && !prefersReducedMotion,
    expanded,
    expandedLayerRef,
    shellRef,
    snapshotKeyBase: `top|w=${EXPANDED_WIDTH}|h=${expandedHeight}`,
    getExpandedShellRect,
    getTargetRect,
    freezeTargetOnOpen: true,
    margins: TOP_MARGINS,
    shellClassName: 'island-shell',
    borderRadiusCss: 'border-radius: 28px',
    onJumpShellToFinal: jumpShellToFinal,
  });

  // Interactivity follows `expanded` once the genie/spring morph has settled.
  // `inert` alone blocks hit-testing, so no inherited pointer-events class is toggled.
  const interactiveExpanded = genie.interactiveExpanded;
  useEffect(() => {
    const collapsedEl = collapsedLayerRef.current as (HTMLDivElement & { inert?: boolean }) | null;
    const expandedEl = expandedLayerRef.current as (HTMLDivElement & { inert?: boolean }) | null;
    if (collapsedEl) collapsedEl.inert = interactiveExpanded;
    if (expandedEl) expandedEl.inert = !interactiveExpanded;
  }, [interactiveExpanded]);

  const prevRef = useRef({
    width: targetWidth,
    height: targetHeight,
    radius: targetRadius,
    expanded,
    isPeeking,
    activePeek,
  });

  useLayoutEffect(() => {
    const prev = prevRef.current;
    prevRef.current = {
      width: targetWidth,
      height: targetHeight,
      radius: targetRadius,
      expanded,
      isPeeking,
      activePeek,
    };

    const expandedChanged = prev.expanded !== expanded;
    if (expandedChanged) {
      overlayPeekRef.current = expanded ? prev.activePeek : null;
      if (genie.triggerIfExpandedChanged(prev.expanded, expanded)) {
        return;
      }
    }

    const widthChanged = prev.width !== targetWidth;
    const heightChanged = prev.height !== targetHeight;
    const radiusChanged = prev.radius !== targetRadius;

    if (prefersReducedMotion) {
      if (widthChanged) widthMv.jump(targetWidth);
      if (heightChanged) heightMv.jump(targetHeight);
      if (radiusChanged) radiusMv.jump(targetRadius);
      return;
    }

    const isOpening = !prev.expanded && expanded;
    const isClosing = prev.expanded && !expanded;
    const peekChanged = !isOpening && !isClosing && prev.isPeeking !== isPeeking;
    const peekSpring = isPeeking ? PEEK_IN : PEEK_OUT;

    if (widthChanged) {
      animate(
        widthMv,
        targetWidth,
        isOpening ? OPEN_W : isClosing ? CLOSE_W : peekChanged ? peekSpring : HOVER_W
      );
    }
    if (heightChanged) {
      animate(
        heightMv,
        targetHeight,
        isOpening ? OPEN_H : isClosing ? CLOSE_H : peekChanged ? peekSpring : TAB_H
      );
    }
    if (radiusChanged) {
      animate(
        radiusMv,
        targetRadius,
        isOpening ? OPEN_R : peekChanged ? peekSpring : CLOSE_R
      );
    }
  }, [
    prefersReducedMotion,
    expanded,
    isPeeking,
    activePeek,
    targetWidth,
    targetHeight,
    targetRadius,
    widthMv,
    heightMv,
    radiusMv,
    genie.triggerIfExpandedChanged,
  ]);

  useEffect(() => {
    return () => {
      widthMv.stop();
      heightMv.stop();
      radiusMv.stop();
    };
  }, [widthMv, heightMv, radiusMv]);

  const overlayPeek = expanded ? overlayPeekRef.current : activePeek;
  const pillOverlayRect = genie.overlayRect ?? {
    x: Math.round(((typeof window !== 'undefined' ? window.innerWidth : 620) - baseCollapsedWidth) / 2),
    y: 20,
    w: baseCollapsedWidth,
    h: COLLAPSED_HEIGHT,
  };

  const collapsedAnimate = useMemo(
    () =>
      expanded
        ? {
            x: '-50%',
            opacity: 0,
            scale: prefersReducedMotion ? 1 : 0.9,
            y: 0,
            filter: prefersReducedMotion ? 'blur(0px)' : 'blur(4px)',
          }
        : { x: '-50%', opacity: 1, scale: 1, y: 0, filter: 'blur(0px)' },
    [expanded, prefersReducedMotion]
  );

  const expandedAnimate = useMemo(
    () =>
      expanded
        ? { x: '-50%', opacity: 1, scale: 1, y: 0, filter: 'blur(0px)' }
        : {
            x: '-50%',
            opacity: 0,
            scale: prefersReducedMotion ? 1 : 0.96,
            y: prefersReducedMotion ? 0 : -6,
            filter: prefersReducedMotion ? 'blur(0px)' : 'blur(6px)',
          },
    [expanded, prefersReducedMotion]
  );

  return (
    <div className="w-full flex justify-center pt-5 pointer-events-none">
      <motion.div
        ref={shellRef}
        data-island-hit
        data-hovered={!expanded && isHovered ? 'true' : undefined}
        data-anim={genie.genieActive ? 'genie' : undefined}
        data-motion={prefersReducedMotion ? 'instant' : undefined}
        onMouseEnter={handleMouseEnter}
        onMouseLeave={() => {
          if (expanded) genie.prime();
          handleMouseLeave();
        }}
        style={{
          width: roundedWidth,
          height: roundedHeight,
          borderRadius: clampedRadius,
        }}
        className="island-shell relative pointer-events-auto overflow-hidden"
      >
        {/* Collapsed pill layer (first in DOM so primary button selector hits expand) */}
        <motion.div
          ref={collapsedLayerRef}
          initial={false}
          animate={collapsedAnimate}
          transition={
            genie.genieActive
              ? { duration: 0 }
              : prefersReducedMotion
                ? { duration: 0.1 }
                : expanded
                  ? {
                      opacity: { duration: 0.1, ease: APPLE_EASE_IN },
                      scale: { duration: 0.16, ease: APPLE_EASE_IN },
                      filter: { duration: 0.12, ease: APPLE_EASE_IN },
                    }
                  : {
                      // fade back in as the shell reaches pill size (~60% of CLOSE_W)
                      opacity: { duration: 0.2, delay: 0.12, ease: APPLE_EASE_OUT },
                      scale: { type: 'spring', visualDuration: 0.3, bounce: 0.2, delay: 0.1 },
                      filter: { duration: 0.2, delay: 0.12, ease: APPLE_EASE_OUT },
                    }
          }
          aria-hidden={expanded}
          style={{
            width: collapsedLayerWidth,
            height: collapsedLayerHeight,
            zIndex: expanded ? 1 : 2,
            transformOrigin: '50% 50%',
            contain: 'layout style paint',
            willChange: 'transform, opacity, filter',
          }}
          className={`absolute top-0 left-1/2 pointer-events-auto`}
        >
          <AnimatePresence initial={false} mode="popLayout">
            {isPeeking && activePeek ? (
              <motion.div
                key={`peek:${activePeek.id}`}
                className="absolute inset-0"
                initial={prefersReducedMotion ? { opacity: 0 } : { opacity: 0, scale: 0.92, filter: 'blur(4px)' }}
                animate={{ opacity: 1, scale: 1, filter: 'blur(0px)' }}
                exit={prefersReducedMotion ? { opacity: 0 } : { opacity: 0, scale: 0.96, filter: 'blur(3px)' }}
                transition={{ duration: prefersReducedMotion ? 0.1 : 0.22, delay: prefersReducedMotion ? 0 : 0.06, ease: APPLE_EASE_OUT }}
              >
                <PeekBanner
                  peek={activePeek}
                  layout="top"
                  width={PEEK_WIDTH}
                  active={isPeeking}
                  onExpand={handleExpand}
                />
              </motion.div>
            ) : (
              <motion.div
                key="pill"
                className="absolute inset-0"
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                transition={{ duration: prefersReducedMotion ? 0.1 : 0.18, delay: prefersReducedMotion ? 0 : 0.08, ease: APPLE_EASE_OUT }}
              >
                <CollapsedPill
                  snapshot={snapshot}
                  width={baseCollapsedWidth}
                  active={!expanded && !isPeeking}
                  onExpand={handleExpand}
                />
              </motion.div>
            )}
          </AnimatePresence>
        </motion.div>

        {/* Expanded panel layer (always mounted to eliminate mount jank under CPU load) */}
        <motion.div
          ref={expandedLayerRef}
          data-open={expanded ? 'true' : 'false'}
          initial={false}
          animate={expandedAnimate}
          transition={
            genie.genieActive
              ? { duration: 0 }
              : prefersReducedMotion
                ? { duration: 0.1 }
                : expanded
                  ? {
                      opacity: { duration: 0.2, delay: 0.05, ease: APPLE_EASE_OUT },
                      scale: { type: 'spring', visualDuration: 0.44, bounce: 0.16, delay: 0.03 },
                      y: { type: 'spring', visualDuration: 0.44, bounce: 0.16, delay: 0.03 },
                      filter: { duration: 0.26, delay: 0.03, ease: APPLE_EASE_OUT },
                    }
                  : {
                      opacity: { duration: 0.12, ease: APPLE_EASE_IN },
                      scale: { duration: 0.2, ease: APPLE_EASE_IN },
                      y: { duration: 0.2, ease: APPLE_EASE_IN },
                      filter: { duration: 0.14, ease: APPLE_EASE_IN },
                    }
          }
          aria-hidden={!expanded}
          style={{
            zIndex: expanded ? 2 : 1,
            transformOrigin: '50% 0%',
            contain: 'layout style paint',
            willChange: 'transform, opacity, filter',
          }}
          className={`absolute top-0 left-1/2 w-[524px] pointer-events-auto`}
        >
          <ExpandedPanel
            snapshot={snapshot}
            settings={settings}
            displays={displays}
            isDesktopApp={isDesktopApp}
            isRefreshing={isRefreshing}
            nowMs={nowMs}
            isVisible={expanded}
            genieAvailable={genie.genieAvailable}
            onRefresh={onRefresh}
            onCollapse={handleCollapse}
            onUpdateSettings={onUpdateSettings}
            onInstallHooks={onInstallHooks}
            onAccountCommand={onAccountCommand}
            onMenuOpenChange={setMenuOpen}
          />
        </motion.div>
      </motion.div>

      {/* Genie WebGL2 overlay canvas (hidden when idle) */}
      <canvas
        ref={genie.canvasRef}
        data-genie-canvas="true"
        aria-hidden="true"
        style={{
          position: 'fixed',
          inset: 0,
          width: '100vw',
          height: '100vh',
          pointerEvents: 'none',
          zIndex: 40,
          visibility: 'hidden',
        }}
      />

      {/* Pill (or peek banner) neck overlay drawn above canvas only while genie runs */}
      {genie.genieActive && (
        <motion.div
          aria-hidden="true"
          style={{
            position: 'fixed',
            left: pillOverlayRect.x,
            top: pillOverlayRect.y,
            width: pillOverlayRect.w,
            height: pillOverlayRect.h,
            borderRadius: overlayPeek ? PEEK_RADIUS : 19,
            zIndex: 50,
            pointerEvents: 'none',
            opacity: genie.overlayOpacity,
          }}
          className="island-shell overflow-hidden"
        >
          {overlayPeek ? (
            <PeekBanner peek={overlayPeek} layout="top" width={pillOverlayRect.w} active={false} onExpand={handleExpand} />
          ) : (
            <CollapsedPill
              snapshot={snapshot}
              width={pillOverlayRect.w}
              active={false}
              onExpand={handleExpand}
            />
          )}
        </motion.div>
      )}
    </div>
  );
});
