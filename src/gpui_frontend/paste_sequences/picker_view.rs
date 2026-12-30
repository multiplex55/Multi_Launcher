use super::source_picker::{InsertOutcome, SourceKind, SourcePicker};
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;

pub(super) struct PickerView {
    token: Arc<()>,
    jump_instance: u64,
    kind: SourceKind,
    pub(super) query: Entity<InputState>,
    scroll: ScrollHandle,
    data: Option<SourcePicker>,
    inserting: bool,
    pub(super) needs_reveal: bool,
    _query_watch: Subscription,
}

impl PickerView {
    pub(super) fn jump_scope(&self, has_capacity: bool) -> jump::PickerScope {
        jump::PickerScope {
            kind: self.kind,
            instance: self.jump_instance,
            catalog: self.data.as_ref().map(SourcePicker::jump_generation),
            inserting: self.inserting,
            can_insert: has_capacity && !self.pending() && self.data.as_ref().is_some_and(SourcePicker::can_insert),
        }
    }

    pub(super) fn jump_target_allowed(&self, name: &str, cx: &App) -> bool {
        match name {
            "picker-search" => !self.inserting,
            "picker-insert" => !self.pending() && self.data.as_ref().is_some_and(SourcePicker::can_insert),
            "picker-cancel" => true,
            _ if !self.inserting && name.starts_with("picker-row-") => {
                let query = self.query.read(cx).value();
                self.data.as_ref().is_some_and(|data| data.has_jump_row(query.as_str(), name))
            }
            _ => false,
        }
    }

    pub(super) fn placeholder(&self) -> &'static str {
        picker_placeholder(self.kind)
    }

    pub(super) fn pending(&self) -> bool {
        self.data.is_none() || self.inserting
    }

    pub(super) fn replace_query(
        &mut self,
        query: Entity<InputState>,
        cx: &mut Context<PasteSequencesView>,
    ) {
        self._query_watch = cx.observe(&query, |_, _, cx| cx.notify());
        self.query = query;
    }
}

fn picker_placeholder(kind: SourceKind) -> &'static str {
    match kind {
        SourceKind::Snippet => "Search aliases, tags, and visible text",
        SourceKind::History => "Search this history snapshot",
    }
}

