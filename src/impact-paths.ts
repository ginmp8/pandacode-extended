/** Static ES-module impact paths over one local working-tree snapshot.
 *  DOM-free: the collector only talks to the injected reader and never leaves the workspace root. */

export type ChangedStatus = 'added' | 'modified' | 'deleted' | 'renamed' | 'copied' | 'untracked' | 'conflict';

export interface ImpactAnchor { path: string; line: number; text: string }
export interface ImpactChain {
  changed: string;
  status: ChangedStatus;
  origPath?: string | null;
  importer: ImpactAnchor;
  endpoint?: ImpactAnchor & { kind: 'test' | 'entrypoint' };
  verified: true;
}
export interface ImpactUnresolved {
  from: string;
  specifier: string;
  line: number;
  text: string;
  kind: 'dynamic-import' | 'dynamic-expression' | 'missing' | 'deleted' | 'renamed' | 'outside-scope';
  detail: string;
}
export interface ImpactChangedSummary {
  path: string;
  status: ChangedStatus;
  origPath?: string | null;
  verifiedPaths: number;
}
export interface ImpactResult {
  schema: 1;
  source: 'local-working-tree';
  label: string;
  candidate?: string;
  snapshotDigest: string;
  evidenceId: string;
  changed: ImpactChangedSummary[];
  paths: ImpactChain[];
  unresolved: ImpactUnresolved[];
  skipped: { reason: string; count: number; paths?: string[] }[];
  filesScanned: number;
  bytesRead: number;
  truncated: boolean;
}
export interface ImpactReader {
  list(path: string): Promise<{ path: string; isDir: boolean }[]>;
  read(path: string): Promise<string>;
}
export interface ImpactLimits { maxFiles?: number; maxFileBytes?: number; maxTotalBytes?: number; maxResults?: number }
export interface ImpactOptions { candidate?: string; limits?: ImpactLimits }

type ImportKind = 'static' | 're-export' | 'dynamic-import' | 'dynamic-expression';
interface ParsedImport { specifier: string; line: number; kind: ImportKind }

interface Token { kind: 'id' | 'punct' | 'string'; value: string; line: number }

const ESCAPES: Record<string, string> = { n: '\n', r: '\r', t: '\t', '\\': '\\', "'": "'", '"': '"', '`': '`' };

function tokenize(source: string): Token[] {
  const tokens: Token[] = [];
  const n = source.length;
  let i = 0;
  let line = 1;

  function skipLineComment(): void {
    while (i < n && source[i] !== '\n') i++;
  }
  function skipBlockComment(): void {
    i += 2;
    while (i < n) {
      if (source[i] === '\n') { line++; i++; }
      else if (source[i] === '*' && source[i + 1] === '/') { i += 2; return; }
      else i++;
    }
  }
  function readString(quote: string, startLine: number): Token {
    i++;
    let value = '';
    while (i < n) {
      const c = source[i];
      if (c === '\\') {
        const next = source[i + 1];
        if (next === '\n') { line++; i += 2; continue; }
        if (next === '\r' && source[i + 2] === '\n') { line++; i += 3; continue; }
        if (next !== undefined) {
          value += ESCAPES[next] ?? next;
          i += 2;
          continue;
        }
        i++;
        continue;
      }
      if (c === quote) { i++; break; }
      if (c === '\n') line++;
      value += c;
      i++;
    }
    return { kind: 'string', value, line: startLine };
  }
  function skipTemplate(): void {
    i++;
    while (i < n) {
      const c = source[i];
      if (c === '\\') {
        if (source[i + 1] === '\n') line++;
        i += 2;
        continue;
      }
      if (c === '`') { i++; return; }
      if (c === '$' && source[i + 1] === '{') {
        i += 2;
        skipBraceExpression();
        continue;
      }
      if (c === '\n') line++;
      i++;
    }
  }
  function skipBraceExpression(): void {
    let depth = 1;
    while (i < n && depth > 0) {
      const c = source[i];
      if (c === '\n') { line++; i++; continue; }
      if (c === '/' && source[i + 1] === '/') { skipLineComment(); continue; }
      if (c === '/' && source[i + 1] === '*') { skipBlockComment(); continue; }
      if (c === "'" || c === '"') { readString(c, line); continue; }
      if (c === '`') { skipTemplate(); continue; }
      if (c === '{') { depth++; i++; continue; }
      if (c === '}') { depth--; i++; continue; }
      i++;
    }
  }

  while (i < n) {
    const c = source[i];
    if (c === '\n') { line++; i++; continue; }
    if (c === ' ' || c === '\t' || c === '\r' || c === '\f' || c === '\v') { i++; continue; }
    if (c === '/' && source[i + 1] === '/') { skipLineComment(); continue; }
    if (c === '/' && source[i + 1] === '*') { skipBlockComment(); continue; }
    if (c === "'" || c === '"') { tokens.push(readString(c, line)); continue; }
    if (c === '`') { skipTemplate(); continue; }
    if (/[A-Za-z_$]/.test(c)) {
      const start = i;
      const startLine = line;
      i++;
      while (i < n && /[A-Za-z0-9_$]/.test(source[i])) i++;
      tokens.push({ kind: 'id', value: source.slice(start, i), line: startLine });
      continue;
    }
    if (/[0-9]/.test(c)) {
      i++;
      while (i < n && /[A-Za-z0-9_.]/.test(source[i])) i++;
      continue;
    }
    if (c === '/') {
      const prev = tokens[tokens.length - 1];
      const regexAllowed = !prev
        || (prev.kind === 'punct' && !/[\])]/.test(prev.value))
        || (prev.kind === 'id' && /^(?:return|case|throw|else|do|in|of|typeof|instanceof|void|delete|yield|await)$/.test(prev.value));
      if (regexAllowed) {
        i++;
        let inClass = false;
        while (i < n) {
          const ch = source[i];
          if (ch === '\\') { i += 2; continue; }
          if (ch === '\n') break;
          if (ch === '[') inClass = true;
          else if (ch === ']') inClass = false;
          else if (ch === '/' && !inClass) { i++; break; }
          i++;
        }
        while (i < n && /[A-Za-z]/.test(source[i])) i++;
        continue;
      }
    }
    tokens.push({ kind: 'punct', value: c, line });
    i++;
  }
  return tokens;
}

