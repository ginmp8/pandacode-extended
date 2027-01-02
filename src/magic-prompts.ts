import { icon, isImeKey } from './dom.ts';
import type { FileEntry } from './types.ts';

type PopoverMotion = { showPopover(panel: HTMLElement, anchor: HTMLElement): void; hidePopover(panel: HTMLElement): void };
let popoverMotion: PopoverMotion | undefined;
// Keep the pure exports importable in Node (type-stripping): browser assets are only
// requested when this module is evaluated in a browser document.
if (typeof window !== 'undefined' && typeof document !== 'undefined') {
  void import('./popover-motion.ts').then(module => { popoverMotion = module; }).catch(() => undefined);
  void import('./magic-prompts.css');
}

function showPanel(panel: HTMLElement, anchor: HTMLElement): void {
  if (popoverMotion) { popoverMotion.showPopover(panel, anchor); return; }
  panel.classList.add('floating-menu');
  panel.inert = false;
  panel.removeAttribute('aria-hidden');
  panel.style.pointerEvents = '';
  panel.style.opacity = '1';
  panel.style.transform = 'none';
  panel.dataset.popoverState = 'open';
}

function hidePanel(panel: HTMLElement): void {
  if (popoverMotion) { popoverMotion.hidePopover(panel); return; }
  panel.inert = true;
  panel.setAttribute('aria-hidden', 'true');
  panel.style.pointerEvents = 'none';
  panel.dataset.popoverState = 'closing';
  panel.remove();
}

export type MagicPromptSourceKind = 'github' | 'prompts' | 'claude' | 'custom';

export interface MagicPrompt {
  id: string;
  title: string;
  commandName: string;
  description?: string;
  category?: string;
  sourcePath: string;
  sourceKind: MagicPromptSourceKind;
  content: string;
}

export interface MagicPromptWarning {
  path: string;
  message: string;
}

export interface MagicPromptCatalog {
  prompts: MagicPrompt[];
  warnings: MagicPromptWarning[];
}

/** One bounded project-relative directory and its direct-child file matcher. */
export interface PromptDirRule {
  dir: string;
  sourceKind: MagicPromptSourceKind;
  matches(name: string): boolean;
}

/** Project-local prompt sources, in deterministic precedence order. */
export const DEFAULT_PROMPT_DIRS: readonly PromptDirRule[] = [
  { dir: '.github/prompts', sourceKind: 'github', matches: name => name.toLowerCase().endsWith('.prompt.md') },
  { dir: 'prompts', sourceKind: 'prompts', matches: name => name.toLowerCase().endsWith('.md') },
  { dir: '.claude/commands', sourceKind: 'claude', matches: name => name.toLowerCase().endsWith('.md') },
];

const SOURCE_PRIORITY: Record<MagicPromptSourceKind, number> = { github: 0, prompts: 1, claude: 2, custom: 3 };
const MAX_PATH_CHARS = 200;
const MAX_SCALAR_CHARS = 200;
export const MAX_PROMPT_CONTENT_CHARS = 65536;
export const MAX_PROMPT_READ_CHARS = 128 * 1024;
const MAX_CANDIDATE_FILES = 300;
const MAX_PROMPT_COUNT = 100;
const FRONTMATTER_KEYS = new Set(['name', 'description', 'category']);
const MAGIC_PROMPTS_CONFIG_PATH = '.pandacode/magic-prompts.json';
const MAX_CONFIG_CHARS = 16 * 1024;
const MAX_CONFIG_DIRS = 20;

function normalizeProjectRelative(input: unknown): string | null {
  if (typeof input !== 'string') return null;
  const value = input.trim();
  if (!value || value.length > MAX_PATH_CHARS) return null;
  if (value.startsWith('/') || value.includes('\\') || value.includes('\0') || /^[A-Za-z]:/.test(value)) return null;
  const segments = value.split('/');
  for (const segment of segments) {
    if (!segment || segment === '.' || segment === '..') return null;
    const lower = segment.toLowerCase();
    if (lower === '.git' || lower === 'node_modules') return null;
  }
  return segments.join('/');
}

/** Accept only a clean project-relative directory, never absolute, traversing, or ignored paths. */
export function sanitizePromptDir(dir: string): string | null {
  return normalizeProjectRelative(dir);
}

/** Same project-relative safety normalization for a file path returned inside a project. */
export function normalizePromptPath(path: string): string | null {
  return normalizeProjectRelative(path);
}

