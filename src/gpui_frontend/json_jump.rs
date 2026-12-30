//! JSON scoped Jump adapter for exact mounted controls and visible tree rows.
use super::json_utility::JsonWorkspace;
use super::*;
use multi_launcher::json_transform::JsonTreeNodeId;
use multi_launcher::json_utility_session::TreeStamp;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetId, TargetKind};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy)]
pub(super) enum Role {
    Source,
    Search,
    Control(Control),
    Row(RowTarget),
}
impl Role {
    fn name(self) -> String {
        match self {
            Self::Source => "source".into(),
            Self::Search => "search".into(),
            Self::Control(control) => control.name().into(),
            Self::Row(row) => format!("{}-{}-{:?}", if row.toggle { "toggle" } else { "node" }, row.id.index(), row.stamp),
        }
    }
    fn metadata(self, scope: Scope) -> (&'static str, TargetKind, u64) {
        match self {
            Self::Source => ("JSON source", TargetKind::TextEntry, form_order(8)),
            Self::Search => ("Tree search query", TargetKind::TextEntry, form_order(8)),
            Self::Control(control) => control.metadata(scope),
            Self::Row(row) if row.toggle => ("Toggle JSON branch", TargetKind::Button, tree_order(row.order)),
            Self::Row(row) => ("JSON tree node", TargetKind::Action, tree_order(row.order)),
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct RowTarget {
    pub stamp: TreeStamp,
    pub id: JsonTreeNodeId,
    pub toggle: bool,
    pub order: u64,
}

// The stock form and tree counters both start at zero and advance through disabled
// controls. Resolve ties as the stock length-prefixed target namespaces do:
// navigation before host, actions before view tabs, and search before rows.
fn form_order(index: u64) -> u64 {
    index * 2 + u64::from(matches!(index, 0 | 6 | 7))
}
fn tree_order(index: u64) -> u64 {
    index * 2 + u64::from(!matches!(index, 0 | 6 | 7))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Host,
    Format,
    Minify,
    Copy,
    Paste,
    Clear,
    Text,
    Tree,
    ClearSearch,
    Keys,
    Values,
    Both,
    Previous,
    Next,
    Expand,
    Collapse,
    CopyValue,
    CopySubtree,
    CopyPointer,
}

impl Control {
    const ALL: [Self; 19] = [
        Self::Host, Self::Format, Self::Minify, Self::Copy,
        Self::Paste, Self::Clear, Self::Text, Self::Tree,
        Self::ClearSearch,
        Self::Keys,
        Self::Values,
        Self::Both,
        Self::Previous,
        Self::Next,
        Self::Expand,
        Self::Collapse,
        Self::CopyValue,
        Self::CopySubtree,
        Self::CopyPointer,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Format => "format",
            Self::Minify => "minify",
            Self::Copy => "copy-result",
            Self::Paste => "paste-clipboard",
            Self::Clear => "clear",
            Self::Text => "view-text",
            Self::Tree => "view-tree",
            Self::ClearSearch => "clear-search",
            Self::Keys => "keys",
            Self::Values => "values",
            Self::Both => "both",
            Self::Previous => "previous",
            Self::Next => "next",
            Self::Expand => "expand",
            Self::Collapse => "collapse",
            Self::CopyValue => "copy-value",
            Self::CopySubtree => "copy-subtree",
            Self::CopyPointer => "copy-pointer",
        }
    }

    fn metadata(self, scope: Scope) -> (&'static str, TargetKind, u64) {
        use TargetKind::{Button, Tab};
        match self {
            Self::Host => (if scope.popout { "Dock" } else { "Pop Out" }, Button, form_order(0)),
            Self::Format => ("Format JSON", Button, form_order(if scope.minify_first { 2 } else { 1 })),
            Self::Minify => ("Minify JSON", Button, form_order(if scope.minify_first { 1 } else { 2 })),
            Self::Copy => ("Copy Result", Button, form_order(3)),
            Self::Paste => ("Paste from Clipboard", Button, form_order(4)),
            Self::Clear => ("Clear JSON", Button, form_order(5)),
            Self::Text => ("Text view", Tab, form_order(6)),
            Self::Tree => ("Tree view", Tab, form_order(7)),
            Self::ClearSearch => ("Clear tree search", Button, form_order(9)),
            Self::Keys => ("Search keys", Tab, form_order(10)),
            Self::Values => ("Search values", Tab, form_order(11)),
            Self::Both => ("Search keys and values", Tab, form_order(12)),
            Self::Previous => ("Previous search match", Button, tree_order(0)),
            Self::Next => ("Next search match", Button, tree_order(1)),
            Self::Expand => ("Expand selected branch", Button, tree_order(2)),
            Self::Collapse => ("Collapse selected branch", Button, tree_order(3)),
            Self::CopyValue => ("Copy selected value", Button, tree_order(4)),
            Self::CopySubtree => ("Copy selected subtree", Button, tree_order(5)),
            Self::CopyPointer => ("Copy selected JSON pointer", Button, tree_order(6)),
        }
    }

    pub fn enabled(self, scope: Scope) -> bool {
        !scope.rehosting && match self {
            Self::Host => scope.can_rehost,
            Self::Format | Self::Minify => !scope.checking,
            Self::Copy => !scope.clipboard_active && !scope.checking,
            Self::Paste => !scope.clipboard_active,
            Self::Clear | Self::Text | Self::Tree => true,
            Self::ClearSearch | Self::Keys | Self::Values | Self::Both => scope.tree,
            Self::Previous | Self::Next => scope.tree && scope.stamp.is_some() && scope.matches_ready,
            Self::Expand | Self::Collapse => scope.tree && scope.stamp.is_some() && scope.selected,
            Self::CopyValue | Self::CopySubtree | Self::CopyPointer => {
                scope.tree && scope.stamp.is_some() && scope.selected
                    && !scope.clipboard_active && !scope.checking
            }
        }
    }

    fn focus_target(name: &str, scope: Scope) -> Option<Self> {
        Self::ALL.into_iter().find(|control| control.name() == name && control.enabled(scope))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    revision: u64,
    workspace_offset: u32,
    matches_ready: bool,
    selected: bool,
    minify_first: bool,
    popout: bool,
    can_rehost: bool,
    rehosting: bool,
    clipboard_active: bool,
    pub tree: bool,
    pub checking: bool,
    pub stamp: Option<TreeStamp>,
}
impl Scope {
    pub fn new(view: &JsonWorkspace) -> Self {
        Self {
            workspace_offset: view.workspace_scroll.offset().y.as_f32().to_bits(),
            matches_ready: view.tree_mode && {
                let (count, _, pending) = view.session.tree_search_status();
                count > 0 && !pending
            },
            selected: view.tree_mode && view.session.tree_details().is_some(),
            revision: view.epoch.load(Ordering::Acquire),
            minify_first: view.intent == multi_launcher::commands::JsonUtilityIntent::Minify,
            popout: view.popout,
            can_rehost: view.can_rehost(),
            rehosting: view.rehosting,
            clipboard_active: view.lane.active,
            tree: view.tree_mode,
            checking: view.checking.is_some(),
            stamp: view.tree_mode.then(|| view.session.tree_stamp()).flatten(),
        }
    }
}
fn scope_allows(captured: Scope, live: Scope) -> bool {
    captured == live
}
fn virtualized_row(scope: Scope, generation: u64, rendered: bool) -> bool {
    scope.tree && !scope.rehosting && !rendered
        && scope.stamp.is_some_and(|stamp| stamp.source_generation() == generation)
}
type RowMap = Rc<RefCell<HashMap<TargetId, (RowTarget, FocusHandle)>>>;
pub(super) struct JsonJump {
    maximum_targets: usize,
    core: super::scoped_jump::ScopedJump,
    rows: RowMap,
    row_focus: Rc<RefCell<HashMap<(u64, JsonTreeNodeId, bool), FocusHandle>>>,
    scope: Option<Scope>,
    rendered: Rc<RefCell<std::collections::HashSet<(u64, JsonTreeNodeId, bool)>>>,
    controls: [FocusHandle; Control::ALL.len()],
}
impl std::ops::Deref for JsonJump {
    type Target = super::scoped_jump::ScopedJump;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}
impl std::ops::DerefMut for JsonJump {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.core
    }
}
impl JsonJump {
    pub fn begin_range(&self) {
        // The virtual list can request a measurement row before its painted range.
        self.rendered.borrow_mut().clear();
    }

    pub fn departing_row(&self, scope: Scope, window: &Window) -> Option<FocusHandle> {
        let rendered = self.rendered.borrow();
        self.row_focus.borrow().iter().find_map(|(key, focus)| {
            (virtualized_row(scope, key.0, rendered.contains(key)) && focus.is_focused(window))
                .then(|| focus.clone())
        })
    }
    pub fn new(controller: JumpModeController, cx: &mut Context<JsonWorkspace>) -> Self {
        Self {
            core: super::scoped_jump::ScopedJump::new("json-utility", controller),
            maximum_targets: 0,
            rows: Rc::new(RefCell::new(HashMap::new())),
            row_focus: Rc::new(RefCell::new(HashMap::new())),
            scope: None,
            rendered: Rc::new(RefCell::new(std::collections::HashSet::new())),
            controls: Control::ALL.map(|_| cx.focus_handle()),
        }
    }
    pub fn control_focus(&self, control: Control) -> &FocusHandle {
        &self.controls[control as usize]
    }

    fn id(&self, role: Role) -> TargetId {
        self.core.id(role.name())
    }
    pub fn begin(
        &mut self,
        scope: Scope,
        window: &Window,
    ) -> Option<Rc<RefCell<JumpGeometryDraft>>> {
        // The tree grows into spare height. Count both edge rows and allow
        // a disclosure plus selection on every row, in addition to Search.
        let rows = (window.viewport_size().height.as_f32() / super::json_tree::TREE_ROW_HEIGHT).ceil() as usize + 1;
        self.maximum_targets = Control::ALL.len() + 1 + 2 * rows;
        let rendered = self.rendered.borrow();
        self.row_focus
            .borrow_mut()
            .retain(|key, focus| rendered.contains(key) || focus.is_focused(window));
        drop(rendered);
        self.rendered.borrow_mut().clear();
        if self.scope != Some(scope) {
            self.scope = Some(scope);
            self.controller.retire();
            *self.frame.borrow_mut() = None;
            self.rows.borrow_mut().clear();
            let source_generation = scope.stamp.map(|stamp| stamp.source_generation());
            self.row_focus
                .borrow_mut()
                .retain(|(generation, _, _), _| Some(*generation) == source_generation);
        }
        self.controller
            .enabled()
            .then(|| Rc::new(RefCell::new(JumpGeometryDraft::new(self.generation))))
    }
    pub fn wrap_control(
        &self,
        button: Button,
        control: Control,
        scope: Scope,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let enabled = control.enabled(scope);
        let button = self.core.reserve_button_hint(button, self.maximum_targets, control.metadata(scope).2, app);
        self.wrap(
            button.track_focus(self.control_focus(control)).tab_stop(enabled).disabled(!enabled),
            Role::Control(control),
            draft.filter(|_| enabled),
            app,
        )
    }

    pub fn wrap<E: IntoElement>(
        &self,
        element: E,
        role: Role,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let Some(scope) = self.scope else { return element.into_any_element() };
        let (label, kind, order) = role.metadata(scope);
        self.core
            .wrap(element, role.name(), label, kind, order, draft, app)
    }
    pub fn wrap_source_editor<E: IntoElement>(
        &self,
        element: E,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let role = Role::Source;
        let Some(scope) = self.scope else { return element.into_any_element() };
        let (label, kind, order) = role.metadata(scope);
        self.core
            .wrap_filling(element, role.name(), label, kind, order, draft, app)
    }
    pub fn wrap_row(
        &self,
        button: Button,
        row: RowTarget,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let button = self.core.reserve_button_hint(button, self.maximum_targets, u64::MAX, app);
        if draft.is_none() {
            return button.into_any_element();
        }
        let key = (row.stamp.source_generation(), row.id, row.toggle);
        self.rendered.borrow_mut().insert(key);
        let focus = self.row_focus.borrow_mut().entry(key)
            .or_insert_with(|| app.focus_handle()).clone();
        let role = Role::Row(row);
        self.rows.borrow_mut().insert(self.id(role), (row, focus.clone()));
        self.wrap(button.track_focus(&focus), role, draft, app)
    }
    pub fn publish_draft(
        &self,
        draft: Rc<RefCell<JumpGeometryDraft>>,
        cx: &mut Context<JsonWorkspace>,
        receipt: utility_mount::MountReceipt,
        host: WindowId,
        scope: Scope,
    ) -> AnyElement {
        self.core.publish(
            draft,
            cx,
            move |view, frame, window, cx, geometry_changed| {
                if !receipt.is_current()
                    || !receipt.matches(&view.mount_receipt())
                    || host != window.window_handle().window_id()
                    || view.mount.jump.scope != Some(scope)
                    || !scope_allows(scope, Scope::new(view))
                {
                    return;
                }
                view.mount
                    .jump
                    .rows
                    .borrow_mut()
                    .retain(|id, _| frame.has_target(id));
                let rendered = view.mount.jump.rendered.borrow();
                view.mount
                    .jump
                    .row_focus
                    .borrow_mut()
                    .retain(|key, focus| rendered.contains(key) || focus.is_focused(window));
                drop(rendered);
                if !view.open
                    || view.rehosting
                    || view.admission.is_fenced()
                    || !view.mount_receipt().is_current()
                    || !view.owns_focus(window, cx)
                {
                    if view.mount.jump.controller.retire() {
                        cx.notify();
                    }
                    return;
                }
                let retired = view.mount.jump.controller.reconcile_frame(Some(frame));
                if retired
                    || (geometry_changed
                        && view.mount.jump.controller.is_active()
                        && frame.matches_active_session)
                {
                    cx.notify();
                }
            },
        )
    }
}
impl JsonWorkspace {
    pub(super) fn retire_jump(&mut self, cx: &mut Context<Self>) {
        if self.mount.jump.controller.retire() {
            cx.notify();
        }
    }
    pub(super) fn handle_json_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.mount.jump.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.open
            || self.rehosting
            || self.admission.is_fenced()
            || !self.mount_receipt().is_current()
            || !self.owns_focus(window, cx)
            || window.has_active_dialog(cx)
        {
            self.mount.jump.controller.retire();
            return false;
        }
        if !self
            .mount
            .jump
            .scope
            .is_some_and(|captured| scope_allows(captured, Scope::new(self)))
        {
            if self.mount.jump.controller.retire() {
                cx.notify();
            }
            *self.mount.jump.frame.borrow_mut() = None;
            if self.mount.jump.controller.owns_key(receipt.virtual_key) {
                if receipt.held {
                    return true;
                }
                self.mount.jump.controller.release_fresh_key(receipt);
            }
            return false;
        }
        let frame_slot = self.mount.jump.frame.clone();
        let frame = frame_slot.borrow();
        let retired = self.mount.jump.controller.reconcile_frame(frame.as_ref());
        let generation = self.mount.jump.generation;
        let outcome =
            self.mount
                .jump
                .controller
                .process_key_down(receipt, frame.as_ref(), generation);
        if let Some(target) = outcome.selected_target {
            if frame
                .as_ref()
                .is_some_and(|frame| frame.has_target(&target))
            {
                match target.semantic() {
                    SemanticTargetId::Named(name) if name == "source" && !self.tree_mode => {
                        self.mount.input.focus_handle(cx).focus(window, cx)
                    }
                    SemanticTargetId::Named(name) if name == "search" && self.tree_mode => {
                        self.mount.tree_search.focus_handle(cx).focus(window, cx)
                    }
                    SemanticTargetId::Named(name) if !self.mount.jump.rows.borrow().contains_key(&target) => {
                        // A fresh activation goes through Kit's mounted button.
                        if let Some(control) = Control::focus_target(name, Scope::new(self)) {
                            self.mount.jump.control_focus(control).focus(window, cx);
                        }
                    }
                    _ if self.tree_mode => {
                        let row = self.mount.jump.rows.borrow().get(&target).cloned();
                        if let Some((row, focus)) = row {
                            if self.session.tree_stamp() == Some(row.stamp) {
                                if !row.toggle {
                                    super::json_tree::apply_row(self, row.stamp, row.id, false, cx);
                                }
                                focus.focus(window, cx);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::super::scoped_jump::target_id;
    use super::{Control, Role, Scope, scope_allows};

    const TEXT: Scope = Scope {
        revision: 3,
        workspace_offset: 0,
        matches_ready: false,
        selected: false,
        minify_first: false,
        popout: false,
        can_rehost: true,
        rehosting: false,
        clipboard_active: false,
        tree: false,
        checking: false,
        stamp: None,
    };

    #[test]
    fn toolbar_focus_targets_follow_intent_and_precede_the_current_editor() {
        use Control::*;
        for (minify_first, first, second) in [(false, Format, Minify), (true, Minify, Format)] {
            let scope = Scope { minify_first, ..TEXT };
            let mut controls = Control::ALL.into_iter().filter(|control| control.enabled(scope)).collect::<Vec<_>>();
            controls.sort_by_key(|control| control.metadata(scope).2);
            assert_eq!(controls, [Host, first, second, Copy, Paste, Clear, Text, Tree]);
            let mut ids = std::collections::HashSet::new();
            for (index, control) in controls.into_iter().enumerate() {
                let role = Role::Control(control);
                assert!(ids.insert(target_id("json-utility", 1, role.name())));
                assert_eq!(role.metadata(scope).2, super::form_order(index as u64));
                assert_eq!(Control::focus_target(&role.name(), scope), Some(control));
            }
            for role in [Role::Source, Role::Search] {
                assert!(ids.insert(target_id("json-utility", 1, role.name())));
                assert_eq!(role.metadata(scope).2, super::form_order(8));
                assert_eq!(Control::focus_target(&role.name(), scope), None);
            }
        }
        assert_eq!(Host.metadata(Scope { popout: true, ..TEXT }).0, "Dock");
    }

    #[test]
    fn toolbar_focus_rejects_stale_revisions_transfer_and_busy_clipboard() {
        use Control::*;
        let busy = Scope { clipboard_active: true, can_rehost: false, ..TEXT };
        let checking = Scope { checking: true, ..busy };
        let transfer = Scope { rehosting: true, ..TEXT };
        for stale in [
            busy,
            checking,
            transfer,
            Scope { revision: 4, ..TEXT },
            Scope { workspace_offset: (-32.0_f32).to_bits(), ..TEXT },
        ] {
            assert!(!scope_allows(TEXT, stale));
        }
        let eligible = |scope| Control::ALL.into_iter()
            .filter_map(|control| Control::focus_target(control.name(), scope))
            .collect::<Vec<_>>();
        assert_eq!(eligible(busy), [Format, Minify, Clear, Text, Tree]);
        assert_eq!(eligible(checking), [Clear, Text, Tree]);
        assert!(eligible(transfer).is_empty());
    }

    #[test]
    fn scope_changes_on_mode_and_availability() {
        let text = TEXT;
        let tree = Scope { tree: true, ..text };
        for control in [Control::Expand, Control::Collapse, Control::CopyValue, Control::CopySubtree, Control::CopyPointer] {
            assert!(!control.enabled(tree));
            assert_eq!(Control::focus_target(control.name(), tree), None);
        }
        let checking = Scope {
            checking: true,
            ..text
        };
        assert_ne!(text, tree);
        assert_ne!(text, checking);
    }
    #[::core::prelude::v1::test]
    fn tree_actions_require_current_selection_and_completed_search() {
        use Control::*;
        let editor = projected(r#"{"name":"Café"}"#);
        let stamp = editor.tree_stamp().expect("accepted projection");
        assert!(editor.tree_details().is_some());
        let tree = Scope { tree: true, stamp: Some(stamp), ..TEXT };
        let selected = Scope { selected: true, ..tree };
        for action in [Expand, Collapse, CopyValue, CopySubtree, CopyPointer] {
            assert!(!action.enabled(tree));
            assert_eq!(Control::focus_target(action.name(), tree), None);
            assert!(action.enabled(selected));
            assert_eq!(Control::focus_target(action.name(), selected), Some(action));
            assert!(!action.enabled(Scope { stamp: None, ..selected }));
        }
        for action in [CopyValue, CopySubtree, CopyPointer] {
            assert!(!action.enabled(Scope { clipboard_active: true, ..selected }));
            assert!(!action.enabled(Scope { checking: true, ..selected }));
        }
        for action in [Previous, Next] {
            assert!(!action.enabled(selected));
            assert!(action.enabled(Scope { matches_ready: true, ..selected }));
            assert!(!action.enabled(Scope { matches_ready: true, stamp: None, ..selected }));
        }
    }
    fn projected(source: &str) -> multi_launcher::json_utility_session::JsonEditorState {
        use multi_launcher::json_utility_session::JsonEditorState;
        use std::sync::{Arc, mpsc};
        use std::time::Duration;
        let mut editor = JsonEditorState::default();
        editor.set_source(source.into());
        let (sender, receiver) = mpsc::channel();
        let service = |editor: &mut JsonEditorState| {
            editor.service_projection(|| {
                let sender = sender.clone();
                Arc::new(move || {
                    let _ = sender.send(());
                })
            })
        };
        service(&mut editor);
        receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("projection worker notification");
        service(&mut editor);
        editor
    }

    #[test]
    fn tree_focus_interleaves_form_actions_and_visible_disclosures() {
        use super::RowTarget;
        use Control::*;
        let editor = projected(r#"{"alpha":["ax","ay"],"beta":"az"}"#);
        let stamp = editor.tree_stamp().expect("accepted projection");
        let scope = Scope { tree: true, selected: editor.tree_details().is_some(), stamp: Some(stamp), ..TEXT };
        let root = editor.tree_row(0).unwrap().id;
        let alpha = editor.tree_row(1).unwrap().id;
        let targets = |scope| {
            let mut roles = Control::ALL.into_iter()
                .filter(|control| control.enabled(scope))
                .map(Role::Control)
                .collect::<Vec<_>>();
            roles.push(Role::Search);
            for (order, id, toggle) in [(7, root, true), (8, root, false), (9, alpha, true), (10, alpha, false)] {
                roles.push(Role::Row(RowTarget { stamp, id, toggle, order }));
            }
            roles.sort_by_key(|role| role.metadata(scope).2);
            let ids = roles.iter().map(|role| role.name()).collect::<std::collections::HashSet<_>>();
            assert_eq!(ids.len(), roles.len());
            roles.into_iter().map(|role| role.metadata(scope).0).collect::<Vec<_>>()
        };
        assert_eq!(targets(scope), [
            "Pop Out", "Format JSON", "Minify JSON", "Expand selected branch",
            "Copy Result", "Collapse selected branch", "Paste from Clipboard",
            "Copy selected value", "Clear JSON", "Copy selected subtree",
            "Copy selected JSON pointer", "Text view", "Toggle JSON branch", "Tree view",
            "Tree search query", "JSON tree node", "Clear tree search", "Toggle JSON branch",
            "Search keys", "JSON tree node", "Search values", "Search keys and values",
        ]);
        let ready = Scope { matches_ready: true, ..scope };
        assert!(!scope_allows(scope, ready));
        let active = targets(ready);
        assert_eq!(&active[..4], &["Previous search match", "Pop Out", "Format JSON", "Next search match"]);
        assert_eq!(active[18], "Clear tree search");
        assert_eq!(active[22], "Search values");
        let busy = Scope { clipboard_active: true, can_rehost: false, ..scope };
        for control in [CopyValue, CopySubtree, CopyPointer] {
            assert_eq!(Control::focus_target(control.name(), busy), None);
        }
    }

    #[test]
    fn real_tree_selection_and_source_change_revoke_captured_scope() {
        let mut editor = projected(r#"{"name":"Café"}"#);
        let first = editor.tree_stamp().expect("accepted projection");
        let captured = Scope {
            tree: true,
            checking: false,
            stamp: Some(first),
            ..TEXT
        };
        let id = editor.tree_row(1).expect("visible node").id;
        let generation = first.source_generation();
        assert!(super::virtualized_row(captured, generation, false));
        assert!(!super::virtualized_row(captured, generation, true));
        assert!(!super::virtualized_row(captured, generation.wrapping_add(1), false));
        assert!(!super::virtualized_row(Scope { rehosting: true, ..captured }, generation, false));
        assert!(!super::virtualized_row(TEXT, generation, false));
        assert!(editor.tree_select(first, id));
        let next = Scope {
            stamp: editor.tree_stamp(),
            ..captured
        };
        assert!(!scope_allows(captured, next));
        assert!(!editor.tree_select(first, id));
        editor.set_source("[]".into());
        assert!(!scope_allows(
            next,
            Scope {
                stamp: editor.tree_stamp(),
                ..next
            }
        ));
    }
    #[test]
    fn json_control_targets_are_distinct_and_mount_scoped() {
        assert_eq!(
            target_id("json-utility", 1, Role::Source.name()),
            target_id("json-utility", 1, Role::Source.name())
        );
        assert_ne!(
            target_id("json-utility", 1, Role::Source.name()),
            target_id("json-utility", 2, Role::Source.name())
        );
        assert_ne!(
            target_id("json-utility", 1, Role::Source.name()),
            target_id("json-utility", 1, Role::Search.name())
        );
        assert_ne!(
            target_id("json-utility", 1, Role::Search.name()),
            target_id("json-utility", 1, Role::Control(Control::Format).name())
        );
    }
}
