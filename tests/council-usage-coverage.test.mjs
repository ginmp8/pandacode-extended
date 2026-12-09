import test from 'node:test';
import assert from 'node:assert/strict';
import { localLogCoverage } from '../src/council-usage-coverage.ts';

const rows = [{ tokenCount: 40, estimate: 0.25 }, { tokenCount: 60, estimate: null }];
const summary = { admittedAttempts: 4, observedAttempts: 2, observedTokens: 100,
  pricedAttempts: 1, estimatedApiCostUsd: 0.25, source: 'local_harness_log', priceSource: 'bundled_litellm' };

test('native usage coverage rejects aggregate counts, tokens and costs inconsistent with validated observations', () => {
  for (const changes of [
    { observedAttempts: 1 }, { observedTokens: 999 }, { pricedAttempts: 2 },
    { estimatedApiCostUsd: 98765 }, { priceSource: null },
    { observedTokens: null }, { estimatedApiCostUsd: null },
  ]) assert.equal(localLogCoverage({ ...summary, ...changes }, rows), null, JSON.stringify(changes));
});

test('native usage coverage retains missing attempts and an actual zero estimate', () => {
  assert.match(localLogCoverage(summary, rows), /2\/4 admitted attempts observed.*100 observed tokens.*USD 0.25.*1\/2 observed reviewers priced/);
  const free = [{ tokenCount: 40, estimate: 0 }, { tokenCount: 60, estimate: null }];
  assert.match(localLogCoverage({ ...summary, estimatedApiCostUsd: 0 }, free), /USD 0\b/);
});

test('native usage coverage preserves unknown overflow rather than displaying invented sums', () => {
  const overflow = [{ tokenCount: Number.MAX_SAFE_INTEGER, estimate: Number.MAX_VALUE },
    { tokenCount: 1, estimate: Number.MAX_VALUE }];
  const unknown = { ...summary, observedTokens: null, pricedAttempts: 2,
    estimatedApiCostUsd: null, priceSource: null };
  assert.match(localLogCoverage(unknown, overflow), /Observed tokens unknown.*API cost estimate unknown/);
  assert.equal(localLogCoverage({ ...unknown, observedTokens: 1 }, overflow), null);
  assert.equal(localLogCoverage({ ...unknown, estimatedApiCostUsd: 0, priceSource: 'bundled_litellm' }, overflow), null);
});

test('an empty observation set keeps its admitted denominator but never manufactures usage', () => {
  const empty = { ...summary, observedAttempts: 0, observedTokens: null, pricedAttempts: 0,
    estimatedApiCostUsd: null, priceSource: null };
  assert.match(localLogCoverage(empty, []), /0\/4 admitted attempts observed.*Observed tokens unknown.*API cost estimate unknown/);
  assert.equal(localLogCoverage({ ...empty, observedTokens: 0 }, []), null);
});
