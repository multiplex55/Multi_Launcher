# Virtual Desktop Plugin Settings

G24 owns `plugin-settings-virtual-desktop`. Settings → Plugins → Virtual Desktop opens the built-in callback. It uses checked native desktop IDs and a retained snapshot. Virtual desktop commands in launcher results remain a separate dispatch path.

| Criterion | Source-backed behavior |
| --- | --- |
| VD-SETTINGS-01 | Preserve launch timeout, opt-in auto-switch rules, enabled/executable/path/title/class fields, exact target GUID and unresolved, empty and failure states. Load the desktop list on demand and refresh explicitly. |
| VD-SETTINGS-02 | Empty or disabled rules start no worker. Applied valid settings and enabled plugin reconcile one runtime. Native effect commands revalidate desktop or workspace identity. Use a fake desktop source for effect tests. |

Select `settings_desktop_dropdown_is_on_demand_not_polled_each_frame`, `rule_runtime_requires_plugin_enablement_and_stops_on_disable_and_drop`, `workspace_binding_actions_use_stable_workspace_id_and_resolved_desktop_guid` and `stale_binding_never_retargets_by_cached_name`. Native and GPUI remain pending.

GPUI source adds checked sparse settings, on-demand desktop snapshots and stable legacy rule identity preservation. Live rule runtime reconciliation and native acceptance remain pending. [Verification](../VALIDATION_LOG.md#hotkey-directory-and-specialized-settings)

GPUI retains the rule runtime and reconciles canonical settings across startup, membership, save and reload. Disable and shutdown retire the runtime. Coalesced effects and revocation preserve authority, with failure and unavailable status surfaced. Native acceptance remains pending. [Verification](../VALIDATION_LOG.md#directory-projection-and-virtual-desktop-runtime)

Checked search covers list, current, next, previous and switch with ordered GUID snapshots and same-session effects. Additional commands remain pending. [Verification](../VALIDATION_LOG.md#data-health-and-virtual-desktop-search)

Window list, details and move use checked catalog and native identity receipts. Create, close, rename, launch and bind remain open. [Verification](../VALIDATION_LOG.md#inspector-labels-and-virtual-desktop-windows)

Create, close and rename use checked same-session desktop identities. Launch and bind remain open. [Verification](../VALIDATION_LOG.md#graph-settings-and-virtual-desktop-mutations)

Launch uses checked child identity, bounded discovery and move/follow receipts. Bind/unbind awaits a retained workspace draft owner. [Verification](../VALIDATION_LOG.md#timer-sound-and-virtual-desktop-launch)

Bind/unbind uses retained workspace draft authority and checked desktop snapshots, including hidden operation. [Verification](../VALIDATION_LOG.md#regex-oversized-drafts-and-workspace-bindings)

Move Active and Follow publish stock rows for the exact captured prior foreground HWND, PID, TID and process birth under the current visibility revision. The one-shot checked service moves to the stable desktop GUID and guards follow separately. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-child-hosting-and-virtual-desktop-move-active)
