import test from 'node:test';
import assert from 'node:assert/strict';
import {
  REDACTED_TIMELINE_ROOT,
  REDACTED_TIMELINE_VERSION,
  REDACTED_TIMELINE_EVENT_CAP,
  REDACTED_TIMELINE_MAX_BYTES,
  TIMELINE_INCLUDED_FIELDS,
  TIMELINE_EXCLUDED_FIELDS,
  validateRedactedTimeline,
  parseTimelineJson,
  preflightTimelineJson,
  normalizeRawTimelineDocument,
  normalizeRawTimelineJson,
  serializeTimeline,
  renderTimelineViewer,
  renderTimelinePanel,
} from '../src/superagent-timeline.ts';

const bytes = value => new TextEncoder().encode(value).length;
const clone = value => JSON.parse(JSON.stringify(value));

const ticketTimeline = () => ({
  root: REDACTED_TIMELINE_ROOT,
  version: REDACTED_TIMELINE_VERSION,
  scope: { kind: 'ticket' },
  captureCoverage: 'unknown',
  omissions: { kind: 'known', count: 4 },
  unknownAuditEventCount: 2,
  events: [
    { relativeMs: 0, kind: 'ticket_created' },
    { relativeMs: 120, kind: 'audit_admitted' },
    { relativeMs: 150, kind: 'assignment_created', attempt: 1, localCorrelation: 'attempt:1' },
    { relativeMs: 260, kind: 'audit_native_dispatch_claimed', attempt: 1, localCorrelation: 'attempt:1' },
    { relativeMs: 420, kind: 'assignment_terminal', attempt: 1, localCorrelation: 'attempt:1', state: 'finished' },
    { relativeMs: 520, kind: 'assignment_created', attempt: 2, localCorrelation: 'attempt:2' },
    { relativeMs: 780, kind: 'assignment_terminal', attempt: 2, localCorrelation: 'attempt:2', state: 'failed' },
    { relativeMs: 900, kind: 'ticket_terminal', state: 'failed' },
  ],
});

const exactCompleteTimeline = () => ({
  root: REDACTED_TIMELINE_ROOT,
  version: REDACTED_TIMELINE_VERSION,
  scope: { kind: 'ticket' },
  captureCoverage: 'exact',
  omissions: { kind: 'known', count: 0 },
  unknownAuditEventCount: 0,
  events: [
    { relativeMs: 0, kind: 'ticket_created' },
    { relativeMs: 90, kind: 'ticket_terminal', state: 'completed' },
  ],
});

test('exports the strict bounded contract constants and field disclosure lists', () => {
  assert.equal(REDACTED_TIMELINE_ROOT, 'pandacode.superagent.redacted-timeline');
  assert.equal(REDACTED_TIMELINE_VERSION, 1);
  assert.equal(REDACTED_TIMELINE_EVENT_CAP, 200);
  assert.equal(REDACTED_TIMELINE_MAX_BYTES, 65_536);
  assert.ok(TIMELINE_INCLUDED_FIELDS.some(field => /Relative millisecond/.test(field)));
  assert.ok(TIMELINE_EXCLUDED_FIELDS.some(field => /prompts/i.test(field)));
  assert.ok(TIMELINE_EXCLUDED_FIELDS.some(field => /identifiers/i.test(field)));
});

