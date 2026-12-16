/// <reference types="node" />
import assert from 'node:assert/strict';
import test from 'node:test';
import { readFileSync } from 'node:fs';
import type { DesignComment } from '../src/connect/api/design.ts';
import type { Method } from '../src/connect/rpc.ts';
import type { DemoHost } from '../src/demo-host.ts';
import type { ConnectState } from '../src/store/index.ts';
import { androidPreviewHeight, artboardSubtitle, artboardTitle, commentLimit, commentNumbers, nextZoom, pinPoint, pinScrollOffset, previewAspect, rememberAspect, rememberedAspect, tapToArtboard, threadOrder, whereLabel, ZOOM_STEPS } from '../src/ui/design/geometry.ts';

const NOW = new Date(2026, 10, 9, 14, 0).getTime();
// A 1024×2048 PNG rendered at 2 pixels per CSS pixel (a 512×1024 artboard), shown 256 points wide.
const SIZE = { width: 1024, height: 2048, scale: 2 };
const SHOWN = 256;

const comment = (extra: Partial<DesignComment> = {}): DesignComment => ({
  id: 'c', artboard: 'home.html', selector: 'body', bbox: { x: 92, y: 192, width: 16, height: 16 }, text: 'Hi', status: 'open', createdAt: 0, ...extra,
});

test('a tap maps to the artboard’s CSS pixels and stays on it', () => {
  assert.deepEqual(tapToArtboard({ x: 50, y: 100 }, SIZE, SHOWN), { x: 100, y: 200 });
  assert.deepEqual(tapToArtboard({ x: 0, y: 0 }, SIZE, SHOWN), { x: 0, y: 0 });
  assert.deepEqual(tapToArtboard({ x: -5, y: 9999 }, SIZE, SHOWN), { x: 0, y: 1024 });
  assert.deepEqual(tapToArtboard({ x: 300, y: 10 }, SIZE, SHOWN), { x: 512, y: 20 });
  // Zoomed to twice the width, the same spot on the artboard is twice as far in.
  assert.deepEqual(tapToArtboard({ x: 100, y: 200 }, SIZE, SHOWN * 2), { x: 100, y: 200 });
  for (const bad of [0, -1, NaN]) assert.deepEqual(tapToArtboard({ x: 5, y: 5 }, SIZE, bad), { x: 0, y: 0 });
  assert.deepEqual(tapToArtboard({ x: 5, y: 5 }, { ...SIZE, scale: 0 }, SHOWN), { x: 0, y: 0 });
});

test('a comment’s pin sits at its box’s centre, and only on the shown preview', () => {
  assert.deepEqual(pinPoint(comment().bbox, SIZE, SHOWN), { x: 50, y: 100 });
  assert.deepEqual(pinPoint(comment().bbox, SIZE, SHOWN * 2), { x: 100, y: 200 });
  // The preview only shows the top of a tall artboard.
  assert.equal(pinPoint({ x: 10, y: 5000, width: 10, height: 10 }, SIZE, SHOWN), null);
  assert.equal(pinPoint({ x: -50, y: 10, width: 10, height: 10 }, SIZE, SHOWN), null);
  assert.equal(pinPoint(comment().bbox, SIZE, 0), null);
  // A tap round-trips to the same pin.
  const at = tapToArtboard({ x: 80, y: 40 }, SIZE, SHOWN);
  assert.deepEqual(pinPoint({ x: at.x, y: at.y, width: 0, height: 0 }, SIZE, SHOWN), { x: 80, y: 40 });
});

test('the thread lists one artboard, open first then oldest, numbered', () => {
  const list = [
    comment({ id: 'r', status: 'resolved', createdAt: 1 }),
    comment({ id: 'b', createdAt: 3 }),
    comment({ id: 'x', artboard: 'about.html', createdAt: 0 }),
    comment({ id: 'a', createdAt: 2 }),
  ];
  const before = JSON.stringify(list);
  assert.deepEqual(threadOrder(list, 'home.html').map(c => [c.id, c.number]), [['a', 3], ['b', 4], ['r', 2]]);
  assert.deepEqual([...commentNumbers(list)], [['x', 1], ['r', 2], ['a', 3], ['b', 4]]);
  const reopened = list.map(c => ({ ...c, status: 'open' as const }));
  assert.deepEqual([...commentNumbers(reopened)], [...commentNumbers(list)]);
  assert.equal(JSON.stringify(list), before, 'threadOrder leaves its input alone');
  assert.deepEqual(threadOrder(list, 'none.html'), []);
});

