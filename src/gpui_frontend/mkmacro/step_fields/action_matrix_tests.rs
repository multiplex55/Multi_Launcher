//! Exercise persisted step management without running actions or using the OS clipboard.
use super::{RowCommand, Selection, command_availability, mutate_rows};
use multi_launcher::gui::mkmacro_dialog::action_catalog;
use multi_launcher::mkmacro::{
    MkAction, MkCondition, MkMacro, MkMacroDocument, MkMacroStore, MkStep, MkStepAccent,
    analyze_structure,
    editor_mutation::{
        InsertionAnchor, clone_fragment, copy_fragment, insert_fragment, normalize_selection,
    },
};
use std::collections::BTreeSet;

// Keep this match exhaustive so a new canonical action requires a matrix review.
fn variant(action: &MkAction) -> &'static str {
    use MkAction::*;
    match action {
        CallMacro(_) => "CallMacro",
        Return(_) => "Return",
        KeyDown(_) => "KeyDown",
        KeyUp(_) => "KeyUp",
        KeyPress(_) => "KeyPress",
        Hotkey(_) => "Hotkey",
        Text(_) => "Text",
        Notify(_) => "Notify",
        PlaySound(_) => "PlaySound",
        MouseMove(_) => "MouseMove",
        MouseDrag(_) => "MouseDrag",
        MouseClick(_) => "MouseClick",
        ClickWithinRegion(_) => "ClickWithinRegion",
        MouseDown(_) => "MouseDown",
        MouseUp(_) => "MouseUp",
        MouseScroll { .. } => "MouseScroll",
        Delay(_) => "Delay",
        Process(_) => "Process",
        LauncherCommand(_) => "LauncherCommand",
        OpenFolder(_) => "OpenFolder",
        OpenUrl(_) => "OpenUrl",
        WindowActivate(_) => "WindowActivate",
        WindowClose(_) => "WindowClose",
        WindowWait(_) => "WindowWait",
        WindowMoveResize(_) => "WindowMoveResize",
        WindowState { .. } => "WindowState",
        VirtualDesktop(_) => "VirtualDesktop",
        WaitUntil { .. } => "WaitUntil",
        SetVariable { .. } => "SetVariable",
        UnsetVariable { .. } => "UnsetVariable",
        ReadClipboardText { .. } => "ReadClipboardText",
        WriteClipboardText(_) => "WriteClipboardText",
        PromptInput(_) => "PromptInput",
        If(_) => "If",
        Else => "Else",
        EndIf => "EndIf",
        RepeatStart { .. } => "RepeatStart",
        RepeatEnd => "RepeatEnd",
        WhileStart { .. } => "WhileStart",
        WhileEnd => "WhileEnd",
        Break => "Break",
        Continue => "Continue",
        ImageFind(_) => "ImageFind",
        ImageClick(_) => "ImageClick",
        OcrFindText(_) => "OcrFindText",
        OcrClickText(_) => "OcrClickText",
        OcrReadText(_) => "OcrReadText",
        FindPixel(_) => "FindPixel",
        CaptureScreenshot(_) => "CaptureScreenshot",
        WaitForVisualChange(_) => "WaitForVisualChange",
        PixelCheck { .. } => "PixelCheck",
        UiInvoke(_) => "UiInvoke",
        UiSetValue { .. } => "UiSetValue",
        UiReadValue { .. } => "UiReadValue",
        UiToggle(_) => "UiToggle",
        UiSelect(_) => "UiSelect",
        UiFocus(_) => "UiFocus",
        UiWait(_) => "UiWait",
    }
}

fn step(id: u64, action: MkAction) -> MkStep {
    MkStep {
        id,
        action,
        enabled: true,
        breakpoint: id % 2 == 0,
        repeat: 2,
        delay_after_ms: 125,
        on_error: Default::default(),
        metadata: multi_launcher::mkmacro::MkStepMetadata {
            label: format!("Step {id} Δ"),
            comment: format!("Annotation {id}\n東京"),
            accent: MkStepAccent::Purple,
            bookmarked: id % 3 == 0,
        },
    }
}

