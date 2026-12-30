//! XML-specific scope and focus-only targets over the shared Jump transport.
use super::xml_utility::XmlWorkspace;
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use multi_launcher::xml_toolkit_engine::XmlNodeId;
use multi_launcher::xml_toolkit_session::{XmlNodeSelection, XmlSourceRevision};
use std::{cell::RefCell, rc::Rc};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Scope {
    xpath_generation: u64,
    xpath_selection: Option<usize>,
    xpath_expanded: bool,
    xpath_results: (bool, bool),
    schema_revision: Option<multi_launcher::xml_toolkit_session::XmlSchemaRevision>,
    revisions: (u64, u64),
    workspace_offset: u32,
    tree: bool,
    tree_epoch: u64,
    revision: Option<XmlSourceRevision>,
    selection: Option<XmlNodeSelection>,
    validation: bool,
    popout: bool,
    host: bool,
    close: bool,
    ready: bool,
    output_bytes: Option<usize>,
    source: bool,
    xpath: bool,
    run: bool,
    save: bool,
    blocked: bool,
}
impl Scope {
    pub fn current_form(self, view: &XmlWorkspace) -> bool {
        !self.blocked && (self.xpath || self.validation) && self == Self::new(view)
    }
    // Busy or clipped controls still own their Kit focus while mounted.
    fn retain_tree_focus(self, rendered: &mut bool) -> bool {
        self.tree && std::mem::take(rendered)
    }

