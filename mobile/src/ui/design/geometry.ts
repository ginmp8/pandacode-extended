// Pure geometry and ordering for the Design viewer (src/app/design.tsx): the preview is a PNG the
// computer rendered at `scale` pixels per CSS pixel and the phone shows at `shownWidth` points, so
// a tap maps to the artboard's CSS pixels (what a comment stores) and a comment's box maps back to
// a pin. No React Native here, so tests/design.test.ts runs it in node.
import type { Bbox, DesignComment } from '../../connect/api/design.ts';
import { utf8Length } from '../../store/files.ts';

export interface PreviewSize { width: number; height: number; scale: number }
export interface Point { x: number; y: number }

/** CSS pixels per shown point. */
const cssPerPoint = (size: PreviewSize, shownWidth: number) => size.width / shownWidth / size.scale;

/** A tap on the shown preview → the artboard's CSS pixels, rounded and kept on the artboard. */
export function tapToArtboard(tap: Point, size: PreviewSize, shownWidth: number): Point {
  if (!(shownWidth > 0) || !(size.width > 0) || !(size.scale > 0)) return { x: 0, y: 0 };
  const ratio = cssPerPoint(size, shownWidth);
  const clamp = (n: number, max: number) => Math.round(Math.min(Math.max(n, 0), max));
  return { x: clamp(tap.x * ratio, size.width / size.scale), y: clamp(tap.y * ratio, size.height / size.scale) };
}

/** Preserve the older host's centre anchor; inset the disc within the preview when space permits. */
export function pinPoint(bbox: Bbox, size: PreviewSize, shownWidth: number, inset = 0): Point | null {
  if (!(shownWidth > 0) || !(size.width > 0) || !(size.scale > 0)) return null;
  const ratio = cssPerPoint(size, shownWidth);
  const x = (bbox.x + bbox.width / 2) / ratio;
  const y = (bbox.y + bbox.height / 2) / ratio;
  const shownHeight = (size.height / size.width) * shownWidth;
  if (!Number.isFinite(x) || !Number.isFinite(y) || x < 0 || y < 0 || x > shownWidth || y > shownHeight) return null;
  const clamp = (n: number, max: number) => Math.min(Math.max(n, Math.min(inset, max / 2)), Math.max(max - inset, max / 2));
  return { x: clamp(x, shownWidth), y: clamp(y, shownHeight) };
}

/** The row's label for a comment whose box the rendered preview doesn't reach. */
export const OUTSIDE_PREVIEW = 'Outside preview';

/** True when a comment's stored `artboard` is the board the screen was opened on. A route naming `home.html` matches
 *  only that spelling; a bare stem (`home`, `Home`) matches its `.html` file ignoring case, as the host resolves it. */
export function onBoard(artboard: string, route: string): boolean {
  if (artboard === route) return true;
  return !route.endsWith('.html') && artboard.toLowerCase() === `${route}.html`.toLowerCase();
}

/** Valid host positions can be converted to safe, positive pin numbers. */
function commentIndex(comment: DesignComment): number | undefined {
  const index = comment.index;
  return typeof index === 'number' && Number.isSafeInteger(index) && index >= 0 && index < Number.MAX_SAFE_INTEGER ? index : undefined;
}

/** comments.json order: indexed first, then oldest first for older hosts. */
function fileOrder(a: DesignComment, b: DesignComment): number {
  const ai = commentIndex(a), bi = commentIndex(b);
  if (ai !== undefined && bi !== undefined && ai !== bi) return ai - bi;
  if (ai !== undefined && bi === undefined) return -1;
  if (ai === undefined && bi !== undefined) return 1;
  return a.createdAt - b.createdAt || a.id.localeCompare(b.id);
}

/** Keep host file positions; fallback labels cover only loaded comments and never reuse a reserved number. */
export function commentNumbers(comments: readonly DesignComment[]): Map<string, number> {
  const ordered = [...comments].sort(fileOrder);
  const reserved = new Set(ordered.flatMap(c => { const index = commentIndex(c); return index === undefined ? [] : [index + 1]; }));
  const used = new Set<number>();
  return new Map(ordered.map((c, i) => {
    const index = commentIndex(c);
    let number = index === undefined ? i + 1 : index + 1;
    if (index === undefined || used.has(number)) {
      number = i + 1;
      while (reserved.has(number) || used.has(number)) number++;
    }
    used.add(number);
    return [c.id, number];
  }));
}

