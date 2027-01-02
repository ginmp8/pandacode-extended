/* Deterministic static package checks for comparing two skill revisions before
 * applying an update. This module is self-contained and pure: no module loading,
 * no DOM access, no timers, no randomness and no I/O. */

export const SKILL_VALIDATION_CHECK_SET_VERSION = 1;

export const SKILL_VALIDATION_CHECKS = ['skill-md.present', 'frontmatter.valid', 'frontmatter.identity', 'references.bundled'] as const;

export type SkillValidationCheckId = (typeof SKILL_VALIDATION_CHECKS)[number];

export type SkillRevisionInput = {
  files: readonly string[];
  mainText: string | null;
  available: boolean;
  unavailableReason?: string | null;
};

export type SkillValidationFinding = {
  check: SkillValidationCheckId;
  file: string;
  line: number | null;
  message: string;
  key: string;
};

export type SkillValidationCheckResult = {
  check: SkillValidationCheckId;
  status: 'passed' | 'flagged' | 'not-evaluated';
  findings: SkillValidationFinding[];
  reason: string | null;
};

export type SkillRevisionEvaluation = {
  available: boolean;
  reason: string | null;
  checks: SkillValidationCheckResult[];
};

export type SkillValidationGroup = {
  check: SkillValidationCheckId;
  findings: SkillValidationFinding[];
};

export type SkillValidationNotEvaluated = {
  check: SkillValidationCheckId;
  revisions: ('installed' | 'candidate')[];
  reason: string;
};

export type SkillUpdateComparison = {
  checkSetVersion: number;
  installedAvailable: boolean;
  installedAvailableReason: string | null;
  candidateAvailable: boolean;
  candidateAvailableReason: string | null;
  new: SkillValidationGroup[];
  resolved: SkillValidationGroup[];
  unchanged: SkillValidationGroup[];
  notEvaluated: SkillValidationNotEvaluated[];
};

export type SkillUpdatePreview = {
  skillId: string;
  installed: { commit: string | null; sha256: string | null };
  candidate: { commit: string };
  comparison: SkillUpdateComparison;
};

type DraftFinding = {
  code: string;
  detail: string;
  message: string;
  line: number | null;
  file?: string;
};

type ParsedFrontmatter = {
  findings: DraftFinding[];
  valid: boolean;
  name: string | null;
  nameLine: number | null;
  bodyStartIndex: number;
};

const SKILL_FILE = 'SKILL.md';
const DEFAULT_UNAVAILABLE_REASON = 'This revision is unavailable.';
const CHECK_LABELS: Record<SkillValidationCheckId, string> = {
  'skill-md.present': 'SKILL.md present',
  'frontmatter.valid': 'Frontmatter valid',
  'frontmatter.identity': 'Skill identity',
  'references.bundled': 'Bundled references',
};
const SCOPE_NOTE = 'These are static package checks, not proof of compatibility or agent behavior. Previewing installs nothing, activates nothing, runs no package code, and uploads no content.';

const compareText = (left: string, right: string): number => (left < right ? -1 : left > right ? 1 : 0);

const findingKey = (check: SkillValidationCheckId, code: string, detail: string): string =>
  detail ? `${check}|${code}|${detail}` : `${check}|${code}`;

const toFinding = (check: SkillValidationCheckId, draft: DraftFinding): SkillValidationFinding => ({
  check,
  file: draft.file ?? SKILL_FILE,
  line: draft.line,
  message: draft.message,
  key: findingKey(check, draft.code, draft.detail),
});

function compareFindings(left: SkillValidationFinding, right: SkillValidationFinding): number {
  const byFile = compareText(left.file, right.file);
  if (byFile !== 0) return byFile;
  if (left.line === null && right.line !== null) return 1;
  if (left.line !== null && right.line === null) return -1;
  if (left.line !== null && right.line !== null && left.line !== right.line) return left.line - right.line;
  return compareText(left.key, right.key);
}

