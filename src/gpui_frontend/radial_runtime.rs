//! GPUI owns the native radial controller on its application thread. All hook
//! feedback goes back to the same service that produced the current turn.
use super::invocation;
use multi_launcher::{
    commands::{RadialCommand, RadialCommandHost, handlers::handle_radial},
    hotkey::launcher_invocation::LauncherInvocationService,
    platform::app_data::AppDataRoot,
    radial::{
        control::{RadialControlRequest, RadialMenuSelector, resolve_menu},
        controller::{ControllerEvent, RadialController},
        handoff::{DeferredResolutionReply, DeferredResolutionResult},
        invocation::{InvocationEvent, InvocationIntent, LifecycleCancellation},
        model::{InteractionMode, InvocationId, MenuId, RadialDocument},
        native::CloseReason,
        tooltip::TooltipPreferences,
    },
    settings::Settings,
};
use std::{
    collections::HashMap,
    sync::{Arc, mpsc::Sender},
};

const FIRST_COMMAND: u64 = 1 << 63;

pub(super) struct Runtime {
    controller: RadialController,
    document: Arc<RadialDocument>,
    default_menu: MenuId,
    enabled: bool,
    available: bool,
    always_on_top: bool,
    wake: Sender<()>,
    next_command: u64,
    pending: Vec<InvocationIntent>,
    external: HashMap<InvocationId, (MenuId, InteractionMode, u64)>,
}

impl Runtime {
    pub(super) fn start(
        owner: &invocation::Owner,
        settings: &Settings,
        document: Arc<RadialDocument>,
        root: &AppDataRoot,
        sequences: Option<&[crate::PasteSequenceHotkeyRoute]>,
        wake: Sender<()>,
    ) -> Self {
        let enabled = settings.radial.enabled;
        let mut available = enabled && sequences.is_some();
        let config = if let Some(routes) = sequences.filter(|_| enabled) {
            crate::radial_invocation_config(
                settings,
                &document,
                settings.radial.shared_tap_hold,
                1,
                routes,
            )
        } else {
            crate::inert_invocation_config(settings, &document, 1)
        };
        let default_menu = config.menu_id.clone();
        if let Err(error) = owner.start_observer(config, wake.clone()) {
            tracing::warn!(%error, "GPUI invocation observer unavailable");
            available = false;
        }
        let mut controller =
            RadialController::new(document.clone(), settings.debug_logging, wake.clone());
        if available {
            controller.configure_resources(root.path().to_path_buf());
            let _ = controller.set_tooltip_preferences(TooltipPreferences::from(&settings.radial));
        }
        Self {
            controller,
            document,
            default_menu,
            enabled,
            available,
            wake,
            always_on_top: settings.always_on_top,
            next_command: FIRST_COMMAND,
            pending: Vec::new(),
            external: HashMap::new(),
        }
    }

