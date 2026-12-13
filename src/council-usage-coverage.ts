import type { CouncilLocalLogTotals } from './architect-types';

export function apiEstimate(amount: number): string {
  return 'USD ' + amount.toLocaleString('en-US', { maximumSignificantDigits: 4 });
}

/** Validate native coverage before showing a subtotal; an absent sum is unknown, not zero. */
export function localLogCoverage(
  totals: CouncilLocalLogTotals | null | undefined,
  rows: readonly { tokenCount: number; estimate: number | null }[],
): string | null {
  if (!totals || totals.source !== 'local_harness_log'
    || ![totals.admittedAttempts, totals.observedAttempts, totals.pricedAttempts]
      .every(n => Number.isSafeInteger(n) && n >= 0)
    || totals.pricedAttempts > totals.observedAttempts || totals.observedAttempts > totals.admittedAttempts) return null;
  // Coverage is useful only when it describes the same identity-validated rows.
  // Keep the native admitted denominator (including retired attempts), but never
  // render token or price sums that disagree with those individual observations.
  let tokenSum: number | null = rows.length ? 0 : null;
  let costSum: number | null = 0;
  let priced = 0;
  for (const row of rows) {
    if (!Number.isSafeInteger(row.tokenCount) || row.tokenCount <= 0
      || (row.estimate !== null && (!Number.isFinite(row.estimate) || row.estimate < 0))) return null;
    if (tokenSum !== null) {
      tokenSum += row.tokenCount;
      if (!Number.isSafeInteger(tokenSum)) tokenSum = null;
    }
    if (row.estimate !== null) {
      priced++;
      if (costSum !== null) {
        costSum += row.estimate;
        if (!Number.isFinite(costSum)) costSum = null;
      }
    }
  }
  if (!priced) costSum = null;
  if (totals.observedAttempts !== rows.length || totals.observedTokens !== tokenSum
    || totals.pricedAttempts !== priced || totals.estimatedApiCostUsd !== costSum
    || totals.priceSource !== (costSum === null ? null : 'bundled_litellm')) return null;
  const tokens = totals.observedAttempts > 0 && typeof totals.observedTokens === 'number'
    && Number.isSafeInteger(totals.observedTokens) && totals.observedTokens > 0
    ? totals.observedTokens + ' observed tokens' : 'Observed tokens unknown';
  const estimate = totals.pricedAttempts > 0 && totals.priceSource === 'bundled_litellm'
    && typeof totals.estimatedApiCostUsd === 'number' && Number.isFinite(totals.estimatedApiCostUsd)
    && totals.estimatedApiCostUsd >= 0 ? 'Estimated API cost for priced observations: ' + apiEstimate(totals.estimatedApiCostUsd)
    : 'API cost estimate unknown';
  return totals.observedAttempts + '/' + totals.admittedAttempts + ' admitted attempts observed · ' + tokens
    + ' · ' + estimate + ' (' + totals.pricedAttempts + '/' + totals.observedAttempts + ' observed reviewers priced)';
}

/** Native usage has one aggregate per round and reviewer source. Omit all conflicting rows. */
export function inspectUsageGroups<T extends { round: number; reviewerSource: string; usage: unknown }>(groups: readonly T[], includeChild: boolean): T[] {
  const identified = groups.filter(group => group != null && Number.isSafeInteger(group.round) && group.round > 0
    && (group.reviewerSource === 'automatic' || group.reviewerSource === 'direct_bot'
      || (includeChild && group.reviewerSource === 'nested_child')));
  const key = (group: T) => JSON.stringify([group.round, group.reviewerSource]);
  const counts = new Map<string, number>();
  for (const group of identified) {
    const id = key(group);
    counts.set(id, (counts.get(id) ?? 0) + 1);
  }
  // Even a malformed duplicate makes the otherwise valid aggregate ambiguous.
  return identified.filter(group => counts.get(key(group)) === 1
    && group.usage != null && typeof group.usage === 'object' && !Array.isArray(group.usage));
}
