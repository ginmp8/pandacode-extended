import assert from 'node:assert/strict';
import test from 'node:test';
import {
  FIXED_NOTICE,
  MAX_MENTION,
  MAX_MESSAGE,
  MAX_PR_STATE,
  REF_HEX_LEN,
  describeEffective,
  eligibleSlackDestinations,
  formatSlackThread,
  outcomeLabel,
  previewTaskCompletionMessage,
  receiptStateLabel,
  resolveSettingRows,
  taskCompletionSaveDisabled,
  taskCompletionSavePayload,
  validSlackMention,
} from '../src/task-completion-model.ts';

const row = (scope, scopeId, enabled, channelId = 'slack-ops', thread = 'C123|1700.1', mention = '') => ({
  scope, scopeId, enabled, channelId, thread, mention, updatedAt: 1,
});

test('eligible Slack destinations require an enabled Slack channel with token, approved pairing and saved thread', () => {
  const destinations = eligibleSlackDestinations([
    {
      bot: { id: 'bot-1', name: 'Scout' },
      channels: [
        { id: 'slack-ok', kind: 'slack', label: 'Ops', enabled: true, secrets: ['token', 'app_token'] },
        { id: 'slack-disabled', kind: 'slack', label: 'Off', enabled: false, secrets: ['token'] },
        { id: 'slack-no-token', kind: 'slack', label: 'No token', enabled: true, secrets: ['app_token'] },
        { id: 'telegram-1', kind: 'telegram', label: 'TG', enabled: true, secrets: ['token'] },
        { id: 'slack-unpaired', kind: 'slack', label: 'Unpaired', enabled: true, secrets: ['token'] },
        { id: 'slack-no-thread', kind: 'slack', label: 'No thread', enabled: true, secrets: ['token'] },
      ],
      pairings: [
        { channelId: 'slack-ok', senderId: 'U1', senderName: 'Owner', status: 'approved' },
        { channelId: 'slack-ok', senderId: 'U2', senderName: 'Pending', status: 'pending' },
        { channelId: 'slack-disabled', senderId: 'U1', senderName: 'Owner', status: 'approved' },
        { channelId: 'slack-no-token', senderId: 'U1', senderName: 'Owner', status: 'approved' },
        { channelId: 'slack-unpaired', senderId: 'U1', senderName: 'Owner', status: 'pending' },
        { channelId: 'slack-no-thread', senderId: 'U1', senderName: 'Owner', status: 'approved' },
      ],
      threads: [
        { channelId: 'slack-ok', externalId: 'C123|1700.2', sessionId: 's2', updatedAt: 20 },
        { channelId: 'slack-ok', externalId: 'C123|1700.1', sessionId: 's1', updatedAt: 10 },
        { channelId: 'slack-ok', externalId: 'C123|1700.1', sessionId: 's1-dup', updatedAt: 5 },
        { channelId: 'slack-disabled', externalId: 'C999|1', sessionId: 's1', updatedAt: 1 },
        { channelId: 'slack-no-token', externalId: 'C998|1', sessionId: 's1', updatedAt: 1 },
        { channelId: 'slack-unpaired', externalId: 'C997|1', sessionId: 's1', updatedAt: 1 },
      ],
    },
  ]);
  assert.equal(destinations.length, 1);
  assert.deepEqual(destinations[0], {
    botId: 'bot-1',
    botName: 'Scout',
    channelId: 'slack-ok',
    channelLabel: 'Ops',
    threads: [
      { externalId: 'C123|1700.2', sessionId: 's2', updatedAt: 20 },
      { externalId: 'C123|1700.1', sessionId: 's1', updatedAt: 10 },
    ],
    approvedSenders: [{ senderId: 'U1', senderName: 'Owner' }],
  });
  assert.equal(JSON.stringify(destinations).includes('token'), false);
});

test('scope resolution is task > project > global and explicit disabled rows stop lower scopes', () => {
  const globalOn = row('global', 'global', true);
  const projectOn = row('project', 'project-1', true, 'slack-project');
  const projectOff = row('project', 'project-1', false, '', '');
  const taskOn = row('task', 'session-1', true, 'slack-task');
  const taskOff = row('task', 'session-1', false, '', '');

  assert.equal(resolveSettingRows(null, null, null), null);
  assert.equal(resolveSettingRows(null, null, globalOn)?.scope, 'global');
  assert.equal(resolveSettingRows(null, projectOn, globalOn)?.scope, 'project');
  assert.equal(resolveSettingRows(taskOn, projectOn, globalOn)?.scope, 'task');
  assert.equal(resolveSettingRows(taskOff, projectOn, globalOn)?.enabled, false);
  assert.equal(resolveSettingRows(null, projectOff, globalOn)?.enabled, false);
  assert.equal(resolveSettingRows(taskOn, projectOff, globalOn)?.scope, 'task');
});

