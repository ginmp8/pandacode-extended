import { readFileSync, realpathSync, writeFileSync, createReadStream } from 'node:fs';
import { createHash } from 'node:crypto';

async function identity(executable) {
  const path = realpathSync(executable);
  const hash = createHash('sha256');
  for await (const chunk of createReadStream(path)) hash.update(chunk);
  return { path, sha256: hash.digest('hex') };
}

const [mode, first, second] = process.argv.slice(2);
if (mode === 'record') {
  const artifacts = readFileSync(first, 'utf8').split('\n').filter(Boolean).map(JSON.parse)
    .filter(a => a.reason === 'compiler-artifact' && a.target?.name === 'pandacode_lib' && Array.isArray(a.target.kind) && a.target.kind.some(kind => kind === 'lib' || kind === 'rlib') && a.profile?.test === true && typeof a.executable === 'string');
  if (artifacts.length !== 1) throw new Error(`release audio: expected exactly one library test executable; found ${artifacts.length}`);
  writeFileSync(second, JSON.stringify(await identity(artifacts[0].executable)));
} else if (mode === 'verify') {
  const expected = JSON.parse(readFileSync(first, 'utf8'));
  const actual = await identity(second);
  if (actual.path !== expected.path || actual.sha256 !== expected.sha256) throw new Error('release audio: executable changed since compile-only phase');
  console.log('release audio: verified executable; starting test at', new Date().toISOString());
} else {
  throw new Error('release audio: expected record or verify');
}
