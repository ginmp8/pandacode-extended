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
