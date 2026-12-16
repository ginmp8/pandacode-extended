// Only an explicit native recheck state permits the human acceptance flow.
// Missing or future gate values must not be interpreted as Council Off.
export function isHumanAcceptanceRecheck(gate: unknown): boolean {
  return gate === 'native_recheck_required';
}
