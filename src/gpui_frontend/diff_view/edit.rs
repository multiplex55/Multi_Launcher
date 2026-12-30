//! Revision-guarded text merge and history actions.
use super::*;
use multi_launcher::diff::text_file::TextDocument;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditAction {
    Copy(DiffSide),
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditTarget {
    text: TextNavigationTarget,
    rules: u64,
    annotations: u64,
    row: Option<usize>,
    side: DiffSide,
}

impl EditTarget {
    fn capture(id: u64, model: &TextViewModel) -> Self {
        Self {
            text: TextNavigationTarget {
                id,
                sources: [model.left.source_id(), model.right.source_id()],
                revisions: [model.left.revision, model.right.revision],
            },
            rules: model.rules.revision,
            annotations: model.annotation_revision,
            row: model.current_row,
            side: model.active_side,
        }
    }
}

fn other(side: DiffSide) -> DiffSide {
    match side {
        DiffSide::Left => DiffSide::Right,
        DiffSide::Right => DiffSide::Left,
    }
}

fn document(model: &TextViewModel, side: DiffSide) -> &TextDocument {
    match side {
        DiffSide::Left => &model.left,
        DiffSide::Right => &model.right,
    }
}

fn editable(model: &TextViewModel, side: DiffSide) -> bool {
    let index = match side {
        DiffSide::Left => 0,
        DiffSide::Right => 1,
    };
    model.large_file_tier.editable()
        && !document(model, side).read_only
        && !model.external_conflict[index]
}

fn edit_available(model: &TextViewModel, action: EditAction) -> bool {
    match action {
        EditAction::Copy(from) => {
            model.comparison_is_fresh()
                && model.external_conflict == [false, false]
                && editable(model, other(from))
                && model
                    .current_row
                    .and_then(|row| model.comparison.as_ref()?.navigation.row_to_hunk.get(row))
                    .is_some_and(Option::is_some)
        }
        EditAction::Undo => {
            editable(model, model.active_side) && document(model, model.active_side).can_undo()
        }
        EditAction::Redo => {
            editable(model, model.active_side) && document(model, model.active_side).can_redo()
        }
    }
}

fn apply_edit(
    model: &mut TextViewModel,
    target: EditTarget,
    action: EditAction,
) -> Result<bool, String> {
    if EditTarget::capture(target.text.id, model) != target || !edit_available(model, action) {
        return Ok(false);
    }
    match action {
        EditAction::Copy(from) => {
            model.copy_hunk(from)?;
            model.active_side = other(from);
            Ok(true)
        }
        EditAction::Undo => Ok(model.undo()),
        EditAction::Redo => Ok(model.redo()),
    }
}

fn edit_key(key: &str, modifiers: Modifiers, held: bool) -> Option<EditAction> {
    if held {
        return None;
    }
    let control = Modifiers {
        control: true,
        ..Default::default()
    };
    let copy = Modifiers {
        control: true,
        alt: true,
        ..Default::default()
    };
    let redo = Modifiers {
        control: true,
        shift: true,
        ..Default::default()
    };
    match (key, modifiers) {
        ("right", m) if m == copy => Some(EditAction::Copy(DiffSide::Left)),
        ("left", m) if m == copy => Some(EditAction::Copy(DiffSide::Right)),
        ("z", m) if m == control => Some(EditAction::Undo),
        ("z", m) if m == redo => Some(EditAction::Redo),
        ("y", m) if m == control => Some(EditAction::Redo),
        _ => None,
    }
}

impl DiffView {
    fn edit_target(&self, cx: &App) -> Option<EditTarget> {
        if self.action_blocked(cx)
            || self.pending.is_some()
            || self.path_request.is_some()
            || !matches!(
                &self.workspace.current_view.view,
                DomainView::TextCompare(_)
            )
        {
            return None;
        }
        let id = self.current_view_id();
        Some(EditTarget::capture(id, &self.comparisons.get(&id)?.model))
    }

    fn text_edit_action(
        &mut self,
        mount: MountIdentity,
        target: EditTarget,
        action: EditAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.callback_current(mount, window, cx)
            || self.composing(cx)
            || self.edit_target(cx) != Some(target)
        {
            return false;
        }
        let Some(comparison) = self.comparisons.get_mut(&target.text.id) else {
            return false;
        };
        let applied = match apply_edit(&mut comparison.model, target, action) {
            Ok(applied) => applied,
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                return false;
            }
        };
        if applied {
            self.discard = None;
            self.error = None;
            comparison.lines = Comparison::index_sources(&comparison.model);
            comparison.viewport.invalidate();
            *comparison.projection.borrow_mut() = None;
            let current = EditTarget::capture(target.text.id, &comparison.model).text;
            if comparison.model.find_open && self.find.target == Some(target.text) {
                self.find.target = Some(current);
            }
            if comparison.model.recalculating {
                self.poll_text_comparison(current, cx);
            }
        }
        cx.notify();
        applied
    }

    pub(super) fn render_text_edit(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(target) = self.edit_target(cx) else {
            return Vec::new();
        };
        let model = &self.comparisons[&target.text.id].model;
        let mount = self.mount;
        [
            (
                "Copy →",
                "Copy left to right (Ctrl+Alt+Right)",
                EditAction::Copy(DiffSide::Left),
            ),
            (
                "← Copy",
                "Copy right to left (Ctrl+Alt+Left)",
                EditAction::Copy(DiffSide::Right),
            ),
            ("Undo", "Undo on active pane (Ctrl+Z)", EditAction::Undo),
            (
                "Redo",
                "Redo on active pane (Ctrl+Shift+Z)",
                EditAction::Redo,
            ),
        ]
        .into_iter()
        .map(|(label, tooltip, action)| {
            Button::new(format!("diff-text-edit-{label}"))
                .label(label)
                .accessibility_label(tooltip)
                .tooltip(tooltip)
                .small()
                .tab_stop(true)
                .disabled(!edit_available(model, action))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.text_edit_action(mount, target, action, window, cx);
                }))
                .into_any_element()
        })
        .collect()
    }

    pub(super) fn handle_text_edit_key(
        &mut self,
        mount: MountIdentity,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = edit_key(
            &event.keystroke.key,
            event.keystroke.modifiers,
            event.is_held,
        ) else {
            return false;
        };
        // Draft and Find fields retain their own text editing shortcuts.
        if self
            .inputs
            .iter()
            .any(|input| input.focus_handle(cx).contains_focused(window, cx))
            || self
                .paths
                .iter()
                .any(|input| input.focus_handle(cx).contains_focused(window, cx))
            || self
                .find
                .input
                .focus_handle(cx)
                .contains_focused(window, cx)
        {
            return false;
        }
        let Some(target) = self.edit_target(cx) else {
            return false;
        };
        self.text_edit_action(mount, target, action, window, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison() -> TextViewModel {
        let mut model = TextViewModel::new_memory(
            "prefix\nleft\nsuffix\n".into(),
            "prefix\nright\nsuffix\n".into(),
            &Default::default(),
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !model.comparison_is_fresh() && std::time::Instant::now() < deadline {
            model.poll();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(model.comparison_is_fresh());
        let row = model
            .comparison
            .as_ref()
            .unwrap()
            .navigation
            .row_to_hunk
            .iter()
            .position(Option::is_some)
            .unwrap();
        model.set_current_row(Some(row));
        model
    }

    #[::core::prelude::v1::test]
    fn copy_both_directions_undo_redo_use_document_revisions() {
        for from in [DiffSide::Left, DiffSide::Right] {
            let mut model = comparison();
            let target = EditTarget::capture(17, &model);
            let destination = other(from);
            let original = document(&model, destination).source().to_owned();
            let copied = document(&model, from).source().to_owned();
            let revision = document(&model, destination).revision;
            assert!(apply_edit(&mut model, target, EditAction::Copy(from)).unwrap());
            assert_eq!(document(&model, destination).source(), copied);
            assert!(document(&model, destination).revision > revision);
            assert_eq!(model.active_side, destination);
            assert!(!apply_edit(&mut model, target, EditAction::Copy(from)).unwrap());

            let undo = EditTarget::capture(17, &model);
            assert!(apply_edit(&mut model, undo, EditAction::Undo).unwrap());
            assert_eq!(document(&model, destination).source(), original);
            let redo = EditTarget::capture(17, &model);
            assert!(apply_edit(&mut model, redo, EditAction::Redo).unwrap());
            assert_eq!(document(&model, destination).source(), copied);
        }
    }

    #[::core::prelude::v1::test]
    fn stale_and_protected_edit_targets_are_rejected() {
        let mut model = comparison();
        let target = EditTarget::capture(9, &model);
        let mut stale = target;
        stale.rules = stale.rules.wrapping_add(1);
        assert!(!apply_edit(&mut model, stale, EditAction::Copy(DiffSide::Left)).unwrap());
        stale = target;
        stale.annotations = stale.annotations.wrapping_add(1);
        assert!(!apply_edit(&mut model, stale, EditAction::Copy(DiffSide::Left)).unwrap());
        stale = target;
        stale.row = None;
        assert!(!apply_edit(&mut model, stale, EditAction::Copy(DiffSide::Left)).unwrap());
        stale = target;
        stale.side = other(stale.side);
        assert!(!apply_edit(&mut model, stale, EditAction::Copy(DiffSide::Left)).unwrap());
        model.right.read_only = true;
        assert!(!apply_edit(&mut model, target, EditAction::Copy(DiffSide::Left)).unwrap());
        model.right.read_only = false;
        model.external_conflict[0] = true;
        assert!(!apply_edit(&mut model, target, EditAction::Copy(DiffSide::Left)).unwrap());
        assert_eq!(model.right.source(), "prefix\nright\nsuffix\n");
    }

    #[::core::prelude::v1::test]
    fn edit_shortcuts_preserve_back_and_ignore_repeats() {
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        let copy = Modifiers {
            control: true,
            alt: true,
            ..Default::default()
        };
        let redo = Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(edit_key("left", alt, false), None);
        assert_eq!(
            edit_key("right", copy, false),
            Some(EditAction::Copy(DiffSide::Left))
        );
        assert_eq!(
            edit_key("left", copy, false),
            Some(EditAction::Copy(DiffSide::Right))
        );
        assert_eq!(edit_key("z", ctrl, false), Some(EditAction::Undo));
        assert_eq!(edit_key("z", redo, false), Some(EditAction::Redo));
        assert_eq!(edit_key("y", ctrl, false), Some(EditAction::Redo));
        assert_eq!(edit_key("z", ctrl, true), None);
    }
}
