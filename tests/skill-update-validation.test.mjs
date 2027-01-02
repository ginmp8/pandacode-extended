import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const {
  SKILL_VALIDATION_CHECK_SET_VERSION,
  SKILL_VALIDATION_CHECKS,
  evaluateSkillRevision,
  compareSkillRevisions,
  previewStillCurrent,
  checkLabel,
  validationScopeNote,
} = await import('../src/skill-update-validation.ts');

const VALID_FRONTMATTER = '---\nname: Demo\ndescription: Does demo.\n---\n# Demo';
const revision = (overrides = {}) => ({
  files: ['SKILL.md', 'references/guide.md'],
  mainText: VALID_FRONTMATTER,
  available: true,
  ...overrides,
});
const allKeys = (groups) => groups.flatMap(group => group.findings.map(finding => finding.key));

test('the versioned check set is deterministic and honors the expected id argument', () => {
  assert.equal(SKILL_VALIDATION_CHECK_SET_VERSION, 1);
  assert.deepEqual([...SKILL_VALIDATION_CHECKS], [
    'skill-md.present',
    'frontmatter.valid',
    'frontmatter.identity',
    'references.bundled',
  ]);
  for (const check of SKILL_VALIDATION_CHECKS) {
    assert.equal(typeof checkLabel(check), 'string');
    assert.ok(checkLabel(check).length > 0);
  }
  const installed = revision();
  const candidate = revision();
  const first = compareSkillRevisions(installed, candidate, 'demo');
  const second = compareSkillRevisions(installed, candidate, 'demo');
  assert.deepEqual(first, second);
  assert.equal(first.checkSetVersion, 1);
  assert.deepEqual(first.new, []);
  assert.deepEqual(first.resolved, []);
  assert.deepEqual(first.unchanged, []);
  assert.deepEqual(first.notEvaluated, []);
  assert.deepEqual(evaluateSkillRevision(installed, 'demo').checks.map(check => check.status), [
    'passed', 'passed', 'passed', 'passed',
  ]);
  const otherEvaluation = evaluateSkillRevision(installed, 'different-skill');
  assert.equal(otherEvaluation.checks[2].status, 'flagged');
  assert.equal(otherEvaluation.checks[2].findings[0].key, 'frontmatter.identity|name-changed|demo');
  const otherComparison = compareSkillRevisions(installed, candidate, 'different-skill');
  assert.deepEqual(otherComparison.unchanged.map(group => group.check), ['frontmatter.identity']);
  assert.equal(otherComparison.unchanged[0].findings[0].key, 'frontmatter.identity|name-changed|demo');
});

test('changed frontmatter reports a new identity finding', () => {
  const installed = revision();
  const candidate = revision({
    mainText: '---\nname: Renamed\ndescription: Does demo.\n---\n# Renamed',
  });
  const comparison = compareSkillRevisions(installed, candidate, 'demo');
  assert.deepEqual(comparison.new.map(group => group.check), ['frontmatter.identity']);
  assert.deepEqual(comparison.new[0].findings.map(finding => finding.key), ['frontmatter.identity|name-changed|renamed']);
  assert.equal(
    comparison.new[0].findings[0].message,
    'Frontmatter name changes the skill identity to "renamed" instead of "demo".',
  );
  assert.deepEqual(comparison.resolved, []);
  assert.deepEqual(comparison.unchanged, []);
  assert.deepEqual(comparison.notEvaluated, []);
});

