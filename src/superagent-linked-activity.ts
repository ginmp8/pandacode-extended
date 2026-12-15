interface LinkedActivityRow {
  sourceId: string;
  deliveryId: string;
  at: number;
  subjectKey: string;
  decision: string;
  eventKind: string;
  reviewCommitSha?: string | null;
  checkHeadSha?: string | null;
}

// Match the native events.rs token_ok grammar, including GitHub bot brackets.
export function isLinkedActivityKey(key: unknown): key is string {
  return typeof key === 'string' && /^[A-Za-z0-9_\[\]-]{1,128}$/.test(key);
}

// Legacy receipts may omit commit sidecars. Present identities must be valid
// before the renderer dereferences or displays them.
function isOptionalCommitSha(value: unknown): boolean {
  return value == null || (typeof value === 'string' && /^[0-9a-f]{40}$/i.test(value));
}

// Native SQL owns cross-source repository attestation. The UI checks the
// linked subject, permitted decision and immutable receipt ordering without
// requiring the observed source ID to equal the explicitly linked source ID.
export function requireLinkedActivityRows<T extends LinkedActivityRow>(
  rows: T[] | null, subjects: readonly string[], previous: readonly T[] = [],
): T[] {
  const invalid = () => new Error('Invalid native linked activity page; reload the inspector.');
  if (!Array.isArray(rows) || rows.length > 50) throw invalid();
  const allowed = new Set(subjects);
  const key = (row: LinkedActivityRow) => row.sourceId + ':' + row.deliveryId;
  const seen = new Set(previous.map(key));
  let last: LinkedActivityRow | undefined = previous[previous.length - 1];
  for (const row of rows) {
    if (!row || !Number.isSafeInteger(row.at) || row.at <= 0 ||
        !isLinkedActivityKey(row.sourceId) || !isLinkedActivityKey(row.deliveryId) ||
        !allowed.has(row.subjectKey) || row.decision !== 'observed_permitted' ||
        typeof row.eventKind !== 'string' || !row.eventKind.trim() ||
        !isOptionalCommitSha(row.reviewCommitSha) || !isOptionalCommitSha(row.checkHeadSha) ||
        seen.has(key(row)) || (last && !(row.at < last.at ||
          (row.at === last.at && (row.sourceId < last.sourceId ||
            (row.sourceId === last.sourceId && row.deliveryId < last.deliveryId)))))) {
      throw invalid();
    }
    seen.add(key(row));
    last = row;
  }
  return rows;
}
