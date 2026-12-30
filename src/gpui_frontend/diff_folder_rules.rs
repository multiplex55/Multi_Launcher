//! Draft editor for the retained Folder comparison.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::diff::model::{ContentComparisonMode, FolderRulesDraft};

pub(super) struct Editor {
    view_id: u64,
    draft: FolderRulesDraft,
    tolerance: Entity<InputState>,
    includes: Entity<TextareaState>,
    excludes: Entity<TextareaState>,
    _subscriptions: [Subscription; 3],
}

impl Editor {
    fn current(&self, cx: &App) -> FolderRulesDraft {
        FolderRulesDraft {
            timestamp_tolerance_seconds: self.tolerance.read(cx).value().to_string(),
            include_rules: self.includes.read(cx).value().to_string(),
            exclude_rules: self.excludes.read(cx).value().to_string(),
            ..self.draft.clone()
        }
    }
}

impl DiffView {
    pub(super) fn cancel_folder_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_paths();
        self.folder_rules = None;
        self.error = None;
        self.paths[0].focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    pub(super) fn edit_folder_rules(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running.get() || super::folder::mutation_active() || self.workspace.current_view.id != id {
            return;
        }
        let DomainView::FolderCompare(state) = &self.workspace.current_view.view else {
            return;
        };
        self.edit_folder_rules_with_draft(id, state.draft_rules.clone(), window, cx);
    }

    pub(super) fn edit_folder_rules_with_draft(
        &mut self,
        id: u64,
        draft: FolderRulesDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.action_blocked(cx) || self.folder_rules.is_some()
            || self.workspace.current_view.id != id
            || !matches!(self.workspace.current_view.view, DomainView::FolderCompare(_))
        {
            return;
        }
        let tolerance = cx.new(|cx| InputState::new(window, cx));
        let includes = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 6));
        let excludes = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 6));
        tolerance.update(cx, |input, cx| {
            input.set_value(&draft.timestamp_tolerance_seconds, window, cx)
        });
        includes.update(cx, |input, cx| {
            input.set_value(&draft.include_rules, window, cx)
        });
        excludes.update(cx, |input, cx| {
            input.set_value(&draft.exclude_rules, window, cx)
        });
        let subscriptions = [
            cx.observe(&tolerance, |_, _, cx| cx.notify()),
            cx.observe(&includes, |_, _, cx| cx.notify()),
            cx.observe(&excludes, |_, _, cx| cx.notify()),
        ];
        self.folder_rules = Some(Editor {
            view_id: id,
            draft,
            tolerance: tolerance.clone(),
            includes,
            excludes,
            _subscriptions: subscriptions,
        });
        self.error = None;
        tolerance.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(super) fn rescan_folder(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.running.get() || self.picker_pending() || super::folder::mutation_active() || self.workspace.current_view.id != id {
            return;
        }
        let DomainView::FolderCompare(state) = &self.workspace.current_view.view else {
            return;
        };
        let draft = self
            .folder_rules
            .as_ref()
            .filter(|editor| editor.view_id == id)
            .map_or_else(|| state.draft_rules.clone(), |editor| editor.current(cx));
        match state.prepare_rescan(draft) {
            Ok(candidate) => {
                let Some(presentation) = self.folders.get_mut(&id) else {
                    return;
                };
                let roots = presentation.roots.clone();
                let needs_watch = presentation.needs_watch();
                presentation.acknowledge_refresh_attempt();
                self.start_paths(
                    PathTarget::FolderRescan(id, Box::new(candidate), roots, needs_watch),
                    cx,
                )
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
            }
        }
    }
}

