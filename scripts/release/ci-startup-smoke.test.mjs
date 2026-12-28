import test from 'node:test';
import assert from 'node:assert/strict';
import { tmpdir } from 'node:os';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import { mkdir, mkdtemp, readFile, rm, writeFile, access, symlink } from 'node:fs/promises';
import { assertHostedRunner, bundleDirectory, selectPackage, smokeEnvironment, installArguments, observeProcess, observeWindowsStartupAndRecovery, locateWindowsInstalledApp, verifyStagedWindowsInstaller, linuxStartupCommand, cleanupSmokeDirectory, validatePackageSize } from './ci-startup-smoke.mjs';

test('Linux starts Xvfb before the bus so portal services inherit the display', () => {
  assert.deepEqual(linuxStartupCommand('/tmp/build with spaces/PandaCode.AppImage'), { command: 'xvfb-run', args: ['--auto-servernum', '--server-args=-screen 0 1440x940x24', 'dbus-run-session', '--', '/tmp/build with spaces/PandaCode.AppImage'] });
});

test('startup packages obey the same 200 MiB publisher size limit', () => {
  for (const size of [1, 200 * 1024 * 1024]) assert.doesNotThrow(() => validatePackageSize(size));
  for (const size of [0, 200 * 1024 * 1024 + 1, NaN]) assert.throws(() => validatePackageSize(size), /size limit/);
});

test('busy Linux runtime cleanup never descends into a portal mount or masks the app failure', async () => {
  const directory = join(tmpdir(), 'pandacode-startup-fixture');
  const primary = new Error('updater initialization failed');
  let recursiveCalls = 0;
  const warnings = [];
  await assert.rejects(async () => {
    try { throw primary; } finally {
      await cleanupSmokeDirectory(directory, { runnerTemp: tmpdir(), platform: 'linux', removeRuntime: async path => { assert.equal(path, join(directory, 'runtime')); throw Object.assign(new Error('busy mount'), { code: 'EBUSY' }); }, removeDirectory: async () => { recursiveCalls++; }, warn: value => warnings.push(value) });
    }
  }, error => error === primary);
  assert.equal(recursiveCalls, 0);
  assert.equal(warnings.length, 1);
});

test('cleanup removes an owned empty-runtime fixture and rejects unrelated paths', async () => {
  const directory = await mkdtemp(join(tmpdir(), 'pandacode-startup-'));
  await mkdir(join(directory, 'runtime'));
  await writeFile(join(directory, 'fixture'), 'disposable');
  await cleanupSmokeDirectory(directory, { runnerTemp: tmpdir(), platform: 'linux' });
  await assert.rejects(access(directory), { code: 'ENOENT' });
  let touched = false;
  await cleanupSmokeDirectory(join(tmpdir(), 'another-directory'), { runnerTemp: tmpdir(), removeDirectory: async () => { touched = true; }, warn: () => {} });
  assert.equal(touched, false);
});

test('file-removal errors are warnings even when the original operation succeeded', async () => {
  const warnings = [];
  await cleanupSmokeDirectory(join(tmpdir(), 'pandacode-startup-fixture'), { runnerTemp: tmpdir(), platform: 'win32', removeDirectory: async () => { throw new Error('cleanup timeout'); }, warn: value => warnings.push(value) });
  assert.equal(warnings.length, 1);
});

test('startup smoke refuses local, self-hosted, and mismatched systems', () => {
  const env = { GITHUB_ACTIONS: 'true', RUNNER_ENVIRONMENT: 'github-hosted', RUNNER_TEMP: tmpdir() };
  assert.doesNotThrow(() => assertHostedRunner(env, 'linux-x86_64', 'linux'));
  assert.doesNotThrow(() => assertHostedRunner(env, 'linux-aarch64', 'linux'));
  for (const invalid of [{}, { ...env, RUNNER_ENVIRONMENT: 'self-hosted' }, { ...env, RUNNER_TEMP: 'relative' }]) assert.throws(() => assertHostedRunner(invalid, 'linux-x86_64', 'linux'), /disposable/);
  assert.throws(() => assertHostedRunner(env, 'linux-x86_64', 'win32'), /matching/);
  assert.throws(() => assertHostedRunner(env, 'darwin-aarch64', 'darwin'), /matching/);
});

