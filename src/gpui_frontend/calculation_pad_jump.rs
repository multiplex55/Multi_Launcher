//! Focus-only Jump for the Pad surface. Document and child commands remain with their owners.
use super::*;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};

pub(super) type Draft = Option<Rc<RefCell<JumpGeometryDraft>>>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tools {
    Closed,
    Find,
    Replace,
    Goto,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Scope {
    tools: Tools,
    epoch: u64,
    basis: EvaluationBasis,
    config: bool,
    calculate: bool,
    cancel: bool,
}

impl Scope {
    fn current(self, painted: Option<Self>) -> bool {
        painted == Some(self)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Role {
    Config,
    Calculate,
    Cancel,
    Goto,
    Go,
    Query,
    Case,
    Previous,
    Next,
    Close,
    Replacement,
    Replace,
    All,
    Editor,
}

impl Role {
    const ALL: [Self; 14] = [
        Self::Config,
        Self::Calculate,
        Self::Cancel,
        Self::Goto,
        Self::Go,
        Self::Query,
        Self::Case,
        Self::Previous,
        Self::Next,
        Self::Close,
        Self::Replacement,
        Self::Replace,
        Self::All,
        Self::Editor,
    ];

    fn spec(self, scope: Scope) -> Option<(&'static str, &'static str, TargetKind)> {
        use TargetKind::{Button, Checkbox, TextEntry};
        let find = matches!(scope.tools, Tools::Find | Tools::Replace);
        Some(match self {
            Self::Config if scope.config => ("config", "Config Menu", Button),
            Self::Calculate if scope.calculate => ("calculate", "Calculate", Button),
            Self::Cancel if scope.cancel => ("cancel", "Cancel calculation", Button),
            Self::Goto if scope.tools == Tools::Goto => ("goto", "Go to line", TextEntry),
            Self::Go if scope.tools == Tools::Goto => ("go", "Go", Button),
            Self::Query if find => ("find", "Find", TextEntry),
            Self::Case if find => ("case", "Match case", Checkbox),
            Self::Previous if find => ("previous", "Previous match", Button),
            Self::Next if find => ("next", "Next match", Button),
            Self::Close if scope.tools != Tools::Closed => ("close", "Close editor tools", Button),
            Self::Replacement if scope.tools == Tools::Replace => {
                ("replacement", "Replace", TextEntry)
            }
            Self::Replace if scope.tools == Tools::Replace => ("replace", "Replace match", Button),
            Self::All if scope.tools == Tools::Replace => ("all", "Replace all", Button),
            Self::Editor => ("editor", "Calculation Pad source", TextEntry),
            _ => return None,
        })
    }

    fn selected(
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Self> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        Self::ALL.into_iter().find(|role| {
            role.spec(scope)
                .is_some_and(|(name, ..)| core.id(name) == *id)
        })
    }
}

pub(super) struct PadJump {
    core: scoped_jump::ScopedJump,
    scope: Option<Scope>,
    host: Option<HostAuthorityReceipt>,
    buttons: [FocusHandle; Role::ALL.len()],
    guards: Option<(Subscription, Subscription)>,
}

impl PadJump {
    pub(super) fn new(
        controller: JumpModeController,
        cx: &mut Context<CalculationPadView>,
    ) -> Self {
        Self {
            core: scoped_jump::ScopedJump::new("calculation-pad", controller),
            scope: None,
            host: None,
            buttons: std::array::from_fn(|_| cx.focus_handle()),
            guards: None,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.core.controller.retire();
        self.core.frame = Default::default();
        self.scope = None;
    }

    pub(super) fn button(&self, role: Role) -> &FocusHandle {
        &self.buttons[role as usize]
    }

    pub(super) fn wrap(
        &self,
        role: Role,
        element: impl IntoElement,
        draft: &Draft,
        cx: &App,
    ) -> AnyElement {
        let Some((name, label, kind)) = self.scope.and_then(|scope| role.spec(scope)) else {
            return element.into_any_element();
        };
        self.core.wrap(
            element,
            name.into(),
            label,
            kind,
            role as u64,
            draft.clone(),
            cx,
        )
    }

    pub(super) fn publish(
        &self,
        draft: Draft,
        cx: &mut Context<CalculationPadView>,
    ) -> Option<AnyElement> {
        let slot = self.core.frame.clone();
        let scope = self.scope?;
        Some(
            self.core
                .publish(draft?, cx, move |view, frame, window, cx, changed| {
                    if !Rc::ptr_eq(&slot, &view.jump.core.frame)
                        || view.pad_jump_scope(cx) != Some(scope)
                        || view.host.window_id() != window.window_handle().window_id()
                    {
                        return;
                    }
                    let controller = &mut view.jump.core.controller;
                    if !window.is_window_active() || !view.focus.contains_focused(window, cx) {
                        if controller.retire() {
                            cx.notify();
                        }
                    } else if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                }),
        )
    }
}

impl CalculationPadView {
    fn pad_jump_scope(&self, cx: &App) -> Option<Scope> {
        let session = self.session.as_ref()?;
        if !self.open
            || !self.mount.is_current()
            || self.transition_pending
            || self.admission.is_fenced()
            || self.presentation == calculation_pad_host::Presentation::Attached
                && self.attached_collapsed
            || self.document_lease.is_some()
            || self.document_panel != DocumentPanel::Closed
            || self.rename.is_open()
            || session.pending_transition().is_some()
            || self.recovery.busy()
            || self.pending_copy
            || self.config_menu.is_some()
            || self.result_menu.is_some()
            || self.result_context.is_some()
            || self.completion_receipt.is_some()
            || self.split.drag.is_some()
            || self.comparison.open
            || self.inspector.open
            || self.inspector.file_choosing()
            || self.editor.read(cx).has_active_composition()
            || self.find.query.read(cx).has_active_composition()
            || self.find.replacement.read(cx).has_active_composition()
            || self.find.goto_input.read(cx).has_active_composition()
        {
            return None;
        }
        let tools = if !self.find.is_open() {
            Tools::Closed
        } else if self.find.goto {
            Tools::Goto
        } else if self.find.replace {
            Tools::Replace
        } else {
            Tools::Find
        };
        let cancel = session.evaluation_status() == calculation_pad::EvaluationStatus::Pending;
        Some(Scope {
            tools,
            epoch: self.find.epoch,
            basis: session.evaluation_basis()?,
            config: !self.split.saving(),
            calculate: !cancel
                && session
                    .document_options()
                    .is_some_and(|o| o.calculation == CalculationPolicy::Manual),
            cancel,
        })
    }

    pub(super) fn begin_pad_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Draft {
        let host = self.host_authority_receipt()?;
        if host.host != window.window_handle().window_id() {
            return None;
        }
        if self.jump.host.as_ref().is_none_or(|old| {
            !old.matches_view(self) || old.visibility_revision != host.visibility_revision
        }) {
            self.jump.invalidate();
            self.jump.host = Some(host);
            let blur = cx.on_focus_out(&self.focus, window, |view, _, _, cx| {
                if view.jump.core.controller.retire() {
                    cx.notify();
                }
            });
            let active = cx.observe_window_activation(window, |view, window, cx| {
                if view.host.window_id() == window.window_handle().window_id()
                    && !window.is_window_active()
                    && view.jump.core.controller.retire()
                {
                    cx.notify();
                }
            });
            self.jump.guards = Some((blur, active));
        }
        let scope = if window.has_active_dialog(cx) || window.has_active_prompt() {
            None
        } else {
            self.pad_jump_scope(cx)
        };
        if self.jump.scope != scope {
            self.jump.invalidate();
            self.jump.scope = scope;
        }
        scope?;
        self.jump.core.begin()
    }

    pub(in crate::gpui_frontend) fn handle_pad_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let held_activation = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default();
        if !held_activation && !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        if !self.focus.contains_focused(window, cx)
            || self.host.window_id() != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !self.jump.host.as_ref().is_some_and(|host| {
                host.native.identity.hwnd == receipt.hwnd
                    && checked_native_window(window).ok().flatten() == Some(host.native)
                    && self.host_authority_is_current(host, window, cx)
            })
        {
            if self.jump.core.controller.retire() {
                cx.notify();
            }
            return false;
        }
        if scoped_jump::consume_owned_held(&mut self.jump.core.controller, receipt) {
            return true;
        }
        if held_activation
            && (self.config_focus.is_focused(window)
                || self
                    .jump
                    .buttons
                    .iter()
                    .any(|focus| focus.is_focused(window)))
        {
            return true;
        }
        if !self.jump.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let Some(scope) = self
            .pad_jump_scope(cx)
            .filter(|scope| scope.current(self.jump.scope))
        else {
            self.jump.invalidate();
            cx.notify();
            return false;
        };
        let core = &mut self.jump.core;
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let role = outcome
            .selected_target
            .as_ref()
            .and_then(|id| Role::selected(core, scope, frame.as_ref()?, id));
        drop(frame);
        if let Some(role) = role {
            let focus = match role {
                Role::Config => self.config_focus.clone(),
                Role::Goto => self.find.goto_input.focus_handle(cx),
                Role::Query => self.find.query.focus_handle(cx),
                Role::Replacement => self.find.replacement.focus_handle(cx),
                Role::Editor => self.editor.focus_handle(cx),
                _ => self.jump.button(role).clone(),
            };
            focus.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;
    use multi_launcher::platform::app_data::AppDataRoot;

    fn scope(tools: Tools) -> Scope {
        let dir = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = CalculationPadSession::new(&data);
        Scope {
            tools,
            epoch: 7,
            basis: session.evaluation_basis().unwrap(),
            config: true,
            calculate: false,
            cancel: false,
        }
    }

    fn mounted() -> scoped_jump::ScopedJump {
        scoped_jump::ScopedJump::new(
            "calculation-pad",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    fn measured(core: &scoped_jump::ScopedJump, scope: Scope, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(280.), px(height)));
        for role in Role::ALL.into_iter().rev() {
            let Some((name, label, kind)) = role.spec(scope) else {
                continue;
            };
            let bounds = Bounds::new(
                point(px(0.), px(role as u64 as f32 * 32.)),
                size(px(110.), px(28.)),
            );
            let metadata = TargetMetadata::new(core.id(name), label, kind, role as u64);
            if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[::core::prelude::v1::test]
    fn pad_jump_excludes_hidden_disabled_clipped_and_stale_tool_controls() {
        let core = mounted();
        let scope = scope(Tools::Replace);
        let frame = measured(&core, scope, 500.);
        let clipped = measured(&core, scope, 385.);
        let all = core.id("all");
        assert_eq!(Role::selected(&core, scope, &frame, &all), Some(Role::All));
        assert_eq!(Role::selected(&core, scope, &clipped, &all), None);
        assert_eq!(Role::selected(&mounted(), scope, &frame, &all), None);
        for tools in [Tools::Find, Tools::Closed, Tools::Goto] {
            let changed = Scope { tools, ..scope };
            assert!(!changed.current(Some(scope)));
            assert_eq!(Role::selected(&core, changed, &frame, &all), None);
            assert_eq!(Role::Goto.spec(changed).is_some(), tools == Tools::Goto);
            assert_eq!(Role::Query.spec(changed).is_some(), tools == Tools::Find);
        }
        assert!(
            !Scope {
                epoch: scope.epoch + 1,
                ..scope
            }
            .current(Some(scope))
        );
        assert!(
            !Scope {
                basis: EvaluationBasis {
                    revision: scope.basis.revision + 1,
                    ..scope.basis
                },
                ..scope
            }
            .current(Some(scope))
        );
        assert!(
            Role::Config
                .spec(Scope {
                    config: false,
                    ..scope
                })
                .is_none()
        );
        assert!(Role::Calculate.spec(scope).is_none());
        assert!(
            Role::Cancel
                .spec(Scope {
                    cancel: true,
                    ..scope
                })
                .is_some()
        );
    }

    #[::core::prelude::v1::test]
    fn pad_jump_resolves_focus_only_and_suppresses_held_letters() {
        let scope = scope(Tools::Goto);
        for (key, expected) in [
            (b'A', Role::Config),
            (b'B', Role::Goto),
            (b'C', Role::Go),
            (b'D', Role::Close),
            (b'E', Role::Editor),
        ] {
            let mut core = mounted();
            let frame = measured(&core, scope, 500.);
            assert!(core.controller.start(&frame));
            let keydown = |held| PhysicalKeydown {
                hwnd: 42,
                virtual_key: key.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held,
            };
            let outcome =
                core.controller
                    .process_key_down(keydown(false), Some(&frame), core.generation);
            assert!(outcome.consumed && !core.controller.is_active());
            assert_eq!(
                Role::selected(&core, scope, &frame, &outcome.selected_target.unwrap()),
                Some(expected)
            );
            assert!(scoped_jump::consume_owned_held(
                &mut core.controller,
                keydown(true)
            ));
            assert!(!scoped_jump::consume_owned_held(
                &mut core.controller,
                keydown(false)
            ));
        }
    }
}
