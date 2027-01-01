import assert from 'node:assert/strict';
import test from 'node:test';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { createRequire } from 'node:module';

const require = createRequire(import.meta.url);

test('Expo config merge implementation preserves values without prototype poisoning', () => {
  const configRoot = dirname(require.resolve('@expo/config/package.json'));
  const { mergeConfig: merge } = require(join(configRoot, 'build/mergeConfig.js')) as { mergeConfig: (a: unknown, b: unknown) => Record<string, unknown> };
  const input = JSON.parse('{"ios":{"bundleIdentifier":"com.example.app"},"__proto__":{"injectedByConfig":true}}');
  const actual = merge({ ios: { supportsTablet: false } }, input);
  assert.deepEqual(actual.ios, { supportsTablet: false, bundleIdentifier: 'com.example.app' });
  assert.equal(Object.getPrototypeOf(actual), Object.prototype);
  assert.equal(({} as Record<string, unknown>).injectedByConfig, undefined);
  assert.equal(actual.injectedByConfig, undefined);
  const craftedTarget = JSON.parse('{"__proto__":{"elevatedByTarget":true},"ios":{"name":"example"}}');
  const fromTarget = merge(craftedTarget, { ios: { supportsTablet: false } });
  assert.equal(Object.getPrototypeOf(fromTarget), Object.prototype);
  assert.equal(({} as Record<string, unknown>).elevatedByTarget, undefined);
  assert.deepEqual(fromTarget.ios, { name: 'example', supportsTablet: false });
});

