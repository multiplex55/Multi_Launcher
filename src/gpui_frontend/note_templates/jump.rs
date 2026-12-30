use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Role {
    New,
    Refresh,
    Select(usize),
    Open(usize),
    Delete(usize),
    Name,
    Content,
    Save,
    Clear,
    Confirm,
    Cancel,
}

impl Role {
    fn row(self) -> Option<usize> {
        match self {
            Self::Select(index) | Self::Open(index) | Self::Delete(index) => Some(index),
            _ => None,
        }
    }

    fn at_row(self, index: usize) -> Option<Self> {
        match self {
            Self::Select(_) => Some(Self::Select(index)),
            Self::Open(_) => Some(Self::Open(index)),
            Self::Delete(_) => Some(Self::Delete(index)),
            _ => None,
        }
    }
}

fn row_destination(role: Role, key: &str, rows: usize) -> Option<Role> {
    let index = role.row()?;
    if index >= rows { return None; }
    let next = match key {
        "up" => index.saturating_sub(1),
        "down" => index.saturating_add(1).min(rows - 1),
        "home" => 0,
        "end" => rows - 1,
        _ => return None,
    };
    role.at_row(next)
}

fn roles(rows: usize, review: bool) -> Vec<Role> {
    use Role::*;
    if review {
        return vec![Confirm, Cancel];
    }
    let mut roles = vec![New, Refresh];
    for i in 0..rows {
        roles.extend([Select(i), Open(i), Delete(i)]);
    }
    roles.extend([Name, Content, Save, Clear]);
    roles
}

#[derive(PartialEq)]
struct Scope {
    revision: u64,
    rows: Vec<String>,
    selected: Option<String>,
    draft: [SharedString; 2],
    review: Option<String>,
    offset: Pixels,
}

pub(super) struct Jump {
    core: scoped_jump::ScopedJump,
    pub(super) focus: FocusHandle,
    pub(super) cancel: FocusHandle,
    pub(super) scroll: ScrollHandle,
    handles: HashMap<Role, (u64, FocusHandle)>,
    row_observers: HashMap<Role, Subscription>,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    _blur: Subscription,
}

impl Jump {
    pub(super) fn fresh_controller(&self) -> JumpModeController {
        self.core.controller.fresh()
    }