function normalizeFindings(check: SkillValidationCheckId, drafts: DraftFinding[]): SkillValidationFinding[] {
  const byKey = new Map<string, SkillValidationFinding>();
  for (const draft of drafts) {
    const finding = toFinding(check, draft);
    if (!byKey.has(finding.key)) byKey.set(finding.key, finding);
  }
  return [...byKey.values()].sort(compareFindings);
}

function unavailableReasonText(reason?: string | null): string {
  const text = typeof reason === 'string' ? reason.trim() : '';
  return text || DEFAULT_UNAVAILABLE_REASON;
}

function scanUnbalanced(value: string): string | null {
  let double = false;
  let single = false;
  const stack: string[] = [];
  for (let index = 0; index < value.length; index++) {
    const char = value[index];
    if (double) {
      if (char === '\\') {
        index++;
        continue;
      }
      if (char === '"') double = false;
      continue;
    }
    if (single) {
      if (char === "'") {
        if (value[index + 1] === "'") {
          index++;
          continue;
        }
        single = false;
      }
      continue;
    }
    if (char === '"') {
      double = true;
      continue;
    }
    if (char === "'") {
      single = true;
      continue;
    }
    if (char === '[' || char === '{') {
      stack.push(char);
      continue;
    }
    if (char === ']' || char === '}') {
      const open = char === ']' ? '[' : '{';
      if (!stack.length || stack[stack.length - 1] !== open) return 'unbalanced brackets or braces';
      stack.pop();
    }
  }
  if (double || single) return 'unbalanced quotes';
  if (stack.length) return 'unbalanced brackets or braces';
  return null;
}

function malformedValueIssue(value: string): string | null {
  if (value.startsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(value);
      if (typeof parsed !== 'string') return 'value must be a quoted string';
      return null;
    } catch {
      return 'unterminated or malformed double-quoted value';
    }
  }
  if (value.startsWith("'")) {
    if (value.length < 2 || !value.endsWith("'")) return 'unterminated single-quoted value';
    return scanUnbalanced(value);
  }
  return scanUnbalanced(value);
}

function decodedValue(value: string): string {
  if (value.startsWith('"')) {
    try {
      const parsed: unknown = JSON.parse(value);
      if (typeof parsed === 'string') return parsed;
    } catch {
      return value;
    }
    return value;
  }
  if (value.startsWith("'") && value.length >= 2 && value.endsWith("'")) {
    return value.slice(1, -1).replace(/''/g, "'");
  }
  return value;
}

