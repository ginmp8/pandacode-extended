// Host calls for the `design` feature group (src-tauri/src/remote/methods/design.rs): the Design
// canvas's artboards in a project's or a task's checkout, a rendered preview of one, and comments
// pinned on it. See docs/remote-access.md, "Adding a method".
import { hostCall } from '../client.ts';
import { registerMethods } from '../rpc.ts';
import { assembleData, type DataPage } from '../../store/files.ts';
import type { FileTarget } from './files.ts';

export { commentLimit, MAX_COMMENT_BYTES } from '../../ui/design/geometry.ts';

export const DESIGN_METHODS = registerMethods(['design.list', 'design.read', 'design.preview', 'design.comments', 'design.comment', 'design.resolve'] as const);

export interface Artboard {
  name: string;
  size: number;
  /** The artboard's revision token (a fingerprint, not a time). */
  modified: number;
  /** When the file last changed, in ms since the epoch. Hosts that don't send it get no "Edited …" line. */
  editedAt?: number;
  /** Present when the computer could not read this artboard. */
  error?: string;
}
interface DesignTargetState {
  /** True when the target is an archived task. Older hosts do not send this. */
  archived?: boolean;
}
export interface DesignList extends DesignTargetState {
  artboards: Artboard[];
  /** Open comments per artboard name. */
  open: Record<string, number>;
  /** Whether the computer supports rendering previews (Chrome or Chromium headless). */
  preview: boolean;
  /** True when the design folder holds more artboards than the listing returns. */
  truncated?: boolean;
  /** Host notice explaining truncation or partial listing issues. */
  warning?: string;
}
export interface Bbox { x: number; y: number; width: number; height: number }
export interface DesignComment {
  id: string; artboard: string; selector: string; bbox: Bbox; text: string;
  status: 'open' | 'resolved'; createdAt: number; note?: string;
  /** Position in comments.json, sent by newer hosts on list entries. */
  index?: number;
}
/** A rendered artboard: a `data:` PNG and its pixels per CSS pixel. */
export interface DesignPreview { uri: string; scale: number; width?: number; height?: number }
type PreviewPage = DataPage & { scale?: number; width?: number; height?: number };

const target = (t: FileTarget) => (t.sessionId ? { sessionId: t.sessionId } : { projectId: t.projectId });

const cleanArtboard = ({ editedAt, ...rest }: Artboard): Artboard =>
  ({ ...rest, ...(typeof editedAt === 'number' && Number.isFinite(editedAt) && editedAt > 0 ? { editedAt } : {}) });

export const listDesigns = (deviceId: string, t: FileTarget) => hostCall<DesignList>(deviceId, 'design.list', target(t))
  .then(list => ({ ...list, artboards: Array.isArray(list.artboards) ? list.artboards.map(cleanArtboard) : [] }));

export const listComments = (deviceId: string, t: FileTarget, artboard?: string) =>
  hostCall<{ comments: DesignComment[]; truncated: boolean }>(deviceId, 'design.comments', { ...target(t), ...(artboard ? { artboard } : {}) });

/** The artboard rendered on the computer, fetched in pages. */
export async function previewArtboard(deviceId: string, t: FileTarget, name: string): Promise<DesignPreview> {
  let scale = 1;
  const metadata: Pick<DesignPreview, 'width' | 'height'> = {};
  const uri = await assembleData(async offset => {
    const page = await hostCall<PreviewPage>(deviceId, 'design.preview', { ...target(t), name, offset }, { background: true, timeoutMs: 40_000 });
    if (offset === 0) {
      if (typeof page.scale === 'number' && page.scale > 0) scale = page.scale;
      if (typeof page.width === 'number' && Number.isFinite(page.width) && page.width > 0
        && typeof page.height === 'number' && Number.isFinite(page.height) && page.height > 0) {
        metadata.width = page.width;
        metadata.height = page.height;
      }
    }
    return page;
  });
  return { uri, scale, ...metadata };
}

/** A pin at (`x`, `y`) in the artboard's CSS pixels. */
export const addComment = (deviceId: string, t: FileTarget, artboard: string, x: number, y: number, text: string) =>
  hostCall<{ comment: DesignComment }>(deviceId, 'design.comment', { ...target(t), artboard, x, y, text }).then(r => r.comment);

export const setCommentStatus = (deviceId: string, t: FileTarget, commentId: string, status: 'open' | 'resolved') =>
  hostCall<{ comment: DesignComment }>(deviceId, 'design.resolve', { ...target(t), commentId, status }).then(r => r.comment);