test('sparse host indexes remain authoritative in a filtered list', () => {
  const list = [comment({ id: 'newest', createdAt: 9, index: 99 }), comment({ id: 'earlier', createdAt: 1, index: 89 })];
  assert.deepEqual([...commentNumbers(list)], [['earlier', 90], ['newest', 100]]);
});

test('fallback numbers do not collide with indexed comments', () => {
  const list = [comment({ id: 'n', createdAt: 1 }), comment({ id: 'i', createdAt: 5, index: 1 })];
  assert.deepEqual([...commentNumbers(list)], [['i', 2], ['n', 3]]);
  assert.deepEqual([...commentNumbers([list[0], { ...list[1], index: 4 }])], [['i', 5], ['n', 2]]);
  assert.deepEqual([...commentNumbers([comment({ id: 'a', createdAt: 1, index: 1 }), comment({ id: 'b', createdAt: 2, index: 1 })])], [['a', 2], ['b', 3]]);
});

test('invalid host indexes fall back and ties do not depend on response order', () => {
  const list = [comment({ id: 'b', index: -1 }), comment({ id: 'a', index: NaN }), comment({ id: 'c', index: 1.5 })];
  assert.deepEqual([...commentNumbers(list)], [['a', 1], ['b', 2], ['c', 3]]);
  assert.deepEqual([...commentNumbers([...list].reverse())], [...commentNumbers(list)]);
});

test('titles, subtitles and where a pin is read plainly', () => {
  assert.equal(artboardTitle('home.html'), 'home');
  assert.equal(artboardTitle('home.html.bak'), 'home.html.bak');
  assert.equal(artboardSubtitle(2, NOW - 2 * 60_000, NOW), 'Edited 2 min ago · 2 open');
  assert.equal(artboardSubtitle(0, NOW - 3 * 3_600_000, NOW), 'Edited 3 h ago');
  assert.equal(artboardSubtitle(0, NOW - 10_000, NOW), 'Edited just now');
  // Hosts that don't send editedAt (their `modified` is a revision, not a time) show the open count alone.
  assert.equal(artboardSubtitle(1, undefined, NOW), '1 open');
  assert.equal(artboardSubtitle(0, undefined, NOW), 'No open comments');
  assert.equal(artboardSubtitle(0, Number.NaN, NOW), 'No open comments');
  assert.equal(whereLabel(comment()), 'x 100, y 200');
  assert.equal(whereLabel(comment({ selector: 'header > button' })), 'header > button · x 100, y 200');
});

