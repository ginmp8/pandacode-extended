/* The GitHub view's Actions tab: recent workflow runs with their event, the pull request each
 * belongs to, attempts and duration, filtered by event and pull request (a pull request row's
 * Runs action opens the same filter). A row expands to its jobs and artifacts, read lazily with
 * `github_run_details`: each job's steps and check-run summary, and a re-run's earlier attempts.
 * Runs GitHub couldn't start (`startup_failure`) read "Didn't start". */
import { escape, icon } from './dom';
import { oid, sameRepo, verifiedAttempt, relation, associations, completeness, filterRuns, type HubRunSnapshot } from './github-runs';
import { age } from './github-hub-prompts';
import { glyph, type HubPull } from './github-hub';

export interface HubRun { id: number; workflow: string; title: string; branch: string; event: string; state: string; createdAt: string; startedAt: string; updatedAt: string; url: string; attempt: number; attemptVerified?: boolean; /** Conflicting duplicate response metadata, set only by normalization. */ ambiguousIdentity?: boolean; pulls: number[]; repo?: string; headRepoId?: string | null; workflowId?: number | null; testedSha?: string | null; associations?: RunAssociation[] }
export interface RunAssociation { pull: number; repo: string; sourceHeadSha: string | null }
export interface RunEvidence { repo: string; paired: boolean; retained?: HubRun[]; at?: number; refreshing?: boolean; error?: string }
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

function filters(runs: HubRun[], pulls: HubPull[] | undefined, filter: RunFilter, repo: string): string {
  const events = [...new Set(runs.map(run => run.event).filter(Boolean))].sort();
  const numbers = [...new Set([...runs.flatMap(run => associations(run, pulls, repo).map(link => link.number)), ...(pulls ?? []).map(pull => pull.number), ...(filter.pull ? [filter.pull] : [])])].sort((a, b) => b - a);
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
  const summary = (item: RunJob) => load.summaries?.[item.id] ? `<div class="gh-job-summary markdown" role="group" aria-label="Summary of ${escape(item.name)}">${load.summaries[item.id]}</div>` : '';
  const job = (item: RunJob) => `<li class="gh-job"><div class="gh-job-head">${statusBadge(item.state)}<span class="gh-row-title">${escape(item.name)}</span><span class="gh-duration">${time(item)}</span>${item.url ? `<button type="button" class="gh-act" data-gh-open="${escape(item.url)}" aria-label="Open job ${escape(item.name)} on GitHub">${icon('external')}</button>` : ''}</div>
    ${item.steps?.length ? `<ol class="gh-steps" aria-label="Steps of ${escape(item.name)}">${item.steps.map(step).join('')}</ol>` : ''}${summary(item)}</li>`;
  const attempt = (item: RunAttempt) => `<li class="gh-attempt-item"><div class="gh-job-head">${statusBadge(item.state)}<span class="gh-row-title">Attempt ${item.attempt}</span><span class="gh-duration">${escape(span(item.startedAt, item.updatedAt, item.state === 'in_progress', now))}</span>${item.url ? `<button type="button" class="gh-act" data-gh-open="${escape(item.url)}" aria-label="Open attempt ${item.attempt} on GitHub">${icon('external')}</button>` : ''}</div>
    ${item.jobs.length ? `<ul>${item.jobs.map(job).join('')}</ul>` : '<p class="gh-note">No jobs ran.</p>'}</li>`;
  const artifact = (item: RunArtifact) => `<li class="gh-artifact">${icon('download')}<span class="gh-row-title">${escape(item.name)}</span><span class="gh-duration">${item.expired ? 'Expired' : escape(size(item.size))}</span></li>`;
  return `${blocked}<div class="gh-run-section"><b>Jobs${run.attemptVerified !== false && run.attempt > 1 ? ` · attempt ${run.attempt}` : ''}</b>${jobs.length ? `<ul>${jobs.map(job).join('')}</ul>` : '<p class="gh-note">No jobs ran.</p>'}</div>
    <div class="gh-run-section"><b>Artifacts</b>${artifacts.length ? `<ul>${artifacts.map(artifact).join('')}</ul>` : '<p class="gh-note">No artifacts uploaded.</p>'}</div>
    ${attempts.length ? `<div class="gh-run-section gh-attempts"><b>Earlier attempts</b><ul>${attempts.map(attempt).join('')}</ul></div>` : ''}`;
}