test('saving explicit Off ignores unavailable destinations and never submits a destination', () => {
  const state = { loading: false, saving: false, enabled: false, destinationsLoading: false, destinationsError: '' };
  assert.equal(taskCompletionSaveDisabled({ ...state, loading: true }), true);
  assert.equal(taskCompletionSaveDisabled({ ...state, saving: true }), true);
  assert.equal(taskCompletionSaveDisabled({ ...state, destinationsLoading: true }), false);
  assert.equal(taskCompletionSaveDisabled({ ...state, destinationsError: 'unavailable' }), false);
  assert.equal(taskCompletionSaveDisabled({ ...state, enabled: true, destinationsLoading: true }), true);
  assert.equal(taskCompletionSaveDisabled({ ...state, enabled: true, destinationsError: 'unavailable' }), true);
  assert.equal(taskCompletionSaveDisabled({ ...state, enabled: true }), false);

  const disabled = { enabled: false, channelId: 'slack-ops', thread: 'C123|1700.1', mention: 'UOWNER123' };
  assert.deepEqual(taskCompletionSavePayload({ scope: 'global', ...disabled }), {
    scope: 'global', enabled: false, channelId: '', thread: '', mention: '',
  });
  assert.deepEqual(taskCompletionSavePayload({ scope: 'project', scopeId: 'project-1', ...disabled }), {
    scope: 'project', scopeId: 'project-1', enabled: false, channelId: '', thread: '', mention: '',
  });
  assert.deepEqual(taskCompletionSavePayload({ scope: 'task', scopeId: 'session-1', ...disabled }), {
    scope: 'task', scopeId: 'session-1', enabled: false, channelId: '', thread: '', mention: '',
  });
  assert.deepEqual(taskCompletionSavePayload({
    scope: 'global', enabled: true, channelId: 'slack-ops', thread: 'C123|1700.1', mention: '',
  }), {
    scope: 'global', enabled: true, channelId: 'slack-ops', thread: 'C123|1700.1', mention: '',
  });
  assert.deepEqual(taskCompletionSavePayload({
    scope: 'task', scopeId: 'session-1', enabled: true, channelId: 'slack-ops', thread: 'C123|1700.1', mention: 'UOWNER123',
  }), {
    scope: 'task', scopeId: 'session-1', enabled: true, channelId: 'slack-ops', thread: 'C123|1700.1', mention: 'UOWNER123',
  });
});

test('effective descriptions name the source, inheritance and explicit overrides', () => {
  assert.deepEqual(describeEffective(null, 'global'), {
    state: 'off-default', label: 'Off', detail: 'Default off — no global setting is saved.', scope: null,
  });
  assert.deepEqual(describeEffective(null, 'task'), {
    state: 'off-default', label: 'Off', detail: 'Default off — no task, project or global setting is saved.', scope: null,
  });
  const resolved = (scope, scopeId, enabled) => ({ scope, scopeId, enabled, channelId: 'slack-ops', thread: 'C123|1700.1', mention: '' });
  assert.deepEqual(describeEffective(resolved('global', 'global', true), 'task'), {
    state: 'on', label: 'On', detail: 'Inherited from Global scope.', scope: 'global',
  });
  assert.equal(describeEffective(resolved('project', 'project-1', true), 'project').detail, 'Set at Project scope.');
  assert.equal(describeEffective(resolved('task', 'session-1', false), 'task').detail, 'Disabled at Task scope (overrides wider scopes).');
  assert.equal(describeEffective(resolved('global', 'global', false), 'global').detail, 'Disabled at Global scope.');
});

