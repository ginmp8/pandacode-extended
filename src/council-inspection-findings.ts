import type { CouncilReportedFinding } from './architect-types';

/** Keep malformed/foreign-cycle reports out of the shared task inspector. */
export function validTaskFinding(
  f: CouncilReportedFinding, sessionId: string | null, cycleStartedAt: number, history: boolean,
): boolean {
  if (f == null || f.schemaVersion !== 1
    || typeof f.id !== 'string' || !f.id
    || typeof f.workerId !== 'string' || !f.workerId
    || typeof f.cycleId !== 'string'
    || !Number.isSafeInteger(f.round) || f.round <= 0
    || !Number.isSafeInteger(f.reportMessageId) || f.reportMessageId <= 0
    || !(['critical', 'high', 'medium', 'low', 'info'] as string[]).includes(f.severity)
    || typeof f.title !== 'string' || typeof f.category !== 'string'
    || typeof f.lens !== 'string' || typeof f.explanation !== 'string'
    || f.evidenceVerified !== false || f.locationVerified !== false
    || !Array.isArray(f.verifiedEvidenceRefs) || f.verifiedEvidenceRefs.length !== 0) return false;
  if (!sessionId) return true; // Legacy projections may omit the native task identity.
  const prefix = sessionId + ':';
  if (!f.cycleId.startsWith(prefix)) return false;
  const suffix = f.cycleId.slice(prefix.length);
  if (!/^[1-9]\d*$/.test(suffix)) return false;
  const since = Number(suffix);
  return Number.isSafeInteger(since) && since > 0
    && (history ? since <= cycleStartedAt : since === cycleStartedAt);
}

export function inspectRootFindings(
  current: CouncilReportedFinding[] | undefined, history: CouncilReportedFinding[] | undefined,
  sessionId: string | null, cycleStartedAt: number,
) {
  const currentInputs = Array.isArray(current) ? current : [];
  const historyInputs = Array.isArray(history) ? history : [];
  // A native finding ID identifies exactly one report claim across current and
  // historical views. Count identities before filtering malformed rows so an
  // invalid competing claim cannot make its sibling look unique.
  const findingIds = new Map<string, number>();
  for (const f of [...currentInputs, ...historyInputs]) {
    if (typeof f?.id === 'string') findingIds.set(f.id, (findingIds.get(f.id) ?? 0) + 1);
  }
  const validRootClaim = (f: CouncilReportedFinding, historical: boolean): boolean =>
    validTaskFinding(f, sessionId, cycleStartedAt, historical)
    && findingIds.get(f.id) === 1;
  const currentFindings = currentInputs.filter(f => validRootClaim(f, false));
  const historyFindings = historyInputs.filter(f => validRootClaim(f, true));
  // Omitted legacy lists are allowed; an explicitly malformed collection is
  // not an empty, trustworthy evidence projection.
  const malformedCollections = Number(current !== undefined && !Array.isArray(current))
    + Number(history !== undefined && !Array.isArray(history));
  const omittedFindingCount = currentInputs.length + historyInputs.length
    - currentFindings.length - historyFindings.length + malformedCollections;
  return { currentFindings, historyFindings, omittedFindingCount };
}
