// Hydration replaces the workspace DOM even while local Team text is editable.
// Keep keyboard input directed to the same draft across that replacement.
export function captureLocalTeamDraftFocus(host: HTMLElement): () => void {
  const active = host.ownerDocument.activeElement;
  if (!(active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement) ||
      !host.contains(active) || active.disabled ||
      !active.matches('form[data-sa-form="create"] input[name="name"], form[data-sa-form="create"] textarea[name="purpose"]')) {
    return () => {};
  }
  const selector = active instanceof HTMLInputElement
    ? 'form[data-sa-form="create"] input[name="name"]'
    : 'form[data-sa-form="create"] textarea[name="purpose"]';
  const {value, selectionStart, selectionEnd, selectionDirection} = active;
  return () => {
    const doc = host.ownerDocument;
    const replacement = host.querySelector<HTMLInputElement | HTMLTextAreaElement>(selector);
    if (!replacement || replacement.disabled || !replacement.getClientRects().length ||
        replacement.value !== value || (doc.activeElement && doc.activeElement !== doc.body)) return;
    replacement.focus({preventScroll:true});
    if (selectionStart !== null && selectionEnd !== null) {
      replacement.setSelectionRange(selectionStart, selectionEnd, selectionDirection ?? undefined);
    }
  };
}
