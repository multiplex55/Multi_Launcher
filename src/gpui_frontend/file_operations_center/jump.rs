//! Jump transfers focus to measured controls in the current File Operations mount.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    mount: MountIdentity,
    presentation: Presentation,
    revision: u64,
    review: Option<ReviewGeneration>,
    review_page: usize,
    selected: HashSet<SourceNodeId>,
    alternatives: HashMap<SourceNodeId, String>,
    busy: bool,
    history_request: Option<HistoryTicket>,
    history_busy: bool,
    summaries: Vec<(Option<TransferReceiptId>, ReceiptHealth)>,
    detail: Option<(Option<TransferReceiptId>, ReceiptHealth, bool, bool, usize)>,
    recovery: Vec<(u32, ReceiptEntryStatus, bool, bool)>,
    history_page: usize,
    preview: Option<HistoryTicket>,
    interrupted_preview: Option<InterruptedPreview>,
    interrupted: Vec<TransferReceiptId>,
    jobs: Vec<(
        TransferJobId,
        TransferJobStatus,
        bool,
        Option<TransferReceiptId>,
    )>,
    result_pages: Vec<(u64, usize)>,
    expanded_sources: Vec<u64>,
}

struct Panel {
    scope: Scope,
    offset: Option<Pixels>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    order: Rc<Cell<u64>>,
}

impl Paint {
    fn target_order(&self, name: &str) -> u64 {
        match name {
            "file-operations-rehost" => 0,
            "file-operations-close" => 1,
            _ => self.order.get(),
        }
    }
    fn wrap(
        &self,
        control: impl IntoElement,
        name: String,
        label: &str,
        kind: TargetKind,
        focus: FocusHandle,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return control.into_any_element();
        };
        let order = self.target_order(&name);
        if order >= 2 {
            self.order.set(order + 1);
        }
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.clone(), focus);
        panel
            .core
            .wrap(control, name, label, kind, order, self.draft.clone(), app)
    }

    pub(super) fn button(
        &self,
        enabled: bool,
        name: impl Into<String>,
        label: &str,
        button: Button,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let name = name.into();
        let focus = panel
            .borrow_mut()
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        let button = panel.borrow().core.reserve_button_hint(
            button.track_focus(&focus),
            512,
            self.target_order(&name),
            app,
        );
        self.wrap(button, name, label, TargetKind::Button, focus, app)
    }

    pub(super) fn checkbox(
        &self,
        control: Checkbox,
        name: &str,
        label: &str,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return control.into_any_element();
        };
        let focus = panel
            .borrow_mut()
            .focus
            .entry(name.into())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        self.wrap(
            control.track_focus(&focus).tab_stop(true),
            name.into(),
            label,
            TargetKind::Checkbox,
            focus,
            app,
        )
    }

    pub(super) fn radio(
        &self,
        control: Radio,
        name: &str,
        label: &str,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return control.into_any_element();
        };
        let focus = panel
            .borrow_mut()
            .focus
            .entry(name.into())
            .or_insert_with(|| app.focus_handle())
            .clone();
        self.wrap(
            control.track_focus(&focus),
            name.into(),
            label,
            TargetKind::Selectable,
            focus,
            app,
        )
    }

    pub(super) fn input(
        &self,
        control: impl IntoElement,
        name: String,
        label: &str,
        focus: FocusHandle,
        app: &App,
    ) -> AnyElement {
        self.wrap(control, name, label, TargetKind::TextEntry, focus, app)
    }
}

