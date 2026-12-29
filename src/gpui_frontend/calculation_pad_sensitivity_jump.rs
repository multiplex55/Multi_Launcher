//! Focus-only transport. Actions, including cancellation and clipboard writes,
//! remain owned by the original button listeners.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(PartialEq)]
struct Scope {
    mount: u64,
    native: bool,
    revision: u64,
    parent_epoch: u64,
    document: Option<Identity>,
    source: Option<u64>,
    worker: Option<SensitivityBasis>,
    table: Option<SensitivityBasis>,
    step: bool,
    choice: Option<(LineId, String)>,
    choosers: (bool, bool),
    fields: Vec<SharedString>,
    offset: Point<Pixels>,
}

pub(super) struct Jump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    ticket: Option<Ticket>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    handles: RefCell<HashMap<String, FocusHandle>>,
    targets: RefCell<Vec<(TargetId, FocusHandle)>>,
    _subscriptions: Vec<Subscription>,
}

fn worker_current(runtime: &Runtime, session: &CalculationPadSession) -> bool {
    runtime.identity == session.current_id().zip(session.document_incarnation())
        && runtime.revision == session.revision()
        && runtime.settings.as_ref()
            == session
                .view_metadata()
                .and_then(|view| view.sensitivity.as_ref())
        && runtime.active == session.active_sensitivity_basis()
        // The worker updates its progress atomically between UI frames. Only a change
        // of phase or basis changes the available actions.
        && std::mem::discriminant(&runtime.status) == std::mem::discriminant(&session.sensitivity_status())
        && runtime.table.as_ref().map(|table| &table.basis)
            == session
                .sensitivity_table()
                .as_ref()
                .map(|table| &table.basis)
}

fn copy_current(
    settings: Option<&SensitivitySettings>,
    draft: Option<&SensitivitySettings>,
    basis: &SensitivityBasis,
    status: &SensitivityStatus,
) -> bool {
    *status == SensitivityStatus::Ready
        && settings == draft
        && settings.is_some_and(|settings| {
            settings.definition == basis.definition && settings.input_name == basis.input_name
        })
}

impl Jump {
    pub(super) fn new(
        controller: JumpModeController,
        focus: &FocusHandle,
        inputs: &[Entity<InputState>],
        window: &mut Window,
        cx: &mut Context<SensitivityView>,
    ) -> Self {
        let core = scoped_jump::ScopedJump::new("calculation-sensitivity", controller);
        let generation = core.generation;
        let mut subscriptions = vec![
            cx.on_focus_out(focus, window, move |view, _, _, cx| {
                if view.jump.core.generation == generation && view.jump.core.controller.retire() {
                    cx.notify();
                }
            }),
            cx.observe_window_activation(window, move |view, window, cx| {
                if view.jump.core.generation == generation
                    && !window.is_window_active()
                    && view.jump.core.controller.retire()
                {
                    cx.notify();
                }
            }),
        ];
        for input in inputs {
            subscriptions.push(cx.subscribe(input, move |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && view.jump.core.generation == generation {
                    view.jump.invalidate();
                    cx.notify();
                }
            }));
        }
        Self {
            core,
            scope: None,
            ticket: None,
            draft: None,
            handles: Default::default(),
            targets: Default::default(),
            _subscriptions: subscriptions,
        }
    }

    fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
        self.ticket = None;
        self.draft = None;
        self.targets.get_mut().clear();
    }

    pub(super) fn rebind(
        &mut self,
        focus: &FocusHandle,
        inputs: &[Entity<InputState>],
        window: &mut Window,
        cx: &mut Context<SensitivityView>,
    ) {
        *self = Self::new(self.core.controller.fresh(), focus, inputs, window, cx);
    }

    pub(super) fn button(
        &self,
        button: Button,
        name: &str,
        label: &str,
        enabled: bool,
        cx: &App,
    ) -> AnyElement {
        if !self.core.controller.enabled() {
            return button.into_any_element();
        }
        let focus = self
            .handles
            .borrow_mut()
            .entry(name.into())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let button = button.track_focus(&focus);
        if !enabled {
            return button.into_any_element();
        }
        self.wrap(button, name, label, TargetKind::Button, focus, cx)
    }

    pub(super) fn input(
        &self,
        input: impl IntoElement,
        index: usize,
        label: &str,
        state: &Entity<InputState>,
        cx: &App,
    ) -> AnyElement {
        self.wrap(
            input,
            &format!("field/{index}"),
            label,
            TargetKind::TextEntry,
            state.focus_handle(cx),
            cx,
        )
    }

    fn wrap(
        &self,
        element: impl IntoElement,
        name: &str,
        label: &str,
        kind: TargetKind,
        focus: FocusHandle,
        cx: &App,
    ) -> AnyElement {
        let Some(draft) = self.draft.clone() else {
            return element.into_any_element();
        };
        let mut targets = self.targets.borrow_mut();
        let order = targets.len() as u64;
        targets.push((self.core.id(name), focus));
        self.core
            .wrap(element, name.into(), label, kind, order, Some(draft), cx)
    }
}

