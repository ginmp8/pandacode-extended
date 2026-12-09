| Copy | v0.3.165 (s) | v0.3.171 (s) | v0.3.172 candidate (s) |
| --- | --- | --- | --- |
| cold | 0.924 | 0.902 | 0.981 |
| warm | 0.724 | 0.739 | 0.750 |

| Baseline | Faster | Clear wins | Slower | No significant change | 1-minute load |
| --- | --- | --- | --- | --- | --- |
| `v0.3.129` | 44 | 42 | 6 | 4 | 1.5–5.3 |
| `v0.3.165` | 2 | 1 | 5 | 47 | 1.5–6.5 |
| `v0.3.171` | 2 | 0 | 9 | 43 | 1.6–7.3 |

| Operation | v0.3.129 (ms) | v0.3.172 candidate (ms) | Speedup |
| --- | --- | --- | --- |
| `startup_open_reopen` | 6.451 | 2.509 | 2.57× |
| `startup_open_recovery` | 67.024 | 37.478 | 1.79× |
| `sidebar_sessions_and_reconcile` | 2.614 | 0.601 | 4.35× |
| `agents_dock_snapshot` | 2.682 | 0.687 | 3.91× |
| `thread_open_message_page` | 0.296 | 0.157 | 1.88× |
| `prompt_activity_calendar` | 10.365 | 1.441 | 7.20× |
| `turn_end_finish_tools_and_subagents` | 2.222 | 0.274 | 8.10× |
| `turn_changes_persist_merged_team` | 25.195 | 1.232 | 20.4× |
