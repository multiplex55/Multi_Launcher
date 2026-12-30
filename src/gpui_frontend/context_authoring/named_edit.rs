//! Checked editor navigation and explicit named macro activation.
use super::*;
use multi_launcher::universal_actions::{ActionSafety, ActionTarget, action_ids};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct SnippetEditTarget(snippets::NamedEditWitness);

impl PartialEq for SnippetEditTarget {
    fn eq(&self, other: &Self) -> bool { self.0.same(&other.0) }
}
impl Eq for SnippetEditTarget {}
impl std::fmt::Debug for SnippetEditTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("SnippetEditTarget") }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct MacroEditTarget {
    id: u64,
    publication: Arc<multi_launcher::mkmacro::MkMacroDocument>,
}

impl PartialEq for MacroEditTarget {
    fn eq(&self, other: &Self) -> bool { self.id == other.id && Arc::ptr_eq(&self.publication, &other.publication) }
}
impl Eq for MacroEditTarget {}
impl std::fmt::Debug for MacroEditTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MacroEditTarget").field("id", &self.id).finish()
    }
}

fn named_edit_operation(item: &multi_launcher::universal_actions::UniversalAction, action: &Action)
    -> Option<NamedEditOperation>
{
    if !item.is_available() || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Normal || action.args.is_some() { return None; }
    match (&item.target, &item.operation) {
        (ActionTarget::Snippet { alias: target }, UniversalActionOperation::UiIntent(UniversalUiIntent::EditSnippet { alias }))
            if item.id == action_ids::SNIPPET_EDIT && !alias.is_empty() && alias == target
                && multi_launcher::plugins::snippets::decode_snippet_run_action(&action.action).as_ref() == Some(alias) =>
            Some(NamedEditOperation::Snippet(alias.clone())),
        (ActionTarget::MkMacro { id: target }, UniversalActionOperation::UiIntent(UniversalUiIntent::OpenMkMacro { id }))
            if item.id == action_ids::MKMACRO_EDIT && *id != 0 && id == target
                && matches!(parse_action(action).ok(), Some(Command::Macro(multi_launcher::commands::MacroCommand::MkRun(found))) if found == *id) =>
            Some(NamedEditOperation::Macro(*id)),
        _ => None,
    }
}

enum NamedEditOperation { Snippet(String), Macro(u64) }

fn macro_run_id(item: &multi_launcher::universal_actions::UniversalAction, row: &Action) -> Option<u64> {
    use multi_launcher::commands::MacroCommand;
    if item.id != action_ids::MKMACRO_RUN || !item.is_available()
        || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Normal || row.args.is_some() { return None; }
    match (&item.target, &item.operation) {
        (ActionTarget::MkMacro { id }, UniversalActionOperation::Command {
            command: Command::Macro(MacroCommand::MkRun(run)), original_action,
        }) if id == run && *id != 0 && original_action == row
            && matches!(parse_action(row), Ok(Command::Macro(MacroCommand::MkRun(parsed))) if parsed == *id) => Some(*id),
        _ => None,
    }
}

fn transfer_source_current(source: &ContextFavoriteReceipt, results: &LauncherSearchResults, query: &str,
    revision: u64, host: Option<WindowId>, native: Option<NativeWindow>) -> bool {
    host == Some(source.host) && native == source.native && source.matches(results, query, revision)
}

impl RootWindow {
    /// The source serial is checked before dispatch. Activating a detached editor
    /// retires the launcher menu serial, so the destination instead checks the
    /// original host and exact publication of the clicked result.
    pub(in crate::gpui_frontend) fn context_editor_transfer_current(&self, source: &ContextFavoriteReceipt, cx: &App) -> bool {
        !self.restart_admission.is_fenced()
            && transfer_source_current(source, &self.launcher_results, self.query.read(cx).value().as_str(),
                self.root_visibility.request_revision.load(Ordering::Acquire), self.root_window.map(|host| host.window_id()), self.native_window)
    }

    pub(in crate::gpui_frontend) fn context_named_edit_choice(&self,
        item: &multi_launcher::universal_actions::UniversalAction, source: &ContextFavoriteReceipt, cx: &App,
    ) -> Option<Choice> {
        if self.context_favorite_serial != source.serial { return None; }
        if let Some(id) = macro_run_id(item, &source.result.action) {
            let publication = self.context_mkmacro_publication(source, id, cx)?;
            return Some(Choice::RunMkMacro(MacroEditTarget { id, publication }));
        }
        match named_edit_operation(item, &source.result.action)? {
            NamedEditOperation::Snippet(alias) => self.context_snippet_witness(source, &alias, cx)
                .map(|witness| Choice::EditSnippet(SnippetEditTarget(witness))),
            NamedEditOperation::Macro(id) => self.context_mkmacro_publication(source, id, cx)
                .map(|publication| Choice::EditMkMacro(MacroEditTarget { id, publication })),
        }
    }

