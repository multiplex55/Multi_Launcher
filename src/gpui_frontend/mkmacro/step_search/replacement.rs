use super::*;
use multi_launcher::mkmacro::authoring_fields::ReplacementPreview;

pub(super) struct Replace {
    pub(super) input: Entity<InputState>,
    pending: Option<Arc<()>>,
    preview: Option<Arc<Preview>>,
    current: usize,
    error: Option<String>,
    scroll: gpui_kit::UniformListScrollHandle,
}

#[derive(Clone)]
struct Inputs {
    text: String,
    replacement: String,
    query_id: EntityId,
    replacement_id: EntityId,
}

impl Inputs {
    fn read(pane: &Pane, cx: &App) -> Self {
        Self {
            text: pane.query.read(cx).value().to_string(),
            replacement: pane.replacement.input.read(cx).value().to_string(),
            query_id: pane.query.entity_id(),
            replacement_id: pane.replacement.input.entity_id(),
        }
    }

    fn current(&self, pane: &Pane, cx: &App) -> bool {
        self.query_id == pane.query.entity_id()
            && self.replacement_id == pane.replacement.input.entity_id()
            && self.text == pane.query.read(cx).value().as_str()
            && self.replacement == pane.replacement.input.read(cx).value().as_str()
    }
}

struct Preview {
    plan: ReplacementPreview,
    revision: Arc<()>,
    text: String,
    replacement: String,
    captions: Vec<String>,
    all_error: Option<String>,
}

impl Preview {
    fn current(&self, owner: &Manager, inputs: &Inputs) -> bool {
        owner.selected == Some(self.plan.macro_id)
            && Arc::ptr_eq(&self.revision, owner.draft.revision())
            && self.text == inputs.text
            && self.replacement == inputs.replacement
    }
}

enum Job {
    Preview,
    Apply {
        preview: Arc<Preview>,
        index: Option<usize>,
    },
}

struct Receipt {
    token: Arc<()>,
    epoch: Arc<()>,
    source: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    parent: AnyWindowHandle,
    manager_mount: utility_mount::MountReceipt,
    macro_id: u64,
    revision: Arc<()>,
    inputs: Inputs,
}

impl Receipt {
    fn owner_current(&self, view: &Manager, pane_id: EntityId, cx: &App) -> bool {
        view.find.has_pane(pane_id)
            && view.search_parent_ready(cx)
            && view.selected == Some(self.macro_id)
            && view.host.window_id() == self.parent.window_id()
            && self.manager_mount.matches(&view.mount)
            && Arc::ptr_eq(&self.revision, view.draft.revision())
    }
}

enum Outcome {
    Preview(Arc<Preview>),
    Applied {
        candidate: MkMacroDocument,
        target: Option<(u64, usize)>,
    },
}

impl Replace {
    pub(super) fn new(text: &str, window: &mut Window, cx: &mut Context<Pane>) -> Self {
        Self {
            input: cx.new(|cx| InputState::new(window, cx).default_value(text.to_owned())),
            pending: None,
            preview: None,
            current: 0,
            error: None,
            scroll: Default::default(),
        }
    }

    pub(super) fn reset_preview(&mut self) {
        self.pending = None;
        self.preview = None;
        self.current = 0;
        self.error = None;
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    fn owns(&self, token: &Arc<()>) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, token))
    }

    fn end_failed_delivery(&mut self, token: &Arc<()>) {
        if self.owns(token) {
            self.pending = None;
        }
    }
}

