//! Jump focuses the same retained controls used by the mouse. Only a later
//! activation can select a row or navigate to the Pad.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    mount: u64,
    revision: u64,
    native: bool,
    parent: Option<(u64, u64, u64)>,
    identity: Option<Identity>,
    basis: Option<EvaluationBasis>,
    status: EvaluationStatus,
    selected: Option<Selection>,
    chooser: bool,
    expanded: [bool; 4],
    offset: Point<Pixels>,
}

pub(super) struct Panel {
    scope: Scope,
    ticket: Ticket,
    core: scoped_jump::ScopedJump,
    handles: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

fn target_order(group: &str, index: usize) -> u64 {
    // Stock registers each disclosure after its visible children.
    let block: u64 = match group {
        "dependencies-host" => 0,
        "dependencies-close" => 1,
        "dependency-chooser-rows" => 2,
        "dependencies-chooser" => 3,
        "dependency-go" => 4,
        "upstream-direct" => 5,
        "upstream-transitive" => 6,
        "dependencies-up" => 8,
        "downstream-direct" => 9,
        "downstream-transitive" => 10,
        "dependencies-down" => 12,
        _ => 13,
    };
    (block << 32) + index as u64
}

impl Paint {
    pub(super) fn button(
        &self,
        button: Button,
        id: &'static str,
        label: &str,
        row: Option<(usize, LineId)>,
        cx: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let (name, order, kind) = match row {
            Some((index, line)) => (
                format!("{id}/{}", line.get()),
                target_order(id, index),
                if id == "dependency-chooser-rows" {
                    TargetKind::Selectable
                } else {
                    TargetKind::Button
                },
            ),
            None => (
                id.to_owned(),
                target_order(id, u32::MAX as usize),
                TargetKind::Button,
            ),
        };
        let focus = panel
            .handles
            .entry(name.clone())
            .or_insert_with(|| cx.focus_handle());
        let button = button.track_focus(focus);
        let button = panel.core.reserve_button_hint(button, 48, order, cx);
        panel
            .core
            .wrap(button, name, label, kind, order, self.draft.clone(), cx)
    }
}

impl Explorer {
    fn dependency_jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.pending.is_some()
            || (!self.native && self.attached_collapsed)
        {
            return None;
        }
        let parent = self.pad.upgrade();
        let pad = parent.as_ref().map(|pad| pad.read(cx));
        let basis = self.runtime.graph.as_ref().map(|graph| graph.basis);
        if let Some(basis) = basis {
            let pad = pad?;
            let session = pad.session.as_ref()?;
            let editor = pad.editor.read(cx);
            if !pad.open
                || pad.transition_pending
                || pad.updating
                || pad.admission.is_fenced()
                || pad.document_panel != DocumentPanel::Closed
                || session.pending_transition().is_some()
                || session.evaluation_status() != self.runtime.status
                || !navigation_source_is_current(
                    Some(session),
                    basis,
                    editor.value().as_str(),
                    editor.has_active_composition(),
                )
            {
                return None;
            }
        }
        Some(Scope {
            mount: self.mount.generation(),
            revision: self.revision,
            native: self.native,
            parent: pad.map(|pad| {
                (
                    pad.host_epoch_guard.load(Ordering::Acquire),
                    pad.transition,
                    pad.document_revision,
                )
            }),
            identity: self.runtime.identity,
            basis,
            status: self.runtime.status.clone(),
            selected: self.selected,
            chooser: self.chooser,
            expanded: self.expanded,
            offset: self.scroll.offset(),
        })
    }

