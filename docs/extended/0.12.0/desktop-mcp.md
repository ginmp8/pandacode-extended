# Desktop MCP native pairing integration (draft)

This branch recovers the Windows desktop candidate on top of Extended development and wires the client-scoped pairing verifier from PR #182 into the named-pipe runtime. It is not an installable or accepted desktop feature.

## Runtime boundary

- The Windows named pipe is local-only and restricted to the current Windows account. Server checks verify the adapter process. The adapter verifies the running desktop executable and its account before forwarding any credential.
- The adapter sends a bounded, timed pairing frame to the native service before forwarding JSON-RPC. A verified, active pairing determines the client identity. The process fingerprint does not grant access or index new receipts. The host must protect the pairing credential and must not pass it in arguments, prompts or logs.
- Owner grants remain separate from authentication. Grant creation, tool admission and native session authorization reject legacy/revoked pairing identities. Revocation blocks new admission, clears grants and requests native Stop while preserving the client's receipt history. Owner grants require explicit capabilities and either selected registered projects or all current and future projects. Project creation and registration require the all-projects scope.
- The Store migration installs the pairing table transactionally beside the existing client/receipt tables. This draft must not be installed over a live profile without dedicated migration, provisioning, packaging and acceptability review.

## Current scope

The typed contract covers project listing/registration and creation, task listing, creation, configuration, status, submission and cancellation. The `get_task_results` operation reads redacted assistant results for owned tasks or their workers, with continuation cursors inside long messages. Messages larger than 64 KiB are explicitly withheld; user prompts and raw tool logs are not exposed. `list_task_workers`, `add_task_worker` and `cancel_task_worker` use the native Team scheduler and generation fence. `get_task_executions` separates native launch configuration from provider handoff and acknowledgement; missing provider-reported settings remain unknown. `get_task_workspace` inspects the task's registered checkout, while `get_task_changes` pages native change captures, retaining concurrent and attribution flags. Checkout status is not proof of task attribution. The Token Saver bridge preserves task-local settings and propagates captured objective guidance to Team executions. These paths still require native validation. Status reports native pending decisions without approving them. Project and task creation notify the main window to refresh its lists. Tool-specific authorization and native approval still apply. The old host fingerprint is retained only as transport provenance and test coverage. There is deliberately no automatic enrollment, grant promotion or direct arbitrary shell tool.

## Pairing in Windows Settings

In the native main window, open Settings → Feature controls. Turn on **Allow local desktop MCP clients**, enter a distinct client name and choose **Create pairing credential**. Enabling the listener is optional and separate from any grant. The desktop displays the client ID and credential once; configure them privately in the approved client's secret configuration. Do not copy them into task prompts, command history or logs. Hiding the details or leaving Settings clears the display; the desktop never reads the credential back from the database.

The new pairing has no permissions. In **Local MCP client permissions**, match the client ID and choose **Grant permissions**. Select the projects and actions the client needs. Granting access to all projects also covers future registrations, so prefer selected projects unless the client must register new ones. **Edit permissions** replaces the grant; reducing access requests a stop for all running tasks from this client, including tasks in projects it retains. A stop error does not undo the saved grant. You can **Revoke credential** even with the listener off. A revoked credential cannot be reused; create a new pairing if that client should return.

Enrollment and client management are unavailable in the browser and are not public MCP tools. Full Access is a separate owner grant (`fullAccess`) and must be explicitly requested as `mode: "full"`; the default remains `ask`. The current MCP admission mapping supports Codex and the native Claude Code/GLM/MiMo mappings; unverified harness combinations are denied. Pairing or generic task permissions alone do not grant Full Access. A project scope limits admission, not the operating-system authority of a Full Access harness. Native Token Saver Ultra is not proven, and no package or Rook-to-Windows launch is claimed. See issue #180 and PR #182 for the full acceptance criteria.

Before enabling on a real profile, validate the packaged Windows Settings and two-client transport, separate grants, resume/replacement workers, revocation, effective coordinator/worker settings, actual harness start and stable idempotency receipts.

## Worktree selection and durable attachment

