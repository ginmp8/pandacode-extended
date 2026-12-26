import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { markupCache } from '../src/transcript-rows.ts';
import { retryErrorId } from '../src/thread-errors.ts';

/* The open thread serves each saved turn's markup from a cache (savedTurnHtml in src/main.ts) that holds while the
 * turn's `parts` and `markupEnv` are unchanged. A new input to turnHtml that is in neither would serve stale rows
 * without any test noticing, so the code of turnHtml and the functions it draws a turn with (in main.ts and the modules it calls) is pinned here. When this
 * fails: check every value the changed code reads; anything that is not the turn's own messages must be in savedTurnHtml's
 * `parts` or in `markupEnv`. Then record the new hash below. */
// Pin the merged renderer, persistent dismissal and Retry eligibility.
const PINNED = {
  'src/main.ts': ['turnHtml', 'turnCardHtml', 'turnLeadHtml', 'notesHtml', 'workerSlot', 'turnWorkerStart', 'cardless', 'cardErrorsHtml', 'cardFootHtml', 'earlierChangeSets', 'savedActivityHtml', 'savedTurnActivity', 'markupEnv', 'savedTurnHtml', 'retryTargetId', 'session', 'isRunning', 'messageHtml', 'activityHtml', 'accountSwitchHtml', 'userContent', 'foldedLabelHtml', 'changesRow', 'changesFoot', 'steerStateHtml', 'formatTime', 'sentImageCache', 'activityExpanded', 'provider', 'savedToolKey', 'errorsOpenKey', 'computerRedrawn', 'savedErrorsHtml', 'errorRowHtml', 'dismissAllHtml', 'dismissedNoteHtml', 'liveErrorOpen'],
  'src/thread-errors.ts': ['retryErrorId', 'errorText', 'stripErrorPrefix', 'parseTurnFailure', 'allowedLoginCommand'],
  'src/task-board.ts': ['taskStage'],
  'src/sent-image-cache.ts': ['createSentImageCache'],
  'src/computer-calls.ts': ['holdsComputerCall'],
  'src/message-actions.ts': ['messageActionsHtml'],
  'src/schedules-thread.ts': ['scheduledMark', 'workflowStep'],
  'src/turn-changes.ts': ['renderTurnChanges', 'turnChangesFoot', 'fileTree'],
  'src/dom.ts': ['fileIcon'],
  'src/turn-activity.ts': ['turnLabel'],
  'src/provider-logos.ts': ['providerLogo'],
  'src/provider-handoff.ts': ['historicalProvider'],
  'src/tool-activity.ts': ['renderToolGroup', 'renderToolActivity', 'renderToolStatus'],
  'src/turn-card.ts': ['replyHtml', 'timeHtml'],
  'src/coordination-message.ts': ['renderCoordination'],
  'src/message-attachments.ts': ['attachmentChips'],
  'src/transcript-host.ts': ['lastHandoff', 'turnMessages', 'markupShared'],
};
const RECORDED = 'd2ddae0c7158c276';

