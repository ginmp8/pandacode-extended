# PandaCode 0.3.167 - unverified reconciliation candidate

**Test installation only. Not a verified release, not an upstream parity claim, and not eligible for publication or automatic updates.**

- Application/build version: 0.3.167.
- Last fully verified upstream baseline: 0.3.108.
- Frozen upstream source: `fe7ba20bf34d744d128eed874fe1e961610ad5c6` (PR #119).
- Upstream release pin: `ff89bb77cf4feda5259ccc3cbdee24aed1b826e2`.
- Destination: PR #155; integration draft: PR #163.
- The five desktop manifests and lockfiles are byte-identical to the frozen 0.3.167 source after changing only the six application identity fields. All 211 upstream release-note blobs and the release-date blob remain unchanged.
- Functional reconciliation and exact-commit CI/native installer acceptance remain incomplete. Known pending groups include remote registry/authorization, queue hold/Undo, and model-effort/worker integration.

Use a disposable test environment and back up application data before installing. Do not distribute this artifact as a stable release. Production updater signing and GitHub Release publication are disabled for this candidate.
