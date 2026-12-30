//! Measured ZIP targets transfer focus only. Activation stays with the original control.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scope {
    mount: u64,
    visibility: u64,
    picker_attempt: u64,
    popout: bool,
    mode: Mode,
    mode_epoch: u64,
    extract: ExtractRevision,
    create: CreateRevision,
    preview: Option<ExtractPreviewId>,
    issues_generation: u64,
    issues_expanded: bool,
    reviewed: bool,
    busy: bool,
    filter: SharedString,
    sorted: bool,
    edits: u64,
}

pub(super) fn entry_name(id: ArchiveEntryId) -> String {
    format!("entry/{}/{}", id.revision().get(), id.ordinal())
}

struct Panel {
    scope: Scope,
    offsets: Option<(Pixels, Pixels, Pixels)>,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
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

    pub(super) fn checkbox(
        &self,
        control: Checkbox,
        name: String,
        label: &str,
        order: u64,
        disabled: bool,
        app: &mut App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| !disabled) else {
            return control.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle())
            .clone();
        panel.core.wrap(
            control.track_focus(&focus).tab_stop(true),
            name,
            label,
            TargetKind::Checkbox,
            order,
            self.draft.clone(),
            app,
        )
    }
    pub(super) fn field(
        &self,
        control: impl IntoElement,
        name: String,
        label: &str,
        order: u64,
        handle: FocusHandle,
        disabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| !disabled) else {
            return control.into_any_element();
        };
        let mut panel = panel.borrow_mut();
        panel.focus.insert(name.clone(), handle);
        let kind = match name.as_str() {
            "output" | "issues" => TargetKind::Selectable,
            "issues-toggle" => TargetKind::Button,
            _ => TargetKind::TextEntry,
        };
        panel
            .core
            .wrap(control, name, label, kind, order, self.draft.clone(), app)
    }
}
impl ZipExtractorView {
    fn jump_offsets(&self) -> (Pixels, Pixels, Pixels) {
        match self.mode {
            Mode::Extract => (
                self.body_scroll.offset().y,
                self.catalog_scroll.0.borrow().base_handle.offset().y,
                self.issue_viewport.scroll.offset().y,
            ),
            Mode::Create => {
                let (body, rows) = self.create_draft.scroll_offsets();
                (body, rows, px(0.0))
            }
        }
    }

    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || self.host_close_blocked()
            || self.admission.is_fenced()
            || self.input_host != self.host.window_id()
            || match self.mode {
                Mode::Extract => {
                    self.inputs.filter.read(cx).has_active_composition()
                        || self.inputs.destination.read(cx).has_active_composition()
                }
                Mode::Create => self.create_draft.composing(cx),
            }
        {
            return None;
        }
        let extract = self.session.snapshot();
        if !self.issue_viewport.matches(extract.plan_issues.as_ref()) {
            return None;
        }
        let preview = extract.preview.as_ref().map(|p| p.id);
        Some(Scope {
            mount: self.mount.generation(),
            visibility: self.visibility.request_revision.load(Ordering::Acquire),
            picker_attempt: self.picker_attempt,
            popout: self.popout,
            mode: self.mode,
            mode_epoch: self.mode_epoch,
            extract: extract.revision,
            create: self.creation.snapshot().revision,
            preview,
            issues_generation: self.issue_viewport.generation,
            issues_expanded: self.issue_viewport.expanded,
            reviewed: preview
                .is_some_and(|id| self.acknowledged.is_some_and(|ack| ack.matches(id))),
            busy: self.operation_busy(),
            filter: self.inputs.filter.read(cx).value(),
            sorted: self.sort_by_name,
            edits: self.create_draft.edits,
        })
    }
    pub(super) fn prepare_jump(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prior = std::mem::take(&mut self.jump).panel;
        let Some(scope) = self.jump_scope(cx) else {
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
                    offsets: None,
                    core: scoped_jump::ScopedJump::new(
                        "zip-extractor",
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
                panel.offsets = Some(view.jump_offsets());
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
        self.jump = Paint {
            panel: Some(panel),
            draft: Some(draft),
        };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_zip_jump(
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
        if !self.current(window, cx)
            || !self.focus.contains_focused(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self.jump_scope(cx).as_ref() != Some(&panel.scope)
            || panel.offsets != Some(self.jump_offsets())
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
    use super::super::tests::{archive_fixture, settle};
    use super::*;
    use multi_launcher::platform::app_data::AppDataRoot;

    #[::core::prelude::v1::test]
    fn zip_jump_retire_on_repreview_mode_roundtrip_or_remount() {
        let (fixture, source) = archive_fixture();
        let profile =
            AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open(source).unwrap();
        let destination = fixture.path().join("output");
        session.set_destination(Some(destination.clone())).unwrap();
        settle(&mut session);
        let revision = session.snapshot().revision;
        session.preview(revision).unwrap();
        settle(&mut session);
        let scope = Scope {
            mount: 1,
            visibility: 1,
            picker_attempt: 0,
            popout: false,
            mode: Mode::Extract,
            mode_epoch: 1,
            extract: revision,
            create: ArchiveCreateSession::default().snapshot().revision,
            preview: Some(session.snapshot().preview.unwrap().id),
            issues_generation: 0,
            issues_expanded: false,
            reviewed: false,
            busy: false,
            filter: "".into(),
            sorted: false,
            edits: 0,
        };
        session.preview(revision).unwrap();
        settle(&mut session);
        assert_eq!(session.snapshot().revision, revision);
        assert_ne!(
            scope,
            Scope {
                preview: Some(session.snapshot().preview.unwrap().id),
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                mode: Mode::Create,
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                mode_epoch: 3,
                ..scope.clone()
            }
        );
        assert_ne!(
            scope,
            Scope {
                mount: 2,
                ..scope.clone()
            }
        );
        assert!(!destination.exists());
        session.close();
    }
}
