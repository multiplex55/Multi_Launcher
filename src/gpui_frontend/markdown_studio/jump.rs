use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    mount: u64,
    epoch: u64,
    revision: Option<u64>,
    selection: std::ops::Range<usize>,
    mode: ViewMode,
    expanded: bool,
    review: Option<outline_moves::ReviewId>,
    pending: bool,
    exporting: bool,
    popout: bool,
}

struct Panel {
    scope: Scope,
    offset: Rc<Cell<Option<(Pixels, Pixels, Pixels)>>>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    order: Rc<Cell<u64>>,
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        self.button_with(button, name, label, enabled, app, |button| button)
    }

    pub(super) fn button_with<E: IntoElement>(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        app: &App,
        decorate: impl FnOnce(Button) -> E,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return decorate(button).into_any_element();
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
            decorate(button),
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

    pub(super) fn source(
        &self,
        input: impl IntoElement,
        source: &Entity<TextareaState>,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return input.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel
            .focus
            .insert("input/source".into(), source.focus_handle(app));
        panel.core.wrap_filling(
            input,
            "input/source".into(),
            "Markdown source",
            TargetKind::TextEntry,
            self.next_order(),
            self.draft.clone(),
            app,
        )
    }
}

impl Studio {
    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.mounted(window.window_handle().window_id(), self.popout)
            || self.busy()
            || self.admission.is_fenced()
            || self.authoring_menu.is_some()
            || self.source.read(cx).has_active_composition()
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            epoch: self.document_epoch,
            revision: self.document.as_ref()?.revision(),
            selection: self.source.read(cx).selected_range(),
            mode: self.mode,
            expanded: self.outline_expanded,
            review: self
                .outline_stamp(window)
                .and_then(|s| self.outline_moves.review(&s).map(|(_, id, _)| id)),
            pending: self.pending(),
            exporting: self.export.is_some(),
            popout: self.popout,
        })
    }
    pub(super) fn prepare_jump(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prior = std::mem::take(&mut self.jump).panel;
        let Some(scope) = self.jump_scope(window, cx) else {
            return None;
        };
        let Some(root) = self.root.upgrade() else {
            return None;
        };
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            previous => {
                let focus = previous
                    .filter(|panel| panel.borrow().scope.mount == scope.mount)
                    .map(|panel| std::mem::take(&mut panel.borrow_mut().focus))
                    .unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope,
                    offset: Default::default(),
                    core: scoped_jump::ScopedJump::new(
                        "markdown-studio",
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
        let offset = panel.borrow().offset.clone();
        offset.set(None);
        let outline_scroll = self.outline_scroll.clone();
        let workspace_scroll = self.workspace_scroll.clone();
        let preview_scroll = self.preview_scroll.clone();
        self.jump = Paint {
            order: Default::default(),
            panel: Some(panel),
            draft: Some(draft),
        };
        Some(
            div()
                .absolute()
                .size(px(0.))
                .child(
                    canvas(
                        move |_, _, _| {
                            offset.set(Some((
                                outline_scroll.offset().y,
                                workspace_scroll.offset().y,
                                preview_scroll.offset().y,
                            )))
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size(px(0.)),
                )
                .child(publisher)
                .into_any_element(),
        )
    }

    pub(in crate::gpui_frontend) fn handle_markdown_jump(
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
        if !self.input_owner_current(window, cx)
            || window.has_active_dialog(cx)
            || !self.focus.contains_focused(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(window, cx).as_ref() != Some(&panel.scope)
            || panel.offset.get()
                != Some((
                    self.outline_scroll.offset().y,
                    self.workspace_scroll.offset().y,
                    self.preview_scroll.offset().y,
                ))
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
    fn markdown_jump_retires_for_selection_revision_view_review_or_remount() {
        let scope = Scope {
            mount: 1,
            epoch: 2,
            revision: Some(3),
            selection: 0..0,
            mode: ViewMode::Split,
            expanded: true,
            review: None,
            pending: false,
            exporting: false,
            popout: false,
        };
        for stale in [
            Scope {
                mount: 2,
                ..scope.clone()
            },
            Scope {
                epoch: 3,
                ..scope.clone()
            },
            Scope {
                revision: Some(4),
                ..scope.clone()
            },
            Scope {
                selection: 0..1,
                ..scope.clone()
            },
            Scope {
                mode: ViewMode::Preview,
                ..scope.clone()
            },
            Scope {
                expanded: false,
                ..scope.clone()
            },
            Scope {
                pending: true,
                ..scope.clone()
            },
            Scope {
                exporting: true,
                ..scope.clone()
            },
            Scope {
                popout: true,
                ..scope.clone()
            },
        ] {
            assert!(scope != stale);
        }
    }

    #[::core::prelude::v1::test]
    fn markdown_jump_outline_clipping_retires_measured_heading() {
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let mut core = scoped_jump::ScopedJump::new(
            "markdown-studio",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let heading = core.id("studio-outline-heading-34");
        let measure = |generation, y| {
            let mut draft = JumpGeometryDraft::new(generation);
            let bounds = Bounds::new(point(px(0.), px(y)), size(px(160.), px(36.)));
            let clip = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(100.)));
            let meta =
                TargetMetadata::new(heading.clone(), "Outline heading", TargetKind::Button, 1);
            if let Some(t) = jump_mode::clipped_jump_geometry(meta, bounds, clip) {
                draft.targets.push(t);
            }
            draft.finish(None, &[], &Default::default(), metrics)
        };
        let visible = measure(core.generation, 2.);
        let clipped = measure(core.generation, 99.);
        assert!(visible.has_target(&heading));
        assert!(!clipped.has_target(&heading));
        assert!(core.controller.start(&visible));
        assert!(core.controller.reconcile_frame(Some(&clipped)));
        assert!(!core.controller.is_active());
    }
}
