type Client = {
  clientId: string;
  identity: string;
  state: 'pending' | 'granted' | 'revoked' | 'legacy';
  projectScope: 'all_projects' | 'selected_projects' | 'none';
  projectIds: string[];
  capabilities: string[];
};
type Snapshot = {
  enabled: boolean;
  availability: 'disabled' | 'starting' | 'retrying' | 'ready' | 'ended';
  clients: Client[];
  projects: { id: string; name: string }[];
};
type Invoke = <T>(command: string, args?: Record<string, unknown>) => Promise<T>;

const OWNER = 'plugin:local-mcp-enrollment|';
const CAPABILITIES = [
  ['read', 'Read project and task information'],
  ['manageProjects', 'Create or register projects'],
  ['createTasks', 'Create tasks'],
  ['configureTasks', 'Configure tasks'],
  ['submitTurns', 'Send prompts to tasks'],
  ['cancelTasks', 'Stop tasks'],
  ['teams', 'Manage task teams'],
  ['fullAccess', 'Allow native Full Access tasks'],
  ['commitTasks', 'Stage files and commit owned task worktrees'],
  ['pushTasks', 'Publish owned task branches to verified GitHub origin (no force)'],
  ['draftPullRequests', 'Create draft pull requests from published task branches'],
] as const;
const STATE = {
  pending: 'No permissions',
  granted: 'Access granted',
  revoked: 'Credential revoked',
  legacy: 'Old client. Create a new pairing to grant access.',
};

function element<K extends keyof HTMLElementTagNameMap>(tag: K, content = '') {
  const node = document.createElement(tag);
  node.textContent = content;
  return node;
}

function button(title: string) {
  const node = element('button', title);
  node.type = 'button';
  node.className = 'ds-btn';
  return node;
}

function fieldset(title: string) {
  const node = element('fieldset');
  node.append(element('legend', title));
  return node;
}

function checkbox(parent: HTMLElement, title: string, checked: boolean) {
  const row = element('label');
  row.className = 'setting-row';
  const input = element('input');
  input.type = 'checkbox';
  input.checked = checked;
  row.append(element('span', title), input);
  parent.append(row);
  return input;
}