test('only the exact target/version package is launched', () => {
  assert.equal(selectPackage(['PandaCode_1.2.3_arm64-setup.exe'], '1.2.3', 'windows-aarch64'), 'PandaCode_1.2.3_arm64-setup.exe');
  assert.equal(selectPackage(['PandaCode_1.2.3_x64-setup.exe', 'PandaCode_1.2.3_x64-setup.exe.sig'], '1.2.3', 'windows-x86_64'), 'PandaCode_1.2.3_x64-setup.exe');
  assert.equal(selectPackage(['PandaCode_1.2.3_amd64.AppImage'], '1.2.3', 'linux-x86_64'), 'PandaCode_1.2.3_amd64.AppImage');
  assert.equal(selectPackage(['PandaCode_1.2.3_aarch64.AppImage'], '1.2.3', 'linux-aarch64'), 'PandaCode_1.2.3_aarch64.AppImage');
  assert.throws(() => selectPackage(['PandaCode_1.2.2_amd64.AppImage'], '1.2.3', 'linux-x86_64'), /exactly one/);
  assert.throws(() => selectPackage(Array(101).fill('PandaCode_1.2.3_amd64.AppImage'), '1.2.3', 'linux-x86_64'), /exactly one/);
});

test('isolated app data and literal NSIS arguments do not inherit credentials', () => {
  const directory = join(tmpdir(), 'startup with spaces');
  const env = smokeEnvironment({ HOME: '/real-user', APPDATA: '/real-data', PATH: 'path', GITHUB_TOKEN: 'secret', ANTHROPIC_API_KEY: 'secret', TAURI_SIGNING_PRIVATE_KEY: 'secret', RUST_LOG: 'info' }, directory);
  assert.equal(env.HOME, join(directory, 'home'));
  assert.equal(env.APPDATA, join(directory, 'roaming'));
  assert.equal(env.XDG_RUNTIME_DIR, join(directory, 'runtime'));
  assert.equal(env.PATH, 'path'); assert.equal(env.GDK_BACKEND, 'x11');
  assert.equal(env.GITHUB_TOKEN, undefined); assert.equal(env.ANTHROPIC_API_KEY, undefined); assert.equal(env.TAURI_SIGNING_PRIVATE_KEY, undefined);
  assert.equal(env.RUST_LOG, 'info');
  assert.deepEqual(installArguments(directory), ['/S', `/D=${directory}`]);
  assert.throws(() => installArguments('bad"path'), /Invalid/);
});

test('startup observation rejects early clean exits, crashes, and missing executables', async () => {
  const options = { env: process.env, cwd: tmpdir(), durationMs: 500, stdio: 'ignore' };
  await assert.rejects(observeProcess(process.execPath, ['-e', 'process.exit(0)'], options), /App exited/);
  await assert.rejects(observeProcess(process.execPath, ['-e', 'process.exit(42)'], options), /42/);
  await assert.rejects(observeProcess(join(tmpdir(), 'nonexistent-pandacode-smoke-executable'), [], options), /ENOENT/);
});

test('startup observation stops a surviving fixture and bounds installer execution', async () => {
  const options = { env: process.env, cwd: tmpdir(), durationMs: 200, stdio: 'ignore' };
  const directory = await mkdtemp(join(tmpdir(), 'pandacode-smoke-test-'));
  try {
    const pidFile = join(directory, 'pid');
    await observeProcess(process.execPath, ['-e', 'require("node:fs").writeFileSync(process.argv[1], String(process.pid)); setInterval(() => {}, 1000)', pidFile], { ...options, durationMs: 1000 });
    const pid = Number(await readFile(pidFile, 'utf8'));
    assert.throws(() => process.kill(pid, 0), { code: 'ESRCH' }, 'the observed process must be gone before returning');
  } finally {
    await rm(directory, { recursive: true, force: true });
  }
  await observeProcess(process.execPath, ['-e', 'process.exit(0)'], { ...options, durationMs: 1000, expectExit: true });
  await assert.rejects(observeProcess(process.execPath, ['-e', 'setInterval(() => {}, 1000)'], { ...options, expectExit: true }), /timeout/);
});

