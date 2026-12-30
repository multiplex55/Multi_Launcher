//! Checked launcher Todo mutations and tag navigation.
use super::super::*;
use multi_launcher::commands::TodoCommand;
use multi_launcher::gui::DestructiveAction;
use multi_launcher::plugins::todo::{
    CheckedTodoOwner, CheckedTodoSearchEdit, CheckedTodoSnapshot,
};

pub(in super::super) struct MutationReceipt {
    query: String,
    action: Action,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    slot: search_providers::TodoOwnerSlot,
    membership: Arc<AtomicU64>,
    revision: u64,
}

impl std::fmt::Debug for MutationReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TodoMutation").field("action", &self.action)
            .field("generation", &self.snapshot.generation).finish()
    }
}

impl PartialEq for MutationReceipt {
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query && self.action == other.action
            && Arc::ptr_eq(&self.owner, &other.owner)
            && Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && Arc::ptr_eq(&self.membership, &other.membership)
            && self.revision == other.revision
    }
}
impl Eq for MutationReceipt {}

fn effective_query(query: &str) -> String {
    let mut effective = multi_launcher::common::query::split_action_filters(query).0;
    if !effective.is_empty() && query.ends_with(char::is_whitespace) { effective.push(' '); }
    effective
}

fn stock_rows(query: &str, snapshot: &CheckedTodoSnapshot) -> Vec<Action> {
    let effective = effective_query(query);
    let effective = effective.trim_start();
    if let Some(filter) = multi_launcher::common::strip_prefix_ci(effective, "todo list") {
        return multi_launcher::plugins::todo::project_todo_list(&snapshot.entries, filter);
    }
    multi_launcher::plugins::todo::todo_management_rows(
        effective, &snapshot.entries, &fuzzy_matcher::skim::SkimMatcherV2::default(),
    ).unwrap_or_default().into_iter().map(|(_, action)| action).collect()
}

pub(in super::super) fn management_query(query: &str) -> bool {
    let effective = effective_query(query);
    let effective = effective.trim_start();
    ["todo list", "todo clear", "todo pset ", "todo tag", "todo rm "]
        .iter().any(|prefix| multi_launcher::common::strip_prefix_ci(effective, prefix).is_some())
}

