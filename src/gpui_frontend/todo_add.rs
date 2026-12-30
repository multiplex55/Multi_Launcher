//! Checked typed Todo Add results from the ordinary launcher.
mod mutation;
pub(super) use mutation::{management_query, MutationReceipt};

use super::*;
use multi_launcher::plugins::todo::{CheckedTodoOwner, CheckedTodoSnapshot, TodoAddActionPayload};

pub(super) struct Receipt {
    query: String,
    action: Action,
    payload: TodoAddActionPayload,
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    slot: search_providers::TodoOwnerSlot,
    membership: Arc<AtomicU64>,
    revision: u64,
}

impl std::fmt::Debug for Receipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TodoAdd").field("action", &self.action)
            .field("generation", &self.snapshot.generation).finish()
    }
}

impl PartialEq for Receipt {
    fn eq(&self, other: &Self) -> bool {
        self.query == other.query && self.action == other.action
            && Arc::ptr_eq(&self.owner, &other.owner) && Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && Arc::ptr_eq(&self.membership, &other.membership) && self.revision == other.revision
    }
}
impl Eq for Receipt {}

fn routed_action(query: &str, action: &Action) -> bool {
    action.args.is_none() && action.action.starts_with("todo:add:")
        && search_providers::search_routed(
            [&search_providers::TodoViewBare as &dyn multi_launcher::plugin::Plugin], query, None, None,
        ).iter().any(|(provider, row)| provider == "todo" && row == action)
}

pub(super) fn usage_current(query: &str, action: &Action) -> bool {
    action.action == "query:todo add " && search_providers::search_routed(
        [&search_providers::TodoViewBare as &dyn multi_launcher::plugin::Plugin], query, None, None,
    ).iter().any(|(provider, row)| provider == "todo" && row == action)
}

impl Receipt {
    fn authority_current(&self) -> bool {
        self.membership.load(Ordering::Acquire) == self.revision
            && self.slot.try_lock().is_ok_and(|slot| matches!(slot.as_ref(),
                Some(Ok(owner)) if Arc::ptr_eq(owner, &self.owner)))
    }

    fn current(&self) -> bool {
        self.snapshot.actionable && self.authority_current()
            && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
    }

    pub(super) fn settlement_current(&self, root: &RootWindow, query: &str, action: &Action) -> bool {
        self.query == query && &self.action == action && self.authority_current()
            && Arc::ptr_eq(&self.membership, &root.todo_membership_epoch)
            && root.todo_edit_search_enabled()
    }

    pub(super) fn execute(&self, query: &str, action: &Action, current: impl Fn() -> bool) -> anyhow::Result<()> {
        anyhow::ensure!(self.query == query && &self.action == action && routed_action(query, action),
            "Invalid checked Todo Add result");
        self.owner.append_checked(&self.snapshot, &self.payload, || self.current() && current())
    }
}

impl RootWindow {
    pub(super) fn todo_add_receipt(&self, query: &str, action: &Action) -> Option<Arc<Receipt>> {
        if !self.todo_edit_search_enabled() || !routed_action(query, action) { return None; }
        let Ok(Command::Todo(multi_launcher::commands::TodoCommand::Add {
            text, priority, tags, refs, ..
        })) = parse_action(action) else { return None; };
        let owner = self.todo_owner.try_lock().ok()?.as_ref()?.as_ref().ok()?.clone();
        let snapshot = owner.snapshot();
        if !snapshot.actionable { return None; }
        Some(Arc::new(Receipt {
            query: query.to_owned(), action: action.clone(),
            payload: TodoAddActionPayload { text, priority, tags, refs },
            owner, snapshot, slot: self.todo_owner.clone(), membership: self.todo_membership_epoch.clone(),
            revision: self.todo_membership_epoch.load(Ordering::Acquire),
        }))
    }