for (const kind of ['valid', 'mismatched-bytes', 'wrong-hash', 'missing-sidecar', 'wrong-filename']) {
  test(`Windows staged installer checksum: ${kind}`, async t => {
    const directory = await mkdtemp(join(tmpdir(), 'pandacode-staged-checksum-'));
    t.after(() => rm(directory, { recursive: true, force: true }));
    const bundle = join(directory, 'PandaCode_0.3.108_x64-setup.exe');
    const staged = join(directory, 'PandaCode-Windows-x64-setup.exe');
    const originalBytes = 'inert bundle fixture';
    const stagedBytes = kind === 'mismatched-bytes' ? 'different inert fixture' : originalBytes;
    await writeFile(bundle, originalBytes);
    await writeFile(staged, stagedBytes);
    const hash = createHash('sha256').update(stagedBytes).digest('hex');
    const declaredHash = kind === 'wrong-hash' ? '0'.repeat(64) : hash;
    const declaredName = kind === 'wrong-filename' ? 'other-setup.exe' : 'PandaCode-Windows-x64-setup.exe';
    if (kind !== 'missing-sidecar') await writeFile(`${staged}.sha256`, `${declaredHash}  ${declaredName}\n`);
    if (kind === 'valid') assert.equal(await verifyStagedWindowsInstaller(bundle, staged), hash);
    else await assert.rejects(verifyStagedWindowsInstaller(bundle, staged), kind === 'mismatched-bytes'
      ? /Staged Windows installer bytes do not match the startup smoke bundle/
      : kind === 'missing-sidecar'
        ? /Staged Windows installer SHA-256 sidecar is missing/
        : /Staged Windows installer SHA-256 sidecar does not match the artifact/);
  });
}

for (const kind of ['valid', 'mismatched-bytes', 'wrong-hash', 'missing-sidecar', 'wrong-filename']) {
  test(`Linux staged AppImage checksum: ${kind}`, async t => {
    const { verifyStagedLinuxInstaller } = await import('./ci-startup-smoke.mjs');
    assert.equal(typeof verifyStagedLinuxInstaller, 'function', 'Linux staged artifact verifier must exist');
    const directory = await mkdtemp(join(tmpdir(), 'pandacode-linux-staged-checksum-'));
    t.after(() => rm(directory, { recursive: true, force: true }));
    const bundle = join(directory, 'PandaCode_1.2.3_amd64.AppImage');
    const staged = join(directory, 'PandaCode-Linux-x86_64.AppImage');
    const original = 'inert Linux AppImage fixture';
    await writeFile(bundle, original);
    const bytes = kind === 'mismatched-bytes' ? 'different inert fixture' : original;
    await writeFile(staged, bytes);
    const hash = createHash('sha256').update(bytes).digest('hex');
    const declaredHash = kind === 'wrong-hash' ? '0'.repeat(64) : hash;
    const declaredName = kind === 'wrong-filename' ? 'other.AppImage' : 'PandaCode-Linux-x86_64.AppImage';
    if (kind !== 'missing-sidecar') await writeFile(`${staged}.sha256`, `${declaredHash}  ${declaredName}\n`);
    if (kind === 'valid') assert.equal(await verifyStagedLinuxInstaller(bundle, staged), hash);
    else await assert.rejects(verifyStagedLinuxInstaller(bundle, staged), kind === 'mismatched-bytes'
      ? /Staged Linux AppImage bytes do not match the startup smoke bundle/
      : kind === 'missing-sidecar'
        ? /Staged Linux AppImage SHA-256 sidecar is missing/
        : /Staged Linux AppImage SHA-256 sidecar does not match the artifact/);
  });
}

