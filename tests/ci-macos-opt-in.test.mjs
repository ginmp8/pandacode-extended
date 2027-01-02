import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const ci = readFileSync(new URL('../.github/workflows/ci.yml', import.meta.url), 'utf8');

function job(name) {
  const body = ci.split(`\n  ${name}:\n`)[1];
  assert.ok(body, `Missing workflow job: ${name}`);
  return body.split(/\n  [\w-]+:\s*(?:\n|$)/)[0];
}

// Minimal evaluator for the GitHub Actions expression subset used by the macOS
// predicates: identifiers (`github.event_name`, `inputs.macos`), string and
// boolean literals, `==`, `&&`, `||` and parentheses.
function tokenize(expression) {
  const tokens = [];
  let index = 0;
  while (index < expression.length) {
    const rest = expression.slice(index);
    if (/^\s/.test(rest)) { index += rest.match(/^\s+/)[0].length; continue; }
    if (rest.startsWith('&&') || rest.startsWith('||') || rest.startsWith('==')) {
      tokens.push({ type: 'op', value: rest.slice(0, 2) });
      index += 2;
      continue;
    }
    if (rest[0] === '(' || rest[0] === ')') {
      tokens.push({ type: rest[0] });
      index += 1;
      continue;
    }
    if (rest[0] === "'") {
      const end = rest.indexOf("'", 1);
      assert.notEqual(end, -1, `Unterminated string in expression: ${expression}`);
      tokens.push({ type: 'literal', value: rest.slice(1, end) });
      index += end + 1;
      continue;
    }
    const word = rest.match(/^[A-Za-z_][\w.]*/);
    if (word) {
      const text = word[0];
      index += text.length;
      if (text === 'true' || text === 'false') tokens.push({ type: 'literal', value: text === 'true' });
      else tokens.push({ type: 'ref', path: text.split('.') });
      continue;
    }
    assert.fail(`Unsupported token in expression "${expression}" at offset ${index}`);
  }
  return tokens;
}

function evaluate(raw, context) {
  const expression = raw.trim().replace(/^\$\{\{\s*([\s\S]*?)\s*\}\}$/, '$1');
  const tokens = tokenize(expression);
  let position = 0;
  const peek = () => tokens[position];
  const take = () => tokens[position++];
  function primary() {
    const token = take();
    assert.ok(token, `Unexpected end of expression: ${expression}`);
    if (token.type === '(') {
      const value = parseOr();
      const close = take();
      assert.equal(close?.type, ')', `Missing closing parenthesis in expression: ${expression}`);
      return value;
    }
    if (token.type === 'literal') return token.value;
    if (token.type === 'ref') {
      let value = context;
      for (const key of token.path) value = value == null ? undefined : value[key];
      return value;
    }
    assert.fail(`Unexpected token in expression "${expression}": ${JSON.stringify(token)}`);
  }
  function parseComparison() {
    const left = primary();
    if (peek()?.type === 'op' && peek().value === '==') {
      take();
      return left === primary();
    }
    return left;
  }
  function parseAnd() {
    let value = parseComparison();
    while (peek()?.type === 'op' && peek().value === '&&') {
      take();
      const right = parseComparison();
      value = Boolean(value) && Boolean(right);
    }
    return value;
  }
  function parseOr() {
    let value = parseAnd();
    while (peek()?.type === 'op' && peek().value === '||') {
      take();
      const right = parseAnd();
      value = Boolean(value) || Boolean(right);
    }
    return value;
  }
  const value = parseOr();
  assert.equal(position, tokens.length, `Unconsumed tokens in expression: ${expression}`);
  return Boolean(value);
}

function jobPredicate(name) {
  const predicate = job(name).match(/^    if: (.+)$/m)?.[1];
  assert.ok(predicate, `${name} has an if: predicate`);
  return predicate.trim();
}

function matrixOptInExpression() {
  const producer = job('rust-platforms-matrix');
  const expression = producer.match(/^          MACOS_OPT_IN: \$\{\{ (.+) \}\}$/m)?.[1];
  assert.ok(expression, 'rust-platforms-matrix MACOS_OPT_IN env expression exists');
  return expression.trim();
}

const contexts = [
  {
    name: 'pull_request',
    context: { github: { event_name: 'pull_request', ref: 'refs/heads/feature' }, inputs: {} },
    expected: false,
  },
  {
    name: 'push to base/development',
    context: { github: { event_name: 'push', ref: 'refs/heads/base/development' }, inputs: {} },
    expected: false,
  },
  {
    name: 'push to main',
    context: { github: { event_name: 'push', ref: 'refs/heads/main' }, inputs: {} },
    expected: true,
  },
  {
    name: 'workflow_dispatch with macos=false',
    context: { github: { event_name: 'workflow_dispatch', ref: 'refs/heads/main' }, inputs: { macos: false } },
    expected: false,
  },
  {
    name: 'workflow_dispatch with macos=true on a branch',
    context: { github: { event_name: 'workflow_dispatch', ref: 'refs/heads/feature' }, inputs: { macos: true } },
    expected: true,
  },
];

