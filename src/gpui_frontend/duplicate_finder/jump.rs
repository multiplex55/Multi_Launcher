//! Duplicate Finder Jump only transfers focus. File effects still require activation.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    mount: u64,
    visibility: u64,
    generation: u64,
    roots: u64,
    picker_attempt: u64,
    popout: bool,
    busy: bool,
    status: DuplicateFinderStatus,
    draft: String,
}

pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
    _input_change: Subscription,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        order: u64,
        enabled: bool,
        app: &mut App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.to_owned())
            .or_insert_with(|| app.focus_handle())
            .clone();
        let button = panel
            .core
            .reserve_button_hint(button.track_focus(&focus), 128, order, app);
        panel.core.wrap(
            button,
            name.into(),
            label,
            TargetKind::Button,
            order,
            self.draft.clone(),
            app,
        )
    }

    pub(super) fn input(
        &self,
        input: impl IntoElement,
        editor: &Entity<InputState>,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return input.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel
            .focus
            .insert("roots/path".into(), editor.focus_handle(app));
        panel.core.wrap(
            input,
            "roots/path".into(),
            "Enter a folder path",
            TargetKind::TextEntry,
            1,
            self.draft.clone(),
            app,
        )
    }
}

impl DuplicateFinderView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        let state = self.session.view();
        if !self.open
            || !self.mount.is_current()
            || self.host_close_blocked()
            || self.reopening
            || self.admission.is_fenced()
            || state.closed()
            || self.editor_host != self.host.window_id()
            || self.editor.read(cx).has_active_composition()
            || !self
                .report
                .as_ref()
                .is_some_and(|report| state.matches_report(report))
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            visibility: self.visibility.request_revision.load(Ordering::Acquire),
            generation: state.generation(),
            roots: self.roots_revision,
            picker_attempt: self.picker_attempt,
            popout: self.popout,
            busy: state.busy(),
            status: state.status(),
            draft: self.editor.read(cx).value().to_string(),
        })
    }

    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> (Paint, Option<AnyElement>) {
        let prior = self.jump.take();
        let Some(scope) = self.jump_scope(cx) else {
            return (Paint::default(), None);
        };
        let Some(root) = self.root.upgrade() else {
            return (Paint::default(), None);
        };
        let panel = prior
            .filter(|panel| panel.borrow().scope == scope)
            .unwrap_or_else(|| {
                Rc::new(RefCell::new(Panel {
                    scope,
                    core: scoped_jump::ScopedJump::new(
                        "duplicate-finder",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    focus: HashMap::new(),
                    _input_change: cx.subscribe(&self.editor, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    }),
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
                let Some(panel) = &view.jump else {
                    return;
                };
                let mut panel = panel.borrow_mut();
                if panel.core.generation != generation {
                    return;
                }
                let Panel { core, focus, .. } = &mut *panel;
                focus.retain(|name, handle| {
                    frame.has_target(&core.id(name.clone())) || handle.is_focused(window)
                });
                let controller = &mut core.controller;
                let repaint = if window.is_window_active() && view.owns_focus(window, cx) {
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
        self.jump = Some(panel.clone());
        (
            Paint {
                panel: Some(panel),
                draft: Some(draft),
            },
            Some(publisher),
        )
    }

    pub(in crate::gpui_frontend) fn handle_duplicate_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .focus
                .iter()
                .any(|(name, handle)| name != "roots/path" && handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.current(window, cx)
            || !self.focus.contains_focused(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(cx).as_ref() != Some(&panel.scope)
            || (!self.popout
                && self.root.upgrade().is_none_or(|root| {
                    let root = root.read(cx);
                    root.floating_workspace.active_capture().is_some()
                        || root.floating_workspace.focused_window() != Some(FLOATING_KEY)
                        || root.root_menu_or_dialog_open(&window.context_stack())
                }))
        {
            panel.core.controller.retire();
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let Panel { core, focus, .. } = &mut *panel;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain())
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(handle) = focus.get(name)
        {
            handle.focus(window, cx);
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
    fn duplicate_jump_virtual_rows_retire_when_clipped_or_replaced() {
        use gpui_kit::{point, size};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut core = scoped_jump::ScopedJump::new(
            "duplicate-finder",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let measure = |generation, row, height| {
            let mut draft = JumpGeometryDraft::new(generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(240.), px(height)));
            let bounds = Bounds::new(point(px(0.), px(28.)), size(px(88.), px(26.)));
            let meta = TargetMetadata::new(
                scoped_jump::target_id("duplicate-finder", generation, format!("open/{row}")),
                "Open this verified path",
                TargetKind::Button,
                40,
            );
            if let Some(target) = jump_mode::clipped_jump_geometry(meta, bounds, viewport) {
                draft.targets.push(target);
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let full = measure(core.generation, 4, 56.);
        assert!(full.has_target(&core.id("open/4")));
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation, 4, 29.)))
        );
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation, 5, 56.)))
        );
        assert!(core.controller.start(&full));
        assert!(
            core.controller
                .reconcile_frame(Some(&measure(core.generation + 1, 4, 56.)))
        );
    }

    #[::core::prelude::v1::test]
    fn duplicate_jump_rejects_stale_report_host_picker_and_root_input() {
        let scope = Scope {
            mount: 1,
            visibility: 2,
            generation: 3,
            roots: 4,
            picker_attempt: 5,
            popout: false,
            busy: false,
            status: DuplicateFinderStatus::Complete,
            draft: "folder".into(),
        };
        for stale in [
            Scope {
                generation: 2,
                ..scope.clone()
            },
            Scope {
                mount: 2,
                ..scope.clone()
            },
            Scope {
                popout: true,
                ..scope.clone()
            },
            Scope {
                roots: 5,
                ..scope.clone()
            },
            Scope {
                visibility: 1,
                ..scope.clone()
            },
            Scope {
                picker_attempt: 6,
                ..scope.clone()
            },
            Scope {
                draft: "another".into(),
                ..scope.clone()
            },
            Scope {
                busy: true,
                ..scope.clone()
            },
            Scope {
                status: DuplicateFinderStatus::Scanning,
                ..scope.clone()
            },
        ] {
            assert_ne!(scope, stale);
        }
    }
}
