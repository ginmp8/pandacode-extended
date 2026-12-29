import { escape, icon } from './dom';
import type { Session } from './types';

/* The small GitHub pieces the shell draws on its first frame (link chips, the on/off switch, `#123` references), kept
 * apart from src/github.ts and src/worktrees.ts so those load only when their menus, dialogs or panels are used. */

export const GITHUB_STORAGE_KEY = 'pandacode.github';
export const MAX_REFERENCES = 5;

export function githubEnabled(): boolean {
  try { return localStorage.getItem(GITHUB_STORAGE_KEY) !== 'off'; } catch { return true; }
}

/** `#123` references in a message, in order, deduplicated and bounded. */
export function referenceNumbers(text: string): number[] {
  const numbers: number[] = [];
  for (const match of text.matchAll(/(?:^|[\s(\[,;:])#(\d{1,7})(?![\w-])/g)) {
    const number = Number(match[1]);
    if (number > 0 && !numbers.includes(number)) numbers.push(number);
    if (numbers.length === MAX_REFERENCES) break;
  }
  return numbers;
}

/** Only compare a known PR head with a known checkout branch. Never invent legacy evidence. */
export function pullBranchMismatch(link: Session['pullRequest'], branch: string | null | undefined, recorded = false): string {
  if (link?.kind !== 'pull' || !['open', 'draft'].includes(link.state) || !['auto', 'manual', 'created'].includes(link.origin ?? '') || !link.headRepository || !link.headBranch || !branch || /\s/.test(branch) || /\s/.test(link.headBranch) || link.headBranch === branch) return '';
  return `PR head branch ${link.headBranch} differs from ${recorded ? 'recorded task branch' : 'checkout branch'} ${branch}`;
}

/** A linked issue or pull request. With a task, a pull request opens in the inspector; otherwise on GitHub. Hidden while the integration is off. */
export function linkChip(link: NonNullable<Session['issue']>, sessionId?: string, mismatch = ''): string {
  if (!githubEnabled()) return '';
  const label = link.kind === 'pull' ? `PR #${link.number}` : `#${link.number}`;
  const action = link.kind === 'pull' && sessionId ? `data-action="open-pull" data-session-id="${escape(sessionId)}"` : `data-action="open-url" data-url="${escape(link.url)}"`;
  return `<button type="button" class="link-chip link-chip-${escape(link.state || 'open')}${mismatch ? ' link-branch-mismatch' : ''}" ${action} title="${escape([link.title, mismatch].filter(Boolean).join(' · '))}" aria-label="${escape(`${link.kind === 'pull' ? 'Pull request' : 'Issue'} ${link.number}: ${link.title} (${link.state})${mismatch ? ` · ${mismatch}` : ''}`)}">${icon(mismatch ? 'alert' : link.kind === 'pull' ? 'pull' : 'issue')}<span>${label}</span><span class="link-chip-state">${escape(link.state || 'open')}</span></button>`;
}