An authorized client can call `list_project_branches` with a registered project ID (read grant, paged native catalog capped at 200 local branches). `list_project_worktrees` lists only its own persisted local task/worktree associations within the project; it does not expose other clients' paths or assert that a checkout exists. Use `get_task_workspace` to observe the actual checkout.

Create a pending task, then call `configure_task` separately with `worktree: {"action":"attach","branch":"mcp-demo","base":"main","idempotency_key":"attach-1"}` (or select an existing native branch with `existing: true` and no base). The native worktree naming and checkout rules apply. The configure-task grant, ownership and project scope are checked, including the separate Full Access grant for a full-mode task. An identical retry returns the durable result even after start; a changed payload using the same key is rejected. Omitting the key uses the exact payload hash. If the process stops between Git mutation and durable attachment, the receipt remains pending and the app never silently repeats that mutation. Inspect the checkout before any new attempt. This does not authorize merge, removal, arbitrary checkout paths, commit or push. Schema v73 preserves the existing receipt history.

| Operation | Required grant and scope |
| --- | --- |
| list_project_branches | read, requested registered project |
| list_project_worktrees | read, requested project, client-owned root tasks only |
| configure_task (attach worktree) | configureTasks, client-owned idle pending local task, its project; fullAccess when the task is full |

Native Windows execution and packaged UI validation remain pending.

## Native test command evidence

`get_task_tests` (read grant, owned task and project) pages at most ten native Codex test receipts, optionally filtered by worker ID. The service passively observes the exact native `cargo test` and `npm test` command events in the task's own checkout; it does not execute commands through MCP. At most 64 receipts are retained per run. A passing receipt requires an observed start and completion, an explicit zero process exit, and equal bounded native Git content digests at both observation boundaries. Missing exit codes, missing starts, snapshot errors or changes never produce a passing receipt. Pending receipts settle uncertain on run termination and interrupted on recovery. The service exposes the command category, execution identity, timestamps, digests and exit code only, not command output, provider transcripts or arbitrary paths. This is native provider execution evidence, not independent proof of assertions, ignored-file content or CI success. Other test commands and providers are not yet attested.

## Inline turn images

`submit_turn` accepts an optional `attachments` array of up to four objects with `kind: "image"`, a simple display `name`, and a PNG/JPEG/WebP base64 `data_url`. The combined data URLs are capped at 40 KiB inside the existing 64 KiB request frame. The image decoder is bounded to 2048 pixels per edge and a 32 MiB allocation limit. The desktop imports only bytes supplied by the caller, through the native image registry, after task ownership and receipt admission; it never reads a caller-specified path, URL, or previously stored capture ID. Malformed imports abort before turn admission and remove earlier captures from that batch. The native launch receives the imported capture IDs. The durable turn receipt reports `attachmentImagesSupplied`, not a claim of provider acknowledgement or independent persistence. Retrying a completed turn does not re-import or launch. Documents, folders and larger/chunked images remain unsupported. Existing image retention and cleanup apply to native accepted captures.

## Versioned discovery and bounded lists

A paired client can call `get_capability_inventory` before an owner action grant. Inventory version 1 describes the required grants, target scope, conditional authority and explicitly unavailable workflow operations. This is a static public contract, not a grant, provider acknowledgement or proof of runtime acceptance. The service still validates the current grant for each protected action. `list_projects` returns at most 20 scoped records, preserves the `projects` array, and returns `nextCursor` based on the last project ID. `list_tasks` returns at most 20 results per page even if a larger limit is requested, with the actual `pageLimit`; use the returned continuation. Project names and task titles are bounded previews with explicit preview flags.

## Live steering

`steer_task` accepts `task_id`, the exact root `run_id` from `get_task_executions`, a bounded `prompt`, and an `idempotency_key`. It requires the owned local root task, `submitTurns`, the task's project, `teams` if a Team is configured, and `fullAccess` for full mode. The native agent registry fences dispatch against a different run and refuses stopping or human-decision states. It shares the native skill-policy and steering path; no fresh turn or remote mirror fallback is launched. An accepted receipt distinguishes native live or next-turn acceptance from eventual delivery. Pending/ambiguous receipts are never automatically dispatched again. Schema v75 retains existing receipts. Real packaged Windows provider delivery remains unverified.
