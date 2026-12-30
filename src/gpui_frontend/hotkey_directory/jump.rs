//! Jump transfers focus only. Selection and executable actions retain their own checks.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    mount: u64,
    visibility: u64,
    request: u64,
    publication: Option<u64>,
    sort: DirectorySort,
    refreshing: bool,
    navigation_waiting: bool,
    query: String,
    scroll: gpui::Point<gpui::Pixels>,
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
    pub(super) fn filter(&self, input: &Entity<InputState>, cx: &App) -> AnyElement {
        let field = Input::new(input).aria_label("Search shortcuts");
        let Some(panel) = &self.panel else {
            return field.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert("filter".into(), input.focus_handle(cx));
        panel.core.wrap(
            field,
            "filter".into(),
            "Filter",
            TargetKind::TextEntry,
            1,
            self.draft.clone(),
            cx,
        )
    }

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
        let button = button.track_focus(focus).tab_stop(enabled).disabled(!enabled);
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.to_owned(), focus.clone());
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

impl DirectoryView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open || !self.mount.is_current() || self.rehosting {
            return None;
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        if root.restart_admission.is_fenced() { return None; }
        Some(Scope {
            mount: self.mount.generation(),
            visibility: root.root_visibility
                .request_revision
                .load(Ordering::Acquire),
            request: self.request,
            publication: self.snapshot.as_ref().map(Snapshot::publication),
            sort: self.sort,
            refreshing: self.refreshing,
            navigation_waiting: self.navigation_waiting,
            query: self.input.read(cx).value().to_string(),
            scroll: self.rows_scroll.offset(),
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
                        "hotkey-directory",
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

    pub(in crate::gpui_frontend) fn handle_hotkey_directory_jump(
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
                .any(|(name, handle)| name != "filter" && handle.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.mounted(window.window_handle().window_id(), self.popout)
            || !window.is_window_active()
            || !self.owns_focus(window, cx)
            || self.input.read(cx).has_active_composition()
            || window.has_active_prompt() || window.has_active_dialog(cx)
            || !scoped_jump::host_matches(
                self.native,
                checked_native_window(window).ok().flatten() == self.native,
                true, window.is_window_active(), receipt,
            )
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
    use super::{DirectorySort, Scope};
    use gpui_kit::{point, px};

    fn scope() -> Scope {
        Scope {
            mount: 1, visibility: 2, request: 3, publication: Some(4),
            sort: DirectorySort::Owner, refreshing: false, navigation_waiting: false,
            query: String::new(), scroll: point(px(0.), px(0.)),
        }
    }

    #[::core::prelude::v1::test]
    fn toolbar_jump_scope_is_retired_when_sort_busy_or_mount_changes() {
        let original = scope();
        let mut changed = scope();
        assert!(original == changed);
        changed.sort = DirectorySort::Status;
        assert!(original != changed);
        changed = scope();
        changed.refreshing = true;
        assert!(original != changed);
        changed = scope();
        changed.navigation_waiting = true;
        assert!(original != changed);
        changed = scope();
        changed.mount += 1;
        assert!(original != changed);
    }
}
