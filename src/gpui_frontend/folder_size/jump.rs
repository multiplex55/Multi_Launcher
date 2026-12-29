//! Folder Size Jump only transfers focus. File effects still require activation.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    mount: u64,
    visibility: u64,
    generation: u64,
    root: Option<ExplicitDirectoryRoot>,
    picker_attempt: u64,
    popout: bool,
    recursive: bool,
    status: FolderSizeSessionStatus,
    report: report::JumpScope,
}

pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn enabled_if(&self, enabled: bool) -> Self {
        if enabled {
            self.clone()
        } else {
            Self::default()
        }
    }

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

    pub(super) fn tracked(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        order: u64,
        focus: &FocusHandle,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return element.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.into(), focus.clone());
        panel.core.wrap(
            element,
            name.into(),
            label,
            TargetKind::Button,
            order,
            self.draft.clone(),
            app,
        )
    }
}

impl FolderSizeView {
    fn jump_scope(&self) -> Option<Scope> {
        let state = self.session.view();
        if !self.open
            || !self.mount.is_current()
            || self.picker
            || self.staging
            || self.rehosting
            || self.effect_pending
            || self.admission.is_fenced()
            || self.report_ui.menu.is_some()
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            visibility: self.visibility.request_revision.load(Ordering::Acquire),
            generation: state.generation(),
            root: self.root_choice.clone(),
            picker_attempt: self.picker_attempt,
            popout: self.popout,
            recursive: self.recursive,
            status: state.status(),
            report: self.report_ui.jump_scope(),
        })
    }

    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> (Paint, Option<AnyElement>) {
        let prior = self.jump.take();
        let Some(scope) = self.jump_scope() else {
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
                        "folder-size",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    focus: HashMap::new(),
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

    pub(in crate::gpui_frontend) fn handle_folder_size_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = self.jump.clone() else {
            return false;
        };
        let mut panel = panel.borrow_mut();
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel
                .focus
                .iter()
                .any(|(_, handle)| handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        self.sync_report();
        if !self.gesture_current(window, cx)
            || !self.focus.contains_focused(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope().as_ref() != Some(&panel.scope)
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
