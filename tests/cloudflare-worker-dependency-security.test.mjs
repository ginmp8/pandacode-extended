import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const manifest = JSON.parse(readFileSync(new URL('../src-tauri/src/cloud/cloudflare_worker/package.json', import.meta.url), 'utf8'));

test('Cloudflare sandbox pins the patched ws 8.x under Miniflare', () => {
  assert.equal(manifest.overrides?.miniflare?.ws, '8.23.4', 'GHSA-37g9-w4hg-h9qr, GHSA-rx28-c24h-x234, GHSA-w7p6-25gg-jppr, GHSA-8862-65x6-997w, GHSA-25qv-j4h4-x525: keep the patched WebSocket resolution scoped to Miniflare');
});
