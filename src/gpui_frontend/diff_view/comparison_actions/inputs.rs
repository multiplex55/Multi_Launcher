//! The Edit Inputs draft belongs to one pair, independently of Compare text.
use super::*;

pub(super) fn source_target(id: u64, model: &TextViewModel) -> TextNavigationTarget {
    TextNavigationTarget {
        id,
        sources: [model.left.source_id(), model.right.source_id()],
        revisions: [model.left.revision, model.right.revision],
    }
}

fn apply_pair(
    item: &mut Comparison,
    current_id: u64,
    target: TextNavigationTarget,
    [left, right]: [String; 2],
) -> Result<Option<TextNavigationTarget>, String> {
    if item.model.origin != TextCompareOrigin::Memory
        || source_target(current_id, &item.model) != target
    {
        return Err(
            "The comparison changed. Cancel and reopen Edit Inputs to review the latest text."
                .into(),
        );
    }
    // The model validates both sides before mutating either document. It owns
    // undo history and invalidates only annotations affected by a replacement.
    if !item.model.replace_memory_sources(left, right)? {
        return Ok(None);
    }
    item.lines = Comparison::index_sources(&item.model);
    item.viewport.invalidate();
    item.projection.borrow_mut().take();
    Ok(Some(source_target(current_id, &item.model)))
}

pub(in super::super) struct InputEditor {
    pub(super) target: TextNavigationTarget,
    pub(super) fields: [Entity<TextareaState>; 2],
    pub(super) error: Option<String>,
    pub(super) revisions: [u64; 2],
    _subscriptions: [Subscription; 2],
}

impl InputEditor {
    pub(super) fn session(&self) -> EntityId {
        self.fields[0].entity_id()
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.fields
            .iter()
            .any(|input| input.read(cx).has_active_composition())
    }

    fn new(
        target: TextNavigationTarget,
        model: &TextViewModel,
        window: &mut Window,
        cx: &mut Context<DiffView>,
    ) -> Self {
        let fields = [model.left.source(), model.right.source()].map(|source| {
            let input = cx.new(|cx| TextareaState::new(window, cx).context_menu(false).rows(16));
            input.update(cx, |input, cx| {
                input.set_value(source.to_owned(), window, cx)
            });
            input
        });
        let subscriptions = [0, 1].map(|index| {
            cx.subscribe(
                &fields[index],
                move |view, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && let Some(editor) = view.edit_inputs.as_mut()
                        && editor.fields[index].entity_id() == input.entity_id()
                    {
                        editor.revisions[index] = editor.revisions[index].wrapping_add(1);
                        editor.error = None;
                        cx.notify();
                    }
                },
            )
        });
        Self {
            target,
            fields,
            revisions: [0; 2],
            error: None,
            _subscriptions: subscriptions,
        }
    }
}

impl DiffView {
    pub(super) fn memory_target(&self) -> Option<TextNavigationTarget> {
        if !matches!(&self.workspace.current_view.view, DomainView::TextCompare(state)
            if state.origin == TextCompareOrigin::Memory)
        {
            return None;
        }
        let id = self.current_view_id();
        let model = &self.comparisons.get(&id)?.model;
        (model.origin == TextCompareOrigin::Memory).then(|| source_target(id, model))
    }

