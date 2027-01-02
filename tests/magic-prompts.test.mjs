import test from 'node:test';
import assert from 'node:assert/strict';
import {
  DEFAULT_PROMPT_DIRS,
  MAX_PROMPT_CONTENT_CHARS,
  MagicPromptPickerModel,
  dedupePrompts,
  discoverMagicPrompts,
  filterMagicPrompts,
  insertMagicPrompt,
  isInstructionFile,
  normalizePromptPath,
  parseMagicPromptsConfig,
  parsePromptFile,
  sanitizePromptDir,
  undoMagicPromptInsertion,
} from '../src/magic-prompts.ts';

const entry = (path, isDir = false) => ({ name: path.split('/').pop(), path, isDir });

function fixtureDeps(files, options = {}) {
  const listed = [];
  const read = [];
  const dirs = new Map();
  for (const [path, content] of Object.entries(files)) {
    const slash = path.lastIndexOf('/');
    const dir = slash < 0 ? '' : path.slice(0, slash);
    if (!dirs.has(dir)) dirs.set(dir, []);
    dirs.get(dir).push(entry(path));
  }
  for (const [dir, entries] of Object.entries(options.extraEntries ?? {})) dirs.set(dir, [...(dirs.get(dir) ?? []), ...entries]);
  return {
    listed,
    read,
    deps: {
      async list(dir) {
        listed.push(dir);
        if (options.failList?.includes(dir)) throw new Error(`missing ${dir}`);
        return dirs.get(dir) ?? [];
      },
      async read(path) {
        read.push(path);
        if (options.failRead?.includes(path)) throw new Error(`unreadable ${path}`);
        if (Object.hasOwn(options.oversized ?? {}, path)) return options.oversized[path];
        if (!Object.hasOwn(files, path)) throw new Error(`No such file ${path}`);
        return files[path];
      },
    },
  };
}

test('DEFAULT_PROMPT_DIRS lists the three bounded project prompt sources', () => {
  assert.deepEqual(DEFAULT_PROMPT_DIRS.map(rule => [rule.dir, rule.sourceKind]), [
    ['.github/prompts', 'github'],
    ['prompts', 'prompts'],
    ['.claude/commands', 'claude'],
  ]);
  const github = DEFAULT_PROMPT_DIRS[0];
  assert.equal(github.matches('review.prompt.md'), true);
  assert.equal(github.matches('review.md'), false);
  assert.equal(DEFAULT_PROMPT_DIRS[1].matches('summarize.md'), true);
});

test('discovery loads all three default directories with filename titles, paths and kinds', async () => {
  const { deps } = fixtureDeps({
    '.github/prompts/review-code.prompt.md': 'Inspect the diff carefully.',
    'prompts/summarize.md': 'Summarize the task.',
    '.claude/commands/fix_bug.md': 'Fix the failing test.',
  });
  const catalog = await discoverMagicPrompts(deps);
  assert.deepEqual(catalog.warnings, []);
  assert.deepEqual(catalog.prompts.map(prompt => prompt.title), ['fix bug', 'review code', 'summarize']);
  assert.deepEqual(catalog.prompts.map(prompt => prompt.commandName), ['/fix-bug', '/review-code', '/summarize']);
  assert.deepEqual(catalog.prompts.map(prompt => [prompt.sourceKind, prompt.sourcePath]), [
    ['claude', '.claude/commands/fix_bug.md'],
    ['github', '.github/prompts/review-code.prompt.md'],
    ['prompts', 'prompts/summarize.md'],
  ]);
  assert.deepEqual(catalog.prompts.map(prompt => prompt.id), [
    'claude:.claude/commands/fix_bug.md',
    'github:.github/prompts/review-code.prompt.md',
    'prompts:prompts/summarize.md',
  ]);
});

test('frontmatter parses quoted name, description and category, preserving content verbatim', () => {
  const body = 'Do the $(rm -rf) check with `ls` and {{placeholder}}.\nSecond line.';
  const parsed = parsePromptFile('.github/prompts/file.prompt.md', 'github', `---\nname: "Code Review"\ndescription: 'Checks <stuff>'\ncategory: Quality\n---\n\n\n${body}\n`);
  assert.equal(parsed.warning, undefined);
  assert.equal(parsed.prompt.title, 'Code Review');
  assert.equal(parsed.prompt.description, 'Checks <stuff>');
  assert.equal(parsed.prompt.category, 'Quality');
  assert.equal(parsed.prompt.commandName, '/code-review');
  assert.equal(parsed.prompt.content, `${body}\n`);
  assert.equal(parsed.prompt.id, 'github:.github/prompts/file.prompt.md');
});