test('missing bundled references separate resolved and new findings', () => {
  const installed = revision({
    mainText: VALID_FRONTMATTER + '\nSee [legacy](references/legacy.md) and [guide](references/guide.md).',
  });
  const candidate = revision({
    mainText: VALID_FRONTMATTER + '\nSee [guide](references/guide.md) and [missing](references/missing.md).',
  });
  const comparison = compareSkillRevisions(installed, candidate, 'demo');
  assert.deepEqual(comparison.resolved.map(group => group.check), ['references.bundled']);
  assert.deepEqual(comparison.resolved[0].findings.map(finding => finding.key), [
    'references.bundled|missing|references/legacy.md',
  ]);
  assert.deepEqual(comparison.new.map(group => group.check), ['references.bundled']);
  assert.deepEqual(comparison.new[0].findings.map(finding => finding.key), [
    'references.bundled|missing|references/missing.md',
  ]);
  assert.equal(
    comparison.new[0].findings[0].message,
    'Referenced bundled file "references/missing.md" is missing from the package.',
  );
  assert.deepEqual(comparison.unchanged, []);
  assert.deepEqual(comparison.notEvaluated, []);
});

test('malformed candidate metadata is new and its identity is not evaluated', () => {
  const installed = revision();
  const candidate = revision({
    mainText: '---\nname: Demo\ndescription: "unterminated\n---\n# Demo',
  });
  const comparison = compareSkillRevisions(installed, candidate, 'demo');
  assert.deepEqual(comparison.new.map(group => group.check), ['frontmatter.valid']);
  const malformed = comparison.new[0].findings[0];
  assert.equal(malformed.key, 'frontmatter.valid|malformed-description|description: "unterminated');
  const identity = comparison.notEvaluated.find(entry => entry.check === 'frontmatter.identity');
  assert.ok(identity);
  assert.deepEqual(identity.revisions, ['candidate']);
  assert.equal(identity.reason, 'Frontmatter metadata is invalid; identity was not evaluated.');
  assert.equal(allKeys(comparison.resolved).length, 0);
  assert.equal(allKeys(comparison.unchanged).length, 0);
  assert.ok(!comparison.resolved.some(group => group.check === 'frontmatter.identity'));
});

test('unchanged findings stay unchanged and identity is not evaluated on both sides', () => {
  const text = '---\nname: Demo\ndescription: "unterminated\n---\nSee [shared](references/shared.md).';
  const comparison = compareSkillRevisions(revision({ mainText: text }), revision({ mainText: text }), 'demo');
  assert.deepEqual(comparison.unchanged.map(group => group.check), ['frontmatter.valid', 'references.bundled']);
  assert.deepEqual(allKeys(comparison.unchanged).sort(), [
    'frontmatter.valid|malformed-description|description: "unterminated',
    'references.bundled|missing|references/shared.md',
  ]);
  assert.deepEqual(comparison.new, []);
  assert.deepEqual(comparison.resolved, []);
  const identity = comparison.notEvaluated.find(entry => entry.check === 'frontmatter.identity');
  assert.ok(identity);
  assert.deepEqual(identity.revisions, ['installed', 'candidate']);
});

test('an unavailable prior revision produces no comparison claims', () => {
  const installed = revision({ mainText: null, available: false, unavailableReason: 'Native read failed.' });
  const candidate = revision();
  const comparison = compareSkillRevisions(installed, candidate, 'demo');
  assert.equal(comparison.installedAvailable, false);
  assert.equal(comparison.installedAvailableReason, 'Native read failed.');
  assert.equal(comparison.candidateAvailable, true);
  assert.equal(comparison.candidateAvailableReason, null);
  assert.deepEqual(comparison.new, []);
  assert.deepEqual(comparison.resolved, []);
  assert.deepEqual(comparison.unchanged, []);
  assert.deepEqual(comparison.notEvaluated.map(entry => entry.check), [...SKILL_VALIDATION_CHECKS]);
  for (const entry of comparison.notEvaluated) {
    assert.deepEqual(entry.revisions, ['installed']);
    assert.match(entry.reason, /Native read failed\./);
  }
});

