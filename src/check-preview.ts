type Selection = { projectId: string; sessionId: string; worktreePath: string | null; checkout: string };
type Proposal = {
  path: string; digest?: string; head?: string; status: string; error?: string;
  gates: { id: string; runner: 'npm-test' | 'dotnet-test'; cwd: string; timeoutSeconds: number }[];
};

function describe(data: Proposal, checkout: string): string {
  const state = data.error ? 'Invalid' : data.gates.length ? 'Available' : 'Missing or disabled';
  return [
    `${state} · Not run · Proposal only, no approval or test evidence`,
    checkout, data.path, `SHA-256 ${data.digest ?? 'unavailable'}`,
    `HEAD ${data.head ?? 'unknown'} · Manifest ${data.status}`,
    data.error,
    ...data.gates.map(g => `${g.id} · ${g.runner === 'npm-test' ? 'npm test' : '.NET test'} · ${g.cwd} · ${g.timeoutSeconds}s`),
  ].filter(Boolean).join('\n');
}

export function checkPreview(current: () => Selection | undefined,
  read: (command: string, args: Selection) => Promise<Proposal>) {
  let active: { output: HTMLElement; key: string | undefined } | undefined;
  function clear() {
    if (active) active.output.textContent = '';
    active = undefined;
  }
  function sync() {
    if (active && (!active.output.isConnected || active.key !== JSON.stringify(current()))) clear();
  }
  return { sync, clear, async show(output: HTMLElement) {
    clear();
    const selection = current();
    const request = active = { output, key: JSON.stringify(selection) };
    let message = 'Checkout unavailable';
    output.textContent = 'Reading checks…';
    if (selection) {
      try { message = describe(await read('preview_checks', selection), selection.checkout); }
      catch { /* Missing task or unavailable checkout. */ }
    }
    sync();
    if (active === request) output.textContent = message;
  } };
}
