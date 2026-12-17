use super::source_picker::{InsertOutcome, SourceKind, SourcePicker};
use super::*;

pub(super) struct PickerView {
    token: Arc<()>,
    kind: SourceKind,
    pub(super) query: Entity<InputState>,
    scroll: ScrollHandle,
    data: Option<SourcePicker>,
    inserting: bool,
    pub(super) needs_reveal: bool,
    _query_watch: Subscription,
}

impl PickerView {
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
        let token = Arc::new(());
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(picker_placeholder(kind)));
        let watch = cx.observe(&query, |_, _, cx| cx.notify());
        query.focus_handle(cx).focus(window, cx);
        self.picker = Some(PickerView {
            token: token.clone(),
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
                rows = rows.child(
                    Button::new(("paste-picker-row", row.index))
                        .label(row.label)
                        .selected(row.selected)
                        .tab_stop(true)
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
                        })),
                );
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
                            div().min_w(px(0.0)).flex_1().child(
                                Input::new(&picker.query)
                                    .aria_label("Search source items")
                                    .readonly(picker.inserting || self.rehosting),
                            ),
                        )
                        .into_any_element(),
                )
                .child(rows.into_any_element())
                .children(message.map(Label::new))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            Button::new("paste-picker-insert")
                                .label("Insert selected")
                                .tab_stop(true)
                                .disabled(
                                    self.rehosting
                                        || self.draft.steps.len() >= MAX_STEPS_PER_SEQUENCE
                                        || !picker
                                            .data
                                            .as_ref()
                                            .is_some_and(SourcePicker::can_insert),
                                )
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if insert_current(view, window) {
                                        view.insert_picker(window, cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new("paste-picker-cancel")
                                .label("Cancel")
                                .tab_stop(true)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if current(view, window) {
                                        view.close_picker(window, cx);
                                    }
                                })),
                        )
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
