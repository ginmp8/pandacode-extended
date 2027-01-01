export const CATALOG_SNAPSHOT_VERSION = 1;
export const MAX_CATALOG_BYTES = 262144;
export const MAX_CATALOG_TOOLS = 500;

export type CatalogTool = {
  name: string;
  title?: string;
  description?: string;
  inputSchema?: Record<string, unknown>;
  outputSchema?: Record<string, unknown>;
  annotations?: Record<string, unknown>;
};

export type CatalogSnapshotMeta = {
  harness: string;
  scope: string;
  server: string;
  source: string;
  reviewedAt: string;
  complete: boolean;
};

export type CatalogFieldChange = {
  tool: string;
  path: string;
  label: string;
  advertisedMetadata: boolean;
  before?: string;
  after?: string;
};

export type CatalogComparison =
  | { status: 'not-compared'; reason: string }
  | { status: 'error'; error: string }
  | {
      status: 'compared';
      baseline: CatalogSnapshotMeta;
      candidate: CatalogSnapshotMeta;
      membership: 'comparable' | 'not comparable';
      added: string[];
      removed: string[];
      changed: CatalogFieldChange[];
      unchangedCount: number;
    };

type ParsedSnapshot = {
  meta: CatalogSnapshotMeta;
  tools: CatalogTool[];
};

type ParseOutcome =
  | { status: 'ok'; ok: true; snapshot: ParsedSnapshot }
  | { status: 'error'; ok: false; error: string };

type SnapshotFallback = { source?: string; reviewedAt?: string };

type CompareOptions = {
  baselineSource?: string;
  baselineReviewedAt?: string;
  candidateSource?: string;
  candidateReviewedAt?: string;
};

const isPlainObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

const hasOwn = (value: Record<string, unknown>, key: string): boolean =>
  Object.prototype.hasOwnProperty.call(value, key);

const utf8ByteLength = (text: string): number => {
  let bytes = 0;
  for (let index = 0; index < text.length; index++) {
    const code = text.charCodeAt(index);
    if (code < 0x80) bytes += 1;
    else if (code < 0x800) bytes += 2;
    else if (code >= 0xd800 && code <= 0xdbff && index + 1 < text.length) {
      const next = text.charCodeAt(index + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        index += 1;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
};

const stableJson = (value: unknown): string => {
  if (value === undefined) return 'undefined';
  if (value === null || typeof value !== 'object') return JSON.stringify(value) ?? 'null';
  if (Array.isArray(value)) {
    return `[${value.map(item => (item === undefined ? 'null' : stableJson(item))).join(',')}]`;
  }
  const object = value as Record<string, unknown>;
  const keys = Object.keys(object).filter(key => object[key] !== undefined).sort();
  return `{${keys.map(key => `${JSON.stringify(key)}:${stableJson(object[key])}`).join(',')}}`;
};

const fnv1a = (text: string): string => {
  const bytes = new TextEncoder().encode(text);
  let hash = 0x811c9dc5;
  for (let index = 0; index < bytes.length; index++) {
    hash ^= bytes[index];
    hash = Math.imul(hash, 0x01000193);
  }
  return (hash >>> 0).toString(16).padStart(8, '0');
};

const pickToolDefinition = (tool: CatalogTool): CatalogTool => {
  const picked: CatalogTool = { name: tool.name };
  if (tool.title !== undefined) picked.title = tool.title;
  if (tool.description !== undefined) picked.description = tool.description;
  if (tool.inputSchema !== undefined) picked.inputSchema = tool.inputSchema;
  if (tool.outputSchema !== undefined) picked.outputSchema = tool.outputSchema;
  if (tool.annotations !== undefined) picked.annotations = tool.annotations;
  return picked;
};

/** Deterministic FNV-1a 32-bit fingerprint of the canonical kept tool definition. */
export function catalogToolFingerprint(tool: CatalogTool): string {
  return fnv1a(stableJson(pickToolDefinition(tool)));
}

const SECRET_KEY_PATTERN = /(token|secret|pass(word|wd)?|pwd|api[_-]?key|apikey|authorization|auth|cookie|credential|bearer|private[_-]?key|access[_-]?key)/i;

const stripControl = (value: string): string =>
  value.replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]+/g, ' ');

const redactText = (value: string): string => {
  let text = value;
  text = text.replace(/([a-z][a-z0-9+.-]*:\/\/)([^/\s@]+)@/gi, '$1[redacted]@');
  text = text.replace(/\bBearer\s+[^\s,;]+/gi, 'Bearer [redacted]');
  text = text.replace(
    /\b(token|secret|password|passwd|pwd|api[_-]?key|apikey|authorization|auth|cookie|credential|credentials|session|bearer|access[_-]?key|private[_-]?key)\b(\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;]+)/gi,
    '$1$2[redacted]',
  );
  text = text.replace(
    /\b(token|secret|password|passwd|pwd|api[_-]?key|apikey|bearer)\b(\s+)(?!\[redacted\])[^\s,;]+/gi,
    '$1$2[redacted]',
  );
  text = text.replace(/\b[A-Za-z0-9_-]*(?:secret|token|password|passwd|credential)[A-Za-z0-9_-]*\b/gi, '[redacted]');
  text = text.replace(/\bsk-[A-Za-z0-9_-]{8,}\b/g, '[redacted]');
  text = text.replace(/\bgh[pousr]_[A-Za-z0-9]{10,}\b/g, '[redacted]');
  text = text.replace(/\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\b/g, '[redacted]');
  return text;
};

