/** Group visible schedules by stable project identity, keeping each workflow as one list item. */
export function groupSchedules<T extends { projectId: string; projectName: string; workflowId: string | null }>(
  shown: readonly T[], projects: readonly { id: string; name: string }[],
): { name: string; schedules: T[] }[] {
  const groups = new Map<string, { name: string; schedules: T[] }>(), placed = new Set<string>();
  for (const schedule of shown) {
    if (schedule.workflowId && placed.has(schedule.workflowId)) continue;
    if (schedule.workflowId) placed.add(schedule.workflowId);
    let group = groups.get(schedule.projectId);
    if (!group) {
      const name = projects.find(project => project.id === schedule.projectId)?.name || schedule.projectName || 'Threads';
      group = { name, schedules: [] };
      groups.set(schedule.projectId, group);
    }
    group.schedules.push(schedule);
  }
  return [...groups.values()];
}
