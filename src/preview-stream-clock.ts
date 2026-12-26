/** Normal preview streaming follows elapsed time rather than accumulating timer delays.
 * Keep the tool-completion boundary at 130 characters even when a callback runs late. */
export function previewNormalChunkEnd(cursor: number, length: number, elapsedMs: number, toolRunning: boolean): number {
  const due = (Math.floor(Math.max(0, elapsedMs) / 24) + 1) * 13;
  const boundary = toolRunning && cursor < 130 ? 130 : length;
  return Math.min(length, boundary, Math.max(cursor + 13, due));
}