    pub(super) fn activate_todo_add(&mut self, receipt: Arc<Receipt>, query: String, generation: u64,
        index: usize, source: ActivationSource, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter)
            || self.restart_admission.is_fenced() || self.plugin_membership_uncertain
            || window.has_active_dialog(cx) || window.has_active_prompt() || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.todo_edit_search_enabled() || !receipt.current()
            || self.query.read(cx).value().as_str() != query
            || !self.launcher_results.resolve_result(generation, index, &query).is_some_and(|row|
                row.action == receipt.action && matches!(&row.origin, LauncherResultOrigin::TodoAdd(current) if Arc::ptr_eq(current, &receipt)))
            || self.root_window.is_none_or(|root| root.window_id() != window.window_handle().window_id())
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let visibility = self.root_visibility.clone();
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            revision: visibility.request_revision.load(Ordering::Acquire), visibility, native,
            admission: self.restart_admission.clone(),
        };
        let input_epoch = self.claim_search_command_epoch();
        self.start_run(receipt.action.clone(), external_launch::RunCommand::TodoAdd {
            receipt, guard, input_epoch, input_epoch_signal: self.search_command_epoch_signal.clone(),
        }, query, source, None, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, AtomicU64, CheckedTodoOwner, Command, Mutex, Ordering, Receipt,
        TodoAddActionPayload, parse_action, routed_action, usage_current};
    use multi_launcher::{common::entity_ref::{EntityKind, EntityRef}, platform::app_data::AppDataRoot, plugins::todo};

    #[test]
    fn stock_add_rows_preserve_usage_filters_and_typed_fields() {
        let bare = todo::todo_add_rows("ToDo add").unwrap();
        assert_eq!(bare[0], todo::todo_dialog_action());
        assert!(usage_current("ToDo add", &bare[1]));
        assert!(!usage_current("todo add !kind:todo", &bare[1]));
        let usage = todo::todo_add_rows("todo add #demo @note:alpha").unwrap().remove(0);
        assert!(usage_current("todo add #demo @note:alpha", &usage));
        let draft = todo::todo_add_rows("todo add Parity Draft p=high #demo").unwrap().remove(0);
        assert_eq!(draft.label, "Add todo Parity Draft Tag: demo");
        assert!(routed_action("todo add Parity Draft p=high #demo", &draft));
        assert!(!routed_action("todo add Parity Draft p=high #demo !kind:todo", &draft));
        assert!(todo::todo_add_rows("todo address").is_none());
    }

    #[test]
    fn add_receipt_rejects_forged_stale_and_revoked_authority() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(todo::TODO_FILE);
        std::fs::write(&path, r#"[{"id":"old","text":"Old","done":false,"opaque":7}]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let query = "todo add Parity Draft p=5 #demo @note:alpha @todo:beta @event:gamma";
        let action = todo::todo_add_rows(query).unwrap().remove(0);
        let Ok(Command::Todo(multi_launcher::commands::TodoCommand::Add { text, priority, tags, refs, .. })) = parse_action(&action) else { panic!("expected Add"); };
        let membership = Arc::new(AtomicU64::new(0));
        let receipt = Receipt {
            query: query.into(), action: action.clone(), payload: TodoAddActionPayload { text, priority, tags, refs },
            snapshot: owner.snapshot(), owner: owner.clone(),
            slot: Arc::new(Mutex::new(Some(Ok(owner.clone())))), membership: membership.clone(), revision: 0,
        };
        let original = std::fs::read(&path).unwrap();
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(receipt.execute(query, &forged, || true).is_err());
        assert!(receipt.execute("todo add other", &action, || true).is_err());
        assert!(receipt.execute(query, &action, || false).is_err());
        membership.fetch_add(1, Ordering::AcqRel);
        assert!(receipt.execute(query, &action, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        membership.store(0, Ordering::Release);
        receipt.execute(query, &action, || true).unwrap();
        let snapshot = owner.snapshot();
        assert_eq!(snapshot.entries.len(), 2);
        let added = &snapshot.entries[1];
        assert_eq!(added.text, "Parity Draft");
        assert_eq!(added.priority, 5);
        assert_eq!(added.tags, ["demo"]);
        assert_eq!(added.entity_refs, [EntityRef::new(EntityKind::Note, "alpha", None),
            EntityRef::new(EntityKind::Todo, "beta", None), EntityRef::new(EntityKind::Event, "gamma", None)]);
        assert!(receipt.execute(query, &action, || true).is_err());
        owner.shutdown();
    }
}
