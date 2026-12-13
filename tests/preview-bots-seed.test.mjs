import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import ts from 'typescript';

// Exercise the actual preview command module with a controlled host. Each
// fixture has its own module state, just as a fresh browser context does.
let instance = 0;
async function fixture(search = '?bots=sample', reenter = false, sampleMessages) {
  const source = await readFile(new URL('../src/preview-bots.ts', import.meta.url), 'utf8');
  const { outputText } = ts.transpileModule(source, { compilerOptions: {
    module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022,
  } });
  const restoreLocation = Object.getOwnPropertyDescriptor(globalThis, 'location');
  const restoreWindow = Object.getOwnPropertyDescriptor(globalThis, 'window');
  Object.defineProperty(globalThis, 'location', { configurable: true, value: { search } });
  Object.defineProperty(globalThis, 'window', { configurable: true, value: { setTimeout() {}, __previewSampleChannelMessages: sampleMessages } });
  const cleanup = () => {
    if (restoreLocation) Object.defineProperty(globalThis, 'location', restoreLocation);
    else delete globalThis.location;
    if (restoreWindow) Object.defineProperty(globalThis, 'window', restoreWindow);
    else delete globalThis.window;
  };
  try {
    const { invokeBots } = await import('data:text/javascript;base64,' +
      Buffer.from(outputText + '\n// instance ' + ++instance).toString('base64'));
    let release, entered;
    const held = new Promise(resolve => { release = resolve; });
    const atCreate = new Promise(resolve => { entered = resolve; });
    let projects = 0, sessions = 0, fail = false, creationRead, reentrantRead;
    let botChanges = 0, sessionChanges = 0;
    const host = {
      emit(event) {
        if (event === 'bots-changed') botChanges++;
        if (event === 'sessions-changed') sessionChanges++;
      },
      addProject(name) {
        const id = `project-${++projects}`;
        // Reenter before the first bot is registered, independent of event batching.
        if (reenter && projects === 1) creationRead = invokeBots('bot_shared_channels', {}, host);
        return { id, name, path: name };
      },
      async invoke(command) {
        switch (command) {
          case 'create_session': {
            const id = `session-${++sessions}`;
            // Reenter while desktop sessions are still held, not on the final roster notification.
            if (reenter && sessions === 1) reentrantRead = invokeBots('bot_shared_channels', {}, host);
            entered();
            await held;
            if (fail) throw new Error('Sample session unavailable');
            return { id };
          }
          case 'update_session': return null;
          case 'get_messages': return { messages: [] };
          default: throw new Error(`Unexpected command: ${command}`);
        }
      },
    };
    return { invoke: (command, args = {}) => invokeBots(command, args, host), atCreate, release,
      fail: () => { fail = true; }, creationRead: () => creationRead, reentrantRead: () => reentrantRead,
      counts: () => ({ projects, sessions }), notifications: () => ({ botChanges, sessionChanges }), cleanup };
  } catch (error) { cleanup(); throw error; }
}

const nextTurn = () => new Promise(resolve => setImmediate(resolve, 'pending'));

test('concurrent sample lists cannot expose a partial boot roster', async () => {
  const f = await fixture('?bots=sample', true);
  const first = f.invoke('bots_list');
  const second = f.invoke('bot_shared_channels');
  let third;
  try {
    await f.atCreate;
    third = f.invoke('bots_list');
    try {
      assert.equal(await Promise.race([second.then(() => 'resolved'), nextTurn()]), 'pending',
        'Channel list must wait for the shared sample initialization');
      assert.equal(await Promise.race([third.then(() => 'resolved'), nextTurn()]), 'pending',
        'Bot list must not expose uninitialized desktop sessions');
      assert.ok(f.creationRead(), 'Project creation must have issued a reentrant Channel read');
      assert.equal(await Promise.race([f.creationRead().then(() => 'resolved'), nextTurn()]), 'pending',
        'Reads during bot creation must wait for the complete roster');
      assert.ok(f.reentrantRead(), 'Session creation must have issued a reentrant Channel read');
      assert.equal(await Promise.race([f.reentrantRead().then(() => 'resolved'), nextTurn()]), 'pending',
        'Reentrant reads must share the published initialization promise');
      assert.deepEqual(f.notifications(), { botChanges: 0, sessionChanges: 0 },
        'No roster or session completion notification while session creation is held');
    } finally { f.release(); }
    const [bots, channels, concurrentBots] = await Promise.all([first, second, third]);
    assert.equal(channels.length, 1);
    assert.equal(channels[0].id, 'sample-launch');
    assert.deepEqual(new Set(channels[0].memberIds), new Set(bots.map(bot => bot.id)));
    assert.equal(bots.length, 4);
    assert.equal(bots.filter(bot => bot.desktopSession).length, 3);
    assert.equal(bots.filter(bot => bot.paused).length, 1);
    assert.deepEqual(concurrentBots, bots);
    assert.deepEqual(await f.creationRead(), channels);
    assert.deepEqual(await f.reentrantRead(), channels);
    assert.deepEqual(await f.invoke('bot_shared_channels'), channels);
    assert.deepEqual(f.counts(), { projects: 4, sessions: 3 });
    assert.deepEqual(f.notifications(), { botChanges: 1, sessionChanges: 3 },
      'Sample initialization must emit one roster update and retain each session update');
  } finally { f.release(); await Promise.allSettled([first, second, third, f.creationRead(), f.reentrantRead()]); f.cleanup(); }
});