    pub(super) fn command(&mut self, command: &RadialCommand) -> Result<(), String> {
        if matches!(command, RadialCommand::Edit | RadialCommand::Skins) {
            return Err("Radial authoring is unavailable in GPUI.".into());
        }
        handle_radial(self, command)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    pub(super) fn idle(&self) -> bool {
        self.pending.is_empty() && self.controller.frontend_restart_idle()
    }

    pub(super) fn shutdown(&mut self) -> Result<(), String> {
        self.available = false;
        self.pending.clear();
        self.external.clear();
        self.controller.shutdown_checked()
    }

    pub(super) fn drain(
        &mut self,
        owner: &invocation::Owner,
        turn: &invocation::Turn,
        visible: bool,
    ) -> (bool, Option<String>) {
        if !turn.current() {
            return (false, None);
        }
        let mut hook_failed = false;
        let (changed, mut error) = owner
            .with_service(|service| {
                let mut changed = false;
                let mut error = None;
                while let Some(notice) = service.try_recv() {
                    changed = true;
                    if let Some(message) = notice.error {
                        error = Some(message);
                    }
                    if notice.cancellation == Some(LifecycleCancellation::HookFailure) {
                        hook_failed = true;
                        self.available = false;
                        self.pending.clear();
                        self.external.clear();
                        self.controller.disable();
                        error = Some(
                            "The radial input hook failed. Restart to restore shortcuts.".into(),
                        );
                    }
                    if self.available
                        && let Err(message) = self.apply(service, notice.intents, turn, visible)
                    {
                        error = Some(message);
                    }
                }
                if self.available {
                    let pending = std::mem::take(&mut self.pending);
                    if !pending.is_empty()
                        && let Err(message) = self.apply(service, pending, turn, visible)
                    {
                        error = Some(message);
                    }
                    let events = self.controller.poll();
                    if let Err(message) = self.events(service, events, turn, visible) {
                        error = Some(message);
                    }
                    if let Err(message) =
                        service.set_active_menu(self.controller.active_input_scope())
                    {
                        error = Some(message);
                    }
                }
                if let Some(message) = &error {
                    tracing::warn!(%message, "GPUI radial invocation");
                }
                (changed, error)
            })
            .unwrap_or((false, None));
        // Never acquire the polling owner while holding the observer lock.
        if hook_failed && let Err(message) = owner.restore_polling(turn, self.wake.clone()) {
            error = Some(format!(
                "Could not restore the launcher shortcut: {message}"
            ));
        }
        (changed, error)
    }

    fn apply(
        &mut self,
        service: &LauncherInvocationService,
        intents: Vec<InvocationIntent>,
        turn: &invocation::Turn,
        visible: bool,
    ) -> Result<(), String> {
        for intent in &intents {
            if let Some((id, menu, interaction, token)) =
                crate::external_radial_lifecycle_metadata(intent, &self.document)
            {
                self.external.insert(id, (menu, interaction, token));
            }
        }
        let events = self.controller.handle_intents(intents, self.always_on_top);
        self.events(service, events, turn, visible)
    }

    fn events(
        &mut self,
        service: &LauncherInvocationService,
        events: Vec<ControllerEvent>,
        turn: &invocation::Turn,
        visible: bool,
    ) -> Result<(), String> {
        use ControllerEvent as E;
        use InvocationEvent as F;
        let mut error = None;
        for event in events {
            match event {
                E::ToggleLegacyLauncher { invocation_id } => {
                    turn.publish_tap();
                    for id in self
                        .controller
                        .handle_legacy_grid_toggle(Some(invocation_id), visible)
                    {
                        service.feedback(F::RadialSessionClosed { id })?;
                    }
                }
                E::ExternalSessionAdmitted { invocation_id: id } => {
                    let Some((menu_id, interaction, context_token)) = self.external.remove(&id)
                    else {
                        self.controller.disable();
                        service.cancel_lifecycle(LifecycleCancellation::HostFailure)?;
                        return Err("Radial session admission lost its command identity.".into());
                    };
                    service.feedback(F::ExternalSessionAdmitted {
                        id,
                        menu_id,
                        interaction,
                        context_token,
                    })?;
                }
                E::Opened {
                    invocation_id: id,
                    session_id,
                } => {
                    self.external.remove(&id);
                    service.feedback(F::RadialSessionOpened { id, session_id })?;
                }
                E::Closed {
                    invocation_id: id,
                    reason,
                    ..
                } => {
                    self.external.remove(&id);
                    service.feedback(close_feedback(id, reason))?;
                }
                E::InvocationCompleted { invocation_id } => {
                    self.external.remove(&invocation_id);
                }
                E::InvocationFailed {
                    invocation_id,
                    message,
                } => {
                    self.external.remove(&invocation_id);
                    service.cancel_lifecycle(LifecycleCancellation::HostFailure)?;
                    error = Some(message);
                }
                E::PrepareRequested(envelope) => {
                    // The preparation protocol has no negative reply. Retire the
                    // waiting generation explicitly so it cannot open later.
                    let id = envelope.request.invocation_id;
                    self.external.remove(&id);
                    self.controller.handle_intents(
                        vec![InvocationIntent::CancelRadialLifecycle {
                            id,
                            reason: LifecycleCancellation::HostFailure,
                        }],
                        self.always_on_top,
                    );
                    service.feedback(F::RadialSessionClosed { id })?;
                    error = Some("Radial action preparation is unavailable in GPUI.".into());
                }
                E::DeferredResolutionRequested(envelope) => {
                    let _ = envelope.reply.send(DeferredResolutionReply {
                        identity: envelope.identity,
                        attempt: envelope.attempt,
                        result: DeferredResolutionResult::Failed(
                            "Radial resolution is unavailable in GPUI.".into(),
                        ),
                    });
                    let _ = envelope.wake.send(());
                }
                E::DispatchRequested(_) => {
                    service.cancel_lifecycle(LifecycleCancellation::HostFailure)?;
                    error = Some("Radial action dispatch is unavailable in GPUI.".into());
                }
                E::Error(message) | E::SubmenuPlacementFailed { message, .. } => {
                    error = Some(message)
                }
                E::LayoutFailed {
                    menu_id,
                    error: cause,
                } => {
                    error = Some(format!(
                        "Radial menu {menu_id} could not be placed: {cause:?}"
                    ));
                }
                E::Diagnostic(diagnostic) => tracing::debug!(?diagnostic, "GPUI radial diagnostic"),
                E::InvocationReleaseAcknowledged { .. } => {}
            }
        }
        error.map_or(Ok(()), Err)
    }
}

fn close_feedback(id: InvocationId, reason: CloseReason) -> InvocationEvent {
    if reason == CloseReason::ActionHandoff {
        InvocationEvent::RadialClosedForAction { id }
    } else {
        InvocationEvent::RadialSessionClosed { id }
    }
}

impl RadialCommandHost for Runtime {
    fn radial_is_enabled(&self) -> bool {
        self.enabled
    }

