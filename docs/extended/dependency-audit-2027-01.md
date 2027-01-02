# Dependency audit — January 2027

## Scope and inspected revision

This record documents a read-only dependency and audit-coverage verification of the Extended checkout on branch `hr01/94-dep-audit-20270102-0155` at commit `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d`. It verifies resolved package versions, matches the named advisories against authoritative public sources, reviews CI audit gates, inventories build and delivery inputs for the audit-gated workflows, confirms the status of the vendored mobile `deepmerge` fork, and records exact local validation results.

No dependency manifest, lockfile, CI workflow, test, or vendored file was changed. No speculative dependency bump was made; no unresolved actionable vulnerability was found for the locked resolutions inspected.

Inspected sources:

- Root `package.json` and `package-lock.json`
- `website/package.json` and `website/package-lock.json`
- `mobile/package.json` and `mobile/package-lock.json`
- `relay/package.json` and `relay/package-lock.json`
- `packages/npx/package.json` and installer entry files
- `src-tauri/src/cloud/cloudflare_worker/package.json` (no committed lockfile)
- `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock`
- `.github/workflows/ci.yml` and the other workflow files for audit gates
- `mobile/vendor/extended/deepmerge/` and `mobile/tests/dependency-security.test.ts`

Advisory metadata was checked against GitHub Advisory / OSV records for the `ws` advisories and the RustSec advisory pages for the RustSec entries. Public network access from this environment was intermittent: early `npm audit` attempts failed DNS resolution (`EAI_AGAIN`), while later retries and authoritative page reads succeeded. The failed attempts and successful retries are recorded under [Validation evidence](#validation-evidence).

## Resolved versions by workspace

### npm workspaces

| Workspace | `ws` resolution | Evidence / notes |
| --- | --- | --- |
| root `.` | none | No `ws` declaration or resolved `node_modules/ws` entry in `package-lock.json`. |
| `website` | none | No `ws` declaration or resolved `node_modules/ws` entry in `website/package-lock.json`. |
| `mobile` | `7.5.16` × 3 and `8.23.4` × 1 | `node_modules/ws` is `7.5.16`; nested Metro and React Native dev-middleware entries under `@expo/cli` are `7.5.16`; `node_modules/@expo/cli/node_modules/ws` is `8.23.4`. `mobile/package.json` overrides `ws@7.x` to `7.5.16` and `ws@8.x` to `8.23.4`. |
| `relay` | `8.23.4` | `relay/package.json` declares `ws` as `^8.23.4`; `relay/package-lock.json` resolves a single `node_modules/ws` at `8.23.4`. |
| `packages/npx` | none | No `dependencies` or `devDependencies`; no lockfile. Entry files use Node built-ins. No separate audit gate is needed, though it is not separately audited. |
| `src-tauri/src/cloud/cloudflare_worker` | not resolved in checkout; manifest override `miniflare.ws = 8.23.4` | No committed lockfile exists. Declared dependencies are `@cloudflare/sandbox` `1.0.3`; dev dependencies `@cloudflare/workers-types` `^5.20261008.1`, `typescript` `^6.0.3`, `wrangler` `4.156.0`; the `ws` override is declarative until CI regenerates the lockfile. |

The mobile, relay, root and website lockfiles are the only tracked lockfiles outside `node_modules`. `mobile/package.json` lines 88–89 contain the effective `ws` major-line overrides.

### Rust (`src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`)

| Package | Direct declaration in `Cargo.toml` | Resolved version(s) in `Cargo.lock` | Notes |
| --- | --- | --- | --- |
| `rustls` | `0.23.46`, `default-features = false`, features `ring`, `std`, `tls12` | `0.23.46` | TLS backend dependency. |
| `rustls-webpki` | transitive | `0.103.16` | Singular lock entry. |
| `webpki-roots` | `0.26` | `0.26.11` and `1.0.11` | Two lock entries; `0.26.11` depends on `1.0.11`. |
| `webpki-root-certs` | transitive | `1.0.11` | Pulled via `rustls-platform-verifier` `0.7.0`. |
| `zip` | `=9.5.1`, `default-features = false`, features `deflate` | `9.5.1` | Pinned direct dependency. |
| `zbus` | transitive | `5.19.3` | Singular lock entry; also `zbus_macros` `5.19.3`. |
| `zvariant` | transitive | `5.15.2` | Singular lock entry; `zvariant_derive` `5.15.1` is present. |

Additional observed lock entries include `rustls-pki-types` `1.15.1` and `ring` `0.17.14`. No duplicate versions were found for the named Rust packages except `webpki-roots` (`0.26.11` and `1.0.11`).

## Advisory mapping

Status `Clear` means the locally resolved locked version is outside the advisory's affected ranges or satisfies the fixed range. `ws` status applies to the locked `7.5.16` and `8.23.4` resolutions; the Cloudflare worker has no committed resolution and is separately marked unverified.

| Advisory | Package | Resolved version(s) | Affected range | Fixed range / version | Severity | Status |
| --- | --- | --- | --- | --- | --- | --- |
| [GHSA-rx28-c24h-x234](https://github.com/advisories/GHSA-rx28-c24h-x234) (CVE-2026-162253) | `ws` | mobile `7.5.16`, `8.23.4`; relay `8.23.4` | `<5.2.9`; `>=6.0.0 <6.2.8`; `>=7.0.0 <7.5.15`; `>=8.0.0 <8.23.2` | `5.2.9`, `6.2.8`, `7.5.15`, `8.23.2` | High (CVSS 7.5) | Clear for locked resolutions |
| [GHSA-w7p6-25gg-jppr](https://github.com/advisories/GHSA-w7p6-25gg-jppr) (CVE-2026-162252) | `ws` | mobile `7.5.16`, `8.23.4`; relay `8.23.4` | `>=5.0.0 <5.2.9`; `>=6.0.0 <6.2.8`; `>=7.0.0 <7.5.15`; `>=8.0.0 <8.23.2` | `5.2.9`, `6.2.8`, `7.5.15`, `8.23.2` | High (CVSS 7.5) | Clear for locked resolutions |
| [GHSA-8862-65x6-997w](https://github.com/advisories/GHSA-8862-65x6-997w) (CVE-2026-162250) | `ws` | mobile `7.5.16`, `8.23.4`; relay `8.23.4` | `>=2.0.0 <5.2.10`; `>=6.0.0 <6.2.9`; `>=7.0.0 <7.5.16`; `>=8.0.0 <8.23.4` | `5.2.10`, `6.2.9`, `7.5.16`, `8.23.4` | High (CVSS 7.5) | Clear for locked resolutions |
| [GHSA-25qv-j4h4-x525](https://github.com/advisories/GHSA-25qv-j4h4-x525) (CVE-2026-162251) | `ws` | mobile `7.5.16`, `8.23.4`; relay `8.23.4` | `>=2.0.0 <5.2.10`; `>=6.0.0 <6.2.9`; `>=7.0.0 <7.5.16`; `>=8.0.0 <8.23.4` | `5.2.10`, `6.2.9`, `7.5.16`, `8.23.4` | High (CVSS 7.5) | Clear for locked resolutions |
| [RUSTSEC-2026-0752](https://rustsec.org/advisories/RUSTSEC-2026-0752.html) (GHSA-jpqc-cvpm-8cx4) | `zbus` | `5.19.3` | Not separately enumerated on the RustSec page; `<2.0.0` unaffected | `^5.19.3`, `>=6.12.0` | Medium (CVSS 5.5) | Clear |
| [RUSTSEC-2026-0740](https://rustsec.org/advisories/RUSTSEC-2026-0740.html) (GHSA-v9rf-3vmw-55xv) | `zbus` | `5.19.3` | Not separately enumerated on the RustSec page | `^5.19.2`, `>=6.10.0` | Medium (CVSS 5.5) | Clear |
| [RUSTSEC-2026-0741](https://rustsec.org/advisories/RUSTSEC-2026-0741.html) (GHSA-v9rf-3vmw-55xv) | `zvariant` | `5.15.2` | Not separately enumerated on the RustSec page | `>=5.15.2` | Medium (CVSS 5.5) | Clear |
| [RUSTSEC-2026-0367](https://rustsec.org/advisories/RUSTSEC-2026-0367.html) (GHSA-vv5m-jxxh-4627) | `zip` | `9.5.1` | Not separately enumerated on the RustSec page | `>=9.0.0` | High (CVSS 7.3) | Clear |
| [RUSTSEC-2026-0368](https://rustsec.org/advisories/RUSTSEC-2026-0368.html) (GHSA-4v9h-p7m9-rh26) | `zip` | `9.5.1` | Record describes affected `9.0.0-pre2` behavior; page lists patched range only | `>=9.0.0` | Not listed (no CVSS) | Clear |
| [RUSTSEC-2026-0369](https://rustsec.org/advisories/RUSTSEC-2026-0369.html) (GHSA-4684-h2q9-2vcp) | `zip` | `9.5.1` | Not separately enumerated on the RustSec page | `>=9.0.0` | Critical (CVSS 9.1) | Clear |

No fetched advisory record indicated an unmaintained-package warning or a missing fixed release for the affected package. The `RUSTSEC-2026-0368` entry has no CVSS score listed and is fixed at `>=9.0.0`.

## Confirmed clear, unqualified risks and unverified areas

All advisory mappings, local npm audit results, lockfile assertion results, and the 26 documentation tests recorded in this record are author-run checks in this checkout, not independent reruns by another party or by a separate CI job on this commit. This record does not claim exhaustive assurance.

### Confirmed clear (author-run / static checks)

- All locked `ws` resolutions (`7.5.16` at three mobile locations and `8.23.4` in mobile and relay) are outside all four `ws` advisory affected ranges.
- `src-tauri/Cargo.lock` resolves `zbus` `5.19.3`, `zvariant` `5.15.2`, and `zip` `9.5.1`, each within the fixed range for the corresponding RustSec advisories.
- Local `npm audit --prefix <dir> --audit-level=low` reported `found 0 vulnerabilities` with exit status `0` for root, website, mobile, and relay after network access recovered (author-run).
- Read-only lockfile assertions passed 14/14 checks covering `ws` resolutions, mobile overrides, relay resolution, Cloudflare manifest override, Cargo.lock versions, and absence of the deepmerge override (author-run).
- Base CI run [53239744841](https://github.com/ginmp8/pandacode-extended/actions/runs/53239744841) on `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d` reports both `Dependency audit (npm lockfiles)` and `RustSec audit (Cargo.lock)` completed with conclusion `success` (verified through the GitHub Actions API).

### Unqualified / not verified (open risk, not resolved)

- **Cloudflare sandbox Worker unlocked npm resolution — unqualified / not verified, open risk, not resolved:** the Worker has no committed lockfile. Its manifest declares `miniflare.ws` `8.23.4`, but the resolved dependency graph cannot be confirmed from the checkout. CI regenerates a lockfile with `npm install --package-lock-only` before auditing on Ubuntu (`ci.yml:33-36`); that boundary was not executed locally because it would create an untracked lockfile. The `ws` override is declarative only and this input remains an open, unresolved risk rather than a cleared dependency.

### Other unverified or limited areas

- Local `cargo audit` was not run: the task explicitly forbids heavy Rust builds/`cargo install`. Rust advisory matching relies on authoritative advisory pages, `Cargo.lock` inspection, and the base CI `RustSec audit` result.
- Full `npm test` produced tests `2234` (`suites` `0`, pass `2142`, fail `51`, cancelled `0`, skipped `41`, todo `0`; `2142 + 51 + 41 = 2234`). The 51 failures were not compared against base commit `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d` and their root cause was not independently proven; observed failure messages mention missing root `node_modules` packages and Node `stripTypeScriptTypes` `mode: 'transform'` rejection. The failures were not attributed to these documentation changes. Targeted documentation/registry tests passed 26/26.
- No blanket local scan for unrelated unmaintained or yanked crates/packages was performed beyond the named advisories and the available lockfile checks.

## CI audit coverage

`.github/workflows/ci.yml` defines two dedicated audit jobs on `ubuntu-latest` with read-only workflow permissions (`contents: read`, lines 7–8):

- **`dependency-audit`** (`ci.yml:15-36`, `timeout-minutes: 15`): audits root `.` (`npm audit --audit-level=low`, lines 24–25), `website` (`npm audit --prefix website --audit-level=low`, lines 26–27), `mobile` (`npm audit --prefix mobile --audit-level=low`, lines 28–29), and `relay` (`npm audit --prefix relay --audit-level=low`, lines 30–32; this step has `if: ${{ always() }}` so it still runs after an earlier failure). The Cloudflare worker step (lines 33–36) is explicitly labeled `unlocked boundary`: it runs `npm install --prefix src-tauri/src/cloud/cloudflare_worker --package-lock-only --ignore-scripts --no-audit --no-fund` and then `npm audit --prefix src-tauri/src/cloud/cloudflare_worker --audit-level=low`.
- **`rust-dependency-audit`** (`ci.yml:38-50`, `timeout-minutes: 25`): installs pinned `cargo-audit` `0.22.2` with `--locked` and runs `cargo audit --file src-tauri/Cargo.lock`.

No audit gate is disabled or weakened. `relay` uses `always()` only to ensure its audit still executes after earlier failures; the job still fails on a non-zero audit result. Only `ci.yml` contains audit commands; the release and mobile release workflows contain install/build steps but no separate audit gate. Audit jobs run on Ubuntu only.

`packages/npx` declares no external dependencies and has no lockfile; it is not covered by a separate audit command, which is not an external-dependency gap. The Cloudflare Worker boundary remains the one unlocked npm resolution path.

## Build and delivery inventory

Inventory covers declared build and delivery inputs in `.github/workflows/ci.yml`, `.github/workflows/release.yml`, and `.github/workflows/mobile-release.yml`. Disposition meanings:

- **declaration verified:** declared version, SHA, checksum, or runner label confirmed in the checkout with cited file/line evidence.
- **Out-of-scope / excluded:** not part of the repository npm/Cargo lockfile vulnerability verdict, with the reason stated.
- **Unqualified / not verified (open risk, not resolved):** an input that remains unresolved and is not cleared by this audit.

This is a static inventory of workflow declarations and lockfile evidence; it does not audit the internal contents of GitHub-hosted runner images or unpinned platform tools.

### Pinned GitHub Actions

| Workflow | Action pin (full 40-character SHA) | Evidence | Disposition |
| --- | --- | --- | --- |
| `ci.yml`, `release.yml` | `actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09` | `ci.yml:20,43,57,81,129,181,210,230,246,284,301,318,341,363,404,437,512,576,599,637,725`; `release.yml:118,174,251,301,350` | declaration verified (full SHA pinned; v5.1.0 comments on representative uses) |
| `ci.yml`, `release.yml` | `actions/setup-node@a0853c24544627f65ddf259abe73b1d18a591444` | `ci.yml:21,58,82,130,182,211,231,247,285,302,319,342,364,407,438,513,577,600,638,726`; `release.yml:175` | declaration verified (full SHA pinned; v5.0.0) |
| `ci.yml`, `release.yml` | `dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87` | `ci.yml:44,461,516,579,602,641,681,729`; `release.yml:178` | declaration verified (full SHA pinned) |
| `ci.yml` | `Swatinem/rust-cache@6323deb102c322ba6fcbdcafc7e3dddab59af2b6` | `ci.yml:464,520,582,605,644,684,733` | declaration verified (full SHA pinned; v2.9.2) |
| `ci.yml`, `release.yml`, `mobile-release.yml` | `actions/upload-artifact@ea165f8d65b6e75b540449e92b4886f43607fa02` | `ci.yml:390,422`; `release.yml:227,283`; `mobile-release.yml:127` | declaration verified (full SHA pinned; v4.6.2) |
| `ci.yml` | `actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9` | `ci.yml:651` | declaration verified (full SHA pinned; v6.1.0) |
| `ci.yml`, `mobile-release.yml` | `actions/checkout@11d5960a326750d5838078e36cf38b85af677262` | `ci.yml:457,678`; `mobile-release.yml:40,150` | declaration verified (full SHA pinned) |
| `ci.yml`, `mobile-release.yml` | `actions/setup-node@49933ea5288caeca8642d1e84afbd3f7d6820020` | `ci.yml:458,679`; `mobile-release.yml:43` | declaration verified (full SHA pinned) |
| `release.yml`, `mobile-release.yml` | `actions/download-artifact@d3f86a106a0bac45b974a628896c90dbdf5c8093` | `release.yml:252,302,309,351,358`; `mobile-release.yml:153` | declaration verified (full SHA pinned) |

### Toolchains, SDKs and delivery tools

| Workflow | Input | Evidence | Disposition |
| --- | --- | --- | --- |
| `ci.yml`, `release.yml`, `mobile-release.yml` | Node.js major `22` | `ci.yml:23,60,84,132,183,212,232,249,287,304,321,344,366,409,440,459,514,578,601,639,680,727`; `release.yml:176`; `mobile-release.yml:45` | declaration verified (declared major confirmed) |
| All three workflows | Node.js `22.x` patch level and bundled npm version | `setup-node` only specifies `node-version: '22'`; no `packageManager` pin in `package.json` | Out-of-scope / excluded: `setup-node` resolves the latest `22.x` and npm is bundled with it; platform-managed tool version, not a lockfile-pinned dependency |
| `ci.yml`, `release.yml` | Rust toolchain `1.100.1` | `ci.yml:46,463,518,581,604,643,683,731`; `release.yml:180` | declaration verified (exact toolchain pinned) |
| `release.yml` | Release Rust target triples (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`) | `release.yml:181` with matrix rows `release.yml:146-152` | declaration verified (target list declared) |
| `ci.yml` | `cargo-audit` `0.22.2` | `ci.yml:48` (`cargo install cargo-audit --version 0.22.2 --locked`) | declaration verified (exact version and locked install) |
| `release.yml` | `syft` `1.55.0` and `grype` `0.121.0` with pinned SHA-256 checksums | `release.yml:246-249`; checksum verification at `release.yml:266`; job `continue-on-error: true` at `release.yml:243` | declaration verified (tool versions and checksums pinned); supplemental scan is non-blocking, not an audit gate (see residual risks) |
| `mobile-release.yml` | Expo SDK 58 / React Native `0.88.0`: `expo` `58.0.26`, `@expo/cli` `58.1.27`, `expo-router` `58.0.26`, `react-native` `0.88.0` | `mobile/package.json:10,27,38`; resolved in `mobile/package-lock.json:6718-6719,1340-1341,7089-7090,10455-10456`; `npx expo prebuild` at `mobile-release.yml:69` uses the project-local CLI | declaration verified (locked versions present) |
| `mobile-release.yml` | Xcode / iOS SDK (`-sdk iphoneos`) and CocoaPods (`pod install`) | `mobile-release.yml:91` and `mobile-release.yml:94-103` | Out-of-scope / excluded: runner-provided macOS Xcode/iOS SDK and CocoaPods are not version-pinned in the repository; platform toolchain outside the npm/Cargo lockfile audit |
| `ci.yml`, `release.yml` | Linux native build dependencies installed with `apt-get` | `ci.yml:529-530,743-744`; `release.yml:185-186` | Out-of-scope / excluded: Ubuntu repository packages installed at job runtime, not pinned or checksummed by this repository and not represented in npm/Cargo lockfiles |
| `release.yml` | Runner-provided `gh`, `jq`, `git`, and shell tools | Used in `release.yml:36-116` and release verification/publish steps | Out-of-scope / excluded: GitHub-hosted runner tooling, not repository dependency inputs |
| `mobile-release.yml` / delivery | `packages/npx` CLI payload | `packages/npx/package.json` has no `dependencies` or `devDependencies`; no lockfile | Out-of-scope / excluded from external-dependency audit: no external npm dependencies |

### Runner OS images and container coverage

| Workflow | Runner label / input | Evidence | Disposition |
| --- | --- | --- | --- |
| `ci.yml` | `ubuntu-latest`, `ubuntu-22.04`, `ubuntu-24.04`, `ubuntu-24.04-arm` | `ci.yml:17,40,54,78,126,172,202,222,431` (`ubuntu-latest`); `243,281,298,315,334,356,401,506` (`ubuntu-22.04`); `454` (`ubuntu-24.04`); `716` (`ubuntu-24.04-arm`) | declaration verified (declared runner labels present) |
| `ci.yml` | `windows-latest`, `windows-2022`, `windows-11-arm` | `ci.yml:573,596` (`windows-latest`); `711` (`windows-2022`); `714` (`windows-11-arm`) | declaration verified (declared runner labels present) |
| `ci.yml` | `macos-latest`, `macos-15-intel` | `ci.yml:633,675,707` (`macos-latest`); `709` (`macos-15-intel`) | declaration verified (declared runner labels present) |
| `release.yml` | `ubuntu-latest`, `ubuntu-22.04`, `ubuntu-24.04-arm` | `release.yml:23,241,294,338` (`ubuntu-latest`); `151` (`ubuntu-22.04`); `152` (`ubuntu-24.04-arm`) | declaration verified (declared runner labels present) |
| `release.yml` | `macos-latest`, `macos-15-intel`, `windows-2022`, `windows-11-arm` | `release.yml:146,148,149,150` | declaration verified (declared runner labels present) |
| `mobile-release.yml` | `macos-latest`, `ubuntu-latest` | `mobile-release.yml:29,139` | declaration verified (declared runner labels present) |
| All three workflows | Exact runner OS image build/digest (including floating `*-latest` labels) | No runner image digest or image build ID is pinned in any workflow | Out-of-scope / excluded: GitHub-hosted runner images are platform-managed and `*-latest` floats to new image builds; not a repository lockfile dependency |
| All three workflows | Container images (`container:` / `services:`) | No `container:` or `services:` keys exist in `ci.yml`, `release.yml`, or `mobile-release.yml` | Out-of-scope / excluded: no container image inputs are used; jobs run directly on GitHub-hosted runner VMs |

### Open risk not resolved by this audit

| Workflow / input | Evidence | Disposition |
| --- | --- | --- |
| Cloudflare sandbox Worker unlocked npm resolution (`src-tauri/src/cloud/cloudflare_worker/package.json`) | No committed Worker lockfile; `ci.yml:33-36` regenerates a lockfile with `npm install --package-lock-only --ignore-scripts --no-audit --no-fund` and then audits; manifest override `miniflare.ws` `8.23.4` is declarative | **Unqualified / not verified (open risk, not resolved):** resolution can drift between CI runs and cannot be confirmed from the checkout; local resolution was not verified and this audit does not clear it |

## Deepmerge fork status

`mobile/vendor/extended/deepmerge` is preserved: it contains `package.json` (`deepmerge` version `4.3.2-extended.1`, private, MIT), `index.js`, `index.d.ts`, `is-mergeable-object.js`, `README.md`, and `LICENSE`, derived from upstream `deepmerge` 4.3.1 plus `is-mergeable-object` 1.1.0.

It is **not wired into the current mobile dependency graph**:

- `mobile/package.json` has no `overrides.deepmerge`.
- `mobile/package-lock.json` has no `node_modules/deepmerge` entry and no dependency referencing `deepmerge`.
- `mobile/tests/dependency-security.test.ts:90-106` intentionally asserts `overrides.deepmerge === undefined` and that no `node_modules/deepmerge` or package dependency on `deepmerge` exists, following the official Expo SDK 58 patch (`expo` 58.0.26, `@expo/cli` 58.1.27, `tinyglobby` 0.2.17) that removed the vulnerable `glob`/`deepmerge` path.
- `mobile/vendor/extended/deepmerge/README.md:11-12` still claims `mobile/package.json` uses `overrides.deepmerge` pointing to `file:./vendor/extended/deepmerge`; that documentation is stale.

Residual risk: the vendored fork is currently dead code retained for provenance, and its README overstates its installation status. It is not an active dependency and does not currently introduce a dependency-tree exposure. No vendor file or manifest was changed by this audit.

## Residual risks

- **Cloudflare sandbox Worker unlocked boundary — unqualified / not verified (open risk, not resolved):** no committed lockfile means dependency resolution is regenerated during CI and can drift between runs; only the `miniflare.ws` override is declared in the manifest. Local resolution was not verified, and this audit does not clear the input.
- **macOS/audit-platform coverage:** both audit jobs run only on `ubuntu-latest`. Base CI run `53239744841` had macOS jobs still queued at inspection (including macOS Rust Clippy, macOS Computer use, and macOS Panda Router ONNX parity), so macOS-specific audit verification was not established locally. The audit remediation is platform-independent lockfile evidence, but no macOS audit job exists.
- **Local execution limits:** early local worker attempts failed audit with DNS `EAI_AGAIN`; the final local retries succeeded with 0 vulnerabilities. `cargo audit` was not run locally. Full `npm test` produced tests `2234` (`suites` `0`, pass `2142`, fail `51`, cancelled `0`, skipped `41`, todo `0`; `2142 + 51 + 41 = 2234`), exit `1`; the 51 failures were not compared against base commit `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d`, and their root cause was not independently proven. Observed failure messages mention missing root `node_modules` packages and Node `stripTypeScriptTypes` `mode: 'transform'` rejection; this is not a base-relative attribution. Targeted documentation/registry tests passed 26/26.
- **Deepmerge stale documentation/dead vendored fork:** preserved but unwired; its README still describes an active override. The fork should be either removed or re-evaluated only if a future tree re-introduces `deepmerge`; no change was made here.
- **Unmaintained/yanked warnings:** the named advisory pages did not report unmaintained or missing-fix warnings, but no exhaustive cargo/npm advisory database scan was run locally. Base CI `RustSec audit` and npm lockfile audit passed on the inspected commit.
- **Non-blocking release SBOM/Grype job:** `release.yml:243` sets `continue-on-error: true` on the supplemental `sbom` scan job; its pinned `syft`/`grype` tools and scan coverage do not gate release publication.

## Validation evidence

All commands below are author-run checks in this checkout, not independent reruns by another party. They do not claim exhaustive assurance.

Commands and observed results:

- `npm audit --prefix . --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- `npm audit --prefix website --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- `npm audit --prefix mobile --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- `npm audit --prefix relay --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- Early read-only worker attempts for the same four commands exited `1` with `getaddrinfo EAI_AGAIN registry.npmjs.org` and `npm error audit endpoint returned an error`; the retries above succeeded after DNS recovery. No local result is claimed from the failed attempts.
- Read-only Node lockfile assertion script (14 checks: root/website no `ws`; mobile `ws` exactly `7.5.16` × 3 and `8.23.4` × 1 plus overrides; relay `ws` `8.23.4`; Cloudflare no lockfile with `miniflare.ws` `8.23.4`; Cargo.lock versions for `rustls`, `rustls-webpki`, `webpki-root-certs`, `webpki-roots`, `zip`, `zbus`, `zvariant`; deepmerge override absent and no lock entry/dependency) → `RESULT pass=14 fail=0 exit=0`.
- `node --test tests/agents-md.test.mjs tests/db-benchmarks-doc.test.mjs` → tests `26`, pass `26`, fail `0`, exit `0` (author-run).
- `npm test` → tests `2234`, suites `0`, pass `2142`, fail `51`, cancelled `0`, skipped `41`, todo `0`, exit `1` (`2142 + 51 + 41 = 2234`). The 51 failures were not compared against base commit `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d` and their root cause was not independently proven. Observed failure messages mention missing root `node_modules` packages (`typescript`, `vite`, `@playwright/test`, `@tauri-apps/api`, `material-icon-theme`) and Node `stripTypeScriptTypes` `mode: 'transform'` rejection; this is not a proven base-relative cause and not attributed to these documentation edits. No tests were filtered by the `npm test` script.
- `npx tsc --noEmit` was not run because no TypeScript file changed.
- Read-only GitHub Actions API check: `curl -sS "https://api.github.com/repos/ginmp8/pandacode-extended/actions/runs/53239744841/jobs?per_page=100"` returned `head_sha` `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d`; `Dependency audit (npm lockfiles)` = `completed` / `success`; `RustSec audit (Cargo.lock)` = `completed` / `success`; several macOS jobs were still `queued` at inspection.
- Working tree was clean before writing these documentation files; only `docs/extended/README.md` and `docs/extended/dependency-audit-2027-01.md` are added/changed by this record.
