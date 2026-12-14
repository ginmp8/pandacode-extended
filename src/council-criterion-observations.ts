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

// Match the native same_lens/criterion_observations projection. Abandoned
// unscored seats do not count. Retained scores remain observations, but
// native criterion evidence checks reject every counted abandoned reviewer.
const normalizeLens = (lens: string): string => lens.replace(/^\p{White_Space}+|\p{White_Space}+$/gu, '').toLowerCase();
function matchesRootScores(criterion: CouncilCriterion, row: Observation, attempts: CouncilInspection['attempts']): boolean {
  if (!Array.isArray(attempts) || typeof criterion.lens !== 'string') return false;
  const lens = normalizeLens(criterion.lens);
  const ids = new Set<string>();
  let count = 0, lowest = Infinity;
  for (const attempt of attempts) {
    if (!attempt || !Number.isSafeInteger(attempt.round) || attempt.round <= 0) return false;
    if (attempt.round !== row.round) continue;
    if (typeof attempt.workerId !== 'string' || !attempt.workerId.trim() || ids.has(attempt.workerId)
      || (attempt.reviewerSource !== 'automatic' && attempt.reviewerSource !== 'direct_bot')
      || typeof attempt.lens !== 'string' || typeof attempt.abandoned !== 'boolean'
      || (attempt.score !== null && typeof attempt.score !== 'number')) return false;
    ids.add(attempt.workerId);
    if (normalizeLens(attempt.lens) !== lens || (attempt.abandoned && attempt.score === null)) continue;
    if (attempt.abandoned || attempt.status !== 'completed' || attempt.score === null
      || !Number.isFinite(attempt.score) || attempt.score < 0 || attempt.score > 10) return false;
    count += 1;
    lowest = Math.min(lowest, attempt.score);
  }
  return count > 0 && count === row.rootScoredSeats && lowest === row.lowestRootScore;
}

/** Check projection consistency only; native review authority remains on the host. */
export function inspectCriterionObservations(
  criteria: CouncilCriterion[] | undefined, rows: CouncilInspection['criterionObservations'],
  round: number, rootTarget: number, rootAttempts: CouncilInspection['attempts'],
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
      && row.rootScoredSeats > 0 && score !== null && score >= Math.max(criterion.target, rootTarget)
      && matchesRootScores(criterion, row, rootAttempts);
  });
  // The current native projection emits one row per configured criterion.
  // A missing row cannot disappear from the display-consistency gate. Count
  // absent IDs separately from malformed rows that have already been rejected.
  const missingCount = [...configured.keys()].filter(id => !counts.has(id)).length;
  return { observations, omittedCount: rows.length - observations.length + missingCount };
}
