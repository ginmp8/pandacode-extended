// Only an explicit native recheck state permits the human acceptance flow.
// Missing or future gate values must not be interpreted as Council Off.
export function isHumanAcceptanceRecheck(gate: unknown): boolean {
  return gate === 'native_recheck_required';
}

// A directory refresh retires the inbox and any pending human decision.
// Commit a read in the same turn as its freshness check; a separate awaited
// return would leave a gap in which a newer refresh could supersede it.
export async function applyCurrentReviewObservation<T>(
  current: () => boolean, read: () => Promise<T>, apply: (value: T) => void,
): Promise<void> {
  let value: T;
  try {
    value = await read();
  } catch (cause) {
    if (current()) throw cause;
    return;
  }
  if (current()) apply(value);
}
