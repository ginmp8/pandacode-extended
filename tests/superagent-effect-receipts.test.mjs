import test from 'node:test';
import assert from 'node:assert/strict';
import { isEffectReceipt } from '../src/superagent-effect-receipts.ts';

const receipt = {effectKey:'github:issue:42',payloadSha256:'a'.repeat(64),
  state:'pending',createdAt:1794400000200,updatedAt:1794400000300};

test('accepts native receipt fields and preserves historical clock rollback', () => {
  for (const state of ['pending','uncertain','applied']) {
    assert.equal(isEffectReceipt({...receipt,state}, false), true);
    assert.equal(isEffectReceipt({...receipt,state}, true), state !== 'applied');
  }
  // Old SQLite restart recovery rounded to seconds. Do not hide those receipts.
  assert.equal(isEffectReceipt({...receipt,updatedAt:1794400000000}, false), true);
});

test('rejects coercible but non-string effect identities and digests', () => {
  for (const effectKey of [42,[receipt.effectKey],null,undefined,{},'../outside']) {
    assert.equal(isEffectReceipt({...receipt,effectKey}, false), false);
  }
  for (const payloadSha256 of [[receipt.payloadSha256],null,undefined,{},'g'.repeat(64)]) {
    assert.equal(isEffectReceipt({...receipt,payloadSha256}, false), false);
  }
});

test('rejects missing or invalid timestamps without rejecting legacy clock ordering', () => {
  for (const updatedAt of [undefined,null,'1794400000300',0,-1,1.5,NaN,Infinity,Number.MAX_SAFE_INTEGER+1]) {
    assert.equal(isEffectReceipt({...receipt,updatedAt}, false), false);
  }
  for (const createdAt of [undefined,null,'1794400000200',0,-1,1.5,NaN,Infinity,Number.MAX_SAFE_INTEGER+1]) {
    assert.equal(isEffectReceipt({...receipt,createdAt}, false), false);
  }
});

test('malformed rows and unknown states fail closed', () => {
  for (const row of [null,undefined,[],{},'pending',1,{...receipt,state:'applied-by-model'}]) {
    assert.equal(isEffectReceipt(row, false), false);
  }
});
