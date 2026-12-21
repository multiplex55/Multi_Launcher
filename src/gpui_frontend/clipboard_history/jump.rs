//! Jump targets for the mounted Clipboard History browser and its inline drafts.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::cell::RefCell;
use std::rc::Rc;

type Draft = Rc<RefCell<JumpGeometryDraft>>;

pub(super) fn observe(focus: &FocusHandle, mount: utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<ClipboardHistory>) -> (Subscription, Subscription) {
    let blur_mount = mount.clone();
    let blur = cx.on_focus_out(focus, window, move |view, _, _, cx| {
        if blur_mount.is_current() && blur_mount.matches(&view.receipt) {
            view.return_jump_keys(cx);
            cx.notify();
        }
    });
    let activation = cx.observe_window_activation(window, move |view, window, cx| {
        if !window.is_window_active() && mount.is_current() && mount.matches(&view.receipt) {
            view.return_jump_keys(cx);
            cx.notify();
        }
    });
    (blur, activation)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    generation: u64,
    version: Option<u64>,
    live_version: u64,
    instance: u64,
    selected: Option<(u64, usize)>,
    mode: Mode,
    blocked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode { Browse, Edit, Remove }

impl Scope {
    pub fn new(view: &ClipboardHistory) -> Self {
        Self {
            generation: view.generation,
            version: view.version,
            live_version: clipboard_version(),
            instance: view.instance,
            selected: view.selected,
            mode: if view.edit.is_some() { Mode::Edit } else if view.decision.is_some() { Mode::Remove } else { Mode::Browse },
            blocked: view.busy || view.rehosting,
        }
    }
}

pub(super) struct ClipboardJump {
    pub core: super::super::scoped_jump::ScopedJump,
    scope: Option<Scope>,
    focus: RefCell<HashMap<String, FocusHandle>>,
    selects: RefCell<HashMap<String, EditReceipt>>,
}

impl ClipboardJump {
    pub fn new(controller: JumpModeController) -> Self {
        Self { core: super::super::scoped_jump::ScopedJump::new("clipboard-history", controller), scope: None, focus: RefCell::new(HashMap::new()), selects: RefCell::new(HashMap::new()) }
    }

    pub fn rehost(&mut self) {
        self.core.controller.retire();
        let fresh = self.core.controller.fresh();
        let controller = std::mem::replace(&mut self.core.controller, fresh);
        *self = Self::new(controller);
    }

    fn take_owned_keys(&mut self) -> std::collections::HashSet<u16> {
        self.core.controller.retire();
        *self.core.frame.borrow_mut() = None;
        std::mem::take(&mut self.core.controller.held_owned_vkeys)
    }

    pub fn register_select(&self, name: &str, receipt: EditReceipt) {
        self.selects.borrow_mut().insert(name.to_owned(), receipt);
    }

    pub fn begin(&mut self, scope: Scope) -> Option<Draft> {
        if self.scope != Some(scope) {
            self.core.controller.retire();
            self.core.frame = Default::default();
            self.focus.borrow_mut().clear();
            self.selects.borrow_mut().clear();
            self.scope = Some(scope);
        }
        if scope.blocked { None } else { self.core.begin() }
    }

    pub fn focus(&self, name: &str, app: &App) -> FocusHandle {
        self.focus.borrow_mut().entry(name.to_owned()).or_insert_with(|| app.focus_handle()).clone()
    }

    pub fn register(&self, name: &str, focus: FocusHandle) {
        self.focus.borrow_mut().insert(name.to_owned(), focus);
    }

    pub fn wrap<E: IntoElement>(&self, element: E, name: String, label: &str, kind: TargetKind, order: u64, draft: Option<Draft>, app: &App) -> AnyElement {
        self.core.wrap(element, name, label, kind, order, draft, app)
    }

    pub fn publish(&self, draft: Draft, cx: &mut Context<ClipboardHistory>, mount: utility_mount::MountReceipt, host: WindowId, scope: Scope) -> AnyElement {
        self.core.publish(draft, cx, move |view, frame, window, cx, changed| {
            if !mount.is_current() || !mount.matches(&view.receipt) || host != window.window_handle().window_id()
                || view.jump.scope != Some(scope) || Scope::new(view) != scope || !view.open
                || view.rehosting || view.admission.is_fenced() || !view.contains_focus(window, cx)
            { return; }
            let retired = view.jump.core.controller.reconcile_frame(Some(frame));
            if retired || (changed && view.jump.core.controller.is_active() && frame.matches_active_session) { cx.notify(); }
        })
    }
}

impl ClipboardHistory {
    pub(super) fn return_jump_keys(&mut self, cx: &mut Context<Self>) {
        let held = self.jump.take_owned_keys();
        if !held.is_empty() {
            let root = self.root.clone();
            cx.defer(move |app| {
                let _ = root.update(app, |root, _| root.search_jump_mode.held_owned_vkeys.extend(held));
            });
        }
    }
    pub(in crate::gpui_frontend) fn handle_clipboard_jump(&mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.current_event(&self.receipt, window) || !self.contains_focus(window, cx)
            || self.admission.is_fenced() || window.has_active_dialog(cx)
        { self.return_jump_keys(cx); return false; }
        if !self.jump.core.controller.should_process_key_down(receipt) { return false; }
        if self.jump.scope != Some(Scope::new(self)) {
            self.jump.core.controller.retire();
            *self.jump.core.frame.borrow_mut() = None;
            cx.notify();
            return super::super::scoped_jump::consume_owned_held(&mut self.jump.core.controller, receipt);
        }
        let slot = self.jump.core.frame.clone();
        let frame = slot.borrow();
        let retired = self.jump.core.controller.reconcile_frame(frame.as_ref());
        let generation = self.jump.core.generation;
        let outcome = self.jump.core.controller.process_key_down(receipt, frame.as_ref(), generation);
        let selected = outcome.selected_target.as_ref().and_then(|id| {
            if !frame.as_ref().is_some_and(|frame| frame.has_target(id)) { return None; }
            let SemanticTargetId::Named(name) = id.semantic() else { return None; };
            Some(name.clone())
        });
        drop(frame);
        if let Some(name) = selected {
            let selection = self.jump.selects.borrow().get(&name).cloned();
            if let Some(item) = selection {
                if self.select_jump_row(&item, cx) {
                    if let Some(focus) = self.jump.focus.borrow().get(&name).cloned() { focus.focus(window, cx); }
                }
            } else if let Some(focus) = self.jump.focus.borrow().get(&name).cloned() {
                focus.focus(window, cx);
            }
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }

    fn select_jump_row(&mut self, item: &EditReceipt, cx: &mut Context<Self>) -> bool {
        if self.edit.is_some() || self.decision.is_some() || self.busy || !self.valid(item) {
            return false;
        }
        self.selected = Some((item.generation, item.index));
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browse() -> Scope {
        Scope {
            generation: 12,
            version: Some(8),
            live_version: 8,
            instance: 3,
            selected: None,
            mode: Mode::Browse,
            blocked: false,
        }
    }

    #[::core::prelude::v1::test]
    fn clipboard_history_jump_scope_retires_on_source_and_modal_changes() {
        let original = browse();
        assert_ne!(original, Scope { live_version: 9, ..original });
        assert_ne!(original, Scope { generation: 13, ..original });
        assert_ne!(original, Scope { instance: 4, mode: Mode::Edit, ..original });
        assert_ne!(original, Scope { instance: 4, mode: Mode::Remove, ..original });
        assert_ne!(original, Scope { selected: Some((12, 1)), ..original });
        assert_ne!(original, Scope { blocked: true, ..original });
    }

    #[::core::prelude::v1::test]
    fn clipboard_history_jump_distinguishes_duplicate_occurrences_and_mounts() {
        let first = ClipboardJump::new(JumpModeController::new(true, Default::default(), Default::default()));
        let second = ClipboardJump::new(first.core.controller.fresh());
        let first_row = first.core.id("row-12-0-select");
        assert_ne!(first_row, first.core.id("row-12-1-select"));
        assert_ne!(first_row, first.core.id("row-12-0-edit"));
        assert_ne!(first_row, second.core.id("row-12-0-select"));
    }

    #[::core::prelude::v1::test]
    fn clipboard_history_jump_rehost_retains_owned_repeats() {
        let mut jump = ClipboardJump::new(JumpModeController::new(true, Default::default(), Default::default()));
        let generation = jump.core.generation;
        jump.core.controller.held_owned_vkeys.insert(0x41);
        jump.rehost();
        assert_ne!(generation, jump.core.generation);
        assert!(jump.core.controller.owns_key(0x41));
    }

    #[::core::prelude::v1::test]
    fn clipboard_history_shutdown_returns_owned_repeats_to_root() {
        let mut root = JumpModeController::new(true, Default::default(), Default::default());
        let mut jump = ClipboardJump::new(root.fresh());
        jump.core.controller.held_owned_vkeys.insert(0x41);
        root.held_owned_vkeys.extend(jump.take_owned_keys());
        assert!(!jump.core.controller.owns_key(0x41));
        assert!(root.owns_key(0x41));
        assert!(jump.take_owned_keys().is_empty());
    }

    #[::core::prelude::v1::test]
    fn clipboard_history_jump_selection_requires_exact_current_occurrence() {
        let rows = Arc::new(vec!["same".to_owned(), "same".to_owned()]);
        let item = EditReceipt { version: 8, generation: 12, index: 1, rows: rows.clone(), instance: 3 };
        assert!(item.belongs_to(3) && item.current(Some(8), 8, 12, &rows, false, false));
        assert_eq!((item.generation, item.index), (12, 1));
        assert!(!item.belongs_to(4));
        assert!(!item.current(Some(8), 9, 12, &rows, false, false));
        assert!(!item.current(Some(8), 8, 12, &Arc::new(rows.as_ref().clone()), false, false));
    }
}