    fn request_radial_control(&mut self, request: RadialControlRequest) -> Result<(), String> {
        if !self.available {
            return Err("Radial runtime is unavailable.".into());
        }
        let intent = match request {
            RadialControlRequest::Show(selector) => {
                let selector = match selector {
                    RadialMenuSelector::Default => {
                        RadialMenuSelector::IdOrName(self.default_menu.as_str().to_owned())
                    }
                    other => other,
                };
                let menu_id =
                    resolve_menu(&self.document, &selector).map_err(|error| error.to_string())?;
                let interaction = self
                    .document
                    .menus
                    .iter()
                    .find(|menu| menu.id == menu_id)
                    .ok_or("Radial menu is no longer available.")?
                    .interaction;
                let id = InvocationId(self.next_command);
                self.next_command = self
                    .next_command
                    .checked_add(1)
                    .ok_or("Radial command IDs exhausted.")?;
                InvocationIntent::OpenExternalRadial {
                    id,
                    menu_id,
                    interaction,
                    context_token: id.0,
                    trigger_still_down: false,
                }
            }
            RadialControlRequest::Close => InvocationIntent::CloseRadial { session_id: None },
            _ => return Err("Radial authoring is unavailable in GPUI.".into()),
        };
        self.pending.push(intent);
        if self.wake.send(()).is_err() {
            self.pending.pop();
            return Err("Radial runtime has stopped.".into());
        }
        Ok(())
    }

    fn open_radial_editor(&mut self, _: bool) {
        // The command entry rejects authoring before invoking the shared handler.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn typed_controls_resolve_once_reject_unknown_and_retire_pending_commands() {
        let document = Arc::new(RadialDocument::starter());
        let default_menu = document.menus[0].id.clone();
        let (wake, receiver) = std::sync::mpsc::channel();
        let mut runtime = Runtime {
            controller: RadialController::new(document.clone(), false, wake.clone()),
            document,
            default_menu: default_menu.clone(),
            enabled: true,
            available: true,
            always_on_top: false,
            wake,
            next_command: FIRST_COMMAND,
            pending: Vec::new(),
            external: HashMap::new(),
        };
        runtime.command(&RadialCommand::ShowDefault).unwrap();
        runtime
            .command(&RadialCommand::Show(default_menu.as_str().into()))
            .unwrap();
        runtime.command(&RadialCommand::Close).unwrap();
        assert!(
            runtime
                .command(&RadialCommand::Show("missing-menu".into()))
                .is_err()
        );
        assert!(runtime.command(&RadialCommand::Edit).is_err());
        assert_eq!(receiver.try_iter().count(), 3);
        assert!(matches!(&runtime.pending[..], [
            InvocationIntent::OpenExternalRadial { id, menu_id, .. },
            InvocationIntent::OpenExternalRadial { id: next, .. },
            InvocationIntent::CloseRadial { session_id: None },
        ] if id.0 == FIRST_COMMAND && next.0 == FIRST_COMMAND + 1 && menu_id == &default_menu));
        assert!(!runtime.idle());
        runtime.shutdown().unwrap();
        assert!(runtime.idle());
        assert!(runtime.command(&RadialCommand::ShowDefault).is_err());
        assert!(receiver.try_recv().is_err());
    }

    #[::core::prelude::v1::test]
    fn close_feedback_preserves_action_handoff_and_command_identity() {
        let id = InvocationId(FIRST_COMMAND);
        assert_eq!(
            close_feedback(id, CloseReason::ActionHandoff),
            InvocationEvent::RadialClosedForAction { id }
        );
        assert_eq!(
            close_feedback(id, CloseReason::Dismissed),
            InvocationEvent::RadialSessionClosed { id }
        );
    }
}