const sanitizeText = (value: string, maxLength: number): string => {
  const cleaned = stripControl(value).replace(/\s+/g, ' ').trim();
  const redacted = redactText(cleaned).trim();
  return redacted.length > maxLength ? redacted.slice(0, maxLength).trimEnd() : redacted;
};

const resolveMetaText = (value: unknown, fallback: string | undefined, maxLength: number, emptyLabel: string): string => {
  if (typeof value === 'string') {
    const sanitized = sanitizeText(value, maxLength);
    if (sanitized) return sanitized;
  }
  if (typeof fallback === 'string') {
    const sanitized = sanitizeText(fallback, maxLength);
    if (sanitized) return sanitized;
  }
  return emptyLabel;
};

const resolveReviewedAt = (value: unknown, fallback: string | undefined): string => {
  const chosen = typeof value === 'string' && value.trim().length > 0 ? value : fallback;
  if (typeof chosen !== 'string') return 'Not stated';
  const sanitized = sanitizeText(chosen, 80);
  if (!sanitized) return 'Not stated';
  if (!Number.isNaN(Date.parse(sanitized))) return sanitized;
  return sanitized;
};

const previewPrimitive = (value: unknown, key: string): string => {
  if (value === undefined) return 'not set';
  if (SECRET_KEY_PATTERN.test(key)) return '[redacted]';
  if (typeof value === 'string') {
    const cleaned = redactText(stripControl(value)).trim();
    if (cleaned.length > 80) return `${cleaned.slice(0, 77)}...`;
    return cleaned;
  }
  if (typeof value === 'number' || typeof value === 'boolean') return String(value);
  if (value === null) return 'null';
  if (Array.isArray(value)) return '[array]';
  if (typeof value === 'object') return '[object]';
  return '[value]';
};

const parseTool = (value: unknown, index: number): { tool?: CatalogTool; error?: string } => {
  if (!isPlainObject(value)) {
    return { error: `Tool at position ${index + 1} is not a JSON object.` };
  }
  const name = value.name;
  if (typeof name !== 'string' || !name.trim()) {
    return { error: `Tool at position ${index + 1} is missing a non-empty name.` };
  }
  const tool: CatalogTool = { name };
  if (hasOwn(value, 'title')) {
    if (typeof value.title !== 'string') return { error: `Tool "${name}" has a title that is not a string.` };
    tool.title = value.title;
  }
  if (hasOwn(value, 'description')) {
    if (typeof value.description !== 'string') return { error: `Tool "${name}" has a description that is not a string.` };
    tool.description = value.description;
  }
  for (const field of ['inputSchema', 'outputSchema', 'annotations'] as const) {
    if (!hasOwn(value, field)) continue;
    if (!isPlainObject(value[field])) {
      return { error: `Tool "${name}" has a ${field} that is not a JSON object.` };
    }
    tool[field] = value[field] as Record<string, unknown>;
  }
  return { tool };
};