const isRelativeOrAbsolute = (specifier: string): boolean => specifier.startsWith('.') || specifier.startsWith('/');
const isPunct = (token: Token | undefined, value: string): boolean => token?.kind === 'punct' && token.value === value;
const isId = (token: Token | undefined, value: string): boolean => token?.kind === 'id' && token.value === value;

/** Comment- and string-aware scan of one ES module. Bare package specifiers are ignored; the collector only
 *  resolves relative or absolute specifiers (absolute ones are rejected as outside scope). */
export function parseModuleImports(source: string, path: string): ParsedImport[] {
  void path;
  const tokens = tokenize(source);
  const out: ParsedImport[] = [];
  for (let idx = 0; idx < tokens.length; idx++) {
    const tok = tokens[idx];
    if (tok.kind !== 'id' || (tok.value !== 'import' && tok.value !== 'export')) continue;
    if (idx > 0 && isPunct(tokens[idx - 1], '.')) continue;
    if (tok.value === 'import') {
      const next = tokens[idx + 1];
      if (isPunct(next, '.')) continue; // import.meta
      if (isPunct(next, '(')) {
        const arg = tokens[idx + 2];
        const after = tokens[idx + 3];
        const literal = arg?.kind === 'string' && (isPunct(after, ')') || (isPunct(after, ',') && isPunct(tokens[idx + 4], ')')));
        if (literal && arg?.kind === 'string') {
          if (isRelativeOrAbsolute(arg.value)) out.push({ specifier: arg.value, line: tok.line, kind: 'dynamic-import' });
        } else {
          out.push({ specifier: '<dynamic>', line: tok.line, kind: 'dynamic-expression' });
        }
        continue;
      }
      if (next?.kind === 'string') {
        if (isRelativeOrAbsolute(next.value)) out.push({ specifier: next.value, line: tok.line, kind: 'static' });
        continue;
      }
      let j = idx + 1;
      let depth = 0;
      while (j < tokens.length) {
        const t = tokens[j];
        if (isPunct(t, '{')) depth++;
        else if (isPunct(t, '}')) depth = Math.max(0, depth - 1);
        if (depth === 0 && isId(t, 'from') && tokens[j + 1]?.kind === 'string') {
          const spec = tokens[j + 1] as Token & { kind: 'string' };
          if (isRelativeOrAbsolute(spec.value)) out.push({ specifier: spec.value, line: tok.line, kind: 'static' });
          break;
        }
        if (isPunct(t, ';') || isPunct(t, '(')) break;
        if (j > idx + 1 && t.kind === 'id' && (t.value === 'import' || t.value === 'export')) break;
        j++;
      }
      continue;
    }
    // export ... from '...'
    const next = tokens[idx + 1];
    const startsClause = isPunct(next, '*') || isPunct(next, '{')
      || (isId(next, 'type') && (isPunct(tokens[idx + 2], '{') || isPunct(tokens[idx + 2], '*')));
    if (!startsClause) continue;
    let j = idx + 1;
    let depth = 0;
    while (j < tokens.length) {
      const t = tokens[j];
      if (isPunct(t, '{')) depth++;
      else if (isPunct(t, '}')) depth = Math.max(0, depth - 1);
      if (depth === 0 && isId(t, 'from') && tokens[j + 1]?.kind === 'string') {
        const spec = tokens[j + 1] as Token & { kind: 'string' };
        if (isRelativeOrAbsolute(spec.value)) out.push({ specifier: spec.value, line: tok.line, kind: 're-export' });
        break;
      }
      if (isPunct(t, ';')) break;
      if (j > idx + 1 && t.kind === 'id' && (t.value === 'import' || t.value === 'export')) break;
      j++;
    }
  }
  return out;
}