test('frontmatter bounds scalar fields and supports CRLF', () => {
  const long = 'x'.repeat(260);
  const parsed = parsePromptFile('prompts/a.md', 'prompts', `---\r\nname: ${long}\r\ndescription: "Desc"\r\ncategory: Cat\r\n---\r\n\r\nBody`);
  assert.equal(parsed.prompt.title.length, 200);
  assert.equal(parsed.prompt.description, 'Desc');
  assert.equal(parsed.prompt.category, 'Cat');
  assert.equal(parsed.prompt.content, 'Body');
});

test('malformed and unterminated frontmatter fall back to filename title and full text with a warning', () => {
  const unknown = '---\nname: Should Not Win\nauthor: nobody\n---\nHello';
  const parsedUnknown = parsePromptFile('prompts/fallback_name.md', 'prompts', unknown);
  assert.match(parsedUnknown.warning, /frontmatter/i);
  assert.equal(parsedUnknown.prompt.title, 'fallback name');
  assert.equal(parsedUnknown.prompt.content, unknown);

  const badLine = '---\nnot a key value\n---\nBody text';
  const parsedBad = parsePromptFile('prompts/bad.md', 'prompts', badLine);
  assert.match(parsedBad.warning, /frontmatter/i);
  assert.equal(parsedBad.prompt.title, 'bad');
  assert.equal(parsedBad.prompt.content, badLine);

  const unterminated = '---\nname: Open\nStill body';
  const parsedOpen = parsePromptFile('prompts/open.md', 'prompts', unterminated);
  assert.match(parsedOpen.warning, /frontmatter/i);
  assert.equal(parsedOpen.prompt.title, 'open');
  assert.equal(parsedOpen.prompt.content, unterminated);
});

test('parsePromptFile rejects empty content and falls back for empty filenames', () => {
  const empty = parsePromptFile('prompts/empty.md', 'prompts', '---\ndescription: x\n---\n\n  \n');
  assert.equal(empty.prompt, null);
  assert.match(empty.warning, /empty|no content/i);

  const blank = parsePromptFile('prompts/blank.md', 'prompts', '  \n');
  assert.equal(blank.prompt, null);
  assert.match(blank.warning, /empty|no content/i);

  const untitled = parsePromptFile('prompts/--.md', 'prompts', 'Body');
  assert.equal(untitled.prompt.title, 'Untitled prompt');
  assert.equal(untitled.prompt.commandName, '/untitled-prompt');

  const punctuation = parsePromptFile('prompts/symbols.md', 'prompts', '---\nname: +++\n---\nBody');
  assert.equal(punctuation.prompt.commandName, '/prompt');
});

test('content is trimmed of leading blank lines, capped at 65536 chars, and placeholders stay verbatim', () => {
  const leading = parsePromptFile('prompts/lead.md', 'prompts', '\n\n  \nActual');
  assert.equal(leading.prompt.content, 'Actual');

  const raw = '$(echo hacked) `uname` {{name}} ' + 'y'.repeat(MAX_PROMPT_CONTENT_CHARS + 20);
  const capped = parsePromptFile('prompts/huge.md', 'prompts', raw);
  assert.equal(capped.prompt.content.length, MAX_PROMPT_CONTENT_CHARS);
  assert.match(capped.warning, /truncat/i);
  assert.ok(capped.prompt.content.startsWith('$(echo hacked) `uname` {{name}} '));
});

test('AGENTS.md and CLAUDE.md are excluded by default and included only with includeInstructions', async () => {
  assert.equal(isInstructionFile('AGENTS.md', false), true);
  assert.equal(isInstructionFile('path/claude.MD', false), true);
  assert.equal(isInstructionFile('AGENTS.md', true), false);
  assert.equal(isInstructionFile('notes.md', false), false);
  const { deps } = fixtureDeps({
    'prompts/AGENTS.md': 'Agents instructions',
    'prompts/CLAUDE.md': 'Claude instructions',
    'prompts/normal.md': 'Normal prompt',
  });
  const excluded = await discoverMagicPrompts(deps);
  assert.deepEqual(excluded.prompts.map(prompt => prompt.sourcePath), ['prompts/normal.md']);
  const included = await discoverMagicPrompts(deps, { includeInstructions: true });
  assert.deepEqual(included.prompts.map(prompt => prompt.sourcePath).sort(), ['prompts/AGENTS.md', 'prompts/CLAUDE.md', 'prompts/normal.md']);
});

