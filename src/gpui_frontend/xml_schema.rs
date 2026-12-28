//! Local XSD validation controls and picker authority.
use super::xml_utility::XmlWorkspace;
use super::*;
use super::xml_jump::FormControl;
use std::{cell::RefCell, rc::Rc};
use multi_launcher::xml_schema_view::SchemaStatusTone;
use multi_launcher::xml_toolkit_session::{XmlParseStatus, XmlTreeStatus};

pub(super) fn pane_close_blocked(native_picker: bool) -> bool {
    native_picker
}
pub(super) fn loaded_source_may_focus(owned_focus_current: bool, root_foreground: bool) -> bool {
    owned_focus_current && root_foreground
}

pub(super) fn file_effect_pending(picker: bool, read: bool) -> bool {
    picker || read
}

pub(super) fn picker_launch_current(
    mount: &utility_mount::MountReceipt,
    source: u64,
    expected_source: u64,
    admission_open: bool,
    owner_current: bool,
) -> bool {
    mount.is_current() && source == expected_source && admission_open && owner_current
}

pub(super) fn picker_receipt_current(
    mount: &utility_mount::MountReceipt,
    live: bool,
    source: u64,
    expected_source: u64,
    schema_current: bool,
    host_current: bool,
) -> bool {
    mount.is_current() && live && source == expected_source && schema_current && host_current
}

fn status_style(tone: SchemaStatusTone, primary: Hsla, error: Hsla) -> (Role, Hsla) {
    match tone {
        SchemaStatusTone::Weak => (Role::Status, primary.opacity(0.65)),
        SchemaStatusTone::Normal => (Role::Status, primary),
        SchemaStatusTone::Error => (Role::Alert, error),
    }
}

fn path_text(path: Option<&std::path::Path>) -> SharedString {
    match path {
        Some(path) => format!("Selected XSD: {}", multi_launcher::xml_schema_view::bounded_path(path)).into(),
        None => "No local XSD selected.".into(),
    }
}

