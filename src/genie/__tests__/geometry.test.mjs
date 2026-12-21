import test from 'node:test';
import assert from 'node:assert/strict';
import { genieVertices, genieUVs, genieIndices, GENIE_TUNING } from '../geometry.ts';

const TOP_SOURCE = { x: 24, y: -4, w: 572, h: 440 };
const TOP_TARGET = { x: 191, y: 20, w: 238, h: 38 };

const SIDE_SOURCE = { x: 36, y: 24, w: 404, h: 592 };
const SIDE_TARGET_BOTTOM = { x: 400, y: 468, w: 40, h: 124 };
const SIDE_TARGET_MIDDLE = { x: 400, y: 258, w: 40, h: 124 };

function vAt(verts, cols, r, c) {
  const i = (r * (cols + 1) + c) * 2;
  return [verts[i], verts[i + 1]];
}

test('genieUVs and genieIndices produce valid buffers', () => {
  const cols = 16;
  const rows = 64;
  const uvs = genieUVs(cols, rows);
  const idx = genieIndices(cols, rows);
  const vCount = (cols + 1) * (rows + 1);

  assert.equal(uvs.length, vCount * 2);
  for (let i = 0; i < uvs.length; i++) {
    assert.ok(uvs[i] >= 0 && uvs[i] <= 1, `UV out of bounds: ${uvs[i]}`);
  }
  assert.equal(uvs[0], 0);
  assert.equal(uvs[1], 0);
  assert.equal(uvs[uvs.length - 2], 1);
  assert.equal(uvs[uvs.length - 1], 1);

  assert.equal(idx.length, cols * rows * 6);
  for (let i = 0; i < idx.length; i++) {
    assert.ok(idx[i] >= 0 && idx[i] < vCount, `Index out of bounds: ${idx[i]}`);
  }
});

test('axis=top: q=0 matches source grid and q=1 (and q>1) matches target grid', () => {
  const cols = 16;
  const rows = 64;
  const out = new Float32Array((cols + 1) * (rows + 1) * 2);

  genieVertices({ q: 0, source: TOP_SOURCE, target: TOP_TARGET, axis: 'top', cols, rows }, out);
  for (let r = 0; r <= rows; r++) {
    for (let c = 0; c <= cols; c++) {
      const [x, y] = vAt(out, cols, r, c);
      const ex = TOP_SOURCE.x + (c / cols) * TOP_SOURCE.w;
      const ey = TOP_SOURCE.y + (r / rows) * TOP_SOURCE.h;
      assert.ok(Math.abs(x - ex) <= 0.01, `q=0 x mismatch at (${r},${c}): ${x} vs ${ex}`);
      assert.ok(Math.abs(y - ey) <= 0.01, `q=0 y mismatch at (${r},${c}): ${y} vs ${ey}`);
    }
  }

  for (const q of [1, 1.25]) {
    genieVertices({ q, source: TOP_SOURCE, target: TOP_TARGET, axis: 'top', cols, rows }, out);
    for (let r = 0; r <= rows; r++) {
      for (let c = 0; c <= cols; c++) {
        const [x, y] = vAt(out, cols, r, c);
        const ex = TOP_TARGET.x + (c / cols) * TOP_TARGET.w;
        const ey = TOP_TARGET.y + (r / rows) * TOP_TARGET.h;
        assert.ok(x >= TOP_TARGET.x - 0.5 && x <= TOP_TARGET.x + TOP_TARGET.w + 0.5);
        assert.ok(y >= TOP_TARGET.y - 0.5 && y <= TOP_TARGET.y + TOP_TARGET.h + 0.5);
        assert.ok(Math.abs(x - ex) <= 0.01, `q=${q} x mismatch at (${r},${c})`);
        assert.ok(Math.abs(y - ey) <= 0.01, `q=${q} y mismatch at (${r},${c})`);
      }
    }
  }
});