test('dedupePrompts keeps source priority then path, warns with both paths, and keeps ids unique', () => {
  const make = (sourceKind, sourcePath, commandName, id = `${sourceKind}:${sourcePath}`) => ({
    id, title: commandName.slice(1), commandName, sourcePath, sourceKind, content: 'body',
  });
  const prompts = [
    make('custom', 'custom/shared.md', '/shared'),
    make('claude', '.claude/commands/shared.md', '/Shared'),
    make('prompts', 'prompts/shared.md', '/shared'),
    make('github', '.github/prompts/shared.prompt.md', '/shared'),
    make('prompts', 'prompts/other.md', '/other-two', 'prompts:prompts/duplicate-id.md'),
    make('github', '.github/prompts/other.prompt.md', '/other', 'prompts:prompts/duplicate-id.md'),
  ];
  const warnings = [];
  const kept = dedupePrompts(prompts, warnings);
  assert.deepEqual(kept.map(prompt => prompt.sourcePath), ['.github/prompts/other.prompt.md', '.github/prompts/shared.prompt.md']);
  assert.equal(new Set(kept.map(prompt => prompt.id)).size, kept.length);
  assert.ok(warnings.some(warning => /shared/.test(warning.message) && warning.message.includes('.github/prompts/shared.prompt.md') && warning.message.includes('.claude/commands/shared.md')));
  assert.ok(warnings.some(warning => /duplicate prompt id/i.test(warning.message) && warning.message.includes('.github/prompts/other.prompt.md') && warning.message.includes('prompts/other.md')));
});

test('discovery dedupes duplicate command names deterministically with warnings naming both paths', async () => {
  const { deps } = fixtureDeps({
    'prompts/review.md': '---\nname: Review\n---\nProject review',
    '.github/prompts/review.prompt.md': '---\nname: Review\n---\nGitHub review',
  });
  const catalog = await discoverMagicPrompts(deps);
  assert.equal(catalog.prompts.length, 1);
  assert.equal(catalog.prompts[0].sourcePath, '.github/prompts/review.prompt.md');
  assert.equal(catalog.prompts[0].content, 'GitHub review');
  const warning = catalog.warnings.find(item => /duplicate command/i.test(item.message));
  assert.ok(warning);
  assert.match(warning.message, /\.github\/prompts\/review\.prompt\.md/);
  assert.match(warning.message, /prompts\/review\.md/);
});

test('discovery handles missing directories, empty folders, list failures and read failures gracefully', async () => {
  const missing = await discoverMagicPrompts({
    async list() { throw new Error('missing'); },
    async read() { throw new Error('unused'); },
  });
  assert.deepEqual(missing, { prompts: [], warnings: [] });

  const empty = await discoverMagicPrompts({ async list() { return []; }, async read() { throw new Error('unused'); } });
  assert.deepEqual(empty, { prompts: [], warnings: [] });

  const { deps } = fixtureDeps({
    'prompts/ok.md': 'Working prompt',
    'prompts/broken.md': 'Never read',
    'prompts/blank.md': '   ',
  }, { failRead: ['prompts/broken.md'] });
  const catalog = await discoverMagicPrompts(deps);
  assert.deepEqual(catalog.prompts.map(prompt => prompt.sourcePath), ['prompts/ok.md']);
  assert.ok(catalog.warnings.some(item => item.path === 'prompts/broken.md' && /could not read/i.test(item.message)));
  assert.ok(catalog.warnings.some(item => item.path === 'prompts/blank.md' && /no content/i.test(item.message)));

  const oversized = fixtureDeps({
    'prompts/big.md': 'small',
    'prompts/fine.md': 'fine',
  }, { oversized: { 'prompts/big.md': 'x'.repeat(200_000) } });
  const bigCatalog = await discoverMagicPrompts(oversized.deps);
  assert.deepEqual(bigCatalog.prompts.map(prompt => prompt.sourcePath), ['prompts/fine.md']);
  assert.ok(bigCatalog.warnings.some(item => item.path === 'prompts/big.md' && /too large/i.test(item.message)));
});

test('discovery bounds candidates and prompt count', async () => {
  const files = {};
  for (let i = 0; i < 320; i++) files[`prompts/prompt-${String(i).padStart(3, '0')}.md`] = `Prompt ${i}`;
  const { deps, read } = fixtureDeps(files);
  const catalog = await discoverMagicPrompts(deps);
  assert.ok(catalog.prompts.length <= 100);
  assert.ok(read.filter(path => path !== '.pandacode/magic-prompts.json').length <= 300);
  assert.equal(new Set(catalog.prompts.map(prompt => prompt.id)).size, catalog.prompts.length);
});