// Give common editable fields non-default values so a reset-to-default during
// a management operation is observable. No action is executed.
fn with_fixture_values(mut action: MkAction) -> MkAction {
    match &mut action {
        MkAction::Text(payload) => payload.text = "Fixture text Δ\n東京".into(),
        MkAction::Delay(payload) => payload.fixed_ms = 2_475,
        MkAction::OpenFolder(payload) => payload.path = "fixture/資料".into(),
        MkAction::OpenUrl(payload) => payload.url = "https://example.invalid/fixture".into(),
        MkAction::LauncherCommand(payload) => payload.query = "fixture query Δ".into(),
        MkAction::SetVariable { name, .. }
        | MkAction::UnsetVariable { name }
        | MkAction::ReadClipboardText { variable: name }
        | MkAction::UiReadValue { variable: name, .. } => *name = "fixture_value".into(),
        MkAction::UiSetValue { value, .. } => *value = "Fixture value Δ".into(),
        MkAction::MouseScroll { i32_delta, .. } => *i32_delta = -240,
        MkAction::PixelCheck { color, tolerance, .. } => {
            *color = "#12AB34".into();
            *tolerance = 17;
        }
        MkAction::RepeatStart { count } => *count = 7,
        _ => {}
    }
    action
}

// Each marker is placed in its complete nested block. Break and Continue are
// placed inside a loop, while ordinary actions have adjacent siblings to move past.
fn fixture(action: MkAction) -> (Vec<MkStep>, u64) {
    let condition = || MkCondition::All { conditions: vec![] };
    let delay = || MkAction::Delay(Default::default());
    let mut steps = vec![
        step(1, delay()),
        step(2, MkAction::RepeatStart { count: 3 }),
        step(3, MkAction::If(condition())),
        step(4, delay()),
        step(5, delay()),
        step(6, delay()),
        step(7, MkAction::Else),
        step(8, delay()),
        step(9, MkAction::EndIf),
        step(
            10,
            MkAction::WhileStart {
                condition: condition(),
            },
        ),
        step(11, delay()),
        step(12, MkAction::WhileEnd),
        step(13, MkAction::RepeatEnd),
        step(14, delay()),
    ];
    let index = match &action {
        MkAction::If(_) => 2,
        MkAction::Else => 6,
        MkAction::EndIf => 8,
        MkAction::RepeatStart { .. } => 1,
        MkAction::RepeatEnd => 12,
        MkAction::WhileStart { .. } => 9,
        MkAction::WhileEnd => 11,
        _ => 4,
    };
    steps[index].action = action;
    let id = steps[index].id;
    (steps, id)
}