test('axis=top: monotonicity, bounds, no NaN, continuity, symmetry, overshoot', () => {
  const cols = 16;
  const rows = 64;
  const count = (cols + 1) * (rows + 1) * 2;
  const curr = new Float32Array(count);
  const prev = new Float32Array(count);

  const minX = Math.min(TOP_SOURCE.x, TOP_TARGET.x) - 0.01;
  const maxX = Math.max(TOP_SOURCE.x + TOP_SOURCE.w, TOP_TARGET.x + TOP_TARGET.w) + 0.01;
  const minY = Math.min(TOP_SOURCE.y, TOP_TARGET.y) - 0.01;
  const maxY = Math.max(TOP_SOURCE.y + TOP_SOURCE.h, TOP_TARGET.y + TOP_TARGET.h) + GENIE_TUNING.overshootMaxPx + 0.01;
  const centerX = TOP_SOURCE.x + TOP_SOURCE.w / 2;

  let hasPrev = false;
  for (let step = -30; step <= 110; step++) {
    const q = step / 100;
    genieVertices({ q, source: TOP_SOURCE, target: TOP_TARGET, axis: 'top', cols, rows }, curr);

    for (let i = 0; i < count; i++) {
      assert.ok(Number.isFinite(curr[i]), `Non-finite vertex at q=${q}`);
    }

    for (let r = 0; r <= rows; r++) {
      for (let c = 0; c <= cols; c++) {
        const [x, y] = vAt(curr, cols, r, c);
        assert.ok(x >= minX && x <= maxX, `q=${q} x=${x} out of [${minX}, ${maxX}]`);
        assert.ok(y >= minY && y <= maxY, `q=${q} y=${y} out of [${minY}, ${maxY}]`);
        if (c > 0) {
          const [px] = vAt(curr, cols, r, c - 1);
          assert.ok(x >= px - 1e-6, `q=${q} left > right at r=${r}`);
        }
        if (r > 0) {
          const [, py] = vAt(curr, cols, r - 1, c);
          assert.ok(y >= py - 1e-6, `q=${q} rows crossed at c=${c}`);
        }
      }
      // Symmetry check
      for (let c = 0; c <= cols / 2; c++) {
        const [xL, yL] = vAt(curr, cols, r, c);
        const [xR, yR] = vAt(curr, cols, r, cols - c);
        assert.ok(Math.abs((xL + xR) - 2 * centerX) <= 0.01, `q=${q} x asymmetry at r=${r}, c=${c}`);
        assert.ok(Math.abs(yL - yR) <= 0.01, `q=${q} y asymmetry at r=${r}, c=${c}`);
      }
    }

    if (hasPrev && step >= -20 && step <= 100) {
      for (let i = 0; i < count; i += 2) {
        const dist = Math.hypot(curr[i] - prev[i], curr[i + 1] - prev[i + 1]);
        assert.ok(dist <= 40, `Continuity jump ${dist.toFixed(2)}px > 40px at q=${q}`);
      }
    }
    prev.set(curr);
    hasPrev = true;
  }

  // Overshoot stretches bottom edge downward and pins top edge
  genieVertices({ q: -0.2, source: TOP_SOURCE, target: TOP_TARGET, axis: 'top', cols, rows }, curr);
  const [, topY] = vAt(curr, cols, 0, 0);
  const [, botY] = vAt(curr, cols, rows, 0);
  assert.ok(Math.abs(topY - TOP_SOURCE.y) <= 0.01);
  assert.ok(botY > TOP_SOURCE.y + TOP_SOURCE.h);
  assert.ok(botY <= TOP_SOURCE.y + TOP_SOURCE.h + GENIE_TUNING.overshootMaxPx + 0.01);
});

