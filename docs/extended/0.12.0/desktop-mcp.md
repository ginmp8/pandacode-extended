# Desktop MCP native pairing integration (draft)

This branch recovers the Windows desktop candidate on top of Extended development and wires the client-scoped pairing verifier from PR #182 into the named-pipe runtime. It is not an installable or accepted desktop feature.

## Runtime boundary

- The Windows named pipe is local-only and restricted to the current Windows account. Server checks verify the adapter process. The adapter verifies the running desktop executable and its account before forwarding any credential.
- The adapter sends a bounded, timed pairing frame to the native service before forwarding JSON-RPC. A verified, active pairing determines the client identity. The process fingerprint does not grant access or index new receipts. The host must protect the pairing credential and must not pass it in arguments, prompts or logs.
- Owner grants remain separate from authentication. Grant creation, tool admission and native session authorization reject legacy/revoked pairing identities. Revocation blocks new admission, clears grants and requests native Stop while preserving the client's receipt history. Owner grants require explicit capabilities and either selected registered projects or all current and future projects. Project creation and registration require the all-projects scope.
- The Store migration installs the pairing table transactionally beside the existing client/receipt tables. This draft must not be installed over a live profile without dedicated migration, provisioning, packaging and acceptability review.

## Current scope

The typed contract covers project listing/registration and creation, task listing, creation, configuration, status, submission and cancellation. The `get_task_results` operation reads ordered, bounded assistant previews only for the requesting client's own tasks. It reports truncation and a durable message-ID cursor; it does not expose user prompts or tool logs. Status reports native pending decisions without approving them. Project and task creation notify the main window to refresh its lists. Tool-specific authorization and native approval still apply. The old host fingerprint is retained only as transport provenance and test coverage. There is deliberately no automatic enrollment, grant promotion or direct arbitrary shell tool.

## Pairing in Windows Settings

In the native main window, open Settings → Feature controls. Turn on **Allow local desktop MCP clients**, enter a distinct client name and choose **Create pairing credential**. Enabling the listener is optional and separate from any grant. The desktop displays the client ID and credential once; configure them privately in the approved client's secret configuration. Do not copy them into task prompts, command history or logs. Hiding the details or leaving Settings clears the display; the desktop never reads the credential back from the database.

The new pairing has no permissions. In **Local MCP client permissions**, match the client ID and choose **Grant permissions**. Select the projects and actions the client needs. Granting access to all projects also covers future registrations, so prefer selected projects unless the client must register new ones. **Edit permissions** replaces the grant; reducing access requests a stop for all running tasks from this client, including tasks in projects it retains. A stop error does not undo the saved grant. You can **Revoke credential** even with the listener off. A revoked credential cannot be reused; create a new pairing if that client should return.

Enrollment and client management are unavailable in the browser and are not public MCP tools. Full Access is a separate owner grant (`fullAccess`) and must be explicitly requested as `mode: "full"`; the default remains `ask`. The current MCP admission mapping supports Codex and the native Claude Code/GLM/MiMo mappings; unverified harness combinations are denied. Pairing or generic task permissions alone do not grant Full Access. A project scope limits admission, not the operating-system authority of a Full Access harness. Native Token Saver Ultra is not proven, and no package or Rook-to-Windows launch is claimed. See issue #180 and PR #182 for the full acceptance criteria.

Before enabling on a real profile, validate the packaged Windows Settings and two-client transport, separate grants, resume/replacement workers, revocation, effective coordinator/worker settings, actual harness start and stable idempotency receipts.
