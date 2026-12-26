/* The GitHub view's Actions tab: recent workflow runs with their event, the pull request each
 * belongs to, attempts and duration, filtered by event and pull request (a pull request row's
 * Runs action opens the same filter). A row expands to its jobs and artifacts, read lazily with
 * `github_run_details`: each job's steps and check-run summary, and a re-run's earlier attempts.
 * Runs GitHub couldn't start (`startup_failure`) read "Didn't start". */
import { escape, icon } from './dom';
import { age } from './github-hub-prompts';
import { glyph, type HubPull } from './github-hub';

export interface HubRun { id: number; workflow: string; title: string; branch: string; event: string; state: string; createdAt: string; startedAt: string; updatedAt: string; url: string; attempt: number; attemptVerified?: boolean; /** Conflicting duplicate response metadata, set only by normalization. */ ambiguousIdentity?: boolean; pulls: number[]; repo?: string; headRepoId?: string | null; workflowId?: number | null; testedSha?: string | null; associations?: RunAssociation[] }
export interface RunAssociation { pull: number; repo: string; sourceHeadSha: string | null }
export interface RunsSnapshot { items: HubRun[]; complete: boolean }
export interface RunEvidence { repo: string; paired: boolean; complete: boolean; at?: number; refreshing?: boolean; error?: string }
export interface RunStep { name: string; state: string; startedAt: string; completedAt: string }
/** `summary` is the job's check-run summary as Markdown, bounded natively. */
export interface RunJob { id: number; name: string; state: string; startedAt: string; completedAt: string; url: string; steps: RunStep[]; summary: string }
export interface RunArtifact { name: string; size: number; expired: boolean }
export interface RunAttempt { attempt: number; state: string; startedAt: string; updatedAt: string; url: string; jobs: RunJob[] }
export interface RunDetails { jobs: RunJob[]; artifacts: RunArtifact[]; attempts: RunAttempt[] }
/** `summaries` holds each job summary already rendered to sanitized HTML, by job id. */
export type DetailsLoad = { details?: RunDetails; summaries?: Record<number, string>; error?: string };
/** Event ('' = any), pull request number (0 = any), and whether to keep only each pull request's latest run per workflow. */
export interface RunFilter { event: string; pull: number; latest: boolean }

/** CI states from pull request check rollups, workflow runs and jobs: [tone, label]. */
const STATUS: Record<string, [string, string]> = {
  passing: ['passed', 'Passed'], passed: ['passed', 'Passed'], failing: ['failed', 'Failed'], failed: ['failed', 'Failed'],
  pending: ['running', 'Pending'], in_progress: ['running', 'In progress'], queued: ['queued', 'Queued'], cancelled: ['quiet', 'Cancelled'],
  not_started: ['blocked', 'Didn’t start'],
};
export const statusBadge = (state: string, cls = '', attrs = '') => { const [tone, label] = STATUS[state] ?? ['quiet', state]; return `<span class="gh-status ${cls}" data-status="${tone}" ${attrs}>${escape(label)}</span>`; };
const EVENTS: Record<string, string> = { pull_request: 'Pull request', pull_request_target: 'Pull request target', push: 'Push', schedule: 'Schedule', workflow_dispatch: 'Manual', release: 'Release', merge_group: 'Merge queue' };
const eventLabel = (event: string) => EVENTS[event] ?? event.replace(/_/g, ' ');

const sameRepo = (a: string | undefined, b: string | undefined) => Boolean(a && b && a.toLowerCase() === b.toLowerCase());
const oid = (value: string | null | undefined) => value && /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(value) ? value : undefined;
const positiveId = (value: number | null | undefined) => Number.isSafeInteger(value) && value! > 0;
const verifiedAttempt = (run: HubRun) => run.attemptVerified === true && positiveId(run.attempt);

