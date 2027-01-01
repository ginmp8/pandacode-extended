import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';
import {
  REDACTED_TIMELINE_ROOT, REDACTED_TIMELINE_VERSION, REDACTED_TIMELINE_MAX_BYTES,
  renderTimelinePanel, renderTimelineViewer,
} from '../src/superagent-timeline.ts';

// Exercise the actual Timeline panel expression extracted from the UI renderer,
// with pure renderers and inert already-validated state. No native command,
// provider, filesystem or browser runs here.
const uiSource = readFileSync(new URL('../src/superagent-ui.ts', import.meta.url), 'utf8');
const ui = ts.createSourceFile('superagent-ui.ts', uiSource, ts.ScriptTarget.Latest, true);
let timelinePanelExpression;
function visit(node) {
  if (ts.isVariableDeclaration(node) && node.name.getText(ui) === 'timelinePanel') {
    assert.equal(timelinePanelExpression, undefined, 'timeline panel render anchor must be unique');
    timelinePanelExpression = node.initializer;
  }
  ts.forEachChild(node, visit);
}
visit(ui);
assert.ok(timelinePanelExpression, 'timeline panel render anchor must exist');

const stateNames = [
  'renderTimelinePanel', 'renderTimelineViewer', 'timelineScopeKind', 'timelineAttempt',
  'inspectedTicket', 'ticketDetails', 'busy', 'loading', 'activeTimelineView',
  'timelineError', 'timelineSummary', 'timelineStatus',
];
const { outputText, diagnostics } = ts.transpileModule(
  'export function render(state) { const {' + stateNames.join(',') + '} = state; return ' +
    timelinePanelExpression.getText(ui) + '; }',
  { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS }, reportDiagnostics: true },
);
assert.equal(diagnostics?.length ?? 0, 0);
const exports = {};
new Function('exports', outputText)(exports);

const fixtureTimeline = timeline => ({
  root: REDACTED_TIMELINE_ROOT,
  version: REDACTED_TIMELINE_VERSION,
  scope: { kind: 'ticket' },
  captureCoverage: 'unknown',
  omissions: { kind: 'known', count: 2 },
  unknownAuditEventCount: 1,
  events: [
    { relativeMs: 0, kind: 'ticket_created' },
    { relativeMs: 250, kind: 'ticket_terminal', state: 'failed' },
  ],
  ...timeline,
});
const baseState = (changes = {}) => ({
  renderTimelinePanel,
  renderTimelineViewer,
  timelineScopeKind: 'ticket',
  timelineAttempt: undefined,
  inspectedTicket: 'ticket-fixture',
  ticketDetails: { ticket: { id: 'ticket-fixture' }, assignments: [] },
  busy: false,
  loading: false,
  activeTimelineView: null,
  timelineError: '',
  timelineSummary: '',
  timelineStatus: '',
  ...changes,
});
const renderPanel = state => exports.render(baseState(state));

test('actual UI panel shows included and excluded fields before preview and Save, and clears on error', () => {
  const html = renderPanel();
  assert.match(html, /role="region" aria-label="Redacted timeline export and viewer"/);
  assert.match(html, /Included fields/);
  assert.match(html, /Excluded sensitive fields/);
  assert.ok(html.indexOf('Included fields') < html.indexOf('data-sa-timeline-preview'));
  assert.ok(html.indexOf('Excluded sensitive fields') < html.indexOf('data-sa-timeline-preview'));
  assert.match(html, /data-sa-timeline-preview>/);
  assert.match(html, /data-sa-timeline-save disabled/);
  assert.match(html, /type="file" accept="\.json" aria-label="Open exported timeline file" data-sa-timeline-file/);
  assert.match(html, /Ticket \(no raw identifier included\)/);

  const failed = renderPanel({ timelineError: 'Unsupported redacted timeline root.' });
  assert.match(failed, /role="alert" class="sa-error" data-sa-timeline-error>Unsupported redacted timeline root\./);
  assert.match(failed, /data-sa-timeline-save disabled/);
  assert.doesNotMatch(failed, /sa-timeline-viewer/);
});

