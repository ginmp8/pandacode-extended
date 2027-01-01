# Task specialist invocation — issue #238, first vertical slice

Source issue: [ginmp8/pandacode-extended#238](https://github.com/ginmp8/pandacode-extended/issues/238), fetched from the authorized public GitHub API on 2027-01-01 at base `82529e2619bf50c5687525ed6d710cbf9304ed7b`. This file freezes REQ-01..06 and AC1..5 for this slice.

## Frozen issue requirements

- **REQ-01 — Explicit task-to-bot invocation:** provide a discoverable composer/control and a supported task-agent tool/API for selecting one or more existing eligible specialist bots by stable identity, submitting a bounded assignment from within the task, and observing the actual recipient/model/skills and run state. Support human-initiated and agent-proposed delegation using existing approval semantics. Do not allow a prompt to create new permissions.
- **REQ-02 — Scoped handoff:** include the originating task ID, authorized project/worktree/repository, exact source commit/diff or approved artifact references, assignment, acceptance criteria, and context/memory policy. Default to minimal context, explicit artifact access, fresh context when appropriate, and read-only review; preserve the recipient's effective restrictions. No implicit entire transcript, secret, unrelated project, or channel redistribution.
- **REQ-03 — Composable workflow:** allow a single invocation, sequential steps (review → security → tests), parallel independent steps, and a bounded dependency graph with typed results/conditions (e.g., stop downstream on HOLD/failure, return findings to author). Support user-created reusable presets and open-ended number of configured specialists without unlimited execution: validate acyclic graph, bounded concurrency, fan-out, depth, time and cost limits, reject recursion/self-delegation and incompatible capabilities. No automatic skill/permission changes.
- **REQ-04 — Task-native lifecycle and evidence:** show queued/running/failed/finished/skipped per step, author and bot identity, exact input snapshot, actual skill invocation, output/evidence, errors and final outcome in the source task. Pause/cancel/retry/resume safely; preserve correlation and idempotency across restart, stale callbacks and duplicate requests. No fake success from a dispatch or an agent's claim alone. Canceling a workflow must not terminate unrelated bot conversations.
- **REQ-05 — Separation of duties and integration:** author cannot self-approve; for code review one independent specialist can coordinate separate standards/spec-delta workers using the RhapsodIA Code Review workflow. Security bot may independently report findings. The developer receives outcomes and may fix/retry on a new exact snapshot; prior approval is invalidated when the reviewed commit changes. Respect repository protections, user approvals and explicit effect scopes.
- **REQ-06 — UI/transport parity:** make the workflow usable from ordinary native desktop and supported localhost browser tasks, with a clear per-step status panel, artifact/evidence links and follow-up. Reuse native typed command/event surfaces and existing bot settings; document supported vs unavailable operations. Preserve ordinary Team/Council behavior with feature off.

## Frozen acceptance criteria

1. In a real ordinary task using OpenCode, select an existing independent reviewer without manually opening its bot chat. The bot receives only the authorized frozen test diff/issue, executes its configured workflow, and the original task displays a correlated verified result.
2. Configure a sequential reviewer → security workflow and a parallel pair; verify distinct native runs, dependency ordering, results and terminal status. HOLD/failure or cancellation blocks dependent steps without masking completed work.
3. Reject missing/disabled/unauthorized specialist, cyclic graph, invalid context scope, over-budget request and self-review. Exercise stale SHA, repeated submit, interrupted runtime, resume, cancellation and old callback behavior; no duplicate effects.
4. Verify read-only reviewers cannot mutate source, without broadening their permissions; private memory/context and unrelated repositories remain isolated. No secret leakage or external publication without authorization.
5. Existing bot-to-bot messages, Shared Channels, Team, Council, SuperAgent and ordinary task execution remain compatible. Validate actual native provider sessions and browser/native UI behavior with deterministic tests and exact evidence, not just mocks.

## First vertical slice: goal and scope

Implement one bounded, named persistent specialist invocation originating from an ordinary local desktop task, with a correlated result verified by the native run-end hook.

In scope:

- One named existing persistent specialist bot per invocation, resolved by stable ID or unambiguous exact name.
- Feature control `taskSpecialists`, off by default. Existing task approval semantics apply to the agent tool; the desktop command requires the main window.
- Frozen minimal handoff: source task ID, project ID, exact canonical source worktree path, exact source commit resolved natively, one saved `turn_changes` change ID with bounded summary and file patches, assignment, acceptance criteria. The selected change must be attributable to the current task and carry captured worktree/commit provenance matching the canonical source workspace and current HEAD; legacy, unattributed, concurrent, stale, mismatched, sensitive, binary, unknown or oversized snapshots are rejected before any recipient or invocation row is created. No source transcript or source messages are included. Frozen patches are screened best-effort for sensitive paths and credential-like values, but screening is not a guarantee that no secret remains.
- Dedicated fresh recipient conversation (`bot_threads.external_id = specialist:<invocation-id>`), preserving the recipient's configured provider, model and reasoning effort through the existing bot gateway. Specialist recipient turns use the gateway's scoped conditional brief policy: the selected bot's own role/instructions only, never its persistent saved memories, standing goals, soul, MCP names, skills or generic bot tools. Hide internal specialist threads from the bot Conversations list while keeping them reachable to native stop/delete cleanup.
- Native read-only enforcement for the recipient run by reusing `architect::reviewer_security::ReviewerToolPolicy::NativeReadOnly` and the existing reviewer boundary/plan-mode host filtering. No prompt text grants permissions.
- Durable sidecar table `task_specialist_invocations` created from `bots::upgrade_schema` (no app-wide schema version bump). Typed commands `task_specialist_options`, `task_specialist_invoke`, `task_specialist_cancel`; typed event `task-specialists-changed`; agent tool `pandacode_invoke_task_specialist`.
- Lifecycle `dispatching → running → completed | failed | cancelled`; dispatch never reports `completed`. Only the native run-end callback for the exact target session can settle `completed` or `failed`, with a bounded result digest. Duplicate callbacks and mismatched/old correlation are rejected without mutation. Startup marks interrupted active rows `failed`.
- Cancel transitions only that invocation and stops only its dedicated target session; it never stops the recipient bot's desktop conversation or unrelated work.
- Visible status strip and invoke control in ordinary task composer (desktop), with feature/permission/unsupported states. Browser tabs refuse these commands as desktop-only (`web_blocked_command`) and the UI states that boundary.
- Deterministic Rust unit tests and browser preview tests for this slice.

Non-goals / owed by later increments:

- Multiple simultaneous specialists, sequential/parallel/dependency-graph workflows, typed HOLD conditions, reusable presets, fan-out/depth/time/cost budgets.
- Retry/resume of an interrupted invocation; resume only restarts ordinary tasks.
- Standalone hosted RhapsodIA review workflow invocation, author retry loop, invalidation UI for prior approvals, GitHub publication or effect grants.
- Browser-tab invocation transport parity; this slice makes the browser boundary explicit and unsupported.
- Actual native provider end-to-end or a real OpenCode reviewer run. This environment has another Rust build active and no installed `node_modules`; Rust compilation/tests and Playwright are recorded as not run until capacity allows.

## Contract

### Feature control

`Settings.task_specialists` serializes as `taskSpecialists`, defaults `false`; `feature_controls_set` accepts key `taskSpecialists`. Off rejects invoke with `task_specialists_disabled:`.

### Table

`task_specialist_invocations` columns: `id`, `source_session_id`, `source_project_id`, `source_worktree_path`, `source_commit`, `source_change_id`, `assignment`, `acceptance_criteria`, `target_bot_id`, `target_session_id UNIQUE`, `idempotency_key`, `status`, `context_json`, `artifact_sha256`, `bot_snapshot_json`, `permission_policy`, `correlation_id UNIQUE`, `result`, `result_sha256`, `result_truncated`, `error`, `created_at`, `started_at`, `finished_at`, `updated_at`, plus `UNIQUE(source_session_id, idempotency_key)` and source/target indexes.

### Change provenance and artifact screening

Attributable `turn_changes` summaries now persist optional back-compatible JSON fields `capturedWorktreePath` (canonical checkout captured with the snapshot) and `capturedCommit` (full HEAD at capture). No global database migration is added. Older summaries omit these fields and are treated as legacy/unattributed. A specialist handoff requires `attributed=true`, `concurrent=false`, a complete/untruncated summary, exact task/change ownership, a canonical captured worktree matching the current source workspace, and a captured commit matching current source HEAD. Changed file paths must be safe and non-sensitive; binary, truncated, unknown/error or missing patches are refused; aggregate frozen patches must fit the 64 KiB specialist artifact budget; patches are screened best-effort for credential-like values and refused if detected. Context policy exposes `secretsScreened=true`, `secretsGuaranteedAbsent=false` and an explicit limitation that screening is not a guarantee; it does not claim `secretsIncluded=false` as an unconditional promise.

### Agent tool

`pandacode_invoke_task_specialist` input: required `botId` (stable bot ID or unambiguous exact name), `assignment` (1..8000 chars), `changeId` (saved `turn_changes` UUID for the current task), optional `acceptanceCriteria` (0..4000 chars), `idempotencyKey` (0..128 printable chars). Any image/attachment, mode, model, skill, permission, transcript, or extra field is rejected by the strict schema. It is a host approval tool like other mutating task tools, and it is only offered and dispatched for an attended ordinary local desktop task turn. Web tabs, headless/service hosts, unattended native launches (including `send_message`/agent-tool follow-ups) and team/reviewer paths omit the tool from the host catalog and fail closed in the dispatcher before any invocation mutation; no model-supplied argument can set the origin.

The complete composed handoff prompt is validated against the shared native gateway inbound boundary (`32 * 1024` Unicode scalar values) before the recipient conversation or durable invocation row is created or any launch begins. Over-bound handoffs fail closed with `specialist_over_budget:` and zero mutation; ordinary gateway messages keep their existing truncation behavior.

### Commands

- `task_specialist_options(session_id)` → `{ enabled, available, reason, source: { sessionId, projectId, worktreePath, commit, latestChangeId }, specialists: [{ id, name, role, provider, model, mode, skills, available, reason }], invocations: TaskSpecialistInvocation[] }`. Private bot instructions, memories, prompts and transcript are never returned.
- `task_specialist_invoke(session_id, bot_id, assignment, change_id, acceptance_criteria, idempotency_key)` → the durable invocation (`dispatching`/`running`, never `completed`). Same source + same idempotency key with identical payload replays the existing row with `replayed: true` without a second recipient; conflicting payload returns an error.
- `task_specialist_cancel(session_id, invocation_id)` → updated cancelled invocation; stops only `target_session_id`.
- Commands are main-window-guarded desktop commands and listed in `web_blocked_command` (`DESKTOP_ONLY`), so `/api/invoke` returns 403 `This command is only available in the desktop app.`

### Event

`task-specialists-changed` payload `{ sessionId, invocationId }`. UI refreshes `task_specialist_options` for the source task. Completion is never inferred from this event alone; the typed row carries `completed` only after native run end.

### UI

- Settings → Feature controls: `Invoke persistent bots from ordinary tasks` (`taskSpecialists`), off by default.
- Ordinary task composer toolbar: `Specialists` button (`#composer-specialist`, data-action `task-specialist-menu`) opens eligible specialist choice then a bounded assignment dialog with acceptance criteria and the task's saved change snapshot. Hidden in bot-owned threads, chats, remote and cloud tasks. The dialog explains that recipient saved memories are omitted and that frozen-file screening is best-effort, not a guarantee that no secret remains.
- Composer strip (`[data-task-specialists]`) lists invocations for the task: status, specialist name, provider/model/skills, commit/change ID, bounded result or error, cancel action for active ones. Browser mode shows an explicit desktop-only notice instead of invoking.

## Verification targets

- Deterministic Rust tests in `src-tauri/src/bots/specialist.rs` cover success (one distinct recipient), negatives, duplicate/stale correlation, cancellation isolation, source/bot invariance, read-only policy and no permission expansion. Corrective tests also cover the shared gateway 32,768-character boundary (40 KiB ASCII over-bound rejection with zero mutation, Unicode character-vs-byte boundary, exact positive delivered text/artifact digest), captured worktree/HEAD provenance (legacy/unattributed/concurrent/stale/wrong-worktree rejection and positive frozen identity), sensitive/oversized artifact rejection plus omitted recipient private memory, and origin-bound host catalog/dispatcher denial with zero mutation.
- Browser preview tests in `tests/task-specialists.spec.ts` cover control/dialog, status/result, feature-off, cancel, unsupported web notice and the truthful best-effort screening/omitted-memory dialog copy.
- Allowed in this environment: source checks, `git diff --check`, Node tests that do not require dependencies.
- Verified before this corrective change: the prior 13 Rust unit tests in `bots::specialist` and 6 Playwright tests in `tests/task-specialists.spec.ts` passed. The new corrective Rust/UI tests and updated code in this pass have NOT been run here yet (this corrective agent pass made source edits only; no shell/compile/Playwright execution was permitted). Actual execution is left to Rook: `cargo test --manifest-path src-tauri/Cargo.toml bots::specialist`, full Rust build/typecheck, and the focused Playwright file.

## Implementation coverage in this checkout

- `src-tauri/src/bots/specialist.rs` (new): owns `task_specialist_invocations` DDL/indexes (`upgrade`) called from `bots::upgrade_schema`; `reconcile_interrupted` called from `bots::startup_prepare`; feature-gated `prepare_invocation` with source validation (ordinary local desktop task only), stable ID/unambiguous exact-name resolution, paused/self/owner-only/incompatible rejection, frozen artifact validation/provenance/screening from `turn_changes::summary`/`detail`, exact `HEAD` via `workspace::git_inspect`, complete-prompt validation against the shared gateway boundary before recipient/persistence/launch, artifact/result SHA-256, duplicate idempotency replay/conflict, dedicated `bot_threads` row `specialist:<invocation-id>` via `bots::thread_session`, lifecycle (`dispatching → running → completed | failed | cancelled`), target-only settlement from `bots::gateway::run_finished`, isolated cancellation, bounded result (<= 32 KiB) and errors, options projection, typed event emit, and typed commands `task_specialist_options`, `task_specialist_invoke`, `task_specialist_cancel`. The shared backend `invoke` is also called by the agent tool only after the turn-origin host gate.
- `src-tauri/src/bots.rs`: `specialist` module, sidecar upgrade hook, startup reconciliation hook, `guard_main` visibility, and public `threads()` filtering of `specialist:` conversations (owner_of, owned_sessions, stop/delete/reset keep reaching them).
- `src-tauri/src/bots/gateway.rs`: shared inbound helper preserves ordinary truncation while `validate_exact_inbound` lets internal handoffs reject over-bound text before mutation; specialist recipient turns get the scoped conditional brief (role/instructions only, no persistent saved memories/goals/soul/MCP/skills/tools); specialist target runs settle only in `run_finished` by exact target session, skip backup-model failover/queue drain, and are denied provider approvals in `native_approval_gate`.
- `src-tauri/src/lib.rs`: normal launch reviewer-policy path now consults `bots::specialist::read_only_policy` and returns `ReviewerToolPolicy::NativeReadOnly` (therefore normal effective plan mode, no host tools, no permission expansion); typed commands registered in the main invoke handler. Run admission threads its trusted `Origin` into base tool-host construction so unattended runs omit/deny the specialist tool.
- `src-tauri/src/agent_tools.rs`: strict `pandacode_invoke_task_specialist` catalog schema (only `botId`, `assignment`, `changeId`, optional `acceptanceCriteria`, optional `idempotencyKey`) and dispatch through the shared backend; included in normal desktop `approval_tools` membership but omitted and denied for web/headless/unattended/team-reviewer hosts by native host policy, never by model arguments.
- `src-tauri/src/turn_changes.rs` / `turn_changes/stored.rs`: attributable captures persist optional back-compatible `capturedWorktreePath` and `capturedCommit` in the existing summary JSON (no schema migration); legacy summaries have no provenance and are rejected by strict consumers.
- `src-tauri/src/bots/specialist.rs` eligibility also reuses the existing `architect::HARNESSES`, `model_routing::allowed`, `model_health::is_healthy`, `providers::executable`, `providers::validate_reasoning_effort` checks plus the read-only-compatible harness list, without modifying the existing Council reviewer path in `architect/bot_reviewers.rs`.
- `src-tauri/src/feature_controls.rs`: `Settings.task_specialists` serializing as `taskSpecialists`, default `false`; `feature_controls_set` accepts `taskSpecialists`.
- `src-tauri/src/web_server.rs`: `task_specialist_options`, `task_specialist_invoke`, `task_specialist_cancel` in `web_blocked_command` (`DESKTOP_ONLY`) and `task-specialists-changed` in `web_blocked_event`, so `/api/invoke` returns 403 desktop-only and browser tabs cannot subscribe to the desktop-only event.
- `src/task-specialists.ts`: dialog copy states omitted recipient saved memories and best-effort screening limitation; invocation/status behavior remains desktop-only.
- `tests` inside `specialist.rs`: deterministic Rust unit tests (no sleeps) cover success with one distinct dedicated recipient, feature off, all source rejections, resolution/eligibility rejections, change ownership/budget/extra-field schema rejections, idempotency replay/conflict, duplicate/stale/cancelled/wrong-target settlement, cancellation isolation, source/bot/checkout invariance, read-only policy and no permission expansion/approval denial, bounded result/digest, secret/transcript/raw-prompt exclusion, public thread hiding, and startup interruption reconciliation, plus corrective tests for the gateway boundary, captured provenance, artifact screening/private memory omission and origin-bound tool denial. `feature_controls.rs` tests assert default off.

## Still owed / limitations (not claimed here)

- Prior verification before this correction: 13 Rust tests in `bots::specialist` and 6 Playwright tests in `tests/task-specialists.spec.ts` were verified passing. The corrective edits and new causal tests in this pass are NOT yet run by this agent; Rook runs actual Rust/typecheck/Playwright checks after handoff. No native OpenCode reviewer run, real provider session, real model call, browser/native UI proof, or issue AC1–AC5 runtime evidence is claimed.
- Credential/secret screening is best-effort path and pattern screening only; it can miss secrets and is not an unconditional guarantee. The UI copy, handoff prompt and context policy states this limitation explicitly.
- Multiple simultaneous specialists, sequential/parallel/dependency-graph workflows, typed HOLD conditions, reusable presets, fan-out/depth/time/cost budgets, retry/resume of interrupted specialist invocations, standalone hosted RhapsodIA review invocation, author retry loop, prior-approval invalidation UI, GitHub publication/effect grants and browser-tab invocation transport parity remain as listed in the non-goals above.
