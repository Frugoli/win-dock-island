/**
 * Decides, for each cursor sample of the click-through feed, whether the island may take the
 * mouse (turn click-through off).
 *
 * The island can grow under a cursor that is resting on another app: a notification turns the
 * pill into a wider, taller banner, or a task start widens the pill. The next small move would
 * then land "on the island" without the user aiming at it: their click (a browser tab, say) goes
 * to the banner, and with expand-on-hover the full panel opens over what they were doing. So a
 * cursor counts as entering only when it reaches the island from outside. If the previous sample
 * was off the island when it was taken but lies under the island now, the island grew under the
 * cursor: stay click-through until the cursor leaves the island.
 */
export interface CursorGate {
  /** Feed one cursor sample; returns true when click-through may turn off. */
  sample(x: number, y: number, isOverIsland: (x: number, y: number) => boolean): boolean;
  /** Forget the history: the cursor left the window, or real mouse events took over. */
  reset(): void;
}

export function createCursorGate(): CursorGate {
  let last: { x: number; y: number; over: boolean } | null = null;
  let grewUnder = false;

  return {
    sample(x, y, isOverIsland) {
      const over = isOverIsland(x, y);
      if (!over) {
        grewUnder = false;
      } else if (!grewUnder && last && !last.over && isOverIsland(last.x, last.y)) {
        grewUnder = true;
      }
      last = { x, y, over };
      return over && !grewUnder;
    },
    reset() {
      last = null;
      grewUnder = false;
    },
  };
}
