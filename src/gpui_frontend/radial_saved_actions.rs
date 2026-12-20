//! Checked saved macro and note destinations for radial dispatch.
use super::*;
use multi_launcher::commands::{Command, MacroCommand, NoteCommand};
use multi_launcher::radial::dynamic::{FrozenBinding, MacroDocumentSnapshot, RuntimeTargetIdentity};
use multi_launcher::universal_actions::ActionTarget;
use multi_launcher::radial::handoff::InteractionRequirement;

pub(super) struct Reveal {
    pub(super) revision: u64,
    pub(super) config: multi_launcher::radial::model::ConfigRevision,
    pub(super) foreground: ForegroundIdentity,
    pub(super) keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
    pub(super) binding: FrozenBinding,
    pub(super) command: Command,
    pub(super) snippet: Option<SnippetReveal>,
    pub(super) window_close: Option<WindowCloseReveal>,
    pub(super) file_search: Option<super::file_search::ScopedReceipt>,
    pub(super) note_history: Option<NoteHistory>,
    pub(super) mention: Option<MentionReveal>,
    pub(super) todo: Option<TodoReveal>,
    pub(super) tempfile_ui: Option<super::tempfile_search::UiReveal>,
    pub(super) missing: Option<(Arc<super::missing_search::RadialProjection>, usize)>,
    pub(super) current: Arc<dyn Fn() -> bool + Send + Sync>,
    pub(super) _permit: EffectPermit,
}

#[derive(Clone)]
pub(super) struct TodoReveal {
    pub(super) projection: Arc<super::radial_runtime::todo_query::Projection>,
    pub(super) selected: super::radial_runtime::todo_query::Selection,
    pub(super) source: multi_launcher::commands::ActivationSource,
    pub(super) launcher_query: String,
}

#[derive(Clone)]
pub(super) struct NoteHistory {
    pub(super) action: Action,
    pub(super) query: String,
    pub(super) source: multi_launcher::commands::ActivationSource,
    pub(super) limit: usize,
}

#[derive(Clone)]
pub(super) struct MentionReveal {
    pub(super) projection: Arc<super::search_providers::NoteRelationshipProjection>,
    pub(super) action: Action,
    pub(super) source: multi_launcher::commands::ActivationSource,
}

#[derive(Clone)]
pub(super) struct WindowCloseReveal {
    pub(super) row: multi_launcher::plugins::windows::WindowOperationRow,
    pub(super) generation: u64,
    pub(super) query: String,
    pub(super) source: multi_launcher::commands::ActivationSource,
    pub(super) catalog_revision: u64,
    pub(super) versions: multi_launcher::radial::dynamic::MutableResultCatalogVersions,
    pub(super) enabled: Option<HashSet<String>>,
    pub(super) caps: Option<HashMap<String, Vec<String>>>,
    pub(super) membership_pending: Option<multi_launcher::settings::PluginMembershipTarget>,
}

pub(super) struct SnippetReveal {
    pub(super) action: Action,
    pub(super) query: String,
    pub(super) source: multi_launcher::commands::ActivationSource,
    pub(super) owner: Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>,
    pub(super) snapshot: multi_launcher::plugins::snippets::SnippetSearchSnapshot,
    pub(super) origin: Option<multi_launcher::active_window::ExternalForegroundWindow>,
}

impl Reveal {
    pub(super) fn current(&self, revision: u64) -> bool {
        self.revision == revision && (self.current)() && current_foreground_identity() == Some(self.foreground)
            && self.snippet.as_ref().is_none_or(|snippet|
                multi_launcher::plugins::snippets::SnippetSearchOwner::snapshot_is_current(&snippet.owner, &snippet.snapshot))
    }
}

