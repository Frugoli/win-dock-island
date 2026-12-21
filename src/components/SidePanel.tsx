import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { animate, motion, useMotionValue, useTransform } from 'framer-motion';
import { DisplayInfo, IslandSettings, TelemetrySnapshot, AccountCommand, CommandResult } from '../types/telemetry';
import { useIslandInteraction } from '../hooks/useIslandInteraction';
import { useLiveClock } from '../hooks/useLiveClock';
import { usePeek } from '../hooks/usePeek';
import { useGenie } from '../genie/useGenie';
import { SIDE_MARGINS } from '../genie/snapshot';
import { SideHandle } from './SideHandle';
import { ExpandedPanel } from './ExpandedPanel';

interface SidePanelProps {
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

const HANDLE_WIDTH = 40;
const HANDLE_HOVER_WIDTH = 48;
const HANDLE_HEIGHT = 124;
const HANDLE_RADIUS = 20;

const PEEK_WIDTH = 320;
const PEEK_HEIGHT = 64;
const PEEK_RADIUS = 20;

const PANEL_WIDTH = 380;
const MAX_PANEL_HEIGHT = 544; // 636px window minus 92px vertical shadow breathing room
const PANEL_HEIGHT = MAX_PANEL_HEIGHT;
const PANEL_RADIUS = 20;

const APPLE_EASE_OUT = [0.22, 1, 0.36, 1] as const;
const APPLE_EASE_IN = [0.4, 0, 1, 1] as const;

// SwiftUI-style springs (see DynamicIsland). Open: height leads, width follows with a
// slight settle. Close: width docks first, no bounce.
const spring = (visualDuration: number, bounce: number, restDelta = 0.3) => ({
  type: 'spring' as const,
  visualDuration,
  bounce,
  restDelta,
  restSpeed: 4,
});

const SIDE_OPEN_W = spring(0.4, 0.2);
const SIDE_OPEN_H = spring(0.36, 0.16);
const SIDE_CLOSE_W = spring(0.28, 0.1);
const SIDE_CLOSE_H = spring(0.32, 0.1);
// Hover breathe & peek notification
const SIDE_TACTILE = spring(0.3, 0.25);

export const SidePanel: React.FC<SidePanelProps> = React.memo(({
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

  const activePeek = usePeek(snapshot, {
    expanded,
    isHovered,
    durationMs: 3500,
  });

  const handleLayerRef = useRef<HTMLDivElement | null>(null);
  const expandedLayerRef = useRef<HTMLDivElement | null>(null);
  const overlayPeekRef = useRef<typeof activePeek>(null);

  const isPeeking = !expanded && activePeek != null;
  const isBottom = settings.sideAnchor !== 'middle-right';
  const collapsedWidth = isHovered ? HANDLE_HOVER_WIDTH : HANDLE_WIDTH;

  const targetWidth = expanded ? PANEL_WIDTH : isPeeking ? PEEK_WIDTH : collapsedWidth;
  const targetHeight = expanded ? PANEL_HEIGHT : isPeeking ? PEEK_HEIGHT : HANDLE_HEIGHT;
  const targetRadius = expanded ? PANEL_RADIUS : isPeeking ? PEEK_RADIUS : HANDLE_RADIUS;

  // Velocity-preserving MotionValues driven by directional springs.
  // Rounding width/height keeps the right edge locked and scaleY === 1.000 on every frame.
  const widthMv = useMotionValue(targetWidth);
  const heightMv = useMotionValue(targetHeight);
  const radiusMv = useMotionValue(targetRadius);
  const roundedWidth = useTransform(widthMv, (v) => Math.round(v));
  const roundedHeight = useTransform(heightMv, (v) => Math.round(v));
  const clampedRadius = useTransform(radiusMv, (v) => Math.max(20, Math.min(22, v)));

  const getExpandedShellRect = useCallback(() => {
    const rect = shellRef.current?.getBoundingClientRect();
    const right = Math.round(rect?.right ?? window.innerWidth);
    const x = right - PANEL_WIDTH;
    if (isBottom) {
      const bottom = Math.round(rect?.bottom ?? window.innerHeight - 44);
      return { x, y: bottom - PANEL_HEIGHT, w: PANEL_WIDTH, h: PANEL_HEIGHT };
    }
    const centerY = rect ? (rect.top + rect.bottom) / 2 : window.innerHeight / 2;
    return { x, y: Math.round(centerY - PANEL_HEIGHT / 2), w: PANEL_WIDTH, h: PANEL_HEIGHT };
  }, [isBottom]);

  const getTargetRect = useCallback(() => {
    const rect = shellRef.current?.getBoundingClientRect();
    const right = Math.round(rect?.right ?? window.innerWidth);
    // On the render that opens the panel `isPeeking` is already false (usePeek hides the peek
    // once expanded), so the opening reads the peek captured in the layout effect below.
    const fromPeek = expanded ? overlayPeekRef.current != null : isPeeking;
    const w = fromPeek ? PEEK_WIDTH : isHovered ? HANDLE_HOVER_WIDTH : HANDLE_WIDTH;
    const h = fromPeek ? PEEK_HEIGHT : HANDLE_HEIGHT;
    const x = right - w;
    if (isBottom) {
      const bottom = Math.round(rect?.bottom ?? window.innerHeight - 44);
      return { x, y: bottom - h, w, h };
    }
    const centerY = rect ? (rect.top + rect.bottom) / 2 : window.innerHeight / 2;
    return { x, y: Math.round(centerY - h / 2), w, h };
  }, [isBottom, expanded, isPeeking, isHovered]);

  const jumpShellToFinal = useCallback(() => {
    widthMv.jump(targetWidth);
    heightMv.jump(targetHeight);
    radiusMv.jump(targetRadius);
  }, [widthMv, heightMv, radiusMv, targetWidth, targetHeight, targetRadius]);

  const genie = useGenie({
    axis: 'right',
    enabled: (settings.openAnimation ?? 'genie') === 'genie' && !prefersReducedMotion,
    expanded,
    expandedLayerRef,
    shellRef,
    snapshotKeyBase: `side|anchor=${settings.sideAnchor}|w=${PANEL_WIDTH}|h=${PANEL_HEIGHT}`,
    getExpandedShellRect,
    getTargetRect,
    freezeTargetOnOpen: true,
    margins: SIDE_MARGINS,
    shellClassName: 'island-shell side-panel-shell',
    borderRadiusCss:
      'border-top-left-radius:20px;border-bottom-left-radius:20px;border-top-right-radius:0;border-bottom-right-radius:0;',
    onJumpShellToFinal: jumpShellToFinal,
  });

  // Interactivity follows `expanded` once the genie/spring morph has settled.
  // `inert` alone blocks hit-testing, so no inherited pointer-events class is toggled.
  const interactiveExpanded = genie.interactiveExpanded;
  useEffect(() => {
    const handleEl = handleLayerRef.current as (HTMLDivElement & { inert?: boolean }) | null;
    const expandedEl = expandedLayerRef.current as (HTMLDivElement & { inert?: boolean }) | null;
    if (handleEl) handleEl.inert = interactiveExpanded;
    if (expandedEl) expandedEl.inert = !interactiveExpanded;
  }, [interactiveExpanded]);

  const prevRef = useRef({
    width: targetWidth,
    height: targetHeight,
    radius: targetRadius,
    expanded,
    activePeek,
  });

  useLayoutEffect(() => {
    const prev = prevRef.current;
    prevRef.current = {
      width: targetWidth,
      height: targetHeight,
      radius: targetRadius,
      expanded,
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

    if (widthChanged) {
      animate(
        widthMv,
        targetWidth,
        isOpening ? SIDE_OPEN_W : isClosing ? SIDE_CLOSE_W : SIDE_TACTILE
      );
    }
    if (heightChanged) {
      animate(
        heightMv,
        targetHeight,
        isOpening ? SIDE_OPEN_H : isClosing ? SIDE_CLOSE_H : SIDE_TACTILE
      );
    }
    if (radiusChanged) {
      animate(radiusMv, targetRadius, SIDE_TACTILE);
    }
  }, [
    prefersReducedMotion,
    expanded,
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

  const alignClass = isBottom ? 'items-end pb-11' : 'items-center';
  const layerAnchorClass = isBottom ? 'bottom-0' : 'top-1/2';

  const handleOverlayRect = genie.overlayRect ?? {
    x: (typeof window !== 'undefined' ? window.innerWidth : 440) - HANDLE_WIDTH,
    y: isBottom ? (typeof window !== 'undefined' ? window.innerHeight : 636) - 44 - HANDLE_HEIGHT : Math.round(((typeof window !== 'undefined' ? window.innerHeight : 636) - HANDLE_HEIGHT) / 2),
    w: HANDLE_WIDTH,
    h: HANDLE_HEIGHT,
  };

  const handleAnimate = useMemo(
    () =>
      expanded
        ? {
            x: prefersReducedMotion ? 0 : 8,
            y: isBottom ? 0 : '-50%',
            opacity: 0,
            filter: prefersReducedMotion ? 'blur(0px)' : 'blur(4px)',
          }
        : {
            x: 0,
            y: isBottom ? 0 : '-50%',
            opacity: 1,
            filter: 'blur(0px)',
          },
    [expanded, isBottom, prefersReducedMotion]
  );

  const expandedAnimate = useMemo(
    () =>
      expanded
        ? {
            x: 0,
            y: isBottom ? 0 : '-50%',
            opacity: 1,
            scale: 1,
            filter: 'blur(0px)',
          }
        : {
            x: prefersReducedMotion ? 0 : 18,
            y: isBottom ? 0 : '-50%',
            opacity: 0,
            scale: prefersReducedMotion ? 1 : 0.97,
            filter: prefersReducedMotion ? 'blur(0px)' : 'blur(6px)',
          },
    [expanded, isBottom, prefersReducedMotion]
  );

  return (
    <div className={`w-full h-full flex justify-end pr-0 pointer-events-none ${alignClass}`}>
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
          borderTopLeftRadius: clampedRadius,
          borderBottomLeftRadius: clampedRadius,
          borderTopRightRadius: 0,
          borderBottomRightRadius: 0,
        }}
        className="island-shell side-panel-shell relative shrink-0 pointer-events-auto overflow-hidden"
      >
        {/* Collapsed handle / peek layer (first in DOM so primary button selector hits expand) */}
        <motion.div
          ref={handleLayerRef}
          initial={false}
          animate={handleAnimate}
          transition={
            genie.genieActive
              ? { duration: 0 }
              : prefersReducedMotion
                ? { duration: 0.1, y: { duration: 0 } }
                : expanded
                  ? {
                      opacity: { duration: 0.1, ease: APPLE_EASE_IN },
                      x: { duration: 0.14, ease: APPLE_EASE_IN },
                      filter: { duration: 0.12, ease: APPLE_EASE_IN },
                      y: { duration: 0 },
                    }
                  : {
                      opacity: { duration: 0.2, delay: 0.14, ease: APPLE_EASE_OUT },
                      x: { type: 'spring', visualDuration: 0.3, bounce: 0.2, delay: 0.12 },
                      filter: { duration: 0.22, delay: 0.14, ease: APPLE_EASE_OUT },
                      y: { duration: 0 },
                    }
          }
          aria-hidden={expanded}
          style={
            isPeeking
              ? {
                  width: PEEK_WIDTH,
                  height: PEEK_HEIGHT,
                  zIndex: expanded ? 1 : 2,
                  contain: 'layout style paint',
                  willChange: 'transform, opacity, filter',
                }
              : {
                  width: '100%',
                  maxWidth: HANDLE_HOVER_WIDTH,
                  height: HANDLE_HEIGHT,
                  zIndex: expanded ? 1 : 2,
                  contain: 'layout style paint',
                  willChange: 'transform, opacity, filter',
                }
          }
          className={`absolute right-0 ${layerAnchorClass} pointer-events-auto`}
        >
          <SideHandle
            snapshot={snapshot}
            peek={activePeek}
            isHovered={isHovered && !expanded}
            active={!expanded}
            onExpand={handleExpand}
          />
        </motion.div>

        {/* Expanded side panel layer (fixed 380x544, right-anchored, zero reflow) */}
        <motion.div
          ref={expandedLayerRef}
          initial={false}
          animate={expandedAnimate}
          transition={
            genie.genieActive
              ? { duration: 0 }
              : prefersReducedMotion
                ? { duration: 0.1, y: { duration: 0 } }
                : expanded
                  ? {
                      opacity: { duration: 0.2, delay: 0.05, ease: APPLE_EASE_OUT },
                      x: { type: 'spring', visualDuration: 0.44, bounce: 0.14, delay: 0.03 },
                      scale: { type: 'spring', visualDuration: 0.44, bounce: 0.14, delay: 0.03 },
                      filter: { duration: 0.26, delay: 0.03, ease: APPLE_EASE_OUT },
                      y: { duration: 0 },
                    }
                  : {
                      opacity: { duration: 0.12, ease: APPLE_EASE_IN },
                      x: { duration: 0.18, ease: APPLE_EASE_IN },
                      scale: { duration: 0.18, ease: APPLE_EASE_IN },
                      filter: { duration: 0.14, ease: APPLE_EASE_IN },
                      y: { duration: 0 },
                    }
          }
          aria-hidden={!expanded}
          data-open={expanded ? 'true' : 'false'}
          style={{
            width: PANEL_WIDTH,
            height: PANEL_HEIGHT,
            zIndex: expanded ? 2 : 1,
            transformOrigin: isBottom ? '100% 100%' : '100% 50%',
            contain: 'layout style paint',
            willChange: 'transform, opacity, filter',
          }}
          className={`absolute right-0 ${layerAnchorClass} overflow-hidden pointer-events-auto`}
        >
          <ExpandedPanel
            snapshot={snapshot}
            settings={settings}
            displays={displays}
            isDesktopApp={isDesktopApp}
            isRefreshing={isRefreshing}
            nowMs={nowMs}
            width={PANEL_WIDTH}
            height={PANEL_HEIGHT}
            compactLayout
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

      {/* Handle neck overlay drawn above canvas only while genie runs */}
      {genie.genieActive && (
        <motion.div
          aria-hidden="true"
          style={{
            position: 'fixed',
            left: handleOverlayRect.x,
            top: handleOverlayRect.y,
            width: handleOverlayRect.w,
            height: handleOverlayRect.h,
            borderTopLeftRadius: HANDLE_RADIUS,
            borderBottomLeftRadius: HANDLE_RADIUS,
            borderTopRightRadius: 0,
            borderBottomRightRadius: 0,
            zIndex: 50,
            pointerEvents: 'none',
            opacity: genie.overlayOpacity,
          }}
          className="island-shell side-panel-shell overflow-hidden"
        >
          <SideHandle
            snapshot={snapshot}
            peek={expanded ? overlayPeekRef.current : activePeek}
            isHovered={false}
            active={false}
            onExpand={handleExpand}
          />
        </motion.div>
      )}
    </div>
  );
});
