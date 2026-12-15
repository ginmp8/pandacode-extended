import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { nextZoom, pinPoint, tapToArtboard } from '../src/ui/design/geometry.ts';

const SIZE = { width: 1024, height: 2048, scale: 2 };
const SHOWN = 256;

test('changing the Android preview zoom keeps the comment draft and its artboard anchor', () => {
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  const handler = source.match(/onPress=\{\(\) => \{[^}]*setStepZoom\(nextZoom\)[^}]*\}\}/)?.[0];
  assert.ok(handler, 'the zoom button remains available');
  assert.doesNotMatch(handler, /setDraft|setText/, 'zoom is not a discard action');
  assert.match(source, /const zoom = PINCH_ZOOM \? 1 : stepZoom;/);
  assert.match(source, /const drawnWidth = shownWidth \* zoom;/);
  assert.deepEqual([nextZoom(1), nextZoom(2), nextZoom(3)], [2, 3, 1]);
  assert.match(source, /const draftPin = draft && size \? pinPoint\(\{ \.\.\.draft\.at, width: 0, height: 0 \}, size, drawnWidth, PIN_SIZE \/ 2\) : null;/);
  assert.match(source, /\{draftPin && <Pin at=\{draftPin\}/);
  const at = tapToArtboard({ x: 50, y: 100 }, SIZE, SHOWN);
  const anchor = { ...at, width: 0, height: 0 };
  assert.deepEqual(pinPoint(anchor, SIZE, SHOWN * 2), { x: 100, y: 200 });
  assert.deepEqual(pinPoint(anchor, SIZE, SHOWN * 3), { x: 150, y: 300 });
  assert.deepEqual(pinPoint(anchor, SIZE, SHOWN), { x: 50, y: 100 });
  assert.deepEqual(pinPoint(anchor, SIZE, SHOWN / 2), { x: 25, y: 50 });
});