test('message preview is bounded opaque summary copy with fixed notice and no secrets', () => {
  assert.equal(REF_HEX_LEN, 12);
  assert.equal(MAX_PR_STATE, 32);
  assert.equal(MAX_MENTION, 64);
  assert.equal(MAX_MESSAGE, 1200);

  const longTitle = 'T'.repeat(200) + ' SECRET_PROMPT_MARKER';
  const longProject = 'P'.repeat(150) + '/private/SECRET_PATH';
  const longState = '<!channel>' + 'x'.repeat(22) + 'SECRET_STATE_MARKER';
  const text = previewTaskCompletionMessage({
    taskRef: 'task-abcdef123456',
    runRef: 'run-0123456789ab',
    projectRef: 'project-fedcba654321',
    // Legacy fields passed by older callers must never leak into the message.
    title: 'Ship <@UOTHER> <!channel> & <!here>',
    project: 'Proj <!here>',
    sessionId: 'cafebabe-9999',
    scope: 'project',
    outcome: 'review',
    mention: 'UOWNER123',
    pullNumber: 42,
    pullState: '<!channel>&<@UOTHER>',
  });
  assert.ok(text.startsWith('<@UOWNER123> '), text);
  assert.ok(text.includes('Task ref: task-abcdef123456\n'), text);
  assert.ok(text.includes('Run ref: run-0123456789ab\n'), text);
  assert.ok(text.includes('Project ref: project-fedcba654321\n'), text);
  assert.ok(text.includes('Outcome: Ready for review\n'), text);
  assert.ok(text.includes('Scope: project\n'), text);
  assert.ok(text.includes('Linked PR: #42 (&lt;!channel&gt;&amp;&lt;@UOTHER&gt;)\n'), text);
  assert.ok(text.endsWith(FIXED_NOTICE), text);
  assert.equal(text.split(FIXED_NOTICE).length, 2);
  assert.equal(text.includes('<@UOTHER>'), false);
  assert.equal(text.includes('<!channel>'), false);
  assert.equal(text.includes('<!here>'), false);
  assert.equal(text.includes('Task "'), false);
  assert.equal(text.includes('Project:'), false);
  for (const leaked of ['Ship', 'Proj <!here>', 'cafebabe', '9999']) {
    assert.equal(text.includes(leaked), false, leaked);
  }

  const bounded = previewTaskCompletionMessage({
    title: longTitle,
    project: longProject,
    sessionId: 's',
    scope: 'task',
    mention: 'U'.repeat(MAX_MENTION),
    pullNumber: 7,
    pullState: longState,
  });
  assert.ok(bounded.includes('Task ref: task-000000000000\n'), bounded);
  assert.ok(bounded.includes('Run ref: run-000000000000\n'), bounded);
  assert.ok(bounded.includes('Project ref: project-000000000000\n'), bounded);
  assert.ok(bounded.includes(`Linked PR: #7 (&lt;!channel&gt;${'x'.repeat(22)})`), bounded);
  assert.ok(bounded.length <= MAX_MESSAGE && bounded.length < 1200);
  for (const secret of [
    'SECRET_PROMPT_MARKER',
    'SECRET_PATH',
    'SECRET_STATE_MARKER',
    'SECRET_TITLE',
    '/private/',
    'xoxb-',
    'T'.repeat(20),
    'P'.repeat(20),
  ]) {
    assert.equal(bounded.includes(secret), false, secret);
  }

  const malformedRefs = previewTaskCompletionMessage({
    taskRef: 'task-UPPERCASED123',
    runRef: `run-${'a'.repeat(13)}`,
    projectRef: 'project-../SECRET_PATH',
    scope: 'task',
  });
  for (const leaked of ['UPPERCASED', 'a'.repeat(13), 'SECRET_PATH', '../']) {
    assert.equal(malformedRefs.includes(leaked), false, leaked);
  }
  assert.ok(malformedRefs.includes('Task ref: task-000000000000\n'), malformedRefs);
  assert.ok(malformedRefs.includes('Run ref: run-000000000000\n'), malformedRefs);
  assert.ok(malformedRefs.includes('Project ref: project-000000000000\n'), malformedRefs);
  assert.equal(malformedRefs.endsWith(FIXED_NOTICE), true);

  const shortRefs = previewTaskCompletionMessage({
    taskRef: 'task-abc123',
    runRef: 'run-abc123',
    projectRef: 'project-abc123',
    scope: 'global',
  });
  assert.equal(shortRefs.includes('abc123'), false, shortRefs);
  assert.ok(shortRefs.includes('Task ref: task-000000000000\n'), shortRefs);
  assert.ok(shortRefs.includes('Run ref: run-000000000000\n'), shortRefs);
  assert.ok(shortRefs.includes('Project ref: project-000000000000\n'), shortRefs);
  assert.equal(shortRefs.endsWith(FIXED_NOTICE), true);

  const badMention = previewTaskCompletionMessage({ scope: 'global', mention: 'U<@bad>' });
  assert.equal(badMention.startsWith('<@'), false, badMention);

  for (const value of ['success', 'review', 'failure', 'blocked', 'cancelled']) {
    assert.notEqual(outcomeLabel(value), 'Unknown');
  }
  assert.equal(outcomeLabel('success'), 'Succeeded');
  assert.equal(outcomeLabel('review'), 'Ready for review');
  assert.equal(outcomeLabel('failure'), 'Failed');
  assert.equal(outcomeLabel('blocked'), 'Blocked');
  assert.equal(outcomeLabel('cancelled'), 'Cancelled');
  for (const state of ['pending', 'sending', 'sent', 'failed', 'uncertain']) {
    assert.notEqual(receiptStateLabel(state), 'Unknown');
  }
  assert.equal(receiptStateLabel('pending'), 'Pending');
  assert.equal(receiptStateLabel('sending'), 'Sending');
  assert.equal(receiptStateLabel('sent'), 'Sent');
  assert.equal(receiptStateLabel('failed'), 'Failed');
  assert.equal(receiptStateLabel('uncertain'), 'Uncertain');
  assert.equal(receiptStateLabel('something-else'), 'Unknown');
});

test('mentions and thread labels stay bounded', () => {
  assert.equal(validSlackMention('UOWNER123'), true);
  assert.equal(validSlackMention(''), false);
  assert.equal(validSlackMention('<@UOWNER123>'), false);
  assert.equal(validSlackMention('U'.repeat(65)), false);
  assert.equal(formatSlackThread('C123|1700.1'), 'C123 · 1700.1');
  assert.equal(formatSlackThread('D123'), 'D123');
});
