import assert from 'node:assert/strict';
import test from 'node:test';
import { contrast, paletteFor } from '../src/ui/ds/palette.ts';
import { pinLook } from '../src/ui/design/pins.ts';
import * as geometry from '../src/ui/design/geometry.ts';

for (const scheme of ['light', 'dark'] as const) {
  for (const increased of [false, true]) {
    test(`design pin colours: ${scheme}, increased contrast ${increased}`, () => {
      const colors = paletteFor(scheme, increased);
      for (const kind of ['open', 'resolved'] as const) {
        const normal = pinLook(colors, kind);
        const selected = pinLook(colors, kind, true);
        assert.equal(normal.fill, kind === 'open' ? colors.tint : colors.faint);
        assert.equal(normal.ring, colors.page);
        assert.equal(selected.ring, kind === 'open' ? colors.text : colors.tint);
        assert.notEqual(selected.ring, selected.fill);
        assert.equal(contrast(normal.text, normal.fill), Math.max(...[colors.onTint, colors.page, colors.text].map(text => contrast(text, normal.fill))));
        assert.ok(contrast(normal.text, normal.fill) >= 3);
      }
      assert.deepEqual(pinLook(colors, 'draft', true), { fill: colors.page, ring: colors.tint, text: colors.tint });
    });
  }
}

test('resolved comments leave the preview but remain in the numbered thread and can be reopened', () => {
  const comment = { artboard: 'home.html', selector: 'body', bbox: { x: 1, y: 2, width: 3, height: 4 }, text: 'Note', createdAt: 1 };
  const open = { ...comment, id: 'open', status: 'open' as const };
  const resolved = { ...comment, id: 'resolved', status: 'resolved' as const };
  const thread = geometry.threadOrder([resolved, open], 'home.html');
  assert.deepEqual(thread.map(c => c.id), ['open', 'resolved']);
  assert.deepEqual(geometry.pinnedComments(thread).map(c => c.id), ['open']);
  const reopened = geometry.threadOrder([open, { ...resolved, status: 'open' }], 'home.html');
  assert.deepEqual(geometry.pinnedComments(reopened).map(c => c.id), ['open', 'resolved']);
  assert.equal(thread.length, 2);
});
