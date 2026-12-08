# Desktop MCP capability inventory

## Delivery status

The current slice adds a versioned JSON-RPC contract, eight closed input schemas, bounded error/result shaping, and inert executor tests. `create_task` creates a pending task; `submit_turn` separately submits a prompt to an existing task. The protocol is not connected to the running desktop. The global Settings switch, Windows local transport, client authentication and grants, durable receipts, native lifecycle integration, and UI are pending.

The planned service is application-wide, off by default, and available to any compatible client. Client capabilities apply across existing and newly registered projects by default. Project and task IDs select context; they do not enable service access or require per-project grants. A client without an action grant may discover the capability inventory but cannot read private project/task data or make changes.

## Tool permission matrix

| Tool | Required client capability | Scope |
| --- | --- | --- |
| `list_projects` | `read` | All registered projects allowed by the client grant |
| `create_project` | `manage_projects` | Create below an approved local root |
| `register_project` | `manage_projects` | Register an eligible existing checkout |
| `list_tasks` | `read` | Explicit project ID |
| `create_task` | `create_tasks` | Explicit project ID; create a pending task |
| `submit_turn` | `submit_turns` | Exact pending task ID; starts one native turn |
| `get_task_status` | `read` | Exact task ID |
| `cancel_task` | `cancel_tasks` | Exact task ID owned by the authorized client scope |

**Target, not yet delivered:** create, registration, task creation, and turn submission requests will use client-scoped idempotency receipts. Reusing a key with the same normalized payload must return its original durable result; changing the payload under that key must return a conflict. Cancellation must be idempotent for its exact task target. The current protocol validates keys but has no durable receipt store or retry guarantee.

## Native approval boundary

Task creation must retain the selected harness, model, permission mode, checkout admission, and native human approval. Status must distinguish queued, running, approval required, waiting for input, cancelling, completed, failed, cancelled, and interrupted. Revoking a client or switching the global setting off invalidates existing connections. Disconnect and desktop exit never replay or launch work.

The service will expose typed project and task operations only. Raw Tauri invocation, arbitrary shell/tool dispatch, secret export, permission edits, Full Access, and approval impersonation are outside the capability inventory.

## Follow-up parity

| Workflow | Native capability | MCP delivery |
| --- | --- | --- |
| Project discovery and registration | Existing project list/add path | Contract only |
| Project creation | No native create-project service at this base | Pending |
| Task discovery and pending task creation | Existing task storage path | Contract only |
| Configure/start/resume task | Existing native task controls and run admission | Pending; must preserve approval |
| Task status, events, and bounded cursor pages | Native task/status/event data | Contract only |
| Exact-task cancellation | Existing local stop path | Pending; queued admission cancellation also required |
| Client grants and immediate revocation | No app-wide local MCP authorization service | Pending |
| Windows stdio-to-desktop channel | No app-wide local MCP endpoint | Pending; local-only authenticated transport required |

Automation-native capabilities such as durable receipts, capability discovery, and reconnect-safe cursors may be exposed without a UI equivalent once their native contracts are implemented and tested.