test('validates and renders a redacted two-attempt timeline with provenance and no secrets', () => {
  const timeline = ticketTimeline();
  const result = validateRedactedTimeline(timeline);
  assert.equal(result.ok, true);
  assert.deepEqual(result.timeline, timeline);
  const html = renderTimelineViewer(result.timeline);
  assert.match(html, /Local desktop native snapshot/);
  assert.match(html, /Root <code>pandacode\.superagent\.redacted-timeline<\/code>/);
  assert.match(html, /Version 1/);
  assert.match(html, /Ticket scope · no raw Ticket identifier included/);
  assert.match(html, /Capture coverage unknown/);
  assert.match(html, /Omissions: 4 omitted events \(known\)/);
  assert.match(html, /Unknown audit event kinds counted: 2/);
  assert.match(html, /data-timeline-presentation="known-truncation"/);
  assert.match(html, /data-timeline-gap="4"/);
  assert.match(html, /class="tool-trace-verb"/);
  assert.match(html, /class="tool-trace-object"/);
  assert.match(html, /\+150 ms/);
  assert.match(html, /Attempt 1 · local correlation attempt:1/);
  assert.match(html, /Attempt 2 · local correlation attempt:2/);
  assert.match(html, /Ticket state · failed/);
  assert.ok(html.indexOf('data-timeline-gap="4"') < html.indexOf('data-timeline-event-kind="ticket_terminal"'));
  for (const forbidden of [
    'ticket-secret-id', 'assignment-secret-1', 'session-secret-1',
    'bot-secret-1', 'OBJECTIVE_SECRET', 'RESULT_SECRET', 'DETAIL_SECRET',
    '1700000000000',
  ]) {
    assert.ok(!html.includes(forbidden), `viewer leaked ${forbidden}`);
  }
});

test('distinguishes complete, known truncation and capture-unknown presentation', () => {
  const complete = exactCompleteTimeline();
  const completeResult = validateRedactedTimeline(complete);
  assert.equal(completeResult.ok, true);
  const completeHtml = renderTimelineViewer(completeResult.timeline);
  assert.match(completeHtml, /data-timeline-presentation="complete"/);
  assert.match(completeHtml, /Complete trace/);
  assert.match(completeHtml, /Capture coverage exact/);
  assert.match(completeHtml, /Omissions: 0 omitted events \(known\)/);
  assert.doesNotMatch(completeHtml, /Known truncation/);
  assert.doesNotMatch(completeHtml, /data-timeline-gap/);

  const truncated = exactCompleteTimeline();
  truncated.omissions = { kind: 'known', count: 3 };
  const truncatedResult = validateRedactedTimeline(truncated);
  assert.equal(truncatedResult.ok, true);
  const truncatedHtml = renderTimelineViewer(truncatedResult.timeline);
  assert.match(truncatedHtml, /data-timeline-presentation="known-truncation"/);
  assert.match(truncatedHtml, /Known truncation/);
  assert.match(truncatedHtml, /data-timeline-gap="3"/);
  assert.ok(truncatedHtml.indexOf('data-timeline-gap="3"') <
    truncatedHtml.indexOf('data-timeline-event-kind="ticket_terminal"'));

  const unknown = exactCompleteTimeline();
  unknown.captureCoverage = 'unknown';
  unknown.omissions = { kind: 'unknown' };
  const unknownResult = validateRedactedTimeline(unknown);
  assert.equal(unknownResult.ok, true);
  const unknownHtml = renderTimelineViewer(unknownResult.timeline);
  assert.match(unknownHtml, /data-timeline-presentation="capture-unknown"/);
  assert.match(unknownHtml, /Capture coverage unknown/);
  assert.match(unknownHtml, /Omissions: unknown \(count not recorded\)/);
  assert.match(unknownHtml, /do not treat this as a complete trace/);
});

test('legacy fixture without coverage metadata shows capture unknown, not zero omitted', () => {
  const legacy = exactCompleteTimeline();
  delete legacy.captureCoverage;
  delete legacy.omissions;
  const result = validateRedactedTimeline(legacy);
  assert.equal(result.ok, true);
  assert.equal(result.timeline.captureCoverage, 'unknown');
  assert.deepEqual(result.timeline.omissions, { kind: 'unknown' });
  const html = renderTimelineViewer(result.timeline);
  assert.match(html, /Capture coverage unknown/);
  assert.match(html, /Omissions: unknown \(count not recorded\)/);
  assert.match(html, /data-timeline-presentation="capture-unknown"/);
  assert.doesNotMatch(html, /0 omitted/);
  assert.doesNotMatch(html, /Complete trace/);
});

