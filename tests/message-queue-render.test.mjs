import test from 'node:test';
import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
const hooks = registerHooks({ resolve(specifier, context, next) {
  if (context.parentURL?.endsWith('/src/message-queue.ts')) {
    if (specifier === './dom') return next(new URL('../src/dom.ts', import.meta.url).href, context);
    if (specifier === './app-mentions') return { url: 'data:text/javascript,export const unattendedMarks = () => undefined;', shortCircuit: true };
  }
  return next(specifier, context);
} });
test.after(() => hooks.deregister());

// Registering browser interactions only needs an event target; rendering is pure markup.
globalThis.document = new EventTarget();
const { queuePanel } = await import('../src/message-queue.ts');
delete globalThis.document;

const entry = { id: 'q1', sessionId: 's1', position: 0, text: 'Follow up', attachments: [], createdAt: 0, updatedAt: 0 };
const view = overrides => ({ entries: [entry], hold: 'failed', running: false, steerable: false, sendable: false, resumable: true, editingId: null, busy: false, steering: new Set(), ...overrides });

test('an offline non-bot queue retains explicit Resume without offering Send now', () => {
  const html = queuePanel(view());
  assert.match(html, /data-action="queue-resume"/);
  assert.doesNotMatch(html, /data-action="queue-send-now"/);
});

test('native bot queues do not offer window-side Resume or Send now', () => {
  const html = queuePanel(view({ resumable: false }));
  assert.doesNotMatch(html, /data-action="queue-resume"|data-action="queue-send-now"/);
});

test('a regular online queue still offers Resume and Send now', () => {
  const html = queuePanel(view({ sendable: true }));
  assert.match(html, /data-action="queue-resume"/);
  assert.match(html, /data-action="queue-send-now"/);
});

test('limited queues use their limit banner and busy queues cannot resume', () => {
  assert.doesNotMatch(queuePanel(view({ hold: 'limited', sendable: true })), /data-action="queue-resume"/);
  assert.match(queuePanel(view({ busy: true, sendable: true })), /data-action="queue-resume" disabled/);
  assert.doesNotMatch(queuePanel(view({ hold: null, sendable: true })), /data-action="queue-resume"/);
});
