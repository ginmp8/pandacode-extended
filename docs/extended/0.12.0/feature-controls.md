# Extended 0.12.0 — feature-control continuity

## 2026-12-06 — Upstream 0.3.173 structural reconciliation closure

The 0.3.173 source reconciliation retains the existing Extended Settings and desktop-only command guard superset, including credential-transfer admission, Connect controls and queue resume. The checkpoint changes no control defaults or permissions; exact-candidate native On/Off acceptance remains unverified.

## 2026-12-06 — Cloud GitHub CLI discovery

Reconcile upstream optional GitHub CLI discovery with the Extended cloud credential-transfer control. Off still refuses at entry before any local-home read, sandbox access or credential work; On uses the existing host tool resolver and preserves the optional no-CLI behavior. The upstream missing-CLI regression is imported; native On/Off and transfer behavior are not executed locally. No secret values were read or transferred during reconciliation.

## Update checks: asynchronous mode changes (2026-12-04)

A scheduled application-update check waiting on native readiness now revalidates the current mode before initiating the release request. Switching Off prevents an unstarted background request; explicit checks remain available, including joining an already scheduled check. Automatic/Notify behavior remains available when enabled. Six focused actual-module tests passed with mocked browser/native boundaries; full CI and live network behavior remain unverified for this change.

### Pairing-code UI response ordering (0.3.172)

Ignore late pairing-code replies from a retired Connect or hosting context, and superseded requests. Preserve native authorization and enabled behavior. Six isolated projection checks passed; browser and native acceptance remain pending.


### Remote access status-read ordering (0.3.172)

The initial/retry Remote access status read no longer replaces a newer Connect status event; stale failures are ignored too. The native control and enabled behavior are unchanged. Two isolated projections passed after the guard; two browser regressions are added, with full candidate CI pending.


### Connect state consistency (0.3.172)

The PandaOS UI now rejects stale device-list results, stale initial status replies and presence events that arrive after Connect is disabled or signed out. Newer presence and status revisions supersede older async results, and a superseded sign-in cannot announce success or focus its stale flow. The existing enabled path remains available; native authorization, defaults and dependency pins are unchanged. Nine focused regression cases are added in `tests/pandaos-connect-state.test.mjs`. An isolated projection of the exact affected action bodies with mocked UI/native boundaries reproduced eight failures before the change and passed all nine after it. Full-module Node, browser and native validation on the published SHA remains pending.

## 2026-12-04 — Upstream 0.3.172 structural reconciliation closure

Inherited changes: preserve unreadable saved rows for display, reject unreadable fields for operational actions, keep Stop/Delete functional with damaged rows, rebuild released tracker definitions and active-goal index, protect restart recovery and immediate transactions, retain bot/remote/architect behavior and test browser unreadable-field paths. Keep Extended schema 38 and schedule provenance, model-audit rollback guard, bot profile and cloud management controls. The released tracker test fixture creates the current schema through Store::open, so assertions use SCHEMA_VERSION rather than upstream's literal 37; recovery and rollback assertions remain. Add rusqlite functions as a test-only feature at Extended's existing 0.41.1, not upstream 0.38. Preserve desktop DOMPurify 3.5.0 and other hardened manifest/lock entries. CI keeps all Extended checks and includes the new unreadable-fields spec on both browser jobs.

No new Settings or changes to On/Off defaults. Live native controls and harness acceptance remain pending. See [parity contract](../upstream/parity-contract.md).

## 2026-12-02 — Exact-SHA CI evidence for the 0.3.171 queue fix

The existing headless lead-admission lock and upstream team-aware busy check are retained on `2b66940bbda6c51a094a8868d6d9dd969854ab1b`. Linux Rust CI reports zero failures after the queue correction; no new control, provider restriction or change to On/Off defaults was introduced. Passing automated suites do not establish live native Settings or external-harness acceptance. See [parity evidence](../upstream/parity-contract.md).


## 2026-12-02 — Upstream 0.3.171 reconciliation closure

Preserve the Extended bot pause, fresh-context policy, Feature controls page and tests, Connect/master and direct-route admission, MCP/cloud/credential/VM controls, schema 38 rollback compatibility and dependency pins. New ordinary bot turns still run the independent-context hook; a retry reuses the same failed turn rather than resetting it as a new turn. The gateway keeps both the existing pause/fresh-context checks and upstream busy-team admission. The internal MCP always-load change retains the loopback bearer, and upstream Full access keeps always-ask cloud actions and ambiguous lasting approvals gated. Existing web host-switch regression is stricter than the incoming port-collision retry and is retained. Native On/Off and live harness acceptance remain unverified.

The new auto-settle and worktree-removal settings remain independently opt-in. Source-exact local preference and removal-policy tests passed; no worktrees or branches were removed during this reconciliation.

## 2026-12-02 — Upstream 0.3.170 reconciliation

The upstream stale-resume recovery is integrated without altering existing controls; the Extended fresh-context bot opt-out in context_recovery remains in place. Native Settings On/Off acceptance remains unverified.


## 2026-12-01 — Current upstream HEAD reconciliation

Existing Connect opt-in in test helpers, native command admission and production authorization remain intact. The follow-up changes Unix-only test helpers and PowerShell URL comparison; it does not change production authorization or Settings. Native On/Off acceptance remains pending.

## 2026-12-01 — Frozen upstream 0.3.169 closure

The desktop and native PandaOS paths retain the Connect master and direct-route admission gates, explicit headless sign-in opt-in, cancel/reset availability, pending pairing cancellation on disable, one-shot target-bound install consent and existing external MCP, VM/cloud, credential-transfer and bot controls. Native On/Off acceptance has not been executed.

## 2026-12-01 — PandaOS native checkpoint

The Connect master gates PandaOS relay pairing start/finish and cancels the active attempt on disable; explicit headless sign-in opts in as before. Locked installation turns use cold Claude launches so one-shot consent cannot inherit incompatible warm-process settings. Existing schema, external MCP, bot and direct-route controls remain. Native On/Off acceptance remains pending.

## 2026-12-01 — Standalone PandaOS relay checkpoint

The standalone relay import does not change desktop Settings or existing native command admission. Desktop PandaOS Connect, install approvals, server setup and the interaction with existing Extended On/Off controls remain open. Do not treat standalone relay availability as desktop integration or native acceptance.

## 2026-12-01 — Upstream 0.3.168 Colab reliability and update UI checkpoint

The inherited Colab and VM tool deadline changes retain the Extended management admission checks (catalog filtering and dispatch), MCP strict-configuration regression, existing credential permissions and approval paths. The duplicate upstream sidebar updater banner is removed; the header update action remains, as do the Extended Off default and the pre-install admission recheck. Native On/Off and live Google Colab acceptance are pending.

## 2026-12-01 — Upstream 0.3.167 model routing checkpoint

The inherited Devin Medium preference is eligible only within the existing routing pool, honors explicit model tiers and exclusions, does not apply to Quality or failed assignments, and retains fallback candidates. Existing Extended Settings, authentication and authorization remain unchanged. Native acceptance remains pending.

## 2026-11-29 — Colab deadline fixture reconciliation

The upstream Colab fixture-only delta at `b83127129b9bd1da7380d6694352c45b0fbbf285` does not change feature-control admission, runtime deadlines, or default Settings. Native On/Off acceptance remains pending.

## 2026-11-29 — Upstream 0.3.165 source integration checkpoint

Application identity and registered upstream baseline are now 0.3.165, pinned to fork main `ceae561cff1e465fe2062c8691d7a38bbc7e2c8f`. The earlier 0.3.154 checkpoints below are historical. The Extended distribution remains 0.12.0 DRAFT; this is a source integration checkpoint, not release approval. Mobile Council and Connect room behavior are integrated with Extended access checks. Native on/off, grant, and regression acceptance remain pending.

## 2026-11-29 — Recovery regression and read-only price refresh

No application feature switches changed. The price refresh has read-only repository access and retains a candidate artifact; existing Connect, bot, MCP and cloud controls are untouched. See [parity contract](../upstream/parity-contract.md).

## 2026-11-29 — Migration pragma guard and bot build repair

Frozen target `d88f561b1e5fa95e63ebedbad566973f80f7a3e7` (app 0.3.165); newer fork HEAD `db1d542ce799f1608b9affe9999b7b3ae5c59a9c` (app 0.3.165, 131-path delta) remains queued. Parent `5dd22641c00366b02c668f2f7150e25bb38f62fa` retains the registered 0.3.154 baseline and app manifests. Both parent CI runs [push 46240911195](https://github.com/ginmp8/pandacode-extended/actions/runs/46240911195) and [PR 46240917277](https://github.com/ginmp8/pandacode-extended/actions/runs/46240917277) failed seven of eleven jobs; Linux logs identify E0425 (missing `with_migration_pragmas`) and E0596 (mutable `busy_handler` receiver with the retained dependency). This candidate imports the upstream migration pragma guard and two original regression tests into the existing storage module, restores the steady cache and TEMP sidebar ranking trigger, and makes the bot fixture mutable. No schema, provenance migration, Settings, dependency, manifest, workflow or publication change. SQLite 3.46.1 supplementary success/rollback scenarios passed 2/2; Rust and release suite not executed locally (Cargo unavailable, Git DNS failure). Candidate CI must verify compilation and runtime; this is not full parity. Attachments tests match the source except the required mutable connection; the schedule suite contains all 474 source lines in order after the Extended schema test name adaptation, with additional Extended provenance and rollback coverage. These two paths are justified adaptations, not open gaps.


## 2026-11-28 — transcript fork provenance scan checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165; [Extended parent de295c83280d](https://github.com/ginmp8/pandacode-extended/commit/de295c83280d2b0ee139b018a1e8d8acbe218bec) retains the fully reconciled application baseline 0.3.154. Extended 0.12.0 remains DRAFT. Two unchanged-from-baseline destination files (architect/internal_turns.rs and conversation_fork.rs) are imported byte/mode-exact from the source. Forks use one SQLite snapshot and cached statements; legacy coordination recognition caches the team's cutoff, first user row and worker IDs only when an exact legacy prompt appears. Numeric cutoff handling preserves SQLite integer comparison semantics, including beyond 2^53; malformed UTF-8 text cutoffs are not decoded. The two upstream regression tests remain intact. No Settings, dependency, schema, publication workflow or release identity changes. The original fork permission/mode, project/worktree and transaction boundaries are retained. The complete candidate inventory has 2214 upstream paths, 2069 exact, 118 divergent, 27 missing and 58 destination-only paths; storage/schema v38, Connect rooms, Web/Tailscale and application-version alignment remain unresolved.

Supplementary local SQLite 3.46.1 differential checks passed 64 cases (63 old-query versus projected-cutoff comparisons plus missing-team check); this is not execution of the Rust code. Local Git DNS failed; Cargo and GH CLI are unavailable. The parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46142894629) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46142899642) each reported Linux Rust failure in stalled_error_bodies_hitting_deadline_preserve_status_without_retrying (4008 passed, 1 failed, 107 ignored), with other jobs pending at inspection. The repeated failure returns a generic timeout instead of HTTP 500; a 250 ms fixture setup budget is a plausible contributor, not a confirmed root cause. No timeout or assertion was weakened. Candidate Rust/build/native tests and CI remain unverified. Release follow-up [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119): open, draft=true at inspection. No full functional parity or release approval claimed.

## 2026-11-28 — upstream 0.3.165 release history checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165. [Extended parent 98290a11d981](https://github.com/ginmp8/pandacode-extended/commit/98290a11d981f1e04219dc2e5de8d3319f1e4ae2) retains application 0.3.154; Extended 0.12.0 remains DRAFT. This bounded history-only import copies the original 0.3.165 release note and release dates byte/mode-exact and advances the independent history pin to 210 original notes. All earlier note hashes match the source tree. The upstream note describes SQLite recovery fixes and historical upgrade/rollback fixtures; those runtime changes are not included in this checkpoint. No Settings, dependencies, application manifests, workflows or publication authority are changed. Storage/schema recovery, Connect rooms, Web/Tailscale and application-version alignment remain pending.