const SKIP_DIRS = new Set(['.git', 'node_modules', 'dist', 'build', 'coverage', 'target', 'vendor', '.next', '.turbo', 'out']);
const SCRIPT_RE = /\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;
const CHANGED_STATUSES: readonly ChangedStatus[] = ['added', 'modified', 'deleted', 'renamed', 'copied', 'untracked', 'conflict'];
const pathCompare = (a: string, b: string): number => a < b ? -1 : a > b ? 1 : 0;

/** Workspace-relative path without absolute markers, backslashes, drive letters or `..` segments. */
function safeRelative(path: string, allowRoot: boolean): string | null {
  if (typeof path !== 'string') return null;
  if (path === '') return allowRoot ? '' : null;
  if (path.includes('\0') || path.includes('\\')) return null;
  if (path.startsWith('/') || /^[A-Za-z]:/.test(path)) return null;
  const parts: string[] = [];
  for (const part of path.split('/')) {
    if (!part || part === '.') continue;
    if (part === '..') return null;
    parts.push(part);
  }
  if (!parts.length) return allowRoot ? '' : null;
  return parts.join('/');
}

function letterStatus(letter: string): ChangedStatus | null {
  switch (letter) {
    case 'D': return 'deleted';
    case 'R': return 'renamed';
    case 'C': return 'copied';
    case 'A': return 'added';
    case '?': return 'untracked';
    case 'U': return 'conflict';
    default: return null;
  }
}

function classifyChanged(input: { index?: string; working?: string; status?: string }): ChangedStatus {
  const explicit = input.status?.trim();
  if (explicit) {
    const lower = explicit.toLowerCase() as ChangedStatus;
    if (CHANGED_STATUSES.includes(lower)) return lower;
    const mapped = letterStatus(explicit.toUpperCase());
    if (mapped) return mapped;
  }
  const letters = `${input.index ?? ''}${input.working ?? ''}`;
  for (const letter of ['D', 'R', 'C', 'A', 'U', '?']) {
    if (letters.includes(letter)) return letterStatus(letter)!;
  }
  return 'modified';
}

function resolveSpecifier(fromPath: string, specifier: string): { kind: 'relative'; path: string } | { kind: 'outside'; detail: string } {
  if (specifier.startsWith('/') || /^[A-Za-z]:/.test(specifier) || specifier.startsWith('\\')) {
    return { kind: 'outside', detail: 'Absolute import is outside the workspace' };
  }
  if (specifier.includes('\\')) return { kind: 'outside', detail: 'Import escapes the workspace root' };
  const slash = fromPath.lastIndexOf('/');
  const stack = slash >= 0 ? fromPath.slice(0, slash).split('/').filter(Boolean) : [];
  for (const part of specifier.split('/')) {
    if (!part || part === '.') continue;
    if (part === '..') {
      if (!stack.length) return { kind: 'outside', detail: 'Import escapes the workspace root' };
      stack.pop();
      continue;
    }
    stack.push(part);
  }
  if (!stack.length) return { kind: 'outside', detail: 'Import does not name a file inside the workspace' };
  return { kind: 'relative', path: stack.join('/') };
}

