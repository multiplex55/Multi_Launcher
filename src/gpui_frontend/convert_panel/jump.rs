use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    mount: MountIdentity,
    revision: u64,
    loading: bool,
    saving: bool,
    copying: bool,
    invalid: bool,
}

pub(super) struct Jump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    control_focus: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<HashMap<TargetId, FocusHandle>>,
    pub(super) popup: Option<SharedString>,
}

fn scope_current<T: Eq>(painted: Option<T>, current: T, popup: bool) -> bool {
    !popup && painted.as_ref() == Some(&current)
}

impl Jump {
    pub(super) fn new(controller: JumpModeController) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("convert-panel", controller),
            scope: None,
            draft: None,
            control_focus: Default::default(),
            targets: Default::default(),
            popup: None,
        }
    }
    pub(super) fn retire(&mut self) -> bool {
        self.core.controller.retire()
    }
    pub(super) fn reset(&mut self) {
        self.scope = None;
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.draft = None;
        self.targets.borrow_mut().clear();
    }
    pub(super) fn selector_focus(&self, name: &str, cx: &App) -> FocusHandle {
        self.control_focus
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }
    pub(super) fn input(
        &self,
        name: &str,
        focus: FocusHandle,
        element: impl IntoElement,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            name,
            name,
            TargetKind::TextEntry,
            focus,
            element,
            enabled,
            cx,
        )
    }
    pub(super) fn button(
        &self,
        name: &str,
        label: &str,
        focus: &FocusHandle,
        element: impl IntoElement,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            name,
            label,
            TargetKind::Button,
            focus.clone(),
            element,
            enabled,
            cx,
        )
    }
    pub(super) fn wrap(
        &self,
        name: &str,
        label: &str,
        kind: TargetKind,
        focus: FocusHandle,
        element: impl IntoElement,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        if !enabled || self.draft.is_none() {
            return element.into_any_element();
        }
        let mut targets = self.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.insert(self.core.id(name), focus);
        self.core.wrap(
            element,
            name.into(),
            label,
            kind,
            order,
            self.draft.clone(),
            cx,
        )
    }
    pub(super) fn publish(&self, cx: &mut Context<ConvertPanel>) -> Option<AnyElement> {
        let slot = self.core.frame.clone();
        let scope = self.scope?;
        Some(self.core.publish(
            self.draft.clone()?,
            cx,
            move |view, frame, window, cx, changed| {
                if !Rc::ptr_eq(&slot, &view.jump.core.frame)
                    || view.mount() != Some(scope.mount)
                    || view.jump_scope(scope.mount, cx) != scope
                {
                    return;
                }
                if !window.is_window_active() || !view.focus.contains_focused(window, cx) {
                    if view.jump.core.controller.retire() {
                        cx.notify();
                    }
                    return;
                }
                let controller = &mut view.jump.core.controller;
                if controller.reconcile_frame(Some(frame))
                    || (changed && controller.is_active() && frame.matches_active_session)
                {
                    cx.notify();
                }
            },
        ))
    }
}

impl ConvertPanel {
    fn jump_scope(&self, mount: MountIdentity, cx: &App) -> Scope {
        Scope {
            mount,
            revision: self.session.revision,
            loading: self.loading_preferences,
            saving: self.saving_preferences,
            copying: self.copy.pending(),
            invalid: self.digits_invalid(cx),
        }
    }
    pub(super) fn begin_jump(&mut self, mount: MountIdentity, cx: &App) {
        let scope = self.jump_scope(mount, cx);
        if self.jump.scope != Some(scope) {
            self.jump.reset();
        }
        // Keep the dropdown trigger at the same element path while its menu
        // owns focus. Dispatch rejects the popup and never consumes its keys.
        self.jump.targets.borrow_mut().clear();
        self.jump.scope = Some(scope);
        self.jump.draft = self.jump.core.begin();
    }
    pub(in crate::gpui_frontend) fn handle_convert_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let Some(mount) = self.mount() else {
            return false;
        };
        if !self.current(mount, window, cx)
            || !self.focus.contains_focused(window, cx)
            || !scope_current(
                self.jump.scope,
                self.jump_scope(mount, cx),
                self.jump.popup.is_some(),
            )
            || !self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                copy::allowed(root, cx.entity_id(), mount)
                    && scoped_jump::host_matches(
                        root.native_window,
                        root.root_window.is_some_and(|host| {
                            host.window_id() == window.window_handle().window_id()
                        }),
                        true,
                        window.is_window_active(),
                        receipt,
                    )
            })
            || self.editors.as_ref().is_some_and(|e| {
                [&e.value, &e.from, &e.to]
                    .into_iter()
                    .any(|input| input.read(cx).has_active_composition())
            })
            || self
                .digits
                .as_ref()
                .is_some_and(|d| d.input.read(cx).has_active_composition())
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let focus = result
            .selected_target
            .as_ref()
            .filter(|id| {
                frame
                    .as_ref()
                    .is_some_and(|f| f.generation == core.generation && f.has_target(id))
            })
            .and_then(|id| self.jump.targets.borrow().get(id).cloned());
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
            cx.notify();
        } else if retired || result.repaint {
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn convert_panel_jump_clipping_retires_copy_without_invoking_it() {
        use super::*;
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut jump = Jump::new(JumpModeController::new(
            true,
            Default::default(),
            Default::default(),
        ));
        let core = &mut jump.core;
        let measured = |height, core: &scoped_jump::ScopedJump| {
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(160.), px(height)));
            for (index, name) in ["convert-category", "copy-0"].into_iter().enumerate() {
                let bounds = Bounds::new(
                    point(px(0.), px(index as f32 * 60.)),
                    size(px(100.), px(30.)),
                );
                let metadata =
                    TargetMetadata::new(core.id(name), name, TargetKind::Button, index as u64);
                if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            )
        };
        let full = measured(100., core);
        assert!(full.has_target(&core.id("copy-0")));
        assert!(core.controller.start(&full));
        let clipped = measured(61., core);
        assert!(!clipped.has_target(&core.id("copy-0")));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(!core.controller.is_active());
    }
    #[::core::prelude::v1::test]
    fn convert_panel_jump_rejects_popup_replaced_mount_and_changed_revision() {
        use super::scope_current;
        let painted = Some((5, 9));
        assert!(scope_current(painted, (5, 9), false));
        assert!(!scope_current(painted, (5, 9), true));
        assert!(!scope_current(painted, (6, 9), false));
        assert!(!scope_current(painted, (5, 10), false));
        assert!(!scope_current(None, (5, 9), false));
    }
}
