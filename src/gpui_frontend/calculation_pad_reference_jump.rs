//! Jump selects a focus handle. Only a subsequent ordinary activation runs a command.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;

pub(super) type Draft = Rc<RefCell<JumpGeometryDraft>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Examples,
    Api,
    Host,
    Clear,
    ClearApi,
    ClearEmpty,
    Group(usize),
    Example(usize, usize),
}

impl Target {
    fn spec(self) -> (String, String, u64) {
        match self {
            Self::Examples => ("mode/examples".into(), "Grouped Examples".into(), 0),
            Self::Api => ("mode/api".into(), "API Reference".into(), 1),
            Self::Host => ("presentation".into(), "Dock or pop out".into(), 4),
            Self::Clear => ("examples/clear".into(), "Clear examples search".into(), 3),
            Self::ClearApi => ("api/clear".into(), "Clear API search".into(), 3),
            Self::ClearEmpty => (
                "examples/clear-empty".into(),
                "Clear examples search".into(),
                5,
            ),
            Self::Group(group) => (
                format!("examples/group/{group}"),
                EXAMPLE_GROUPS[group].title.into(),
                // egui registers the header after drawing its expanded body.
                group_order(group) + EXAMPLE_GROUPS[group].examples.len() as u64,
            ),
            Self::Example(group, item) => (
                format!("examples/group/{group}/copy/{item}"),
                format!("Copy {}", EXAMPLE_GROUPS[group].examples[item].title),
                group_order(group) + item as u64,
            ),
        }
    }
}

fn group_order(group: usize) -> u64 {
    5 + EXAMPLE_GROUPS[..group]
        .iter()
        .map(|g| 1 + g.examples.len() as u64)
        .sum::<u64>()
}

#[derive(PartialEq)]
struct Scope {
    epoch: u64,
    revision: u64,
    parent_epoch: u64,
    native: bool,
    api: bool,
    query: SharedString,
    offset: Point<Pixels>,
}

pub(super) struct ReferenceJump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    ticket: Option<Ticket>,
    handles: HashMap<Target, FocusHandle>,
    observers: Vec<Subscription>,
}

impl ReferenceJump {
    pub(super) fn new(controller: JumpModeController, cx: &mut Context<Companion>) -> Self {
        use Target::*;
        let mut handles = HashMap::new();
        for target in [Examples, Api, Host, Clear, ClearApi, ClearEmpty] {
            handles.insert(target, cx.focus_handle());
        }
        for (group, entry) in EXAMPLE_GROUPS.iter().enumerate() {
            handles.insert(Group(group), cx.focus_handle());
            for item in 0..entry.examples.len() {
                handles.insert(Example(group, item), cx.focus_handle());
            }
        }
        Self {
            core: scoped_jump::ScopedJump::new("calculation-reference", controller),
            scope: None,
            ticket: None,
            handles,
            observers: Vec::new(),
        }
    }

    pub(super) fn observe(
        &mut self,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Companion>,
    ) {
        self.observers = vec![
            cx.on_focus_out(focus, window, |view, _, _, cx| {
                view.retire_reference_jump(cx)
            }),
            cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active() {
                    view.retire_reference_jump(cx);
                } else {
                    cx.notify();
                }
            }),
        ];
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.scope = None;
        self.ticket = None;
        self.core.frame = Default::default();
    }

    pub(super) fn button(
        &self,
        button: Button,
        target: Target,
        draft: &Draft,
        cx: &App,
    ) -> AnyElement {
        let (name, label, order) = target.spec();
        let button = button.track_focus(&self.handles[&target]);
        let button = self
            .core
            .reserve_button_hint(button, self.handles.len() + 1, order, cx);
        self.core.wrap(
            button,
            name,
            &label,
            TargetKind::Button,
            order,
            Some(draft.clone()),
            cx,
        )
    }

    pub(super) fn search(
        &self,
        input: impl IntoElement,
        api: bool,
        label: &str,
        draft: &Draft,
        cx: &App,
    ) -> AnyElement {
        self.core.wrap(
            input,
            search_name(api).into(),
            label,
            TargetKind::TextEntry,
            2,
            Some(draft.clone()),
            cx,
        )
    }

    pub(super) fn publish(&self, draft: Draft, cx: &mut Context<Companion>) -> AnyElement {
        let slot = self.core.frame.clone();
        self.core
            .publish(draft, cx, move |view, frame, window, cx, changed| {
                if !Rc::ptr_eq(&slot, &view.jump.core.frame) || view.host != window.window_handle()
                {
                    return;
                }
                if !window.is_window_active()
                    || !view.focus.contains_focused(window, cx)
                    || !view.jump_scope_current(cx)
                {
                    view.retire_reference_jump(cx);
                    return;
                }
                let controller = &mut view.jump.core.controller;
                if controller.reconcile_frame(Some(frame))
                    || (changed && controller.is_active() && frame.matches_active_session)
                {
                    cx.notify();
                }
            })
    }
}

fn search_name(api: bool) -> &'static str {
    if api { "api/search" } else { "examples/search" }
}

impl Companion {
    fn reference_scope(&self, ticket: &Ticket, cx: &App) -> Option<Scope> {
        if !self.open
            || (!self.native && self.attached_collapsed)
            || self.blocks_pad_shortcut(false, cx)
        {
            return None;
        }
        let api = self.browser.api;
        Some(Scope {
            epoch: self.epoch,
            revision: self.revision,
            native: self.native,
            api,
            parent_epoch: ticket.parent.host_epoch,
            query: if api {
                self.api.read(cx).value()
            } else {
                self.examples.read(cx).value()
            },
            offset: if api {
                self.browser.results_scroll.offset()
            } else {
                self.browser.examples_scroll.offset()
            },
        })
    }

