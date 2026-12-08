/** Preserve only an editable, live draft owned by the active Channel. */
export function rememberChannelDraft(drafts: Map<string, string>, channelId: string, prompt: HTMLTextAreaElement | null, blocked: boolean): void {
  if (!channelId || blocked || !prompt?.isConnected || prompt.disabled
    || prompt.form?.id !== 'shared-channel-composer' || prompt.form.dataset.channelId !== channelId) return;
  drafts.set(channelId, prompt.value);
}
