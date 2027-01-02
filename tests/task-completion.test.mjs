import assert from 'node:assert/strict';
import test from 'node:test';
import {
  FIXED_NOTICE,
  MAX_MESSAGE,
  describeEffective,
  eligibleSlackDestinations,
  formatSlackThread,
  outcomeLabel,
  previewTaskCompletionMessage,
  receiptStateLabel,
  resolveSettingRows,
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

test('message preview is bounded summary copy with fixed notice and no secrets', () => {
  const longTitle = 'T'.repeat(200) + ' SECRET_PROMPT_MARKER';
  const longProject = 'P'.repeat(150) + '/private/SECRET_PATH';
  const text = previewTaskCompletionMessage({
    title: 'Ship <@UOTHER> <!channel> & <!here>',
    project: 'Proj <!here>',
    sessionId: 'abcdef12-3456',
    scope: 'project',
    outcome: 'review',
    mention: 'UOWNER123',
    pullNumber: 42,
    pullState: '<!channel>&<@UOTHER>',
  });
  assert.ok(text.startsWith('<@UOWNER123> '), text);
  assert.ok(text.includes('Task "Ship &lt;@UOTHER&gt; &lt;!channel&gt; &amp; &lt;!here&gt;" (abcdef12) — Ready for review'), text);
  assert.ok(text.includes('Project: Proj &lt;!here&gt;'), text);
  assert.ok(text.includes('Outcome: Ready for review'), text);
  assert.ok(text.includes('Scope: project'), text);
  assert.ok(text.includes('Linked PR: #42 (&lt;!channel&gt;&amp;&lt;@UOTHER&gt;)'), text);
  assert.ok(text.endsWith(FIXED_NOTICE), text);
  assert.equal(text.includes('<@UOTHER>'), false);
  assert.equal(text.includes('<!channel>'), false);
  assert.equal(text.includes('<!here>'), false);

  const bounded = previewTaskCompletionMessage({ title: longTitle, project: longProject, sessionId: 's', scope: 'task' });
  assert.ok(bounded.includes(`Task "${'T'.repeat(80)}"`), bounded);
  assert.ok(bounded.includes(`Project: ${'P'.repeat(60)}`), bounded);
  assert.ok(bounded.length <= MAX_MESSAGE && bounded.length < 3500);
  for (const secret of ['SECRET_PROMPT_MARKER', 'SECRET_PATH', '/private/', 'xoxb-']) {
    assert.equal(bounded.includes(secret), false, secret);
  }
  for (const value of ['success', 'review', 'failure', 'blocked', 'cancelled']) {
    assert.notEqual(outcomeLabel(value), 'Unknown');
  }
  for (const state of ['pending', 'sending', 'sent', 'failed']) {
    assert.notEqual(receiptStateLabel(state), 'Unknown');
  }
});

test('mentions and thread labels stay bounded', () => {
  assert.equal(validSlackMention('UOWNER123'), true);
  assert.equal(validSlackMention(''), false);
  assert.equal(validSlackMention('<@UOWNER123>'), false);
  assert.equal(validSlackMention('U'.repeat(65)), false);
  assert.equal(formatSlackThread('C123|1700.1'), 'C123 · 1700.1');
  assert.equal(formatSlackThread('D123'), 'D123');
});