impl SensitivityView {
    fn jump_scope(&self, cx: &App) -> Option<Scope> {
        if !self.open
            || !self.mount.is_current()
            || (!self.native && self.attached_collapsed)
            || self.pending.is_some()
            || self.draft_identity != self.runtime.identity
        {
            return None;
        }
        Some(Scope {
            mount: self.mount.generation(),
            native: self.native,
            revision: self.revision,
            parent_epoch: self.runtime.host.as_ref()?.host_epoch,
            document: self.runtime.identity,
            source: self.runtime.revision,
            worker: self.runtime.active.clone(),
            table: self.runtime.table.as_ref().map(|table| table.basis.clone()),
            step: self.step_mode,
            choice: self.selected_input.clone(),
            choosers: (self.input_chooser, self.watch_chooser),
            fields: self
                .inputs
                .iter()
                .map(|input| input.read(cx).value())
                .collect(),
            offset: self.scroll.offset(),
        })
    }

    fn jump_parent_current(&self, cx: &App) -> bool {
        let (Some(root), Some(pad), Some(parent)) = (
            self.root.upgrade(),
            self.pad.upgrade(),
            self.runtime.host.as_ref(),
        ) else {
            return false;
        };
        if root.read(cx).calculation_pad_view.as_ref() != Some(&pad) {
            return false;
        }
        let pad = pad.read(cx);
        pad.open
            && !pad.admission.is_fenced()
            && !pad.transition_pending
            && parent.matches_view(pad)
            && pad.session.as_ref().is_some_and(|session| {
                session.pending_transition().is_none() && worker_current(&self.runtime, session)
            })
    }

    pub(super) fn jump_enabled(&self, action: &Action, cx: &App) -> bool {
        match action {
            Action::Create => !self.runtime.inputs.is_empty(),
            Action::Generate => {
                resolve_input(&self.runtime.inputs, self.selected_input.as_ref()).is_some()
            }
            Action::Copy(basis, _) => copy_current(
                self.runtime.settings.as_ref(),
                self.draft(cx).ok().as_ref(),
                basis,
                &self.runtime.status,
            ),
            Action::Cancel(basis) => self.runtime.active.as_ref() == Some(basis),
            _ => true,
        }
    }