impl PasteSequencesView {
    pub(super) fn open_picker(
        &mut self,
        kind: SourceKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.kind == kind)
        {
            self.close_picker(window, cx);
            return;
        }
        self.jump_focus.borrow_mut().retain(|name, _| !name.starts_with("picker-"));
        self.draft.reveal_step = None;
        let token = Arc::new(());
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(picker_placeholder(kind)));
        let watch = cx.observe(&query, |_, _, cx| cx.notify());
        query.focus_handle(cx).focus(window, cx);
        self.picker = Some(PickerView {
            token: token.clone(),
            jump_instance: source_picker::next_picker_generation(),
            kind,
            query,
            scroll: ScrollHandle::new(),
            data: None,
            inserting: false,
            needs_reveal: true,
            _query_watch: watch,
        });
        let mount = self.receipt();
        let draft = self.draft.name.entity_id();
        cx.spawn_in(window, async move |owner, cx| {
            let data = cx
                .background_executor()
                .spawn(async move { kind.read() })
                .await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if view.live(&mount, window) && view.draft.name.entity_id() == draft {
                    if let Some(picker) = view
                        .picker
                        .as_mut()
                        .filter(|picker| Arc::ptr_eq(&picker.token, &token))
                    {
                        picker.data = Some(SourcePicker::new(data));
                        picker.needs_reveal = true;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn close_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picker.take().is_none() {
            return false;
        }
        self.jump_focus.borrow_mut().retain(|name, _| !name.starts_with("picker-"));
        self.last_editor_focus = None;
        self.draft.name.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn insert_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.steps.len() >= MAX_STEPS_PER_SEQUENCE {
            return;
        }
        let Some(picker) = self.picker.as_mut().filter(|picker| !picker.pending()) else {
            return;
        };
        let Some(request) = picker.data.as_mut().and_then(SourcePicker::begin_insert) else {
            return;
        };
        picker.inserting = true;
        let token = picker.token.clone();
        let mount = self.receipt();
        let draft = self.draft.name.entity_id();
        cx.notify();
        cx.spawn_in(window, async move |owner, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { request.resolve() })
                .await;
            let _ = owner.update_in(cx, |view, window, cx| {
                if !view.live(&mount, window) || view.draft.name.entity_id() != draft {
                    return;
                }
                let Some(picker) = view
                    .picker
                    .as_mut()
                    .filter(|picker| Arc::ptr_eq(&picker.token, &token))
                else {
                    return;
                };
                picker.inserting = false;
                let Some(data) = picker.data.as_mut() else {
                    return;
                };
                match data.finish_insert(result) {
                    InsertOutcome::Accepted(step)
                        if view.draft.steps.len() < MAX_STEPS_PER_SEQUENCE =>
                    {
                        view.draft.add_step(step, window, cx);
                        view.preview.clear();
                        view.close_picker(window, cx);
                    }
                    InsertOutcome::RefreshRequired => {
                        view.jump_focus.borrow_mut().retain(|name, _| !name.starts_with("picker-row-"));
                        picker
                            .query
                            .update(cx, |query, cx| query.set_value("", window, cx));
                        picker.scroll.set_offset(point(px(0.0), px(0.0)));
                        picker.needs_reveal = true;
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[inline(never)]
    pub(super) fn picker_body(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.picker.as_ref()?;
        let title = match picker.kind {
            SourceKind::Snippet => "Choose a snippet",
            SourceKind::History => "Choose a clipboard history item",
        };
        let mount = self.receipt();
        let token = picker.token.clone();
        let draft = self.draft.name.entity_id();
        let current = move |view: &Self, window: &Window| {
            view.live(&mount, window)
                && view.draft.name.entity_id() == draft
                && view
                    .picker
                    .as_ref()
                    .is_some_and(|picker| Arc::ptr_eq(&picker.token, &token))
        };
        let mut rows = div()
            .id("paste-picker-rows")
            .max_h(px(116.0))
            .overflow_y_scroll()
            .track_scroll(&picker.scroll)
            .flex()
            .flex_col()
            .items_start()
            .gap_1();
        let query = picker.query.read(cx).value();
        if let Some(data) = &picker.data {
            let choices = data.rows(query.as_str());
            if choices.is_empty() && !query.is_empty() {
                rows = rows.child(Label::new("No source items match this search."));
            }
            for row in choices {
                let current = current.clone();
                let name = row.id.jump_name();
                let focus = self.jump_button_focus(&name, cx);
                let order = 1 + row.index as u64;
                let button = Button::new(("paste-picker-row", row.index))
                    .label(row.label.clone())
                    .selected(row.selected)
                    .tab_stop(true)
                    .track_focus(&focus)
                    .disabled(picker.inserting || self.rehosting)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if current(view, window)
                            && let Some(picker) =
                                view.picker.as_mut().filter(|picker| !picker.inserting)
                            && let Some(data) = picker.data.as_mut()
                        {
                            if data.select(&row.id) {
                                picker.needs_reveal = true;
                                cx.notify();
                            }
                        }
                    }));
                rows = rows.child(self.jump_wrap(button, name, "Source item", TargetKind::Button,
                    order, focus, !picker.inserting && !self.rehosting, cx));
            }
        }
        let insert_current = current.clone();
        let preview = picker.data.as_ref().and_then(SourcePicker::preview);
        let message = if picker.inserting {
            Some("Checking the selected source…")
        } else if let Some(data) = &picker.data {
            data.message().or_else(|| {
                preview
                    .is_none()
                    .then_some("Select a source item before inserting it.")
            })
        } else {
            Some("Loading sources…")
        };
        let search = self.jump_wrap(
            Input::new(&picker.query)
                .aria_label("Search source items")
                .readonly(picker.inserting || self.rehosting),
            "picker-search".into(), "Search source items", TargetKind::TextEntry, 0,
            picker.query.focus_handle(cx), !picker.inserting && !self.rehosting, cx,
        );
        let insert_enabled = !self.rehosting && !picker.pending()
            && self.draft.steps.len() < MAX_STEPS_PER_SEQUENCE
            && picker.data.as_ref().is_some_and(SourcePicker::can_insert);
        let insert_focus = self.jump_button_focus("picker-insert", cx);
        let insert = Button::new("paste-picker-insert")
            .label("Insert selected")
            .tab_stop(true)
            .track_focus(&insert_focus)
            .disabled(!insert_enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if insert_current(view, window) {
                    view.insert_picker(window, cx);
                }
            }));
        let cancel_focus = self.jump_button_focus("picker-cancel", cx);
        let cancel = Button::new("paste-picker-cancel")
            .label("Cancel")
            .tab_stop(true)
            .track_focus(&cancel_focus)
            .on_click(cx.listener(move |view, _, window, cx| {
                if current(view, window) {
                    view.close_picker(window, cx);
                }
            }));
        Some(
            div()
                .id("paste-source-picker")
                .border_1()
                .border_color(cx.theme().border)
                .p_2()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new(title))
                        .child(
                            div().min_w(px(0.0)).flex_1().child(search),
                        )
                        .into_any_element(),
                )
                .child(rows.into_any_element())
                .children(message.map(Label::new))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(self.jump_wrap(insert, "picker-insert".into(), "Insert selected",
                            TargetKind::Button, u64::MAX - 1, insert_focus, insert_enabled, cx))
                        .child(self.jump_wrap(cancel, "picker-cancel".into(), "Cancel source picker",
                            TargetKind::Button, u64::MAX, cancel_focus, !self.rehosting, cx))
                        .into_any_element(),
                )
                .children(preview.map(|preview| {
                    div()
                        .border_1()
                        .border_color(cx.theme().border)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_1()
                        .child(Label::new(preview.title))
                        .child(
                            div()
                                .id("paste-source-excerpt")
                                .max_h(px(96.0))
                                .overflow_y_scroll()
                                .child(
                                    Label::new(
                                        preview
                                            .body
                                            .unwrap_or_else(|| "Contents are hidden.".into()),
                                    )
                                    .whitespace_normal(),
                                ),
                        )
                        .children(preview.history_excerpt_truncated.then(|| {
                            Label::new(
                                "Preview is truncated; Insert references the full history item.",
                            )
                        }))
                }))
                .into_any_element(),
        )
    }
}
