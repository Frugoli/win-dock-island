export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export type GenieAxis = 'top' | 'right';

export interface GenieInput {
  q: number;
  source: Rect;
  target: Rect;
  axis: GenieAxis;
  cols: number;
  rows: number;
}

/*
 * Phases over q (0 = full panel, 1 = docked in the pill):
 *  - bend:  the far edge stays put while the sides curve into a funnel whose
 *           narrow end is the pill (the "neck");
 *  - slide: the panel slides toward the neck along that funnel, which stays
 *           fixed in space, so each row narrows as it travels; rows that pass
 *           the neck are packed into the pill rect.
 * The slide eases in (suction) and lands at full speed: the time curve that
 * drives q supplies the soft landing, so the two never stack into a crawl.
 */
export const GENIE_TUNING = {
  bendStart: 0.0,
  bendEnd: 0.42,
  slideStart: 0.06,
  slideEnd: 1.0,
  /** Opening overshoot (q < 0): stretch away from the neck, as a share of the panel depth per unit of -q. */
  overshootStretch: 0.6,
  overshootMaxPx: 14,
};

function clamp(value: number, min: number, max: number): number {
  return value < min ? min : value > max ? max : value;
}

function mix(a: number, b: number, t: number): number {
  return a + (b - a) * t;
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  if (edge1 === edge0) return x >= edge1 ? 1 : 0;
  const t = clamp((x - edge0) / (edge1 - edge0), 0, 1);
  return t * t * (3 - 2 * t);
}

function smootherstep(edge0: number, edge1: number, x: number): number {
  if (edge1 <= edge0) return x >= edge1 ? 1 : 0;
  const t = clamp((x - edge0) / (edge1 - edge0), 0, 1);
  return t * t * t * (t * (t * 6 - 15) + 10);
}

/** Ease-in with a non-zero end slope (σ(0)=0, σ'(0)=0, σ(1)=1, σ'(1)=1.4). */
function suction(t: number): number {
  const x = clamp(t, 0, 1);
  return x * x * (1.6 - 0.6 * x);
}

interface SliceResult {
  depth: number;
  c0: number;
  c1: number;
}

/** Per-frame values shared by every slice. */
interface Frame {
  b: number;
  shift: number;
  top: number;
  stretch: number;
  sD0: number;
  sD1: number;
  tD1: number;
  sC0: number;
  sC1: number;
  tC0: number;
  tC1: number;
}

function makeFrame(
  q: number,
  sD0: number,
  sDLen: number,
  tD0: number,
  tDLen: number,
  sC0: number,
  sC1: number,
  tC0: number,
  tC1: number
): Frame {
  const qc = clamp(q, 0, 1);
  const sD1 = sD0 + sDLen;
  const tD1 = tD0 + tDLen;
  const sigma = suction(
    (qc - GENIE_TUNING.slideStart) / (GENIE_TUNING.slideEnd - GENIE_TUNING.slideStart)
  );
  const stretch =
    q < 0 ? Math.min(GENIE_TUNING.overshootMaxPx, -q * sDLen * GENIE_TUNING.overshootStretch) : 0;
  return {
    b: smoothstep(GENIE_TUNING.bendStart, GENIE_TUNING.bendEnd, qc),
    shift: sigma * Math.max(0, sD1 - tD1),
    top: mix(sD0, tD0, sigma),
    stretch,
    sD0,
    sD1,
    tD1,
    sC0,
    sC1,
    tC0,
    tC1,
  };
}

/**
 * Single neck-space slice solver shared by both 'top' and 'right' axes.
 * `depth` increases away from the neck edge; `cross` spans perpendicular to suction.
 * `v` is the slice's position in the source, 0 at the neck side, 1 at the far edge.
 */
function solveSlice(fr: Frame, v: number): SliceResult {
  const { b, shift, sD0, sD1, tD1, sC0, sC1, tC0, tC1 } = fr;
  const y0 = mix(sD0, sD1, v);

  if (fr.stretch > 0) {
    return { depth: y0 + fr.stretch * v, c0: sC0, c1: sC1 };
  }

  const raw = y0 - shift;
  if (raw <= tD1) {
    // Inside the neck: everything that has entered is packed between `top` and the neck end.
    const entered = tD1 - (sD0 - shift);
    const depth = entered > 1e-4 ? tD1 - ((tD1 - raw) * (tD1 - fr.top)) / entered : tD1;
    return { depth, c0: mix(sC0, tC0, b), c1: mix(sC1, tC1, b) };
  }

  // Below the neck: a funnel fixed in space, pill-wide at the neck, panel-wide at the far edge.
  const f = smootherstep(tD1, sD1, raw);
  return {
    depth: raw,
    c0: mix(sC0, mix(tC0, sC0, f), b),
    c1: mix(sC1, mix(tC1, sC1, f), b),
  };
}

/**
 * Fills `out` with (x, y) CSS-pixel vertex positions in row-major order.
 * Both axes share `solveSlice` via a coordinate swap into neck space.
 */
export function genieVertices(input: GenieInput, out: Float32Array): void {
  const { q, source: S, target: T, axis, cols, rows } = input;
  const stride = cols + 1;

  if (axis === 'top') {
    const fr = makeFrame(q, S.y, S.h, T.y, T.h, S.x, S.x + S.w, T.x, T.x + T.w);
    for (let r = 0; r <= rows; r++) {
      const sl = solveSlice(fr, r / rows);
      const rowOffset = r * stride;
      for (let c = 0; c <= cols; c++) {
        const u = c / cols;
        const idx = (rowOffset + c) * 2;
        out[idx] = mix(sl.c0, sl.c1, u);
        out[idx + 1] = sl.depth;
      }
    }
    return;
  }

  // axis === 'right': neck is the right edge; depth runs leftward (-x), cross runs vertically (y)
  const fr = makeFrame(
    q,
    -(S.x + S.w),
    S.w,
    -(T.x + T.w),
    T.w,
    S.y,
    S.y + S.h,
    T.y,
    T.y + T.h
  );
  for (let c = 0; c <= cols; c++) {
    const sl = solveSlice(fr, 1 - c / cols);
    const x = -sl.depth;
    for (let r = 0; r <= rows; r++) {
      const v = r / rows;
      const idx = (r * stride + c) * 2;
      out[idx] = x;
      out[idx + 1] = mix(sl.c0, sl.c1, v);
    }
  }
}

export function genieUVs(cols: number, rows: number): Float32Array {
  const out = new Float32Array((cols + 1) * (rows + 1) * 2);
  let i = 0;
  for (let r = 0; r <= rows; r++) {
    const v = r / rows;
    for (let c = 0; c <= cols; c++) {
      out[i++] = c / cols;
      out[i++] = v;
    }
  }
  return out;
}

export function genieIndices(cols: number, rows: number): Uint16Array {
  const out = new Uint16Array(cols * rows * 6);
  const stride = cols + 1;
  let i = 0;
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < cols; c++) {
      const a = r * stride + c;
      const b = a + 1;
      const d = a + stride;
      const e = d + 1;
      out[i++] = a;
      out[i++] = d;
      out[i++] = b;
      out[i++] = b;
      out[i++] = d;
      out[i++] = e;
    }
  }
  return out;
}