test('the demo answers every design method', async () => {
  const { demoCall } = await import('../src/demo-host.ts');
  const task = { sessionId: 's1', title: 't', status: 'idle', projectId: 'app', projectName: 'app', provider: 'claude', model: 'default', effort: null, mode: 'ask', pinned: false, updatedAt: 0, lastPromptAt: null };
  let state = {
    devices: [{ id: 'studio', name: 'Mac Studio', platform: 'macos', publicKey: 'k', host: true, online: true, lastSeen: 0 }],
    tasks: { studio: { tasks: [task], projects: [{ id: 'app', name: 'app', repo: null }], loadedAt: 0 } },
    messages: {}, live: {}, outdated: {}, sent: {}, bots: {},
  } as unknown as ConnectState;
  const host: DemoHost = { get: () => state, set: update => { state = { ...state, ...update(state) }; }, later: () => undefined, now: () => NOW };
  const call = (method: string, params: object = {}) => demoCall(host, 'studio', method as Method, params) as Promise<any>;
  const at = { projectId: 'app' };

  const list = await call('design.list', at);
  assert.deepEqual(list.artboards.map((a: { name: string }) => a.name), ['home.html', 'settings.html']);
  assert.equal(list.open['home.html'], 2);
  assert.equal(list.preview, true);
  await assert.rejects(call('design.list', {}), /Choose a project/);
  await assert.rejects(call('design.list', { projectId: 'gone' }), /no longer exists/);

  assert.match((await call('design.read', { sessionId: 's1', name: 'home' })).text, /<title>Home/);
  await assert.rejects(call('design.read', { ...at, name: 'nope' }), /No artboard named nope.html/);
  const page = await call('design.preview', { ...at, name: 'home.html' });
  assert.equal(page.mime, 'image/svg+xml');
  assert.ok(page.done && page.total === page.data.length && page.scale === 1);

  const { comment: made } = await call('design.comment', { ...at, artboard: 'home', x: 40, y: 50, text: '  Bigger  ' });
  assert.deepEqual([made.artboard, made.text, made.status, made.bbox.x + made.bbox.width / 2], ['home.html', 'Bigger', 'open', 40]);
  await assert.rejects(call('design.comment', { ...at, artboard: 'home', x: 1, y: 1, text: ' ' }), /Write a comment/);
  await assert.rejects(call('design.comment', { ...at, artboard: 'home', x: 1, y: 1, text: '界'.repeat(1334) }), /2 bytes over/);
  const home = (await call('design.comments', { ...at, artboard: 'home.html' })).comments;
  assert.ok(home.some((c: DesignComment) => c.id === made.id) && home.every((c: DesignComment) => c.artboard === 'home.html'));
  const all = (await call('design.comments', at)).comments as DesignComment[];
  assert.deepEqual(all.map(c => c.index), all.map((_, i) => i));
  assert.deepEqual(home.map((c: DesignComment) => c.index), all.filter(c => c.artboard === 'home.html').map(c => c.index));

  assert.equal((await call('design.resolve', { ...at, commentId: made.id })).comment.status, 'resolved');
  assert.equal((await call('design.list', at)).open['home.html'], 2);
  assert.equal((await call('design.resolve', { ...at, commentId: made.id, status: 'open' })).comment.status, 'open');
  await assert.rejects(call('design.resolve', { ...at, commentId: 'gone' }), /no longer exists/);
});

test('the preview reserves its final shape before the image loads', () => {
  assert.equal(previewAspect({ width: 1024, height: 2048 }, { width: 390, height: 640 }, 3), 2);
  assert.equal(previewAspect(null, { width: 1280, height: 720 }, 3), 720 / 1280);
  assert.equal(previewAspect(null, { width: 1280 }, 3), 3);
  assert.equal(previewAspect(undefined, undefined, undefined), 1);
  assert.equal(previewAspect({ width: 0, height: 10 }, { width: NaN, height: 1 }, -1), 1);
  const here = { device: 'dev', projectId: 'p', sessionId: 's' };
  rememberAspect(here, 'home.html', 1.5);
  rememberAspect(here, 'bad.html', NaN);
  assert.equal(rememberedAspect(here, 'home.html'), 1.5);
  assert.equal(rememberedAspect(here, 'bad.html'), undefined);
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  assert.match(source, /const aspectScope = \{ device, \.\.\.t \};/);
  assert.match(source, /previewAspect\(loadedPixels, activePreview, rememberedAspect\(aspectScope, aspectBoard\)\) \* shownWidth/);
  assert.match(source, /rememberAspect\(aspectScope, aspectBoard, e\.source\.height \/ e\.source\.width\)/);
});

test('same-named boards in other projects, checkouts or computers keep their own shape', () => {
  rememberAspect({ device: 'dev', projectId: 'alpha' }, 'home.html', 2);
  rememberAspect({ device: 'dev', projectId: 'beta' }, 'home.html', 0.5);
  assert.equal(rememberedAspect({ device: 'dev', projectId: 'alpha' }, 'home.html'), 2);
  assert.equal(rememberedAspect({ device: 'dev', projectId: 'beta' }, 'home.html'), 0.5);
  assert.equal(rememberedAspect({ device: 'dev', projectId: 'gamma' }, 'home.html'), undefined);
  assert.equal(rememberedAspect({ device: 'dev', projectId: 'alpha', sessionId: 'task' }, 'home.html'), undefined);
  assert.equal(rememberedAspect({ device: 'other', projectId: 'alpha' }, 'home.html'), undefined);
  // A slash can't splice one place's key into another's.
  rememberAspect({ device: 'dev', projectId: 'a/b' }, 'home.html', 3);
  assert.equal(rememberedAspect({ device: 'dev', projectId: 'a' }, 'b/home.html'), undefined);
});

