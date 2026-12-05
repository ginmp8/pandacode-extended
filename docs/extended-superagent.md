# Extended SuperAgent orchestration

> **Implementation status:** Partial native implementation. S0 source mapping,
> S1 manual read-only Ticket/Mandate/Assignment dispatch and audit, and part of
> S2 presets/UI exist. S1 task-scoped writable authority, full S2 integration,
> and S3–S6 remain incomplete. No overall acceptance is claimed.
> All development remains on `feat/issue-131-superagent`.

**Authoritative specification:** [Issue #131](https://github.com/ginmp8/pandacode-extended/issues/131)

**Integration target:** `extended/development`  
**Working branch:** `feat/issue-131-superagent`

## Purpose and ownership

Implement native, durable SuperAgent orchestrations using **existing bots** and
the application's current gateway, queue, storage, sessions, permissions,
Architect/Council, Skills, GitHub integration, and headless runtime. Do not create
another bot registry or independently reimplement Council authorization.

The UI belongs under **Bots → Orchestrations**. Existing direct chats, shared
channels, task execution, permissions, and import/export must remain
backward-compatible. Default autonomy is **Off**; proactive actions require
explicit, versioned, task-scoped authority and native enforcement.

## Source baseline and dependency map

The implementation is anchored to the [S0 source audit](extended-superagent-source-map.md).
That audit pins the exact branch SHA, entrypoints, native authorization and
callback paths, durable-state gaps, test owners and integration gates. It
intentionally distinguishes **source inspection** from **executed acceptance**.

## Delivery sequence

| Stage | Code and evidence required |
| --- | --- |
| S0 — Source baseline | Pin current branch and trace bot dispatch, callbacks, shared queue, sessions, permissions, storage, Architect/Council, manifests, headless mode, and GitHub. Document source references and baseline checks. |
| S1 — Manual native MVP | Implement durable Task, Mandate and Assignment identity, manual admission, correlated existing-bot execution, bounded authorization, stop and terminal settlement. Council remains Off by default. |
| S2 — Presets and UI | Add Bots → Orchestrations, preset CRUD, backups/import/export, status/progress and attention controls with regression coverage. |
| S3 — Council | Reuse the actual native Council cycle/revision/approval contract without making Shared Channels compulsory. Deny stale, unavailable, failed or unauthorized review. |

An admitted Ticket with reviewer roles in its immutable Team profile remains review-required even when the native Council team or reviewer bot is unavailable. A malformed admitted profile also denies legacy manual acceptance. This is a finalization guard, not native reviewer launch or a verified verdict; Council-required execution remains unsupported until the task-bound native contract is connected.
| S4 — Sources and policies | Add policy-driven GitHub/event/schedule subscriptions with Off/Observe/Auto, filtering, cursor deduplication and bounded authorizations. |
| S5 — Recovery/headless | Prove restart, idempotent external effects, concurrency, cancellation, budget/watchdog and desktop/serve consistency. |
| S6 — Verification and docs | Trace AC-01–AC-31 to implementation, executable tests, commit SHA, CI evidence, and honest gaps. Preserve optional manual cases as deferred. |

## Autonomous implementation gates

1. Before each stage, re-read issue #131 and the current branch HEAD. Use
   repository evidence to freeze affected contracts and build focused automated
   tests. Make only necessary changes on `feat/issue-131-superagent`.
2. Implement functional native behavior, then validate Rust, TypeScript and
   Playwright paths as applicable. Inspect required CI checks on the **exact**
   commit and repair failures without weakening or skipping tests.
3. Preserve one active stage and one Git writer. Continue immediately to the
   next verified stage when possible; otherwise retain code and precise status
   for the next scheduled invocation. Preserve a linear single-parent history.
4. Do **not** require owner-operated manual tests, Desktop access or provider
   credentials. Record unexecuted authenticated/live cases as
   `not_run — user-deferred`. This deferral never waives native security,
   permission, data-integrity or runnable automated requirements.
5. For S6, publish an AC-01–AC-31 ledger with source path, test ID,
   execution command, exact SHA, CI link, result and residual risk. Do not
   label unverified functionality complete.
6. Keep the pull request in **draft** until implementation and applicable
   automated acceptance are complete. Never automatically merge, release,
   approve or close the parent issue.

## Verification ledger

| Checkpoint | Status | Evidence |
| --- | --- | --- |
| Issue #131 specification and S0–S6 sequence | Recorded | GitHub issue #131 |
| S0 source map | Source-authored; baseline CI tracked separately | `docs/extended-superagent-source-map.md` |
| S1 native read-only manual task | Partially implemented; exact-HEAD CI required | `src-tauri/src/superagent.rs`; native `superagent_snapshot` |
| S2 presets and task inspector | Partially implemented; browser tests cannot prove real provider execution | `src/superagent-ui.ts`; `tests/superagent.spec.ts` |
| S3–S5 full integration | Incomplete | See issue #131 |
| S6 AC-01–AC-31 automated evidence | Not yet complete | See issue #131 |
| Authenticated/manual provider scenarios | Not run — user-deferred | Not a code-stage gate |

**Note:** This file is the initial draft-PR scope declaration, not a substitute
for the feature implementation, tests, or later source-backed documentation.


### Native companion-manifest recovery snapshots

A confirmed desktop companion-manifest import preflights every referenced bot.
If it will create presets, the native importer first writes and verifies a
configuration-only snapshot to the existing private `bot-backups` directory
as `orchestrations-*.json`, reusing the legacy backup's exclusive atomic
writer. The command returns `backupPath` for the verified snapshot.
An unchanged reimport does not create duplicate presets or backup files.
Backup creation/verification failure causes no orchestration mutation.

Snapshots contain no Ticket, Mandate, session, credential, memory, or approval
state. Restoration requires a new explicit preview and confirmation, with
imported presets disabled by default. Legacy bot manifest and Git sync remain
separate: importing bots or shared channels never implicitly enables
orchestrations.

### Safe editable examples

The creation form provides **Software Development** and **Issue Resolution** name templates.
These are configuration-only suggestions: they neither choose existing bots nor
create profiles, enable a policy, grant tools or start a task. Both bot IDs
must be chosen explicitly, and the created preset is disabled.

### Explicit GitHub thread references (partial S4)

The trusted local Bots → Orchestrations Ticket detail can now link an exact `issue:NUMBER` or `pull:NUMBER` to a configured Off/Observe GitHub source from the same orchestration. Native SQLite v42 stores at most 16 source-thread references per Ticket, rejects foreign tasks and conflicting owners, preserves links across restart, and does not modify task authorization or launch a provider. This is **manual context metadata only**, not authenticated GitHub event delivery, subscription notifications, Auto policy, or authorization for write tools. Those integration steps remain pending.

## Checkout identity and native admission (S1)

SQLite v47 refreshes the native SuperAgent assignment lease triggers. Local
projects with the **same stored checkout path** share an exclusive running
assignment lease even when project IDs and selected bots differ. Manual
preflight, ordinary-session conflict checks and provider admission use
matching exact-path protection. A rejected admission creates no tool grant.

New Demands pin each configured Team member's project checkout path in the
immutable admission profile. Reassigning that path under the same project ID
denies provider admission and prevents late callbacks from becoming approvable
evidence. Existing read-only task profiles without this field remain readable.

Immediately before native SuperAgent provider launch, a prepared resume ID must
match the current task session. A nonempty ID must have a native usage link for
that exact session and no current or historical link belonging to any other
session. Ambiguous or unattributed history is denied without exposing the
provider identifier. Ordinary chats retain their existing resume behavior.
This is a read-only task isolation fence, not a scoped-write grant.

This protection compares stored checkout path strings. It does **not** claim
equivalence for symlink targets, relative aliases or case-folded paths.
Writable tools and remote effects still require separate task-scoped native
tool/provider grants; this change does not enable them.

Linked PR Check Run observations, including empty and pending-only windows, must match the numeric repository identity of every previously attested same-name source linked to the Ticket. A conflicting repository incarnation is rejected without creating a receipt, pinning the Check Run source, advancing its cursor, or issuing authority. A compatible empty/pending-only window remains observational only; it is not completed CI evidence.

### Local external-effect receipt quarantine

In the Desktop Demand inspector, open **External effect receipts**, inspect the native receipts, and explicitly confirm **Quarantine pending effect** for the specific pending identity. The main-window-only command and headless quarantine use the same native transaction: exact Ticket revision, effect key and payload SHA-256, atomic audit, and idempotent replay of an already uncertain receipt. The operation changes only the local receipt to uncertain; it neither stops a live provider nor verifies a remote outcome or grants replay. Applied receipts cannot be demoted. Independently verify the live host and reconcile the remote outcome before considering further effects.

### Recovery of unsettled native assignment pointers

An admitted native Assignment must durably claim its own task turn within five minutes of reservation. The provider admission/callback fence and watchdog reject a missing or late claim; a timely claim is not proof of provider launch or success, and silent claimed turns retain the existing 30-minute overall attempt ceiling. The recovery inspector exposes `missedNativeTurnStarts`, separately from the overall wall-clock expiry count. The existing revision-bound expiry quarantine can interrupt a missed start without restarting a live host, releasing no new authority and never replaying uncertain effects. This is a bounded startup-progress safeguard, not a general streaming inactivity detector.

Both live watchdog recovery and explicit headless quarantine retire unconsumed dispatch intents against the superseded Ticket revision in the same transaction as Mandate revocation, Assignment interruption, effect quarantine and audit. If the dispatch rejection audit cannot be persisted, the recovery transaction rolls back; an admitted dispatch receipt is never modified. This prevents a stale pending intent from remaining in the offline queue after recovery and does not authorize any provider replay or remote reconciliation.

A non-running Demand must not retain an active Assignment pointer, even if its underlying attempt is already finished or missing. Native finalization and the Desktop inspector deny human acceptance until recovery; the headless recovery inbox exposes the fault without mutating it. Startup recovery, the live watchdog, or revision-bound terminal quarantine revoke the Mandate, clear the pointer, preserve finished evidence and terminal verdicts, and never infer a remote effect outcome. Nonterminal inconsistent Demands are interrupted rather than approved or automatically replayed. A trusted local headless operator can explicitly run `pandacode serve --quarantine-inactive-orphan <ticket-id> <revision>` for a queued, blocked, waiting_approval or waiting_review Ticket with a running Assignment or stale active pointer. This mirrors the live watchdog's interruption semantics, rejects a stale revision or healthy Ticket, preserves unresolved effects as uncertain and does not claim that a remote provider stopped. Terminal Tickets retain their separate quarantine command. This does not implement a provider-effect dispatcher or remote reconciliation.

### Bounded structured Coordinator proposals

Successful structured Coordinator responses are retained up to the native 16 KiB
reviewed-plan byte budget rather than the generic 4,096-character evidence
preview. The whole response is classified before truncation, so a late JSON
route cannot silently become unreviewed free-text advice. Oversized structured
responses retain an explicit native diagnostic and audit event, not a partial
JSON plan. The operator must still save a bounded reviewed plan before native
Worker dispatch. Every item in the initial reviewed dependency plan must
explicitly identify an admitted Worker and routing rationale; a single-item
default route or a mixed routed/unrouted batch cannot resolve pending review.
The native transaction rejects the entire invalid batch without advancing the
Demand revision, and the Desktop plan editor explains the requirement. The
original role, revision, dependency and attempt-budget checks remain mandatory.
Worker and ordinary advisory evidence retain their
existing preview limit. This is not an automatic write or Council grant.

### WorkItem correction feedback on explicit retry

A native human rejection of a finished WorkItem records the exact WorkItem,
Assignment and rejected Ticket revision with the operator's reason. An explicit
retry of that same item receives the reason in its bounded native packet before
the next provider admission, even when optional Coordinator advice is truncated.
The feedback is correction context, not a grant or approval. Accepted items,
other items and older unbound rejection history are not reused as instructions.
Ordinary rejection never schedules a retry by itself; existing authorization,
attempt budget and read-only execution limits still apply. The operator may
explicitly choose **Continue independent reviewed WorkItems** in the rejection
form (or use the separate headless `--reject-ticket-and-continue` command).
The same native transaction records the negative decision and, only when the
previously authorized plan digest, dependency frontier, assignment correlation
and live mandate remain valid, queues a new unattempted independent WorkItem.
The rejected item and its dependents remain unaccepted; the operator must
explicitly authorize any repair. No positive grant, Council verdict, provider
completion or external effect is inferred. If the independent continuation
cannot be queued, the negative decision remains durable with a pause audit.

### Unsettled assignment pointers in effect recovery views

The Ticket effect history and global/Team reconciliation queues require live
host verification when an unresolved receipt belongs to a Ticket with an
unsettled active Assignment pointer, even if the attempt row is no longer
running. This matches the native recovery inspector. Explicit revision-bound
quarantine can clear the pointer but cannot attest that a provider stopped or
that the remote effect succeeded. The receipt remains unresolved and must be
independently reconciled; no automatic replay is permitted.

### Conflicting running Assignment recovery

Native provider authority requires exactly one running Assignment for a Ticket, not merely a matching active pointer. If a legacy or damaged database contains competing running attempts, the active provider is denied further native admission and its completion callback cannot contribute a plan or result. Callback settlement revokes the Mandate, records the rejected result without retaining provider output, and leaves the other attempt's lease visible for native recovery; it does not claim that the other provider was stopped. Ordinary session policy classification is unchanged. This is a read-only admission and recovery fence, not positive Worker write authority or authenticated remote reconciliation.

The shared native provider approval response also rejects positive approvals for task-owned read-only Assignments, even if an unexpected permission card is pending or the bot thread was detached. Explicit denials and ordinary chat approvals remain available. This is an additional transport boundary, not a new grant mode.

Native human acceptance also rechecks the exact finished Worker attempt, its admitted role, task thread, session profile and checkout. A valid callback does not authorize later acceptance if the session or admitted profile has changed before the operator confirms. A denied acceptance retains the existing evidence, revision and audit without completing the Demand or advancing a reviewed plan. Desktop and headless share this gate; it grants no Worker write permission or Council verdict.

A provider that is still registered as running after a native Assignment settles keeps its original Assignment bot and Ticket project fenced, even if its mutable bot thread has been removed or its session metadata has changed. Manual preflight and the ordinary/native run-admission boundaries consult this durable identity until the provider actually exits. Unrelated ordinary chats remain unaffected by the native fence. This does not issue writable Worker authority.

### Typed issue intake before Demand staging

Authenticated issue lifecycle receipts cannot carry a pull-request marker.
When an issue or PR-comment payload supplies an issue browser URL, that URL
must match the exact repository, typed thread and number verified by the
native Events adapter. Contradictory metadata rejects the observation before
receipt, cursor or Ticket context writes. This preserves explicit native
staging of permitted issue receipts; Observe does not launch providers or
confer Auto execution authority. The native typed intake accepts opened, reopened and assigned issue/PR receipts for explicit local staging. GitHub assignment metadata never selects a local Worker or grants permissions; unassignment and other activity remain observation-only.

A staged Demand retains its immutable numeric repository and typed thread ownership
when an operator unlinks the active subscription. Another Demand in the same Team
cannot claim that thread through a manual link or first authenticated attestation
of a legacy alias. The original owner may restore its subscription explicitly;
different repository IDs, Teams and thread types remain independent. No new
execution grant or inferred launch follows from linking or unlinking.

## Admission-pinned Worker Skill reference delivery (partial S2 / #148)

The read-only Worker launch path now supports bounded, admission-pinned Skill
reference text for the known Claude and Codex harnesses as well as the existing
prompt-based harnesses. This uses the same verified package/dependency closure
and prompt budget, not the native Skill tool. Text supporting files are included
only within the existing bounds; an unsupported binary or oversized package is
unavailable, not silently truncated. At launch, the exact package is rechecked
against the admitted digest and session-level disable switches. A previously
unsupported or unavailable admission snapshot is not upgraded retrospectively;
new delivery requires a newly admitted Demand.

No checkout, harness-home or Council staging directory is created or modified
by this Worker reference path. Council reviewer file staging is unchanged.
The reference prompt is not an invocation or executed-check receipt and does
not confer a tool grant. Native file-based Skill invocation and its isolated
lifecycle remain unimplemented. Ordinary bot Skill activation is unchanged.

### Worker Skill reference readiness before admission

The native Team inspector resolves each Worker's complete assigned Skill bundle
using the same bounded reference-text resolver as admission. It reports
`bounded_reference_ready`, `bounded_reference_unavailable`, or `unsupported`
separately from package installation, safety findings, and invocation evidence.
The entire bundle must resolve; an individual installed package does not prove
that its dependencies or the combined prompt fit. The scan neither installs nor
activates Skills. The inspector rejects a result if the ordered Worker/provider/
assignment inputs changed during the scan, including edits to ordinary bot
profiles that leave the Team revision unchanged. This is diagnostic readiness,
not a live provider capability, permission grant or proof of execution; admission
and launch still re-resolve and verify their own pinned inputs. Reviewer and
Coordinator eligibility and actual invocation remain unverified by this view.

### Global pause and queued dispatch authority

SQLite v65 persists an explicit SuperAgent pause decision shared by Desktop and detached hosts using the same database. Before the first explicit toggle, legacy local feature controls still apply. While paused, peer intake, dispatch, provider admission, result settlement and acceptance cannot acquire fresh authority. The pause survives a failed retirement audit; resume retires every unconsumed intent (including CLI-only requests) and revokes live Mandates before clearing the shared fence, preserving receipts, audit, existing Assignment/lease ownership and other Demand history. A rejected request key remains a history lookup; a fresh dispatch requires explicit confirmation and a new key. A rapid resume cannot restore a pre-pause live Mandate. Native watchdog/callback settlement remains responsible for provider termination and checkout release. Ordinary bot feature controls retain their existing setting; this does not establish provider stop evidence, Worker write grants or external-effect reconciliation.

### Restart recovery of local dispatch intents

At native host startup, after interrupted Tickets and pending external effects are recovered, expired or revision-stale unadmitted dispatch intents are retired with one durable rejection audit per intent. Current, explicitly authorized pending intents and historical admitted/rejected receipts are preserved. This cleanup never reserves an Assignment or invokes a provider. If its audit cannot be persisted, the optional cleanup is rolled back as a unit and a bounded diagnostic is emitted; the ordinary native admission fences still reject obsolete intents. A new dispatch requires fresh operator confirmation and a new request key, not a replay of a rejected intent.

### Joining reviewed WorkItem dependencies

A reviewed dependency plan may include `dependencyRequestKeys` (up to 15 additional predecessor keys) alongside the legacy optional `parentRequestKey`. Keys must be unique and refer to already persisted same-Demand WorkItems or earlier items in the reviewed batch. SQLite v64 seals the additional dependency set without rewriting existing parent links. A join cannot dispatch until every predecessor has correlated, accepted native evidence; the Worker receives bounded excerpts, not new authority. Final human acceptance also requires correlated, nonempty native evidence for every previously accepted WorkItem, including independent siblings. Missing historical evidence prevents Demand completion and rolls back the last acceptance, but does not prevent independent planned work from progressing. This is a correlation and availability check, not a cryptographic content attestation. A live dependent plan prevents cancellation of its prerequisites. The native graph includes each dependency edge and a separate native WorkItem-to-Assignment edge for every recorded attempt within the bounded graph, including rejected attempts and retries. The assignment inspector shows its persisted WorkItem identity; a legacy unbound attempt remains unbound. Neither graph edges nor the inspector grant execution or imply delivery. Desktop and headless use the same transaction and replay checks. Additional predecessor order is immaterial on identical request-key replay; changed or duplicate predecessor identities are rejected and the original stored ordering remains unchanged. Single-item cancellation keys beginning with `branch.` or `branch-child.` are reserved for native atomic branch cancellation and cannot be supplied by a leaf caller. Execution remains serial, read-only and subject to existing operator authorization; this does not enable automatic grants, parallel writes or Council completion.

Reviewed Desktop and headless plan progression now binds the complete additional dependency graph in its native digest. Plans without extra edges keep their legacy digest; a historical join intent whose digest did not cover those edges is stale and requires a new explicit confirmation. The existing native admission, evidence, cancellation and retry guards still apply. No prior intent is rewritten or automatically replayed.

### Recoverable reviewed Worker failures

An authorized failed provider callback on an exact admitted reviewed WorkItem with remaining immutable Worker budget preserves the failed Assignment and blocks the Demand for a fresh explicit operator decision. It clears the current approval evidence, records a native failure audit, and creates no continuation. The existing reviewed-plan command or Desktop control may then advance an independent new item before an explicitly authorized repair. The failed item cannot satisfy a dependency or a final acceptance. Revoked, stale, unbound and exhausted attempts never receive new authority. Ordinary unplanned failures retain their terminal state; no old terminal Ticket is reopened. This remains read-only, not autonomous failure continuation or external-effect reconciliation.

### Reviewed plans and live Worker contention

A previously reviewed dependency plan can advance a different dependency-ready, unattempted WorkItem when its original Worker is occupied by a live native conversation in a separate checkout. No WorkItem is reassigned and no ordinary one-item retry is silently substituted. The native admission transaction still checks the selected Worker, immutable plan, Mandate and all project/checkout leases. If every eligible route is occupied, the original dispatch intent remains pending within its finite expiry; an overlapping checkout or unknown live-session metadata cannot be bypassed. Desktop and headless hosts use this same selection. Human acceptance, read-only execution and external-effect restrictions remain unchanged.

### Headless reviewed-plan failure policy

After `serve --inspect-coordinator-plan <ticket-id>`, an authorized local operator can confirm the exact proposal using `serve --accept-coordinator-plan <ticket-id> <revision> <request-key> <assignment-id> <proposal-sha256>`. This defaults to stopping progression on provider failure. The separate `--accept-coordinator-plan-continue-on-failure` operation accepts the same exact identity and explicitly allows the native scheduler to continue previously unattempted independent WorkItems after a settled provider failure. It does not retry the failed item, release a dependent join, accept evidence, grant writes, bypass Council, or start a provider in the command itself. Revocation, current revision, admission and budget guards still apply. Repeated or stale confirmations require fresh inspection; the stored failure policy is not upgraded by replay.


### Desktop assignment fault recovery

The selected Team's Demand and review lists expose **Inspect assignment recovery**, independently of the normal evidence snapshot. This read-only native inspection can identify missing Mandates, structurally orphaned running assignments, detached sessions/threads, expired assignments, and terminal or inactive Tickets retaining orphaned attempts. It binds the result to the exact Team, Ticket and revision. The explicit **Quarantine native assignment fault** action shares the existing headless quarantine transactions: revoke durable authority, interrupt orphaned attempts, retain a terminal verdict, mark pending effects uncertain, reject stale dispatch and preserve audit. Healthy, stale or mismatched requests are denied. The historical native quarantine audit kinds remain unchanged for compatibility. A lost acknowledgement requires fresh inspection. This does not verify a provider stop, acknowledge a remote result, authorize retry, grant write tools or replay an effect. Verify the live host and reconcile independently.

### Per-Demand Worker attempt ceiling

For explicitly reviewed combined manual intake, append `--max-worker-attempts <1..4>` to `--queue-and-dispatch-worker-demand` or `--queue-and-dispatch-coordinated-demand`. The value must not exceed the Team ceiling at the reviewed Team revision. The native transaction freezes the narrower ceiling before enqueuing the initial dispatch, and the receipt exposes `maxWorkerAttempts`. Omitting the option preserves the Team default. Reusing a request key with a different explicit ceiling (or switching between explicit and default) is rejected. The Team is unchanged; subsequent planning, dispatch, retry and acceptance use the existing immutable Ticket budget. This is a finite attempt budget, not a monetary or token cap, permission upgrade, or Council approval. In Desktop Demands / Runs, choose **Team default** or an explicit Worker attempt ceiling before native preflight. The native preview returns the current Team ceiling and policy revision; a narrower choice requires a fresh review and explicit confirmation. The typed bounded-submit operation shares the ordinary Desktop admission and gateway, pins the ceiling in the same transaction, and rejects a changed or omitted ceiling on a request-key replay. Legacy Desktop commands and the Team-default path remain compatible. This does not create a grant or authorize additional effects.

### Request changes while awaiting native Council

The cross-Team Review inbox offers **Request changes** on a `waiting_review` Demand. The trusted local operator inspects the exact artifact, supplies a reason and confirms the revision. The existing headless `--reject-ticket <ticket-id> <revision> <reason>` path shares this negative decision. Native settlement retains the finished Assignment and artifact, records the local actor, rejected revision and SHA-256 digest, retires obsolete dispatch intents, and blocks the Demand without granting or scheduling new work. A rejected Council-required Demand remains review-required across later attempts even if its old advisory team disappears. `--reject-ticket-and-continue` is denied for this state. This is not a Council verdict, an exception, reviewer invocation, or final approval. Any later retry still requires existing native recovery and authorization gates.
