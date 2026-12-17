use super::*;
use multi_launcher::gui::mkmacro_dialog::action_catalog::{action_details, action_name};
use multi_launcher::mkmacro::{analyze_structure, authoring_fields};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Outline {
    pub(super) open: bool,
    opening: Arc<()>,
    show_all: bool,
    cache: Option<Rows>,
    view: Option<Visible>,
    scroll: gpui_kit::UniformListScrollHandle,
}

#[derive(Clone)]
pub(super) struct ToggleReceipt {
    pub(super) open: bool,
    opening: Arc<()>,
}

impl Outline {
    pub(super) fn toggle_receipt(&self) -> ToggleReceipt {
        ToggleReceipt {
            open: self.open,
            opening: self.opening.clone(),
        }
    }

    fn toggle(&mut self, issued: &ToggleReceipt) -> bool {
        if self.open != issued.open || !Arc::ptr_eq(&self.opening, &issued.opening) {
            return false;
        }
        self.open = !self.open;
        self.opening = Arc::new(());
        true
    }
}

pub(super) struct Row {
    pub(super) step_id: u64,
    pub(super) physical_index: usize,
    depth: usize,
    pub(super) caption: String,
    pub(super) tooltip: String,
    pub(super) searchable: String,
    outline_node: bool,
}

#[derive(Clone)]
pub(super) struct Rows {
    pub(super) macro_id: Option<u64>,
    revision: Arc<()>,
    pub(super) rows: Arc<[Row]>,
}

impl Rows {
    pub(super) fn build(document: &MkMacroDocument, macro_id: Option<u64>, revision: Arc<()>) -> Self {
        let owner = document
            .macros
            .iter()
            .find(|item| Some(item.id) == macro_id);
        let names: BTreeMap<_, _> = document
            .macros
            .iter()
            .map(|item| (item.id, item.name.as_str()))
            .collect();
        let structure = owner.map(|item| analyze_structure(&item.steps));
        let rows = owner
            .into_iter()
            .flat_map(|item| &item.steps)
            .enumerate()
            .map(|(index, step)| {
                let kind = action_name(&step.action);
                let details = action_details(&step.action);
                let target = match &step.action {
                    MkAction::CallMacro(call) => Some(names.get(&call.macro_id).map_or_else(
                        || format!("Missing macro #{}", call.macro_id),
                        |name| (*name).to_owned(),
                    )),
                    _ => None,
                };
                let mut caption = format!(
                    "{}  {}{kind}",
                    index + 1,
                    if step.metadata.bookmarked { "★ " } else { "" }
                );
                if !step.metadata.label.is_empty() {
                    caption.push_str(&format!(" · {}", step.metadata.label));
                }
                if let Some(target) = &target {
                    caption.push_str(&format!(" → {target}"));
                }
                if !step.metadata.comment.is_empty() {
                    let excerpt: String = step
                        .metadata
                        .comment
                        .chars()
                        .take(70)
                        .map(|symbol| if symbol.is_whitespace() { ' ' } else { symbol })
                        .collect();
                    caption.push_str(&format!(" — {excerpt}"));
                }
                let mut searchable = format!(
                    "{} {kind} {details} {} {}",
                    index + 1,
                    target.as_deref().unwrap_or_default(),
                    if step.metadata.bookmarked {
                        "bookmark bookmarked"
                    } else {
                        ""
                    },
                );
                for field in authoring_fields::step_fields(step) {
                    searchable.push('\n');
                    searchable.push_str(&field.value);
                }
                Row {
                    step_id: step.id,
                    physical_index: index,
                    depth: structure
                        .as_ref()
                        .and_then(|structure| structure.steps.get(index))
                        .map_or(0, |step| step.depth),
                    caption,
                    tooltip: format!("{details}\n{}", step.metadata.comment),
                    searchable: searchable.to_lowercase(),
                    outline_node: step.action.block_marker().is_some()
                        || matches!(
                            step.action,
                            MkAction::CallMacro(_)
                                | MkAction::Return(_)
                                | MkAction::Break
                                | MkAction::Continue
                        )
                        || step.metadata.bookmarked
                        || !step.metadata.label.is_empty(),
                }
            })
            .collect();
        Self {
            macro_id,
            revision,
            rows,
        }
    }

    pub(super) fn current(&self, macro_id: Option<u64>, revision: &Arc<()>) -> bool {
        self.macro_id == macro_id && Arc::ptr_eq(&self.revision, revision)
    }
}

#[derive(Clone)]
struct Visible {
    source: Rows,
    query: String,
    show_all: bool,
    indices: Arc<[usize]>,
}