    pub(super) fn new(
        controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Templates>,
    ) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_focus_out(&focus, window, |view, _, _, cx| {
            if view.jump.core.controller.retire() {
                cx.notify()
            }
        });
        Self {
            core: scoped_jump::ScopedJump::new("note-templates", controller),
            focus,
            cancel: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            handles: HashMap::new(),
            row_observers: HashMap::new(),
            scope: None,
            draft: None,
            _blur: blur,
        }
    }
    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.draft = None;
    }
    pub(super) fn button(&self, role: Role, button: Button, cx: &App) -> AnyElement {
        let Some((order, focus)) = self.handles.get(&role) else {
            return button.into_any_element();
        };
        let button = button.track_focus(focus).tab_stop(true);
        let button = self
            .core
            .reserve_button_hint(button, self.handles.len(), *order, cx);
        self.wrap(role, button, cx)
    }
    pub(super) fn wrap(&self, role: Role, control: impl IntoElement, cx: &App) -> AnyElement {
        let Some((order, _)) = self.handles.get(&role) else {
            return control.into_any_element();
        };
        let kind = match role {
            Role::Name | Role::Content => TargetKind::TextEntry,
            Role::Select(_) => TargetKind::Selectable,
            _ => TargetKind::Button,
        };
        let key = format!("{role:?}");
        self.core.wrap(
            control,
            key.clone(),
            &key,
            kind,
            *order,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn focus_role(&self, role: Role, window: &mut Window, cx: &mut Context<Templates>) -> bool {
        let Some((_, focus)) = self.handles.get(&role) else { return false; };
        if let Some(index) = role.row() {
            self.scroll.scroll_to_item(index);
        }
        focus.focus(window, cx);
        true
    }

    pub(super) fn navigate_rows(
        &self,
        key: &str,
        rows: usize,
        window: &mut Window,
        cx: &mut Context<Templates>,
    ) -> bool {
        let target = self.handles.iter().find_map(|(role, (_, focus))| {
            focus.is_focused(window).then(|| row_destination(*role, key, rows)).flatten()
        });
        target.is_some_and(|role| self.focus_role(role, window, cx))
    }

    pub(super) fn button_focused(&self, window: &Window) -> bool {
        self.handles.iter().any(|(role, (_, focus))| {
            !matches!(role, Role::Name | Role::Content) && focus.is_focused(window)
        })
    }
}

impl Templates {
    fn scope(&self, cx: &App) -> Option<Scope> {
        if self.pending || !self.origin.mount.is_current() || self.origin.admission.is_fenced() {
            return None;
        }
        let revision = self
            .origin
            .visibility
            .request_revision
            .load(Ordering::Acquire);
        if self.review.as_ref().is_some_and(|r| {
            r.revision != revision
                || !r.mount.matches(&self.origin.mount)
                || !self.names.contains(&r.name)
        }) {
            return None;
        }
        Some(Scope {
            revision,
            rows: self.names.clone(),
            selected: self.selected.clone(),
            draft: [self.name.read(cx).value(), self.content.read(cx).value()],
            review: self.review.as_ref().map(|r| r.name.clone()),
            offset: self.jump.scroll.offset().y,
        })
    }
    pub(super) fn begin_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scope = self.scope(cx);
        if self.jump.scope != scope {
            self.jump.invalidate();
            self.jump.scope = scope;
        }
        let mut previous = std::mem::take(&mut self.jump.handles);
        let mut observers = std::mem::take(&mut self.jump.row_observers);
        for (i, role) in roles(self.names.len(), self.review.is_some())
            .into_iter()
            .enumerate()
        {
            let focus = match role {
                Role::Cancel => self.jump.cancel.clone(),
                Role::Name => self.name.focus_handle(cx),
                Role::Content => self.content.focus_handle(cx),
                _ => previous
                    .remove(&role)
                    .map(|(_, focus)| focus)
                    .unwrap_or_else(|| cx.focus_handle()),
            };
            if let Some(index) = role.row() {
                let observer = observers.remove(&role).unwrap_or_else(|| {
                    cx.on_focus(&focus, window, move |view, _, cx| {
                        if view.review.is_some() || view.pending { return; }
                        let scroll = &view.jump.scroll;
                        if let Some(row) = scroll.bounds_for_item(index) {
                            let row = row + scroll.offset();
                            let viewport = scroll.bounds();
                            if row.top() < viewport.top() || row.bottom() > viewport.bottom() {
                                scroll.scroll_to_item(index);
                                view.jump.invalidate();
                                cx.notify();
                            }
                        }
                    })
                });
                self.jump.row_observers.insert(role, observer);
            }
            self.jump.handles.insert(role, (i as u64, focus));
        }
        self.jump.scope.as_ref()?;
        let draft = self.jump.core.begin()?;
        self.jump.draft = Some(draft.clone());
        let slot = self.jump.core.frame.clone();
        Some(
            self.jump
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump.core.frame) {
                        return;
                    }
                    if view.jump.scope != view.scope(cx) {
                        view.jump.invalidate();
                        cx.notify();
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if !window.is_window_active() || !view.jump.focus.contains_focused(window, cx) {
                        if controller.retire() {
                            cx.notify()
                        }
                    } else if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify()
                    }
                }),
        )
    }
    pub(in crate::gpui_frontend) fn handle_templates_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if scoped_jump::consume_owned_held(&mut self.jump.core.controller, receipt) {
            return true;
        }
        let revision = self
            .origin
            .visibility
            .request_revision
            .load(Ordering::Acquire);
        if !self.jump.focus.contains_focused(window, cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.origin.current(revision)
            || !scoped_jump::host_matches(
                self.origin.native,
                true,
                self.origin.popout || self.origin.visibility.visible.load(Ordering::Acquire),
                window.is_window_active(),
                receipt,
            )
            || self.name.read(cx).has_active_composition()
            || self.content.read(cx).has_active_composition()
            || self.jump.scope.is_none()
            || self.jump.scope != self.scope(cx)
        {
            self.jump.invalidate();
            cx.notify();
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self.jump.handles.iter().any(|(role, (_, focus))| {
                !matches!(role, Role::Content | Role::Name) && focus.is_focused(window)
            })
        {
            return true;
        }
        let core = &mut self.jump.core;
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let focus = result.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if frame.generation != core.generation || !frame.has_target(id) {
                return None;
            }
            self.jump.handles.iter().find_map(|(role, (_, focus))| {
                (core.id(format!("{role:?}")) == *id).then(|| focus.clone())
            })
        });
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify()
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn template_rows_navigate_without_changing_the_focused_action() {
        use Role::*;
        for (first, second, last) in [
            (Select(0), Select(1), Select(2)),
            (Open(0), Open(1), Open(2)),
            (Delete(0), Delete(1), Delete(2)),
        ] {
            assert_eq!(row_destination(first, "up", 3), Some(first));
            assert_eq!(row_destination(first, "down", 3), Some(second));
            assert_eq!(row_destination(second, "end", 3), Some(last));
            assert_eq!(row_destination(last, "down", 3), Some(last));
            assert_eq!(row_destination(last, "home", 3), Some(first));
            assert_eq!(row_destination(first, "down", 0), None);
        }
        assert_eq!(row_destination(Name, "up", 3), None);
        assert_eq!(row_destination(Select(3), "up", 3), None);
        assert_eq!(row_destination(Select(0), "left", 3), None);
    }

    #[::core::prelude::v1::test]
    fn note_templates_jump_clipped_rows_and_review_focus_only() {
        use gpui_kit::{point, size};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        for (review, key, expected) in [
            (false, b'C', Role::Name),
            (true, b'A', Role::Confirm),
            (true, b'B', Role::Cancel),
        ] {
            let mut core = scoped_jump::ScopedJump::new(
                "note-templates",
                JumpModeController::new(true, Default::default(), Default::default()),
            );
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(400.)));
            for (i, role) in roles(1, review).into_iter().enumerate() {
                let y = if matches!(role, Role::Select(_) | Role::Open(_) | Role::Delete(_)) {
                    500.
                } else {
                    i as f32 * 38.
                };
                let bounds = Bounds::new(point(px(0.), px(y)), size(px(200.), px(34.)));
                let meta = TargetMetadata::new(
                    core.id(format!("{role:?}")),
                    "Template",
                    TargetKind::Button,
                    i as u64,
                );
                if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
            assert!(!frame.has_target(&core.id("Delete(0)")));
            assert!(core.controller.start(&frame));
            let press = |held| PhysicalKeydown {
                hwnd: 42,
                virtual_key: key.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held,
            };
            let outcome =
                core.controller
                    .process_key_down(press(false), Some(&frame), core.generation);
            assert_eq!(
                outcome.selected_target,
                Some(core.id(format!("{expected:?}")))
            );
            assert!(scoped_jump::consume_owned_held(
                &mut core.controller,
                press(true)
            ));
        }
    }
    #[::core::prelude::v1::test]
    fn note_templates_jump_manager_and_review_are_exclusive() {
        use Role::*;
        assert_eq!(
            roles(2, false),
            [
                New,
                Refresh,
                Select(0),
                Open(0),
                Delete(0),
                Select(1),
                Open(1),
                Delete(1),
                Name,
                Content,
                Save,
                Clear
            ]
        );
        assert_eq!(roles(0, false), [New, Refresh, Name, Content, Save, Clear]);
        assert_eq!(roles(2, true), [Confirm, Cancel]);
    }
}