test('prompt paths and extra directories reject absolute, traversal, drive, backslash, NUL and ignored paths', async () => {
  for (const bad of ['', '/abs', 'C:/x', 'C:\\x', '../up', 'a/../b', 'a\\b', 'a\0b', '.', './x', 'a/./b', '.git', '.git/config', 'node_modules/pkg', 'x/.git/y', 'x/node_modules/y', 'a'.repeat(201)]) {
    assert.equal(sanitizePromptDir(bad), null, `dir ${JSON.stringify(bad)}`);
    assert.equal(normalizePromptPath(bad), null, `path ${JSON.stringify(bad)}`);
  }
  for (const good of ['prompts', '.claude/commands', 'docs/prompts', '.github/prompts/review.prompt.md']) {
    assert.ok(sanitizePromptDir(good));
    assert.equal(normalizePromptPath(good), good);
  }

  const { deps, listed } = fixtureDeps({
    '.github/prompts/good.prompt.md': 'Good',
    'custom/allowed.md': 'Custom prompt',
  }, {
    extraEntries: {
      '.github/prompts': [
        entry('.github/prompts/../../evil.prompt.md'),
        entry('/etc/passwd.prompt.md'),
        entry('.github/prompts/.git/hidden.prompt.md'),
        entry('.github/prompts/node_modules/pkg.prompt.md'),
        entry('.github/prompts/sub/deep.prompt.md'),
        entry('.github/prompts/back\\slash.prompt.md'),
        entry('.github/prompts/nul\0.prompt.md'),
        entry('.github/prompts/folder.prompt.md', true),
        entry('.claude/commands/escape.prompt.md'),
        entry('other/outside.prompt.md'),
      ],
    },
  });
  const catalog = await discoverMagicPrompts(deps, { extraDirs: ['../outside', '/etc', 'docs\\prompts', 'custom'] });
  assert.deepEqual(catalog.prompts.map(prompt => prompt.sourcePath), ['custom/allowed.md', '.github/prompts/good.prompt.md']);
  assert.ok(catalog.prompts.every(prompt => !prompt.sourcePath.includes('..')));
  assert.ok(catalog.warnings.some(item => item.path === '../outside'));
  assert.ok(catalog.warnings.some(item => item.path === '/etc'));
  assert.ok(catalog.warnings.some(item => item.path === 'docs\\prompts'));
  assert.ok(listed.includes('custom'));
  assert.ok(!listed.some(dir => dir.includes('..') || dir.startsWith('/') || dir.includes('\\')));
});

test('invalid extra directories and extra directory list failures warn instead of throwing', async () => {
  const { deps } = fixtureDeps({}, { failList: ['prompts-extra'] });
  const catalog = await discoverMagicPrompts(deps, { extraDirs: ['../bad', 'prompts-extra'] });
  assert.deepEqual(catalog.prompts, []);
  assert.ok(catalog.warnings.some(item => item.path === '../bad' && /unsafe/i.test(item.message)));
  assert.ok(catalog.warnings.some(item => item.path === 'prompts-extra' && /could not list/i.test(item.message)));
});

test('project config adds validated custom prompt directories with sourceKind custom', async () => {
  const { deps, listed } = fixtureDeps({
    '.pandacode/magic-prompts.json': JSON.stringify({ directories: ['team-prompts', 'docs/prompts'] }),
    'team-prompts/release-notes.md': '---\nname: Release Notes\ndescription: Draft notes\ncategory: Release\n---\n\nDraft release notes.',
    'docs/prompts/check.md': 'Check the change.',
  });
  const catalog = await discoverMagicPrompts(deps);
  assert.deepEqual(catalog.warnings, []);
  assert.deepEqual(catalog.prompts.map(prompt => [prompt.title, prompt.sourceKind, prompt.sourcePath]), [
    ['check', 'custom', 'docs/prompts/check.md'],
    ['Release Notes', 'custom', 'team-prompts/release-notes.md'],
  ]);
  assert.ok(listed.includes('team-prompts'));
  assert.ok(listed.includes('docs/prompts'));
});

test('project config accepts pretty JSON and ignores unknown keys', () => {
  const parsed = parseMagicPromptsConfig(JSON.stringify({
    version: 1,
    directories: ['team-prompts'],
    templates: { shell: '$(rm -rf)' },
  }, null, 2));
  assert.deepEqual(parsed, { extraDirs: ['team-prompts'], warnings: [] });
});

