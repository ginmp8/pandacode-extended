import type { Level, PackId, ThreadSaver } from './token-saver';

type Patch = Partial<Pick<ThreadSaver, 'packs' | 'level'>>;
type Host = {
  packIds: readonly PackId[];
  levels: readonly Level[];
  read(id: string): ThreadSaver;
  update(id: string, patch: Patch): void;
  guidance(packs: PackId[], level: Level, available: { rtk: boolean }): string;
  available(): { rtk: boolean };
};

/** Only first-party native MCP requests use this path. It never installs tools,
 * changes defaults, or consumes the UI's per-thread reminder counter. */
export function handleMcpTokenSaverRequest(host: Host, operation: string, id: string, settings: unknown) {
  if (!id || id.length > 128) throw new Error('Invalid task ID.');
  if (!['token_saver.get', 'token_saver.set', 'token_saver.context'].includes(operation)) {
    throw new Error('Unknown Token Saver operation.');
  }
  let saver = host.read(id);
  if (operation === 'token_saver.set') {
    if (!settings || typeof settings !== 'object' || Array.isArray(settings)) throw new Error('Invalid Token Saver settings.');
    const fields = settings as Record<string, unknown>;
    const keys = Object.keys(fields);
    if (!keys.length || keys.some(key => key !== 'packs' && key !== 'level')) throw new Error('Invalid Token Saver settings.');
    let packs = saver.packs;
    if ('packs' in fields) {
      const value = fields.packs;
      if (!Array.isArray(value) || value.some(pack => !host.packIds.includes(pack)) || new Set(value).size !== value.length) {
        throw new Error('Invalid Token Saver packs.');
      }
      packs = value;
    }
    let level = saver.level;
    if ('level' in fields) {
      if (!host.levels.includes(fields.level as Level)) throw new Error('Invalid Token Saver level.');
      level = fields.level as Level;
      if (!packs.includes('caveman')) {
        if ('packs' in fields) throw new Error('Setting a Caveman level requires the Caveman pack.');
        packs = [...packs, 'caveman'];
      }
    }
    packs = host.packIds.filter(pack => packs.includes(pack));
    host.update(id, { packs, level });
    saver = host.read(id);
    if (saver.level !== level || saver.packs.join(',') !== packs.join(',')) throw new Error('Could not persist Token Saver settings.');
  }
  const available = host.available();
  const activePacks = saver.packs.filter(pack => pack !== 'rtk' || available.rtk);
  if (operation === 'token_saver.context') {
    // Fresh workers and restarted harness contexts must receive the full block,
    // even when the coordinator already consumed its reminder.
    const guidance = host.guidance(activePacks, saver.level, available);
    const level = activePacks.includes('caveman') ? saver.level : 'off';
    return `\n\n${guidance}\nPandaCode Caveman level: ${level}`;
  }
  return { packs: saver.packs, level: saver.level, activePacks, rtkAvailable: available.rtk };
}
