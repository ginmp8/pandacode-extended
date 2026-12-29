import { writeFile } from 'node:fs/promises';
import type { Page, Request, TestInfo } from '@playwright/test';

// This is a failure diagnostic for synthetic preview tests, not a product verdict.
// Only fixed enums and bounded integer counts leave the browser.
export const CAPTURE_HEALTH_NAME = 'capture-health.json';
export const MAX_COUNT = 500;
export const MAX_BYTES = 1024;
const PROBE_TIMEOUT_MS = 1500;

const PHASES = ['before-navigation', 'navigating', 'ready'] as const;
const REASONS = ['none', 'navigation', 'malformed', 'absent', 'timeout', 'page-gone', 'oversized'] as const;
const VERDICTS = ['healthy', 'unhealthy', 'unconfirmed', 'not-checked'] as const;
type Phase = typeof PHASES[number];
type Reason = typeof REASONS[number];
type Verdict = typeof VERDICTS[number];

interface Counts {
  fonts: { requested: number; loaded: number; pending: number; failed: number; unknown: number; noMatchingFace: number };
  stylesheets: { ok: number; httpError: number; requestFailed: number; pending: number; loaded: number; unknown: number };
  images: { loaded: number; broken: number; pending: number; unknown: number };
}
export interface CaptureHealth extends Counts { version: 1; phase: Phase; reason: Reason; verdict: Verdict }

interface DomProbe { fonts: Counts['fonts']; images: Counts['images']; sheets: { loaded: number; unknown: number } }
interface NetworkCounts { ok: number; httpError: number; requestFailed: number; pending: number }
interface CaptureState { phase: Phase; epoch: number; net: NetworkCounts; overflow: boolean }

const state = new WeakMap<Page, CaptureState>();
const emptyNet = (): NetworkCounts => ({ ok: 0, httpError: 0, requestFailed: 0, pending: 0 });
const emptyFonts = (): Counts['fonts'] => ({ requested: 0, loaded: 0, pending: 0, failed: 0, unknown: 0, noMatchingFace: 0 });
const emptyImages = (): Counts['images'] => ({ loaded: 0, broken: 0, pending: 0, unknown: 0 });

export function trackCapture(page: Page): void {
  if (state.has(page)) return;
  const current: CaptureState = { phase: 'before-navigation', epoch: 0, net: emptyNet(), overflow: false };
  state.set(page, current);
  // A request is counted once at terminal status, even if Chromium emits both a
  // 404 response and requestfailed for the same rejected stylesheet.
  const requests = new WeakMap<Request, { epoch: number; status?: number }>();
  const bump = (key: keyof NetworkCounts) => {
    if (current.net[key] === MAX_COUNT) current.overflow = true;
    else current.net[key]++;
  };
  page.on('framenavigated', frame => {
    if (frame !== page.mainFrame()) return;
    current.phase = 'navigating';
    current.epoch++;
    current.net = emptyNet();
    current.overflow = false;
  });
  page.on('request', request => {
    if (request.resourceType() !== 'stylesheet') return;
    requests.set(request, { epoch: current.epoch });
    bump('pending');
  });
  page.on('response', response => {
    const observed = requests.get(response.request());
    if (observed) observed.status = response.status();
  });
  const settle = (request: Request, failed: boolean) => {
    const observed = requests.get(request);
    requests.delete(request);
    if (!observed || observed.epoch !== current.epoch) return;
    current.net.pending = Math.max(0, current.net.pending - 1);
    if (observed.status !== undefined && observed.status >= 400) bump('httpError');
    else if (failed || observed.status === undefined) bump('requestFailed');
    else if ((observed.status >= 200 && observed.status < 300) || observed.status === 304) bump('ok');
  };
  page.on('requestfinished', request => settle(request, false));
  page.on('requestfailed', request => settle(request, true));
}

export function markReady(page: Page): void {
  const current = state.get(page);
  if (current) current.phase = 'ready';
}

