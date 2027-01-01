import './capabilities-panel.css';
import { preview } from './bridge';
import { escape, icon } from './dom';
import { compareCatalogSnapshots, type CatalogComparison } from './mcp-catalog-diff';

export type CapabilityHarness = { id: string; name: string };
export type CapabilityEntry = { harness: string; kind: string; name: string; state: string; source: string; command: string | null };
export type CapabilityMatrixRow = { kind: string; name: string; states: { harness: string; state: string }[] };
export type CapabilityInventory = { harnesses: CapabilityHarness[]; entries: CapabilityEntry[]; matrix: CapabilityMatrixRow[]; warnings: string[] };
export type CacheAlignment = {
  taskProvider: string | null;
  harnesses: {
    id: string; name: string; instructionDelivery: string; state: string; cacheTokens: string;
    cacheReadTokens: number | null; cacheCreationTokens: number | null; cacheTokenSource: string;
  }[];
};
export type CapabilityCall = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

const tokenCount = (value: number | null) => value == null ? '—' : new Intl.NumberFormat().format(value);
const deliveryLabel = (value: string) => value === 'cachedSystemPrompt'
  ? 'Cached system prompt'
  : value === 'messageInjection'
    ? 'Message injection'
    : value;

type CompareRow = { kind: string; name: string };
type CompareFiles = { baseline: File | null; candidate: File | null };
type CompareState =
  | { status: 'idle' }
  | { status: 'not-compared'; reason: string }
  | { status: 'error'; error: string }
  | { status: 'compared'; result: Extract<CatalogComparison, { status: 'compared' }> };

const selectedSnapshotSummary = (file: File | null): string => {
  if (!file) return 'No snapshot selected.';
  return `Selected: ${escape(file.name)} · reviewed ${escape(new Date(file.lastModified).toISOString())}`;
};

const compareList = (title: string, names: string[]): string => {
  if (!names.length) return `<h5>${escape(title)}</h5><p class="capabilities-table-status">None</p>`;
  return `<h5>${escape(title)}</h5><ul class="capabilities-compare-list">${names.map(name => `<li>${escape(name)}</li>`).join('')}</ul>`;
};

function compareResult(result: Extract<CatalogComparison, { status: 'compared' }>): string {
  const meta = `<p class="capabilities-table-status">Baseline: ${escape(result.baseline.source)} · reviewed ${escape(result.baseline.reviewedAt)}</p>
    <p class="capabilities-table-status">Candidate: ${escape(result.candidate.source)} · reviewed ${escape(result.candidate.reviewedAt)}</p>
    <p class="capabilities-table-status">Membership: ${escape(result.membership)}</p>`;
  const changed = result.changed.length
    ? `<h5>Changed tools</h5><ul class="capabilities-compare-list">${result.changed.map(change => {
        const label = change.advertisedMetadata ? 'Advertised metadata (not effective permissions)' : change.label;
        const preview = change.before !== undefined || change.after !== undefined
          ? ` · before ${escape(change.before ?? 'not set')} · after ${escape(change.after ?? 'not set')}`
          : '';
        return `<li><code>${escape(change.tool)}</code> · <code>${escape(change.path)}</code> · ${escape(label)}${preview}</li>`;
      }).join('')}</ul>`
    : '<p class="capabilities-table-status">No changed tool definitions.</p>';
  const unchanged = `<p class="capabilities-table-status">Unchanged tools: ${escape(result.unchangedCount)}</p>`;
  if (result.membership !== 'comparable') {
    return `${meta}<p class="capabilities-table-status">Membership not comparable; added and removed tools are not reported for an incomplete or unverifiable capture.</p>${changed}${unchanged}`;
  }
  return `${meta}${compareList('Added tools', result.added)}${compareList('Removed tools', result.removed)}${changed}${unchanged}`;
}

function compareStatus(state: CompareState): string {
  if (state.status === 'idle') return '<p class="capabilities-table-status" role="status">Not compared.</p>';
  if (state.status === 'not-compared') return `<p class="capabilities-table-status" role="status">Not compared: ${escape(state.reason)}</p>`;
  if (state.status === 'error') return `<p class="capabilities-table-status" role="alert">Review error: ${escape(state.error)}</p>`;
  return compareResult(state.result);
}

function compareSection(row: CompareRow, files: CompareFiles, state: CompareState): string {
  return `<section class="capabilities-compare-panel" aria-labelledby="capabilities-compare-heading">
    <h4 id="capabilities-compare-heading">MCP tool catalog preview — ${escape(row.name)}</h4>
    <p class="capabilities-note">Read-only local preview. Choose two sanitized tools/list snapshots for this server. No server is contacted or started, and nothing is saved.</p>
    <div class="capabilities-compare-files">
      <label class="capabilities-compare-file"><span>Baseline tools/list snapshot</span><input type="file" accept=".json,application/json" data-compare-role="baseline"></label>
      <p class="capabilities-compare-selected">${selectedSnapshotSummary(files.baseline)}</p>
      <label class="capabilities-compare-file"><span>Candidate tools/list snapshot</span><input type="file" accept=".json,application/json" data-compare-role="candidate"></label>
      <p class="capabilities-compare-selected">${selectedSnapshotSummary(files.candidate)}</p>
    </div>
    <div class="capabilities-compare-actions">
      <button type="button" class="secondary-button capabilities-compare-run">Compare snapshots</button>
      <button type="button" class="secondary-button capabilities-compare-clear">Clear</button>
    </div>
    ${compareStatus(state)}
  </section>`;
}

