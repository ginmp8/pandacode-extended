import type { HubRun, RunFilter } from './github-actions';
import type { HubPull } from './github-hub';

export interface HubRunSnapshot { runs: HubRun[]; totalCount: number | null }

export function completeness({ runs, totalCount }: HubRunSnapshot): 'unknown' | 'partial' | 'complete' {
  if (totalCount == null || !Number.isSafeInteger(totalCount) || totalCount < runs.length) return 'unknown';
  return runs.length < totalCount ? 'partial' : 'complete';
}

type Association = { number: number; source: 'github' | 'inferred' };

/** GitHub can omit links for forks. A branch shared by multiple open PRs cannot identify one. */
export function associations(run: HubRun, pulls: HubPull[] | undefined): Association[] {
  if (run.pulls.length) return [...new Set(run.pulls)].map(number => ({ number, source: 'github' }));
  if (!run.branch || !run.event.startsWith('pull_request')) return [];
  const matches = pulls?.filter(pull => pull.head === run.branch);
  return matches?.length === 1 ? [{ number: matches[0].number, source: 'inferred' }] : [];
}

export function association(run: HubRun, pulls: HubPull[] | undefined): Association | undefined {
  return associations(run, pulls)[0];
}

/** Runs matching the filter and search, newest first as GitHub lists them. */
export function filterRuns(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter, query: string): HubRun[] {
  const seen = new Set<string>();
  return runs.filter(run => {
    if (filter.event && run.event !== filter.event) return false;
    const numbers = associations(run, pulls).map(link => link.number);
    if (filter.pull && !numbers.includes(filter.pull)) return false;
    if (query && !`${run.id} ${run.workflow} ${run.title} ${run.branch} ${run.state} ${run.event} ${numbers.map(n => `#${n}`).join(' ')}`.toLowerCase().includes(query.toLowerCase())) return false;
    if (!filter.latest) return true;
    const groups = filter.pull ? [filter.pull] : numbers.length ? numbers : [run.branch];
    const keys = groups.map(group => `${typeof group === 'number' ? 'pr' : 'branch'}:${group}\n${run.workflow}`);
    const newest = keys.some(key => !seen.has(key));
    for (const key of keys) seen.add(key);
    return newest;
  });
}