function parseFrontmatter(text: string): ParsedFrontmatter {
  const normalized = text.replace(/\r\n/g, '\n');
  const lines = normalized.split('\n');
  const drafts: DraftFinding[] = [];
  const push = (code: string, detail: string, message: string, line: number | null): void => {
    drafts.push({ code, detail, message, line });
  };
  if (!normalized.startsWith('---\n')) {
    push('missing-opening-delimiter', '', 'SKILL.md must start with a "---" frontmatter delimiter.', 1);
    return { findings: drafts, valid: false, name: null, nameLine: null, bodyStartIndex: 0 };
  }
  let closing = -1;
  for (let index = 1; index < lines.length; index++) {
    if (lines[index] === '---') {
      closing = index;
      break;
    }
  }
  if (closing < 0) {
    push('missing-closing-delimiter', '', 'Frontmatter is missing a closing "---" delimiter.', null);
    return { findings: drafts, valid: false, name: null, nameLine: null, bodyStartIndex: 1 };
  }
  const fields = new Map<string, { line: number; effective: string }>();
  const seen = new Set<string>();
  for (let index = 1; index < closing; index++) {
    const raw = lines[index];
    const line = index + 1;
    if (/^[ \t]*\t/.test(raw)) {
      push('tab-indentation', '', 'Frontmatter must not use tab indentation.', line);
    }
    if (raw.trim() === '') continue;
    if (/^[ \t]/.test(raw)) continue;
    const match = raw.match(/^([A-Za-z0-9_-]+):(?:[ ](.*))?$/);
    if (!match) {
      push('malformed-line', '', 'Frontmatter contains a line that is not a "key: value" entry.', line);
      continue;
    }
    const key = match[1];
    const value = (match[2] ?? '').trim();
    if (key === 'name' || key === 'description') {
      if (seen.has(key)) {
        push(`duplicate-${key}`, '', `Frontmatter defines "${key}" more than once.`, line);
      } else {
        seen.add(key);
      }
    }
    const isBlock = /^[|>][+-]?$/.test(value);
    if (!isBlock) {
      const issue = malformedValueIssue(value);
      if (issue) push(`malformed-${key}`, raw.trim(), `Frontmatter "${key}" value is malformed: ${issue}.`, line);
    }
    let effective: string;
    if (isBlock) {
      const collected: string[] = [];
      let next = index + 1;
      while (next < closing) {
        const candidate = lines[next];
        if (candidate.trim() === '') {
          next++;
          continue;
        }
        if (/^[ ]/.test(candidate)) {
          collected.push(candidate.trim());
          next++;
          continue;
        }
        break;
      }
      effective = collected.join('\n');
    } else {
      effective = decodedValue(value);
    }
    if ((key === 'name' || key === 'description') && !fields.has(key)) {
      fields.set(key, { line, effective });
    }
  }
  for (const key of ['name', 'description'] as const) {
    const field = fields.get(key);
    if (!field) {
      push(`missing-${key}`, '', `Frontmatter is missing a non-empty "${key}" value.`, null);
    } else if (!field.effective.trim()) {
      push(`missing-${key}`, '', `Frontmatter is missing a non-empty "${key}" value.`, field.line);
    }
  }
  const nameField = fields.get('name');
  return {
    findings: drafts,
    valid: drafts.length === 0,
    name: nameField ? nameField.effective.trim() : null,
    nameLine: nameField ? nameField.line : null,
    bodyStartIndex: closing + 1,
  };
}

function referenceFindings(mainText: string, files: readonly string[], bodyStartIndex: number): DraftFinding[] {
  const normalized = mainText.replace(/\r\n/g, '\n');
  const lines = normalized.split('\n');
  const bundled = new Set(files);
  const drafts: DraftFinding[] = [];
  const pattern = /!?\[[^\]]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g;
  for (let index = Math.max(0, bodyStartIndex); index < lines.length; index++) {
    const line = lines[index];
    for (const match of line.matchAll(pattern)) {
      const target = match[1];
      if (target.startsWith('#') || target.startsWith('/')) continue;
      if (target.includes('{{') || target.includes('<%')) continue;
      if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(target)) continue;
      const withoutFragment = target.split(/[?#]/)[0];
      if (!withoutFragment) continue;
      const segments = withoutFragment.split('/');
      const stack: string[] = [];
      let escaped = false;
      for (const segment of segments) {
        if (!segment || segment === '.') continue;
        if (segment === '..') {
          if (!stack.length) {
            escaped = true;
            break;
          }
          stack.pop();
          continue;
        }
        stack.push(segment);
      }
      const lineNumber = index + 1;
      if (escaped) {
        drafts.push({
          code: 'escape',
          detail: target,
          message: 'Reference escapes the package root.',
          line: lineNumber,
        });
        continue;
      }
      const path = stack.join('/');
      if (!path) continue;
      if (!bundled.has(path)) {
        drafts.push({
          code: 'missing',
          detail: path,
          message: `Referenced bundled file "${path}" is missing from the package.`,
          line: lineNumber,
        });
      }
    }
  }
  return drafts;
}

const skillSlug = (name: string): string =>
  name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 64).replace(/-+$/, '');