const parseSnapshotOutcome = (text: string, fallback?: SnapshotFallback): ParseOutcome => {
  if (typeof text !== 'string') return { status: 'error', ok: false, error: 'Snapshot input must be JSON text.' };
  if (utf8ByteLength(text) > MAX_CATALOG_BYTES) {
    return { status: 'error', ok: false, error: 'Snapshot exceeds the 256 KiB size limit.' };
  }
  let raw: unknown;
  try {
    raw = JSON.parse(text);
  } catch {
    return { status: 'error', ok: false, error: 'Snapshot is not valid JSON.' };
  }
  if (!isPlainObject(raw)) {
    return { status: 'error', ok: false, error: 'Snapshot must be a JSON object.' };
  }
  if (raw.version !== CATALOG_SNAPSHOT_VERSION) {
    return { status: 'error', ok: false, error: 'Unsupported snapshot version. Expected version 1.' };
  }
  const identityFields = ['harness', 'scope', 'server'] as const;
  const identity: Record<string, string> = {};
  for (const field of identityFields) {
    const value = raw[field];
    if (typeof value !== 'string' || !value.trim()) {
      return { status: 'error', ok: false, error: 'Snapshot is missing a non-empty harness, scope, or server.' };
    }
    identity[field] = value.trim();
  }
  if (hasOwn(raw, 'source') && typeof raw.source !== 'string') {
    return { status: 'error', ok: false, error: 'Snapshot source must be a string.' };
  }
  if (hasOwn(raw, 'reviewedAt') && typeof raw.reviewedAt !== 'string') {
    return { status: 'error', ok: false, error: 'Snapshot reviewedAt must be a string.' };
  }

  type RawPage = {
    tools: unknown;
    cursor: unknown;
    nextCursor: unknown;
    request: unknown;
    hasRequest: boolean;
    hasCursor: boolean;
    hasNextCursor: boolean;
  };
  const rawPages: RawPage[] = [];
  if (hasOwn(raw, 'pages')) {
    if (!Array.isArray(raw.pages) || raw.pages.length === 0) {
      return { status: 'error', ok: false, error: 'Snapshot pages must be a non-empty array.' };
    }
    for (let index = 0; index < raw.pages.length; index++) {
      const page = raw.pages[index];
      if (!isPlainObject(page)) {
        return { status: 'error', ok: false, error: 'Snapshot page must be a JSON object.' };
      }
      rawPages.push({
        tools: page.tools,
        cursor: page.cursor,
        nextCursor: page.nextCursor,
        request: page.request,
        hasRequest: hasOwn(page, 'request'),
        hasCursor: hasOwn(page, 'cursor'),
        hasNextCursor: hasOwn(page, 'nextCursor'),
      });
    }
  } else {
    if (!Array.isArray(raw.tools)) {
      return { status: 'error', ok: false, error: 'Snapshot must include a tools array or pages.' };
    }
    rawPages.push({
      tools: raw.tools,
      cursor: raw.cursor,
      nextCursor: raw.nextCursor,
      request: raw.request,
      hasRequest: hasOwn(raw, 'request'),
      hasCursor: hasOwn(raw, 'cursor'),
      hasNextCursor: hasOwn(raw, 'nextCursor'),
    });
  }

  type NormalizedPage = {
    tools: CatalogTool[];
    request: number;
    requestMatches: boolean;
    cursor: string;
    nextCursor: string;
  };
  const normalizedPages: NormalizedPage[] = [];
  const seenNames = new Set<string>();
  let totalTools = 0;

  for (let index = 0; index < rawPages.length; index++) {
    const page = rawPages[index];
    if (!Array.isArray(page.tools)) {
      return { status: 'error', ok: false, error: 'Snapshot page tools must be an array.' };
    }
    if (page.hasRequest && page.request !== undefined) {
      if (typeof page.request !== 'number' || !Number.isInteger(page.request) || page.request < 0) {
        return { status: 'error', ok: false, error: 'Snapshot page request must be a non-negative integer.' };
      }
    }
    const cursor = page.cursor;
    if (page.hasCursor && cursor !== undefined && cursor !== null && typeof cursor !== 'string') {
      return { status: 'error', ok: false, error: 'Snapshot page cursor must be a string.' };
    }
    const nextCursor = page.nextCursor;
    if (page.hasNextCursor && nextCursor !== undefined && nextCursor !== null && typeof nextCursor !== 'string') {
      return { status: 'error', ok: false, error: 'Snapshot page nextCursor must be a string.' };
    }
    totalTools += page.tools.length;
    if (totalTools > MAX_CATALOG_TOOLS) {
      return { status: 'error', ok: false, error: 'Snapshot contains more than 500 tools.' };
    }
    const tools: CatalogTool[] = [];
    for (let toolIndex = 0; toolIndex < page.tools.length; toolIndex++) {
      const parsed = parseTool(page.tools[toolIndex], toolIndex);
      if (parsed.error || !parsed.tool) {
        return { status: 'error', ok: false, error: parsed.error ?? 'Tool definition is malformed.' };
      }
      if (seenNames.has(parsed.tool.name)) {
        return { status: 'error', ok: false, error: `Duplicate tool name "${parsed.tool.name}" in snapshot.` };
      }
      seenNames.add(parsed.tool.name);
      tools.push(parsed.tool);
    }
    const requestValue = page.hasRequest && page.request !== undefined ? page.request as number : index;
    const cursorValue = typeof cursor === 'string' ? cursor : '';
    const nextCursorValue = typeof nextCursor === 'string' ? nextCursor : '';
    normalizedPages.push({
      tools,
      request: requestValue,
      requestMatches: requestValue === index,
      cursor: cursorValue,
      nextCursor: nextCursorValue,
    });
  }

  let complete = true;
  for (let index = 0; index < normalizedPages.length; index++) {
    const page = normalizedPages[index];
    if (!page.requestMatches) complete = false;
    if (index === 0 && page.cursor.length > 0) complete = false;
    if (index < normalizedPages.length - 1) {
      if (!page.nextCursor) complete = false;
      else if (normalizedPages[index + 1].cursor !== page.nextCursor) complete = false;
    } else if (page.nextCursor) {
      complete = false;
    }
  }

  const tools = normalizedPages.flatMap(page => page.tools);
  const source = resolveMetaText(raw.source, fallback?.source, 120, 'Unspecified source');
  const reviewedAt = resolveReviewedAt(raw.reviewedAt, fallback?.reviewedAt);
  return {
    status: 'ok',
    ok: true,
    snapshot: {
      meta: {
        harness: identity.harness,
        scope: identity.scope,
        server: identity.server,
        source,
        reviewedAt,
        complete,
      },
      tools,
    },
  };
};