fn check_case(name: &str, action: MkAction) -> Vec<MkStep> {
    let (original, target) = fixture(action);
    assert!(
        analyze_structure(&original).diagnostics.is_empty(),
        "{name}: fixture"
    );
    let mut selected = Selection::default();
    selected.replace([target]);
    let normalized = normalize_selection(&original, &selected.ids).unwrap();
    let fragment = copy_fragment(&original, &selected.ids).unwrap();
    let end = normalized.units.last().unwrap().range.end;
    assert_eq!(
        fragment,
        original[normalized.units[0].range.clone()],
        "{name}: copy"
    );

    let expected = clone_fragment(&fragment, &original).unwrap();
    let mut duplicate = original.clone();
    let mut duplicate_selection = selected.clone();
    mutate_rows(
        &mut duplicate,
        &mut duplicate_selection,
        RowCommand::Duplicate,
    )
    .unwrap();
    assert_eq!(
        &duplicate[..end],
        &original[..end],
        "{name}: duplicate prefix"
    );
    assert_eq!(
        &duplicate[end..end + fragment.len()],
        &expected.steps,
        "{name}: duplicate payload"
    );
    assert_eq!(
        &duplicate[end + fragment.len()..],
        &original[end..],
        "{name}: duplicate suffix"
    );
    assert_eq!(
        duplicate_selection.ids,
        expected.inserted_ids.iter().copied().collect(),
        "{name}: duplicate selection"
    );
    assert!(
        analyze_structure(&duplicate).diagnostics.is_empty(),
        "{name}: duplicate structure"
    );

    let mut pasted = original.clone();
    let anchor = InsertionAnchor::After(*normalized.ids.last().unwrap());
    let inserted = insert_fragment(&mut pasted, &fragment, anchor).unwrap();
    assert_eq!(inserted.steps, expected.steps, "{name}: paste payload");
    assert_eq!(
        &pasted[end..end + fragment.len()],
        &expected.steps,
        "{name}: paste position"
    );
    assert_eq!(
        &pasted[end + fragment.len()..],
        &original[end..],
        "{name}: paste suffix"
    );
    assert!(
        analyze_structure(&pasted).diagnostics.is_empty(),
        "{name}: paste structure"
    );

    let index = original.iter().position(|step| step.id == target).unwrap();
    let direction = if command_availability(RowCommand::MoveUp, &original, index, &selected.ids) {
        RowCommand::MoveUp
    } else {
        assert!(
            command_availability(RowCommand::MoveDown, &original, index, &selected.ids),
            "{name}: no legal move"
        );
        RowCommand::MoveDown
    };
    let mut moved = original.clone();
    let mut moved_selection = selected.clone();
    mutate_rows(&mut moved, &mut moved_selection, direction).unwrap();
    assert_ne!(moved, original, "{name}: move must change position");
    assert_eq!(
        moved_selection.ids,
        normalized.ids.iter().copied().collect(),
        "{name}: move selection"
    );
    let mut moved_by_id = moved.clone();
    let mut original_by_id = original.clone();
    moved_by_id.sort_by_key(|step| step.id);
    original_by_id.sort_by_key(|step| step.id);
    assert_eq!(moved_by_id, original_by_id, "{name}: move payload");
    assert!(
        analyze_structure(&moved).diagnostics.is_empty(),
        "{name}: move structure"
    );

    let mut deleted = original.clone();
    mutate_rows(&mut deleted, &mut selected, RowCommand::Delete).unwrap();
    let retained: Vec<_> = original
        .iter()
        .filter(|step| !normalized.ids.contains(&step.id))
        .cloned()
        .collect();
    assert_eq!(deleted, retained, "{name}: delete exact fragment");
    assert!(
        analyze_structure(&deleted).diagnostics.is_empty(),
        "{name}: delete structure"
    );
    pasted
}

#[::core::prelude::v1::test]
fn mkmacro_canonical_action_management_matrix() {
    let descriptors = action_catalog::descriptors();
    let mut seen = BTreeSet::new();
    let mut document = MkMacroDocument::default();
    for (index, descriptor) in descriptors.into_iter().enumerate() {
        let action = with_fixture_values((descriptor.make_default)());
        seen.insert(variant(&action));
        let steps = check_case(descriptor.name, action);
        let item: MkMacro = serde_json::from_value(serde_json::json!({
            "id": 1000 + index as u64, "name": descriptor.name, "steps": steps
        }))
        .unwrap();
        document.macros.push(item);
    }
    // Catalog entries also cover multiple configured variants of the same action.
    assert_eq!(
        seen.len(),
        58,
        "update the catalog and matrix for every MkAction variant"
    );

    let directory = tempfile::tempdir().unwrap();
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let saved = store.save_authoring(&baseline, document.clone()).unwrap();
    assert_eq!(saved.document().as_ref(), &document);
    let reloaded = store.authoring_baseline().unwrap();
    assert_eq!(
        reloaded.document().as_ref(),
        &document,
        "persisted actions and annotations"
    );
}