    fn jump_scope_current(&self, cx: &App) -> bool {
        self.jump.ticket.as_ref().is_some_and(|ticket| {
            self.jump.scope.is_some()
                && self.reference_scope(ticket, cx) == self.jump.scope
                && self.parent_current(&ticket.parent, cx)
        })
    }

    fn retire_reference_jump(&mut self, cx: &mut Context<Self>) {
        if self.jump.core.controller.retire() {
            cx.notify();
        }
    }

    pub(super) fn begin_reference_jump(
        &mut self,
        ticket: &Ticket,
        window: &Window,
        cx: &App,
    ) -> Option<Draft> {
        let scope = self.reference_scope(ticket, cx);
        if self.jump.scope != scope {
            self.jump.invalidate();
            self.jump.scope = scope;
        }
        if self.jump.scope.is_none() || !window.is_window_active() {
            return None;
        }
        self.jump.ticket = Some(ticket.clone());
        self.jump.core.begin()
    }

    pub(in crate::gpui_frontend) fn handle_reference_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus.contains_focused(window, cx)
            || !self
                .identity
                .is_some_and(|native| native.identity.hwnd == receipt.hwnd)
        {
            self.retire_reference_jump(cx);
            return false;
        }
        if !self.jump_scope_current(cx)
            || !self
                .jump
                .ticket
                .as_ref()
                .is_some_and(|ticket| self.accepts(ticket, window, cx))
        {
            if self.jump.scope.is_some() {
                self.jump.invalidate();
                cx.notify();
            }
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self
                .jump
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
        {
            return true;
        }
        let core = &mut self.jump.core;
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let focus = outcome.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if frame.generation != core.generation || !frame.has_target(id) {
                return None;
            }
            if core.id(search_name(self.browser.api)) == *id {
                return Some(if self.browser.api {
                    self.api.focus_handle(cx)
                } else {
                    self.examples.focus_handle(cx)
                });
            }
            self.jump.handles.iter().find_map(|(target, handle)| {
                (core.id(target.spec().0) == *id).then(|| handle.clone())
            })
        });
        drop(frame);
        if let Some(handle) = focus {
            handle.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn reference_jump_measures_only_visible_examples_and_consumes_held_selection() {
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-reference",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(250.), px(32.)));
        for (row, target) in [Target::Example(0, 0), Target::Group(0)]
            .into_iter()
            .enumerate()
        {
            let (name, label, order) = target.spec();
            let bounds = Bounds::new(point(px(0.), px(row as f32 * 36.)), size(px(150.), px(28.)));
            let metadata = TargetMetadata::new(core.id(name), label, TargetKind::Button, order);
            if let Some(geometry) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(geometry);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(!frame.has_target(&core.id(Target::Group(0).spec().0)));
        assert!(core.controller.start(&frame));
        let key = |held| PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'A'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held,
        };
        let result = core
            .controller
            .process_key_down(key(false), Some(&frame), core.generation);
        assert_eq!(
            result.selected_target,
            Some(core.id(Target::Example(0, 0).spec().0))
        );
        let repeat = core
            .controller
            .process_key_down(key(true), Some(&frame), core.generation);
        assert!(repeat.consumed && repeat.selected_target.is_none());
    }

    #[::core::prelude::v1::test]
    fn reference_jump_assigns_visible_copy_hints_before_their_header() {
        use Target::*;
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-reference",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(250.), px(360.)));
        let mut targets = [
            Examples,
            Api,
            Clear,
            Host,
            Group(0),
            Example(0, 0),
            Example(0, 1),
            Example(0, 2),
        ]
        .map(Target::spec)
        .to_vec();
        targets.insert(2, (search_name(false).into(), "Search examples".into(), 2));
        for (row, (name, label, order)) in targets.into_iter().enumerate() {
            let bounds = Bounds::new(point(px(0.), px(row as f32 * 36.)), size(px(150.), px(28.)));
            let kind = if order == 2 {
                TargetKind::TextEntry
            } else {
                TargetKind::Button
            };
            let metadata = TargetMetadata::new(core.id(name), label, kind, order);
            draft
                .targets
                .push(clipped_jump_geometry(metadata, bounds, viewport).unwrap());
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(core.controller.start(&frame));
        for (hint, name) in (b'A'..).zip([
            "mode/examples",
            "mode/api",
            "examples/search",
            "examples/clear",
            "presentation",
            "examples/group/0/copy/0",
            "examples/group/0/copy/1",
            "examples/group/0/copy/2",
            "examples/group/0",
        ]) {
            assert_eq!(
                core.controller
                    .hint_for(&core.id(name))
                    .unwrap()
                    .as_str()
                    .as_bytes(),
                &[hint]
            );
        }
    }

    #[::core::prelude::v1::test]
    fn reference_jump_catalog_uses_unique_stable_group_and_example_targets() {
        let mut names = HashSet::new();
        let mut order = 5;
        for (group, entries) in EXAMPLE_GROUPS.iter().enumerate() {
            for item in 0..entries.examples.len() {
                let copy = Target::Example(group, item).spec();
                assert!(names.insert(copy.0));
                assert_eq!(copy.2, order);
                order += 1;
            }
            let header = Target::Group(group).spec();
            assert_eq!(header.2, order);
            assert!(names.insert(header.0));
            order += 1;
        }
        assert_ne!(search_name(false), search_name(true));
        assert_ne!(Target::Clear.spec().0, Target::ClearEmpty.spec().0);
    }
}