    pub fn accepts_tree(self, epoch: u64) -> bool {
        self.tree && !self.blocked && self.tree_epoch == epoch
    }
    pub fn new(view: &XmlWorkspace) -> Self {
        let snapshot = view.current_snapshot();
        let blocked = !view.open
            || view.rehosting
            || view.admission.is_fenced()
            || view.save_review_pending()
            || view.file_effect_pending()
            || view.clipboard_pending
            || view.tree_copy_pending();
        let run = view.xpath.namespace_error().is_none()
            && snapshot.as_ref().is_some_and(|s| {
                matches!(
                    s.tree,
                    multi_launcher::xml_toolkit_session::XmlTreeStatus::Ready(_)
                ) && s.parse == multi_launcher::xml_toolkit_session::XmlParseStatus::Ready
            });
        Self {
            xpath_generation: view.xpath.generation(),
            xpath_selection: view.xpath.selected_result(),
            xpath_expanded: view.xpath_namespaces_open,
            xpath_results: snapshot.as_ref().filter(|_| view.xpath_tab).map_or(
                (false, false),
                |s| {
                    use multi_launcher::xml_xpath_model::VisibleXPathStatus;
                    match view.xpath.visible_status(s) {
                        VisibleXPathStatus::Nodes(nodes) => (!nodes.is_empty(), false),
                        VisibleXPathStatus::ScalarText(_) => (false, true),
                        _ => (false, false),
                    }
                },
            ),
            schema_revision: snapshot.as_ref().map(|s| s.schema.revision),
            revisions: view.jump_revisions(),
            workspace_offset: view.workspace_scroll.offset().y.as_f32().to_bits(),
            tree: view.tree_tab,
            tree_epoch: if view.tree_tab {
                view.tree_jump_epoch()
            } else {
                0
            },
            revision: snapshot.as_ref().and_then(|s| s.revision),
            selection: view.tree_tab.then(|| view.tree.selected()).flatten(),
            validation: view.schema_tab,
            popout: view.popout,
            host: view.can_offer_rehost(),
            close: !view.native_close_blocked(),
            ready: snapshot.as_ref().is_some_and(|s| {
                s.parse == multi_launcher::xml_toolkit_session::XmlParseStatus::Ready
            }),
            output_bytes: snapshot
                .as_deref()
                .and_then(multi_launcher::xml_source::current_output)
                .map(|output| output.text.len()),
            source: !view.output_tab && !view.tree_tab && !view.xpath_tab && !view.schema_tab,
            xpath: view.xpath_tab,
            run,
            save: !blocked && snapshot.is_some(),
            blocked,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Host,
    Open,
    Paste,
    CopySource,
    Clear,
    CopyOutput,
    Format,
    Minify,
    Apply,
    Save,
    SaveOutput,
    Close,
    SourceTab,
    TreeTab,
    XPathTab,
    ValidationTab,
    OutputTab,
    Source,
    Expression,
    Run,
}
impl Role {
    const ALL: [Self; 20] = [
        Self::Host,
        Self::Open,
        Self::Paste,
        Self::CopySource,
        Self::Clear,
        Self::CopyOutput,
        Self::Format,
        Self::Minify,
        Self::Apply,
        Self::Save,
        Self::SaveOutput,
        Self::Close,
        Self::SourceTab,
        Self::TreeTab,
        Self::XPathTab,
        Self::ValidationTab,
        Self::OutputTab,
        Self::Source,
        Self::Expression,
        Self::Run,
    ];
    fn spec(self) -> (&'static str, &'static str, TargetKind, u64) {
        let (name, label, kind) = match self {
            Self::Host => ("host", "Pop Out", TargetKind::Button),
            Self::Open => ("open", "Open XML…", TargetKind::Button),
            Self::Paste => ("paste", "Paste Clipboard", TargetKind::Button),
            Self::CopySource => ("copy-source", "Copy Source", TargetKind::Button),
            Self::Clear => ("clear", "Clear Source", TargetKind::Button),
            Self::CopyOutput => ("copy-output", "Copy Output", TargetKind::Button),
            Self::Format => ("format", "Format", TargetKind::Button),
            Self::Minify => ("minify", "Minify", TargetKind::Button),
            Self::Apply => ("apply", "Apply Output to Source", TargetKind::Button),
            Self::Save => ("save", "Save Source As…", TargetKind::Button),
            Self::SaveOutput => ("save-output", "Save Output As…", TargetKind::Button),
            Self::Close => ("close", "Close", TargetKind::Button),
            Self::SourceTab => ("source-tab", "Source", TargetKind::Tab),
            Self::TreeTab => ("tree-tab", "Tree", TargetKind::Tab),
            Self::XPathTab => ("xpath-tab", "XPath", TargetKind::Tab),
            Self::ValidationTab => ("validation-tab", "Validation", TargetKind::Tab),
            Self::OutputTab => ("output-tab", "Output", TargetKind::Tab),
            Self::Source => ("source", "XML source", TargetKind::TextEntry),
            Self::Expression => ("expression", "XPath expression", TargetKind::TextEntry),
            Self::Run => ("run", "Run XPath", TargetKind::Button),
        };
        (name, label, kind, self as u64)
    }
    fn focus_target(name: &str, scope: Scope) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|role| role.spec().0 == name && role.allowed(scope))
    }
    pub fn allowed(self, scope: Scope) -> bool {
        !scope.blocked
            && match self {
                Self::Host => scope.host,
                Self::Close => scope.close,
                Self::Source => scope.source,
                Self::Expression => scope.xpath,
                Self::Run => scope.xpath && scope.run,
                Self::Save | Self::Open => scope.save,
                Self::Format | Self::Minify => scope.ready,
                Self::CopyOutput | Self::SaveOutput => scope.output_bytes.is_some(),
                Self::Apply => scope.output_bytes.is_some_and(|bytes| {
                    bytes <= multi_launcher::xml_toolkit_engine::MAX_XML_INPUT_BYTES
                }),
                Self::Paste
                | Self::CopySource
                | Self::Clear
                | Self::SourceTab
                | Self::TreeTab
                | Self::XPathTab
                | Self::ValidationTab
                | Self::OutputTab => true,
            }
    }
}
#[derive(Clone, Copy)]
pub(super) enum TreeControl {
    Toggle(usize),
    Select(usize),
    CopyText,
    CopyXml,
    CopyValue,
}
impl TreeControl {
    fn virtualized(self, range: &std::ops::Range<usize>) -> bool {
        match self {
            Self::Select(index) | Self::Toggle(index) => !range.contains(&index),
            _ => false,
        }
    }
    fn spec(self) -> (&'static str, &'static str, TargetKind, u64) {
        let row = |index: usize| Role::ALL.len() as u64 + 2 * index as u64;
        match self {
            Self::Toggle(index) => (
                "toggle",
                "Expand or collapse XML node",
                TargetKind::Button,
                row(index),
            ),
            Self::Select(index) => (
                "select",
                "XML tree node",
                TargetKind::Action,
                row(index) + 1,
            ),
            Self::CopyText => (
                "copy-text",
                "Copy XML text",
                TargetKind::Button,
                u64::MAX - 2,
            ),
            Self::CopyXml => (
                "copy-xml",
                "Copy XML fragment",
                TargetKind::Button,
                u64::MAX - 1,
            ),
            Self::CopyValue => ("copy-value", "Copy XML value", TargetKind::Button, u64::MAX),
        }
    }
}
struct TreeTarget {
    focus: FocusHandle,
    node: XmlNodeId,
    control: TreeControl,
    rendered: bool,
}
// Include partial rows at both ends, two targets per tree row and two detail buttons.
fn tree_target_capacity(height: f32) -> usize {
    let rows = (height / super::xml_tree::ROW_HEIGHT).ceil() as usize + 1;
    Role::Source as usize + 2 * rows + 2
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn tree_jump_reserves_both_partial_edges_after_resize() {
    let fixed = Role::Source as usize + 2;
    assert_eq!(tree_target_capacity(32.), fixed + 4);
    assert_eq!(tree_target_capacity(252.), fixed + 18);
    assert_eq!(tree_target_capacity(652.), fixed + 44);
}

const AFTER_BINDINGS: u64 = 20 + 3 * multi_launcher::xml_xpath_model::MAX_NAMESPACE_ROWS as u64;
// A 280px XPath viewport can intersect ten 32px rows, followed by Reveal and two copy actions.
const MAX_FORM_TARGETS: usize = AFTER_BINDINGS as usize + 5 + 10 + 3;

#[derive(Clone, Copy)]
pub(super) enum FormControl {
    Result(Option<XmlSourceRevision>, u64, usize, XmlNodeId),
    Reveal(u64, usize, XmlNodeId),
    CopyNode(
        u64,
        XmlNodeId,
        multi_launcher::xml_toolkit_engine::XmlNodeDetailKind,
    ),
    Prefix(u64, usize),
    Uri(u64, usize),
    Remove(u64, usize),
    Add,
    Toggle,
    Previous,
    Next,
    Scalar,
    Choose,
    Clear,
    Validate,
}
impl FormControl {
    fn spec(self) -> (String, &'static str, TargetKind, u64) {
        use TargetKind::{Button, TextEntry};
        match self {
            Self::Result(revision, generation, index, node) => (
                format!("xpath-result-{revision:?}-{generation}-{index}-{node:?}"),
                "XPath result",
                TargetKind::Action,
                AFTER_BINDINGS + 5 + index as u64,
            ),
            Self::Reveal(generation, index, node) => (
                format!("xpath-reveal-{generation}-{index}-{node:?}"),
                "Reveal in Tree",
                Button,
                u64::MAX - 2,
            ),
            Self::CopyNode(generation, node, detail) => {
                use multi_launcher::xml_toolkit_engine::XmlNodeDetailKind::*;
                let (label, order) = match detail {
                    ElementText => ("Copy text content", u64::MAX - 1),
                    XmlFragment => ("Copy XML fragment", u64::MAX),
                    AttributeValue => ("Copy attribute value", u64::MAX),
                    _ => ("Copy node value", u64::MAX),
                };
                (
                    format!("xpath-copy-{generation}-{node:?}-{detail:?}"),
                    label,
                    Button,
                    order,
                )
            }
            Self::Prefix(id, index) => (
                format!("prefix-{id}"),
                "Namespace prefix",
                TextEntry,
                20 + 3 * index as u64,
            ),
            Self::Uri(id, index) => (
                format!("uri-{id}"),
                "Namespace URI",
                TextEntry,
                21 + 3 * index as u64,
            ),
            Self::Remove(id, index) => (
                format!("remove-{id}"),
                "Remove namespace mapping",
                Button,
                22 + 3 * index as u64,
            ),
            Self::Add => (
                "add-mapping".into(),
                "Add namespace mapping",
                Button,
                AFTER_BINDINGS,
            ),
            Self::Toggle => (
                "namespace-toggle".into(),
                "XPath namespace mappings",
                Button,
                AFTER_BINDINGS + 1,
            ),
            Self::Previous => ("previous".into(), "Previous", Button, AFTER_BINDINGS + 3),
            Self::Next => ("next".into(), "Next", Button, AFTER_BINDINGS + 4),
            Self::Scalar => (
                "copy-scalar".into(),
                "Copy scalar text",
                Button,
                AFTER_BINDINGS + 3,
            ),
            Self::Choose => (
                "choose-schema".into(),
                "Choose local XML schema",
                Button,
                20,
            ),
            Self::Clear => (
                "clear-schema".into(),
                "Clear selected XML schema",
                Button,
                21,
            ),
            Self::Validate => ("validate".into(), "Validate against XSD", Button, 22),
        }
    }
}

struct FormTarget {
    control: FormControl,
    focus: FocusHandle,
    rendered: bool,
    enabled: bool,
}

pub(super) struct XmlJump {
    tree_capacity: usize,
    pub result_range: RefCell<std::ops::Range<usize>>,
    forms: RefCell<std::collections::HashMap<String, FormTarget>>,
    pub tree_range: RefCell<std::ops::Range<usize>>,
    tree_targets: RefCell<std::collections::HashMap<String, TreeTarget>>,
    pub core: super::scoped_jump::ScopedJump,
    scope: Option<Scope>,
    buttons: [FocusHandle; Role::ALL.len()],
    pub run_focus: FocusHandle,
}
impl XmlJump {
    pub fn departing_result(&self, window: &Window) -> Option<FocusHandle> {
        let range = self.result_range.borrow();
        self.forms.borrow().values().find_map(|target| {
            let FormControl::Result(_, _, index, _) = target.control else {
                return None;
            };
            (!range.contains(&index) && target.focus.is_focused(window))
                .then(|| target.focus.clone())
        })
    }
    pub fn departing_row(
        &self,
        range: &std::ops::Range<usize>,
        window: &Window,
    ) -> Option<FocusHandle> {
        self.tree_targets
            .borrow()
            .values()
            .find(|target| target.control.virtualized(range) && target.focus.is_focused(window))
            .map(|target| target.focus.clone())
    }

    pub fn new(controller: JumpModeController, cx: &mut Context<XmlWorkspace>) -> Self {
        Self {
            tree_capacity: tree_target_capacity(0.),
            core: super::scoped_jump::ScopedJump::new("xml-toolkit", controller),
            forms: RefCell::default(),
            result_range: RefCell::new(0..0),
            tree_range: RefCell::new(0..0),
            tree_targets: RefCell::default(),
            scope: None,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            run_focus: cx.focus_handle(),
        }
    }
    pub fn button_focus(&self, role: Role) -> &FocusHandle {
        &self.buttons[role as usize]
    }
    pub fn begin(&mut self, scope: Scope, tree_height: f32) -> Option<Rc<RefCell<JumpGeometryDraft>>> {
        self.tree_capacity = tree_target_capacity(tree_height);
        self.forms
            .get_mut()
            .retain(|_, target| std::mem::take(&mut target.rendered));
        // Keep only the last virtualized range between paints.
        self.tree_targets
            .get_mut()
            .retain(|_, target| scope.retain_tree_focus(&mut target.rendered));
        if self.scope != Some(scope) {
            self.scope = Some(scope);
            self.core.controller.retire();
            *self.core.frame.borrow_mut() = None;
        }
        if scope.blocked {
            None
        } else {
            self.core.begin()
        }
    }
    pub fn form_button(
        &self,
        button: Button,
        control: FormControl,
        enabled: bool,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let (name, label, kind, order) = control.spec();
        let mut forms = self.forms.borrow_mut();
        let target = forms.entry(name.clone()).or_insert_with(|| FormTarget {
            control,
            focus: app.focus_handle(),
            rendered: true,
            enabled,
        });
        target.rendered = true;
        target.enabled = enabled;
        let button = self
            .core
            .reserve_button_hint(button, MAX_FORM_TARGETS, order, app);
        self.core.wrap(
            button.track_focus(&target.focus),
            name,
            label,
            kind,
            order,
            draft.filter(|_| enabled),
            app,
        )
    }
    pub fn form_input(
        &self,
        input: Input,
        focus: FocusHandle,
        control: FormControl,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let (name, label, kind, order) = control.spec();
        self.forms.borrow_mut().insert(
            name.clone(),
            FormTarget {
                control,
                focus,
                rendered: true,
                enabled: true,
            },
        );
        self.core.wrap(input, name, label, kind, order, draft, app)
    }
    pub fn form_focus(&self, control: FormControl) -> Option<FocusHandle> {
        self.forms
            .borrow()
            .get(&control.spec().0)
            .map(|target| target.focus.clone())
    }
    pub fn wrap_tree(
        &self,
        button: Button,
        node: XmlNodeId,
        control: TreeControl,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let (id, label, kind, order) = control.spec();
        let button = self
            .core
            .reserve_button_hint(button, self.tree_capacity, order, app);
        let Some(scope) = self.scope.filter(|scope| scope.tree) else {
            return button.into_any_element();
        };
        let name = format!("tree-{:?}-{node:?}-{id}", scope.revision);
        let mut targets = self.tree_targets.borrow_mut();
        let target = targets.entry(name.clone()).or_insert_with(|| TreeTarget {
            focus: app.focus_handle(),
            node,
            control,
            rendered: true,
        });
        target.control = control;
        target.rendered = true;
        self.core.wrap(
            button.track_focus(&target.focus),
            name,
            label,
            kind,
            order,
            draft.filter(|_| !scope.blocked),
            app,
        )
    }
    pub fn wrap_button(
        &self,
        button: Button,
        role: Role,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let button = if role == Role::Run {
            self.core
                .reserve_button_hint(button, MAX_FORM_TARGETS, AFTER_BINDINGS + 2, app)
        } else {
            self.core
                .reserve_button_hint(button, self.tree_capacity, role.spec().3, app)
        };
        self.wrap(button, role, draft, app)
    }

    pub fn wrap<E: IntoElement>(
        &self,
        element: E,
        role: Role,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let (name, label, kind, order) = role.spec();
        let order = if role == Role::Run {
            AFTER_BINDINGS + 2
        } else {
            order
        };
        let label = if role == Role::Host && self.scope.is_some_and(|scope| scope.popout) {
            "Dock"
        } else {
            label
        };
        self.core.wrap(
            element,
            name.into(),
            label,
            kind,
            order,
            draft.filter(|_| self.scope.is_some_and(|scope| role.allowed(scope))),
            app,
        )
    }
    pub fn wrap_source_editor<E: IntoElement>(
        &self,
        element: E,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let role = Role::Source;
        let (name, label, kind, order) = role.spec();
        self.core.wrap_filling(
            element,
            name.into(),
            label,
            kind,
            order,
            draft.filter(|_| self.scope.is_some_and(|scope| role.allowed(scope))),
            app,
        )
    }
    pub fn publish(
        &self,
        draft: Rc<RefCell<JumpGeometryDraft>>,
        receipt: utility_mount::MountReceipt,
        host: WindowId,
        scope: Scope,
        cx: &mut Context<XmlWorkspace>,
    ) -> AnyElement {
        self.core
            .publish(draft, cx, move |view, frame, window, cx, changed| {
                if !receipt.is_current()
                    || !receipt.matches(&view.mount)
                    || host != window.window_handle().window_id()
                    || view.host.jump.scope != Some(scope)
                    || Scope::new(view) != scope
                {
                    return;
                }
                if !view.owns_focus(window, cx) || !window.is_window_active() {
                    view.retire_jump(cx);
                    return;
                }
                let retired = view.host.jump.core.controller.reconcile_frame(Some(frame));
                if retired
                    || (changed
                        && view.host.jump.core.controller.is_active()
                        && frame.matches_active_session)
                {
                    cx.notify();
                }
            })
    }
}
impl XmlWorkspace {
    pub(super) fn retire_jump(&mut self, cx: &mut Context<Self>) {
        let parent = self.host.jump.core.controller.retire();
        let child = self.retire_review_jump();
        if parent || child {
            cx.notify();
        }
    }
    pub(super) fn handle_xml_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .host
            .jump
            .core
            .controller
            .should_process_key_down(receipt)
        {
            return false;
        }
        if !self.mount.is_current()
            || !self.owns_focus(window, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            self.retire_jump(cx);
            return false;
        }
        let live = Scope::new(self);
        if self.host.jump.scope != Some(live) || live.blocked {
            self.retire_jump(cx);
            *self.host.jump.core.frame.borrow_mut() = None;
            if self.host.jump.core.controller.owns_key(receipt.virtual_key) {
                if receipt.held {
                    return true;
                }
                self.host.jump.core.controller.release_fresh_key(receipt);
            }
            return false;
        }
        let slot = self.host.jump.core.frame.clone();
        let frame = slot.borrow();
        let retired = self
            .host
            .jump
            .core
            .controller
            .reconcile_frame(frame.as_ref());
        let generation = self.host.jump.core.generation;
        let outcome =
            self.host
                .jump
                .core
                .controller
                .process_key_down(receipt, frame.as_ref(), generation);
        if let Some(target) = outcome
            .selected_target
            .filter(|target| frame.as_ref().is_some_and(|frame| frame.has_target(target)))
        {
            if let SemanticTargetId::Named(name) = target.semantic() {
                if let Some(role) = Role::focus_target(name, live) {
                    match role {
                        Role::Source => self.host.input.focus_handle(cx).focus(window, cx),

                        Role::Expression => self
                            .host
                            .xpath_expression
                            .focus_handle(cx)
                            .focus(window, cx),
                        Role::Run => self.host.jump.run_focus.focus(window, cx),
                        _ => self.jump_button_focus(role).focus(window, cx),
                    }
                } else if live.xpath || live.validation {
                    let focus = self
                        .host
                        .jump
                        .forms
                        .borrow()
                        .get(name)
                        .filter(|target| target.rendered && target.enabled)
                        .map(|target| (target.control, target.focus.clone()));
                    if let Some((control, focus)) = focus {
                        let current = match control {
                            FormControl::Result(revision, generation, index, node) => {
                                let visible = self.host.jump.result_range.borrow().contains(&index);
                                visible
                                    && revision == live.revision
                                    && self.xpath_focus_result(index, node, generation, cx)
                            }
                            FormControl::Reveal(generation, index, node) => {
                                super::xml_xpath::reveal_target_current(self, generation, index, node)
                            }
                            _ => true,
                        };
                        if current {
                            focus.focus(window, cx);
                        }
                    }
                } else if live.tree && self.tree_live() {
                    let target = self
                        .host
                        .jump
                        .tree_targets
                        .borrow()
                        .get(name)
                        .filter(|target| target.rendered)
                        .map(|target| (target.control, target.node, target.focus.clone()));
                    if let (Some((control, node, focus)), Some(revision)) = (target, live.revision)
                    {
                        let current = match control {
                            TreeControl::Toggle(index) | TreeControl::Select(index) => self
                                .tree
                                .row(index)
                                .is_some_and(|(_, id, _)| id == Some(node)),
                            _ => live
                                .selection
                                .is_some_and(|s| s.node == node && s.revision == revision),
                        };
                        if current {
                            if matches!(control, TreeControl::Select(_)) {
                                self.tree_select(node, revision, cx);
                            }
                            focus.focus(window, cx);
                        }
                    }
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
    use super::{Role, Scope};
    #[test]
    fn form_jump_namespace_identity_survives_reorder_and_precedes_run() {
        use super::{AFTER_BINDINGS, FormControl::*};
        let last = multi_launcher::xml_xpath_model::MAX_NAMESPACE_ROWS - 1;
        let rows = [
            Prefix(42, 0),
            Uri(42, 0),
            Remove(42, 0),
            Prefix(7, last),
            Uri(7, last),
            Remove(7, last),
            Add,
            Toggle,
        ];
        assert!(Role::Expression.spec().3 < rows[0].spec().3);
        assert!(
            rows.windows(2)
                .all(|pair| pair[0].spec().3 < pair[1].spec().3)
        );
        assert_eq!(Prefix(42, 0).spec().0, Prefix(42, 1).spec().0);
        assert_ne!(Remove(42, 0).spec().0, Remove(7, 0).spec().0);
        assert_ne!(Prefix(42, 0).spec().0, Uri(42, 0).spec().0);
        let run = AFTER_BINDINGS + 2;
        assert!(Toggle.spec().3 < run && run < Previous.spec().3);
        assert!(Previous.spec().3 < Next.spec().3 && run < Scalar.spec().3);
        assert!(Choose.spec().3 < Clear.spec().3 && Clear.spec().3 < Validate.spec().3);
    }

    #[test]
    fn form_jump_invalidates_query_results_expansion_and_navigation() {
        let live = Scope {
            xpath: true,
            xpath_generation: 5,
            ..Scope::default()
        };
        for changed in [
            Scope {
                xpath_generation: 6,
                ..live
            },
            Scope {
                workspace_offset: (-32.0_f32).to_bits(),
                ..live
            },
            Scope {
                xpath_expanded: true,
                ..live
            },
            Scope {
                xpath_selection: Some(0),
                ..live
            },
            Scope {
                xpath_results: (true, false),
                ..live
            },
            Scope {
                xpath_results: (false, true),
                ..live
            },
            Scope {
                xpath: false,
                validation: true,
                ..live
            },
            Scope {
                blocked: true,
                ..live
            },
        ] {
            assert_ne!(live, changed);
        }
    }
    #[test]
    fn tree_jump_virtualization_only_rehomes_rows_outside_final_range() {
        use super::TreeControl::*;
        let visible = 23..30;
        assert!(Toggle(1).virtualized(&visible));
        assert!(Select(22).virtualized(&visible));
        assert!(!Select(23).virtualized(&visible));
        assert!(!Toggle(29).virtualized(&visible));
        assert!(Select(30).virtualized(&visible));
        assert!(!CopyValue.virtualized(&visible));
    }
    #[test]
    fn tree_jump_keeps_mounted_focus_without_granting_busy_activation() {
        let live = Scope {
            tree: true,
            ..Scope::default()
        };
        let busy = Scope {
            blocked: true,
            ..live
        };
        let mut rendered = true;
        assert!(busy.retain_tree_focus(&mut rendered));
        assert!(!busy.accepts_tree(0));
        rendered = true;
        assert!(live.retain_tree_focus(&mut rendered));
        assert!(!live.retain_tree_focus(&mut rendered));
        rendered = true;
        assert!(!Scope::default().retain_tree_focus(&mut rendered));
    }
    #[test]
    fn tree_jump_orders_visible_disclosures_and_selections_before_detail_buttons() {
        use super::TreeControl::*;
        let scope = Scope {
            tree: true,
            ready: true,
            save: true,
            close: true,
            host: true,
            ..Scope::default()
        };
        let primary: Vec<_> = Role::ALL
            .into_iter()
            .filter(|role| role.allowed(scope))
            .collect();
        assert_eq!(primary.len(), 14);
        assert!(primary.last().unwrap().spec().3 < Toggle(0).spec().3);
        let controls = [
            Toggle(0),
            Select(0),
            Toggle(1),
            Select(1),
            Select(100),
            CopyText,
            CopyXml,
        ];
        assert!(
            controls
                .windows(2)
                .all(|pair| pair[0].spec().3 < pair[1].spec().3)
        );
        assert!(Select(100).spec().3 < CopyValue.spec().3);
        for control in controls {
            assert_eq!(
                control.spec().2 == super::TargetKind::Action,
                matches!(control, Select(_))
            );
        }
    }

    #[test]
    fn tree_jump_rejects_detached_tab_pending_effect_and_changed_traversal() {
        let live = Scope {
            tree: true,
            tree_epoch: 7,
            ..Scope::default()
        };
        assert!(live.accepts_tree(7));
        assert!(!live.accepts_tree(6));
        assert!(
            !Scope {
                tree: false,
                ..live
            }
            .accepts_tree(7)
        );
        assert!(
            !Scope {
                blocked: true,
                ..live
            }
            .accepts_tree(7)
        );
        assert_ne!(
            live,
            Scope {
                revisions: (1, 0),
                ..live
            }
        );
    }
    use multi_launcher::xml_toolkit_engine::MAX_XML_INPUT_BYTES;

    #[test]
    fn primary_targets_resolve_only_focus_in_stock_order() {
        let source = Scope {
            source: true,
            ready: true,
            host: true,
            close: true,
            save: true,
            output_bytes: Some(MAX_XML_INPUT_BYTES),
            ..Scope::default()
        };
        let mut ids = std::collections::HashSet::new();
        let mut labels = Vec::new();
        for (index, role) in Role::ALL.into_iter().enumerate() {
            let (id, label, kind, order) = role.spec();
            assert!(ids.insert(id));
            assert_eq!(order, index as u64);
            if (12..=16).contains(&index) {
                assert_eq!(kind, super::TargetKind::Tab);
            }
            if let Some(target) = Role::focus_target(id, source) {
                assert!(target == role);
                labels.push(label);
            }
        }
        assert_eq!(
            labels,
            [
                "Pop Out",
                "Open XML…",
                "Paste Clipboard",
                "Copy Source",
                "Clear Source",
                "Copy Output",
                "Format",
                "Minify",
                "Apply Output to Source",
                "Save Source As…",
                "Save Output As…",
                "Close",
                "Source",
                "Tree",
                "XPath",
                "Validation",
                "Output",
                "XML source",
            ]
        );
        let xpath = Scope {
            source: false,
            xpath: true,
            run: true,
            ..source
        };
        assert!(!Role::Source.allowed(xpath));
        assert!(Role::Expression.allowed(xpath) && Role::Run.allowed(xpath));
        assert!(Role::focus_target("unmounted", source).is_none());
    }

    #[test]
    fn primary_targets_require_current_parse_output_and_revisions() {
        let pending = Scope {
            save: true,
            ..Scope::default()
        };
        for role in [
            Role::Format,
            Role::Minify,
            Role::Apply,
            Role::SaveOutput,
            Role::CopyOutput,
        ] {
            assert!(!role.allowed(pending));
        }
        let large = Scope {
            ready: true,
            output_bytes: Some(MAX_XML_INPUT_BYTES + 1),
            ..pending
        };
        assert!(Role::CopyOutput.allowed(large) && Role::SaveOutput.allowed(large));
        assert!(!Role::Apply.allowed(large));
        assert_ne!(
            large,
            Scope {
                revisions: (1, 0),
                ..large
            }
        );
        assert_ne!(
            large,
            Scope {
                revisions: (0, 1),
                ..large
            }
        );
        assert_ne!(
            large,
            Scope {
                tree: true,
                ..large
            }
        );
        assert_ne!(
            large,
            Scope {
                validation: true,
                ..large
            }
        );
    }

    #[test]
    fn blocked_review_or_chooser_denies_every_parent_target() {
        let scope = Scope {
            source: true,
            xpath: true,
            run: true,
            save: true,
            blocked: true,
            ..Scope::default()
        };
        for role in Role::ALL {
            assert!(!role.allowed(scope));
        }
    }
    #[test]
    fn unavailable_actions_and_hidden_tabs_are_not_targets() {
        let scope = Scope {
            source: true,
            xpath: false,
            run: false,
            save: false,
            blocked: false,
            ..Scope::default()
        };
        assert!(Role::Source.allowed(scope));
        assert!(Role::XPathTab.allowed(scope));
        assert!(!Role::Expression.allowed(scope));
        assert!(!Role::Run.allowed(scope));
        assert!(!Role::Save.allowed(scope));
    }
}