    pub(in crate::gpui_frontend) fn run_context_macro(&mut self, source: ContextFavoriteReceipt,
        target: MacroEditTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.context_favorite_serial != source.serial
            || !self.context_mkmacro_publication(&source, target.id, cx)
                .is_some_and(|live| Arc::ptr_eq(&live, &target.publication)) { return; }
        let epoch = self.claim_search_command_epoch();
        self.activate_mkmacro_result(source.invocation.history_query, source.result.action,
            source.generation, source.row, epoch, source.invocation.source, window, cx);
    }

    pub(in crate::gpui_frontend) fn open_context_named_edit(&mut self, source: ContextFavoriteReceipt, choice: Choice,
        window: &mut Window, cx: &mut Context<Self>) {
        match choice {
            Choice::EditSnippet(target) => self.start_context_named_snippet(source, target.0, window, cx),
            Choice::EditMkMacro(target) => { self.open_context_macro(target.id, target.publication, source, window, cx); }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::universal_actions::{ActionAvailability, ActionPresentationOverride, ActionResolutionContext,
        ActionTargetResolver, ActionTargetResolverContext, UniversalActionRegistry};

    #[::core::prelude::v1::test]
    fn context_editor_transfer_survives_menu_retirement_only_for_the_same_host_and_row() {
        let first = Action { label: "First".into(), desc: "Snippet".into(), action: "snippet:run:first".into(), args: None };
        let clicked = Action { label: "Clicked".into(), desc: "Snippet".into(), action: "snippet:run:clicked".into(), args: None };
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("cs".into(), vec![first, clicked], Default::default(), 5);
        results.selected = Some(0);
        let source = ContextFavoriteReceipt { serial: 7, generation: results.generation, row: 1,
            invocation: UniversalActionInvocationContext { history_query: "cs".into(),
                ..UniversalActionInvocationContext::legacy(ActionSurface::ContextMenu, ActivationSource::Click) },
            result: results.actions[1].clone(), host: WindowId::from(1), native: None, visibility_revision: 3,
            previous_focus: None, initiating_focus: None, timer_watch: None };
        let retired_serial = source.serial + 1;
        assert_ne!(retired_serial, source.serial);
        assert!(transfer_source_current(&source, &results, "cs", 3, Some(source.host), None));
        assert!(!transfer_source_current(&source, &results, "cs", 3, Some(WindowId::from(2)), None));
        assert!(!transfer_source_current(&source, &results, "other", 3, Some(source.host), None));
        assert!(!transfer_source_current(&source, &results, "cs", 4, Some(source.host), None));
        results.actions[1].action.action = "snippet:run:replacement".into();
        assert!(!transfer_source_current(&source, &results, "cs", 3, Some(source.host), None));
    }

    #[::core::prelude::v1::test]
    fn context_named_edit_accepts_only_the_visible_exact_stock_edit() {
        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "fixture");
        for (wire, desc, id) in [
            ("snippet:run:alpha", "Snippet", action_ids::SNIPPET_EDIT),
            ("mkmacro:run:29", "Macro", action_ids::MKMACRO_EDIT),
        ] {
            let row = Action { label: "Fixture".into(), desc: desc.into(), action: wire.into(), args: None };
            let resolved = ActionTargetResolver.resolve(&row, &resolver);
            let items = UniversalActionRegistry.resolve(&resolved, &context);
            let item = items.iter().find(|item| item.id == id).unwrap();
            assert_eq!(macro_run_id(item, &row), None);
            if id == action_ids::MKMACRO_EDIT {
                let run = items.iter().find(|item| item.id == action_ids::MKMACRO_RUN).unwrap();
                assert_eq!(macro_run_id(run, &row), Some(29));
                let mut changed = row.clone();
                changed.action = "mkmacro:run:30".into();
                assert_eq!(macro_run_id(run, &changed), None);
                let mut forged = run.clone();
                forged.target = ActionTarget::MkMacro { id: 30 };
                assert_eq!(macro_run_id(&forged, &row), None);
            }
            assert!(named_edit_operation(item, &row).is_some());
            for other in items.iter().filter(|other| other.id != id) {
                assert!(named_edit_operation(other, &row).is_none());
            }
            let mut hidden = item.clone();
            hidden.presentation.surface_overrides.insert(ActionSurface::ContextMenu,
                ActionPresentationOverride { visible: Some(false), ..Default::default() });
            assert!(named_edit_operation(&hidden, &row).is_none());
            let mut disabled = item.clone();
            disabled.availability = ActionAvailability::Disabled { reason: "Unavailable".into() };
            assert!(named_edit_operation(&disabled, &row).is_none());
            let mut destructive = item.clone();
            destructive.safety = ActionSafety::Destructive;
            assert!(named_edit_operation(&destructive, &row).is_none());
            let mut changed = row.clone();
            changed.action = if desc == "Snippet" { "snippet:run:other" } else { "mkmacro:run:30" }.into();
            assert!(named_edit_operation(item, &changed).is_none());
            changed = row.clone();
            changed.args = Some("unexpected".into());
            assert!(named_edit_operation(item, &changed).is_none());
        }
    }
}