/** One artboard's comments as the viewer lists them, open first then oldest, with stable numbers. */
export function threadOrder(comments: readonly DesignComment[], artboard: string): (DesignComment & { number: number })[] {
  const numbers = commentNumbers(comments);
  return comments
    .filter(c => onBoard(c.artboard, artboard))
    .sort((a, b) => Number(a.status === 'resolved') - Number(b.status === 'resolved') || a.createdAt - b.createdAt)
    .map(c => ({ ...c, number: numbers.get(c.id) ?? 0 }));
}

/** Whether "Hide resolved" is on per board, for this app session only (default: show). */
const hiddenResolved = new Set<string>();
export const resolvedHidden = (board: string) => hiddenResolved.has(board);
export function setResolvedHidden(board: string, hide: boolean): void {
  if (hide) hiddenResolved.add(board); else hiddenResolved.delete(board);
}

/** "home.html" → "home". */
export const artboardTitle = (name: string) => name.replace(/\.html$/, '');

/** "just now", "4 min ago", "2 h ago", "3 d ago", as desktop's `relativeTime` (design-canvas-rail.ts). */
export function relativeTime(at: number, now: number): string {
  const seconds = Math.max(0, Math.round((now - at) / 1000));
  if (seconds < 45) return 'just now';
  const minutes = Math.max(1, Math.round(seconds / 60));
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  return hours < 24 ? `${hours} h ago` : `${Math.round(hours / 24)} d ago`;
}

/** The artboard row's subtitle: when it was last edited (hosts that send `editedAt`) and its open comments. */
export function artboardSubtitle(open: number, editedAt: number | undefined, now = Date.now()): string {
  const edited = editedAt !== undefined && Number.isFinite(editedAt) && editedAt > 0 ? `Edited ${relativeTime(editedAt, now)}` : '';
  const comments = open > 0 ? `${open} open` : edited ? '' : 'No open comments';
  return [edited, comments].filter(Boolean).join(' · ');
}

/** What a phone pin names to the agent, said plainly in the thread list. */
export function whereLabel(comment: DesignComment): string {
  const at = `x ${Math.round(comment.bbox.x + comment.bbox.width / 2)}, y ${Math.round(comment.bbox.y + comment.bbox.height / 2)}`;
  return comment.selector === 'body' ? at : `${comment.selector} · ${at}`;
}

/** The comments drawn as pins on the preview: only open ones, as desktop's `commentMarksHtml` draws them. Resolved
 *  comments stay in the list (unless hidden there) but leave the preview. */
export const pinnedComments = <T extends Pick<DesignComment, 'status'>>(thread: readonly T[]): T[] =>
  thread.filter(c => c.status === 'open');

/** A pin's and row's accessible name, e.g. "Comment 2: Make the button bigger" or "Comment 3, resolved: …". */
export const commentLabel = (comment: { number: number; text: string; status?: DesignComment['status'] }) =>
  `Comment ${comment.number}${comment.status === 'resolved' ? ', resolved' : ''}: ${comment.text}`;

/** Where a board lives: its computer, project and task checkout. Same-named boards elsewhere keep their own shape. */
export interface AspectScope { device: string; projectId?: string; sessionId?: string }
/** The aspect (height / width) last drawn for each board, so a revisit reserves the right shape at once. */
const lastAspect = new Map<string, number>();
/** The most boards whose aspect is remembered. */
const MAX_REMEMBERED = 200;
const validAspect = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n) && n > 0;
// JSON, so a slash in a project or board name can't make two places share a key.
const aspectKey = (scope: AspectScope, board: string) => JSON.stringify([scope.device, scope.projectId ?? '', scope.sessionId ?? '', board]);

export function rememberAspect(scope: AspectScope, board: string, aspect: number): void {
  if (!validAspect(aspect)) return;
  const key = aspectKey(scope, board);
  lastAspect.delete(key);
  lastAspect.set(key, aspect);
  if (lastAspect.size > MAX_REMEMBERED) lastAspect.delete(lastAspect.keys().next().value as string);
}
export const rememberedAspect = (scope: AspectScope, board: string) => lastAspect.get(aspectKey(scope, board));

/**
 * The preview's aspect (height / width): the loaded image's, else the size the host reported for the render, else the
 * last one drawn for this board, else square.
 */
export function previewAspect(
  pixels: { width: number; height: number } | null | undefined,
  reported: { width?: number; height?: number } | null | undefined,
  remembered: number | undefined,
): number {
  if (pixels && validAspect(pixels.width) && validAspect(pixels.height)) return pixels.height / pixels.width;
  if (reported && validAspect(reported.width) && validAspect(reported.height)) return reported.height / reported.width;
  return validAspect(remembered) ? remembered : 1;
}

