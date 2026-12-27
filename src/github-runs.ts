import type { HubRun, RunFilter } from './github-actions';
import type { HubPull } from './github-hub';

export interface HubRunSnapshot { runs: HubRun[]; totalCount: number | null }

export function completeness({ runs, totalCount }: HubRunSnapshot): 'unknown' | 'partial' | 'complete' {
  if (totalCount == null || !Number.isSafeInteger(totalCount) || totalCount < runs.length) return 'unknown';
  return runs.length < totalCount ? 'partial' : 'complete';
}

/** GitHub can omit links for forks. A branch shared by multiple open PRs cannot identify one. */
export function association(run: HubRun, pulls: HubPull[] | undefined): { number: number; source: 'github' | 'inferred' } | undefined {
  if (run.pulls.length) return { number: run.pulls[0], source: 'github' };
  if (!run.branch || !run.event.startsWith('pull_request')) return;
  const matches = pulls?.filter(pull => pull.head === run.branch);
  if (matches?.length === 1) return { number: matches[0].number, source: 'inferred' };
}

/** Runs matching the filter and search, newest first as GitHub lists them. */
export function filterRuns(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter, query: string): HubRun[] {
  const seen = new Set<string>();
  return runs.filter(run => {
    const pull = association(run, pulls)?.number;
    if (filter.event && run.event !== filter.event) return false;
    if (filter.pull && pull !== filter.pull) return false;
    if (query && !`${run.id} ${run.workflow} ${run.title} ${run.branch} ${run.state} ${run.event} ${pull ? `#${pull}` : ''}`.toLowerCase().includes(query.toLowerCase())) return false;
    if (!filter.latest) return true;
    const key = `${pull || run.branch}\n${run.workflow}`;
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}
