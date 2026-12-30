//! Focus-only targets for the Studio and its independently hosted viewer.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    pub mount: u64,
    pub host: WindowId,
    pub popout: bool,
    pub document: viewer::ViewerDocument,
    pub mode: ViewMode,
    pub viewer: Option<gpui::EntityId>,
    pub pending: bool,
    pub dirty: bool,
    pub visibility: u64,
}

#[derive(Default)]
pub(super) struct Jump {
    scope: Option<Scope>,
    core: Option<scoped_jump::ScopedJump>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    focus: RefCell<HashMap<&'static str, FocusHandle>>,
}

impl Jump {
    pub fn begin<T: 'static>(
        &mut self,
        kind: &'static str,
        scope: Option<Scope>,
        root: &WeakEntity<RootWindow>,
        cx: &mut Context<T>,
        owner: fn(&mut T) -> &mut Jump,
        focused: fn(&T, &Window, &App) -> bool,
    ) -> Option<AnyElement> {
        self.draft = None;
        if self.scope.as_ref().map(|s| (s.host, s.mount))
            != scope.as_ref().map(|s| (s.host, s.mount))
        {
            self.focus.get_mut().clear();
        }
        if self.scope != scope {
            self.scope = scope;
            self.core = None;
        }
        self.scope.as_ref()?;
        let root = root.upgrade()?;
        let core = self.core.get_or_insert_with(|| {
            scoped_jump::ScopedJump::new(kind, root.read(cx).search_jump_mode.fresh())
        });
        core.controller.sync_configuration();
        let draft = core.begin()?;
        self.draft = Some(draft.clone());
        let generation = core.generation;
        Some(
            core.publish(draft, cx, move |view, frame, window, cx, changed| {
                let active = window.is_window_active() && focused(view, window, cx);
                let Some(core) = owner(view)
                    .core
                    .as_mut()
                    .filter(|core| core.generation == generation)
                else {
                    return;
                };
                let repaint = if active {
                    core.controller.reconcile_frame(Some(frame))
                        || (changed && core.controller.is_active() && frame.matches_active_session)
                } else {
                    core.controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            }),
        )
    }

    pub fn bind(&self, button: Button, name: &'static str, enabled: bool, app: &App) -> Button {
        let Some(core) = self
            .core
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return button;
        };
        let mut focus = self.focus.borrow_mut();
        let handle = focus.entry(name).or_insert_with(|| app.focus_handle());
        core.reserve_button_hint(button.track_focus(handle), 40, 40, app)
    }

    pub fn bind_focus(&self, button: Button, name: &'static str, focus: &FocusHandle, enabled: bool, app: &App) -> Button {
        self.focus.borrow_mut().insert(name, focus.clone());
        self.bind(button.track_focus(focus), name, enabled, app)
    }

    pub fn wrap(
        &self,
        element: impl IntoElement,
        name: &'static str,
        label: &str,
        order: u64,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(core) = self.core.as_ref().filter(|_| enabled) else {
            return element.into_any_element();
        };
        core.wrap(
            element,
            name.into(),
            label,
            TargetKind::Button,
            order,
            self.draft.clone(),
            app,
        )
    }

    pub fn button(
        &self,
        button: Button,
        name: &'static str,
        label: &str,
        order: u64,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        self.wrap(
            self.bind(button, name, enabled, app),
            name,
            label,
            order,
            enabled,
            app,
        )
    }

    pub fn source(
        &self,
        input: impl IntoElement,
        editor: &Entity<TextareaState>,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        let Some(core) = self
            .core
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return input.into_any_element();
        };
        self.focus
            .borrow_mut()
            .insert("source", editor.focus_handle(cx));
        core.wrap_filling(
            input,
            "source".into(),
            "Diagram source editor",
            TargetKind::TextEntry,
            100,
            self.draft.clone(),
            cx,
        )
    }

    pub fn key<T: 'static>(
        &mut self,
        scope: Option<Scope>,
        allowed: bool,
        receipt: PhysicalKeydown,
        root: &WeakEntity<RootWindow>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> bool {
        let Some(core) = self.core.as_mut() else {
            return false;
        };
        if !allowed
            || scope.is_none()
            || scope != self.scope
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            if core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self
                .focus
                .borrow()
                .iter()
                .any(|(&name, handle)| name != "source" && handle.is_focused(window))
        {
            return true;
        }
        if !core.controller.should_process_key_down(receipt) {
            return false;
        }
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = root.update(cx, |root, _| {
            root.search_jump_mode
                .held_owned_vkeys
                .extend(core.controller.held_owned_vkeys.drain())
        });
        if let Some(id) = result.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
            && let Some(handle) = self.focus.borrow().get(name.as_str())
        {
            handle.focus(window, cx);
        }
        if retired || result.repaint {
            cx.notify();
            window.refresh();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn diagram_jump_changes_scope_for_host_document_mode_and_dirty_decision() {
        let document = RenderDocumentIdentity::fresh();
        let basis = Scope {
            mount: 1,
            host: WindowId::from(1),
            popout: false,
            document: viewer::ViewerDocument::Visual {
                document: document.clone(),
                revision: 2,
            },
            mode: ViewMode::Visual,
            viewer: None,
            pending: false,
            dirty: false,
            visibility: 4,
        };
        for stale in [
            Scope {
                mount: 2,
                ..basis.clone()
            },
            Scope {
                host: WindowId::from(2),
                ..basis.clone()
            },
            Scope {
                popout: true,
                ..basis.clone()
            },
            Scope {
                document: viewer::ViewerDocument::Visual {
                    document,
                    revision: 3,
                },
                ..basis.clone()
            },
            Scope {
                mode: ViewMode::Split,
                ..basis.clone()
            },
            Scope {
                pending: true,
                ..basis.clone()
            },
            Scope {
                dirty: true,
                ..basis.clone()
            },
            Scope {
                visibility: 5,
                ..basis.clone()
            },
        ] {
            assert_ne!(basis, stale);
        }
    }

    #[::core::prelude::v1::test]
    fn diagram_jump_clipping_and_viewer_transfer_retire_the_previous_hint_set() {
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        for (surface, name, kind) in [
            ("diagram-studio", "source", TargetKind::TextEntry),
            ("diagram-viewer", "diagram-viewer-fit", TargetKind::Button),
        ] {
            let mut core = scoped_jump::ScopedJump::new(
                surface,
                JumpModeController::new(true, Default::default(), Default::default()),
            );
            let measure = |generation, height| {
                let mut draft = JumpGeometryDraft::new(generation);
                let viewport = Bounds::new(point(px(0.), px(0.)), size(px(280.), px(height)));
                let bounds = Bounds::new(point(px(0.), px(36.)), size(px(180.), px(30.)));
                let meta = TargetMetadata::new(
                    scoped_jump::target_id(surface, generation, name),
                    name,
                    kind,
                    0,
                );
                if let Some(target) = jump_mode::clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(target);
                }
                draft.finish(None, &[], &Default::default(), metrics)
            };
            let full = measure(core.generation, 70.);
            assert!(full.has_target(&core.id(name)));
            assert!(core.controller.start(&full));
            assert!(
                core.controller
                    .reconcile_frame(Some(&measure(core.generation, 37.)))
            );
            assert!(core.controller.start(&full));
            assert!(
                core.controller
                    .reconcile_frame(Some(&measure(core.generation + 1, 70.)))
            );
        }
    }
}