type Relation = 'current' | 'earlier' | 'unknown' | 'unrelated';
function relation(run: HubRun, pull: HubPull, repo: string): Relation {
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
  const sources = new Set(exact.map(link => oid(link.sourceHeadSha)));
  const source = sources.values().next().value;
  // GitHub can associate a PR with runs on its branch after that PR advances.
  // Require its reported run SHA to independently match the association, or
  // the same PR snapshot's explicitly reported current merge-test commit.
  const reported = oid(run.testedSha), mergeTest = oid(pull.mergeTestOid);
  if (run.event === 'pull_request_target' || !verifiedAttempt(run) || !positiveId(run.id) || !positiveId(run.workflowId) || !positiveId(pull.number) ||
    !sameRepo(run.repo, repo) || !sameRepo(pull.repo, repo) || !head || sources.size !== 1 ||
    !source || !reported || !pull.headRepoId?.trim() || pull.headRepoId !== run.headRepoId) return 'unknown';
  if (source === reported) return source === head ? 'current' : 'earlier';
  return run.event === 'pull_request' && source === head && mergeTest === reported && mergeTest !== head ? 'current' : 'unknown';
}

const legacyRunHints = (run: HubRun) => !('associations' in run || 'repo' in run || 'headRepoId' in run ||
  'testedSha' in run || 'workflowId' in run || 'attemptVerified' in run || 'ambiguousIdentity' in run);

/** Association navigation, not proof that the run tested the current PR head.
 * The old number-only response supplies an explicitly unverified hint. */
export function runPull(run: HubRun, _pulls: HubPull[] | undefined): number {
  if (legacyRunHints(run)) return positiveId(run.pulls[0]) ? run.pulls[0] : 0;
  if (run.ambiguousIdentity || !run.repo || !run.headRepoId?.trim()) return 0;
  const links = run.associations ?? [];
  if (!links.length || links.some(link => !sameRepo(link.repo, run.repo) ||
      !positiveId(link.pull) || !oid(link.sourceHeadSha))) return 0;
  const exact = new Set(links.map(link => `${link.pull}:${link.sourceHeadSha}`));
  return exact.size === 1 ? links[0].pull : 0;
}

/** 45s, 4m 30s, 1h 5m. */
export function duration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return '';
  const seconds = Math.round(ms / 1000);
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}m${seconds % 60 ? ` ${seconds % 60}s` : ''}`;
  return `${Math.floor(minutes / 60)}h${minutes % 60 ? ` ${minutes % 60}m` : ''}`;
}
const span = (start: string, end: string, running: boolean, now: number) => {
  const from = Date.parse(start);
  return Number.isFinite(from) ? duration((running ? now : Date.parse(end)) - from) : '';
};
const runDuration = (run: HubRun, now: number) => run.state === 'queued' || run.state === 'not_started' ? '' : span(run.startedAt || run.createdAt, run.updatedAt, run.state === 'in_progress', now);
export function size(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KB', 'MB', 'GB'];
  let value = bytes / 1024, unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit++; }
  return `${value < 10 ? value.toFixed(1) : Math.round(value)} ${units[unit]}`;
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

/** Runs matching the public filters; association evidence is evaluated without those filters. */
export function filterRuns(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter, query: string, repo = ''): HubRun[] {
  const selected = pulls?.find(pull => pull.number === filter.pull);
  const list = uniqueRuns(runs).filter(run => {
    const pull = runPull(run, pulls);
    if (filter.event && run.event !== filter.event) return false;
    if (filter.pull && (selected && repo ? relation(run, selected, repo) === 'unrelated' : pull !== filter.pull)) return false;
    return !query || `${run.id} ${run.workflow} ${run.title} ${run.branch} ${run.state} ${run.event} ${pull ? `#${pull}` : ''}`.toLowerCase().includes(query.toLowerCase());
  });
  if (!filter.latest) return list;
  const newest = new Map<string, HubRun>();
  const key = (run: HubRun): string => {
    const pull = selected ?? pulls?.find(item => item.number === runPull(run, pulls));
    const match = pull && repo ? relation(run, pull, repo) : 'unknown';
    return pull && match !== 'unknown' && match !== 'unrelated' && positiveId(run.workflowId)
      ? `${repo.toLowerCase()}#${pull.number}#${run.workflowId}#${match}` : `run#${run.id}`;
  };
  for (const run of list) {
    const id = key(run), previous = newest.get(id);
    const created = Date.parse(run.createdAt), oldCreated = previous ? Date.parse(previous.createdAt) : NaN;
    if (!previous || created > oldCreated || (created === oldCreated && run.id > previous.id)) newest.set(id, run);
  }
  return list.filter(run => newest.get(key(run)) === run);
}