export function parseSnapshot(text: string, fallback?: SnapshotFallback): ParseOutcome {
  return parseSnapshotOutcome(text, fallback);
}

const FIELD_LABELS: Record<string, string> = {
  title: 'Title',
  description: 'Description',
  inputSchema: 'Input schema',
  outputSchema: 'Output schema',
  annotations: 'Advertised metadata',
};

const diffFieldValue = (
  toolName: string,
  path: string,
  label: string,
  advertisedMetadata: boolean,
  before: unknown,
  after: unknown,
  keyHint: string,
  changes: CatalogFieldChange[],
): void => {
  if (stableJson(before) === stableJson(after)) return;
  if (isPlainObject(before) && isPlainObject(after)) {
    const keys = Array.from(new Set([...Object.keys(before), ...Object.keys(after)])).sort();
    for (const key of keys) {
      diffFieldValue(
        toolName,
        `${path}.${key}`,
        label,
        advertisedMetadata,
        before[key],
        after[key],
        key,
        changes,
      );
    }
    return;
  }
  const change: CatalogFieldChange = {
    tool: toolName,
    path,
    label,
    advertisedMetadata,
  };
  if (advertisedMetadata) {
    change.before = previewPrimitive(before, keyHint);
    change.after = previewPrimitive(after, keyHint);
  }
  changes.push(change);
};