    pub(super) fn begin_jump(
        &mut self,
        ticket: &Ticket,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.host != window.window_handle() {
            return None;
        }
        let scope = self.jump_scope(cx);
        if self.jump.scope != scope {
            self.jump.invalidate();
            self.jump.scope = scope;
        }
        self.jump.targets.get_mut().clear();
        self.jump.draft = self
            .jump
            .scope
            .as_ref()
            .and_then(|_| self.jump.core.begin());
        let draft = self.jump.draft.clone()?;
        self.jump.ticket = Some(ticket.clone());
        let slot = self.jump.core.frame.clone();
        Some(
            self.jump
                .core
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump.core.frame)
                        || view.host != window.window_handle()
                    {
                        return;
                    }
                    if view.jump.scope != view.jump_scope(cx) {
                        view.jump.invalidate();
                        cx.notify();
                        return;
                    }
                    if !window.is_window_active()
                        || !view.focus.contains_focused(window, cx)
                        || !view.jump_parent_current(cx)
                    {
                        if view.jump.core.controller.retire() {
                            cx.notify();
                        }
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }

    pub(in crate::gpui_frontend) fn handle_sensitivity_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && self
                .jump
                .handles
                .borrow()
                .values()
                .any(|handle| handle.is_focused(window));
        if !held && !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.focus.contains_focused(window, cx)
            || !self
                .identity
                .is_some_and(|native| native.identity.hwnd == receipt.hwnd)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || self
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
            || self.jump.scope.is_none()
            || self.jump.scope != self.jump_scope(cx)
            || !self
                .jump
                .ticket
                .as_ref()
                .is_some_and(|ticket| self.owns(ticket, window, cx))
            || !self.jump_parent_current(cx)
            || !self.native
                && self.root.upgrade().is_none_or(|root| {
                    let root = root.read(cx);
                    root.floating_workspace.active_capture().is_some()
                        || root.root_menu_or_dialog_open(&window.context_stack())
                })
        {
            self.jump.invalidate();
            cx.notify();
            return false;
        }
        if held {
            return true;
        }
        let core = &mut self.jump.core;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let _ = self.root.update(cx, |root, _| {
            scoped_jump::transfer_held(&mut core.controller, &mut root.search_jump_mode);
        });
        let focus = result.selected_target.as_ref().and_then(|id| {
            let frame = frame.as_ref()?;
            if frame.generation != core.generation || !frame.has_target(id) {
                return None;
            }
            self.jump
                .targets
                .borrow()
                .iter()
                .find(|(target, _)| target == id)
                .map(|(_, focus)| focus.clone())
        });
        drop(frame);
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        if result.repaint || retired {
            cx.notify();
        }
        result.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Bounds, point, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;
    use multi_launcher::platform::app_data::AppDataRoot;

    #[::core::prelude::v1::test]
    fn sensitivity_jump_rejects_changed_drafts_retired_workers_and_source_revisions() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("x = 1\ny = x * 2").unwrap();
        let settings = SensitivitySettings {
            input_name: "x".into(),
            definition: SensitivityDefinition {
                input: session.line_id(0).unwrap(),
                start: "1".into(),
                end: "3".into(),
                sampling: Sampling::Count(3),
                outputs: vec!["y".into()],
            },
        };
        change_definition(&mut session, Some(settings.clone())).unwrap();
        let basis = session
            .request_sensitivity(settings.definition.clone())
            .unwrap();
        let runtime = Runtime {
            identity: session.current_id().zip(session.document_incarnation()),
            host: None,
            revision: session.revision(),
            settings: Some(settings.clone()),
            inputs: vec![],
            watches: vec![],
            active: session.active_sensitivity_basis(),
            status: session.sensitivity_status(),
            table: session.sensitivity_table(),
        };
        assert!(worker_current(&runtime, &session));
        let mut changed = settings.clone();
        changed.definition.end = "4".into();
        assert!(copy_current(
            Some(&settings),
            Some(&settings),
            &basis,
            &SensitivityStatus::Ready
        ));
        assert!(!copy_current(
            Some(&settings),
            Some(&changed),
            &basis,
            &SensitivityStatus::Ready
        ));
        assert!(!copy_current(
            Some(&settings),
            Some(&settings),
            &basis,
            &SensitivityStatus::Outdated
        ));
        assert!(session.cancel_sensitivity(&basis));
        assert!(!worker_current(&runtime, &session));
        let next = session.request_sensitivity(settings.definition).unwrap();
        assert_ne!(basis.generation, next.generation);
        assert!(!worker_current(&runtime, &session));
        let current = Runtime {
            active: session.active_sensitivity_basis(),
            status: session.sensitivity_status(),
            table: session.sensitivity_table(),
            ..runtime
        };
        assert!(worker_current(&current, &session));
        session.replace_source("x = 5\ny = x * 2").unwrap();
        assert!(!worker_current(&current, &session));
    }

    #[::core::prelude::v1::test]
    fn sensitivity_jump_measures_visible_fields_and_retires_across_hosts() {
        let mut core = scoped_jump::ScopedJump::new(
            "calculation-sensitivity",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(240.), px(65.)));
        for (i, name) in ["field/0", "field/1", "sensitivity-generate"]
            .into_iter()
            .enumerate()
        {
            let rect = Bounds::new(point(px(0.), px(32. * i as f32)), size(px(120.), px(28.)));
            let kind = if i == 2 {
                TargetKind::Button
            } else {
                TargetKind::TextEntry
            };
            let meta = TargetMetadata::new(core.id(name), name, kind, i as u64);
            if let Some(target) = clipped_jump_geometry(meta, rect, viewport) {
                draft.targets.push(target);
            }
        }
        let frame = draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(frame.has_target(&core.id("field/0")));
        assert!(frame.has_target(&core.id("field/1")));
        assert!(!frame.has_target(&core.id("sensitivity-generate")));
        let rebound =
            scoped_jump::ScopedJump::new("calculation-sensitivity", core.controller.fresh());
        assert!(!frame.has_target(&rebound.id("field/0")));
        assert!(core.controller.start(&frame));
        let escape = PhysicalKeydown {
            hwnd: 1,
            virtual_key: 0x1B,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        assert!(
            core.controller
                .process_key_down(escape, Some(&frame), core.generation)
                .consumed
        );
        assert!(!core.controller.is_active());
        let mut root = core.controller.fresh();
        scoped_jump::transfer_held(&mut core.controller, &mut root);
        assert!(!core.controller.owns_key(escape.virtual_key));
        assert!(scoped_jump::consume_owned_held(
            &mut root,
            PhysicalKeydown {
                held: true,
                ..escape
            }
        ));
    }
}
