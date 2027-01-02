import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile, readdir } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { resolve, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { reconciliationCandidate } from './resolve-release-identity.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const read = path => readFile(resolve(root, path), 'utf8');
const json = async path => JSON.parse(await read(path));
const gitSha = content => {
  const bytes = Buffer.from(content, 'utf8');
  return createHash('sha1').update(`blob ${bytes.length}\0`).update(bytes).digest('hex');
};
function cargoVersion(content, packageName) {
  const sections = content.split(/(?=^\[(?:\[)?[a-z][^\n]*\])/m);
  const section = sections.find(s => s.startsWith(packageName ? '[[package]]' : '[package]') && (!packageName || new RegExp(`^name = "${packageName}"$`, 'm').test(s)));
  return section?.match(/^version = "([^"]+)"/m)?.[1];
}
const semver = /^\d+\.\d+\.\d+$/;
const cmp = (a, b) => a.split('.').map(Number).reduce((r, n, i) => r || n - Number(b.split('.')[i]), 0);

test('application identity matches pinned upstream source release', async () => {
  const source = await json('docs/extended/upstream/source-baseline.json');
  assert.equal(source.source_fork, 'ginmp8/pandacode');
  assert.match(source.version, semver);
  assert.match(source.release_sha, /^[a-f0-9]{40}$/);
  assert.match(source.tree_sha, /^[a-f0-9]{40}$/);
  const pkg = await json('package.json');
  const lock = await json('package-lock.json');
  const tauri = await json('src-tauri/tauri.conf.json');
  const cargo = await read('src-tauri/Cargo.toml');
  const cargoLock = await read('src-tauri/Cargo.lock');
  const values = {
    'package.json': pkg.version,
    'package-lock.json root': lock.version,
    'package-lock.json packages[""]': lock.packages?.['']?.version,
    'src-tauri/Cargo.toml': cargoVersion(cargo),
    'src-tauri/Cargo.lock pandacode': cargoVersion(cargoLock, 'pandacode'),
    'src-tauri/tauri.conf.json': tauri.version,
  };
  const candidate = reconciliationCandidate(source);
  const expected = candidate?.version ?? source.version;
  if (candidate) assert.ok(cmp(candidate.version, source.version) > 0, 'candidate must advance the verified baseline');
  for (const [path, actual] of Object.entries(values)) assert.equal(actual, expected, `${path} must match pinned application identity ${expected}`);
});

test('historical release notes and dates retain original upstream Git blobs', async () => {
  const source = await json('docs/extended/upstream/source-baseline.json');
  // History-only imports do not advance the fully reconciled application baseline.
  const history = source.release_history ?? source;
  assert.match(history.version, semver);
  assert.match(history.release_sha, /^[a-f0-9]{40}$/);
  assert.match(history.tree_sha, /^[a-f0-9]{40}$/);
  assert.ok(cmp(history.version, source.version) >= 0, 'history must not precede the application baseline');
  if (history.version === source.version) {
    assert.equal(history.release_sha, source.release_sha);
    assert.equal(history.tree_sha, source.tree_sha);
    assert.deepEqual(history.release_notes, source.release_notes);
    assert.equal(history.release_dates_sha, source.release_dates_sha);
  }
  const releases = (await readdir(resolve(root, 'releases'))).filter(x => x.endsWith('.md') && semver.test(x.slice(0, -3))).map(x => x.slice(0, -3)).sort(cmp);
  assert.equal(releases.at(-1), history.version, 'latest historical release should match the pinned history version');
  assert.deepEqual(releases, Object.keys(history.release_notes).sort(cmp), 'every historical note must be pinned, with no extra or missing files');
  for (const version of Object.keys(source.release_notes)) assert.ok(Object.hasOwn(history.release_notes, version), `history must retain release ${version}`);
  for (const [version, hash] of Object.entries(history.release_notes)) {
    assert.match(hash, /^[a-f0-9]{40}$/);
    const note = await read(`releases/${version}.md`);
    assert.ok(note.trim());
    assert.equal(gitSha(note), hash, `release notes ${version} must match pinned original`);
  }
  const dates = await read('website/src/data/release-dates.json');
  assert.match(JSON.parse(dates)[history.version], /^\d{4}-\d{2}-\d{2}$/);
  assert.equal(gitSha(dates), history.release_dates_sha, 'release dates must match pinned original');
});
