/** Root reviewer attempts are unique per round, not across the entire cycle. */
export function inspectRootAttempts<T extends { workerId: string; round: number; reviewerSource: string }>(attempts: T[]) {
  const attemptInputs: T[] | null = Array.isArray(attempts) ? attempts : null;
  const identifiedAttempts = (attemptInputs ?? []).filter(attempt => attempt != null
    && Number.isSafeInteger(attempt.round) && attempt.round > 0
    && typeof attempt.workerId === 'string' && attempt.workerId.trim().length > 0);
  const counts = new Map<string, number>();
  const attemptKey = (attempt: T) => JSON.stringify([attempt.round, attempt.workerId]);
  for (const attempt of identifiedAttempts) {
    const key = attemptKey(attempt);
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  // Count identities before validating the source: a malformed duplicate
  // still makes the otherwise valid same-round projection ambiguous.
  const validAttempts = identifiedAttempts.filter(attempt => counts.get(attemptKey(attempt)) === 1
    && (attempt.reviewerSource === 'automatic' || attempt.reviewerSource === 'direct_bot'));
  const malformedAttemptCount = attemptInputs === null ? null : attemptInputs.length - validAttempts.length;
  // Keep omitted identities in the root namespace for cross-hierarchy collision checks.
  const parentWorkerIds = new Set(identifiedAttempts.map(attempt => attempt.workerId));
  return { validAttempts, malformedAttemptCount, parentWorkerIds };
}
