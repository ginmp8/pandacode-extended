/** Root reviewer attempts are identities, not independent votes for each projected row. */
export function inspectRootAttempts<T extends { workerId: string; round: number; reviewerSource: string }>(attempts: T[]) {
  const attemptInputs: T[] | null = Array.isArray(attempts) ? attempts : null;
  const shapedAttempts = (attemptInputs ?? []).filter(attempt => attempt != null
    && Number.isSafeInteger(attempt.round) && attempt.round > 0
    && typeof attempt.workerId === 'string' && attempt.workerId.trim().length > 0
    && (attempt.reviewerSource === 'automatic' || attempt.reviewerSource === 'direct_bot'));
  const counts = new Map<string, number>();
  for (const attempt of shapedAttempts) {
    counts.set(attempt.workerId, (counts.get(attempt.workerId) ?? 0) + 1);
  }
  // Omit every conflicting projection instead of choosing an arbitrary row.
  const validAttempts = shapedAttempts.filter(attempt => counts.get(attempt.workerId) === 1);
  const malformedAttemptCount = attemptInputs === null ? null : attemptInputs.length - validAttempts.length;
  // Keep omitted identities in the root namespace for cross-hierarchy collision checks.
  const parentWorkerIds = new Set(counts.keys());
  return { validAttempts, malformedAttemptCount, parentWorkerIds };
}