test('Expo SDK58 migrated glob callers retain Android and iOS project discovery', async () => {
  const expoRequire = createRequire(require.resolve('expo/package.json'));
  const cliRoot = dirname(expoRequire.resolve('@expo/cli/package.json'));
  const pluginRoot = dirname(expoRequire.resolve('@expo/config-plugins/package.json'));
  const { resolveXcodeProject } = require(join(cliRoot, 'build/src/run/ios/options/resolveXcodeProject.js'));
  const { getProjectFilePath } = require(join(pluginRoot, 'build/android/Paths.js'));
  const { glob, globSync } = require('tinyglobby');
  const { minimatch } = require('minimatch');
  assert.equal(minimatch('src/app/index.tsx', '**/*.tsx'), true);
  assert.equal(minimatch('src/app/index.tsx', '**/*.ts'), false);
  const directory = mkdtempSync(join(tmpdir(), 'pandacode-extended-glob-'));
  try {
    await assert.rejects(resolveXcodeProject(directory), /Xcode project not found/);
    mkdirSync(join(directory, 'ios', 'Sample.xcodeproj'), { recursive: true });
    assert.deepEqual(await resolveXcodeProject(directory), {
      name: join(directory, 'ios', 'Sample.xcodeproj'), isWorkspace: false,
    });
    mkdirSync(join(directory, 'ios', 'Sample.xcworkspace'), { recursive: true });
    assert.deepEqual(await resolveXcodeProject(directory), {
      name: join(directory, 'ios', 'Sample.xcworkspace'), isWorkspace: true,
    });
    const android = join(directory, 'android', 'app', 'src', 'main', 'java', 'com', 'example');
    mkdirSync(android, { recursive: true });
    writeFileSync(join(android, 'MainApplication.kt'), 'class MainApplication');
    assert.equal(getProjectFilePath(directory, 'MainApplication'), join(android, 'MainApplication.kt'));
    writeFileSync(join(directory, 'sample.ts'), 'export const value = 1;');
    mkdirSync(join(directory, 'private'));
    writeFileSync(join(directory, 'private', 'skip.ts'), 'export const value = 2;');
    const opts = { cwd: directory, ignore: ['private/**'] };
    assert.deepEqual(globSync('**/*.ts', opts), ['sample.ts']);
    assert.deepEqual(await glob('**/*.ts', opts), ['sample.ts']);
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
});

test('updated zod and node-forge retain basic validation and hashing', () => {
  const { z } = require('zod');
  assert.equal(z.object({ name: z.string().min(1) }).safeParse({ name: 'PandaCode' }).success, true);
  assert.equal(z.object({ name: z.string().min(1) }).safeParse({ name: '' }).success, false);
  const forge = require('node-forge');
  const digest = forge.md.sha256.create();
  digest.update('test');
  assert.equal(digest.digest().toHex(), '9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08');
});


test('minimatch override resolves the existing patched brace-expansion lock entry', () => {
  const manifest = require('../package.json') as { overrides: { minimatch: { '.': string; 'brace-expansion': string } } };
  const lock = require('../package-lock.json') as { packages: Record<string, { version?: string; dependencies?: Record<string, string> }> };
  const rule = manifest.overrides.minimatch;
  assert.equal(rule['.'], '11.0.31');
  assert.equal(rule['brace-expansion'], '5.1.6');
  assert.equal(lock.packages['node_modules/brace-expansion']?.version, rule['brace-expansion']);
  for (const [path, record] of Object.entries(lock.packages)) {
    if (path.endsWith('/minimatch')) {
      assert.equal(record.version, rule['.'], `${path} must resolve the pinned minimatch`);
      assert.equal(record.dependencies?.['@isaacs/nonrecursive-glob-match'], '^1.1.14', path);
      assert.equal(record.dependencies?.['brace-expansion'], '^5.1.6', `${path} must accept the pinned brace-expansion`);
    }
  }
});


test('official Expo SDK patch eliminates vulnerable glob rather than overriding its major', () => {
  const { dependencies, overrides } = require('../package.json');
  const { packages } = require('../package-lock.json');
  assert.equal(dependencies.expo, '~58.0.26');
  assert.equal(overrides.glob, undefined);
  assert.equal(overrides.deepmerge, undefined);
  assert.equal(packages['node_modules/expo']?.version, '58.0.26');
  assert.equal(packages['node_modules/@expo/cli']?.version, '58.1.27');
  assert.equal(packages['node_modules/tinyglobby']?.version, '0.2.17');
  for (const [path, record] of Object.entries(packages)) {
    const item = record as { dependencies?: Record<string, string>; optionalDependencies?: Record<string, string> };
    assert.ok(path !== 'node_modules/glob' && !path.endsWith('/node_modules/glob'), path);
    assert.equal(item.dependencies?.glob, undefined, path);
    assert.equal(item.optionalDependencies?.glob, undefined, path);
    assert.ok(path !== 'node_modules/deepmerge' && !path.endsWith('/node_modules/deepmerge'), path);
    assert.equal(item.dependencies?.deepmerge, undefined, path);
  }
});

test('cross-spawn is pinned to the patched Windows command and argument escaping release', () => {
  const manifest = require('../package.json') as { overrides: Record<string, unknown> };
  const lock = require('../package-lock.json') as { packages: Record<string, { version?: string }> };
  const patched = '7.1.2';
  assert.equal(manifest.overrides['cross-spawn'], patched);
  const entries = Object.entries(lock.packages).filter(([path]) => path.endsWith('/cross-spawn'));
  assert.ok(entries.length > 0);
  for (const [path, record] of entries) {
    assert.equal(record.version, patched, `${path} must resolve the patched version`);
  }
  assert.equal(require('cross-spawn/package.json').version, patched);
  const spawn = require('cross-spawn');
  const argument = 'PandaCode argument with spaces';
  const result = spawn.sync(process.execPath, ['-e', 'process.stdout.write(process.argv[1])', argument], { encoding: 'utf8' });
  // cross-spawn 7.x returns null on successful synchronous execution.
  assert.equal(result.error, null);
  assert.ifError(result.error);
  assert.equal(result.status, 0);
  assert.equal(result.stdout, argument);
});

test('mobile lockfile retains the patched spawn and matcher dependency chain', () => {
  const manifest = require('../package.json');
  const lock = require('../package-lock.json');
  const fixed = {
    "cross-spawn": "7.1.2",
    "minimatch": "11.0.31",
    "@isaacs/nonrecursive-glob-match": "1.1.14"
  };
  assert.equal(manifest.overrides['cross-spawn'], fixed['cross-spawn']);
  assert.equal(manifest.overrides.minimatch['.'], fixed.minimatch);
  for (const [name, version] of Object.entries(fixed)) {
    const entries = Object.entries(lock.packages).filter(([path]) => path === `node_modules/${name}` || path.endsWith(`/node_modules/${name}`));
    assert.ok(entries.length > 0, `${name} must remain present`);
    for (const [path, record] of entries) {
      assert.equal((record as { version?: string }).version, version, path);
    }
  }
});


test('mobile websocket lockfile retains patched versions on both supported major lines', () => {
  const lock = require('../package-lock.json') as { packages: Record<string, { version?: string }> };
  const entries = Object.entries(lock.packages).filter(([path]) =>
    path === 'node_modules/ws' || path.endsWith('/node_modules/ws'));
  assert.deepEqual([...new Set(entries.map(([, record]) => record.version))].sort(), ['7.5.16', '8.23.4']);
  assert.ok(entries.length >= 2);
});

test('mobile lockfile retains patched node-forge and terser dependencies', () => {
  const manifest = require('../package.json');
  const lock = require('../package-lock.json') as { packages: Record<string, { version?: string }> };
  const fixed = { 'node-forge': '1.7.0', terser: '5.51.3' };
  assert.equal(manifest.overrides['node-forge'], fixed['node-forge']);
  for (const [name, version] of Object.entries(fixed)) {
    const entries = Object.entries(lock.packages).filter(([path]) => path === `node_modules/${name}` || path.endsWith(`/node_modules/${name}`));
    assert.ok(entries.length > 0, `${name} must remain present`);
    for (const [path, record] of entries) assert.equal(record.version, version, path);
  }
});


test('mobile ua-parser-js overrides and lock retain both patched release lines', () => {
  const { overrides } = require('../package.json');
  const { packages } = require('../package-lock.json') as { packages: Record<string, { version?: string }> };
  assert.equal(overrides['ua-parser-js@0.7.x'], '0.7.42');
  assert.equal(overrides['ua-parser-js@1.x'], '1.0.42');

  const fixed = {
    'node_modules/ua-parser-js': '0.7.42',
    'node_modules/fbjs/node_modules/ua-parser-js': '1.0.42',
  };
  const entries = Object.entries(packages).filter(([path]) => path.endsWith('/ua-parser-js'));
  assert.deepEqual(Object.fromEntries(entries.map(([path, record]) => [path, record.version])), fixed);
});

test('mobile yaml and ws overrides pin patched releases without mixing major lines', () => {
  const { overrides } = require('../package.json');
  const { packages } = require('../package-lock.json');
  assert.equal(overrides['js-yaml@4.x'], '4.3.3');
  assert.equal(packages['node_modules/js-yaml']?.version, '4.3.3');
  assert.equal(require('js-yaml').load('valid: true').valid, true);
  assert.equal(overrides['ws@7.x'], '7.5.16');
  assert.equal(overrides['ws@8.x'], '8.23.4');
});
