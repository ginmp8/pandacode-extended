import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const manifest = JSON.parse(readFileSync(new URL('../src-tauri/src/cloud/cloudflare_worker/package.json', import.meta.url), 'utf8'));

test('Cloudflare sandbox pins the patched ws 8.x under Miniflare', () => {
  assert.equal(manifest.overrides?.miniflare?.ws, '8.23.1', 'GHSA-37g9-w4hg-h9qr: keep the patched WebSocket resolution scoped to Miniflare');
});
