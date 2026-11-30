# PR #119 into PR #155 — reconciliation checkpoint

Status: **In progress; not ready to merge.**

## Scope

- Source: [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119), `base/development`, commit `ef6f55e16a213ed85c65b72680f5d817d70b45db`, tree `3cff4aad7c84127b0a20bd3276313602d1f8f93d`.
- Destination: [PR #155](https://github.com/ginmp8/pandacode-extended/pull/155), `feat/issue-147-council-unified`, commit `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`, tree `805958f1295b024daf6fbe7919649002777d4f8f`.
- Actual Git merge base: `dbd4e3f39685603bff21069439edf5e5201e021d`.
- Historical source comparison point: `e7361c1c22355718cbbbf0e7ec4202a3e9673f61` (not the Git merge base).
- Only writable branch: `reconcile/pr-119-into-pr-155`. Neither original branch may be modified.

## Verified structural checkpoint

The complete pinned tree inventory identified 873 source-only paths, 60 destination-only paths, 331 identical changes, 844 unchanged paths, and 290 divergent concurrent paths. The source-only changes comprise 541 additions, 330 modifications, and two deletions.

The separate candidate tree `0e2e892b63d2230636c3f1106dd32f59839c2f10` includes all 873 source-only changes, 201 source-side updates whose destination versions exactly match the historical source snapshot, and the two mobile dependency files reviewed for compatibility and preservation of destination security overrides. Fourteen concurrent paths remain at their destination versions because their source versions match the historical comparison point. Seventy-three concurrent paths still need individual semantic review. These classifications are structural evidence, not proof of feature equivalence.

This commit records the checkpoint only. It does not install the separate candidate tree or claim that any reconciliation code has been delivered, built, or tested. The candidate must be reconstructed from pinned commits if the unattached tree becomes inaccessible.

## Completion requirements

- Review the entire concurrent change set, including history-based classifications, and all cross-file effects.
- Preserve both branches' functionality, especially Council, storage and migrations, providers, bots, skills, IPC, SuperAgent, UI, release identity, security controls, and build compatibility.
- Resolve remaining changes with source-backed semantic adaptations; do not mechanically prefer one branch or weaken security or tests.
- Verify the final tree, preserve exclusive content and file modes except for explicitly justified adaptations, and record each resolution.
- Run relevant native, web, browser, mobile, release, and security checks. Obtain exact-head CI evidence.
- Publish reviewed changes using linear, single-parent commits on the isolated branch only. Keep the pull request a draft until reconciliation and validation are complete. Do not merge or approve it.

## Implementation checkpoint — 2026-11-29 (iteration 2)

- Draft PR: [#163](https://github.com/ginmp8/pandacode-extended/pull/163), targeting the original PR #155 branch.
- Source and destination commits remain unchanged. The preceding published checkpoint commit is `93dd12d65b701036f565957de2ea6f5c48aeaa39`.
- Previous unattached candidate tree: `0e2e892b63d2230636c3f1106dd32f59839c2f10`.
- **New unattached candidate tree: `889bb0b60098d672da61b2cdce1d3100255b4214`.** The entire recursive tree was re-read without truncation and compared against the prior candidate and the actual Git merge-base/source/destination trees. Exactly the 15 paths below changed. All 873 source-only paths, 60 destination-only paths, and 331 identical-change paths match their expected content, type and mode; zero mismatches. Candidate contains 2,348 tracked non-tree entries.
- Structural classification/adaptation: 232 of 290 divergent paths (201 historical source matches, 14 historical destination matches, two mobile manifest/lock decisions, 15 newly reviewed adaptations). **58 concurrent paths still require individual resolution**. Review of cross-file contracts and behavioral validation of all paths remains open. This is not a functional completion percentage.

### New candidate resolutions (all mode 100644)

| Path | Candidate blob SHA | Decision |
| --- | --- | --- |
| `playwright.config.ts` | `ea45aa70841bec3daabb81d2758f2a0e4097714d` | Preserve the four destination-only suites (bot manifests, bot collaboration, customize skills, SuperAgent) alongside the source test globs, including source benchmark behavior. Verified that no glob from either config was omitted. |
| `playwright.webkit.config.ts` | `fe4454d0e26e0569cbd279bd0cd47eebfcf675a0` | Source supersedes destination for WebKit selection: all destination test globs and grep alternatives were checked against the source; retain restored voice and new upstream coverage. |
| `src-tauri/src/concurrent_task_tests.rs` | `c2613f0ecca1337c90af1c0609183cbb448666fa` | Retain reviewer_binding: None in the source's expanded worker fixture, including note, retry and start fields. |
| `src-tauri/src/providers/claude_stream_tests.rs` | `a2835111940447fcf5391e38d0c466214748990c` | Preserve the Unix-only POSIX fixture documentation and gate alongside upstream reported-model scope tests. |
| `src-tauri/src/providers/codex_stream_tests.rs` | `f6b2344977d0e864738d703cff622f023dfe2dab` | Preserve explicit reviewer boundary/policy/host defaults and the new no-fresh-resume-fallback field, including source tool-activity and unknown-payload privacy coverage. |
| `src-tauri/src/providers/warm.rs` | `7f8612f151cac95d6a16a0511696b24a62e88939` | Keep Council reviewers and child coordinators excluded from warm reuse; preserve source Colab stdio MCP identity in the warm key, configuration and cold-invalidation tests. Final provider/stdio admission audit remains required. |
| `src-tauri/src/remote/orchestrate/tests.rs` | `9f6cc38d3be161897fd46560a93e9bd680fd63f6` | Keep the equivalent direct current-schema assertion and new upstream full-access team-link authorization regression. |
| `src-tauri/src/schedules/tests.rs` | `105cf5ec84f607aa401ff3a3d9648474571e0276` | Retain all source schedule-provenance, malformed JSON, legacy v37 and remote team-gate regression cases; require schema >=38 and opened version equal to SCHEMA_VERSION instead of downgrading destination v44. Final migration mapping is unresolved. |
| `src-tauri/src/skill_manager/enforcement.rs` | `68dcdec921b598b14d6e24aadccb5e448a7b953c` | Keep explicit reviewer fixture defaults alongside upstream Alibaba harness enforcement and resume-fallback fixture field. |
| `src-tauri/src/skill_manager/harness_tests.rs` | `dd08bac8fccb74388c454083060112b73c1b960a` | Keep reviewer fixture defaults, source no-fresh-resume-fallback field and Alibaba coverage. |
| `src-tauri/src/skill_manager/lifecycle_tests.rs` | `7a8e765f8f7d5af969ed5fc565e24ee88be99191` | Keep reviewer fixture defaults and the new upstream no-fresh-resume-fallback field. |
| `src-tauri/src/skill_manager/matrix_tests.rs` | `f65aad6cdf1981f18e023379a912a5b1cf15db55` | Keep reviewer fixture defaults and source Alibaba matrix/advisory assertions. |
| `src/bot-shared-channels.css` | `6be72f195c7e971e0e6a067022d585baa006886d` | Combine source reading width/avatar/type rules and current tokens with destination full-width menu alignment and Council composer popover, keyboard focus, selection and report styles. Map obsolete radius/text tokens to the new source token names verified in src/tokens.css. |
| `src/bots-settings.css` | `617efdd4ee9619b7987abfd1755e34d2b4b38e24` | Keep source settings help/typography/select changes and destination local history/communication guidance styles, adapted to current type/radius tokens. |
| `src/dom.ts` | `4aed08593fe80f37f8988f12db22ece1370ea202` | Preserve destination plug/skill icons alongside source maximize/restore icons and transcript Markdown positioning and stale-paint protection. |

### Critical integration constraints discovered

1. Destination `src-tauri/src/storage.rs` declares `SCHEMA_VERSION = 44`; source declares 38 and splits storage into submodules including `schema_v38` and `model_audit`. Do not import the lower version or assume old numeric migrations are compatible. Trace each v38–v44 destination migration and every source schema addition/repair, preserve existing v44 data and Council grants, and provide an idempotent forward migration for both histories with fresh database and upgrade tests. The staged schedule tests intentionally compare the opened schema with the actual schema constant while retaining the source's legacy migration and authorization assertions.
2. Source `src/bridge.ts` introduces live browser web mode and command dispatch; destination adds `skills-operation-progress` subscription and native ZIP selection. The source `src-tauri/src/web_server.rs` uses an explicit command allowlist and tests unreviewed native commands. Review every new IPC command and event; do not automatically expose ZIP import, Council or other privileged operations over HTTP. Preserve native ZIP behavior and enforce authorization on the server, not only UI.
3. Source Colab stdio MCP selection excludes cloud runs and managed workers; keep destination reviewer admission boundaries in both cold and warm launches, including native child coordinators and reviewer evidence hosts. The staged warm-process guard alone is not proof of cold-launch isolation.

### Validation and publication state

The local sandbox's Git 2.47.3 is present, but an actual `git ls-remote` failed with DNS resolution for github.com and gh is unavailable. The Git-data connector successfully read pinned blobs and created and re-read the candidate tree. Structural checks and targeted content assertions were executed; no TypeScript, Rust, browser, mobile or release build/test run was executed on the candidate. Do not publish this incomplete source tree to the branch or claim that CI proves parity. The branch remains a coherent destination implementation plus English checkpoint documentation only until the complete reviewed source candidate is ready. Resume from the newest candidate tree (not the older tree in the initial checkpoint), preserving all reviewed changes and updating the evidence document. If the tree is no longer accessible, reconstruct it from pinned blobs and the per-path decisions.


## Implementation checkpoint — 2026-11-29 (iteration 3)

- Previous published checkpoint: `660b269b78d0b483f197129f355d0bdf0c6c7579`.
- Previous candidate tree: `889bb0b60098d672da61b2cdce1d3100255b4214`.
- **Latest unattached candidate tree: `3c85e3c03826009b5ed8d1c0bb7a942f1a5cd303`.**
- **43 additional divergent paths adapted** in this iteration. Total structural classification/adaptation: **275 of 290** (94.83%); 15 paths await first-pass semantic resolution. This is not a functional completion percentage.
- Full recursive tree comparison against the pinned actual merge base, source and destination confirmed all 873 source-only, 60 destination-only, 331 identical-change and 844 unchanged paths match expected blob identity, mode and type. Zero mismatches. Exactly 43 concurrent paths changed compared with the previous candidate; no unrelated paths changed.
- Disjoint edit replay used the historical source snapshot where appropriate; each replay was checked to reproduce both original file contents, and overlapping edits were individually adapted. Cross-file semantic and executable validation remain outstanding. The original branches remain unchanged.

### Additional candidate resolutions (mode 100644)

| Path | Candidate blob SHA | Decision |
| --- | --- | --- |
| `.github/workflows/release.yml` | `dbfc78761d4664e92ac552c7fd1dc0697e5a272d` | Preserve the bounded macOS busy-DMG retry wrapper and current source release/security/provenance guards. |
| `docs/agent-reference.md` | `ed2716668bb90c03e744a230e8b1f978ec7bbc6b` | Retain Council composition contract alongside source Team documentation. |
| `docs/architect-workers.md` | `6234e9c6c88682b99a7fa5ed7030316c0c6a7379` | Retain native Council schema v1 and task-review contracts with source worker features and explicit verification caveats. |
| `docs/bots.md` | `50633d7a5f779fe3df8d6865048f4d4c0eb9c4d5` | Retain Extended collaboration, history, manifest and Council documentation with current source documentation. |
| `docs/extended/0.12.0/dependency-security.md` | `372950d38e7271269c4dcaf1a99744d054eb3761` | Source contains the destination additions verbatim; retain complete newer security history. |
| `docs/extended/0.12.0/feature-controls.md` | `e0ac1aa77f343b7ce7fbb2cc5b07e9aed87f9350` | Restore issue #121–123 feature controls without losing newer source records. |
| `docs/extended/0.12.0/known-issues.md` | `392fa95da9dbb086706d2ed7e18fa6e18db348a5` | Restore destination limitations without asserting validation. |
| `docs/extended/0.12.0/README.md` | `ccb174eb9fc25fecacc7103aabaf6c83840bd02c` | Keep destination feature contracts and full newer source chronology. |
| `docs/extended/0.12.0/release-checklist.md` | `180bda596bc5b9a3f498741c63831f3f8633988b` | Retain destination acceptance gates and newer source provenance; leave checks unmarked. |
| `docs/extended/README.md` | `914c57678d784d6e0ce70df830ece52670bf306f` | Retain attribution, licensing, dated history and feature links; label old source evidence as historical. |
| `docs/headless.md` | `5ff7fddfd73a06f2d791b1969231232dfad3a6fa` | Retain native SuperAgent and manifest CLI contracts, authorization and read-only boundaries with source headless options. |
| `docs/skill-manager.md` | `65df87dbb8570fceb4159931a8d464509371a01b` | Preserve catalog compatibility and separation of Customize Skills and native runtime switches. |
| `docs/skills-library.md` | `ea2330a11ab42be7331a33113a35902466503860` | Keep catalog discovery, library-only import boundaries and current source library documentation. |
| `README.md` | `e1a382fabad5e874c65c485f9a18446dad622b9c` | Combine fork attribution, download distinctions, and Extended feature documentation with current source documentation; remove stale shipment assertions. |
| `releases/extended/0.12.0.md` | `c0a8ddcbf3ea539ea047d898c11bdbe7f859f28c` | Retain source release chronology and destination feature/recovery entries; avoid stale evidence claims. |
| `src-tauri/src/agent_tools.rs` | `0f5b61180831b01141fd17f59a468796e78a4bfe` | Combine reviewer RunConfig fields with source resume fallback field. |
| `src-tauri/src/bots.rs` | `d16be5e350edf368fe2fb8c981ef5a8bd4aa2590` | Preserve Council/collaboration sidecars, transactional mandate revocation, source schema/index recovery and lasting-approval APIs; gate callbacks on compatible recovery. |
| `src-tauri/src/bots/gateway.rs` | `ccd171b194d63098f5a27d81eab11204ee2e4085` | Combine Full-access admission/held queue with native SuperAgent isolation, current bot-policy recheck, approval expiry and terminal settlement; prevent ambient Ticket log leaks. |
| `src-tauri/src/bots/tests.rs` | `1412a1a8ec302993093330fda6b20d6225bc1198` | Retain all Council, provisioning, callback/privacy tests and new upstream early-check, corrupt-team and image-clear tests. |
| `src-tauri/src/connections.rs` | `b050c33d8207bda0a439aba8a81d153befce0365` | Keep explicit reviewer fixture defaults with source connection changes. |
| `src-tauri/src/headless.rs` | `0c943fcfc35276e4184f768222d3b22e6a796c3b` | Combine native one-shot Ticket/manifest commands and local pre-setup decisions with web serving, version reporting, crash guard and strict modifier tests. |
| `src-tauri/src/provider_settings.rs` | `d8a3d1f1d53d58083934556adcc437a4135c9661` | Keep reviewer-specific environment retrieval excluding global shared secrets alongside current provider settings. |
| `src-tauri/src/remote/host.rs` | `75434c92068b6085344410e1b75fe87424454fcb` | Retain reviewer binding default and current source remote changes. |
| `src-tauri/src/skill_manager/tests.rs` | `63219d488bc9255aa41257cb9697cd4ba7b9b5b3` | Preserve library/native activation regression and explicit reviewer fixture alongside source tests. |
| `src-tauri/src/skills/tests.rs` | `7a7e791a4e8052cfbbf63a31b1a9e45f9c1535c0` | Retain consent/backup and current-activation slash command regressions alongside upstream safety tests; finalize read_local and adapter signatures in pending core skill integration. |
| `src-tauri/src/slash_commands.rs` | `6585a800644a3388786dbe1a2d83e4ca638eef45` | Preserve local library overlay, source known-only resolver, skill switches, bounded/symlink checks and tests. |
| `src-tauri/src/usage_ledger.rs` | `ca048b884300662ec99b5d4d7f9f10ab6d564111` | Retain deterministic Council cost estimate and source pricing/usage support, including Pi. |
| `src/architect-types.ts` | `7356337a0bb7b9768aa5a52e9fc0beb5a4aa84cb` | Combine native Council contract fields with source worker metadata. |
| `src/architect.ts` | `b68281db8a2b5a478551d6c7b5950f8aa2d5a356` | Preserve current-cycle snapshot admission and authorized file-link handling alongside current source UI. |
| `src/bot-shared-channels.ts` | `67bf5df3bf0d8d9b1d887e2e3eebb10c504001c0` | Combine Council composition, selected/nested review, acceptance/evidence and collaboration UI with source error reporting and Markdown rendering. |
| `src/bots.ts` | `41c09655b7b8277a793217fcd90e1b3c67a6429b` | Preserve per-channel history controls, explicit collaboration guidance, settings textarea size and profile navigation with current source settings refresh/error behavior. |
| `src/bridge.ts` | `2ce94f10aa3b8ace89f5b66d49107a4d5e11766d` | Keep skill progress and native ZIP selection; explicitly refuse the native picker in live web mode pending server IPC review. |
| `src/council.css` | `f61ee0f7940f2a8b7faa9c3f0f4839a9f2b91e8f` | Retain selected reviewer/inspector/composition styles with source typography and radius vocabulary; final CSS guard and browser verification pending. |
| `src/preview-architect.ts` | `9163f2d572f145c678ee33216fdd7dd86660ab07` | Combine Council validation, composition and ledger previews with current source provider/workers fixtures. |
| `src/preview-bots.ts` | `9e137401782ac3481be1644668108d48c882c3ad` | Preserve local channel overrides, cleanup and preview IPC alongside source previews. |
| `src/preview-skills.ts` | `f7906623ccf568e857de3587d0dae9b2b3a0c379` | Preserve catalog/consent/backup and import progress preview behavior; union Copilot with source Alibaba and Cursor harnesses. |
| `src/preview.ts` | `82f5ce5cd3f3be821b9d91a388574605c94f8d86` | Retain SuperAgent, shared-channel posting, reviewer options and Extended skills preview dispatch with upstream dispatch. |
| `src/skills-library.ts` | `a70d14d36fe3e8b7034505300adb8de47ecd9076` | Preserve catalog discovery/import, ZIP and metadata types, catalog actions and library-only semantics with source UI updates. |
| `tests/architect.spec.ts` | `6babacca4590bb83ed30da3a2973c995e9106da8` | Retain current-cycle ledger and missing ledger regressions alongside all source Architect browser tests. |
| `tests/bots-channels.spec.ts` | `1e4734771dd828c814ebfbe5d88b4dafb1fdc764` | Retain Council/channel coverage and source draft persistence. |
| `tests/bots.spec.ts` | `95825bbd88311602bfd05642a1511da918b927f3` | Keep Extended menu alignment, resize persistence, history override and collaboration coverage alongside source settings-load/deletion/error tests. |
| `tests/council.spec.ts` | `912791a51176c1d1fa7c5972d5bb5a526227a270` | Retain all native Council UI/security/ledger tests and source transcript wait/type-token fixes. |
| `tests/skills-library.spec.ts` | `4cf50f30ef22d7a3be35584c05f37cb0209b0074` | Retain catalog discovery/import and preview coverage with source role/radius assertions. |

### Remaining first-pass paths (15)

- `.github/workflows/ci.yml`
- `src-tauri/Cargo.lock`
- `src-tauri/src/architect.rs`
- `src-tauri/src/architect/council.rs`
- `src-tauri/src/architect/tests.rs`
- `src-tauri/src/bots/shared_channels.rs`
- `src-tauri/src/lib.rs`
- `src-tauri/src/providers.rs`
- `src-tauri/src/providers/mcp_host.rs`
- `src-tauri/src/skills.rs`
- `src-tauri/src/skills/adapter.rs`
- `src-tauri/src/storage.rs`
- `src/main.ts`
- `website/package-lock.json`
- `website/package.json`

### Cross-file validation gates

- Resolve storage v38/v44 migration compatibility, Council grants and durable state before opening or upgrading any real database.
- Reconcile provider/worker admission, tool restrictions, native and web IPC allowlists, and cold/stdio MCP boundaries. Do not expose privileged native commands merely because their frontend bridge exists.
- Integrate skill library and adapter contracts: retain explicit-consent replacement/backup while preserving the source's project link containment, hard-link refusal, bounded regular-file reads, rollback and filesystem safety. Align tests and callers; do not weaken source guards.
- Resolve Rust and website dependency graphs and lockfiles together; preserve security fixes and run lockfile/audit checks.
- Check all candidate Rust/TypeScript call sites, migrations, UI tokens and generated fixtures. The structural inventory and candidate blobs were verified through GitHub; executable builds, native tests, browser tests, security audits and exact-candidate CI have not been run because a native checkout was not available in the execution environment.
- Resume from the latest candidate tree above. The isolated branch currently receives checkpoint documentation only; do not claim that the source candidate has been installed or verified. Publish a reviewed coherent candidate in a single-parent conventional commit once all remaining files and cross-file contracts are resolved, and obtain exact-head verification. Do not merge or approve PR #163.


### Iteration 3 continuation — final checkpoint for this run

- **Latest candidate tree: `5bbe1b53e87c56940cd4b699ac7626f7e052d832`**, superseding `3c85e3c03826009b5ed8d1c0bb7a942f1a5cd303`.
- **45 additional paths adapted during this run** (43 in the preceding checkpoint and two below). Total structural classification/adaptation: **277/290 (95.52%)**. Thirteen paths still require first-pass reconciliation. This is not functional completion.
- Re-read all pinned recursive trees; no truncation and zero mismatches in all exclusive, identical and unchanged paths. Exactly two additional concurrent blobs changed.

| Path | Candidate blob SHA | Decision |
| --- | --- | --- |
| `.github/workflows/ci.yml` | `82300546c4e72a07b02aadce3c6415bfb7f60426` | Preserve every source job and all destination bot-workflow, SuperAgent, selected reviewer, reviewer and Customize Skills browser/Windows jobs; checked the job-key union and absence of duplicate keys. No test gate removed. |
| `src-tauri/src/providers/mcp_host.rs` | `c641d9dc91441f74fb4340e84776a759b6753101` | Retain the scoped reviewer grant/catalog/handler regression alongside all source MCP host changes, including team-worker Always Ask refusal. Provider admission integration remains open. |

Remaining paths (supersedes the earlier 15-path list):

- `src-tauri/Cargo.lock`
- `src-tauri/src/architect.rs`
- `src-tauri/src/architect/council.rs`
- `src-tauri/src/architect/tests.rs`
- `src-tauri/src/bots/shared_channels.rs`
- `src-tauri/src/lib.rs`
- `src-tauri/src/providers.rs`
- `src-tauri/src/skills.rs`
- `src-tauri/src/skills/adapter.rs`
- `src-tauri/src/storage.rs`
- `src/main.ts`
- `website/package-lock.json`
- `website/package.json`

Further source inspection identified the following integration constraints to retain:

- Shared channels: retain upstream independent immediate-transaction recovery phases, malformed-row isolation, cached SQL, queue-change notifications, Connect's ordinary post entrypoint and stop behavior. Integrate the destination's durable Council outcome/callback/restart recovery and explicit user-only follow-up authorization without nested SQLite transactions, replaying external issues, or granting Council authority to remote callers implicitly. The Council terminal settlement function owns its own transaction.
- Skill adapter: destination consent-based unmanaged-folder replacement must be adapted to upstream project containment, exclusive file writes, symlink and hard-link guards and rollback semantics. Do not restore its original unguarded project write behavior. Align read_local hidden-file policy and activation callers/tests across the core skill files.
- Website: destination Astro 7.4.12 is newer than source 7.4.7, but the two lockfiles differ in 124 package records, with some source transitive packages newer. Resolve the dependency graph with executable install/audit evidence rather than blindly choosing a lockfile or splicing arbitrary records.

Candidate execution and cross-file verification remain outstanding. The published branch remains checkpoint-only because an incomplete candidate may be incompatible. Resume from the latest tree above. Original branches unchanged.


## 2026-11-30 — draft persistence and frozen Council pricing integration

Source #119: `f1366911ba42742b2a28734e0871e523499fc030`; original destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; parent: `d956f73c8562ac213d41ddf5905674320bb95e27`. Reuse the reviewed draft candidate `10cb6486981dd890b1c6ab5b9b69d91cc3debf83` without enabling the separate schema-v45 migration. Port the exact bounded, parameterized missing-session query and regression to the active v44 Store; the v45 candidate already contains the split implementation. Restore the destination's original frozen price snapshot for the actual Council estimate entry point; the snapshot is byte-identical to #155's price cards (`ce59ac8066466535ba5f717b121745a548274e78`), and unverified relay aliases remain excluded from Council estimates while ordinary usage pricing retains source support. The existing price regression is extended to exercise the public estimate entry point. Four isolated SQLite query checks and fourteen static source-wiring checks passed. These are not native builds, full Node tests or exact-head CI. No remote IPC allowlist expansion. Remaining: markup cache, registry/worker authority, remote method trust, provider wiring, schema v45 and release identity. Keep draft; no merge or release.

## Implementation checkpoint — 2026-11-30 (registry instrumentation and updater compatibility)

- Source #119: `f1366911ba42742b2a28734e0871e523499fc030`; destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; parent: `6880bbbf9fa436b760b884d2dbbb3df4ca230294`. Code candidate tree `6645015181372f676f3d31e9d6307577b61974d0` has eight reviewed changes and 2,344 unchanged entries (recursive Git tree, SHA/mode/type). No source or destination ref changes.
- Ported thirteen source registry-lock call sites to the existing isolated `registry_locks::lock_agents` adapter: cloud resume (1), Architect coordination (1), Council (2), watchdog (4), agents dock (1), remote host (4). Exact original statements reconstructed by reversing only the guard substitution; each replacement corresponds to an identical pinned source statement using the upstream guard. No changes to lock order, error propagation, reviewer admission, role permissions, or queue semantics. Remaining unmatched calls and worker approval lifecycle are not considered reconciled.
- Ported the source JS Tauri updater dependency and exact lock entry to match the already imported native updater. Parsed manifest/lock comparisons confirmed that only the updater dependency/entry changes, preserving the current application identity and every other resolved package. Cargo manifest and all 710 locked package sections match the source apart from the application version. Tauri configuration also differs only by application version. **Do not advance the fully reconciled application version yet**: `scripts/release/version-identity.test.mjs` explicitly distinguishes history-only imports from a verified source baseline. Release history remains pinned at 0.3.165 while the application baseline remains 0.3.108 until parity is established.
- Exact-parent [CI 46399640823](https://github.com/ginmp8/pandacode-extended/actions/runs/46399640823): 11/19 jobs succeeded; Linux native tests 3,851 passed, zero failed, 107 ignored; Linux job and five other platform Clippy jobs failed on unwired APIs; Node 1,553 passed / 3 failed (markup-cache missing production functions). All Council, SuperAgent, Customize Skills, mobile and dependency-audit jobs succeeded. No candidate executable test result yet. Remaining Clippy errors and markup cache must be fixed without suppressions. The prior six-path v45 candidate remains `996d47dac051d3a97ba3380b9d68576e29fd54a9`; carry only its six storage changes onto the latest published tree.


## 2026-11-30 — Native terminal replay integration

- Source: `f1366911ba42742b2a28734e0871e523499fc030`; destination: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; reviewed parent: `c04a564a12437b7066a1ac1568fdf185aecffefb` (tree `70e5dcce88e713285acbdccadf4d57ebfef5a371`).
- Reconciled the exact source start_terminal and read_terminal_output implementation and native handler registration. Existing shutdown, agent-install admission, and workspace-root checks remain intact. Shell output is tagged by task and terminal-opened is emitted for the already imported desktop terminal panel. Replay is bounded to 64 KiB per native request. No web allowlist expansion; remote method activation remains separate.
- Reversible exact-block substitution verified that no other lib.rs content changed. Source and candidate terminal.rs, terminal.ts and terminal-panel.ts blobs already match. No executable Rust test was run for this change in this environment.
- Parent CI 46408434732: 11 of 19 jobs succeeded, 8 failed; Linux unit tests 3851 passed, 0 failed, 107 ignored, but Clippy failed. Node has 3 remaining markup-cache contract failures. Further remote dispatch, provider, transcript, storage v45, release identity and validation work remains. Prior six-path storage candidate `4c62bf28a210a2084bb12d67bf93ad34169a531d` is preserved for rebasing onto the new published tree.


## 2026-11-30 — Remote task start recovery and source drift

- Reviewed parent `c1b94fadbda4e014319d10ce98656c36d70b1d26` (tree `8ec8120acf43f105aac4b9f13dfad4af3f8f5f24`), original destination #155 `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`. Source #119 advanced to `684e247a7427ca40fa0f1b41a047454f56b6f585` from `f1366911ba42742b2a28734e0871e523499fc030`; recursive inventories show exactly two changed documentation paths, no source runtime changes. Both source documentation additions are incorporated; release checklist preserves all destination content and the new exact-snapshot evidence does not assert CI success for this reconciliation.
- Code tree `81f69ec08c6d04ff1dea0b76e031ebfa8e8f19e4`: remote/start.rs `537d29325574a8cf0ed2e3745bc351843033970e` ports the exact upstream claim/restore wrapper, partial-start response and two source regression tests with reversible substitutions. Existing task creation, workspace preparation and authorization logic remains unchanged; this does not yet reconcile phone Git trust or general task.send delivery. remote/images.rs `16321e2697bf05bf2cc9e197203b9f87971a2f67` exactly matches source, including the ownership and retry regressions. A failed pre-creation start returns claimed images only to their sender; a created task with a failed first send reports its existing session ID and sent:false. Mobile useNewTask.ts and start-retry.ts already match source and handle that response. bots/channels/web.rs `60d8bad4dd2ca855d5a9c57b25a7e036086d2624` ports both source registry guard sites through the existing isolated registry_locks adapter; no gate is removed.
- [Exact-parent CI 46423159990](https://github.com/ginmp8/pandacode-extended/actions/runs/46423159990): 13/19 jobs succeeded, 6 failed only at Clippy; Linux Rust tests 3,855 passed, 0 failed, 107 ignored. Typecheck, Node unit tests, website, all focused Extended Playwright suites, mobile and dependency audits passed. Remaining Clippy errors are unwired runtime APIs, not justification to silence warnings. No executable validation of the new candidate is claimed.
- Full recursive code-tree comparison: five changed paths, 2,347 unchanged. Starting historical source inventory comparison identified 135 source-changed paths differing from source (22 direct candidates, others include deliberate adaptations), not a count of missing features. The six isolated storage-v45 blobs in `9ef04ddff97d40f10efe2cc77bc05f96a78cff8a` remain preserved; the six corresponding parent paths are unchanged in this candidate. Continue rebase of that candidate only, not a reset. Remaining remote dispatch, trust, worker permission and approval lifecycle, provider wiring, storage v45, release identity and full native acceptance. Keep draft; no merge, approval, release or test suppression.


## 2026-11-30 — Bot approval authority and source continuity

- Reviewed parent `30dbb69870f3f5cc1e81735a9833e6cb31cbbd30` (tree `b8da99e082d655cfcd354a1e832ed1f697662ca5`); original destination #155 remains `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`. Source #119 advanced from `684e247a7427ca40fa0f1b41a047454f56b6f585` to `0ee2acef61d5bfc645d14c2dc4b6796927752ec5`: the compare shows one changed documentation path, no runtime drift. The previous source document is an exact suffix of the new document after its title. The 4,408-character added section is incorporated; `docs/extended/upstream/parity-contract.md` now exactly matches source blob `f7577d52984bc248271a468f2ff009d6f951769c`. Its CI evidence pertains to the referenced source snapshots, not this branch.
- Code candidate `eeb0ea0936f5381a1a9a0824bf8a728779119889`: `src-tauri/src/lib.rs` (`924c799a3ad33377a23b413c3eb8ff916cd9d4db`) forwards the source's native LASTING_ONLY event flag through `src-tauri/src/bots.rs` (`bfbc2fc9bc07d7f33a79b3df858882bdf0a74581`) to `src-tauri/src/bots/gateway.rs` (`d56bf3a68e4b94b9623b6bc922ca3176ecb57570`). Source rule logic makes automatic Allow ask for lasting-only ACP permissions and requires human decisions for plan exits (including when an ordinary rule would deny). The plan-exit prompt offers only yes/no; an incoming "always" cannot create a persistent rule for such a request. This matches the source regression. The destination's earlier SuperAgent read-only denial/early return and channel command guard remain untouched; no authority is added for Council or SuperAgent. Do not conflate this scoped change with worker approval lifecycle or the upstream blanket Full worker policy, which still requires semantic reconciliation.
- Thirteen static checks passed: all existing named tests retained in the three runtime files, no conflict markers, source rule regression present, caller/wrapper propagation, ordering of the destination denial before rule evaluation, no persistent rule for plan exits, lasting-only automatic Allow downgrade and unchanged channel guard. Code-tree inventory confirms exactly four changed paths and 2,348 unchanged, with untruncated trees. These checks are not executable Rust test evidence.
- [Exact-parent CI 46427457389](https://github.com/ginmp8/pandacode-extended/actions/runs/46427457389): 13/19 jobs succeeded, six failed at Clippy; Linux Rust tests 3,858 passed, zero failed, 107 ignored. Typecheck, Node, website, focused Council/SuperAgent/Customize Skills/Bot UI browser suites, mobile and dependency audits succeeded. Remaining Clippy failures identify unwired consumers (task export redaction, live steering/account switching, approval-decline lifecycle, installed-provider lookup, cached slash resolution, terminal listing and failover image checks). The plan-exit helper now has a production consumer; no claim that all Clippy failures are fixed.
- The six unchanged storage-v45 candidate blobs from `b9f6b9ae997de243cc4d379898470e1cf6fe2f72` are rebased over the code candidate as `32373f899e0c1cf456cb94f11773b3b8bae189a7` before this evidence document is appended. Keep storage isolated until schema and live transition validation; do not reset the published branch to an older tree. Starting historical comparison found 137 source-changed paths differing from source (20 direct candidates, others include intentional adaptations), not a missing-feature count. Remaining: full remote methods and trust, worker admission/revocation and approval lifecycle, provider/queue consumers, storage v45, release identity and full exact-head acceptance. Keep draft; no merge, approval, release, force push or test suppression.


## 2026-11-30 — Release identity guard and provider updater reconciliation

- Source #119: `ede44fc6af57878b53b71e1e54579746d0f1475b`; destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; reviewed parent: `0d3548ea4a9f24a413bab40d6a7808d5996111a8` (tree `1fe743fd5a592537825edf712a41b5c1e5ec9ef9`).
- Exact-parent [CI 46443477593](https://github.com/ginmp8/pandacode-extended/actions/runs/46443477593): Linux Rust unit tests 3,871 passed, zero failed, 107 ignored; Clippy and release identity failed. Six application identity fields had been advanced to 0.3.165 while the verified application baseline remained 0.3.108. Restore only these six fields (five files); retain every dependency and all 210 pinned release notes and release dates at 0.3.165. Do not claim 0.3.165 application parity or advance the fully reconciled baseline until the remaining runtime contracts are verified. The release identity tests and source pin are unchanged.
- Reconcile the exact source Antigravity updater inspection block and regression: the agy CLI reports its version through the existing no-auto-update version command; ACP servers remain manual and are not executed. Alibaba uses the existing Claude update family; add a focused regression. All other updater logic, admission checks and tests remain unchanged.
- Static verification: exact unique replacements, version identity fields aligned, original historical release blobs and dates verified against the pinned source, original updater statements preserved outside the selected substitutions. Native/Node executable validation is pending; no lint suppression or permissions changes. The uncommitted six-path schema-v45 tree `1104bd5244cd7787b35c3794d390c1c1d595e233` must be rebased onto this checkpoint without resetting the branch. Remaining worker approval lifecycle, remote method registration and trust, provider/queue consumers, schema and exact-head CI acceptance are not complete. Source advanced with a schedule provenance correction; do not import the newer schema migration in isolation. Keep draft; no merge, approval or release.


## 2026-11-30 — Remote merge serialization, safe workspace reads, and schedule provenance rebaseline

- Source #119: `ede44fc6af57878b53b71e1e54579746d0f1475b`; destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; reviewed parent: `c3f39a87252fd1ec10aa41a6bc25e153b4030935` (tree `13be5364d5650d8c358e9055042babba9e32fe8b`). Actual merge base remains `dbd4e3f39685603bff21069439edf5e5201e021d`. Starting inventory: 1,494 source-changed paths, 1,342 exact matches and 152 differences (including intentional adaptations, not a missing-feature count).
- `src-tauri/src/workspace.rs`: port source blob `f10b048ede3bcee89446bff99c03a0b506fa093e` pre-open regular-file checks for image/document reads and the source FIFO regression. Result `3aa5f99e0d230b76a4a974e9d438a6a7aaab63f3`. Existing text preview checks, scope restrictions and tests retained.
- `src-tauri/src/remote/host.rs`: adapt source blob `19121d44b94d3463d89103dec20e589357f21a6b` per-task merge claim and regression to the existing dispatcher; move the RAII claim into the blocking closure so cancellation cannot release it while the merge subprocess is still running. Result `506e7c1ba3cf7cb2120c6152d31ea2d139bcd0cc`. No GitHub merge executed by this reconciliation, no permission or method registration changes. Both code paths reviewed; 2,350 other tracked entries unchanged before adding this evidence.
- Source drift: reconcile stock v37/v38 schedule provenance into isolated schema-v45 candidate while retaining fail-closed treatment of mixed or legacy SuperAgent layouts. Candidate storage blob `76600f2b7e2815435adb0be3e49b65ccbfc6a95c`; migration regression blob `53b050b06c5ce5748b3afae9e059c8de26a806f3` expands the fixture matrix from five to eight. Four other storage candidate blobs retained. Isolated SQLite condition fixtures: 8/8 passed (not native migration execution). Unattached six-path candidate on the reviewed code tree: `1374a2fac339d051a9f9eea96185db52f20a06ab`; rebase the same six blobs over the evidence commit, never reset to this tree.
- Prior [CI 46443477593](https://github.com/ginmp8/pandacode-extended/actions/runs/46443477593): 3,871 Rust tests passed, zero failed, 107 ignored; 12 successful jobs, six failed and one cancelled. Eleven Clippy diagnostics remain associated with inactive worker approval and remote method consumers. Parent [CI 46447855190](https://github.com/ginmp8/pandacode-extended/actions/runs/46447855190) was still in progress at review. Native compiler unavailable locally; new native regressions and exact-head CI are pending. No lint suppression, artificial consumers, test weakening or release changes.
- Remaining: integrate remote registry with authorization/trust checks, worker approval/revocation lifecycle with Council guards, provider/queue consumers, storage v45 including scheduler runtime and upgrade-safety projections, source drift documentation and release identity only after parity, full acceptance and exact-head CI. Keep draft. No merge, approval, release or force push.

## Dispatcher reconciliation — 2026-11-30

- Parent: `f1bd745f96369501a806d7acec03ce87e00659af`; source #119: `ede44fc6af57878b53b71e1e54579746d0f1475b`; original destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`.
- Restore the source-derived `slash.resolve` and `terminal.list` handlers through the currently active typed dispatcher, including parser, method-name, lane and grant classifications. The upstream terminal exclusion predicate and slash reply contract are retained. Terminal listing requires a Full device grant and host Full-access switch; mirrored, unknown tagged and bot workspace terminals are excluded, the list is limited to 100 items and the JSON reply is bounded. Slash resolution requires Control; it refuses mirrored, bot and managed worker tasks. Discovery requires both the device Full grant and host Full-access switch, then uses the existing Extended library resolver and retains the team permission gate. Other allowed callers use only known metadata, never discovery. This is intentionally stricter than upstream discovery admission until the complete trust registry is reconciled. No other remote method is enabled.
- Regression coverage added for parser, lane, host gate and terminal exclusions; existing grant-table coverage remains. This wires actual consumers of `resolve_known`, `resolve_known_by` and `output_list`. Native compilation and executable tests were not run locally; the exact-HEAD CI must confirm the result. Remaining worker-approval lifecycle, provider enumeration, remote methods, schema v45 and functional parity are open. Do not treat this checkpoint as reconciliation completion.

## Connect command catalog and usage — 2026-11-30

- Parent: `8dea6cee7a1ab82ccdc725e74eeb4ccf8eebbd65`; source: `ede44fc6af57878b53b71e1e54579746d0f1475b`. Reconcile `slash.list` and `usage.get` from the upstream composer registry through the current active native dispatcher. Both are View methods; forcing command discovery requires Full device access and the host switch. Cached command listing uses the same permission context as slash resolution. Full discovery retains the Extended library catalog. Usage aggregates only source-defined token/cost totals and task-local links; a refresh requires Control. Installed-provider enumeration reads paths and remembered versions without spawning CLI version probes.
- Preserve source ledger aggregation test and add parser/lane regressions. Real production consumer restores `discover_installed`. Native build/tests still require CI. No other methods enabled.

## Worker request lifecycle — 2026-11-30

- Parent: `66d40482a341bf59a936efcc67be73e56ecd623a`; source #119: `ede44fc6af57878b53b71e1e54579746d0f1475b`. Activate the source worker-approval module and reconcile its native event, account-switch and settlement consumers. Preserve the existing Council/SuperAgent authority model: only an explicitly admitted child worker with native Full mode and no reviewer boundary may auto-answer. Unknown ancestry, reattached cloud runs, Ask/Plan and reviewer runs keep their existing human approval path. Automatic stops settle as PandaCode request failures, not model health failures; an owner/team stop wins. Old account requests are removed from the native pending set and bot gateway. Denial text is scoped to the current managed run and cannot be cleared by an older run's Drop. Existing source worker regression tests become reachable; add explicit permission-mode admission coverage.
- This integrates actual consumers for the remaining provider approval and account-switch diagnostics. It does not activate the unrelated source run-request lock wrappers, replace destination Council settlement, or claim native compilation. Native Rust/CI confirmation and remaining remote/storage/behavior parity are open.

## Mobile RPC compatibility — 2026-11-30

- Parent: `2e6f7bdab98c2a1623ebd88c124251104d42f3ad`. Exact-head CI 46454909455, mobile job 141975355152: 657 passed, one failed. The existing `capabilities.test.ts` host/client registry equality check identifies four restored host methods missing from the mobile core RPC list. Align only the production `mobile/src/connect/rpc.ts` list with the active host: `slash.list`, `slash.resolve`, `terminal.list`, `usage.get`. The source feature registrations and fallback permission gates remain unchanged. All 37 active host methods now match the core client list exactly in a direct extraction/equality check; the existing executable test is untouched. Full mobile and Rust CI still require exact-head validation.
- Storage-v45 isolated candidate rebased after worker integration: tree `4557fd6fdba26403db16f005f91b896b2697beb5`, six identical storage blobs preserved and 2,346 other entries unchanged. Do not reset; carry only the six storage changes over subsequent commits. Native migration and scheduler transition validation remain pending.


## Side-thread authority and schedule projection — 2026-11-30

- Parent: `c8b256c31ae73bc487c1b8d97423c417d51b1e14`; current read-only source #119: `90d76b4e4d93d0b91f1fe89774e07b2bf040b2fc`; original destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`. Source advanced one commit from `ede44fc6af57878b53b71e1e54579746d0f1475b`: the comparison contains two paths, upstream parity documentation (22 added lines) and a one-line Rust format-string repair in the schedule recovery projection. The documentation is an exact source blob; the projection is adapted in the isolated v45 tree only, rather than activating an incompatible migration on the branch.
- Code tree before this checkpoint: `68cd8620930f2687975657144a13442d283d7e89`. Restore the source's optional team and main-session inputs for desktop non-worktree side tasks: creation bypasses the default team and takes the existing fork permission rule. An admitted worker's side conversation inherits its parent lead's mode; the worker itself is unchanged. Retain all destination Council and SuperAgent guards and the existing worker revocation test. The preview dispatcher preserves its other Extended behavior and does not apply a default team when explicitly disabled. The exact source browser regression checks both side-task calls include team=false and main-session identity. A native regression independently checks Ask inheritance, retained worker Full mode, ordinary lead behavior, explicit mode without a main session, and missing-main rejection. No new command or remote permission is exposed.
- Reviewed path decisions and resulting blobs:
  - `docs/extended/upstream/parity-contract.md` — `8ab27e17a48f78e55d6eee2ce8d8ec3fa11e1641` (exact source).
  - `src-tauri/src/architect.rs` — `ee4170f9c0e555f7d4ffdd0f49c4e34558c4b165` (adapted to retain destination behavior).
  - `src-tauri/src/architect/tests.rs` — `4ff9f36ed4f454aadafe9b21bce458067c98bc0c` (adapted to retain destination behavior).
  - `src-tauri/src/lib.rs` — `5700c07dda9cc6b2e1c11ef38ff8b5813a560d86` (adapted to retain destination behavior).
  - `src/main.ts` — `7b432fa9aaf14eddea2e32c00c297535a42f9cb6` (adapted to retain destination behavior).
  - `src/preview.ts` — `dadf565fb00211a1cecac12b779e3add7027b858` (adapted to retain destination behavior).
  - `tests/btw.spec.ts` — `70045fbe34f56cd270bf3e87642ddd42e0ebd388` (exact source).
- Complete code-tree comparison: 7 changed paths, 2345 other entries unchanged by blob/type/mode. Against the actual Git merge base, 1494 source-changed paths, 1336 exact in this code tree and 158 divergent (includes intentional adaptations, not a feature-deficit count).
- Isolated storage candidate before this evidence update: `f94c4d96919abf8883f85ca62020b93c23c3a82a`, seven storage-only paths over the code tree; six previous blobs retained exactly, plus the updated upgrade-safety projection. The projection independently classifies the original snapshot as stock or legacy Extended, preserves recorded stock v37/v38 flags where appropriate, keeps unknown provenance fail-closed, and escapes the literal JSON braces in format!. No other stale mobile/remote/worker paths are restored from the older candidate. Candidate storage runtime and migration matrix still need native execution. Rebase these seven blobs over the evidence commit, never reset to the isolated tree.
- Exact parent CI [46458672575](https://github.com/ginmp8/pandacode-extended/actions/runs/46458672575): 13 successful jobs, six running at inspection, no reported failures at that instant. The last completed non-cancelled older CI [46449920388](https://github.com/ginmp8/pandacode-extended/actions/runs/46449920388) had six Clippy failures and 13 successful jobs. No new native Rust or Playwright execution is claimed for this batch. Candidate remains incomplete; outstanding remote/provider/queue integration, schema v45, release identity and full exact-head behavioral acceptance remain open. Keep draft; no merge, approval, release or force push.

## Scheduler provenance and v45 integration candidate — 2026-11-30

- Frozen source #119: `19e758c3ceda21849e0fb61108ec6304ef063fef`; original destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; merge base `dbd4e3f39685603bff21069439edf5e5201e021d`. The guarded published update `3825cf2cde0f31b313fbf5a2f4f0dd0e3f2b4494` incorporates the three paths from the source's latest commit exactly (agent-update opt-out during an in-flight automatic check, its browser regression and source parity documentation). Both original PR heads were re-read unchanged. The isolated Node 22.16 test of the exact check() fragment with mocked IPC passed 4/4 (opt-out, enabled, manual, stale manual revision); full browser execution is pending.
- Carry forward the seven reviewed storage-v45 blobs from `7a0e71ec7c0ea0233d2d3b680c477eb4fb5d7b2d` onto the latest published tree, together with the actual scheduler runtime. Three scheduler runtime paths exactly match the pinned source: `src-tauri/src/schedules.rs` (`062380d8882fc6aa122e5410003fd82e7b7f0294`), `schedules/firing.rs` (`f462a8318f9af1e1f36fb8e41189a2f432b045cd`), `schedules/tools.rs` (`6e4ed258c502861aea352fb805ec389b4e4b0022`). They restore atomic save/provenance and delivery-time team gates, cached queries and atomic retention/disable operations. Remote setting reads occur before the store lock. Existing scheduling enablement, bot exclusion, approval and same-project rules remain intact. No dormant remote method is enabled.
- `src-tauri/src/remote.rs`: `7aff609d8162a33186309adeca9705870e996c0c` -> `00662549ebd2a405f8ae0095d755de1d48f3520f`, two source-derived read-only setting helpers only, actual scheduler consumers; no dispatcher or grant change. `schedules/tests.rs`: `44dee909adb6b044b77a95fb92fb03740c9f3014` -> `2add0667fd8316244882165dee861bd53843a3ef`, retain all 17 destination test names, carry the 12 additional source cases (29 total), use the reconciled schema version and reconstruct stock v37 without Extended SuperAgent tables.
- Discovered an additional concurrency defect in the previously isolated migration: after another instance migrated the database while this opener waited on the write lock, the unconditional legacy-layout check could overwrite a current desktop schedule's local provenance. `storage.rs` now `c9a05838ce1ed6a41a645e89173e227857aab1ba` (prior candidate `76600f2b7e2815435adb0be3e49b65ccbfc6a95c`); guard the entire one-time provenance backfill with the version read inside the transaction being below 45. `storage/tests_migrations.rs` now `403039c5c03bd9c5de1bed5d19c43d3afe9722db` adds a direct stale-migration regression. A local Python SQLite reproduction with two connections reproduced the unguarded defect, confirmed the guarded case and checked stock v37/v38, legacy v44, current v45 and future v46 (7/7 isolated assertions); this is not native Store execution.
- Other reviewed storage candidate blobs retained: `storage/helpers.rs` `370196b5b8ef82f590836faffd262955295957e3`; `storage/schema_v38/repair_tests.rs` `236ff791a0df2d3864c2af6b236e3fcf001011e9`; `storage/schema_v38/tests.rs` `4988a585934d3a5d754ef2152717795e004338ec`; `storage/tests_upgrade_rollback.rs` `47aab6e1597da3728e7f3845ee40271dacac9744`; `storage/tests_upgrade_safety.rs` `2becdf775bb5d3bcd2ea96a21d660740f43f07d9`. Verified that the split storage module inventory retains all function and constant names from the previous active storage.rs; this is a structural check, not proof of behavioral parity. Full untruncated tree comparison of code candidate `86fba3c04e842c24886a5124cc3036ac13ea2f67` shows exactly 12 changed paths and 2,340 unchanged entries by blob/type/mode against `3825cf2c`.
- Native Cargo/rustc and local checkout are unavailable. Native compilation, storage migrations, recovery, rollback, scheduler integration, browser, security and exact-HEAD CI remain mandatory before final acceptance. The draft remains incomplete; remote method registry, provider/queue/worker parity, frontend and release identity remain open. Do not merge, approve, release, alter original refs or weaken checks.


## v45 native compile compatibility — 2026-11-30

- Parent: `877e468ea4cc47955e334fda046d6082a2777236`; source: `4d072d62fb5235369ece34419eaf0516e0a28129`; original destination: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`. Actual merge base: `dbd4e3f39685603bff21069439edf5e5201e021d`. Exact-parent CI 46472880399: 11 successful jobs, eight failures. Linux/macOS/Windows logs reproduce 16 missing-symbol errors and one Clippy unused re-export. Repair all reported symbols together, without activating the unrelated run-request lifecycle module.
- Scheduler uses the already active registry lock module; port source store guard and remote lock-order assertion. Restore the source bot table/index separation and optional index repair, while retaining destination collaboration and Council sidecars. Verified all 21 original bot table/index statements match the source split exactly. Shared-channel indexed queries retain the destination session ID projection and use real cached production statements. Restore the indexed requested-effort query with an ordinary-worker failover consumer, preserving the Council reviewer policy and existing routing validation; model-specific effort fitting and follow-up effort support remain separate parity work. Extend the existing failover regression to verify the persisted original effort. Remove only the unused tracker-index re-export (the storage benchmark module is not registered in this build; benchmark integration remains pending). Source documentation drift is additive and incorporated exactly.
- Static verification: ten targeted contract/preservation assertions, retained existing named tests, and source/destination SQL DDL equality. Native compilation and execution of migration, query-plan and failover regressions remain unverified; CI is required. No test gate, permissions, Council identity guard or source/destination ref changed. Keep draft; no release or merge.

- Local SQLite fixture executed the six affected production query texts against the corresponding source-derived indexes: all six plans used the intended index; an additional requested-effort fixture returned the last valid request for the correct worker despite null, malformed and unrelated records (7/7 isolated checks). Cargo and rustc are unavailable. Candidate code tree `852d894c1cdbda5e7863ada9e50f965e3f8e463f` has 11 reviewed path changes and 2,341 unchanged entries from its parent. Full tree inventory: 874 source-only, 60 destination-only, 331 identical concurrent changes and 290 divergent concurrent changes; 1,333 of 1,495 source-changed paths match exactly, 162 differ (including deliberate Extended adaptations). These are structural counts, not feature completion. Remaining: remote registry/trust, full provider/queue/model-effort contracts, storage benchmark wiring, version identity, and independent native acceptance.


## Updater admission and v37 upgrade sequence — 2026-11-30

- Parent: `43a0df9ff213aa8b543165271e7687694d268387` (tree `8da8abca2ba9cc7b8aa50922396ffaa652f5717e`); frozen source #119: `f47c98c0f3e3e897017b49f607a72af3b4bc15a4` (tree `3f3c2a184906d150c51ebb93aa1e7232db713cc5`); original destination #155: `ee1369aa1b9e0319685008a57cd431f7bcf2e1c2`; actual merge base `dbd4e3f39685603bff21069439edf5e5201e021d`. Source advanced one commit from `4d072d62fb5235369ece34419eaf0516e0a28129`, affecting four paths. The target controller and policy were exact matches to the prior source controller and current source policy, respectively. Import the source controller (`24d1fb2be141eb4d2e5084932adaeb9a22399f18`) and its new five-test regression (`2ff35bae17f43512e22fae521e3cb1c22618ca8a`), and exact source parity contract (`28a00ee4391ee9c9106c665565e7fc1966d77434`). Retain the existing release-checklist text and prepend only the source's verified additive section (result `57ed638f68009e65af3df33d797590af19de5687`). Automatic attempts no longer grant manual approval; after signing, admission is re-evaluated against mode, busy state and idle time. No signature, release identity or permissions change.
- Exact-parent CI [46490252799](https://github.com/ginmp8/pandacode-extended/actions/runs/46490252799), Linux job 142100827074: 4,015 Rust tests passed, one failed, 108 ignored. The sole failing test is `storage::tests_upgrade_safety::v37_0_3_151_upgrade_preserves_every_table_and_passes_integrity_checks`, reporting `sqlite_sequence gained rows`. The newly recreated SuperAgent schema defines sa_audit with AUTOINCREMENT; its two startup recovery INSERT SELECT statements initialize the counter to zero even when there are no matching tickets. An isolated SQLite reproduction confirmed preservation of an existing messages sequence, creation of exactly (sa_audit, 0), and zero audit rows. Correct the independent preservation oracle and complete fixture snapshot to require exactly that expected new counter when opening a pre-v39 schema without sa_audit; all existing rowid, value, count, table and column checks stay active. No production migration/recovery alteration, no ignored or removed assertion. Result fixture blob `430445408de8af02e3d263748a3e3a46fd73d851`.
- Local Node 22.16.0: five isolated tests against the transcribed source restart function with simulated signing, mode, activity and idle policy passed (Off, Notify, busy, input, explicit Off). These are fragment-level tests, not execution of the complete source regression file or a native installer. Native Cargo/rustc unavailable; exact candidate CI, full controller regression and complete migration execution remain pending.
- Starting non-truncated tree inventory: 875 source-only, 60 destination-only, 331 identical concurrent changes, 290 divergent concurrent changes, 848 unchanged. Of 1,496 source-changed paths, 1,332 match exactly and 164 differ, including adaptations. Nine direct candidates at entry include the new updater regression; the other eight require linked callers/security/UI checks. Five modified destination-only paths remain subject to preservation review. Remaining remote trust/registry, editor and worker UI, provider/queue, cache regressions, release identity and complete acceptance are open. Keep draft; no merge, approval, release, force push, or automation change.
