//! Ordinary editor Jump never invokes an action or commits property edits.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use multi_launcher::settings::MkMacroPropertiesPreferences;

#[derive(Clone)]
struct Scope {
    mount: utility_mount::MountReceipt,
    revision: Arc<()>,
    table: Arc<()>,
    selection: Arc<()>,
    selected: Option<u64>,
    filter: String,
    collapsed: std::collections::BTreeSet<u64>,
    preferences: MkMacroPropertiesPreferences,
    pending: bool,
    refresh: bool,
    loaded: bool,
    save: bool,
}

impl Scope {
    fn matches(&self, other: &Self) -> bool {
        self.mount.is_current()
            && self.mount.matches(&other.mount)
            && Arc::ptr_eq(&self.revision, &other.revision)
            && Arc::ptr_eq(&self.table, &other.table)
            && Arc::ptr_eq(&self.selection, &other.selection)
            && self.selected == other.selected
            && self.filter == other.filter
            && self.collapsed == other.collapsed
            && self.preferences == other.preferences
            && self.pending == other.pending
            && self.refresh == other.refresh
            && self.loaded == other.loaded
            && self.save == other.save
    }
}

type Offsets = [Point<Pixels>; 3];

struct Panel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
    offsets: Option<Offsets>,
}

#[derive(Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<Panel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    order: Cell<u64>,
}

impl Paint {
    pub(super) fn handle(&self, name: &str, app: &App) -> Option<FocusHandle> {
        Some(
            self.panel
                .as_ref()?
                .borrow_mut()
                .focus
                .entry(name.into())
                .or_insert_with(|| app.focus_handle().tab_stop(true))
                .clone(),
        )
    }

    pub(super) fn button(
        &self,
        button: Button,
        name: impl Into<String>,
        label: &str,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let name = name.into();
        let Some(handle) = self.handle(&name, app).filter(|_| enabled) else {
            return button.into_any_element();
        };
        let kind = if name.starts_with("macro/") {
            TargetKind::Action
        } else if name.starts_with("group/") {
            TargetKind::Selectable
        } else {
            TargetKind::Button
        };
        self.target(
            button.track_focus(&handle),
            name,
            label,
            kind,
            Some(handle),
            app,
        )
    }

    pub(super) fn target(
        &self,
        element: impl IntoElement,
        name: impl Into<String>,
        label: &str,
        kind: TargetKind,
        focus: Option<FocusHandle>,
        app: &App,
    ) -> AnyElement {
        let (Some(panel), Some(handle)) = (&self.panel, focus) else {
            return element.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let name = name.into();
        panel.focus.insert(name.clone(), handle);
        let order = self.order.get();
        self.order.set(order + 1);
        panel
            .core
            .wrap(element, name, label, kind, order, self.draft.clone(), app)
    }
}

impl Manager {
    fn jump_offsets(&self) -> Offsets {
        [
            self.list_scroll.offset(),
            self.property_scroll.offset(),
            self.step_body_scroll.offset(),
        ]
    }

    fn jump_scope(&self, window: &Window, cx: &App) -> Option<Scope> {
        if !self.live(&self.mount, window)
            || self.field_host != window.window_handle().window_id()
            || !self.authoring_unblocked(cx)
            || self.child != Child::None
            || self.step_drag.is_some()
            || self.package_panel.is_some()
            || self.playback_hotkey.is_some()
            || self.invocation_parameters.is_some()
            || self.marker_menu.owns_focus(window, cx)
            || self.find_contains_focus(window, cx)
            || self.signature_editor.owns_focus(window, cx)
            || self.description.read(cx).has_active_composition()
            || self
                .fields
                .iter()
                .chain(self.step_rows.values().flat_map(|row| row.fields.iter()))
                .any(|field| field.read(cx).has_active_composition())
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.clone(),
            revision: self.draft.revision().clone(),
            table: self.step_table_epoch.clone(),
            selection: self.step_selection_epoch.clone(),
            selected: self.selected,
            filter: self.fields[FILTER].read(cx).value().to_string(),
            collapsed: self.collapsed_folders.clone(),
            preferences: self.property_presentation.preferences.clone(),
            pending: self.preserves_numeric_text(cx),
            refresh: self.can_refresh_environment(cx),
            loaded: self.baseline.is_some(),
            save: self.save_enabled(cx),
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
            Some(panel) if panel.borrow().scope.matches(&scope) => panel,
            old => {
                let focus = old
                    .filter(|p| p.borrow().scope.mount.matches(&scope.mount))
                    .map(|p| std::mem::take(&mut p.borrow_mut().focus))
                    .unwrap_or_default();
                Rc::new(RefCell::new(Panel {
                    scope,
                    core: scoped_jump::ScopedJump::new(
                        "mkmacro",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    focus,
                    offsets: None,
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
            order: Cell::new(0),
        };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_mkmacro_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(panel) = self.jump.panel.clone() else {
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
        if cx.has_active_drag()
            || !window.is_window_active()
            || !self.owns_focus(window, cx)
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || panel.offsets != Some(self.jump_offsets())
            || !self
                .jump_scope(window, cx)
                .is_some_and(|scope| panel.scope.matches(&scope))
            || !self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && checked_active_dialog_owner(window).ok().flatten() == Some(native)
            })
            || !self.popout
                && self.root.upgrade().is_none_or(|root| {
                    let root = root.read(cx);
                    root.floating_workspace.active_capture().is_some()
                        || root.floating_workspace.focused_window() != Some(FLOATING_KEY)
                        || !root
                            .floating_workspace
                            .mounted_identity(FLOATING_KEY)
                            .is_some_and(|mount| self.floating_mount_is_current(mount))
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
            if let Some(key) = step_target(name) {
                self.jump_to_step(key, window, cx);
            } else {
                handle.focus(window, cx);
            }
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

fn step_target(name: &str) -> Option<(u64, u64)> {
    let (owner, step) = name.strip_prefix("step/")?.split_once('/')?;
    Some((owner.parse().ok()?, step.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mkmacro_jump_rejects_replaced_document_table_selection_and_host() {
        let owner = utility_mount::MountOwner::default();
        let scope = Scope {
            mount: owner.attach(),
            revision: Arc::new(()),
            table: Arc::new(()),
            selection: Arc::new(()),
            selected: Some(3),
            filter: String::new(),
            collapsed: Default::default(),
            preferences: Default::default(),
            pending: false,
            refresh: true,
            loaded: true,
            save: false,
        };
        assert!(scope.matches(&scope.clone()));
        assert!(!scope.matches(&Scope {
            save: true,
            ..scope.clone()
        }));
        assert!(!scope.matches(&Scope {
            loaded: false,
            ..scope.clone()
        }));
        assert!(!scope.matches(&Scope {
            revision: Arc::new(()),
            ..scope.clone()
        }));
        assert!(!scope.matches(&Scope {
            table: Arc::new(()),
            ..scope.clone()
        }));
        assert!(!scope.matches(&Scope {
            selection: Arc::new(()),
            ..scope.clone()
        }));
        assert!(!scope.matches(&Scope {
            filter: "x".into(),
            ..scope.clone()
        }));
        assert!(!scope.matches(&Scope {
            pending: true,
            ..scope.clone()
        }));
        owner.retire();
        assert!(!scope.matches(&scope));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_jump_only_step_numbers_select_rows() {
        assert_eq!(step_target("step/1/2"), Some((1, 2)));
        for name in ["macro/1", "fold/1/2", "input/1", "step/1/2/3", "step/1"] {
            assert_eq!(step_target(name), None);
        }
    }
}
