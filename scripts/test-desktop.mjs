import { readdirSync } from 'node:fs';
import { spawnSync } from 'node:child_process';

// The desktop milestone leaves PandaOS unavailable (issue #164).
export const isDesktopUnit = name =>
  name.endsWith('.test.mjs') &&
  !name.startsWith('pandaos-') &&
  name !== 'preview-relay-attempt.test.mjs';

const args = process.argv.slice(2);
const root = readdirSync(new URL('../tests/', import.meta.url)).filter(isDesktopUnit).map(file => 'tests/' + file);
const transcript = readdirSync(new URL('../tests/transcript-scroll/', import.meta.url)).filter(isDesktopUnit).map(file => 'tests/transcript-scroll/' + file);
const tests = [...root, ...transcript].sort();
if (!tests.length) throw new Error('No desktop test files selected.');
if (args[0] === '--list') console.log(tests.join('\n'));
else {
  console.log('Desktop unit tests: PandaOS disabled / out of scope (issue #164).');
  const result = spawnSync(process.execPath, ['--test', ...args, ...tests], { stdio: 'inherit' });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}