    pub(super) fn edit_inputs_button(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let target = self.memory_target()?;
        let mount = self.mount;
        Some(
            Button::new("diff-edit-inputs")
                .small()
                .label("Edit Inputs…")
                .tab_stop(true)
                .disabled(
                    self.action_blocked(cx)
                        || self.pending.is_some()
                        || self.path_request.is_some(),
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx)
                        || view.action_blocked(cx)
                        || view.memory_target() != Some(target)
                        || view.pending.is_some()
                        || view.path_request.is_some()
                    {
                        return;
                    }
                    let editor =
                        InputEditor::new(target, &view.comparisons[&target.id].model, window, cx);
                    editor.fields[0].focus_handle(cx).focus(window, cx);
                    view.discard = None;
                    view.edit_inputs = Some(editor);
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(in super::super) fn cancel_edit_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .edit_inputs
            .as_ref()
            .is_none_or(|editor| editor.composing(cx))
        {
            return;
        }
        self.input_read.retire();
        self.edit_inputs = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn apply_inputs(
        &mut self,
        mount: MountIdentity,
        session: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.callback_current(mount, window, cx)
            || self.picker_pending()
            || self.running.get()
            || self.pending.is_some()
            || self.path_request.is_some()
            || self.folder_rules.is_some()
            || self.text_rules.is_some()
            || folder::mutation_active()
        {
            return;
        }
        let Some(editor) = self
            .edit_inputs
            .as_ref()
            .filter(|e| e.session() == session && !e.composing(cx))
        else {
            return;
        };
        let target = editor.target;
        let result = if self.memory_target() == Some(target) {
            let texts = editor
                .fields
                .each_ref()
                .map(|input| input.read(cx).value().to_string());
            let id = self.current_view_id();
            let Some(item) = self.comparisons.get_mut(&id) else {
                return;
            };
            apply_pair(item, id, target, texts)
        } else {
            Err("The comparison changed. Cancel and reopen Edit Inputs to continue.".into())
        };
        match result {
            Err(error) => {
                if let Some(editor) = &mut self.edit_inputs {
                    editor.error = Some(error);
                }
            }
            Ok(next) => {
                self.edit_inputs = None;
                self.error = None;
                self.focus.focus(window, cx);
                if let Some(next) = next {
                    if self.find.target == Some(target) {
                        self.find.target = Some(next);
                    }
                    self.poll_text_comparison(next, cx);
                }
            }
        }
        cx.notify();
    }

    pub(in super::super) fn render_edit_inputs(&self, cx: &Context<Self>) -> AnyElement {
        let Some(editor) = &self.edit_inputs else {
            return div().into_any_element();
        };
        let mount = self.mount;
        let session = editor.session();
        let blocked = self.input_read.pending() || editor.composing(cx);
        let columns = ["Left text", "Right text"]
            .into_iter()
            .enumerate()
            .map(|(index, label)| {
                let field = &editor.fields[index];
                let paste = if index == 0 {
                    "Paste Left"
                } else {
                    "Paste Right"
                };
                div()
                    .id(("diff-edit-column", index))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .flex_1()
                    .min_w(px(0.))
                    .child(Label::new(label).id("diff-edit-heading"))
                    .child(
                        div()
                            .capture_action(cx.listener(
                                move |view, _: &gpui_kit::base::input::Paste, window, cx| {
                                    cx.stop_propagation();
                                    view.paste_edit_input(
                                        mount,
                                        session,
                                        index,
                                        input_read::PasteMode::Selection,
                                        window,
                                        cx,
                                    );
                                },
                            ))
                            .child(Textarea::new(field).aria_label(label).tab_index(0)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                Button::new(("diff-edit-paste", index))
                                    .small()
                                    .label(paste)
                                    .tab_stop(true)
                                    .disabled(blocked)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        view.paste_edit_input(
                                            mount,
                                            session,
                                            index,
                                            input_read::PasteMode::WholeSide,
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                Label::new(format!("{} bytes", field.read(cx).value().len()))
                                    .id("diff-edit-byte-count"),
                            ),
                    )
            });
        div().flex().flex_col().flex_1().min_h(px(0.)).gap_2()
            .child(Label::new("Edit Inputs"))
            .child(div().id("diff-edit-inputs-body").flex().flex_col().flex_1().min_h(px(0.)).gap_2().overflow_y_scroll()
                .child(Label::new("Empty text is allowed. Each side can contain up to 8 MiB and 100,000 lines."))
                .child(Label::new("Text stays in Diff until you use Save As or Export."))
                .child(div().flex().gap_2().children(columns)))
            .children(editor.error.clone().map(|error| Label::new(error).id("diff-edit-error")))
            .child(div().flex().gap_2()
                .child(Button::new("diff-edit-apply").label("Apply Inputs").tab_stop(true).disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| view.apply_inputs(mount, session, window, cx))))
                .child(Button::new("diff-edit-cancel").label("Cancel").tab_stop(true)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.callback_current(mount, window, cx) && view.edit_inputs.as_ref().is_some_and(|e| e.session() == session) {
                            view.cancel_edit_inputs(window, cx);
                        }
                    }))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comparison() -> Comparison {
        let model =
            TextViewModel::new_memory("left\r\nx".into(), "right".into(), &Default::default())
                .unwrap();
        Comparison::new(model, Default::default())
    }

    #[::core::prelude::v1::test]
    fn edit_retains_pair_history_and_unchanged_side_annotations() {
        let mut item = comparison();
        item.model.left.replace_source("previous".into()).unwrap();
        item.model.left.toggle_bookmark(0);
        item.model.right.toggle_bookmark(0);
        let before = source_target(12, &item.model);
        let next = apply_pair(&mut item, 12, before, ["λ\né".into(), "right".into()])
            .unwrap()
            .unwrap();
        assert_eq!(next.id, before.id);
        assert_eq!(next.sources, before.sources);
        assert_eq!(
            next.revisions,
            [before.revisions[0] + 1, before.revisions[1]]
        );
        assert_eq!(&item.model.left.source()[item.lines[0][1].clone()], "é");
        assert!(item.model.left.bookmarks().is_empty());
        assert!(
            item.model
                .annotation_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("bookmarks"))
        );
        assert!(item.model.right.is_bookmarked(0) && !item.model.right.is_dirty());
        item.model.active_side = DiffSide::Left;
        assert!(item.model.undo());
        assert_eq!(item.model.left.source(), "previous");
        assert!(item.model.left.is_bookmarked(0));
        assert!(item.model.undo());
        assert_eq!(item.model.left.source(), "left\r\nx");
    }

    #[::core::prelude::v1::test]
    fn unchanged_or_invalid_draft_cannot_partially_update_the_pair() {
        let mut item = comparison();
        let target = source_target(8, &item.model);
        assert!(
            apply_pair(&mut item, 8, target, ["left\r\nx".into(), "right".into()])
                .unwrap()
                .is_none()
        );
        let too_many = "\n".repeat(multi_launcher::diff::model::MEMORY_TEXT_MAX_LINES + 1);
        assert!(apply_pair(&mut item, 8, target, ["new left".into(), too_many]).is_err());
        assert_eq!(source_target(8, &item.model), target);
        assert_eq!(item.model.left.source(), "left\r\nx");
        assert!(!item.model.has_dirty() && !item.model.left.can_undo());
    }

    #[::core::prelude::v1::test]
    fn editor_rejects_other_views_swapped_equal_revisions_and_later_edits() {
        let mut item = comparison();
        let initial = source_target(7, &item.model);
        let draft = || ["a".to_string(), "b".to_string()];
        assert!(apply_pair(&mut item, 8, initial, draft()).is_err());
        let swapped = item.swap_text(7);
        assert_eq!(initial.revisions, swapped.revisions);
        assert!(apply_pair(&mut item, 7, initial, draft()).is_err());
        item.model.left.replace_source("newer".into()).unwrap();
        assert!(apply_pair(&mut item, 7, swapped, draft()).is_err());
        assert_eq!(item.model.left.source(), "newer");
        assert_eq!(item.model.right.source(), "left\r\nx");
    }
}
