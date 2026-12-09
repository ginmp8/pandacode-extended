import type { Bot } from './bots';

/** Message notifications can refresh previews, but cannot change the Council roster. */
export function createBotPreviewRefresh(read: () => Promise<Bot[]>, current: () => Bot[], apply: (bots: Bot[]) => void) {
  let latest = 0;
  return async (): Promise<void> => {
    const request = ++latest;
    const roster = current();
    const incoming = await read().catch(() => null);
    // A profile/roster change or newer read supersedes the old preview snapshot.
    if (!incoming || request !== latest || current() !== roster) return;
    const byId = new Map(incoming.map(bot => [bot.id, bot]));
    apply(roster.map(bot => {
      const preview = byId.get(bot.id);
      return preview && preview.projectId === bot.projectId && preview.desktopSession === bot.desktopSession
        ? { ...bot, lastMessage: preview.lastMessage } : bot;
    }));
  };
}
