import type { Message } from './types';
import type { call } from './bridge';
import type { openChoiceMenu } from './choice-menu';

type Prompt = { id: number; label: string };
type Choices = Omit<Parameters<typeof openChoiceMenu>[0], 'anchor' | 'onClose'>;

export async function promptChoices(sessionId: string, read: typeof call, jump: (id: number) => void): Promise<Choices> {
  let menu: Parameters<NonNullable<Choices['onOpen']>>[0] | undefined;
  // The choice menu draws 100 options. Reserve room for both directions.
  const pages: Prompt[][] = [];
  let index = 0;
  async function items(at: number): Promise<Choices['items']> {
    const beforeId = pages[at - 1]?.[97]?.id;
    const page = pages[at] ??= await read<Prompt[]>('prompt_outline', { sessionId, beforeId });
    index = at;
    return [
      ...(page.length > 98 ? [{ id: 'older', label: 'Earlier prompts' }] : []),
      ...page.slice(0, 98).reverse().map(({ id, label }) => ({ id: String(id), label })),
      ...(at ? [{ id: 'newer', label: 'Newer prompts' }] : []),
      ...(!page.length ? [{ id: 'empty', label: 'No saved prompts', disabled: true }] : []),
    ];
  }
  return {
    title: 'Prompt outline', actions: true, width: 400, items: await items(0),
    onOpen: handle => { menu = handle; },
    keepOpen: id => id === 'older' || id === 'newer',
    onSelect: async id => {
      if (id === 'older' || id === 'newer') menu?.setItems(await items(index + (id === 'older' ? 1 : -1)));
      else jump(Number(id));
    },
  };
}

// Each selection owns its signal, even a second selection that resolves synchronously.
export async function locatePrompt(sessionId: string, messageId: number, host: {
  read: typeof call;
  current(): boolean;
  mounted(): boolean;
  loaded(): boolean;
  reveal(): Promise<boolean>;
  mount(rows: Message[]): void;
  land(): void;
  unavailable(): void;
}): Promise<void> {
  try {
    const rows = !host.mounted() && !host.loaded()
      ? await host.read<Message[]>('prompt_window', { sessionId, messageId })
      : undefined;
    if (!host.current()) return;
    if (!host.mounted()) {
      // Ordinary paging may have reached the prompt during the read.
      if (host.loaded()) await host.reveal();
      else if (Array.isArray(rows) && rows.length <= 25
          && rows.every((row, i) => row?.sessionId === sessionId && typeof row.content === 'string'
            && typeof row.role === 'string' && Number.isFinite(row.createdAt)
            && Number.isSafeInteger(row.id) && row.id > (rows[i - 1]?.id ?? 0))
          && rows.some(row => row.id === messageId && row.role === 'user')) host.mount(rows);
    }
    if (!host.current()) return;
    if (host.mounted()) host.land();
    else host.unavailable();
  } catch {
    if (host.current()) host.unavailable();
  }
}
