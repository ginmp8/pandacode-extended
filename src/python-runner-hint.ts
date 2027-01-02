/** Event dispatched when learned Python runner hints are cleared or learning is turned off. */
export const PYTHON_RUNNER_HINT_INVALIDATED_EVENT = 'pandacode-python-runner-hint-invalidated';

export type PythonRunnerHintValue = { preference: 'venv_python_pytest'; text: string };

export type PythonRunnerHintToken = {
  readonly id: number;
  readonly epoch: number;
  readonly sessionId: string;
  readonly generation: number;
  readonly phase: 'claim' | 'readback';
};

/** Only the one fixed typed runner hint is accepted; anything else is ignored. */
export function isPythonRunnerHint(value: unknown): value is PythonRunnerHintValue {
  if (!value || typeof value !== 'object') return false;
  const hint = value as { preference?: unknown; text?: unknown };
  return hint.preference === 'venv_python_pytest' && typeof hint.text === 'string' && hint.text.trim().length > 0;
}

/**
 * Pure state machine for showing a Python runner hint in the composer.
 *
 * A hint is claimed for one session+generation, then read back natively before it is shown. Tokens carry the
 * invalidation epoch and the session/generation they belong to, so a late response from before navigation,
 * clear-all or disabling learning can never show a note, replace a newer note, or mark the session seen.
 */
export class PythonRunnerHintState {
  private epoch = 0;
  private nextToken = 1;
  private current: { sessionId: string; generation: number } | null = null;
  private readonly notes = new Map<string, string>();
  private readonly seen = new Set<string>();
  private readonly pending = new Map<string, PythonRunnerHintToken>();

  private makeToken(sessionId: string, generation: number, phase: PythonRunnerHintToken['phase']): PythonRunnerHintToken {
    return { id: this.nextToken++, epoch: this.epoch, sessionId, generation, phase };
  }

  private tokenIsCurrent(token: PythonRunnerHintToken): boolean {
    return token.epoch === this.epoch
      && this.current?.sessionId === token.sessionId
      && this.current.generation === token.generation
      && this.pending.get(token.sessionId)?.id === token.id
      && this.pending.get(token.sessionId)?.phase === token.phase;
  }

  /**
   * Start (or suppress) a hint claim for the current session and generation. Returns null when the session was
   * already shown this epoch or already has a claim/readback in flight for the same generation.
   */
  beginClaim(sessionId: string, generation: number): PythonRunnerHintToken | null {
    if (!sessionId) return null;
    this.current = { sessionId, generation };
    for (const [pendingId, pending] of this.pending) {
      if (pendingId !== sessionId || pending.epoch !== this.epoch || pending.generation !== generation) this.pending.delete(pendingId);
    }
    if (this.seen.has(sessionId) || this.pending.has(sessionId)) return null;
    const token = this.makeToken(sessionId, generation, 'claim');
    this.pending.set(sessionId, token);
    return token;
  }

  beginRevalidation(sessionId: string, generation: number): PythonRunnerHintToken | null {
    if (!sessionId || !this.seen.has(sessionId) || !this.notes.has(sessionId)) return null;
    this.current = { sessionId, generation };
    for (const [pendingId, pending] of this.pending) {
      if (pendingId !== sessionId || pending.epoch !== this.epoch || pending.generation !== generation) this.pending.delete(pendingId);
    }
    const token = this.makeToken(sessionId, generation, 'readback');
    this.pending.set(sessionId, token);
    return token;
  }

  /**
   * Validate a claim response. A valid current claim advances to a readback token; nullable/invalid values drop
   * the pending claim without marking the session seen. Stale tokens are ignored without touching newer state.
   */
  acceptClaim(token: PythonRunnerHintToken | null | undefined, value: unknown): PythonRunnerHintToken | null {
    if (!token || token.phase !== 'claim' || !this.tokenIsCurrent(token)) return null;
    if (!isPythonRunnerHint(value)) {
      this.pending.delete(token.sessionId);
      return null;
    }
    const readback = this.makeToken(token.sessionId, token.generation, 'readback');
    this.pending.set(token.sessionId, readback);
    return readback;
  }

  /**
   * Validate a native readback response. The hint note appears and the session is marked seen only for a valid
   * Some value whose readback token is still current. Returns the shown text, or null when nothing is shown.
   */
  acceptReadback(token: PythonRunnerHintToken | null | undefined, value: unknown): string | null {
    if (!token || token.phase !== 'readback' || !this.tokenIsCurrent(token)) return null;
    this.pending.delete(token.sessionId);
    if (!isPythonRunnerHint(value)) {
      this.notes.delete(token.sessionId);
      return null;
    }
    this.notes.set(token.sessionId, value.text);
    this.seen.add(token.sessionId);
    return value.text;
  }

  cancel(token: PythonRunnerHintToken | null | undefined): boolean {
    if (!token) return false;
    const pending = this.pending.get(token.sessionId);
    if (!pending || pending.id !== token.id || pending.phase !== token.phase || pending.epoch !== token.epoch || pending.generation !== token.generation) return false;
    this.pending.delete(token.sessionId);
    this.notes.delete(token.sessionId);
    return true;
  }

  /** Clear notes, seen sessions and in-flight tokens, and advance the epoch so old responses stay stale. */
  invalidate(): void {
    this.epoch++;
    this.current = null;
    this.notes.clear();
    this.seen.clear();
    this.pending.clear();
  }

  /** Remove the visible hint note for one session while keeping it seen for this epoch (send/clear path). */
  clearNote(sessionId: string): boolean {
    const had = this.notes.delete(sessionId);
    if (had && this.pending.get(sessionId)?.phase === 'readback') this.pending.delete(sessionId);
    return had;
  }

  noteFor(sessionId: string): string | null {
    if (this.pending.get(sessionId)?.phase === 'readback') return null;
    return this.notes.get(sessionId) ?? null;
  }

  isSeen(sessionId: string): boolean {
    return this.seen.has(sessionId);
  }
}