test('failed sample initialization never becomes a successful partial roster', async () => {
  const f = await fixture();
  const first = f.invoke('bots_list');
  const second = f.invoke('bot_shared_channels');
  try {
    await f.atCreate;
    f.fail();
    f.release();
    const results = await Promise.allSettled([first, second]);
    assert.deepEqual(results.map(result => result.status), ['rejected', 'rejected']);
    for (const result of results) assert.match(result.reason.message, /Sample session unavailable/);
    await assert.rejects(f.invoke('bots_list'), /Sample session unavailable/);
    await assert.rejects(f.invoke('bot_shared_channels'), /Sample session unavailable/);
    assert.deepEqual(f.counts(), { projects: 4, sessions: 3 });
    assert.deepEqual(f.notifications(), { botChanges: 0, sessionChanges: 0 });
  } finally { f.release(); await Promise.allSettled([first, second]); f.cleanup(); }
});

test('ordinary non-sample preview does not initialize sample data', async () => {
  const f = await fixture('');
  try {
    assert.deepEqual(await f.invoke('bots_list'), []);
    assert.deepEqual(await f.invoke('bot_shared_channels'), []);
    assert.deepEqual(f.counts(), { projects: 0, sessions: 0 });
  } finally { f.cleanup(); }
});

const sampleDelivery = () => ({
  id: 'delivery-one', kind: 'assigned', authorBotId: null, text: '', status: 'Completed', createdAt: 1,
  council: { cycleId: 'cycle-one', sessionId: 'channel-root', state: 'Reviewing', round: 1,
    target: 9, lowest: null, artifactRevision: 'artifact', reviewers: [] },
});

test('sample Channel delivery is frozen into the actual preview history without a source rewrite', async () => {
  const messages = [sampleDelivery()];
  const expected = structuredClone(messages);
  const f = await fixture('?bots=sample', true, messages);
  const first = f.invoke('bot_shared_channels');
  try {
    await f.atCreate;
    messages[0].council.sessionId = 'foreign-root';
    f.release();
    await first;
    const detail = () => f.invoke('bot_shared_channel_detail', { channelId: 'sample-launch' });
    const initial = await detail();
    assert.deepEqual(initial.messages, expected);
    initial.messages[0].council.sessionId = 'foreign-root';
    assert.deepEqual((await detail()).messages, expected);
    await f.invoke('bots_list');
    assert.deepEqual((await detail()).messages, expected);
    assert.deepEqual(f.counts(), { projects: 4, sessions: 3 });
  } finally { f.release(); await Promise.allSettled([first, f.creationRead(), f.reentrantRead()]); f.cleanup(); }
});

test('non-sample preview ignores the sample delivery fixture', async () => {
  const f = await fixture('', false, [sampleDelivery()]);
  try {
    assert.deepEqual(await f.invoke('bot_shared_channels'), []);
    await assert.rejects(f.invoke('bot_shared_channel_detail', { channelId: 'sample-launch' }), /no longer exists/);
    assert.deepEqual(f.counts(), { projects: 0, sessions: 0 });
  } finally { f.cleanup(); }
});
