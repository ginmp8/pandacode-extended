import test from 'node:test';
import assert from 'node:assert/strict';
import { requireLinkedActivityRows, isLinkedActivityKey } from '../src/superagent-linked-activity.ts';

const subjects = ['issue:42'];
const row = {sourceId:'source', deliveryId:'receipt-002', at:1700000000000,
  subjectKey:'issue:42', decision:'observed_permitted'};
const older = {...row, deliveryId:'receipt-001'};
const reject = (rows, previous = []) => assert.throws(
  () => requireLinkedActivityRows(rows, subjects, previous), /Invalid native linked activity page/);

test('a linked page preserves its native rows and ordering', () => {
  const rows = [row, older];
  assert.equal(requireLinkedActivityRows(rows, subjects), rows);
  assert.deepEqual(requireLinkedActivityRows([], subjects), []);
});
test('native cross-source correlation can legitimately return a different source for the same subject', () => {
  const other = {...row, sourceId:'attested-source',deliveryId:'receipt[bot]'};
  assert.deepEqual(requireLinkedActivityRows([other], subjects), [other]);
  assert.equal(isLinkedActivityKey(other.deliveryId), true);
});
test('first page rejects an unrelated thread and non-permitted observations', () => {
  reject([{...row, subjectKey:'issue:43'}]);
  reject([{...row, decision:'denied'}]);
  reject([{...row, subjectKey:'pull:42'}]);
});
test('first page rejects duplicate, unordered and malformed receipts', () => {
  reject([row,row]);
  reject([older,row]);
  reject([{...row, at:0}]);
  reject([{...row, at:NaN}]);
  reject([{...row, sourceId:'../source'}]);
  reject([{...row, deliveryId:123}]);
  reject([null]);
  reject(null);
  reject(Array(51).fill(row));
});
test('continuation validates identity, ordering and linked subject against the entire loaded page', () => {
  assert.deepEqual(requireLinkedActivityRows([older], subjects, [row]), [older]);
  reject([row], [row]);
  reject([{...older,subjectKey:'issue:43'}], [row]);
  reject([{...older,decision:'denied'}], [row]);
  reject([{...older,at:row.at+1}], [row]);
  reject([row], [row,older]);
});
test('native key grammar accepts bracket IDs but rejects path and whitespace', () => {
  for (const value of ['a','x[bot]','source_01','a-b']) assert.equal(isLinkedActivityKey(value),true);
  for (const value of ['', 'a/b','a b',null,17,'a'.repeat(129)]) assert.equal(isLinkedActivityKey(value),false);
});
