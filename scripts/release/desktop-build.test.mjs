import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import * as release from './build.mjs';
import { appImageBundleOptions } from './common.mjs';

const { buildPlan, builtArtifact, checksumLine, macosSigning } = release;

const env = { PANDACODE_LICENSE_PUBLIC_KEY: 'stale', PANDACODE_UPDATE_PUBLIC_KEY: 'stale', TAURI_SIGNING_PRIVATE_KEY: 'stale', APPLE_ID: 'someone', APPLE_SIGNING_IDENTITY: 'Developer ID Application: Someone', PATH: 'test-path' };
const config = plan => JSON.parse(plan.args.at(-1));

test('Cargo selects the desktop main while Windows bundles one MCP adapter', () => {
  const root = fileURLToPath(new URL('../..', import.meta.url));
  const metadata = JSON.parse(execFileSync('cargo', [
    'metadata', '--locked', '--no-deps', '--format-version', '1',
    '--manifest-path', join(root, 'src-tauri', 'Cargo.toml'),
  ], { cwd: root, encoding: 'utf8' }));
  const app = metadata.packages.find(pkg => pkg.name === 'pandacode');
  assert.ok(app, 'Cargo metadata includes the desktop package');
  assert.equal(app.default_run, 'pandacode');
  assert.deepEqual(app.features.default, [], 'the adapter feature is opt-in');
  const bins = app.targets.filter(target => target.kind.includes('bin'));
  assert.deepEqual(bins.map(target => target.name).sort(), ['pandacode', 'pandacode-mcp']);
  const adapter = bins.find(target => target.name === 'pandacode-mcp');
  assert.deepEqual(adapter['required-features'], ['mcp-adapter']);
  assert.deepEqual(bins.find(target => target.name === 'pandacode')['required-features'] ?? [], []);

  for (const [target, arch, triple] of [
    ['windows-x86_64', 'x64', 'x86_64-pc-windows-msvc'],
    ['windows-aarch64', 'arm64', 'aarch64-pc-windows-msvc'],
  ]) {
    const externalBin = config(buildPlan(target, {}, 'win32', arch)).bundle.externalBin;
    assert.equal(externalBin.length, 1, `${target} bundles exactly one adapter`);
    assert.deepEqual(externalBin, [`target/${triple}/release/pandacode-mcp`]);
    const tauriArgs = buildPlan(target, {}, 'win32', arch).args;
    assert.equal(tauriArgs.includes('--features'), false, 'Tauri desktop builds do not enable the adapter');
    assert.equal(tauriArgs.some(value => value.includes('mcp-adapter')), false);
  }
});

test('builds require the native host and never forward old license keys or Apple variables to Windows and Linux', () => {
  for (const [target, platform] of [['windows-x86_64', 'win32'], ['windows-aarch64', 'win32'], ['linux-x86_64', 'linux']]) {
    const arch = target === 'windows-aarch64' ? 'arm64' : 'x64';
    const plan = buildPlan(target, env, platform, arch);
    for (const name of ['APPLE_ID', 'APPLE_SIGNING_IDENTITY', 'PANDACODE_LICENSE_PUBLIC_KEY', 'PANDACODE_UPDATE_PUBLIC_KEY']) assert.equal(plan.env[name], undefined, name);
    assert.equal(plan.env.PATH, 'test-path');
    assert.equal(plan.signing.mode, 'unsigned');
    // The update signing key is the one secret a build needs: it signs the in-app update file.
    assert.equal(plan.env.TAURI_SIGNING_PRIVATE_KEY, 'stale');
    assert.equal(config(plan).bundle.createUpdaterArtifacts, true);
    assert.equal(config(buildPlan(target, { PATH: 'p' }, platform, arch)).bundle.createUpdaterArtifacts, false);
    assert.equal(config(plan).plugins, undefined);
    assert.throws(() => buildPlan(target, env, 'darwin', 'arm64'), /native/);
  }
  assert.throws(() => buildPlan('darwin-aarch64', env, 'darwin', 'x64'), /native/);
  assert.throws(() => buildPlan('darwin-x86_64', env, 'darwin', 'arm64'), /native/);
  assert.ok(buildPlan('darwin-x86_64', { PATH: 'p' }, 'darwin', 'x64').args.includes('x86_64-apple-darwin'));
  assert.equal(env.APPLE_ID, 'someone', 'the caller environment is unchanged');
});

