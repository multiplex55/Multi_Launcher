use super::*;
use fuzzy_matcher::FuzzyMatcher;

fn contains(row: &Action, query: &str) -> bool {
    [&row.label, &row.desc, &row.action]
        .iter()
        .any(|text| text.to_lowercase().contains(query))
}

fn candidate_text(row: &Action) -> String {
    if row.desc.is_empty() {
        row.label.clone()
    } else {
        format!("{}\n{}", row.label, row.desc)
    }
}

fn selected_step(
    category: &str,
    action: &Action,
    typed_args: &str,
    resolve: impl FnOnce(&str) -> Option<Action>,
) -> MacroStep {
    let typed = (!typed_args.trim().is_empty()).then(|| typed_args.to_owned());
    let (command, args) = if category == "app" {
        (action.action.clone(), typed.or_else(|| action.args.clone()))
    } else if let Some(query) = action.action.strip_prefix("query:") {
        let query = format!("{query}{}", typed.as_deref().unwrap_or_default());
        match resolve(&query) {
            Some(row) => (row.action, row.args),
            None => (query, None),
        }
    } else {
        (action.action.clone(), typed)
    };
    MacroStep {
        label: action.label.clone(),
        command,
        args,
        delay_ms: 0,
    }
}

impl RootWindow {
    fn legacy_plugin_allowed(&self, id: &str) -> bool {
        self.enabled_plugins
            .as_ref()
            .is_none_or(|enabled| enabled.contains(id))
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                id,
            )
    }

    fn legacy_categories(&self, query: &str) -> Vec<String> {
        let matcher = SkimMatcherV2::default();
        let query = query.to_lowercase();
        let mut names = self
            .search_catalog
            .providers
            .plugins()
            .map(|plugin| plugin.name())
            .filter(|id| self.legacy_plugin_allowed(id))
            .chain(std::iter::once("app"))
            .filter(|id| {
                query.is_empty() || matcher.fuzzy_match(&id.to_lowercase(), &query).is_some()
            })
            .map(str::to_owned)
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn legacy_steps(&self, category: &str, filter: &str) -> Vec<Action> {
        let actions = if category == "app" {
            self.search_catalog.canonical_saved.to_vec()
        } else if !self.legacy_plugin_allowed(category) {
            return Vec::new();
        } else if category == "mkmacro" {
            multi_launcher::plugins::mkmacro::macro_search_commands()
        } else if let Some(provider) = self
            .search_catalog
            .providers
            .plugins()
            .find(|plugin| plugin.name() == category)
        {
            match category {
                "folders" => provider.search(&format!("f list {filter}")),
                "bookmarks" => provider.search(&format!("bm list {filter}")),
                _ => provider.commands(),
            }
        } else {
            Vec::new()
        };
        let query = filter.trim().to_lowercase();
        actions
            .into_iter()
            .filter(|row| contains(row, &query))
            .collect()
    }
}

impl LegacyMacrosView {
    fn add_picker_row(
        &mut self,
        action: Action,
        expected_category: String,
        draft_id: EntityId,
        mount: utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.picker_current(&mount, draft_id, &expected_category) || self.busy() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let filter = self.filter.read(cx).value();
        let args = self.arguments.read(cx).value().to_string();
        if !root
            .read(cx)
            .legacy_steps(&expected_category, filter.as_str())
            .contains(&action)
        {
            return;
        }
        if expected_category != "mkmacro" {
            let step = selected_step(&expected_category, &action, &args, |query| {
                root.read(cx)
                    .search_catalog
                    .providers
                    .plugins()
                    .find(|plugin| plugin.name() == expected_category)
                    .and_then(|plugin| plugin.search(query).into_iter().next())
            });
            self.provider_candidate = Some(step);
            self.add_provider_candidate(window, cx);
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let directory = root.read(cx).app_data_root.path().to_path_buf();
        let operation = Arc::new(());
        let host = window.window_handle();
        self.pending = Some(operation.clone());
        cx.spawn(async move |view, cx| {
            let row = cx
                .background_executor()
                .spawn(async move {
                    let document =
                        multi_launcher::mkmacro::read_hotkey_reservation_document(directory)?
                            .unwrap_or_default();
                    Ok::<_, anyhow::Error>(selected_step("mkmacro", &action, &args, |query| {
                        multi_launcher::plugins::mkmacro::project_macro_search(&document, query)
                            .into_iter()
                            .next()
                    }))
                })
                .await;
            let Some(entity) = view.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                if !view
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &operation))
                {
                    return;
                }
                view.pending = None;
                if !view.picker_current(&mount, draft_id, &expected_category)
                    || !root.read(cx).legacy_plugin_allowed("mkmacro")
                {
                    cx.notify();
                    return;
                }
                match row {
                    Ok(step) => {
                        view.provider_candidate = Some(step);
                        view.add_provider_candidate(window, cx);
                    }
                    Err(error) => {
                        view.status = Some(error.to_string());
                        cx.notify();
                    }
                }
            });
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn picker_current(
        &self,
        mount: &utility_mount::MountReceipt,
        draft: EntityId,
        category: &str,
    ) -> bool {
        self.open
            && !self.read_only
            && !self.admission.is_fenced()
            && mount.is_current()
            && self.mount.matches(mount)
            && self
                .draft
                .as_ref()
                .is_some_and(|current| current.label.entity_id() == draft)
            && self.picked_category.as_deref() == Some(category)
    }