    pub(super) fn observe_dependency_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hints = None;
        self.hint_observers = vec![
            cx.on_focus_out(&self.focus, window, |view, _, _, cx| {
                if let Some(panel) = &view.hints
                    && panel.borrow_mut().core.controller.retire()
                {
                    cx.notify();
                }
            }),
            cx.observe_window_activation(window, |view, window, cx| {
                if !window.is_window_active()
                    && let Some(panel) = &view.hints
                {
                    panel.borrow_mut().core.controller.retire();
                }
                cx.notify();
            }),
        ];
    }

    pub(super) fn dependency_paint(
        &mut self,
        ticket: &Ticket,
        cx: &mut Context<Self>,
    ) -> (Paint, Option<AnyElement>) {
        let previous = self.hints.take();
        let Some(scope) = self.dependency_jump_scope(cx) else {
            return (Paint::default(), None);
        };
        let Some(root) = self.root.upgrade() else {
            return (Paint::default(), None);
        };
        let panel = previous
            .as_ref()
            .filter(|panel| panel.borrow().scope == scope)
            .cloned()
            .unwrap_or_else(|| {
                // A disclosure or scroll invalidates the measured frame, but
                // controls still mounted in the same graph keep their focus.
                let handles = previous
                    .as_ref()
                    .filter(|panel| {
                        let old = panel.borrow();
                        old.scope.mount == scope.mount
                            && old.scope.identity == scope.identity
                            && old.scope.basis == scope.basis
                    })
                    .map(|panel| std::mem::take(&mut panel.borrow_mut().handles))
                    .unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope,
                    ticket: ticket.clone(),
                    handles,
                    core: scoped_jump::ScopedJump::new(
                        "calculation-dependencies",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                }))
            });
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else {
            return (Paint::default(), None);
        };
        let generation = panel.borrow().core.generation;
        let publisher = panel.borrow().core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let Some(panel) = &view.hints else {
                    return;
                };
                let mut panel = panel.borrow_mut();
                if panel.core.generation != generation || view.host != window.window_handle() {
                    return;
                }
                let current = window.is_window_active()
                    && view.focus.contains_focused(window, cx)
                    && view.dependency_jump_scope(cx).as_ref() == Some(&panel.scope);
                let Panel { core, handles, .. } = &mut *panel;
                handles.retain(|name, handle| {
                    frame.has_target(&core.id(name.clone())) || handle.is_focused(window)
                });
                let repaint = if current {
                    core.controller.reconcile_frame(Some(frame))
                        || (changed && core.controller.is_active() && frame.matches_active_session)
                } else {
                    core.controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            },
        );
        self.hints = Some(panel.clone());
        (
            Paint {
                panel: Some(panel),
                draft: Some(draft),
            },
            Some(publisher),
        )
    }

    pub(in crate::gpui_frontend) fn handle_dependencies_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = self.hints.clone() else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        if !self.focus.contains_focused(window, cx)
            || !self
                .identity
                .is_some_and(|native| native.identity.hwnd == receipt.hwnd)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.owns(&panel.ticket, window, cx)
            || self.dependency_jump_scope(cx).as_ref() != Some(&panel.scope)
        {
            self.hints = None;
            cx.notify();
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .handles
                .values()
                .any(|handle| handle.is_focused(window))
        {
            return true;
        }
        let Panel { core, handles, .. } = &mut *panel;
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain())
        });
        let focus = result.selected_target.as_ref().and_then(|id| {
            if !frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(id))
            {
                return None;
            }
            let SemanticTargetId::Named(name) = id.semantic() else {
                return None;
            };
            handles.get(name).cloned()
        });
        drop(frame);
        drop(panel);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify();
            window.refresh();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn dependency_jump_invalidates_on_collapse_manual_results_document_and_rehost() {
        let scope = Scope {
            mount: 1,
            revision: 5,
            native: false,
            parent: Some((1, 2, 3)),
            identity: None,
            basis: None,
            status: EvaluationStatus::Ready,
            selected: None,
            chooser: true,
            expanded: [true; 4],
            offset: point(px(0.), px(0.)),
        };
        for stale in [
            Scope {
                chooser: false,
                ..scope.clone()
            },
            Scope {
                expanded: [true, false, true, true],
                ..scope.clone()
            },
            Scope {
                status: EvaluationStatus::Outdated,
                ..scope.clone()
            },
            Scope {
                parent: Some((1, 2, 4)),
                ..scope.clone()
            },
            Scope {
                parent: Some((2, 2, 3)),
                ..scope.clone()
            },
            Scope {
                native: true,
                mount: 2,
                ..scope.clone()
            },
            Scope {
                offset: point(px(0.), px(-30.)),
                ..scope.clone()
            },
        ] {
            assert_ne!(stale, scope);
        }
    }

    #[::core::prelude::v1::test]
    fn dependency_jump_only_focuses_measured_rows_in_stock_order() {
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-dependencies",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(250.), px(60.)));
        let header = target_order("upstream-transitive", u32::MAX as usize);
        assert!(target_order("upstream-transitive", 3) < header);
        assert!(header < target_order("dependencies-up", 0));
        for index in 0..3 {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 30.)),
                size(px(150.), px(28.)),
            );
            let metadata = TargetMetadata::new(
                core.id(format!("upstream-direct/{index}")),
                "Input",
                TargetKind::Button,
                target_order("upstream-direct", index),
            );
            if let Some(geometry) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(geometry);
            }
        }
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(frame.has_target(&core.id("upstream-direct/1")));
        assert!(!frame.has_target(&core.id("upstream-direct/2")));
        assert!(!frame.has_target(&core.id("upstream-transitive/0")));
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
        assert_eq!(result.selected_target, Some(core.id("upstream-direct/0")));
        let repeat = core
            .controller
            .process_key_down(key(true), Some(&frame), core.generation);
        assert!(repeat.consumed && repeat.selected_target.is_none());
    }
}
