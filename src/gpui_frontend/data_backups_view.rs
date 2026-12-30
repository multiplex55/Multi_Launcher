//! Backups presentation for the retained Data & Recovery host.
//!
//! The host owns snapshot listing, refresh admission, selection persistence,
//! and the attached window lifecycle. This module only presents the current
//! list and forwards explicit creation, refresh and selection actions.

use super::data_health_host::jump::{Control, Paint};
use super::*;
use gpui_kit::base::{Radio, RadioGroup};
use multi_launcher::persistence::SnapshotRecord;
use std::rc::Rc;

const BODY_ID: &str = "data-backups-body";
const REFRESH_ID: &str = "data-backups-refresh";
const PENDING_ID: &str = "data-backups-pending";
const ERROR_ID: &str = "data-backups-error";
const LIST_ID: &str = "data-backups-list";
const GROUP_ID: &str = "data-backups-snapshot-group";

fn snapshot_radio(id: &str, selected: Option<&str>) -> (ElementId, bool) {
    (
        format!("data-backups-snapshot-radio-{id}").into(),
        selected == Some(id),
    )
}

/// Render the stock Backups snapshot list without owning service state or
/// mounting behavior. Snapshot order and selected identity come from the host.
pub(super) fn render_backups<FRefresh, FSelect>(
    rows: &[SnapshotRecord],
    selected_id: Option<&str>,
    busy: bool,
    error: Option<&str>,
    jump: &Paint,
    cx: &App,
    on_create: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    on_refresh: FRefresh,
    on_select: FSelect,
) -> AnyElement
where
    FRefresh: Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    FSelect: Fn(String, &mut Window, &mut App) + 'static,
{
    let palette = appearance::current(cx).palette;
    let select = Rc::new(on_select);

    let create = Button::new("data-backups-create")
        .label("Create backup")
        .small()
        .compact()
        .disabled(busy)
        .on_click(on_create);
    let refresh = Button::new(REFRESH_ID)
        .label("Refresh list")
        .small()
        .compact()
        .disabled(busy)
        .on_click(on_refresh);

    let mut toolbar = div()
        .id("data-backups-toolbar")
        .flex()
        .flex_wrap()
        .flex_shrink_0()
        .items_center()
        .gap_2()
        .child(jump.button(create, Control::BackupCreate, "Create backup", 4, !busy, cx))
        .child(jump.button(
            refresh,
            Control::BackupRefresh,
            "Refresh list",
            5,
            !busy,
            cx,
        ));
    if busy {
        toolbar = toolbar.child(Label::new("Backup worker is active…").id(PENDING_ID));
    }

    // The component group rewrites child focus IDs to their ordinal. The base
    // group retains each styled radio's manifest key when a list is reordered.
    let radios = RadioGroup::new(GROUP_ID)
        .flex()
        .flex_col()
        .gap_3()
        .aria_label("Backup snapshots")
        .children(rows.iter().enumerate().map(|(index, snapshot)| {
            let snapshot_id = snapshot.manifest.snapshot_id.clone();
            let label = snapshot_label(snapshot);
            let on_select = Rc::clone(&select);
            let (radio_id, checked) = snapshot_radio(&snapshot_id, selected_id);
            let label_id = format!("data-backups-snapshot-label-{snapshot_id}");
            let control = Control::Snapshot(snapshot_id.clone());
            let accessible = label.clone();

            let radio = Radio::new(radio_id)
                .checked(checked)
                .set_position(index + 1, rows.len())
                .accessibility_label(label.clone())
                .flex()
                .items_center()
                .gap(px(4.0))
                .min_h(px(24.0))
                .flex_shrink_0()
                .border_1()
                .rounded_sm()
                .border_color(gpui_kit::transparent_black())
                .focus_visible(move |style| style.border_color(appearance::to_hsla(palette.focus)))
                .on_change(move |_, _, window, app| on_select(snapshot_id.clone(), window, app))
                .child(
                    div()
                        .size(px(15.0))
                        .rounded_full()
                        .border_1()
                        .border_color(appearance::to_hsla(palette.control_border))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(checked, |ring| {
                            ring.child(
                                div()
                                    .size(px(9.0))
                                    .rounded_full()
                                    .bg(appearance::to_hsla(palette.accent)),
                            )
                        }),
                )
                .child(
                    Label::new(label)
                        .id(label_id)
                        .w_full()
                        .min_w(px(0.0))
                        .whitespace_normal(),
                );
            jump.radio(radio, control, &accessible, 6 + index as u64, true, cx)
        }));

    let list = div()
        .id(LIST_ID)
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .track_scroll(&jump.scroll)
        .child(radios);

    let mut body = div()
        .id(BODY_ID)
        .role(Role::Group)
        .aria_label("Backup snapshots")
        .size_full()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .child(toolbar);

    if let Some(error) = error {
        // Keep the failure visible and readable while preserving any prior
        // snapshot rows supplied by the host.
        body = body.child(
            Label::new(error.to_owned())
                .id(ERROR_ID)
                .w_full()
                .min_w(px(0.0))
                .text_color(appearance::to_hsla(palette.error))
                .whitespace_normal(),
        );
    }

    body.child(list).into_any_element()
}

fn snapshot_label(snapshot: &SnapshotRecord) -> String {
    format!(
        "{} — {:?} — {} stores",
        snapshot.manifest.snapshot_id,
        snapshot.manifest.status,
        snapshot.manifest.included.len()
    )
}

#[cfg(test)]
mod tests {
    use super::snapshot_radio;

    #[test]
    fn data_health_backups_radio_identity_and_selection_follow_manifest_after_reorder() {
        let project = |id| snapshot_radio(id, Some("older"));
        let before = ["newer", "older"].map(project);
        let after = ["latest", "newer", "older"].map(project);
        assert_eq!(before[1], after[2]);
        assert_eq!(before[0], after[1]);
        assert_ne!(before[1].0, after[1].0);
        assert!(after[2].1);
        assert!(!after[0].1 && !after[1].1);
    }
}
