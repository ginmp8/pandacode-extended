import test from 'node:test';
import assert from 'node:assert/strict';
import { requireLinkedActivityRows, requireLinkedActivityPage, isLinkedActivityKey } from '../src/superagent-linked-activity.ts';

const subjects = ['issue:42'];
const pullSubjects = ['pull:42'];
const row = {sourceId:'source', deliveryId:'receipt-002', at:1700000000000,
  subjectKey:'issue:42', decision:'observed_permitted', eventKind:'issues.opened'};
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

test('linked receipt event kind must be renderable before the page is committed', () => {
  for (const eventKind of [undefined,null,17,{},'']) reject([{...row,eventKind}]);
});
test('linked receipt rejects malformed commit sidecars on initial and continuation pages', () => {
  for (const sha of [17,{},['abc'],'invalid','a'.repeat(39),'g'.repeat(40)]) {
    assert.throws(() => requireLinkedActivityRows([{...row,subjectKey:'pull:42',
      eventKind:'pull_request_review.submitted',reviewCommitSha:sha}],pullSubjects),
      /Invalid native linked activity page/);
    assert.throws(() => requireLinkedActivityRows([{...older,subjectKey:'pull:42',
      eventKind:'check_run.completed',checkHeadSha:sha}],pullSubjects,
      [{...row,subjectKey:'pull:42',eventKind:'pull_request.opened'}]),
      /Invalid native linked activity page/);
  }
});
test('linked receipt permits legacy absent sidecars and valid native commit identities', () => {
  const sha = '0123456789012345678901234567890123456789';
  const review = {...row,subjectKey:'pull:42',eventKind:'pull_request_review.submitted',reviewCommitSha:sha};
  const check = {...older,subjectKey:'pull:42',eventKind:'check_run.completed',checkHeadSha:sha};
  assert.deepEqual(requireLinkedActivityRows([review,check],pullSubjects),[review,check]);
  const legacy = {...row,subjectKey:'pull:42',eventKind:'check_run.completed'};
  assert.deepEqual(requireLinkedActivityRows([legacy],pullSubjects),[legacy]);
});

// Native events.rs reads limit + 1, truncates to 50, and emits nextCursor
// only when another row exists. An absent cursor is the native terminal shape.
const continuationRows = Array.from({length:50}, (_, i) => ({...row,
  deliveryId:'older-'+String(50-i).padStart(2,'0'), at:row.at-i-1}));
const cursorOf = ({at,sourceId,deliveryId}) => ({at,sourceId,deliveryId});

test('linked continuation rejects malformed terminal cursors instead of reporting end of history', () => {
  for (const nextCursor of [false, 0, '', true, 'cursor', [], {}]) {
    assert.throws(() => requireLinkedActivityPage({decisions:[older],nextCursor},subjects,[row]),
      /Native linked activity continuation is inconsistent/);
  }
});
test('linked continuation rejects a short page claiming more native rows', () => {
  assert.throws(() => requireLinkedActivityPage({decisions:[older],nextCursor:cursorOf(older)},subjects,[row]),
    /Native linked activity continuation is inconsistent/);
});
test('linked continuation accepts exact full pages and native terminal shapes', () => {
  const last = continuationRows.at(-1);
  assert.deepEqual(requireLinkedActivityPage({decisions:continuationRows,nextCursor:cursorOf(last)},subjects,[row]),
    {rows:continuationRows,hasMore:true});
  for (const decisions of [[],[older],continuationRows]) {
    for (const terminal of [{decisions}, {decisions,nextCursor:null}]) {
      assert.deepEqual(requireLinkedActivityPage(terminal,subjects,[row]),{rows:decisions,hasMore:false});
    }
  }
});
test('linked continuation rejects mismatched cursor identity and foreign or repeated rows', () => {
  const last = continuationRows.at(-1);
  for (const nextCursor of [{...cursorOf(last),at:last.at-1}, {...cursorOf(last),sourceId:'other'},
      {...cursorOf(last),deliveryId:'wrong'}]) {
    assert.throws(() => requireLinkedActivityPage({decisions:continuationRows,nextCursor},subjects,[row]),
      /Native linked activity continuation is inconsistent/);
  }
  for (const decisions of [[row],[{...older,subjectKey:'issue:43'}]]) {
    assert.throws(() => requireLinkedActivityPage({decisions},subjects,[row]),/Invalid native linked activity page/);
  }
});
