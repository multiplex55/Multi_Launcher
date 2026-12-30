//! Jump focuses measured Downloads Triage controls. Actions remain explicit.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    host: WindowId,
    native: Option<NativeWindow>,
    popout: bool,
    visibility: u64,
    generation: u64,
    revision: u64,
    page: usize,
    skipped_page: usize,
    filter: Filter,
    group: Group,
    sort: RowSort,
    query: String,
    now: Option<i64>,
    visible: Vec<usize>,
    selected: Option<usize>,
    recycle: BTreeSet<usize>,
    confirmation: Option<(u64, u64, usize, Vec<EntrySnapshot>)>,
    rename: Option<(InspectReceipt, String)>,
    verified: BTreeSet<(usize, usize)>,
    status: String,
    notices: (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
    suggestion: Option<PathBuf>,
    busy: (bool, bool, bool, bool),
}

struct Panel {
    scope: Scope,
    mount: utility_mount::MountReceipt,
    scan: Option<Arc<Scan>>,
    offsets: Option<(Pixels, Pixels, Pixels)>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

fn same_scan(left: Option<&Arc<Scan>>, right: Option<&Arc<Scan>>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => Arc::ptr_eq(left, right),
        (None, None) => true,
        _ => false,
    }
}

impl Panel {
    fn matches(
        &self,
        scope: Option<&Scope>,
        mount: &utility_mount::MountReceipt,
        scan: Option<&Arc<Scan>>,
        offsets: (Pixels, Pixels, Pixels),
    ) -> bool {
        scope == Some(&self.scope)
            && self.mount.matches(mount)
            && self.mount.is_current()
            && same_scan(self.scan.as_ref(), scan)
            && self.offsets == Some(offsets)
    }

    fn allows(&self, name: &str) -> bool {
        if self.scope.confirmation.is_some() {
            name.starts_with("recycle/")
        } else if self.scope.rename.is_some() {
            name.starts_with("rename/") || name == "input/rename"
        } else {
            !name.starts_with("recycle/") && !name.starts_with("rename/") && name != "input/rename"
        }
    }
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
        app: &App,
    ) -> AnyElement {
        let name = name.into();
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|panel| enabled && panel.borrow().allows(&name))
        else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        let button = panel
            .core
            .reserve_button_hint(button.track_focus(&focus), 512, order, app);
        let kind = if name.starts_with("row/") && name.ends_with("/recycle") {
            TargetKind::Checkbox
        } else if name.starts_with("row/")
            || name.starts_with("filter/")
            || name.starts_with("group/")
            || name.starts_with("sort/")
        {
            TargetKind::Selectable
        } else {
            TargetKind::Button
        };
        panel
            .core
            .wrap(button, name, label, kind, order, self.draft.clone(), app)
    }

    pub(super) fn fixed_button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        order: u64,
        enabled: bool,
        focus: &FocusHandle,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|panel| enabled && panel.borrow().allows(name))
        else {
            return button.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.into(), focus.clone());
        let button = panel
            .core
            .reserve_button_hint(button.track_focus(focus), 512, order, app);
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

    pub(super) fn field(
        &self,
        control: impl IntoElement,
        input: &Entity<InputState>,
        name: &str,
        label: &str,
        order: u64,
        app: &App,
    ) -> AnyElement {
        let name = format!("input/{name}");
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|panel| panel.borrow().allows(&name))
        else {
            return control.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.clone(), input.focus_handle(app));
        panel.core.wrap(
            control,
            name,
            label,
            TargetKind::TextEntry,
            order,
            self.draft.clone(),
            app,
        )
    }
}