export function compareCatalogSnapshots(
  baselineText: string | null | undefined,
  candidateText: string | null | undefined,
  options: CompareOptions = {},
): CatalogComparison {
  const hasBaseline = typeof baselineText === 'string' && baselineText.trim().length > 0;
  const hasCandidate = typeof candidateText === 'string' && candidateText.trim().length > 0;
  if (!hasBaseline && !hasCandidate) {
    return { status: 'not-compared', reason: 'No snapshots were selected.' };
  }
  if (!hasBaseline || !hasCandidate) {
    return { status: 'not-compared', reason: 'Both a baseline and a candidate snapshot are required.' };
  }

  const baselineOutcome = parseSnapshotOutcome(baselineText, {
    source: options.baselineSource,
    reviewedAt: options.baselineReviewedAt,
  });
  if (baselineOutcome.status === 'error') {
    return { status: 'error', error: baselineOutcome.error };
  }
  const candidateOutcome = parseSnapshotOutcome(candidateText, {
    source: options.candidateSource,
    reviewedAt: options.candidateReviewedAt,
  });
  if (candidateOutcome.status === 'error') {
    return { status: 'error', error: candidateOutcome.error };
  }

  const baseline = baselineOutcome.snapshot;
  const candidate = candidateOutcome.snapshot;
  if (
    baseline.meta.harness !== candidate.meta.harness ||
    baseline.meta.scope !== candidate.meta.scope ||
    baseline.meta.server !== candidate.meta.server
  ) {
    return { status: 'error', error: 'Snapshots are for different harness, scope, or server.' };
  }

  const baselineMap = new Map(baseline.tools.map(tool => [tool.name, tool]));
  const candidateMap = new Map(candidate.tools.map(tool => [tool.name, tool]));
  const bothComplete = baseline.meta.complete && candidate.meta.complete;
  const added: string[] = [];
  const removed: string[] = [];
  if (bothComplete) {
    for (const name of candidateMap.keys()) {
      if (!baselineMap.has(name)) added.push(name);
    }
    for (const name of baselineMap.keys()) {
      if (!candidateMap.has(name)) removed.push(name);
    }
    added.sort();
    removed.sort();
  }

  const changed: CatalogFieldChange[] = [];
  let unchangedCount = 0;
  const commonNames = Array.from(baselineMap.keys()).filter(name => candidateMap.has(name)).sort();
  for (const name of commonNames) {
    const beforeTool = baselineMap.get(name)!;
    const afterTool = candidateMap.get(name)!;
    if (catalogToolFingerprint(beforeTool) === catalogToolFingerprint(afterTool)) {
      unchangedCount += 1;
      continue;
    }
    for (const field of ['title', 'description', 'inputSchema', 'outputSchema', 'annotations'] as const) {
      const label = FIELD_LABELS[field];
      const advertisedMetadata = field === 'annotations';
      if (field === 'title' || field === 'description') {
        if (stableJson(beforeTool[field]) !== stableJson(afterTool[field])) {
          changed.push({ tool: name, path: field, label, advertisedMetadata });
        }
        continue;
      }
      diffFieldValue(
        name,
        field,
        label,
        advertisedMetadata,
        beforeTool[field],
        afterTool[field],
        field,
        changed,
      );
    }
  }
  changed.sort((left, right) => {
    if (left.tool !== right.tool) return left.tool < right.tool ? -1 : 1;
    if (left.path !== right.path) return left.path < right.path ? -1 : 1;
    return 0;
  });

  return {
    status: 'compared',
    baseline: baseline.meta,
    candidate: candidate.meta,
    membership: bothComplete ? 'comparable' : 'not comparable',
    added,
    removed,
    changed,
    unchangedCount,
  };
}