#[inline(never)]
pub(super) fn render(view: &DiffView, cx: &Context<DiffView>) -> AnyElement {
    let Some(editor) = &view.folder_rules else {
        return div().into_any_element();
    };
    let id = editor.view_id;
    let mount = view.mount;
    let busy = view.running.get();
    let invalid = editor.current(cx).validate().err();
    let modes = [
        (ContentComparisonMode::Metadata, "Metadata only"),
        (
            ContentComparisonMode::OnDemand,
            "Contents when metadata matches",
        ),
        (ContentComparisonMode::Always, "Always compare contents"),
    ];
    let modes = modes.into_iter().enumerate().map(|(index, (mode, label))| {
        Button::new(("diff-folder-content-mode", index))
            .label(label)
            .small()
            .tab_stop(true)
            .disabled(busy)
            .selected(editor.draft.content_comparison == mode)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.callback_current(mount, window, cx) { return; }
                if let Some(editor) = view
                    .folder_rules
                    .as_mut()
                    .filter(|editor| editor.view_id == id)
                {
                    editor.draft.content_comparison = mode;
                    cx.notify();
                }
            }))
    });
    type Toggle = fn(&mut FolderRulesDraft) -> &mut bool;
    let toggles: [(&str, Toggle); 7] = [
        ("Compare file size", |draft| &mut draft.compare_file_size),
        ("Compare modified timestamps", |draft| {
            &mut draft.compare_modified_timestamps
        }),
        ("Use Text Compare rules", |draft| {
            &mut draft.use_text_compare_rules
        }),
        ("Case sensitive", |draft| {
            &mut draft.text_rules.case_sensitive
        }),
        ("Ignore all whitespace", |draft| {
            &mut draft.text_rules.ignore_all_whitespace
        }),
        ("Ignore blank lines", |draft| {
            &mut draft.text_rules.ignore_blank_lines
        }),
        ("Treat line endings as equivalent", |draft| {
            &mut draft.text_rules.line_ending_equivalence
        }),
    ];
    let toggles = toggles
        .into_iter()
        .enumerate()
        .map(|(index, (label, field))| {
            let mut draft = editor.draft.clone();
            Button::new(("diff-folder-rule-toggle", index))
                .label(label)
                .small()
                .tab_stop(true)
                .selected(*field(&mut draft))
                .disabled(busy || (index > 2 && !draft.use_text_compare_rules))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx) { return; }
                    if let Some(editor) = view
                        .folder_rules
                        .as_mut()
                        .filter(|editor| editor.view_id == id)
                    {
                        let value = field(&mut editor.draft);
                        *value = !*value;
                        cx.notify();
                    }
                }))
        });
    let body = div()
        .id("diff-folder-rules-body")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .gap_2()
        .overflow_y_scroll()
        .child(Label::new("Folder Rules"))
        .child(Label::new("Timestamp tolerance (seconds)"))
        .child(Input::new(&editor.tolerance).aria_label("Timestamp tolerance (seconds)"))
        .child(div().flex().flex_wrap().gap_1().children(modes))
        .child(div().flex().flex_wrap().gap_1().children(toggles))
        .child(Label::new("One include or exclude pattern per line."))
        .child(
            div().flex().gap_2().children(
                [
                    ("Includes", &editor.includes),
                    ("Excludes", &editor.excludes),
                ]
                .into_iter()
                .map(|(label, input)| {
                    div()
                        .id(label)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(Label::new(label))
                        .child(Textarea::new(input).aria_label(label))
                }),
            ),
        );
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .gap_2()
        .when(!busy, |panel| panel.child(body))
        .children(
            invalid
                .clone()
                .or_else(|| view.error.clone())
                .map(|error| Label::new(error).id("diff-folder-rules-error")),
        )
        .children(
            view.path_progress_label()
                .map(|progress| Label::new(progress).id("diff-folder-rules-progress")),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("diff-folder-rules-apply")
                        .label("Apply + Rescan")
                        .tab_stop(true)
                        .disabled(busy || invalid.is_some())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.callback_current(mount, window, cx) { view.rescan_folder(id, cx); }
                        })),
                )
                .child(
                    Button::new("diff-folder-rules-cancel")
                        .label("Cancel")
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.callback_current(mount, window, cx) { view.cancel_folder_rules(window, cx); }
                        })),
                ),
        )
        .into_any_element()
}