const isCount = (v: unknown): v is number => Number.isInteger(v) && (v as number) >= 0 && (v as number) <= MAX_COUNT;
function exactCounts(value: unknown, keys: string[]): boolean {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  return Object.keys(value).length === keys.length && keys.every(k =>
    Object.hasOwn(value, k) && isCount((value as Record<string, unknown>)[k]));
}
export function validateCaptureHealth(value: unknown): value is CaptureHealth {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const v = value as Record<string, unknown>;
  const keys = ['version', 'phase', 'reason', 'verdict', 'fonts', 'stylesheets', 'images'];
  if (Object.keys(v).length !== keys.length || !keys.every(k => Object.hasOwn(v, k)) || v.version !== 1) return false;
  if (!PHASES.includes(v.phase as Phase) || !REASONS.includes(v.reason as Reason) || !VERDICTS.includes(v.verdict as Verdict)) return false;
  if (!exactCounts(v.fonts, Object.keys(emptyFonts())) ||
      !exactCounts(v.stylesheets, [...Object.keys(emptyNet()), 'loaded', 'unknown']) ||
      !exactCounts(v.images, Object.keys(emptyImages()))) return false;
  const h = v as unknown as CaptureHealth;
  const { requested, loaded, pending, failed, unknown, noMatchingFace } = h.fonts;
  if (requested !== loaded + pending + failed + unknown + noMatchingFace) return false;
  if (h.verdict === 'not-checked') {
    if (h.reason === 'none' || Object.values(h.fonts).some(Boolean) ||
        Object.values(h.stylesheets).some(Boolean) || Object.values(h.images).some(Boolean)) return false;
  } else if (h.phase !== 'ready' || h.reason !== 'none' || h.verdict !== verdictOf(h)) return false;
  return Buffer.byteLength(JSON.stringify(h)) <= MAX_BYTES;
}

function notChecked(phase: Phase, reason: Exclude<Reason, 'none'>): CaptureHealth {
  return { version: 1, phase, reason, verdict: 'not-checked', fonts: emptyFonts(),
    stylesheets: { ...emptyNet(), loaded: 0, unknown: 0 }, images: emptyImages() };
}

