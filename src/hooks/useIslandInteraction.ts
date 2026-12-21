import { RefObject, useCallback, useEffect, useRef, useState } from 'react';

export interface IslandInteractionOptions {
  expandOnHover: boolean;
  hoverOpenDelayMs?: number;
  hoverCloseDelayMs?: number;
  shellRef?: RefObject<HTMLElement | null>;
  lockOpen?: boolean;
  /**
   * The island's own "Sem animação" choice. The OS `prefers-reduced-motion` flag is not
   * used: WebView2 raises it whenever Windows "Animation effects" is off, a setting many
   * people turn off for speed, and it made the island jump between states with no motion.
   */
  reducedMotion?: boolean;
}

/**
 * Shared hover, click-through, and Escape-to-collapse interaction state
 * used by both Top Island (`DynamicIsland`) and Side Panel (`SidePanel`).
 */
export function useIslandInteraction({
  expandOnHover,
  hoverOpenDelayMs = 170,
  hoverCloseDelayMs = 280,
  shellRef,
  lockOpen = false,
  reducedMotion = false,
}: IslandInteractionOptions) {
  const [expanded, setExpanded] = useState(false);
  const [isHovered, setIsHovered] = useState(false);
  const prefersReducedMotion = reducedMotion;

  const hoverCloseTimer = useRef<number | null>(null);
  const hoverOpenTimer = useRef<number | null>(null);
  const lastPointerRef = useRef<{ x: number; y: number } | null>(null);
  const lockOpenRef = useRef(lockOpen);
  lockOpenRef.current = lockOpen;

  useEffect(() => {
    if (typeof window === 'undefined') return;
    const onPointerMove = (e: PointerEvent) => {
      lastPointerRef.current = { x: e.clientX, y: e.clientY };
    };
    const onDocumentLeave = () => {
      lastPointerRef.current = null;
    };
    window.addEventListener('pointermove', onPointerMove, { passive: true });
    document.documentElement.addEventListener('mouseleave', onDocumentLeave);
    return () => {
      window.removeEventListener('pointermove', onPointerMove);
      document.documentElement.removeEventListener('mouseleave', onDocumentLeave);
    };
  }, []);

  const isPointerInsideShell = useCallback(() => {
    const el = shellRef?.current;
    const pos = lastPointerRef.current;
    if (!el || !pos) return false;
    const rect = el.getBoundingClientRect();
    return (
      pos.x >= rect.left &&
      pos.x <= rect.right &&
      pos.y >= rect.top &&
      pos.y <= rect.bottom
    );
  }, [shellRef]);

  const clearTimers = useCallback(() => {
    if (hoverCloseTimer.current) {
      window.clearTimeout(hoverCloseTimer.current);
      hoverCloseTimer.current = null;
    }
    if (hoverOpenTimer.current) {
      window.clearTimeout(hoverOpenTimer.current);
      hoverOpenTimer.current = null;
    }
  }, []);

  useEffect(() => clearTimers, [clearTimers]);

  const handleCollapse = useCallback(() => {
    clearTimers();
    setExpanded(false);
  }, [clearTimers]);

  const handleExpand = useCallback(() => {
    clearTimers();
    setExpanded(true);
  }, [clearTimers]);

  const handleMouseEnter = useCallback(() => {
    setIsHovered(true);
    clearTimers();
    window.islandAPI?.setIgnoreMouseEvents(false);
    if (expandOnHover && !expanded) {
      hoverOpenTimer.current = window.setTimeout(() => {
        setExpanded(true);
      }, hoverOpenDelayMs);
    }
  }, [clearTimers, expandOnHover, expanded, hoverOpenDelayMs]);

  const handleMouseLeave = useCallback(() => {
    setIsHovered(false);
    clearTimers();
    window.islandAPI?.setIgnoreMouseEvents(true);
    if (expanded && !lockOpenRef.current) {
      hoverCloseTimer.current = window.setTimeout(() => {
        hoverCloseTimer.current = null;
        if (lockOpenRef.current || isPointerInsideShell()) {
          setIsHovered(true);
          window.islandAPI?.setIgnoreMouseEvents(false);
          return;
        }
        setExpanded(false);
      }, hoverCloseDelayMs);
    }
  }, [clearTimers, expanded, hoverCloseDelayMs, isPointerInsideShell]);

  useEffect(() => {
    if (!expanded) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !lockOpenRef.current) {
        handleCollapse();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [expanded, handleCollapse]);

  return {
    expanded,
    isHovered,
    prefersReducedMotion,
    clearTimers,
    handleExpand,
    handleCollapse,
    handleMouseEnter,
    handleMouseLeave,
  };
}
