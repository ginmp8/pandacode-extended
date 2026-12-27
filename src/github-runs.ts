import type { HubRun, RunFilter } from './github-actions';
import type { HubPull } from './github-hub';

export interface HubRunSnapshot { runs: HubRun[]; totalCount: number | null; complete?: boolean }

export function completeness({ runs, totalCount }: HubRunSnapshot): 'unknown' | 'partial' | 'complete' {
  if (totalCount == null || !Number.isSafeInteger(totalCount) || totalCount < runs.length) return 'unknown';
  return runs.length < totalCount ? 'partial' : 'complete';
}

export const sameRepo = (a: string | undefined, b: string | undefined) => Boolean(a && b && a.toLowerCase() === b.toLowerCase());
export const oid = (value: string | null | undefined) => value && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(value) ? value : undefined;
const positiveId = (value: number | null | undefined) => Number.isSafeInteger(value) && value! > 0;
export const verifiedAttempt = (run: HubRun) => run.attemptVerified === true && positiveId(run.attempt);

type Relation = 'current' | 'earlier' | 'unknown' | 'unrelated';
export function relation(run: HubRun, pull: HubPull, repo: string): Relation {
  if (run.ambiguousIdentity) return 'unknown';
  const links = run.associations ?? [];
  const exact = links.filter(link => link.pull === pull.number && sameRepo(link.repo, repo));
  if (run.repo && !sameRepo(run.repo, repo)) return exact.length ? 'unknown' : 'unrelated';
  const numberedHint = run.pulls.includes(pull.number) ||
    links.some(link => link.pull === pull.number && !link.repo);
  const head = oid(pull.headOid);
  if (!exact.length && !numberedHint) {
    // An otherwise unassociated push or other event can still plausibly
    // concern this head/branch. It must block a claim of no run, not prove CI.
    if ((run.branch && run.branch === pull.head) || (head && oid(run.testedSha) === head)) return 'unknown';
    if (links.some(link => link.repo && positiveId(link.pull))) return 'unrelated';
    if (!(run.event.startsWith('pull_request') && !run.branch)) return 'unrelated';
  }
  const source = exact.length === 1 ? oid(exact[0].sourceHeadSha) : undefined;
  // GitHub can associate a PR with runs on its branch after that PR advances.
  // Require its reported run SHA to independently match the association, or
  // the same PR snapshot's explicitly reported current merge-test commit.
  const reported = oid(run.testedSha), mergeTest = oid(pull.mergeTestOid);
  if (!run.event || !run.branch || run.event === 'pull_request_target' || !verifiedAttempt(run) || !positiveId(run.id) || !positiveId(run.workflowId) || !positiveId(pull.number) ||
    !sameRepo(run.repo, repo) || !sameRepo(pull.repo, repo) || !head ||
    !source || !reported || !pull.headRepoId?.trim() || pull.headRepoId !== run.headRepoId) return 'unknown';
  if (source === reported) return source === head ? 'current' : 'earlier';
  return run.event === 'pull_request' && source === head && mergeTest === reported && mergeTest !== head ? 'current' : 'unknown';
}

/** Collapse repeated representations of the same run to its highest attempt. */
export function uniqueRuns(runs: HubRun[]): HubRun[] {
  const newest = new Map<number, HubRun>();
  const invalid: HubRun[] = [];
  for (const run of runs) {
    if (!positiveId(run.id)) { invalid.push({ ...run, ambiguousIdentity: true, attemptVerified: false }); continue; }
    const previous = newest.get(run.id);
    if (!previous) { newest.set(run.id, run); continue; }
    // Numeric run identity alone is not enough to rank inconsistent representations.
    // Keep a reported row and its existing link but do not infer its latest attempt
    // or allow it to prove the selected PR has no current run.
    const conflicting = previous.ambiguousIdentity || run.ambiguousIdentity ||
      !sameRepo(previous.repo, run.repo) || !positiveId(previous.workflowId) || previous.workflowId !== run.workflowId ||
      !oid(previous.testedSha) || previous.testedSha !== run.testedSha ||
      !previous.event || previous.event !== run.event ||
      !previous.headRepoId?.trim() || previous.headRepoId !== run.headRepoId;
    if (conflicting || !verifiedAttempt(run) || !verifiedAttempt(previous)) {
      const lastKnown = Date.parse(run.updatedAt) > Date.parse(previous.updatedAt) ? run : previous;
      newest.set(run.id, { ...lastKnown, ambiguousIdentity: !!conflicting, attemptVerified: false });
      continue;
    }
    if (run.attempt > previous.attempt ||
      (run.attempt === previous.attempt && Date.parse(run.updatedAt) > Date.parse(previous.updatedAt))) newest.set(run.id, run);
  }
  return [...newest.values(), ...invalid];
}