function inventoryTable(data: CapabilityInventory | null, loading: boolean, failed: boolean): string {
  if (loading) return '<p class="capabilities-table-status" role="status">Reading local harness metadata…</p>';
  if (failed) return '<p class="capabilities-table-status" role="alert">Could not read the capability inventory. Try refreshing.</p>';
  if (!data?.harnesses.length) return '<p class="capabilities-table-status">No installed harnesses were found.</p>';
  if (!data.matrix.length) return '<p class="capabilities-table-status">No commands, integrations, hooks, plugins, or skills were discovered.</p>';

  const entryByKey = new Map(data.entries.map(entry => [entry.harness + '\u0000' + entry.kind + '\u0000' + entry.name, entry]));
  const headings = data.harnesses.map(harness => `<th scope="col">${escape(harness.name)}</th>`).join('');
  const rows = data.matrix.map(row => {
    const states = row.states.map(cell => {
      const entry = entryByKey.get(cell.harness + '\u0000' + row.kind + '\u0000' + row.name);
      const command = entry?.command ? `<small class="capabilities-command">${escape(entry.command)}</small>` : '';
      const source = entry ? `<small class="capabilities-source">${escape(entry.source)}</small>` : '';
      const label = cell.state === 'native' ? 'Native' : cell.state === 'discovered' ? 'Discovered' : 'Missing';
      return `<td><span class="capabilities-state" data-state="${escape(cell.state)}">${label}</span>${command}${source}</td>`;
    }).join('');
    const compareButton = row.kind === 'mcp server'
      ? `<button type="button" class="secondary-button capabilities-compare" data-compare-kind="mcp server" data-compare-name="${escape(row.name)}" aria-label="Preview tool changes for ${escape(row.name)}">Preview tool changes</button>`
      : '';
    return `<tr><th scope="row"><span>${escape(row.name)}</span><small>${escape(row.kind)}</small>${compareButton}</th>${states}</tr>`;
  }).join('');
  return `<div class="capabilities-table-scroll"><table class="capabilities-table" aria-label="Capability alignment">
    <thead><tr><th scope="col">Capability</th>${headings}</tr></thead><tbody>${rows}</tbody>
  </table></div>${data.warnings.length ? `<p class="capabilities-table-status" role="status">${escape(data.warnings.join(' '))}</p>` : ''}`;
}

function cacheTable(data: CacheAlignment | null, loading: boolean, failed: boolean): string {
  if (loading) return '<p class="capabilities-table-status" role="status">Reading cache alignment…</p>';
  if (failed) return '<p class="capabilities-table-status" role="alert">Could not read cache alignment. Try refreshing.</p>';
  if (!data?.harnesses.length) return '<p class="capabilities-table-status">No installed harnesses were found.</p>';
  const rows = data.harnesses.map(harness => {
    const observed = harness.cacheTokens === 'observed';
    const stateLabel = harness.state === 'supported' ? 'Supported' : harness.state === 'partial' ? 'Partial' : harness.state;
    const read = observed ? tokenCount(harness.cacheReadTokens) : 'Not exposed';
    const created = observed ? tokenCount(harness.cacheCreationTokens) : 'Not exposed';
    return `<tr>
      <th scope="row">${escape(harness.name)}</th>
      <td>${escape(deliveryLabel(harness.instructionDelivery))}</td>
      <td><span class="capabilities-state" data-state="${escape(harness.state)}">${escape(stateLabel)}</span></td>
      <td><span class="capabilities-token-label" title="${escape(harness.cacheTokenSource)}">${observed ? 'Observed' : 'Not exposed'}</span><span class="capabilities-token-value">${escape(read)}</span></td>
      <td><span class="capabilities-token-label" title="${escape(harness.cacheTokenSource)}">${observed ? 'Observed' : 'Not exposed'}</span><span class="capabilities-token-value">${escape(created)}</span></td>
    </tr>`;
  }).join('');
  return `<div class="capabilities-table-scroll"><table class="capabilities-table capabilities-cache-table" aria-label="Cache alignment">
    <thead><tr><th scope="col">Harness</th><th scope="col">Stable instructions</th><th scope="col">Alignment</th><th scope="col">Cache reads</th><th scope="col">Cache creation</th></tr></thead>
    <tbody>${rows}</tbody>
  </table></div>`;
}

