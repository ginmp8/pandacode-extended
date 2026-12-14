// Native effect receipt fields arrive over IPC. Do not let RegExp.test coerce
// malformed identities or show recovery controls for an invalid observation.
const isReceiptTime = (value: unknown): boolean =>
  typeof value === 'number' && Number.isSafeInteger(value) && value > 0;

export function isEffectReceipt(value: unknown, unresolvedOnly: boolean): boolean {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return false;
  const item = value as Record<string, unknown>;
  return (item.state === 'pending' || item.state === 'uncertain' ||
      (!unresolvedOnly && item.state === 'applied')) &&
    typeof item.effectKey === 'string' && /^[A-Za-z0-9_.:-]{1,128}$/.test(item.effectKey) &&
    typeof item.payloadSha256 === 'string' && /^[a-f0-9]{64}$/.test(item.payloadSha256) &&
    // Older restart recovery can round updatedAt below createdAt. Preserve
    // access to those receipts rather than hiding unresolved effects.
    isReceiptTime(item.createdAt) && isReceiptTime(item.updatedAt);
}