test('assignment scope rendering uses only the local attempt correlation', () => {
  const timeline = {
    root: REDACTED_TIMELINE_ROOT,
    version: REDACTED_TIMELINE_VERSION,
    scope: { kind: 'assignment', attempt: 2 },
    captureCoverage: 'unknown',
    omissions: { kind: 'unknown' },
    unknownAuditEventCount: 0,
    events: [
      { relativeMs: 0, kind: 'assignment_created', attempt: 2, localCorrelation: 'attempt:2' },
      { relativeMs: 50, kind: 'audit_native_dispatch_claimed', attempt: 2, localCorrelation: 'attempt:2' },
      { relativeMs: 100, kind: 'assignment_terminal', attempt: 2, localCorrelation: 'attempt:2', state: 'failed' },
    ],
  };
  const result = validateRedactedTimeline(timeline);
  assert.equal(result.ok, true);
  const html = renderTimelineViewer(result.timeline);
  assert.match(html, /Assignment attempt 2 · local correlation attempt:2/);
  assert.match(html, /data-timeline-event-kind="assignment_terminal"/);
  assert.doesNotMatch(html, /attempt:1/);
});

test('rejects wrong root, wrong version and oversized documents with stable diagnostics', () => {
  const wrongRoot = ticketTimeline();
  wrongRoot.root = 'wrong.root.secret';
  assert.deepEqual(validateRedactedTimeline(wrongRoot), {
    ok: false, error: 'Unsupported redacted timeline root.',
  });
  assert.deepEqual(parseTimelineJson(JSON.stringify(wrongRoot)), {
    ok: false, error: 'Unsupported redacted timeline root.',
  });
  assert.deepEqual(preflightTimelineJson(JSON.stringify(wrongRoot)), {
    ok: false, error: 'Unsupported redacted timeline root.',
  });

  const wrongVersion = ticketTimeline();
  wrongVersion.version = 2;
  assert.deepEqual(validateRedactedTimeline(wrongVersion), {
    ok: false, error: 'Unsupported redacted timeline version.',
  });
  assert.deepEqual(preflightTimelineJson(JSON.stringify(wrongVersion)), {
    ok: false, error: 'Unsupported redacted timeline version.',
  });

  const valid = JSON.stringify(ticketTimeline());
  const oversized = valid + ' '.repeat(REDACTED_TIMELINE_MAX_BYTES - bytes(valid) + 1);
  assert.equal(bytes(oversized), REDACTED_TIMELINE_MAX_BYTES + 1);
  assert.deepEqual(parseTimelineJson(oversized), {
    ok: false, error: 'Redacted timeline JSON exceeds the size limit.',
  });
  assert.deepEqual(preflightTimelineJson(oversized), {
    ok: false, error: 'Redacted timeline JSON exceeds the size limit.',
  });
  assert.deepEqual(normalizeRawTimelineJson(oversized), {
    ok: false, error: 'Redacted timeline JSON exceeds the size limit.',
  });

  assert.deepEqual(parseTimelineJson('{not json'), { ok: false, error: 'Invalid redacted timeline JSON.' });
  assert.deepEqual(preflightTimelineJson('[]'), { ok: false, error: 'Invalid redacted timeline JSON.' });
});