test('Android zoom cycles 1×, 2×, 3× and taps still land on the same artboard spot', () => {
  assert.deepEqual([nextZoom(1), nextZoom(2), nextZoom(3), nextZoom(7)], [2, 3, 1, 1]);
  for (const step of ZOOM_STEPS) assert.deepEqual(tapToArtboard({ x: 50 * step, y: 100 * step }, SIZE, SHOWN * step), { x: 100, y: 200 });
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  assert.match(source, /const zoom = PINCH_ZOOM \? 1 : stepZoom;/);
  assert.match(source, /setStepZoom\(nextZoom\)/);
  assert.doesNotMatch(source, /TOGGLE_ZOOM/);
});

test('Android preview height is bounded by the fitted image and half the window', () => {
  assert.equal(androidPreviewHeight(200, 800), 200, 'a short board fits at 1×');
  assert.equal(androidPreviewHeight(600, 800), 400, 'a tall board scrolls inside the preview');
  assert.equal(androidPreviewHeight(600, 400), 200, 'landscape leaves room for the zoom control');
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  assert.match(source, /androidPreviewHeight\(shownHeight, windowHeight\)/, 'only the fitted height determines the viewport, even at 3×');
  assert.match(source, /scrollEnabled=\{drawnHeight > viewportHeight\}/);
});

test('remembered board shapes are bounded and recent entries survive', () => {
  const scope = { device: 'bounded' };
  for (let i = 0; i < 200; i++) rememberAspect(scope, String(i), 2);
  rememberAspect(scope, '0', 3);
  rememberAspect(scope, '200', 4);
  assert.equal(rememberedAspect(scope, '0'), 3);
  assert.equal(rememberedAspect(scope, '1'), undefined);
  assert.equal(rememberedAspect(scope, '200'), 4);
});

test('comment limit counts trimmed UTF-8 bytes and reports the remaining budget', () => {
  assert.equal(commentLimit('  ' + 'a'.repeat(4000) + '  ').remaining, 0);
  assert.equal(commentLimit('a'.repeat(4001)).over, true);
  assert.equal(commentLimit('界'.repeat(1333)).remaining, 1);
  assert.equal(commentLimit('界'.repeat(1334)).over, true);
  assert.equal(commentLimit('😀'.repeat(1000)).remaining, 0);
  assert.equal(commentLimit('😀'.repeat(1001)).remaining, -4);
  assert.equal(commentLimit('a'.repeat(3599)).hint, undefined);
  assert.equal(commentLimit('a'.repeat(3600)).hint, '400 bytes left');
  assert.equal(commentLimit('a'.repeat(3999)).hint, '1 byte left');
  assert.match(commentLimit('a'.repeat(4001)).hint ?? '', /^1 byte over/);
});

test('overlapping pins group by their drawn point and open groups draw above resolved groups', async () => {
  const { groupPins, pinGroupLabel } = await import('../src/ui/design/geometry.ts');
  const list = threadOrder([
    comment({ id: 'open', index: 89 }),
    comment({ id: 'resolved', index: 99, status: 'resolved' }),
    comment({ id: 'resolved-alone', status: 'resolved', bbox: { x: 200, y: 200, width: 16, height: 16 } }),
    comment({ id: 'outside', bbox: { x: 600, y: 600, width: 16, height: 16 } }),
  ], 'home.html');
  const groups = groupPins(list, c => pinPoint(c.bbox, SIZE, SHOWN), 'resolved', 44);
  assert.deepEqual(groups.map(g => g.comments.map(c => c.id)), [['resolved-alone'], ['open', 'resolved']]);
  assert.equal(groups[0].kind, 'resolved');
  assert.equal(groups[1].kind, 'open');
  assert.equal(groups[1].selected, true);
  assert.equal(pinGroupLabel(groups[1].comments), '2 comments: 90, 100');
  assert.deepEqual(groupPins(list.filter(c => c.status === 'open'), c => pinPoint(c.bbox, SIZE, SHOWN), null, 44)
    .map(g => g.comments.map(c => c.id)), [['open']]);
});