impl DiagramStudio {
    pub(super) fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.busy()
            || self.inline_label_active()
            || self.visual.connector_tool_active()
            || self.visual.minimap_active()
            || self.source_split_active()
            || self.editor_camera.structural_capture_active()
            || self.source.read(cx).has_active_composition()
            || !self.diagram_editor_rehost_ready(cx)
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            host: self.host.window_id(),
            popout: self.popout,
            document: viewer::document_key(self)?,
            mode: self.mode,
            viewer: self.viewer.as_ref().map(Entity::entity_id),
            pending: self.pending(),
            dirty: self.visual_properties_dirty(cx),
            visibility: self
                .root
                .upgrade()?
                .read(cx)
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        })
    }

    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scope = self.jump_scope(cx);
        self.jump.begin(
            "diagram-studio",
            scope,
            &self.root,
            cx,
            |studio| &mut studio.jump,
            Self::owns_focus,
        )
    }

    pub(in crate::gpui_frontend) fn handle_diagram_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let allowed = self.focus.contains_focused(window, cx)
            && self.input_owner_current(window, cx)
            && !self.visual_property_focused(window, cx)
            && !self.visual_export_color_focused(window, cx)
            && !self.mermaid_color_focused(window, cx)
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.floating_workspace.active_capture().is_none()
                        && !root.root_menu_or_dialog_open(&window.context_stack())
                }));
        let scope = self.jump_scope(cx);
        self.jump
            .key(scope, allowed, receipt, &self.root, window, cx)
    }
}