test('rejects malformed fields, unknown fields, unsafe integers and invalid events without echoing text', () => {
  const unknownField = ticketTimeline();
  unknownField.secretField = 'TOP_SECRET_FIELD_VALUE';
  const unknownResult = validateRedactedTimeline(unknownField);
  assert.equal(unknownResult.ok, false);
  assert.equal(unknownResult.error, 'Invalid redacted timeline JSON.');
  assert.doesNotMatch(unknownResult.error, /SECRET|secretField/);

  const nestedUnknown = ticketTimeline();
  nestedUnknown.events[0].secretDetail = 'NESTED_SECRET_VALUE';
  assert.deepEqual(validateRedactedTimeline(nestedUnknown), {
    ok: false, error: 'Invalid redacted timeline JSON.',
  });

  for (const mutate of [
    timeline => { timeline.events[0].relativeMs = 9007199254740992; },
    timeline => { timeline.events[0].relativeMs = -1; },
    timeline => { timeline.events[0].relativeMs = 1.5; },
    timeline => { timeline.unknownAuditEventCount = 9007199254740992; },
    timeline => { timeline.unknownAuditEventCount = -1; },
    timeline => { timeline.omissions.count = 9007199254740992; },
    timeline => { timeline.events[2].attempt = 9007199254740992; timeline.events[2].localCorrelation = 'attempt:9007199254740992'; },
    timeline => { timeline.scope = { kind: 'assignment', attempt: 9007199254740992 }; },
  ]) {
    const value = ticketTimeline();
    mutate(value);
    const result = validateRedactedTimeline(value);
    assert.equal(result.ok, false);
    assert.ok(result.error.length > 0);
    assert.doesNotMatch(result.error, /9007199254740992/);
  }

  const cases = [
    [timeline => { timeline.events[0].kind = 'future_secret_kind_name'; }, /Invalid redacted timeline event kind/],
    [timeline => { timeline.events[0].relativeMs = 200; }, /nondecreasing/],
    [timeline => { timeline.events[2].localCorrelation = 'attempt:9'; }, /local correlation/],
    [timeline => { timeline.events[0].state = 'running'; }, /Ticket creation event/],
    [timeline => { timeline.captureCoverage = 'exact'; }, /Exact capture coverage cannot contain unknown events/],
    [timeline => { timeline.omissions = { kind: 'unknown' }; }, /Exact capture coverage requires known/],
    [timeline => { timeline.omissions = { kind: 'known' }; }, /Known omission coverage requires a count/],
    [timeline => { timeline.omissions = { kind: 'unknown', count: 0 }; }, /Unknown omission coverage must not include a count/],
    [timeline => { timeline.scope = { kind: 'ticket', attempt: 1 }; }, /Invalid redacted timeline JSON/],
    [timeline => { timeline.events = Array.from({ length: REDACTED_TIMELINE_EVENT_CAP + 1 }, () => ({ relativeMs: 0, kind: 'ticket_created' })); }, /event cap/],
    [timeline => { delete timeline.events[2].attempt; }, /present together/],
  ];
  for (const [mutate, pattern] of cases) {
    const value = ticketTimeline();
    // The exact-coverage cases above begin from capture unknown where noted.
    if (pattern.source.includes('Exact capture')) {
      value.captureCoverage = 'exact';
      if (pattern.source.includes('cannot contain')) value.omissions = { kind: 'known', count: 0 };
    }
    mutate(value);
    const result = validateRedactedTimeline(value);
    assert.equal(result.ok, false, `expected rejection for ${pattern}`);
    assert.match(result.error, pattern);
  }

  const assignment = {
    root: REDACTED_TIMELINE_ROOT,
    version: REDACTED_TIMELINE_VERSION,
    scope: { kind: 'assignment', attempt: 1 },
    captureCoverage: 'unknown',
    omissions: { kind: 'unknown' },
    unknownAuditEventCount: 0,
    events: [{ relativeMs: 0, kind: 'assignment_created', attempt: 2, localCorrelation: 'attempt:2' }],
  };
  assert.deepEqual(validateRedactedTimeline(assignment), {
    ok: false, error: 'Event is outside the selected Assignment scope.',
  });
});