test('nearby pins cluster at the fitted preview size and separate when zoomed', async () => {
  const { groupPins } = await import('../src/ui/design/geometry.ts');
  const list = threadOrder([
    comment({ id: 'first', index: 4 }),
    comment({ id: 'second', index: 7, bbox: { x: 172, y: 272, width: 16, height: 16 } }),
  ], 'home.html');
  const members = (width: number, pinch = 1) =>
    groupPins(list, c => pinPoint(c.bbox, SIZE, width), null, 44, pinch).map(g => g.comments.map(c => c.number));

  assert.deepEqual(members(SHOWN), [[5, 8]], 'their 44-point tap areas overlap on the fitted preview');
  assert.deepEqual(members(SHOWN * 1.1), [[5], [8]], '44 points of separation is enough');
  assert.deepEqual(members(SHOWN * 2), [[5], [8]], 'Android draws a wider preview');
  assert.deepEqual(members(SHOWN, 2), [[5], [8]], 'iOS scales the drawn preview');
});

test('a cluster names its count and comment numbers and uses a distinct count badge', async () => {
  const { pinGroupLabel } = await import('../src/ui/design/geometry.ts');
  const members = threadOrder([comment({ id: 'one', index: 0 }), comment({ id: 'three', index: 2 })], 'home.html');
  assert.equal(pinGroupLabel(members), '2 comments: 1, 3');
  assert.equal(pinGroupLabel(members.slice(0, 1)), 'Comment 1: Hi', 'single pins keep their comment label');
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  assert.match(source, /grouped && styles\.clusterPin/, 'clusters have their own badge shape');
  assert.match(source, /\{grouped \? `\$\{number\}\+` : number\}/, 'a count never reads as a single comment number');
});

test('a chain of overlapping tap areas has a stable anchor and member order', async () => {
  const { groupPins, pinGroupLabel } = await import('../src/ui/design/geometry.ts');
  const list = threadOrder([
    comment({ id: 'first', index: 4, status: 'resolved' }),
    comment({ id: 'last', index: 7, bbox: { x: 252, y: 192, width: 16, height: 16 } }),
    comment({ id: 'bridge', index: 9, bbox: { x: 172, y: 192, width: 16, height: 16 } }),
  ], 'home.html');
  const points = (c: DesignComment) => pinPoint(c.bbox, SIZE, SHOWN);
  const groups = groupPins(list, points, null, 44);
  assert.equal(groups.length, 1);
  assert.deepEqual(groups[0].at, { x: 50, y: 100 });
  assert.equal(pinGroupLabel(groups[0].comments), '3 comments: 5, 8, 10');
  assert.deepEqual(groupPins([...list].reverse(), points, 'last', 44), [{ ...groups[0], selected: true }]);
});

test('selecting a comment centres its pin in the preview, kept inside the content', () => {
  const view = { width: 300, height: 600 };
  // Unzoomed and fitting: nothing to scroll.
  assert.deepEqual(pinScrollOffset({ x: 280, y: 590 }, 1, view, view), { x: 0, y: 0 });
  // Pinch-zoomed 2×: the pin's zoomed spot is centred.
  assert.deepEqual(pinScrollOffset({ x: 200, y: 400 }, 2, view, view), { x: 250, y: 500 });
  // Near the edges the offset stops at the content's bounds.
  assert.deepEqual(pinScrollOffset({ x: 10, y: 10 }, 2, view, view), { x: 0, y: 0 });
  assert.deepEqual(pinScrollOffset({ x: 299, y: 599 }, 2, view, view), { x: 300, y: 600 });
  // Android's toggle draws larger content inside the same viewport; its two scroll axes use these offsets.
  assert.deepEqual(pinScrollOffset({ x: 500, y: 900 }, 1, { width: 300, height: 400 }, { width: 600, height: 1200 }), { x: 300, y: 700 });
  for (const bad of [0, NaN, Infinity]) assert.deepEqual(pinScrollOffset({ x: 200, y: 400 }, bad, view, view), { x: 0, y: 0 });
});

test('preview pins and the group picker select existing comments without opening a draft', () => {
  const source = readFileSync(new URL('../src/app/design.tsx', import.meta.url), 'utf8');
  assert.match(source, /<\/Pressable>\s*\{pinOrder\.map/);
  assert.match(source, /groupPins\(pinnedComments\(thread\), pinAt, selected, PIN_TARGET, pinchZoom\)/);
  assert.match(source, /closePinPicker\(\); selectFromPin\(c\);/);
  assert.match(source, /onPress=\{\(\) => select\(c\)\}/);
});
