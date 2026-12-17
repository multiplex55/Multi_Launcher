//! Checked transfer of Clipboard Modify's native text editor state.
use super::*;
use gpui_kit::base::input::{ValidatedInputTransfer, ValidatedTextareaTransfer};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum EditorField {
    Id,
    Label,
    Aliases,
    Body,
    Prefix,
    Suffix,
    Name,
    Language,
    Separator,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum FilterField {
    Templates,
    Pipelines,
    Help,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum EditorSlot {
    Source,
    ModifyStage { stage: u64, field: EditorField },
    Filter(FilterField),
    Template { row: u64, field: EditorField },
    Pipeline { row: u64, field: EditorField },
    PipelineStage { row: u64, stage: u64, field: EditorField },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HostFocus {
    Editor(EditorSlot),
    Apply,
    ApplyClose,
    Copy,
    Resize,
    PipelineWorkspace,
    Workspace,
}

#[derive(Clone)]
pub(super) enum EditorState {
    Textarea(Entity<TextareaState>),
    Input(Entity<InputState>),
}

impl EditorState {
    fn kind(&self) -> EditorKind {
        match self {
            Self::Textarea(_) => EditorKind::Textarea,
            Self::Input(_) => EditorKind::Input,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditorKind {
    Textarea,
    Input,
}

pub(super) struct PreparedPair {
    slot: EditorSlot,
    source: EditorState,
    destination: EditorState,
    receipt: TransferReceipt,
}

enum TransferReceipt {
    Textarea(TextareaTransferReceipt),
    Input(InputTransferReceipt),
}

enum ValidatedTransfer {
    Textarea(ValidatedTextareaTransfer),
    Input(ValidatedInputTransfer),
}

pub(super) struct ValidatedPair {
    slot: EditorSlot,
    source: EditorState,
    destination: EditorState,
    transfer: ValidatedTransfer,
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
    pub prepared: Option<Vec<PreparedPair>>,
    pub focus: Option<HostFocus>,
}

pub(super) fn stage_outer_scroll(
    destination: &ScrollHandle,
    offset: Point<Pixels>,
) {
    destination.set_offset(offset);
}

pub(super) fn destination_activation_current(
    popout: bool,
    exact_native_foreground: bool,
    gpui_window_active: bool,
) -> bool {
    exact_native_foreground && (popout || gpui_window_active)
}

pub(super) fn lost_source_recovery_authorized(
    exact_ticket: bool,
    exact_source_receipt: bool,
    source_window_lost: bool,
    exact_source_handle: bool,
    exact_destination_receipt: bool,
    destination_is_current: bool,
    attached_destination: bool,
    transition_pending: bool,
) -> bool {
    exact_ticket
        && exact_source_receipt
        && source_window_lost
        && exact_source_handle
        && exact_destination_receipt
        && destination_is_current
        && attached_destination
        && transition_pending
}

pub(super) fn controls(
    view: &ClipboardModifyView,
) -> Vec<(EditorSlot, EditorState)> {
    let mut editors = vec![(EditorSlot::Source, EditorState::Textarea(view.source.clone()))];
    for stage in &view.stages {
        for (field, editor) in [
            (EditorField::Prefix, stage.prefix.clone()),
            (EditorField::Suffix, stage.suffix.clone()),
            (EditorField::Name, stage.name.clone()),
            (EditorField::Language, stage.language.clone()),
            (EditorField::Separator, stage.separator.clone()),
        ] {
            editors.push((EditorSlot::ModifyStage { stage: stage.id, field }, EditorState::Textarea(editor)));
        }
    }
    editors.extend([
        (EditorSlot::Filter(FilterField::Templates), EditorState::Input(view.sections.template_filter.clone())),
        (EditorSlot::Filter(FilterField::Pipelines), EditorState::Input(view.sections.pipeline_filter.clone())),
        (EditorSlot::Filter(FilterField::Help), EditorState::Input(view.sections.help_filter.clone())),
    ]);
    editors.extend(manage::editor_controls(view));
    editors.extend(pipelines::editor_controls(view));
    editors
}

pub(super) fn focused_target(
    view: &ClipboardModifyView,
    window: &Window,
    cx: &App,
) -> Option<HostFocus> {
    if view.review.is_some() || view.pipelines.review.is_some() {
        return None;
    }
    if let Some(slot) = controls(view).into_iter().find_map(|(slot, editor)| {
        let focused = match editor {
            EditorState::Textarea(editor) => editor.focus_handle(cx).is_focused(window),
            EditorState::Input(editor) => editor.focus_handle(cx).is_focused(window),
        };
        focused.then_some(slot)
    }) {
        return Some(HostFocus::Editor(slot));
    }
    if view.apply_focus.is_focused(window) {
        Some(HostFocus::Apply)
    } else if view.apply_close_focus.is_focused(window) {
        Some(HostFocus::ApplyClose)
    } else if view.copy_focus.is_focused(window) {
        Some(HostFocus::Copy)
    } else if view.floating_resize_focus.is_focused(window) {
        Some(HostFocus::Resize)
    } else if view.pipelines.owns_focus(window, cx) {
        Some(HostFocus::PipelineWorkspace)
    } else if view.focus.is_focused(window) || view.focus.contains_focused(window, cx) {
        Some(HostFocus::Workspace)
    } else {
        None
    }
}

pub(super) fn focus_target(
    view: &ClipboardModifyView,
    target: HostFocus,
    window: &mut Window,
    cx: &mut Context<ClipboardModifyView>,
) -> bool {
    match target {
        HostFocus::Editor(slot) => {
            let Some((_, editor)) = controls(view).into_iter().find(|(current, _)| *current == slot) else {
                return false;
            };
            match editor {
                EditorState::Textarea(editor) => editor.focus_handle(cx).focus(window, cx),
                EditorState::Input(editor) => editor.focus_handle(cx).focus(window, cx),
            }
        }
        HostFocus::Apply => view.apply_focus.focus(window, cx),
        HostFocus::ApplyClose => view.apply_close_focus.focus(window, cx),
        HostFocus::Copy => view.copy_focus.focus(window, cx),
        HostFocus::Resize => view.floating_resize_focus.focus(window, cx),
        HostFocus::PipelineWorkspace => view.pipelines.focus_workspace(window, cx),
        HostFocus::Workspace => view.focus.focus(window, cx),
    }
    true
}

pub(super) fn automatic_focus_allowed(
    accepted_transition_target: bool,
    recovery_target_retained_for_explicit_raise: bool,
) -> bool {
    accepted_transition_target && !recovery_target_retained_for_explicit_raise
}

pub(super) fn restore_controls(
    view: &mut ClipboardModifyView,
    source: &[(EditorSlot, EditorState)],
    cx: &mut Context<ClipboardModifyView>,
) -> Result<(), String> {
    let destination = controls(view);
    if !slots_match(source, &destination) {
        return Err("Clipboard Modify's editor set changed before its original window could be restored.".into());
    }
    for ((slot, source_editor), _) in source.iter().zip(destination.iter()) {
        let replaced = match slot {
            EditorSlot::Source => match source_editor {
                EditorState::Textarea(editor) => { view.source = editor.clone(); true }
                _ => false,
            },
            EditorSlot::ModifyStage { stage, field } => {
                let Some(stage) = view.stages.iter_mut().find(|item| item.id == *stage) else { return Err("Clipboard Modify lost a source argument editor during rollback.".into()); };
                let EditorState::Textarea(editor) = source_editor else { return Err("Clipboard Modify changed the type of a source argument editor.".into()); };
                match field {
                    EditorField::Prefix => stage.prefix = editor.clone(),
                    EditorField::Suffix => stage.suffix = editor.clone(),
                    EditorField::Name => stage.name = editor.clone(),
                    EditorField::Language => stage.language = editor.clone(),
                    EditorField::Separator => stage.separator = editor.clone(),
                    _ => return Err("Clipboard Modify changed the identity of a source argument editor.".into()),
                }
                true
            }
            EditorSlot::Filter(field) => match (field, source_editor) {
                (FilterField::Templates, EditorState::Input(editor)) => { view.sections.template_filter = editor.clone(); true }
                (FilterField::Pipelines, EditorState::Input(editor)) => { view.sections.pipeline_filter = editor.clone(); true }
                (FilterField::Help, EditorState::Input(editor)) => { view.sections.help_filter = editor.clone(); true }
                _ => false,
            },
            EditorSlot::Template { .. } => manage::replace_editor_control(view, *slot, source_editor.clone()),
            EditorSlot::Pipeline { .. } | EditorSlot::PipelineStage { .. } => pipelines::replace_editor_control(view, *slot, source_editor.clone()),
        };
        if !replaced {
            return Err("Clipboard Modify could not restore one of its original editor controls.".into());
        }
    }
    view._source_sub = ClipboardModifyView::subscribe_source(
        &view.source,
        view.mount.clone(),
        view.section_revision,
        cx,
    );
    for stage in &mut view.stages {
        stage._subscriptions = ClipboardModifyView::subscribe_stage(
            StageOwner::Modify,
            stage.id,
            [
                &stage.prefix,
                &stage.suffix,
                &stage.name,
                &stage.language,
                &stage.separator,
            ],
            view.mount.clone(),
            view.section_revision,
            cx,
        );
    }
    sections::rebind(view, cx);
    manage::rebind(view, cx);
    pipelines::rebind(view, cx);
    Ok(())
}

pub(super) fn slots_match(
    source: &[(EditorSlot, EditorState)],
    destination: &[(EditorSlot, EditorState)],
) -> bool {
    slot_contract_matches(
        &source.iter().map(|(slot, state)| (*slot, state.kind())).collect::<Vec<_>>(),
        &destination
            .iter()
            .map(|(slot, state)| (*slot, state.kind()))
            .collect::<Vec<_>>(),
    )
}

fn slot_contract_matches(
    source: &[(EditorSlot, EditorKind)],
    destination: &[(EditorSlot, EditorKind)],
) -> bool {
    source.len() == destination.len()
        && source.iter().zip(destination).all(|(source, destination)| source == destination)
}

pub(super) fn prepare(
    source: &[(EditorSlot, EditorState)],
    destination: &[(EditorSlot, EditorState)],
    cx: &Context<ClipboardModifyView>,
) -> Result<Vec<PreparedPair>, String> {
    if !slots_match(source, destination) {
        return Err("Clipboard Modify's native editor set changed while preparing its new window.".into());
    }
    source
        .iter()
        .zip(destination)
        .map(|((slot, source), (_, destination))| {
            let receipt = match (source, destination) {
                (EditorState::Textarea(source), EditorState::Textarea(destination)) => {
                    TransferReceipt::Textarea(
                        source
                            .read(cx)
                            .preflight_transfer_to(&destination.read(cx))
                            .map_err(transfer_error_feedback)?,
                    )
                }
                (EditorState::Input(source), EditorState::Input(destination)) => {
                    TransferReceipt::Input(
                        source
                            .read(cx)
                            .preflight_transfer_to(&destination.read(cx))
                            .map_err(transfer_error_feedback)?,
                    )
                }
                _ => return Err("Clipboard Modify's native editor types changed during preparation.".into()),
            };
            Ok(PreparedPair {
                slot: *slot,
                source: source.clone(),
                destination: destination.clone(),
                receipt,
            })
        })
        .collect()
}

pub(super) fn source_eligibility(
    view: &ClipboardModifyView,
    cx: &Context<ClipboardModifyView>,
) -> Result<(), String> {
    for (_, editor) in controls(view) {
        match editor {
            EditorState::Textarea(editor) => {
                let state = editor.read(cx);
                let _eligibility = state.preflight_transfer_to(&state).map_err(transfer_error_feedback)?;
            }
            EditorState::Input(editor) => {
                let state = editor.read(cx);
                let _eligibility = state.preflight_transfer_to(&state).map_err(transfer_error_feedback)?;
            }
        };
    }
    Ok(())
}

pub(super) fn transition_admitted(
    source_current: bool,
    transition_requested: bool,
    operation_pending: bool,
    preview_active: bool,
) -> bool {
    source_current && transition_requested && !operation_pending && !preview_active
}

pub(super) fn rollback_authorized(
    exact_ticket: bool,
    source_receipt_matches: bool,
    source_host_current: bool,
    source_window_matches: bool,
    restored_mount_current: bool,
    restored_view_matches: bool,
    restored_mode_matches: bool,
) -> bool {
    exact_ticket
        && source_receipt_matches
        && source_host_current
        && source_window_matches
        && restored_mount_current
        && restored_view_matches
        && restored_mode_matches
}

pub(super) fn validate(
    pairs: Vec<PreparedPair>,
    cx: &Context<ClipboardModifyView>,
) -> Result<Vec<ValidatedPair>, String> {
    pairs
        .into_iter()
        .map(|pair| {
            let transfer = match (&pair.source, &pair.destination, pair.receipt) {
                (EditorState::Textarea(source), EditorState::Textarea(destination), TransferReceipt::Textarea(receipt)) => {
                    ValidatedTransfer::Textarea(
                        source
                            .read(cx)
                            .validate_transfer_to(&destination.read(cx), receipt)
                            .map_err(transfer_error_feedback)?,
                    )
                }
                (EditorState::Input(source), EditorState::Input(destination), TransferReceipt::Input(receipt)) => {
                    ValidatedTransfer::Input(
                        source
                            .read(cx)
                            .validate_transfer_to(&destination.read(cx), receipt)
                            .map_err(transfer_error_feedback)?,
                    )
                }
                _ => return Err("Clipboard Modify's native editor receipts do not match their exact controls.".into()),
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
    cx: &mut Context<ClipboardModifyView>,
) -> Result<(), String> {
    let mut applied = Vec::new();
    for pair in pairs {
        match apply_one(pair, cx) {
            Ok(pair) => applied.push(pair),
            Err((error, _, _)) => {
                for (slot, source, destination) in applied.into_iter().rev() {
                    if let Err(rollback_error) = reverse_one(slot, source, destination, cx) {
                        return Err(format!("{error}; editor transfer rollback failed: {rollback_error}"));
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
    cx: &mut Context<ClipboardModifyView>,
) -> Result<(EditorSlot, EditorState, EditorState), (String, EditorState, EditorState)> {
    let ValidatedPair { slot, source, destination, transfer } = pair;
    let rollback_source = source.clone();
    let rollback_destination = destination.clone();
    let result = match (source, destination, transfer) {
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
        _ => Err("Clipboard Modify's validated transfer changed editor type.".into()),
    };
    result
        .map(|()| (slot, rollback_source.clone(), rollback_destination.clone()))
        .map_err(|error| (error, rollback_source, rollback_destination))
}

fn reverse_one(
    _slot: EditorSlot,
    source: EditorState,
    destination: EditorState,
    cx: &mut Context<ClipboardModifyView>,
) -> Result<(), String> {
    match (source, destination) {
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
        _ => Err("Clipboard Modify could not restore a changed native editor pair.".into()),
    }
}

fn transfer_error_feedback(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => {
            "Finish text composition before changing Clipboard Modify's window.".into()
        }
        TextareaTransferError::NonPlainTextContent => {
            "Clipboard Modify contains protected text that cannot move between windows.".into()
        }
        TextareaTransferError::TextMismatch => {
            "Clipboard Modify text changed while preparing its new window. Try again.".into()
        }
        TextareaTransferError::StaleReceipt => {
            "Clipboard Modify editing state changed while preparing its new window. Try again.".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        EditorField, EditorKind, EditorSlot, FilterField, ScrollHandle,
        destination_activation_current, lost_source_recovery_authorized,
        automatic_focus_allowed, rollback_authorized, slot_contract_matches,
        transition_admitted,
    };
    use gpui_kit::{point, px};

    #[test]
    fn editor_slot_contract_requires_exact_identity_order_and_mode() {
        let source = [
            (EditorSlot::Source, EditorKind::Textarea),
            (
                EditorSlot::ModifyStage { stage: 4, field: EditorField::Prefix },
                EditorKind::Textarea,
            ),
            (EditorSlot::Filter(FilterField::Templates), EditorKind::Input),
            (
                EditorSlot::Template { row: 7, field: EditorField::Body },
                EditorKind::Textarea,
            ),
            (
                EditorSlot::Pipeline { row: 3, field: EditorField::Aliases },
                EditorKind::Input,
            ),
            (
                EditorSlot::PipelineStage { row: 3, stage: 9, field: EditorField::Separator },
                EditorKind::Textarea,
            ),
        ];
        let destination = source;
        assert!(slot_contract_matches(&source, &destination));
        assert!(!slot_contract_matches(&source, &destination[..2]));
        assert!(!slot_contract_matches(&source, &[source[1], source[0], source[2], source[3], source[4], source[5]]));
        assert!(!slot_contract_matches(&source, &[
            source[0],
            source[1],
            (EditorSlot::Template { row: 8, field: EditorField::Body }, EditorKind::Textarea),
            source[3],
            source[4],
            source[5],
        ]));
        assert!(!slot_contract_matches(&source, &[
            source[0],
            (source[1].0, EditorKind::Textarea),
            source[2],
            source[3],
            source[4],
            source[5],
        ]));
    }

    #[test]
    fn transition_admission_defers_busy_work_but_allows_retained_review_state() {
        assert!(transition_admitted(true, true, false, false));
        assert!(!transition_admitted(false, true, false, false));
        assert!(!transition_admitted(true, false, false, false));
        assert!(!transition_admitted(true, true, true, false));
        assert!(!transition_admitted(true, true, false, true));
        // Visible idle reviews are retained on the view and rebound by the new host.
        assert!(transition_admitted(true, true, false, false));
    }

    #[test]
    fn rollback_requires_the_exact_source_and_restored_mount() {
        assert!(rollback_authorized(true, true, true, true, true, true, true));
        for invalid in 0..7 {
            let mut checks = [true; 7];
            checks[invalid] = false;
            assert!(!rollback_authorized(
                checks[0], checks[1], checks[2], checks[3], checks[4], checks[5], checks[6],
            ));
        }
    }

    #[test]
    fn outer_scroll_offset_stages_into_a_distinct_host_handle() {
        let source = ScrollHandle::new();
        let destination = ScrollHandle::new();
        let offset = point(px(-17.0), px(-241.0));
        source.set_offset(offset);
        assert_eq!(destination.offset(), point(px(0.0), px(0.0)));

        super::stage_outer_scroll(&destination, source.offset());

        assert_eq!(source.offset(), offset);
        assert_eq!(destination.offset(), offset);
    }

    #[test]
    fn native_popout_activation_does_not_depend_on_queued_gpui_activity() {
        assert!(destination_activation_current(true, true, false));
        assert!(!destination_activation_current(true, false, true));
        assert!(destination_activation_current(false, true, true));
        assert!(!destination_activation_current(false, true, false));
    }

    #[test]
    fn recovered_focus_waits_for_an_explicit_tool_raise() {
        assert!(automatic_focus_allowed(true, false));
        assert!(!automatic_focus_allowed(true, true));
        assert!(!automatic_focus_allowed(false, false));
    }

    #[test]
    fn lost_source_recovery_requires_both_exact_hosts_and_the_live_ticket() {
        let exact = [true; 8];
        assert!(lost_source_recovery_authorized(
            exact[0], exact[1], exact[2], exact[3], exact[4], exact[5], exact[6], exact[7],
        ));
        for invalid in 0..8 {
            let mut checks = exact;
            checks[invalid] = false;
            assert!(!lost_source_recovery_authorized(
                checks[0], checks[1], checks[2], checks[3], checks[4], checks[5], checks[6], checks[7],
            ));
        }
    }

}