export type RunResponse = HubRunSnapshot | { items: HubRun[]; complete: boolean } | HubRun[];

/** Older arrays and number-only snapshots carry no independent evidence of coverage. */
export function normalizeRuns(result: RunResponse): HubRunSnapshot {
  if (!result || typeof result !== 'object') throw new Error('Invalid workflow-run response');
  const rows = Array.isArray(result) ? result : 'runs' in result ? result.runs : result.items;
  if (!Array.isArray(rows)) throw new Error('Invalid workflow-run response');
  const runs = uniqueRuns(rows);
  const snapshot = { runs, totalCount: 'totalCount' in result && runs.length === rows.length &&
    runs.every(run => positiveId(run.id)) ? result.totalCount : null };
  const coverage = completeness(snapshot);
  return { runs, totalCount: coverage === 'unknown' ? null : snapshot.totalCount,
    complete: coverage === 'complete' && 'complete' in result && result.complete === true };
}

type Association = { number: number; source: 'github' | 'inferred' | 'hint' };

/** GitHub can omit links for forks. A branch shared by multiple open PRs cannot identify one. */
export function associations(run: HubRun, pulls: HubPull[] | undefined, repo = ''): Association[] {
  if (repo && run.repo && !sameRepo(run.repo, repo)) return [];
  // Native associations exclude foreign base repositories. Raw numbers on
  // metadata-bearing rows are hints only, never validated local links.
  const links = repo && run.associations ? run.associations.filter(link => sameRepo(link.repo, repo)) : undefined;
  const numbers = [...new Set((links ? links.map(link => link.pull) : run.pulls).filter(positiveId))];
  if (numbers.length) return numbers.map(number => ({ number, source: repo && !links ? 'hint' : 'github' }));
  if (run.pulls.length || run.associations?.length) return [];
  if (!run.branch || !run.event.startsWith('pull_request')) return [];
  const matches = pulls?.filter(pull => pull.head === run.branch);
  return matches?.length === 1 ? [{ number: matches[0].number, source: 'inferred' }] : [];
}

export function association(run: HubRun, pulls: HubPull[] | undefined): Association | undefined {
  return associations(run, pulls)[0];
}

/** Keep every PR link searchable. With evidence, rank current and historical
 * revisions independently and leave uncertain rows visible. */
export function filterRuns(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter, query: string, repo = ''): HubRun[] {
  const selected = pulls?.find(pull => pull.number === filter.pull);
  const latest = new Map<string, HubRun>();
  const groups = new Map<HubRun, string[]>();
  const list = runs.filter(run => {
    if (filter.event && run.event !== filter.event) return false;
    const numbers = associations(run, pulls, repo).map(link => link.number);
    if (filter.pull && !numbers.includes(filter.pull) &&
        !(repo && selected && !numbers.length && relation(run, selected, repo) === 'unknown')) return false;
    if (query && !`${run.id} ${run.workflow} ${run.title} ${run.branch} ${run.state} ${run.event} ${numbers.map(n => `#${n}`).join(' ')}`.toLowerCase().includes(query.toLowerCase())) return false;
    if (!filter.latest) return true;
    const targets = filter.pull ? [filter.pull] : numbers.length ? numbers : [run.branch];
    const keys = targets.map(target => {
      const pull = repo && pulls?.find(item => item.number === target);
      if (pull) {
        const match = relation(run, pull, repo);
        if (match === 'unknown' || match === 'unrelated') return `run:${run.id}`;
        return `pr:${target}:${match}:${run.workflowId}`;
      }
      return JSON.stringify([target, repo && positiveId(run.workflowId) ? run.workflowId : run.workflow]);
    });
    groups.set(run, keys);
    for (const key of keys) {
      const previous = latest.get(key);
      const created = Date.parse(run.createdAt), oldCreated = previous ? Date.parse(previous.createdAt) : NaN;
      if (!previous || (repo && (created > oldCreated || (created === oldCreated && run.id > previous.id)))) latest.set(key, run);
    }
    return true;
  });
  return filter.latest ? list.filter(run => groups.get(run)!.some(key => latest.get(key) === run)) : list;
}
