/** Apply only complete, ordered bot/Channel roster pairs. A failed read is not
 * a new authoritative roster and cannot supersede an earlier successful pair. */
export function createBotChannelRosterRefresh<B, C>(
  readBots: () => Promise<B[]>, readChannels: () => Promise<C[]>,
  apply: (bots: B[], channels: C[]) => void,
) {
  let issued = 0, applied = 0;
  return async (): Promise<void> => {
    const request = ++issued;
    const [bots, channels] = await Promise.allSettled([readBots(), readChannels()]);
    if (request <= applied || bots.status !== 'fulfilled' || channels.status !== 'fulfilled') return;
    apply(bots.value, channels.value);
    applied = request;
  };
}