test('malformed, non-object, bad-type and oversized project configs warn instead of throwing', async () => {
  const cases = [
    ['{ not json', /malformed/i],
    ['[]', /object/i],
    ['"team-prompts"', /object/i],
    ['null', /object/i],
    ['{"directories":"team-prompts"}', /array/i],
    ['{"directories":[42,null]}', /non-string/i],
  ];
  for (const [config, pattern] of cases) {
    const parsed = parseMagicPromptsConfig(config);
    assert.deepEqual(parsed.extraDirs, [], config);
    assert.ok(parsed.warnings.length > 0, config);
    assert.ok(parsed.warnings.every(warning => warning.path === '.pandacode/magic-prompts.json'), config);
    assert.ok(parsed.warnings.some(warning => pattern.test(warning.message)), config);
  }
  const oversized = parseMagicPromptsConfig(JSON.stringify({ directories: ['team-prompts'], padding: 'x'.repeat(17 * 1024) }));
  assert.deepEqual(oversized.extraDirs, []);
  assert.match(oversized.warnings[0].message, /larger/i);

  const { deps } = fixtureDeps({
    '.pandacode/magic-prompts.json': '{ not json',
    'prompts/ok.md': 'Still discovered.',
  });
  const catalog = await discoverMagicPrompts(deps);
  assert.deepEqual(catalog.prompts.map(prompt => prompt.sourcePath), ['prompts/ok.md']);
  assert.ok(catalog.warnings.some(item => item.path === '.pandacode/magic-prompts.json' && /malformed/i.test(item.message)));

  const many = Array.from({ length: 25 }, (_, index) => `dir-${index}`);
  const bounded = parseMagicPromptsConfig(JSON.stringify({ directories: many }));
  assert.equal(bounded.extraDirs.length, 20);
  assert.ok(bounded.warnings.some(warning => /beyond 20/i.test(warning.message)));
});

test('unsafe configured directories are rejected with warnings while safe ones load', async () => {
  const { deps, listed } = fixtureDeps({
    '.pandacode/magic-prompts.json': JSON.stringify({
      directories: ['../up', '/abs', 'C:/x', 'a\\b', 'a\0b', '.git', 'node_modules', 'team-prompts'],
    }),
    'team-prompts/allowed.md': 'Allowed custom prompt.',
  });
  const catalog = await discoverMagicPrompts(deps);
  assert.deepEqual(catalog.prompts.map(prompt => [prompt.sourceKind, prompt.sourcePath]), [['custom', 'team-prompts/allowed.md']]);
  for (const bad of ['../up', '/abs', 'C:/x', 'a\\b', 'a\0b', '.git', 'node_modules']) {
    assert.ok(catalog.warnings.some(item => item.path === bad && /unsafe/i.test(item.message)), bad);
  }
  assert.ok(!listed.some(dir => dir.includes('..') || dir.startsWith('/') || dir.includes('\\') || dir === '.git' || dir === 'node_modules'));
});

test('missing or non-text project config is silent and options.extraDirs still merge with dedupe', async () => {
  const missing = fixtureDeps({ 'prompts/ok.md': 'Default prompt.' });
  const missingCatalog = await discoverMagicPrompts(missing.deps);
  assert.deepEqual(missingCatalog.warnings, []);
  assert.deepEqual(missingCatalog.prompts.map(prompt => prompt.sourcePath), ['prompts/ok.md']);

  const nonText = await discoverMagicPrompts({
    async list() { return []; },
    async read(path) { return path.endsWith('.json') ? 123 : ''; },
  });
  assert.deepEqual(nonText, { prompts: [], warnings: [] });

  const { deps, listed } = fixtureDeps({
    '.pandacode/magic-prompts.json': JSON.stringify({ directories: ['team-prompts', 'prompts'] }),
    'team-prompts/one.md': 'Team one.',
    'extra-prompts/two.md': 'Extra two.',
  });
  const catalog = await discoverMagicPrompts(deps, { extraDirs: ['team-prompts', 'extra-prompts'] });
  assert.deepEqual(catalog.warnings, []);
  assert.deepEqual(catalog.prompts.map(prompt => [prompt.sourceKind, prompt.sourcePath]), [
    ['custom', 'team-prompts/one.md'],
    ['custom', 'extra-prompts/two.md'],
  ]);
  assert.equal(listed.filter(dir => dir === 'team-prompts').length, 1);
  assert.equal(listed.filter(dir => dir === 'extra-prompts').length, 1);
  assert.equal(listed.filter(dir => dir === 'prompts').length, 1);
});

