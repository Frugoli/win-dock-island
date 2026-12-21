import test from 'node:test';
import assert from 'node:assert/strict';
import { createCursorGate } from '../cursorGate.ts';

// A shell that can grow: `rect` is read at call time, like elementFromPoint reads live layout.
function makeIsland(rect) {
  const island = { rect };
  island.isOver = (x, y) =>
    x >= island.rect.x && x < island.rect.x + island.rect.w && y >= island.rect.y && y < island.rect.y + island.rect.h;
  return island;
}

const PILL = { x: 152, y: 20, w: 316, h: 38 };
const PEEK = { x: 126, y: 20, w: 368, h: 56 };

test('cursorGate: reaching the island from outside takes the mouse', () => {
  const gate = createCursorGate();
  const island = makeIsland(PILL);
  assert.equal(gate.sample(300, 100, island.isOver), false);
  assert.equal(gate.sample(300, 80, island.isOver), false);
  assert.equal(gate.sample(300, 40, island.isOver), true);
});

test('cursorGate: a banner that grows under a resting cursor stays click-through', () => {
  const gate = createCursorGate();
  const island = makeIsland(PILL);
  // Cursor rests just below the pill (on a browser tab).
  assert.equal(gate.sample(300, 66, island.isOver), false);
  // A notification turns the pill into the taller banner under it.
  island.rect = PEEK;
  // Small nudges inside the banner must not take the mouse.
  assert.equal(gate.sample(301, 66, island.isOver), false);
  assert.equal(gate.sample(303, 60, island.isOver), false);
  assert.equal(gate.sample(310, 40, island.isOver), false);
  // Leaving the island and coming back is a real entry.
  assert.equal(gate.sample(310, 90, island.isOver), false);
  assert.equal(gate.sample(310, 60, island.isOver), true);
});

test('cursorGate: the banner going away clears the state', () => {
  const gate = createCursorGate();
  const island = makeIsland(PILL);
  gate.sample(300, 66, island.isOver);
  island.rect = PEEK;
  assert.equal(gate.sample(301, 66, island.isOver), false);
  island.rect = PILL; // dismissed: the cursor is off the island again
  assert.equal(gate.sample(301, 67, island.isOver), false);
  assert.equal(gate.sample(301, 40, island.isOver), true);
});

test('cursorGate: no history after a reset counts as a normal entry', () => {
  const gate = createCursorGate();
  const island = makeIsland(PILL);
  gate.sample(300, 66, island.isOver);
  island.rect = PEEK;
  gate.reset();
  assert.equal(gate.sample(301, 66, island.isOver), true);
});
