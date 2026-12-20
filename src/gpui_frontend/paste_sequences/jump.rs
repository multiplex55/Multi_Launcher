//! Jump targets for the mounted Paste Sequences editor.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use super::source_picker::SourceKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PickerScope {
    pub(super) kind: SourceKind,
    pub(super) instance: u64,
    pub(super) catalog: Option<u64>,
    pub(super) inserting: bool,
    pub(super) can_insert: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    revision: Option<u64>,
    selected: Option<SequenceId>,
    mode: PlaybackMode,
    selected_step: Option<u64>,
    steps: usize,
    ready: bool,
    confirmation: Option<SequenceId>,
    picker: Option<PickerScope>,
    blocked: bool,
}

impl Scope {
    pub(super) fn new(view: &PasteSequencesView) -> Self {
        Self {
            revision: view.snapshot.as_ref().map(SequenceSnapshot::revision),
            selected: view.draft.source.id,
            mode: view.draft.source.mode,
            selected_step: view.draft.selected,
            steps: view.draft.steps.len(),
            ready: matches!(view.preview, preview::DraftPreview::Ready { .. }),
            confirmation: view.remove_confirmation.as_ref().map(|c| c.id),
            picker: view.picker.as_ref().map(|picker| picker.jump_scope(view.draft.steps.len() < MAX_STEPS_PER_SEQUENCE)),
            blocked: !view.open || view.suspended || view.rehosting || view.busy()
                || view.reset_after_removal
                || view.admission.is_fenced()
                || view.prompt.is_some() || view.preview.preparing(),
        }
    }

    pub(super) fn allows(self, name: &str) -> bool {
        !self.blocked && if let Some(picker) = self.picker {
            match name {
                "picker-search" => !picker.inserting,
                "picker-insert" => picker.can_insert,
                "picker-cancel" => true,
                _ => !picker.inserting && name.starts_with("picker-row-"),
            }
        } else if self.confirmation.is_some() {
            matches!(name, "confirm-remove" | "keep")
        } else {
            !matches!(name, "confirm-remove" | "keep") && !name.starts_with("picker-")
        }
    }
}

pub(super) fn button_target(intent: EditorIntent) -> Option<(&'static str, u64)> {
    Some(match intent {
        EditorIntent::Rehost => ("host", 0),
        EditorIntent::PlaybackSettings => ("playback-settings", 1),
        EditorIntent::New => ("new-sequence", 2),
        EditorIntent::AskRemove(_) => ("remove-saved", 3),
        EditorIntent::ConfirmRemove(_) => ("confirm-remove", 10),
        EditorIntent::Keep => ("keep", 11),
        EditorIntent::Mode(PlaybackMode::Automatic) => ("mode-automatic", 1_000_002),
        EditorIntent::Mode(PlaybackMode::ManualAdvance) => ("mode-manual", 1_000_003),
        EditorIntent::Mode(PlaybackMode::PasteToAdvance) => ("mode-paste-to-advance", 1_000_004),
        EditorIntent::Add => ("add-temporary-text", 1_000_005),
        EditorIntent::Move(-1) => ("move-up", 1_000_006),
        EditorIntent::Move(1) => ("move-down", 1_000_007),
        EditorIntent::RemoveSelected(_) => ("remove-step", 1_000_008),
        EditorIntent::Preview => ("preview", 1_000_009),
        EditorIntent::RunOnce => ("run-once", 1_000_010),
        EditorIntent::Run => ("run", 1_000_011),
        EditorIntent::Save => ("save", 1_000_012),
        EditorIntent::Start => ("start", 1_000_013),
        EditorIntent::Next => ("next", 1_000_014),
        EditorIntent::CancelRun | EditorIntent::CancelReadyRun => ("cancel-run", 1_000_015),
        EditorIntent::Cancel => ("cancel-editor", 1_000_016),
        _ => return None,
    })
}

pub(super) fn saved_target(id: SequenceId) -> String {
    format!("saved-sequence-{}", id.get())
}

impl PasteSequencesView {
    fn jump_target_allowed(&self, name: &str, cx: &App) -> bool {
        if !Scope::new(self).allows(name) { return false; }
        if name.starts_with("picker-") {
            return self.picker.as_ref().is_some_and(|picker| picker.jump_target_allowed(name, cx));
        }
        if let Some(id) = name.strip_prefix("saved-sequence-") {
            return id.parse::<u64>().ok().and_then(SequenceId::from_raw)
                .is_some_and(|id| self.snapshot.as_ref().and_then(|s| s.sequence(id)).is_some());
        }
        let locked = self.snapshot.is_none() || self.draft_blocked();
        let index = self.draft.selected.and_then(|key| self.draft.index(key));
        match name {
            "host" => !self.rehost_blocked(),
            "playback-settings" => !self.suspended,
            "new-sequence" | "save" => self.snapshot.is_some(),
            "remove-saved" => self.draft.source.id.and_then(|id| self.snapshot.as_ref()?.sequence(id))
                .is_some_and(|s| cfg!(windows) || s.hotkey.is_none()),
            "confirm-remove" | "keep" => self.remove_confirmation.as_ref().is_some_and(|c|
                self.snapshot.as_ref().is_some_and(|s| c.matches_snapshot(s))),
            "name" | "mode-automatic" | "mode-manual" | "mode-paste-to-advance" => !locked,
            "start-hotkey" => !locked && cfg!(windows),
            "add-temporary-text" => !locked && self.draft.steps.len() < MAX_STEPS_PER_SEQUENCE,
            "move-up" => !locked && index.is_some_and(|i| i > 0),
            "move-down" => !locked && index.is_some_and(|i| i + 1 < self.draft.steps.len()),
            "remove-step" => !locked && index.is_some(),
            "preview" => !self.draft.steps.is_empty(),
            "run-once" | "run" => !self.draft.steps.is_empty() && self.ready_run_generation(cx).is_some(),
            "start" | "next" | "cancel-run" => {
                let (start, next, cancel, ready_cancel, _) = self.playback_controls(cx);
                match name { "start" => start, "next" => next, _ => cancel || ready_cancel }
            }
            "cancel-editor" => !self.intent_blocked(EditorIntent::Cancel, cx),
            _ => false,
        }
    }
    pub(super) fn jump_button_focus(&self, name: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.jump_focus.borrow_mut().entry(name.to_owned())
            .or_insert_with(|| cx.focus_handle()).clone()
    }
    pub(super) fn jump_wrap(
        &self, element: impl IntoElement, name: String, label: &str, kind: TargetKind,
        order: u64, focus: FocusHandle, enabled: bool, cx: &App,
    ) -> AnyElement {
        if !enabled || !self.jump_scope.is_some_and(|scope| scope.allows(&name)) {
            return element.into_any_element();
        }
        let Some(draft) = self.jump_draft.clone() else { return element.into_any_element() };
        self.jump_focus.borrow_mut().insert(name.clone(), focus);
        self.jump.wrap(element, name, label, kind, order, Some(draft), cx)
    }

