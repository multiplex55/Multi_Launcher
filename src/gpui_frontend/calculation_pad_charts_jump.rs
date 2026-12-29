//! Chart Jump measures live controls and only transfers focus.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scope {
    owner: u64,
    mount: u64,
    revision: u64,
    edits: u64,
    native: bool,
    visibility: u64,
}

type Bindings = HashMap<String, FocusHandle>;
pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    draft: Rc<RefCell<JumpGeometryDraft>>,
    previous: RefCell<Bindings>,
    bindings: RefCell<Bindings>,
    _guards: Vec<Subscription>,
}

pub(super) fn button(
    panel: Option<&Panel>,
    element: Button,
    id: &str,
    index: usize,
    label: &str,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let name = format!("{id}/{index}");
    let focus = panel
        .previous
        .borrow_mut()
        .remove(&name)
        .unwrap_or_else(|| cx.focus_handle());
    let order = panel.bindings.borrow().len() as u64;
    let element = panel
        .core
        .reserve_button_hint(element.track_focus(&focus), 128, order, cx);
    panel.bindings.borrow_mut().insert(name.clone(), focus);
    panel.core.wrap(
        element,
        name,
        label,
        TargetKind::Button,
        order,
        Some(panel.draft.clone()),
        cx,
    )
}

pub(super) fn field(
    panel: Option<&Panel>,
    element: impl IntoElement,
    index: usize,
    focus: FocusHandle,
    label: &str,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let name = format!("input/{index}");
    let order = panel.bindings.borrow().len() as u64;
    panel.bindings.borrow_mut().insert(name.clone(), focus);
    panel.core.wrap(
        element,
        name,
        label,
        TargetKind::TextEntry,
        order,
        Some(panel.draft.clone()),
        cx,
    )
}

pub(super) fn summary(
    panel: Option<&Panel>,
    element: impl IntoElement,
    focus: FocusHandle,
    index: usize,
    cx: &App,
) -> AnyElement {
    let Some(panel) = panel else {
        return element.into_any_element();
    };
    let name = format!("summary/{index}");
    let order = panel.bindings.borrow().len() as u64;
    panel.bindings.borrow_mut().insert(name.clone(), focus);
    panel.core.wrap(
        element,
        name,
        "Distribution summary row",
        TargetKind::Selectable,
        order,
        Some(panel.draft.clone()),
        cx,
    )
}

