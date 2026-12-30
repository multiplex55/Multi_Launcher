//! Bind secondary Search actions before the sheet takes focus. An operation
//! selected after dismissal must still refer to the same provider publication.
use super::*;
use crate::gpui_frontend::context_authoring::Choice;
use multi_launcher::universal_actions::action_ids;

pub(super) struct Targets {
    receipt: ContextFavoriteReceipt,
    choices: Vec<(UniversalAction, Choice)>,
}

fn eligible(item: &UniversalAction) -> bool {
    item.is_available()
        && item
            .effective_presentation(ActionSurface::ActionSheet)
            .visible
        && [
            action_ids::NOTE_EDIT,
            action_ids::NOTE_OPEN_NOTEPAD,
            action_ids::NOTE_OPEN_NEOVIM,
            action_ids::NOTE_REMOVE,
            action_ids::TODO_EDIT,
            action_ids::SNIPPET_EDIT,
            action_ids::SNIPPET_REMOVE,
            action_ids::TEMPFILE_DELETE,
            action_ids::MKMACRO_RUN,
            action_ids::MKMACRO_EDIT,
            action_ids::BROWSER_TAB_ACTIVATE,
            action_ids::BROWSER_TAB_COPY_URL,
        ]
        .contains(&item.id)
}

fn resolve(
    root: &RootWindow,
    item: &UniversalAction,
    receipt: &ContextFavoriteReceipt,
    cx: &App,
) -> Option<Choice> {
    if !eligible(item)
        || root.context_favorite_serial != receipt.serial
        || root.plugin_membership_uncertain
        || !receipt.matches(
            &root.launcher_results,
            root.query.read(cx).value().as_str(),
            root.root_visibility
                .request_revision
                .load(Ordering::Acquire),
        )
    {
        return None;
    }
    root.context_editor_choice(item, receipt, cx)
        .or_else(|| root.context_note_external_choice(item, receipt, cx))
        .or_else(|| root.context_note_remove_choice(item, receipt, cx))
        .or_else(|| root.context_browser_choice(item, receipt, cx))
        .or_else(|| root.context_temp_delete_choice(item, receipt, cx))
        .or_else(|| root.context_snippet_remove_choice(item, receipt, cx))
        .or_else(|| root.context_named_edit_choice(item, receipt, cx))
}

impl Targets {
    pub(super) fn capture(
        root: &mut RootWindow,
        actions: &[UniversalAction],
        result: &LauncherSearchResult,
        generation: u64,
        row: usize,
        query: &str,
        window: &Window,
        cx: &App,
    ) -> Option<Self> {
        if !actions.iter().any(eligible) {
            return None;
        }
        // A sheet opens from Search with Ctrl+Enter. Its ultimate selection
        // may instead be a pointer click, supplied by SheetDecision::Choose.
        root.retire_context_favorite();
        let receipt = ContextFavoriteReceipt {
            serial: root.context_favorite_serial,
            generation,
            row,
            invocation: UniversalActionInvocationContext {
                history_query: query.to_owned(),
                ..UniversalActionInvocationContext::legacy(
                    ActionSurface::ActionSheet,
                    ActivationSource::Enter,
                )
            },
            result: result.clone(),
            host: window.window_handle().window_id(),
            native: root.native_window,
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            previous_focus: Some(root.query.focus_handle(cx)),
            initiating_focus: window.focused(cx),
            timer_watch: None,
        };
        let choices: Vec<_> = actions
            .iter()
            .filter_map(|item| {
                resolve(root, item, &receipt, cx).map(|choice| (item.clone(), choice))
            })
            .collect();
        (!choices.is_empty()).then_some(Self { receipt, choices })
    }

    pub(super) fn get(&self, item: &UniversalAction) -> Option<&Choice> {
        self.choices
            .iter()
            .find(|(original, _)| original == item)
            .map(|(_, choice)| choice)
    }