function hasExtension(path: string): boolean {
  const base = path.slice(path.lastIndexOf('/') + 1);
  const dot = base.lastIndexOf('.');
  return dot > 0;
}

function resolutionCandidates(path: string): string[] {
  const out = [path];
  const base = path.slice(path.lastIndexOf('/') + 1);
  const extMatch = /\.(js|jsx|mjs|cjs)$/.exec(base);
  if (extMatch) {
    const stem = path.slice(0, path.length - extMatch[0].length);
    for (const ext of ['.ts', '.tsx', '.mts', '.cts']) out.push(stem + ext);
  }
  if (!hasExtension(path)) {
    for (const ext of ['.ts', '.tsx', '.js', '.jsx', '.mjs', '.cjs', '.mts', '.cts']) out.push(path + ext);
    for (const index of ['index.ts', 'index.tsx', 'index.js', 'index.jsx', 'index.mjs']) out.push(`${path}/${index}`);
  }
  return out;
}

function lineText(lines: string[], line: number): string {
  if (line < 1 || line > lines.length) return '';
  return lines[line - 1].trimEnd();
}

function isTestFile(path: string): boolean {
  const base = path.slice(path.lastIndexOf('/') + 1);
  if (/\.(?:test|spec)\.[^/]+$/.test(base)) return true;
  return path.split('/').slice(0, -1).some(segment => segment === 'test' || segment === 'tests' || segment === '__tests__');
}

function isEntrypoint(path: string): boolean {
  const base = path.slice(path.lastIndexOf('/') + 1);
  if (!path.includes('/') && /^(?:main|index)\.[^/]+$/.test(base)) return true;
  if (/^src\/(?:main|index|app)\.[^/]+$/.test(path)) return true;
  if (path.startsWith('src/') && /^(?:main|index)\.[^/]+$/.test(base)) return true;
  return false;
}

function endpointKind(path: string): 'test' | 'entrypoint' | undefined {
  if (isTestFile(path)) return 'test';
  if (isEntrypoint(path)) return 'entrypoint';
  return undefined;
}

function limitValue(value: number | undefined, fallback: number): number {
  if (value === undefined) return fallback;
  if (!Number.isFinite(value)) return fallback;
  return Math.max(0, Math.floor(value));
}

async function sha256Hex(text: string): Promise<string> {
  const bytes = new TextEncoder().encode(text);
  const digest = await globalThis.crypto.subtle.digest('SHA-256', bytes);
  return [...new Uint8Array(digest)].map(byte => byte.toString(16).padStart(2, '0')).join('');
}

type ResolveOutcome =
  | { kind: 'resolved'; path: string }
  | { kind: 'renamed'; path: string; newPath: string }
  | { kind: 'deleted'; path: string }
  | { kind: 'missing-changed'; path: string }
  | { kind: 'missing'; path: string };

interface ChangedEntry {
  path: string;
  status: ChangedStatus;
  origPath?: string;
  origNormalized?: string;
}