pub(super) fn requirement(binding: &FrozenBinding, original: InteractionRequirement) -> InteractionRequirement {
    match binding {
        FrozenBinding::Runtime { target: ActionTarget::MkMacro { .. }, identity: Some(RuntimeTargetIdentity::MacroSnapshot { .. }), .. } => InteractionRequirement::LauncherUi,
        FrozenBinding::Runtime { target: ActionTarget::Snippet { alias }, selected_action, action_id, identity } => {
            let exact_primary = *action_id == multi_launcher::universal_actions::action_ids::RESULT_EXECUTE
                && selected_action.args.is_none()
                && multi_launcher::plugins::snippets::decode_snippet_run_action(&selected_action.action).as_deref() == Some(alias.as_str());
            if exact_primary && matches!(identity, Some(RuntimeTargetIdentity::SnippetSnapshot { requires_launcher: false, .. })) {
                original
            } else {
                InteractionRequirement::LauncherUi
            }
        }
        _ => original,
    }
}

enum SavedDestination {
    Macro { id: u64, document: MacroDocumentSnapshot },
    Note { slug: String, version: u64 },
}

fn destination(binding: &FrozenBinding, command: &Command) -> Option<SavedDestination> {
    match (binding, command) {
        (FrozenBinding::Runtime { target: ActionTarget::MkMacro { id },
            identity: Some(RuntimeTargetIdentity::MacroSnapshot { document }), .. },
            Command::Macro(MacroCommand::MkRun(selected))) if id == selected => {
            Some(SavedDestination::Macro { id: *id, document: document.clone() })
        }
        (FrozenBinding::Runtime { target: ActionTarget::Note { slug },
            identity: Some(RuntimeTargetIdentity::Note { catalog_version }), .. },
            Command::Note(NoteCommand::Open { slug: selected })) if slug == selected => {
            Some(SavedDestination::Note { slug: slug.clone(), version: *catalog_version })
        }
        _ => None,
    }
}

fn host_admitted(visible: bool, active: bool, native_matches: bool, owner_current: bool) -> bool {
    visible && active && native_matches && owner_current
}

fn mention_command_matches(selected: &Action, expected: &Action, command: &Command) -> bool {
    selected == expected && matches!((multi_launcher::commands::parse_action(selected), command),
        (Ok(Command::Query(parsed @ multi_launcher::commands::QueryCommand::Set { .. })), Command::Query(actual)) if parsed == *actual)
}

