import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

// Exercise the real wizard renderer and event handlers without a browser.
// The only stand-ins are the form controls; render helpers run their source.
class FixtureInput {
  constructor(name, value, { checked = false, type = 'text' } = {}) {
    Object.assign(this, { name, value, checked, type });
  }
  closest() { return {}; }
  hasAttribute(attribute) { return attribute === 'data-sa-multi-option'; }
}
class FixtureSelect {
  constructor(name, value) { Object.assign(this, { name, value }); }
  closest() { return {}; }
}
const button = (attribute, dataset = {}) => ({
  dataset, hasAttribute: name => name === attribute,
});
const source = name => readFileSync(new URL(`../src/${name}.ts`, import.meta.url), 'utf8');
function load(sourceText, imports = {}) {
  const { outputText, diagnostics } = ts.transpileModule(sourceText, {
    compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS },
    reportDiagnostics: true,
  });
  assert.equal(diagnostics?.length ?? 0, 0);
  const exports = {};
  new Function('exports', 'require', 'HTMLInputElement', 'HTMLSelectElement', outputText)(
    exports, key => {
      assert.ok(Object.hasOwn(imports, key), `Unexpected fixture import ${key}`);
      return imports[key];
    }, FixtureInput, FixtureSelect,
  );
  return exports;
}
const domSource = ts.createSourceFile('dom.ts', source('dom'), ts.ScriptTarget.Latest, true);
const escapeDeclaration = domSource.statements.find(node =>
  ts.isFunctionDeclaration(node) && node.name?.text === 'escape');
assert.ok(escapeDeclaration);
const dom = load(escapeDeclaration.getText(domSource));
const avatars = load(source('bot-avatars'));
const multiselect = load(source('superagent-multiselect'), { './bot-avatars': avatars, './dom': dom });
const { GuidedTeamBuilder } = load(source('superagent-team-builder'), {
  './dom': dom, './superagent-multiselect': multiselect,
});
const bots = ['coord', 'worker', 'worker2', 'reviewer1', 'reviewer2'].map(id => ({
  id, name: id, paused: false, provider: 'codex', model: 'fixture-model',
})).concat({ id: 'paused', name: 'Paused fixture', paused: true });
const next = wizard => assert.equal(wizard.handleClick(button('data-sa-builder-next'), bots), true);
const choose = (wizard, field, value) => assert.equal(wizard.handleChange(new FixtureSelect(field, value)), true);
const check = (wizard, field, value) => assert.equal(wizard.handleChange(
  new FixtureInput(field, value, { checked: true, type: 'checkbox' })), true);
function start(template) {
  const wizard = new GuidedTeamBuilder();
  assert.equal(wizard.handleClick(button('data-sa-builder-open'), bots), true);
  choose(wizard, 'builderTemplate', template);
  if (!template) assert.equal(wizard.handleInput(new FixtureInput('builderName', 'Custom scenario')), true);
  return wizard;
}
function advanceToExecution(wizard) {
  choose(wizard, 'builderCoordinator', 'coord');
  check(wizard, 'builderWorkers', 'worker');
  next(wizard); next(wizard);
  assert.match(wizard.render(bots), /Step 4 of 5/);
}
function scenario(template) {
  const wizard = start(template);
  const purpose = wizard.render(bots);
  next(wizard);
  const roles = wizard.render(bots);
  assert.match(roles, /Step 2 of 5/);
  assert.doesNotMatch(roles, / checked/);
  assert.equal(wizard.validatedInput(bots), null);
  advanceToExecution(wizard);
  const execution = wizard.render(bots);
  assert.match(execution, /value="approval" checked/);
  next(wizard);
  assert.match(wizard.render(bots), /Create Team \(disabled\)/);
  assert.match(wizard.render(bots), /Off until enabled; no task or tool grants/);
  return { purpose, roles, execution, input: wizard.validatedInput(bots) };
}

test('official templates provide distinct nonbinding scenario, role and review suggestions', () => {
  const development = scenario('Software Development');
  const issue = scenario('Issue Resolution');
  assert.notEqual(development.roles, issue.roles, 'role guidance must differ, not just the Team name');
  assert.notEqual(development.execution, issue.execution, 'review guidance must differ');
  assert.match(development.purpose, /Plan, implement and verify a change/);
  assert.match(issue.purpose, /Reproduce, diagnose and verify a reported issue/);
  assert.match(development.roles, /Implementation and regression testing/);
  assert.match(issue.roles, /Reproduction and diagnosis/);
  assert.match(development.execution, /changed files, build and regression test evidence/);
  assert.match(issue.execution, /reproduction, root cause and retest evidence/);
  assert.match(development.roles, /Suggestions only/);
  assert.match(issue.execution, /Suggestions only/);
  assert.deepEqual({ ...development.input, name: 'same' }, { ...issue.input, name: 'same' });
  assert.deepEqual(development.input.workerBotIds, ['worker']);
  assert.deepEqual(development.input.reviewerBotIds, []);
  assert.equal(development.input.executionMode, 'approval');
});

test('custom scenario has no template suggestions and a name remains editable', () => {
  const custom = scenario('');
  for (const html of [custom.purpose, custom.roles, custom.execution]) {
    assert.doesNotMatch(html, /Scenario (?:purpose|role|review) suggestions/);
  }
  assert.equal(custom.input.name, 'Custom scenario');
});

test('changing scenario suggestions preserves manually chosen name, roles, and execution mode', () => {
  const wizard = start('Software Development');
  assert.equal(wizard.handleInput(new FixtureInput('builderName', 'My <Team>')), true);
  next(wizard);
  choose(wizard, 'builderCoordinator', 'coord');
  check(wizard, 'builderWorkers', 'worker');
  check(wizard, 'builderWorkers', 'worker2');
  check(wizard, 'builderReviewers', 'reviewer1');
  check(wizard, 'builderReviewers', 'reviewer2');
  next(wizard); next(wizard);
  assert.equal(wizard.handleChange(new FixtureInput('builderExecutionMode', 'full', { type: 'radio' })), true);
  next(wizard);
  const before = wizard.validatedInput(bots);
  assert.ok(before);
  assert.match(wizard.render(bots), /My &lt;Team&gt;/);
  assert.equal(wizard.handleClick(button('data-sa-builder-step', { saBuilderStep: '1' }), bots), true);
  choose(wizard, 'builderTemplate', 'Issue Resolution');
  next(wizard); next(wizard); next(wizard);
  assert.match(wizard.render(bots), /value="full" checked/);
  next(wizard);
  assert.deepEqual(wizard.validatedInput(bots), before);
  assert.deepEqual(before.workerBotIds, ['worker', 'worker2']);
  assert.deepEqual(before.reviewerBotIds, ['reviewer1', 'reviewer2']);
  assert.equal(before.name, 'My <Team>');
  assert.equal(before.executionMode, 'full');
  assert.match(wizard.render(bots), /Create Team \(disabled\)/);
  assert.match(wizard.render(bots), /Off until enabled; no task or tool grants/);
});