    pub(super) fn dispatch(
        &self,
        root: &mut RootWindow,
        item: &UniversalAction,
        expected: &Choice,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        let mut receipt = self.receipt.clone();
        receipt.invocation.source = source;
        if !root.context_favorite_is_live(&receipt, window, cx)
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !root.external_owner_is_current(receipt.previous_focus.as_ref(), window, cx)
        {
            return;
        }
        let Some(choice) = resolve(root, item, &receipt, cx).filter(|live| live == expected) else {
            return;
        };
        // Each destructive operation enters its owner's normal confirmation
        // and checked transaction only after the sheet has relinquished focus.
        match choice {
            Choice::EditNote { .. } | Choice::EditTodo(_) => {
                root.open_context_editor(receipt, choice, window, cx)
            }
            Choice::EditSnippet(_) | Choice::EditMkMacro(_) => {
                root.open_context_named_edit(receipt, choice, window, cx)
            }
            Choice::OpenNoteExternal(target) => {
                root.open_context_note_external(receipt, target, window, cx)
            }
            Choice::RemoveNote => root.start_context_note_remove(receipt, window, cx),
            Choice::Browser(target) => root.start_context_browser(receipt, target, window, cx),
            Choice::RunMkMacro(target) => root.run_context_macro(receipt, target, window, cx),
            Choice::DeleteTemp(target) => {
                root.start_context_temp_delete(receipt, target, window, cx)
            }
            Choice::RemoveSnippet(target) => {
                root.start_context_snippet_remove(receipt, target, window, cx)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::universal_actions::{ActionAvailability, ActionPresentationOverride};

    fn row(wire: &str, desc: &str) -> Action {
        Action {
            label: "Fixture".into(),
            desc: desc.into(),
            action: wire.into(),
            args: None,
        }
    }

    fn actions(row: &Action) -> Vec<UniversalAction> {
        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let target = ActionTargetResolver.resolve(row, &resolver);
        UniversalActionRegistry.resolve(
            &target,
            &ActionResolutionContext::new(ActionSurface::ActionSheet, "fixture"),
        )
    }

    #[::core::prelude::v1::test]
    fn sheet_secondary_offers_only_visible_available_stock_operations() {
        for (wire, desc, ids) in [
            (
                "note:open:alpha",
                "Note",
                vec![
                    action_ids::NOTE_EDIT,
                    action_ids::NOTE_OPEN_NOTEPAD,
                    action_ids::NOTE_OPEN_NEOVIM,
                    action_ids::NOTE_REMOVE,
                ],
            ),
            ("todo:done:3", "Todo", vec![action_ids::TODO_EDIT]),
            (
                "snippet:run:alpha",
                "Snippet",
                vec![action_ids::SNIPPET_EDIT, action_ids::SNIPPET_REMOVE],
            ),
            (
                r"C:\fixture\sample.txt",
                "Tempfile",
                vec![action_ids::TEMPFILE_DELETE],
            ),
            (
                "mkmacro:run:29",
                "Macro",
                vec![action_ids::MKMACRO_RUN, action_ids::MKMACRO_EDIT],
            ),
            (
                "tab:switch:1_2",
                "https://example.test",
                vec![
                    action_ids::BROWSER_TAB_ACTIVATE,
                    action_ids::BROWSER_TAB_COPY_URL,
                ],
            ),
        ] {
            let items = actions(&row(wire, desc));
            for id in &ids {
                let item = items.iter().find(|item| &item.id == id).unwrap();
                assert!(eligible(item));
                let mut hidden = item.clone();
                hidden.presentation.surface_overrides.insert(
                    ActionSurface::ActionSheet,
                    ActionPresentationOverride {
                        visible: Some(false),
                        ..Default::default()
                    },
                );
                assert!(!eligible(&hidden));
                let mut disabled = item.clone();
                disabled.availability = ActionAvailability::Disabled {
                    reason: "Unavailable".into(),
                };
                assert!(!eligible(&disabled));
            }
            assert_eq!(
                items.iter().filter(|item| eligible(item)).count(),
                ids.len()
            );
        }
        assert!(
            !actions(&row("tab:switch:32", "Browser Tab"))
                .iter()
                .any(|item| item.id == action_ids::BROWSER_TAB_COPY_URL && eligible(item))
        );
    }

    #[::core::prelude::v1::test]
    fn sheet_secondary_binds_selection_surface_source_revision_and_full_action() {
        let mut results = LauncherSearchResults::default();
        let note = row("note:open:alpha", "Note");
        results.replace_test_actions(
            "fixture".into(),
            vec![row("note:open:other", "Note"), note.clone()],
            Default::default(),
            5,
        );
        results.selected = Some(1);
        let mut receipt = ContextFavoriteReceipt {
            serial: 3,
            generation: results.generation,
            row: 1,
            invocation: UniversalActionInvocationContext {
                history_query: "fixture".into(),
                ..UniversalActionInvocationContext::legacy(
                    ActionSurface::ActionSheet,
                    ActivationSource::Enter,
                )
            },
            result: results.actions[1].clone(),
            host: WindowId::from(1),
            native: None,
            visibility_revision: 5,
            previous_focus: None,
            initiating_focus: None,
            timer_watch: None,
        };
        assert!(receipt.matches(&results, "fixture", 5));
        assert!(!receipt.matches(&results, "fixture", 6));
        assert!(!receipt.matches(&results, "another", 5));
        receipt.invocation.source = ActivationSource::Dashboard;
        assert!(!receipt.matches(&results, "fixture", 5));
        receipt.invocation.source = ActivationSource::Click;
        assert!(receipt.matches(&results, "fixture", 5));
        results.selected = Some(0);
        assert!(!receipt.matches(&results, "fixture", 5));
        receipt.invocation.surface = ActionSurface::ContextMenu;
        assert!(receipt.matches(&results, "fixture", 5));
        receipt.invocation.source = ActivationSource::Enter;
        assert!(!receipt.matches(&results, "fixture", 5));
        results.selected = Some(1);
        receipt.invocation.surface = ActionSurface::ActionSheet;
        let item = actions(&note)
            .into_iter()
            .find(|item| item.id == action_ids::NOTE_EDIT)
            .unwrap();
        let targets = Targets {
            receipt,
            choices: vec![(
                item.clone(),
                Choice::EditNote {
                    slug: "alpha".into(),
                },
            )],
        };
        assert!(targets.get(&item).is_some());
        let mut changed = item;
        changed.operation = UniversalActionOperation::InvokePrimary(note);
        assert!(targets.get(&changed).is_none());
        results.actions[1].action.label.push('!');
        assert!(!targets.receipt.matches(&results, "fixture", 5));
    }
}
