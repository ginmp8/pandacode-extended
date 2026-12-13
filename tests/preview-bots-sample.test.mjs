import test from 'node:test';
import assert from 'node:assert/strict';

async function fixture(t, query = '?bots=sample') {
  const originalWindow = globalThis.window;
  const originalLocation = globalThis.location;
  const timers = [];
  globalThis.location = { search: query };
  globalThis.window = { setTimeout: callback => { timers.push(callback); return timers.length; } };
  t.after(() => {
    if (originalWindow === undefined) delete globalThis.window;
    else globalThis.window = originalWindow;
    if (originalLocation === undefined) delete globalThis.location;
    else globalThis.location = originalLocation;
  });
  const { invokeBots, previewBotBusy } = await import(`../src/preview-bots.ts?${encodeURIComponent(t.name)}`);
  const events = [], refreshes = [], projects = [], sessions = [];
  const host = {
    addProject(name) {
      const project = { id: `project-${projects.length + 1}`, name };
      projects.push(project);
      return project;
    },
    async invoke(command, args) {
      if (command === 'create_session') {
        const session = { id: `session-${sessions.length + 1}`, projectId: args.projectId };
        sessions.push(session);
        return session;
      }
      if (command === 'update_session') return null;
      if (command === 'get_messages') return { messages: [] };
      throw new Error(`Unexpected preview command: ${command}`);
    },
    emit(name, payload) {
      events.push({ name, payload });
      // The real sidebar starts a roster refresh on each notification.
      if (name === 'bots-changed') refreshes.push(invokeBots('bots_list', {}, host));
    },
  };
  return { invokeBots, previewBotBusy, host, events, refreshes, projects, sessions, timers };
}

test('sample boot announces the complete roster once, including reentrant list reads', async t => {
  const f = await fixture(t);
  const [bots, channels] = await Promise.all([
    f.invokeBots('bots_list', {}, f.host),
    f.invokeBots('bot_shared_channels', {}, f.host),
  ]);
  const refreshed = await Promise.all(f.refreshes);
  assert.equal(f.events.filter(e => e.name === 'bots-changed').length, 1);
  assert.equal(f.refreshes.length, 1);
  assert.equal(f.projects.length, 4);
  assert.equal(f.sessions.length, 3);
  assert.equal(bots.length, 4);
  assert.deepEqual(refreshed[0], bots);
  assert.equal(bots.find(bot => bot.name === 'Dozy').paused, true);
  assert.deepEqual(channels[0].memberIds, bots.map(bot => bot.id));
  assert.equal(channels[0].leadBotId, bots.find(bot => bot.name === 'Scout').id);
  assert.equal(f.events.filter(e => e.name === 'sessions-changed').length, 3);
  assert.equal(f.previewBotBusy(bots.find(bot => bot.name === 'Scout').desktopSession), true);
  assert.equal(f.previewBotBusy(bots.find(bot => bot.name === 'Writer').desktopSession), true);
  assert.equal(f.timers.length, 1);
  f.timers[0]();
  assert.deepEqual(f.events.filter(e => e.name === 'agent-event').map(e => e.payload.kind), ['approval', 'status', 'limited']);
  await f.invokeBots('bots_list', {}, f.host);
  assert.equal(f.refreshes.length, 1);
  assert.equal(f.timers.length, 1);
});

test('ordinary bot mutations keep their immediate roster notifications', async t => {
  const f = await fixture(t, '');
  const bot = await f.invokeBots('bot_create', { input: { name: 'New bot', provider: 'claude', model: 'sonnet', mode: 'ask', avatar: 'panda:1' } }, f.host);
  assert.equal(f.events.filter(e => e.name === 'bots-changed').length, 1);
  await f.invokeBots('bot_set_paused', { botId: bot.id, paused: true }, f.host);
  assert.equal(f.events.filter(e => e.name === 'bots-changed').length, 2);
  const [created, paused] = await Promise.all(f.refreshes);
  assert.equal(created[0].paused, false);
  assert.equal(paused[0].paused, true);
});