/** Android's zoom steps, where the preview can't pinch. */
export const ZOOM_STEPS = [1, 2, 3] as const;
/** The step after `zoom`, wrapping back to fit. */
export const nextZoom = (zoom: number) => ZOOM_STEPS[(ZOOM_STEPS.indexOf(zoom as 1 | 2 | 3) + 1) % ZOOM_STEPS.length];

/** Leave room for the Zoom button and page scrolling, even for a tall board at 1×. */
export const androidPreviewHeight = (fittedHeight: number, windowHeight: number) => Math.min(fittedHeight, windowHeight / 2);

/** The host accepts at most 4,000 UTF-8 bytes of trimmed comment text. */
export const MAX_COMMENT_BYTES = 4000;
/** The composer shows what is left once this few bytes remain. */
const COMMENT_BYTES_HINT = 400;

export interface CommentLimit { bytes: number; remaining: number; over: boolean; hint?: string }
/** The trimmed comment against the computer's byte limit, with a hint near or past it. */
export function commentLimit(text: string): CommentLimit {
  const bytes = utf8Length(text.trim());
  const remaining = MAX_COMMENT_BYTES - bytes;
  if (remaining < 0) {
    return { bytes, remaining, over: true, hint: `${-remaining} ${-remaining === 1 ? 'byte' : 'bytes'} over the ${MAX_COMMENT_BYTES}-byte limit. Emoji and many non-Latin letters count as several bytes each.` };
  }
  return { bytes, remaining, over: false, ...(remaining <= COMMENT_BYTES_HINT ? { hint: `${remaining} ${remaining === 1 ? 'byte' : 'bytes'} left` } : {}) };
}

type NumberedComment = ReturnType<typeof threadOrder>[number];
type PinGroup = { at: Point; comments: NumberedComment[]; kind: DesignComment['status']; selected: boolean };

/** Overlapping tap areas share a button. Coordinates are on the drawn preview before native pinch zoom. */
export function groupPins(
  thread: readonly NumberedComment[], pointOf: (comment: NumberedComment) => Point | null,
  selected: string | null, tapTarget: number, pinchZoom = 1,
): PinGroup[] {
  const byNumber = (a: NumberedComment, b: NumberedComment) => a.number - b.number || a.id.localeCompare(b.id);
  const remaining = new Set([...thread].sort(byNumber).flatMap(comment => {
    const at = pointOf(comment);
    return at ? [{ at, comment }] : [];
  }));
  const distance = tapTarget / pinchZoom;
  const groups: PinGroup[] = [];
  for (const first of remaining) {
    remaining.delete(first);
    // Follow chains of overlapping hit rectangles, keeping the lowest-numbered pin as the anchor.
    const members = [first];
    for (const { at } of members) {
      for (const next of remaining) {
        if (Math.abs(at.x - next.at.x) < distance && Math.abs(at.y - next.at.y) < distance) {
          remaining.delete(next);
          members.push(next);
        }
      }
    }
    const comments = members.map(member => member.comment).sort(byNumber);
    groups.push({
      at: first.at, comments,
      kind: comments.some(c => c.status === 'open') ? 'open' : 'resolved',
      selected: comments.some(c => c.id === selected),
    });
  }
  // Draw resolved groups first and selection last within each status.
  return groups.sort((a, b) =>
    Number(a.kind === 'open') - Number(b.kind === 'open') || Number(a.selected) - Number(b.selected));
}

export const pinGroupLabel = (comments: readonly NumberedComment[]) =>
  comments.length === 1 ? commentLabel(comments[0]) : `${comments.length} comments: ${comments.map(c => c.number).join(', ')}`;

/**
 * The preview's scroll offset that centres a pin, kept inside the content. `at` is the pin on the unzoomed
 * drawn preview, `zoom` the pinch zoom (1 when the content is already drawn at its zoomed size), `view` the
 * visible window and `content` the drawn content before pinch zoom.
 */
export function pinScrollOffset(at: Point, zoom: number, view: { width: number; height: number }, content: { width: number; height: number }): Point {
  const z = zoom > 0 && Number.isFinite(zoom) ? zoom : 1;
  const centre = (pin: number, window: number, length: number) =>
    Math.round(Math.min(Math.max(pin * z - window / 2, 0), Math.max(length * z - window, 0)));
  return { x: centre(at.x, view.width, content.width), y: centre(at.y, view.height, content.height) };
}
