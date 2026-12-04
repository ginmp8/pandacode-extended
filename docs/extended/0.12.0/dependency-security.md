# Extended 0.12.0 — dependency and security tracking

## 2026-12-04 — Mobile cross-spawn security remediation

Exact parent `8e128d0f99f3d221bbe64264362690ab3e731fa4` failed the mobile npm audit ([push job](https://github.com/ginmp8/pandacode-extended/actions/runs/47435767629/job/145400394027), [PR job](https://github.com/ginmp8/pandacode-extended/actions/runs/47435778126/job/145400427138)) for [GHSA-w3gc-668g-rf8f](https://github.com/advisories/GHSA-w3gc-668g-rf8f) (high, CVE-2026-137197). Replace the existing 7.1.0 override and sole lock resolution with 7.1.2, which includes the 7.1.1 security fix and the Windows batch-file path compatibility fix ([maintainer release](https://github.com/moxystudio/node-cross-spawn/releases/tag/v7.1.2)). The tagged package manifest confirms unchanged dependencies and Node engine requirements. The tarball integrity is corroborated by two independent pinned lock records ([public-ledger](https://git.hackerspace-bremen.de/hackerspace-bremen-public/public-ledger/src/commit/95f4c02f7f09ff8104945dbd4cf323ff923f61b3/package-lock.json), [dependency update diff](https://git.versun.me/versun/rea/commit/df38a7b3d8a2000808c5745609b8dad8c2000639)); direct npm registry access failed, so tarball integrity verification through npm ci and fresh audit remain pending. All three consumers retain ^7.0.6 ranges. Four manifest/lock assertions failed on the parent and passed on the candidate; whole parsed manifest and lock comparison confirmed no unrelated changes. Update the existing mobile lock regression and add a basic installed-package spawn regression, not executed locally. No exploitability claim for the application, Settings change, app version change, or publication authority change.


## 2026-12-04 — Upstream 0.3.172 structural reconciliation closure

Preserve existing dependency hardening, including desktop DOMPurify 3.5.0 and rusqlite 0.41.1. The added upstream JSON-parse probe uses the functions feature only in dev dependencies at 0.41.1. Version-only lockfile changes preserve existing resolutions; full Cargo locked metadata and fresh npm audit on the final SHA remain pending. Parent npm and RustSec audit passed. No new dependency downgrade or security gate change.

## 2026-12-03 — DOMPurify 3.5.0 security follow-up

Exact parent `9a29817c395179a81433b5c9c67ef5d0f92f177b` fails both desktop npm audits ([push](https://github.com/ginmp8/pandacode-extended/actions/runs/47248402655/job/144757474326), [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/47248411739/job/144757505768)) for [GHSA-hrxw-jjj6-2g2j](https://github.com/advisories/GHSA-hrxw-jjj6-2g2j) (high, CVE-2026-144292). Raise the desktop manifest and lock resolution from 3.4.18 to 3.5.0, the patched version, using [npm registry metadata](https://registry.npmjs.org/dompurify/3.5.0). Retain the existing optional trusted-types entry, license, all unrelated resolutions and audit thresholds. The earlier advisory regression remains and a minimum-version regression for this advisory is added. Node 22.16.0 on a minimal manifest/lock projection of the observed dependency records passed one of two tests before and two of two after; full manifest and lock JSON comparison confirms targeted changes only. This is not a fresh npm install or runtime sanitizer test. Local Git/npm DNS resolution failed, so fresh audit, full release tests, application sanitizer compatibility and exact-candidate CI remain unverified. The upstream release documents behavioral changes; application exploitability has not been established. No Settings, application version (0.3.171), source baseline (`20a00a40a1ccb9a9de9806e709911d04f92cdddf`), release cycle (0.12.0 DRAFT) or publish authority changes.

## 2026-12-03 — Desktop DOMPurify dependency remediation

Both exact-parent desktop npm audits on `05b749fa798bdaa7ca5437d115d78018c50d2f2d` report [GHSA-qm7q-q8h9-jg8q](https://github.com/advisories/GHSA-qm7q-q8h9-jg8q) (moderate, CVE-2026-140391), affecting DOMPurify before 3.4.18: [push job](https://github.com/ginmp8/pandacode-extended/actions/runs/47203622840/job/144601696453) and [PR job](https://github.com/ginmp8/pandacode-extended/actions/runs/47203642734/job/144601767500). Raise the desktop range and lock resolution from 3.4.17 to 3.4.18 using [registry metadata](https://registry.npmjs.org/dompurify/3.4.18); retain optional trusted-types dependency, license, other lock records and audit threshold. Static manifest/lock checks against fetched parent and candidate produce two failing assertions before and none after; the new Node regression is included but the full suite, npm installation, audit and browser behavior are unverified locally (Git and npm DNS failures). This is a dependency remediation, not proof of an exploitable application path. Application 0.3.171, source baseline `20a00a40a1ccb9a9de9806e709911d04f92cdddf`, Settings and planned Extended 0.12.0 (DRAFT) remain unchanged. No publish.

## 2026-12-02 — Exact-SHA CI evidence for the 0.3.171 queue fix

The npm lockfile audit and Cargo.lock RustSec audit jobs passed on `2b66940bbda6c51a094a8868d6d9dd969854ab1b` in both [push CI 46886966917](https://github.com/ginmp8/pandacode-extended/actions/runs/46886966917) and [PR CI 46886988354](https://github.com/ginmp8/pandacode-extended/actions/runs/46886988354); the mobile dependency/Expo and relay checks also passed. This is exact-tested-revision evidence, not a claim of absence of vulnerabilities or live cloud runtime acceptance. No dependency changes or audit threshold changes in this evidence checkpoint.


## 2026-12-02 — Upstream 0.3.171 reconciliation closure

Application version-only changes in the desktop npm/Cargo manifests and lockfiles preserve the existing dependency resolutions and overrides. The earlier mobile Expo image-manipulator 58.0.16 addition remains integrated with Extended dependency pins. Parent npm and RustSec audits passed; the new candidate audits are pending. No new dependency security claim is made.

## 2026-12-02 — Upstream 0.3.170 reconciliation

Upstream 0.3.170 changes only application-version fields in npm and Cargo manifests/locks; existing dependency resolutions and hardening are retained. Parent npm and RustSec audits passed; new-SHA audits remain pending.


## 2026-12-01 — Cloudflare sandbox WebSocket remediation

The exact parent `ae8dd8d182bebf9f74cc337e2d594fc115d2169a` failed the [push npm audit](https://github.com/ginmp8/pandacode-extended/actions/runs/46754839317/job/143063699112) and [PR npm audit](https://github.com/ginmp8/pandacode-extended/actions/runs/46754854778/job/143027786258) on [GHSA-37g9-w4hg-h9qr](https://github.com/advisories/GHSA-37g9-w4hg-h9qr): the Cloudflare sandbox Wrangler/Miniflare chain resolves vulnerable ws 8.0.0–8.22.2, with three high-severity dependency findings. Root, website, mobile and relay audits each reported zero vulnerabilities. Scope the override to Miniflare's ws 8.23.1, already present in the source-exact relay lockfile and passing relay audit. Preserve Wrangler 4.156.0, Sandbox SDK 1.0.3, other dependencies, audit threshold, deployment authorization and application identity. The native sandbox installer embeds this manifest, so the pin applies to its fresh npm installation, not only CI. A local Node manifest regression failed on the parent and passed on the candidate (1/1); actual resolution, fresh audit and Cloudflare runtime remain unverified because Git/npm DNS failed. Source baseline 0.3.169 remains unchanged; Extended 0.12.0 remains DRAFT.

## 2026-12-01 — Mobile node-forge and Terser security remediation

The exact parent `4211fccb0acf5fce982bf576594d6b177a2fc2df` failed [push mobile audit](https://github.com/ginmp8/pandacode-extended/actions/runs/46744295256/job/142992754968) and [PR mobile audit](https://github.com/ginmp8/pandacode-extended/actions/runs/46744312052/job/142989888043) on two newly reported advisories: [GHSA-w73w-hhm4-q25p](https://github.com/advisories/GHSA-w73w-hhm4-q25p) (low) and [GHSA-6jpm-p5cq-9q44](https://github.com/advisories/GHSA-6jpm-p5cq-9q44) (moderate). The previous minimatch and ws advisories no longer appear in these audit logs. Update the existing node-forge override and lock entry to [1.4.4](https://registry.npmjs.org/node-forge/1.4.4) and the Terser lock entry to [5.51.3](https://registry.npmjs.org/terser/5.51.3). Registry metadata supplies the exact tarball and integrity values; declared dependencies, engines and supported consumer ranges are unchanged. Static checks find three parent pin mismatches and zero candidate mismatches, with exactly two lock records modified. A lockfile regression is added; full npm installation, audit, runtime tests and candidate CI remain unverified because local Git and npm DNS failed. No change to Expo, audit gates, application version 0.3.169, pinned source `947fd10332b8f5cb9271272aee5fc18e0425edc5`, Settings or release authority. Extended 0.12.0 remains DRAFT. This addresses dependency ranges, not evidence of exploitation.

## 2026-12-01 — Mobile minimatch and WebSocket security remediation

Exact parent `8fbc7311e4103d575ff3ae466b73a557f05a7908` failed [mobile npm audit](https://github.com/ginmp8/pandacode-extended/actions/runs/46734735626/job/142955576125) with nine reported affected dependency nodes (eight moderate, one high), involving [GHSA-c859-jr93-m5j4](https://github.com/advisories/GHSA-c859-jr93-m5j4), [GHSA-hqmv-qgp3-jx75](https://github.com/advisories/GHSA-hqmv-qgp3-jx75) and [GHSA-37g9-w4hg-h9qr](https://github.com/advisories/GHSA-37g9-w4hg-h9qr). Update all six minimatch records to [11.0.8](https://registry.npmjs.org/minimatch/11.0.8), and retain the two ws major lines with [7.5.14](https://registry.npmjs.org/ws/7.5.14) and [8.23.0](https://registry.npmjs.org/ws/8.23.0). Registry metadata supplies exact integrity values, unchanged dependencies, peer requirements and engines. No Expo downgrade, forced audit fix, global ws major override, audit gate or unrelated dependency change. Static manifest/lock comparison found nine pre-fix pin violations and zero candidate violations; exactly eight package records change. Existing regression expectations advance and a two-major ws lock regression is added. Package installation, runtime tests and candidate audit are unverified: local Git and npm registry DNS failed, and Cargo/GH CLI are unavailable. Source baseline `947fd10332b8f5cb9271272aee5fc18e0425edc5`, app 0.3.169, and planned Extended 0.12.0 DRAFT remain unchanged. This is remediation of reported dependency ranges, not proof of exploitation or completed runtime validation.

## 2026-12-01 — Current upstream HEAD reconciliation

No new upstream dependency resolutions are introduced by the 16-path follow-up. Existing minimatch 11.0.7 remediation and Extended dependency pins are retained. Exact-candidate audit and runtime checks remain unverified.

## 2026-12-01 — Frozen upstream 0.3.169 closure

Application identity advances to 0.3.169 without changing existing hardened npm/Cargo resolutions or the already imported direct SHA-1 dependency. Mobile minimatch 11.0.7 addresses the reported GHSA-cf2h-pxjq-68xw range; six lock records and existing regression assertions are aligned. Exact-candidate audit, npm ci, RustSec and runtime verification remain pending.

## 2026-12-01 — Mobile minimatch security checkpoint

Parent CI [46722413286](https://github.com/ginmp8/pandacode-extended/actions/runs/46722413286/job/142928027962) reported [GHSA-cf2h-pxjq-68xw](https://github.com/advisories/GHSA-cf2h-pxjq-68xw) in mobile minimatch 11.0.5. Pin 11.0.7 using [registry metadata](https://registry.npmjs.org/minimatch/11.0.7), preserving the brace-expansion and matcher overrides, dependencies, engines, and all other lock records. Six lock entries and both existing regression expectations are aligned; static JSON comparison passed. This is not a claim of exploitation or a successful audit of the new SHA; npm install, runtime tests and audit remain unverified locally. No audit gate or application identity change.

## 2026-12-01 — PandaOS native checkpoint

Add the upstream direct SHA-1 dependency for SSH known-host compatibility, retaining the existing locked 0.10.7 record and all Extended remediation pins. App version remains 0.3.168 until closure; locked compilation and candidate audit remain pending.

## 2026-12-01 — Standalone PandaOS relay checkpoint

The source-exact relay manifests introduce `ws` 8.23.1, `esbuild` 0.28.2 and `@types/ws` 8.18.2 with the upstream lock and integrity fields. Existing Extended audit thresholds and mobile hardening are unchanged. Relay typecheck, unit and self-host tests are added as an independent CI job; candidate dependency audits and runtime tests have not yet completed. The previous 0.3.168 parent push and PR CI completed successfully.

## 2026-12-01 — Mobile npm security remediation

Source `20e428f5151bd0617fa07d1fcf0fca0097ad8fb3` and app identity 0.3.168 remain unchanged. Parent `f18e8072b155ca8f372d8e2da650a9a78ce7a8ce` failed mobile npm audit in both [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46612753739/job/142521895018) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46612766839/job/142521940243). [GHSA-ghv9-86vm-4v8m](https://github.com/advisories/GHSA-ghv9-86vm-4v8m) is critical (Windows batch argument injection in cross-spawn 7.0.6); [GHSA-qxr8-q827-836c](https://github.com/advisories/GHSA-qxr8-q827-836c) is moderate (unbounded glob ignore-pattern processing). These are confirmed dependency findings, not confirmed exploitation in PandaCode. Pin cross-spawn 7.1.0 and glob 14.0.6; align glob's required minimatch to 11.0.5 and its nonrecursive-glob-match dependency to 1.1.0. Preserve the existing brace-expansion 5.0.12 override and all unrelated resolutions, including the vendor deepmerge patch. Exact [cross-spawn](https://registry.npmjs.org/cross-spawn/7.1.0), [glob](https://registry.npmjs.org/glob/14.0.6), [minimatch](https://registry.npmjs.org/minimatch/11.0.5) and [matcher](https://registry.npmjs.org/@isaacs%2Fnonrecursive-glob-match/1.1.0) registry metadata supplies tarball URLs, integrity and dependency ranges. All nine affected lock records are updated; no package paths added or removed. Static version checks reject the four previous package versions and accept the candidate; unrelated lock records are unchanged. The existing mobile security test retains its assertions with the new minimatch pin and adds a lock coverage regression. npm registry access from local execution timed out; Git DNS failed, so npm ci, mobile tests/typecheck/Expo and candidate audits remain unexecuted locally. No audit threshold, workflow, Settings, source baseline or application version change. Extended 0.12.0 remains DRAFT; candidate CI and native acceptance are pending.

## 2026-12-01 — Upstream 0.3.168 Colab reliability and update UI checkpoint

Application 0.3.168 updates the four npm/Cargo version-only files and the Tauri identity; existing dependency resolutions, overrides and X25519 remediation are retained. Upstream Colab authentication, TLS and cancellation hardening is inherited. No new dependency vulnerability remediation is claimed. Candidate npm and RustSec audits are pending.

## 2026-12-01 — Upstream 0.3.167 model routing checkpoint

Application identity advances to 0.3.167 only: the upstream npm and Cargo changes affect the application version fields, not dependency resolutions. Existing Extended overrides and X25519 remediation remain unchanged; candidate audits remain pending.

## 2026-11-29 — Colab deadline fixture reconciliation

The upstream test-only delta at `b83127129b9bd1da7380d6694352c45b0fbbf285` changes no dependency or security policy. The retained X25519 remediation remains unchanged; RustSec and npm audits passed on parent `c5660bf4a1ef2f1405a980163431053ac8ec732c`. Candidate audit is pending.

## 2026-11-29 — RustSec X25519 dependency remediation

Exact parent `92a3c6fda00a25b683904235868375806f30bb2a` [RustSec job](https://github.com/ginmp8/pandacode-extended/actions/runs/46286459767/job/141420094905) reports RUSTSEC-2026-0620 in curve25519-dalek 4.1.3. The [advisory](https://rustsec.org/advisories/RUSTSEC-2026-0620) limits the arithmetic flaw to AVX-512 Edwards/Ristretto operations and explicitly excludes X25519 x-only multiplication; this is a dependency finding, not proven exploitation of PandaConnect. Upgrade x25519-dalek 2.0.1 to 3.0.0, resolving curve25519-dalek to 5.1.0 and fiat-crypto to 0.3.0 using their registry metadata/checksums. The new getrandom feature provides OS randomness via StaticSecret::random(), avoiding incompatible rand_core versions while retaining default zeroization, static key serialization, contributory checking and the v1 HKDF transcript. An RFC 7748 key/derived-key regression is included; its expected values were independently computed with Python cryptography. Static lock reference validation passed; Cargo resolution, locked Rust compilation, native pairing and the regression itself have not run locally. Keep the audit gate unchanged and verify candidate CI before approval. No Settings, upstream baseline or app-version change; no distribution publication.


## 2026-11-29 — Upstream 0.3.165 source integration checkpoint

Application identity and registered upstream baseline are now 0.3.165, pinned to fork main `ceae561cff1e465fe2062c8691d7a38bbc7e2c8f`. The earlier 0.3.154 checkpoints below are historical. The Extended distribution remains 0.12.0 DRAFT; this is a source integration checkpoint, not release approval. The Extended dependency constraints remain; upstream notification dependencies are included. Full dependency audit, locked build and CI are pending.

## 2026-11-29 — Recovery regression and read-only price refresh

No dependency or lockfile changes. Prices uses the pinned upstream action revisions and the existing pinned upload action, with contents read, persisted checkout credentials disabled, no push/PR, and an unexpected-file guard. See [parity contract](../upstream/parity-contract.md).

## 2026-11-29 — Migration pragma guard and bot build repair

Frozen target `d88f561b1e5fa95e63ebedbad566973f80f7a3e7` (app 0.3.165); newer fork HEAD `db1d542ce799f1608b9affe9999b7b3ae5c59a9c` (app 0.3.165, 131-path delta) remains queued. Parent `5dd22641c00366b02c668f2f7150e25bb38f62fa` retains the registered 0.3.154 baseline and app manifests. Both parent CI runs [push 46240911195](https://github.com/ginmp8/pandacode-extended/actions/runs/46240911195) and [PR 46240917277](https://github.com/ginmp8/pandacode-extended/actions/runs/46240917277) failed seven of eleven jobs; Linux logs identify E0425 (missing `with_migration_pragmas`) and E0596 (mutable `busy_handler` receiver with the retained dependency). This candidate imports the upstream migration pragma guard and two original regression tests into the existing storage module, restores the steady cache and TEMP sidebar ranking trigger, and makes the bot fixture mutable. No schema, provenance migration, Settings, dependency, manifest, workflow or publication change. SQLite 3.46.1 supplementary success/rollback scenarios passed 2/2; Rust and release suite not executed locally (Cargo unavailable, Git DNS failure). Candidate CI must verify compilation and runtime; this is not full parity. Attachments tests match the source except the required mutable connection; the schedule suite contains all 474 source lines in order after the Extended schema test name adaptation, with additional Extended provenance and rollback coverage. These two paths are justified adaptations, not open gaps.


## 2026-11-28 — transcript fork provenance scan checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165; [Extended parent de295c83280d](https://github.com/ginmp8/pandacode-extended/commit/de295c83280d2b0ee139b018a1e8d8acbe218bec) retains the fully reconciled application baseline 0.3.154. Extended 0.12.0 remains DRAFT. Two unchanged-from-baseline destination files (architect/internal_turns.rs and conversation_fork.rs) are imported byte/mode-exact from the source. Forks use one SQLite snapshot and cached statements; legacy coordination recognition caches the team's cutoff, first user row and worker IDs only when an exact legacy prompt appears. Numeric cutoff handling preserves SQLite integer comparison semantics, including beyond 2^53; malformed UTF-8 text cutoffs are not decoded. The two upstream regression tests remain intact. No Settings, dependency, schema, publication workflow or release identity changes. The original fork permission/mode, project/worktree and transaction boundaries are retained. The complete candidate inventory has 2214 upstream paths, 2069 exact, 118 divergent, 27 missing and 58 destination-only paths; storage/schema v38, Connect rooms, Web/Tailscale and application-version alignment remain unresolved.

Supplementary local SQLite 3.46.1 differential checks passed 64 cases (63 old-query versus projected-cutoff comparisons plus missing-team check); this is not execution of the Rust code. Local Git DNS failed; Cargo and GH CLI are unavailable. The parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46142894629) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46142899642) each reported Linux Rust failure in stalled_error_bodies_hitting_deadline_preserve_status_without_retrying (4008 passed, 1 failed, 107 ignored), with other jobs pending at inspection. The repeated failure returns a generic timeout instead of HTTP 500; a 250 ms fixture setup budget is a plausible contributor, not a confirmed root cause. No timeout or assertion was weakened. Candidate Rust/build/native tests and CI remain unverified. Release follow-up [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119): open, draft=true at inspection. No full functional parity or release approval claimed.

## 2026-11-28 — upstream 0.3.165 release history checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165. [Extended parent 98290a11d981](https://github.com/ginmp8/pandacode-extended/commit/98290a11d981f1e04219dc2e5de8d3319f1e4ae2) retains application 0.3.154; Extended 0.12.0 remains DRAFT. This bounded history-only import copies the original 0.3.165 release note and release dates byte/mode-exact and advances the independent history pin to 210 original notes. All earlier note hashes match the source tree. The upstream note describes SQLite recovery fixes and historical upgrade/rollback fixtures; those runtime changes are not included in this checkpoint. No Settings, dependencies, application manifests, workflows or publication authority are changed. Storage/schema recovery, Connect rooms, Web/Tailscale and application-version alignment remain pending.

Exact parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46133223621) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46133229471) both concluded with all 11 jobs successful; the push retry resolved the prior failed job for this SHA, not proof of a permanent fix. Local Git DNS failed; Cargo and GH CLI are unavailable. All upstream note hashes and date coverage were checked against the complete source and destination trees; the full Node release tests, Rust and native acceptance were not executed locally. Candidate CI is not yet verified. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) remains open and draft at inspection. No full parity or distribution approval claimed.

## 2026-11-28 — Architect notes and profile recovery checkpoint

No dependencies or security overrides changed. Frozen [fork main d04ca5289c99](https://github.com/ginmp8/pandacode/commit/d04ca5289c995e0a152dd21241655cbcae431a37) declares application 0.3.164; [Extended parent 9b1c0ca0dda9](https://github.com/ginmp8/pandacode-extended/commit/9b1c0ca0dda93bc0490ed207e3ce1a1f60cacdfa) retains application 0.3.154. Extended 0.12.0 remains DRAFT. Two upstream paths (`src-tauri/src/architect/notes.rs` and `src-tauri/src/architect/profiles.rs`) are imported exactly; both destination paths matched the pinned 0.3.154 source baseline. Shared notes use cached SQL and avoid repeated side-table DDL while recreating missing tables. Profile seeding skips malformed or invalid historic snapshots and selects the latest valid setup without overwriting an existing library. The two original Rust regression tests are retained. No dependency, Settings, release workflow or publication authority changes. The broader v38 storage migration, Connect rooms, Web/Tailscale and application-version alignment remain pending.

Supplementary local SQLite 3.46.1 checks on the source SQL passed (2/2: malformed profile query and side-table create/recreate). These are not Rust or native integration tests. Git DNS failed; Cargo and GH CLI are unavailable. Exact parent [CI 46128824159](https://github.com/ginmp8/pandacode-extended/actions/runs/46128824159) passed 11/11 jobs; [CI 46128828225](https://github.com/ginmp8/pandacode-extended/actions/runs/46128828225) had one Rust test failure in Colab stalled error bodies, nine successful jobs and one pending at initial inspection. Linux test output: 4006 passed, 1 failed, 107 ignored. A same-job retry was rejected because the workflow was still running. Candidate Rust, full Node, native Settings and new-SHA CI are unverified. Release follow-up [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119): open, draft=true at inspection. No full parity or release approval claimed.

## 2026-11-28 — queue-hold event sequencing checkpoint

This checkpoint changes no dependencies, lockfiles, security overrides or publication permissions. Exact parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46101011531) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46101016961) both passed all 11 jobs. Local Git DNS failed; Cargo and GH CLI are unavailable. Candidate Rust, Node, Playwright and native behavior are not executed; new-SHA CI is not yet available. The candidate has 2213 source paths, 2244 destination paths, 2066 exact, 120 divergent, 27 missing and 58 Extended-only paths. Storage/schema, Connect rooms, Web/Tailscale and application-version alignment remain pending; no full parity or release approval claimed.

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

No dependency, lockfile or override change in this checkpoint. Parent npm and RustSec audit jobs passed; this does not prove the new candidate's audits. [fork main `ea1fe3ad1d08`](https://github.com/ginmp8/pandacode/commit/ea1fe3ad1d0852e93a94efe992fc067236420321).

## 2026-11-26 — updater signature version-binding checkpoint

Frozen [fork main `bea3df855ba5`](https://github.com/ginmp8/pandacode/commit/bea3df855ba5add4531c0e7362a683436ab72c65) declares app 0.3.158. This independent checkpoint reconciles six release-script and test paths: four source-exact, two adapted, all 12 upstream hunks verified by forward reconstruction and inverse application. Linux AppImage re-signing binds the inherited app version; the publish verifier checks the cryptographically verified trusted comment for exactly one matching version token. Signed install notes no longer promise local macOS signing. Existing Extended manifest URLs continue to use the separate validated distribution tag, and the regression test for this distinction is retained. No workflow, manifest, dependency, Settings or publication permission changes are included. The last fully imported app/source baseline remains 0.3.154; Extended 0.12.0 remains DRAFT.

Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45920361478) 11/11 successful and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45920368430) 10/11 successful, one macOS x86_64 Clippy job in progress at inspection, on `e7d4350b572f46b2dd494cf8a9d85792d37f90a4`. Five isolated Node assertions exercised a transcription of the version-comment parser (matching, missing, wrong, duplicate and missing trusted comment); they did not exercise cryptographic verification or the candidate test suite. Local Git and archive DNS failed; Cargo is unavailable. Candidate CI, native Settings acceptance, and full parity remain unverified. Storage/schema compatibility, remaining source paths and synchronized app metadata/history are still pending. Structural inventory: 2,192 source paths; 2,225 target paths; 2,051 identical, 116 divergent shared, 25 missing, 58 target-only. The remaining source delta comprises 56 exact-copy paths and 14 unreviewed concurrent paths, excluding the independently reconciled provider and release-script adaptations.

## 2026-11-26 — OpenCode discovery and Windows launcher checkpoint

No manifests or lockfiles changed. The source uses the existing reqwest, rustls, Tokio, base64 and UUID dependencies; compile compatibility and candidate audit outcomes remain unverified. The source discovery uses a bounded private loopback server, no HTTP redirects/proxy, per-call credentials and non-loopback URL rejection. No new vulnerability remediation is claimed.

Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45914264518) 11/11 successful; [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45914271530) 10/11 successful, macOS x86_64 Clippy pending at inspection. Both refer to `bef7b7d3149fa3c92cc0ed250aacf10fd937fef5`. No local Rust compilation or runtime test was possible: Git DNS failed and Cargo is unavailable. New-SHA CI and native Settings acceptance are unverified.

## 2026-11-26 — Colab transport correction checkpoint

The Colab correction retains the Extended manifest and lockfile (reqwest 0.13.5, rustls 0.23.46, Tokio 1.53.3). The source code distinguishes unclean connection EOF from real handshake, certificate, protocol and fatal-alert errors; the trusted root helper is test-only. No new vulnerability remediation is claimed. Parent CI [push](https://github.com/ginmp8/pandacode-extended/actions/runs/45895785582) and [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/45895797103) passed both npm and RustSec jobs; candidate audits and runtime tests remain unverified.

## 2026-11-26 — upstream 0.3.154 reconciliation

Source: [fork main `e6de802e705d`](https://github.com/ginmp8/pandacode/commit/e6de802e705d53a5ff196266f775a4738dd5d701) (tree `52d7475bca059cb6adf699a3df14c2e7209a9438`); Extended parent: [`e15874afdc58`](https://github.com/ginmp8/pandacode-extended/commit/e15874afdc587833c943490a4c2c747703fb1808). The planned Extended distribution remains **0.12.0 DRAFT**, independent of the inherited application version.

Two source commits change 21 paths: nine source-exact and twelve reconciled. Complete candidate inventory: 2,167 upstream paths, 2,225 Extended paths, 2,082 exact shared, 85 divergent shared, 58 Extended-only, zero missing and zero mode/type mismatches. All 199 original upstream version-note blobs match; all six inherited version fields are 0.3.154. Inherited changes prevent automatic bot queue holds, convert dismissed usage-limit holds to resumable reset holds without automatic sends, prioritize limit continuations before queue drains, and reconcile stale browser stream indicators and background queues after reconnect. Release CLIs resolve real paths for symlinked invocations; preflight SBOM download is best effort while asset verification remains in place. The remote tag guard uses the Extended resolved release tag rather than the inherited app version; manual-only publish authority is unchanged. Existing dependency pins and Extended controls are retained. The existing Extended headless queue-claim regression and new upstream regression tests are retained. Full native On/Off, older semantic divergences and external integrations remain unverified.

Parent CI: [push](https://github.com/ginmp8/pandacode-extended/actions/runs/45807404080) 11/11 successful; [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/45807420820) 9/11 successful, two macOS Clippy jobs pending at inspection. No new candidate CI or local test execution is claimed; Git DNS failed and Cargo was unavailable. No release or publishing approval is implied.

## 2026-11-26 — upstream 0.3.153 reconciliation

Source: [fork main `677c82c482fc`](https://github.com/ginmp8/pandacode/commit/677c82c482fc8c886830c836bc2bfef4c982745f) (tree `5179839c2fd087cf485783f49ca97e28f37a0269`); Extended parent: [`9305d19535d2`](https://github.com/ginmp8/pandacode-extended/commit/9305d19535d222b311bd95bc018b4989de0acda0). The planned Extended distribution remains **0.12.0 DRAFT**, independently of the inherited application version.

All four source commits and 20 changed paths are represented: 11 source-exact and nine reconciled. Complete candidate trees contain 2,166 upstream and 2,224 Extended paths: 2,081 exact shared, 85 divergent shared, 58 Extended-only, no missing paths or mode/type differences. All 198 historical upstream release-note blobs match. All six inherited version fields are 0.3.153. Inherited changes include host queue holds across desktop, headless, bots and browser reconnect, coalesced drain wakeups and stale-snapshot protection, Colab assignment recovery after dropped responses, sanitized cloud transport diagnostics, and stricter artifact-only release preflight/signing checks.

The four adapted app manifests/lockfiles change only inherited version metadata, preserving Extended dependency remediations (including cookie 0.18.3 and url 2.5.9). The native gateway and main UI preserve Extended delivery notifications; the headless regression is adapted to the claim/hold helpers. Release preflight retains hardened action pins, resolved release identity and manual-only publishing. All existing Extended-only paths remain; native Settings On/Off and all 85 shared divergences still require functional acceptance.

Parent CI: [push](https://github.com/ginmp8/pandacode-extended/actions/runs/45788266158) and [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/45788279069), 22/22 jobs successful on the exact parent SHA. The new candidate has no executed CI yet; local Git DNS failed and Cargo is unavailable. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) was open and draft at inspection. No distribution approval is implied.

No dependency-version rollback or unrelated upgrade is introduced. Re-run npm and RustSec audits for the candidate; transport diagnostics must not disclose credentials or response bodies.

## 2026-11-26 — verified CI for the upstream 0.3.151 code checkpoint

For [Extended code `40647c544c85`](https://github.com/ginmp8/pandacode-extended/commit/40647c544c85836d151e9e25f12f2f71737430ed) and frozen [fork main `52702085784e`](https://github.com/ginmp8/pandacode/commit/52702085784ee5a4d78ef3817f433935ba29d1a8), both [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45752654751) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/45752661101) completed successfully: **11/11 jobs each, 22/22 total**, with every returned job bound to that exact Extended SHA. Checks include Linux Rust tests, five Clippy targets, TypeScript/unit/website, Expo/mobile, npm and RustSec audits, and macOS ONNX parity. The prior intermittent crash-guard failure did not fail either current Linux job; its root cause remains unproven.

The complete nontruncated trees still contain 2,163 upstream paths, 2,079 source-identical paths, 84 shared divergences and 58 Extended-only paths, with zero missing paths or mode/type mismatches. All 196 original version-note blobs match; all six inherited version fields are 0.3.151. Extended retains cookie 0.18.3, url 2.5.9 and form_urlencoded 1.2.3. Both RustSec jobs passed. Local Git access still fails DNS and Cargo is unavailable; local/native tests were not run. Shared-divergence semantic review and native Settings On/Off, Connect, MCP, bots, cloud, VM and credential acceptance remain outstanding. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) was open and draft at inspection. Extended 0.12.0 remains DRAFT; this receipt applies to the code checkpoint only, not the subsequent documentation-only commit or distribution approval.

## 2026-11-26 — upstream 0.3.151 reconciliation candidate

Frozen [fork main](https://github.com/ginmp8/pandacode/commit/52702085784ee5a4d78ef3817f433935ba29d1a8) (tree `4cd3c34798b2f223037b19683be00daf92348dd4`) advances two commits from the previous source pin. The [Extended parent](https://github.com/ginmp8/pandacode-extended/commit/189987ad68fbf5913a814ecce11a750c8b523b6d) remains the single destination parent. All 18 upstream-changed paths are included: seven byte/mode-exact paths and 11 reconciled shared paths. The complete candidate inventory contains 2,163 source paths, 2,221 Extended paths, 2,079 exact shared paths, 84 shared divergences and 58 Extended-only paths, with zero missing paths or mode/type mismatches. All 196 original upstream version-note blobs and the release-dates blob match the source. The six inherited version fields are 0.3.151. Extended 0.12.0 remains DRAFT, not approved for distribution.

The four overlapping npm/Cargo version manifests and locks retain all existing Extended changes except the inherited version field updates. Cargo.lock retains cookie 0.18.3, url 2.5.9 and form_urlencoded 1.2.3. Parent RustSec passes in both runs; no security check was disabled. Candidate audit must be independently verified at its own SHA.

The exact parent [CI run 45746847862](https://github.com/ginmp8/pandacode-extended/actions/runs/45746847862) and [CI run 45746839556](https://github.com/ginmp8/pandacode-extended/actions/runs/45746839556) showed 19 successful jobs, one failed Linux Rust job and two pending macOS Clippy jobs when inspected. Both RustSec jobs passed, confirming the parent lockfile remediation. The failed [Linux job](https://github.com/ginmp8/pandacode-extended/actions/runs/45746847862/job/139664904025) reports `crash_guard::link::tests::a_line_after_exit_finds_the_guard_gone_quietly`: expected NoGuard, observed Delivered; 3,930 passed, one failed and 106 ignored. The other Linux job passed. The cause of this intermittent result is not established; do not weaken the test. Candidate CI and native queue/Settings/Connect/MCP/cloud/VM/credential acceptance remain unverified. Local checkout failed DNS; Cargo is unavailable. The headless guard-position assertions were checked statically and the full release-note identities checked by Git tree; the Rust and Node suites were not run locally.

## 2026-11-26 — RustSec remediation candidate for the 0.3.150 integration

The frozen fork remains [c814e86607b8](https://github.com/ginmp8/pandacode/commit/c814e86607b880ea276927d25f67bb45a46560ed), app 0.3.150; Extended remains 0.12.0 DRAFT. At [Extended af1624ba0b04](https://github.com/ginmp8/pandacode-extended/commit/af1624ba0b0477f55537208229dd40874ab9cd05), [CI run 45739734101](https://github.com/ginmp8/pandacode-extended/actions/runs/45739734101) passed 10/11 jobs; RustSec failed on [RUSTSEC-2026-0594](https://rustsec.org/advisories/RUSTSEC-2026-0594) (cookie 0.18.2) and [RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592) (url 2.5.8). The scoped lockfile candidate selects cookie 0.18.3 and url 2.5.9, plus form_urlencoded 1.2.3 required by url 2.5.9. Versions and checksums were obtained from the public crates.io index; dependency and feature requirements were compared, including Tauri 2.12.5's tagged manifest. Existing percent-encoding 2.3.2 satisfies the new minimum. No audit suppression, app version bump, feature removal or unrelated dependency change is introduced. Local Cargo resolution and execution are unavailable (Cargo absent, GitHub and registry DNS failure); fresh exact-SHA locked builds, tests and RustSec audit must establish the result. Native Settings On/Off and external integrations remain unverified.

## 2026-11-25 — source 0.3.150 reconciliation candidate

All six application-version fields agree with the frozen fork (0.3.150). The candidate Cargo manifest retains Tokio 1.53.3, Rusqlite 0.41.1, Rustls 0.23.46, ZIP exactly 9.5.1 and rustls-tls updater configuration. Dependency manifests and lockfiles remain customized. Resolver consistency, npm and RustSec scans have not been run on this candidate. The upstream 0.3.150 release's audit statements are historical upstream evidence, not an Extended audit result.

Extended 0.12.0 remains DRAFT. See [candidate inventory](README.md) and [source parity contract](../upstream/parity-contract.md).


## 2026-11-14 — upstream app 0.3.126 without Extended dependency rollback

Source [`6c91efdb4d5f`](https://github.com/ginmp8/pandacode/commit/6c91efdb4d5ff317c2e7597fcb717e0814939349) declares application **0.3.126**. The candidate synchronizes root `package.json`, both root/version entries in `package-lock.json`, the app package in `src-tauri/Cargo.lock`, `src-tauri/Cargo.toml`, and `src-tauri/tauri.conf.json`; the last is source-exact. Existing Extended dependency overrides, remediated package versions and lockfile fixes remain. The 0.3.126 upstream manifest delta is a version-only update in these files, not a dependency downgrade.

Static source/destination paths, modes and blobs were checked for the frozen candidate. No new-SHA Node, Rust, Clippy, npm audit or RustSec result exists at documentation authoring. The previous destination [`7206c0592f65`](https://github.com/ginmp8/pandacode-extended/commit/7206c0592f652af3aea01848ea85c44906f0264d) passed [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43597837416) (11/11), but this does not validate the new integration or justify approving **Extended 0.12.0 DRAFT**.

## 2026-11-14 — source VM frame fix without dependency rollback

[upstream `da1ecb5fc452`](https://github.com/ginmp8/pandacode/commit/da1ecb5fc452bc8df313b4485da93d4d573e1e4d) changes RFB Rust implementation/tests and an agent reference only. Source and Extended application metadata still declare **0.3.125** in npm, the root npm lock metadata, Tauri config, Cargo manifest and the application entry in Cargo.lock. No dependency manifest or lockfile is imported in this checkpoint: Extended's existing remediations, overrides and compatible lockfile remain in place. The baseline [Extended `20795fc15cf4`](https://github.com/ginmp8/pandacode-extended/commit/20795fc15cf4cfd41aaf77a06c65be88757e939d) passed 22/22 CI jobs, including audits, but **no audits or Rust tests for the new candidate SHA have been executed yet**. The documentation version remains **0.12.0 DRAFT**.

## 2026-11-14 — verified CI for the Cargo.lock reconciliation

The frozen [source 6c42278ff598](https://github.com/ginmp8/pandacode/commit/6c42278ff5981e50c9dc494986b4380123d4686d) still declares application **0.3.125**. For [Extended 7d6897e87c3e](https://github.com/ginmp8/pandacode-extended/commit/7d6897e87c3e8a88c1ebb323783cb75a7071f65b), both [push CI #43568928848](https://github.com/ginmp8/pandacode-extended/actions/runs/43568928848) and [PR CI #43568932573](https://github.com/ginmp8/pandacode-extended/actions/runs/43568932573) finished **success (11/11 jobs each; 22/22 total)**. The jobs include Linux Rust check/tests, five Rust Clippy platform targets, macOS ONNX parity, TypeScript/unit/website checks, mobile/Expo, npm dependency audit and Cargo/RustSec audit. This replaces the *pending* status recorded when that SHA was first published; historical notes below remain as a record of what was known then. A fresh full-tree comparison of these same SHAs found **2,051 source blobs**, **2,109 Extended blobs**, **1,970 identical shared paths**, **81 customized shared paths**, **58 Extended-only paths**, **zero missing source paths** and **zero type/mode mismatches**. These results establish tracked-file coverage and passing CI, **not** functional parity of the 81 differences or native Settings On/Off and external Connect/MCP/bots/cloud/VM/credential workflows. Extended **0.12.0 remains DRAFT**, not an approved or distributed release.

The corrected Cargo.lock passed the exact-SHA Rust build/test and RustSec jobs. npm audits also passed. This is bounded CI evidence, not proof of absence of all vulnerabilities or a new remediation beyond the prior lockfile commit.


## 2026-11-14 — Cargo.lock consistency repair (validation pending)

The frozen fork [`6c42278ff598`](https://github.com/ginmp8/pandacode/commit/6c42278ff5981e50c9dc494986b4380123d4686d) still declares app **0.3.125**. The previous Extended [`c18ffde`](https://github.com/ginmp8/pandacode-extended/commit/c18ffdebe2ecbaf2b2b4d0741963087be006090c) failed both [push CI #43565065522](https://github.com/ginmp8/pandacode-extended/actions/runs/43565065522) and [PR CI #43565071057](https://github.com/ginmp8/pandacode-extended/actions/runs/43565071057) (**4/11 passed, 7/11 failed per run**): Rust `cargo --locked` rejected an outdated `src-tauri/Cargo.lock`; npm, website/TypeScript, Expo and RustSec audit jobs passed. The Linux diagnostic executed Cargo metadata without `--locked` and produced a lockfile diff. This candidate applies the exact generated Git blob `b9922223a60fc1da5628307009569758f20fb1a3` for `Cargo.lock`, with **zopfli 0.8.4 added**, four unneeded package records removed and no existing package-version replacements. The new commit requires fresh exact-SHA CI; Rust builds and native Settings On/Off, Connect/MCP/bots/cloud/VM/credential validation are not yet established. **Extended 0.12.0 remains DRAFT; no release is authorized.**

The authoritative Linux `cargo metadata --format-version 1 --manifest-path src-tauri/Cargo.toml` repair was captured from the failed CI job, not generated in this sandbox. It reconciles dependency selectors after `tauri-plugin-updater 2.14.1` while retaining Extended hardening. The old lock blob was `9724248cac0ce2ab26a7ece9d3f64fc032221ad4`; the corrected blob matches the runner's generated Git diff hash. No fresh vulnerability scan for the corrected commit has yet completed.

## 2026-11-14 — Tauri updater certificate trust and hardened lock reconciliation

Frozen [source `6c42278ff598`](https://github.com/ginmp8/pandacode/commit/6c42278ff5981e50c9dc494986b4380123d4686d) declares application **0.3.125**, with **five upstream commits** after the earlier `9739736d` source. The candidate incorporates **62 changed upstream paths** (47 source-exact modifications, three source-exact additions, 12 semantically reconciled shared paths), including Cursor CLI/ACP, Antigravity HTTP MCP fallback, OS-certificate-aware Tauri updater 2.14.1, related code, tests and original source release notes. Candidate tree verification found **2,051/2,051 upstream paths present** among **2,109 Extended tracked files**, 1,970 source-identical shared, 81 customized shared and 58 Extended-only paths; no mode/type mismatches. This is **static coverage**, not completed On/Off or native functional acceptance. The [previous Extended `5530431964e1`](https://github.com/ginmp8/pandacode-extended/commit/5530431964e114b90c4464450fde63bf4682544b) previously passed [Push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43544433263) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43544441354) (11/11 jobs each); **this new candidate has no CI result yet**. No release has been approved; planned Extended **0.12.0 remains DRAFT**.

The source updates `@tauri-apps/plugin-updater` to **2.14.1** and `tauri-plugin-updater` to **2.14.1** (OS certificate store via reqwest 0.13; Rust 1.90 required). Extended keeps updater default features disabled with explicit `rustls-tls`, preserves SQLite `rusqlite 0.41.1`/`libsqlite3-sys 0.39.1`, `rustls 0.23.46`, Tokio 1.53.3 and prior TLS and website remediations; direct ZIP pin advances **9.0.5 → 9.5.1** for dependency compatibility. Rust lock graph was checked for missing references and unreferenced packages, but **`cargo check --locked`, Clippy, native signed update testing, npm install/build/audits and security scans have not run for the candidate SHA**.

## 2026-11-13 — verified website Astro correction CI

For code [`19ec683`](https://github.com/ginmp8/pandacode-extended/commit/19ec683abce68d9951d5fca660c852494d435b5e), [Push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43507810199) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43507821448) both finished **success (11/11 jobs each)**. The recorded workflow steps `npm ci --prefix website`, `npm run site:build`, and `Audit website npm dependencies` all passed. The Extended website retains Astro **7.4.7** (instead of source Astro 7.3.3), while preserving existing hardened dependencies. This closes the previously failing website audit for this exact code SHA; it does **not** establish that every dependency is risk-free, that external services were tested, or that the subsequent documentation commit's CI has passed. Extended 0.12.0 remains a DRAFT.


## 2026-11-13 — verified website Astro audit failure and patch candidate

At [Extended `ea9dda3`](https://github.com/ginmp8/pandacode-extended/commit/ea9dda3db12bd04bf27712b11ced084f99fb9b1c), both [push CI #43498814241](https://github.com/ginmp8/pandacode-extended/actions/runs/43498814241) and [PR CI #43498824064](https://github.com/ginmp8/pandacode-extended/actions/runs/43498824064) failed **Dependency audit (npm lockfiles)** on website Astro 7.3.3. The audit reported [GHSA-mh32-jxcr-mh9f](https://github.com/advisories/GHSA-mh32-jxcr-mh9f) (dynamic tag XSS, patched in Astro 7.4.5) and [GHSA-r3h5-4585-7x3w](https://github.com/advisories/GHSA-r3h5-4585-7x3w) (image endpoint path checking, patched in Astro 7.4.7). Root and relay npm audit steps had no findings in those jobs. This is a concrete dependency issue, not a reason to disable website functionality.

The candidate [`7ccbb7c`](https://github.com/ginmp8/pandacode-extended/commit/7ccbb7c45ba039b3a86d224bb47d3eb8038e28a9) updates `website/package.json` to `astro ^7.4.7` and regenerates the website dependency graph using resolved npm URLs and SHA-512 integrity values from an existing [7.4.7 lock snapshot](https://github.com/conversejs/converse.js/blob/0c6ca4e65686d34d3fe455357e726aeb44f9b28c/docs/package-lock.json). The graph has 282 package entries with no unresolved nonoptional edges and preserves the Extended Sharp **0.35.5** remediation. The app release metadata remains **0.3.125**, planned Extended **0.12.0 DRAFT**. Local npm registry DNS failed with `EAI_AGAIN`; the candidate must still pass `npm ci`, website build and fresh exact-SHA npm audit in CI before claiming remediation verified.

## 2026-11-13 — upstream 0.3.125 reconciliation

Frozen upstream [`9739736d134ba29c6a07d92eca5745c3c4e5999b`](https://github.com/ginmp8/pandacode/commit/9739736d134ba29c6a07d92eca5745c3c4e5999b), tree `275bef5585e153bee54345166f9fafadea2c281e`, application **0.3.125**. Three upstream commits since `fd5942ec358a` changed **15 paths** (11 source-exact and four Extended-aware version/lockfile adaptations; zero deletions). Candidate inventory: **2,048 source / 2,106 Extended files; 1,968 exact shared / 80 customized shared / 58 Extended-only; zero missing source paths or mode/type differences**. Planned Extended **0.12.0 remains DRAFT**. This records a candidate, not exact-new-SHA CI success or native Settings acceptance.

Native app version metadata is aligned to 0.3.125 in npm/Cargo/Tauri. Preserve Extended-only `dompurify ^3.4.17`, `katex ^0.18.2`, `vite ^7.3.7`, Cargo `tokio 1.53.3`, `rusqlite 0.41.1`, `rustls 0.23.46`, `zip 9.0.5`, and updater feature overrides; no dependency rollback or unrelated package refresh was performed. New-SHA npm and RustSec audits are pending CI; never infer zero vulnerabilities from a version-only change.

## 2026-11-13 — completed 0.3.124 integration CI verification

For [Extended `cd182962990966bea002798c25b2218a1df78956`](https://github.com/ginmp8/pandacode-extended/commit/cd182962990966bea002798c25b2218a1df78956), [Push CI #43413789980](https://github.com/ginmp8/pandacode-extended/actions/runs/43413789980) and [PR CI #43413799925](https://github.com/ginmp8/pandacode-extended/actions/runs/43413799925) completed successfully (**11/11 jobs each**), including the named npm lockfile dependency-audit and Cargo RustSec audit jobs. The inherited application version remains 0.3.124, with Extended remediations retained in the divergent manifests and locks. This records CI evidence, not a new remediation or proof that every dependency risk is absent. No upstream source change occurred after [fork `fd5942ec358ac3cad0721524284e41904a99218e`](https://github.com/ginmp8/pandacode/commit/fd5942ec358ac3cad0721524284e41904a99218e); planned Extended 0.12.0 remains DRAFT.

## 2026-11-13 — 0.3.124 package alignment without hardening rollback

Source [fd5942ec358a](https://github.com/ginmp8/pandacode/commit/fd5942ec358ac3cad0721524284e41904a99218e), tree 675c46eeb3768952b6ca6a296184ec7cad5921ef, app **0.3.124** (six commits after preceding pin), changes 11 upstream paths: seven exact source blobs and four version/lockfile adaptations preserving Extended dependency remediation. Full inventories: 2,047 source files, 2,105 Extended, 1,967 exact shared, 80 divergent shared pending semantic audit, 58 Extended-only, zero missing or mode/type differences. Planned Extended **0.12.0 DRAFT** unchanged.

The source delta changes only version fields in npm/Cargo/Tauri manifests and locks. Extended preserves npm remediations (dompurify 3.4.17, katex 0.18.2, vite 7.3.7 and their resolved locks) and Rust controls (tokio 1.53.3, rusqlite 0.41.1, rustls 0.23.46, zip 9.0.5, updater TLS configuration and resolved lock adjustments). No new vulnerability remediation is claimed. Prior destination f7076cd6b0ae passed [Push CI 11/11](https://github.com/ginmp8/pandacode-extended/actions/runs/43390834157) and [PR CI 11/11](https://github.com/ginmp8/pandacode-extended/actions/runs/43390844083). New SHA CI must be checked after publication. Local Rust/Node/Expo tests not run (no checkout, no Cargo, GitHub DNS unavailable). Native Settings On/Off and external integrations unverified.

## 2026-11-13 — dependency and CI status following upstream repair

Source [`3026a7af132c`](https://github.com/ginmp8/pandacode/commit/3026a7af132c5b7684be414040a2d4f7158f80e4), tree `e50b17094d98c5631a819b67dd36d49929615546`, has **one additional upstream commit after the 0.3.123 release commit**, without an application-version change. Four existing source-exact paths were updated byte-for-byte: `docs/crash-recovery.md`, `releases/0.3.123.md`, `src-tauri/src/crash_guard/files.rs`, and `tests/crash-recovery.test.mjs`. Full nontruncated inventories: **2,046 upstream / 2,104 Extended tracked files**, **1,966 exact shared / 80 previously customized shared / 58 Extended-only**, **zero missing upstream paths or mode/type mismatches**. No Extended controls, dependency manifests, or app-version fields were changed; **Extended 0.12.0 remains a DRAFT**, separate from inherited app **0.3.123**.

There are **no changed npm/Cargo manifests or lockfiles** in this source delta and no newly claimed vulnerability remediation. The previous destination CI completed npm and RustSec audit jobs successfully in both runs, but full CI failed Node tests and Windows Clippy. The upstream fix narrows the compile-time Unix constant and strengthens test determinism without relaxing existing privacy/auth/approval controls.

The preceding destination commit `d3858b2e4462ce5a26d4b71d57e0b1590289c53e` failed both [Push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43369851585) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43369858494): two timezone-sensitive Node crash-notice assertions and Windows x64/arm64 Clippy's unused `LOG_FRESH_WITHIN`. The exact upstream correction pins the test timezone, permits the intended length-based notice trimming, and marks the constant Unix-only. Those source fixes directly address the observed failure signatures; **CI for the newly published destination commit is not yet known at this documentation checkpoint**. The eight other jobs in each previous run succeeded; that does not make the full run green. Local Node, Rust, Clippy, Expo and native installed-app tests were not executed (GitHub DNS unavailable; Cargo absent).


## 2026-11-13 — crash recovery dependencies and privacy

Source [`8001e5b98ed3`](https://github.com/ginmp8/pandacode/commit/8001e5b98ed3be0c6fb207fccfeada726d736e3c), tree `6f5a537dbd1c90ecd3e46132a990f974077774db`, declares app **0.3.123**; **5 upstream commits** since `420a163d3b92`, **69 changed paths (54 source-exact, 15 Extended-aware)**. Candidate inventory: **2,046 upstream / 2,104 Extended files; 1,966 identical shared / 80 customized shared / 58 Extended-only; zero upstream missing or mode/type differences**. Original [upstream release note](https://github.com/ginmp8/pandacode/blob/8001e5b98ed3be0c6fb207fccfeada726d736e3c/releases/0.3.123.md) retained byte-exact. Planned **Extended 0.12.0 remains DRAFT**. Prior destination [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43363128304) completed successfully; CI for the new candidate must be checked at its final published SHA.

The source's `Cargo.toml` now directly declares `rfd` and `dirs` for the native startup/restart path. Its lockfile changes and app-version alignment were reconciled with Extended's existing remediation versions, overrides and vendor patches; no vulnerability remediation is claimed without audit evidence. Crash reports and unsent drafts are stored as local plaintext and may contain sensitive work or secrets. Verify platform file permissions, retention, clear-drafts behavior, RustSec/npm audits and native functionality against the published SHA.

**Validation:** complete Git tree/blob/mode inventory and source-hunk reconciliation only. Local Node/Rust/Clippy/Expo, installed-app macOS/Windows/Linux, crash-dialog, Settings On/Off and external integration tests were not executed in this environment. GitHub CI pending/failed jobs must not be reported as passing.


## 2026-11-13 — source 0.3.122 version and dependency continuity

Source [`420a163d3b92`](https://github.com/ginmp8/pandacode/commit/420a163d3b921fd113e3d9ecc8437410a5ff7c6c), Git tree `bdca4b5ba5a32b3e54c7beaf38db8c989889584f`, declares application **0.3.122**. Three upstream commits since `54df76875360` modify **87 paths**: **73 source-exact** imports and **14 reviewed hunk-level Extended-aware reconciliations**. Candidate full-tree inventory: **2,011 upstream files / 2,069 Extended files; 1,931 byte/mode-exact shared, 80 previously customized shared, 58 Extended-only; zero missing upstream or type/mode discrepancies**. The original [upstream 0.3.122 note](https://github.com/ginmp8/pandacode/blob/420a163d3b921fd113e3d9ecc8437410a5ff7c6c/releases/0.3.122.md) is preserved byte-for-byte. The planned distribution version remains **Extended 0.12.0 DRAFT**, not a release.

The source advances **only the app version** from 0.3.121 to 0.3.122 in root `package.json`, root and `packages[""]` package-lock versions, `src-tauri/Cargo.toml`, the `pandacode` Cargo.lock package and Tauri config; it does **not** introduce a dependency-version change in this delta. Extended's remediated npm/Cargo dependency versions, overrides, vendor patches and lockfile differences were retained in the four overlapping manifest/lock paths. No new vulnerability, remediation, audit pass or release approval is asserted. Native npm/RustSec and build checks must be evaluated at the final commit SHA.

## 2026-11-12 — upstream 0.3.121 version and dependency continuity

Source [`54df76875360`](https://github.com/ginmp8/pandacode/commit/54df768753607f69f42b0c148a4ef665cb0f45a1) advances the application's declared version from **0.3.120 to 0.3.121** in the root npm manifest/lock (`version` and `packages[""].version`), Rust package/Cargo lock application entry and Tauri config. The source delta contains **no dependency version updates**; the existing Extended npm/Cargo remediations, overrides and vendor patches are retained rather than replaced by source lockfiles. The original upstream release notes and website release-date entry are incorporated exactly. No new vulnerability, remediation, audit pass or distribution approval is claimed.

Pre-integration Extended `bf20fce79523` completed 11/11 push and 11/11 PR CI jobs; the **new exact-SHA** npm/RustSec, Node, Rust, Clippy and Expo results are still to be verified. No local native or security audit ran in this environment. Extended **0.12.0 remains DRAFT**.

## 2026-11-12 — inherited 0.3.120 limitation notes

Pinned [upstream `f66e95267701`](https://github.com/ginmp8/pandacode/commit/f66e95267701750696d4a43eabdd6c74f6b56927), source tree `085808f3e028ff6ad4b515d562d65c6485f0b921`, app **0.3.120**. The sole source change since the previous snapshot is a five-bullet addition to the [original release note](https://github.com/ginmp8/pandacode/blob/f66e95267701750696d4a43eabdd6c74f6b56927/releases/0.3.120.md), blob `f49dba032c6236f85ee88642221c35a2a0b25275`. No new application, manifest, lockfile, test, workflow or Extended-control change was introduced. Git trees retain 2,007 upstream paths / 2,065 Extended paths, zero upstream files missing or mode/type mismatch, and 80 previously customized shared paths after this note is mirrored. Extended **0.12.0 remains DRAFT**, not released.

No dependency upgrades, overrides, lockfile changes or remediation rollbacks accompany this upstream documentation amendment. The documented classifications are inherited UI heuristics, not confirmed dependency vulnerabilities; retain independent npm/RustSec and platform validation.


## 2026-11-12 — source 0.3.120 version-only synchronization

Source [ginmp8/pandacode:main `69155055e1a9`](https://github.com/ginmp8/pandacode/commit/69155055e1a962c0af4b0cf041af0b1f87291588), Git tree `e6dfbb33ad2d03dc51005b21ae76f873028c7a54`; app version **0.3.120**. Since pinned source `b026526122c4` (0.3.119), three commits change **54 upstream paths: 49 imported byte/mode-exact, five adapted** (Extended release guidance and npm/Cargo manifests/locks). Candidate full-tree inventory: **2,007 upstream files, 2,065 Extended files, 1,927 shared identical, 80 shared divergent, 58 Extended-only, zero missing upstream paths or mode/type differences**. The other Extended code change repairs an existing Rust syntax error in `src-tauri/src/architect.rs:1436` (escaped `"auto"` in the dispatch description), independently reproduced in failed [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43266025146) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43266044987) on previous SHA `e0beb365b279`. New SHA CI and native functional equivalence remain to be checked. **Extended 0.12.0 is DRAFT**, not a published release.

The upstream delta changes application version metadata but makes no package-graph upgrades. Extended `package.json`, root `package-lock.json`, `src-tauri/Cargo.toml`, and the application entry in `src-tauri/Cargo.lock` update only `0.3.119` to `0.3.120`, retaining their existing remediated dependencies/overrides. Tauri configuration is copied source-exact. Rust syntax repair at `architect.rs:1436` changes a tool-description string delimiter, not tool authorization behavior. The preceding SHA passed npm and RustSec audit jobs, but Rust compilation failed; the new SHA must be audited/tested separately. No new vulnerability claim or native compatibility proof is made.


## 2026-11-12 — pinned 0.3.119 dependency and schema compatibility

Pinned source: [ginmp8/pandacode:main at `b026526122c4`](https://github.com/ginmp8/pandacode/commit/b026526122c45264f389c04f91a4e96010948926), Git tree `ba8cfd56d9eb91fe433abc1e9377cb069a8f848e`, native application version **0.3.119**. Compared with the last synchronized 0.3.117 source, 44 commits changed 132 paths; the reconciled candidate incorporates 109 source-exact paths and 23 Extended-aware adaptations, with zero upstream paths absent or type/mode discrepancies. Its full inventory is 2,002 upstream files, 2,060 Extended files, 1,922 shared byte-exact, 80 shared divergent and 58 Extended-only. Historical shared differences are not yet all behaviorally proven. The Extended distribution stays **0.12.0 DRAFT**; no release, tag or public package is authorized.

The upstream and Extended branches independently used SQLite schema version 37 for different changes. The candidate advances the effective schema to **38** and runs both the existing Extended cloud/bot compatibility work and upstream saved-remotely schedule provenance migration for databases from either v37 lineage. A regression test for the Extended-v37 upgrade path was added; **Rust migration tests have not yet executed**. This is a required compatibility adaptation, not an upstream feature removal.

Upstream npm/Cargo/Tauri application version metadata is synchronized to 0.3.119 independently of this Extended distribution version. Existing Extended dependency patches, lockfile remediations and their consumers are retained rather than overwritten by upstream lock versions. No new dependency-vulnerability clearance, npm audit or RustSec audit is claimed for this candidate; review the exact published-SHA CI results. Full bot/MCP/cloud behavior and migration execution need native verification.


## 2026-11-12 — application metadata 0.3.117 and storage compatibility

The [pinned source](https://github.com/ginmp8/pandacode/commit/9648d1c4c9e68f86265b9be04dfb1a8c1f960fb4) advances six app-version fields in root npm manifest/lockfile, Cargo manifest/application lock entry and Tauri config to **0.3.117**. Only source version hunks were applied to the four Extended-customized npm/Cargo files; Extended dependency overrides, remediations and security audit workflows were retained. The original Tauri version update is byte-exact. No new vulnerability remediation is claimed.

Upstream introduces restricted dismissal of stored error rows: only matching session error IDs, a 500-ID batch cap, and no deletion for mirrored remote tasks. Integration preserves Extended's existing SQLite schema version **37** instead of restoring source version 36. Security/regression tests for the published SHA and native Connect, remote mirrors and data persistence remain unverified; Extended **0.12.0 DRAFT** is not a released build.

## 2026-11-12 — source 0.3.116 version and security continuity

The [upstream 12a0468948c2](https://github.com/ginmp8/pandacode/commit/12a0468948c2ff1c9bc6be0bebf3f85411d73819) update (tree 1fc1d5aec803b0c6242d6293eceebcfff0982229) advances the six npm/Cargo/Tauri application version fields to **0.3.116** without changing Extended **0.12.0 DRAFT** distribution planning. Root package.json, package-lock.json root and workspace, src-tauri/Cargo.toml, the application entry in src-tauri/Cargo.lock, and src-tauri/tauri.conf.json are aligned. Existing Extended package constraints, overrides and Cargo dependency remediations are retained by applying only upstream version hunks to customized manifests. No vulnerability remediation is claimed from this import.

Upstream image serving includes task-scoped authorization, safe path constraints and byte/downscale limits; those source safeguards were imported. Native security acceptance, npm audit, RustSec, Rust tests/Clippy and exact published-SHA CI remain unverified here.
## 2026-11-12 — upstream 0.3.115 metadata and Skills safeguards

Fork [`7171e9606e48`](https://github.com/ginmp8/pandacode/commit/7171e9606e48b3645b5c4a1a6aac01386d5a6369), full tree `dd913037d13509ca9da764d77f9cb9eea4b1c4a9`, app 0.3.115, 15 source-changed paths (11 exact, four version-only Extended dependency-preserving adaptations). Planned Extended 0.12.0 remains DRAFT. Prior `64cd597d` push and PR CI each passed 11/11 jobs; the new integration commit needs independent exact-SHA CI.

Root npm, lockfile root and workspace, Cargo package/lock and Tauri versions advance to **0.3.115**. There are no upstream dependency changes in the two source commits; existing Extended versions, overrides and vendor patches are preserved rather than overwritten by the upstream manifests. Upstream Skills project-path checks and rollback improvements are inherited product behavior, not evidence of a new Extended-specific vulnerability fix. RustSec/npm scans for the final integration SHA remain to be verified.

## 2026-11-12 — source app 0.3.114

Source [`650537ae449d805656f531fc6fdb5dec09eceb80`](https://github.com/ginmp8/pandacode/commit/650537ae449d805656f531fc6fdb5dec09eceb80) advances the application-version fields to **0.3.114** in npm, Cargo and Tauri. This does not advance the planned Extended **0.12.0 DRAFT** release. Existing Extended package overrides, vendor patches and remediated Cargo dependencies are intentionally preserved; no new remediation is claimed. Dependency audits for the resulting commit require exact-SHA CI verification.

## 2026-11-12 — unchanged dependency manifests

[fork `9aa88776`](https://github.com/ginmp8/pandacode/commit/9aa88776f07c2274134e4a952ffcd7da71e70e50), tree `bd360c6d9d3d6f8bd209a8408914c4e1b80f85ef`, retains native app **0.3.112** across npm, Cargo and Tauri metadata. No package manifests or lockfiles changed in these two source commits. CI installs Linux `libasound2-plugins` for JACK smoke coverage, retains Extended npm/RustSec audits and requires a genuinely executed audio test. This does not establish a newly fixed vulnerability or new-SHA CI success. Previous Extended `c2c3789c` push CI passed 11/11 jobs.


**Status:** Opening baseline inherited from [0.11.0](../0.11.0/dependency-security.md); no new remediation is claimed for the 0.12.0 cycle.

Preserve the existing security remediations and compatible overrides, including the previously documented Rust `zip` 9.0.5 update (first applied in the 0.10.0 cycle). Do not describe inherited patches as new security fixes. The fork's native application version is 0.3.101 at opening; this is independent of Extended 0.12.0 documentation.

## 2026-11-12 source/CI identity correction

[fork `9e5d0988`](https://github.com/ginmp8/pandacode/commit/9e5d0988970785a9302938ecdc8d8848b7d79a7f) updates the real-audio smoke test only. Source and Extended still declare application **0.3.111** in all six npm/Cargo/Tauri fields; no manifest or lockfile changed. Previous `e1cd7e75` CI passed 10/11 jobs in each run, including Rust/RustSec, npm, Clippy and Expo; the lone release-provenance fixture failed on an obsolete original-note hash. Updated `source-baseline.json` to the actual upstream blob `357b3614`, preserving the upstream release note and strict test. New exact-SHA CI unverified.

## 2026-11-12 dependency and CI status

The unreleased fork [`8e5ab59c`](https://github.com/ginmp8/pandacode/commit/8e5ab59cdd22344a08e199dd94e6674af71ac7bd), tree `4fccf8f62aad4a59e3a03005db469819394713f4`, keeps application **0.3.111** unchanged and modifies two source paths. `releases/0.3.111.md` is mirrored exactly; CI is reconciled for the fully qualified ignored release-profile audio test with `--exact` and APT fetch retries `Acquire::Retries=3`, retaining Extended's audits, mobile checks, ARM64 recovery and macOS timeout. The Extended regression test now checks the real Linux/macOS capture requirement and both exact test commands. No upstream product capability or dependency version changed. Six npm/Cargo/Tauri application-version fields match upstream **0.3.111**; no dependency manifest changed. Previous Extended `e059e9a08623` [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43159765950) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/43159773384) each reported a failing Node web-test job (526/527 passed): its stale assertion required macOS-only capture despite Linux/macOS now being required. Corrected without weakening coverage. Other jobs were running at inspection; new-SHA CI and real Settings On/Off, microphone and integration acceptance remain pending.

## Required checks for every imported upstream change

- [ ] Compare npm, Cargo, mobile/Expo and other lockfiles and manifests with the exact upstream commit, preserving remediations unless replaced by a verified safe alternative.
- [ ] Run RustSec, npm audit, TypeScript/website, Rust check/tests/Clippy, mobile/Expo and relevant native build checks at the new exact commit.
- [ ] Check updates to dependency overrides, MSRV/toolchain requirements, supported architectures and lockfile consistency.
- [ ] Trace each confirmed advisory to affected and fixed versions, applicability and mitigation evidence; do not claim exploitability without support.
- [ ] Verify that Extended tag/release identity remains separate from the upstream native installer version and that no npm publishing job was introduced.
- [ ] Track installation, update/rollback, signing, SBOM and artifact provenance separately from CI unit-test success.

| Evidence | State |
| --- | --- |
| Baseline | [0.11.0 dependency/security documentation](../0.11.0/dependency-security.md) |
| Prior source validation | [0.11.0 `main` CI #42392453324](https://github.com/ginmp8/pandacode-extended/actions/runs/42392453324), 6/6; **not** a future 0.12.0 test |
| New 0.12.0 fixes | None verified at cycle opening |
| Final 0.12.0 dependency and native validation | Pending |

Keep all future remediation notes source-linked, version-specific and reproducible.

## Upstream 0.3.102 integration — 2026-11-08

The [fork source `7134edf5`](https://github.com/ginmp8/pandacode/commit/7134edf501d31acc8bec28ff74be9d1dba171669) updates the upstream application's version metadata from 0.3.101 to **0.3.102** in root npm, Cargo package/lock and Tauri manifests; those fields were synchronized in Extended. The source change did not introduce dependency package version changes in the compared manifests. The existing Extended dependency overrides/remediations were preserved by applying only the source release-version hunks. No new security remediation is claimed. npm audit, RustSec, Rust/TypeScript builds and native packaging were not executed locally; CI for the integration commit must be checked by SHA before claiming it passed.

## PandaCode 0.3.103 integration

Upstream [`174f0c0b`](https://github.com/ginmp8/pandacode/commit/174f0c0b17ae1b036210cbc5dddf45f0701cd8b0) advanced the **native application version to 0.3.103** in npm root and lockfile, Cargo manifest and app lock entry, and Tauri configuration; Extended synchronizes these six fields without changing the planned distribution cycle 0.12.0. Existing Extended package/lock overrides and dependency remediations were retained through nonoverlapping three-way merges. The upstream feature introduced Council tests and implementation, not a separately verified dependency security fix.

No local `npm audit`, RustSec, Rust builds, mobile tests or installed-app checks ran in this session. Evaluate CI at the final published SHA and keep any native-platform, signed-updater, migration or approved cloud/credential tests separately pending.

## PandaCode 0.3.104 dependency/build reconciliation

The [source `d5d51769`](https://github.com/ginmp8/pandacode/commit/d5d51769ccac15145e67c071ea06a5502c4cadcb) changes six native application-version fields to **0.3.104**; the [Extended integration `6b6a39a8`](https://github.com/ginmp8/pandacode-extended/commit/6b6a39a82f508360572518519badb56e3df8313e) aligns them while preserving Extended npm/Cargo version overrides, including DOMPurify, KaTeX and Vite, and existing build/release protections. The upstream Vite `tsconfigRaw` change avoids requiring Expo's base tsconfig when pure mobile-brand modules are compiled for desktop. The `pandacode-run.sh` preview launcher is inherited unchanged and executable; no new auto-publication step was added.

The source-specific build regression and brand tests were copied. No additional remediation or advisory closure is claimed. The exact-SHA [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/42503275362) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/42503280072) were in progress when first observed; final code and documentation commit results, npm/RustSec audits and installed-app validation must be checked separately. Local build/audit commands were not run.

## PandaCode 0.3.105 dependency/version reconciliation

The pinned [fork `f28c4df06c1f2d4ca3575eb9db186a2fe7cf8665`](https://github.com/ginmp8/pandacode/commit/f28c4df06c1f2d4ca3575eb9db186a2fe7cf8665) advances the native application version from **0.3.104** to **0.3.105**, in `package.json`, both package-lock root version fields, the app Cargo package/lock entries and `tauri.conf.json`. The [Extended code integration `36228b949aaf8648109e2f8f8da441a8735cee41`](https://github.com/ginmp8/pandacode-extended/commit/36228b949aaf8648109e2f8f8da441a8735cee41) applied those exact version hunks to existing remediated manifests, preserving Extended dependency overrides and lockfile history. The source comparison did not introduce unrelated dependency-version changes in those manifest hunks; no new vulnerability fix or advisory resolution is claimed.

CI for the code SHA was [queued or running](https://github.com/ginmp8/pandacode-extended/actions/runs/42554247514) at the first check. Local `npm audit`, RustSec, dependency rebuild and installed-platform tests were not run; a passing CI job, if observed, would still be narrower than manual provider/credential and installer acceptance.


## Upstream 0.3.106 scanner and dependency continuity

The fork's application version **0.3.106** is carried in npm, Cargo and Tauri metadata. Existing Extended dependency remediations, overrides and lockfile-only modifications remain preserved; this source update did **not** introduce or claim a newly fixed dependency vulnerability. The inherited release workflow retries transient Syft/Grype download failures and returns an explicit failed coverage step when an SBOM coverage report is missing. The Extended manual-publication gate (no automatic public release or npm publish) remains unchanged. Run npm and RustSec audits and inspect the exact published commit's CI jobs before recording a passed audit.

## Exact-SHA CI security finding — 2026-11-09

At [Extended integration `34d8fb4c`](https://github.com/ginmp8/pandacode-extended/commit/34d8fb4caa985f2ceb4815945dc58ed3042c8353) (upstream [`0bfd5738`](https://github.com/ginmp8/pandacode/commit/0bfd57383621d5aa001d3871018920855cabec39), app **0.3.106**), [push CI #42644925066](https://github.com/ginmp8/pandacode-extended/actions/runs/42644925066) and [PR CI #42644937837](https://github.com/ginmp8/pandacode-extended/actions/runs/42644937837) both **failed**: five of six jobs succeeded in each, but **RustSec audit failed**. The lockfile contains `rusqlite 0.38.0` and `libsqlite3-sys 0.36.0`, whose bundled SQLite is affected by [RUSTSEC-2026-0459 / CVE-2026-119375](https://github.com/RustSec/advisory-db/blob/main/crates/libsqlite3-sys/RUSTSEC-2026-0459.md) (CVSS 6.8). The advisory identifies patched `libsqlite3-sys >=0.39.0`, released with `rusqlite 0.41`; the application explicitly enables `rusqlite`'s `bundled` feature. Its exposure involves opening a crafted local database plus WAL file; the failed audit does not independently establish exploitability in a deployed installation.

**Unresolved, release-blocking dependency remediation:** upgrade the compatible `rusqlite`/SQLite dependency graph, regenerate and commit `src-tauri/Cargo.lock` using Cargo (not hand-edited), verify the Rust toolchain floor (`rusqlite 0.41` requires Rust 1.89), check any affected SQLite API/storage and migration paths, and rerun `cargo check --locked`, relevant Rust/SQLite regression tests, and `cargo audit --file src-tauri/Cargo.lock` before treating the finding as fixed. The local sandbox has no Cargo and cannot resolve GitHub DNS, so no validated lockfile regeneration or Rust test was possible. No vulnerability suppression, CI bypass, or dependency-version-only edit was applied. The source and destination Git trees still have **zero missing upstream paths**, but this does not prove functional equivalence of the 80 customized shared files or validate Settings/Connect/MCP/cloud/VM native behavior. Planned Extended distribution **0.12.0** remains unapproved; checks on any documentation-only follow-up SHA are separate.

## SQLite/RustSec dependency candidate — 2026-11-09

- **Remediation candidate:** `rusqlite` was advanced to **0.41.1** with `bundled` still enabled. Its dependency graph now locks **libsqlite3-sys 0.39.1**, **hashlink 0.12.2**, and the updated `hashbrown 0.17.1` dependency entry. The 686 resolved package sections are identical to the lockfile graph from read-only `extended/development` at [`d0100f72`](https://github.com/ginmp8/pandacode-extended/commit/d0100f72c25e3ccff58c294d624505af8a216b48), except for the application package version, which stays at **0.3.106**. The lockfile entries were reused from that pre-existing CI-tested graph, not invented or suppressed.
- **Reference validation (different branch):** [CI #42651770546](https://github.com/ginmp8/pandacode-extended/actions/runs/42651770546) passed both RustSec and Linux Rust check/tests on the pinned read-only branch. The run failed an unrelated UI Playwright job. Those passing jobs support the dependency graph but **do not prove the new base/development SHA passes**.
- **Remaining gates:** no local Cargo/Rust runtime is available here. Run exact-new-SHA RustSec, locked Rust/Clippy tests and native SQLite storage/migration checks before declaring remediation complete. The upstream remains [`7cadfdbeb700`](https://github.com/ginmp8/pandacode/commit/7cadfdbeb7006573897a16e1d9c15ac0a59febad); planned Extended **0.12.0** remains draft, with no tag or release. No upstream path or feature was removed.

## Exact-SHA RustSec remediation validation — 2026-11-09

On Extended [`06cb9b0c0141`](https://github.com/ginmp8/pandacode-extended/commit/06cb9b0c0141e964d43d0c462cbd30e9fc44ec1c), [push CI #42680289120](https://github.com/ginmp8/pandacode-extended/actions/runs/42680289120) and [PR CI #42680300162](https://github.com/ginmp8/pandacode-extended/actions/runs/42680300162) each concluded **success (6/6)**. The committed `libsqlite3-sys 0.39.1` / `rusqlite 0.41.1` graph passed the RustSec audit in both runs; Linux `cargo test --locked --lib` and `cargo clippy --locked --all-targets -- -D warnings` also passed, as did the remaining npm, web, mobile, and ONNX jobs.

This resolves the **CI audit failure at this exact code SHA**, not the separate native installation and SQLite migration/rollback acceptance gates. No Cargo commands were executed locally, no advisory suppression was introduced, and the upstream application version remains `0.3.106`. Future commits require their own exact-SHA checks.

## Upstream 0.3.107 import dependency evidence

The application manifests were synchronized to **0.3.107** while retaining Extended's existing compatible dependency remediation: `rusqlite 0.41.1` and `libsqlite3-sys 0.39.1`, including their lockfile graph. The new inherited Skills manager invokes the upstream-pinned Skills CLI `skills@1.7.6`; this is an upstream feature description, not an independent security approval. npm/RustSec audits, Rust locked tests/Clippy, and live CLI installation remain pending for the new destination commit. No unrelated dependency downgrade or advisory suppression was introduced.

## Upstream 0.3.107 dependency CI follow-up — 2026-11-10

Both [push CI #42805588366](https://github.com/ginmp8/pandacode-extended/actions/runs/42805588366) and [PR CI #42805595388](https://github.com/ginmp8/pandacode-extended/actions/runs/42805595388) completed **successfully (6/6 jobs each)** on the reconciled code commit [`e4e5c0c51daa8a0149015bb26a00c8fb09bb2050`](https://github.com/ginmp8/pandacode-extended/commit/e4e5c0c51daa8a0149015bb26a00c8fb09bb2050). All reported jobs passed: Linux Rust check/tests, RustSec, Node/TypeScript/unit tests and website, npm dependency audit, Expo/mobile compatibility and macOS ONNX parity.

The RustSec and npm jobs passed with the Extended lockfiles at this exact code SHA; this replaces the earlier pending CI state for this commit only. Do not infer that live Skills CLI installations, native SQLite upgrade/rollback, Windows/Linux platform behavior or future commits have been validated. No new dependency remediation or security approval is claimed.

## Upstream 0.3.108 voice-dictation integration — 2026-11-10

- Source: [`ginmp8/pandacode:main` `952d0acbe02547af036ef6d7635ec415a472eb3b`](https://github.com/ginmp8/pandacode/commit/952d0acbe02547af036ef6d7635ec415a472eb3b), tree `202f77088372d261b263b806354d84ce094f25b8`, native app version **0.3.108**; includes commits after the source's release commit. The planned Extended distribution documentation remains **0.12.0 DRAFT**.
- Reconciled the 109-path source delta relative to `5998a8fc085efbd9d0d53b65f8fb3a3f80a7b9a1`: 78 additions (including Rust/frontend audio input, model catalog, tests and notices), 17 exact source updates and 14 changes reconciled with Extended behavior. The inherited voice feature supports optional on-device speech models and configured transcription services, transcription into the composer, explicit recording/stop and tests. This is not an Extended-only invention.
- Preserved Extended Feature controls, release identity and dependency remediation, including `rusqlite 0.41.1` and `libsqlite3-sys 0.39.1`. Native microphone permissions, service credentials, model downloads, user-cancelled recording, offline transcription and Settings states need separate behavior checks.
- This section describes a source integration **candidate**, not evidence of a successful new-SHA CI run. Check the eventual exact commit SHA for Rust/Linux/Windows/macOS, RustSec, Node, npm, Expo, installer/platform and native feature-control acceptance. Historic successful CI applies only to the earlier SHAs.

The new voice pipeline introduces native `cpal`, `rubato`, `transcribe-cpp` and platform audio/CMake dependencies. The Extended Rust lockfile retains the prior remediated SQLite versions and must pass `cargo check --locked`, RustSec and all platform CI rows before any distribution approval.


## Upstream 0.3.108 post-version CI gate — 2026-11-10

The seven changed source paths at [`57f0aaf7cfc3`](https://github.com/ginmp8/pandacode/commit/57f0aaf7cfc35419d4a21b9823bbdf35dc73cfd1) do **not** change package or Cargo manifests/lockfiles. Existing Extended SQLite remediation (`rusqlite 0.41.1`, `libsqlite3-sys 0.39.1`) remains in place. Revalidate RustSec, locked Rust tests/Clippy and npm audit on the **exact new destination SHA**, and test native model downloads plus SQLite upgrade/rollback separately.

## Post-0.3.108 source follow-up — 2026-11-10

No npm/Cargo manifest or lockfile change; native app remains **0.3.108**, with Extended remediations `rusqlite 0.41.1` / `libsqlite3-sys 0.39.1` unchanged. Prior code SHA `f0c1cf82ff3261845eb2cd004088cc912cf4bf8f` passed both 11-job CI runs. Reverify RustSec, npm, and locked-build checks on the exact new destination commit; previous success is SHA-specific.

## Fork HEAD 979b7d4e integration — 2026-11-10

No package manifests or lockfiles changed in the six-path source delta. Existing Extended remediation (`rusqlite 0.41.1`, `libsqlite3-sys 0.39.1`) remains unchanged; no new vulnerability or remediation is asserted. Recheck RustSec, npm audit and locked Rust/Node builds on the new destination SHA; a previously cancelled ONNX/macOS push job does not demonstrate a dependency defect.

## Fork HEAD bc323966 integration — 2026-11-10

No npm/Cargo manifests or lockfiles changed in the 11-path upstream delta. Native application version remains **0.3.108** and Extended preserves `rusqlite 0.41.1` and `libsqlite3-sys 0.39.1`. The added Voice tests and CI gate changes do not claim a new vulnerability fix. Run RustSec, npm audits, Rust/Node locked checks and platform build verification against the **new destination SHA**; previous CI results cannot validate it.

## Mobile node-forge advisory remediation — 2026-11-10

The exact-SHA [push dependency-audit job](https://github.com/ginmp8/pandacode-extended/actions/runs/42920988289) on `c7c146067cfa6a176b2ee79a95f262b867ed175f` failed at `npm audit --prefix mobile --audit-level=low`: the mobile lockfile's **node-forge 1.4.2** is affected by [GHSA-6889-vf6x-f3g5](https://github.com/advisories/GHSA-6889-vf6x-f3g5), [GHSA-w4xr-hqv8-ch44](https://github.com/advisories/GHSA-w4xr-hqv8-ch44), [GHSA-6cv4-p8m7-4r25](https://github.com/advisories/GHSA-6cv4-p8m7-4r25), and [GHSA-j8rw-jp99-435v](https://github.com/advisories/GHSA-j8rw-jp99-435v). The GitHub-reviewed advisories specify **1.4.3** as the first fixed version. This is a confirmed dependency advisory and audit failure, not proof of a reachable application exploit.

The Extended mobile override and the one resolved `node_modules/node-forge` lock entry now target **1.4.3**, preserving Expo/CLI dependencies and other Extended overrides. The exact integrity (`sha512-P6wzfh6t70avmV8FrVEAd/36sOPJQ+hkaJVX1Laap9J/77m7M0eyozDvc8SwnDf4P7MP94gwbAAo0rg3YVXT+g==`) is sourced from the [npm registry's published metadata](https://registry.npmjs.org/node-forge/1.4.3). Local package install/audit was blocked by registry DNS. Confirm remediation with the **new exact-SHA CI**; keep installed-app and runtime acceptance separate.

## Verified node-forge remediation CI — 2026-11-10

The earlier mobile audit failure on `node-forge@1.4.2` was followed by the narrowly scoped lockfile and override update to **1.4.3** in [Extended commit `ab6c99787bf8ece8eae70b51eb3d071b91353e41`](https://github.com/ginmp8/pandacode-extended/commit/ab6c99787bf8ece8eae70b51eb3d071b91353e41). Both [push CI #42921416535](https://github.com/ginmp8/pandacode-extended/actions/runs/42921416535) and [PR CI #42921425457](https://github.com/ginmp8/pandacode-extended/actions/runs/42921425457) completed successfully with **11/11 jobs each** on that exact SHA, including the mobile dependency audit and Expo compatibility, root npm audit, RustSec and Linux Rust tests. This resolves the *observed audit/check failure* for the pinned commit, not an independently confirmed native-device security or compatibility test.

No new dependency version or advisory suppression was introduced by this documentation follow-up. Prior SQLite remediation (`rusqlite 0.41.1` / `libsqlite3-sys 0.39.1`) remains in the current lockfile. Later commits, installed-device behavior, SQLite migrations and all Extended control-state interactions require separate checks.

## Fork 0.3.109 audio dependency integration — 2026-11-11

The current source moves `cpal` from 0.16 to 0.17 (resolved to 0.17.3) to address a reported macOS release-build microphone enumeration crash and updates the CoreAudio/ALSA/Objective-C dependency closure in Cargo.lock. The Extended adaptation deliberately preserves previously remediated `rusqlite 0.41.1`, `libsqlite3-sys 0.39.1`, other Rust security constraints and JS/mobile `node-forge 1.4.3`. Compatibility of the composed lockfile, macOS optimized tests, npm audits and RustSec must be evaluated on the exact integration SHA; this note is not evidence of an independent security audit or installed-client acceptance.

## Fork application 0.3.111 and mobile package dependencies — 2026-11-11

The current source is [`a403c3d9`](https://github.com/ginmp8/pandacode/commit/a403c3d9bfd67ad4bb70eff3f1d2d4befebfa40e), application `0.3.111`. The candidate aligns npm, Cargo and Tauri application identity with this native version; the separate **Extended 0.12.0** distribution cycle remains DRAFT. Mobile adds `expo-document-picker ~58.0.4` and `expo-image-picker ~58.0.10` with merged lock records while preserving Extended's `deepmerge` patch. Root npm/Cargo locks retain Extended dependency remediations, including their security overrides; the upstream application-version-only changes in Cargo files are applied without downgrading those packages. These are static source/manifest checks, **not** evidence of npm audit, RustSec, installed-client compatibility, or a new vulnerability remediation.


## Mobile npm 10 clean-install failure after upstream 0.3.111 — 2026-11-11

At Extended [`d67a035d`](https://github.com/ginmp8/pandacode-extended/commit/d67a035d7a1a6e0635289b76ed1b07054263932f), the [push CI run](https://github.com/ginmp8/pandacode-extended/actions/runs/43028709840) and [PR CI run](https://github.com/ginmp8/pandacode-extended/actions/runs/43028720555) fail mobile `npm ci --prefix mobile --ignore-scripts` under npm 10.9.9. The error is `Invalid: lock file's brace-expansion@5.0.12 does not satisfy brace-expansion@5.0.13`. The Extended `minimatch` override is now scoped to the existing patched `brace-expansion 5.0.12` lock entry, preserving the `minimatch 11.0.3` remediation instead of downgrading or suppressing audit checks. A focused lockfile/override consistency regression was added. This is a correction candidate until `npm ci`, Expo, and the exact-new-SHA CI pass; installed-device functionality remains unverified.

## Fork HEAD `961b43fa` dependency continuity — 2026-11-11

The seven source-modified paths in [`961b43fa`](https://github.com/ginmp8/pandacode/commit/961b43fa88ad1d24eb083bc10779cb7034c4a0fd) include **no npm/Cargo dependency manifests or lockfiles** and no version-field changes; upstream native version remains **0.3.111**. The integration [`5beff6d8`](https://github.com/ginmp8/pandacode-extended/commit/5beff6d8737e952341023bfdf10aaeb38697fcae) retains the Extended dependency overrides, patched lockfiles, application identity and security remediations from the previous snapshot without attempting a downgrade. These facts reflect the seven-path source diff and exact tree inventory, **not** a fresh npm audit or RustSec result. Check the new commit's CI before claiming any automated audit success.

## Source 106b3852 dependency continuity — 2026-11-11

The six upstream changed paths do not include application manifests or lockfiles. The inherited native application version remains **0.3.111** in npm, Cargo and Tauri, separate from the planned Extended **0.12.0** distribution. Previously remediated dependencies, overrides, and Extended audit jobs remain unchanged; no newly fixed vulnerability is claimed. Audit and build results must be checked on the exact published commit rather than borrowed from prior commits.

## Source a2ba4b43 dependency continuity — 2026-11-12

The [single source commit](https://github.com/ginmp8/pandacode/commit/a2ba4b430951ee2995bdfda140d4f516cb493a78) edits only `releases/0.3.111.md`. npm/Cargo manifests, lockfiles, overrides, RustSec checks and installed dependency versions do not change; all six native app version fields remain **0.3.111**. No new vulnerability remediation, dependency downgrade or security-audit result is claimed. The new documentation-only destination SHA must be checked separately from previous successful CI.

## Source 802fa847 dependency and CI audit continuity — 2026-11-12

The two new fork commits change `.github/workflows/ci.yml`, `docs/voice-input.md` and `releases/0.3.111.md` only. They do not change package/Cargo manifests, lockfiles, overrides or native application version **0.3.111**. Existing Extended SQLite/dependency remediation, pinned CI actions, npm/mobile/RustSec audit jobs and APT recovery remain intact. Previous SHA `2fdacaa7` passed [push](https://github.com/ginmp8/pandacode-extended/actions/runs/43152555072) and [PR](https://github.com/ginmp8/pandacode-extended/actions/runs/43152561038) CI (**11/11 each**). New Linux release-profile audio CI and all audit jobs must be verified at the final commit; no new vulnerability remediation or local audit is asserted.

## Source 0.3.112 dependency checkpoint — 2026-11-12

Native upstream application metadata now declares `0.3.112` in the npm manifest/lock root and package entry, Cargo package/lock application entry, and Tauri configuration. No dependency upgrades were imported in the source delta. Extended remediations (including npm DOMPurify/KaTeX/Vite, and Rust SQLite/Tokio/TLS/ZIP/Updater adjustments) were preserved by modifying only the version fields in the existing Extended manifests and locks. No new vulnerability or remediation is claimed. The prior `17b8d4fa` CI passed npm and RustSec audit jobs; exact new-SHA audits and installed-app compatibility remain unverified at this documentation checkpoint.


## 2026-11-27 — Unicode paths, usage readers, and crash-guard test checkpoint

Frozen [fork main `8efd8b043bf3`](https://github.com/ginmp8/pandacode/commit/8efd8b043bf39dd125ddbe66f5744ffbf924b181) declares 0.3.161; destination parent [`7b3a9080700b`](https://github.com/ginmp8/pandacode-extended/commit/7b3a9080700bed6dbf2bff55cadf844008e81b86). Fully imported application baseline remains 0.3.154; planned Extended distribution 0.12.0 remains DRAFT. This independent checkpoint integrates Unicode-space-preserving tool text, Command Code's configured-key read-only usage reader and tests, the bundled model-price snapshot and serialization/test updates, and upstream crash-guard isolated pipe regression. Existing Extended orphaned-pipe regression and runtime guard retained. Nine paths copied exactly; the crash-guard test and Command Code documentation hunk in docs/providers.md reconciled (three hunks, forward and inverse verified). Other provider documentation changes remain pending. No Settings, dependency, workflow, app-version or publication-authority changes. The separate upstream scheduled pricing-PR workflow remains pending reconciliation; no automated PR creation authorized. Inventory: 2,210 source paths, 2,226 candidate paths, 2,014 exact, 154 shared divergent, 42 missing, 58 target-only. [PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) is open, draft=true at inspection.

Both Unicode source/test blobs were verified locally and passed eight Node 22.16 tests using --experimental-strip-types; focused tsc --noEmit --target ES2022 passed. The initial bare Node invocation could not load TypeScript. Cargo and full checkout unavailable (GitHub DNS failure); Rust, full frontend build, native Settings and live account acceptance not run locally. Exact parent Linux Rust jobs both failed the upstream Colab test stalled_error_bodies_hitting_deadline_preserve_status_without_retrying (3,967 passed, 1 failed, 106 ignored each; expected HTTP 500, observed generic timeout). [Push job](https://github.com/ginmp8/pandacode-extended/actions/runs/45943292632/job/140327960209), [PR job](https://github.com/ginmp8/pandacode-extended/actions/runs/45943299845/job/140322340955). Prior queue-guard failure not reported in these runs. Colab's test uses a 250 ms margin over MIN_POST_BUDGET for initial GET; pre-POST budget exhaustion is a hypothesis, not a proven cause. The failing test is unchanged. Candidate CI unverified. Modular storage/rollback, remaining source changes and version/history synchronization pending. No full parity, approval or distribution claimed.

## 2026-11-27 — reading width, inset geometry and project picker checkpoint

No package manifest, lockfile, dependency override, CI workflow or publish-permission changes are part of the UI checkpoint. Existing Extended dependency remediations remain. The exact parent passed both npm and RustSec audits; new-candidate audits are pending.

Source: [`f8ec7a8a5b9e`](https://github.com/ginmp8/pandacode/commit/f8ec7a8a5b9ef8d3e9de11217c148ccd136eca52). See the [candidate details](README.md).

## 2026-11-27 — upstream changelog checkpoint

No manifests, lockfiles, overrides or vendor patches changed. Both parent npm and RustSec audits passed; candidate audit results remain unverified.

Source: [fork main `f8ec7a8a5b9e`](https://github.com/ginmp8/pandacode/commit/f8ec7a8a5b9ef8d3e9de11217c148ccd136eca52). Parent: [`a9bb8e006979`](https://github.com/ginmp8/pandacode-extended/commit/a9bb8e006979f01e483f48bc6e2328ad74f5c1fe). See [candidate details](README.md).

## 2026-11-27 — account eligibility, failover and release-history identity checkpoint

Frozen [fork main f8ec7a8a5b9e](https://github.com/ginmp8/pandacode/commit/f8ec7a8a5b9ef8d3e9de11217c148ccd136eca52) declares application 0.3.162; [Extended parent ef314d28c8a8](https://github.com/ginmp8/pandacode-extended/commit/ef314d28c8a8df4ee64d17ba82558d7f4b2b4ef9) retains the last completely imported app baseline 0.3.154. Extended 0.12.0 remains DRAFT. Six native files are source byte/mode-exact, unchanged in Extended against the previous source baseline: Codex expiry and key-mode checks, automatic-team and model-router eligibility, and account-pool failover on unrefreshable logins; inconclusive login probes retain harnesses. Two original provider-documentation hunks are reconciled without removing Extended text. No Settings, dependency, workflow or publish-authority changes.

Both parent Typecheck/unit/website jobs failed the release identity test because historical notes now reach 0.3.162 while the app pin is 0.3.154 ([push job](https://github.com/ginmp8/pandacode-extended/actions/runs/45962336919/job/140392711082), [PR job](https://github.com/ginmp8/pandacode-extended/actions/runs/45962349633/job/140383038672)). The independent history pin records the verified source SHA/tree, all 207 exact note hashes and exact date blob; the test requires the exact note set and preserves the six-field application identity assertion. The old app pin is not advanced. New CI and runtime tests remain unverified; local Git DNS and Cargo unavailable. Native account, Settings and integration acceptance remain pending. Storage/schema reconciliation and remaining version synchronization are unresolved; no full parity or release approval is claimed.


## 2026-11-28 — worker rollup dependency scope

No manifest, lockfile, dependency remediation or security override changed in this checkpoint. Both parent dependency audit jobs reported success in each CI run; candidate audits remain unverified. See the candidate README for the exact source and CI links.

## 2026-11-28 — task deletion admission checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165; [Extended parent 7db973470774](https://github.com/ginmp8/pandacode-extended/commit/7db9734707742d5ec36b0a34544e87cf4d9adf56) remains on the 0.3.154 application baseline. Extended 0.12.0 remains DRAFT. Import the upstream saved-goal parser and task deletion projection/cached statements. The existing missing-conversation string is retained until the upstream shared storage constant lands; no Settings, dependency, publication or authorization changes. Existing deletion tests remain unchanged, including active parent/worker/goal guards and transactional rollback; the upstream parser regression test is included. Eight complementary SQLite projection/order/rollback checks passed against a small independent model, not the Rust implementation. Rust build/tests and native controls remain unverified locally (Git DNS failure; Cargo unavailable). Parent PR CI passed 11/11; parent push Linux Rust tests failed at the Colab stalled-error-body test (4,016 passed, one failed, 107 ignored); remaining jobs were pending at inspection. Candidate CI is not yet available. Full storage v38, other upstream differences and application metadata synchronization remain pending; this checkpoint is not full parity.

## 2026-11-28 — storage lookup and legacy workspace fixture checkpoint

No dependency, manifest, lockfile, or security-policy changes in this checkpoint. Parent npm and RustSec audit jobs passed; the candidate audits remain unverified.

## 2026-11-28 — agent update admission and overlay lookup checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares app 0.3.165; [Extended parent 67308d2850ab](https://github.com/ginmp8/pandacode-extended/commit/67308d2850ab3d5cc0ef3861e21db8053c998ffa) retains app 0.3.154. Extended 0.12.0 remains DRAFT. Agent update admission now checks persisted team snapshots directly, accepts JSON5 and distinguishes malformed snapshots from active teams. The upstream regression cases are retained with test setup adapted to the existing Extended status cache and schema version; tracker-specific v38 acceptance remains pending. Overlay session existence uses the exact upstream cached lookup helper, ported into the existing Store without altering migrations. One source-exact file and two adapted files; no Settings, dependencies, workflow, schema version or publication authority changes. Expected inventory: 2,214 source paths, 2,076 exact, 111 divergent, 27 missing, 58 Extended-only.

Local SQLite 3.46.1 checks passed 12 assertions on the exact admission and lookup SQL (not compiled Rust). Parent [push CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46163218597) and [PR CI](https://github.com/ginmp8/pandacode-extended/actions/runs/46163225311) both passed all 11 jobs. Local Git DNS failed; Cargo and GH CLI unavailable. Candidate Rust and native validation, CI, full storage/schema migration, Connect rooms, Web/Tailscale and app-version alignment remain pending. No full parity or distribution approval claimed.


## 2026-11-28 — attachment and moodboard transaction checkpoint

No dependency or lockfile changes. Parent npm and RustSec audits passed; candidate audits remain unverified. See the [parity contract](../upstream/parity-contract.md) for the pinned evidence.


## 2026-11-28 — attachment regression build compatibility

The existing rusqlite 0.41.1 hardening is retained; the imported test is adapted to its mutable busy-handler API. No dependency or lockfile change. See the [parity contract](../upstream/parity-contract.md) for exact-SHA CI evidence.


## 2026-11-28 — subagent snapshot transaction checkpoint

Existing dependency hardening, including rusqlite 0.41.1, remains unchanged. The batch uses the existing transaction/savepoint helpers; no manifest, lockfile or schema version changes. See the [parity contract](../upstream/parity-contract.md).


## 2026-11-28 — schedule query and transaction checkpoint

The hardened rusqlite 0.41.1 dependency and lockfiles remain unchanged. An additive partial index is repaired on existing databases without replaying the provenance migration. No new vulnerability remediation claimed.


## 2026-11-28 — damaged Architect profile snapshot recovery

No dependencies, lockfiles or security overrides changed. The source-exact profile query prevents malformed JSONB extraction from aborting recovery; four supplementary SQLite assertions passed. RustSec and npm audit passed on the exact parent only. See [candidate details](README.md).


## 2026-11-28 — bot model-switch history index reconciliation

No manifest, lockfile, dependency, workflow or security control changes in this checkpoint. Existing Extended hardening is preserved by the bounded diff. The source and destination application versions remain 0.3.165 and 0.3.154 respectively; dependency-compatible alignment remains pending. Parent npm and RustSec jobs passed in both exact-SHA CI runs linked in the candidate README.


## 2026-11-28 — mobile room client and demo checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares application 0.3.165; [Extended parent 9cd849a100a3](https://github.com/ginmp8/pandacode-extended/commit/9cd849a100a32735ea982c7eb428543f6b42a26f) declares application 0.3.154. Planned distribution 0.12.0 remains DRAFT. Four mobile paths (room API wrapper, demo implementation, demo registry and original room regression suite) are copied byte-exact; the registry matched the pinned 0.3.154 source baseline. The demo lists rooms and members, pages messages, routes posts and rejects blank or unknown-room posts. The API wrapper uses the existing host-call and send-ID retry helpers. The demo capability declaration is adjusted to classify rooms.post as Full (the upstream Rust method explicitly requires Full), with a regression assertion alongside the existing demo access assertions; list and messages remain View. This is not a real host activation: Extended's Connect room backend, shared-channel reconciliation, remote Full switch and native acceptance remain pending. No existing Settings, real host grants, dependency, schema, application version or publishing changes.

Node 22.16.0 ran the six original upstream room tests against the exact room implementation and original test blobs (Git hashes verified), using a minimal local registry adapter; all six passed. The adapter is not part of the candidate and this is not execution of the full mobile registry, capability regression, TypeScript build or native app. Local Git DNS failed; Cargo and GH CLI are unavailable. Exact parent [CI 46204805467](https://github.com/ginmp8/pandacode-extended/actions/runs/46204805467) and [CI 46204801222](https://github.com/ginmp8/pandacode-extended/actions/runs/46204801222) both passed all 11 jobs. Candidate CI is not yet verified. Expected inventory: 2,214 upstream paths, 2,084 exact, 107 divergent, 23 missing, 58 Extended-only. Other schema recovery, model audit, Web/Tailscale and application-version alignment remain unresolved. No full functional parity or distribution approval claimed.


## 2026-11-28 — Connect subscription query checkpoint

Frozen [fork main d88f561b1e5f](https://github.com/ginmp8/pandacode/commit/d88f561b1e5fa95e63ebedbad566973f80f7a3e7) declares app 0.3.165; [Extended parent 036f4343bc50](https://github.com/ginmp8/pandacode-extended/commit/036f4343bc509292180734cabb789a25f740146c) declares app 0.3.154. Extended 0.12.0 remains DRAFT. Reconciled the ten upstream query hunks in `src-tauri/src/remote/host.rs`: batch subscribed local-session rows via JSON-bound IDs, retain missing/mirrored task handling and input order, cache worker/message/team/attachment queries, and reuse the existing SESSION_NOT_FOUND constant. Retained the two Extended Connect-master admission test lines; added a Rust regression covering duplicate, missing, mirrored and empty sessions. No Settings, dependencies, migration, workflow or distribution changes. This is inherited functionality, not a new Extended-only feature.

Local SQLite 3.46.1 differential validation passed all 156 ordered ID combinations (including duplicates, missing/mirrored rows, empty lists and quoted IDs); this did not execute Rust. Parent [CI 46209254403](https://github.com/ginmp8/pandacode-extended/actions/runs/46209254403) and [CI 46209250075](https://github.com/ginmp8/pandacode-extended/actions/runs/46209250075) each had ten successful jobs and one macOS Clippy job running at inspection. Local Git DNS failed; Cargo and GH CLI unavailable. New-SHA CI, Rust regression, and native Connect/Settings acceptance remain unverified. [Release follow-up PR #119](https://github.com/ginmp8/pandacode-extended/pull/119) was open and draft; unchanged. Expected inventory: 2,214 source paths, 2,084 exact, 107 divergent, 23 missing, 58 Extended-only. Connect rooms backend, storage/schema recovery, model audit, Web/Tailscale and manifest alignment remain unresolved; no full functional parity or release approval claimed.


## 2026-11-29 — Web access reconciliation

No dependency or lockfile changes; exact parent npm and RustSec jobs passed. See the [pinned convergence ledger](../upstream/parity-contract.md). Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Model audit and transactional storage checkpoint

No dependency or lockfile changes. Model identifiers follow the upstream export filter; native regression/security validation remains pending. See the [pinned convergence ledger](../upstream/parity-contract.md). Extended 0.12.0 remains DRAFT.


## 2026-11-29 — Debug export build repair and atomic project removal

No dependency or lockfile changes. Atomic project removal rejects malformed snapshots before cascade; supplemental SQLite checks do not establish native security acceptance. See the [pinned convergence ledger](../upstream/parity-contract.md). Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Conversation and subagent storage modules

No dependency or lockfile changes; existing schema-38 migration and recovery paths remain intact. See the [pinned convergence ledger](../upstream/parity-contract.md).

## 2026-11-29 — Bot recovery and Connect rooms

No dependency changes. The existing remote Full switch gate is applied to every room recipient, preserving the authorization boundary already used for direct bot messages. Regression tests are included, not locally executed.

## 2026-11-29 — Project and session storage reconciliation

No dependency, manifest or lockfile changes. Parent npm/RustSec audit jobs succeeded; candidate audits are not yet observed.

## 2026-11-29 — Recovery and batched active-team listing

No dependency or lockfile change in this checkpoint; no new dependency remediation or audit is claimed. Frozen source `d88f561b1e5fa95e63ebedbad566973f80f7a3e7`; parent `479ab50cea5a2900db0957ebe4324ee63504a419`. Application baseline 0.3.154; Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Hot-query index recovery

The candidate integrates the frozen upstream hot-query index definitions and launch-query helpers while retaining Extended schema 38 and schedule provenance. Tracker repair and historical upgrade acceptance remain open; app identity remains 0.3.154. See the [parity contract](../upstream/parity-contract.md) for pinned evidence. Extended 0.12.0 remains DRAFT.

## 2026-11-29 — Dependency preservation in recovery follow-up

Fork `d7e3782fc9bd797afe66ee436036035f400a4903` introduces no manifest or lockfile changes. Extended retains its existing X25519 remediation and dependency audit gates. Parent CI completed successfully; the new candidate still needs exact-SHA checks.
