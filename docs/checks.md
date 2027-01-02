# Preview worktree checks

In the desktop app, select a local task and open Settings → Agents → Harnesses → Preview checks. Click again to refresh. This reads the selected checkout’s `.pandacode/checks.json` on demand. Nothing runs, and a proposal provides no approval or test evidence. The separate Project checks after turns setting ignores this file.

```json
{
  "version": 1,
  "enabled": true,
  "gates": [
    { "id": "web", "runner": "npm-test", "cwd": "frontend", "timeoutSeconds": 60 },
    { "id": "api", "runner": "dotnet-test", "cwd": "backend", "timeoutSeconds": 90 }
  ]
}
```

Use a regular UTF-8 file up to 16 KiB. Only the fields and runner names shown are supported. An enabled manifest requires 1–16 gates. Set `enabled` to false with an empty gates array to disable discovery. IDs are unique, case-sensitive and 1–48 ASCII letters, digits, underscores or hyphens. Timeouts are whole seconds from 1 through 600. Use `.` for the root or an existing slash-separated directory up to 240 characters using the same characters as IDs plus dots. No trailing dots, traversal, links or junctions.

SHA-256 covers the exact bytes read. Clean and edited compare those bytes with the manifest blob ID in the HEAD tree, independent of staging. The reader supports detached or loose branch HEADs and bounded loose SHA-1 commit and tree objects. Missing, packed, unsupported or changing metadata can leave HEAD or status unknown. No cached status is used.
