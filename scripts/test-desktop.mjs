import { readdirSync } from 'node:fs';
import { spawnSync } from 'node:child_process';

// The desktop milestone leaves PandaOS unavailable (issue #164).
export const isDesktopUnit = name =>
  name.endsWith('.test.mjs') &&
  !name.startsWith('pandaos-') &&
  name !== 'preview-relay-attempt.test.mjs';

const args = process.argv.slice(2);
const tests = readdirSync(new URL('../tests/', import.meta.url)).filter(isDesktopUnit).sort();
if (!tests.length) throw new Error('No desktop test files selected.');
if (args[0] === '--list') console.log(tests.join('\n'));
else {
  console.log('Desktop unit tests: PandaOS disabled / out of scope (issue #164).');
  const result = spawnSync(process.execPath, ['--test', ...args, ...tests.map(file => 'tests/' + file)], { stdio: 'inherit' });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}
