# Calendar

G23 owns `calendar`. Exact `cal` opens the retained calendar on the current local day. The typed Calendar action may update view state. Event drafts and Details use their own retained child owners.

| Criterion | Source-backed behavior |
| --- | --- |
| CALENDAR-01 | Preserve date selection, month navigation, Today, keyboard movement and available Day/Week agenda modes with local instances. Maintain independent view state and current presentation. |
| CALENDAR-02 | Route Add/Enter to the editor with the exact day or occurrence. Agenda action opens [Event Details](calendar-event-details.md). Retain live dirty child and current parent identity across rehost. |

Select `calendar_jump_focus_then_enter_changes_month_once`, `detached_calendar_retains_occurrence_and_saves_and_deletes_only_on_accepted_passes` and `calendar_parent_open_promotes_live_editor_without_replacing_draft`. `G23-EGUI-CALENDAR-TODO` verifies native Day view and the exact agenda handoff. Other native controls and GPUI remain pending.

## GPUI Day and Week agendas and Calendar search

The retained `cal` agenda shows canonical events for the selected day or the seven local dates starting on the selected date. Windows replay matched the Day and Week rows and exact Details, including the date change when opening an occurrence later in the week. The checked Omni routes use the stock Calendar Open, Search, Upcoming and generated date Jump actions. Open and Jump update view state through the shared checked writer. The month grid, complete presentation and authoring remain open. [Omni Calendar checkpoint](../CHECKPOINTS.md#p006-checked-omni-calendar-and-day-agenda) · [Paired Day and Week evidence](../evidence/visual/calendar/README.md)

## Retained authoring

Ordinary create, edit, delete and duplicate now route through checked owners. Stable semantic and index IDs support retained drafts and modal state. Native editor and recurrence interaction and visual acceptance remain pending. [Validation receipt](../VALIDATION_LOG.md#calendar-authoring-and-mkmacro-window-actions)

## Native parent hosting checkpoint

The retained Calendar parent can Pop Out and Dock while preserving the current session, prefills and drafts. Host and mount receipts guard reveal and close, including checked Calendar navigation. Independent event child hosting remains pending. Focused verification passed after interface corrections. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#cold-theme-settings-and-calendar-rehosting)

## Independent Calendar child hosting

The retained parent agenda owns independent editor and details child hosts. Child mount, exact occurrence, draft rebinding, admission and retirement are checked. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-child-hosting-and-virtual-desktop-move-active)

## Checked Calendar membership

Direct Calendar membership changes wait for live and retiring presentations and pending work. Stale direct Search, pinned and radial receipts are fenced by the membership epoch. Omni, Dashboard and Date Studio retain independent access to the shared Calendar owner. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-membership-and-recycle-bin)

The paired replay matched Dec 14 → Right → Enter and Dec 31 → Page Down → Enter after explicitly focusing the starting cell. The earlier first-arrow discrepancy without an explicit starting cell remains unresolved. [B01 replay](../VALIDATION_LOG.md#b01-pad-controls-and-file-review)