/** Collect direct and test/entrypoint impact paths for changed files from one authorized snapshot. */
export async function collectImpactPaths(
  changed: { path: string; index?: string; working?: string; status?: string; origPath?: string | null }[],
  reader: ImpactReader,
  options?: ImpactOptions,
): Promise<ImpactResult> {
  const limits = {
    maxFiles: limitValue(options?.limits?.maxFiles, 800),
    maxFileBytes: limitValue(options?.limits?.maxFileBytes, 160_000),
    maxTotalBytes: limitValue(options?.limits?.maxTotalBytes, 2_000_000),
    maxResults: limitValue(options?.limits?.maxResults, 200),
  };
  const skipped: { reason: string; count: number; paths?: string[] }[] = [];
  const addSkipped = (reason: string, count: number, paths?: string[]): void => {
    if (count <= 0 && !paths?.length) return;
    let item = skipped.find(entry => entry.reason === reason);
    if (!item) { item = { reason, count: 0 }; skipped.push(item); }
    item.count += count;
    if (paths?.length) {
      item.paths ??= [];
      for (const path of paths) {
        if (item.paths.length >= 50) break;
        item.paths.push(path);
      }
    }
  };
  let truncated = false;

  // Normalize the changed set first so deleted files are never read while scanning.
  const changedByPath = new Map<string, ChangedEntry>();
  for (const input of changed) {
    const clean = safeRelative(input.path, false);
    if (!clean) { addSkipped('outside-scope', 1, [String(input.path)]); continue; }
    if (changedByPath.has(clean)) continue;
    const status = classifyChanged(input);
    const rawOrig = input.origPath;
    const origPath = rawOrig === undefined || rawOrig === null ? undefined : rawOrig;
    const origNormalized = origPath !== undefined ? safeRelative(origPath, false) ?? undefined : undefined;
    if (origPath !== undefined && origNormalized === undefined) addSkipped('outside-scope', 1, [origPath]);
    changedByPath.set(clean, { path: clean, status, ...(origPath !== undefined ? { origPath } : {}), ...(origNormalized !== undefined ? { origNormalized } : {}) });
  }
  const changedEntries = [...changedByPath.values()].sort((a, b) => pathCompare(a.path, b.path));
  const deletedPaths = new Set(changedEntries.filter(entry => entry.status === 'deleted').map(entry => entry.path));
  const renamedOrigins = new Map<string, string>();
  for (const entry of changedEntries) {
    if (entry.status === 'renamed' && entry.origNormalized) renamedOrigins.set(entry.origNormalized, entry.path);
  }

  // Recursively list the workspace through the injected reader, rejecting paths outside the root.
  const allFiles = new Set<string>();
  const scriptCandidates = new Set<string>();
  const queue: string[] = [''];
  const listedDirs = new Set<string>(['']);
  const maxDirs = Math.max(64, limits.maxFiles * 4);
  let dirCount = 0;
  let dirLimitHit = false;
  while (queue.length) {
    const dir = queue.shift()!;
    if (dirCount >= maxDirs) { dirLimitHit = true; break; }
    dirCount++;
    let entries: { path: string; isDir: boolean }[];
    try {
      const listed = await reader.list(dir);
      entries = Array.isArray(listed) ? listed : [];
    } catch {
      addSkipped('list-error', 1, dir ? [dir] : undefined);
      continue;
    }
    const sorted = [...entries].sort((a, b) => pathCompare(String(a?.path ?? ''), String(b?.path ?? '')));
    for (const entry of sorted) {
      if (!entry || typeof entry.path !== 'string') { addSkipped('outside-scope', 1); continue; }
      const clean = safeRelative(entry.path, false);
      if (!clean) { addSkipped('outside-scope', 1, [entry.path]); continue; }
      if (entry.isDir) {
        const name = clean.slice(clean.lastIndexOf('/') + 1);
        if (SKIP_DIRS.has(name)) continue;
        if (!listedDirs.has(clean)) { listedDirs.add(clean); queue.push(clean); }
      } else {
        allFiles.add(clean);
        if (SCRIPT_RE.test(clean)) scriptCandidates.add(clean);
      }
    }
  }
  if (dirLimitHit) { truncated = true; addSkipped('file-limit', 1); }

  const candidates = [...scriptCandidates].sort(pathCompare);
  if (candidates.length > limits.maxFiles) {
    truncated = true;
    addSkipped('file-limit', candidates.length - limits.maxFiles);
  }
  const toScan = candidates.slice(0, limits.maxFiles);
  const scanned = new Map<string, string>();
  let bytesRead = 0;
  for (let index = 0; index < toScan.length; index++) {
    const path = toScan[index];
    if (deletedPaths.has(path)) continue;
    if (bytesRead >= limits.maxTotalBytes) {
      truncated = true;
      addSkipped('size-limit', toScan.length - index);
      break;
    }
    let content: string;
    try {
      content = await reader.read(path);
    } catch {
      addSkipped('read-error', 1, [path]);
      continue;
    }
    if (typeof content !== 'string') content = String(content ?? '');
    const size = content.length;
    if (size > limits.maxFileBytes) {
      truncated = true;
      addSkipped('size-limit', 1, [path]);
      continue;
    }
    if (content.includes('\0')) {
      addSkipped('binary', 1, [path]);
      continue;
    }
    if (bytesRead + size > limits.maxTotalBytes) {
      truncated = true;
      addSkipped('size-limit', toScan.length - index);
      break;
    }
    bytesRead += size;
    scanned.set(path, content);
  }

  // Parse imports and resolve edges / unresolved references.
  const resolveOutcome = (specPath: string): ResolveOutcome => {
    const candidates = resolutionCandidates(specPath);
    for (const candidate of candidates) {
      if (deletedPaths.has(candidate)) return { kind: 'deleted', path: candidate };
      const renamedTo = renamedOrigins.get(candidate);
      if (renamedTo) return { kind: 'renamed', path: candidate, newPath: renamedTo };
      if (allFiles.has(candidate)) return { kind: 'resolved', path: candidate };
      if (changedByPath.has(candidate)) return { kind: 'missing-changed', path: candidate };
    }
    return { kind: 'missing', path: candidates[candidates.length - 1] };
  };

  interface Edge { from: string; to: string; line: number; text: string }
  const edgesByTarget = new Map<string, Map<string, Edge>>();
  const addEdge = (target: string, edge: Edge): void => {
    let importers = edgesByTarget.get(target);
    if (!importers) { importers = new Map(); edgesByTarget.set(target, importers); }
    if (!importers.has(edge.from)) importers.set(edge.from, edge);
  };
  const unresolved: ImpactUnresolved[] = [];
  const scannedPaths = [...scanned.keys()].sort(pathCompare);
  for (const file of scannedPaths) {
    const content = scanned.get(file)!;
    const lines = content.split('\n');
    const imports = parseModuleImports(content, file);
    for (const imp of imports) {
      const text = lineText(lines, imp.line);
      if (imp.kind === 'dynamic-expression') {
        unresolved.push({ from: file, specifier: '<dynamic>', line: imp.line, text, kind: 'dynamic-expression', detail: 'Dynamic import expression; not verified' });
        continue;
      }
      const resolvedSpec = resolveSpecifier(file, imp.specifier);
      if (resolvedSpec.kind === 'outside') {
        unresolved.push({ from: file, specifier: imp.specifier, line: imp.line, text, kind: 'outside-scope', detail: resolvedSpec.detail });
        continue;
      }
      const outcome = resolveOutcome(resolvedSpec.path);
      if (imp.kind === 'dynamic-import') {
        const hitsChanged = (outcome.kind === 'resolved' || outcome.kind === 'deleted' || outcome.kind === 'missing-changed')
          ? changedByPath.has(outcome.path)
          : outcome.kind === 'renamed' && changedByPath.has(outcome.newPath);
        if (hitsChanged) unresolved.push({ from: file, specifier: imp.specifier, line: imp.line, text, kind: 'dynamic-import', detail: 'Dynamic import; not verified' });
        continue;
      }
      if (outcome.kind === 'resolved') {
        addEdge(outcome.path, { from: file, to: outcome.path, line: imp.line, text });
      } else if (outcome.kind === 'renamed') {
        unresolved.push({ from: file, specifier: imp.specifier, line: imp.line, text, kind: 'renamed', detail: `Renamed to ${outcome.newPath}` });
      } else if (outcome.kind === 'deleted') {
        unresolved.push({ from: file, specifier: imp.specifier, line: imp.line, text, kind: 'deleted', detail: 'Deleted file' });
      } else if (outcome.kind === 'missing-changed') {
        unresolved.push({ from: file, specifier: imp.specifier, line: imp.line, text, kind: 'missing', detail: 'Changed file is not present in the working tree snapshot' });
      } else {
        unresolved.push({ from: file, specifier: imp.specifier, line: imp.line, text, kind: 'missing', detail: `No file found for ${imp.specifier}` });
      }
    }
  }

  // Build verified chains (changed <- direct importer <- test/entrypoint, two hops max).
  const allChains: ImpactChain[] = [];
  for (const change of changedEntries) {
    if (change.status === 'deleted') continue;
    if (!allFiles.has(change.path)) continue;
    const direct = [...(edgesByTarget.get(change.path)?.values() ?? [])].sort((a, b) => pathCompare(a.from, b.from));
    for (const edge of direct) {
      const importer: ImpactAnchor = { path: edge.from, line: edge.line, text: edge.text };
      const kind = endpointKind(edge.from);
      const base = {
        changed: change.path,
        status: change.status,
        ...(change.origPath !== undefined ? { origPath: change.origPath } : {}),
      };
      if (kind) {
        allChains.push({ ...base, importer, endpoint: { ...importer, kind }, verified: true });
        continue;
      }
      const second = [...(edgesByTarget.get(edge.from)?.values() ?? [])]
        .filter(candidate => endpointKind(candidate.from))
        .sort((a, b) => pathCompare(a.from, b.from) || a.line - b.line);
      if (second.length) {
        for (const endpointEdge of second) {
          const endpoint: ImpactAnchor & { kind: 'test' | 'entrypoint' } = {
            path: endpointEdge.from,
            line: endpointEdge.line,
            text: endpointEdge.text,
            kind: endpointKind(endpointEdge.from)!,
          };
          allChains.push({ ...base, importer, endpoint, verified: true });
        }
      } else {
        allChains.push({ ...base, importer, verified: true });
      }
    }
  }

  allChains.sort((a, b) =>
    pathCompare(a.changed, b.changed)
    || pathCompare(a.importer.path, b.importer.path)
    || a.importer.line - b.importer.line
    || pathCompare(a.endpoint?.path ?? '', b.endpoint?.path ?? '')
    || (a.endpoint?.line ?? 0) - (b.endpoint?.line ?? 0)
    || pathCompare(a.endpoint?.kind ?? '', b.endpoint?.kind ?? ''));
  const uniqueChains: ImpactChain[] = [];
  const seenChains = new Set<string>();
  for (const chain of allChains) {
    const key = `${chain.changed}\0${chain.importer.path}\0${chain.importer.line}\0${chain.endpoint?.kind ?? ''}\0${chain.endpoint?.path ?? ''}\0${chain.endpoint?.line ?? 0}`;
    if (seenChains.has(key)) continue;
    seenChains.add(key);
    uniqueChains.push(chain);
  }
  const paths = uniqueChains.slice(0, limits.maxResults);
  if (uniqueChains.length > paths.length) {
    truncated = true;
    addSkipped('result-limit', uniqueChains.length - paths.length);
  }

  unresolved.sort((a, b) =>
    pathCompare(a.from, b.from)
    || a.line - b.line
    || pathCompare(a.kind, b.kind)
    || pathCompare(a.specifier, b.specifier)
    || pathCompare(a.detail, b.detail));
  const unresolvedCapped = unresolved.slice(0, limits.maxResults);
  if (unresolved.length > unresolvedCapped.length) {
    truncated = true;
    addSkipped('result-limit', unresolved.length - unresolvedCapped.length);
  }

  const changedSummaries: ImpactChangedSummary[] = changedEntries.map(entry => ({
    path: entry.path,
    status: entry.status,
    ...(entry.origPath !== undefined ? { origPath: entry.origPath } : {}),
    verifiedPaths: paths.reduce((count, chain) => count + (chain.changed === entry.path ? 1 : 0), 0),
  }));

  const digestEntries: string[] = [];
  for (const file of scannedPaths) digestEntries.push(`${file}\0${scanned.get(file)!}\0`);
  for (const entry of changedEntries) digestEntries.push(`changed:${entry.path}:${entry.status}:${entry.origPath ?? ''}`);
  digestEntries.sort(pathCompare);
  const snapshotDigest = await sha256Hex(digestEntries.join(''));

  skipped.sort((a, b) => pathCompare(a.reason, b.reason));
  const candidate = options?.candidate ? options.candidate : undefined;
  return {
    schema: 1,
    source: 'local-working-tree',
    label: 'Local working tree snapshot',
    ...(candidate !== undefined ? { candidate } : {}),
    snapshotDigest,
    evidenceId: `impact:${candidate ?? 'local'}:${snapshotDigest}`,
    changed: changedSummaries,
    paths,
    unresolved: unresolvedCapped,
    skipped,
    filesScanned: scanned.size,
    bytesRead,
    truncated,
  };
}

/** True only when the snapshot and candidate binding still match. */
export function isImpactCurrent(result: ImpactResult, current: { candidate?: string | null; snapshotDigest: string }): boolean {
  return result.candidate === (current.candidate || undefined) && result.snapshotDigest === current.snapshotDigest;
}

/** Stale or candidate-mismatched evidence can never be attached to a new artifact. */
export function canAttachImpact(result: ImpactResult, artifact: { candidate?: string | null }, stale = false): boolean {
  if (stale) return false;
  const candidate = artifact.candidate;
  if (candidate && candidate !== result.candidate) return false;
  return true;
}
