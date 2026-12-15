const nativeTriggers = new Set(['below_target', 'high_severity_finding', 'conflicting_verdict',
  'required_criterion', 'required_evidence']);

/** Native automatic S2 reasons are a distinct, bounded list, not approval. */
export function inspectChildEscalationTriggers(input: unknown, strategy: unknown, forced: unknown): {
  triggers: string[]; malformed: boolean;
} {
  if (input === undefined) return { triggers: [], malformed: false };
  if (!Array.isArray(input) || input.length > nativeTriggers.size
    || (input.length > 0 && (strategy !== 'escalated' || (forced !== undefined && forced !== false)))) {
    return { triggers: [], malformed: true };
  }
  const triggers: string[] = [];
  for (const reason of input) {
    if (typeof reason !== 'string' || !nativeTriggers.has(reason) || triggers.includes(reason)) {
      return { triggers: [], malformed: true };
    }
    triggers.push(reason);
  }
  return { triggers, malformed: false };
}
