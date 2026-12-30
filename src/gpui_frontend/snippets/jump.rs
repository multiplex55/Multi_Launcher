//! Jump projects the current surface onto existing focus handles. It never
//! invokes an action or reads snippet text into a target label.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};

#[derive(PartialEq, Eq)]
enum Surface {
    Browse {
        filter: String,
        tags: Vec<String>,
    },
    Editor {
        instance: u64,
        revealed: bool,
        hidden: bool,
        prompted: bool,
        tags: Vec<String>,
    },
    Removal {
        instance: u64,
        index: usize,
    },
}

impl Surface {
    fn allows(&self, name: &str) -> bool {
        let confirmation = matches!(name, "remove-confirm" | "remove-cancel");
        matches!(self, Self::Removal { .. }) == confirmation
    }
}

#[derive(PartialEq, Eq)]
struct Scope {
    mount: floating_workspace::MountIdentity,
    generation: u64,
    lifecycle: u64,
    diagnostic: bool,
    surface: Surface,
}

pub(super) struct Jump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    controls: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<HashMap<TargetId, FocusHandle>>,
    blur: Option<Subscription>,
    pub(super) scroll: ScrollHandle,
    offsets: Rc<std::cell::Cell<Option<(Pixels, Pixels)>>>,
}

impl Jump {
    pub(super) fn new(controller: JumpModeController) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("snippets", controller),
            scope: None,
            draft: None,
            controls: Default::default(),
            targets: Default::default(),
            blur: None,
            scroll: ScrollHandle::new(),
            offsets: Default::default(),
        }
    }
    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.offsets = Default::default();
        self.draft = None;
        self.targets.borrow_mut().clear();
    }

    fn wrap(
        &self,
        name: &str,
        focus: FocusHandle,
        element: impl IntoElement,
        kind: TargetKind,
        app: &App,
    ) -> AnyElement {
        if self.draft.is_none()
            || !self
                .scope
                .as_ref()
                .is_some_and(|scope| scope.surface.allows(name))
        {
            return element.into_any_element();
        }
        let mut targets = self.targets.borrow_mut();
        // Fields and list rows render in nested RenderOnce components, after
        // the footer is constructed. Keep its visual traversal order last.
        let order = match name {
            "save" | "reload" => u64::MAX - 2,
            "preview" | "close" => u64::MAX - 1,
            "cancel-edit" => u64::MAX,
            _ => targets.len() as u64,
        };
        targets.insert(self.core.id(name), focus);
        self.core.wrap(
            element,
            name.into(),
            name,
            kind,
            order,
            self.draft.clone(),
            app,
        )
    }

    pub(super) fn button(
        &self,
        name: &str,
        enabled: bool,
        focus: Option<&FocusHandle>,
        button: Button,
        app: &App,
    ) -> AnyElement {
        let handle = focus.cloned().unwrap_or_else(|| {
            self.controls
                .borrow_mut()
                .entry(name.to_owned())
                .or_insert_with(|| app.focus_handle())
                .clone()
        });
        let button = button.track_focus(&handle);
        if !enabled {
            return button.into_any_element();
        }
        self.wrap(name, handle, button, TargetKind::Button, app)
    }

    pub(super) fn input(
        &self,
        name: &str,
        focus: FocusHandle,
        input: impl IntoElement,
        app: &App,
    ) -> AnyElement {
        self.wrap(name, focus, input, TargetKind::TextEntry, app)
    }

    pub(super) fn checkbox(&self, name: &str, checkbox: Checkbox, app: &App) -> AnyElement {
        let focus = self
            .controls
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| app.focus_handle())
            .clone();
        let checkbox = checkbox.track_focus(&focus);
        self.wrap(name, focus, checkbox, TargetKind::Checkbox, app)
    }

    pub(super) fn selector<E: IntoElement>(
        &self,
        name: &str,
        button: Button,
        app: &App,
        menu: impl FnOnce(Button) -> E,
    ) -> AnyElement {
        let focus = self
            .controls
            .borrow_mut()
            .entry(name.to_owned())
            .or_insert_with(|| app.focus_handle())
            .clone();
        let button = button.track_focus(&focus);
        self.wrap(name, focus, menu(button), TargetKind::ComboBox, app)
    }

    pub(super) fn publisher(
        &self,
        outer: ScrollHandle,
        cx: &mut Context<SnippetsView>,
    ) -> Option<AnyElement> {
        let slot = self.core.frame.clone();
        let offsets = self.offsets.clone();
        let inner = self.scroll.clone();
        let publisher = self.core.publish(
            self.draft.clone()?,
            cx,
            move |view, frame, window, cx, changed| {
                if !Rc::ptr_eq(&slot, &view.jump.core.frame) {
                    return;
                }
                let active = window.is_window_active() && view.contains_focus(window, cx);
                let controller = &mut view.jump.core.controller;
                let repaint = if !active {
                    controller.retire()
                } else {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                };
                if repaint {
                    cx.notify();
                }
            },
        );
        Some(
            div()
                .absolute()
                .size(px(0.))
                .child(
                    canvas(
                        move |_, _, _| {
                            offsets.set(Some((inner.offset().y, outer.offset().y)));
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
}

impl SnippetsView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.rehosting
            || self.loading
            || self.pending
            || self.preview_pending
            || self.preview_child.is_some()
            || self.cold_popout
            || self.admission.is_fenced()
        {
            return None;
        }
        let surface = if let Some(review) = &self.removal {
            if review.generation != self.generation
                || !Arc::ptr_eq(&self.rows, &review.snapshot)
                || self.rows.get(review.index) != Some(&review.entry)
            {
                return None;
            }
            Surface::Removal {
                instance: review.instance,
                index: review.index,
            }
        } else if let Some(edit) = &self.edit {
            if !edit_is_current(edit, self.generation, &self.rows, edit.instance) {
                return None;
            }
            Surface::Editor {
                instance: edit.instance,
                revealed: edit.revealed,
                hidden: edit.hidden,
                prompted: edit.prompt_for_fields,
                tags: edit.tags.clone(),
            }
        } else {
            Surface::Browse {
                filter: self.filter.read(cx).value().to_string(),
                tags: self.selected_tags.clone(),
            }
        };
        Some(Scope {
            mount: self.floating_mount_identity(),
            generation: self.generation,
            lifecycle: self.preview_lifecycle,
            diagnostic: self.diagnostic.is_some(),
            surface,
        })
    }

    pub(super) fn begin_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let scope = self.jump_scope(cx);
        if scope != self.jump.scope {
            self.jump.invalidate();
            self.jump.controls.borrow_mut().clear();
            self.jump.scope = scope;
            self.jump.blur = Some(cx.on_focus_out(&self.focus, window, |view, _, _, cx| {
                if view.jump.core.controller.retire() {
                    cx.notify();
                }
            }));
        }
        self.jump.targets.borrow_mut().clear();
        self.jump.draft = self
            .jump
            .scope
            .as_ref()
            .and_then(|_| self.jump.core.begin());
    }

    pub(in crate::gpui_frontend) fn handle_snippets_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let current = self.jump.scope.is_some()
            && self.jump.scope == self.jump_scope(cx)
            && self.contains_focus(window, cx)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && host::HostAuthority::capture(self, window, cx).is_some()
            && scoped_jump::host_matches(
                self.native,
                self.host == window.window_handle(),
                true,
                window.is_window_active(),
                receipt,
            )
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                self.popout
                    || (root.floating_workspace.active_capture().is_none()
                        && root.floating_workspace.is_mounted(
                            self.floating_workspace_key,
                            self.floating_mount_identity(),
                        ))
            })
            && self.jump.offsets.get()
                == Some((
                    self.jump.scroll.offset().y,
                    self.active_outer_scroll().offset().y,
                ))
            && transfer::controls(self).is_ok_and(|controls| {
                !controls.into_iter().any(|(_, state)| match state {
                    transfer::EditorState::Input(input) => input.read(cx).has_active_composition(),
                    transfer::EditorState::Textarea(input) => {
                        input.read(cx).has_active_composition()
                    }
                })
            });
        let core = &mut self.jump.core;
        if !current {
            if core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode);
        });
        let focus = result
            .selected_target
            .as_ref()
            .filter(|id| {
                frame.as_ref().is_some_and(|frame| {
                    frame.generation == core.generation && frame.has_target(id)
                })
            })
            .and_then(|id| self.jump.targets.borrow().get(id).cloned());
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
            cx.notify();
        } else if retired || result.repaint {
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn snippet_browser_jump_removal_is_exclusive_and_replacement_invalidates_hints() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let review = |mount: &utility_mount::MountReceipt, instance| Scope {
            mount: floating_mount_identity(mount),
            generation: 3,
            lifecycle: 4,
            diagnostic: false,
            surface: Surface::Removal { instance, index: 2 },
        };
        let scope = review(&mount, 1);
        for name in ["remove-cancel", "remove-confirm"] {
            assert!(scope.surface.allows(name));
        }
        for name in [
            "rehost", "filter", "edit-2", "remove-2", "save", "add", "close",
        ] {
            assert!(!scope.surface.allows(name));
        }
        assert!(scope != review(&mount, 2));
        let next = owner.attach();
        assert!(!mount.is_current());
        assert!(scope != review(&next, 1));
        let list = Surface::Browse {
            filter: String::new(),
            tags: Vec::new(),
        };
        assert!(!list.allows("remove-confirm"));
        assert!(list.allows("remove-2"));
    }

    #[::core::prelude::v1::test]
    fn snippet_browser_jump_measures_only_removal_buttons_and_focus_does_not_commit() {
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, view) = app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| {
                    let mut view = SnippetsView::new(
                        window,
                        cx,
                        WeakEntity::new_invalid(),
                        None,
                        Arc::new(RestartAdmission::default()),
                        PathBuf::new(),
                        JumpModeController::new(true, Default::default(), Default::default()),
                    );
                    view.open = true;
                    let mut entry = new_snippet();
                    entry.alias = "Masked".into();
                    entry.text = "unpublished content".into();
                    entry.hide_contents = true;
                    view.rows = Arc::new(vec![entry.clone()]);
                    view.removal = Some(RemovalReview {
                        snapshot: view.rows.clone(),
                        generation: view.generation,
                        index: 0,
                        entry,
                        instance: 1,
                    });
                    view
                })
            })
            .unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let focus = {
                let jump = &view.read(cx).jump;
                let slot = jump.core.frame.borrow();
                let frame = slot.as_ref().unwrap();
                let id = jump.core.id("remove-confirm");
                assert_eq!(frame.target_ids().len(), 2);
                assert!(frame.has_target(&id));
                assert!(frame.has_target(&jump.core.id("remove-cancel")));
                jump.targets.borrow()[&id].clone()
            };
            focus.focus(window, cx);
            let view = view.read(cx);
            assert!(view.removal_confirm_focus.is_focused(window));
            assert!(view.removal.is_some() && !view.pending);
            assert_eq!(view.rows.len(), 1);
        });
    }
}
