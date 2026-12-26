import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

// Exercise the actual scoped card renderer and escaping, using only inert
// already-resolved display fixtures. No native command, task or browser runs.
const read = name => readFileSync(new URL(`../src/${name}.ts`, import.meta.url), 'utf8');
const ui = ts.createSourceFile('superagent-ui.ts', read('superagent-ui'), ts.ScriptTarget.Latest, true);
const dom = ts.createSourceFile('dom.ts', read('dom'), ts.ScriptTarget.Latest, true);
function named(source, name, predicate) {
  const matches = [];
  function visit(node) {
    if (predicate(node) && node.name?.getText(source) === name) matches.push(node);
    ts.forEachChild(node, visit);
  }
  visit(source);
  assert.equal(matches.length, 1, `unique renderer anchor: ${name}`);
  return matches[0].getText(source);
}
const fn = (source, name) => named(source, name, ts.isFunctionDeclaration);
const declaration = name => 'const ' + named(ui, name, ts.isVariableDeclaration) + ';';
const source = [
  fn(dom, 'escape'),
  ...['nativeTone', 'nativeLabel', 'nativeBadge', 'workItemProgressHint'].map(name => fn(ui, name)),
  'export function render(demand, scope, teamPlanTicketId, teamPlan, teamPlanLoaded = true) {',
  'const teamPlanFailed = false;',
  'const bots = [{id:"worker",name:"Worker"}];',
  'const presets = [{id:"team-1",name:"Team fixture"},{id:"team-2",name:"Other Team"}];',
  // Only the portrait is stubbed; its appearance is irrelevant to text visibility.
  'const botAvatarHtml = () => "<span>Avatar fixture</span>";',
  ...['safe', 'botName', 'activityTime', 'botPortrait', 'demandCard'].map(declaration),
  'return demandCard(demand, scope);}',
].join('\n');
const { outputText, diagnostics } = ts.transpileModule(source, {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
  reportDiagnostics: true,
});
assert.equal(diagnostics?.length ?? 0, 0);
const exports = {};
new Function('exports', outputText)(exports);
const { render } = exports;

const demand = { id: 'demand-1', orchestrationId: 'team-1', objective: 'Synthetic Demand',
  state: 'blocked', revision: 2, updatedAt: 1, archived: false };
const reason = 'Fixture waiting & <note> "check"';
const reasonMarkup = '<small>Blocked reason: Fixture waiting &amp; &lt;note&gt; &quot;check&quot;</small>';
const item = { id: 'item-1', key: 'task-1', workerBotId: 'worker', objective: 'Inert WorkItem',
  dependsOn: [], state: 'blocked', childTicketId: 'child-1', childTicketState: 'blocked',
  requiresWrite: false, writeAuthorized: false, lastReason: reason };
const plan = (changes = {}) => ({ ticketId: demand.id, items: [{ ...item, ...changes }] });
const card = (changes = {}) => render(demand, 'team', demand.id, plan(changes));
const timeline = html => {
  const match = html.match(/<div class="sa-team-task-detail" role="region" aria-label="Demand task timeline">([\s\S]*?)<\/div><\/li>$/);
  assert.ok(match, 'matching expanded Team timeline must be visible');
  return match[1];
};

test('expanded matching Team timeline displays the native blocked reason escaped, without changing controls or other evidence', () => {
  const html = card();
  const work = timeline(html);
  assert.ok(work.includes(reasonMarkup), 'native blocked reason must be visible in the selected timeline');
  assert.doesNotMatch(work, /<note>/);
  assert.match(work, /task-1 · Inert WorkItem/);
  assert.match(work, /Worker: Worker · Native Ticket: blocked/);
  assert.match(work, /Blocked: native recovery required/);
  assert.match(work, /data-native-tone="danger"/);
  assert.match(html, /aria-expanded="true">Tasks \(Hide\)/);
  assert.match(work, /Open full Demand timeline/);
  assert.equal(html.replace(reasonMarkup, ''), card({ lastReason: null }));
});

test('missing or empty native reason does not create a blocked reason label', () => {
  for (const lastReason of [null, '']) {
    const work = timeline(card({ lastReason }));
    assert.doesNotMatch(work, /Blocked reason:|Fixture waiting/);
    assert.match(work, /Blocked: native recovery required/);
  }
});

test('a nonblocked WorkItem does not display a stale blocked reason', () => {
  const work = timeline(card({ state: 'running' }));
  assert.doesNotMatch(work, /Blocked reason:|Fixture waiting/);
  assert.match(work, /Native Worker assignment running/);
});

test('other Demand, wrong plan and global views cannot display the selected blocked reason', () => {
  const other = { ...demand, id: 'demand-2', orchestrationId: 'team-2' };
  for (const html of [
    render(other, 'team', demand.id, plan()),
    render(demand, 'team', demand.id, { ...plan(), ticketId: other.id }),
    render(demand, 'global', demand.id, plan()),
    render(demand, 'team', other.id, plan()),
    render(demand, 'team', demand.id, plan(), false),
  ]) {
    assert.doesNotMatch(html, /Blocked reason:|Fixture waiting|Inert WorkItem/);
    assert.match(html, /Open demand/);
  }
});