fn run(
    job: Job,
    document: MkMacroDocument,
    macro_id: u64,
    revision: Arc<()>,
    text: String,
    replacement: String,
) -> Result<Outcome, String> {
    let mut macros = document
        .macros
        .iter()
        .filter(|item| item.id == macro_id && macro_id != 0);
    let owner = macros.next().ok_or("The macro no longer exists")?;
    if macros.next().is_some() {
        return Err("The selected macro is ambiguous.".into());
    }
    match job {
        Job::Preview => {
            let plan = ReplacementPreview::prepare(&document, macro_id, &text, &replacement)?;
            let all_error = plan.candidate(&document, None).err();
            let captions = plan
                .edits
                .iter()
                .map(|edit| {
                    let step = owner
                        .steps
                        .get(edit.row.saturating_sub(1))
                        .filter(|step| step.id == edit.step_id);
                    let description = step.map_or_else(
                        || format!("Step {}", edit.row),
                        |step| {
                            format!(
                                "{} · {} · {}",
                                edit.row,
                                multi_launcher::gui::mkmacro_dialog::action_catalog::action_name(
                                    &step.action
                                ),
                                step.metadata.label
                            )
                        },
                    );
                    format!("{} · {description} · {}", owner.name, edit.field)
                })
                .collect();
            Ok(Outcome::Preview(Arc::new(Preview {
                plan,
                revision,
                text,
                replacement,
                captions,
                all_error,
            })))
        }
        Job::Apply { preview, index } => {
            let target = index
                .and_then(|index| preview.plan.edits.get(index))
                .map(|edit| (edit.step_id, edit.row - 1));
            if let Some((step_id, physical)) = target
                && (step_id == 0
                    || owner
                        .steps
                        .get(physical)
                        .is_none_or(|step| step.id != step_id)
                    || owner
                        .steps
                        .iter()
                        .filter(|step| step.id == step_id)
                        .take(2)
                        .count()
                        != 1)
            {
                return Err("The step changed. Preview replacements again".into());
            }
            let candidate = preview.plan.candidate(&document, index)?;
            Ok(Outcome::Applied { candidate, target })
        }
    }
}

