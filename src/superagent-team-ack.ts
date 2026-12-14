interface TeamCreationIntent {
  name: string;
  coordinatorBotId: string;
  workerBotId: string;
}

interface TeamCreationAck extends TeamCreationIntent {
  id: string;
  enabled: boolean;
  policyRevision: number;
}

// The directory read must verify an ACK, not grant a malformed ACK authority
// to substitute an existing Team or different requested roles/name.
export function requireNewTeamAck(
  created: TeamCreationAck | null | undefined,
  expected: TeamCreationIntent,
  existingIds: ReadonlySet<string>,
): void {
  if (!created || typeof created.id !== 'string' ||
      !/^[A-Za-z0-9_-]{1,128}$/.test(created.id) || existingIds.has(created.id) ||
      created.enabled !== false || created.policyRevision !== 1 ||
      created.name !== expected.name ||
      created.coordinatorBotId !== expected.coordinatorBotId ||
      created.workerBotId !== expected.workerBotId) {
    throw new Error('Native Team creation was acknowledged but does not match the requested new disabled Team. Refresh before retrying; the Team may already exist.');
  }
}
