//! Scoped Jump targets for the retained table utility.
use super::*;
use super::table_utility::{Action, Basis};
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetId, TargetKind};
use multi_launcher::table_utility_session::TableExportOperation;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Scope {
    pub basis: Basis,
    pub overwrite: Option<TableExportOperation>,
    pub page: Option<u64>,
    pub blocked: bool,
}

#[derive(Clone)]
pub(super) enum Target {
    Source,
    Filter,
    Delimiter,
    Width,
    Close,
    Action(Action),
}

fn allowed_in_scope(scope: Scope, target: Target) -> bool {
    if scope.blocked { return false; }
    match (scope.overwrite, target) {
        (Some(expected), Target::Action(Action::ConfirmOverwrite(actual, _))) => expected == actual,
        (Some(_), _) | (None, Target::Action(Action::ConfirmOverwrite(..))) => false,
        (None, _) => true,
    }
}

pub(super) struct TableJump {
    pub core: super::scoped_jump::ScopedJump,
    pub scope: Option<Scope>,
    pub draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    targets: Rc<RefCell<HashMap<TargetId, Target>>>,
}

impl TableJump {
    pub fn new(controller: JumpModeController) -> Self {
        Self {
            core: super::scoped_jump::ScopedJump::new("table-utility", controller),
            scope: None,
            draft: None,
            targets: Rc::new(RefCell::new(HashMap::new())),
        }
    }

    pub fn retire(&mut self) {
        self.core.controller.retire();
        *self.core.frame.borrow_mut() = None;
        self.targets.borrow_mut().clear();
        self.scope = None;
        self.draft = None;
    }

    pub fn take_owned_keys(&mut self) -> std::collections::HashSet<u16> {
        self.retire();
        std::mem::take(&mut self.core.controller.held_owned_vkeys)
    }

    pub fn consume_stale_key(&mut self, receipt: PhysicalKeydown) -> bool {
        super::scoped_jump::consume_owned_held(&mut self.core.controller, receipt)
    }

    pub fn begin(&mut self, scope: Scope) {
        if self.scope != Some(scope) {
            self.retire();
            self.scope = Some(scope);
        }
        self.targets.borrow_mut().clear();
        self.draft = self.core.begin();
    }

    pub fn wrap<E: IntoElement>(
        &self, element: E, name: String, label: &str, target: Target,
        order: u64, app: &App,
    ) -> AnyElement {
        let Some(draft) = self.draft.clone() else { return element.into_any_element(); };
        if self.scope.is_some_and(|scope| !allowed_in_scope(scope, target.clone())) {
            return element.into_any_element();
        }
        let kind = match target {
            Target::Source | Target::Filter => TargetKind::TextEntry,
            Target::Delimiter | Target::Width | Target::Close | Target::Action(_) => TargetKind::Button,
        };
        self.targets.borrow_mut().insert(self.core.id(name.clone()), target);
        self.core.wrap(element, name, label, kind, order, Some(draft), app)
    }

    pub fn wrap_source<E: IntoElement>(&self, element: E, app: &App) -> AnyElement {
        let Some(draft) = self.draft.clone() else { return element.into_any_element(); };
        let target = Target::Source;
        if self.scope.is_some_and(|scope| !allowed_in_scope(scope, target.clone())) {
            return element.into_any_element();
        }
        let name = "source".to_owned();
        self.targets.borrow_mut().insert(self.core.id(name.clone()), target);
        self.core.wrap_filling(element, name, "Source", TargetKind::TextEntry, 0, Some(draft), app)
    }