impl Pane {
    fn begin_replacement(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Replace
            || self.replacement.is_pending()
            || !search_window_clear(window, cx)
        {
            return;
        }
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        let view = manager.read(cx);
        if !self.admitted(view, cx.entity_id(), window, cx) {
            return;
        }
        let inputs = Inputs::read(self, cx);
        if let Job::Apply { preview, index } = &job
            && (!self
                .replacement
                .preview
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, preview))
                || !preview.current(view, &inputs)
                || preview.plan.edits.is_empty()
                || index.is_some_and(|index| {
                    index != self.replacement.current || index >= preview.plan.edits.len()
                })
                || (index.is_none() && preview.all_error.is_some()))
        {
            return;
        }
        let Some(macro_id) = view.selected else {
            return;
        };
        let native = checked_native_window(window).ok().flatten();
        if !find_foreground_current(native) {
            return;
        }
        let receipt = Receipt {
            token: Arc::new(()),
            epoch: self.epoch.clone(),
            source: self.window_mount.clone(),
            host: self.host,
            native,
            parent: view.host,
            manager_mount: view.mount.clone(),
            macro_id,
            revision: view.draft.revision().clone(),
            inputs,
        };
        let document = (*view.draft).clone();
        if matches!(&job, Job::Preview) {
            self.replacement.reset_preview();
        }
        self.replacement.pending = Some(receipt.token.clone());
        self.replacement.error = None;
        cx.notify();
        cx.spawn(async move |pane, cx| {
            let Receipt {
                macro_id,
                ref revision,
                ref inputs,
                ..
            } = receipt;
            let revision = revision.clone();
            let inputs = inputs.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    run(
                        job,
                        document,
                        macro_id,
                        revision,
                        inputs.text,
                        inputs.replacement,
                    )
                })
                .await;
            let Some(pane) = pane.upgrade() else {
                return;
            };
            if update_kit_window_content(receipt.host, &pane, cx, |pane, window, cx| {
                pane.finish_replacement(&receipt, outcome, window, cx);
            })
            .is_err()
            {
                let _ = pane.update(cx, |pane, cx| {
                    pane.replacement.end_failed_delivery(&receipt.token);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn finish_replacement(
        &mut self,
        receipt: &Receipt,
        outcome: Result<Outcome, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.replacement.owns(&receipt.token) {
            return;
        }
        self.replacement.pending = None;
        cx.notify();
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        if self.mode != Mode::Replace
            || !Arc::ptr_eq(&self.epoch, &receipt.epoch)
            || !self.window_mount.matches(&receipt.source)
            || self.host.window_id() != receipt.host.window_id()
            || checked_native_window(window).ok().flatten() != receipt.native
            || !find_foreground_current(receipt.native)
            || !receipt.inputs.current(self, cx)
            || !search_window_clear(window, cx)
            || !self.admitted(manager.read(cx), cx.entity_id(), window, cx)
            || !receipt.owner_current(manager.read(cx), cx.entity_id(), cx)
        {
            return;
        }
        match outcome {
            Ok(Outcome::Preview(preview)) => {
                self.replacement.current = 0;
                self.replacement.preview = Some(preview);
                self.replacement.scroll = Default::default();
            }
            Ok(Outcome::Applied { candidate, target }) => {
                let pane_id = cx.entity_id();
                let apply = |view: &mut Manager, window: &mut Window, cx: &mut Context<Manager>| {
                    if !receipt.owner_current(view, pane_id, cx)
                        || !view.live(&receipt.manager_mount, window)
                        || !search_window_clear(window, cx)
                        || !find_foreground_current(receipt.native)
                    {
                        return false;
                    }
                    view.draft.replace_preserving_step_instances(candidate);
                    view.step_table_epoch = Arc::new(());
                    if let Some((step_id, index)) = target
                        && let Some(item) = view
                            .draft
                            .macros
                            .iter()
                            .find(|item| item.id == receipt.macro_id)
                    {
                        view.step_folds
                            .expand_ancestors(item.id, &item.steps, index);
                        let reveal = Arc::new(());
                        view.find.reveal = Some(reveal.clone());
                        view.reveal_find_row((receipt.macro_id, step_id), reveal);
                    }
                    cx.notify();
                    true
                };
                let applied = if receipt.host.window_id() == receipt.parent.window_id() {
                    manager.update(cx, |view, cx| apply(view, window, cx))
                } else {
                    update_kit_window_content(receipt.parent, &manager, cx, apply).unwrap_or(false)
                };
                if applied {
                    self.replacement.reset_preview();
                    self.close_find(target.is_some(), window, cx);
                }
            }
            Err(error) => self.replacement.error = Some(error),
        }
    }
}

impl Pane {
    pub(super) fn replacement_preview_stale(&self, owner: &Manager, cx: &App) -> bool {
        self.replacement
            .preview
            .as_ref()
            .is_some_and(|preview| !preview.current(owner, &Inputs::read(self, cx)))
    }

    pub(super) fn replacement_body(
        &self,
        stale: bool,
        disabled: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let muted = cx.theme().muted_foreground;
        let palette = appearance::current(cx).palette;
        let selected_fill = appearance::to_hsla(palette.selection_fill);
        let error_color = appearance::to_hsla(palette.error);
        let warning_color = appearance::to_hsla(palette.warning);
        let border = appearance::to_hsla(palette.control_border);
        let pending = self.replacement.is_pending();
        let current = self.replacement.current;
        let mut body = div()
            .id("mkmacro-replacement")
            .flex()
            .flex_col()
            .min_h(px(0.))
            .gap(px(3.))
            .child(
                Label::new("Replace with")
                    .id("mkmacro-replacement-label")
                    .text_size(px(13.))
                    .line_height(px(16.)),
            )
            .child(search_input(&self.replacement.input, "Replace with", disabled, window, cx))
            .child(
                Label::new("Exact, case-sensitive text. Only editable fields are replaced.")
                    .id("mkmacro-replacement-rules")
                    .text_size(px(13.))
                    .text_color(muted),
            )
            .child(
                Button::new("mkmacro-preview-replacements")
                    .small()
                    .h(px(28.))
                    .self_start()
                    .label("Preview replacements")
                    .disabled(disabled || pending)
                    .on_click(cx.listener(|pane, _, window, cx| {
                        pane.begin_replacement(Job::Preview, window, cx)
                    })),
            )
            .children(self.replacement.error.as_ref().map(|error| {
                Label::new(format!("Error: {error}"))
                    .id("mkmacro-replacement-error")
                    .text_size(px(13.))
                    .text_color(error_color)
            }));
        let Some(preview) = self.replacement.preview.clone() else {
            return (body.into_any_element(), None);
        };
        let count = preview.plan.edits.len();
        body = body
            .child(
                Label::new(format!("{count} affected fields"))
                    .id("mkmacro-replacement-count")
                    .text_size(px(13.)),
            )
            .when(stale, |body| {
                body.child(
                    Label::new(
                        "The draft or selected macro changed. Preview again before applying.",
                    )
                    .id("mkmacro-replacement-stale")
                    .text_size(px(13.))
                    .text_color(warning_color),
                )
            })
            .children(preview.all_error.as_ref().map(|error| {
                Label::new(format!("Error: {error}"))
                    .id("mkmacro-replacement-all-error")
                    .text_size(px(13.))
                    .text_color(error_color)
            }));
        let enabled = !disabled && !pending && !stale && count > 0;
        let rows_preview = preview.clone();
        let weak = cx.weak_entity();
        let rows = gpui_kit::uniform_list(
            "mkmacro-replacement-preview-rows",
            count,
            move |range, _, _| {
                range
                    .filter_map(|index| {
                        let edit = rows_preview.plan.edits.get(index)?;
                        let title = rows_preview.captions.get(index)?.clone();
                        let before = edit.old.clone();
                        let after = edit.new.clone();
                        let tooltip = format!("{title}\nOld: {before}\nNew: {after}");
                        let issued = rows_preview.clone();
                        let weak = weak.clone();
                        Some(
                            div()
                                .id(("mkmacro-replacement-preview-row", index as u64))
                                .h(px(110.))
                                .w_full()
                                .flex()
                                .items_start()
                                .tooltip(move |_, cx| {
                                    cx.new(|_| {
                                        gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())
                                    })
                                    .into()
                                })
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .items_start()
                                        .h(px(106.))
                                        .min_w(px(0.))
                                        .max_w_full()
                                        .border_1()
                                        .border_color(border)
                                        .rounded(px(4.))
                                        .p(px(6.))
                                        .child(
                                            Button::new("mkmacro-replacement-select")
                                                .ghost()
                                                .small()
                                                .h(px(28.))
                                                .max_w_full()
                                                .justify_start()
                                                .selected(current == index)
                                                .when(current == index, |button| {
                                                    button.bg(selected_fill)
                                                })
                                                .disabled(!enabled)
                                                .accessibility_label(title.clone())
                                                .child(
                                                    Label::new(title)
                                                        .id("mkmacro-replacement-caption")
                                                        .min_w(px(0.))
                                                        .truncate(),
                                                )
                                                .on_click(move |_, window, app| {
                                                    let _ = weak.update(app, |pane, cx| {
                                                        pane.select_replacement(
                                                            &issued, index, window, cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .child(
                                            replacement_line("mkmacro-replacement-old", "Old", before),
                                        )
                                        .child(
                                            replacement_line("mkmacro-replacement-new", "New", after),
                                        ),
                                ),
                        )
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(&self.replacement.scroll)
        .h_full();
        let selected = preview.clone();
        let all_error = preview.all_error.is_some();
        let form = body.child(
            div()
                .id("mkmacro-replacement-preview-scroll")
                .h(px((110. * count as f32).min(320.)))
                .min_h(px(0.))
                .child(rows)
                .vertical_scrollbar(&self.replacement.scroll),
        ).into_any_element();
        let actions =
            div()
                .flex()
                .items_center()
                .gap_1()
                .flex_shrink_0()
                .child(
                    Button::new("mkmacro-replace-current")
                        .small()
                        .h(px(28.))
                        .label("Replace Current")
                        .disabled(!enabled)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.begin_replacement(
                                Job::Apply {
                                    preview: selected.clone(),
                                    index: Some(current),
                                },
                                window,
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("mkmacro-replace-all")
                        .small()
                        .h(px(28.))
                        .label("Replace All")
                        .disabled(!enabled || all_error)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.begin_replacement(
                                Job::Apply {
                                    preview: preview.clone(),
                                    index: None,
                                },
                                window,
                                cx,
                            );
                        })),
                )
                .into_any_element();
        (form, Some(actions))
    }

    fn select_replacement(
        &mut self,
        issued: &Arc<Preview>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode != Mode::Replace
            || self.replacement.is_pending()
            || !search_window_clear(window, cx)
        {
            return;
        }
        let Some(owner) = self.manager.upgrade() else {
            return;
        };
        let owner = owner.read(cx);
        if self.admitted(owner, cx.entity_id(), window, cx)
            && self
                .replacement
                .preview
                .as_ref()
                .is_some_and(|preview| Arc::ptr_eq(preview, issued))
            && issued.current(owner, &Inputs::read(self, cx))
            && index < issued.plan.edits.len()
        {
            self.replacement.current = index;
            cx.notify();
        }
    }
}
fn replacement_line(id: &'static str, label: &str, value: String) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(32.))
        .max_w_full()
        .child(
            Label::new(format!("{label}: {value}"))
                .id(id)
                .text_size(px(13.))
                .max_w_full()
                .truncate(),
        )
}

#[cfg(test)]
mod tests {
    use super::{Job, MkMacroDocument, Outcome, run};
    use multi_launcher::mkmacro::{MkAction, MkStep, MkTextMode, MkTextPayload, validate_document};
    use std::sync::Arc;

    fn step(id: u64, action: MkAction) -> MkStep {
        MkStep {
            id,
            enabled: true,
            breakpoint: false,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action,
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_replacement_applies_exact_field_or_all_and_rejects_stale_draft() {
        let mut text = step(
            4,
            MkAction::Text(MkTextPayload {
                text: "draft payload Draft".into(),
                mode: MkTextMode::Type,
            }),
        );
        text.metadata.label = "draft label".into();
        text.metadata.comment = "draft comment".into();
        let document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [
                { "id": 8, "name": "Target", "steps": [text] },
                { "id": 9, "name": "Unrelated", "steps": [step(40, MkAction::RepeatStart { count: 2 })] }
            ]
        })).unwrap();
        let revision = Arc::new(());
        let preview = match run(
            Job::Preview,
            document.clone(),
            8,
            revision.clone(),
            "draft".into(),
            "revised".into(),
        )
        .unwrap()
        {
            Outcome::Preview(preview) => preview,
            Outcome::Applied { .. } => panic!("expected preview"),
        };
        assert_eq!(preview.plan.edits.len(), 3);
        assert!(preview.all_error.is_none());
        let comment = preview
            .plan
            .edits
            .iter()
            .position(|edit| edit.old == "draft comment")
            .unwrap();
        let apply = |document: MkMacroDocument, index| {
            run(
                Job::Apply {
                    preview: preview.clone(),
                    index,
                },
                document,
                8,
                revision.clone(),
                "draft".into(),
                "revised".into(),
            )
        };
        let Outcome::Applied { candidate, target } =
            apply(document.clone(), Some(comment)).unwrap()
        else {
            panic!("expected candidate");
        };
        assert_eq!(target, Some((4, 0)));
        assert_eq!(
            candidate.macros[0].steps[0].metadata.comment,
            "revised comment"
        );
        assert_eq!(candidate.macros[0].steps[0].metadata.label, "draft label");
        assert_eq!(
            candidate.macros[0].steps[0].action,
            document.macros[0].steps[0].action
        );
        assert_eq!(
            validate_document(&candidate, None),
            validate_document(&document, None)
        );
        assert!(apply(candidate, None).is_err());

        let Outcome::Applied { candidate, target } = apply(document.clone(), None).unwrap() else {
            panic!("expected candidate");
        };
        assert_eq!(target, None);
        assert_eq!(candidate.macros[0].steps[0].metadata.label, "revised label");
        assert_eq!(
            candidate.macros[0].steps[0].metadata.comment,
            "revised comment"
        );
        assert!(
            matches!(&candidate.macros[0].steps[0].action, MkAction::Text(text) if text.text == "revised payload Draft")
        );
        assert_eq!(candidate.macros[1], document.macros[1]);
        assert_eq!(
            document.macros[0].steps[0].metadata.comment,
            "draft comment"
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_replacement_query_is_literal_and_empty_replacement_is_valid() {
        let document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 8, "name": "Target", "steps": [step(4, MkAction::Text(MkTextPayload {
                text: " x X".into(),
                mode: MkTextMode::Type,
            }))]}]
        }))
        .unwrap();
        let revision = Arc::new(());
        assert!(
            run(
                Job::Preview,
                document.clone(),
                8,
                revision.clone(),
                "".into(),
                "".into()
            )
            .is_err()
        );
        let Outcome::Preview(preview) =
            run(Job::Preview, document, 8, revision, " x".into(), "".into()).unwrap()
        else {
            panic!("expected preview");
        };
        assert_eq!(preview.plan.edits.len(), 1);
        assert_eq!(preview.plan.edits[0].new, " X");
    }
}