export function evaluateSkillRevision(input: SkillRevisionInput, expectedId: string): SkillRevisionEvaluation {
  if (!input.available) {
    const reason = unavailableReasonText(input.unavailableReason);
    return {
      available: false,
      reason,
      checks: SKILL_VALIDATION_CHECKS.map(check => ({ check, status: 'not-evaluated' as const, findings: [], reason })),
    };
  }
  if (!input.files.includes(SKILL_FILE)) {
    const missing = toFinding('skill-md.present', {
      code: 'missing',
      detail: SKILL_FILE,
      message: 'SKILL.md is missing from the package.',
      line: null,
    });
    const reason = 'SKILL.md is missing from this revision.';
    const checks: SkillValidationCheckResult[] = [
      { check: 'skill-md.present', status: 'flagged', findings: [missing], reason: null },
      ...SKILL_VALIDATION_CHECKS.slice(1).map(check => ({ check, status: 'not-evaluated' as const, findings: [], reason })),
    ];
    return { available: true, reason: null, checks };
  }
  if (typeof input.mainText !== 'string') {
    const reason = 'SKILL.md text is not available in this revision.';
    return {
      available: true,
      reason: null,
      checks: SKILL_VALIDATION_CHECKS.map(check => ({ check, status: 'not-evaluated' as const, findings: [], reason })),
    };
  }
  const text = input.mainText;
  const parsed = parseFrontmatter(text);
  const present: SkillValidationCheckResult = { check: 'skill-md.present', status: 'passed', findings: [], reason: null };
  const validFindings = normalizeFindings('frontmatter.valid', parsed.findings);
  const valid: SkillValidationCheckResult = {
    check: 'frontmatter.valid',
    status: validFindings.length ? 'flagged' : 'passed',
    findings: validFindings,
    reason: null,
  };
  let identity: SkillValidationCheckResult;
  if (!parsed.valid) {
    identity = {
      check: 'frontmatter.identity',
      status: 'not-evaluated',
      findings: [],
      reason: 'Frontmatter metadata is invalid; identity was not evaluated.',
    };
  } else {
    const slug = skillSlug(parsed.name ?? '');
    if (slug === expectedId) {
      identity = { check: 'frontmatter.identity', status: 'passed', findings: [], reason: null };
    } else {
      const finding = toFinding('frontmatter.identity', {
        code: 'name-changed',
        detail: slug,
        message: `Frontmatter name changes the skill identity to "${slug}" instead of "${expectedId}".`,
        line: parsed.nameLine,
      });
      identity = { check: 'frontmatter.identity', status: 'flagged', findings: [finding], reason: null };
    }
  }
  const referenceList = normalizeFindings('references.bundled', referenceFindings(text, input.files, parsed.bodyStartIndex));
  const references: SkillValidationCheckResult = {
    check: 'references.bundled',
    status: referenceList.length ? 'flagged' : 'passed',
    findings: referenceList,
    reason: null,
  };
  return { available: true, reason: null, checks: [present, valid, identity, references] };
}

function combineReasons(revisions: ('installed' | 'candidate')[], reasons: string[]): string {
  const normalized = reasons.map(reason => unavailableReasonText(reason));
  if (normalized.length === 1) return normalized[0];
  const distinct = [...new Set(normalized)];
  if (distinct.length === 1) return distinct[0];
  return revisions
    .map((revision, index) => `${revision === 'installed' ? 'Installed' : 'Candidate'}: ${normalized[index]}`)
    .join(' ');
}

