import test from 'node:test';
import assert from 'node:assert/strict';
import { rememberChannelDraft } from '../src/channel-draft.ts';

const prompt = (value, channelId = 'launch', extra = {}) => ({
  value, disabled: false, isConnected: true,
  form: { id: 'shared-channel-composer', dataset: { channelId } }, ...extra,
});

test('capture the live draft before replacing a Channel composer, including an intentional clear', () => {
  const drafts = new Map([['launch', 'previous']]);
  rememberChannelDraft(drafts, 'launch', prompt('latest typed text'), false);
  assert.equal(drafts.get('launch'), 'latest typed text');
  rememberChannelDraft(drafts, 'launch', prompt(''), false);
  assert.equal(drafts.get('launch'), '');
});

test('foreign or detached input cannot overwrite another Channel draft', () => {
  const drafts = new Map([['launch', 'keep'], ['other', 'private']]);
  rememberChannelDraft(drafts, 'launch', prompt('foreign', 'other'), false);
  rememberChannelDraft(drafts, 'launch', prompt('detached', 'launch', { isConnected: false }), false);
  assert.deepEqual([...drafts], [['launch', 'keep'], ['other', 'private']]);
});

test('in-flight and rejected post state cannot be overwritten by an obsolete composer', () => {
  const drafts = new Map([['launch', 'restored rejected text']]);
  rememberChannelDraft(drafts, 'launch', prompt(''), true);
  rememberChannelDraft(drafts, 'launch', prompt('', 'launch', { disabled: true }), false);
  assert.equal(drafts.get('launch'), 'restored rejected text');
  drafts.delete('launch');
  rememberChannelDraft(drafts, 'launch', prompt('acknowledged text'), true);
  assert.equal(drafts.has('launch'), false);
});

test('only a live Channel composer can supply the draft', () => {
  const drafts = new Map([['launch', 'keep']]);
  rememberChannelDraft(drafts, '', prompt('wrong'), false);
  rememberChannelDraft(drafts, 'launch', null, false);
  rememberChannelDraft(drafts, 'launch', prompt('wrong', 'launch', { form: { id: 'composer', dataset: { channelId: 'launch' } } }), false);
  assert.deepEqual([...drafts], [['launch', 'keep']]);
});
