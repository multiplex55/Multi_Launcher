//! XML-specific scope and focus-only targets over the shared Jump transport.
use super::xml_utility::XmlWorkspace;
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) struct Scope {
    revisions: (u64, u64),
    tree: bool,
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
    pub fn new(view: &XmlWorkspace) -> Self {
        let snapshot = view.current_snapshot();
        let blocked = !view.open
            || view.rehosting
            || view.admission.is_fenced()
            || view.save_review_pending()
            || view.file_effect_pending()
            || view.clipboard_pending;
        let run = view.xpath.namespace_error().is_none()
            && snapshot.as_ref().is_some_and(|s| {
                matches!(
                    s.tree,
                    multi_launcher::xml_toolkit_session::XmlTreeStatus::Ready(_)
                ) && s.parse == multi_launcher::xml_toolkit_session::XmlParseStatus::Ready
            });
        Self {
            revisions: view.jump_revisions(),
            tree: view.tree_tab,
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
pub(super) struct XmlJump {
    pub core: super::scoped_jump::ScopedJump,
    scope: Option<Scope>,
    buttons: [FocusHandle; Role::ALL.len()],
    pub run_focus: FocusHandle,
}
impl XmlJump {
    pub fn new(controller: JumpModeController, cx: &mut Context<XmlWorkspace>) -> Self {
        Self {
            core: super::scoped_jump::ScopedJump::new("xml-toolkit", controller),
            scope: None,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            run_focus: cx.focus_handle(),
        }
    }
    pub fn button_focus(&self, role: Role) -> &FocusHandle {
        &self.buttons[role as usize]
    }
    pub fn begin(&mut self, scope: Scope) -> Option<Rc<RefCell<JumpGeometryDraft>>> {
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
    pub fn wrap<E: IntoElement>(
        &self,
        element: E,
        role: Role,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let (name, label, kind, order) = role.spec();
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
                if !view.contains_focus(window, cx) || !window.is_window_active() {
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
            || !self.contains_focus(window, cx)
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