test('successful preview enables Save with exact bounded JSON summary and viewer; opened files stay non-saveable', () => {
  const timeline = fixtureTimeline();
  const previewState = {
    source: 'preview',
    scopeKey: 'ticket-fixture\0',
    json: JSON.stringify(timeline),
    timeline,
  };
  const previewHtml = renderPanel({
    activeTimelineView: previewState,
    timelineSummary: 'Preview ready · Ticket · 2 events · 400 bytes (limit 65536). Save writes this exact bounded redacted JSON.',
  });
  assert.match(previewHtml, /Preview ready · Ticket · 2 events/);
  assert.match(previewHtml, /sa-timeline-viewer/);
  assert.match(previewHtml, /Capture coverage unknown/);
  assert.match(previewHtml, /data-timeline-gap="2"/);
  assert.doesNotMatch(previewHtml, /data-sa-timeline-save disabled/);

  const openedHtml = renderPanel({
    timelineScopeKind: 'assignment',
    timelineAttempt: { attempt: 2 },
    activeTimelineView: { source: 'file', json: JSON.stringify(timeline), timeline },
    timelineStatus: 'Opened exported file: normalized by native import. Offline and inert; no provider, tool, network or session state was changed.',
  });
  assert.match(openedHtml, /Assignment attempt 2 \(local correlation attempt:2\)/);
  assert.match(openedHtml, /Opened exported file: normalized by native import/);
  assert.match(openedHtml, /sa-timeline-viewer/);
  assert.match(openedHtml, /data-sa-timeline-save disabled/);
});

test('UI source wires explicit read-only export, bounded download and inert local file import', () => {
  const previewStart = uiSource.indexOf("if (target.hasAttribute('data-sa-timeline-preview'))");
  const saveStart = uiSource.indexOf("if (target.hasAttribute('data-sa-timeline-save'))");
  const afterSave = uiSource.indexOf("if (target.hasAttribute('data-sa-refresh'))", saveStart);
  assert.ok(previewStart > 0 && saveStart > previewStart && afterSave > saveStart);
  const previewBlock = uiSource.slice(previewStart, saveStart);
  const saveBlock = uiSource.slice(saveStart, afterSave);
  assert.match(previewBlock, /call<string>\('superagent_timeline_export'/);
  assert.match(previewBlock, /assignmentId \? \{ ticketId, assignmentId \} : \{ ticketId \}/);
  assert.match(previewBlock, /parseTimelineJson\(raw\)/);
  assert.match(previewBlock, /source: 'preview'/);
  assert.match(saveBlock, /view\.source !== 'preview'/);
  assert.match(saveBlock, /parseTimelineJson\(view\.json\)/);
  assert.match(saveBlock, /new Blob\(\[view\.json\], \{ type: 'application\/json' \}\)/);
  assert.match(saveBlock, /link\.download = 'superagent-redacted-timeline\.json'/);
  assert.match(saveBlock, /link\.click\(\)/);

  const fileStart = uiSource.indexOf("hasAttribute('data-sa-timeline-file')");
  const fileEnd = uiSource.indexOf("guidedBuilder.handleChange(target)", fileStart);
  assert.ok(fileStart > 0 && fileEnd > fileStart);
  const fileBlock = uiSource.slice(fileStart, fileEnd);
  assert.match(fileBlock, /file\.size > REDACTED_TIMELINE_MAX_BYTES/);
  assert.match(fileBlock, /new TextEncoder\(\)\.encode\(json\)\.length > REDACTED_TIMELINE_MAX_BYTES/);
  assert.match(fileBlock, /preflightTimelineJson\(json\)/);
  assert.match(fileBlock, /call<string>\('superagent_timeline_import', \{ json \}\)/);
  assert.match(fileBlock, /parseTimelineJson\(raw\)/);
  assert.match(fileBlock, /timelineView = null;/);
  assert.match(fileBlock, /timelineError =/);
  assert.match(fileBlock, /source: 'file'/);
  assert.doesNotMatch(fileBlock, /localStorage|sessionStorage|fetch\(|XMLHttpRequest|WebSocket/);

  // Scope-bound state clears on ticket/assignment changes and remains separate
  // from live Ticket/activity fields.
  assert.match(uiSource, /let timelineView: TimelineView \| null = null;/);
  assert.match(uiSource, /if \(timelineContext !== timelineKey\) \{[\s\S]*?timelineView = null;[\s\S]*?timelineError = '';/);
  assert.equal(uiSource.includes('superagent_timeline_export'), true);
  assert.equal(uiSource.includes('superagent_timeline_import'), true);
  assert.ok(REDACTED_TIMELINE_MAX_BYTES === 65_536);
});

test('preview mock exposes deterministic export/import timeline cases', () => {
  const previewSource = readFileSync(new URL('../src/preview-superagent.ts', import.meta.url), 'utf8');
  assert.match(previewSource, /case 'superagent_timeline_export':/);
  assert.match(previewSource, /case 'superagent_timeline_import':/);
  assert.match(previewSource, /validateRedactedTimeline\(timeline\)/);
  assert.match(previewSource, /normalizeRawTimelineJson\(args\.json\)/);
  assert.match(previewSource, /unknownAuditEventCount: assignmentAttempt === null \? 2 : 0/);
  assert.match(previewSource, /captureCoverage: 'unknown'/);
  assert.match(previewSource, /assignment_created', attempt: 2/);
});
