import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');
const platforms = ci.split('\n  rust-platforms:\n')[1]?.split(/\n  [\w-]+:\s*(?:\n|$)/)[0];

test('release-profile audio smoke reaches all upstream platforms with required macOS capture', () => {
  assert.ok(platforms, 'Rust platform matrix must be present');
  assert.match(platforms, /if: runner\.os == 'macOS' \|\| matrix\.target == 'windows-x86_64' \|\| matrix\.target == 'linux-aarch64'/);
  assert.match(platforms, /PANDACODE_REQUIRE_REAL_MIC: \$\{\{ runner\.os != 'Windows' && '1' \|\| '' \}\}/);
  const job = platforms.split('\n    steps:\n')[0];
  const audio = platforms.split('\n      - name: Real audio smoke (release profile)\n')[1]?.split(/\n      - /)[0];
  assert.ok(audio, 'The matrix release-audio step must be present');
  assert.deepEqual(job.match(/^    timeout-minutes: .*$/gm), [
    "    timeout-minutes: ${{ matrix.target == 'darwin-x86_64' && 330 || (matrix.target == 'darwin-aarch64' && 150 || 120) }}",
  ], 'The platform job reserves 330 minutes Intel, 150 ARM Mac, 120 elsewhere');
  assert.deepEqual(audio.match(/^        timeout-minutes: .*$/gm), [
    "        timeout-minutes: ${{ matrix.target == 'darwin-x86_64' && 300 || (matrix.target == 'darwin-aarch64' && 120 || 75) }}",
  ], 'Release audio reserves 300 minutes Intel, 120 ARM Mac, 75 elsewhere');
  assert.match(platforms, /name: Release startup smoke tests \(Windows arm64\)/);
});

test('release-profile audio smoke runs the named ignored Rust test exactly', () => {
  const exactAudioCommand = 'cargo test --locked --release --manifest-path src-tauri/Cargo.toml --lib voice::tests::real_audio::real_audio_lists_opens_and_records -- --exact --ignored --nocapture';
  assert.equal(ci.replaceAll(' --release $CGU_OVERRIDE', ' --release').split(exactAudioCommand).length - 1, 2, 'both Linux and matrix release jobs select the exact audio test');
  assert.equal(ci.split("grep -q 'test result: ok. 1 passed'").length - 1, 2, 'both release jobs reject an exact filter that runs zero tests');
  assert.equal(ci.split("grep -q 'fell back to the default input'").length - 1, 2, 'both release jobs must check JACK/OSS fallback output');
  assert.match(platforms, /if \[ "\$RUNNER_OS" = Linux \]; then grep -q/, 'matrix fallback assertion runs only on Linux');
  const linuxPluginInstalls = ci.split('\n').filter((line) => line.includes('install -y') && line.includes('libasound2-plugins'));
  assert.equal(linuxPluginInstalls.length, 2, 'both Linux jobs must install ALSA plugins for JACK fallback');
  assert.doesNotMatch(ci, /--lib real_audio -- --ignored/, 'broad filters could pass after a test rename');
  assert.match(ci, /Acquire::Retries=3/, 'keep upstream apt fetch retry count');
});

test('Extended CI keeps security jobs, native dependency recovery and protected push runs', () => {
  assert.match(ci, /name: Dependency audit \(npm lockfiles\)/);
  assert.match(ci, /name: RustSec audit \(Cargo\.lock\)/);
  assert.match(ci, /branches: \[main, base\/development\]/);
  assert.match(ci, /APT::Update::Error-Mode=any/);
  assert.match(ci, /cancel-in-progress: \$\{\{ github\.event_name == 'pull_request' \}\}/);
  assert.equal((ci.match(/timeout-minutes: 10\n\s*run: \|/g) || []).length, 2);
});

test('Linux native tests retain bubblewrap and bounded ALSA dependency recovery', () => {
  const linux = ci.split('\n  rust:\n')[1]?.split(/\n  [\w-]+:\s*(?:\n|$)/)[0];
  assert.ok(linux, 'Linux native test job must be present');
  const install = linux.split('\n      - name: Install Linux native dependencies\n')[1]?.split(/\n      - /)[0];
  assert.ok(install, 'Linux native dependency step must be present');
  assert.match(install, /timeout-minutes: 10/);
  assert.match(install, /sudo sed -i .*azure\.archive\.ubuntu\.com/);
  assert.match(install, /sudo apt-get -o Acquire::Retries=3 -o Acquire::http::Timeout=20 update/);
  const packages = install.match(/sudo apt-get -o Acquire::Retries=3 -o Acquire::http::Timeout=20 install -y ([^\n]+)/)?.[1].split(/\s+/);
  assert.ok(packages?.includes('bubblewrap'), 'native scoped Worker tests require bubblewrap');
  assert.ok(packages?.includes('libasound2-plugins'), 'real audio must exercise ALSA fallback');
  assert.match(linux, /cargo test --locked --manifest-path src-tauri\/Cargo\.toml --lib/);
});

test('Apple silicon release audio executes the recorded compile-only artifact through Cargo', () => {
  const audio = platforms?.split('\n      - name: Real audio smoke (release profile)\n')[1]?.split(/\n      - /)[0];
  assert.ok(audio);
  const gate = 'if [ "$RUNNER_OS" = macOS ] && [ "$RUNNER_ARCH" = ARM64 ]; then';
  const compile = 'cargo test --locked --release $CGU_OVERRIDE --manifest-path src-tauri/Cargo.toml --lib --no-run --message-format=json-render-diagnostics';
  const record = 'node scripts/release/audio-smoke-identity.mjs record "$RUNNER_TEMP/real-audio-build.jsonl" "$PANDACODE_AUDIO_RECEIPT"';
  const runner = 'export CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER="bash $GITHUB_WORKSPACE/scripts/release/audio-smoke-runner.sh"';
  const run = 'cargo test --locked --release $CGU_OVERRIDE --manifest-path src-tauri/Cargo.toml --lib voice::tests::real_audio::real_audio_lists_opens_and_records -- --exact --ignored --nocapture';
  const verify = "grep -q 'release audio: verified executable; starting test at'";
  assert.match(audio, /npm run engines:build -- release/, 'release host needs its release sidecars');
  const positions = [gate, compile, record, runner, run, verify].map(value => audio.indexOf(value));
  assert.ok(positions.every((value, index) => value >= 0 && (index === 0 || value > positions[index - 1])), 'record and install the runner before executing the exact test; require its verification afterward');
  assert.equal(audio.split(gate).length - 1, 2, 'both identity phases are Apple silicon only');
  assert.equal(ci.split(compile).length - 1, 1, 'do not change standalone or other platform recipes');
});
