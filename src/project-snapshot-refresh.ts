/** Keep the latest successfully applied project snapshot when notifications overlap. */
export function createProjectSnapshotRefresh<T>(
  readProjects: () => Promise<T[]>,
  publishProjects: (projects: T[]) => void,
  reloadSessions: () => Promise<void>,
): () => Promise<void> {
  let requested = 0;
  let applied = 0;
  return async () => {
    const request = ++requested;
    const projects = await readProjects();
    if (request > applied) {
      publishProjects(projects);
      applied = request;
    }
    // A successful notification still requests the existing session refresh,
    // even if a newer project snapshot is already visible.
    await reloadSessions();
  };
}