export function compareSkillRevisions(
  installed: SkillRevisionInput,
  candidate: SkillRevisionInput,
  expectedId: string,
): SkillUpdateComparison {
  const installedEvaluation = evaluateSkillRevision(installed, expectedId);
  const candidateEvaluation = evaluateSkillRevision(candidate, expectedId);
  const base = {
    checkSetVersion: SKILL_VALIDATION_CHECK_SET_VERSION,
    installedAvailable: installedEvaluation.available,
    installedAvailableReason: installedEvaluation.reason,
    candidateAvailable: candidateEvaluation.available,
    candidateAvailableReason: candidateEvaluation.reason,
  };
  if (!installedEvaluation.available || !candidateEvaluation.available) {
    const revisions: ('installed' | 'candidate')[] = [];
    const reasons: string[] = [];
    if (!installedEvaluation.available) {
      revisions.push('installed');
      reasons.push(installedEvaluation.reason ?? DEFAULT_UNAVAILABLE_REASON);
    }
    if (!candidateEvaluation.available) {
      revisions.push('candidate');
      reasons.push(candidateEvaluation.reason ?? DEFAULT_UNAVAILABLE_REASON);
    }
    const reason = combineReasons(revisions, reasons);
    return {
      ...base,
      new: [],
      resolved: [],
      unchanged: [],
      notEvaluated: SKILL_VALIDATION_CHECKS.map(check => ({ check, revisions: [...revisions], reason })),
    };
  }
  const newGroups: SkillValidationGroup[] = [];
  const resolvedGroups: SkillValidationGroup[] = [];
  const unchangedGroups: SkillValidationGroup[] = [];
  const notEvaluated: SkillValidationNotEvaluated[] = [];
  for (const check of SKILL_VALIDATION_CHECKS) {
    const installedResult = installedEvaluation.checks.find(result => result.check === check)!;
    const candidateResult = candidateEvaluation.checks.find(result => result.check === check)!;
    if (installedResult.status === 'not-evaluated' || candidateResult.status === 'not-evaluated') {
      const revisions: ('installed' | 'candidate')[] = [];
      const reasons: string[] = [];
      if (installedResult.status === 'not-evaluated') {
        revisions.push('installed');
        reasons.push(installedResult.reason ?? DEFAULT_UNAVAILABLE_REASON);
      }
      if (candidateResult.status === 'not-evaluated') {
        revisions.push('candidate');
        reasons.push(candidateResult.reason ?? DEFAULT_UNAVAILABLE_REASON);
      }
      notEvaluated.push({ check, revisions, reason: combineReasons(revisions, reasons) });
      continue;
    }
    const installedByKey = new Map(installedResult.findings.map(finding => [finding.key, finding]));
    const candidateByKey = new Map(candidateResult.findings.map(finding => [finding.key, finding]));
    const added: SkillValidationFinding[] = [];
    const removed: SkillValidationFinding[] = [];
    const kept: SkillValidationFinding[] = [];
    for (const [key, finding] of candidateByKey) {
      if (installedByKey.has(key)) kept.push(finding);
      else added.push(finding);
    }
    for (const [key, finding] of installedByKey) {
      if (!candidateByKey.has(key)) removed.push(finding);
    }
    const sortFindings = (findings: SkillValidationFinding[]): SkillValidationFinding[] => [...findings].sort(compareFindings);
    if (added.length) newGroups.push({ check, findings: sortFindings(added) });
    if (removed.length) resolvedGroups.push({ check, findings: sortFindings(removed) });
    if (kept.length) unchangedGroups.push({ check, findings: sortFindings(kept) });
  }
  return {
    ...base,
    new: newGroups,
    resolved: resolvedGroups,
    unchanged: unchangedGroups,
    notEvaluated,
  };
}

export function previewStillCurrent(
  preview: SkillUpdatePreview,
  currentInstalled: { commit: string | null; sha256: string | null } | null,
  candidateCommit: string | null,
): boolean {
  if (!currentInstalled) return false;
  if (currentInstalled.commit !== preview.installed.commit) return false;
  if (currentInstalled.sha256 !== preview.installed.sha256) return false;
  if (typeof candidateCommit !== 'string' || candidateCommit.length === 0) return false;
  return candidateCommit === preview.candidate.commit;
}

export function checkLabel(check: SkillValidationCheckId): string {
  return CHECK_LABELS[check];
}

export function validationScopeNote(): string {
  return SCOPE_NOTE;
}
