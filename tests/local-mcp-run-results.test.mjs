import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DatabaseSync } from 'node:sqlite';

// Execute the actual migration, flush binding and paged read SQL without building Tauri.
function sql(file, prefix) {
  const source = readFileSync(new URL('../src-tauri/src/' + file + '.rs', import.meta.url), 'utf8');
  const start = source.indexOf('"' + prefix);
  assert.ok(start >= 0, prefix);
  return source.slice(start + 1, source.indexOf('"', start + 1));
}

test('run-filtered answers survive consecutive turns and exclude unattributed messages', () => {
  const db = new DatabaseSync(':memory:');
  db.exec(`CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id, role, content, created_at);
    CREATE TABLE local_mcp_runs(run_id TEXT PRIMARY KEY, session_id, dispatched_at, outcome);
    INSERT INTO local_mcp_runs VALUES ('a','task',1,NULL),('b','task',NULL,NULL);`);
  db.exec(sql('storage', 'CREATE TABLE IF NOT EXISTS local_mcp_run_results'));
  const bind = db.prepare(sql('lib', 'INSERT INTO local_mcp_run_results'));
  const read = db.prepare(sql('local_mcp/task_observation', 'SELECT id,CASE WHEN length(CAST(content AS BLOB))<=?3'));
  function save(run, text) {
    db.prepare("INSERT INTO messages(session_id,role,content,created_at) VALUES('task','assistant',?,1)").run(text);
    bind.run({ '?1': run, '?2': 'task' });
  }
  const answers = run => read.all({ '?1':'task', '?2':0, '?3':65536, '?4':5, '?5':0, '?6':run }).map(row => row.id);
  save('a', 'first');
  save('b', 'before dispatch');
  db.exec("UPDATE local_mcp_runs SET outcome='completed' WHERE run_id='a'; UPDATE local_mcp_runs SET dispatched_at=2 WHERE run_id='b'");
  save('a', 'late');
  save('b', 'second');
  assert.deepEqual(answers('a'), [1]);
  assert.deepEqual(answers('b'), [4]);
  assert.deepEqual(answers(null), [1,2,3,4]);
  db.close();
});