impl Outline {
    fn refresh(
        &mut self,
        document: &MkMacroDocument,
        macro_id: Option<u64>,
        revision: &Arc<()>,
        query: &str,
    ) {
        if !self.open {
            return;
        }
        if self
            .cache
            .as_ref()
            .is_none_or(|source| !source.current(macro_id, revision))
        {
            self.cache = Some(Rows::build(document, macro_id, revision.clone()));
        }
        let Some(source) = &self.cache else {
            return;
        };
        if self.view.as_ref().is_some_and(|view| {
            Arc::ptr_eq(&view.source.rows, &source.rows)
                && view.query == query
                && view.show_all == self.show_all
        }) {
            return;
        }
        let needle = query.trim().to_lowercase();
        let indices = source
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                ((self.show_all || row.outline_node) && row.searchable.contains(&needle))
                    .then_some(index)
            })
            .collect();
        self.view = Some(Visible {
            source: source.clone(),
            query: query.to_owned(),
            show_all: self.show_all,
            indices,
        });
    }
}

impl Manager {
    pub(super) fn refresh_outline(&mut self, cx: &App) {
        if self.outline.open {
            self.outline.refresh(
                &self.draft,
                self.selected,
                self.draft.revision(),
                self.fields[OUTLINE_FILTER].read(cx).value().as_str(),
            );
        }
    }

    fn outline_input_current(
        &self,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.live(mount, window)
            && self.field_host == window.window_handle().window_id()
            && self.authoring_unblocked(cx)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
    }

    fn navigate_outline(
        &mut self,
        issued: &Visible,
        opening: &Arc<()>,
        mount: &utility_mount::MountReceipt,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_input_current(mount, window, cx)
            || !self.outline.open
            || !Arc::ptr_eq(&self.outline.opening, opening)
            || !issued.source.current(self.selected, self.draft.revision())
            || self
                .outline
                .view
                .as_ref()
                .is_none_or(|view| !Arc::ptr_eq(&view.indices, &issued.indices))
            || issued.show_all != self.outline.show_all
            || self.fields[OUTLINE_FILTER].read(cx).value().as_str() != issued.query
            || self.preserves_numeric_text(cx)
            || self.pending_playback_value(cx)
        {
            return;
        }
        let Some(row) = issued
            .indices
            .get(index)
            .and_then(|index| issued.source.rows.get(*index))
        else {
            return;
        };
        let Some(macro_id) = issued.source.macro_id else {
            return;
        };
        let mut owners = self
            .draft
            .macros
            .iter()
            .filter(|owner| owner.id == macro_id);
        let Some(owner) = owners.next() else {
            return;
        };
        if owners.next().is_some()
            || row.step_id == 0
            || owner
                .steps
                .get(row.physical_index)
                .is_none_or(|step| step.id != row.step_id)
            || owner
                .steps
                .iter()
                .filter(|step| step.id == row.step_id)
                .take(2)
                .count()
                != 1
        {
            return;
        }
        self.step_folds
            .expand_ancestors(macro_id, &owner.steps, row.physical_index);
        self.reveal_diagnostic_row((macro_id, row.step_id), window, cx);
        cx.notify();
    }

    pub(super) fn toggle_outline(&mut self, issued: &ToggleReceipt, cx: &mut Context<Self>) {
        if self.outline.toggle(issued) {
            cx.notify();
        }
    }