pub(super) fn render(view: &mut XmlWorkspace, jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<XmlWorkspace>) -> AnyElement {
    let theme = appearance::current(cx);
    let palette = theme.palette;
    let metrics = theme.metrics;
    let wrapped_text = |id: &'static str, role: Role, color: Hsla, text: SharedString| {
        div()
            .id(id)
            .role(role)
            .aria_label(text.clone())
            .when(role == Role::Label, |row| row.aria_value(text.clone()))
            .w_full()
            .min_w(px(0.))
            .flex_shrink_0()
            .whitespace_normal()
            .text_size(px(metrics.body_text_size))
            .line_height(px(metrics.line_height))
            .text_color(color)
            .child(text)
    };
    let primary = appearance::to_hsla(palette.primary_text);
    let error = appearance::to_hsla(palette.error);
    let (_, weak) = status_style(SchemaStatusTone::Weak, primary, error);
    let mount = view.tree_mount();
    let scope = super::xml_jump::Scope::new(view);
    let choose_mount = mount.clone();
    let clear_mount = mount.clone();
    let validate_mount = mount.clone();
    let snapshot = view.current_snapshot();
    let live = view.schema_live();
    let can_choose =
        live && !view.save_review_pending() && view.clipboard_available() && snapshot.is_some();
    let can_clear = live
        && snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.schema.selected_path.is_some());
    let can_validate = live
        && snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.schema.selected_path.is_some()
                && snapshot.parse == XmlParseStatus::Ready
                && matches!(snapshot.tree, XmlTreeStatus::Ready(_))
        });
    let stamp = snapshot.as_ref().and_then(|snapshot| {
        snapshot
            .revision
            .map(|source| (source, snapshot.schema.revision))
    });
    let mut panel = div()
        .id("xml-validation-panel")
        .w_full()
        .min_w(px(0.))
        // Both hosts already scroll the workspace. Keep the full wrapped height.
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(Label::new("XSD validation"))
        .child(
            div()
                .w_full()
                .min_w(px(0.))
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    view.host.jump.form_button(Button::new("xml-schema-choose")
                        .label("Choose local XSD…")
                        .disabled(!can_choose)
                        .tab_stop(can_choose)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if choose_mount.is_current() && scope.current_form(view) {
                                view.schema_choose(window, cx);
                            }
                        })), FormControl::Choose, can_choose, jump_draft.clone(), cx),
                )
                .child(
                    view.host.jump.form_button(Button::new("xml-schema-clear")
                        .label("Clear XSD")
                        .disabled(!can_clear)
                        .tab_stop(can_clear)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if clear_mount.is_current() && scope.current_form(view) {
                                if let Some((source, schema)) = stamp {
                                    view.schema_clear(source, schema, cx);
                                }
                            }
                        })), FormControl::Clear, can_clear, jump_draft.clone(), cx),
                )
                .child(
                    view.host.jump.form_button(Button::new("xml-schema-validate")
                        .label("Validate against XSD")
                        .disabled(!can_validate)
                        .tab_stop(can_validate)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if validate_mount.is_current() && scope.current_form(view) {
                                if let Some((source, schema)) = stamp {
                                    view.schema_validate(source, schema, cx);
                                }
                            }
                        })), FormControl::Validate, can_validate, jump_draft.clone(), cx),
                ),
        );
    let path = snapshot
        .as_ref()
        .and_then(|snapshot| {
            snapshot
                .schema
                .selected_path
                .as_ref()
                .map(|path| path.as_path())
        })
        .or_else(|| view.schema_path_draft());
    let color = if path.is_some() { primary } else { weak };
    panel = panel
        .child(wrapped_text("xml-schema-path", Role::Label, color, path_text(path)))
        .child(wrapped_text("xml-schema-policy", Role::Label, weak,
            "Resolution stays under the selected XSD folder and accepts relative xs:include and xs:import paths. Imports need an explicit schemaLocation; imports inside included files are unsupported. xsi:schemaLocation is ignored, and network or absolute references are never fetched.".into(),
        ));
    if let Some((message, tone)) = snapshot
        .as_ref()
        .and_then(|snapshot| multi_launcher::xml_schema_view::status_message(snapshot))
    {
        let (role, color) = status_style(tone, primary, error);
        panel = panel.child(wrapped_text("xml-schema-status", role, color, message.into()));
    }
    if view.schema_picker_pending() {
        panel = panel.child(wrapped_text("xml-schema-picker-pending", Role::Status, weak, "Choosing file…".into()));
    }
    panel.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::utility_mount::MountOwner;
    use super::{
        file_effect_pending, loaded_source_may_focus, pane_close_blocked, picker_launch_current,
        picker_receipt_current,
    };
    #[test]
    fn xml_schema_path_uses_the_same_bounded_text_for_display_and_accessibility() {
        assert_eq!(super::path_text(None).as_str(), "No local XSD selected.");
        let path = std::path::PathBuf::from(format!("{}private-tail.xsd", "é".repeat(600)));
        let text = super::path_text(Some(&path));
        let expected = format!("Selected XSD: {}", multi_launcher::xml_schema_view::bounded_path(&path));
        assert_eq!(text.as_str(), expected);
        assert!(!text.contains("private-tail"));
    }

    #[test]
    fn xml_schema_feedback_pairs_stock_tones_with_accessible_roles() {
        use super::{Role, SchemaStatusTone, status_style};
        use gpui_kit::gpui;
        let error = gpui::red();
        for primary in [gpui::white(), gpui::black()] {
            assert_eq!(
                status_style(SchemaStatusTone::Weak, primary, error),
                (Role::Status, primary.opacity(0.65))
            );
            assert_eq!(
                status_style(SchemaStatusTone::Normal, primary, error),
                (Role::Status, primary)
            );
            assert_eq!(
                status_style(SchemaStatusTone::Error, primary, error),
                (Role::Alert, error)
            );
        }
    }
    #[test]
    fn detached_read_allows_pane_close_and_focus_requires_same_owner_and_foreground() {
        assert!(pane_close_blocked(true));
        assert!(!pane_close_blocked(false));
        assert!(file_effect_pending(false, true));
        assert!(loaded_source_may_focus(true, true));
        assert!(!loaded_source_may_focus(false, true));
        assert!(!loaded_source_may_focus(true, false));
    }
    #[test]
    fn picker_or_read_holds_the_file_lifecycle_open() {
        assert!(!file_effect_pending(false, false));
        assert!(file_effect_pending(true, false));
        assert!(file_effect_pending(false, true));
    }
    #[test]
    fn delayed_picker_launch_requires_live_owner_mount_and_source() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        assert!(picker_launch_current(&mount, 7, 7, true, true));
        assert!(!picker_launch_current(&mount, 8, 7, true, true));
        assert!(!picker_launch_current(&mount, 7, 7, false, true));
        assert!(!picker_launch_current(&mount, 7, 7, true, false));
        owner.retire();
        assert!(!picker_launch_current(&mount, 7, 7, true, true));
    }
    #[test]
    fn picker_receipt_rejects_source_schema_host_and_mount_changes() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        assert!(picker_receipt_current(&mount, true, 4, 4, true, true));
        assert!(!picker_receipt_current(&mount, false, 4, 4, true, true));
        assert!(!picker_receipt_current(&mount, true, 5, 4, true, true));
        assert!(!picker_receipt_current(&mount, true, 4, 4, false, true));
        assert!(!picker_receipt_current(&mount, true, 4, 4, true, false));
        owner.retire();
        assert!(!picker_receipt_current(&mount, true, 4, 4, true, true));
    }
}
