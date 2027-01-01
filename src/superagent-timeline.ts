/**
 * Issue #179: pure, DOM-free validator, normalizer and viewer for the
 * versioned, redacted, read-only SuperAgent timeline.
 *
 * The module never reads live session state, launches providers or performs
 * network/filesystem I/O. It accepts only the strict exported contract and
 * renders escaped markup from fixed vocabulary; untrusted document text is
 * never echoed into diagnostics or viewers.
 */
import { traceRowHtml, type Trace } from './tool-trace.ts';

export const REDACTED_TIMELINE_ROOT = 'pandacode.superagent.redacted-timeline';
export const REDACTED_TIMELINE_VERSION = 1;
export const REDACTED_TIMELINE_EVENT_CAP = 200;
export const REDACTED_TIMELINE_MAX_BYTES = 65_536;

export const TIMELINE_INCLUDED_FIELDS: readonly string[] = [
  'Schema root, version and local desktop native snapshot provenance',
  'Scope: Ticket or Assignment attempt number (no raw identifiers)',
  'Relative millisecond event times (no absolute timestamps)',
  'Allowlisted Ticket, Assignment and audit event kinds',
  'Allowlisted Ticket/Assignment states and attempt-local correlation labels',
  'Known or unknown capture coverage, omission coverage and unknown event counts',
];

export const TIMELINE_EXCLUDED_FIELDS: readonly string[] = [
  'Ticket, Assignment, bot, session and provider identifiers',
  'Objectives, prompts, model requests, results and worker output',
  'Audit detail text, tool calls, tool inputs/outputs and effect payloads',
  'Absolute timestamps, filesystem paths and execution credentials',
];

const REDACTED_TIMELINE_ROOT_VALUE = REDACTED_TIMELINE_ROOT;
const REDACTED_TIMELINE_VERSION_VALUE = REDACTED_TIMELINE_VERSION;
const MAX_EVENT_KIND_BYTES = 128;

export type CaptureCoverage = 'exact' | 'unknown';
export type OmissionCoverage =
  | { kind: 'known'; count: number }
  | { kind: 'unknown' };
export type TimelineScope =
  | { kind: 'ticket' }
  | { kind: 'assignment'; attempt: number };
export type TimelineEventKind =
  | 'ticket_created'
  | 'ticket_state'
  | 'ticket_terminal'
  | 'assignment_created'
  | 'assignment_state'
  | 'assignment_terminal'
  | 'audit_admitted'
  | 'audit_manual_retry'
  | 'audit_native_dispatch_claimed'
  | 'audit_native_worker_mode'
  | 'audit_work_item_plan_approved'
  | 'audit_work_item_plan_reserved';

export type TimelineEvent = {
  relativeMs: number;
  kind: TimelineEventKind;
  attempt?: number;
  localCorrelation?: string;
  state?: string;
};

export type RedactedTimeline = {
  root: string;
  version: number;
  scope: TimelineScope;
  captureCoverage: CaptureCoverage;
  omissions: OmissionCoverage;
  unknownAuditEventCount: number;
  events: TimelineEvent[];
};

export type TimelineResult =
  | { ok: true; timeline: RedactedTimeline }
  | { ok: false; error: string };

const TICKET_ACTIVE_STATES: ReadonlySet<string> = new Set([
  'queued', 'running', 'waiting_approval', 'waiting_review', 'blocked',
]);
const TICKET_TERMINAL_STATES: ReadonlySet<string> = new Set([
  'completed', 'failed', 'stopped', 'interrupted', 'inconclusive',
]);
const ASSIGNMENT_TERMINAL_STATES: ReadonlySet<string> = new Set([
  'finished', 'failed', 'stopped', 'interrupted',
]);
const ALL_KNOWN_STATES: ReadonlySet<string> = new Set([
  ...TICKET_ACTIVE_STATES, ...TICKET_TERMINAL_STATES, ...ASSIGNMENT_TERMINAL_STATES,
]);
const EVENT_KINDS: ReadonlySet<string> = new Set<TimelineEventKind>([
  'ticket_created',
  'ticket_state',
  'ticket_terminal',
  'assignment_created',
  'assignment_state',
  'assignment_terminal',
  'audit_admitted',
  'audit_manual_retry',
  'audit_native_dispatch_claimed',
  'audit_native_worker_mode',
  'audit_work_item_plan_approved',
  'audit_work_item_plan_reserved',
]);
const TOP_LEVEL_KEYS: ReadonlySet<string> = new Set([
  'root', 'version', 'scope', 'captureCoverage', 'omissions',
  'unknownAuditEventCount', 'events',
]);
const SCOPE_KEYS: ReadonlySet<string> = new Set(['kind', 'attempt']);
const OMISSION_KEYS: ReadonlySet<string> = new Set(['kind', 'count']);
const EVENT_KEYS: ReadonlySet<string> = new Set([
  'relativeMs', 'kind', 'attempt', 'localCorrelation', 'state',
]);