Exact parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46133223621) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46133229471) both concluded with all 11 jobs successful; the push retry resolved the prior failed job for this SHA, not proof of a permanent fix. Local Git DNS failed; Cargo and GH CLI are unavailable. All upstream note hashes and date coverage were checked against the complete source and destination trees; the full Node release tests, Rust and native acceptance were not executed locally. Candidate CI is not yet verified. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) remains open and draft at inspection. No full parity or distribution approval claimed.

## 2026-11-28 — Architect notes and profile recovery checkpoint

Existing feature-control code and permission paths are unchanged. The inherited team note/profile behavior is recovered without introducing a new setting. Frozen [fork main d04ca5289c99](https://github.com/ginmp8/pandacode/commit/d04ca5289c995e0a152dd21241655cbcae431a37) declares application 0.3.164; [Extended parent 9b1c0ca0dda9](https://github.com/ginmp8/pandacode-extended/commit/9b1c0ca0dda93bc0490ed207e3ce1a1f60cacdfa) retains application 0.3.154. Extended 0.12.0 remains DRAFT. Two upstream paths (`src-tauri/src/architect/notes.rs` and `src-tauri/src/architect/profiles.rs`) are imported exactly; both destination paths matched the pinned 0.3.154 source baseline. Shared notes use cached SQL and avoid repeated side-table DDL while recreating missing tables. Profile seeding skips malformed or invalid historic snapshots and selects the latest valid setup without overwriting an existing library. The two original Rust regression tests are retained. No dependency, Settings, release workflow or publication authority changes. The broader v38 storage migration, Connect rooms, Web/Tailscale and application-version alignment remain pending.

Supplementary local SQLite 3.46.1 checks on the source SQL passed (2/2: malformed profile query and side-table create/recreate). These are not Rust or native integration tests. Git DNS failed; Cargo and GH CLI are unavailable. Exact parent [CI 46128824159](https://github.com/ginmp8/pandacode-extended/actions/runs/46128824159) passed 11/11 jobs; [CI 46128828225](https://github.com/ginmp8/pandacode-extended/actions/runs/46128828225) had one Rust test failure in Colab stalled error bodies, nine successful jobs and one pending at initial inspection. Linux test output: 4006 passed, 1 failed, 107 ignored. A same-job retry was rejected because the workflow was still running. Candidate Rust, full Node, native Settings and new-SHA CI are unverified. Release follow-up [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119): open, draft=true at inspection. No full parity or release approval claimed.

## 2026-11-28 — queue-hold event sequencing checkpoint

The native bot delivery notifications remain independent of upstream hold events. The browser and desktop retain their existing bot-specific delivery handling; only sequence-bearing hold events are ordered. Existing Settings, access checks and queue behavior are not removed. Exact parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46101011531) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46101016961) both passed all 11 jobs. Local Git DNS failed; Cargo and GH CLI are unavailable. Candidate Rust, Node, Playwright and native behavior are not executed; new-SHA CI is not yet available. The candidate has 2213 source paths, 2244 destination paths, 2066 exact, 120 divergent, 27 missing and 58 Extended-only paths. Storage/schema, Connect rooms, Web/Tailscale and application-version alignment remain pending; no full parity or release approval claimed.

## 2026-11-28 — reconnect and discarded-draft checkpoint

