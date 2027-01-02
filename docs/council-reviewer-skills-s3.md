# S3: Task-scoped reviewer skills

S3 code and automated verification are recorded in issue #126 at `cfad39aeb26cc6bf1fbe0c0f81e566772b1db59f` (CI #42881606678). The historical issue #126 live provider-credential and interactive Desktop checks remain unexecuted and are not implied by the automated result; that historical deferral does not waive PR #268's separate live Council gate below.

## Ownership and scope

S3 reuses the existing central Skills Library and the S2 native reviewer seat.
It does not create a second skills catalog, install skills into the assessed
checkout, activate a harness-global skill, change a bot's ordinary configuration,
or grant new shell, MCP, filesystem write or network permissions.

A **library import** is not an assignment. Only the explicit skill IDs on the
selected bot and their required skill dependencies are candidates for a reviewer.
Project/global activation is not required for those bot assignments. Council
without selected bots, or a selected bot with no assigned skills, retains the
existing native review behavior.

## Ordinary bot native skill delivery gate

This correction covers native OpenCode skill delivery for the Council reviewer
path only. Ordinary bot/chat native skill loading is not established by this
correction and remains an explicit remaining acceptance gate unless separately
qualified with independent native evidence. Council remains off until the
native reviewer correction is qualified and compatible with that gate.

## Frozen input and provenance

At the first selected-bot dispatch for a Council round, the native adapter
resolves the complete selected roster, including skill content. It records
this before issuing a seat, in the same persisted round snapshot as reviewer
identity, model, instructions and tool policy.

The per-skill receipt contains:

- Central library ID, source kind/location, source ref and resolved GitHub commit
  (when GitHub-backed), whole-package SHA-256, and the digest of every file
- Required skill dependencies, whether explicitly assigned to the bot, and
  the effective delivery mode
- Distinct `imported`, `botAssigned`, `eligible` and `supplied` states
- Explicit `invoked`, `checkExecuted` and `evidenceVerified` booleans,
  initially **false**, never inferred from a model report

A later bot profile or library import replacement does not rewrite an already
issued round. Restarts revalidate the frozen native authority and any staged
supporting files rather than silently replacing them with a current library
version. Legacy selected rounds that name assigned skills without a frozen
receipt fail closed and require explicit new-round recovery.

## Trust, dependency and size gates

The resolver rejects a missing or invalid package, file/hash drift, untrusted
safety findings, secret-shaped content, missing required dependency, dependency
cycle, mutable GitHub source with no 40-character resolved commit, unsafe
supporting-file path, or incomplete/non-UTF-8 mandatory prompt material.

For legacy `bounded_prompt` delivery and the other bounded text-prompt paths,
skill text is bounded to **16,384 characters per skill** and the combined
reviewer skill prompt to **65,536 characters**. Oversized inputs fail visibly
with `reviewer_skill_truncated`; content is not silently truncated. Native
OpenCode delivery does not inline the primary `SKILL.md` body, so a valid
primary file may exceed 16 KiB while staying within the package `MAX_BYTES` and
`MAX_FILES` bounds; package integrity, hash, dependency, cycle, source and
revocation checks still apply.

For Claude and Codex, package files are copied to content-addressed, read-only
directories under the app-managed central Skills Library, outside the assessed
checkout. The exact staged path and the complete bounded `SKILL.md` text are
included in the reviewer briefing. OpenCode uses native on-demand skill
discovery: the staged snapshot root is supplied through inline config. Under
the corrected S3 contract, the OpenCode reviewer briefing carries only a
bounded vetted skill reference (central library ID, minimal intent, package
digest/receipt and exact read-only staged package path); the primary `SKILL.md`
body and supporting files are not copied into the prompt, and the harness loads
the staged package natively. Supporting files stay in the read-only package and
are not inlined. Exact assigned skill IDs and package paths receive scoped
`skill` and `external_directory` permissions. Binary support files are allowed
for this native path. Unsupported harnesses keep the bounded
`bounded_prompt` fallback with UTF-8 supporting-file content; binary supporting
files fail closed there, and frozen legacy OpenCode pins recorded as
`bounded_prompt` keep their bounded text. Skill scripts are never executed as
part of provisioning.

