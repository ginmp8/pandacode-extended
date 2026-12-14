import type { CouncilCriterion, CouncilInspection } from './architect-types';

type Observation = NonNullable<CouncilInspection['criterionObservations']>[number];

const evidenceStates = new Map<string, Observation['state']>([
  ['pinned_input_integrity', 'pinned_input_integrity_verified'],
  ['reviewed_file_sha256', 'reviewed_file_sha256_verified'],
  ['reviewed_file_text_contains', 'reviewed_file_text_contains_verified'],
  ['reviewed_file_json_valid', 'reviewed_file_json_verified'],
  ['reviewed_file_toml_valid', 'reviewed_file_toml_verified'],
]);
const verifiedStates = new Set<Observation['state']>(evidenceStates.values());
const otherStates = new Set<Observation['state']>([
  'optional', 'awaiting_review', 'missing_root_score', 'invalid_root_score',
  'below_target', 'native_evidence_unverified', 'root_scores_observed',
]);
const validTarget = (value: number): boolean => Number.isFinite(value) && value >= 1 && value <= 10;

/** Check projection consistency only; native review authority remains on the host. */
export function inspectCriterionObservations(
  criteria: CouncilCriterion[] | undefined, rows: CouncilInspection['criterionObservations'],
  round: number, rootTarget: number,
): { observations: Observation[]; omittedCount: number } {
  if (rows === undefined) return { observations: [], omittedCount: 0 }; // Legacy projection.
  if (!Array.isArray(rows)) return { observations: [], omittedCount: 1 };
  const configured = new Map<string, CouncilCriterion>();
  const duplicateCriteria = new Set<string>();
  for (const criterion of Array.isArray(criteria) ? criteria : []) {
    if (typeof criterion?.id !== 'string' || !criterion.id.trim()) continue;
    if (configured.has(criterion.id)) duplicateCriteria.add(criterion.id);
    configured.set(criterion.id, criterion);
  }
  // Count before filtering so a malformed competitor cannot make a claim unique.
  const counts = new Map<string, number>();
  for (const row of rows) {
    if (typeof row?.id === 'string') counts.set(row.id, (counts.get(row.id) ?? 0) + 1);
  }
  const observations = rows.filter(row => {
    if (!row || typeof row.id !== 'string' || counts.get(row.id) !== 1 || duplicateCriteria.has(row.id)
      || !Number.isSafeInteger(round) || round < 0 || row.round !== round
      || !Number.isSafeInteger(row.rootScoredSeats) || row.rootScoredSeats < 0) return false;
    const criterion = configured.get(row.id);
    if (!criterion) return false;
    const score = row.lowestRootScore;
    if (row.rootScoredSeats === 0 ? score !== null
      : typeof score !== 'number' || !Number.isFinite(score) || score < 0 || score > 10) return false;
    if (!verifiedStates.has(row.state)) return otherStates.has(row.state);
    // Native evidence labels are specific to the configured kind, and only
    // emitted after complete required root scores meet both target thresholds.
    return round > 0 && criterion.required === true && criterion.evidenceRequired === true
      && evidenceStates.get(criterion.nativeEvidence?.kind ?? '') === row.state
      && validTarget(criterion.target) && validTarget(rootTarget)
      && row.rootScoredSeats > 0 && score !== null && score >= Math.max(criterion.target, rootTarget);
  });
  return { observations, omittedCount: rows.length - observations.length };
}
