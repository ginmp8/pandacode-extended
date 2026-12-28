export type CheckoutDelta = { commit: boolean; tracked: boolean } | null;

export function checkoutNotice(current: () => string) {
  let owner = '', message = '', request = 0;
  function dismiss() { request++; message = ''; }
  function text() { return owner === current() ? message : ''; }
  async function open(read: () => Promise<CheckoutDelta>) {
    dismiss();
    const ticket = request, key = current();
    const delta = await read().catch(() => undefined);
    if (ticket !== request || key !== current() || delta === null) return;
    owner = key;
    message = delta
      ? ['Checkout changed since last turn', delta.commit && 'Commit changed', delta.tracked && 'Tracked files changed (metadata only)'].filter(Boolean).join(' · ')
      : 'Checkout comparison unavailable';
  }
  return { open, text, dismiss };
}