/** Parse project-local `.pandacode/magic-prompts.json`. Content is data only: never executed or expanded. */
export function parseMagicPromptsConfig(text: string): { extraDirs: string[]; warnings: MagicPromptWarning[] } {
  const extraDirs: string[] = [];
  const warnings: MagicPromptWarning[] = [];
  const path = MAGIC_PROMPTS_CONFIG_PATH;
  if (typeof text !== 'string') {
    warnings.push({ path, message: `Ignored Magic Prompts config ${path}: content is not text.` });
    return { extraDirs, warnings };
  }
  if (text.length > MAX_CONFIG_CHARS) {
    warnings.push({ path, message: `Ignored Magic Prompts config ${path}: file is larger than ${MAX_CONFIG_CHARS} characters.` });
    return { extraDirs, warnings };
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch (error) {
    warnings.push({ path, message: `Ignored malformed Magic Prompts config ${path}: ${errorMessage(error)}` });
    return { extraDirs, warnings };
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    warnings.push({ path, message: `Ignored Magic Prompts config ${path}: expected a JSON object.` });
    return { extraDirs, warnings };
  }
  const directories = (parsed as Record<string, unknown>).directories;
  if (directories === undefined) return { extraDirs, warnings };
  if (!Array.isArray(directories)) {
    warnings.push({ path, message: `Ignored Magic Prompts config ${path}: "directories" must be an array.` });
    return { extraDirs, warnings };
  }
  if (directories.length > MAX_CONFIG_DIRS) {
    warnings.push({ path, message: `Ignored configured prompt directories beyond ${MAX_CONFIG_DIRS} in ${path}.` });
  }
  for (const entry of directories.slice(0, MAX_CONFIG_DIRS)) {
    if (typeof entry !== 'string') {
      warnings.push({ path, message: `Ignored non-string prompt directory in ${path}.` });
      continue;
    }
    const dir = sanitizePromptDir(entry);
    if (!dir) {
      warnings.push({ path: entry, message: `Ignored unsafe prompt directory ${JSON.stringify(entry)}.` });
      continue;
    }
    extraDirs.push(dir);
  }
  return { extraDirs, warnings };
}

/** True for instruction files that stay excluded unless the caller opts in to listing them. */
export function isInstructionFile(path: string, includeInstructions: boolean): boolean {
  if (includeInstructions) return false;
  const name = String(path ?? '').split('/').pop()?.toLowerCase() ?? '';
  return name === 'agents.md' || name === 'claude.md';
}

function titleFromFilename(sourcePath: string): string {
  const base = String(sourcePath ?? '').split('/').pop() ?? '';
  const stripped = base.replace(/\.prompt\.md$/i, '').replace(/\.md$/i, '');
  const title = stripped.replace(/[-_]/g, ' ').trim();
  return title || 'Untitled prompt';
}

function commandNameFromTitle(title: string): string {
  const slug = title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
  return '/' + (slug || 'prompt');
}

function cleanScalar(value: string): string {
  let result = value.trim();
  if (result.length >= 2 && ((result.startsWith('"') && result.endsWith('"')) || (result.startsWith("'") && result.endsWith("'")))) {
    result = result.slice(1, -1).trim();
  }
  return result.slice(0, MAX_SCALAR_CHARS);
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export interface ParsedMagicPrompt {
  prompt: MagicPrompt | null;
  warning?: string;
}

/** Parse one prompt file. Content is data only: placeholders and shell text are never expanded or run. */
export function parsePromptFile(sourcePath: string, sourceKind: MagicPromptSourceKind, text: string): ParsedMagicPrompt {
  const raw = typeof text === 'string' ? text : String(text ?? '');
  const warnings: string[] = [];
  const fallbackTitle = titleFromFilename(sourcePath);
  let title = fallbackTitle;
  let description = '';
  let category = '';
  let content = raw;
  const lines = raw.split('\n');
  const first = (lines[0] ?? '').replace(/\r$/, '').trim();
  if (first === '---') {
    let closing = -1;
    for (let i = 1; i < lines.length; i++) {
      if (lines[i].replace(/\r$/, '').trim() === '---') { closing = i; break; }
    }
    if (closing === -1) {
      warnings.push('Unterminated frontmatter; showing the file as plain prompt.');
    } else {
      let parsedName = '', parsedDescription = '', parsedCategory = '', malformed = '';
      for (let i = 1; i < closing; i++) {
        const trimmed = lines[i].replace(/\r$/, '').trim();
        if (!trimmed || trimmed.startsWith('#')) continue;
        const colon = trimmed.indexOf(':');
        if (colon <= 0) { malformed = 'a line has no key-value separator'; break; }
        const key = trimmed.slice(0, colon).trim();
        if (!FRONTMATTER_KEYS.has(key)) { malformed = `unknown key "${key}"`; break; }
        const value = cleanScalar(trimmed.slice(colon + 1));
        if (key === 'name') parsedName = value;
        else if (key === 'description') parsedDescription = value;
        else parsedCategory = value;
      }
      if (malformed) {
        warnings.push(`Malformed frontmatter (${malformed}); showing the file as plain prompt.`);
      } else {
        title = parsedName || fallbackTitle;
        description = parsedDescription;
        category = parsedCategory;
        const bodyStart = lines.slice(0, closing + 1).join('\n').length + (closing + 1 < lines.length ? 1 : 0);
        content = raw.slice(bodyStart).replace(/^(?:[ \t]*\r?\n)+/, '');
      }
    }
  } else {
    content = raw.replace(/^(?:[ \t]*\r?\n)+/, '');
  }
  if (content.length > MAX_PROMPT_CONTENT_CHARS) {
    content = content.slice(0, MAX_PROMPT_CONTENT_CHARS);
    warnings.push(`Prompt content was truncated to ${MAX_PROMPT_CONTENT_CHARS} characters.`);
  }
  if (!content.trim()) {
    warnings.push('Prompt file has no content.');
    return { prompt: null, warning: warnings.join(' ') };
  }
  const prompt: MagicPrompt = {
    id: `${sourceKind}:${sourcePath}`,
    title,
    commandName: commandNameFromTitle(title),
    ...(description ? { description } : {}),
    ...(category ? { category } : {}),
    sourcePath,
    sourceKind,
    content,
  };
  return warnings.length ? { prompt, warning: warnings.join(' ') } : { prompt };
}

/**
 * Keep the first prompt for each case-insensitive command name in source priority order
 * (github, prompts, claude, custom), then path; append warnings for skipped duplicates.
 */
export function dedupePrompts(prompts: MagicPrompt[], warnings: MagicPromptWarning[] = []): MagicPrompt[] {
  const ordered = [...prompts].sort((a, b) =>
    SOURCE_PRIORITY[a.sourceKind] - SOURCE_PRIORITY[b.sourceKind]
    || a.sourcePath.localeCompare(b.sourcePath)
    || a.id.localeCompare(b.id));
  const byCommand = new Map<string, MagicPrompt>();
  const byId = new Map<string, MagicPrompt>();
  const kept: MagicPrompt[] = [];
  for (const prompt of ordered) {
    const existing = byCommand.get(prompt.commandName.toLowerCase());
    if (existing) {
      warnings.push({
        path: prompt.sourcePath,
        message: `Duplicate command ${prompt.commandName} in ${prompt.sourcePath} skipped; already provided by ${existing.sourcePath}.`,
      });
      continue;
    }
    const sameId = byId.get(prompt.id);
    if (sameId) {
      warnings.push({
        path: prompt.sourcePath,
        message: `Duplicate prompt id ${prompt.id} in ${prompt.sourcePath} skipped; already provided by ${sameId.sourcePath}.`,
      });
      continue;
    }
    byCommand.set(prompt.commandName.toLowerCase(), prompt);
    byId.set(prompt.id, prompt);
    kept.push(prompt);
  }
  return kept;
}

export interface MagicPromptDiscoveryDeps {
  list(dir: string): Promise<FileEntry[]>;
  read(path: string): Promise<string>;
}

export interface MagicPromptDiscoveryOptions {
  extraDirs?: string[];
  includeInstructions?: boolean;
}

/** Discover prompts from the fixed project-relative directories plus validated extra directories. */
export async function discoverMagicPrompts(deps: MagicPromptDiscoveryDeps, options: MagicPromptDiscoveryOptions = {}): Promise<MagicPromptCatalog> {
  const warnings: MagicPromptWarning[] = [];
  const configuredDirs: string[] = [];
  try {
    const config = await Promise.resolve().then(() => deps.read(MAGIC_PROMPTS_CONFIG_PATH));
    if (typeof config === 'string') {
      const parsed = parseMagicPromptsConfig(config);
      warnings.push(...parsed.warnings);
      configuredDirs.push(...parsed.extraDirs);
    }
  } catch {
    // A missing or unreadable project config simply means no configured extra directories.
  }
  const rules: PromptDirRule[] = [...DEFAULT_PROMPT_DIRS].map(rule => ({ ...rule }));
  const seenDirs = new Set(rules.map(rule => rule.dir));
  for (const raw of [...configuredDirs, ...(options.extraDirs ?? [])]) {
    const label = typeof raw === 'string' ? raw : String(raw ?? '');
    const dir = sanitizePromptDir(label);
    if (!dir) {
      warnings.push({ path: label, message: `Ignored unsafe prompt directory ${JSON.stringify(label)}.` });
      continue;
    }
    if (seenDirs.has(dir)) continue;
    seenDirs.add(dir);
    rules.push({ dir, sourceKind: 'custom', matches: name => name.toLowerCase().endsWith('.md') });
  }
  const listed = await Promise.allSettled(rules.map(rule =>
    Promise.resolve().then(() => deps.list(rule.dir)).then(entries => ({ rule, entries: Array.isArray(entries) ? entries : [] }))));
  const candidates: { path: string; sourceKind: MagicPromptSourceKind }[] = [];
  for (let index = 0; index < listed.length; index++) {
    const result = listed[index];
    const rule = rules[index];
    if (result.status === 'rejected') {
      if (rule.sourceKind === 'custom') warnings.push({ path: rule.dir, message: `Could not list prompt directory ${rule.dir}: ${errorMessage(result.reason)}` });
      continue;
    }
    for (const entry of result.value.entries) {
      if (!entry || typeof entry !== 'object' || entry.isDir) continue;
      const path = normalizePromptPath(entry.path);
      if (!path) continue;
      if (!path.startsWith(rule.dir + '/')) continue;
      const relative = path.slice(rule.dir.length + 1);
      if (!relative || relative.includes('/')) continue;
      if (!rule.matches(relative)) continue;
      if (isInstructionFile(relative, Boolean(options.includeInstructions))) continue;
      candidates.push({ path, sourceKind: rule.sourceKind });
    }
  }
  candidates.sort((a, b) => SOURCE_PRIORITY[a.sourceKind] - SOURCE_PRIORITY[b.sourceKind] || a.path.localeCompare(b.path));
  const seenPaths = new Set<string>();
  const bounded = candidates.filter(candidate => {
    if (seenPaths.has(candidate.path)) return false;
    seenPaths.add(candidate.path);
    return true;
  }).slice(0, MAX_CANDIDATE_FILES);
  const read = await Promise.allSettled(bounded.map(candidate =>
    Promise.resolve().then(() => deps.read(candidate.path))));
  const prompts: MagicPrompt[] = [];
  for (let index = 0; index < read.length; index++) {
    const result = read[index], candidate = bounded[index];
    if (result.status === 'rejected') {
      warnings.push({ path: candidate.path, message: `Could not read prompt file ${candidate.path}: ${errorMessage(result.reason)}` });
      continue;
    }
    if (typeof result.value !== 'string') {
      warnings.push({ path: candidate.path, message: `Prompt file ${candidate.path} could not be read as text.` });
      continue;
    }
    if (result.value.length > MAX_PROMPT_READ_CHARS) {
      warnings.push({ path: candidate.path, message: `Prompt file ${candidate.path} is too large to load.` });
      continue;
    }
    const parsed = parsePromptFile(candidate.path, candidate.sourceKind, result.value);
    if (parsed.warning) warnings.push({ path: candidate.path, message: parsed.warning });
    if (parsed.prompt) prompts.push(parsed.prompt);
  }
  const deduped = dedupePrompts(prompts, warnings);
  deduped.sort((a, b) => a.title.localeCompare(b.title) || a.sourcePath.localeCompare(b.sourcePath));
  return { prompts: deduped.slice(0, MAX_PROMPT_COUNT), warnings };
}

export interface MagicPromptInsertion {
  value: string;
  selectionStart: number;
  selectionEnd: number;
  previous: { value: string; selectionStart: number; selectionEnd: number };
}

function clampIndex(value: number, max: number): number {
  if (!Number.isFinite(value)) return value === Infinity ? max : 0;
  return Math.max(0, Math.min(max, Math.trunc(value)));
}

/** Insert a prompt non-destructively at the caret, separating adjacent text with one newline. */
export function insertMagicPrompt(draft: string, selectionStart: number, selectionEnd: number, content: string): MagicPromptInsertion {
  const source = typeof draft === 'string' ? draft : String(draft ?? '');
  const inserting = typeof content === 'string' ? content : String(content ?? '');
  const start = clampIndex(selectionStart, source.length);
  const end = clampIndex(selectionEnd, source.length);
  const previous = { value: source, selectionStart: start, selectionEnd: end };
  if (!inserting) return { value: source, selectionStart: start, selectionEnd: start, previous };
  const before = source.slice(0, start);
  const after = source.slice(start);
  const prefix = before.length > 0 && !/[\r\n]$/.test(before) && !/^[\r\n]/.test(inserting) ? '\n' : '';
  const suffix = after.length > 0 && !/[\r\n]$/.test(inserting) && !/^[\r\n]/.test(after) ? '\n' : '';
  const inserted = prefix + inserting + suffix;
  const value = before + inserted + after;
  const caret = before.length + prefix.length + inserting.length;
  return { value, selectionStart: caret, selectionEnd: caret, previous };
}

/** Restore the pre-insert snapshot only in the same context while the draft still matches the post-insert value; otherwise no-op. */
export function undoMagicPromptInsertion(
  insertion: MagicPromptInsertion,
  currentValue: string,
  currentSelectionStart: number,
  currentSelectionEnd: number,
  sameContext = true,
): { applied: boolean; value: string; selectionStart: number; selectionEnd: number } {
  if (sameContext && currentValue === insertion.value) {
    return {
      applied: true,
      value: insertion.previous.value,
      selectionStart: insertion.previous.selectionStart,
      selectionEnd: insertion.previous.selectionEnd,
    };
  }
  return { applied: false, value: currentValue, selectionStart: currentSelectionStart, selectionEnd: currentSelectionEnd };
}

export function filterMagicPrompts(prompts: readonly MagicPrompt[], query: string): MagicPrompt[] {
  const needle = String(query ?? '').trim().toLowerCase();
  if (!needle) return [...prompts];
  return prompts.filter(prompt => [prompt.title, prompt.commandName, prompt.description ?? '', prompt.category ?? '', prompt.sourcePath]
    .some(value => value.toLowerCase().includes(needle)));
}

export interface MagicPromptPickerState {
  open: boolean;
  loading: boolean;
  error: string;
  prompts: MagicPrompt[];
  warning: string;
  query: string;
  activeId: string;
}

export interface MagicPromptPickerOptions {
  discover(): Promise<MagicPromptCatalog>;
  contextKey(): string;
  onChange?(state: MagicPromptPickerState): void;
}

/** DOM-free state controller for the picker. A generation counter discards stale discovery results. */
export class MagicPromptPickerModel {
  private current: MagicPromptPickerState = { open: false, loading: false, error: '', prompts: [], warning: '', query: '', activeId: '' };
  private context = '';
  private generation = 0;
  private loadingPromise: Promise<void> | undefined;
  private loadingKey = '';
  private readonly options: MagicPromptPickerOptions;

  constructor(options: MagicPromptPickerOptions) {
    this.options = options;
    this.context = options.contextKey();
  }

  get state(): MagicPromptPickerState { return this.current; }

  private update(patch: Partial<MagicPromptPickerState>): void {
    this.current = { ...this.current, ...patch };
    this.options.onChange?.(this.current);
  }

  private resetForContext(key: string): void {
    this.context = key;
    this.current = { ...this.current, prompts: [], warning: '', error: '', activeId: '', query: '' };
  }

  open(): Promise<void> {
    const key = this.options.contextKey();
    if (this.current.open && key === this.context) return this.loadingPromise ?? Promise.resolve();
    if (key !== this.context) {
      this.generation++;
      this.resetForContext(key);
    }
    if (!this.current.open) this.update({ open: true });
    return this.load(false);
  }

  close(): void {
    if (!this.current.open && !this.loadingPromise) return;
    this.generation++;
    this.loadingPromise = undefined;
    this.loadingKey = '';
    this.update({ open: false, loading: false });
  }

  refresh(force = false): Promise<void> {
    return this.load(force);
  }

  load(force = false): Promise<void> {
    const key = this.options.contextKey();
    if (key !== this.context) {
      this.generation++;
      this.resetForContext(key);
    }
    if (!force && this.loadingPromise && this.loadingKey === key) return this.loadingPromise;
    const generation = ++this.generation;
    this.loadingKey = key;
    this.update({ loading: true, error: '' });
    let discovery: Promise<MagicPromptCatalog>;
    try { discovery = Promise.resolve(this.options.discover()); }
    catch (error) { discovery = Promise.reject(error); }
    const promise: Promise<void> = discovery.then(catalog => {
      if (generation !== this.generation) return;
      if (this.options.contextKey() !== key) {
        this.generation++;
        this.loadingPromise = undefined;
        this.loadingKey = '';
        this.context = this.options.contextKey();
        this.current = { ...this.current, loading: false, error: '', prompts: [], warning: '', query: '', activeId: '' };
        this.options.onChange?.(this.current);
        return;
      }
      const prompts = Array.isArray(catalog?.prompts)
        ? catalog.prompts.filter(prompt => prompt && typeof prompt.id === 'string' && typeof prompt.title === 'string')
        : [];
      const warning = Array.isArray(catalog?.warnings)
        ? catalog.warnings.map(item => item ? (item.path ? `${item.path}: ${item.message}` : String(item.message ?? '')) : '').filter(Boolean).join('\n')
        : '';
      const matches = filterMagicPrompts(prompts, this.current.query);
      const activeId = matches.some(prompt => prompt.id === this.current.activeId) ? this.current.activeId : matches[0]?.id ?? '';
      this.update({ loading: false, error: '', prompts, warning, activeId });
    }, error => {
      if (generation !== this.generation) return;
      this.update({ loading: false, error: errorMessage(error), prompts: [], warning: '', activeId: '' });
    }).finally(() => {
      if (this.loadingPromise === promise) {
        this.loadingPromise = undefined;
        this.loadingKey = '';
      }
    });
    this.loadingPromise = promise;
    return promise;
  }

  setQuery(query: string): void {
    const value = String(query ?? '');
    const matches = filterMagicPrompts(this.current.prompts, value);
    const activeId = matches.some(prompt => prompt.id === this.current.activeId) ? this.current.activeId : matches[0]?.id ?? '';
    if (value === this.current.query && activeId === this.current.activeId) return;
    this.update({ query: value, activeId });
  }

  select(id: string): void {
    if (id === this.current.activeId) return;
    if (!this.current.prompts.some(prompt => prompt.id === id)) return;
    this.update({ activeId: id });
  }
}

export interface MagicPromptsMountOptions {
  contextKey(): string;
  discover(): Promise<MagicPromptCatalog>;
  notify?(message: string, undo?: () => void): void;
  onDraftChange?(): void;
}

export interface MagicPromptsHandle {
  open(): void;
  close(): void;
  toggle(): void;
  refresh(force?: boolean): void;
  isOpen(): boolean;
  dispose(): void;
}

const KIND_LABELS: Record<MagicPromptSourceKind, string> = {
  github: 'GitHub',
  prompts: 'Project',
  claude: 'Claude',
  custom: 'Custom',
};

/** Browser picker: previews project-local prompts and inserts their content as plain text. */
export function mountMagicPrompts(textarea: HTMLTextAreaElement, options: MagicPromptsMountOptions): MagicPromptsHandle {
  const panel = document.createElement('section');
  panel.className = 'magic-prompts floating-menu';
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-label', 'Magic Prompts');
  panel.innerHTML = `<div class="magic-prompts-header"><span class="magic-prompts-logo">${icon('spark')}</span><span class="magic-prompts-heading">Magic Prompts</span><button type="button" class="icon-button magic-prompts-refresh" aria-label="Refresh magic prompts" title="Refresh magic prompts">${icon('refresh')}</button></div><label class="magic-prompts-search">${icon('search')}<input type="search" aria-label="Search magic prompts" placeholder="Search magic prompts…" autocomplete="off" spellcheck="false" maxlength="200" role="combobox" aria-autocomplete="list" aria-expanded="true"></label><div class="magic-prompts-body"><div class="magic-prompts-list" role="listbox" aria-label="Available magic prompts"></div><div class="magic-prompts-preview" role="group" aria-label="Prompt preview"><span class="magic-prompts-preview-title"></span><span class="magic-prompts-preview-meta"></span><pre class="magic-prompts-content" tabindex="0" aria-label="Selected prompt content"></pre></div></div><p class="magic-prompts-status" role="status" aria-live="polite"></p><p class="magic-prompts-warning" role="status" aria-live="polite" hidden></p><div class="magic-prompts-actions"><button type="button" class="secondary-button" data-magic-prompts-action="close">Close</button><button type="button" class="primary-button" data-magic-prompts-action="insert" disabled>Insert</button></div>`;
  const list = panel.querySelector<HTMLElement>('.magic-prompts-list')!;
  list.id = `magic-prompts-${++nextMagicPromptPickerId}`;
  const search = panel.querySelector<HTMLInputElement>('input[type="search"]')!;
  search.setAttribute('aria-controls', list.id);
  const status = panel.querySelector<HTMLElement>('.magic-prompts-status')!;
  const warning = panel.querySelector<HTMLElement>('.magic-prompts-warning')!;
  const previewTitle = panel.querySelector<HTMLElement>('.magic-prompts-preview-title')!;
  const previewMeta = panel.querySelector<HTMLElement>('.magic-prompts-preview-meta')!;
  const previewContent = panel.querySelector<HTMLElement>('.magic-prompts-content')!;
  const refreshButton = panel.querySelector<HTMLButtonElement>('.magic-prompts-refresh')!;
  const insertButton = panel.querySelector<HTMLButtonElement>('[data-magic-prompts-action="insert"]')!;
  const closeButton = panel.querySelector<HTMLButtonElement>('[data-magic-prompts-action="close"]')!;
  const rows = new Map<string, HTMLButtonElement>();
  let opened = false, disposed = false, composing = false, openContext = '', positionFrame = 0, rowId = 0;

  const trigger = (): HTMLElement | null => textarea.closest('form')?.querySelector<HTMLElement>('[data-action="magic-prompts"]') ?? null;
  const contextChanged = (): boolean => options.contextKey() !== openContext;
  const visiblePrompts = (): MagicPrompt[] => filterMagicPrompts(model.state.prompts, model.state.query);
  const selectedPrompt = (): MagicPrompt | undefined => {
    const id = model.state.activeId;
    return visiblePrompts().find(prompt => prompt.id === id) ?? model.state.prompts.find(prompt => prompt.id === id);
  };

  function syncTrigger(): void {
    const button = trigger();
    if (button) button.setAttribute('aria-expanded', String(opened));
  }

  function position(): void {
    positionFrame = 0;
    if (!opened || disposed) return;
    if (!textarea.isConnected) { close(false); return; }
    const viewport = window.visualViewport;
    const leftEdge = (viewport?.offsetLeft ?? 0) + 12, topEdge = (viewport?.offsetTop ?? 0) + 12;
    const width = Math.max(0, (viewport?.width ?? innerWidth) - 24), height = Math.max(0, (viewport?.height ?? innerHeight) - 24);
    const composer = textarea.closest('.composer') ?? textarea;
    const rect = composer.getBoundingClientRect();
    const above = rect.top - topEdge - 8;
    panel.style.width = `${Math.min(620, width)}px`;
    panel.style.maxHeight = `${Math.min(460, above >= 160 ? above : height)}px`;
    panel.style.left = `${Math.max(leftEdge, Math.min(rect.left, leftEdge + width - panel.offsetWidth))}px`;
    panel.style.top = `${Math.max(topEdge, Math.min(rect.top - panel.offsetHeight - 8, topEdge + height - panel.offsetHeight))}px`;
    panel.dataset.placement = 'above';
  }

  function schedulePosition(event?: Event): void {
    if (event?.target instanceof Node && panel.contains(event.target)) return;
    if (opened && !positionFrame) positionFrame = requestAnimationFrame(position);
  }

  function setActive(id: string, scroll = false): void {
    for (const [key, row] of rows) row.setAttribute('aria-selected', String(key === id && !row.hidden));
    const row = rows.get(id);
    if (row && !row.hidden) {
      search.setAttribute('aria-activedescendant', row.id);
      if (scroll) row.scrollIntoView({ block: 'nearest' });
    } else search.removeAttribute('aria-activedescendant');
  }

  function render(): void {
    if (!opened) return;
    const state = model.state;
    const visible = visiblePrompts();
    const visibleIds = new Set(visible.map(prompt => prompt.id));
    for (const [id, row] of rows) if (!visibleIds.has(id)) { row.remove(); rows.delete(id); }
    let previous: HTMLElement | null = null;
    for (const prompt of visible) {
      let row = rows.get(prompt.id);
      if (!row) {
        row = document.createElement('button');
        row.type = 'button'; row.tabIndex = -1;
        row.className = 'magic-prompts-option';
        row.id = `${list.id}-option-${++rowId}`;
        row.dataset.promptId = prompt.id;
        row.setAttribute('role', 'option');
        row.title = prompt.sourcePath;
        const copy = document.createElement('span'); copy.className = 'magic-prompts-option-copy';
        const title = document.createElement('span'); title.className = 'magic-prompts-option-title'; title.textContent = prompt.title;
        const meta = document.createElement('span'); meta.className = 'magic-prompts-option-meta';
        if (prompt.category) { const category = document.createElement('span'); category.className = 'magic-prompts-category'; category.textContent = prompt.category; meta.append(category); }
        const source = document.createElement('span'); source.className = 'magic-prompts-source';
        source.textContent = `${KIND_LABELS[prompt.sourceKind]} · ${prompt.sourcePath}`;
        meta.append(source);
        copy.append(title, meta);
        if (prompt.description) { const description = document.createElement('span'); description.className = 'magic-prompts-description'; description.textContent = prompt.description; copy.append(description); }
        row.append(copy);
        rows.set(prompt.id, row);
      }
      row.hidden = false;
      const next: ChildNode | null = previous ? previous.nextSibling : list.firstChild;
      if (next !== row) list.insertBefore(row, next);
      previous = row;
    }
    setActive(visible.some(prompt => prompt.id === state.activeId) ? state.activeId : visible[0]?.id ?? '');
    refreshButton.disabled = state.loading;
    refreshButton.setAttribute('aria-label', state.error ? 'Retry magic prompts' : 'Refresh magic prompts');
    refreshButton.title = state.error ? 'Retry magic prompts' : 'Refresh magic prompts';
    list.setAttribute('aria-busy', String(state.loading));
    if (search.value !== state.query) search.value = state.query;
    status.textContent = state.loading
      ? 'Loading magic prompts…'
      : state.error
        ? state.error
        : !state.prompts.length
          ? 'No magic prompts found in this project.'
          : !visible.length
            ? `No magic prompts match “${state.query.trim()}”.`
            : `${visible.length}${visible.length < state.prompts.length ? ` of ${state.prompts.length}` : ''} prompt${state.prompts.length === 1 ? '' : 's'}`;
    warning.hidden = !state.warning;
    warning.textContent = state.warning;
    const selected = selectedPrompt();
    previewTitle.textContent = selected?.title ?? '';
    previewMeta.textContent = selected ? `${KIND_LABELS[selected.sourceKind]} · ${selected.sourcePath}${selected.category ? ` · ${selected.category}` : ''}` : '';
    previewContent.textContent = selected?.content ?? '';
    insertButton.disabled = !selected;
    position();
  }

  const model = new MagicPromptPickerModel({
    discover: options.discover,
    contextKey: options.contextKey,
    onChange: () => { if (opened) render(); },
  });

  function close(restoreFocus = false): void {
    if (!opened && !panel.isConnected) return;
    opened = false;
    cancelAnimationFrame(positionFrame); positionFrame = 0;
    model.close();
    hidePanel(panel);
    syncTrigger();
    if (restoreFocus && textarea.isConnected) textarea.focus({ preventScroll: true });
  }

  function open(): void {
    if (disposed || !textarea.isConnected) return;
    if (opened) {
      if (contextChanged()) { openContext = options.contextKey(); void model.refresh(true); }
      search.focus({ preventScroll: true });
      return;
    }
    opened = true;
    openContext = options.contextKey();
    (textarea.closest('dialog[open]') ?? document.body).append(panel);
    syncTrigger();
    search.value = '';
    render();
    void model.open();
    position();
    showPanel(panel, textarea);
    search.focus({ preventScroll: true });
  }

  function toggle(): void {
    if (opened) close(true); else open();
  }

  function refresh(force = false): void {
    if (disposed) return;
    if (opened) openContext = options.contextKey();
    void model.refresh(force);
  }

  function insertSelected(): void {
    const prompt = selectedPrompt();
    if (!prompt) return;
    const insertionContext = options.contextKey();
    const next = insertMagicPrompt(textarea.value, textarea.selectionStart, textarea.selectionEnd, prompt.content);
    textarea.value = next.value;
    textarea.setSelectionRange(next.selectionStart, next.selectionEnd);
    textarea.dispatchEvent(new Event('input', { bubbles: true }));
    options.onDraftChange?.();
    const undo = (): void => {
      if (disposed || !textarea.isConnected) return;
      const sameContext = options.contextKey() === insertionContext;
      if (!sameContext) return;
      const result = undoMagicPromptInsertion(next, textarea.value, textarea.selectionStart, textarea.selectionEnd, sameContext);
      if (!result.applied) return;
      textarea.value = result.value;
      textarea.setSelectionRange(result.selectionStart, result.selectionEnd);
      textarea.dispatchEvent(new Event('input', { bubbles: true }));
      options.onDraftChange?.();
      textarea.focus({ preventScroll: true });
    };
    options.notify?.('Prompt inserted', undo);
    close();
    textarea.focus({ preventScroll: true });
  }

  function keydown(event: KeyboardEvent): void {
    if (!opened || disposed || isImeKey(event) || composing || event.defaultPrevented) return;
    if (event.key === 'Escape') {
      event.preventDefault(); event.stopPropagation();
      close(true);
      return;
    }
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      if (event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.target instanceof HTMLTextAreaElement) return;
      const visible = visiblePrompts();
      if (!visible.length) return;
      event.preventDefault(); event.stopPropagation();
      const current = visible.findIndex(prompt => prompt.id === model.state.activeId);
      const next = visible[(current + (event.key === 'ArrowDown' ? 1 : -1) + visible.length) % visible.length];
      model.select(next.id);
      setActive(next.id, true);
      return;
    }
    if (event.key === 'Enter') {
      if (event.target instanceof HTMLTextAreaElement) return;
      if (event.target instanceof Element && event.target.closest('button') && !event.target.closest('[data-prompt-id]')) return;
      event.preventDefault(); event.stopPropagation();
      insertSelected();
    }
  }

  function onListClick(event: MouseEvent): void {
    const row = (event.target as Element).closest<HTMLElement>('[data-prompt-id]');
    if (row?.dataset.promptId) model.select(row.dataset.promptId);
  }

  function onListDoubleClick(event: MouseEvent): void {
    const row = (event.target as Element).closest<HTMLElement>('[data-prompt-id]');
    if (row?.dataset.promptId) {
      model.select(row.dataset.promptId);
      insertSelected();
    }
  }

  function onPointerDown(event: PointerEvent): void {
    if (!opened) return;
    if (event.target instanceof Node && panel.contains(event.target)) return;
    if (event.target instanceof Element && event.target.closest('[data-action="magic-prompts"]')) return;
    close(false);
  }

  function onSearchInput(): void { model.setQuery(search.value); }
  function onSearchCompositionStart(): void { composing = true; }
  function onSearchCompositionEnd(): void { composing = false; }
  function onTextareaKeydown(event: KeyboardEvent): void {
    if (!opened || isImeKey(event)) return;
    if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); close(true); }
  }
  function onWindowFocus(): void {
    if (opened && !disposed && contextChanged()) {
      openContext = options.contextKey();
      void model.refresh(true);
    }
  }

  search.addEventListener('input', onSearchInput);
  search.addEventListener('compositionstart', onSearchCompositionStart);
  search.addEventListener('compositionend', onSearchCompositionEnd);
  panel.addEventListener('keydown', keydown);
  list.addEventListener('click', onListClick);
  list.addEventListener('dblclick', onListDoubleClick);
  refreshButton.addEventListener('click', () => { void model.refresh(true); });
  closeButton.addEventListener('click', () => close(true));
  insertButton.addEventListener('click', insertSelected);
  textarea.addEventListener('keydown', onTextareaKeydown);
  document.addEventListener('pointerdown', onPointerDown, true);
  window.addEventListener('focus', onWindowFocus);
  window.addEventListener('resize', schedulePosition);
  window.addEventListener('scroll', schedulePosition, true);
  window.visualViewport?.addEventListener('resize', schedulePosition);
  window.visualViewport?.addEventListener('scroll', schedulePosition);
  const resize = new ResizeObserver(() => schedulePosition());
  resize.observe(textarea.closest('.composer') ?? textarea);

  return {
    open,
    close: () => close(false),
    toggle,
    refresh,
    isOpen: () => opened,
    dispose() {
      if (disposed) return;
      disposed = true;
      close(false);
      resize.disconnect();
      search.removeEventListener('input', onSearchInput);
      search.removeEventListener('compositionstart', onSearchCompositionStart);
      search.removeEventListener('compositionend', onSearchCompositionEnd);
      panel.removeEventListener('keydown', keydown);
      list.removeEventListener('click', onListClick);
      list.removeEventListener('dblclick', onListDoubleClick);
      textarea.removeEventListener('keydown', onTextareaKeydown);
      document.removeEventListener('pointerdown', onPointerDown, true);
      window.removeEventListener('focus', onWindowFocus);
      window.removeEventListener('resize', schedulePosition);
      window.removeEventListener('scroll', schedulePosition, true);
      window.visualViewport?.removeEventListener('resize', schedulePosition);
      window.visualViewport?.removeEventListener('scroll', schedulePosition);
      rows.clear();
    },
  };
}

let nextMagicPromptPickerId = 0;