test('configured directory content is treated as literal data, never expanded', async () => {
  const literalDir = 'dir-$(echo expanded)';
  const { deps, listed } = fixtureDeps({
    '.pandacode/magic-prompts.json': JSON.stringify({ directories: [literalDir], command: '$(touch /tmp/magic-prompts)' }),
    [`${literalDir}/literal.md`]: 'Literal $(rm -rf) {{placeholder}} `uname` kept.',
  });
  const catalog = await discoverMagicPrompts(deps);
  assert.deepEqual(catalog.warnings, []);
  assert.ok(listed.includes(literalDir));
  assert.equal(catalog.prompts.length, 1);
  assert.equal(catalog.prompts[0].sourcePath, `${literalDir}/literal.md`);
  assert.equal(catalog.prompts[0].content, 'Literal $(rm -rf) {{placeholder}} `uname` kept.');
});

test('insertMagicPrompt preserves surrounding text and selection, separates with single newlines, and places the caret', () => {
  const empty = insertMagicPrompt('', 0, 0, 'Hello');
  assert.equal(empty.value, 'Hello');
  assert.equal(empty.selectionStart, 'Hello'.length);
  assert.equal(empty.selectionEnd, empty.selectionStart);
  assert.deepEqual(empty.previous, { value: '', selectionStart: 0, selectionEnd: 0 });

  const append = insertMagicPrompt('Before', 6, 6, 'After');
  assert.equal(append.value, 'Before\nAfter');
  assert.equal(append.selectionStart, append.value.length);
  assert.deepEqual(append.previous, { value: 'Before', selectionStart: 6, selectionEnd: 6 });

  const prepend = insertMagicPrompt('After', 0, 0, 'Before');
  assert.equal(prepend.value, 'Before\nAfter');
  assert.equal(prepend.selectionStart, 'Before'.length, 'caret sits directly after the inserted prompt content');

  const noDoubleBefore = insertMagicPrompt('Before\n', 7, 7, 'After');
  assert.equal(noDoubleBefore.value, 'Before\nAfter');
  const noDoubleAfter = insertMagicPrompt('After', 0, 0, 'Before\n');
  assert.equal(noDoubleAfter.value, 'Before\nAfter');

  const selected = insertMagicPrompt('abcDEFghi', 3, 6, 'X');
  assert.equal(selected.value, 'abc\nX\nDEFghi');
  assert.ok(selected.value.includes('DEF'), 'selection text is preserved, not deleted');
  assert.equal(selected.selectionStart, 5);
  assert.deepEqual(selected.previous, { value: 'abcDEFghi', selectionStart: 3, selectionEnd: 6 });

  const clamped = insertMagicPrompt('abc', -5, 99, 'X');
  assert.equal(clamped.value, 'X\nabc');
  assert.equal(clamped.selectionStart, 1);
  assert.deepEqual(clamped.previous, { value: 'abc', selectionStart: 0, selectionEnd: 3 });
  const clampedEnd = insertMagicPrompt('abc', 99, 99, 'X');
  assert.equal(clampedEnd.value, 'abc\nX');
  assert.equal(clampedEnd.selectionStart, 5);
  const nan = insertMagicPrompt('abc', Number.NaN, Number.NaN, 'X');
  assert.equal(nan.value, 'X\nabc');
  assert.equal(nan.selectionStart, 1);

  const restored = insertMagicPrompt('abc', 1, 1, 'Z');
  assert.equal(restored.previous.value, 'abc');
  assert.equal(restored.previous.selectionStart, 1);
  assert.equal(restored.previous.selectionEnd, 1);
});

test('undoMagicPromptInsertion restores the previous draft and selection when the insertion is still current', () => {
  const insertion = insertMagicPrompt('abcDEFghi', 3, 6, 'X');
  const result = undoMagicPromptInsertion(insertion, insertion.value, insertion.selectionStart, insertion.selectionEnd);
  assert.deepEqual(result, {
    applied: true,
    value: 'abcDEFghi',
    selectionStart: 3,
    selectionEnd: 6,
  });

  const empty = insertMagicPrompt('', 0, 0, 'Hello');
  assert.deepEqual(undoMagicPromptInsertion(empty, empty.value, empty.selectionStart, empty.selectionEnd), {
    applied: true,
    value: '',
    selectionStart: 0,
    selectionEnd: 0,
  });
});

