import {
  appendFileSync, closeSync, constants, fstatSync, lstatSync, mkdirSync,
  openSync, readdirSync, readSync, writeFileSync,
} from 'node:fs';
import { join } from 'node:path';
import { CAPTURE_HEALTH_NAME, MAX_BYTES, validateCaptureHealth } from '../tests/helpers/capture-health.ts';

export const MAX_TOTAL_BYTES = 32 * 1024 * 1024;

const sameIdentity = (a, b) => a && b && a.dev === b.dev && a.ino === b.ino;
const sameDirectory = (path, before) => {
  const after = lstatSync(path, { throwIfNoEntry: false });
  return after?.isDirectory() && sameIdentity(before, after);
};
const sameFile = (a, b) => b.isFile() && b.nlink === 1 && sameIdentity(a, b) &&
  a.size === b.size && a.mtimeMs === b.mtimeMs && a.ctimeMs === b.ctimeMs;

// Runs after the Playwright process exits, not against a live untrusted writer.
// Reject observed path replacement/symlinks and copy only decoded allowlisted data.
function readSummary(root, rootEntry, dir) {
  let fd;
  try {
    if (!sameDirectory(root, rootEntry)) return;
    const dirEntry = lstatSync(dir);
    if (!dirEntry.isDirectory()) return;
    const path = join(dir, CAPTURE_HEALTH_NAME);
    const entry = lstatSync(path);
    if (!entry.isFile() || entry.nlink !== 1 || entry.size > MAX_BYTES) return;
    fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const file = fstatSync(fd);
    if (!sameFile(entry, file) || file.size > MAX_BYTES) return;
    const buffer = Buffer.alloc(MAX_BYTES + 1);
    const length = readSync(fd, buffer);
    if (length !== file.size || length > MAX_BYTES ||
        !sameFile(file, fstatSync(fd)) || !sameFile(file, lstatSync(path)) ||
        !sameDirectory(dir, dirEntry) || !sameDirectory(root, rootEntry)) return;
    const value = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(buffer.subarray(0, length)));
    if (validateCaptureHealth(value)) return Buffer.from(JSON.stringify(value));
  } catch {
    // Missing, unreadable or malformed diagnostics are skipped without logging input.
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
}

export function collect(root, stage, budget = MAX_TOTAL_BYTES) {
  if (!Number.isSafeInteger(budget) || budget < 0 || budget > MAX_TOTAL_BYTES) {
    throw new RangeError('Invalid collection budget');
  }
  if (lstatSync(stage, { throwIfNoEntry: false })) throw new Error('Staging already exists');
  const rootEntry = lstatSync(root, { throwIfNoEntry: false });
  if (!rootEntry?.isDirectory()) return 0;

  let count = 0;
  for (const name of readdirSync(root).sort()) {
    if (!name.startsWith('bots-channels-')) continue;
    const data = readSummary(root, rootEntry, join(root, name));
    if (!data || data.length > budget) continue;
    if (!count) mkdirSync(stage, { mode: 0o700 });
    writeFileSync(join(stage, `summary-${++count}.json`), data, { flag: 'wx', mode: 0o600 });
    budget -= data.length;
    if (!budget) break;
  }
  return count;
}

if (import.meta.main) {
  try {
    const stage = join(process.env.RUNNER_TEMP, 'channel-capture-health');
    if (collect('test-results', stage)) {
      appendFileSync(process.env.GITHUB_OUTPUT, 'has_summaries=true\n');
    }
  } catch {
    process.exitCode = 1;
  }
}