    #[inline(never)]
    pub(super) fn picker(&self, draft: &MacroDraft, cx: &mut Context<Self>) -> AnyElement {
        let Some(root) = self.root.upgrade() else {
            return Empty.into_any_element();
        };
        let root = root.read(cx);
        let query = self.category.read(cx).value();
        let categories = root.legacy_categories(query.as_str());
        let category = self.picked_category.clone();
        let filter = self.filter.read(cx).value();
        let actions = category
            .as_ref()
            .map(|category| root.legacy_steps(category, filter.as_str()))
            .unwrap_or_default();
        let draft = draft.label.entity_id();
        let blocked = self.read_only || self.busy();
        let categories = categories
            .into_iter()
            .enumerate()
            .map(|(index, category)| {
                let mount = self.mount.clone();
                Button::new(("legacy-category-row", index as u64))
                    .label(category.clone())
                    .disabled(blocked)
                    .tab_stop(!blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if mount.matches(&view.mount)
                            && mount.is_current()
                            && !view.busy()
                            && !view.read_only
                            && view
                                .draft
                                .as_ref()
                                .is_some_and(|current| current.label.entity_id() == draft)
                        {
                            view.picked_category = Some(category.clone());
                            view.category
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            cx.notify();
                        }
                    }))
            })
            .collect::<Vec<_>>();
        let mut picker = div()
            .id("legacy-step-picker")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Add a step").id("legacy-picker-heading"))
            .child(
                Input::new(&self.category)
                    .aria_label("Category")
                    .disabled(blocked),
            )
            .child(
                div()
                    .id("legacy-categories")
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .max_h(px(90.))
                    .overflow_y_scroll()
                    .children(categories),
            )
            .children(category.as_ref().map(|name| {
                Label::new(name.clone()).id("legacy-selected-category")
            }))
            .child(Input::new(&self.filter).aria_label("Filter").disabled(blocked))
            .child(Input::new(&self.arguments).aria_label("Arguments").disabled(blocked));
        if let Some(category) = category {
            let mount = self.mount.clone();
            picker = picker
                .child(
                    div()
                        .id("legacy-picker-results")
                        .flex()
                        .flex_col()
                        .gap_1()
                        .max_h(px(110.))
                        .overflow_y_scroll()
                        .children(actions.into_iter().enumerate().map(|(index, action)| {
                            let category = category.clone();
                            let mount = mount.clone();
                            div()
                                .id(("legacy-picker-row", index as u64))
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .gap_1()
                                .child(div().flex_1().min_w(px(0.)).child(
                                    Label::new(candidate_text(&action)).id(("legacy-action-label", index as u64)),
                                ))
                                .child(
                                    Button::new(("legacy-picker-add", index as u64))
                                        .label("Add")
                                        .disabled(blocked)
                                        .tab_stop(!blocked)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.add_picker_row(
                                                action.clone(),
                                                category.clone(),
                                                draft,
                                                mount.clone(),
                                                window,
                                                cx,
                                            )
                                        })),
                                )
                        })),
                );
        }
        picker.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, candidate_text, selected_step};

    #[::core::prelude::v1::test]
    fn legacy_macro_picker_distinguishes_same_label_actions_without_showing_commands() {
        let mut row = Action {
            label: "Open".into(), desc: String::new(), action: "internal-command".into(), args: None,
        };
        assert_eq!(candidate_text(&row), "Open");
        row.desc = "First folder".into();
        assert_eq!(candidate_text(&row), "Open\nFirst folder");
        row.desc = "Second folder".into();
        assert_eq!(candidate_text(&row), "Open\nSecond folder");
    }

    #[test]
    fn legacy_macro_picker_preserves_stock_query_and_app_arguments() {
        let row = Action {
            label: "mkmacro list".into(),
            desc: "".into(),
            action: "query:mkmacro list".into(),
            args: Some("baseline".into()),
        };
        let step = selected_step("mkmacro", &row, "", |query| {
            assert_eq!(query, "mkmacro list");
            Some(Action {
                action: "mkmacro:run:41".into(),
                args: None,
                ..row.clone()
            })
        });
        assert_eq!((step.command.as_str(), step.args), ("mkmacro:run:41", None));
        assert_eq!(
            selected_step("app", &row, "", |_| None).args.as_deref(),
            Some("baseline")
        );
        let unresolved = selected_step("mkmacro", &row, " suffix", |_| None);
        assert_eq!(
            (unresolved.command.as_str(), unresolved.args),
            ("mkmacro list suffix", None)
        );
    }
}
