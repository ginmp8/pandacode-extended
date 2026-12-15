import test from 'node:test';
import assert from 'node:assert/strict';
import { pinPoint } from '../src/ui/design/geometry.ts';
const size = { width: 200, height: 100, scale: 2 };
const point = (x: number, y: number) => ({ x, y, width: 0, height: 0 });
test('edge pins keep the full disc inside the preview', () => {
  assert.deepEqual(pinPoint(point(0, 0), size, 100, 11), { x: 11, y: 11 });
  assert.deepEqual(pinPoint(point(100, 50), size, 100, 11), { x: 89, y: 39 });
});
test('tiny previews centre the pin rather than invert bounds', () => {
  assert.deepEqual(pinPoint(point(0, 0), size, 8, 11), { x: 4, y: 2 });
});
test('older hosts keep the centre anchor, and off-preview boxes remain absent', () => {
  assert.deepEqual(pinPoint({ x: 20, y: 10, width: 20, height: 10 }, size, 100, 11), { x: 30, y: 15 });
  assert.deepEqual(pinPoint(point(0, 0), size, 100), { x: 0, y: 0 });
  assert.equal(pinPoint(point(101, 50), size, 100, 11), null);
  assert.equal(pinPoint(point(0, 51), size, 100, 11), null);
  assert.equal(pinPoint(point(NaN, 0), size, 100, 11), null);
});
test('zoom preserves the CSS anchor except for the edge inset', () => {
  assert.deepEqual(pinPoint(point(20, 20), size, 200, 11), { x: 40, y: 40 });
});