for (const [label, target, isSymmetric] of [
  ['bottom-right', SIDE_TARGET_BOTTOM, false],
  ['middle-right', SIDE_TARGET_MIDDLE, true],
]) {
  for (const [cols, rows] of [[64, 16], [16, 64]]) {
    test(`axis=right (${label}, ${cols}x${rows}): grid, monotonicity, bounds, continuity, symmetry`, () => {
      const count = (cols + 1) * (rows + 1) * 2;
      const curr = new Float32Array(count);
      const prev = new Float32Array(count);

      genieVertices({ q: 0, source: SIDE_SOURCE, target, axis: 'right', cols, rows }, curr);
      for (let r = 0; r <= rows; r++) {
        for (let c = 0; c <= cols; c++) {
          const [x, y] = vAt(curr, cols, r, c);
          assert.ok(Math.abs(x - (SIDE_SOURCE.x + (c / cols) * SIDE_SOURCE.w)) <= 0.01);
          assert.ok(Math.abs(y - (SIDE_SOURCE.y + (r / rows) * SIDE_SOURCE.h)) <= 0.01);
        }
      }

      genieVertices({ q: 1, source: SIDE_SOURCE, target, axis: 'right', cols, rows }, curr);
      for (let r = 0; r <= rows; r++) {
        for (let c = 0; c <= cols; c++) {
          const [x, y] = vAt(curr, cols, r, c);
          assert.ok(x >= target.x - 0.5 && x <= target.x + target.w + 0.5);
          assert.ok(y >= target.y - 0.5 && y <= target.y + target.h + 0.5);
          assert.ok(Math.abs(x - (target.x + (c / cols) * target.w)) <= 0.01);
          assert.ok(Math.abs(y - (target.y + (r / rows) * target.h)) <= 0.01);
        }
      }

      const minX = Math.min(SIDE_SOURCE.x, target.x) - GENIE_TUNING.overshootMaxPx - 0.01;
      const maxX = Math.max(SIDE_SOURCE.x + SIDE_SOURCE.w, target.x + target.w) + 0.01;
      const minY = Math.min(SIDE_SOURCE.y, target.y) - 0.01;
      const maxY = Math.max(SIDE_SOURCE.y + SIDE_SOURCE.h, target.y + target.h) + 0.01;
      const centerY = SIDE_SOURCE.y + SIDE_SOURCE.h / 2;

      let hasPrev = false;
      for (let step = -30; step <= 110; step++) {
        const q = step / 100;
        genieVertices({ q, source: SIDE_SOURCE, target, axis: 'right', cols, rows }, curr);
        for (let i = 0; i < count; i++) {
          assert.ok(Number.isFinite(curr[i]), `Non-finite at q=${q}`);
        }
        for (let r = 0; r <= rows; r++) {
          for (let c = 0; c <= cols; c++) {
            const [x, y] = vAt(curr, cols, r, c);
            assert.ok(x >= minX && x <= maxX, `q=${q} x=${x} out of bounds`);
            assert.ok(y >= minY && y <= maxY, `q=${q} y=${y} out of bounds`);
            if (c > 0) {
              const [px] = vAt(curr, cols, r, c - 1);
              assert.ok(x >= px - 1e-6, `q=${q} columns crossed`);
            }
            if (r > 0) {
              const [, py] = vAt(curr, cols, r - 1, c);
              assert.ok(y >= py - 1e-6, `q=${q} top > bottom`);
            }
          }
        }
        if (isSymmetric) {
          for (let c = 0; c <= cols; c++) {
            for (let r = 0; r <= rows / 2; r++) {
              const [xT, yT] = vAt(curr, cols, r, c);
              const [xB, yB] = vAt(curr, cols, rows - r, c);
              assert.ok(Math.abs((yT + yB) - 2 * centerY) <= 0.01, `y asymmetry at q=${q}`);
              assert.ok(Math.abs(xT - xB) <= 0.01, `x asymmetry at q=${q}`);
            }
          }
        }
        if (hasPrev && step >= -20 && step <= 100) {
          for (let i = 0; i < count; i += 2) {
            const dist = Math.hypot(curr[i] - prev[i], curr[i + 1] - prev[i + 1]);
            assert.ok(dist <= 40, `Continuity jump ${dist.toFixed(2)}px > 40px at q=${q}`);
          }
        }
        prev.set(curr);
        hasPrev = true;
      }

      if (!isSymmetric) {
        genieVertices({ q: 0.5, source: SIDE_SOURCE, target, axis: 'right', cols, rows }, curr);
        const [, topAtNeck] = vAt(curr, cols, 0, cols);
        const [, botAtNeck] = vAt(curr, cols, rows, cols);
        const topDeflect = Math.abs(topAtNeck - SIDE_SOURCE.y);
        const botDeflect = Math.abs(botAtNeck - (SIDE_SOURCE.y + SIDE_SOURCE.h));
        assert.ok(topDeflect > botDeflect, 'bottom-right funnel should be asymmetric');
      }
    });
  }
}
