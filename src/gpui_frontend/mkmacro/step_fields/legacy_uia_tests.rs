//! Legacy UI Automation steps permit annotation changes without exposing a target editor.
use super::super::{
    action_draft::{Kind, Payload, StepSettings},
    action_edit_matches,
};
use super::{Common, RowCommand, command_availability};
use multi_launcher::gui::mkmacro_dialog::action_catalog;
use multi_launcher::mkmacro::{MkAction, MkMacroDocument, MkStepAccent, MkUiPayload, repair_ids};
use serde_json::json;

fn target(id: &str) -> MkUiPayload {
    serde_json::from_value(json!({
        "window": {"process": "B04AbsentFixture.exe", "title": "Fixture Δ"},
        "selector": {
            "automation_id": id, "name": "東京", "class_name": "FixtureControl",
            "control_type": "edit", "framework_id": "Synthetic",
            "ancestor_path": [{"automation_id": "parent"}, {"name": "container"}]
        },
        "wait": {"timeout_ms": 750, "poll_interval_ms": 25}
    }))
    .unwrap()
}

fn check_annotations(make: impl Fn(MkUiPayload) -> MkAction) {
    let saved = make(target("original"));
    let mut document: MkMacroDocument = serde_json::from_value(json!({
        "macros": [{"id": 8, "name": "Legacy fixture", "steps": [{
            "id": 33, "enabled": false, "breakpoint": true, "repeat": 3,
            "delay_after_ms": 225, "action": saved
        }]}]
    }))
    .unwrap();
    let steps = &document.macros[0].steps;
    let selected = [steps[0].id].into();
    assert!(!command_availability(RowCommand::Edit, steps, 0, &selected));
    assert!(command_availability(
        RowCommand::EditAnnotations,
        steps,
        0,
        &selected
    ));
    assert!(Kind::of(&saved).is_none());
    assert!(!action_catalog::visible_descriptors().any(|entry| {
        std::mem::discriminant(&(entry.make_default)()) == std::mem::discriminant(&saved)
    }));

    let original = steps[0].clone();
    let common = Common::read(&original);
    let payload = Payload::from_action(original.action.clone()).unwrap();
    assert!(matches!(&payload, Payload::Legacy(action) if action == &saved));
    assert!(payload.values().is_empty());
    assert!(payload.compose(["unexpected target edit"]).is_err());
    let mut settings = StepSettings::from_step(&original);
    settings.metadata.label = "Archived step".into();
    settings.metadata.comment = "Review\n東京".into();
    settings.metadata.accent = MkStepAccent::Purple;
    settings.metadata.bookmarked = true;
    assert_eq!(
        steps[0], original,
        "editing a draft must not change the saved step"
    );

    let replacement = payload.compose(&[] as &[&str]).unwrap();
    assert!(action_edit_matches(&original.action, &replacement));
    assert!(!action_edit_matches(
        &make(target("replaced")),
        &replacement
    ));
    let step = &mut document.macros[0].steps[0];
    step.action = replacement;
    common.apply(step);
    settings.apply(step);
    let mut expected = original;
    expected.metadata = settings.metadata;
    assert_eq!(*step, expected);
    repair_ids(&mut document);
    let encoded = serde_json::to_vec(&document).unwrap();
    let restored: MkMacroDocument = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(restored.macros[0].steps, [expected]);
}

#[::core::prelude::v1::test]
fn ui_invoke_annotations_roundtrip() {
    check_annotations(MkAction::UiInvoke);
}

#[::core::prelude::v1::test]
fn ui_set_value_annotations_roundtrip() {
    check_annotations(|target| MkAction::UiSetValue {
        target,
        value: "Fixture Δ".into(),
    });
}

#[::core::prelude::v1::test]
fn ui_read_value_annotations_roundtrip() {
    check_annotations(|target| MkAction::UiReadValue {
        target,
        variable: "fixture_value".into(),
    });
}

#[::core::prelude::v1::test]
fn ui_toggle_annotations_roundtrip() {
    check_annotations(MkAction::UiToggle);
}

#[::core::prelude::v1::test]
fn ui_select_annotations_roundtrip() {
    check_annotations(MkAction::UiSelect);
}

#[::core::prelude::v1::test]
fn ui_focus_annotations_roundtrip() {
    check_annotations(MkAction::UiFocus);
}

#[::core::prelude::v1::test]
fn ui_wait_annotations_roundtrip() {
    check_annotations(MkAction::UiWait);
}
