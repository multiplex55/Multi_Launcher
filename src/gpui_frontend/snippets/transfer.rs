//! Checked transfer of retained Snippets editor state between native hosts.
use super::*;
use gpui_kit::base::input::{
    InputTransferReceipt, TextareaTransferReceipt, ValidatedInputTransfer,
    ValidatedTextareaTransfer,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum EditorSlot {
    Filter,
    Alias { instance: u64 },
    TagInput { instance: u64 },
    Body { instance: u64 },
    FieldLabel { instance: u64, index: usize, name: String },
    FieldDefault { instance: u64, index: usize, name: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditorKind {
    Input,
    Textarea,
}

#[derive(Clone)]
pub(super) enum EditorState {
    Input(Entity<InputState>),
    Textarea(Entity<TextareaState>),
}

impl EditorState {
    fn kind(&self) -> EditorKind {
        match self {
            Self::Input(_) => EditorKind::Input,
            Self::Textarea(_) => EditorKind::Textarea,
        }
    }

    fn is_same_entity(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Input(left), Self::Input(right)) => left.entity_id() == right.entity_id(),
            (Self::Textarea(left), Self::Textarea(right)) => left.entity_id() == right.entity_id(),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum FocusTarget {
    Editor(EditorSlot),
    Save,
    Preview,
    Workspace,
}

pub(super) struct PreparedPair {
    slot: EditorSlot,
    source: EditorState,
    destination: EditorState,
    receipt: TransferReceipt,
}

enum TransferReceipt {
    Input(InputTransferReceipt),
    Textarea(TextareaTransferReceipt),
}

pub(super) struct ValidatedPair {
    slot: EditorSlot,
    source: EditorState,
    destination: EditorState,
    transfer: ValidatedTransfer,
}

enum ValidatedTransfer {
    Input(ValidatedInputTransfer),
    Textarea(ValidatedTextareaTransfer),
}

pub(super) struct PendingTransfer {
    pub ticket: u64,
    pub source_mount: utility_mount::MountReceipt,
    pub source_window: WindowId,
    pub source_native: Option<NativeWindow>,
    pub source_popout: bool,
    pub target_popout: bool,
    pub outer_scroll_offset: Point<Pixels>,
    pub source: Vec<(EditorSlot, EditorState)>,
    pub destination_mount: Option<utility_mount::MountReceipt>,
    pub destination_window: Option<WindowId>,
    pub(super) prepared: Option<Vec<PreparedPair>>,
    pub focus: Option<FocusTarget>,
}

pub(super) fn source_host_current(
    view: &SnippetsView,
    pending: &PendingTransfer,
    cx: &Context<SnippetsView>,
) -> bool {
    let Some(root) = view.root.upgrade() else { return false; };
    let root = root.read(cx);
    let tracked = if pending.source_popout {
        root.snippets_popup.as_ref().is_some_and(|popup| {
            popup.window.window_id() == pending.source_window
                && popup.native == pending.source_native
        })
    } else {
        root.root_window.is_some_and(|window| window.window_id() == pending.source_window)
            && root.native_window == pending.source_native
    };
    pending.source_mount.owner_identity() == view.mount.owner_identity()
        && pending.source_mount.generation() <= view.mount.generation()
        && tracked
        && root
            .snippets_view
            .as_ref()
            .is_some_and(|current| current.entity_id() == cx.entity().entity_id())
        && pending
            .source_native
            .map(native_window_is_valid)
            .unwrap_or(!cfg!(windows))
}

pub(super) fn destination_host_current(
    view: &SnippetsView,
    window: &Window,
    cx: &Context<SnippetsView>,
) -> bool {
    let Some(root) = view.root.upgrade() else { return false; };
    let root = root.read(cx);
    let host = window.window_handle();
    let Some(native) = view.native else { return false; };
    let tracked = if view.popout {
        root.snippets_popup.as_ref().is_some_and(|popup| {
            popup.window.window_id() == host.window_id() && popup.native == Some(native)
        })
    } else {
        root.root_window.is_some_and(|current| current.window_id() == host.window_id())
            && root.native_window == Some(native)
    };
    let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
    view.open
        && view.host.window_id() == host.window_id()
        && view.mount.is_current()
        && view.native == Some(native)
        && tracked
        && root
            .snippets_view
            .as_ref()
            .is_some_and(|current| current.entity_id() == cx.entity().entity_id())
        && !root.restart_admission.is_fenced()
        && current_foreground_identity() == Some(native.identity)
        && json_utility::native_host_current(
            &root.root_visibility,
            revision,
            Some(native),
            view.popout,
        )
}

pub(super) fn lost_source_recovery_authorized(
    exact_ticket: bool,
    exact_source_mount: bool,
    source_window_lost: bool,
    exact_source_native: bool,
    exact_destination_mount: bool,
    attached_destination_current: bool,
    dock_transition_pending: bool,
) -> bool {
    exact_ticket
        && exact_source_mount
        && source_window_lost
        && exact_source_native
        && exact_destination_mount
        && attached_destination_current
        && dock_transition_pending
}

pub(super) fn transition_admitted(
    source_current: bool,
    target_changed: bool,
    operation_pending: bool,
    preview_owned: bool,
) -> bool {
    source_current && target_changed && !operation_pending && !preview_owned
}

pub(super) fn rollback_authorized(
    exact_ticket: bool,
    exact_source_receipt: bool,
    exact_source_host: bool,
    exact_source_window: bool,
    exact_restored_receipt: bool,
    exact_restored_window: bool,
    original_mode_restored: bool,
) -> bool {
    exact_ticket
        && exact_source_receipt
        && exact_source_host
        && exact_source_window
        && exact_restored_receipt
        && exact_restored_window
        && original_mode_restored
}

pub(super) fn stage_outer_scroll(destination: &ScrollHandle, offset: Point<Pixels>) {
    destination.set_offset(offset);
}

pub(super) fn has_field_editor_pair(
    slots: &[EditorSlot],
    instance: u64,
    index: usize,
    name: &str,
) -> bool {
    slots.contains(&EditorSlot::FieldLabel {
        instance,
        index,
        name: name.to_owned(),
    }) && slots.contains(&EditorSlot::FieldDefault {
        instance,
        index,
        name: name.to_owned(),
    })
}

pub(super) fn controls(view: &SnippetsView) -> Result<Vec<(EditorSlot, EditorState)>, String> {
    let mut editors = vec![(EditorSlot::Filter, EditorState::Input(view.filter.clone()))];
    if let Some(edit) = &view.edit {
        editors.push((EditorSlot::Alias { instance: edit.instance }, EditorState::Input(edit.alias.clone())));
        editors.push((EditorSlot::TagInput { instance: edit.instance }, EditorState::Input(edit.tag_input.clone())));
        if let Some(body) = &edit.body {
            editors.push((EditorSlot::Body { instance: edit.instance }, EditorState::Textarea(body.clone())));
        }
        for (index, field) in edit.fields.iter().enumerate() {
            match (&field.label, &field.default_value) {
                (Some(label), Some(default)) => {
                    let identity = (edit.instance, index, field.definition.name.clone());
                    editors.push((
                        EditorSlot::FieldLabel {
                            instance: identity.0,
                            index: identity.1,
                            name: identity.2.clone(),
                        },
                        EditorState::Input(label.clone()),
                    ));
                    editors.push((
                        EditorSlot::FieldDefault {
                            instance: identity.0,
                            index: identity.1,
                            name: identity.2,
                        },
                        EditorState::Textarea(default.clone()),
                    ));
                }
                (None, None) => {}
                _ => {
                    return Err(
                        "Snippets has an incomplete prompted-field editor and cannot change windows safely."
                            .into(),
                    );
                }
            }
        }
    }
    Ok(editors)
}

fn slot_contract_matches(
    source: &[(EditorSlot, EditorKind)],
    destination: &[(EditorSlot, EditorKind)],
) -> bool {
    source.len() == destination.len()
        && source
            .iter()
            .zip(destination)
            .all(|(source, destination)| source == destination)
}

fn same_editor_contract(
    source: &[(EditorSlot, EditorState)],
    destination: &[(EditorSlot, EditorState)],
) -> bool {
    slot_contract_matches(
        &source
            .iter()
            .map(|(slot, state)| (slot.clone(), state.kind()))
            .collect::<Vec<_>>(),
        &destination
            .iter()
            .map(|(slot, state)| (slot.clone(), state.kind()))
            .collect::<Vec<_>>(),
    )
}

fn same_editor_pairs(
    expected: &[(EditorSlot, EditorState)],
    actual: &[(EditorSlot, EditorState)],
) -> bool {
    same_editor_contract(expected, actual)
        && expected
            .iter()
            .zip(actual)
            .all(|((expected_slot, expected_state), (actual_slot, actual_state))| {
                expected_slot == actual_slot && expected_state.is_same_entity(actual_state)
            })
}

pub(super) fn source_eligibility(
    view: &SnippetsView,
    cx: &Context<SnippetsView>,
) -> Result<(), String> {
    for (_, editor) in controls(view)? {
        match editor {
            EditorState::Input(editor) => {
                let state = editor.read(cx);
                let _eligibility = state.preflight_transfer_to(&state).map_err(transfer_error_feedback)?;
            }
            EditorState::Textarea(editor) => {
                let state = editor.read(cx);
                let _eligibility = state.preflight_transfer_to(&state).map_err(transfer_error_feedback)?;
            }
        }
    }
    Ok(())
}

pub(super) fn capture_focus(
    view: &SnippetsView,
    window: &Window,
    cx: &App,
) -> Option<FocusTarget> {
    let editors = controls(view).ok()?;
    if let Some((slot, _)) = editors.into_iter().find(|(_, editor)| match editor {
        EditorState::Input(editor) => editor.focus_handle(cx).is_focused(window),
        EditorState::Textarea(editor) => editor.focus_handle(cx).is_focused(window),
    }) {
        return Some(FocusTarget::Editor(slot));
    }
    if view.save_focus.is_focused(window) {
        Some(FocusTarget::Save)
    } else if view.preview_focus.is_focused(window) {
        Some(FocusTarget::Preview)
    } else if view.focus.is_focused(window) || view.focus.contains_focused(window, cx) {
        Some(FocusTarget::Workspace)
    } else {
        None
    }
}

pub(super) fn focus_target(
    view: &SnippetsView,
    target: &FocusTarget,
    window: &mut Window,
    cx: &mut Context<SnippetsView>,
) -> bool {
    match target {
        FocusTarget::Editor(slot) => {
            let Ok(editors) = controls(view) else { return false; };
            let Some((_, editor)) = editors.iter().find(|(current, _)| current == slot) else {
                return false;
            };
            match editor {
                EditorState::Input(editor) => editor.focus_handle(cx).focus(window, cx),
                EditorState::Textarea(editor) => editor.focus_handle(cx).focus(window, cx),
            }
        }
        FocusTarget::Save => view.save_focus.focus(window, cx),
        FocusTarget::Preview => view.preview_focus.focus(window, cx),
        FocusTarget::Workspace => view.focus.focus(window, cx),
    }
    true
}

pub(super) fn prepare(
    source: &[(EditorSlot, EditorState)],
    destination: &[(EditorSlot, EditorState)],
    cx: &Context<SnippetsView>,
) -> Result<Vec<PreparedPair>, String> {
    if !same_editor_contract(source, destination) {
        return Err("Snippets' editor set changed while preparing its new window.".into());
    }
    source
        .iter()
        .zip(destination)
        .map(|((slot, source), (_, destination))| {
            let receipt = match (source, destination) {
                (EditorState::Input(source), EditorState::Input(destination)) => {
                    TransferReceipt::Input(
                        source
                            .read(cx)
                            .preflight_transfer_to(&destination.read(cx))
                            .map_err(transfer_error_feedback)?,
                    )
                }
                (EditorState::Textarea(source), EditorState::Textarea(destination)) => {
                    TransferReceipt::Textarea(
                        source
                            .read(cx)
                            .preflight_transfer_to(&destination.read(cx))
                            .map_err(transfer_error_feedback)?,
                    )
                }
                _ => return Err("Snippets' editor types changed while preparing its new window.".into()),
            };
            Ok(PreparedPair {
                slot: slot.clone(),
                source: source.clone(),
                destination: destination.clone(),
                receipt,
            })
        })
        .collect()
}

pub(super) fn validate(
    prepared: Vec<PreparedPair>,
    source: &[(EditorSlot, EditorState)],
    destination: &[(EditorSlot, EditorState)],
    cx: &Context<SnippetsView>,
) -> Result<Vec<ValidatedPair>, String> {
    if prepared.len() != source.len()
        || prepared.len() != destination.len()
        || !same_editor_pairs(
            source,
            &prepared
                .iter()
                .map(|pair| (pair.slot.clone(), pair.source.clone()))
                .collect::<Vec<_>>(),
        )
        || !same_editor_pairs(
            destination,
            &prepared
                .iter()
                .map(|pair| (pair.slot.clone(), pair.destination.clone()))
                .collect::<Vec<_>>(),
        )
    {
        return Err("Snippets' native editor receipts no longer match the exact source and destination controls.".into());
    }
    prepared
        .into_iter()
        .map(|pair| {
            let transfer = match (&pair.source, &pair.destination, pair.receipt) {
                (EditorState::Input(source), EditorState::Input(destination), TransferReceipt::Input(receipt)) => {
                    ValidatedTransfer::Input(
                        source
                            .read(cx)
                            .validate_transfer_to(&destination.read(cx), receipt)
                            .map_err(transfer_error_feedback)?,
                    )
                }
                (EditorState::Textarea(source), EditorState::Textarea(destination), TransferReceipt::Textarea(receipt)) => {
                    ValidatedTransfer::Textarea(
                        source
                            .read(cx)
                            .validate_transfer_to(&destination.read(cx), receipt)
                            .map_err(transfer_error_feedback)?,
                    )
                }
                _ => return Err("Snippets' native editor receipts have incompatible control types.".into()),
            };
            Ok(ValidatedPair {
                slot: pair.slot,
                source: pair.source,
                destination: pair.destination,
                transfer,
            })
        })
        .collect()
}

pub(super) fn apply(
    pairs: Vec<ValidatedPair>,
    cx: &mut Context<SnippetsView>,
) -> Result<(), String> {
    let mut applied = Vec::new();
    for pair in pairs {
        match apply_one(pair, cx) {
            Ok(pair) => applied.push(pair),
            Err((error, _, _)) => {
                for (slot, source, destination) in applied.into_iter().rev() {
                    if let Err(rollback_error) = reverse_one(slot, source, destination, cx) {
                        return Err(format!(
                            "{error}; Snippets editor transfer rollback failed: {rollback_error}"
                        ));
                    }
                }
                return Err(error);
            }
        }
    }
    Ok(())
}

fn apply_one(
    pair: ValidatedPair,
    cx: &mut Context<SnippetsView>,
) -> Result<(EditorSlot, EditorState, EditorState), (String, EditorState, EditorState)> {
    let ValidatedPair { slot, source, destination, transfer } = pair;
    let rollback_source = source.clone();
    let rollback_destination = destination.clone();
    let result = match (source, destination, transfer) {
        (EditorState::Input(source), EditorState::Input(destination), ValidatedTransfer::Input(transfer)) => {
            let source_update = source.clone();
            let destination_update = destination.clone();
            source_update
                .update(cx, |source, cx| {
                    destination_update.update(cx, |destination, cx| {
                        destination.apply_prevalidated_transfer_from(source, transfer, cx)
                    })
                })
                .map_err(transfer_error_feedback)
        }
        (EditorState::Textarea(source), EditorState::Textarea(destination), ValidatedTransfer::Textarea(transfer)) => {
            let source_update = source.clone();
            let destination_update = destination.clone();
            source_update
                .update(cx, |source, cx| {
                    destination_update.update(cx, |destination, cx| {
                        destination.apply_prevalidated_transfer_from(source, transfer, cx)
                    })
                })
                .map_err(transfer_error_feedback)
        }
        _ => Err("Snippets' validated transfer changed editor type.".into()),
    };
    result
        .map(|()| (slot, rollback_source.clone(), rollback_destination.clone()))
        .map_err(|error| (error, rollback_source, rollback_destination))
}

fn reverse_one(
    _slot: EditorSlot,
    source: EditorState,
    destination: EditorState,
    cx: &mut Context<SnippetsView>,
) -> Result<(), String> {
    match (source, destination) {
        (EditorState::Input(source), EditorState::Input(destination)) => {
            let receipt = destination
                .read(cx)
                .preflight_transfer_to(&source.read(cx))
                .map_err(transfer_error_feedback)?;
            let transfer = destination
                .read(cx)
                .validate_transfer_to(&source.read(cx), receipt)
                .map_err(transfer_error_feedback)?;
            destination
                .update(cx, |destination, cx| {
                    source.update(cx, |source, cx| {
                        source.apply_prevalidated_transfer_from(destination, transfer, cx)
                    })
                })
                .map_err(transfer_error_feedback)
        }
        (EditorState::Textarea(source), EditorState::Textarea(destination)) => {
            let receipt = destination
                .read(cx)
                .preflight_transfer_to(&source.read(cx))
                .map_err(transfer_error_feedback)?;
            let transfer = destination
                .read(cx)
                .validate_transfer_to(&source.read(cx), receipt)
                .map_err(transfer_error_feedback)?;
            destination
                .update(cx, |destination, cx| {
                    source.update(cx, |source, cx| {
                        source.apply_prevalidated_transfer_from(destination, transfer, cx)
                    })
                })
                .map_err(transfer_error_feedback)
        }
        _ => Err("Snippets could not restore an editor pair with changed control types.".into()),
    }
}

pub(super) fn restore_controls(
    view: &mut SnippetsView,
    source: &[(EditorSlot, EditorState)],
    cx: &mut Context<SnippetsView>,
) -> Result<(), String> {
    if !slot_contract_matches(
        &source
            .iter()
            .map(|(slot, editor)| (slot.clone(), editor.kind()))
            .collect::<Vec<_>>(),
        &controls(view)?
            .iter()
            .map(|(slot, editor)| (slot.clone(), editor.kind()))
            .collect::<Vec<_>>(),
    ) {
        return Err("Snippets' editor set changed before its original window could be restored.".into());
    }
    for (slot, editor) in source {
        let replaced = match slot {
            EditorSlot::Filter => match editor {
                EditorState::Input(input) => { view.filter = input.clone(); true }
                _ => false,
            },
            EditorSlot::Alias { instance } => {
                let Some(edit) = view.edit.as_mut().filter(|edit| edit.instance == *instance) else { return Err("Snippets lost its source alias editor during rollback.".into()); };
                let EditorState::Input(input) = editor else { return Err("Snippets changed its alias editor type during rollback.".into()); };
                edit.alias = input.clone(); true
            }
            EditorSlot::TagInput { instance } => {
                let Some(edit) = view.edit.as_mut().filter(|edit| edit.instance == *instance) else { return Err("Snippets lost its source tag editor during rollback.".into()); };
                let EditorState::Input(input) = editor else { return Err("Snippets changed its tag editor type during rollback.".into()); };
                edit.tag_input = input.clone(); true
            }
            EditorSlot::Body { instance } => {
                let Some(edit) = view.edit.as_mut().filter(|edit| edit.instance == *instance) else { return Err("Snippets lost its source body editor during rollback.".into()); };
                let EditorState::Textarea(input) = editor else { return Err("Snippets changed its body editor type during rollback.".into()); };
                edit.body = Some(input.clone()); true
            }
            EditorSlot::FieldLabel { instance, index, name } => {
                let Some(field) = view.edit.as_mut().filter(|edit| edit.instance == *instance)
                    .and_then(|edit| edit.fields.get_mut(*index).filter(|field| field.definition.name == *name)) else { return Err("Snippets lost a prompted-field label editor during rollback.".into()); };
                let EditorState::Input(input) = editor else { return Err("Snippets changed a prompted-field label editor type during rollback.".into()); };
                field.label = Some(input.clone()); true
            }
            EditorSlot::FieldDefault { instance, index, name } => {
                let Some(field) = view.edit.as_mut().filter(|edit| edit.instance == *instance)
                    .and_then(|edit| edit.fields.get_mut(*index).filter(|field| field.definition.name == *name)) else { return Err("Snippets lost a prompted-field default editor during rollback.".into()); };
                let EditorState::Textarea(input) = editor else { return Err("Snippets changed a prompted-field default editor type during rollback.".into()); };
                field.default_value = Some(input.clone()); true
            }
        };
        if !replaced {
            return Err("Snippets could not restore one of its original editor controls.".into());
        }
    }
    view._filter_sub = cx.subscribe(&view.filter, |_: &mut SnippetsView, _: Entity<InputState>, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) { cx.notify(); }
    });
    if let Some(edit) = &mut view.edit {
        edit._input_subs = subscribe_draft_inputs(&edit.alias, &edit.tag_input, cx);
        edit.body_sub = edit.body.as_ref().map(|body| cx.subscribe(body, |view: &mut SnippetsView, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { view.feedback = None; view.jump.invalidate(); cx.notify(); }
        }));
    }
    Ok(())
}

fn transfer_error_feedback(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => "Finish text composition before changing Snippets' window.".into(),
        TextareaTransferError::NonPlainTextContent => "Snippets contains protected text that cannot move between windows.".into(),
        TextareaTransferError::TextMismatch => "Snippets text changed while preparing its new window. Try again.".into(),
        TextareaTransferError::StaleReceipt => "Snippets editing state changed while preparing its new window. Try again.".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EditorKind, EditorSlot, ScrollHandle, has_field_editor_pair,
        lost_source_recovery_authorized, rollback_authorized, slot_contract_matches,
        stage_outer_scroll, transition_admitted,
    };
    use gpui_kit::{point, px};

    #[test]
    fn snippets_editor_contract_tracks_exact_draft_and_prompt_field_identity() {
        let source = [
            (EditorSlot::Filter, EditorKind::Input),
            (EditorSlot::Alias { instance: 5 }, EditorKind::Input),
            (EditorSlot::TagInput { instance: 5 }, EditorKind::Input),
            (EditorSlot::Body { instance: 5 }, EditorKind::Textarea),
            (
                EditorSlot::FieldLabel { instance: 5, index: 2, name: "topic".into() },
                EditorKind::Input,
            ),
            (
                EditorSlot::FieldDefault { instance: 5, index: 2, name: "topic".into() },
                EditorKind::Textarea,
            ),
        ];
        assert!(slot_contract_matches(&source, &source));

        let mut wrong_draft = source.clone();
        wrong_draft[1].0 = EditorSlot::Alias { instance: 6 };
        assert!(!slot_contract_matches(&source, &wrong_draft));

        let mut wrong_field = source.clone();
        wrong_field[4].0 = EditorSlot::FieldLabel { instance: 5, index: 3, name: "topic".into() };
        assert!(!slot_contract_matches(&source, &wrong_field));

        let mut wrong_type = source.clone();
        wrong_type[5].1 = EditorKind::Input;
        assert!(!slot_contract_matches(&source, &wrong_type));
    }

    #[test]
    fn hidden_snippet_contract_keeps_private_body_out_of_native_editor_pairs() {
        let hidden = [
            (EditorSlot::Filter, EditorKind::Input),
            (EditorSlot::Alias { instance: 8 }, EditorKind::Input),
            (EditorSlot::TagInput { instance: 8 }, EditorKind::Input),
        ];
        let visible = [
            hidden[0].clone(),
            hidden[1].clone(),
            hidden[2].clone(),
            (EditorSlot::Body { instance: 8 }, EditorKind::Textarea),
        ];
        assert!(!slot_contract_matches(&hidden, &visible));
        assert!(slot_contract_matches(&hidden, &hidden));
    }

    #[test]
    fn prompt_field_transfer_uses_the_source_pair_inventory_even_if_prompt_is_turned_off() {
        let slots = [
            EditorSlot::FieldLabel { instance: 12, index: 1, name: "project".into() },
            EditorSlot::FieldDefault { instance: 12, index: 1, name: "project".into() },
        ];
        assert!(has_field_editor_pair(&slots, 12, 1, "project"));
        assert!(!has_field_editor_pair(&slots, 13, 1, "project"));
        assert!(!has_field_editor_pair(&slots, 12, 2, "project"));
        assert!(!has_field_editor_pair(&slots, 12, 1, "ticket"));
        // Prompt visibility is a presentation flag; only controls present in
        // the source inventory are staged into the destination host.
        let no_source_controls: [EditorSlot; 0] = [];
        assert!(!has_field_editor_pair(&no_source_controls, 12, 1, "project"));
    }

    #[test]
    fn transfer_admission_defers_owned_preview_and_mutations() {
        assert!(transition_admitted(true, true, false, false));
        assert!(!transition_admitted(false, true, false, false));
        assert!(!transition_admitted(true, false, false, false));
        assert!(!transition_admitted(true, true, true, false));
        assert!(!transition_admitted(true, true, false, true));
    }

    #[test]
    fn rollback_and_lost_source_recovery_require_exact_receipts() {
        assert!(rollback_authorized(true, true, true, true, true, true, true));
        assert!(!rollback_authorized(true, true, false, true, true, true, true));
        assert!(lost_source_recovery_authorized(true, true, true, true, true, true, true));
        assert!(!lost_source_recovery_authorized(true, true, false, true, true, true, true));
        assert!(!lost_source_recovery_authorized(true, true, true, true, true, false, true));
    }

    #[test]
    fn outer_scroll_offsets_are_staged_between_distinct_hosts() {
        let attached = ScrollHandle::new();
        let popout = ScrollHandle::new();
        let offset = point(px(-25.0), px(-318.0));
        attached.set_offset(offset);
        stage_outer_scroll(&popout, attached.offset());
        assert_eq!(attached.offset(), offset);
        assert_eq!(popout.offset(), offset);
    }
}
