//! Jump transfers focus only. Selection and executable actions retain their own checks.
use super::*;
use multi_launcher::file_lock::{FileLockInspection, FileLockSessionView};
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    mount: u64,
    visibility: u64,
    generation: u64,
    picker_attempt: u64,
    status: FileLockSessionStatus,
    selected: Option<ProcessKey>,
    file: Option<PathBuf>,
    submitted: Option<(PathBuf, u64)>,
    scroll: gpui::Point<gpui::Pixels>,
    inspection: Option<Snapshot>,
}
struct Snapshot(Arc<FileLockInspection>);
impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

pub(super) struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Default)]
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
        focus: &FocusHandle,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let button = button.track_focus(focus).tab_stop(true).disabled(!enabled);
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.to_owned(), focus.clone());
        let button = panel.core.reserve_button_hint(
            button,
            multi_launcher::file_lock::MAX_REPORTED_FILE_USERS + 8,
            order,
            app,
        );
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
}

impl FileLockView {
    fn jump_scope(&self, state: &FileLockSessionView) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.host_close_blocked()
            || self.staging
            || self.admission.is_fenced()
            || state.status() == FileLockSessionStatus::Closed
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            visibility: self.visibility.request_revision.load(Ordering::Acquire),
            generation: state.generation(),
            picker_attempt: self.picker_attempt,
            status: state.status(),
            selected: self.selected,
            file: self.selected_file.clone(),
            submitted: self.submitted.clone(),
            scroll: self.rows_scroll.offset(),
            inspection: state.inspection().cloned().map(Snapshot),
        })
    }

    pub(super) fn prepare_jump(
        &mut self,
        state: &FileLockSessionView,
        cx: &mut Context<Self>,
    ) -> (Paint, Option<AnyElement>) {
        let prior = self.jump.take();
        let Some(scope) = self.jump_scope(state) else {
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
                        "file-lock",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    focus: HashMap::new(),
                }))
            });
        panel.borrow_mut().focus.clear();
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

    pub(in crate::gpui_frontend) fn handle_file_lock_jump(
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
                .any(|(_, handle)| handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.current(window, cx)
            || !self.focus.contains_focused(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(&self.session.view()).as_ref() != Some(&panel.scope)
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