// Browser function must be self-contained. No DOM text, family names or URLs
// cross evaluate; oversized collections are unknown, not sampled as healthy.
function probeDom(max: number): DomProbe | 'oversized' | null {
  if (!document.body) return null;
  const links = document.querySelectorAll<HTMLLinkElement>('link[rel~=stylesheet]');
  if (document.fonts.size > max || document.images.length > max || links.length > max) return 'oversized';
  const fonts = { requested: 0, loaded: 0, pending: 0, failed: 0, unknown: 0, noMatchingFace: 0 };
  const family = getComputedStyle(document.body).fontFamily.split(',')[0]?.trim().replace(/^["']|["']$/g, '').toLowerCase();
  // Generic CSS families do not request a named web font. For a named family,
  // fonts.check() can be true even when it is absent; require explicit faces.
  // noMatchingFace does not imply the named system font is unavailable.
  const generic = ['serif', 'sans-serif', 'monospace', 'cursive', 'fantasy', 'system-ui', 'ui-serif', 'ui-sans-serif', 'ui-monospace', 'ui-rounded', 'math', 'emoji', 'fangsong'];
  if (family && !generic.includes(family)) {
    fonts.requested = 1;
    const faces = [...document.fonts].filter(face => face.family.replace(/^["']|["']$/g, '').toLowerCase() === family);
    if (!faces.length) fonts.noMatchingFace = 1;
    else if (faces.some(f => f.status === 'error')) fonts.failed = 1;
    else if (faces.some(f => f.status === 'loading')) fonts.pending = 1;
    else if (faces.every(f => f.status === 'loaded')) fonts.loaded = 1;
    else fonts.unknown = 1;
  }
  const images = { loaded: 0, broken: 0, pending: 0, unknown: 0 };
  for (const img of document.images) {
    // An intentionally empty <img> does not prove a failed image request.
    if (!img.currentSrc && !img.getAttribute('src') && !img.getAttribute('srcset')) images.unknown++;
    else if (!img.complete) images.pending++;
    else if (img.naturalWidth === 0) images.broken++;
    else images.loaded++;
  }
  const sheets = { loaded: 0, unknown: 0 };
  for (const link of links) link.sheet ? sheets.loaded++ : sheets.unknown++;
  return { fonts, images, sheets };
}

function verdictOf(h: Pick<CaptureHealth, 'fonts' | 'stylesheets' | 'images'>): Exclude<Verdict, 'not-checked'> {
  // An unhealthy result is an observed resource failure, not proof of a
  // regression. Pending or unverified resources remain explicitly unconfirmed.
  if (h.fonts.failed + h.stylesheets.httpError + h.stylesheets.requestFailed + h.images.broken > 0) return 'unhealthy';
  if (h.fonts.noMatchingFace + h.fonts.pending + h.fonts.unknown + h.stylesheets.pending + h.stylesheets.unknown +
      h.images.pending + h.images.unknown > 0) return 'unconfirmed';
  return 'healthy';
}

export async function collectCaptureHealth(page: Page, probe: typeof probeDom = probeDom): Promise<CaptureHealth> {
  const current = state.get(page);
  if (!current) return notChecked('before-navigation', 'absent');
  const { phase, epoch } = current;
  if (page.isClosed()) return notChecked(phase, 'page-gone');
  if (phase !== 'ready') return notChecked(phase, 'navigation');
  let timer: ReturnType<typeof setTimeout> | undefined;
  const timeout = new Promise<'timeout'>(resolve => { timer = setTimeout(() => resolve('timeout'), PROBE_TIMEOUT_MS); });
  try {
    const result = await Promise.race([page.evaluate(probe, MAX_COUNT), timeout]);
    if (page.isClosed()) return notChecked(current.phase, 'page-gone');
    if (current.epoch !== epoch || current.phase !== 'ready') return notChecked(current.phase, 'navigation');
    if (result === 'timeout') return notChecked(phase, 'timeout');
    if (result === 'oversized' || current.overflow) return notChecked(phase, 'oversized');
    if (result == null) return notChecked(phase, 'absent');
    if (typeof result !== 'object' || !exactCounts(result.fonts, Object.keys(emptyFonts())) ||
        !exactCounts(result.images, Object.keys(emptyImages())) || !exactCounts(result.sheets, ['loaded', 'unknown'])) {
      return notChecked(phase, 'malformed');
    }
    const counts = {
      fonts: result.fonts, images: result.images, stylesheets: { ...current.net, ...result.sheets },
    };
    const health: CaptureHealth = { version: 1, phase, reason: 'none', verdict: verdictOf(counts), ...counts };
    return validateCaptureHealth(health) ? health : notChecked(phase, 'malformed');
  } catch {
    return notChecked(current.phase, page.isClosed() ? 'page-gone' : (current.phase !== 'ready' || current.epoch !== epoch ? 'navigation' : 'malformed'));
  } finally {
    clearTimeout(timer);
  }
}

// A named bounded file in the actual test output directory, not just a reporter
// body. No collector/CI gate changes. Diagnostics never replace an assertion.
export async function attachCaptureHealth(
  info: Pick<TestInfo, 'status' | 'expectedStatus' | 'attach' | 'outputPath'>, page: Page,
): Promise<void> {
  if (info.status === 'skipped' || info.status === info.expectedStatus) return;
  try {
    const health = await collectCaptureHealth(page);
    if (!validateCaptureHealth(health)) return;
    const path = info.outputPath(CAPTURE_HEALTH_NAME);
    await writeFile(path, JSON.stringify(health), { flag: 'wx', mode: 0o600 });
    await info.attach(CAPTURE_HEALTH_NAME, { path, contentType: 'application/json' });
  } catch { /* diagnostics only */ }
}