impl FileOperationsCenterView {
    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.current(self.draft.ticket(self.mount), cx)
            || !self.mounted(window.window_handle().window_id(), self.popout())
            || self.draft.picker.is_some()
            || self.alternatives.values().any(|draft| draft.input.as_ref()
                .is_some_and(|input| input.read(cx).has_active_composition()))
        {
            return None;
        }
        let root = self.root.upgrade()?;
        let snapshot = root
            .read(cx)
            .transfer_jobs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .snapshot();
        let mut result_pages: Vec<_> = self
            .result_pages
            .iter()
            .map(|(id, page)| (id.get(), *page))
            .collect();
        result_pages.sort_unstable();
        let mut expanded_sources: Vec<_> =
            self.expanded_sources.iter().map(|id| id.get()).collect();
        expanded_sources.sort_unstable();
        Some(Scope {
            mount: self.mount,
            presentation: self.presentation,
            revision: self.draft.revision,
            review: self.draft.review.as_ref().map(|r| r.generation()),
            review_page: self.draft.review_page,
            selected: self.selected.clone(),
            alternatives: self.alternatives.iter().filter(|(_, draft)| !draft.value.is_empty())
                .map(|(id, draft)| (*id, draft.value.clone())).collect(),
            busy: self.draft.pending.is_some() || self.reorder_pending,
            history_request: self.history.request,
            history_busy: self.history.busy(),
            summaries: self
                .history
                .summaries
                .iter()
                .map(|s| (s.id, s.health))
                .collect(),
            detail: self.history.detail.as_ref().map(|d| {
                (
                    d.summary.id,
                    d.summary.health,
                    d.trusted_prefix,
                    d.outline_complete,
                    d.entries.len(),
                )
            }),
            recovery: self.history.detail.as_ref().map_or_else(Vec::new, |d| {
                d.entries
                    .iter()
                    .skip(self.history.page * 50)
                    .take(50)
                    .map(|e| {
                        (
                            e.index,
                            e.status,
                            recovery_eligible(d, e, RecoveryVerb::Retry),
                            recovery_eligible(d, e, RecoveryVerb::Undo),
                        )
                    })
                    .collect()
            }),
            history_page: self.history.page,
            preview: self.history.preview.as_ref().map(|(t, _)| *t),
            interrupted_preview: self.history.interrupted_preview.clone(),
            interrupted: self
                .history
                .interrupted
                .iter()
                .map(|row| row.receipt_id)
                .collect(),
            jobs: snapshot
                .active
                .iter()
                .chain(snapshot.queued.iter())
                .chain(snapshot.history.iter())
                .map(|job| (job.id, job.status, job.armed, job.receipt_id))
                .collect(),
            result_pages,
            expanded_sources,
        })
    }

    pub(super) fn prepare_jump(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prior = self.jump.panel.take();
        let Some(scope) = self.jump_scope(window, cx) else {
            self.jump = Paint::default();
            return None;
        };
        let Some(root) = self.root.upgrade() else {
            self.jump = Paint::default();
            return None;
        };
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            old => {
                let focus = old
                    .filter(|p| p.borrow().scope.mount == scope.mount)
                    .map(|p| std::mem::take(&mut p.borrow_mut().focus))
                    .unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope,
                    core: scoped_jump::ScopedJump::new(
                        "file-operations",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    offset: None,
                    focus,
                }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else {
            self.jump = Paint::default();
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
                panel.offset = Some(view.body_scroll.offset().y);
                let Panel { core, focus, .. } = &mut *panel;
                focus.retain(|name, handle| {
                    frame.has_target(&core.id(name.clone())) || handle.is_focused(window)
                });
                let repaint = if window.is_window_active() && view.owns_focus(window, cx) {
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
        self.jump = Paint {
            panel: Some(panel),
            draft: Some(draft),
            order: Rc::new(Cell::new(2)),
        };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_file_operations_jump(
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
                .any(|(name, h)| !name.starts_with("input/") && h.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !window.is_window_active()
            || !self.owns_focus(window, cx)
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(window, cx).as_ref() != Some(&panel.scope)
            || panel.offset != Some(self.body_scroll.offset().y)
            || !self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && checked_active_dialog_owner(window).ok().flatten() == Some(native)
            })
            || !self.popout()
                && self.root.upgrade().is_none_or(|root| {
                    let root = root.read(cx);
                    root.floating_workspace.active_capture().is_some()
                        || root.floating_workspace.focused_window() != Some(KEY)
                        || root.root_menu_or_dialog_open(&window.context_stack())
                })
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
                .extend(core.controller.held_owned_vkeys.drain());
        });
        if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|f| f.generation == core.generation && f.has_target(&id))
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
    fn file_operations_jump_scope_retires_on_mount_review_page_or_history_change() {
        let scope = Scope {
            mount: MountIdentity {
                generation: 1,
                session_epoch: 2,
            },
            presentation: Presentation::Attached,
            revision: 3,
            review: None,
            review_page: 0,
            selected: HashSet::new(),
            alternatives: HashMap::new(),
            busy: false,
            history_request: None,
            history_busy: false,
            summaries: Vec::new(),
            detail: None,
            recovery: Vec::new(),
            history_page: 0,
            preview: None,
            interrupted_preview: None,
            interrupted: Vec::new(),
            jobs: Vec::new(),
            result_pages: Vec::new(),
            expanded_sources: Vec::new(),
        };
        assert_ne!(
            scope,
            Scope {
                mount: MountIdentity {
                    generation: 2,
                    session_epoch: 2
                },
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                revision: 4,
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                review_page: 1,
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                history_page: 1,
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                history_busy: true,
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                expanded_sources: vec![10],
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                presentation: Presentation::Native,
                ..scope.clone()
            }
        );
    }
}
