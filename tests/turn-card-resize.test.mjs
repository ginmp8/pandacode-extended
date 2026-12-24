import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
import ts from 'typescript';

// Exercise the entire production module under controlled observer delivery. Browser layout,
// scroll anchoring and animation are host dependencies; the assertions concern their ordering.
const source = readFileSync(new URL('../src/turn-card.ts', import.meta.url), 'utf8');
const { outputText } = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
});

function fixture() {
  let deliverResize;
  let nextFrame = 0;
  const frames = new Map(), observers = [], observed = new Set();
  const scroll = [], animations = [];
  const document = {
    hidden: false, documentElement: { hasAttribute: name => name === 'data-ready' },
    addEventListener() {},
  };
  const transcript = {};
  class Element {}
  class ResizeObserver {
    constructor(callback) { deliverResize = callback; }
    observe(element) { observed.add(element); }
  }
  class MutationObserver {
    constructor(callback) { this.callback = callback; this.targets = new Set(); observers.push(this); }
    observe(element) { this.targets.add(element); }
    disconnect() { this.targets.clear(); }
  }
  const exports = {};
  const dependencies = {
    './dom.ts': { escape: value => value, syncCodeScrollIn() {} },
    './motion.ts': { releaseOnEnd: animation => animation },
    './streaming-markdown.ts': { MEMORY_SHED: 'memory-shed' },
    './stream-priority.ts': { onTypingStart() {}, typingRecently: () => false },
    './transcript-window.ts': { isOpeningTranscript: () => false },
    './transcript-scroll.ts': { isFollowingTranscript: () => false, preserveTranscriptPosition: target => {
      assert.equal(target, transcript);
      scroll.push('capture'); return () => scroll.push('restore');
    } },
    './turn-activity.ts': { formatDuration: String },
    './reduced-motion': { prefersReducedMotion: () => false, animateMotion: (_body, keyframes) => {
      animations.push(Array.from(keyframes, frame => frame.height));
      return { addEventListener() {}, cancel() {} };
    } },
    './turn-card.css': {},
  };
  runInNewContext(outputText, {
    exports, document, window: { addEventListener() {} }, Element, ResizeObserver, MutationObserver,
    require: path => { assert.ok(Object.hasOwn(dependencies, path), path); return dependencies[path]; },
    getComputedStyle: () => ({ fontSize: '10px', getPropertyValue: () => '0' }),
    requestAnimationFrame: callback => { const id = ++nextFrame; frames.set(id, callback); return id; },
    cancelAnimationFrame: id => frames.delete(id),
  });
  const mutations = target => {
    for (const observer of observers) if (observer.targets.has(target) || observer.targets.has(document)) {
      observer.callback([{ target }]);
    }
  };
  function mount(live = false, defer = true) {
    const attributes = new Set(), button = { hidden: true };
    const content = Object.assign(new Element(), { isConnected: true, offsetHeight: 20 });
    const reply = Object.assign(new Element(), {
      classList: { contains: name => live && name === 'is-live' },
      hasAttribute: name => attributes.has(name),
      toggleAttribute: (name, on) => on ? attributes.add(name) : attributes.delete(name),
      closest: selector => selector === '#transcript' ? transcript : null,
      querySelector: selector => selector === '.turn-card-reply-content' ? content : button,
    });
    const body = { style: {}, getAnimations: () => [] };
    Object.assign(content, { parentElement: body, closest: selector =>
      selector === '.turn-card-reply-content' ? content : selector.startsWith('.turn-card-reply') ? reply : null });
    exports.watchReplies({ querySelectorAll: () => [content] }, () => defer);
    assert.ok(observed.has(content));
    return { content, reply, button, overflow: () => attributes.has('data-overflow'), detach: () => {
      content.isConnected = false; mutations(document);
    }, text: height => { content.offsetHeight = height; mutations(content); } };
  }
  const deliver = (card, height) => deliverResize([{ target: card.content, borderBoxSize: [{ blockSize: height }] }]);
  const flush = () => { const batch = [...frames.values()]; frames.clear(); batch.forEach(callback => callback(0)); };
  return { mount, deliver, flush, frames, scroll, animations, syncClamp: card => exports.syncReplyClamp(card.content) };
}

test('reply resize writes occur outside observer delivery and restore the transcript once', () => {
  const f = fixture(), card = f.mount();
  f.deliver(card, 200);
  assert.equal(card.overflow(), false);
  assert.equal(card.button.hidden, true);
  assert.equal(f.frames.size, 1);
  f.flush();
  assert.equal(card.overflow(), true);
  assert.equal(card.button.hidden, false);
  assert.deepEqual(f.scroll, ['capture', 'restore']);
});

test('reply resize coalesces to the latest observation and cancels work for detached replies', () => {
  const f = fixture(), card = f.mount();
  f.deliver(card, 200); f.deliver(card, 20);
  assert.equal(f.frames.size, 1);
  f.flush();
  assert.equal(card.overflow(), false);
  assert.deepEqual(f.scroll, []);
  const departed = f.mount(), current = f.mount();
  f.deliver(departed, 200); f.deliver(current, 200);
  departed.detach();
  assert.equal(f.frames.size, 1, 'the remaining reply keeps its frame');
  f.flush();
  assert.equal(departed.overflow(), false);
  assert.equal(current.overflow(), true);
  const last = f.mount(); f.deliver(last, 200); last.detach();
  assert.equal(f.frames.size, 0, 'no frame is kept for the last detached reply');
  assert.equal(last.overflow(), false);
});

test('an explicit saved reply clamp supersedes an earlier deferred observation', () => {
  const f = fixture(), card = f.mount();
  f.deliver(card, 200);
  card.content.offsetHeight = 20; f.syncClamp(card);
  assert.equal(card.overflow(), false);
  f.flush();
  assert.equal(card.overflow(), false, 'the old measurement must not restore Read more');
  card.content.offsetHeight = 200; f.syncClamp(card);
  assert.equal(card.overflow(), true, 'explicit clamps still apply synchronously');
  f.deliver(card, 20); f.flush();
  assert.equal(card.overflow(), false, 'a genuinely newer observer delivery still applies');
});

test('live growth cannot regress to an earlier queued observer height', () => {
  const f = fixture(), card = f.mount(true);
  f.deliver(card, 100); f.flush();
  f.deliver(card, 120);
  card.text(160); f.flush();
  // A mutation invalidates the queued 120px observation, then layout reports 160px.
  assert.notDeepEqual(f.animations.at(-1), ['100px', '120px']);
  f.deliver(card, 160); f.flush();
  card.text(180); f.deliver(card, 180); f.flush();
  assert.deepEqual(f.animations.at(-1), ['160px', '180px']);
  f.deliver(card, 200); f.flush();
  card.text(220); f.deliver(card, 220); f.flush();  assert.deepEqual(f.animations.at(-1), ['200px', '220px'], 'a newer ordinary resize remains the growth baseline');
});