fn same_result<T>(left: &Option<Arc<T>>, right: &Option<Arc<T>>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl ChartsView {
    fn jump_unobstructed(&self, window: &Window, cx: &App) -> bool {
        !window.has_active_prompt()
            && (self.native
                || self.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    !root.root_menu_or_dialog_open(&[])
                        && root.floating_workspace.active_capture().is_none()
                }))
    }

    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.pending.is_some()
            || (!self.native && self.attached_collapsed)
            || self.runtime.identity.is_none()
        {
            return None;
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let pad = self.pad.upgrade()?;
        if root.calculation_pad_view.as_ref() != Some(&pad) || root.restart_admission.is_fenced() {
            return None;
        }
        let pad = pad.read(cx);
        let live = Runtime::read(pad);
        if pad.admission.is_fenced()
            || !self.runtime.host.as_ref()?.matches_view(pad)
            || live.identity != self.runtime.identity
            || live.revision != self.runtime.revision
            || live.definition != self.runtime.definition
            || live.data.basis != self.runtime.data.basis
            || !same_result(&live.data.evaluation, &self.runtime.data.evaluation)
            || !same_result(&live.data.table, &self.runtime.data.table)
        {
            return None;
        }
        Some(Scope {
            owner: self.mount.owner_identity(),
            mount: self.mount.generation(),
            revision: self.revision,
            edits: self.edit_revision,
            native: self.native,
            visibility: root
                .root_visibility
                .request_revision
                .load(std::sync::atomic::Ordering::Acquire),
        })
    }

    pub(super) fn prepare_charts_jump(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let previous = self.jump.take();
        if self.host != window.window_handle()
            || window.has_active_dialog(cx)
            || !self.jump_unobstructed(window, cx)
        {
            return None;
        }
        let scope = self.jump_scope(cx)?;
        let (mut core, old, guards) = match previous {
            Some(panel) if panel.scope == scope => {
                (panel.core, panel.bindings.into_inner(), panel._guards)
            }
            other => {
                let root = self.root.upgrade()?;
                let core = scoped_jump::ScopedJump::new(
                    "calculation-charts",
                    root.read(cx).search_jump_mode.fresh(),
                );
                let old = other
                    .filter(|panel| {
                        panel.scope.mount == scope.mount && panel.scope.owner == scope.owner
                    })
                    .map(|panel| panel.bindings.into_inner())
                    .unwrap_or_default();
                let generation = core.generation;
                let mut guards = vec![
                    cx.on_focus_out(&self.focus, window, move |view, _, _, cx| {
                        view.retire_jump(generation, cx);
                    }),
                    cx.observe_window_activation(window, move |view, window, cx| {
                        if !window.is_window_active() {
                            view.retire_jump(generation, cx);
                        }
                    }),
                ];
                guards.extend(self.inputs.iter().map(|input| {
                    cx.subscribe(input, |view, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            view.edit_revision = view.edit_revision.wrapping_add(1);
                            cx.notify();
                        }
                    })
                }));
                (core, old, guards)
            }
        };
        core.controller.sync_configuration();
        let draft = core.begin()?;
        let generation = core.generation;
        let publisher = core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let current = view.jump_scope(cx) == Some(scope)
                    && view.host == window.window_handle()
                    && window.is_window_active()
                    && view.jump_unobstructed(window, cx)
                    && view.focus.contains_focused(window, cx)
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu");
                let Some(panel) = view
                    .jump
                    .as_mut()
                    .filter(|panel| panel.core.generation == generation)
                else {
                    return;
                };
                let controller = &mut panel.core.controller;
                let repaint = if current {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                } else {
                    controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            },
        );

        self.jump = Some(Panel {
            scope,
            core,
            draft,
            previous: RefCell::new(old),
            bindings: RefCell::default(),
            _guards: guards,
        });
        Some(publisher)
    }
    fn retire_jump(&mut self, generation: u64, cx: &mut Context<Self>) {
        if let Some(panel) = &mut self.jump
            && panel.core.generation == generation
            && panel.core.controller.retire()
        {
            cx.notify();
        }
    }

    pub(in crate::gpui_frontend) fn handle_charts_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump else {
            return false;
        };
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .bindings
                .borrow()
                .iter()
                .any(|(name, focus)| name.starts_with("chart-") && focus.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }

        let current = self.jump_scope(cx) == Some(panel.scope)
            && self.jump_unobstructed(window, cx)
            && !window.has_active_dialog(cx)
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && self.owns(
                &Ticket {
                    mount: self.mount.clone(),
                    revision: panel.scope.revision,
                },
                window,
                cx,
            )
            && self.focus.contains_focused(window, cx)
            && self.dragging.is_none()
            && !self
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
            && scoped_jump::host_matches(
                self.identity,
                true,
                true,
                window.is_window_active(),
                receipt,
            );
        let Some(Panel { core, bindings, .. }) = &mut self.jump else {
            return false;
        };
        if !current {
            if core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if held {
            return true;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain());
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|f| f.generation == core.generation && f.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(focus) = bindings.borrow().get(name.as_str()).cloned()
        {
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn charts_jump_rejects_replaced_worker_draft_document_revision_and_host() {
        let worker = Some(Arc::new(42));
        assert!(same_result(&worker, &worker.clone()));
        assert!(!same_result(&worker, &Some(Arc::new(42))));
        assert!(!same_result(&worker, &None));
        let scope = Scope {
            owner: 1,
            mount: 2,
            revision: 3,
            edits: 4,
            native: false,
            visibility: 5,
        };
        for next in [
            Scope {
                revision: 6,
                ..scope
            },
            Scope { edits: 6, ..scope },
            Scope { mount: 6, ..scope },
            Scope { owner: 6, ..scope },
            Scope {
                native: true,
                ..scope
            },
            Scope {
                visibility: 6,
                ..scope
            },
        ] {
            assert_ne!(scope, next);
        }
    }
    #[::core::prelude::v1::test]
    fn charts_jump_retires_clipped_controls_and_old_mounts() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-charts",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measure = |generation, height| {
            let mut draft = JumpGeometryDraft::new(generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(height)));
            for (order, name) in ["chart-copy/0", "chart-save/0"].into_iter().enumerate() {
                let bounds = Bounds::new(
                    point(px(0.), px(order as f32 * 40.)),
                    size(px(110.), px(30.)),
                );
                let target = scoped_jump::target_id("calculation-charts", generation, name);
                let metadata = TargetMetadata::new(target, name, TargetKind::Button, order as u64);
                if let Some(target) = jump_mode::clipped_jump_geometry(metadata, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measure(core.generation, 80.);
        let clipped = measure(core.generation, 40.);
        assert!(full.has_target(&core.id("chart-save/0")));
        assert!(!clipped.has_target(&core.id("chart-save/0")));
        assert!(core.controller.start(&full));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation + 1, 80.)))
        );
    }
}
