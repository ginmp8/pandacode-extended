# Dependency audit — January 2027

## Scope and inspected revision

This record documents a read-only dependency and audit-coverage verification of the Extended checkout on branch `hr01/94-dep-audit-20270102-0155` at commit `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d`. It verifies resolved package versions, matches the named advisories against authoritative public sources, reviews CI audit gates, confirms the status of the vendored mobile `deepmerge` fork, and records exact local validation results.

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

## Confirmed clear vs unverified

Confirmed clear:

- All locked `ws` resolutions (`7.5.16` at three mobile locations and `8.23.4` in mobile and relay) are outside all four `ws` advisory affected ranges.
- `src-tauri/Cargo.lock` resolves `zbus` `5.19.3`, `zvariant` `5.15.2`, and `zip` `9.5.1`, each within the fixed range for the corresponding RustSec advisories.
- Local `npm audit --prefix <dir> --audit-level=low` reported `found 0 vulnerabilities` with exit status `0` for root, website, mobile, and relay after network access recovered.
- Read-only lockfile assertions passed 14/14 checks covering `ws` resolutions, mobile overrides, relay resolution, Cloudflare manifest override, Cargo.lock versions, and absence of the deepmerge override.
- Base CI run [53239744841](https://github.com/ginmp8/pandacode-extended/actions/runs/53239744841) on `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d` reports both `Dependency audit (npm lockfiles)` and `RustSec audit (Cargo.lock)` completed with conclusion `success` (verified through the GitHub Actions API).

Unverified or limited:

- The Cloudflare sandbox Worker has no committed lockfile. Its manifest pins `miniflare.ws` to `8.23.4`, but the resolved dependency graph cannot be confirmed from the checkout. CI regenerates a lockfile with `npm install --package-lock-only` before auditing on Ubuntu; that boundary was not executed locally because it would create an untracked lockfile.
- Local `cargo audit` was not run: the task explicitly forbids heavy Rust builds/`cargo install`. Rust advisory matching relies on authoritative advisory pages, `Cargo.lock` inspection, and the base CI `RustSec audit` result.
- Full `npm test` could not pass in this checkout because root `node_modules` is absent and several tests also rely on Node `stripTypeScriptTypes(..., { mode: 'transform' })`, which this runtime rejects. The failure population is unrelated to these documentation files; targeted documentation/registry tests passed.
- No blanket local scan for unrelated unmaintained or yanked crates/packages was performed beyond the named advisories and the available lockfile checks.

## CI audit coverage

`.github/workflows/ci.yml` defines two dedicated audit jobs on `ubuntu-latest` with read-only workflow permissions (`contents: read`, lines 7–8):

- **`dependency-audit`** (`ci.yml:15-36`, `timeout-minutes: 15`): audits root `.` (`npm audit --audit-level=low`, lines 24–25), `website` (`npm audit --prefix website --audit-level=low`, lines 26–27), `mobile` (`npm audit --prefix mobile --audit-level=low`, lines 28–29), and `relay` (`npm audit --prefix relay --audit-level=low`, lines 30–32; this step has `if: ${{ always() }}` so it still runs after an earlier failure). The Cloudflare worker step (lines 33–36) is explicitly labeled `unlocked boundary`: it runs `npm install --prefix src-tauri/src/cloud/cloudflare_worker --package-lock-only --ignore-scripts --no-audit --no-fund` and then `npm audit --prefix src-tauri/src/cloud/cloudflare_worker --audit-level=low`.
- **`rust-dependency-audit`** (`ci.yml:38-50`, `timeout-minutes: 25`): installs pinned `cargo-audit` `0.22.2` with `--locked` and runs `cargo audit --file src-tauri/Cargo.lock`.

No audit gate is disabled or weakened. `relay` uses `always()` only to ensure its audit still executes after earlier failures; the job still fails on a non-zero audit result. Only `ci.yml` contains audit commands; the release and mobile release workflows contain install/build steps but no separate audit gate. Audit jobs run on Ubuntu only.

`packages/npx` declares no external dependencies and has no lockfile; it is not covered by a separate audit command, which is not an external-dependency gap. The Cloudflare Worker boundary remains the one unlocked npm resolution path.

## Deepmerge fork status

`mobile/vendor/extended/deepmerge` is preserved: it contains `package.json` (`deepmerge` version `4.3.2-extended.1`, private, MIT), `index.js`, `index.d.ts`, `is-mergeable-object.js`, `README.md`, and `LICENSE`, derived from upstream `deepmerge` 4.3.1 plus `is-mergeable-object` 1.1.0.

It is **not wired into the current mobile dependency graph**:

- `mobile/package.json` has no `overrides.deepmerge`.
- `mobile/package-lock.json` has no `node_modules/deepmerge` entry and no dependency referencing `deepmerge`.
- `mobile/tests/dependency-security.test.ts:90-106` intentionally asserts `overrides.deepmerge === undefined` and that no `node_modules/deepmerge` or package dependency on `deepmerge` exists, following the official Expo SDK 58 patch (`expo` 58.0.26, `@expo/cli` 58.1.27, `tinyglobby` 0.2.17) that removed the vulnerable `glob`/`deepmerge` path.
- `mobile/vendor/extended/deepmerge/README.md:11-12` still claims `mobile/package.json` uses `overrides.deepmerge` pointing to `file:./vendor/extended/deepmerge`; that documentation is stale.

Residual risk: the vendored fork is currently dead code retained for provenance, and its README overstates its installation status. It is not an active dependency and does not currently introduce a dependency-tree exposure. No vendor file or manifest was changed by this audit.

## Residual risks

- **Cloudflare sandbox Worker unlocked boundary:** no committed lockfile means dependency resolution is regenerated during CI and can drift between runs; only the `miniflare.ws` override is pinned in the manifest. Local resolution was not verified.
- **macOS/audit-platform coverage:** both audit jobs run only on `ubuntu-latest`. Base CI run `53239744841` had macOS jobs still queued at inspection (including macOS Rust Clippy, macOS Computer use, and macOS Panda Router ONNX parity), so macOS-specific audit verification was not established locally. The audit remediation is platform-independent lockfile evidence, but no macOS audit job exists.
- **Local execution limits:** early local worker attempts failed audit with DNS `EAI_AGAIN`; the final local retries succeeded with 0 vulnerabilities. `cargo audit` was not run locally and full `npm test` is not green in this checkout because dependencies are not installed and the Node runtime rejects `stripTypeScriptTypes` `transform` mode. Targeted docs tests passed.
- **Deepmerge stale documentation/dead vendored fork:** preserved but unwired; its README still describes an active override. The fork should be either removed or re-evaluated only if a future tree re-introduces `deepmerge`; no change was made here.
- **Unmaintained/yanked warnings:** the named advisory pages did not report unmaintained or missing-fix warnings, but no exhaustive cargo/npm advisory database scan was run locally. Base CI `RustSec audit` and npm lockfile audit passed on the inspected commit.

## Validation evidence

Commands and observed results:

- `npm audit --prefix . --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- `npm audit --prefix website --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- `npm audit --prefix mobile --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- `npm audit --prefix relay --audit-level=low` → `found 0 vulnerabilities`, exit `0`.
- Early read-only worker attempts for the same four commands exited `1` with `getaddrinfo EAI_AGAIN registry.npmjs.org` and `npm error audit endpoint returned an error`; the retries above succeeded after DNS recovery. No local result is claimed from the failed attempts.
- Read-only Node lockfile assertion script (14 checks: root/website no `ws`; mobile `ws` exactly `7.5.16` × 3 and `8.23.4` × 1 plus overrides; relay `ws` `8.23.4`; Cloudflare no lockfile with `miniflare.ws` `8.23.4`; Cargo.lock versions for `rustls`, `rustls-webpki`, `webpki-root-certs`, `webpki-roots`, `zip`, `zbus`, `zvariant`; deepmerge override absent and no lock entry/dependency) → `RESULT pass=14 fail=0 exit=0`.
- `node --test tests/agents-md.test.mjs tests/db-benchmarks-doc.test.mjs` → tests `26`, pass `26`, fail `0`, exit `0`.
- `npm test` → tests `2234`, pass `2142`, fail `51`, exit `1`. Failures are environment/dependency availability issues in this checkout (missing root `node_modules` packages such as `typescript`, `vite`, `@playwright/test`, `@tauri-apps/api`, `material-icon-theme`, and Node `stripTypeScriptTypes` `mode: 'transform'` rejection), not failures caused by documentation edits. No tests were filtered by the `npm test` script.
- `npx tsc --noEmit` was not run because no TypeScript file changed.
- Read-only GitHub Actions API check: `curl -sS "https://api.github.com/repos/ginmp8/pandacode-extended/actions/runs/53239744841/jobs?per_page=100"` returned `head_sha` `71b6cb5b7cd5e1a2e56c69fd079fd9dd233ae48d`; `Dependency audit (npm lockfiles)` = `completed` / `success`; `RustSec audit (Cargo.lock)` = `completed` / `success`; several macOS jobs were still `queued` at inspection.
- Working tree was clean before writing these documentation files; only `docs/extended/README.md` and `docs/extended/dependency-audit-2027-01.md` are added/changed by this record.
