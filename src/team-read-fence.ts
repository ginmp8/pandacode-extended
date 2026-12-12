/** Fence native team reads against events, including a removal that leaves an
 * already-null cache unchanged. Track only in-flight reads, not tombstones. */
export function createTeamReadFence<T>(teams: ReadonlyMap<string, T | null>) {
  const pending = new Map<string, { count: number }>();
  return {
    begin(id: string): () => boolean {
      const known = teams.has(id), before = teams.get(id);
      const group = pending.get(id) ?? { count: 0 };
      group.count++;
      pending.set(id, group);
      // Call once, in the caller's finally block, even if the read failed.
      return () => {
        const current = pending.get(id) === group;
        if (--group.count === 0 && current) pending.delete(id);
        return current && teams.has(id) === known && teams.get(id) === before;
      };
    },
    invalidate(id: string): void { pending.delete(id); },
  };
}