test('Windows installs per user, bootstraps WebView2 and links the C++ runtime statically', () => {
  for (const [target, arch, triple] of [
    ['windows-x86_64', 'x64', 'x86_64-pc-windows-msvc'],
    ['windows-aarch64', 'arm64', 'aarch64-pc-windows-msvc'],
  ]) {
    const plan = buildPlan(target, { ...env, STATIC_VCRUNTIME: 'false' }, 'win32', arch);
    assert.equal(plan.env.STATIC_VCRUNTIME, 'true');
    assert.deepEqual(config(plan).bundle.windows.webviewInstallMode, { type: 'downloadBootstrapper', silent: true });
    assert.equal(config(plan).bundle.windows.nsis.installMode, 'currentUser');
    assert.deepEqual(config(plan).bundle.externalBin, [`target/${triple}/release/pandacode-mcp`]);
    assert.equal(config(plan).build.beforeBuildCommand, null, 'Windows builds the frontend before the adapter');
  }
  const linux = buildPlan('linux-x86_64', { STATIC_VCRUNTIME: 'false' }, 'linux', 'x64');
  assert.equal(config(linux).bundle.externalBin, undefined);
  assert.equal(linux.env.STATIC_VCRUNTIME, 'false');
});

test('Windows companion staging exposes the binary only during the bundle', async (t) => {
  const dir = await mkdtemp(join(tmpdir(), 'pandacode-release-helper-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const source = join(dir, 'pandacode-mcp.exe');
  const staged = join(dir, 'pandacode-mcp-x86_64-pc-windows-msvc.exe');
  await writeFile(source, 'companion fixture');

  const readStaged = () => readFile(staged, 'utf8');
  assert.equal(await release.withStagedMcpSidecar(source, staged, readStaged), 'companion fixture');
  await assert.rejects(readStaged, { code: 'ENOENT' });
  await assert.rejects(
    release.withStagedMcpSidecar(source, staged, async () => {
      assert.equal(await readStaged(), 'companion fixture');
      throw new Error('fixture bundle failed');
    }),
    /fixture bundle failed/,
  );
  await assert.rejects(readStaged, { code: 'ENOENT' });

  await writeFile(staged, 'other build');
  await assert.rejects(release.withStagedMcpSidecar(source, staged, () => assert.fail('bundle ran')), { code: 'EEXIST' });
  assert.equal(await readStaged(), 'other build');
  assert.equal(await readFile(source, 'utf8'), 'companion fixture');
});

test('Windows builds the frontend, then the locked adapter, then the installer', async (t) => {
  const targetRoot = await mkdtemp(join(tmpdir(), 'pandacode-release-order-'));
  t.after(() => rm(targetRoot, { recursive: true, force: true }));
  const triple = 'x86_64-pc-windows-msvc';
  const env = { CARGO_TARGET_DIR: targetRoot };
  const target = join(targetRoot, triple, 'release');
  const order = [];
  await release.buildWindowsWithMcp({ triple }, env, async () => {
    order.push('bundle');
    assert.equal(await readFile(join(target, `pandacode-mcp-${triple}.exe`), 'utf8'), 'locked adapter');
  }, async (command, args, options) => {
    order.push(command);
    assert.equal(options.env, env);
    if (command === 'npm') {
      assert.deepEqual(args, ['run', 'build']);
    } else {
      assert.equal(command, 'cargo');
      assert.ok(args.includes('--locked'));
      assert.deepEqual(args.slice(args.indexOf('--features'), args.indexOf('--features') + 2), ['--features', 'mcp-adapter']);
      assert.deepEqual(args.slice(-4), ['--target', triple, '--bin', 'pandacode-mcp']);
      assert.match(args[args.indexOf('--manifest-path') + 1], /src-tauri[/\\]Cargo\.toml$/);
      await mkdir(target, { recursive: true });
      await writeFile(join(target, 'pandacode-mcp.exe'), 'locked adapter');
    }
  });
  assert.deepEqual(order, ['npm', 'cargo', 'bundle']);
});

test('Linux bundles the external-link helper without changing Mac or Windows bundles', () => {
  const expected = { linux: { appimage: { files: { '/usr/bin/xdg-open': '/usr/bin/xdg-open' } } } };
  assert.deepEqual(appImageBundleOptions('linux-x86_64'), expected);
  assert.deepEqual(appImageBundleOptions('linux-aarch64'), expected);
  assert.deepEqual(config(buildPlan('linux-x86_64', env, 'linux', 'x64')).bundle.linux, expected.linux);
  assert.deepEqual(appImageBundleOptions('darwin-aarch64'), {});
  assert.equal(config(buildPlan('windows-x86_64', env, 'win32', 'x64')).bundle.linux, undefined);
});

test('macOS falls back to an ad-hoc signature and drops partial Apple credentials', () => {
  const plan = buildPlan('darwin-aarch64', { APPLE_ID: 'someone', PATH: 'p' }, 'darwin', 'arm64');
  assert.equal(plan.signing.mode, 'adhoc');
  assert.equal(plan.env.APPLE_SIGNING_IDENTITY, '-');
  assert.equal(plan.env.APPLE_ID, undefined);
  assert.equal(config(plan).bundle.macOS.signingIdentity, '-');
  assert.ok(plan.args.includes('app,dmg'));
});

test('Developer ID signing requires a real identity and notarization credentials', () => {
  const identity = 'Developer ID Application: Example (TEAM123)';
  assert.throws(() => macosSigning({ APPLE_SIGNING_IDENTITY: 'Apple Development: Someone' }), /Developer ID/);
  assert.throws(() => macosSigning({ APPLE_SIGNING_IDENTITY: identity }), /notarized/);
  assert.deepEqual(macosSigning({ APPLE_SIGNING_IDENTITY: identity, APPLE_API_KEY: 'k', APPLE_API_ISSUER: 'i', APPLE_API_KEY_PATH: '/k.p8' }), { mode: 'developer-id', identity });
  const plan = buildPlan('darwin-aarch64', { APPLE_SIGNING_IDENTITY: identity, APPLE_ID: 'a', APPLE_PASSWORD: 'p', APPLE_TEAM_ID: 't' }, 'darwin', 'arm64');
  assert.equal(plan.signing.mode, 'developer-id');
  assert.equal(plan.env.APPLE_ID, 'a');
});

test('the build selects the exact versioned bundle Tauri produced', () => {
  for (const [target, file] of [['windows-x86_64', 'PandaCode_1.2.3_x64-setup.exe'], ['linux-x86_64', 'PandaCode_1.2.3_amd64.AppImage'], ['darwin-aarch64', 'PandaCode_1.2.3_aarch64.dmg'], ['darwin-x86_64', 'PandaCode_1.2.3_x64.dmg']]) {
    assert.equal(builtArtifact([file, file.replace('1.2.3', '1.2.2')], '1.2.3', target), file);
    assert.throws(() => builtArtifact([file], '1.2.4', target), /did not produce/);
  }
});

test('checksum sidecars use the sha256sum format', () => {
  assert.equal(checksumLine('a'.repeat(64), 'PandaCode-Linux-x86_64.AppImage'), `${'a'.repeat(64)}  PandaCode-Linux-x86_64.AppImage\n`);
  assert.throws(() => checksumLine('nothex', 'x'), /SHA-256/);
});