export function mountLocalMcpClients(host: HTMLElement, invoke: Invoke): () => void {
  let disposed = false;
  let busy = false;
  let snapshot: Snapshot | undefined;
  let editing: string | undefined;
  let confirming: string | undefined;
  const header = element('h3', 'Local MCP client permissions');
  header.tabIndex = -1;
  const refresh = button('Refresh clients');
  const state = element('p');
  state.setAttribute('role', 'status');
  const error = element('p');
  error.className = 'settings-embed-error';
  error.setAttribute('role', 'alert');
  const list = element('div');
  host.append(header, refresh, state, error, list);

  function render() {
    list.replaceChildren();
    refresh.disabled = busy;
    state.textContent = busy ? 'Updating client permissions…' : !snapshot ? '' :
      !snapshot.enabled ? 'Local MCP is off. You can still revoke credentials.' :
      snapshot.availability === 'ready' ? 'Listener ready at last check; client pairing is not confirmed by this status.' :
      snapshot.availability === 'starting' ? 'Listener starting; availability is not confirmed.' :
      snapshot.availability === 'retrying' ? 'Listener unavailable; retrying pipe creation.' :
      snapshot.availability === 'ended' ? 'Listener stopped. Toggle local MCP off and on to try again.' :
      'Listener availability is not confirmed.';
    if (!busy && snapshot?.enabled && snapshot?.clients.length === 0) {
      state.textContent += ' No clients have been enrolled.';
    }
    for (const client of snapshot?.clients ?? []) {
      const { clientId } = client;
      const card = element('section');
      card.className = 'settings-group';
      card.dataset.clientId = clientId;
      card.append(element('h4', client.identity), element('small', clientId),
        element('p', STATE[client.state]));
      list.append(card);
      if (client.state === 'revoked' || client.state === 'legacy') continue;
      if (client.state === 'granted') {
        const names = client.projectIds.map(id =>
          snapshot?.projects.find(project => project.id === id)?.name ?? 'Unavailable project');
        const scope = client.projectScope === 'all_projects' ?
          'All current and future projects' : names.join(', ') || 'No registered projects in scope';
        const permissions = CAPABILITIES.filter(([id]) => client.capabilities.includes(id)).map(([, label]) => label);
        card.append(element('p', scope), element('p', permissions.join(', ')));
      }
      if (editing !== clientId && confirming !== clientId) {
        if (snapshot?.enabled) {
          const edit = button(client.state === 'granted' ? 'Edit permissions' : 'Grant permissions');
          edit.disabled = busy;
          edit.onclick = () => { editing = clientId; confirming = undefined; render(); cardFocus(clientId); };
          card.append(edit);
        }
        const revoke = button('Revoke credential');
        revoke.disabled = busy;
        revoke.onclick = () => { confirming = clientId; editing = undefined; render(); cardFocus(clientId); };
        card.append(revoke);
      }
      if (confirming === clientId) {
        card.append(element('p', 'This revokes the credential and requests a stop for this client’s running tasks. This client will need a new pairing.'));
        const cancel = button('Cancel');
        cancel.onclick = close;
        const revoke = button('Confirm revocation');
        revoke.onclick = () => { void update('revoke_client', { clientId }); };
        card.append(cancel, revoke);
      }
      if (editing === clientId && snapshot?.enabled) {
        const form = element('form');
        const scope = element('select');
        scope.setAttribute('aria-label', 'Project scope');
        for (const [value, label] of [
          ['', 'Choose a project scope'],
          ['selected_projects', 'Selected projects'],
          ['all_projects', 'All current and future projects'],
        ]) {
          const option = element('option', label);
          option.value = value;
          scope.append(option);
        }
        scope.value = client.projectScope === 'none' ? '' : client.projectScope;
        const projects = fieldset('Allowed projects');
        const projectInputs = snapshot.projects.map(({ id, name }) =>
          [id, checkbox(projects, name, client.projectIds.includes(id))] as const);
        if (!projectInputs.length) projects.append(element('p', 'No projects are registered.'));
        const capabilities = fieldset('Allowed actions');
        const accessInputs = CAPABILITIES.map(([id, label]) =>
          [id, checkbox(capabilities, label, client.capabilities.includes(id))] as const);
        const save = button('Save permissions');
        save.type = 'submit';
        const cancel = button('Cancel');
        cancel.onclick = close;
        const selected = () => projectInputs.filter(([, ui]) => ui.checked).map(([id]) => id);
        const checks = () => accessInputs.filter(([, ui]) => ui.checked && !ui.disabled).map(([id]) => id);
        function applySelection() {
          projects.hidden = scope.value !== 'selected_projects';
          const manage = accessInputs.find(([id]) => id === 'manageProjects')?.[1];
          if (manage) {
            manage.disabled = scope.value !== 'all_projects';
            if (manage.disabled) manage.checked = false;
          }
          save.disabled = !checks().length || (scope.value !== 'all_projects' &&
            (scope.value !== 'selected_projects' || !selected().length));
        }
        form.append(scope, projects, capabilities,
          element('p', 'Full Access is a separate opt-in. A Full Access harness can act with the desktop account’s OS permissions; selected projects restrict MCP admission, not filesystem access by that harness. Grant only to a trusted paired client.'),
          element('p', 'Reducing access can stop all running tasks started by this client, even in projects you keep. Registering projects requires all-projects access.'),
          save, cancel);
        form.onchange = applySelection;
        form.onsubmit = event => {
          event.preventDefault();
          applySelection();
          if (busy || save.disabled) return;
          const target = scope.value === 'all_projects' ? { projectScope: 'all_projects' } :
            { projectScope: 'selected_projects', projectIds: selected() };
          void update('grant_client', { clientId, capabilities: checks(), scope: target });
        };
        applySelection();
        card.append(form);
      }
    }
  }

  function cardFocus(clientId: string) {
    const card = [...list.children].find(section => (section as HTMLElement).dataset.clientId === clientId);
    card?.querySelector<HTMLElement>('form select, button')?.focus();
  }

  function close() {
    editing = undefined;
    confirming = undefined;
    render();
    header.focus();
  }

  async function update(operation: 'list_clients' | 'grant_client' | 'revoke_client',
    args?: Record<string, unknown>) {
    if (disposed || busy) return;
    const restoreFocus = host.contains(document.activeElement);
    busy = true;
    editing = undefined;
    confirming = undefined;
    error.textContent = '';
    render();
    try {
      snapshot = await invoke<Snapshot>(OWNER + operation, args);
    } catch (failure) {
      if (disposed) return;
      error.textContent = failure instanceof Error ? failure.message : String(failure);
      if (operation !== 'list_clients') {
        // Native may have saved a narrower grant even if stopping an old task failed.
        snapshot = undefined;
        try { snapshot = await invoke<Snapshot>(OWNER + 'list_clients'); }
        catch { /* Report the original failure and leave stale permissions hidden. */ }
      }
    } finally {
      busy = false;
      if (!disposed) {
        render();
        if (restoreFocus) header.focus();
      }
    }
  }

  refresh.onclick = () => { void update('list_clients'); };
  void update('list_clients');
  // Refresh is explicit: an unsolicited read would discard an unsaved owner grant or revocation confirmation.
  return () => { disposed = true; host.replaceChildren(); };
}