test('undoMagicPromptInsertion is a no-op after later draft edits preserve the edit and selection', () => {
  const insertion = insertMagicPrompt('Start\n', 6, 6, 'Prompt');

  const typedAtCaret = insertion.value + '!';
  assert.deepEqual(
    undoMagicPromptInsertion(insertion, typedAtCaret, typedAtCaret.length, typedAtCaret.length),
    { applied: false, value: typedAtCaret, selectionStart: typedAtCaret.length, selectionEnd: typedAtCaret.length },
  );

  const editedBefore = 'Prefix ' + insertion.value;
  assert.deepEqual(undoMagicPromptInsertion(insertion, editedBefore, 3, 5), {
    applied: false,
    value: editedBefore,
    selectionStart: 3,
    selectionEnd: 5,
  });

  const editedInside = insertion.value.replace('Prompt', 'Prompts');
  assert.deepEqual(
    undoMagicPromptInsertion(insertion, editedInside, insertion.selectionStart, insertion.selectionStart),
    { applied: false, value: editedInside, selectionStart: insertion.selectionStart, selectionEnd: insertion.selectionStart },
  );
});

test('undoMagicPromptInsertion sameContext=false is a no-op even when the text matches the insertion', () => {
  const insertion = insertMagicPrompt('Before', 6, 6, 'Prompt');
  assert.deepEqual(
    undoMagicPromptInsertion(insertion, insertion.value, insertion.selectionStart, insertion.selectionEnd, false),
    { applied: false, value: insertion.value, selectionStart: insertion.selectionStart, selectionEnd: insertion.selectionEnd },
  );
  const edited = insertion.value + ' later';
  assert.deepEqual(
    undoMagicPromptInsertion(insertion, edited, 2, 4, false),
    { applied: false, value: edited, selectionStart: 2, selectionEnd: 4 },
  );
});

test('filterMagicPrompts searches fields case-insensitively and returns all for blank queries', () => {
  const prompts = [
    { id: 'a', title: 'Code Review', commandName: '/code-review', description: 'Find BUGS', category: 'Quality', sourcePath: '.github/prompts/review.prompt.md', sourceKind: 'github', content: 'secret' },
    { id: 'b', title: 'Summarize', commandName: '/summarize', description: 'Short notes', category: 'Writing', sourcePath: 'prompts/summarize.md', sourceKind: 'prompts', content: 'body' },
  ];
  assert.equal(filterMagicPrompts(prompts, '').length, 2);
  assert.equal(filterMagicPrompts(prompts, '   ').length, 2);
  assert.deepEqual(filterMagicPrompts(prompts, 'CODE').map(prompt => prompt.id), ['a']);
  assert.deepEqual(filterMagicPrompts(prompts, '  bugs ').map(prompt => prompt.id), ['a']);
  assert.deepEqual(filterMagicPrompts(prompts, '/summ').map(prompt => prompt.id), ['b']);
  assert.deepEqual(filterMagicPrompts(prompts, 'WRITING').map(prompt => prompt.id), ['b']);
  assert.deepEqual(filterMagicPrompts(prompts, '.github/prompts').map(prompt => prompt.id), ['a']);
  assert.deepEqual(filterMagicPrompts(prompts, 'nomatch'), []);
  assert.deepEqual(filterMagicPrompts(prompts, 'secret'), [], 'content is not a search field');
});

test('MagicPromptPickerModel loads on open and does not duplicate an in-flight load', async () => {
  let calls = 0;
  let release;
  const catalog = {
    prompts: [
      { id: 'one', title: 'One', commandName: '/one', sourcePath: 'prompts/one.md', sourceKind: 'prompts', content: 'One body' },
      { id: 'two', title: 'Two', commandName: '/two', sourcePath: 'prompts/two.md', sourceKind: 'prompts', content: 'Two body' },
    ],
    warnings: [{ path: 'prompts/two.md', message: 'note' }],
  };
  const states = [];
  const model = new MagicPromptPickerModel({
    contextKey: () => 'project-a',
    discover: () => { calls++; return new Promise(resolve => { release = () => resolve(catalog); }); },
    onChange: state => states.push(state),
  });
  assert.equal(calls, 0);
  assert.equal(model.state.open, false);
  const first = model.open();
  const second = model.open();
  assert.equal(calls, 1);
  assert.equal(first, second);
  assert.equal(model.state.open, true);
  assert.equal(model.state.loading, true);
  release();
  await first;
  assert.equal(model.state.loading, false);
  assert.equal(model.state.prompts.length, 2);
  assert.equal(model.state.activeId, 'one');
  assert.match(model.state.warning, /prompts\/two\.md: note/);
  assert.ok(states.length >= 2);
  await model.open();
  assert.equal(calls, 1, 'open on an already-open context does not reload');
});