    pub(in crate::gpui_frontend) fn handle_paste_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if super::scoped_jump::consume_owned_held(&mut self.jump.controller, receipt) {
            return true;
        }
        if !self.jump.controller.should_process_key_down(receipt) { return false; }
        let scope = Scope::new(self);
        if !self.mount.is_current() || !self.owns_focus(window, cx) || !window.is_window_active()
            || window.has_active_dialog(cx) || scope.blocked || self.jump_scope != Some(scope)
        {
            let retired = self.jump.controller.retire();
            *self.jump.frame.borrow_mut() = None;
            if retired { cx.notify(); }
            return false;
        }
        let slot = self.jump.frame.clone();
        let frame = slot.borrow();
        let retired = self.jump.controller.reconcile_frame(frame.as_ref());
        let outcome = self.jump.controller.process_key_down(receipt, frame.as_ref(), self.jump.generation);
        if let Some(target) = outcome.selected_target.filter(|id| frame.as_ref().is_some_and(|f| f.has_target(id)))
            && let SemanticTargetId::Named(name) = target.semantic()
            && scope.allows(name)
            && self.jump_target_allowed(name, cx)
            && let Some(focus) = self.jump_focus.borrow().get(name)
        {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::{button_target, saved_target, EditorIntent, PickerScope, PlaybackMode, Scope, SequenceId, SourceKind};
    #[test]
    fn nested_surfaces_and_confirmation_exclude_parent_targets() {
        let mut scope = Scope {
            revision: Some(1), selected: None, mode: PlaybackMode::Automatic,
            selected_step: None, steps: 0, ready: false, confirmation: None, picker: None, blocked: true,
        };
        assert!(!scope.allows("new-sequence"));
        scope.blocked = false;
        assert!(scope.allows("new-sequence"));
        assert!(!scope.allows("keep"));
    }
    #[test]
    fn activation_is_separate_from_hint_target_resolution() {
        assert_eq!(button_target(EditorIntent::Save).map(|t| t.0), Some("save"));
        assert!(button_target(EditorIntent::ChooseStep(1)).is_none());
    }
    #[test]
    fn picker_scope_excludes_parent_and_expires_on_picker_or_catalog_change() {
        let picker = PickerScope {
            kind: SourceKind::Snippet, instance: 10, catalog: Some(11),
            inserting: false, can_insert: false,
        };
        let scope = Scope {
            revision: Some(1), selected: None, mode: PlaybackMode::Automatic,
            selected_step: None, steps: 0, ready: false, confirmation: None,
            picker: Some(picker), blocked: false,
        };
        assert!(scope.allows("picker-search"));
        assert!(scope.allows("picker-row-11-4"));
        assert!(scope.allows("picker-cancel"));
        assert!(!scope.allows("picker-insert"));
        assert!(!scope.allows("new-sequence"));
        assert!(!scope.allows("keep"));
        let inserting = Scope { picker: Some(PickerScope { inserting: true, ..picker }), ..scope };
        assert!(!inserting.allows("picker-search"));
        assert!(!inserting.allows("picker-row-11-4"));
        assert!(inserting.allows("picker-cancel"));
        assert!(Scope { picker: Some(PickerScope { can_insert: true, ..picker }), ..scope }.allows("picker-insert"));
        for replacement in [
            PickerScope { kind: SourceKind::History, ..picker },
            PickerScope { instance: 12, ..picker },
            PickerScope { catalog: Some(13), ..picker },
        ] {
            assert_ne!(scope, Scope { picker: Some(replacement), ..scope });
        }
        assert!(!Scope { blocked: true, ..scope }.allows("picker-cancel"));
    }
    #[test]
    fn saved_identity_survives_reordering_and_revision_changes_retire_scope() {
        let id = SequenceId::from_raw(42).unwrap();
        assert_eq!(saved_target(id), "saved-sequence-42");
        let before = Scope {
            revision: Some(1), selected: Some(id), mode: PlaybackMode::Automatic,
            selected_step: None, steps: 0, ready: false, confirmation: None, picker: None, blocked: false,
        };
        assert_ne!(before, Scope { revision: Some(2), ..before });
        let confirmation = Scope { confirmation: Some(id), ..before };
        assert!(!confirmation.allows(&saved_target(id)));
        assert!(confirmation.allows("keep"));
    }
}