Frozen [fork main `d04ca5289c99`](https://github.com/ginmp8/pandacode/commit/d04ca5289c995e0a152dd21241655cbcae431a37) declares app 0.3.164; parent [Extended `afb3e8863a94`](https://github.com/ginmp8/pandacode-extended/commit/afb3e8863a943f22173db54d86297ebf82d8a48a) retains app 0.3.154. Extended 0.12.0 remains DRAFT. The independent reconnect and discarded-draft portion of [upstream fix](https://github.com/ginmp8/pandacode/commit/6c892a0ea0955c09e3344099d87cbf3ea51958c1) is reconciled in `src/main.ts` and `tests/web-bridge.spec.ts` (seven unique-context hunks verified against the frozen source and reversed to the original destination). Reconnect rebuilds pre-disconnect cards, distinguishes replacement runs by prompt timestamp, preserves events newer than the snapshot and removes a draft confirmed deleted by the host. Both original browser regression tests and their helper change are retained. Existing Extended queue/bot delivery logic, Settings and dependency hardening are unchanged. Server hold sequencing is not included in this checkpoint. Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46090719088) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46090724352) passed 11/11 jobs each. Candidate Playwright, TypeScript, Rust and native acceptance are not executed locally; Git DNS is unavailable. Candidate CI is not yet verified. Storage/schema, queue sequencing, Connect rooms, Web/Tailscale and app-version reconciliation remain open. No complete parity or release approval claimed.

## 2026-11-27 — headless CLI and crash relaunch checkpoint

Frozen [fork main d04ca5289c99](https://github.com/ginmp8/pandacode/commit/d04ca5289c995e0a152dd21241655cbcae431a37) declares app 0.3.164; parent [Extended 1162a63be8b8](https://github.com/ginmp8/pandacode-extended/commit/1162a63be8b818bfdd935ac2ea40092070db8cfd) retains app 0.3.154. Extended 0.12.0 remains DRAFT. The headless portion of [upstream fix](https://github.com/ginmp8/pandacode/commit/74633f7b9ffd5dad637eafae4ddf4adb0f9f587e) is integrated in five files (22 contextual hunks, exact inverse reconstruction before the documentation adjustment). The CLI supports version-only queries without starting the GUI, recognizes serve before or after modifiers, and preserves serving arguments on crash relaunch while dropping one-shot operations. Existing Extended queue ordering guard and the current web-server invocation are retained. Trusted host Settings and the CLI --allowed-host integration remain pending; the headless guide does not advertise that flag yet. No change to dependencies, app version, publication authority or Settings. Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46046072516) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46046080241) concluded successfully. Local Git DNS failed, Cargo and GH CLI unavailable; Rust compile/tests, native headless and Settings acceptance are not executed. Candidate CI pending inspection. Storage/schema, queue sequencing, Connect rooms, Web/Tailscale and version reconciliation remain unresolved. No full parity or release approval claimed.

## 2026-11-27 — version-pinned AppImage installation guidance checkpoint

Frozen [fork main d04ca5289c99](https://github.com/ginmp8/pandacode/commit/d04ca5289c995e0a152dd21241655cbcae431a37) declares app 0.3.164; parent [Extended d959d4ee2627](https://github.com/ginmp8/pandacode-extended/commit/d959d4ee26272f0949755dc2dcd98d665713801d) retains app 0.3.154. Extended 0.12.0 remains DRAFT. The installation-note generator and its original regression suite from [upstream change 6c892a0ea095](https://github.com/ginmp8/pandacode/commit/6c892a0ea0955c09e3344099d87cbf3ea51958c1) are imported byte-exact. The existing release workflow passes the inherited application VERSION (not the separate distribution RELEASE_VERSION) to the generator in both signing modes. The generated Linux instructions now explain FUSE 2 and AppImage extract-and-run and link to the versioned upstream guide. The manual-only publishing guard, Extended release notes path, distribution tag, Settings and dependency hardening are unchanged. No release or package has been published.

Local Node 22 ran the actual install-notes.test.mjs suite with the exact source blobs and the unchanged Extended common.mjs (all three verified by Git blob hash): 11/11 passed, zero failures. The workflow edit is statically reviewed and inverse-checked; no release workflow or native installer was executed. Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46038791108) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46038800741) each showed 9/11 successful jobs, two macOS Clippy jobs pending at inspection, no failures. New-SHA CI not yet available. Local Git DNS failed; Cargo and GH CLI unavailable. Full Node/Rust/Playwright and native acceptance remain unexecuted in this checkpoint. Queue sequencing, reconnect, storage/schema, Connect rooms, headless/Web settings and application metadata are still unresolved. No full parity or release approval claimed.

## 2026-11-27 — upstream release history, changelog and SBOM coverage checkpoint

Frozen [fork main d04ca5289c99](https://github.com/ginmp8/pandacode/commit/d04ca5289c995e0a152dd21241655cbcae431a37) declares application 0.3.164. Parent [Extended c4f83eaa48e8](https://github.com/ginmp8/pandacode-extended/commit/c4f83eaa48e8dd4af460413077c875876c42d500) retains the 0.3.154 application baseline; Extended 0.12.0 remains DRAFT. Nine upstream paths are copied byte/mode-exact, with no destination customization against the preceding upstream snapshot: the original 0.3.164 note, release dates, changelog metadata/parser/page and regression test, SBOM generator/test and upstream release guidance. The changelog distinguishes bundled, pre-public and standalone unpublished notes; the source classifies 64 historical unpublished notes and expects 145 published entries through 0.3.164. Linux AppImage coverage now explicitly identifies bundled WebKitGTK, JavaScriptCoreGTK and GTK shared libraries as unscanned; this is a coverage-description correction, not a new vulnerability scan or remediation. The independent history pin advances to 209 exact original notes. No application version, workflow, Settings, dependency or publication authority is changed.

Exact parent push CI [46020848882](https://github.com/ginmp8/pandacode-extended/actions/runs/46020848882) and PR CI [46020861527](https://github.com/ginmp8/pandacode-extended/actions/runs/46020861527) both passed all 11 jobs. Local Git DNS failed and Cargo is unavailable; new Node, Rust, Astro, Playwright and native acceptance are not executed. New-SHA CI is not yet available. Remaining queue ordering/reconnect fixes, storage/schema, Connect rooms, headless/Web settings, install guidance/workflow and app metadata reconciliation are unresolved. This is a bounded partial source import, not full parity or distribution approval.

## 2026-11-27 — browser command wire-name checkpoint

Frozen [fork main 7d5f0673d85f](https://github.com/ginmp8/pandacode/commit/7d5f0673d85f1b4cf8e7fbaec7bf97e5c03ac4cd) declares app 0.3.163; [Extended parent 973c062b74d2](https://github.com/ginmp8/pandacode-extended/commit/973c062b74d2b968de088e5acf0feb246979da09) retains app 0.3.154. Extended 0.12.0 remains DRAFT. [Upstream fix](https://github.com/ginmp8/pandacode/commit/74633f7b9ffd5dad637eafae4ddf4adb0f9f587e) is represented here only for the independent web wire-name correction: one adapted Rust path, four upstream hunks with unique contextual matches and exact inverse reconstruction. The three actual Tauri aliases (delete_session, model_routing_status and model_routing_configure) replace their Rust function names in the existing authenticated browser allowlist. The upstream rename-aware regression test is retained together with the Extended control and debug-export assertions. No new permissions, dependency or workflow changes.

Exact parent CI [45995496438](https://github.com/ginmp8/pandacode-extended/actions/runs/45995496438) and [45995486173](https://github.com/ginmp8/pandacode-extended/actions/runs/45995486173) passed 11/11 jobs each. Candidate verification is structural only: no local Rust tests, full checkout, or native browser acceptance (Git DNS failed; Cargo unavailable). Candidate CI not yet available. Remaining headless CLI/relaunch, Web/Tailscale, Connect rooms, storage/schema and version reconciliation are unresolved. No full parity or release approval is claimed.

## 2026-11-27 — redacted debug session and fix-thread checkpoint

Frozen [fork main 7d5f0673d85f](https://github.com/ginmp8/pandacode/commit/7d5f0673d85f1b4cf8e7fbaec7bf97e5c03ac4cd) declares app 0.3.163. Parent [Extended 79ab7fafe941](https://github.com/ginmp8/pandacode-extended/commit/79ab7fafe941e72270cb40e62e3fa8a867bccd48). This bounded checkpoint integrates [debug export](https://github.com/ginmp8/pandacode/commit/044b7393596f8f614fd26644d1252bb1e65a5d0c) and its [permission correction](https://github.com/ginmp8/pandacode/commit/1c492467b69deb0134b760e4c0e1f952e3fe9b9a): four source-exact and four adapted runtime paths. The export redacts bounded task details, errors, tool activity, changed paths and conversation. The fix thread starts as an unsent draft in the original task's permission mode; authenticated browser clients can request the export but not the desktop file-write command. Existing Extended web controls and original regression tests are retained; explicit web allow/deny assertions are added. Eighteen contextual edits (17 upstream hunks and one regression assertion hunk) were reversed to reconstruct the destination. No dependency, workflow, application-version or publishing changes. Fully imported baseline remains 0.3.154; Extended 0.12.0 remains DRAFT.

Parent CI [run 45986644332](https://github.com/ginmp8/pandacode-extended/actions/runs/45986644332) had 9/11 successful jobs and [run 45986635062](https://github.com/ginmp8/pandacode-extended/actions/runs/45986635062) had 4/11 successful jobs; nine pending and no failures at inspection. Local Git DNS failed and Cargo is unavailable. Candidate Rust, Node, Playwright, native debug export and Settings acceptance are unexecuted. Remaining schema, runtime and version reconciliation is unresolved; no full parity or release approval is claimed.

## 2026-11-27 — Colab assignment recovery and TLS checkpoint

Frozen [fork main `7d5f0673d85f`](https://github.com/ginmp8/pandacode/commit/7d5f0673d85f1b4cf8e7fbaec7bf97e5c03ac4cd) (tree `7bf491355dfb325e03cb254860fe08fbd591d872`) declares app 0.3.163. Parent [Extended `558f95b8b945`](https://github.com/ginmp8/pandacode-extended/commit/558f95b8b945efb55ca7021e1dd51f392a4bccb3). This bounded checkpoint copies the three production/test files of [upstream Colab fix `c0f83e752392`](https://github.com/ginmp8/pandacode/commit/c0f83e7523925348256efe41ec3e0976b84a0a48) exactly; all three parent blobs match the immediately preceding upstream snapshot. Bounded final GET reconciliation targets late assignments and unusable 2xx replies without repeating the POST, allowlisted OAuth/RPC identifiers replace arbitrary error body text, and terminal TLS failures retain precedence including during unassign. Original regression tests are retained. The original 0.3.163 note and release-date map are copied exactly; the independent history pin contains all 208 original notes. No Settings controls, manifests, dependencies, workflows or publish permissions are changed. Fully imported app baseline remains 0.3.154; Extended 0.12.0 remains DRAFT.

Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45978454192) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45978464493) showed 9/11 and 10/11 successful jobs respectively at inspection, with remaining macOS Clippy jobs in progress and no failures. Local Git DNS failed, Cargo is unavailable; the candidate Rust, Node, Playwright and native Settings tests have not been executed. New-SHA CI, live Colab acceptance, storage/schema compatibility, remaining runtime paths and app metadata alignment remain unresolved. No full parity or distribution approval is claimed.

## 2026-11-27 — draft attachment recovery and release history checkpoint

Frozen [fork main `f3a25c793f56`](https://github.com/ginmp8/pandacode/commit/f3a25c793f56ebed40b9c7a1d18a7b7670393c94) declares app 0.3.162. Parent [Extended `c0a71e316c04`](https://github.com/ginmp8/pandacode-extended/commit/c0a71e316c0461495d40bb91b95a44bdf62989d9). Draft-attachment persistence and recovery, including thumbnail validation and original regression tests, are represented by 12 exact paths and three adapted shared paths. Restored attachments honor draft opt-out and storage budgets; missing captures are excluded from outgoing messages. Existing Extended controls and dependency hardening are unchanged. The corrected upstream 0.3.162 note and all 207 historical note hashes match the independent history pin; the fully reconciled app baseline remains 0.3.154. Parent push and PR CI each had 9/11 successful jobs and two macOS Clippy jobs pending. Candidate integrated tests and native acceptance are unexecuted; local Git DNS failed and Cargo is unavailable. Storage/schema compatibility, debug export, remaining runtime changes and app metadata are pending. Extended 0.12.0 remains DRAFT; no release approval or full parity claimed.

## 2026-11-27 — atomic queue holds and offline reconnect checkpoint

Six runtime paths from [fork fix `9ce231eedbfc`](https://github.com/ginmp8/pandacode/commit/9ce231eedbfc59970f8712f6974f44afb68e047d) are reconciled against [source `9803f6e6b245`](https://github.com/ginmp8/pandacode/commit/9803f6e6b24510842ab816fb447f839a9fb792b1) (0.3.160). Two exact, four adapted, 14 upstream hunks verified forward and inverse. Queue holds transition under one mutex; reconnect clears stale run endings, Send now state and deleted idle sessions. Original regression tests and Extended headless queue guard retained. No Settings, dependency, workflow or version changes. Fully imported baseline 0.3.154; 0.12.0 DRAFT. Parent CI [push](https://github.com/ginmp8/pandacode-extended/actions/runs/45931851529) and [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/45931858202) 11/11 each. Candidate Rust, Node, Playwright and native acceptance unexecuted locally (DNS failure, Cargo unavailable); candidate CI unverified. Storage, changelog and version synchronization pending; no full parity claim.

## 2026-11-27 — Connect limit dismissal and browser reconnect checkpoint

The Connect/browser correction preserves the existing Extended master and direct-route controls in `src/main.ts`; upstream queue dismissal is delegated to the existing native helper and reconnect does not add new access levels. Runtime On/Off paths still require validation. [fork main `ea1fe3ad1d08`](https://github.com/ginmp8/pandacode/commit/ea1fe3ad1d0852e93a94efe992fc067236420321).

## 2026-11-26 — updater signature version-binding checkpoint

Frozen [fork main `bea3df855ba5`](https://github.com/ginmp8/pandacode/commit/bea3df855ba5add4531c0e7362a683436ab72c65) declares app 0.3.158. This independent checkpoint reconciles six release-script and test paths: four source-exact, two adapted, all 12 upstream hunks verified by forward reconstruction and inverse application. Linux AppImage re-signing binds the inherited app version; the publish verifier checks the cryptographically verified trusted comment for exactly one matching version token. Signed install notes no longer promise local macOS signing. Existing Extended manifest URLs continue to use the separate validated distribution tag, and the regression test for this distinction is retained. No workflow, manifest, dependency, Settings or publication permission changes are included. The last fully imported app/source baseline remains 0.3.154; Extended 0.12.0 remains DRAFT.

Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45920361478) 11/11 successful and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45920368430) 10/11 successful, one macOS x86_64 Clippy job in progress at inspection, on `e7d4350b572f46b2dd494cf8a9d85792d37f90a4`. Five isolated Node assertions exercised a transcription of the version-comment parser (matching, missing, wrong, duplicate and missing trusted comment); they did not exercise cryptographic verification or the candidate test suite. Local Git and archive DNS failed; Cargo is unavailable. Candidate CI, native Settings acceptance, and full parity remain unverified. Storage/schema compatibility, remaining source paths and synchronized app metadata/history are still pending. Structural inventory: 2,192 source paths; 2,225 target paths; 2,051 identical, 116 divergent shared, 25 missing, 58 target-only. The remaining source delta comprises 56 exact-copy paths and 14 unreviewed concurrent paths, excluding the independently reconciled provider and release-script adaptations.

## 2026-11-26 — OpenCode discovery and Windows launcher checkpoint

The checkpoint retains the two existing Extended external MCP checks in `providers.rs`, and does not modify Settings, credential-transfer, VM, Connect or bot controls. Native On/Off acceptance remains unverified.

## 2026-11-26 — Colab transport correction checkpoint

The source-exact Colab patch from [upstream Colab fix `01a0c32effec`](https://github.com/ginmp8/pandacode/commit/01a0c32effec2b4421d7fc9c2c25187c9a89e1f9) leaves Extended Settings, credential-transfer authorization, VM permissions and Connect/bot/MCP gates unchanged. No native On/Off or live Colab acceptance is claimed. Full 0.3.158 reconciliation remains pending.

## 2026-11-26 — upstream 0.3.154 reconciliation

Source: [fork main `e6de802e705d`](https://github.com/ginmp8/pandacode/commit/e6de802e705d53a5ff196266f775a4738dd5d701) (tree `52d7475bca059cb6adf699a3df14c2e7209a9438`); Extended parent: [`e15874afdc58`](https://github.com/ginmp8/pandacode-extended/commit/e15874afdc587833c943490a4c2c747703fb1808). The planned Extended distribution remains **0.12.0 DRAFT**, independent of the inherited application version.

Two source commits change 21 paths: nine source-exact and twelve reconciled. Complete candidate inventory: 2,167 upstream paths, 2,225 Extended paths, 2,082 exact shared, 85 divergent shared, 58 Extended-only, zero missing and zero mode/type mismatches. All 199 original upstream version-note blobs match; all six inherited version fields are 0.3.154. Inherited changes prevent automatic bot queue holds, convert dismissed usage-limit holds to resumable reset holds without automatic sends, prioritize limit continuations before queue drains, and reconcile stale browser stream indicators and background queues after reconnect. Release CLIs resolve real paths for symlinked invocations; preflight SBOM download is best effort while asset verification remains in place. The remote tag guard uses the Extended resolved release tag rather than the inherited app version; manual-only publish authority is unchanged. Existing dependency pins and Extended controls are retained. The existing Extended headless queue-claim regression and new upstream regression tests are retained. Full native On/Off, older semantic divergences and external integrations remain unverified.

Parent CI: [push](https://github.com/ginmp8/pandacode-extended/actions/runs/45807404080) 11/11 successful; [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/45807420820) 9/11 successful, two macOS Clippy jobs pending at inspection. No new candidate CI or local test execution is claimed; Git DNS failed and Cargo was unavailable. No release or publishing approval is implied.

## 2026-11-26 — upstream 0.3.153 reconciliation

Source: [fork main `677c82c482fc`](https://github.com/ginmp8/pandacode/commit/677c82c482fc8c886830c836bc2bfef4c982745f) (tree `5179839c2fd087cf485783f49ca97e28f37a0269`); Extended parent: [`9305d19535d2`](https://github.com/ginmp8/pandacode-extended/commit/9305d19535d222b311bd95bc018b4989de0acda0). The planned Extended distribution remains **0.12.0 DRAFT**, independently of the inherited application version.

All four source commits and 20 changed paths are represented: 11 source-exact and nine reconciled. Complete candidate trees contain 2,166 upstream and 2,224 Extended paths: 2,081 exact shared, 85 divergent shared, 58 Extended-only, no missing paths or mode/type differences. All 198 historical upstream release-note blobs match. All six inherited version fields are 0.3.153. Inherited changes include host queue holds across desktop, headless, bots and browser reconnect, coalesced drain wakeups and stale-snapshot protection, Colab assignment recovery after dropped responses, sanitized cloud transport diagnostics, and stricter artifact-only release preflight/signing checks.

The four adapted app manifests/lockfiles change only inherited version metadata, preserving Extended dependency remediations (including cookie 0.18.3 and url 2.5.9). The native gateway and main UI preserve Extended delivery notifications; the headless regression is adapted to the claim/hold helpers. Release preflight retains hardened action pins, resolved release identity and manual-only publishing. All existing Extended-only paths remain; native Settings On/Off and all 85 shared divergences still require functional acceptance.

Parent CI: [push](https://github.com/ginmp8/pandacode-extended/actions/runs/45788266158) and [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/45788279069), 22/22 jobs successful on the exact parent SHA. The new candidate has no executed CI yet; local Git DNS failed and Cargo is unavailable. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) was open and draft at inspection. No distribution approval is implied.

The new queue holds are per-session runtime state, not a new Extended permission or global bot-pause setting. Validate existing controls in both enabled and disabled modes, manual paths and bot delivery events.

## 2026-11-26 — verified CI for the upstream 0.3.151 code checkpoint

For [Extended code `40647c544c85`](https://github.com/ginmp8/pandacode-extended/commit/40647c544c85836d151e9e25f12f2f71737430ed) and frozen [fork main `52702085784e`](https://github.com/ginmp8/pandacode/commit/52702085784ee5a4d78ef3817f433935ba29d1a8), both [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45752654751) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45752661101) completed successfully: **11/11 jobs each, 22/22 total**, with every returned job bound to that exact Extended SHA. Checks include Linux Rust tests, five Clippy targets, TypeScript/unit/website, Expo/mobile, npm and RustSec audits, and macOS ONNX parity. The prior intermittent crash-guard failure did not fail either current Linux job; its root cause remains unproven.

The complete nontruncated trees still contain 2,163 upstream paths, 2,079 source-identical paths, 84 shared divergences and 58 Extended-only paths, with zero missing paths or mode/type mismatches. All 196 original version-note blobs match; all six inherited version fields are 0.3.151. Extended retains cookie 0.18.3, url 2.5.9 and form_urlencoded 1.2.3. Both RustSec jobs passed. Local Git access still fails DNS and Cargo is unavailable; local/native tests were not run. Shared-divergence semantic review and native Settings On/Off, Connect, MCP, bots, cloud, VM and credential acceptance remain outstanding. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) was open and draft at inspection. Extended 0.12.0 remains DRAFT; this receipt applies to the code checkpoint only, not the subsequent documentation-only commit or distribution approval.

## 2026-11-26 — upstream 0.3.151 reconciliation candidate

Frozen [fork main](https://github.com/ginmp8/pandacode/commit/52702085784ee5a4d78ef3817f433935ba29d1a8) (tree `4cd3c34798b2f223037b19683be00daf92348dd4`) advances two commits from the previous source pin. The [Extended parent](https://github.com/ginmp8/pandacode-extended/commit/189987ad68fbf5913a814ecce11a750c8b523b6d) remains the single destination parent. All 18 upstream-changed paths are included: seven byte/mode-exact paths and 11 reconciled shared paths. The complete candidate inventory contains 2,163 source paths, 2,221 Extended paths, 2,079 exact shared paths, 84 shared divergences and 58 Extended-only paths, with zero missing paths or mode/type mismatches. All 196 original upstream version-note blobs and the release-dates blob match the source. The six inherited version fields are 0.3.151. Extended 0.12.0 remains DRAFT, not approved for distribution.

Inherited behavior: browser reloads no longer install restart holds on the active host, queue hold reasons synchronize on connect and live changes, stale queue list responses are discarded, and the headless drain uses a per-session guard. Bot queue notifications and shared-channel cancellation refreshes are incorporated; the Extended delivery-start/failure event metadata, error notification and headless hold-before-take regression are preserved. These are source and structural observations, not native runtime acceptance.

No Extended control modules were replaced. Existing Settings controls, authenticated web routing and bot delivery metadata are retained; native On/Off scenarios remain pending.

## 2026-11-25 — source 0.3.150 reconciliation candidate

The candidate retains the Extended feature-control modules and adapts browser command routing, warm and normal agent launch paths, updates and cloud/VM tools. Static comparison of `providers/warm.rs` and `providers.rs` shows the process-local external-MCP restriction and per-run MCP configuration remain represented. Authenticated web settings commands were added to the source web command allowlist. Native On/Off, Connect/direct routes, bot pause/resume, external MCP, credential transfer, cloud/VM and browser authorization acceptance remain open; static inspection does not establish behavior parity.

Extended 0.12.0 remains DRAFT. See [candidate inventory](README.md) and [source parity contract](../upstream/parity-contract.md).


## 2026-11-14 — upstream 0.3.126 continuity of optional controls

The 0.3.126 source [`6c91efdb4d5f`](https://github.com/ginmp8/pandacode/commit/6c91efdb4d5ff317c2e7597fcb717e0814939349) introduces project-file editing and ZCode team MCP host tools. Existing Extended changes in `src/main.ts`, `src-tauri/src/architect.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/providers.rs` and `src-tauri/src/providers/mcp_host.rs` are retained; upstream edits in these files are applied by uniquely matching original patch hunks, not by overwriting Extended logic. The source changes do not authorize removing or changing existing Settings defaults.

Existing optional update, Connect/direct-route, global bot-pause, external MCP, cloud credential-transfer and agent VM/cloud management controls remain in the candidate tree. Off must restrict only its chosen operation; On must permit the underlying upstream path subject to existing authentication/approvals. **No native On/Off, ZCode end-to-end team workflow, editor save/rename safety, or cloud/VM/credential integration tests were run**; source tests and matching patches are not proof of functional equivalence. This release documentation remains **0.12.0 DRAFT**.

## 2026-11-14 — VM RFB import and existing controls

The three source changes in [upstream `da1ecb5fc452`](https://github.com/ginmp8/pandacode/commit/da1ecb5fc452bc8df313b4485da93d4d573e1e4d) affect only `src-tauri/src/vm/rfb.rs`, its Rust tests and `docs/agent-reference.md`; they do not edit Settings, permission gates, Cloud/VM tool selection, Connect, MCP, bots, credential-transfer controls or defaults. This import therefore retains those pre-existing Extended code paths rather than replacing them with source versions. Existing controls must continue restricting only their configured operations when Off and permitting upstream behavior when On. That functional contract and live VM screenshots have **not been independently exercised** for this candidate; prior CI success on [Extended `20795fc15cf4`](https://github.com/ginmp8/pandacode-extended/commit/20795fc15cf4cfd41aaf77a06c65be88757e939d) does not constitute On/Off acceptance.

## 2026-11-14 — verified CI for the Cargo.lock reconciliation

The frozen [source 6c42278ff598](https://github.com/ginmp8/pandacode/commit/6c42278ff5981e50c9dc494986b4380123d4686d) still declares application **0.3.125**. For [Extended 7d6897e87c3e](https://github.com/ginmp8/pandacode-extended/commit/7d6897e87c3e8a88c1ebb323783cb75a7071f65b), both [push CI #43568928848](https://github.com/ginmp8/pandacode-extended/actions/runs/43568928848) and [PR CI #43568932573](https://github.com/ginmp8/pandacode-extended/actions/runs/43568932573) finished **success (11/11 jobs each; 22/22 total)**. The jobs include Linux Rust check/tests, five Rust Clippy platform targets, macOS ONNX parity, TypeScript/unit/website checks, mobile/Expo, npm dependency audit and Cargo/RustSec audit. This replaces the *pending* status recorded when that SHA was first published; historical notes below remain as a record of what was known then. A fresh full-tree comparison of these same SHAs found **2,051 source blobs**, **2,109 Extended blobs**, **1,970 identical shared paths**, **81 customized shared paths**, **58 Extended-only paths**, **zero missing source paths** and **zero type/mode mismatches**. These results establish tracked-file coverage and passing CI, **not** functional parity of the 81 differences or native Settings On/Off and external Connect/MCP/bots/cloud/VM/credential workflows. Extended **0.12.0 remains DRAFT**, not an approved or distributed release.

The successful automated checks do not exercise every state and authorization transition behind the Extended controls; no On/Off setting was modified in this documentation-only checkpoint.


## 2026-11-14 — Cursor/ACP and updater control continuity

Frozen [source `6c42278ff598`](https://github.com/ginmp8/pandacode/commit/6c42278ff5981e50c9dc494986b4380123d4686d) declares application **0.3.125**, with **five upstream commits** after the earlier `9739736d` source. The candidate incorporates **62 changed upstream paths** (47 source-exact modifications, three source-exact additions, 12 semantically reconciled shared paths), including Cursor CLI/ACP, Antigravity HTTP MCP fallback, OS-certificate-aware Tauri updater 2.14.1, related code, tests and original source release notes. Candidate tree verification found **2,051/2,051 upstream paths present** among **2,109 Extended tracked files**, 1,970 source-identical shared, 81 customized shared and 58 Extended-only paths; no mode/type mismatches. This is **static coverage**, not completed On/Off or native functional acceptance. The [previous Extended `5530431964e1`](https://github.com/ginmp8/pandacode-extended/commit/5530431964e114b90c4464450fde63bf4682544b) previously passed [Push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43544433263) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43544441354) (11/11 jobs each); **this new candidate has no CI result yet**. No release has been approved; planned Extended **0.12.0 remains DRAFT**.

The Cursor CLI provider is wired into model/provider discovery, architect dispatch, channel bots, remote provider catalog, handoff and native ACP protocol paths. Antigravity HTTP MCP fallback and update checks remain subject to the existing Extended settings and upstream authorization/approval boundaries. No controls were intentionally disabled or defaulted more strictly. These are source-level observations; **On/Off, Connect/direct, new/existing processes, MCP sessions, cloud/VM/credential transfers and manual/automatic updater behavior need native testing**.

## 2026-11-13 — unchanged feature controls during website security patch

Only the website's Astro package manifest and npm lockfile are changed by [`7ccbb7c`](https://github.com/ginmp8/pandacode-extended/commit/7ccbb7c45ba039b3a86d224bb47d3eb8038e28a9). Automatic/manual updates, Connect, global bot pause, external MCP, cloud/VM operations, credential handoff and other Extended Settings retain their existing code and intended On/Off behavior. This file-level nonimpact observation is **not** new native runtime acceptance; all Settings/remote/provider integration tests remain outstanding.

## 2026-11-13 — upstream 0.3.125 integration candidate

Frozen upstream [`9739736d134ba29c6a07d92eca5745c3c4e5999b`](https://github.com/ginmp8/pandacode/commit/9739736d134ba29c6a07d92eca5745c3c4e5999b), tree `275bef5585e153bee54345166f9fafadea2c281e`, declares application **0.3.125**. Since `fd5942ec358a`, three upstream commits changed **15 paths: 11 source-exact copies (10 modifications and the original `releases/0.3.125.md`) and four Extended-aware manifest/lockfile version updates**, with no upstream deletions. Expected candidate inventory: **2,048 upstream / 2,106 Extended tracked files; 1,968 identical shared; 80 divergent shared; 58 Extended-only; no missing upstream paths or mode/type conflicts**. The four retained divergences protect Extended dependency remediations. **Planned Extended 0.12.0 remains DRAFT**, independent of the inherited app version. CI for the new destination commit and native control-path acceptance are **not yet available**; prior CI must not be attributed to the new SHA.

The 0.3.125 source delta does **not** modify the existing Extended-control code paths. Preserve current optional On/Off behavior, manual and automatic paths, and upstream behavior when controls are enabled; no native installation or end-to-end verification of these behaviors was run here.

## 2026-11-13 — completed 0.3.124 integration CI verification

For [Extended `cd182962990966bea002798c25b2218a1df78956`](https://github.com/ginmp8/pandacode-extended/commit/cd182962990966bea002798c25b2218a1df78956), [Push CI #43413789980](https://github.com/ginmp8/pandacode-extended/actions/runs/43413789980) and [PR CI #43413799925](https://github.com/ginmp8/pandacode-extended/actions/runs/43413799925) completed successfully (**11/11 jobs each**). Static comparison against [fork `fd5942ec358ac3cad0721524284e41904a99218e`](https://github.com/ginmp8/pandacode/commit/fd5942ec358ac3cad0721524284e41904a99218e) still shows 80 customized shared paths and no source path missing. Optional Extended feature controls remain present, but native On/Off paths, Connect/direct routing, pause/resume, external MCP, credential transfer and cloud/VM integration remain **unverified end to end**. Planned Extended 0.12.0 remains DRAFT. This evidence applies only to the named code SHA.

## 2026-11-13 — 0.3.124 Skills Library integration

Source [fd5942ec358a](https://github.com/ginmp8/pandacode/commit/fd5942ec358ac3cad0721524284e41904a99218e), tree 675c46eeb3768952b6ca6a296184ec7cad5921ef, app **0.3.124** (six commits after preceding pin), changes 11 upstream paths: seven exact source blobs and four version/lockfile adaptations preserving Extended dependency remediation. Full inventories: 2,047 source files, 2,105 Extended, 1,967 exact shared, 80 divergent shared pending semantic audit, 58 Extended-only, zero missing or mode/type differences. Planned Extended **0.12.0 DRAFT** unchanged.

The Rust Skills Library implementation, adapter and tests match upstream exactly; no new Extended control was introduced and no existing control removed. The optional update/manual, Connect/direct routing, bot pause, MCP, cloud-credential and VM-management controls are preserved in their existing files and behavior contracts. **No native On/Off verification performed**; the 80 historical divergences require semantic review. Prior destination f7076cd6b0ae passed [Push CI 11/11](https://github.com/ginmp8/pandacode-extended/actions/runs/43390834157) and [PR CI 11/11](https://github.com/ginmp8/pandacode-extended/actions/runs/43390844083). New SHA CI must be checked after publication. Local Rust/Node/Expo tests not run (no checkout, no Cargo, GitHub DNS unavailable). Native Settings On/Off and external integrations unverified.

## 2026-11-13 — source-only crash guard build/test fixes

Source [`3026a7af132c`](https://github.com/ginmp8/pandacode/commit/3026a7af132c5b7684be414040a2d4f7158f80e4), tree `e50b17094d98c5631a819b67dd36d49929615546`, has **one additional upstream commit after the 0.3.123 release commit**, without an application-version change. Four existing source-exact paths were updated byte-for-byte: `docs/crash-recovery.md`, `releases/0.3.123.md`, `src-tauri/src/crash_guard/files.rs`, and `tests/crash-recovery.test.mjs`. Full nontruncated inventories: **2,046 upstream / 2,104 Extended tracked files**, **1,966 exact shared / 80 previously customized shared / 58 Extended-only**, **zero missing upstream paths or mode/type mismatches**. No Extended controls, dependency manifests, or app-version fields were changed; **Extended 0.12.0 remains a DRAFT**, separate from inherited app **0.3.123**.

No Extended configurable behavior was changed by this four-file import. Previous optional controls for automatic/manual updates, Connect master/direct routes, global bot pause, external MCP, cloud credential transfer and agent-managed VMs remain in their existing code. The upstream crash recovery preference paths remain available; source inclusion alone does not validate native ON/OFF combinations or interactions with these Extended controls.

The preceding destination commit `d3858b2e4462ce5a26d4b71d57e0b1590289c53e` failed both [Push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43369851585) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43369858494): two timezone-sensitive Node crash-notice assertions and Windows x64/arm64 Clippy's unused `LOG_FRESH_WITHIN`. The exact upstream correction pins the test timezone, permits the intended length-based notice trimming, and marks the constant Unix-only. Those source fixes directly address the observed failure signatures; **CI for the newly published destination commit is not yet known at this documentation checkpoint**. The eight other jobs in each previous run succeeded; that does not make the full run green. Local Node, Rust, Clippy, Expo and native installed-app tests were not executed (GitHub DNS unavailable; Cargo absent).


## 2026-11-13 — crash recovery and Extended controls

Source [`8001e5b98ed3`](https://github.com/ginmp8/pandacode/commit/8001e5b98ed3be0c6fb207fccfeada726d736e3c), tree `6f5a537dbd1c90ecd3e46132a990f974077774db`, declares app **0.3.123**; **5 upstream commits** since `420a163d3b92`, **69 changed paths (54 source-exact, 15 Extended-aware)**. Candidate inventory: **2,046 upstream / 2,104 Extended files; 1,966 identical shared / 80 customized shared / 58 Extended-only; zero upstream missing or mode/type differences**. Original [upstream release note](https://github.com/ginmp8/pandacode/blob/8001e5b98ed3be0c6fb207fccfeada726d736e3c/releases/0.3.123.md) retained byte-exact. Planned **Extended 0.12.0 remains DRAFT**. Prior destination [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43363128304) completed successfully; CI for the new candidate must be checked at its final published SHA.

The upstream General → Crash recovery controls (automatic restart, keeping unsent drafts, clearing drafts) are preserved as upstream features. Extended controls for manual/automatic updates, Connect master/direct access, global bot pause, external MCP, cloud credential forwarding and cloud/VM management remain on their existing paths. One bridge overload conflict was resolved by retaining Extended `queue-changed` delivery metadata and adding upstream `app-quitting`. No new Extended feature restrictions or defaults are introduced. The combined behavior still needs native On/Off integration testing.

**Validation:** complete Git tree/blob/mode inventory and source-hunk reconciliation only. Local Node/Rust/Clippy/Expo, installed-app macOS/Windows/Linux, crash-dialog, Settings On/Off and external integration tests were not executed in this environment. GitHub CI pending/failed jobs must not be reported as passing.


## 2026-11-13 — source 0.3.122 feature-control continuity

Source [`420a163d3b92`](https://github.com/ginmp8/pandacode/commit/420a163d3b921fd113e3d9ecc8437410a5ff7c6c), Git tree `bdca4b5ba5a32b3e54c7beaf38db8c989889584f`, declares application **0.3.122**. Three upstream commits since `54df76875360` modify **87 paths**: **73 source-exact** imports and **14 reviewed hunk-level Extended-aware reconciliations**. Candidate full-tree inventory: **2,011 upstream files / 2,069 Extended files; 1,931 byte/mode-exact shared, 80 previously customized shared, 58 Extended-only; zero missing upstream or type/mode discrepancies**. The original [upstream 0.3.122 note](https://github.com/ginmp8/pandacode/blob/420a163d3b921fd113e3d9ecc8437410a5ff7c6c/releases/0.3.122.md) is preserved byte-for-byte. The planned distribution version remains **Extended 0.12.0 DRAFT**, not a release.

The upstream change introduces selectable per-model speed tiers and a local Alibaba Token Plan connection, not a new Extended-wide restriction. The 14 overlapping paths were patched at source hunks while preserving Extended's existing optional manual/automatic updates, Connect master/direct routes, bot pause, external MCP, cloud agent credential forwarding and cloud/VM agent management controls. **Off** still governs only its configured operation; enabling an existing control should retain the corresponding upstream path. This is source-level integration evidence only, not independent installed/native On/Off acceptance.

The source documents Alibaba Token Plan as Singapore-endpoint only, local desktop execution (not cloud machines), absent from the mobile provider list, with a placeholder logo. Claude Code speed changes during a running task apply from its next turn. Git tree/hunk checks do **not** prove runtime parity for all 80 customized shared files or native Settings On/Off, remote, MCP, bot and cloud/VM/credential behavior. Local Node, Rust, Clippy, Expo, installed-app and external integration tests were **not executed** in this environment. Check GitHub Actions against the final published Extended commit; CI pending is not success.

## 2026-11-12 — upstream 0.3.121 feature controls (candidate)

Source [`54df76875360`](https://github.com/ginmp8/pandacode/commit/54df768753607f69f42b0c148a4ef665cb0f45a1) adds **inherited** checks rather than new Extended switches. In ZCode Full mode, a lasting-only project permission is not silently auto-granted; a human is asked, and team workers decline it. Remote `approval.respond` cannot grant lasting-only permissions without the existing **Full access for remote tasks** authorization (declines remain possible); `/btw` on a side thread that became a team lead rechecks the existing remote team gate. Bots' existing in-chat approval behavior is unchanged. Bot team claims, schedule provenance marks, Workers UI and wake displays are also updated upstream.

These controls coexist with Extended's independently configured update policy, Connect master/direct routing, global bot pause, external MCP, cloud credential transfer and cloud/VM agent management. No Extended control is removed, hard-disabled, or given a new default in this delta. Source-hunk compatibility was checked for the 11 overlap files; installed-app On/Off, existing/new processes, remote clients, approvals and external integrations were **not** exercised here. Extended **0.12.0 remains DRAFT**.

## 2026-11-12 — inherited 0.3.120 limitation notes

Pinned [upstream `f66e95267701`](https://github.com/ginmp8/pandacode/commit/f66e95267701750696d4a43eabdd6c74f6b56927), source tree `085808f3e028ff6ad4b515d562d65c6485f0b921`, app **0.3.120**. The sole source change since the previous snapshot is a five-bullet addition to the [original release note](https://github.com/ginmp8/pandacode/blob/f66e95267701750696d4a43eabdd6c74f6b56927/releases/0.3.120.md), blob `f49dba032c6236f85ee88642221c35a2a0b25275`. No new application, manifest, lockfile, test, workflow or Extended-control change was introduced. Git trees retain 2,007 upstream paths / 2,065 Extended paths, zero upstream files missing or mode/type mismatch, and 80 previously customized shared paths after this note is mirrored. Extended **0.12.0 remains DRAFT**, not released.

No Settings or backend gate changed: manual/automatic updates, Connect master/direct routes, global bot pause, external MCP, cloud/VM and credential transfer remain as implemented. Native On/Off coverage still requires testing.


## Source 0.3.120 — control continuity, 2026-11-12

Source [ginmp8/pandacode:main `69155055e1a9`](https://github.com/ginmp8/pandacode/commit/69155055e1a962c0af4b0cf041af0b1f87291588), Git tree `e6dfbb33ad2d03dc51005b21ae76f873028c7a54`; app version **0.3.120**. Since pinned source `b026526122c4` (0.3.119), three commits change **54 upstream paths: 49 imported byte/mode-exact, five adapted** (Extended release guidance and npm/Cargo manifests/locks). Candidate full-tree inventory: **2,007 upstream files, 2,065 Extended files, 1,927 shared identical, 80 shared divergent, 58 Extended-only, zero missing upstream paths or mode/type differences**. The other Extended code change repairs an existing Rust syntax error in `src-tauri/src/architect.rs:1436` (escaped `"auto"` in the dispatch description), independently reproduced in failed [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43266025146) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43266044987) on previous SHA `e0beb365b279`. New SHA CI and native functional equivalence remain to be checked. **Extended 0.12.0 is DRAFT**, not a published release.

The changed source paths concern tool activity, image recognition/authorization, tool summaries, supporting tests, version metadata and guidance. They do not change Extended update timing, Connect master/direct routes, global bot pause, external MCP authorization, cloud credential forwarding or VM management switches. The existing Extended `AGENTS.md` manual release gate remains alongside new upstream guidance. Off/On behavior must be exercised separately; this file-inventory result is **not** behavioral proof and introduces no new restrictions or defaults.


## 2026-11-12 — upstream team and provider behavior, Extended gates

Pinned source: [ginmp8/pandacode:main at `b026526122c4`](https://github.com/ginmp8/pandacode/commit/b026526122c45264f389c04f91a4e96010948926), Git tree `ba8cfd56d9eb91fe433abc1e9377cb069a8f848e`, native application version **0.3.119**. Compared with the last synchronized 0.3.117 source, 44 commits changed 132 paths; the reconciled candidate incorporates 109 source-exact paths and 23 Extended-aware adaptations, with zero upstream paths absent or type/mode discrepancies. Its full inventory is 2,002 upstream files, 2,060 Extended files, 1,922 shared byte-exact, 80 shared divergent and 58 Extended-only. Historical shared differences are not yet all behaviorally proven. The Extended distribution stays **0.12.0 DRAFT**; no release, tag or public package is authorized.

Newly inherited since the prior Extended 0.3.117 candidate: team workers handle approvals and input under their lead's full-access authority, model-specific per-worker reasoning effort, a compact Workers panel, and remote/bot/schedule permission gates around team leads (0.3.118). Claude Code usage now has an opt-in, bounded CLI fallback and saved reading behavior (0.3.119). Existing 0.3.115–0.3.117 Skills, tool activity, image viewer and error controls are carried forward but are **not** new Extended-only features. Upstream release notes under `releases/` remain source-exact.

The Extended global bot pause, Connect master/direct-route switch, optional external MCP servers, cloud credential transfer and VM/agent management controls, and manual/automatic update preferences remain in the candidate. The source's team-lead Full-access checks are inherited and coexist with these controls. Static source reconciliation alone does not certify actual On/Off, old/new process, device, approval or external integration behavior.

The new upstream Full-access team-lead restriction applies to remote devices, bot-driven turns, and schedules saved remotely. It is independent of Extended's global bot pause and Connect master gates; enabling Extended's relevant options must retain the normal upstream path. Preserve Extended fresh-context routing and channel behavior where configured. Native permission scenarios and On/Off checks are still unverified in this candidate.


## 2026-11-12 — 0.3.117 error reporting and existing controls

The [0.3.117 source](https://github.com/ginmp8/pandacode/commit/9648d1c4c9e68f86265b9be04dfb1a8c1f960fb4) changes error presentation and dismissal, not the intended scope of Extended feature switches. Upstream changes were applied to the Extended bot UI, main thread, app update feedback and Connect settings. The Connect master switch is still required before remote functions can be reached; the source's error-row UI was reconciled around that Extended gate and failed master-switch operations now focus the related banner. No new restrictive default or global MCP/bot/cloud/VM/credential block was introduced. The underlying On/Off behavior and external integrations still require native regression evidence.

## 2026-11-12 — no new Extended control introduced for upstream 0.3.116

The [upstream 12a0468948c2](https://github.com/ginmp8/pandacode/commit/12a0468948c2ff1c9bc6be0bebf3f85411d73819) tool-activity changes were integrated without changing existing optional Extended controls. The new tool_image command is authorized by existing task/session records and its own local image safeguards; it is not a new global switch that disables MCP, bots, Connect, cloud/VM, credentials or automation. The eight source-overlap adaptations apply exact upstream hunks onto pre-existing Extended files and preserve unrelated Extended modifications, including Settings defaults. Enabled/disabled native flows, resumed bots and external integrations were **not** exercised; code presence is not proof of runtime parity. Planned release remains **0.12.0 DRAFT**.
## 2026-11-12 — Skills control compatibility with upstream 0.3.115

Source [`7171e9606e48`](https://github.com/ginmp8/pandacode/commit/7171e9606e48b3645b5c4a1a6aac01386d5a6369) (Git tree `dd913037d13509ca9da764d77f9cb9eea4b1c4a9`) advances two commits from `650537ae` and declares native app **0.3.115**. All 15 upstream-changed paths (14 modified, one new) are mirrored: 11 exact blobs/modes and four version-only manifest adaptations retaining Extended dependency remediation. The upstream `releases/0.3.115.md` is unchanged. The planned Extended distribution remains **0.12.0 DRAFT**, without release or publication. Prior Extended `64cd597d` passed 11/11 push CI jobs and 11/11 PR CI jobs; final integration SHA CI and native acceptance need separate evidence.

No new Extended Settings switch or restrictive default is introduced. Upstream project-scope Skills activation/deactivation guards, disabled mobile slash-command handling and clone/worktree invalidation are incorporated alongside existing optional Extended update, bot pause, Connect/direct, external MCP, cloud/VM and credential-transfer controls. Their enabled/disabled native flows remain pending independent validation; project safeguards must not be generalized into disabling these other features.

## 2026-11-12 — inherited transcript and audio changes

Upstream transcript windowing, loaded-turn search, cached rows and Linux JACK/OSS fallback are imported from [`650537ae449d805656f531fc6fdb5dec09eceb80`](https://github.com/ginmp8/pandacode/commit/650537ae449d805656f531fc6fdb5dec09eceb80). No new Extended control or more restrictive default is introduced. Existing automatic/manual update, Connect, bot pause/resume, MCP, cloud/VM and credential-transfer controls retain their prior configurable On/Off semantics; those native behavioral paths were not exercised in this integration. The 0.12.0 distribution remains unapproved.

## 2026-11-12 — inherited audio and CI update

[fork `9aa88776`](https://github.com/ginmp8/pandacode/commit/9aa88776f07c2274134e4a952ffcd7da71e70e50) changes only voice-test helpers/tests, voice documentation, upstream notes and CI. No Extended Settings behavior is modified, suppressed or made more restrictive. The inherited JACK/OSS **dictation** path falls back to the default input when a saved JACK/OSS backend fails; **Test microphone** reports the error. Native hardware acceptance remains outstanding. Existing Extended On/Off controls for bots, updates, Connect, MCP, cloud/VM and credential transfer remain untouched and are not verified by this import.


**Status:** Inherited control surface at the 0.11.0 baseline. No new 0.12.0 control or native acceptance is claimed.

Start from the [0.11.0 feature-controls record](../0.11.0/feature-controls.md) and the [full upstream parity contract](../upstream/parity-contract.md). Preserve existing Extended controls for automatic updates, Connect/remote access, paused bots, external MCP, cloud credentials and cloud/VM operations. Keep upstream code paths functional when the corresponding feature is enabled and authorized.

The 0.11.0 cycle also introduced **opt-in per-bot fresh-context behavior** and an **independent shared-channel history preference**. These are inherited starting functionality, not new 0.12.0 work. Ensure they remain separate, do not duplicate delegated context and do not silently reset queues.

## 2026-11-12 inherited test update

[fork `9e5d0988`](https://github.com/ginmp8/pandacode/commit/9e5d0988970785a9302938ecdc8d8848b7d79a7f) changes only the release-profile microphone cap assertion and diagnostics. No new Extended Settings or changes to updates, Connect, bots, MCP, cloud/VM or credentials. Retain all outstanding native On/Off acceptance scenarios.

## 2026-11-12 CI/test correctness

The unreleased fork [`8e5ab59c`](https://github.com/ginmp8/pandacode/commit/8e5ab59cdd22344a08e199dd94e6674af71ac7bd), tree `4fccf8f62aad4a59e3a03005db469819394713f4`, keeps application **0.3.111** unchanged and modifies two source paths. `releases/0.3.111.md` is mirrored exactly; CI is reconciled for the fully qualified ignored release-profile audio test with `--exact` and APT fetch retries `Acquire::Retries=3`, retaining Extended's audits, mobile checks, ARM64 recovery and macOS timeout. The Extended regression test now checks the real Linux/macOS capture requirement and both exact test commands. No upstream product capability or dependency version changed. No Extended controls (updates, Connect, bots, MCP, credentials, cloud/VM) changed; their native On/Off acceptance remains unverified.

## Incremental verification

- [ ] Pin the fork `main` and Extended `base/development` SHAs before each import, inspect every customized shared source hunk, and record justified exceptions.
- [ ] Verify **On** and **Off** states, persistence/restart behavior, disabled vs explicitly authorized operations and effective permissions.
- [ ] Regress bot harness selections, bot chat access levels, fresh-context and channel-history preferences, delegation, queue delivery and error visibility.
- [ ] Regress account-pool sign-in/usage with real authorized provider accounts, Connect/MCP/cloud/VM and credential approvals.
- [ ] Validate that controls do not hide, delete or stub upstream features.
- [ ] Track runtime and installed-app evidence separately from static file parity or CI.

No 0.12.0-specific feature-control acceptance was established at cycle opening.

## Inherited upstream 0.3.102 model-selection behavior

The [upstream ZCode model-selection fix](../../../releases/0.3.102.md) is integrated into the Extended 0.12.0 source candidate. ZCode cannot join or lead an agent team, so automatic team catalogs exclude it, and selecting a ZCode model ends a team with no worker history. If workers have already run, the user must start a new task to use ZCode. This is a known upstream harness limitation, not an Extended permission toggle or removal of the ZCode harness. The imported tests have not been run locally; verify real harness transitions and other Extended controls separately.

## PandaCode 0.3.103 integration

Council's target score, round cap, reviewer count and start-on-new-thread preference are upstream team/composer settings, not new Extended-only security toggles. The review/fix/decision flow must remain functional with each pre-existing Extended control enabled or disabled as intended, without silently bypassing file-scope restrictions, authentication or approval paths. Council review/fix loops, settings persistence, cancellation/retry and stale-score invalidation require native acceptance; the code and tests were imported, but runtime acceptance is **not verified**.

The Extended `architect.rs` file-scope contract and shorter existing dispatch/catalog descriptions were retained, while upstream `councilLens` and Council implementation were incorporated. This is an intentional shared-file exception; it is not permission to omit upstream Council tools.

## PandaCode 0.3.104 inherited desktop branding

The upstream desktop intro, replayable wordmark and star panda are integrated without changing the Extended's existing optional Settings (updates, Connect, bot pause, external MCP, cloud/VM, credential forwarding, fresh context or shared channels). The inherited tests describe reduced-motion handling, keyboard access, nonblocking text entry and narrow-sidebar behavior; native Windows/macOS/Linux and interactions with Extended Settings have **not** been independently accepted. Both enabled and disabled operational paths remain subject to the separate control-state regression matrix. No previously permitted upstream feature was intentionally removed or stubbed by this import.

## PandaCode 0.3.105 account pooling and Extended controls

Inherited account-pool selection, sign-in identity, provider-local usage and account-switch history were integrated from [fork `f28c4df06c1f2d4ca3575eb9db186a2fe7cf8665`](https://github.com/ginmp8/pandacode/commit/f28c4df06c1f2d4ca3575eb9db186a2fe7cf8665) in [Extended `36228b949aaf8648109e2f8f8da441a8735cee41`](https://github.com/ginmp8/pandacode-extended/commit/36228b949aaf8648109e2f8f8da441a8735cee41). Pool opt-in and task-specific account routing are upstream behavior, **not** a newly introduced Extended safety switch. The model picker continues to offer one choice per harness/model; named provider accounts remain manageable under Settings. The Extended /btw deferred-slash test hook was preserved alongside the upstream account-switch test additions.

No Extended setting was intentionally removed or changed to a stricter default. Actual opt-in/opt-out pool behavior, provider login/fallback, account-switch persistence, and interaction with existing bot pause, external MCP, Connect, cloud/VM and credential permissions still require independent runtime/native tests.


## Upstream 0.3.106 task tools and existing Extended Settings

The upstream source now registers app task tools for supported non-team harnesses and team leads, while team workers remain scoped to their permitted team tools. The Extended `architect.rs` tool-catalog version advanced and the existing optional controls were retained. **Task-tool availability does not override upstream authentication/approval or Extended user choices.** Verify launch, cancellation and restart for every harness, with global bot pause, MCP, Connect and cloud/VM/credential switches both On and Off where relevant. No native end-to-end control-state test was executed as part of this source copy.

## Upstream 0.3.107 Skills manager and Extended settings

The inherited Skills manager exposes per-project and global enable/disable switches, Skills CLI installation, quarantine/restore, uninstall/Undo and slash-command/bot enforcement. It occupies Settings → Tools → Skills; the upstream Rules & library page remains separate. Extended Feature controls remain an independent Settings section. A Skills switch does not replace or silently tighten the Extended Connect, MCP, bot pause, cloud/VM, credential-transfer or update controls. CLI installs, switch enforcement and native Windows/Linux/macOS behavior need independent acceptance tests.

## Upstream 0.3.108 voice-dictation integration — 2026-11-10

- Source: [`ginmp8/pandacode:main` `952d0acbe02547af036ef6d7635ec415a472eb3b`](https://github.com/ginmp8/pandacode/commit/952d0acbe02547af036ef6d7635ec415a472eb3b), tree `202f77088372d261b263b806354d84ce094f25b8`, native app version **0.3.108**; includes commits after the source's release commit. The planned Extended distribution documentation remains **0.12.0 DRAFT**.
- Reconciled the 109-path source delta relative to `5998a8fc085efbd9d0d53b65f8fb3a3f80a7b9a1`: 78 additions (including Rust/frontend audio input, model catalog, tests and notices), 17 exact source updates and 14 changes reconciled with Extended behavior. The inherited voice feature supports optional on-device speech models and configured transcription services, transcription into the composer, explicit recording/stop and tests. This is not an Extended-only invention.
- Preserved Extended Feature controls, release identity and dependency remediation, including `rusqlite 0.41.1` and `libsqlite3-sys 0.39.1`. Native microphone permissions, service credentials, model downloads, user-cancelled recording, offline transcription and Settings states need separate behavior checks.
- This section describes a source integration **candidate**, not evidence of a successful new-SHA CI run. Check the eventual exact commit SHA for Rust/Linux/Windows/macOS, RustSec, Node, npm, Expo, installer/platform and native feature-control acceptance. Historic successful CI applies only to the earlier SHAs.

Voice is an additional upstream Settings page. It must not replace or alter the Extended Feature controls section, its persisted values or the enable/disable semantics of bots, Connect, MCP, cloud/VM, credentials and updates.


## Upstream 0.3.108 release gate follow-up — 2026-11-10

The [post-version source `57f0aaf7cfc3`](https://github.com/ginmp8/pandacode/commit/57f0aaf7cfc35419d4a21b9823bbdf35dc73cfd1) checks CI for the exact commit before publication. Extended scopes the inherited gate to an **explicit manual publish** (`workflow_dispatch` and `publish=true`); tag pushes continue to build artifacts only. No user-facing update, Voice, bot, MCP, Connect, cloud/VM, credential or Skills switch changes. Native On/Off acceptance remains open.

## Post-0.3.108 source follow-up — 2026-11-10

The updated release gate checks exact-SHA successful push-to-main CI only when manual `workflow_dispatch` has `publish=true`. Tag builds remain artifact-only. No Voice, Skills, update, bot, Connect, MCP, cloud/VM, or credential Feature control changes; independent enabled/disabled acceptance remains outstanding.

## Fork HEAD 979b7d4e integration — 2026-11-10

This source update affects upstream Voice documentation and the release-gating workflow, **not** the Extended update/bot-pause/Connect/direct-route/MCP/cloud/VM/credential switches. The inherited empty/malformed CI lookup guard is incorporated exclusively into manually authorized GitHub Release publication. Tag pushes still produce build artifacts without publishing. Native enabled/disabled feature paths and actual manual publish acceptance remain unverified.

## Fork HEAD bc323966 integration — 2026-11-10

The new fork Voice changes and CI/release fixes do not change any Extended Feature control. The revised `AGENTS.md` includes upstream's push-main CI prerequisite but explicitly points to the Extended manual-publication override. Tag pushes remain artifact-only; publishing still requires separately authorized manual `workflow_dispatch` with `publish=true`. Automatic updates, Connect/direct routes, bots pause/resume, MCP, cloud/VM management and cloud credential controls retain prior semantics; independent On/Off acceptance remains outstanding.

## Fork 0.3.109 controls checkpoint — 2026-11-11

[Source `64996a1a`](https://github.com/ginmp8/pandacode/commit/64996a1a8b1d722eb10b0c4ec4b3c1ffef1fd197) adds Voice and CI fixes without adding or removing any Extended feature toggle. Keep automatic/manual updates, Connect master/direct paths, bot pause, external MCP, cloud-credential transfer, cloud/VM operations, fresh context and shared-channel behavior available under their current configuration. Runtime On/Off testing remains separate and unverified; the CI macOS audio smoke never authorizes publishing.

## Upstream phone/Connect parity — 2026-11-11

Fork `ginmp8/pandacode:main` at [`a403c3d9`](https://github.com/ginmp8/pandacode/commit/a403c3d9bfd67ad4bb70eff3f1d2d4befebfa40e), source tree `79a4d1aa2c8dc3537f98f0f5d6cd166837cf4565`, application version **0.3.111**, contains six source commits after `66a7df2f`. The integration candidate imports **293 source-exact new or changed paths** and semantically reconciles **15 concurrently modified paths** to retain Extended controls, dependency remediations and compatibility. Frozen recursive inventory: **1,890 upstream paths, 1,947 Extended paths; 1,809 exact common, 81 divergent common, 57 Extended-only, zero missing upstream, zero mode/type differences**. Native On/Off, remote/Connect, bot, MCP, cloud/VM and credential scenarios have not been independently accepted; GitHub CI is unverified for the integration candidate until its final SHA is published and checks complete.

Preserve the Extended switches for auto/manual updates, Connect master/direct route, bot pause, MCP, cloud/VM and credential transfer, plus native fresh-context controls. The 15 shared-path reconciliations include native remote host/socket, bot delivery, headless, bridge and main-thread adaptations. The source feature remains eligible when enabled and normally authorized. No new restrictive default is proposed. On/Off scenarios and live two-host/device behavior were not executed in this integration candidate.


## Fork Linux microphone and Windows ARM smoke update — 2026-11-11

The source [`961b43fa`](https://github.com/ginmp8/pandacode/commit/961b43fa88ad1d24eb083bc10779cb7034c4a0fd) modifies Voice, release smoke tests and CI, but changes no Extended-specific Settings implementation. The direct integration [`5beff6d8`](https://github.com/ginmp8/pandacode-extended/commit/5beff6d8737e952341023bfdf10aaeb38697fcae) leaves the existing optional update, Connect master/direct, bot pause, external MCP, cloud credential and agent cloud/VM controls intact in the 81 remaining shared divergences. This is a **static change-scope observation**, not an independent On/Off, restart, authorization or native integration test. Keep the upstream voice fallback enabled according to normal permissions; do not introduce a new restrictive toggle.

## Source 106b3852 continuity — 2026-11-11

Upstream microphone selection, Windows x64/Linux ARM64 release audio smoke and APT time bounds are incorporated without changing Extended feature-control semantics. Existing manual/automatic updates, global bot pause, Connect master/direct routing, external MCP, cloud/VM management, credential transfer and other Settings controls remain present and optional; no stricter default or blanket feature ban was introduced. This does not establish runtime acceptance: independent enabled/disabled tests and native integration checks are still pending.

## Phone-access clarification from source a2ba4b43 — 2026-11-12

The [upstream release-note correction](https://github.com/ginmp8/pandacode/commit/a2ba4b430951ee2995bdfda140d4f516cb493a78) distinguishes a phone's **Full access level** from the separate desktop **Full access for remote tasks** switch. It changes no permission enforcement code or Extended configuration; current auto/manual updates, Connect master/direct routes, bot pause, external MCP, cloud/VM, credential forwarding and fresh-context Settings remain unchanged. Do not treat upstream release-note wording as proof of successful runtime authorization or native On/Off verification; those tests remain pending.

## Source 802fa847 controls continuity — 2026-11-12

The upstream changes modify only CI and Voice/release documentation, not native product Settings, auto/manual updates, Connect master/direct routes, global bot pause, external MCP, cloud/VM management, credential forwarding or fresh context. The Extended-enabled upstream paths remain in scope; no new control or restrictive default was introduced. This is a **static change-scope finding**, not proof of native On/Off, remote or external-provider behavior. Null ALSA CI setup is not an application microphone request.

## Source 0.3.112 compatibility — 2026-11-12

The upstream local-agent exit guard is a native confirmation feature, **not** an Extended capability switch. When quitting with local agents running it asks Quit/Cancel before the existing shutdown and stop path. Cloud-only runs continue remotely; headless serve and updater restart skip the dialog. No existing Extended preferences for update timing, Connect routing, MCP, global bot pause, cloud credential transfer or VM controls were changed. Enabled upstream paths remain available at source integration level; native dialog interactions and combinations with these settings remain untested on installed applications. Do not infer On/Off acceptance from static integration.


## 2026-11-27 — Unicode paths, usage readers, and crash-guard test checkpoint

Frozen [fork main `8efd8b043bf3`](https://github.com/ginmp8/pandacode/commit/8efd8b043bf39dd125ddbe66f5744ffbf924b181) declares 0.3.161; destination parent [`7b3a9080700b`](https://github.com/ginmp8/pandacode-extended/commit/7b3a9080700bed6dbf2bff55cadf844008e81b86). Fully imported application baseline remains 0.3.154; planned Extended distribution 0.12.0 remains DRAFT. This independent checkpoint integrates Unicode-space-preserving tool text, Command Code's configured-key read-only usage reader and tests, the bundled model-price snapshot and serialization/test updates, and upstream crash-guard isolated pipe regression. Existing Extended orphaned-pipe regression and runtime guard retained. Nine paths copied exactly; the crash-guard test and Command Code documentation hunk in docs/providers.md reconciled (three hunks, forward and inverse verified). Other provider documentation changes remain pending. No Settings, dependency, workflow, app-version or publication-authority changes. The separate upstream scheduled pricing-PR workflow remains pending reconciliation; no automated PR creation authorized. Inventory: 2,210 source paths, 2,226 candidate paths, 2,014 exact, 154 shared divergent, 42 missing, 58 target-only. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) is open, draft=true at inspection.

Both Unicode source/test blobs were verified locally and passed eight Node 22.16 tests using --experimental-strip-types; focused tsc --noEmit --target ES2022 passed. The initial bare Node invocation could not load TypeScript. Cargo and full checkout unavailable (GitHub DNS failure); Rust, full frontend build, native Settings and live account acceptance not run locally. Exact parent Linux Rust jobs both failed the upstream Colab test stalled_error_bodies_hitting_deadline_preserve_status_without_retrying (3,967 passed, 1 failed, 106 ignored each; expected HTTP 500, observed generic timeout). [Push job](https://github.com/ginmp8/pandacode-extended/actions/runs/45943292632/job/140327960209), [PR job](https://github.com/ginmp8/pandacode-extended/actions/runs/45943299845/job/140322340955). Prior queue-guard failure not reported in these runs. Colab's test uses a 250 ms margin over MIN_POST_BUDGET for initial GET; pre-POST budget exhaustion is a hypothesis, not a proven cause. The failing test is unchanged. Candidate CI unverified. Modular storage/rollback, remaining source changes and version/history synchronization pending. No full parity, approval or distribution claimed.

## 2026-11-27 — reading width, inset geometry and project picker checkpoint

The independent UI checkpoint imports upstream Comfortable/Wide reading width (local rendering preference), stable native-point inset gaps under interface zoom, the project picker's existing confirmed remove action, and preview appearance dependency injection. Existing Extended feature controls remain in place. No control default, permission or dependency was changed. Native On/Off acceptance has not been executed.

Source: [`f8ec7a8a5b9e`](https://github.com/ginmp8/pandacode/commit/f8ec7a8a5b9ef8d3e9de11217c148ccd136eca52). See the [candidate details](README.md).

## 2026-11-27 — upstream changelog checkpoint

No runtime control, default or authorization boundary changes in this checkpoint. Native Settings On/Off acceptance remains unverified.

Source: [fork main `f8ec7a8a5b9e`](https://github.com/ginmp8/pandacode/commit/f8ec7a8a5b9ef8d3e9de11217c148ccd136eca52). Parent: [`a9bb8e006979`](https://github.com/ginmp8/pandacode-extended/commit/a9bb8e006979f01e483f48bc6e2328ad74f5c1fe). See [candidate details](README.md).

## 2026-11-27 — account eligibility, failover and release-history identity checkpoint

Frozen [fork main f8ec7a8a5b9e](https://github.com/ginmp8/pandacode/commit/f8ec7a8a5b9ef8d3e9de11217c148ccd136eca52) declares application 0.3.162; [Extended parent ef314d28c8a8](https://github.com/ginmp8/pandacode-extended/commit/ef314d28c8a8df4ee64d17ba82558d7f4b2b4ef9) retains the last completely imported app baseline 0.3.154. Extended 0.12.0 remains DRAFT. Six native files are source byte/mode-exact, unchanged in Extended against the previous source baseline: Codex expiry and key-mode checks, automatic-team and model-router eligibility, and account-pool failover on unrefreshable logins; inconclusive login probes retain harnesses. Two original provider-documentation hunks are reconciled without removing Extended text. No Settings, dependency, workflow or publish-authority changes.

Both parent Typecheck/unit/website jobs failed the release identity test because historical notes now reach 0.3.162 while the app pin is 0.3.154 ([push job](https://github.com/ginmp8/pandacode-extended/actions/runs/45962336919/job/140392711082), [PR job](https://github.com/ginmp8/pandacode-extended/actions/runs/45962349633/job/140383038672)). The independent history pin records the verified source SHA/tree, all 207 exact note hashes and exact date blob; the test requires the exact note set and preserves the six-field application identity assertion. The old app pin is not advanced. New CI and runtime tests remain unverified; local Git DNS and Cargo unavailable. Native account, Settings and integration acceptance remain pending. Storage/schema reconciliation and remaining version synchronization are unresolved; no full parity or release approval is claimed.


## 2026-11-28 — worker rollup controls

The source-exact worker change rollup checkpoint preserves existing session ownership, team membership, attributed capture and transaction boundaries. No configurable controls or defaults changed; native On/Off acceptance remains unverified. See the candidate README for exact source and validation evidence.

## 2026-11-28 — task deletion admission checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165; [Extended parent 7db973470774](https://github.com/ginmp8/pandacode-extended/commit/7db9734707742d5ec36b0a34544e87cf4d9adf56) remains on the 0.3.154 application baseline. Extended 0.12.0 remains DRAFT. Import the upstream saved-goal parser and task deletion projection/cached statements. The existing missing-conversation string is retained until the upstream shared storage constant lands; no Settings, dependency, publication or authorization changes. Existing deletion tests remain unchanged, including active parent/worker/goal guards and transactional rollback; the upstream parser regression test is included. Eight complementary SQLite projection/order/rollback checks passed against a small independent model, not the Rust implementation. Rust build/tests and native controls remain unverified locally (Git DNS failure; Cargo unavailable). Parent PR CI passed 11/11; parent push Linux Rust tests failed at the Colab stalled-error-body test (4,016 passed, one failed, 107 ignored); remaining jobs were pending at inspection. Candidate CI is not yet available. Full storage v38, other upstream differences and application metadata synchronization remain pending; this checkpoint is not full parity.

## 2026-11-28 — storage lookup and legacy workspace fixture checkpoint

The cached image-locality lookup preserves the same per-request rejection of remote-device and cloud sessions, and the missing-session error is unchanged. No configurable control, permission, or default changed in this checkpoint. Native On/Off acceptance remains pending.

## 2026-11-28 — agent update admission and overlay lookup checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares app 0.3.165; [Extended parent 67308d2850ab](https://github.com/ginmp8/pandacode-extended/commit/67308d2850ab3d5cc0ef3861e21db8053c998ffa) retains app 0.3.154. Extended 0.12.0 remains DRAFT. Agent update admission now checks persisted team snapshots directly, accepts JSON5 and distinguishes malformed snapshots from active teams. The upstream regression cases are retained with test setup adapted to the existing Extended status cache and schema version; tracker-specific v38 acceptance remains pending. Overlay session existence uses the exact upstream cached lookup helper, ported into the existing Store without altering migrations. One source-exact file and two adapted files; no Settings, dependencies, workflow, schema version or publication authority changes. Expected inventory: 2,214 source paths, 2,076 exact, 111 divergent, 27 missing, 58 Extended-only.

Local SQLite 3.46.1 checks passed 12 assertions on the exact admission and lookup SQL (not compiled Rust). Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46163218597) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46163225311) both passed all 11 jobs. Local Git DNS failed; Cargo and GH CLI unavailable. Candidate Rust and native validation, CI, full storage/schema migration, Connect rooms, Web/Tailscale and app-version alignment remain pending. No full parity or distribution approval claimed.


## 2026-11-28 — attachment and moodboard transaction checkpoint

No feature controls or permission defaults change. Attachment and moodboard scoping is preserved; native Settings acceptance remains unexecuted. See the [parity contract](../upstream/parity-contract.md) for the pinned evidence.


## 2026-11-28 — attachment regression build compatibility

No control, permission, default or runtime code changed. Native Settings acceptance remains pending.


## 2026-11-28 — subagent snapshot transaction checkpoint

No Settings, control defaults, permission or approval changes. Live terminal snapshots are preserved independently of database persistence errors. Native Settings acceptance remains unexecuted. See the [parity contract](../upstream/parity-contract.md).


## 2026-11-28 — schedule query and transaction checkpoint

The upstream schedule controls and remote provenance semantics are retained; no Settings, defaults or permission changes. The failure threshold is unchanged. Native Settings acceptance remains pending.


## 2026-11-28 — damaged Architect profile snapshot recovery

No Settings or admission-control behavior is changed by this source-exact profile recovery checkpoint. The existing library is not overwritten; native On/Off acceptance is not executed. See [candidate details](README.md).


## 2026-11-28 — bot model-switch history index reconciliation

The bot model-switch history optimization is inherited from the pinned source, not a new Extended control. Existing global bot pause, per-bot settings, channel access and authorization are unchanged. The schema-38 adaptation does not replay the remote-schedule provenance migration. Native On/Off acceptance was not executed.


## 2026-11-28 — mobile room client and demo checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165; [Extended parent 9cd849a100a3](https://github.com/ginmp8/pandacode-extended/commit/9cd849a100a32735ea982c7eb428543f6b42a26f) declares application 0.3.154. Planned distribution 0.12.0 remains DRAFT. Four mobile paths (room API wrapper, demo implementation, demo registry and original room regression suite) are copied byte-exact; the registry matched the pinned 0.3.154 source baseline. The demo lists rooms and members, pages messages, routes posts and rejects blank or unknown-room posts. The API wrapper uses the existing host-call and send-ID retry helpers. The demo capability declaration is adjusted to classify rooms.post as Full (the upstream Rust method explicitly requires Full), with a regression assertion alongside the existing demo access assertions; list and messages remain View. This is not a real host activation: Extended's Connect room backend, shared-channel reconciliation, remote Full switch and native acceptance remain pending. No existing Settings, real host grants, dependency, schema, application version or publishing changes.

Node 22.16.0 ran the six original upstream room tests against the exact room implementation and original test blobs (Git hashes verified), using a minimal local registry adapter; all six passed. The adapter is not part of the candidate and this is not execution of the full mobile registry, capability regression, TypeScript build or native app. Local Git DNS failed; Cargo and GH CLI are unavailable. Exact parent [CI 46204805467](https://github.com/ginmp8/pandacode-extended/actions/runs/46204805467) and [CI 46204801222](https://github.com/ginmp8/pandacode-extended/actions/runs/46204801222) both passed all 11 jobs. Candidate CI is not yet verified. Expected inventory: 2,214 upstream paths, 2,084 exact, 107 divergent, 23 missing, 58 Extended-only. Other schema recovery, model audit, Web/Tailscale and application-version alignment remain unresolved. No full functional parity or distribution approval claimed.


## 2026-11-28 — Connect subscription query checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares app 0.3.165; [Extended parent 036f4343bc50](https://github.com/ginmp8/pandacode-extended/commit/036f4343bc509292180734cabb789a25f740146c) declares app 0.3.154. Extended 0.12.0 remains DRAFT. Reconciled the ten upstream query hunks in `src-tauri/src/remote/host.rs`: batch subscribed local-session rows via JSON-bound IDs, retain missing/mirrored task handling and input order, cache worker/message/team/attachment queries, and reuse the existing SESSION_NOT_FOUND constant. Retained the two Extended Connect-master admission test lines; added a Rust regression covering duplicate, missing, mirrored and empty sessions. No Settings, dependencies, migration, workflow or distribution changes. This is inherited functionality, not a new Extended-only feature.

Local SQLite 3.46.1 differential validation passed all 156 ordered ID combinations (including duplicates, missing/mirrored rows, empty lists and quoted IDs); this did not execute Rust. Parent [CI 46209254403](https://github.com/ginmp8/pandacode-extended/actions/runs/46209254403) and [CI 46209250075](https://github.com/ginmp8/pandacode-extended/actions/runs/46209250075) each had ten successful jobs and one macOS Clippy job running at inspection. Local Git DNS failed; Cargo and GH CLI unavailable. New-SHA CI, Rust regression, and native Connect/Settings acceptance remain unverified. [Release follow-up PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) was open and draft; unchanged. Expected inventory: 2,214 source paths, 2,084 exact, 107 divergent, 23 missing, 58 Extended-only. Connect rooms backend, storage/schema recovery, model audit, Web/Tailscale and manifest alignment remain unresolved; no full functional parity or release approval claimed.


## 2026-11-29 — Web access reconciliation

Existing Extended controls and authentication are preserved; native On/Off validation remains pending. See the [pinned convergence ledger](../upstream/parity-contract.md). Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Model audit and transactional storage checkpoint

Existing Extended controls and debug export validation are preserved. Native Settings On/Off acceptance is unverified. See the [pinned convergence ledger](../upstream/parity-contract.md). Extended 0.12.0 remains DRAFT.


## 2026-11-29 — Debug export build repair and atomic project removal

No Settings or permissions changed. Debug export retains the exact upstream path checks. Native On/Off acceptance remains pending. See the [pinned convergence ledger](../upstream/parity-contract.md). Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Conversation and subagent storage modules

No Settings or permission changes; existing settlement retained until tracker compatibility is resolved. Native On/Off acceptance remains pending. See the [pinned convergence ledger](../upstream/parity-contract.md).

## 2026-11-29 — Bot recovery and Connect rooms

Room listing and posting retain the existing Connect admission and bot history/fresh-context policies in source; the existing Full-mode and team gates apply before fan-out. Native On/Off tests are pending.

## 2026-11-29 — Project and session storage reconciliation

No Settings or permission-mode changes. Project/worktree ownership and remote-device rejection remain in the source path; native acceptance is pending.

## 2026-11-29 — Recovery and batched active-team listing

No control or permission change. Existing task modes, cloud and remote-mirror behavior are retained in the listing code. Native On/Off acceptance remains pending. Frozen source `d88f561b1e5fa95e63ebedbad566973f80f7a3e7`; parent `479ab50cea5a2900db0957ebe4324ee63504a419`. Application baseline 0.3.154; Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Hot-query index recovery

The candidate integrates the frozen upstream hot-query index definitions and launch-query helpers while retaining Extended schema 38 and schedule provenance. Tracker repair and historical upgrade acceptance remain open; app identity remains 0.3.154. See the [parity contract](../upstream/parity-contract.md) for pinned evidence. Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Recovery compatibility follow-up

Fork `d7e3782fc9bd797afe66ee436036035f400a4903` changes recovery and scheduler behavior, not feature-control policy. Existing On/Off settings and their admission paths remain unchanged in this delta; native acceptance remains pending.