/** Read-only Settings panel for local CLI capabilities and prompt-cache alignment. */
export function mount(host: HTMLElement, call: CapabilityCall, taskId?: string): () => void {
  let inventory: CapabilityInventory | null = null;
  let cache: CacheAlignment | null = null;
  let loading = true;
  let inventoryFailed = false;
  let cacheFailed = false;
  let disposed = false;
  let request = 0;
  let compareRow: CompareRow | null = null;
  let compareFiles: CompareFiles = { baseline: null, candidate: null };
  let compareState: CompareState = { status: 'idle' };
  let compareRequest = 0;
  const args = taskId ? { taskId } : {};
  const draw = () => {
    if (disposed) return;
    host.innerHTML = `<div class="settings-group capabilities-panel" aria-labelledby="capabilities-heading">
      <div class="capabilities-panel-head"><div><strong id="capabilities-heading">Capability and cache alignment</strong><small>Read-only metadata from local harness configs and recorded usage.</small></div>
        <button type="button" class="secondary-button capabilities-refresh" ${loading ? 'disabled' : ''}>${icon('refresh')}Refresh</button>
      </div>
      <section class="capabilities-section" aria-labelledby="capabilities-inventory-heading">
        <h3 id="capabilities-inventory-heading">Capability inventory</h3>
        ${inventoryTable(inventory, loading && !inventory, inventoryFailed)}
        ${compareRow ? compareSection(compareRow, compareFiles, compareState) : ''}
      </section>
      <section class="capabilities-section" aria-labelledby="capabilities-cache-heading">
        <h3 id="capabilities-cache-heading">Cache alignment</h3>
        ${cacheTable(cache, loading && !cache, cacheFailed)}
        <p class="capabilities-note">${preview ? 'Browser preview values are samples.' : 'Counts are observed from local usage records.'} No prompt text or cache key is shown.</p>
      </section>
    </div>`;
  };
  const refresh = async () => {
    if (disposed || loading && (inventory || cache)) return;
    loading = true;
    inventoryFailed = false;
    cacheFailed = false;
    const current = ++request;
    draw();
    const results = await Promise.allSettled([
      call<CapabilityInventory>('capabilities_inventory', args),
      call<CacheAlignment>('cache_alignment', args),
    ]);
    if (disposed || current !== request) return;
    if (results[0].status === 'fulfilled') inventory = results[0].value;
    else inventoryFailed = true;
    if (results[1].status === 'fulfilled') cache = results[1].value;
    else cacheFailed = true;
    loading = false;
    draw();
  };
  const runCompare = async () => {
    if (disposed || !compareRow) return;
    const current = ++compareRequest;
    const baseline = compareFiles.baseline;
    const candidate = compareFiles.candidate;
    try {
      const baselineText = baseline ? await baseline.text() : undefined;
      const candidateText = candidate ? await candidate.text() : undefined;
      if (disposed || current !== compareRequest) return;
      const result = compareCatalogSnapshots(baselineText, candidateText, {
        baselineSource: baseline?.name,
        baselineReviewedAt: baseline ? new Date(baseline.lastModified).toISOString() : undefined,
        candidateSource: candidate?.name,
        candidateReviewedAt: candidate ? new Date(candidate.lastModified).toISOString() : undefined,
      });
      compareState = result.status === 'compared'
        ? { status: 'compared', result }
        : result.status === 'not-compared'
          ? { status: 'not-compared', reason: result.reason }
          : { status: 'error', error: result.error };
    } catch {
      if (disposed || current !== compareRequest) return;
      compareState = { status: 'error', error: 'Could not read the selected snapshot file.' };
    }
    draw();
  };
  const onClick = (event: MouseEvent) => {
    const target = event.target as Element | null;
    if (target?.closest('.capabilities-refresh')) {
      void refresh();
      return;
    }
    const compareButton = target?.closest('.capabilities-compare');
    if (compareButton) {
      const kind = compareButton.getAttribute('data-compare-kind') ?? '';
      const name = compareButton.getAttribute('data-compare-name') ?? '';
      if (!compareRow || compareRow.kind !== kind || compareRow.name !== name) {
        compareRequest++;
        compareRow = { kind, name };
        compareFiles = { baseline: null, candidate: null };
        compareState = { status: 'idle' };
      }
      draw();
      return;
    }
    if (target?.closest('.capabilities-compare-clear')) {
      compareRequest++;
      compareRow = null;
      compareFiles = { baseline: null, candidate: null };
      compareState = { status: 'idle' };
      draw();
      return;
    }
    if (target?.closest('.capabilities-compare-run')) void runCompare();
  };
  const onChange = (event: Event) => {
    const target = event.target as HTMLInputElement | null;
    const role = target?.getAttribute?.('data-compare-role');
    if (!target || (role !== 'baseline' && role !== 'candidate')) return;
    compareRequest++;
    if (role === 'baseline') compareFiles = { ...compareFiles, baseline: target.files?.[0] ?? null };
    else compareFiles = { ...compareFiles, candidate: target.files?.[0] ?? null };
    compareState = { status: 'idle' };
    draw();
  };
  host.addEventListener('click', onClick);
  host.addEventListener('change', onChange);
  draw();
  void refresh();
  return () => {
    disposed = true;
    request++;
    compareRequest++;
    host.removeEventListener('click', onClick);
    host.removeEventListener('change', onChange);
  };
}

