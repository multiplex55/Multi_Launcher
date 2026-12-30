//! Explorer Tabs Jump targets move focus. The controls retain their actions.
use super::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    mount: MountIdentity,
    host: WindowId,
    native: Option<NativeWindow>,
    popout: bool,
    visibility: u64,
    revision: u64,
    draft_revision: u64,
    draft: Draft,
    baseline: Option<SavedFolderList>,
    lists: Vec<SavedFolderList>,
    decision: Option<Replacement>,
    picker: Option<(
        u64,
        SharedString,
        Option<(u64, Vec<FolderEntry>)>,
        Option<usize>,
        Option<String>,
    )>,
    busy: bool,
    notice: Option<String>,
    run: Option<(
        u64,
        bool,
        bool,
        bool,
        FolderListRunSnapshot,
        Option<ExplorerTabsReport>,
    )>,
}

struct Panel {
    scope: Scope,
    offsets: Option<(Pixels, Pixels)>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
    maximum: usize,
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
        name: impl Into<String>,
        label: &str,
        order: u64,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| enabled) else {
            return button.into_any_element();
        };
        let name = name.into();
        let order = order + 1;
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let button =
            panel
                .core
                .reserve_button_hint(button.track_focus(&focus), panel.maximum, order, cx);
        panel.core.wrap(
            button,
            name,
            label,
            TargetKind::Button,
            order,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn presentation(
        &self,
        button: Button,
        focus: FocusHandle,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let button = button.track_focus(&focus);
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|panel| enabled && panel.borrow().scope.picker.is_none())
        else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let name = "presentation".to_owned();
        panel.focus.insert(name.clone(), focus);
        let button = panel.core.reserve_button_hint(button, panel.maximum, 0, cx);
        panel.core.wrap(
            button,
            name,
            "Change window presentation",
            TargetKind::Button,
            0,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn field(
        &self,
        field: impl IntoElement,
        name: &str,
        label: &str,
        order: u64,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return field.into_any_element();
        };
        let name = format!("input/{name}");
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.clone(), focus);
        panel.core.wrap(
            field,
            name,
            label,
            TargetKind::TextEntry,
            order + 1,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn selectable(
        &self,
        button: Button,
        name: String,
        label: &str,
        order: u64,
        cx: &App,
    ) -> AnyElement {
        let Some(panel) = &self.panel else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let button = panel.core.reserve_button_hint(
            button.track_focus(&focus),
            panel.maximum,
            order + 1,
            cx,
        );
        panel.core.wrap(
            button,
            name,
            label,
            TargetKind::Selectable,
            order + 1,
            self.draft.clone(),
            cx,
        )
    }

    pub(super) fn result(
        &self,
        button: Button,
        index: usize,
        label: &str,
        order: u64,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        let button = button
            .track_focus(&focus)
            .w_full()
            .min_w(px(0.))
            .h(px(PICKER_ROW_HEIGHT))
            .overflow_hidden();
        let content = if let Some(panel) = &self.panel {
            let name = format!("result/{index}");
            let mut panel = panel.borrow_mut();
            panel.focus.insert(name.clone(), focus);
            let button = panel
                .core
                .reserve_button_hint(button, panel.maximum, order + 1, cx);
            panel.core.wrap(
                button,
                name,
                label,
                TargetKind::Selectable,
                order + 1,
                self.draft.clone(),
                cx,
            )
        } else {
            button.into_any_element()
        };
        // Stretch the Jump geometry wrapper across the same row as the button.
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w(px(0.))
            .h(px(PICKER_ROW_HEIGHT))
            .overflow_hidden()
            .child(content)
            .into_any_element()
    }
}

impl ExplorerTabsView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || self.rehosting
            || !self.mount_receipt.is_current()
            || self.admission.is_fenced()
            || self.editor.name.read(cx).has_active_composition()
            || self
                .editor
                .folders
                .iter()
                .any(|field| field.read(cx).has_active_composition())
            || self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.query.read(cx).has_active_composition())
        {
            return None;
        }
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let host_current = if self.popout {
            root.explorer_tabs_host.popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host && popup.native == self.native
            })
        } else {
            root.root_window
                .is_some_and(|host| host.window_id() == self.host)
                && root.floating_workspace.is_mounted(KEY, self.mount)
                && root.floating_workspace.focused_window() == Some(KEY)
                && root.floating_workspace.active_capture().is_none()
                && root.root_visibility.active.load(Ordering::Acquire)
                && root.root_visibility.visible.load(Ordering::Acquire)
        };
        if !host_current {
            return None;
        }
        Some(Scope {
            mount: self.mount,
            host: self.host,
            native: self.native,
            popout: self.popout,
            visibility: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            revision: self.revision,
            draft_revision: self.draft_revision,
            draft: self.editor.draft(cx),
            baseline: self.editor.baseline.clone(),
            lists: self
                .store
                .as_ref()
                .map_or_else(Vec::new, |store| store.lists().to_vec()),
            decision: self.editor.decision.0,
            picker: self.picker.as_ref().map(|picker| {
                (
                    picker.incarnation,
                    picker.query.read(cx).value(),
                    picker
                        .snapshot
                        .as_ref()
                        .map(|snapshot| (snapshot.version(), snapshot.entries().to_vec())),
                    picker.selected,
                    picker.error.clone(),
                )
            }),
            busy: self.loading || self.saving || self.starting,
            notice: self.notice.clone(),
            run: self.run.as_ref().map(|run| {
                (
                    run.id,
                    run.active,
                    run.cancelling,
                    run.failed,
                    run.snapshot.clone(),
                    run.report.clone(),
                )
            }),
        })
    }

    fn jump_offsets(&self) -> (Pixels, Pixels) {
        (
            self.body_scroll.offset().y,
            self.picker.as_ref().map_or(px(0.), |picker| {
                picker.scroll.0.borrow().base_handle.offset().y
            }),
        )
    }

    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prior = std::mem::take(&mut self.jump).panel;
        let root = self.root.upgrade()?;
        if !root.read(cx).search_jump_mode.enabled() {
            return None;
        }
        let scope = self.jump_scope(cx)?;
        let maximum = 1 + if self.picker.is_some() {
            3 + self.picker_matches(cx).len()
        } else if self.editor.decision.0.is_some() {
            3
        } else {
            9 + scope.lists.len() * 3 + self.editor.folders.len() * 4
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
                    offsets: None,
                    focus,
                    maximum,
                    core: scoped_jump::ScopedJump::new(
                        "explorer-tabs",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let draft = panel.borrow().core.begin()?;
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
        };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_explorer_tabs_jump(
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
        let host_current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            scoped_jump::host_matches(
                self.native,
                self.host == window.window_handle().window_id(),
                self.popout
                    || (root.root_visibility.active.load(Ordering::Acquire)
                        && root.root_visibility.visible.load(Ordering::Acquire)),
                window.is_window_active(),
                receipt,
            ) && if self.popout {
                root.explorer_tabs_host.popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == self.host && popup.native == self.native
                })
            } else {
                root.floating_workspace.is_mounted(KEY, self.mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace.active_capture().is_none()
                    && !root.root_menu_or_dialog_open(&window.context_stack())
            }
        });
        if !host_current
            || !self.current(self.receipt(), window, cx)
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.owns_focus(window, cx)
            || self.jump_scope(cx).as_ref() != Some(&panel.scope)
            || panel.offsets != Some(self.jump_offsets())
        {
            panel.core.controller.retire();
            let consumed = scoped_jump::consume_owned_held(&mut panel.core.controller, receipt);
            let _ = self.root.update(cx, |root, _| {
                root.search_jump_mode
                    .held_owned_vkeys
                    .extend(panel.core.controller.held_owned_vkeys.drain());
            });
            cx.notify();
            return consumed;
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

    struct EmptyView;

    impl Render for EmptyView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn test_scope(host: WindowId) -> Scope {
        Scope {
            mount: MountIdentity {
                generation: 1,
                session_epoch: 1,
            },
            host,
            native: None,
            popout: false,
            visibility: 1,
            revision: 2,
            draft_revision: 3,
            draft: Draft {
                name: "Draft".into(),
                folders: vec!["C:\\example".into()],
            },
            baseline: None,
            lists: Vec::new(),
            decision: None,
            picker: None,
            busy: false,
            notice: None,
            run: None,
        }
    }

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn saved_folder_buttons_fill_the_same_fixed_row_with_and_without_jump() {
        use multi_launcher::settings::{HintAlphabet, JumpModeChord};

        struct Rows;
        impl Render for Rows {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let core = scoped_jump::ScopedJump::new(
                    "explorer-tabs",
                    JumpModeController::new(
                        true,
                        JumpModeChord::default(),
                        HintAlphabet::default(),
                    ),
                );
                let jump = Paint {
                    draft: core.begin(),
                    panel: Some(Rc::new(RefCell::new(Panel {
                        scope: test_scope(window.window_handle().window_id()),
                        offsets: None,
                        core,
                        focus: HashMap::new(),
                        maximum: 8,
                    }))),
                };
                let mut rows = div().flex().flex_col().w(px(300.));
                for (mode, paint) in [Paint::default(), jump].into_iter().enumerate() {
                    for (index, label) in
                        ["A".to_owned(), "Long".repeat(40)].into_iter().enumerate()
                    {
                        let id = mode * 2 + index;
                        let button = Button::new(("picker", id))
                            .small()
                            .label(label.clone())
                            .debug_selector(move || format!("picker-{id}"));
                        rows = rows.child(paint.result(
                            button,
                            index,
                            &label,
                            index as u64 + 3,
                            cx.focus_handle(),
                            cx,
                        ));
                    }
                }
                rows
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let host = app.open_window(size(px(400.), px(200.)), |_, _| Rows);
        let mut visual = gpui_test::VisualTestContext::from_window(host.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        for selector in ["picker-0", "picker-1", "picker-2", "picker-3"] {
            let bounds = visual.debug_bounds(selector).unwrap();
            assert_eq!(bounds.size, size(px(300.), px(PICKER_ROW_HEIGHT)));
        }
    }

    #[::core::prelude::v1::test]
    fn jump_scope_retires_on_draft_picker_decision_and_mount_changes() {
        let mut app = gpui_test::TestAppContext::single();
        let host = app.open_window(size(px(400.), px(300.)), |_, _| EmptyView);
        let scope = test_scope(host.window_id());
        let mut changed = scope.clone();
        changed.mount.generation += 1;
        assert!(scope != changed);
        changed = scope.clone();
        changed.visibility += 1;
        assert!(scope != changed);
        changed = scope.clone();
        changed.draft.folders[0].push('x');
        assert!(scope != changed);
        changed = scope.clone();
        changed.decision = Some(Replacement::New);
        assert!(scope != changed);
        changed = scope.clone();
        changed.picker = Some((4, "query".into(), None, None, None));
        assert!(scope != changed);
    }
}
