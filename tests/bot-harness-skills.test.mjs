import test from 'node:test';
import assert from 'node:assert/strict';

const { statusLabel, statusTone, canLink, mergeDiscovered, linkArgs, skillSlug } = await import('../src/bot-harness-skills.ts');

const candidate = (patch = {}) => ({
  name: 'Code review',
  description: 'Review diffs.',
  harness: 'claude',
  scope: 'user',
  location: '~/.claude/skills/code-review',
  status: 'available',
  ...patch,
});

test('status labels and tones cover every discovery state', () => {
  const expected = {
    available: ['Available', 'ready'],
    linked: ['Linked in library', 'ready'],
    assigned: ['Assigned', 'ready'],
    disabled: ['Off in Settings', 'warn'],
    quarantined: ['Quarantined', 'danger'],
    unresolved: ['Unresolved', 'danger'],
    changed: ['Changed since linking', 'warn'],
    collision: ['Name conflict', 'danger'],
  };
  for (const [status, [label, tone]] of Object.entries(expected)) {
    assert.equal(statusLabel(status), label, status);
    assert.equal(statusTone(status), tone, status);
  }
  assert.equal(statusLabel('unknown'), 'unknown');
  assert.equal(statusTone('unknown'), '');
});

test('only available and linked skills can be linked from the button', () => {
  assert.equal(canLink('available'), true);
  assert.equal(canLink('linked'), true);
  for (const status of ['assigned', 'disabled', 'quarantined', 'unresolved', 'changed', 'collision']) {
    assert.equal(canLink(status), false, status);
  }
});

test('link args carry bot, name, scope and optional projectId only', () => {
  assert.deepEqual(linkArgs('bot-1', { name: 'Code review', scope: 'user' }), {
    botId: 'bot-1', name: 'Code review', scope: 'user',
  });
  assert.deepEqual(linkArgs('bot-1', { name: 'Workspace checks', scope: 'project', projectId: 'project-9' }), {
    botId: 'bot-1', name: 'Workspace checks', scope: 'project', projectId: 'project-9',
  });
  assert.equal('location' in linkArgs('bot-1', candidate()), false, 'no filesystem path is sent');
});

test('merge deduplicates library and linked or assigned discovered rows', () => {
  const library = [
    { id: 'release-notes', name: 'Release notes', description: 'Writes release notes.' },
    { id: 'code-review', name: 'Code review (library)', description: 'Existing library row.' },
  ];
  const discovered = [
    candidate({ status: 'changed' }),
    candidate({ name: 'Release notes', scope: 'user', status: 'collision', libraryId: 'release-notes' }),
    candidate({ name: 'Code review', status: 'assigned', libraryId: 'code-review' }),
    candidate({ name: 'Workspace checks', description: 'Check the workspace.', scope: 'project', projectId: 'p', status: 'linked' }),
    candidate({ name: 'Unused', status: 'available' }),
  ];
  const merged = mergeDiscovered({ skills: ['code-review'] }, library, discovered);
  assert.deepEqual(merged, [
    { id: 'release-notes', name: 'Release notes', description: 'Writes release notes.' },
    { id: 'code-review', name: 'Code review (library)', description: 'Existing library row.' },
    { id: 'workspace-checks', name: 'Workspace checks', description: 'Check the workspace.' },
  ]);
  assert.equal(merged.filter(row => row.id === 'code-review').length, 1, 'no duplicate row');
  assert.equal(merged.some(row => row.id === 'unused'), false, 'available skills wait for Link to bot');
});

test('merge derives the slug id when a linked candidate has no libraryId', () => {
  assert.equal(skillSlug('Code review'), 'code-review');
  const merged = mergeDiscovered({ skills: [] }, [], [
    candidate({ name: 'Code Review!', status: 'linked' }),
  ]);
  assert.deepEqual(merged.map(row => row.id), ['code-review']);
});

test('blocked statuses stay not linkable even with reasons', () => {
  for (const status of ['disabled', 'quarantined', 'unresolved', 'changed', 'collision']) {
    const blocked = candidate({ status, reason: `Fix ${status} in Settings → Tools → Skills.` });
    assert.equal(canLink(blocked.status), false, status);
    assert.match(blocked.reason, /Settings → Tools → Skills/);
  }
  for (const status of ['available', 'linked']) {
    assert.equal(canLink(candidate({ status }).status), true, status);
  }
});