test('raw import normalizes unknown event kinds by counting them without echoing kind text', () => {
  const raw = {
    root: REDACTED_TIMELINE_ROOT,
    version: REDACTED_TIMELINE_VERSION,
    scope: { kind: 'ticket' },
    captureCoverage: 'exact',
    omissions: { kind: 'known', count: 0 },
    unknownAuditEventCount: 1,
    events: [
      { relativeMs: 0, kind: 'ticket_created' },
      { relativeMs: 50, kind: 'future_secret_kind_name', attempt: 1, localCorrelation: 'attempt:1' },
      { relativeMs: 90, kind: 'future_secret_kind_name' },
      { relativeMs: 120, kind: 'ticket_terminal', state: 'failed' },
    ],
  };
  const result = normalizeRawTimelineDocument(raw);
  assert.equal(result.ok, true);
  assert.equal(result.timeline.unknownAuditEventCount, 3);
  assert.equal(result.timeline.captureCoverage, 'unknown');
  assert.deepEqual(result.timeline.omissions, { kind: 'unknown' });
  assert.equal(result.timeline.events.length, 2);
  const normalized = serializeTimeline(result.timeline);
  assert.doesNotMatch(normalized, /future_secret_kind_name/);
  const html = renderTimelineViewer(result.timeline);
  assert.match(html, /Unknown audit event kinds counted: 3/);
  assert.doesNotMatch(html, /future_secret_kind_name/);

  const renormalized = normalizeRawTimelineJson(JSON.stringify(raw));
  assert.equal(renormalized.ok, true);
  const roundTrip = parseTimelineJson(serializeTimeline(renormalized.timeline));
  assert.equal(roundTrip.ok, true);

  const malformedKind = clone(raw);
  malformedKind.events[1].kind = 'bad\u0000kind';
  assert.deepEqual(normalizeRawTimelineDocument(malformedKind), {
    ok: false, error: 'Unknown event kind is malformed.',
  });

  const malformedState = clone(raw);
  malformedState.events[1].kind = 'future_kind';
  malformedState.events[1].state = 'secret_state';
  assert.deepEqual(normalizeRawTimelineDocument(malformedState), {
    ok: false, error: 'Unknown event state is malformed.',
  });

  const extraRawField = clone(raw);
  extraRawField.events[1].detail = 'DETAIL_SECRET_RAW';
  const extraResult = normalizeRawTimelineDocument(extraRawField);
  assert.equal(extraResult.ok, false);
  assert.doesNotMatch(extraResult.error, /DETAIL_SECRET_RAW/);
});

test('panel shows included and excluded fields before save and gates save on preview readiness', () => {
  const base = {
    scopeKind: 'ticket',
    attempt: null,
    canPreview: true,
    previewReady: false,
    busy: false,
    loading: false,
    error: '',
    summary: '',
    status: '',
    viewerHtml: '',
  };
  const initial = renderTimelinePanel(base);
  assert.match(initial, /Included fields/);
  assert.match(initial, /Excluded sensitive fields/);
  assert.ok(initial.indexOf('Included fields') < initial.indexOf('data-sa-timeline-preview'));
  assert.ok(initial.indexOf('Excluded sensitive fields') < initial.indexOf('data-sa-timeline-preview'));
  assert.match(initial, /data-sa-timeline-preview>/);
  assert.match(initial, /data-sa-timeline-save disabled/);
  assert.match(initial, /accept="\.json"/);
  assert.match(initial, /Ticket \(no raw identifier included\)/);

  const ready = renderTimelinePanel({
    ...base,
    previewReady: true,
    summary: 'Preview ready · 2 events · 123 bytes.',
    viewerHtml: renderTimelineViewer(validateRedactedTimeline(exactCompleteTimeline()).timeline),
  });
  assert.match(ready, /Preview ready · 2 events/);
  assert.match(ready, /sa-timeline-viewer/);
  assert.doesNotMatch(ready, /data-sa-timeline-save disabled/);

  const opened = renderTimelinePanel({
    ...base,
    scopeKind: 'assignment',
    attempt: 2,
    previewReady: false,
    status: 'Opened exported file: normalized by native import.',
    error: '<script>secret</script>',
  });
  assert.match(opened, /Assignment attempt 2 \(local correlation attempt:2\)/);
  assert.match(opened, /Opened exported file: normalized by native import/);
  assert.match(opened, /&lt;script&gt;secret&lt;\/script&gt;/);
  assert.doesNotMatch(opened, /<script>/);
});
