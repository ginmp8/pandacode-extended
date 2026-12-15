/** Keep acknowledged task executors across overlapping native roster reads.
 * The native Council still independently validates reviewer authority. */
export function createTaskBotLinks(read: () => Promise<Record<string, string>>) {
  let links = new Map<string, string>();
  let issued = 0, applied = 0;
  const pending = new Set<Map<string, string | null>>();

  function assign(id: string, bot: string | null): void {
    if (bot === null) links.delete(id);
    else links.set(id, bot);
    // Only reads already in flight need the acknowledged local change.
    for (const updates of pending) updates.set(id, bot);
  }

  return {
    get: (id: string) => links.get(id),
    has: (id: string) => links.has(id),
    set: (id: string, bot: string) => assign(id, bot),
    delete: (id: string) => assign(id, null),
    async refresh(): Promise<void> {
      const request = ++issued;
      const updates = new Map<string, string | null>();
      pending.add(updates);
      try {
        const incoming = await read();
        if (request <= applied) return;
        const next = new Map(Object.entries(incoming));
        for (const [id, bot] of updates) {
          if (bot === null) next.delete(id);
          else next.set(id, bot);
        }
        links = next;
        applied = request;
      } catch {
        // Keep the last known links when a native read is unavailable.
      } finally {
        pending.delete(updates);
      }
    },
  };
}