export function runsBody(snapshot: HubRunSnapshot, pulls: HubPull[] | undefined, filter: RunFilter, query: string, expanded: Set<number>, details: (run: HubRun) => DetailsLoad | undefined, now = Date.now(), evidence?: RunEvidence): string {
  const { totalCount } = snapshot;
  const coverage = completeness(snapshot);
  const notice = coverage === 'complete' ? '' : `<p class="gh-note" role="status">${coverage === 'partial'
    ? `Loaded ${snapshot.runs.length} of ${totalCount} runs.` : `Loaded ${snapshot.runs.length} runs. Total unknown.`} Filters apply to loaded runs only.</p>`;
  const runs = [...snapshot.runs, ...(evidence?.retained ?? [])];
  const repo = evidence?.repo ?? '';
  const allMatching = filterRuns(runs, pulls, { ...filter, latest: false }, query, repo);
  const list = filter.latest ? filterRuns(runs, pulls, filter, query, repo) : allMatching;
  const selected = pulls?.find(pull => pull.number === filter.pull);
  const head = selected?.headRepoId?.trim() && sameRepo(selected.repo, repo) ? oid(selected.headOid) : undefined;
  const fresh = Boolean(evidence?.paired && coverage === 'complete' && snapshot.complete === true && evidence.at &&
    now - evidence.at >= 0 && now - evidence.at < 60_000 && !evidence.error && !evidence.refreshing);
  const byRelation = selected && repo ? snapshot.runs.map(run => relation(run, selected, repo)) : [];
  const current = byRelation.includes('current');
  const unknown = byRelation.includes('unknown');
  const filtered = Boolean(filter.event || query);
  const selectedStatus = !filter.pull ? '' : !head || !fresh ? 'Current-head run status unverified.'
    : current ? 'At the last refresh, runs matched this PR head.'
    : !unknown && !filtered ? 'No run yet for this PR head.'
    : 'Current-head run status unverified.';
  const snapshotStatus = evidence?.error ? 'Refresh failed. Latest run status is unverified.'
    : evidence?.refreshing && evidence.at ? 'Refreshing; showing the last successful run data.'
    : evidence && !snapshot.complete ? 'Partial run snapshot. Latest run status is unverified.'
    : evidence?.at && !fresh ? 'Showing last-known run data. Latest run status is unverified.' : '';
  const stamp = evidence?.at ? new Date(evidence.at).toISOString() : '';
  const status = [snapshotStatus, selectedStatus, head ? `${fresh ? 'Current' : 'Last-known'} PR source head: ${head}` : '', stamp ? `Last successful run refresh: ${stamp}` : ''].filter(Boolean).map(label => `<p class="gh-note">${escape(label)}</p>`).join('');
  const row = (run: HubRun) => {
    const links = associations(run, pulls, repo);
    const chips = links.map(({ number: pull, source }) => {
      const inferred = source === 'inferred';
      const label = `Show runs for #${pull} · ${inferred ? 'Inferred from same head branch' : source === 'hint' ? 'Unverified pull request hint' : 'Linked by GitHub'} · ${escape(run.branch)}`;
      return `<button type="button" class="gh-ref gh-run-pull" data-gh-run-pull="${pull}" aria-label="${label}" title="${label}">${glyph('pull')}#${pull}</button>${inferred ? '<span class="gh-ref">Inferred</span>' : source === 'hint' ? '<span class="gh-ref">Unverified hint</span>' : ''}`;
    }).join('');
    const open = expanded.has(run.id), time = runDuration(run, now);
    const matchPull = selected ?? (links.length === 1 ? pulls?.find(p => p.number === links[0].number) : undefined);
    const match = matchPull && repo ? relation(run, matchPull, repo) : 'unrelated';
    const matchLabel = match === 'current' ? (fresh ? 'Current PR head' : 'Last-known head match')
      : match === 'earlier' ? (fresh ? 'Other PR revision' : 'Other than last-known PR revision')
      : match === 'unknown' ? 'PR head unverified' : '';
    const revision = oid(run.testedSha);
    const fix = run.state === 'failed' || run.state === 'not_started' ? `<button type="button" class="gh-act gh-primary" data-gh-run-fix>${icon('spark')}Fix</button>` : '';
    return `<div class="gh-run-item"><div class="gh-row gh-run" data-gh-run="${run.id}" tabindex="-1">${!fresh && evidence ? statusBadge(`${evidence.at ? 'Last known' : 'Reported'}: ${STATUS[run.state]?.[1] ?? run.state}`) : selected && match === 'unknown' ? statusBadge(`Reported: ${STATUS[run.state]?.[1] ?? run.state}`) : statusBadge(run.state)}<span class="gh-workflow">${escape(run.workflow)}</span>
        ${chips}<span class="gh-row-title" title="${escape(run.title)}">${escape(run.title)}</span>
        <span class="gh-row-meta"><span class="gh-event" data-event="${escape(run.event)}">${escape(eventLabel(run.event))}</span>${matchLabel ? `<span class="gh-ref" data-gh-run-relation="${fresh ? match : 'stale'}" title="As of the displayed snapshot">${escape(matchLabel)}</span>` : ''}${revision ? `<span class="gh-ref" title="Reported workflow run SHA: ${revision}">Run SHA ${revision.slice(0, 12)}</span>` : ''}${chips ? '' : `<span class="gh-ref" title="${escape(run.branch)}">${glyph('pull')}${escape(run.branch)}</span>`}${verifiedAttempt(run) && run.attempt > 1 ? `<span class="gh-attempt" title="Attempt ${run.attempt}">×${run.attempt}</span>` : ''}${time ? `<span class="gh-duration" title="Duration">${escape(time)}</span>` : ''}</span>
        <time>${escape(age(run.createdAt))}</time>
        <span class="gh-actions"><button type="button" class="gh-act" data-gh-run-toggle aria-expanded="${open}" aria-controls="gh-run-${run.id}">${icon('chevron')}Details</button><button type="button" class="gh-act" data-gh-open="${escape(run.url)}">${icon('external')}Open</button>${fix}</span></div>
      ${open ? `<div class="gh-run-details" id="gh-run-${run.id}">${detailsBody(run, details(run), now)}</div>` : ''}</div>`;
  };
  const visible = new Set(list.map(run => run.id));
  const older = allMatching.filter(run => !visible.has(run.id));
  const history = older.length ? `<details class="gh-run-section"><summary>Earlier runs (${older.length})</summary><ul>${older.map(run => `<li><button type="button" class="gh-act" data-gh-open="${escape(run.url)}">Open run ${run.id}: ${escape(run.workflow)}</button></li>`).join('')}</ul></details>` : '';
  const empty = coverage !== 'complete' ? (runs.length ? 'No matching runs among loaded runs.' : 'No runs loaded.') : query || filter.event || filter.pull ? 'No matching runs shown.' : 'No workflow runs in this snapshot.';
  return filters(runs, pulls, filter, repo) + notice + status + `<div class="gh-list">${list.length ? list.map(row).join('') : `<p class="gh-note">${empty}</p>`}${history}</div>`;
}