impl DownloadsTriageView {
    fn jump_offsets(&self, cx: &App) -> Option<(Pixels, Pixels, Pixels)> {
        let root = self.root.upgrade()?;
        let outer = if self.presentation.popout {
            px(0.)
        } else {
            root.read(cx).root_scroll.offset().y
        };
        Some((outer, self.body_scroll.offset().y, self.scroll.offset().y))
    }

    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.open
            || self.admission.is_fenced()
            || self.presentation.rehosting
            || self.picker.is_some()
            || !self.presentation.mount.is_current()
            || self.presentation.host != Some(window.window_handle())
            || self
                .search
                .as_ref()
                .is_some_and(|input| input.read(cx).has_active_composition())
            || self
                .rename_edit
                .as_ref()
                .is_some_and(|(_, input)| input.read(cx).has_active_composition())
        {
            return None;
        }
        let root = self.root.upgrade()?;
        Some(Scope {
            host: window.window_handle().window_id(),
            native: self.presentation.native,
            popout: self.presentation.popout,
            visibility: root
                .read(cx)
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            generation: self.generation,
            revision: self.selection_revision,
            page: self.page,
            skipped_page: self.skipped_page,
            filter: self.filter,
            group: self.group,
            sort: self.sort,
            query: self.query_text.clone(),
            now: self.now,
            visible: self.visible(),
            selected: self.selected,
            recycle: self.recycle_selected.clone(),
            confirmation: self
                .recycle_confirmation
                .as_ref()
                .map(|c| (c.generation, c.revision, c.page, c.entries.clone())),
            rename: self
                .rename_edit
                .as_ref()
                .map(|(receipt, input)| (receipt.clone(), input.read(cx).value().to_string())),
            verified: self.verified_pairs.clone(),
            status: self.status.clone(),
            notices: (
                self.inspect_error.clone(),
                self.zip_error.clone(),
                self.mutation_notice.clone(),
                self.presentation.error.clone(),
            ),
            suggestion: self.suggestion.clone(),
            busy: (
                self.cancellation.is_some(),
                self.mutation.is_some(),
                self.inspect_cancel.is_some(),
                self.changing_root,
            ),
        })
    }

    pub(super) fn prepare_jump(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prior = self.jump.panel.take();
        let Some(root) = self.root.upgrade() else {
            self.jump = Paint::default();
            return None;
        };
        if !root.read(cx).search_jump_mode.enabled() {
            self.jump = Paint::default();
            return None;
        }
        let Some(scope) = self.jump_scope(window, cx) else {
            self.jump = Paint::default();
            return None;
        };
        let panel = match prior {
            Some(panel)
                if panel.borrow().scope == scope
                    && panel.borrow().mount.matches(&self.presentation.mount)
                    && same_scan(panel.borrow().scan.as_ref(), self.scan.as_ref()) =>
            {
                panel
            }
            old => {
                let focus = old
                    .filter(|p| {
                        p.borrow().mount.matches(&self.presentation.mount)
                            && same_scan(p.borrow().scan.as_ref(), self.scan.as_ref())
                    })
                    .map(|p| std::mem::take(&mut p.borrow_mut().focus))
                    .unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope,
                    mount: self.presentation.mount.clone(),
                    scan: self.scan.clone(),
                    offsets: None,
                    core: scoped_jump::ScopedJump::new(
                        "downloads-triage",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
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
                panel.offsets = view.jump_offsets(cx);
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

    pub(in crate::gpui_frontend) fn handle_downloads_triage_jump(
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
        let root = self.root.upgrade();
        let current_host = root.as_ref().is_some_and(|root| {
            let root = root.read(cx);
            root.downloads_triage
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
                && self.current_native(root, window).is_some()
                && (self.presentation.popout
                    || (root.floating_workspace.active_capture().is_none()
                        && !root.root_menu_or_dialog_open(&window.context_stack())))
        });
        if !window.is_window_active()
            || !self.owns_focus(window, cx)
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !current_host
            || !self.jump_offsets(cx).is_some_and(|offsets| {
                panel.matches(
                    self.jump_scope(window, cx).as_ref(),
                    &self.presentation.mount,
                    self.scan.as_ref(),
                    offsets,
                )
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

    fn scope() -> Scope {
        Scope {
            host: WindowId::from(1),
            native: None,
            popout: false,
            visibility: 1,
            generation: 2,
            revision: 3,
            page: 0,
            skipped_page: 0,
            filter: Filter::All,
            group: Group::Type,
            sort: RowSort::Name,
            query: String::new(),
            now: None,
            visible: vec![4, 8],
            selected: Some(4),
            recycle: BTreeSet::from([4]),
            confirmation: None,
            rename: None,
            verified: BTreeSet::new(),
            status: String::new(),
            notices: (None, None, None, None),
            suggestion: None,
            busy: (false, false, false, false),
        }
    }

    #[::core::prelude::v1::test]
    fn jump_rejects_changed_rows_review_and_scroll() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let scope = scope();
        let offsets = (px(0.), px(0.), px(10.));
        let panel = Panel {
            scope: scope.clone(),
            mount: mount.clone(),
            scan: None,
            offsets: Some(offsets),
            core: scoped_jump::ScopedJump::new(
                "downloads-triage",
                JumpModeController::new(true, Default::default(), Default::default()),
            ),
            focus: HashMap::new(),
        };
        assert!(panel.matches(Some(&scope), &mount, None, offsets));
        assert!(!panel.matches(
            Some(&Scope {
                visible: vec![8, 4],
                ..scope.clone()
            }),
            &mount,
            None,
            offsets
        ));
        assert!(!panel.matches(
            Some(&Scope {
                revision: 4,
                ..scope.clone()
            }),
            &mount,
            None,
            offsets
        ));
        assert!(!panel.matches(
            Some(&Scope {
                page: 1,
                ..scope.clone()
            }),
            &mount,
            None,
            offsets
        ));
        assert!(!panel.matches(
            Some(&Scope {
                recycle: BTreeSet::new(),
                ..scope.clone()
            }),
            &mount,
            None,
            offsets
        ));
        assert!(!panel.matches(Some(&scope), &mount, None, (px(0.), px(0.), px(11.))));
        let replacement = owner.attach();
        assert!(!panel.matches(Some(&scope), &replacement, None, offsets));
        assert!(!panel.matches(Some(&scope), &mount, None, offsets));
    }

    #[::core::prelude::v1::test]
    fn recycle_confirmation_owns_only_its_controls() {
        let panel = Panel {
            scope: Scope {
                confirmation: Some((2, 3, 0, Vec::new())),
                ..scope()
            },
            mount: utility_mount::MountOwner::default().attach(),
            scan: None,
            offsets: None,
            core: scoped_jump::ScopedJump::new(
                "downloads-triage",
                JumpModeController::new(true, Default::default(), Default::default()),
            ),
            focus: HashMap::new(),
        };
        assert!(panel.allows("recycle/confirm"));
        assert!(!panel.allows("row/4/select"));
        assert!(!panel.allows("action/recycle"));
        assert!(!panel.allows("input/search"));
    }
}