const expectedRows = [
  { os: 'macos-latest', target: 'darwin-aarch64', transcribe_cmake: '' },
  { os: 'macos-15-intel', target: 'darwin-x86_64', transcribe_cmake: '-DTRANSCRIBE_X86_CONSERVATIVE=ON -DGGML_SSE42=ON -DGGML_AVX=ON -DGGML_F16C=ON' },
  { os: 'windows-2022', target: 'windows-x86_64', transcribe_cmake: '-DTRANSCRIBE_X86_CONSERVATIVE=ON -DGGML_SSE42=ON -DGGML_AVX=ON -DGGML_F16C=ON' },
  { os: 'windows-11-arm', target: 'windows-aarch64', transcribe_cmake: '-DGGML_MACHINE_SUPPORTS_sve=OFF -DGGML_MACHINE_SUPPORTS_sme=OFF' },
  { os: 'ubuntu-24.04-arm', target: 'linux-aarch64', transcribe_cmake: '-DGGML_NATIVE=OFF -DGGML_CPU_ARM_ARCH=armv8-a' },
];

test('workflow_dispatch exposes the macos boolean input and macOS jobs stay wired to it', () => {
  assert.match(ci, /^  workflow_dispatch:\n    inputs:\n      macos:\n        description: .+\n        type: boolean\n        default: false$/m);
  for (const name of ['router', 'computer']) {
    const body = job(name);
    assert.match(body, /^    runs-on: macos-latest$/m);
  }
  const platforms = job('rust-platforms');
  assert.match(platforms, /^    needs: rust-platforms-matrix$/m);
  assert.match(platforms, /^      matrix: \$\{\{ fromJSON\(needs\.rust-platforms-matrix\.outputs\.include\) \}\}$/m);
});

test('real macOS job predicates and matrix opt-in select main push and manual macos=true only', () => {
  const routerPredicate = jobPredicate('router');
  const computerPredicate = jobPredicate('computer');
  const optInExpression = matrixOptInExpression();

  for (const { name, context, expected } of contexts) {
    assert.equal(evaluate(routerPredicate, context), expected, `router predicate for ${name}`);
    assert.equal(evaluate(computerPredicate, context), expected, `computer predicate for ${name}`);
    assert.equal(evaluate(optInExpression, context), expected, `MACOS_OPT_IN expression for ${name}`);
  }
  assert.equal(routerPredicate, computerPredicate, 'router and computer share the macOS predicate');
});

test('evaluated matrix opt-in retains Windows/Linux rows and includes Darwin rows only when true', () => {
  const producer = job('rust-platforms-matrix');
  assert.doesNotMatch(producer, /runs-on: macos/);
  const step = producer.split('\n      - id: matrix\n')[1]?.split(/\n      - /)[0];
  assert.ok(step, 'matrix step exists');
  const script = step.match(/\n        run: \|\n([\s\S]*)$/)?.[1];
  assert.ok(script, 'matrix step has a run script');
  const optInExpression = matrixOptInExpression();
  const run = optIn => {
    const dir = mkdtempSync(join(tmpdir(), 'ci-macos-opt-in-'));
    try {
      const output = join(dir, 'output');
      const result = spawnSync('bash', ['-euo', 'pipefail', '-c', script.replace(/^ {10}/gm, '')], {
        env: { ...process.env, GITHUB_OUTPUT: output, MACOS_OPT_IN: optIn }, encoding: 'utf8',
      });
      assert.equal(result.status, 0, result.stderr);
      const line = readFileSync(output, 'utf8').match(/^include=(.*)$/m)?.[1];
      assert.ok(line, 'matrix output is written');
      return JSON.parse(line).include;
    } finally { rmSync(dir, { recursive: true, force: true }); }
  };

  for (const { name, context, expected } of contexts) {
    const optIn = evaluate(optInExpression, context);
    assert.equal(optIn, expected, `evaluated MACOS_OPT_IN for ${name}`);
    const rows = run(String(optIn));
    const expectedTargets = expected
      ? expectedRows.map(row => row.target)
      : expectedRows.filter(row => !row.target.startsWith('darwin-')).map(row => row.target);
    assert.deepEqual(rows.map(row => row.target), expectedTargets, `matrix rows for ${name}`);
    assert.deepEqual(
      rows.map(({ os, target, transcribe_cmake }) => ({ os, target, transcribe_cmake })),
      expected ? expectedRows : expectedRows.filter(row => !row.target.startsWith('darwin-')),
      `matrix row definitions and transcribe_cmake flags for ${name}`,
    );
    const darwinRows = rows.filter(row => row.target.startsWith('darwin-'));
    assert.equal(darwinRows.length, expected ? 2 : 0, `Darwin row count for ${name}`);
  }
});
