import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import ts from 'typescript';

// Render the actual portable panel expression and actual HTML escaping helper.
// Only the already-resolved native preview is synthetic; no import runs.
const read = name => readFileSync(new URL(`../src/${name}.ts`, import.meta.url), 'utf8');
const ui = ts.createSourceFile('superagent-ui.ts', read('superagent-ui'), ts.ScriptTarget.Latest, true);
let panel;
function visit(node) {
  if (ts.isVariableDeclaration(node) && node.name.getText(ui) === 'portablePanel') {
    assert.equal(panel, undefined, 'portable panel render anchor must be unique');
    panel = node.initializer;
  }
  ts.forEachChild(node, visit);
}
visit(ui);
assert.ok(panel);
const dom = ts.createSourceFile('dom.ts', read('dom'), ts.ScriptTarget.Latest, true);
const escapeDeclaration = dom.statements.find(node =>
  ts.isFunctionDeclaration(node) && node.name?.text === 'escape');
assert.ok(escapeDeclaration);
const { outputText, diagnostics } = ts.transpileModule(
  escapeDeclaration.getText(dom) + '\nexport function render(preview:unknown, importText:string) {' +
  'const safe=escape;return ' + panel.getText(ui) + ';}',
  { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS }, reportDiagnostics: true },
);
assert.equal(diagnostics?.length ?? 0, 0);
const exports = {};
new Function('exports', outputText)(exports);
const render = exports.render;
const preview = (wouldCreate, unchanged) => ({ wouldCreate, unchanged, importedPresetsDisabled: true });
const confirm = '<button class="primary-button" type="button" data-sa-import>Confirm import</button>';
const resultMarkup = html => {
  const start = html.indexOf('<p role="status">');
  assert.ok(start >= 0, 'native preview status must be visible');
  return html.slice(start);
};
function group(html, name) {
  const match = html.match(new RegExp('<ul[^>]*aria-label="' + name + '"[^>]*>([\\s\\S]*?)</ul>'));
  assert.ok(match, `Missing resolved preview group: ${name}`);
  return match[1];
}

const newNames = ['New & <Team>', 'Second new'];
const unchangedNames = ['Retained "Team"', 'Second unchanged'];
const manifest = JSON.stringify({ presets: [...newNames, ...unchangedNames].map(name => ({ name })) });

test('resolved import preview names the native would-create and unchanged Teams separately', () => {
  const html = resultMarkup(render(preview(newNames, unchangedNames), manifest));
  const create = group(html, 'Would create disabled Teams');
  const unchanged = group(html, 'Unchanged Teams');
  assert.match(create, /<li>New &amp; &lt;Team&gt;<\/li>/);
  assert.match(create, /<li>Second new<\/li>/);
  assert.match(unchanged, /<li>Retained &quot;Team&quot;<\/li>/);
  assert.match(unchanged, /<li>Second unchanged<\/li>/);
  assert.ok(create.indexOf('New &amp;') < create.indexOf('Second new'));
  assert.ok(unchanged.indexOf('Retained &quot;') < unchanged.indexOf('Second unchanged'));
  assert.doesNotMatch(create, /Retained|Second unchanged|<Team>/);
  assert.doesNotMatch(unchanged, /New &amp;|Second new|Retained "Team"/);
  assert.match(html, /2 new; 2 unchanged\. Imported presets will be disabled\./);
  assert.equal(html.split(confirm).length, 2);
  assert.ok(html.indexOf('Would create disabled Teams') < html.indexOf(confirm));
  assert.ok(html.indexOf('Unchanged Teams') < html.indexOf(confirm));
});

test('resolved import preview has explicit empty groups', () => {
  const onlyNew = resultMarkup(render(preview(['New only'], []), '{}'));
  assert.match(group(onlyNew, 'Would create disabled Teams'), /<li>New only<\/li>/);
  assert.match(group(onlyNew, 'Unchanged Teams'), /<li>No unchanged Teams\.<\/li>/);
  const onlyUnchanged = resultMarkup(render(preview([], ['Existing only']), '{}'));
  assert.match(group(onlyUnchanged, 'Would create disabled Teams'), /<li>No new Teams\.<\/li>/);
  assert.match(group(onlyUnchanged, 'Unchanged Teams'), /<li>Existing only<\/li>/);
  const none = resultMarkup(render(preview([], []), '{}'));
  assert.match(group(none, 'Would create disabled Teams'), /<li>No new Teams\.<\/li>/);
  assert.match(group(none, 'Unchanged Teams'), /<li>No unchanged Teams\.<\/li>/);
  assert.match(none, /0 new; 0 unchanged\. Imported presets will be disabled\./);
  assert.equal(none.split(confirm).length, 2);
});

test('the existing preview, disabled-import warning and confirm control are unchanged', () => {
  const initial = render(null, manifest);
  assert.ok(initial.includes('<button type="button" data-sa-export>Export</button>'));
  assert.ok(initial.includes('<button type="button" data-sa-preview>Preview import</button>'));
  assert.ok(!initial.includes(confirm));
  assert.doesNotMatch(initial, /Would create disabled Teams|Unchanged Teams|Imported presets will be disabled/);
  const html = resultMarkup(render(preview(['One'], ['Two']), '{}'));
  assert.match(html, /1 new; 1 unchanged\. Imported presets will be disabled\./);
  assert.equal(html.split(confirm).length, 2);
});