    pub(super) fn outline_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let toggle = self.outline.toggle_receipt();
        let open = toggle.open;
        let mount = self.mount.clone();
        let label = if open {
            "Collapse Outline"
        } else {
            "Show Outline"
        };
        let toggle = Button::new("mkmacro-outline-toggle")
            .label(if open { "▶" } else { "◀" })
            .accessibility_label(label)
            .tooltip(label)
            .small()
            .w(px(30.))
            .h(px(28.))
            .px(px(0.))
            .tab_stop(true)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.live(&mount, window) {
                    view.toggle_outline(&toggle, cx);
                }
            }));
        if !open {
            return div()
                .id("mkmacro-outline-closed")
                .flex_shrink_0()
                .w(px(30.))
                .child(toggle)
                .into_any_element();
        }
        let enabled = self.authoring_unblocked(cx);
        let checked = self.outline.show_all;
        let mount = self.mount.clone();
        let checkbox_opening = self.outline.opening.clone();
        let entity = cx.weak_entity();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(checked)
            .size(px(15.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.border)
            .items_center()
            .justify_center()
            .when(checked, |indicator| {
                indicator
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
            })
            .child(if checked { "✓" } else { "" });
        let mut panel = div()
            .id("mkmacro-outline")
            .w(px(250.))
            .min_w(px(96.))
            .flex()
            .flex_col()
            .min_h(px(0.))
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Label::new("Outline")
                            .id("mkmacro-outline-title")
                            .text_size(px(13.)),
                    )
                    .child(toggle),
            )
            .child(
                Checkbox::new("mkmacro-outline-show-all")
                    .checked(checked)
                    .disabled(!enabled)
                    .accessibility_label("Show all steps")
                    .on_change(move |state, _, window, app| {
                        let _ = entity.update(app, |view, cx| {
                            if view.outline.open
                                && Arc::ptr_eq(&view.outline.opening, &checkbox_opening)
                                && view.outline.show_all == checked
                                && view.outline_input_current(&mount, window, cx)
                            {
                                view.outline.show_all = state == CheckboxState::Checked;
                                cx.notify();
                            }
                        });
                    })
                    .child(
                        div().flex().items_center().gap_1().child(indicator).child(
                            Label::new("Show all steps")
                                .id("mkmacro-outline-show-all-label")
                                .text_size(px(13.)),
                        ),
                    ),
            )
            .child(
                Input::new(&self.fields[OUTLINE_FILTER])
                    .small()
                    .h(px(24.))
                    .text_size(px(13.))
                    .aria_label("Filter outline")
                    .disabled(!enabled)
                    .w_full(),
            );
        if let Some(issued) = &self.outline.view {
            let issued = issued.clone();
            let mount = self.mount.clone();
            let opening = self.outline.opening.clone();
            let entity = cx.weak_entity();
            let selected = self.step_selection.primary;
            let selection_fill = appearance::to_hsla(appearance::current(cx).palette.selection_fill);
            let list = gpui_kit::uniform_list(
                "mkmacro-outline-rows",
                issued.indices.len(),
                move |range, _, _| {
                    range
                        .filter_map(|index| {
                            let row = issued
                                .indices
                                .get(index)
                                .and_then(|index| issued.source.rows.get(*index))?;
                            let mount = mount.clone();
                            let opening = opening.clone();
                            let current = issued.clone();
                            let entity = entity.clone();
                            Some(
                                div()
                                    .id(("mkmacro-outline-row", index as u64))
                                    .h(px(32.))
                                    .w_full()
                                    .min_w(px(0.))
                                    .flex()
                                    .items_center()
                                    .pl(px((row.depth as f32 * 12.).min(42.)))
                                    .child(
                                        Button::new("mkmacro-outline-source")
                                            .small()
                                            .ghost()
                                            .h(px(28.))
                                            .w_full()
                                            .min_w(px(0.))
                                            .justify_start()
                                            .px(px(4.))
                                            .selected(selected == Some(row.step_id))
                                            .when(selected == Some(row.step_id), |button| {
                                                button.bg(selection_fill)
                                            })
                                            .disabled(!enabled)
                                            .tooltip(row.tooltip.clone())
                                            .accessibility_label(row.caption.clone())
                                            .child(
                                                Label::new(row.caption.clone())
                                                    .id("mkmacro-outline-caption")
                                                    .text_size(px(13.))
                                                    .w_full()
                                                    .min_w(px(0.))
                                                    .truncate(),
                                            )
                                            .on_click(move |_, window, app| {
                                                let _ = entity.update(app, |view, cx| {
                                                    view.navigate_outline(
                                                        &current, &opening, &mount, index, window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                    ),
                            )
                        })
                        .collect::<Vec<_>>()
                },
            )
            .track_scroll(&self.outline.scroll)
            .min_h(px(0.))
            .flex_1()
            .w_full();
            panel = panel.child(
                div()
                    .id("mkmacro-outline-scroll")
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h(px(0.))
                    .flex_1()
                    .child(list)
                    .vertical_scrollbar(&self.outline.scroll),
            );
        }
        panel.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mkmacro_outline_filters_stock_nodes_and_preserves_physical_rows() {
        let mut document = MkMacroDocument::default();
        let id = add_macro(&mut document).unwrap();
        for (index, action) in [
            MkAction::RepeatStart { count: 2 },
            MkAction::Delay(Default::default()),
            MkAction::Delay(Default::default()),
            MkAction::RepeatEnd,
        ]
        .into_iter()
        .enumerate()
        {
            document.macros[0].steps.push(MkStep {
                id: 20 + index as u64,
                enabled: true,
                breakpoint: false,
                repeat: 1,
                delay_after_ms: 0,
                metadata: Default::default(),
                on_error: Default::default(),
                action,
            });
        }
        document.macros[0].steps[2].metadata.comment = "A native\nwitness".into();
        document.macros[0].steps[2].metadata.label = "Bookmark label".into();
        let revision = Arc::new(());
        let mut outline = Outline {
            open: true,
            ..Default::default()
        };
        outline.refresh(&document, Some(id), &revision, "");
        let initial = outline.view.clone().unwrap();
        assert_eq!(&*initial.indices, &[0, 2, 3]);
        assert_eq!(initial.source.rows[2].depth, 1);
        assert!(initial.source.rows[2].caption.starts_with("3  "));
        assert!(initial.source.rows[2].caption.ends_with("A native witness"));
        outline.refresh(&document, Some(id), &revision, "witness");
        assert_eq!(&*outline.view.as_ref().unwrap().indices, &[2]);
        assert!(Arc::ptr_eq(
            &initial.source.rows,
            &outline.view.as_ref().unwrap().source.rows
        ));
        outline.show_all = true;
        outline.refresh(&document, Some(id), &revision, "delay");
        assert_eq!(&*outline.view.as_ref().unwrap().indices, &[1, 2]);
        assert!(!initial.source.current(Some(id), &Arc::new(())));
    }
}