const INVALID_JSON = 'Invalid redacted timeline JSON.';
const MESSAGE_ROOT = 'Unsupported redacted timeline root.';
const MESSAGE_VERSION = 'Unsupported redacted timeline version.';
const MESSAGE_OVERSIZED = 'Redacted timeline JSON exceeds the size limit.';
const MESSAGE_CAP = 'Redacted timeline exceeds the event cap.';

function fail(error: string): TimelineResult {
  return { ok: false, error };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function hasOwn(object: Record<string, unknown>, key: string): boolean {
  return Object.prototype.hasOwnProperty.call(object, key);
}

function hasOnlyKeys(object: Record<string, unknown>, allowed: ReadonlySet<string>): boolean {
  return Object.keys(object).every(key => allowed.has(key));
}

function isSafeNonNegativeInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 &&
    !Object.is(value, -0);
}

function isSafePositiveInteger(value: unknown): value is number {
  return typeof value === 'number' && Number.isSafeInteger(value) && value > 0;
}

function byteLength(value: string): number {
  return new TextEncoder().encode(value).length;
}

function escapeHtml(value: unknown): string {
  return String(value ?? '').replace(/[&<>"']/g, character => (
    { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[character]!
  ));
}

function localCorrelation(attempt: number): string {
  return `attempt:${attempt}`;
}

function parseScope(value: unknown): { ok: true; scope: TimelineScope } | { ok: false; error: string } {
  if (!isRecord(value) || !hasOnlyKeys(value, SCOPE_KEYS)) return { ok: false, error: INVALID_JSON };
  if (value.kind === 'ticket') {
    if (hasOwn(value, 'attempt')) return { ok: false, error: INVALID_JSON };
    return { ok: true, scope: { kind: 'ticket' } };
  }
  if (value.kind === 'assignment') {
    if (!hasOwn(value, 'attempt') || !isSafePositiveInteger(value.attempt)) {
      return { ok: false, error: 'Assignment scope requires a positive attempt.' };
    }
    return { ok: true, scope: { kind: 'assignment', attempt: value.attempt } };
  }
  return { ok: false, error: INVALID_JSON };
}

function parseOmissions(value: unknown): { ok: true; omissions: OmissionCoverage } | { ok: false; error: string } {
  if (!isRecord(value) || !hasOnlyKeys(value, OMISSION_KEYS)) return { ok: false, error: INVALID_JSON };
  if (value.kind === 'known') {
    if (!hasOwn(value, 'count')) return { ok: false, error: 'Known omission coverage requires a count.' };
    if (!isSafeNonNegativeInteger(value.count)) return { ok: false, error: INVALID_JSON };
    return { ok: true, omissions: { kind: 'known', count: value.count } };
  }
  if (value.kind === 'unknown') {
    if (hasOwn(value, 'count')) return { ok: false, error: 'Unknown omission coverage must not include a count.' };
    return { ok: true, omissions: { kind: 'unknown' } };
  }
  return { ok: false, error: INVALID_JSON };
}

function validateOmissionsCoverage(
  captureCoverage: CaptureCoverage,
  omissions: OmissionCoverage,
): string | null {
  if (captureCoverage === 'exact' && omissions.kind === 'unknown') {
    return 'Exact capture coverage requires known omission coverage.';
  }
  return null;
}

type ParsedEvent = { ok: true; event: TimelineEvent } | { ok: false; error: string };

function parseCorrelation(
  raw: Record<string, unknown>,
): { ok: true; attempt?: number; localCorrelation?: string } | { ok: false; error: string } {
  const hasAttempt = hasOwn(raw, 'attempt');
  const hasCorrelation = hasOwn(raw, 'localCorrelation');
  if (hasAttempt !== hasCorrelation) {
    return { ok: false, error: 'Event attempt and local correlation must be present together.' };
  }
  if (!hasAttempt) return { ok: true };
  if (!isSafePositiveInteger(raw.attempt)) return { ok: false, error: 'Event attempt must be positive.' };
  if (typeof raw.localCorrelation !== 'string') return { ok: false, error: INVALID_JSON };
  if (raw.localCorrelation !== localCorrelation(raw.attempt)) {
    return { ok: false, error: 'Event local correlation does not match its attempt.' };
  }
  return { ok: true, attempt: raw.attempt, localCorrelation: raw.localCorrelation };
}

function parseTimelineEvent(
  raw: unknown,
  scope: TimelineScope,
): ParsedEvent {
  if (!isRecord(raw) || !hasOnlyKeys(raw, EVENT_KEYS)) return { ok: false, error: INVALID_JSON };
  if (!hasOwn(raw, 'relativeMs') || !isSafeNonNegativeInteger(raw.relativeMs)) {
    return { ok: false, error: 'Event relative time must not be negative.' };
  }
  if (typeof raw.kind !== 'string' || !EVENT_KINDS.has(raw.kind)) {
    return { ok: false, error: 'Invalid redacted timeline event kind.' };
  }
  const kind = raw.kind as TimelineEventKind;
  const correlation = parseCorrelation(raw);
  if (!correlation.ok) return correlation;
  const attempt = correlation.attempt;
  const correlationText = correlation.localCorrelation;
  let state: string | undefined;
  if (hasOwn(raw, 'state')) {
    if (typeof raw.state !== 'string') return { ok: false, error: INVALID_JSON };
    state = raw.state;
  }
  const hasAttempt = attempt !== undefined;
  const hasState = state !== undefined;

  const invalid = (message: string): ParsedEvent => ({ ok: false, error: message });
  switch (kind) {
    case 'ticket_created':
      if (hasAttempt || hasState) return invalid('Ticket creation event contains invalid fields.');
      break;
    case 'ticket_state':
      if (hasAttempt || !hasState || !TICKET_ACTIVE_STATES.has(state!)) {
        return invalid('Ticket state event is invalid.');
      }
      break;
    case 'ticket_terminal':
      if (hasAttempt || !hasState || !TICKET_TERMINAL_STATES.has(state!)) {
        return invalid('Terminal Ticket event is invalid.');
      }
      break;
    case 'assignment_created':
      if (!hasAttempt || hasState) return invalid('Assignment creation event is invalid.');
      break;
    case 'assignment_state':
      if (!hasAttempt || state !== 'running') return invalid('Assignment state event is invalid.');
      break;
    case 'assignment_terminal':
      if (!hasAttempt || !hasState || !ASSIGNMENT_TERMINAL_STATES.has(state!)) {
        return invalid('Terminal Assignment event is invalid.');
      }
      break;
    case 'audit_admitted':
    case 'audit_manual_retry':
    case 'audit_native_worker_mode':
    case 'audit_work_item_plan_approved':
    case 'audit_work_item_plan_reserved':
      if (hasAttempt || hasState) {
        return invalid('Unbound audit event contains invalid attribution fields.');
      }
      break;
    case 'audit_native_dispatch_claimed':
      if (hasState) return invalid('Native dispatch audit event contains invalid state.');
      break;
  }
  if (scope.kind === 'assignment' && attempt !== scope.attempt) {
    return invalid('Event is outside the selected Assignment scope.');
  }
  const event: TimelineEvent = { relativeMs: raw.relativeMs, kind };
  if (hasAttempt) {
    event.attempt = attempt;
    event.localCorrelation = correlationText;
  }
  if (hasState) event.state = state;
  return { ok: true, event };
}

export function validateRedactedTimeline(value: unknown): TimelineResult {
  if (!isRecord(value) || !hasOnlyKeys(value, TOP_LEVEL_KEYS)) return fail(INVALID_JSON);
  if (!hasOwn(value, 'root') || typeof value.root !== 'string') return fail(INVALID_JSON);
  if (value.root !== REDACTED_TIMELINE_ROOT_VALUE) return fail(MESSAGE_ROOT);
  if (!hasOwn(value, 'version') || typeof value.version !== 'number') return fail(INVALID_JSON);
  if (value.version !== REDACTED_TIMELINE_VERSION_VALUE) return fail(MESSAGE_VERSION);

  if (!hasOwn(value, 'scope')) return fail(INVALID_JSON);
  const scopeResult = parseScope(value.scope);
  if (!scopeResult.ok) return fail(scopeResult.error);

  // Legacy exports may predate explicit coverage metadata. Missing coverage is
  // never treated as exact or as zero omissions; it remains unknown.
  let captureCoverage: CaptureCoverage = 'unknown';
  if (hasOwn(value, 'captureCoverage')) {
    if (value.captureCoverage !== 'exact' && value.captureCoverage !== 'unknown') {
      return fail(INVALID_JSON);
    }
    captureCoverage = value.captureCoverage;
  }
  let omissions: OmissionCoverage = { kind: 'unknown' };
  if (hasOwn(value, 'omissions')) {
    const omissionsResult = parseOmissions(value.omissions);
    if (!omissionsResult.ok) return fail(omissionsResult.error);
    omissions = omissionsResult.omissions;
  }
  const omissionProblem = validateOmissionsCoverage(captureCoverage, omissions);
  if (omissionProblem) return fail(omissionProblem);

  if (!hasOwn(value, 'unknownAuditEventCount') ||
      !isSafeNonNegativeInteger(value.unknownAuditEventCount)) {
    return fail(INVALID_JSON);
  }
  if (!hasOwn(value, 'events') || !Array.isArray(value.events)) return fail(INVALID_JSON);
  if (value.events.length > REDACTED_TIMELINE_EVENT_CAP) return fail(MESSAGE_CAP);
  if (captureCoverage === 'exact' && value.unknownAuditEventCount > 0) {
    return fail('Exact capture coverage cannot contain unknown events.');
  }

  const events: TimelineEvent[] = [];
  let previousRelativeMs: number | null = null;
  for (const rawEvent of value.events) {
    const parsed = parseTimelineEvent(rawEvent, scopeResult.scope);
    if (!parsed.ok) return fail(parsed.error);
    if (previousRelativeMs !== null && parsed.event.relativeMs < previousRelativeMs) {
      return fail('Timeline events are not in nondecreasing relative order.');
    }
    previousRelativeMs = parsed.event.relativeMs;
    events.push(parsed.event);
  }

  return {
    ok: true,
    timeline: {
      root: REDACTED_TIMELINE_ROOT_VALUE,
      version: REDACTED_TIMELINE_VERSION_VALUE,
      scope: scopeResult.scope,
      captureCoverage,
      omissions,
      unknownAuditEventCount: value.unknownAuditEventCount,
      events,
    },
  };
}

function parseJsonObject(json: string): { ok: true; value: unknown } | { ok: false; error: string } {
  if (typeof json !== 'string') return { ok: false, error: INVALID_JSON };
  if (byteLength(json) > REDACTED_TIMELINE_MAX_BYTES) return { ok: false, error: MESSAGE_OVERSIZED };
  try {
    return { ok: true, value: JSON.parse(json) as unknown };
  } catch {
    return { ok: false, error: INVALID_JSON };
  }
}

/** Parse and validate an already-normalized timeline JSON document. */
export function parseTimelineJson(json: string): TimelineResult {
  const parsed = parseJsonObject(json);
  if (!parsed.ok) return fail(parsed.error);
  return validateRedactedTimeline(parsed.value);
}

/**
 * Envelope preflight for a local file before native import. It reports clear
 * root/version/size errors without echoing any document text; full strict
 * validation still happens in the native import and after normalization.
 */
export function preflightTimelineJson(json: string): { ok: true } | { ok: false; error: string } {
  const parsed = parseJsonObject(json);
  if (!parsed.ok) return { ok: false, error: parsed.error };
  const value = parsed.value;
  if (!isRecord(value)) return { ok: false, error: INVALID_JSON };
  if (typeof value.root !== 'string') return { ok: false, error: INVALID_JSON };
  if (value.root !== REDACTED_TIMELINE_ROOT_VALUE) return { ok: false, error: MESSAGE_ROOT };
  if (typeof value.version !== 'number') return { ok: false, error: INVALID_JSON };
  if (value.version !== REDACTED_TIMELINE_VERSION_VALUE) return { ok: false, error: MESSAGE_VERSION };
  return { ok: true };
}

function parseRawEventMetadata(
  raw: Record<string, unknown>,
  scope: TimelineScope,
): { ok: true; attempt?: number; localCorrelation?: string; state?: string } | { ok: false; error: string } {
  const correlation = parseCorrelation(raw);
  if (!correlation.ok) return correlation;
  let state: string | undefined;
  if (hasOwn(raw, 'state')) {
    if (typeof raw.state !== 'string') return { ok: false, error: INVALID_JSON };
    state = raw.state;
  }
  if (scope.kind === 'assignment' && correlation.attempt !== scope.attempt) {
    return { ok: false, error: 'Event is outside the selected Assignment scope.' };
  }
  return { ok: true, attempt: correlation.attempt, localCorrelation: correlation.localCorrelation, state };
}

/**
 * Normalize a raw v1 envelope exactly as the native importer does: unknown
 * event kinds are counted and dropped rather than echoed or preserved.
 */
export function normalizeRawTimelineDocument(value: unknown): TimelineResult {
  if (!isRecord(value) || !hasOnlyKeys(value, TOP_LEVEL_KEYS)) return fail(INVALID_JSON);
  if (!hasOwn(value, 'root') || typeof value.root !== 'string') return fail(INVALID_JSON);
  if (value.root !== REDACTED_TIMELINE_ROOT_VALUE) return fail(MESSAGE_ROOT);
  if (!hasOwn(value, 'version') || typeof value.version !== 'number') return fail(INVALID_JSON);
  if (value.version !== REDACTED_TIMELINE_VERSION_VALUE) return fail(MESSAGE_VERSION);

  if (!hasOwn(value, 'scope')) return fail(INVALID_JSON);
  const scopeResult = parseScope(value.scope);
  if (!scopeResult.ok) return fail(scopeResult.error);

  if (!hasOwn(value, 'captureCoverage') ||
      (value.captureCoverage !== 'exact' && value.captureCoverage !== 'unknown')) {
    return fail(INVALID_JSON);
  }
  const rawCaptureCoverage: CaptureCoverage = value.captureCoverage;
  if (!hasOwn(value, 'omissions')) return fail(INVALID_JSON);
  const omissionsResult = parseOmissions(value.omissions);
  if (!omissionsResult.ok) return fail(omissionsResult.error);
  let omissions = omissionsResult.omissions;
  const omissionProblem = validateOmissionsCoverage(rawCaptureCoverage, omissions);
  if (omissionProblem) return fail(omissionProblem);

  if (!hasOwn(value, 'unknownAuditEventCount') ||
      !isSafeNonNegativeInteger(value.unknownAuditEventCount)) {
    return fail(INVALID_JSON);
  }
  if (!hasOwn(value, 'events') || !Array.isArray(value.events)) return fail(INVALID_JSON);
  if (value.events.length > REDACTED_TIMELINE_EVENT_CAP) return fail(MESSAGE_CAP);

  const events: TimelineEvent[] = [];
  let previousRelativeMs: number | null = null;
  let importedUnknown = 0;
  for (const rawEvent of value.events) {
    if (!isRecord(rawEvent) || !hasOnlyKeys(rawEvent, EVENT_KEYS)) return fail(INVALID_JSON);
    if (!hasOwn(rawEvent, 'relativeMs') || !isSafeNonNegativeInteger(rawEvent.relativeMs)) {
      return fail('Event relative time must not be negative.');
    }
    if (previousRelativeMs !== null && rawEvent.relativeMs < previousRelativeMs) {
      return fail('Timeline events are not in nondecreasing relative order.');
    }
    previousRelativeMs = rawEvent.relativeMs;
    if (typeof rawEvent.kind !== 'string') return fail(INVALID_JSON);

    if (EVENT_KINDS.has(rawEvent.kind)) {
      const parsed = parseTimelineEvent(rawEvent, scopeResult.scope);
      if (!parsed.ok) return fail(parsed.error);
      events.push(parsed.event);
      continue;
    }

    // Unknown event kinds are validated without retaining their text.
    const kind = rawEvent.kind;
    if (kind.length === 0 || byteLength(kind) > MAX_EVENT_KIND_BYTES ||
        /[\u0000-\u001f\u007f-\u009f]/.test(kind)) {
      return fail('Unknown event kind is malformed.');
    }
    const metadata = parseRawEventMetadata(rawEvent, scopeResult.scope);
    if (!metadata.ok) return fail(metadata.error);
    if (metadata.state !== undefined && !ALL_KNOWN_STATES.has(metadata.state)) {
      return fail('Unknown event state is malformed.');
    }
    importedUnknown = importedUnknown + 1;
    if (!Number.isSafeInteger(importedUnknown)) return fail('Redacted timeline count overflow.');
  }

  const unknownTotal = value.unknownAuditEventCount + importedUnknown;
  if (!Number.isSafeInteger(unknownTotal)) return fail('Redacted timeline count overflow.');

  let captureCoverage = rawCaptureCoverage;
  if (unknownTotal > 0) {
    if (captureCoverage === 'exact') captureCoverage = 'unknown';
    if (omissions.kind === 'known' && omissions.count === 0) omissions = { kind: 'unknown' };
  }

  return validateRedactedTimeline({
    root: REDACTED_TIMELINE_ROOT_VALUE,
    version: REDACTED_TIMELINE_VERSION_VALUE,
    scope: scopeResult.scope,
    captureCoverage,
    omissions,
    unknownAuditEventCount: unknownTotal,
    events,
  });
}

/** Normalize a bounded raw v1 JSON envelope. */
export function normalizeRawTimelineJson(json: string): TimelineResult {
  const parsed = parseJsonObject(json);
  if (!parsed.ok) return fail(parsed.error);
  return normalizeRawTimelineDocument(parsed.value);
}

/** Serialize a validated timeline in the canonical strict camelCase contract. */
export function serializeTimeline(timeline: RedactedTimeline): string {
  const events = timeline.events.map(event => {
    const output: Record<string, unknown> = { relativeMs: event.relativeMs, kind: event.kind };
    if (event.attempt !== undefined) output.attempt = event.attempt;
    if (event.localCorrelation !== undefined) output.localCorrelation = event.localCorrelation;
    if (event.state !== undefined) output.state = event.state;
    return output;
  });
  const scope: Record<string, unknown> = { kind: timeline.scope.kind };
  if (timeline.scope.kind === 'assignment') scope.attempt = timeline.scope.attempt;
  const omissions: Record<string, unknown> = { kind: timeline.omissions.kind };
  if (timeline.omissions.kind === 'known') omissions.count = timeline.omissions.count;
  return JSON.stringify({
    root: REDACTED_TIMELINE_ROOT_VALUE,
    version: REDACTED_TIMELINE_VERSION_VALUE,
    scope,
    captureCoverage: timeline.captureCoverage,
    omissions,
    unknownAuditEventCount: timeline.unknownAuditEventCount,
    events,
  });
}

function eventTrace(event: TimelineEvent): Trace {
  switch (event.kind) {
    case 'ticket_created':
      return { kind: 'agent', verb: 'Created', object: 'Ticket', icon: 'issue' };
    case 'ticket_state':
      return { kind: 'todo', verb: 'Updated', object: 'Ticket state · ' + (event.state ?? ''), icon: 'issue' };
    case 'ticket_terminal':
      return { kind: 'todo', verb: 'Ended', object: 'Ticket state · ' + (event.state ?? ''), icon: 'issue' };
    case 'assignment_created':
      return { kind: 'agent', verb: 'Created', object: 'Assignment attempt', icon: 'bot' };
    case 'assignment_state':
      return { kind: 'agent', verb: 'Updated', object: 'Assignment state · ' + (event.state ?? ''), icon: 'bot' };
    case 'assignment_terminal':
      return { kind: 'agent', verb: 'Ended', object: 'Assignment state · ' + (event.state ?? ''), icon: 'bot' };
    case 'audit_admitted':
      return { kind: 'todo', verb: 'Recorded', object: 'Native admission audit', icon: 'check' };
    case 'audit_manual_retry':
      return { kind: 'todo', verb: 'Recorded', object: 'Manual retry audit', icon: 'refresh' };
    case 'audit_native_dispatch_claimed':
      return { kind: 'agent', verb: 'Recorded', object: 'Native dispatch claimed audit', icon: 'bot' };
    case 'audit_native_worker_mode':
      return { kind: 'tool', verb: 'Recorded', object: 'Native worker mode audit', icon: 'chip' };
    case 'audit_work_item_plan_approved':
      return { kind: 'todo', verb: 'Recorded', object: 'Work item plan approved audit', icon: 'check' };
    case 'audit_work_item_plan_reserved':
      return { kind: 'todo', verb: 'Recorded', object: 'Work item plan reserved audit', icon: 'plan' };
  }
}

function eventRowHtml(event: TimelineEvent): string {
  const correlation = event.attempt !== undefined
    ? '<span class="sa-timeline-attempt">Attempt ' + escapeHtml(event.attempt) +
      ' · local correlation ' + escapeHtml(event.localCorrelation ?? localCorrelation(event.attempt)) + '</span>'
    : '';
  return '<li class="sa-timeline-event" data-timeline-event-kind="' + escapeHtml(event.kind) +
    '" data-timeline-relative-ms="' + escapeHtml(event.relativeMs) + '">' +
    '<span class="sa-timeline-time">+' + escapeHtml(event.relativeMs) + ' ms</span>' +
    '<span class="trace-sentence">' + traceRowHtml(eventTrace(event)) + '</span>' +
    correlation + '</li>';
}

/**
 * Render the read-only viewer. Every string is escaped by construction or by
 * traceRowHtml; only allowlisted state/kind values and numbers reach the page.
 */
export function renderTimelineViewer(timeline: RedactedTimeline): string {
  const knownOmissions = timeline.omissions.kind === 'known';
  const omissionCount = timeline.omissions.kind === 'known' ? timeline.omissions.count : null;
  const complete = timeline.captureCoverage === 'exact' && omissionCount === 0;
  const truncated = omissionCount !== null && omissionCount > 0;
  const presentation = complete ? 'complete' : truncated ? 'known-truncation' : 'capture-unknown';
  const presentationLabel = complete
    ? 'Complete trace'
    : truncated ? 'Known truncation' : 'Capture coverage unknown';
  const captureLabel = timeline.captureCoverage === 'exact' ? 'exact' : 'unknown';
  const omissionLabel = knownOmissions
    ? omissionCount + ' omitted event' + (omissionCount === 1 ? '' : 's') + ' (known)'
    : 'unknown (count not recorded)';

  const scopeLabel = timeline.scope.kind === 'assignment'
    ? 'Assignment attempt ' + timeline.scope.attempt + ' · local correlation ' +
      localCorrelation(timeline.scope.attempt)
    : 'Ticket scope · no raw Ticket identifier included';

  const provenance = '<div class="sa-timeline-provenance">' +
    '<p><strong>Local desktop native snapshot</strong> · read-only, redacted, versioned timeline.</p>' +
    '<p>Root <code>' + escapeHtml(REDACTED_TIMELINE_ROOT_VALUE) + '</code> · Version ' +
    escapeHtml(timeline.version) + ' · ' + escapeHtml(scopeLabel) + '</p>' +
    '<p data-timeline-presentation="' + presentation + '" data-timeline-capture="' +
    escapeHtml(timeline.captureCoverage) + '"><strong>' + escapeHtml(presentationLabel) +
    '</strong> · Capture coverage ' + escapeHtml(captureLabel) + ' · Omissions: ' +
    escapeHtml(omissionLabel) + '</p>' +
    (timeline.captureCoverage === 'unknown'
      ? '<p data-timeline-capture-unknown>Capture coverage unknown: historical completeness is not proven; do not treat this as a complete trace.</p>'
      : complete
        ? '<p data-timeline-complete>Capture coverage exact with no known omissions and no unknown audit event kinds.</p>'
        : '') +
    (truncated
      ? '<p data-timeline-truncated>Known truncation: ' + escapeHtml(omissionCount) +
        ' event' + (omissionCount === 1 ? '' : 's') +
        ' omitted by the bounded event cap; retained terminal events follow the explicit gap.</p>'
      : '') +
    '<p data-timeline-unknown-events>Unknown audit event kinds counted: ' +
    escapeHtml(timeline.unknownAuditEventCount) + '</p>' +
    '</div>';

  const gap = truncated
    ? '<li class="sa-timeline-gap" data-timeline-gap="' + escapeHtml(omissionCount) +
      '" role="note">Gap: ' + escapeHtml(omissionCount) + ' omitted event' +
      (omissionCount === 1 ? '' : 's') +
      ' not shown. Retained events, including terminal events, are not a continuous sequence.</li>'
    : '';
  const rows = timeline.events.map(eventRowHtml).join('');
  const empty = timeline.events.length
    ? ''
    : '<li class="sa-timeline-empty">No retained events in this bounded redacted timeline.</li>';

  return '<section class="sa-timeline-viewer" role="region" aria-label="Redacted timeline viewer" ' +
    'data-timeline-provenance="local-desktop-native-snapshot" ' +
    'data-timeline-root="' + escapeHtml(REDACTED_TIMELINE_ROOT_VALUE) + '" ' +
    'data-timeline-version="' + escapeHtml(timeline.version) + '" ' +
    'data-timeline-presentation="' + presentation + '">' +
    provenance +
    '<ol class="tool-trace-list sa-timeline-events" aria-label="Redacted timeline events">' +
    gap + rows + empty + '</ol></section>';
}

export type TimelinePanelOptions = {
  scopeKind: 'ticket' | 'assignment' | null;
  attempt: number | null;
  canPreview: boolean;
  previewReady: boolean;
  busy: boolean;
  loading: boolean;
  error: string;
  summary: string;
  status: string;
  viewerHtml: string;
};

/** Render the explicit export/open controls with fields shown before saving. */
export function renderTimelinePanel(options: TimelinePanelOptions): string {
  const scopeLabel = options.scopeKind === 'assignment' && options.attempt !== null
    ? 'Assignment attempt ' + options.attempt + ' (local correlation ' + localCorrelation(options.attempt) + ')'
    : options.scopeKind === 'ticket'
      ? 'Ticket (no raw identifier included)'
      : 'Scope unavailable';
  const previewDisabled = options.busy || options.loading || !options.canPreview;
  const saveDisabled = options.busy || options.loading || !options.previewReady;
  const fileDisabled = options.busy || options.loading;
  return '<section class="sa-pane sa-timeline-panel" role="region" aria-label="Redacted timeline export and viewer">' +
    '<h4>Redacted timeline</h4>' +
    '<p>Explicit read-only export of the selected ' + escapeHtml(scopeLabel) + '. Saves a bounded versioned redacted JSON file. Opening an exported file stays offline and inert.</p>' +
    '<div class="sa-timeline-fields">' +
    '<h5>Included fields</h5><ul data-timeline-included>' +
    TIMELINE_INCLUDED_FIELDS.map(field => '<li>' + escapeHtml(field) + '</li>').join('') +
    '</ul><h5>Excluded sensitive fields</h5><ul data-timeline-excluded>' +
    TIMELINE_EXCLUDED_FIELDS.map(field => '<li>' + escapeHtml(field) + '</li>').join('') +
    '</ul></div>' +
    '<div class="sa-actions">' +
    '<button type="button" data-sa-timeline-preview' + (previewDisabled ? ' disabled' : '') + '>Preview redacted timeline</button>' +
    '<button type="button" data-sa-timeline-save' + (saveDisabled ? ' disabled' : '') + '>Save redacted JSON</button>' +
    '</div>' +
    '<label>Open exported timeline file<input type="file" accept=".json" aria-label="Open exported timeline file" data-sa-timeline-file' +
    (fileDisabled ? ' disabled' : '') + '></label>' +
    (options.error
      ? '<p role="alert" class="sa-error" data-sa-timeline-error>' + escapeHtml(options.error) + '</p>'
      : '') +
    (options.summary
      ? '<p role="status" data-sa-timeline-summary>' + escapeHtml(options.summary) + '</p>'
      : '') +
    (options.status
      ? '<p role="status" data-sa-timeline-status>' + escapeHtml(options.status) + '</p>'
      : '') +
    options.viewerHtml +
    '</section>';
}
