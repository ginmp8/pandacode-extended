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
  function html(escape: (text: string) => string, close: () => string) {
    const shown = text();
    return shown ? `<div class="ds-row" role="status"><span>${escape(shown)}</span><button type="button" class="icon-button" data-action="dismiss-checkout-change" aria-label="Dismiss checkout notice">${close()}</button></div>` : '';
  }
  return { open, text, dismiss, html };
}