OpenCode native reviewer launches disable project config and Claude-compatible
project discovery, replace inherited skill roots, and replace inherited V2
permission rows with the task-scoped reviewer rules. Trusted global config
remains available. Native reviewer agent discovery and launch use one frozen
final child environment after provider/connection overlays, including the host
and saved `HOME`, `USERPROFILE`, `XDG_CONFIG_HOME`, `OPENCODE_CONFIG_DIR`,
`OPENCODE_CONFIG` and `OPENCODE_CONFIG_CONTENT` values; the host environment is
not re-read and the scan and launch cannot disagree. Relative, empty or
unavailable effective paths fail closed. The agent scan covers enabled global
config sources and fails closed when a present source cannot be fully
inspected. OpenCode 2.7.0 resolves one global config directory as
`OPENCODE_CONFIG_DIR`, else `XDG_CONFIG_HOME/opencode`, else the effective
home's `.config/opencode`: explicit `XDG_CONFIG_HOME` excludes the default home
`.config/opencode`, `OPENCODE_CONFIG_DIR` replaces the selected global
directory, and the effective home's `.opencode` is also scanned separately.
Preflight fails closed when the Skills Library cannot be opened and
for both legacy and composed selected rosters with exact optional skill IDs;
there is no silent fallback to an unchecked skill or inline prompt. Child
reviewer validation mirrors leaf reviewer validation, including executable and
model availability. Native staged snapshot access is confined to the trusted
library staging root. Native staged snapshots are verified recursively and
retained only while an incomplete round references them; recognized stale
pending directories are removed on retry.

Provisioning errors use `reviewer_skill_unavailable`,
`reviewer_skill_untrusted`, `reviewer_skill_drift`,
`reviewer_skill_cycle`, `reviewer_skill_source_unpinned` and
`reviewer_skill_truncated`; native compatibility and guarded cleanup use
`reviewer_skill_incompatible` and `reviewer_skill_cleanup_blocked`. Native tool
permissions remain governed independently by the task-scoped reviewer policy,
regardless of what a skill claims or requests.

## Automated validation

Run against the exact candidate commit:

```sh
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib reviewer
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib selected_reviewer_skills
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run build
npm test
npx playwright test tests/council.spec.ts --workers=1
```

Additionally require the complete PR CI matrix at the same HEAD. The focused
unit cases cover assigned-only resolution, dependency closure and cycles,
content drift, prompt overrun, read-only staging, immutable native round
snapshots, and forged authority records.

## Evidence and unfinished acceptance

This document describes the implementation under review, **not a completed
S3 acceptance certificate**. Source/automated tests and CI must pass at the
exact HEAD before code sign-off. A model claim, displayed slash command or score cannot establish actual
skill invocation or executed checks. The original immutable skill input flags
stay false. Instead, the native reviewer ToolHost now exposes two independent,
task-scoped tools: `pandacode_reviewer_skill_open` returns the frozen lower-trust
skill instructions and records native retrieval; `pandacode_reviewer_skill_verify`
checks the pinned content integrity and records an independently observed
native check. The mutable receipt is bound to the seat, reviewed artifact
revision and package SHA-256, separate from the frozen native authority.
Model-authored claims or slash-command availability do not create such events.

Mandatory *supply* of skill methodology is independent from an explicitly
required native integrity check. The former blocks on unavailable skill inputs;
the latter blocks until an authentic native check is observed. A successful
package-integrity check does NOT demonstrate that arbitrary skill scripts,
project tests, or methodology-dependent behavior actually executed. Such
additional checks require their own independent evidence.

Automated test cases in the candidate cover native OpenCode staging,
permissions, config isolation, agent-scan completeness and stale pending
cleanup. Local Rust evidence for the Phase 2 patch (`a22d3101`) at PR #268
HEAD `43256e2a80343d26fd019d4ec8de778b9ca0c349` recorded:

- patch compilation exited 0 in 2m52;
- the compiled test binary at SHA-256
  `177df14fe1d307fd326714b5d785a934f3aab0f2f9b85cfe084974c7b74dab4c`
  observed 218 passing tests: 25 reviewer, 164 council, 6 reviewer-security,
  3 bot-reviewer, 4 native-authority, 8 native-provider, 6 scanner and 2
  neighboring tests;
- one separate real test failed before this ordinary-reviewer permission
  correction:
  `providers::tests::opencode_reviewer_without_native_skills_uses_frozen_inline_environment`
  at `providers.rs:9902` (`permission.bash` was `Null`, expected `deny`; its
  saved inline content explicitly allowed `bash`).

The corrected ordinary-reviewer permission tests are not claimed to pass
here. Root must rerun the exact focused tests, including
`cargo test --offline --locked --lib providers::tests::opencode_reviewer_without_native_skills_uses_frozen_inline_environment`
and the affected ACP, enforcement and ordering tests, before sign-off; any
unrun suites remain unclaimed. Ordinary bot/chat native skill loading remains
a separate acceptance gate and is not established by this Council correction.

Live validation remains a separate mandatory status. The historical issue #126
owner-approved `not_run — user-deferred` stage gate covers that earlier S3
delivery and does not waive PR #268. For PR #268, actual installed Linux
Council execution with the real Code Review package and two distinct
authorized reviewer sessions, verified native skill receipt,
feedback/corrections and a recorded result is a mandatory remaining live gate
now and remains `HOLD / not_run`; it is not evidence for AC-11, AC-15, AC-16,
AC-17 or AC-22. Config, preview or static test results are not live Council
receipt evidence, and this document does not claim unrun Rust suites or live
Council validation passed. No arbitrary skill scripts are executed, and the
automated cases do not prove methodology-dependent behavior.
