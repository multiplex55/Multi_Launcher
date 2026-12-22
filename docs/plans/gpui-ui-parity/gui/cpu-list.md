# CPU Usage List

G24 owns `cpu-list`, the read-only CPU Usage utility reached with a supported `info cpu list` count. The utility's geometry key is `cpu-usage`.

| Criterion | Source-backed behavior |
| --- | --- |
| CPU-LIST-01 | Sample current CPU and process use while open at the supported interval. Sort descending, limit to the requested count and preserve the per-logical-CPU display, scroll and Close. Reject malformed routes without dispatch. |

Five shared and seven launcher tests passed on exact Search, stock ranking, sampling and retirement. Paired Windows verified malformed omission, passive positive Search, and the zero-count open and Close path. Positive native ranking, collapse, exact placement and saved geometry remain open. The separate process launcher results have their own `ps`, `pss` and `psk` query/action semantics. [Paired Windows replay](../evidence/visual/cpu-list/README.md#paired-windows-zero-count-replay)

## SysInfo membership checkpoint

Pending or disabled SysInfo membership prevents CPU List admission. Transitions retire the exact mount and queued sampling ticket. Re-enable requires a fresh mount. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#sysinfo-membership-and-system-controls)
