import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';

const read = name => readFileSync(new URL('../src-tauri/src/local_mcp/' + name + '.rs', import.meta.url), 'utf8');

// Exercise the actual SQLite statements selected by the adapter, not a
// separately implemented pagination algorithm. Native tests cover cursor
// decoding, authorization and the complete response.
function fixture() {
  const source = read('task_observation') + read('service');
  const legacy = source.match(/"SELECT id,title,status,task_stage,updated_at(?:,created_at)? FROM sessions WHERE project_id=\?1[\s\S]*?ORDER BY updated_at DESC,id DESC LIMIT \?2 OFFSET \?3"/)?.[0];
  const stable = source.match(/"SELECT id,title,status,task_stage,updated_at,created_at FROM sessions\s+WHERE project_id=\?1[^"]*?ORDER BY created_at DESC,id DESC LIMIT \?4"/)?.[0];
  assert.ok(legacy, 'legacy query must remain supported');
  const db = new DatabaseSync(':memory:');
  db.exec(`CREATE TABLE sessions (id TEXT PRIMARY KEY,project_id TEXT,title TEXT,status TEXT,task_stage TEXT,updated_at INTEGER,created_at INTEGER,archived INTEGER,draft INTEGER);
    CREATE TABLE architect_workers (session_id TEXT);
    INSERT INTO sessions VALUES ('a','p','a','idle','pending',10,10,0,0),('b','p','b','idle','pending',20,20,0,0),('c','p','c','idle','pending',20,20,0,0),('d','p','d','idle','pending',40,40,0,0),('worker','p','worker','idle','pending',90,90,0,0),('archived','p','archived','idle','pending',90,90,1,0),('draft','p','draft','idle','pending',90,90,0,1),('foreign','q','foreign','idle','pending',90,90,0,0);
    INSERT INTO architect_workers VALUES ('worker');`);
  const page = (after, offset) => stable
    ? db.prepare(JSON.parse(stable.replaceAll('\n',' '))).all('p',after?.created_at ?? null,after?.id ?? '',2)
    : db.prepare(JSON.parse(legacy.replaceAll('\n',' '))).all('p',2,offset);
  return {db,page};
}

test('task continuation does not duplicate or omit older tasks after updates or newer insertions', () => {
  const {db,page} = fixture();
  try {
    const first = page(null,0);
    assert.deepEqual(first.map(row=>row.id),['d','c']);
    db.exec("UPDATE sessions SET updated_at=100 WHERE id='a'; INSERT INTO sessions VALUES ('new','p','new','idle','pending',101,101,0,0)");
    const next = page(first.at(-1),2);
    assert.deepEqual(next.map(row=>row.id),['b','a']);
    assert.deepEqual(page(next.at(-1),4).map(row=>row.id),[]);
  } finally {db.close();}
});
