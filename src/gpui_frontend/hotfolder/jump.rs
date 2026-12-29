//! Measured Hot Folder targets can only move focus. Each control still owns activation.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    receipt: Receipt,
    revision: Option<u64>,
    blocked: bool,
    paused: bool,
    preview: Option<(u64, u64)>,
    delete: bool,
    clear: Option<Receipt>,
    editor: Option<(u64, u64)>,
    launcher: Option<bool>,
    macros: Option<bool>,
}

impl Scope {
    fn can_save(&self) -> bool {
        !self.blocked
            && self
                .editor
                .is_some_and(|(expected, _)| self.revision == Some(expected))
    }
}

struct Panel {
    scope: Scope,
    offsets: Option<(Pixels, Pixels)>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Default)]
pub(super) struct Paint {
    order: Cell<u64>,
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn can_save(&self) -> bool {
        self.panel
            .as_ref()
            .is_some_and(|panel| panel.borrow().scope.can_save())
    }

    pub(super) fn button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        app: &mut App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let order = self.next_order();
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

    fn next_order(&self) -> u64 {
        let order = self.order.get();
        self.order.set(order + 1);
        order
    }
    pub(super) fn input(
        &self,
        field: &Entity<InputState>,
        label: &'static str,
        app: &App,
    ) -> AnyElement {
        let input = Input::new(field).aria_label(label);
        let Some(panel) = &self.panel else {
            return input.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let name = format!("input/{label}");
        panel.focus.insert(name.clone(), field.focus_handle(app));
        panel.core.wrap(
            input,
            name,
            label,
            TargetKind::TextEntry,
            self.next_order(),
            self.draft.clone(),
            app,
        )
    }
}

impl HotFolderView {
    fn jump_offsets(&self) -> (Pixels, Pixels) {
        (self.body_scroll.offset().y, self.rules_scroll.offset().y)
    }
    pub(super) fn launcher_current(&self, cx: &App) -> bool {
        self.launcher_picker.as_ref().is_some_and(|picker| {
            picker.receipt == self.receipt()
                && self
                    .launcher_snapshot(cx)
                    .is_some_and(|live| Arc::ptr_eq(&live, &picker.snapshot))
        })
    }
    pub(super) fn macros_current(&self, cx: &App) -> bool {
        self.macro_picker.as_ref().is_some_and(|picker| {
            picker.receipt == self.receipt()
                && self
                    .macro_document(cx)
                    .is_some_and(|live| Arc::ptr_eq(&live, &picker.document))
        })
    }
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open || self.pending.is_some() || self.admission.is_fenced() {
            return None;
        }
        if let Some(e) = &self.editor
            && [
                &e.name,
                &e.prefix,
                &e.suffix,
                &e.glob,
                &e.extensions,
                &e.interval,
                &e.observations,
                &e.timeout,
            ]
            .iter()
            .any(|input| input.read(cx).has_active_composition())
        {
            return None;
        }
        Some(Scope {
            receipt: self.receipt(),
            revision: self.snapshot.as_ref().map(|s| s.revision),
            blocked: self.snapshot.as_ref().is_none_or(|s| s.is_write_blocked()),
            paused: self.paused,
            preview: self
                .preview
                .as_ref()
                .map(|p| (p.request_id, p.resulting_revision)),
            delete: self.delete_confirmation.is_some(),
            clear: self.clear_confirmation,
            editor: self.editor.as_ref().map(|e| (e.expected_revision, e.edits)),
            launcher: self
                .launcher_picker
                .as_ref()
                .map(|_| self.launcher_current(cx)),
            macros: self.macro_picker.as_ref().map(|_| self.macros_current(cx)),
        })
    }
    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prior = std::mem::take(&mut self.jump).panel;
        let Some(scope) = self.jump_scope(cx) else {
            return None;
        };
        let Some(root) = self.root.upgrade() else {
            return None;
        };
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            previous => {
                let focus = previous
                    .filter(|panel| panel.borrow().scope.receipt.mount == scope.receipt.mount)
                    .map(|panel| std::mem::take(&mut panel.borrow_mut().focus))
                    .unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope,
                    offsets: None,
                    core: scoped_jump::ScopedJump::new(
                        "hotfolder",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    focus,
                }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else {
            return None;
        };
        let generation = panel.borrow().core.generation;
        let publisher = panel.borrow().core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let Some(panel) = &view.jump.panel else {
                    return;
                };
                let mut panel = panel.borrow_mut();
                if panel.core.generation != generation {
                    return;
                }
                panel.offsets = Some(view.jump_offsets());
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
        self.jump = Paint {
            order: Cell::new(0),
            panel: Some(panel),
            draft: Some(draft),
        };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_hotfolder_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = &self.jump.panel else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .focus
                .iter()
                .any(|(name, handle)| !name.starts_with("input/") && handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.current(panel.scope.receipt, window, cx)
            || !self.can_publish(window, cx)
            || window.has_active_dialog(cx)
            || !self.focus.contains_focused(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(cx).as_ref() != Some(&panel.scope)
            || panel.offsets != Some(self.jump_offsets())
            || (self.root.upgrade().is_none_or(|root| {
                let root = root.read(cx);
                root.floating_workspace.active_capture().is_some()
                    || root.floating_workspace.focused_window() != Some(KEY)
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

    fn editor_scope() -> Scope {
        Scope {
            receipt: Receipt {
                mount: MountIdentity {
                    generation: 42,
                    session_epoch: 9,
                },
                generation: 3,
            },
            revision: Some(7),
            blocked: false,
            paused: false,
            preview: None,
            delete: false,
            clear: None,
            editor: Some((7, 1)),
            launcher: None,
            macros: None,
        }
    }

    #[::core::prelude::v1::test]
    fn hotfolder_jump_excludes_disabled_and_stale_save() {
        let disabled = scoped_jump::ScopedJump::new(
            "hotfolder",
            JumpModeController::new(false, Default::default(), Default::default()),
        );
        assert!(disabled.begin().is_none());
        assert!(!Paint::default().can_save());
        let scope = editor_scope();
        assert!(scope.can_save());
        assert!(
            !Scope {
                blocked: true,
                ..scope.clone()
            }
            .can_save()
        );
        assert!(
            !Scope {
                revision: Some(8),
                ..scope.clone()
            }
            .can_save()
        );
        assert!(
            !Scope {
                revision: None,
                ..scope.clone()
            }
            .can_save()
        );
        assert!(
            !Scope {
                editor: None,
                ..scope
            }
            .can_save()
        );
    }

    #[::core::prelude::v1::test]
    fn hotfolder_jump_remount_draft_picker_and_confirmation_invalidate_hints() {
        let scope = editor_scope();
        let mut rehosted = scope.clone();
        rehosted.receipt.mount.session_epoch += 1;
        assert!(rehosted != scope);
        let mut replaced = scope.clone();
        replaced.receipt.mount.generation += 1;
        assert!(replaced != scope);
        assert!(
            Scope {
                editor: Some((7, 2)),
                ..scope.clone()
            } != scope
        );
        assert!(
            Scope {
                clear: Some(scope.receipt),
                ..scope.clone()
            } != scope
        );
        assert!(
            Scope {
                preview: Some((3, 8)),
                ..scope.clone()
            } != scope
        );
        assert!(
            Scope {
                launcher: Some(true),
                ..scope.clone()
            } != Scope {
                launcher: Some(false),
                ..scope
            }
        );
    }
}