test('a missing SKILL.md is flagged and the other checks are not evaluated', () => {
  const installed = revision();
  const candidate = revision({ files: [], mainText: null, available: true });
  const evaluation = evaluateSkillRevision(candidate, 'demo');
  assert.equal(evaluation.available, true);
  assert.equal(evaluation.checks[0].check, 'skill-md.present');
  assert.equal(evaluation.checks[0].status, 'flagged');
  assert.equal(evaluation.checks[0].findings[0].key, 'skill-md.present|missing|SKILL.md');
  assert.equal(evaluation.checks[0].findings[0].message, 'SKILL.md is missing from the package.');
  for (const check of evaluation.checks.slice(1)) {
    assert.equal(check.status, 'not-evaluated');
    assert.equal(check.reason, 'SKILL.md is missing from this revision.');
  }
  const comparison = compareSkillRevisions(installed, candidate, 'demo');
  assert.deepEqual(comparison.new.map(group => group.check), ['skill-md.present']);
  assert.deepEqual(comparison.new[0].findings.map(finding => finding.key), ['skill-md.present|missing|SKILL.md']);
  assert.deepEqual(
    comparison.notEvaluated.filter(entry => entry.check !== 'skill-md.present').map(entry => entry.revisions),
    [['candidate'], ['candidate'], ['candidate']],
  );
});

test('previewStillCurrent requires matching installed revision, hash, and candidate commit', () => {
  const comparison = compareSkillRevisions(revision(), revision(), 'demo');
  const preview = {
    skillId: 'demo',
    installed: { commit: 'a'.repeat(40), sha256: 'content-hash' },
    candidate: { commit: 'b'.repeat(40) },
    comparison,
  };
  assert.equal(previewStillCurrent(preview, { commit: 'a'.repeat(40), sha256: 'content-hash' }, 'b'.repeat(40)), true);
  assert.equal(previewStillCurrent(preview, { commit: 'a'.repeat(40), sha256: 'content-hash' }, 'c'.repeat(40)), false);
  assert.equal(previewStillCurrent(preview, { commit: 'c'.repeat(40), sha256: 'content-hash' }, 'b'.repeat(40)), false);
  assert.equal(previewStillCurrent(preview, { commit: 'a'.repeat(40), sha256: 'other-hash' }, 'b'.repeat(40)), false);
  assert.equal(previewStillCurrent(preview, null, 'b'.repeat(40)), false);
  assert.equal(previewStillCurrent(preview, { commit: 'a'.repeat(40), sha256: 'content-hash' }, ''), false);
});

test('validation stays pure/static and the preview update uses only read-only commands', () => {
  const validationSource = readFileSync('src/skill-update-validation.ts', 'utf8');
  const forbiddenValidation = [
    /^import/m,
    /require\(/,
    /fetch/,
    /XMLHttpRequest/,
    /WebSocket/,
    /EventSource/,
    /child_process/,
    /spawn/,
    /exec/,
    /invoke/,
    /Tauri/,
  ];
  for (const pattern of forbiddenValidation) {
    assert.doesNotMatch(validationSource, pattern);
  }
  const note = validationScopeNote();
  assert.match(note, /static/i);
  assert.match(note, /compatibility/i);
  assert.match(note, /agent behavior/i);
  assert.match(note, /install/i);
  assert.match(note, /activat/i);
  assert.match(note, /upload/i);

  const customizeSource = readFileSync('src/customize-skills.ts', 'utf8');
  const start = customizeSource.indexOf('async function previewUpdate');
  assert.ok(start >= 0, 'previewUpdate must exist');
  const open = customizeSource.indexOf('{', start);
  let depth = 0;
  let end = -1;
  for (let index = open; index < customizeSource.length; index++) {
    const char = customizeSource[index];
    if (char === '{') depth++;
    else if (char === '}') {
      depth--;
      if (depth === 0) {
        end = index + 1;
        break;
      }
    }
  }
  assert.ok(end > open, 'previewUpdate body must be complete');
  const body = customizeSource.slice(start, end);
  for (const command of ['skills_source_preview', 'skills_github_preview_file', 'skills_preview_file']) {
    assert.ok(body.includes(command), `previewUpdate must use ${command}`);
  }
  for (const command of ['skills_source_import', 'skills_sync', 'skills_activate', 'skills_import_zip']) {
    assert.ok(!body.includes(command), `previewUpdate must not use ${command}`);
  }
});