test('Linux staged AppImage guard runs before the packaged startup observation', async () => {
  const source = await readFile(new URL('./ci-startup-smoke.mjs', import.meta.url), 'utf8');
  const main = source.slice(source.indexOf('async function main() {'));
  const beforePreparation = main.slice(0, main.indexOf('const directory = await mkdtemp'));
  assert.match(beforePreparation, /(?:if|else if) \(target\.startsWith\('linux-'\)\) \{[\s\S]*?await verifyStagedLinuxInstaller\(installer, join\(releaseDirectory\(version\), config\.asset\)\)/);
  const guard = main.indexOf('await verifyStagedLinuxInstaller(');
  const launch = main.indexOf('await observeProcess(command, args,');
  assert.ok(guard >= 0 && launch > guard, 'verify staged AppImage before the existing Linux startup observation');
});

for (const kind of ['valid', 'missing', 'directory', 'empty']) {
  test(`Windows installed companion package presence: ${kind}`, async t => {
    const directory = await mkdtemp(join(tmpdir(), 'pandacode-installed-inventory-'));
    t.after(() => rm(directory, { recursive: true, force: true }));
    const app = join(directory, 'PandaCode.exe');
    const companion = join(directory, 'pandacode-mcp.exe');
    // Inert files only: this contract checks the installed tree, not execution.
    await writeFile(app, 'fixture app');
    if (kind === 'directory') await mkdir(companion);
    else if (kind === 'empty') await writeFile(companion, '');
    else if (kind === 'valid') await writeFile(companion, 'fixture companion');
    if (kind === 'valid') assert.equal(await locateWindowsInstalledApp(directory), app);
    else await assert.rejects(locateWindowsInstalledApp(directory), kind === 'missing'
      ? /NSIS did not install exactly one expected MCP companion/
      : /Installed MCP companion .* is not a regular non-empty file/);
  });
}

for (const kind of ['directory', 'empty', 'symlink']) {
  test(`Windows installed app package presence: ${kind}`, async t => {
    const directory = await mkdtemp(join(tmpdir(), 'pandacode-installed-app-inventory-'));
    t.after(() => rm(directory, { recursive: true, force: true }));
    const app = join(directory, 'PandaCode.exe');
    // Keep the companion valid; the malformed app must fail before startup.
    await writeFile(join(directory, 'pandacode-mcp.exe'), 'fixture companion');
    if (kind === 'directory') await mkdir(app);
    else if (kind === 'empty') await writeFile(app, '');
    else {
      const target = join(directory, 'fixture-app');
      await writeFile(target, 'inert app fixture');
      try {
        await symlink(target, app, 'file');
      } catch (error) {
        if (!['EPERM', 'EACCES', 'ENOSYS', 'ENOTSUP', 'EOPNOTSUPP'].includes(error.code)) throw error;
        t.skip('File symlink creation is unavailable on this platform.');
        return;
      }
    }
    await assert.rejects(locateWindowsInstalledApp(directory), /Installed PandaCode app .* is not a regular non-empty file/);
  });
}

test('Windows installer smoke probes first launch and recovery with the same isolated profile', async () => {
  const env = { APPDATA: 'isolated-app-data' };
  const cwd = 'isolated-working-directory';
  const calls = [];
  await observeWindowsStartupAndRecovery('installed/PandaCode.exe', env, cwd, async (exe, args, options) => {
    calls.push({ exe, args, options });
  });
  assert.equal(calls.length, 2);
  for (const call of calls) {
    assert.equal(call.exe, 'installed/PandaCode.exe');
    assert.deepEqual(call.args, []);
    assert.equal(call.options.env, env);
    assert.equal(call.options.cwd, cwd);
    assert.equal(call.options.durationMs, 30_000);
    assert.equal(call.options.expectExit, undefined);
  }
  let attempted = 0;
  await assert.rejects(
    observeWindowsStartupAndRecovery('installed/PandaCode.exe', env, cwd, async () => {
      attempted++;
      if (attempted === 2) throw new Error('App exited during the startup check (1).');
    }),
    /Windows packaged restart after forced termination: App exited/,
  );
  assert.equal(attempted, 2);
});

test('the startup check looks for the installer where the build leaves it', () => {
  assert.equal(bundleDirectory('windows-x86_64', '/repo'), join('/repo', 'src-tauri/target', 'x86_64-pc-windows-msvc', 'release/bundle', 'nsis'));
  assert.equal(bundleDirectory('linux-x86_64', '/repo'), join('/repo', 'src-tauri/target', 'x86_64-unknown-linux-gnu', 'release/bundle', 'appimage'));
});