    pub fn target(&self, id: &TargetId) -> Option<Target> {
        if !matches!(id.semantic(), SemanticTargetId::Named(_)) { return None; }
        self.targets.borrow().get(id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::table_utility::Basis;
    use super::super::utility_mount::MountOwner;
    use multi_launcher::table_utility_session::TableUtilitySession;

    #[::core::prelude::v1::test]
    fn leaving_table_transfers_owned_keys_once_and_retires_hints() {
        let mut jump = TableJump::new(JumpModeController::new(true, Default::default(), Default::default()));
        let owner = MountOwner::default();
        let mount = owner.attach();
        let session = TableUtilitySession::new();
        jump.begin(Scope { basis: Basis::capture(&session.snapshot(), &mount), overwrite: None, page: None, blocked: false });
        jump.core.controller.held_owned_vkeys.extend([0x41, 0x1b]);
        let held = jump.take_owned_keys();
        assert_eq!(held, [0x41, 0x1b].into_iter().collect());
        assert!(jump.scope.is_none() && jump.draft.is_none());
        assert!(jump.core.frame.borrow().is_none());
        assert!(jump.take_owned_keys().is_empty());
    }

    #[::core::prelude::v1::test]
    fn stale_table_consumes_owned_repeats_and_releases_fresh_keys_before_transfer() {
        let mut jump = TableJump::new(JumpModeController::new(true, Default::default(), Default::default()));
        jump.core.controller.held_owned_vkeys.extend([0x41, 0x42]);
        let held = PhysicalKeydown {
            hwnd: 1, virtual_key: 0x41, scan_code: 0, extended: false,
            modifiers: Default::default(), held: true,
        };
        assert!(jump.consume_stale_key(held));
        assert!(!jump.consume_stale_key(PhysicalKeydown { virtual_key: 0x42, held: false, ..held }));
        assert_eq!(jump.take_owned_keys(), [0x41].into_iter().collect());
    }

    #[::core::prelude::v1::test]
    fn table_jump_scope_retires_on_source_mount_page_and_confirmation_changes() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut session = TableUtilitySession::new();
        let scope = Scope {
            basis: Basis::capture(&session.snapshot(), &mount),
            overwrite: None,
            page: None,
            blocked: false,
        };
        session.replace_source("name,value\nA,1".into()).unwrap();
        let changed = Scope { basis: Basis::capture(&session.snapshot(), &mount), ..scope };
        assert!(scope != changed);
        let remounted = owner.attach();
        assert!(changed != Scope { basis: Basis::capture(&session.snapshot(), &remounted), ..changed });
        assert!(changed != Scope { page: Some(10), ..changed });
        assert!(!allowed_in_scope(Scope { blocked: true, ..changed }, Target::Action(Action::Parse)));
    }

    #[::core::prelude::v1::test]
    fn overwrite_owns_actions_and_jump_until_its_exact_export_is_retired() {
        use multi_launcher::table_utility_session::TableExportKind;
        use super::super::table_utility::main_action_allowed;
        use std::{sync::{Arc, mpsc}, time::Duration};
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut session = TableUtilitySession::new();
        session.open_with_wake(Arc::new(move || { let _ = sender.try_send(()); })).unwrap();
        session.replace_source("name,value\nA,1".into()).unwrap();
        session.request_parse();
        for _ in 0..20 {
            session.poll();
            if session.snapshot().can_export() { break; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(session.snapshot().can_export());
        let first = session.request_export(TableExportKind::Tsv, false).unwrap();
        loop {
            if session.take_export_receipt(first).is_some() { break; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        }
        let second = session.request_export(TableExportKind::Tsv, false).unwrap();
        assert_ne!(first, second);
        let owner = MountOwner::default();
        let mount = owner.attach();
        let basis = Basis::capture(&session.snapshot(), &mount);
        let normal = Scope { basis, overwrite: None, page: None, blocked: false };
        let confirm = Scope { overwrite: Some(first), ..normal };
        assert!(allowed_in_scope(normal, Target::Source));
        assert!(!allowed_in_scope(normal, Target::Action(Action::ConfirmOverwrite(first, true))));
        assert!(!allowed_in_scope(confirm, Target::Source));
        assert!(!allowed_in_scope(confirm, Target::Filter));
        assert!(!allowed_in_scope(confirm, Target::Action(Action::Parse)));
        assert!(allowed_in_scope(confirm, Target::Action(Action::ConfirmOverwrite(first, true))));
        assert!(allowed_in_scope(confirm, Target::Action(Action::ConfirmOverwrite(first, false))));
        assert!(!allowed_in_scope(confirm, Target::Action(Action::ConfirmOverwrite(second, true))));
        assert!(main_action_allowed(None, basis, &Action::Parse));
        assert!(!main_action_allowed(Some((basis, first)), basis, &Action::Parse));
        assert!(main_action_allowed(Some((basis, first)), basis, &Action::ConfirmOverwrite(first, true)));
        assert!(!main_action_allowed(Some((basis, first)), basis, &Action::ConfirmOverwrite(second, true)));
        assert!(!main_action_allowed(None, basis, &Action::ConfirmOverwrite(first, false)));
    }
}