test('MagicPromptPickerModel discards stale discovery results after a context switch or close', async () => {
  let context = 'project-a';
  const pending = new Map();
  const calls = [];
  const model = new MagicPromptPickerModel({
    contextKey: () => context,
    discover: () => {
      calls.push(context);
      return new Promise(resolve => pending.set(context, resolve));
    },
  });
  const first = model.open();
  assert.deepEqual(calls, ['project-a']);
  context = 'project-b';
  const second = model.open();
  assert.deepEqual(calls, ['project-a', 'project-b']);
  assert.equal(model.state.prompts.length, 0);
  pending.get('project-a')({
    prompts: [{ id: 'a', title: 'A', commandName: '/a', sourcePath: 'prompts/a.md', sourceKind: 'prompts', content: 'A' }],
    warnings: [],
  });
  await first;
  assert.equal(model.state.prompts.length, 0, 'old project prompts never reach the new context');
  pending.get('project-b')({
    prompts: [{ id: 'b', title: 'B', commandName: '/b', sourcePath: 'prompts/b.md', sourceKind: 'prompts', content: 'B' }],
    warnings: [],
  });
  await second;
  assert.deepEqual(model.state.prompts.map(prompt => prompt.id), ['b']);
  assert.equal(model.state.activeId, 'b');

  context = 'project-c';
  const reload = model.refresh(true);
  assert.deepEqual(calls, ['project-a', 'project-b', 'project-c']);
  assert.deepEqual(model.state.prompts, [], 'switching context clears the previous project immediately');
  model.close();
  pending.get('project-c')({
    prompts: [{ id: 'c', title: 'C', commandName: '/c', sourcePath: 'prompts/c.md', sourceKind: 'prompts', content: 'C' }],
    warnings: [],
  });
  await reload;
  assert.equal(model.state.open, false);
  assert.deepEqual(model.state.prompts, [], 'closed picker ignores the late result');
});

test('MagicPromptPickerModel discards a result when the context key changes before refresh', async () => {
  let context = 'one';
  let release;
  const model = new MagicPromptPickerModel({
    contextKey: () => context,
    discover: () => new Promise(resolve => { release = resolve; }),
  });
  const opening = model.open();
  context = 'two';
  release({
    prompts: [{ id: 'one', title: 'One', commandName: '/one', sourcePath: 'prompts/one.md', sourceKind: 'prompts', content: 'One' }],
    warnings: [],
  });
  await opening;
  assert.deepEqual(model.state.prompts, []);
  assert.equal(model.state.loading, false);
});

test('MagicPromptPickerModel refresh, error state, query and selection', async () => {
  let calls = 0;
  let mode = 'ok';
  const model = new MagicPromptPickerModel({
    contextKey: () => 'ctx',
    discover: async () => {
      calls++;
      if (mode === 'fail') throw new Error('boom');
      return {
        prompts: [
          { id: 'one', title: 'One', commandName: '/one', description: 'First', sourcePath: 'prompts/one.md', sourceKind: 'prompts', content: 'One' },
          { id: 'two', title: 'Two', commandName: '/two', description: 'Second', sourcePath: 'prompts/two.md', sourceKind: 'prompts', content: 'Two' },
        ],
        warnings: [],
      };
    },
  });
  await model.open();
  assert.equal(calls, 1);
  assert.equal(model.state.activeId, 'one');
  model.select('two');
  assert.equal(model.state.activeId, 'two');
  model.select('missing');
  assert.equal(model.state.activeId, 'two');
  model.setQuery('second');
  assert.equal(model.state.query, 'second');
  assert.equal(model.state.activeId, 'two');
  model.setQuery('first');
  assert.equal(model.state.activeId, 'one');
  model.setQuery('nothing');
  assert.equal(model.state.activeId, '');
  model.setQuery('');
  assert.equal(model.state.activeId, 'one');
  await model.refresh();
  assert.equal(calls, 2);
  assert.equal(model.state.prompts.length, 2);
  await model.refresh(true);
  assert.equal(calls, 3);
  mode = 'fail';
  await model.refresh();
  assert.equal(model.state.error, 'boom');
  assert.equal(model.state.loading, false);
  assert.deepEqual(model.state.prompts, []);
});

test('MagicPromptPickerModel works without onChange and keeps error text for non-Error rejections', async () => {
  const model = new MagicPromptPickerModel({
    contextKey: () => 'ctx',
    discover: async () => { throw 'plain failure'; },
  });
  await model.open();
  assert.equal(model.state.error, 'plain failure');
  assert.equal(model.state.loading, false);
});
