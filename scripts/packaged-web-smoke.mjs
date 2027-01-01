#!/usr/bin/env node
/**
 * Real packaged smoke check for the default local-only web UI:
 * packaged terminal launch -> fresh ordinary browser on plain loopback URL ->
 * no token/#pair/Authorization/cookie required -> reload and server restart
 * reconnect. Runs the supplied binary in an isolated HOME/XDG/data dir, a free
 * loopback port and ALWAYS a private session D-Bus (so same-identifier
 * single-instance cannot hand off to production Rook/PandaCode). Never run it
 * against the production Rook/PandaCode instance, its profile/data or port 8787.
 *
 * Linux only (uses dbus-daemon for the private session bus; refuses to launch
 * elsewhere because same-identifier single-instance isolation is not proven).
 *
 * Usage:
 *   xvfb-run -a node scripts/packaged-web-smoke.mjs --binary /path/to/packaged/pandacode
 *   xvfb-run -a node scripts/packaged-web-smoke.mjs --binary /path/to/packaged/pandacode --check
 *
 * Optional env: PANDACODE_TEST_CHROME=/path/to/chrome, PANDACODE_SMOKE_TIMEOUT_MS.
 * `--check` verifies the guards/private D-Bus/Chrome without launching the binary.
 */
import { spawn } from 'node:child_process';
import { accessSync, constants, mkdirSync, mkdtempSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import net from 'node:net';

const TIMEOUT_MS = Math.max(5_000, Number(process.env.PANDACODE_SMOKE_TIMEOUT_MS ?? 90_000));
let smokeRoot = null;
let privateBus = null;
const args = process.argv.slice(2);
let binary = process.env.PANDACODE_BIN ?? '';
let checkOnly = false;
for (let i = 0; i < args.length; i += 1) {
  if (args[i] === '--binary') binary = args[i + 1] ?? '';
  else if (args[i]?.startsWith('--binary=')) binary = args[i].slice('--binary='.length);
  else if (args[i] === '--check') checkOnly = true;
  else if (args[i] === '--help' || args[i] === '-h') {
    console.log('Usage: xvfb-run -a node scripts/packaged-web-smoke.mjs --binary /absolute/path/to/packaged/pandacode [--check]');
    process.exit(0);
  }
}
function stopPrivateBus() {
  if (!privateBus?.pid) return;
  const pid = privateBus.pid;
  privateBus = null;
  try { process.kill(pid, 'SIGTERM'); } catch { /* already gone */ }
}
function cleanupSmoke() {
  stopPrivateBus();
  if (smokeRoot) {
    try { rmSync(smokeRoot, { recursive: true, force: true }); } catch { /* ignore */ }
    smokeRoot = null;
  }
}
function fail(message) {
  cleanupSmoke();
  console.error(`packaged-web-smoke: ${message}`);
  process.exit(1);
}
function redact(text) {
  return String(text).replace(/#(?:token|pair)=\S+/g, '#[redacted]');
}
function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}
function wait(ms) { return new Promise(resolve => setTimeout(resolve, ms)); }
async function stopChild(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  child.kill('SIGTERM');
  for (let i = 0; i < 100 && child.exitCode === null && child.signalCode === null; i += 1) await wait(100);
  if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
  for (let i = 0; i < 30 && child.exitCode === null && child.signalCode === null; i += 1) await wait(100);
}
async function startPrivateBus() {
  // Always spawn our own session bus; never reuse the caller's
  // DBUS_SESSION_BUS_ADDRESS (same-identifier single-instance could reach Rook).
  let output;
  try {
    output = await new Promise((resolve, reject) => {
      const child = spawn('dbus-daemon', ['--session', '--fork', '--print-address=1', '--print-pid=1'], { stdio: ['ignore', 'pipe', 'pipe'] });
      let out = '', err = '';
      child.stdout.on('data', chunk => { out += chunk; });
      child.stderr.on('data', chunk => { err += chunk; });
      child.on('error', reject);
      child.on('close', code => code === 0 ? resolve(out) : reject(new Error(err || `dbus-daemon exited ${code}`)));
    });
  } catch (error) {
    fail(`could not start a private session D-Bus (${redact(error.message)}); install dbus-daemon before running`);
  }
  const lines = output.trim().split(/\r?\n/);
  const address = lines.find(line => line.startsWith('unix:') || line.startsWith('tcp:') || line.startsWith('autolaunch:'));
  const pid = Number(lines.find(line => /^\d+$/.test(line.trim())));
  privateBus = { address: address ?? '', pid: Number.isInteger(pid) && pid > 0 ? pid : null };
  if (!address) fail('dbus-daemon did not print a private session address');
  if (privateBus.pid === null) fail('dbus-daemon did not print its pid; cannot guarantee cleanup');
  return privateBus;
}
function findChrome() {
  const candidates = [process.env.PANDACODE_TEST_CHROME, '/opt/google/chrome/chrome', '/usr/bin/google-chrome', '/usr/bin/google-chrome-stable', '/usr/bin/chromium', '/usr/bin/chromium-browser'].filter(Boolean);
  for (const candidate of candidates) {
    try { accessSync(candidate, constants.X_OK); return candidate; } catch { /* next */ }
  }
  return null;
}
function isRookPath(candidate) {
  const parts = candidate.split(path.sep).filter(Boolean);
  return parts.includes('pandacode-rook') || candidate.includes('/.local/lib/pandacode-rook/');
}
if (!binary) fail('pass --binary /absolute/path/to/packaged/pandacode (or set PANDACODE_BIN)');
let resolvedBinary = path.resolve(binary);
try { accessSync(resolvedBinary, constants.X_OK); } catch { fail(`binary is not executable: ${resolvedBinary}`); }
let canonicalBinary;
try { canonicalBinary = realpathSync(resolvedBinary); } catch (error) { fail(`could not resolve binary path: ${redact(error.message)}`); }
for (const candidate of [resolvedBinary, canonicalBinary]) {
  if (isRookPath(candidate)) fail(`refusing the production Rook/pandacode-rook binary path: ${candidate}`);
}
if (process.platform !== 'linux') fail(`packaged-web-smoke only supports Linux (private session D-Bus isolation); current platform: ${process.platform}`);
if (process.platform === 'linux' && !checkOnly && !process.env.DISPLAY && !process.env.WAYLAND_DISPLAY) {
  fail('no DISPLAY on Linux; run under xvfb-run -a');
}
let port;
if (process.env.PANDACODE_SMOKE_PORT !== undefined && process.env.PANDACODE_SMOKE_PORT.trim() !== '') {
  const forced = Number(process.env.PANDACODE_SMOKE_PORT);
  if (!Number.isInteger(forced) || forced < 1 || forced > 65535) fail('PANDACODE_SMOKE_PORT must be a port from 1 to 65535');
  port = forced;
} else {
  port = await freePort();
}
if (port === 8787) fail('refusing reserved production port 8787');
const chrome = findChrome();
if (!chrome) fail('no Chrome/Chromium executable found; set PANDACODE_TEST_CHROME');

let chromium;
try { ({ chromium } = await import('@playwright/test')); }
catch (error) { fail(`could not load @playwright/test: ${redact(error.message)}`); }

// Start the private session bus before creating any temp directory so a bus failure
// cannot leak a temp root; every fail() path also runs cleanupSmoke().
const bus = await startPrivateBus();
smokeRoot = mkdtempSync(path.join(tmpdir(), 'pandacode-web-smoke-'));
const runtime = path.join(smokeRoot, 'runtime');
const home = path.join(smokeRoot, 'home');
const config = path.join(smokeRoot, 'config');
const data = path.join(smokeRoot, 'data');
const cache = path.join(smokeRoot, 'cache');
const state = path.join(smokeRoot, 'state');
for (const dir of [runtime, home, config, data, cache, state]) mkdirSync(dir, { recursive: true, mode: 0o700 });
const baseEnv = { ...process.env };
for (const key of ['PANDACODE_WEB_PORT', 'PANDACODE_WEB_HOST', 'PANDACODE_WEB_ALLOWED_HOSTS', 'PANDACODE_WEB_REMOTE']) delete baseEnv[key];
const env = {
  ...baseEnv,
  HOME: home,
  XDG_CONFIG_HOME: config,
  XDG_DATA_HOME: data,
  XDG_CACHE_HOME: cache,
  XDG_STATE_HOME: state,
  XDG_RUNTIME_DIR: runtime,
  DBUS_SESSION_BUS_ADDRESS: bus.address,
};

if (checkOnly) {
  try {
    console.log(`packaged-web-smoke: check passed (binary ${canonicalBinary}; private session bus ${bus.address}; chrome ${chrome}; port ${port}; not launched)`);
  } finally {
    cleanupSmoke();
  }
  process.exit(0);
}

let child;
let browser;
async function launchTerminal() {
  const proc = spawn(canonicalBinary, ['--port', String(port)], { env, stdio: ['ignore', 'pipe', 'pipe'] });
  let stdout = '', stderr = '';
  let noticed = false;
  const notice = new RegExp(`^PandaCode web UI listening on http://127\\.0\\.0\\.1:${port}\\s*$`);
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timed out waiting for the local-only notice\nstdout: ${redact(stdout)}\nstderr: ${redact(stderr)}`)), TIMEOUT_MS);
    const check = () => {
      for (const line of stdout.split(/\r?\n/)) {
        if (/#(?:token|pair)=/.test(line)) {
          clearTimeout(timer);
          reject(new Error(`local-only launch printed a credential fragment: ${redact(line)}`));
          return;
        }
        if (notice.test(line)) {
          noticed = true;
          clearTimeout(timer);
          resolve();
          return;
        }
      }
    };
    proc.stdout.on('data', chunk => { stdout += chunk; check(); });
    proc.stderr.on('data', chunk => { stderr += chunk; });
    proc.once('error', error => { clearTimeout(timer); reject(error); });
    proc.once('exit', code => {
      if (noticed) return;
      clearTimeout(timer);
      reject(new Error(`packaged binary exited ${code} before the local-only notice\nstdout: ${redact(stdout)}\nstderr: ${redact(stderr)}`));
    });
  });
  proc.once('exit', () => { if (child === proc) child = undefined; });
  return proc;
}
async function waitReady() {
  const deadline = Date.now() + TIMEOUT_MS;
  while (Date.now() < deadline) {
    try {
      const response = await fetch(`http://127.0.0.1:${port}/api/auth`, { method: 'POST', cache: 'no-store' });
      if (response.status === 200) return;
    } catch { /* server still binding */ }
    await wait(150);
  }
  throw new Error('local-only /api/auth did not become ready');
}
async function verifyFreshBrowser(label) {
  const context = await browser.newContext({ viewport: { width: 1200, height: 800 } });
  const page = await context.newPage();
  const authHeaders = [];
  const consoleLines = [];
  page.on('request', request => {
    if (new URL(request.url()).pathname === '/api/auth') authHeaders.push(request.headers()['authorization']);
  });
  page.on('console', message => consoleLines.push(message.text()));
  await page.goto(`http://127.0.0.1:${port}/`, { waitUntil: 'domcontentloaded', timeout: TIMEOUT_MS });
  await page.locator('.new-task-button').waitFor({ state: 'visible', timeout: TIMEOUT_MS });
  if (await page.locator('dialog.web-auth-gate').count()) throw new Error(`${label}: local-only browser showed the token gate`);
  const pageState = await page.evaluate(() => ({
    hash: location.hash,
    session: JSON.stringify(Object.fromEntries(Object.entries(sessionStorage))),
    local: JSON.stringify(Object.fromEntries(Object.entries(localStorage))),
    meta: Boolean(document.querySelector('meta[name="pandacode-web"]')),
  }));
  if (!pageState.meta) throw new Error(`${label}: page is not the web build`);
  if (pageState.hash.includes('token=') || pageState.hash.includes('pair=')) throw new Error(`${label}: credential fragment remained in URL`);
  if (pageState.session.includes('pandacode.web.token') || pageState.local.includes('pandacode.web.token')) {
    throw new Error(`${label}: token stored in browser storage`);
  }
  if (authHeaders.length === 0 || authHeaders.some(value => value !== undefined)) throw new Error(`${label}: local-only auth sent an Authorization header`);
  if (consoleLines.some(line => /#(?:token|pair)=/.test(line))) throw new Error(`${label}: credential fragment appeared in console`);
  const cookies = await context.cookies();
  if (cookies.some(cookie => cookie.name === 'pandacode_local')) throw new Error(`${label}: obsolete local-pairing cookie was set`);
  await page.reload({ waitUntil: 'domcontentloaded', timeout: TIMEOUT_MS });
  await page.locator('.new-task-button').waitFor({ state: 'visible', timeout: TIMEOUT_MS });
  if (await page.locator('dialog.web-auth-gate').count()) throw new Error(`${label}: reload showed the token gate`);
  await context.close();
}
let exitCode = 0;
try {
  child = await launchTerminal();
  await waitReady();
  browser = await chromium.launch({ executablePath: chrome, headless: true });
  await verifyFreshBrowser('fresh browser');
  console.log(`packaged-web-smoke: fresh ordinary browser opened http://127.0.0.1:${port}/ with no token/cookie and reloaded`);
  await stopChild(child);
  child = await launchTerminal();
  await waitReady();
  await verifyFreshBrowser('post-restart fresh browser');
  console.log(`packaged-web-smoke: server restart on port ${port} reconnected with no credentials`);
  console.log('packaged-web-smoke: PASS');
} catch (error) {
  exitCode = 1;
  console.error(`packaged-web-smoke: FAIL: ${redact(error?.stack ?? error)}`);
} finally {
  try { await browser?.close(); } catch { /* ignore */ }
  await stopChild(child);
  cleanupSmoke();
}
process.exit(exitCode);
