import { call } from './bridge';
import { escape } from './dom';
import './worktree-cleanup.css';

const labels = {
  activeAgent: 'Agent active', liveHarness: 'Harness console active', worktreeOp: 'Worktree operation in progress',
  staged: 'Staged tracked changes', unstagedUnknown: 'Unstaged tracked status unknown (filters not run)', untracked: 'Untracked files', ignored: 'Ignored files',
  locked: 'Worktree locked', statusIncomplete: 'File status incomplete',
  refsUnknown: 'HEAD or cached upstream unavailable', ahead: 'Local commits ahead of cached upstream',
  behind: 'Local branch behind cached upstream', diverged: 'Branch and cached upstream have diverged',
  retained: 'Cached upstream contains HEAD', freshnessUnknown: 'Remote freshness unknown',
};
type Item = {
  branch: string; head?: string; upstream?: string; upstreamOid?: string;
  ahead?: number; behind?: number; reasons: (keyof typeof labels)[];
};

function itemHtml(item: Item): string {
  return `<details class="ds-card"><summary>Keep · ${escape(item.branch)}</summary>
    <ul>${item.reasons.map(reason => `<li>${labels[reason]}</li>`).join('')}</ul>
    <div>HEAD <code>${escape(item.head || 'unknown')}</code></div>
    <div>Cached upstream <code>${escape(item.upstream || 'unknown')}</code></div>
    ${item.upstreamOid ? `<div>Cached commit <code>${escape(item.upstreamOid)}</code></div>` : ''}
    ${item.ahead != null && item.behind != null ? `<div>${item.ahead} ahead · ${item.behind} behind</div>` : ''}
  </details>`;
}

export function showCleanup(projectId: string, name: string, modal: (title: string, body: string, cls: string) => HTMLDialogElement) {
  const dialog = modal('Project cleanup preview', `<p><strong>${escape(name)}</strong> · Read-only review of verified task worktrees.</p>
    <p>Nothing will be removed. The index is checked without running Git filters; unstaged tracked changes remain unknown. Local Git data cannot confirm publication. No remote was contacted and no pull request base is stored.</p>
    <div class="cleanup-review" aria-live="polite">Checking worktrees…</div>
    <div class="dialog-footer"><button class="secondary-button" data-action="close-dialog">Close</button></div>`, 'compact-dialog');
  const review = dialog.querySelector<HTMLElement>('.cleanup-review')!;
  void call<{ items: Item[]; truncated: boolean }>('worktree_cleanup_preview', { projectId }).then(({ items, truncated }) => {
    review.innerHTML = (truncated ? '<p>Partial preview. Some records could not be reviewed.</p>' : '') +
      (items.map(itemHtml).join('') || 'No verified task worktrees to show.');
  }).catch(() => { review.textContent = 'Review unavailable. Keep all worktrees.'; });
}