fn claim_close_review(live: &AtomicBool, admitted: bool) -> bool {
    admitted && live.compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

impl WindowCloseReveal {
    fn current(&self, root: &RootWindow, current: &dyn Fn() -> bool) -> bool {
        use multi_launcher::plugins::windows::WindowOperation;
        current() && root.require_confirm_destructive && !root.restart_admission.is_fenced()
            && self.catalog_revision == root.search_catalog.canonical_revision
            && self.versions == multi_launcher::radial::dynamic::MutableResultCatalogVersions::current()
            && self.enabled == root.enabled_plugins && self.caps == root.enabled_capabilities && self.membership_pending == root.plugin_membership_pending
            && super::window_search::enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
            && self.row.operation == WindowOperation::Close && super::window_search::row_matches_action(&self.row, &self.row.action)
    }
}

impl RootWindow {
    pub(super) fn queue_radial_todo(&mut self, binding: FrozenBinding, todo: TodoReveal,
        current: Arc<dyn Fn() -> bool + Send + Sync>, permit: EffectPermit,
        foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
        config: multi_launcher::radial::model::ConfigRevision, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(current() && todo.projection.current() && todo.selected.matches_binding(&binding)
            && self.query.read(cx).value().as_str() == todo.launcher_query,
            "The radial Todo operation changed.");
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) && window.is_window_active() {
            return self.dispatch_radial_todo(&binding, &todo, current, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let command = multi_launcher::commands::parse_action(todo.selected.action()).map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let reveal = Reveal { revision, config, foreground, keyboard_target: None, binding, command, snippet: None,
            tempfile_ui: None, missing: None,
            window_close: None, file_search: None, note_history: None, mention: None, todo: Some(todo), current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)),
            "The launcher could not accept the radial Todo destination.");
        Ok(())
    }

    pub(super) fn dispatch_radial_todo(&mut self, binding: &FrozenBinding, todo: &TodoReveal,
        current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let native = self.native_window.ok_or_else(|| anyhow::anyhow!("The launcher is unavailable."))?;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let host_current = |root: &RootWindow, window: &mut Window, cx: &mut Context<Self>| {
            current() && todo.projection.current() && todo.selected.matches_binding(binding)
                && root.query.read(cx).value().as_str() == todo.launcher_query
                && !root.restart_admission.is_fenced() && root.root_window == Some(window.window_handle())
                && window.is_window_active() && !window.has_active_prompt() && !window.has_active_dialog(cx)
                && checked_native_window(window) == Ok(Some(native))
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        };
        anyhow::ensure!(host_current(self, window, cx), "The launcher cannot accept the radial Todo destination.");
        let focus = window.focused(cx);
        let query = self.query.read(cx).value().to_string();
        let generation = self.launcher_results.generation;
        let signal = self.launcher_results.generation_signal.clone();
        let original_current = current;
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
            original_current() && signal.load(Ordering::Acquire) == generation);
        let todo = todo.clone();
        let binding = binding.clone();
        let projection = todo.projection.clone();
        let worker_current = current.clone();
        let task = cx.background_executor().spawn(async move { projection.durable_current(|| worker_current()) });
        cx.spawn_in(window, async move |root, cx| {
            if !task.await { return; }
            let _ = root.update_in(cx, |root, window, cx| {
                if !current() || !todo.projection.current() || !todo.selected.matches_binding(&binding)
                    || root.restart_admission.is_fenced() || root.native_window != Some(native)
                    || root.query.read(cx).value().as_str() != query
                    || !focus.as_ref().is_some_and(|focus| focus.is_focused(window))
                    || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
                    || current_foreground_identity() != Some(native.identity)
                    || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                    || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
                match todo.selected {
                    super::radial_runtime::todo_query::Selection::Edit(_, entry) =>
                        root.present_radial_todo(entry, current, window, cx),
                    super::radial_runtime::todo_query::Selection::Link(link) => match link.radial_destination() {
                        super::todo_links::Destination::Note(note) =>
                            root.open_radial_saved_note(note.slug.clone(), link.radial_note_version(), current, None, window, cx),
                        super::todo_links::Destination::Set(query) => {
                            let Some(permit) = root.restart_admission.admit() else { return; };
                            let command = QueryCommand::Set { query: query.clone(), argument: None };
                            let outcome = multi_launcher::commands::handlers::handle_query(&command, todo.source);
                            if let Err(error) = root.apply_query_set_outcome(outcome, permit, window, cx) {
                                root.launcher_search_error = Some(error);
                            }
                            cx.notify();
                        }
                    },
                }
            });
        }).detach();
        Ok(())
    }

    pub(super) fn queue_radial_mention_query(&mut self, binding: FrozenBinding, command: Command,
        mention: MentionReveal, current: Arc<dyn Fn() -> bool + Send + Sync>, permit: EffectPermit,
        foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>, config: multi_launcher::radial::model::ConfigRevision,
        window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(current() && mention.projection.mention_destination(&mention.action), "The radial mention changed.");
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) && window.is_window_active() {
            return self.dispatch_radial_mention(&binding, &command, &mention, current, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let reveal = Reveal { revision, config, foreground, keyboard_target: None, binding, command, snippet: None,
            tempfile_ui: None, missing: None,
            window_close: None, file_search: None, note_history: None, mention: Some(mention), todo: None, current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)), "The launcher could not accept the radial mention.");
        Ok(())
    }

    pub(super) fn dispatch_radial_mention(&mut self, binding: &FrozenBinding, command: &Command,
        mention: &MentionReveal, current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let native = self.native_window;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let visible = native.is_some_and(|native| json_utility::native_host_current(&self.root_visibility, revision, Some(native), false));
        let native_matches = native.is_some_and(|native| checked_native_window(window) == Ok(Some(native))
            && current_foreground_identity() == Some(native.identity));
        let owner_current = self.root_window == Some(window.window_handle()) && !window.has_active_prompt()
            && !window.has_active_dialog(cx) && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx);
        anyhow::ensure!(current() && !self.restart_admission.is_fenced()
            && host_admitted(visible, window.is_window_active(), native_matches, owner_current), "The launcher is not the current radial destination.");
        let FrozenBinding::Runtime { selected_action, .. } = binding else { anyhow::bail!("The radial mention changed."); };
        anyhow::ensure!(mention_command_matches(selected_action, &mention.action, command) && mention.projection.current()
            && mention.projection.mention_destination(selected_action), "The radial mention changed.");
        let Command::Query(actual) = command else { anyhow::bail!("The radial mention command changed."); };
        let permit = self.restart_admission.admit().ok_or_else(|| anyhow::anyhow!("The launcher is restarting."))?;
        let outcome = multi_launcher::commands::handlers::handle_query(actual, mention.source);
        self.apply_query_set_outcome(outcome, permit, window, cx).map_err(|error| anyhow::anyhow!(error))
    }

    pub(super) fn queue_radial_file_search(&mut self, binding: FrozenBinding, receipt: super::file_search::ScopedReceipt,
        current: Arc<dyn Fn() -> bool + Send + Sync>, permit: EffectPermit,
        foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>, config: multi_launcher::radial::model::ConfigRevision,
        window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(current() && super::file_search::enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()), "The radial File Search request changed.");
        let FrozenBinding::Runtime { selected_action, action_id, .. } = &binding else { anyhow::bail!("The radial File Search target changed."); };
        anyhow::ensure!(selected_action == receipt.action() && *action_id == multi_launcher::universal_actions::action_ids::RESULT_EXECUTE, "The radial File Search target changed.");
        let command = multi_launcher::commands::parse_action(receipt.action()).map_err(|error| anyhow::anyhow!(error.to_string()))?;
        anyhow::ensure!(matches!(command, Command::FileSearch(multi_launcher::commands::FileSearchCommand::Start(_) | multi_launcher::commands::FileSearchCommand::SetMode(_))), "The radial File Search command changed.");
        let receipt = receipt.with_radial_authority(current.clone());
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) && window.is_window_active() {
            return self.open_radial_file_search(receipt, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let reveal = Reveal { revision, config, foreground, keyboard_target: None, binding, command, snippet: None,
            tempfile_ui: None, missing: None,
            window_close: None, file_search: Some(receipt), note_history: None, mention: None, todo: None, current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)), "The launcher could not accept the radial File Search request.");
        Ok(())
    }

    pub(super) fn queue_radial_window_close_review(&mut self, binding: FrozenBinding, command: Command, close: WindowCloseReveal,
        current: Arc<dyn Fn() -> bool + Send + Sync>, permit: EffectPermit,
        foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>, config: multi_launcher::radial::model::ConfigRevision,
        window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        anyhow::ensure!(close.current(self, current.as_ref()), "The radial close request changed.");
        if self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) && window.is_window_active() {
            return self.show_radial_window_close_review(close, current, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let reveal = Reveal { revision, config, foreground, keyboard_target: None, binding, command, snippet: None,
            tempfile_ui: None, missing: None,
            window_close: Some(close), file_search: None, note_history: None, mention: None, todo: None, current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)), "The launcher could not accept the radial close review.");
        Ok(())
    }

    pub(super) fn show_radial_window_close_review(&mut self, close: WindowCloseReveal,
        current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let native = self.native_window.ok_or_else(|| anyhow::anyhow!("The launcher is unavailable."))?;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        anyhow::ensure!(close.current(self, current.as_ref()) && window.is_window_active()
            && self.root_window == Some(window.window_handle()) && checked_native_window(window) == Ok(Some(native))
            && json_utility::native_host_current(&self.root_visibility, revision, Some(native), false)
            && current_foreground_identity() == Some(native.identity) && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx), "The launcher cannot accept the radial close review.");
        let root = cx.entity().downgrade();
        let review_focus = cx.focus_handle();
        let cancel_focus = cx.focus_handle();
        let first = std::cell::Cell::new(true);
        let live = Arc::new(AtomicBool::new(true));
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let valid = live.load(Ordering::Acquire) && root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                close.current(root, current.as_ref()) && root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity) && window.is_window_active()
            });
            let dismiss = {
                let live = live.clone();
                let focus = review_focus.clone();
                move |window: &mut Window, cx: &mut App| {
                    if claim_close_review(&live, focus.contains_focused(window, cx) && window.has_active_dialog(cx)
                        && !context_stack_has_primary(&window.context_stack(), "PopupMenu") && !context_stack_has_primary(&window.context_stack(), "AlertDialog")) { window.close_dialog(cx); }
                }
            };
            let escape = dismiss.clone();
            let key_dismiss = dismiss.clone();
            let title_close = dismiss.clone();
            let key_focus = review_focus.clone();
            let panel = div().id("radial-window-close-review").track_focus(&review_focus)
                .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                    if !key_focus.contains_focused(window, cx) { return; }
                    let key = event.keystroke.key.as_str();
                    let escape = key == "escape" && event.keystroke.modifiers == Modifiers::default();
                    if escape || event.is_held && matches!(key, "enter" | "space") {
                        window.prevent_default(); cx.stop_propagation();
                        if escape { key_dismiss(window, cx); }
                    }
                })
                .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| { cx.stop_propagation(); escape(window, cx); });
            let accept = root.clone();
            let close_request = close.clone();
            let effect_current = current.clone();
            let claim = live.clone();
            let focus = review_focus.clone();
            let confirm = Button::new("radial-window-close-confirm").on_click(move |_, window, cx| {
                let _ = accept.update(cx, |root, cx| {
                    let admitted = close_request.current(root, effect_current.as_ref()) && window.is_window_active()
                        && current_foreground_identity() == Some(native.identity) && root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                        && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                        && window.has_active_dialog(cx) && focus.contains_focused(window, cx)
                        && !context_stack_has_primary(&window.context_stack(), "PopupMenu") && !context_stack_has_primary(&window.context_stack(), "AlertDialog");
                    if !claim_close_review(&claim, admitted) { return; }
                    window.close_dialog(cx);
                    let weak = cx.entity().downgrade();
                    let close = close_request.clone();
                    let current = effect_current.clone();
                    window.defer(cx, move |window, cx| { let _ = weak.update(cx, |root, cx| root.finish_radial_window_close_review(close, current, native, revision, window, cx)); });
                });
            });
            super::destructive_review::Review {
                kind: multi_launcher::gui::DestructiveAction::CloseWindow, source: close.source,
                stale: (!valid).then_some("The radial window target changed. Cancel and open it again."), confirm,
                cancel: Button::new("radial-window-close-cancel").track_focus(&cancel_focus).on_click(move |_, window, cx| dismiss(window, cx)),
                close: Button::new("radial-window-close-dismiss").on_click(move |_, window, cx| title_close(window, cx)),
            }.render_with_target(dialog, panel, Some(&close.row.published_title), cx)
        });
        Ok(())
    }

    fn finish_radial_window_close_review(&mut self, close: WindowCloseReveal, current: Arc<dyn Fn() -> bool + Send + Sync>,
        native: NativeWindow, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !close.current(self, current.as_ref()) || window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
            || current_foreground_identity() != Some(native.identity) || !json_utility::native_host_current(&self.root_visibility, revision, Some(native), false) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let catalog = self.shared_window_catalog();
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let preferences = self.external_launch_preferences.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let generation = close.generation;
            let is_current = Arc::new(move || current() && !admission.is_fenced() && catalog.window_catalog().generation() == generation
                && visibility.request_revision.load(Ordering::Acquire) == revision);
            let initiating = multi_launcher::window_catalog::WindowNativeIdentity { hwnd: native.identity.hwnd, pid: native.identity.process_id, tid: native.identity.thread_id };
            let selected = close.row.identity.native.hwnd as isize;
            let action = close.row.action;
            let result = multi_launcher::window_close::post_checked_window_close(multi_launcher::window_close::CheckedWindowClose {
                initiating, selected: close.row.identity, published_title: close.row.published_title, is_current,
            }).map_err(anyhow::Error::new);
            let outcome = multi_launcher::commands::CommandBus.complete_checked_window_close(selected, &action, close.source, result,
                multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: preferences.clear_query_after_run,
                    hide_after_run: preferences.hide_after_run, refocus: false });
            Self::bookkeep_radial_outcome(outcome, action, close.query, close.source, preferences.history_limit)
        });
        cx.spawn(async move |root, cx| { if let Err(error) = task.await { let _ = root.update(cx, |root, cx| {
            root.launcher_search_error = Some(error); cx.notify();
        }); } }).detach();
    }

    pub(super) fn queue_radial_saved_action(
        &mut self, binding: FrozenBinding, command: Command, current: Arc<dyn Fn() -> bool + Send + Sync>,
        permit: EffectPermit, foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
        keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
        action: Action, query: String, source: multi_launcher::commands::ActivationSource,
        note_history: Option<NoteHistory>,
        config: multi_launcher::radial::model::ConfigRevision,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let snippet = if let FrozenBinding::Runtime { target: ActionTarget::Snippet { alias },
            identity: Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version, .. }), .. } = &binding {
            let owner = self.search_catalog.providers.snippets_owner().ok_or_else(|| anyhow::anyhow!("The snippet catalog is unavailable."))?;
            let snapshot = owner.snapshot();
            anyhow::ensure!(snapshot.healthy && snapshot.generation == *catalog_version
                && super::snippets::exact_named_index(&snapshot.entries, &snapshot.entries, alias).is_some(), "The snippet changed.");
            let native = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
            let origin = multi_launcher::active_window::capture_external_window_identity(native.hwnd, native.pid, native.tid);
            Some(SnippetReveal { action, query, source, owner, snapshot, origin })
        } else { None };
        if snippet.is_none() && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && window.is_window_active() {
            return self.dispatch_radial_saved_action(&binding, &command, keyboard_target, current, note_history, window, cx);
        }
        let source = foreground.ok_or_else(|| anyhow::anyhow!("The radial invocation has no native foreground."))?;
        let foreground = ForegroundIdentity { hwnd: source.hwnd, process_id: source.pid, thread_id: source.tid };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let reveal = Reveal { revision, config, foreground, keyboard_target, binding, command, snippet, window_close: None, file_search: None, note_history, mention: None, todo: None, tempfile_ui: None, missing: None, current, _permit: permit };
        anyhow::ensure!(self.root_visibility.queue_visible(RootVisibilityRequest::RadialSaved(reveal)),
            "The launcher could not accept the radial destination.");
        Ok(())
    }

    /// The caller supplies the admitted radial turn and the established launcher
    /// host after the shared interaction handoff has restored it.
    pub(in crate::gpui_frontend) fn dispatch_radial_saved_action(
        &mut self, binding: &FrozenBinding, command: &Command,
        keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
        current: Arc<dyn Fn() -> bool + Send + Sync>, note_history: Option<NoteHistory>, window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(current() && !self.restart_admission.is_fenced(), "The radial action was superseded.");
        let native = self.native_window;
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let visible = native.is_some_and(|native| json_utility::native_host_current(&self.root_visibility, revision, Some(native), false));
        let native_matches = native.is_some_and(|native| checked_native_window(window) == Ok(Some(native))
            && current_foreground_identity() == Some(native.identity));
        let owner_current = self.root_window == Some(window.window_handle())
            && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx);
        anyhow::ensure!(host_admitted(visible, window.is_window_active(), native_matches, owner_current),
            "The launcher is not the current visible radial destination.");
        match destination(binding, command) {
            Some(SavedDestination::Macro { id, document }) => {
                anyhow::ensure!(self.mkmacro_search_enabled(), "The macro provider is disabled.");
                self.start_radial_saved_macro(document, id, keyboard_target, current, window, cx);
            }
            Some(SavedDestination::Note { slug, version }) => {
                self.open_radial_saved_note(slug, version, current, note_history, window, cx);
            }
            None => {
                anyhow::bail!("The radial saved target changed.");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mention_requires_exact_action_command_and_current_host() {
        let action = Action { label: "Todo".into(), desc: "Note".into(), action: "query:todo links id:one".into(), args: None };
        let command = multi_launcher::commands::parse_action(&action).unwrap();
        assert!(mention_command_matches(&action, &action, &command));
        let mut changed = action.clone();
        changed.label.push('!');
        assert!(!mention_command_matches(&changed, &action, &command));
        changed = action.clone();
        changed.action = "query:todo links id:two".into();
        let other = multi_launcher::commands::parse_action(&changed).unwrap();
        assert!(!mention_command_matches(&action, &action, &other));
        assert!(!host_admitted(false, true, true, true));
        assert!(!host_admitted(true, true, false, true));
        assert!(!host_admitted(true, true, true, false));
    }

    #[::core::prelude::v1::test]
    fn close_review_cancellation_and_confirmation_are_single_use() {
        let live = AtomicBool::new(true);
        assert!(!claim_close_review(&live, false));
        assert!(claim_close_review(&live, true));
        assert!(!claim_close_review(&live, true), "cancelled or confirmed review cannot execute again");
    }

    #[::core::prelude::v1::test]
    fn snippet_requirement_checks_primary_alias_arguments_and_mode() {
        let alias = "saved:ticket";
        let action = Action { label: "Ticket".into(), desc: "Snippet".into(),
            action: multi_launcher::plugins::snippets::snippet_run_action(alias), args: None };
        let mut binding = FrozenBinding::Runtime {
            target: ActionTarget::Snippet { alias: alias.into() }, selected_action: action,
            action_id: multi_launcher::universal_actions::action_ids::RESULT_EXECUTE,
            identity: Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version: 4, requires_launcher: false }),
        };
        assert_eq!(requirement(&binding, InteractionRequirement::None), InteractionRequirement::None);
        if let FrozenBinding::Runtime { identity, .. } = &mut binding {
            *identity = Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version: 4, requires_launcher: true });
        }
        assert_eq!(requirement(&binding, InteractionRequirement::None), InteractionRequirement::LauncherUi);
        if let FrozenBinding::Runtime { identity, selected_action, .. } = &mut binding {
            *identity = Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version: 4, requires_launcher: false });
            selected_action.args = Some("unexpected".into());
        }
        assert_eq!(requirement(&binding, InteractionRequirement::None), InteractionRequirement::LauncherUi);
        if let FrozenBinding::Runtime { selected_action, .. } = &mut binding {
            selected_action.args = None;
            selected_action.action = multi_launcher::plugins::snippets::snippet_run_action("other");
        }
        assert_eq!(requirement(&binding, InteractionRequirement::None), InteractionRequirement::LauncherUi);
    }

    fn binding(target: ActionTarget, identity: Option<RuntimeTargetIdentity>) -> FrozenBinding {
        FrozenBinding::Runtime {
            target, identity, action_id: multi_launcher::universal_actions::action_ids::RESULT_EXECUTE,
            selected_action: Action { label: "Saved".into(), desc: "Saved".into(), action: "saved".into(), args: None },
        }
    }

    #[::core::prelude::v1::test]
    fn saved_dispatch_requires_matching_target_command_and_receipt() {
        let note = binding(ActionTarget::Note { slug: "alpha".into() }, Some(RuntimeTargetIdentity::Note { catalog_version: 4 }));
        assert!(destination(&note, &Command::Note(NoteCommand::Open { slug: "alpha".into() })).is_some());
        assert!(destination(&note, &Command::Note(NoteCommand::Open { slug: "beta".into() })).is_none());
        let no_receipt = binding(ActionTarget::Note { slug: "alpha".into() }, None);
        assert!(destination(&no_receipt, &Command::Note(NoteCommand::Open { slug: "alpha".into() })).is_none());
        let doc = Arc::new(multi_launcher::mkmacro::model::MkMacroDocument::default());
        let macro_binding = binding(ActionTarget::MkMacro { id: 8 }, Some(RuntimeTargetIdentity::MacroSnapshot {
            document: MacroDocumentSnapshot::new(doc),
        }));
        assert!(destination(&macro_binding, &Command::Macro(MacroCommand::MkRun(8))).is_some());
        assert!(destination(&macro_binding, &Command::Macro(MacroCommand::MkRun(9))).is_none());
        assert!(destination(&macro_binding, &Command::Note(NoteCommand::Open { slug: "alpha".into() })).is_none());
    }

    #[::core::prelude::v1::test]
    fn hidden_or_changed_host_cannot_receive_saved_actions() {
        assert!(host_admitted(true, true, true, true));
        assert!(!host_admitted(false, true, true, true));
        assert!(!host_admitted(true, false, true, true));
        assert!(!host_admitted(true, true, false, true));
        assert!(!host_admitted(true, true, true, false));
    }
}