/** A top-level function's text in `file`, from its declaration to the next top-level statement. */
function functionText(file, name) {
  const source = readFileSync(new URL(`../${file}`, import.meta.url), 'utf8');
  const start = source.search(new RegExp(`^(?:export )?(?:async )?(?:function ${name}\\(|const ${name} = )`, 'm'));
  assert.ok(start >= 0, `${file} no longer declares ${name} at the top level: update PINNED`);
  const rest = source.slice(start + 1), end = rest.search(/^(?:export |function |async function |const |let |type |\/\*\*|\/\/|[a-zA-Z$_.]+\()/m);
  return source.slice(start, start + 1 + (end < 0 ? rest.length : end));
}

test('turnHtml and its inputs are as the markup cache was last checked against', () => {
  const hash = createHash('sha256').update(Object.entries(PINNED).flatMap(([file, names]) => names.map(name => functionText(file, name))).join('\n')).digest('hex').slice(0, 16);
  assert.equal(hash, RECORDED, 'turnHtml or a function it draws with changed: put any new input in savedTurnHtml `parts` or `markupEnv`, then record this hash in tests/transcript-markup.test.mjs');
});

test('whether the computer rows have loaded is a cache key of each turn holding a computer call', () => {
  // Computer calls drawn before tool-trace-computer loads are generic rows; once it loads, those turns (and only those)
  // must miss the cache, or the generic markup is served forever.
  assert.match(functionText('src/main.ts', 'savedTurnHtml'), /const parts = \[.*\bcomputerRedrawn\(messages\)\];/);
  const key = functionText('src/main.ts', 'computerRedrawn');
  for (const read of ['computerDrawnEarly()', 'computerTraceReady()', 'holdsComputerCall']) assert.ok(key.includes(read), `computerRedrawn reads ${read}`);
});

test('a message is scanned for a computer call once, however often its turn is drawn', async () => {
  const { holdsComputerCall } = await import('../src/computer-calls.ts');
  let reads = 0;
  const message = (content, role = 'tool') => ({ role, get content() { reads++; return content; } });
  const computer = message('{"name":"mcp__pandacode__pandacode_computer_click"}'), plain = message('{"name":"Bash"}');
  for (let draw = 0; draw < 3; draw++) {
    assert.equal(holdsComputerCall(computer), true);
    assert.equal(holdsComputerCall(plain), false);
  }
  assert.equal(reads, 2, 'each message read once');
  assert.equal(holdsComputerCall(message('pandacode_computer_click', 'assistant')), false, 'only tool messages count');
});

test('the markup cache holds while parts and env are the same, and only then', () => {
  const cache = markupCache();
  const head = {}, message = {};
  let renders = 0;
  const render = () => `<p>${++renders}</p>`;
  assert.equal(cache(head, [message, 1], 'env', render), '<p>1</p>');
  assert.equal(cache(head, [message, 1], 'env', render), '<p>1</p>');
  assert.equal(cache(head, [message, 2], 'env', render), '<p>2</p>', 'a changed part redraws');
  assert.equal(cache(head, [{}, 2], 'env', render), '<p>3</p>', 'a replaced message (same content) redraws');
  assert.equal(cache(head, [{}, 2], 'other', render), '<p>4</p>', 'a changed env redraws');
  assert.equal(cache(head, [{}, 2, 3], 'other', render), '<p>5</p>', 'a part added redraws');
  assert.equal(cache({}, [], 'other', render), '<p>6</p>', 'another turn has its own entry');
});

test('markupEnv holds what the changes cards read besides the turn: whether the thread is the open one, and the runner', () => {
  // A tile of a thread shares its message objects with the pane: without the open-thread flag the pane would reuse the
  // tile's markup, whose changes card has no working Run button.
  const env = functionText('src/main.ts', 'markupEnv');
  for (const name of ['changesRow', 'changesFoot']) {
    const reads = functionText('src/main.ts', name).match(/sessionId === state\.sessionId|projectRunner\.available\(\)/g) ?? [];
    assert.ok(reads.length, `${name} no longer reads the open thread: update this test`);
    for (const read of reads) assert.ok(env.includes(read), `markupEnv must include \`${read}\`, which ${name} reads`);
  }
});

test('markupEnv holds what a changes card\'s file icons read: whether their chunk loaded, and the theme', () => {
  // fileIcon draws a plain glyph until the icon chunk loads, then picks a variant from the theme: without both in the
  // env a cached card would keep plain or wrong-theme icons for the session.
  const icons = functionText('src/dom.ts', 'fileIcon');
  assert.ok(icons.includes("document.documentElement.dataset.theme === 'light'") && icons.includes('fileIcons?.'), 'fileIcon reads something new: update this test and markupEnv');
  assert.ok(functionText('src/turn-changes.ts', 'fileTree').includes('fileIcon('), 'fileTree no longer draws file icons: update this test');
  assert.ok(functionText('src/main.ts', 'markupEnv').includes('...turnInputs.inputs()'), 'markupEnv must include the shared inputs (transcript-host.ts markupShared)');
  const shared = functionText('src/transcript-host.ts', 'markupShared');
  for (const read of ['iconsLoaded', "document.documentElement.dataset.theme === 'light'"]) assert.ok(shared.includes(read), `markupShared must read \`${read}\``);
});

test('the merged saved-row renderers use the cache and invalidate it for external state', () => {
  const source = readFileSync(new URL('../src/main.ts', import.meta.url), 'utf8');
  const env = functionText('src/main.ts', 'markupEnv');
  for (const input of ['teams.has(sessionId)', 'activityExpanded()', 'state.providers.map', 'schedulesVersion()', 'thread.provider', 'task?.remoteDevice', 'state.view', 'timeZone']) assert.ok(env.includes(input), input);
  const saved = functionText('src/main.ts', 'savedTurnHtml');
  assert.ok(saved.includes('replyOpen(turn.key)'));
  assert.ok(saved.includes('message.id <= 0'));
  assert.ok(saved.includes('message.content'));
  assert.ok(functionText('src/main.ts', 'sentImageCache').includes('turnInputs.bump()'));
  assert.ok(source.includes('savedTurnHtml(turn, s.id, Boolean(bot), env)'));
  assert.ok(source.includes('savedTurnHtml(turn, id, false, env, thread)'));
});

test('Retry visibility and cached turn markup share the same current failure identity', () => {
  const env = functionText('src/main.ts', 'markupEnv');
  const renderer = functionText('src/main.ts', 'messageHtml');
  assert.ok(env.includes('retryTargetId(sessionId, thread)'), 'the cache key must contain the same retry target as the renderer');
  assert.ok(renderer.includes('retryTargetId(m.sessionId, thread) === m.id'));
  const target = functionText('src/main.ts', 'retryTargetId');
  for (const check of ['state.sessionId', 'webMode', 'task.archived', 'task.remoteDevice', 'task.cloud', 'teams.get', 'isRunning', 'retryErrorId(thread.messages, task.status)']) assert.ok(target.includes(check), check);

  const cache = markupCache();
  const user = { id: 1, role: 'user' }, error = { id: 2, role: 'error' };
  const rows = [user, error];
  let renders = 0;
  function render(thread, status) {
    const target = retryErrorId(thread, status);
    return cache(user, [user, error], JSON.stringify([target]), () => (++renders, target === error.id ? 'Retry' : 'No Retry'));
  }
  assert.equal(render(rows, 'running'), 'No Retry');
  assert.equal(render(rows, 'error'), 'Retry', 'failure classification invalidates saved markup without changing the old turn');
  assert.equal(render(rows, 'error'), 'Retry');
  assert.equal(renders, 2);
  assert.equal(render([...rows, { id: 3, role: 'user' }], 'error'), 'No Retry', 'a new prompt invalidates an older retry');
  assert.equal(render(rows, 'error'), 'Retry');
  assert.equal(render(rows, 'idle'), 'No Retry');
});