function filters(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter): string {
  const events = [...new Set(runs.map(run => run.event).filter(Boolean))].sort();
  const numbers = [...new Set([...runs.map(run => runPull(run, pulls)).filter(Boolean), ...(pulls ?? []).map(pull => pull.number), ...(filter.pull ? [filter.pull] : [])])].sort((a, b) => b - a);
  const option = (value: string | number, label: string, on: boolean) => `<option value="${escape(String(value))}" ${on ? 'selected' : ''}>${escape(label)}</option>`;
  return `<div class="gh-run-filters">
    <select data-gh-run-filter="event" aria-label="Filter runs by event">${option('', 'All events', !filter.event)}${events.map(event => option(event, eventLabel(event), event === filter.event)).join('')}</select>
    <select data-gh-run-filter="pull" aria-label="Filter runs by pull request">${option(0, 'All pull requests', !filter.pull)}${numbers.map(n => option(n, `#${n}${pulls?.find(pull => pull.number === n) ? ` ${pulls.find(pull => pull.number === n)!.title}` : ''}`, n === filter.pull)).join('')}</select>
    <label class="gh-run-latest"><input type="checkbox" data-gh-run-filter="latest" ${filter.latest ? 'checked' : ''}>Latest per pull request</label>
    ${filter.event || filter.pull || filter.latest ? '<button type="button" class="gh-act" data-gh-run-clear>Clear</button>' : ''}
    <button type="button" class="gh-act gh-workflow-check" data-gh-workflow-check title="Ask an agent to check .github/workflows for YAML errors, unknown runner labels and missing actions">${icon('spark')}Check workflow files</button></div>`;
}

function detailsBody(run: HubRun, load: DetailsLoad | undefined, now: number): string {
  const blocked = run.state === 'not_started'
    ? `<p class="gh-note gh-run-blocked">${icon('alert')}GitHub couldn’t start this run. The workflow file is likely invalid (a YAML or schema error), uses an action or reusable workflow that doesn’t exist, or asks for a runner that isn’t available.</p>` : '';
  if (!load) return `${blocked}<p class="gh-note" role="status">Loading jobs…</p>`;
  if (load.error) return `${blocked}<p class="gh-note">Couldn’t load jobs: ${escape(load.error)}</p>`;
  const { jobs, artifacts, attempts = [] } = load.details!;
  const time = (item: { state: string; startedAt: string; completedAt: string }) => escape(item.state === 'queued' ? '' : span(item.startedAt, item.completedAt, item.state === 'in_progress', now));
  const step = (item: RunStep) => `<li class="gh-step">${statusBadge(item.state)}<span class="gh-row-title">${escape(item.name)}</span><span class="gh-duration">${time(item)}</span></li>`;
  const summary = (item: RunJob) => load.summaries?.[item.id] ? `<div class="gh-job-summary md" aria-label="Summary of ${escape(item.name)}">${load.summaries[item.id]}</div>` : '';
  const job = (item: RunJob) => `<li class="gh-job"><div class="gh-job-head">${statusBadge(item.state)}<span class="gh-row-title">${escape(item.name)}</span><span class="gh-duration">${time(item)}</span>${item.url ? `<button type="button" class="gh-act" data-gh-open="${escape(item.url)}" aria-label="Open job ${escape(item.name)} on GitHub">${icon('external')}</button>` : ''}</div>
    ${item.steps?.length ? `<ol class="gh-steps" aria-label="Steps of ${escape(item.name)}">${item.steps.map(step).join('')}</ol>` : ''}${summary(item)}</li>`;
  const attempt = (item: RunAttempt) => `<li class="gh-attempt-item"><div class="gh-job-head">${statusBadge(item.state)}<span class="gh-row-title">Attempt ${item.attempt}</span><span class="gh-duration">${escape(span(item.startedAt, item.updatedAt, item.state === 'in_progress', now))}</span>${item.url ? `<button type="button" class="gh-act" data-gh-open="${escape(item.url)}" aria-label="Open attempt ${item.attempt} on GitHub">${icon('external')}</button>` : ''}</div>
    ${item.jobs.length ? `<ul>${item.jobs.map(job).join('')}</ul>` : '<p class="gh-note">No jobs ran.</p>'}</li>`;
  const artifact = (item: RunArtifact) => `<li class="gh-artifact">${icon('download')}<span class="gh-row-title">${escape(item.name)}</span><span class="gh-duration">${item.expired ? 'Expired' : escape(size(item.size))}</span></li>`;
  return `${blocked}<div class="gh-run-section"><b>Jobs${run.attemptVerified !== false && run.attempt > 1 ? ` · attempt ${run.attempt}` : ''}</b>${jobs.length ? `<ul>${jobs.map(job).join('')}</ul>` : '<p class="gh-note">No jobs ran.</p>'}</div>
    <div class="gh-run-section"><b>Artifacts</b>${artifacts.length ? `<ul>${artifacts.map(artifact).join('')}</ul>` : '<p class="gh-note">No artifacts uploaded.</p>'}</div>
    ${attempts.length ? `<div class="gh-run-section gh-attempts"><b>Earlier attempts</b><ul>${attempts.map(attempt).join('')}</ul></div>` : ''}`;
}

export function runsBody(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter, query: string, expanded: Set<number>, details: (run: HubRun) => DetailsLoad | undefined, now = Date.now(), evidence?: RunEvidence): string {
  const repo = evidence?.repo ?? '';
  const allMatching = filterRuns(runs, pulls, { ...filter, latest: false }, query, repo);
  const list = filter.latest ? filterRuns(runs, pulls, filter, query, repo) : allMatching;
  const selected = pulls?.find(pull => pull.number === filter.pull);
  const head = selected && sameRepo(selected.repo, repo) ? oid(selected.headOid) : undefined;
  const fresh = Boolean(evidence?.paired && evidence.complete && evidence.at &&
    now - evidence.at >= 0 && now - evidence.at < 60_000 && !evidence.error && !evidence.refreshing);
  const byRelation = selected && repo ? uniqueRuns(runs).map(run => relation(run, selected, repo)) : [];
  const current = byRelation.includes('current');
  const unknown = byRelation.includes('unknown');
  const filtered = Boolean(filter.event || query);
  const selectedStatus = !filter.pull ? '' : !head || !fresh ? 'Current-head run status unverified.'
    : current ? 'At the last refresh, runs matched this PR head.'
    : evidence?.complete && !unknown && !filtered ? 'No run yet for this PR head.'
    : 'Current-head run status unverified.';
  const snapshotStatus = evidence?.error ? 'Refresh failed. Latest run status is unverified.'
    : evidence?.refreshing && evidence.at ? 'Refreshing; showing the last successful run data.'
    : evidence && !evidence.complete ? 'Partial run snapshot. Latest run status is unverified.'
    : evidence?.at && !fresh ? 'Showing last-known run data. Latest run status is unverified.' : '';
  const stamp = evidence?.at ? new Date(evidence.at).toISOString() : '';
  const status = [snapshotStatus, selectedStatus, head ? `${fresh ? 'Current' : 'Last-known'} PR source head: ${head}` : '', stamp ? `Last successful run refresh: ${stamp}` : ''].filter(Boolean).map(label => `<p class="gh-note">${escape(label)}</p>`).join('');
  const row = (run: HubRun) => {
    const pull = runPull(run, pulls), open = expanded.has(run.id), time = runDuration(run, now);
    const matchPull = selected ?? pulls?.find(p => p.number === pull);
    const match = matchPull && repo ? relation(run, matchPull, repo) : 'unrelated';
    const matchLabel = match === 'current' ? (fresh ? 'Current PR head' : 'Last-known head match')
      : match === 'earlier' ? (fresh ? 'Other PR revision' : 'Other than last-known PR revision')
      : match === 'unknown' ? 'PR head unverified' : '';
    const revision = oid(run.testedSha);
    const fix = run.state === 'failed' || run.state === 'not_started' ? `<button type="button" class="gh-act gh-primary" data-gh-run-fix>${icon('spark')}Fix</button>` : '';
    return `<div class="gh-run-item"><div class="gh-row gh-run" data-gh-run="${run.id}" tabindex="-1">${!fresh && evidence ? statusBadge(`${evidence.at ? 'Last known' : 'Reported'}: ${STATUS[run.state]?.[1] ?? run.state}`) : selected && match === 'unknown' ? statusBadge(`Reported: ${STATUS[run.state]?.[1] ?? run.state}`) : statusBadge(run.state)}<span class="gh-workflow">${escape(run.workflow)}</span>
        ${pull ? `<button type="button" class="gh-ref gh-run-pull" data-gh-run-pull="${pull}" title="${escape(run.branch)} · ${legacyRunHints(run) ? 'Unverified pull request hint · ' : ''}Show runs for #${pull}">${glyph('pull')}#${pull}${legacyRunHints(run) ? ' (unverified hint)' : ''}</button>` : ''}<span class="gh-row-title" title="${escape(run.title)}">${escape(run.title)}</span>
        <span class="gh-row-meta"><span class="gh-event" data-event="${escape(run.event)}">${escape(eventLabel(run.event))}</span>${matchLabel ? `<span class="gh-ref" data-gh-run-relation="${fresh ? match : 'stale'}" title="As of the displayed snapshot">${escape(matchLabel)}</span>` : ''}${revision ? `<span class="gh-ref" title="Reported workflow run SHA: ${revision}">Run SHA ${revision.slice(0, 12)}</span>` : ''}${pull ? '' : `<span class="gh-ref" title="${escape(run.branch)}">${glyph('pull')}${escape(run.branch)}</span>`}${verifiedAttempt(run) && run.attempt > 1 ? `<span class="gh-attempt" title="Attempt ${run.attempt}">×${run.attempt}</span>` : ''}${time ? `<span class="gh-duration" title="Duration">${escape(time)}</span>` : ''}</span>
        <time>${escape(age(run.createdAt))}</time>
        <span class="gh-actions"><button type="button" class="gh-act" data-gh-run-toggle aria-expanded="${open}" aria-controls="gh-run-${run.id}">${icon('chevron')}Details</button><button type="button" class="gh-act" data-gh-open="${escape(run.url)}">${icon('external')}Open</button>${fix}</span></div>
      ${open ? `<div class="gh-run-details" id="gh-run-${run.id}">${detailsBody(run, details(run), now)}</div>` : ''}</div>`;
  };
  const visible = new Set(list.map(run => run.id));
  const older = allMatching.filter(run => !visible.has(run.id));
  const history = older.length ? `<details class="gh-run-section"><summary>Earlier runs (${older.length})</summary><ul>${older.map(run => `<li><button type="button" class="gh-act" data-gh-open="${escape(run.url)}">Open run ${run.id}: ${escape(run.workflow)}</button></li>`).join('')}</ul></details>` : '';
  const empty = query || filter.event || filter.pull ? 'No matching runs shown.' : 'No workflow runs in this snapshot.';
  return filters(runs, pulls, filter) + status + `<div class="gh-list">${list.length ? list.map(row).join('') : `<p class="gh-note">${empty}</p>`}${history}</div>`;
}