fn routed_rows(query: &str, snapshot: &CheckedTodoSnapshot,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Vec<Action>
{
    let rows = stock_rows(query, snapshot);
    if rows.is_empty() { return rows; }
    search_providers::search_routed(
        [&search_providers::TodoEditRows(&rows) as &dyn multi_launcher::plugin::Plugin],
        query, enabled, caps,
    ).into_iter().filter_map(|(provider, action)| (provider == "todo").then_some(action)).collect()
}

fn mutation_command(action: &Action) -> Option<TodoCommand> {
    if action.args.is_some() { return None; }
    let Command::Todo(command) = parse_action(action).ok()? else { return None; };
    matches!(command, TodoCommand::Remove { .. } | TodoCommand::Clear
        | TodoCommand::SetPriority { .. } | TodoCommand::SetTags { .. } | TodoCommand::Done { .. })
        .then_some(command)
}

fn destructive_kind(action: &Action, require_confirmation: bool) -> Option<DestructiveAction> {
    if !require_confirmation { return None; }
    DestructiveAction::from_command(&Command::Todo(mutation_command(action)?))
}

/// A dialog can approve its captured request once. Losing focus or leaving the
/// window revokes an unapproved request without starting a write.
#[derive(Default)]
struct ReviewClaim(AtomicU8);

#[derive(Debug, PartialEq, Eq)]
enum ReviewPresentation { Ready, Stale, Closing }

impl ReviewClaim {
    const PENDING: u8 = 0;
    const APPROVED: u8 = 1;
    const DISMISSED: u8 = 2;
    const REVOKED: u8 = 3;
    const CONSUMED: u8 = 4;

    fn transition(&self, from: u8, to: u8) -> bool {
        self.0.compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
    fn approve(&self) -> bool { self.transition(Self::PENDING, Self::APPROVED) }
    fn retire(&self) -> bool { self.transition(Self::PENDING, Self::REVOKED) }
    fn dismiss(&self) -> bool {
        self.transition(Self::PENDING, Self::DISMISSED) || self.transition(Self::REVOKED, Self::DISMISSED)
    }
    fn take(&self) -> bool { self.transition(Self::APPROVED, Self::CONSUMED) }
    fn presentation(&self, current: impl FnOnce() -> bool) -> ReviewPresentation {
        match self.0.load(Ordering::Acquire) {
            Self::PENDING => if current() { ReviewPresentation::Ready } else { ReviewPresentation::Stale },
            Self::REVOKED => ReviewPresentation::Stale,
            Self::APPROVED | Self::DISMISSED | Self::CONSUMED => ReviewPresentation::Closing,
            _ => ReviewPresentation::Stale,
        }
    }
}

#[derive(Clone)]
struct MutationRequest {
    receipt: Arc<MutationReceipt>,
    query: String,
    generation: u64,
    index: usize,
    source: ActivationSource,
    native: NativeWindow,
    revision: u64,
    epoch: u64,
    focus: FocusHandle,
    require_confirmation: bool,
}

impl MutationRequest {
    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && root.native_window == Some(self.native)
            && window.is_window_active() && !window.has_active_prompt()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(&root.root_visibility, self.revision, Some(self.native), false)
            && !root.restart_admission.is_fenced() && !root.external_launch.operation_pending()
            && root.require_confirm_destructive == self.require_confirmation
            && root.search_command_epoch == self.epoch && root.todo_edit_search_enabled()
            && self.receipt.current() && root.query.read(cx).value().as_str() == self.query
            && root.launcher_results.resolve_result(self.generation, self.index, &self.query).is_some_and(|row|
                row.action == self.receipt.action && matches!(&row.origin,
                    LauncherResultOrigin::TodoMutation(receipt) if Arc::ptr_eq(receipt, &self.receipt)))
    }
}

fn owns_review_focus(focus: &FocusHandle, window: &mut Window, cx: &mut App) -> bool {
    window.is_window_active() && !window.has_active_prompt() && window.has_active_dialog(cx)
        && focus.contains_focused(window, cx)
        && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
        && !context_stack_has_primary(&window.context_stack(), "AlertDialog")
}

impl MutationReceipt {
    fn authority_current(&self) -> bool {
        self.membership.load(Ordering::Acquire) == self.revision
            && self.slot.try_lock().is_ok_and(|slot| matches!(slot.as_ref(),
                Some(Ok(owner)) if Arc::ptr_eq(owner, &self.owner)))
    }

    fn current(&self) -> bool {
        self.snapshot.actionable && self.authority_current()
            && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
    }

    pub(in super::super) fn edit_source_current(
        &self, root: &RootWindow, query: &str, action: &Action,
        owner: &Arc<CheckedTodoOwner>, snapshot: &Arc<CheckedTodoSnapshot>,
    ) -> bool {
        self.query == query && &self.action == action && self.current()
            && Arc::ptr_eq(&self.owner, owner) && Arc::ptr_eq(&self.snapshot, snapshot)
            && Arc::ptr_eq(&self.membership, &root.todo_membership_epoch)
            && root.todo_edit_search_enabled()
    }

    pub(in super::super) fn settlement_current(&self, root: &RootWindow, query: &str, action: &Action) -> bool {
        self.query == query && &self.action == action && self.authority_current()
            && Arc::ptr_eq(&self.membership, &root.todo_membership_epoch)
            && root.todo_edit_search_enabled()
    }

    pub(in super::super) fn execute(&self, query: &str, action: &Action, current: impl Fn() -> bool) -> anyhow::Result<()> {
        anyhow::ensure!(self.query == query && &self.action == action && self.current()
            && routed_rows(query, &self.snapshot, None, None).iter().any(|row| row == action),
            "Invalid or outdated checked Todo result");
        let command = mutation_command(action)
            .ok_or_else(|| anyhow::anyhow!("Invalid checked Todo mutation"))?;
        let valid = || self.current() && current();
        match command {
            TodoCommand::Clear => {
                let reviewed = self.snapshot.entries.iter().filter(|entry| entry.done).cloned().collect::<Vec<_>>();
                self.owner.clear_completed_checked(&self.snapshot, &reviewed, valid).map(|_| ())
            }
            TodoCommand::Remove { index } => {
                let entry = self.snapshot.entries.get(index)
                    .ok_or_else(|| anyhow::anyhow!("Todo entry is missing"))?;
                self.owner.remove_checked(&self.snapshot, &entry.id, entry, valid).map(|_| ())
            }
            TodoCommand::Done { index } => {
                let receipt = self.owner.receipt(&self.snapshot, action)
                    .ok_or_else(|| anyhow::anyhow!("Todo entry is ambiguous or read-only"))?;
                let _ = index;
                self.owner.toggle(&receipt, valid).map(|_| ())
            }
            TodoCommand::SetPriority { index, priority } => {
                let Some(entry) = self.snapshot.entries.get(index) else {
                    return self.owner.durable_snapshot_current(&self.snapshot, valid)?
                        .then_some(()).ok_or_else(|| anyhow::anyhow!("Todo list changed"));
                };
                self.owner.edit_indexed_checked(&self.snapshot, index, entry,
                    &CheckedTodoSearchEdit::Priority(priority), valid).map(|_| ())
            }
            TodoCommand::SetTags { index, tags } => {
                let Some(entry) = self.snapshot.entries.get(index) else {
                    return self.owner.durable_snapshot_current(&self.snapshot, valid)?
                        .then_some(()).ok_or_else(|| anyhow::anyhow!("Todo list changed"));
                };
                self.owner.edit_indexed_checked(&self.snapshot, index, entry,
                    &CheckedTodoSearchEdit::Tags(tags), valid).map(|_| ())
            }
            _ => anyhow::bail!("Invalid checked Todo mutation"),
        }
    }
}

impl RootWindow {
    pub(in super::super) fn project_todo_management(&self, query: &str)
        -> (Vec<(Action, Arc<MutationReceipt>)>, Vec<Action>)
    {
        if !management_query(query) || !self.todo_edit_search_enabled() { return (Vec::new(), Vec::new()); }
        let Some((owner, snapshot)) = todo_view::pinned_todo_snapshot(&self.todo_owner) else { return (Vec::new(), Vec::new()); };
        let revision = self.todo_membership_epoch.load(Ordering::Acquire);
        let mut mutations = Vec::new();
        let mut navigation = Vec::new();
        for action in routed_rows(query, &snapshot, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) {
            if mutation_command(&action).is_some() {
                let receipt = MutationReceipt {
                    query: query.to_owned(), action: action.clone(), owner: owner.clone(), snapshot: snapshot.clone(),
                    slot: self.todo_owner.clone(), membership: self.todo_membership_epoch.clone(), revision,
                };
                mutations.push((action, Arc::new(receipt)));
            } else if action.args.is_none() && action.action.starts_with("query:") {
                navigation.push(action);
            }
        }
        (mutations, navigation)
    }

    pub(in super::super) fn project_todo_tag_navigation(&self, query: &str) -> Vec<Action> {
        self.project_todo_management(query).1
    }

    pub(in super::super) fn activate_todo_mutation(&mut self, receipt: Arc<MutationReceipt>, query: String,
        generation: u64, index: usize, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || self.plugin_membership_uncertain
            || window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.todo_edit_search_enabled() || !receipt.current()
            || self.query.read(cx).value().as_str() != query
            || !self.launcher_results.resolve_result(generation, index, &query).is_some_and(|row|
                row.action == receipt.action && matches!(&row.origin, LauncherResultOrigin::TodoMutation(current) if Arc::ptr_eq(current, &receipt)))
            || self.root_window.is_none_or(|root| root.window_id() != window.window_handle().window_id())
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let request = MutationRequest { receipt, query, generation, index, source, native, focus,
            revision: self.root_visibility.request_revision.load(Ordering::Acquire), epoch: self.search_command_epoch,
            require_confirmation: self.require_confirm_destructive };
        if !request.current(self, window, cx) { return; }
        if let Some(kind) = destructive_kind(&request.receipt.action, request.require_confirmation) {
            self.fresh_search_enter = None;
            self.retire_search_jump_mode();
            self.review_todo_mutation(request, kind, window, cx);
        } else {
            self.deliver_todo_mutation(&request, window, cx);
        }
    }

    fn deliver_todo_mutation(&mut self, request: &MutationRequest, window: &mut Window, cx: &mut Context<Self>) {
        if !request.current(self, window, cx) || window.has_active_dialog(cx)
            || !request.focus.is_focused(window)
            || !self.external_owner_is_current(Some(&request.focus), window, cx)
        { return; }
        let visibility = self.root_visibility.clone();
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            revision: request.revision, visibility, native: request.native,
            admission: self.restart_admission.clone(),
        };
        let input_epoch = self.claim_search_command_epoch();
        self.start_run(request.receipt.action.clone(), external_launch::RunCommand::TodoMutation {
            receipt: request.receipt.clone(), guard, input_epoch, input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, request.query.clone(), request.source, None, window, cx);
    }

    fn review_todo_mutation(&mut self, request: MutationRequest, kind: DestructiveAction,
        window: &mut Window, cx: &mut Context<Self>)
    {
        let request = Rc::new(request);
        let claim = Arc::new(ReviewClaim::default());
        let root = cx.entity().downgrade();
        let dialog_focus = cx.focus_handle();
        let close_focus = cx.focus_handle();
        let confirm_focus = cx.focus_handle();
        let cancel_focus = cx.focus_handle();
        let first = Cell::new(true);
        let blur_claim = claim.clone();
        let blur = cx.on_focus_out(&dialog_focus, window, move |_, _, _, cx| {
            if blur_claim.retire() { cx.notify(); }
        });
        let active_claim = claim.clone();
        let activation = cx.observe_window_activation(window, move |_, window, cx| {
            if !window.is_window_active() && active_claim.retire() { cx.notify(); }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            let _guards = (&blur, &activation);
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let presentation = claim.presentation(|| root.upgrade().is_some_and(|root| request.current(root.read(cx), window, cx)));
            let valid = presentation == ReviewPresentation::Ready;
            let dismiss = {
                let root = root.clone(); let claim = claim.clone(); let focus = dialog_focus.clone();
                move |escape: bool, window: &mut Window, cx: &mut App| {
                    if !owns_review_focus(&focus, window, cx) || !claim.dismiss() { return; }
                    let _ = root.update(cx, |root, cx| {
                        if escape { root.pane_escape_latched = true; cx.stop_propagation(); }
                        window.close_dialog(cx); cx.notify();
                    });
                }
            };
            let escape = dismiss.clone(); let escape_action = dismiss.clone(); let close = dismiss.clone();
            let key_focus = dialog_focus.clone();
            let confirm_owner = dialog_focus.clone();
            let buttons = if valid { vec![confirm_focus.clone(), cancel_focus.clone(), close_focus.clone()] }
                else { vec![cancel_focus.clone(), close_focus.clone()] };
            let panel = div().id("todo-destructive-review").track_focus(&dialog_focus)
                .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                    if !owns_review_focus(&key_focus, window, cx) { return; }
                    let key = event.keystroke.key.as_str();
                    let modifiers = event.keystroke.modifiers;
                    let is_escape = key == "escape" && modifiers == Modifiers::default();
                    if is_escape || event.is_held && matches!(key, "enter" | "space") {
                        window.prevent_default(); cx.stop_propagation();
                        if is_escape && !event.is_held { escape(true, window, cx); }
                    } else if key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform {
                        window.prevent_default(); cx.stop_propagation();
                        let current = buttons.iter().position(|button| button.is_focused(window));
                        let next = match (current, modifiers.shift) {
                            (Some(index), true) => (index + buttons.len() - 1) % buttons.len(),
                            (Some(index), false) => (index + 1) % buttons.len(),
                            (None, true) => buttons.len() - 1,
                            (None, false) => 0,
                        };
                        buttons[next].focus(window, cx);
                    }
                })
                .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| escape_action(true, window, cx));
            let accept = root.clone(); let chosen = request.clone(); let approved = claim.clone();
            let confirm = Button::new("todo-destructive-confirm").track_focus(&confirm_focus)
                .on_click(move |_, window, cx| {
                    if !owns_review_focus(&confirm_owner, window, cx) { return; }
                    let _ = accept.update(cx, |root, cx| {
                        if !chosen.current(root, window, cx) || !approved.approve() { return; }
                        window.close_dialog(cx);
                        let weak = cx.entity().downgrade(); let chosen = chosen.clone(); let approved = approved.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = weak.update(cx, |root, cx| {
                                if approved.take() { root.deliver_todo_mutation(&chosen, window, cx); }
                            });
                        });
                    });
                });
            destructive_review::Review {
                kind, source: request.source,
                stale: (presentation == ReviewPresentation::Stale).then_some("The Todo selection changed. Cancel and search again."),
                confirm,
                cancel: Button::new("todo-destructive-cancel").track_focus(&cancel_focus)
                    .on_click(move |_, window, cx| dismiss(false, window, cx)),
                close: Button::new("todo-destructive-close").track_focus(&close_focus)
                    .on_click(move |_, window, cx| close(false, window, cx)),
            }.render(dialog, panel, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::platform::app_data::AppDataRoot;
    use multi_launcher::plugins::todo::TODO_FILE;

    fn receipt(query: &str, owner: &Arc<CheckedTodoOwner>, slot: &search_providers::TodoOwnerSlot,
        membership: &Arc<AtomicU64>, row: usize) -> MutationReceipt
    {
        let snapshot = owner.snapshot();
        let action = routed_rows(query, &snapshot, None, None).remove(row);
        assert!(mutation_command(&action).is_some());
        MutationReceipt { query: query.into(), action, owner: owner.clone(), snapshot,
            slot: slot.clone(), membership: membership.clone(), revision: membership.load(Ordering::Acquire) }
    }

    #[::core::prelude::v1::test]
    fn destructive_review_requires_explicit_single_approval() {
        let action = |command: &str| Action { label: command.into(), desc: "Todo".into(), action: command.into(), args: None };
        assert_eq!(destructive_kind(&action("todo:remove:0"), true), Some(DestructiveAction::DeleteTodo));
        assert_eq!(destructive_kind(&action("todo:clear"), true), Some(DestructiveAction::ClearTodos));
        assert!(destructive_kind(&action("todo:remove:0"), false).is_none());
        assert!(destructive_kind(&action("todo:done:0"), true).is_none());
        assert!(destructive_kind(&action("todo:pset:0|2"), true).is_none());

        let canceled = ReviewClaim::default();
        assert_eq!(canceled.presentation(|| true), ReviewPresentation::Ready);
        assert_eq!(canceled.presentation(|| false), ReviewPresentation::Stale);
        assert!(canceled.dismiss());
        assert_eq!(canceled.presentation(|| panic!("closing does not revalidate presentation")), ReviewPresentation::Closing);
        assert!(!canceled.dismiss() && !canceled.approve() && !canceled.take());
        let blurred = ReviewClaim::default();
        assert!(blurred.retire());
        assert_eq!(blurred.presentation(|| true), ReviewPresentation::Stale);
        assert!(!blurred.approve() && !blurred.take());
        assert!(blurred.dismiss());
        assert_eq!(blurred.presentation(|| false), ReviewPresentation::Closing);
        let confirmed = ReviewClaim::default();
        assert!(confirmed.approve());
        assert_eq!(confirmed.presentation(|| panic!("closing does not revalidate presentation")), ReviewPresentation::Closing);
        assert!(!confirmed.approve() && !confirmed.dismiss());
        assert!(confirmed.take());
        assert_eq!(confirmed.presentation(|| false), ReviewPresentation::Closing);
        assert!(!confirmed.take());
    }

    #[::core::prelude::v1::test]
    fn stock_management_navigation_and_index_order_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(TODO_FILE), r#"[
            {"id":"a","text":"Parity Draft","done":false,"priority":1,"tags":["demo","Demo"]},
            {"id":"b","text":"Parity Done","done":true,"priority":3,"tags":["demo"]},
            {"id":"c","text":"Other","done":false,"priority":2,"tags":["work"]}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let labels = |query| routed_rows(query, &snapshot, None, None).into_iter()
            .map(|row| row.label).collect::<Vec<_>>();
        assert_eq!(labels("todo rm Parity"), ["Remove todo Parity Draft", "Remove todo Parity Done"]);
        assert_eq!(labels("todo clear"), ["Clear completed todos"]);
        assert_eq!(labels("todo pset 1 2"), ["Set priority 2 for todo 1"]);
        assert_eq!(labels("todo tag 1 demo"), ["Set tags for todo 1"]);
        let tags = routed_rows("todo tag", &snapshot, None, None);
        assert_eq!(tags.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(), ["#demo (2)", "#work (1)"]);
        assert_eq!(tags[0].action, "query:todo list #demo");
        let list = routed_rows("todo list #demo", &snapshot, None, None);
        assert_eq!(list.iter().map(|row| row.action.as_str()).collect::<Vec<_>>(), ["todo:done:1", "todo:done:0"]);
        assert!(management_query("ToDo tag #demo"));
        assert!(!management_query("todo add Parity"));
        assert!(routed_rows("todo clear !kind:todo", &snapshot, None, None).is_empty());
        assert_eq!(routed_rows("todo rm ", &snapshot, None, None)[0].action, "query:todo rm ");
        assert_eq!(routed_rows("todo pset ", &snapshot, None, None)[0].action, "query:todo pset ");
        owner.shutdown();
    }

    #[::core::prelude::v1::test]
    fn checked_mutations_reject_forgery_stale_and_revoked_authority() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(TODO_FILE);
        std::fs::write(&path, r#"[
            {"id":"a","text":"Parity Draft","done":false,"priority":1,"tags":["old"],"opaque":7},
            {"id":"b","text":"Parity Done","done":true,"priority":3,"tags":["demo"]},
            {"id":"c","text":"Other","done":false,"priority":2,"tags":[]}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let slot = Arc::new(Mutex::new(Some(Ok(owner.clone()))));
        let membership = Arc::new(AtomicU64::new(0));
        let priority = receipt("todo pset 1 2", &owner, &slot, &membership, 0);
        let original = std::fs::read(&path).unwrap();
        let mut forged = priority.action.clone();
        forged.label.push('!');
        assert!(priority.execute(&priority.query, &forged, || true).is_err());
        assert!(priority.execute("todo pset 0 2", &priority.action, || true).is_err());
        assert!(priority.execute(&priority.query, &priority.action, || false).is_err());
        membership.fetch_add(1, Ordering::AcqRel);
        assert!(priority.execute(&priority.query, &priority.action, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        membership.store(0, Ordering::Release);
        priority.execute(&priority.query, &priority.action, || true).unwrap();
        assert_eq!(owner.snapshot().entries[1].priority, 2);
        assert!(priority.execute(&priority.query, &priority.action, || true).is_err());

        let tags = receipt("todo tag 0 #alpha|beta,gamma @demo #demo", &owner, &slot, &membership, 0);
        tags.execute(&tags.query, &tags.action, || true).unwrap();
        assert_eq!(owner.snapshot().entries[0].tags, ["alpha|beta,gamma", "demo", "demo"]);
        let empty_tags = receipt("todo tag 0 demo", &owner, &slot, &membership, 0);
        empty_tags.execute(&empty_tags.query, &empty_tags.action, || true).unwrap();
        assert!(owner.snapshot().entries[0].tags.is_empty());
        let clear = receipt("todo clear", &owner, &slot, &membership, 0);
        clear.execute(&clear.query, &clear.action, || true).unwrap();
        assert_eq!(owner.snapshot().entries.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        let toggle = receipt("todo list", &owner, &slot, &membership, 0);
        toggle.execute(&toggle.query, &toggle.action, || true).unwrap();
        assert!(owner.snapshot().entries.iter().any(|entry| entry.done));
        let remove = receipt("todo rm Other", &owner, &slot, &membership, 0);
        remove.execute(&remove.query, &remove.action, || true).unwrap();
        assert_eq!(owner.snapshot().entries.len(), 1);
        assert_eq!(owner.snapshot().entries[0].id, "a");
        let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(json[0]["opaque"], 7);
        owner.shutdown();
    }
}
