//! GPUI owns the native radial controller on its application thread. All hook
//! feedback goes back to the same service that produced the current turn.
use super::invocation;
use super::{Context, RootWindow, Window};
use multi_launcher::radial::{
    bindings::{PreparationGeneration, RadialPrepareEnvelope},
    handoff::{DeferredResolutionEnvelope, RadialDispatchIdentity, RadialDispatchRequest},
    model::{ConfigRevision, SessionId},
};
use multi_launcher::{
    actions::Action,
    commands::{Command, QueryCommand, parse_action},
    radial::{
        bindings::{
            RadialBindingResolver, RadialPrepareReply, RadialPrepareRequest, prepared_cell,
            project_menu_frame_with_style,
        },
        context::CompiledContextRules,
        dynamic::{DynamicSnapshots, FrozenAvailability, FrozenBinding, dynamic_candidate},
        handoff::{DeferredDispatchOrigin, InteractionRequirement, ResolvedDeferredSelection},
        model::{
            ActionBinding, AfterActionPolicy, CellContent, CellId, ClickGesture,
            effective_after_action,
        },
    },
    universal_actions::{
        ActionTarget, ActionTargetResolver, ActionTargetResolverContext, PersistedActionCatalog,
        UniversalActionOperation, UniversalActionRegistry, action_ids,
    },
};
use multi_launcher::radial::dynamic::RuntimeTargetIdentity;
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
use std::collections::BTreeMap;
use std::{
    collections::HashMap,
    sync::{Arc, mpsc::Sender},
};

mod sources;
mod publication;
pub(super) mod query;
pub(super) mod todo_query;

const FIRST_COMMAND: u64 = 1 << 63;

enum Work {
    Prepare(RadialPrepareEnvelope),
    Resolve(DeferredResolutionEnvelope),
    Dispatch(RadialDispatchRequest, Arc<dyn Fn() -> bool + Send + Sync>),
}

#[derive(Default)]
struct Lease {
    current: Option<(InvocationId, PreparationGeneration, ConfigRevision)>,
    closed: Option<SessionId>,
    opened: Option<SessionId>,
    last_token: Option<(u64, u64)>,
}

impl Lease {
    fn matches(&self, id: &RadialDispatchIdentity) -> bool {
        self.current
            == Some((
                id.invocation_id,
                id.preparation_generation,
                id.config_revision,
            ))
    }

    fn consume(&mut self, request: &RadialDispatchRequest) -> bool {
        let id = &request.identity;
        let token = (id.session_generation, id.token.ordinal);
        if !self.matches(id)
            || id.token.session_generation != id.session_generation
            || self.last_token.is_some_and(|last| token <= last)
        {
            return false;
        }
        if self.opened.as_ref() == Some(&id.session_id)
            && self.closed.is_none()
            && request.requirement == InteractionRequirement::None
            && matches!(
                request.after_action,
                AfterActionPolicy::KeepOpen | AfterActionPolicy::CloseCurrentMenu
            )
        {
            self.last_token = Some(token);
            return true;
        }
        if self.closed.as_ref() != Some(&id.session_id) {
            return false;
        }
        *self = Self::default();
        true
    }
}

pub(super) struct Runtime {
    publication: Option<publication::Publication>,
    dashboard_source: Option<Arc<super::dashboard::Source>>,
    macro_source: super::mkmacro::named::StoreSource,
    sources: sources::Sources,
    controller: RadialController,
    document: Arc<RadialDocument>,
    default_menu: MenuId,
    enabled: bool,
    available: bool,
    always_on_top: bool,
    wake: Sender<()>,
    next_command: u64,
    pending: Vec<InvocationIntent>,
    launcher_notices: invocation::PendingLauncherToggles,
    work: Vec<Work>,
    lease: Lease,
    foreground: Option<multi_launcher::window_catalog::WindowNativeIdentity>,
    keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
    external: HashMap<InvocationId, (MenuId, InteractionMode, u64)>,
    saved_invocation_epoch: Arc<std::sync::atomic::AtomicU64>,
    query_active: bool,
    query_receipt: Option<query::QueryReceipt>,
    query_configuration_epoch: Arc<std::sync::atomic::AtomicU64>,
}

impl Runtime {
    pub(super) fn set_launcher_topmost(&mut self, desired: bool) {
        self.always_on_top = desired;
    }

    pub(super) fn directory_document(&self) -> Arc<RadialDocument> {
        self.document.clone()
    }
    pub(super) fn designer_last_external(&self) -> Option<(multi_launcher::radial::context::WindowIdentity, multi_launcher::window_catalog::WindowNativeIdentity, u64)> {
        self.controller.observed_external()
    }

    pub(super) fn start(
        owner: &invocation::Owner,
        settings: &Settings,
        document: Arc<RadialDocument>,
        root: &AppDataRoot,
        sequences: Option<&[crate::PasteSequenceHotkeyRoute]>,
        dashboard: Arc<super::dashboard::Source>,
        macros: super::mkmacro::named::StoreSource,
        wake: Sender<()>,
        settings_path: std::path::PathBuf,
    ) -> Self {
        let publication = match publication::Publication::start(root, settings_path, settings.clone(), wake.clone()) {
            Ok(publication) => Some(publication),
            Err(error) => { tracing::warn!(%error, "Radial authoring and watching unavailable"); None }
        };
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
        if let Err(error) = owner.start_observer(config, settings, document.clone(), available, wake.clone()) {
            tracing::warn!(%error, "GPUI invocation observer unavailable");
            available = false;
        }
        let mut controller =
            RadialController::new(document.clone(), settings.debug_logging, wake.clone());
        controller.configure_resources(root.path().to_path_buf());
        let _ = controller.set_tooltip_preferences(TooltipPreferences::from(&settings.radial));
        Self {
            publication,
            dashboard_source: Some(dashboard.clone()),
            macro_source: macros.clone(),
            sources: sources::Sources::start(enabled, dashboard, macros, root.path(), wake.clone()),
            controller,
            document,
            default_menu,
            enabled,
            available,
            wake,
            always_on_top: settings.always_on_top,
            next_command: FIRST_COMMAND,
            pending: Vec::new(),
            launcher_notices: invocation::PendingLauncherToggles::default(),
            work: Vec::new(),
            lease: Lease::default(),
            foreground: None,
            keyboard_target: None,
            external: HashMap::new(),
            saved_invocation_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            query_active: false,
            query_receipt: None,
            query_configuration_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// Retire any saved destination from an earlier radial invocation.
    pub(super) fn invalidate_saved_invocation(&self) {
        self.saved_invocation_epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }

    pub(super) fn invalidate_query_configuration(&self) {
        self.query_configuration_epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }

    fn saved_invocation_current(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let epoch = self.saved_invocation_epoch.clone();
        let issued = epoch.load(std::sync::atomic::Ordering::Acquire);
        Arc::new(move || epoch.load(std::sync::atomic::Ordering::Acquire) == issued)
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
        self.work.is_empty() && self.pending.is_empty() && self.controller.frontend_restart_idle()
    }

    pub(super) fn shutdown(&mut self) -> Result<(), String> {
        self.invalidate_saved_invocation();
        self.available = false;
        self.work.clear();
        self.lease = Lease::default();
        self.pending.clear();
        self.external.clear();
        let controller = self.controller.shutdown_checked();
        let sources = self.sources.shutdown();
        let publication = self.publication.as_mut().map_or(Ok(()), |publication| publication.shutdown());
        controller.and(sources).and(publication)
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
        let publication_error = self.drain_publication(owner, turn);
        let mut hook_failed = false;
        let mut stock_notices = Vec::new();
        let (mut changed, mut error) = owner
            .with_service(|service| {
                let mut changed = false;
                let mut error = None;
                while let Some(mut notice) = service.try_recv() {
                    changed = true;
                    if let Some(generation) = notice.related_generation
                        && notice.action.is_none()
                        && matches!(notice.intents.as_slice(), [InvocationIntent::ToggleLegacyLauncher { .. }])
                    {
                        self.launcher_notices.record(generation);
                        continue;
                    }
                    owner.publish_screen_draw_notice(&mut notice);
                    if let (Some(action), Some(generation)) = (notice.action, notice.related_generation) {
                        stock_notices.push((generation, action));
                    }
                    if let Some(message) = notice.error {
                        error = Some(message);
                    }
                    if notice.cancellation == Some(LifecycleCancellation::HookFailure) {
                        self.invalidate_saved_invocation();
                        hook_failed = true;
                        self.available = false;
                        self.work.clear();
                        self.lease = Lease::default();
                        self.pending.clear();
                        self.external.clear();
                        self.controller.disable();
                        error = Some(
                            "The radial input hook failed. Restart to restore shortcuts.".into(),
                        );
                    }
                    if self.available && owner.directory_pending().is_none()
                        && let Err(message) = self.apply(service, notice.intents, turn, visible)
                    {
                        error = Some(message);
                    }
                }
                if self.available && owner.directory_pending().is_none() {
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
        // Ordinary launcher presses remain available without a radial document.
        // Check the installed route outside the observer lock, after any failure.
        if self.launcher_notices.settle(turn, hook_failed || designer_preview_exclusive()) {
            changed = true;
            self.invalidate_saved_invocation();
        }
        for (generation, action) in stock_notices {
            owner.publish_stock_notice(generation, action);
        }
        // Never acquire the polling owner while holding the observer lock.
        if hook_failed && let Err(message) = owner.restore_polling(turn, self.wake.clone()) {
            error = Some(format!(
                "Could not restore the launcher shortcut: {message}"
            ));
        }
        if let Some(publication) = self.publication.as_mut() {
            publication.finish_publication_turn();
        }
        (changed, error.or(publication_error))
    }

    fn apply(
        &mut self,
        service: &LauncherInvocationService,
        mut intents: Vec<InvocationIntent>,
        turn: &invocation::Turn,
        visible: bool,
    ) -> Result<(), String> {
        if designer_preview_exclusive() {
            let before = intents.len();
            intents.retain(|intent| !designer_preview_blocks_intent(intent));
            if intents.len() != before {
                service.cancel_lifecycle(LifecycleCancellation::PriorityPreempted)?;
            }
        }
        for intent in &intents {
            if matches!(intent, InvocationIntent::OpenRadial { .. } | InvocationIntent::OpenExternalRadial { .. }
                | InvocationIntent::ToggleDirectMenu { .. } | InvocationIntent::ToggleLegacyLauncher { .. }
                | InvocationIntent::CancelRadialLifecycle { .. }) {
                self.invalidate_saved_invocation();
            }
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
                    if self.lease.current.is_some_and(|current| current.0 == id) {
                        self.lease.opened = Some(session_id.clone());
                    }
                    self.external.remove(&id);
                    service.feedback(F::RadialSessionOpened { id, session_id })?;
                }
                E::Closed {
                    invocation_id: id,
                    reason,
                    session_id,
                } => {
                    if self.lease.current.is_some_and(|current| current.0 == id) {
                        if reason == CloseReason::ActionHandoff
                            && self.lease.opened.as_ref() == Some(&session_id)
                        {
                            self.lease.closed = Some(session_id);
                        } else {
                            self.lease = Lease::default();
                        }
                    }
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
                    if self
                        .lease
                        .current
                        .is_some_and(|current| current.0 == invocation_id)
                    {
                        self.lease = Lease::default();
                    }
                    self.external.remove(&invocation_id);
                    service.cancel_lifecycle(LifecycleCancellation::HostFailure)?;
                    error = Some(message);
                }
                E::PrepareRequested(envelope) => {
                    self.invalidate_saved_invocation();
                    let request = &envelope.request;
                    self.lease = Lease {
                        current: Some((
                            request.invocation_id,
                            request.generation,
                            request.document.revision,
                        )),
                        ..Lease::default()
                    };
                    self.work.push(Work::Prepare(envelope));
                }
                E::DeferredResolutionRequested(envelope) => {
                    self.work.push(Work::Resolve(envelope));
                }
                E::DispatchRequested(request) => {
                    if self.lease.consume(&request) {
                        let current = self.saved_invocation_current();
                        self.work.push(Work::Dispatch(request, current));
                    } else {
                        error = Some("Radial dispatch has no current native handoff.".into());
                    }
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

fn catalog_command(command: &Command) -> bool {
    matches!(command,
        Command::System(multi_launcher::commands::SystemCommand::WindowSwitch(_))
        | Command::System(multi_launcher::commands::SystemCommand::WindowClose(_))
        | Command::Clipboard(multi_launcher::commands::ClipboardCommand::Copy { .. })
        | Command::Storage(multi_launcher::commands::StorageCommand::SnippetRun(_))
        | Command::Macro(multi_launcher::commands::MacroCommand::MkRun(_))
        | Command::Note(multi_launcher::commands::NoteCommand::Open { .. })
    )
}

fn catalog_receipt_matches(binding: &FrozenBinding) -> bool {
    use multi_launcher::radial::dynamic::RuntimeTargetIdentity as Identity;
    matches!(binding,
        FrozenBinding::Runtime { target: ActionTarget::Window { .. }, identity: Some(Identity::WindowNativeSnapshot { .. }), .. }
        | FrozenBinding::Runtime { target: ActionTarget::ClipboardEntry { .. }, identity: Some(Identity::ClipboardSnapshot { .. }), .. }
        | FrozenBinding::Runtime { target: ActionTarget::Snippet { .. }, identity: Some(Identity::SnippetSnapshot { .. }), .. }
        | FrozenBinding::Runtime { target: ActionTarget::Note { .. }, identity: Some(Identity::Note { .. }), .. }
        | FrozenBinding::Runtime { target: ActionTarget::MkMacro { .. }, identity: Some(Identity::MacroSnapshot { .. }), .. })
}

fn window_command_receipt_matches(binding: &FrozenBinding, command: &Command) -> bool {
    use multi_launcher::commands::SystemCommand;
    let Command::System(SystemCommand::WindowSwitch(selected) | SystemCommand::WindowClose(selected)) = command else { return false; };
    let FrozenBinding::Runtime { target: ActionTarget::Window { hwnd }, identity: Some(RuntimeTargetIdentity::WindowNativeSnapshot { target, native, .. }), .. } = binding else { return false; };
    *hwnd == *selected && usize::try_from(*hwnd).ok() == Some(native.hwnd)
        && target.hwnd == native.hwnd && target.pid == native.pid && native.tid != 0
}

fn supported(command: &Command) -> bool {
    super::external_launch::ordinary_external(command).is_some()
        || super::classify_installed_search_command(
            command,
            multi_launcher::commands::ActivationSource::RadialRelease,
        )
        .is_ok_and(|route| !matches!(route, super::InstalledSearchRoute::ScreenshotUnavailable))
}

fn operation(operation: UniversalActionOperation) -> Option<(Action, Command)> {
    let (action, command) = match operation {
        UniversalActionOperation::InvokePrimary(action) => {
            let command = parse_action(&action).ok()?;
            (action, command)
        }
        UniversalActionOperation::Command {
            command,
            original_action,
        } => (original_action, command),
        UniversalActionOperation::UiIntent(_) => return None,
    };
    (supported(&command) || catalog_command(&command)).then_some((action, command))
}

fn prepare(
    request: &RadialPrepareRequest,
    resolver: &RadialBindingResolver<'_>,
    snapshots: &DynamicSnapshots,
) -> Option<RadialPrepareReply> {
    let document = &request.document;
    let menu_id = request
        .allow_context_rules
        .then(|| CompiledContextRules::compile(&document.context_rules).ok())
        .flatten()
        .and_then(|rules| rules.select_menu(&request.context).cloned())
        .unwrap_or_else(|| request.requested_menu_id.clone());
    let mut frames = BTreeMap::new();
    let mut unavailable = BTreeMap::new();
    let query = &request.invocation_query;
    for menu in &document.menus {
        let mut cells = BTreeMap::new();
        let mut dynamic = BTreeMap::new();
        let mut alternates = BTreeMap::new();
        let mut build = |id: &CellId, binding: &ActionBinding, policy| {
            let resolved = resolver.resolve(binding, &request.context, query);
            if menu.id == menu_id
                && let Err(reason) = &resolved
            {
                unavailable.insert(id.clone(), reason.clone());
            }
            let mut cell = prepared_cell(
                binding,
                resolved,
                &request.context,
                effective_after_action(document, menu, policy),
                query,
            );
            // Persisted primary snippet bindings acquire the same invocation
            // receipt as dynamic entries, including center and alternate cells.
            if matches!(cell.binding, FrozenBinding::Stable(_))
                && let Ok(resolved) = resolver.resolve(binding, &request.context, query)
                && let ActionTarget::Snippet { alias } = &resolved.action.target
                && resolved.action.id == action_ids::RESULT_EXECUTE
                && let UniversalActionOperation::InvokePrimary(primary) = &resolved.action.operation
                && primary.args.is_none()
                && multi_launcher::plugins::snippets::decode_snippet_run_action(&primary.action).as_deref() == Some(alias.as_str())
                && let Some(candidate) = snapshots.snippets.iter().find(|candidate|
                    candidate.runtime_action.as_ref().is_some_and(|(target, action, id)|
                        target == &resolved.action.target && action.action == primary.action
                            && action.args == primary.args && id == &resolved.action.id))
            {
                if let Some((target, selected_action, action_id)) = candidate.runtime_action.clone() {
                    cell.binding = FrozenBinding::Runtime { target, selected_action, action_id, identity: candidate.runtime_identity.clone() };
                    cell.requirement = super::radial_saved_actions::requirement(&cell.binding, cell.requirement);
                }
            }
            if !catalog_receipt_matches(&cell.binding)
                && resolver.resolve(binding, &request.context, query).ok()
                    .and_then(|resolved| operation(resolved.action.operation))
                    .is_some_and(|(_, command)| catalog_command(&command))
            {
                cell.availability = FrozenAvailability::Unavailable {
                    reason: "This action requires a current radial catalog receipt".into(),
                };
            }
            if let FrozenBinding::Deferred {
                parsed_command: Some(command),
                ..
            } = &cell.binding
                && !supported(command)
            {
                cell.availability = FrozenAvailability::Unavailable {
                    reason: "Unsupported GPUI radial command".into(),
                };
            }
            cell
        };
        for cell in menu.rings.iter().flat_map(|ring| &ring.cells) {
            match &cell.content {
                CellContent::Action { binding } => {
                    cells.insert(cell.id.clone(), build(&cell.id, binding, cell.after_action));
                }
                CellContent::Dynamic { source } => {
                    let mut frozen = snapshots.freeze(source, Some(query));
                    for entry in &mut frozen.entries {
                        if let Some(binding) = &entry.binding {
                            let needs_foreground = matches!(binding, FrozenBinding::Runtime {
                                target: ActionTarget::Window { .. } | ActionTarget::Snippet { .. }, ..
                            });
                            let foreground_available = request.context.foreground.as_ref().is_some_and(|window|
                                multi_launcher::window_catalog::native_window_identity(window.hwnd)
                                    .is_some_and(|native| native.pid == window.pid));
                            if needs_foreground && !foreground_available {
                                entry.availability = FrozenAvailability::Unavailable {
                                    reason: "The radial invocation has no native foreground identity".into(),
                                };
                                continue;
                            }
                            match resolver.resolve_frozen(
                                binding,
                                &request.context,
                                &entry.history_query,
                            ) {
                                Ok(item) if operation(item.action.operation.clone()).is_some_and(|(_, command)|
                                    !catalog_command(&command) || catalog_receipt_matches(binding)) => {
                                    entry.requirement = super::radial_saved_actions::requirement(binding, item.requirement)
                                }
                                _ => {
                                    entry.availability = FrozenAvailability::Unavailable {
                                        reason: "Radial result is unavailable".into(),
                                    }
                                }
                            }
                        }
                    }
                    dynamic.insert(cell.id.clone(), frozen);
                }
                _ => {}
            }
            for alt in &cell.alternate_clicks {
                let policy = if alt.gesture == ClickGesture::Secondary
                    && alt.after_action == AfterActionPolicy::Inherit
                {
                    cell.secondary_after_action
                } else {
                    alt.after_action
                };
                alternates.insert(
                    (cell.id.clone(), alt.gesture),
                    build(&cell.id, &alt.action, policy),
                );
            }
        }
        for (name, primary, policy, secondary, second_policy) in [
            (
                "__center",
                &menu.center_action,
                menu.center_primary_after_action,
                &menu.center_secondary_action,
                menu.center_secondary_after_action,
            ),
            (
                "__background",
                &menu.background_action,
                menu.background_primary_after_action,
                &menu.background_secondary_action,
                menu.background_secondary_after_action,
            ),
        ] {
            let id = CellId::new(name);
            if let Some(binding) = primary {
                cells.insert(id.clone(), build(&id, binding, policy));
            }
            if let Some(binding) = secondary {
                alternates.insert(
                    (id.clone(), ClickGesture::Secondary),
                    build(&id, binding, second_policy),
                );
            }
        }
        let style = multi_launcher::radial::skin::compile_menu_tree(document, menu).ok();
        let mut frame = project_menu_frame_with_style(menu, cells, &dynamic, 0, style.as_ref());
        frame.alternates = alternates;
        for cell in frame
            .cells
            .values_mut()
            .chain(frame.alternates.values_mut())
        {
            cell.after_action = effective_after_action(document, menu, cell.after_action);
            if cell.availability == FrozenAvailability::Available
                && (resolver
                    .resolve_frozen(&cell.binding, &request.context, &cell.history_query)
                    .ok()
                    .and_then(|item| operation(item.action.operation))
                    .is_none()
                    || cell.after_action == AfterActionPolicy::KeepOpen
                        && cell.requirement != InteractionRequirement::None)
            {
                cell.availability = FrozenAvailability::Unavailable {
                    reason: "Action unavailable for this radial interaction".into(),
                };
            }
        }
        for (id, cell) in &mut frame.static_cells {
            if let Some(finalized) = frame.cells.get(id) {
                *cell = finalized.clone();
            }
        }
        frames.insert(menu.id.clone(), frame);
    }
    let frame = frames.get(&menu_id)?.clone();
    Some(RadialPrepareReply {
        generation: request.generation,
        invocation_id: request.invocation_id,
        menu_id,
        unavailable,
        dynamic: frame.dynamic.clone(),
        static_cells: frame.static_cells.clone(),
        frame,
        frames,
    })
}

fn deferred(envelope: &DeferredResolutionEnvelope) -> DeferredResolutionResult {
    use multi_launcher::radial::dynamic::DeferredBindingKind;
    let (action, requirement, origin) = match &envelope.binding {
        FrozenBinding::Deferred {
            binding: ActionBinding::ExactCommand { command, args },
            kind:
                DeferredBindingKind::ExactCommand {
                    required_interaction,
                    ..
                },
            parsed_command: Some(parsed),
        } => {
            let action = Action {
                label: command.clone(),
                action: command.clone(),
                desc: "Saved exact command".into(),
                args: args.clone(),
            };
            if !supported(parsed) || parse_action(&action).as_ref().ok() != Some(parsed) {
                return DeferredResolutionResult::Failed(
                    "Saved radial command is no longer available".into(),
                );
            }
            (
                action,
                *required_interaction,
                DeferredDispatchOrigin::ExactCommand {
                    command: command.clone(),
                    args: args.clone(),
                },
            )
        }
        FrozenBinding::Deferred {
            binding: ActionBinding::LauncherQuery { query, mode },
            ..
        } => {
            let action = Action {
                label: query.clone(),
                action: format!("query:{query}"),
                desc: "Saved launcher query".into(),
                args: None,
            };
            (
                action,
                InteractionRequirement::LauncherUi,
                DeferredDispatchOrigin::Query {
                    query: query.clone(),
                    mode: *mode,
                    selected_action: None,
                    provider_revision: None,
                    result_catalog_versions: None,
                    explanation: envelope.force_open_query.clone().or_else(|| {
                        (*mode == multi_launcher::radial::model::QueryRunMode::ExecuteFirst)
                            .then(|| "Select a result to run this radial query.".into())
                    }),
                },
            )
        }
        _ => return DeferredResolutionResult::Failed("Invalid deferred radial binding".into()),
    };
    DeferredResolutionResult::Ready(ResolvedDeferredSelection {
        binding: FrozenBinding::Runtime {
            target: ActionTarget::Generic {
                action: action.clone(),
            },
            selected_action: action,
            action_id: action_ids::RESULT_EXECUTE,
            identity: None,
        },
        requirement,
        origin,
    })
}

fn admit_dispatch(
    request: &RadialDispatchRequest,
    revision: ConfigRevision,
    admission: &Arc<super::RestartAdmission>,
) -> Option<super::EffectPermit> {
    if request.identity.config_revision != revision {
        return None;
    }
    admission.admit()
}

fn dispatch_command(
    request: &RadialDispatchRequest,
    resolver: &RadialBindingResolver<'_>,
) -> Option<(Action, Command)> {
    if let Some(origin) = &request.deferred_origin {
        let FrozenBinding::Runtime {
            selected_action: action,
            action_id,
            ..
        } = &request.binding
        else {
            return None;
        };
        if *action_id != action_ids::RESULT_EXECUTE && *action_id != action_ids::WINDOW_CLOSE {
            return None;
        }
        let command = match origin {
            DeferredDispatchOrigin::ExactCommand { command, args }
                if &action.action == command && &action.args == args =>
            {
                parse_action(action).ok()?
            }
            DeferredDispatchOrigin::Query {
                query,
                selected_action: None,
                ..
            } if action.action == format!("query:{query}")
                && request.requirement == InteractionRequirement::LauncherUi =>
            {
                Command::Query(QueryCommand::Set {
                    query: query.clone(),
                    argument: None,
                })
            }
            DeferredDispatchOrigin::Query {
                selected_action: Some(selected),
                ..
            } if action == selected => parse_action(action).ok()?,
            _ => return None,
        };
        if matches!(command, Command::System(multi_launcher::commands::SystemCommand::WindowSwitch(_) | multi_launcher::commands::SystemCommand::WindowClose(_))) {
            let correct_action = if matches!(command, Command::System(multi_launcher::commands::SystemCommand::WindowClose(_))) {
                *action_id == action_ids::WINDOW_CLOSE && matches!(request.requirement, InteractionRequirement::None | InteractionRequirement::Confirmation)
            } else { *action_id == action_ids::RESULT_EXECUTE };
            return (correct_action && matches!(origin, DeferredDispatchOrigin::Query { selected_action: Some(_), .. }) && window_command_receipt_matches(&request.binding, &command)).then(|| (action.clone(), command));
        }
        if *action_id != action_ids::RESULT_EXECUTE { return None; }
        if let FrozenBinding::Runtime { identity: Some(identity @ (RuntimeTargetIdentity::CalculatorScalar { .. } | RuntimeTargetIdentity::CalculatorHistory { .. })), .. } = &request.binding {
            return (matches!(origin, DeferredDispatchOrigin::Query { selected_action: Some(_), .. })
                && super::calculator_search::radial_command_matches(identity, action, &command))
                .then(|| (action.clone(), command));
        }
        return (supported(&command) || super::external_launch::url_external(action, &command).is_some())
            .then(|| (action.clone(), command));
    }
    let resolved = resolver
        .resolve_frozen(&request.binding, &request.context, &request.history_query)
        .and_then(|item| item.ensure_available())
        .ok()?;
    if super::radial_saved_actions::requirement(&request.binding, resolved.requirement) != request.requirement {
        return None;
    }
    let result = operation(resolved.action.operation)?;
    (!catalog_command(&result.1) || catalog_receipt_matches(&request.binding)).then_some(result)
}

fn external_root_policy(request: &RadialDispatchRequest) -> multi_launcher::universal_actions::RootLauncherPolicy {
    use multi_launcher::universal_actions::RootLauncherPolicy;
    if matches!(&request.deferred_origin, Some(DeferredDispatchOrigin::Query { selected_action: Some(_), .. })) {
        RootLauncherPolicy::PreserveOrdinaryState
    } else {
        RootLauncherPolicy::Legacy
    }
}

impl Runtime {
    pub(super) fn has_work(&self) -> bool {
        !self.work.is_empty()
    }
}

#[derive(Clone, Copy)]
enum RadialQueryOwner { Windows, File, Calculator, Notes, Todos, Timer, Missing, Tempfile }

impl RootWindow {
    fn start_radial_owner_query(&mut self, mut envelope: DeferredResolutionEnvelope, query: String, provider: RadialQueryOwner, turn: &invocation::Turn, cx: &mut Context<Self>) {
        use std::sync::atomic::Ordering;
        if self.radial_runtime.query_active {
            if envelope.reply.send(DeferredResolutionReply { identity: envelope.identity, attempt: envelope.attempt,
                result: DeferredResolutionResult::Pending { provider_revision: envelope.last_provider_revision.unwrap_or(0), wait_for_change: false } }).is_ok() { let _ = envelope.wake.send(()); }
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        self.radial_runtime.query_active = true;
        self.radial_runtime.query_receipt = None;
        let revision = self.search_catalog.canonical_revision;
        let versions = multi_launcher::radial::dynamic::MutableResultCatalogVersions::current();
        let enabled = self.enabled_plugins.clone();
        let caps = self.enabled_capabilities.clone();
        let membership_pending = self.plugin_membership_pending;
        let require_confirmation = self.require_confirm_destructive;
        let calculator_settings = self.search_catalog.calculator_settings.clone();
        let worker_calculator_settings = calculator_settings.clone();
        let missing_root = self.app_data_root.clone();
        let missing_actions = self.search_catalog.canonical_saved.clone();
        let missing_enabled = enabled.clone();
        let missing_caps = caps.clone();
        let missing_membership = self.missing_search.witness();
        let note_request = self.search_catalog.providers.radial_note_relationship_request(
            &multi_launcher::common::query::split_action_filters(&query).0, &self.todo_owner);
        let todo_request = if matches!(provider, RadialQueryOwner::Todos) {
            todo_query::Request::capture(self, &query)
        } else { None };
        let timer_request = if matches!(provider, RadialQueryOwner::Timer) {
            super::timer_search::RadialProjection::capture(self, &query)
        } else { None };
        let configuration = query::QueryConfigurationWitness::capture(self);
        let worker_configuration = configuration.clone();
        let catalog = self.shared_window_catalog();
        let worker_catalog = catalog.clone();
        let epoch_owner = self.radial_runtime.saved_invocation_epoch.clone();
        let invocation = self.radial_runtime.saved_invocation_current();
        let worker_invocation = invocation.clone();
        let executor = cx.background_executor().clone();
        let cancellation = envelope.cancellation.clone();
        let admission = self.restart_admission.clone();
        let turn = turn.clone();
        let worker_turn = turn.clone();
        let worker_query = query.clone();
        let task = cx.background_executor().spawn(async move {
            let (filtered, _) = multi_launcher::common::query::split_action_filters(&worker_query);
            let current = || worker_configuration.current() && worker_invocation() && worker_turn.current()
                && !admission.is_fenced() && !cancellation.load(Ordering::Acquire);
            let missing = if matches!(provider, RadialQueryOwner::Missing) {
                super::missing_search::RadialProjection::project(missing_root, worker_query.clone(), revision,
                    missing_actions, missing_enabled, missing_caps, missing_membership, &current,
                    || executor.timer(std::time::Duration::from_millis(100))).await.map(Arc::new).map(Some)
            } else { Ok(None) };
            let tempfile = if matches!(provider, RadialQueryOwner::Tempfile) {
                super::tempfile_search::RadialProjection::project(&worker_query, &current).map(Arc::new).map(Some)
            } else { Ok(None) };
            let result = if !current() { Err("Launcher query request retired".to_owned()) } else { match provider {
                RadialQueryOwner::Tempfile => tempfile.as_ref().map(|_| (None, None, None, None, None, None)).map_err(Clone::clone),
                RadialQueryOwner::Missing => missing.as_ref().map(|_| (None, None, None, None, None, None)).map_err(Clone::clone),
                RadialQueryOwner::File => {
                    let receipt = super::file_search::project_radial_typed_search(&worker_query);
                    if current() { Ok((None, Some(receipt), None, None, None, None)) } else { Err("File Search request retired".to_owned()) }
                }
                RadialQueryOwner::Calculator => super::calculator_search::RadialProjection::project(&worker_query, worker_calculator_settings.as_ref())
                    .and_then(|projection| if current() { Ok((None, None, Some(projection), None, None, None)) } else { Err("Calculator request retired".to_owned()) }),
                RadialQueryOwner::Notes => note_request.and_then(|request| request.project())
                    .filter(|projection| current() && projection.current())
                    .map(|projection| (None, None, None, Some(Arc::new(projection)), None, None))
                    .ok_or_else(|| "Note relationship request is unavailable or retired".to_owned()),
                RadialQueryOwner::Todos => todo_request.ok_or_else(|| "Todo source is unavailable".to_owned())
                    .and_then(|request| request.project())
                    .and_then(|projection| if current() && projection.current() {
                        Ok((None, None, None, None, Some(Arc::new(projection)), None))
                    } else { Err("Todo request retired".to_owned()) }),
                RadialQueryOwner::Timer => timer_request.ok_or_else(|| "Timer source is unavailable".to_owned())
                    .and_then(|(session, query, plugins, caps)| super::timer_search::RadialProjection::project(session, query, plugins, caps))
                    .and_then(|projection| if current() && projection.current() {
                        Ok((None, None, None, None, None, Some(Arc::new(projection))))
                    } else { Err("Timer request retired".to_owned()) }),
                RadialQueryOwner::Windows => worker_catalog.resolve_operations_if_current(&filtered, current)
                    .map(|(generation, rows)| (Some(query::WindowProjection { generation, rows: rows.into_iter().filter(|row| row.identity.native.pid != std::process::id()).collect() }), None, None, None, None, None))
                    .map_err(str::to_owned),
            }};
            (result, permit, missing, tempfile)
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let (projection, _permit, missing, tempfile) = task.await;
            let _ = owner.update(cx, |root, cx| {
                if !Arc::ptr_eq(&epoch_owner, &root.radial_runtime.saved_invocation_epoch) { return; }
                root.radial_runtime.query_active = false;
                if envelope.cancellation.load(Ordering::Acquire) || !invocation() || !turn.current() || !root.radial_runtime.lease.matches(&envelope.identity) || root.restart_admission.is_fenced() || designer_preview_exclusive() { return; }
                let result = projection.and_then(|(window, file, calculator, notes, todos, timer)| {
                    let receipt = query::QueryReceipt { identity: envelope.identity.clone(), query: query.clone(), revision, versions, enabled, caps, membership_pending, require_confirmation, configuration, window, file, calculator, notes, todos, timer, missing: missing?, tempfile: tempfile?, calculator_settings };
                    if !receipt.current(root, &envelope.identity, &query) || receipt.window.as_ref().is_some_and(|window| catalog.window_catalog().generation() != window.generation) { return Err("Launcher query catalogs changed".into()); }
                    let (selection, _) = root.freeze_radial_projected_first(&query, receipt.window.as_ref(), receipt.file.as_ref(), receipt.calculator.as_ref(), receipt.notes.as_deref(), receipt.todos.as_deref(), receipt.timer.as_deref(), receipt.missing.as_deref(), receipt.tempfile.as_deref())?;
                    root.radial_runtime.query_receipt = Some(receipt);
                    Ok(selection)
                });
                let result = match result {
                    Ok(selection) => DeferredResolutionResult::Ready(selection),
                    Err(reason) => { envelope.force_open_query = Some(reason); deferred(&envelope) }
                };
                if envelope.reply.send(DeferredResolutionReply { identity: envelope.identity, attempt: envelope.attempt, result }).is_ok() { let _ = envelope.wake.send(()); }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn deliver_radial_saved_action(
        &mut self, reveal: &super::radial_saved_actions::Reveal, window: &mut Window, cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(self.radial_runtime.document.revision == reveal.config
            && (reveal.current)() && self.radial_identity_current(&reveal.binding),
            "The radial saved target changed before the launcher opened.");
        if let Some(clear) = &reveal.tempfile_ui {
            return self.dispatch_radial_tempfile_ui(clear, reveal.current.clone(), window, cx);
        }
        if let Some((projection, index)) = &reveal.missing {
            return self.dispatch_radial_missing(&reveal.binding, projection.clone(), *index,
                reveal.current.clone(), window, cx);
        }
        if let Some(todo) = &reveal.todo {
            anyhow::ensure!(parse_action(todo.selected.action()).is_ok_and(|command| command == reveal.command),
                "The radial Todo command changed.");
            return self.dispatch_radial_todo(&reveal.binding, todo, reveal.current.clone(), window, cx);
        }
        if let Some(close) = &reveal.window_close {
            return self.show_radial_window_close_review(close.clone(), reveal.current.clone(), window, cx);
        }
        if let Some(mention) = &reveal.mention {
            return self.dispatch_radial_mention(&reveal.binding, &reveal.command, mention, reveal.current.clone(), window, cx);
        }
        if let Some(file) = &reveal.file_search {
            anyhow::ensure!(self.file_search_membership_enabled(), "The radial File Search provider changed.");
            return self.open_radial_file_search(file.clone(), window, cx);
        }
        if let Some(snippet) = &reveal.snippet {
            return self.start_radial_snippet_run(&reveal.binding, &reveal.command, snippet, reveal.current.clone(), window, cx);
        }
        // The reveal is borrowed by the visibility owner. Clone the bookkeeping data for delivery.
        self.dispatch_radial_saved_action(&reveal.binding, &reveal.command, reveal.keyboard_target, reveal.current.clone(), reveal.note_history.clone(), window, cx)
    }

    fn dispatch_radial_catalog_action(
        &mut self, binding: &FrozenBinding, action: Action, command: Command, query: String,
        source: multi_launcher::commands::ActivationSource, permit: super::EffectPermit,
        window_close_row: Option<multi_launcher::plugins::windows::WindowOperationRow>, query_configuration: Option<query::QueryConfigurationWitness>,
        turn: &invocation::Turn, invocation_current: Arc<dyn Fn() -> bool + Send + Sync>, cx: &mut Context<Self>,
    ) {
        use multi_launcher::commands::{ClipboardCommand, StorageCommand, SystemCommand};
        use multi_launcher::radial::dynamic::RuntimeTargetIdentity;
        let FrozenBinding::Runtime { target, identity, .. } = binding else { return; };
        let foreground = self.radial_runtime.foreground;
        let admission = self.restart_admission.clone();
        let turn = turn.clone();
        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || invocation_current() && turn.current() && !turn.pending() && !turn.help_pending() && !admission.is_fenced()
            && query_configuration.as_ref().is_none_or(query::QueryConfigurationWitness::current));
        let preferences = self.external_launch_preferences.clone();
        let effect: Box<dyn FnOnce() -> Result<(), String> + Send> = match (target, identity, command) {
            (_, Some(identity @ (RuntimeTargetIdentity::CalculatorScalar { .. } | RuntimeTargetIdentity::CalculatorHistory { .. })), Command::Calculator(command)) => {
                let FrozenBinding::Runtime { selected_action, .. } = binding else { return; };
                if !super::calculator_search::radial_command_matches(identity, selected_action, &Command::Calculator(command.clone())) { return; }
                let identity = identity.clone();
                Box::new(move || {
                    let effect = super::calculator_search::checked_radial_effect(&identity, current.as_ref());
                    let outcome = multi_launcher::commands::CommandBus.complete_checked_calculator_result(command, &action, source, effect,
                        multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: preferences.clear_query_after_run,
                            hide_after_run: preferences.hide_after_run, refocus: false });
                    Self::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                })
            }
            (ActionTarget::Window { hwnd }, Some(RuntimeTargetIdentity::WindowNativeSnapshot { target, native, catalog_generation }), Command::System(SystemCommand::WindowSwitch(selected)))
                if *hwnd == selected && usize::try_from(*hwnd).ok() == Some(target.hwnd) => {
                let Some(initiating) = foreground else { self.launcher_search_error = Some("The radial invocation has no native foreground identity.".into()); return; };
                let catalog = self.shared_window_catalog();
                let target = target.clone();
                let native = *native;
                let generation = *catalog_generation;
                Box::new(move || {
                    let is_current = Arc::new(move || current() && catalog.window_catalog().generation() == generation);
                    let selected = multi_launcher::window_catalog::current_switch_window(target.hwnd)
                        .map(|(_, identity)| identity).filter(|identity| identity.native == native && identity.descriptor == target)
                        .ok_or("The radial window target changed.")?;
                    let result = multi_launcher::window_activation::activate_checked_window_switch(
                        multi_launcher::window_activation::CheckedWindowSwitch { initiating, selected: selected.clone(), is_current },
                    ).map_err(anyhow::Error::new);
                    let outcome = multi_launcher::commands::CommandBus.complete_checked_window_switch(
                        selected.native.hwnd as isize, &action, source, result,
                        multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: preferences.clear_query_after_run,
                            hide_after_run: preferences.hide_after_run, refocus: false },
                    );
                    Self::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                })
            }
            (ActionTarget::Window { hwnd }, Some(RuntimeTargetIdentity::WindowNativeSnapshot { target, native, catalog_generation }), Command::System(SystemCommand::WindowClose(selected)))
                if *hwnd == selected && usize::try_from(*hwnd).ok() == Some(target.hwnd) => {
                if self.require_confirm_destructive { self.launcher_search_error = Some("Window close requires confirmation.".into()); return; }
                use multi_launcher::plugins::windows::WindowOperation;
                let Some(row) = window_close_row.filter(|row| row.operation == WindowOperation::Close && row.action == action && row.identity.native == *native && row.identity.descriptor == *target) else {
                    self.launcher_search_error = Some("The radial close receipt is unavailable.".into()); return;
                };
                let Some(initiating) = foreground else { self.launcher_search_error = Some("The radial invocation has no external window target.".into()); return; };
                let catalog = self.shared_window_catalog();
                let generation = *catalog_generation;
                Box::new(move || {
                    let is_current = Arc::new(move || current() && catalog.window_catalog().generation() == generation);
                    let result = multi_launcher::window_close::post_checked_window_close(multi_launcher::window_close::CheckedWindowClose {
                        initiating, selected: row.identity, published_title: row.published_title, is_current,
                    }).map_err(anyhow::Error::new);
                    let outcome = multi_launcher::commands::CommandBus.complete_checked_window_close(
                        selected, &action, source, result,
                        multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: preferences.clear_query_after_run,
                            hide_after_run: preferences.hide_after_run, refocus: false },
                    );
                    Self::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                })
            }
            (ActionTarget::ClipboardEntry { index }, Some(RuntimeTargetIdentity::ClipboardSnapshot { epoch, catalog_version }), Command::Clipboard(ClipboardCommand::Copy { index: selected }))
                if *index == selected => {
                let FrozenBinding::Runtime { selected_action, .. } = binding else { return; };
                let Some(origin) = super::dashboard::ClipboardHistoryCopyOrigin::radial(
                    self.dashboard_source.clone(), (*epoch, *catalog_version), *index, &selected_action.label,
                ) else { self.launcher_search_error = Some("Clipboard history changed.".into()); return; };
                let index = *index;
                Box::new(move || {
                    use multi_launcher::plugins::clipboard::GuardedHistoryOutcome;
                    let guarded = || current() && origin.current();
                    let effect = match origin.copy(&multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend, &guarded) {
                        GuardedHistoryOutcome::Updated => Ok(()),
                        _ => Err(anyhow::anyhow!("Clipboard history entry {index} could not be copied.")),
                    };
                    let action = multi_launcher::dashboard::widgets::clipboard_history_widget_action(index).action;
                    let outcome = multi_launcher::commands::CommandBus.complete_checked_dashboard_clipboard_copy(
                        index, &action, multi_launcher::commands::LauncherRunPreferences {
                            clear_query_after_run: preferences.clear_query_after_run,
                            hide_after_run: preferences.hide_after_run, refocus: false,
                        }, effect,
                    );
                    Self::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                })
            }
            (ActionTarget::Snippet { alias }, Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version, .. }), Command::Storage(StorageCommand::SnippetRun(selected)))
                if *alias == selected => {
                if !self.snippets_membership_enabled() { return; }
                let membership = self.snippet_membership_guard();
                let Some(owner) = self.search_catalog.providers.snippets_owner() else { return; };
                let snapshot = owner.snapshot();
                if !snapshot.healthy || snapshot.generation != *catalog_version { return; }
                let Some(index) = super::snippets::exact_named_index(&snapshot.entries, &snapshot.entries, alias) else { return; };
                let entry = snapshot.entries[index].clone();
                let path = self.app_data_root.path().join(multi_launcher::plugins::snippets::SNIPPETS_FILE);
                Box::new(move || {
                    use multi_launcher::snippet_prompt::{PreparedInvocation, PromptAttribution};
                    let guarded: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || membership() && current()
                        && multi_launcher::plugins::snippets::SnippetSearchOwner::snapshot_is_current(&owner, &snapshot)
                        && foreground.is_some_and(|native| super::current_foreground_identity().is_some_and(|actual|
                            actual.hwnd == native.hwnd && actual.process_id == native.pid && actual.thread_id == native.tid)));
                    let definition = match multi_launcher::snippet_prompt::prepare(&entry).map_err(|error| format!("Snippet preparation failed: {error:?}"))? {
                        PreparedInvocation::Plain(definition) | PreparedInvocation::Automatic(definition) => definition,
                        PreparedInvocation::Prompted(_) => return Err("This snippet requires the launcher parameter form.".into()),
                    };
                    let timestamp = chrono::Local::now().fixed_offset();
                    let context = definition.has_system_variables().then(|| multi_launcher::snippet_prompt::capture_protected_context_guarded(
                        timestamp, definition.uses_clipboard(), definition.uses_window_title(), guarded.clone(),
                        multi_launcher::active_window::capture_external_foreground_window,
                    )).flatten();
                    let mut session = definition.begin_execution(path, context, PromptAttribution {
                        source, history_query: query.clone(), root_policy: multi_launcher::universal_actions::RootLauncherPolicy::PreserveOrdinaryState,
                    }).map_err(|error| format!("Snippet preparation failed: {error:?}"))?;
                    let completion = session.execute_checked(&multi_launcher::clipboard_modify::ArboardClipboardBackend, guarded.as_ref())
                        .map_err(|error| format!("Snippet copy failed: {error:?}"))?;
                    let outcome = multi_launcher::commands::CommandBus.complete_checked_snippet_run(completion,
                        multi_launcher::commands::LauncherRunPreferences { clear_query_after_run: preferences.clear_query_after_run,
                            hide_after_run: preferences.hide_after_run, refocus: false });
                    Self::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                })
            }
            _ => { self.launcher_search_error = Some("The radial target is no longer available.".into()); return; }
        };
        let task = cx.background_executor().spawn(async move { let _permit = permit; effect() });
        cx.spawn(async move |root, cx| {
            if let Err(error) = task.await {
                let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
            }
        }).detach();
    }

    pub(super) fn bookkeep_radial_outcome(
        outcome: Result<multi_launcher::commands::CommandOutcome, multi_launcher::commands::CommandError>,
        action: Action, query: String, source: multi_launcher::commands::ActivationSource, limit: usize,
    ) -> Result<(), String> {
        let outcome = outcome.map(|outcome| multi_launcher::commands::normalize_outcome_for_root_policy(
            outcome, multi_launcher::universal_actions::RootLauncherPolicy::PreserveOrdinaryState,
        ));
        let receipt = super::external_launch::bookkeep_checked_action(outcome, action, query, source, limit);
        for error in receipt.history_error.iter().chain(receipt.usage_result.as_ref().and_then(|result| result.as_ref().err())) {
            tracing::warn!(%error, "Radial action bookkeeping failed");
        }
        receipt.outcome.map(|_| ()).map_err(|error| error.to_string())
    }

    pub(super) fn radial_catalog(
        &mut self,
        query: &str,
        generation: u64,
    ) -> (PersistedActionCatalog, DynamicSnapshots) {
        let needs_windows = self.radial_runtime.document.menus.iter().flat_map(|menu| &menu.rings)
            .flat_map(|ring| &ring.cells).any(|cell| matches!(cell.content,
                CellContent::Dynamic { source: multi_launcher::radial::model::DynamicSource::Windows }));
        let windows = needs_windows.then(|| self.shared_window_catalog());
        let catalog = &self.search_catalog;
        let context = ActionTargetResolverContext::new(
            &catalog.folder_aliases_lc,
            &catalog.bookmark_aliases_lc,
            catalog.saved_actions(),
        );
        let resolve = |action: &Action| ActionTargetResolver.resolve(action, &context);
        let mut entries: Vec<_> = catalog.actions.iter().map(resolve).collect();
        let mut snapshots = DynamicSnapshots {
            generation,
            applications: entries.iter().map(dynamic_candidate).collect(),
            ..Default::default()
        };
        self.project_radial_sources(&mut snapshots, &mut entries, &context,
            windows.as_ref().map(|owner| owner.window_catalog()));
        entries.extend(catalog.commands.iter().map(resolve));
        // Stock authoring persists the full action, including its display text.
        // Direct controls stay available when their search provider is hidden.
        for (label, command) in [("Show default radial menu", "radial"), ("Close radial menu", "radial close")] {
            entries.push(resolve(&Action { label: label.into(), desc: "Radial menu".into(),
                action: command.into(), args: None }));
        }
        entries.extend(self.radial_runtime.document.menus.iter().map(|menu| resolve(&Action {
            label: format!("Show radial menu {}", menu.name),
            desc: format!("Radial menu · exact ID {}", menu.id),
            action: format!("radial show {}", menu.id), args: None,
        })));
        if self.launcher_results.query == query {
            for row in &self.launcher_results.actions {
                if !matches!(
                    row.origin,
                    super::LauncherResultOrigin::Saved
                        | super::LauncherResultOrigin::Indexed { .. }
                        | super::LauncherResultOrigin::CachedCommand
                ) {
                    continue;
                }
                let entry = resolve(&row.action);
                snapshots.launcher_results.push(dynamic_candidate(&entry));
                if !entries.iter().any(|present| {
                    present.target == entry.target
                        && present.selected_action == entry.selected_action
                }) {
                    entries.push(entry);
                }
            }
        }
        (PersistedActionCatalog::new(entries), snapshots)
    }

    // The service lock must be released before invoking any launcher command.
    pub(super) fn finish_radial_work(
        &mut self,
        turn: &invocation::Turn,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use std::sync::atomic::Ordering;
        for work in std::mem::take(&mut self.radial_runtime.work) {
            if !turn.current() || !self.radial_runtime.available || designer_preview_exclusive() {
                break;
            }
            match work {
                Work::Prepare(mut envelope) => {
                    let request = &mut envelope.request;
                    if self.radial_runtime.lease.current
                        != Some((
                            request.invocation_id,
                            request.generation,
                            request.document.revision,
                        ))
                    {
                        continue;
                    }
                    self.radial_runtime.foreground = request.context.foreground.as_ref().and_then(|window| {
                        multi_launcher::window_catalog::native_window_identity(window.hwnd)
                            .filter(|native| native.pid == window.pid)
                    });
                    self.radial_runtime.keyboard_target = self.radial_runtime.foreground.and_then(|native| {
                        multi_launcher::active_window::ExternalKeyboardTarget::capture(native.hwnd, native.pid, native.tid)
                    });
                    request.invocation_query = self.query.read(cx).value().to_string();
                    let (catalog, snapshots) =
                        self.radial_catalog(&request.invocation_query, request.generation.0);
                    let resolver = RadialBindingResolver::new(&catalog, &UniversalActionRegistry);
                    if let Some(reply) = prepare(request, &resolver, &snapshots)
                        && envelope.reply.send(reply).is_ok()
                    {
                        let _ = envelope.wake.send(());
                    } else {
                        self.radial_runtime
                            .pending
                            .push(InvocationIntent::CancelRadialLifecycle {
                                id: request.invocation_id,
                                reason: LifecycleCancellation::HostFailure,
                            });
                        let _ = self.radial_runtime.wake.send(());
                    }
                }
                Work::Resolve(mut envelope) => {
                    if envelope.cancellation.load(Ordering::Acquire) {
                        continue;
                    }
                    let result = if self.radial_runtime.lease.matches(&envelope.identity) {
                        if let FrozenBinding::Deferred { binding: ActionBinding::LauncherQuery {
                            query, mode: multi_launcher::radial::model::QueryRunMode::ExecuteFirst,
                        }, .. } = &envelope.binding
                            && envelope.force_open_query.is_none()
                        {
                            if self.window_search_membership_enabled() && super::window_search::query_is_windows(query) {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Windows, turn, cx);
                                continue;
                            }
                            if self.file_search_membership_enabled() && super::file_search::typed_query(query) {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::File, turn, cx);
                                continue;
                            }
                            if self.enabled_plugins.as_ref().is_none_or(|set| set.contains("calculator"))
                                && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "calculator")
                                && super::calculator_search::eligible_query(query) {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Calculator, turn, cx);
                                continue;
                            }
                            let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
                            if query::pending_owner(query, self.enabled_plugins.as_ref(), effective.as_deref(), self.enabled_capabilities.as_ref(), self.mkmacro_search_enabled()) == Some("Note relationships") {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Notes, turn, cx);
                                continue;
                            }
                            if query::pending_owner(query, self.enabled_plugins.as_ref(), effective.as_deref(), self.enabled_capabilities.as_ref(), self.mkmacro_search_enabled()) == Some("Todo") {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Todos, turn, cx);
                                continue;
                            }
                            if query::pending_owner(query, self.enabled_plugins.as_ref(), effective.as_deref(), self.enabled_capabilities.as_ref(), self.mkmacro_search_enabled()) == Some("Timer") {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Timer, turn, cx);
                                continue;
                            }
                            if query::pending_owner(query, self.enabled_plugins.as_ref(), effective.as_deref(), self.enabled_capabilities.as_ref(), self.mkmacro_search_enabled()) == Some("Missing") {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Missing, turn, cx);
                                continue;
                            }
                            if query::pending_owner(query, self.enabled_plugins.as_ref(), effective.as_deref(), self.enabled_capabilities.as_ref(), self.mkmacro_search_enabled()) == Some("Temporary files") {
                                let query = query.clone();
                                self.start_radial_owner_query(envelope, query, RadialQueryOwner::Tempfile, turn, cx);
                                continue;
                            }
                            match self.freeze_radial_first(query) {
                                Ok((selection, _)) => DeferredResolutionResult::Ready(selection),
                                Err(reason) => {
                                    envelope.force_open_query = Some(reason);
                                    deferred(&envelope)
                                }
                            }
                        } else { deferred(&envelope) }
                    } else {
                        DeferredResolutionResult::Cancelled
                    };
                    if !envelope.cancellation.load(Ordering::Acquire)
                        && envelope
                            .reply
                            .send(DeferredResolutionReply {
                                identity: envelope.identity,
                                attempt: envelope.attempt,
                                result,
                            })
                            .is_ok()
                    {
                        let _ = envelope.wake.send(());
                    }
                }
                Work::Dispatch(mut request, invocation_current) => {
                    if !invocation_current() { continue; }
                    let mut query_row = None;
                    let mut window_close_row = None;
                    let mut typed_file = None;
                    let mut query_configuration = None;
                    let mut query_notes = None;
                    let mut query_todos = None;
                    let mut query_timer = None;
                    let mut query_missing = None;
                    let mut query_tempfile = None;
                    if let Some(origin @ DeferredDispatchOrigin::Query { query, selected_action: Some(_), .. }) = request.deferred_origin.as_ref() {
                        let query = query.clone();
                        let receipt = self.radial_runtime.query_receipt.take();
                        let current = if let Some(receipt) = receipt.as_ref().filter(|receipt| receipt.current(self, &request.identity, &query)) {
                            if receipt.window.as_ref().is_none_or(|window| self.shared_window_catalog().window_catalog().generation() == window.generation) {
                                query_configuration = Some(receipt.configuration.clone());
                                query_notes = receipt.notes.clone();
                                query_todos = receipt.todos.clone();
                                query_timer = receipt.timer.clone();
                                query_missing = receipt.missing.clone();
                                query_tempfile = receipt.tempfile.clone();
                                if let FrozenBinding::Runtime { selected_action, .. } = &request.binding {
                                    window_close_row = receipt.window.as_ref().and_then(|window| window.rows.iter().find(|row| super::window_search::row_matches_action(row, selected_action))).cloned();
                                    typed_file = receipt.file.as_ref().and_then(|receipt| receipt.as_ref()).filter(|receipt| receipt.matches(&query, selected_action)).cloned();
                                }
                                self.freeze_radial_projected_first(&query, receipt.window.as_ref(), receipt.file.as_ref(), receipt.calculator.as_ref(), receipt.notes.as_deref(), receipt.todos.as_deref(), receipt.timer.as_deref(), receipt.missing.as_deref(), receipt.tempfile.as_deref()).ok()
                            } else { None }
                        } else { self.freeze_radial_first(&query).ok() }.filter(|(selection, _)| {
                            &selection.origin == origin && selection.binding == request.binding
                                && selection.requirement == request.requirement
                        });
                        query_row = current.map(|(_, row)| row);
                        if query_row.is_none() {
                            typed_file = None;
                            let reason = "The first launcher result changed before dispatch.";
                            self.launcher_search_error = Some(reason.into());
                            if request.after_action != AfterActionPolicy::CloseTree { cx.notify(); continue; }
                            let action = Action { label: query.clone(), action: format!("query:{query}"),
                                desc: "Saved launcher query".into(), args: None };
                            request.binding = FrozenBinding::Runtime { target: ActionTarget::Generic { action: action.clone() },
                                selected_action: action, action_id: action_ids::RESULT_EXECUTE, identity: None };
                            request.requirement = InteractionRequirement::LauncherUi;
                            request.deferred_origin = Some(DeferredDispatchOrigin::Query {
                                query, mode: multi_launcher::radial::model::QueryRunMode::ExecuteFirst,
                                selected_action: None, provider_revision: None, result_catalog_versions: None,
                                explanation: Some(reason.into()),
                            });
                            query_row = None;
                        }
                    }
                    let checked_query_window = query_row.as_ref().is_some_and(|row| matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == "windows")) && window_close_row.is_some();
                    if !checked_query_window && !self.radial_identity_current(&request.binding) {
                        self.launcher_search_error = Some("The radial target is no longer available.".into());
                        continue;
                    }
                    let Some(permit) = admit_dispatch(
                        &request,
                        self.radial_runtime.document.revision,
                        &self.restart_admission,
                    ) else {
                        continue;
                    };
                    let (catalog, _) = self.radial_catalog(
                        &request.history_query,
                        request.identity.preparation_generation.0,
                    );
                    let resolver = RadialBindingResolver::new(&catalog, &UniversalActionRegistry);
                    if request.after_action == AfterActionPolicy::KeepOpen
                        && request.requirement != InteractionRequirement::None {
                        self.launcher_search_error = Some("KeepOpen is incompatible with this radial action.".into());
                        continue;
                    }
                    if let Some(row) = query_row.as_ref().filter(|row| matches!(&row.origin,
                        super::LauncherResultOrigin::Provider(name) if name == "tempfile")) {
                        use multi_launcher::commands::StorageCommand;
                        let Some(DeferredDispatchOrigin::Query { query, .. }) = request.deferred_origin.as_ref() else { continue; };
                        let query = query.clone();
                        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
                        let Some(projection) = query_tempfile.as_ref() else { continue; };
                        let Some(command) = projection.command(&query, &row.action, effective.as_deref(), self.enabled_capabilities.as_ref()) else {
                            self.launcher_search_error = Some("The radial temporary-file result changed.".into()); cx.notify(); continue;
                        };
                        if matches!(command, Command::Query(QueryCommand::Set { .. })) {
                            if request.requirement != InteractionRequirement::LauncherUi || query_configuration.as_ref().is_none_or(|configuration| !configuration.current()) {
                                continue;
                            }
                            // The exact stock navigation row follows the normal Query Set dispatch below.
                        } else {
                            let Some(configuration) = query_configuration else { continue; };
                            let turn = turn.clone();
                            let admission = self.restart_admission.clone();
                            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                                invocation_current() && turn.current() && !turn.pending() && !turn.help_pending()
                                    && !admission.is_fenced() && configuration.current());
                            let action = row.action.clone();
                            if matches!(command, Command::Storage(StorageCommand::TempfileClear | StorageCommand::TempfileDialog)) {
                                if request.requirement != InteractionRequirement::LauncherUi { continue; }
                                let clear = super::tempfile_search::UiReveal { action, query, source: request.source, command };
                                if let Err(error) = self.queue_radial_tempfile_ui(request.binding, clear, current, permit,
                                    self.radial_runtime.foreground, self.radial_runtime.document.revision, window, cx) {
                                    self.launcher_search_error = Some(error.to_string()); cx.notify();
                                }
                                continue;
                            }
                            if request.requirement != InteractionRequirement::None { continue; }
                            let listed = projection.select(&action);
                            let preferences = self.external_launch_preferences.clone();
                            let source = request.source;
                            let history_query = request.history_query;
                            let task = cx.background_executor().spawn(async move {
                                let _permit = permit;
                                let claim = std::sync::atomic::AtomicBool::new(false);
                                let effect_current = || current() && claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok();
                                if !current() { return Err("Temporary file request retired".into()); }
                                let outcome = super::tempfile_search::execute_radial(command, &action, listed.as_ref(), source,
                                    &preferences, current.as_ref(), effect_current);
                                Self::bookkeep_radial_outcome(outcome, action, history_query, source, preferences.history_limit)
                            });
                            cx.spawn(async move |root, cx| {
                                if let Err(error) = task.await {
                                    let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
                                }
                            }).detach();
                            continue;
                        }
                    }
                    let missing_dispatch = query_row.as_ref().map(|row|
                        super::missing_search::radial_dispatch(row, query_missing.as_deref()));
                    if let Some(super::missing_search::RadialDispatch::Reject) = missing_dispatch {
                        self.launcher_search_error = Some("The radial Missing target changed; check again.".into());
                        cx.notify();
                        continue;
                    }
                    if let Some(super::missing_search::RadialDispatch::Edit(index)) = missing_dispatch {
                        let Some(projection) = query_missing else { continue; };
                        if request.requirement != InteractionRequirement::LauncherUi {
                            self.launcher_search_error = Some("The radial Missing target changed; check again.".into());
                            cx.notify();
                            continue;
                        }
                        let Some(configuration) = query_configuration else { continue; };
                        let turn = turn.clone();
                        let admission = self.restart_admission.clone();
                        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                            invocation_current() && turn.current() && !turn.pending() && !turn.help_pending()
                                && !admission.is_fenced() && configuration.current());
                        if let Err(error) = self.queue_radial_missing(request.binding, projection, index, current,
                            permit, self.radial_runtime.foreground, self.radial_runtime.document.revision, window, cx) {
                            self.launcher_search_error = Some(error.to_string());
                            cx.notify();
                        }
                        continue;
                    }
                    if let Some((projection, selected)) = query_todos.as_ref().and_then(|projection|
                        query_row.as_ref().and_then(|row| projection.select(row)).map(|selected| (projection.clone(), selected)))
                    {
                        if !selected.matches_binding(&request.binding) || !projection.current() {
                            self.launcher_search_error = Some("The Todo query operation changed.".into());
                            continue;
                        }
                        let configuration = query_configuration.clone();
                        let turn = turn.clone();
                        let admission = self.restart_admission.clone();
                        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || invocation_current()
                            && turn.current() && !turn.pending() && !turn.help_pending() && !admission.is_fenced()
                            && configuration.as_ref().is_some_and(query::QueryConfigurationWitness::current));
                        let worker_current = current.clone();
                        let worker_projection = projection.clone();
                        let task = cx.background_executor().spawn(async move {
                            worker_projection.durable_current(|| worker_current())
                        });
                        let reveal = super::radial_saved_actions::TodoReveal { projection, selected, source: request.source,
                            launcher_query: self.query.read(cx).value().to_string() };
                        cx.spawn_in(window, async move |root, cx| {
                            if !task.await || !current() || !reveal.projection.current() { return; }
                            let _ = root.update_in(cx, |root, window, cx| {
                                if let Err(error) = root.queue_radial_todo(request.binding, reveal, current,
                                    permit, root.radial_runtime.foreground, root.radial_runtime.document.revision, window, cx) {
                                    root.launcher_search_error = Some(error.to_string()); cx.notify();
                                }
                            });
                        }).detach();
                        continue;
                    }
                    if let Some(notes) = query_notes.as_ref().filter(|notes| {
                        matches!(&request.binding, FrozenBinding::Runtime { selected_action, .. } if notes.mention_destination(selected_action))
                    }) {
                        let FrozenBinding::Runtime { selected_action, .. } = &request.binding else { continue; };
                        let Ok(command @ Command::Query(QueryCommand::Set { .. })) = parse_action(selected_action) else { continue; };
                        let notes = notes.clone();
                        let configuration = query_configuration.clone();
                        let turn = turn.clone();
                        let admission = self.restart_admission.clone();
                        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || invocation_current()
                            && turn.current() && !turn.pending() && !turn.help_pending() && !admission.is_fenced()
                            && configuration.as_ref().is_some_and(query::QueryConfigurationWitness::current));
                        let worker_current = current.clone();
                        let worker_notes = notes.clone();
                        let mention = super::radial_saved_actions::MentionReveal { projection: notes.clone(), action: selected_action.clone(), source: request.source };
                        let task = cx.background_executor().spawn(async move {
                            worker_notes.durable_mention_current(|| worker_current())
                        });
                        cx.spawn_in(window, async move |root, cx| {
                            if !task.await || !current() || !notes.current() { return; }
                            let _ = root.update_in(cx, |root, window, cx| {
                                if !current() || !notes.current() { return; }
                                if let Err(error) = root.queue_radial_mention_query(request.binding, command, mention, current, permit,
                                    root.radial_runtime.foreground, root.radial_runtime.document.revision, window, cx) {
                                    root.launcher_search_error = Some(error.to_string()); cx.notify();
                                }
                            });
                        }).detach();
                        continue;
                    }
                    if let Some(file) = typed_file.filter(|_| query_row.as_ref().is_some_and(|row| matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == "file_search"))) {
                        let Some(configuration) = query_configuration else { continue; };
                        let turn = turn.clone();
                        let admission = self.restart_admission.clone();
                        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || invocation_current() && turn.current() && !turn.pending() && !turn.help_pending() && !admission.is_fenced() && configuration.current());
                        if let Err(error) = self.queue_radial_file_search(request.binding, file, current, permit, self.radial_runtime.foreground, self.radial_runtime.document.revision, window, cx) {
                            self.launcher_search_error = Some(error.to_string()); cx.notify();
                        }
                        continue;
                    }
                    if let Some((projection, selected)) = query_timer.as_ref().and_then(|projection|
                        query_row.as_ref().and_then(|row| projection.select(row)).map(|selected| (projection.clone(), selected)))
                    {
                        if !selected.matches_binding(&request.binding) || !projection.root_current(self)
                            || request.requirement != InteractionRequirement::None {
                            self.launcher_search_error = Some("The radial Timer operation changed.".into());
                            continue;
                        }
                        let Some(configuration) = query_configuration else { continue; };
                        let Some(exact) = selected.occurrence else { continue; };
                        let turn = turn.clone();
                        let admission = self.restart_admission.clone();
                        let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                            invocation_current() && turn.current() && !turn.pending() && !turn.help_pending()
                                && !admission.is_fenced() && configuration.current());
                        let session = projection.session();
                        let preferences = self.external_launch_preferences.clone();
                        let action = selected.action.clone();
                        let query = request.history_query;
                        let source = request.source;
                        let task = cx.background_executor().spawn(async move {
                            use std::sync::atomic::AtomicBool;
                            let _permit = permit;
                            let claimed = AtomicBool::new(false);
                            // Recheck the complete projection before taking the Timer owner's locks.
                            // The owner's generation check protects the occurrence inside those locks.
                            if !current() || !projection.current() { return Err("Timer query changed.".into()); }
                            let effect = session.set_timer_paused_if(exact.id, exact.generation, exact.kind, exact.paused,
                                || current(), || current() && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok())
                                .map_err(anyhow::Error::msg).and_then(|changed| {
                                    anyhow::ensure!(changed, "Timer changed; choose the current result again.");
                                    Ok(())
                                });
                            let outcome = multi_launcher::commands::CommandBus.complete_checked_timer_search_mutation(
                                selected.command(), &action, source, multi_launcher::commands::LauncherRunPreferences {
                                    clear_query_after_run: preferences.clear_query_after_run,
                                    hide_after_run: preferences.hide_after_run, refocus: false,
                                }, effect);
                            Self::bookkeep_radial_outcome(outcome, action, query, source, preferences.history_limit)
                        });
                        cx.spawn(async move |root, cx| {
                            if let Err(error) = task.await {
                                let _ = root.update(cx, |root, cx| { root.launcher_search_error = Some(error); cx.notify(); });
                            }
                        }).detach();
                        continue;
                    }
                    match dispatch_command(&request, &resolver) {
                        Some((_, command @ Command::System(multi_launcher::commands::SystemCommand::WindowClose(_))))
                            if request.requirement == InteractionRequirement::Confirmation => {
                            let Some(row) = window_close_row else { continue; };
                            let FrozenBinding::Runtime { identity: Some(RuntimeTargetIdentity::WindowNativeSnapshot { catalog_generation, .. }), .. } = &request.binding else { continue; };
                            let turn = turn.clone();
                            let admission = self.restart_admission.clone();
                            let catalog = self.shared_window_catalog();
                            let generation = *catalog_generation;
                            let Some(configuration) = query_configuration else { continue; };
                            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || invocation_current() && turn.current()
                                && !turn.pending() && !turn.help_pending() && !admission.is_fenced() && configuration.current() && catalog.window_catalog().generation() == generation);
                            let close = super::radial_saved_actions::WindowCloseReveal { row, generation, query: request.history_query, source: request.source,
                                catalog_revision: self.search_catalog.canonical_revision, versions: multi_launcher::radial::dynamic::MutableResultCatalogVersions::current(),
                                enabled: self.enabled_plugins.clone(), caps: self.enabled_capabilities.clone(), membership_pending: self.plugin_membership_pending };
                            if let Err(error) = self.queue_radial_window_close_review(request.binding, command, close, current, permit,
                                self.radial_runtime.foreground, self.radial_runtime.document.revision, window, cx) {
                                self.launcher_search_error = Some(error.to_string()); cx.notify();
                            }
                        }
                        Some((action, command)) if matches!(&request.binding, FrozenBinding::Runtime {
                            target: ActionTarget::MkMacro { .. } | ActionTarget::Note { .. }, ..
                        } | FrozenBinding::Runtime {
                            target: ActionTarget::Snippet { .. }, identity: Some(RuntimeTargetIdentity::SnippetSnapshot { requires_launcher: true, .. }), ..
                        }) => {
                            let turn = turn.clone();
                            let admission = self.restart_admission.clone();
                            let invocation_current = invocation_current.clone();
                            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move ||
                                invocation_current() && turn.current() && !turn.pending() && !turn.help_pending() && !admission.is_fenced()
                                    && query_configuration.as_ref().is_none_or(query::QueryConfigurationWitness::current)
                                    && query_notes.as_ref().is_none_or(|notes| notes.current()));
                            let note_history = query_row.as_ref().filter(|row| matches!(row.origin, super::LauncherResultOrigin::Note { .. }))
                                .map(|_| super::radial_saved_actions::NoteHistory { action: action.clone(), query: request.history_query.clone(),
                                    source: request.source, limit: self.external_launch_preferences.history_limit });
                            if let Err(error) = self.queue_radial_saved_action(
                                request.binding, command, current, permit, self.radial_runtime.foreground,
                                self.radial_runtime.keyboard_target, action, request.history_query, request.source,
                                note_history, self.radial_runtime.document.revision, window, cx,
                            ) { self.launcher_search_error = Some(error.to_string()); cx.notify(); }
                        }
                        Some((action, command)) if matches!(&request.binding, FrozenBinding::Runtime {
                            identity: Some(RuntimeTargetIdentity::CalculatorScalar { .. } | RuntimeTargetIdentity::CalculatorHistory { .. }), ..
                        } | FrozenBinding::Runtime {
                            target: ActionTarget::Window { .. } | ActionTarget::ClipboardEntry { .. } | ActionTarget::Snippet { .. }, ..
                        }) => {
                            self.dispatch_radial_catalog_action(&request.binding, action, command, request.history_query, request.source, permit, window_close_row, query_configuration, turn, invocation_current, cx);
                        }
                        Some((action, Command::External(command))) => {
                            let root_policy = external_root_policy(&request);
                            let indexed =
                                &self.search_catalog.actions[self.search_catalog.saved_count..];
                            let exact_index = query_row.as_ref().and_then(|row| match row.origin {
                                super::LauncherResultOrigin::Indexed { generation, index }
                                    if self.search_catalog.index_generation == Some(generation)
                                    && indexed.get(index) == Some(&action) => Some(index),
                                _ => None,
                            });
                            let legacy_index = request.deferred_origin.is_none().then(|| indexed.iter().position(|row| row == &action)).flatten();
                            if let Some(index) = exact_index.or(legacy_index) {
                                let Some(generation) = self.search_catalog.index_generation else {
                                    continue;
                                };
                                let row = super::LauncherSearchResult {
                                    action: action.clone(),
                                    origin: super::LauncherResultOrigin::Indexed {
                                        generation,
                                        index,
                                    },
                                    display_label: None,
                                    hide_description: false,
                                };
                                if let Some(authority) =
                                    super::indexed_applications::admitted_result(
                                        &row,
                                        self.indexed_applications.snapshot.as_ref(),
                                        indexed,
                                    )
                                {
                                    self.start_indexed_launch_with_policy(
                                        action,
                                        command,
                                        authority,
                                        request.history_query,
                                        request.source,
                                        None,
                                        root_policy,
                                        window,
                                        cx,
                                    );
                                }
                            } else {
                                if query_row.as_ref().is_some_and(|row| matches!(row.origin, super::LauncherResultOrigin::Indexed { .. })) {
                                    self.launcher_search_error = Some("The indexed first result is no longer available.".into());
                                    cx.notify();
                                    continue;
                                }
                                let association = query_row.as_ref().and_then(|row| {
                                    super::external_launch::provider_association(&row.origin, &row.action).map(|(kind, _)| kind)
                                        .or_else(|| row.saved_url().map(|_| super::external_launch::AssociationKind::SavedUrl))
                                });
                                self.start_external_launch_with_policy(
                                    action,
                                    command,
                                    request.history_query,
                                    request.source,
                                    association,
                                    None,
                                    root_policy,
                                    window,
                                    cx,
                                );
                            }
                        }
                        Some((action, command)) => {
                            let Ok(route) =
                                super::classify_installed_search_command(&command, request.source)
                            else {
                                continue;
                            };
                            let show = matches!(route, super::InstalledSearchRoute::QuerySet(_));
                            let invocation = multi_launcher::commands::CommandInvocation {
                                command,
                                original_action: action,
                                query_override: None,
                                source: request.source,
                            };
                            let visible = self.root_visibility.visible.load(Ordering::Acquire);
                            let epoch = self.claim_search_command_epoch();
                            self.dispatch_installed_route(
                                super::InstalledSearchInvocation { invocation, route },
                                request.history_query,
                                epoch,
                                permit,
                                window,
                                cx,
                            );
                            if show
                                && !visible
                                && turn.current()
                                && !self.restart_admission.is_fenced()
                            {
                                turn.publish_tap();
                            }
                            if let Some(DeferredDispatchOrigin::Query {
                                explanation: Some(reason),
                                ..
                            }) = request.deferred_origin
                            {
                                self.launcher_search_error = Some(reason);
                            }
                        }
                        _ => {
                            self.launcher_search_error =
                                Some("The radial action is no longer available.".into())
                        }
                    }
                    cx.notify();
                }
            }
        }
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
        if designer_preview_exclusive() {
            return Err("Stop the Radial Designer preview before opening a production menu.".into());
        }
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
        self.invalidate_saved_invocation();
        Ok(())
    }

    fn open_radial_editor(&mut self, _: bool) {
        // The command entry rejects authoring before invoking the shared handler.
    }
}

fn designer_preview_exclusive() -> bool {
    use multi_launcher::hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners};
    exclusive_owners() & ExclusiveOwner::RadialDesignerPreview as u32 != 0
}

fn designer_preview_blocks_intent(intent: &InvocationIntent) -> bool {
    matches!(intent, InvocationIntent::OpenRadial { .. } | InvocationIntent::OpenExternalRadial { .. }
        | InvocationIntent::ToggleDirectMenu { .. } | InvocationIntent::ActivateItem { .. }
        | InvocationIntent::Navigate { .. } | InvocationIntent::ToggleLegacyLauncher { .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn designer_preview_blocks_open_but_drains_release_and_cancel() {
        let id = InvocationId(42);
        assert!(designer_preview_blocks_intent(&InvocationIntent::OpenExternalRadial {
            id, menu_id: RadialDocument::starter().default_menu_id,
            context_token: 42, interaction: InteractionMode::default(), trigger_still_down: true,
        }));
        assert!(designer_preview_blocks_intent(&InvocationIntent::ToggleLegacyLauncher { id }));
        assert!(!designer_preview_blocks_intent(&InvocationIntent::TriggerReleased { id }));
        assert!(!designer_preview_blocks_intent(&InvocationIntent::CancelRadialLifecycle {
            id, reason: LifecycleCancellation::PriorityPreempted,
        }));
        assert!(!designer_preview_blocks_intent(&InvocationIntent::CloseRadial { session_id: None }));
    }

    #[::core::prelude::v1::test]
    fn catalog_actions_require_a_matching_runtime_receipt() {
        use multi_launcher::radial::dynamic::RuntimeTargetIdentity;
        let action = Action { label: "Snippet".into(), desc: "Snippet".into(), action: "snippet:run:test".into(), args: None };
        let mut binding = FrozenBinding::Runtime {
            target: ActionTarget::Snippet { alias: "test".into() }, selected_action: action,
            action_id: action_ids::RESULT_EXECUTE, identity: None,
        };
        assert!(!catalog_receipt_matches(&binding));
        if let FrozenBinding::Runtime { identity, .. } = &mut binding {
            *identity = Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version: 4, requires_launcher: false });
        }
        assert!(catalog_receipt_matches(&binding));
        assert!(!catalog_receipt_matches(&FrozenBinding::Informational));
    }

    #[::core::prelude::v1::test]
    fn deferred_window_dispatch_requires_exact_native_operation_receipt() {
        use multi_launcher::commands::SystemCommand;
        use multi_launcher::window_catalog::{WindowNativeIdentity, WindowTargetIdentity};
        let catalog = PersistedActionCatalog::new(Vec::new());
        let resolver = RadialBindingResolver::new(&catalog, &UniversalActionRegistry);
        for (operation, expected) in [("switch", SystemCommand::WindowSwitch(42)), ("close", SystemCommand::WindowClose(42))] {
            let action = Action { label: "Window".into(), desc: "Windows".into(), action: format!("window:{operation}:42"), args: None };
            let mut request = dispatch();
            request.deferred_origin = Some(DeferredDispatchOrigin::Query { query: "win".into(), mode: multi_launcher::radial::model::QueryRunMode::ExecuteFirst,
                selected_action: Some(action.clone()), provider_revision: Some(1), result_catalog_versions: None, explanation: None });
            request.binding = FrozenBinding::Runtime { target: ActionTarget::Window { hwnd: 42 }, selected_action: action,
                action_id: if operation == "close" { action_ids::WINDOW_CLOSE } else { action_ids::RESULT_EXECUTE }, identity: None };
            assert!(dispatch_command(&request, &resolver).is_none());
            if let FrozenBinding::Runtime { identity, .. } = &mut request.binding {
                *identity = Some(RuntimeTargetIdentity::WindowNativeSnapshot {
                    target: WindowTargetIdentity { hwnd: 42, pid: 7, executable: None, process_path: None, class_name: None },
                    native: WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 }, catalog_generation: 1,
                });
            }
            assert!(matches!(dispatch_command(&request, &resolver), Some((_, Command::System(command))) if command == expected));
            if let FrozenBinding::Runtime { target, .. } = &mut request.binding { *target = ActionTarget::Window { hwnd: 43 }; }
            assert!(dispatch_command(&request, &resolver).is_none());
        }
    }

    fn dispatch() -> RadialDispatchRequest {
        RadialDispatchRequest {
            identity: RadialDispatchIdentity {
                session_id: SessionId::new("active"),
                selected_cell_id: "one".into(),
                invocation_id: InvocationId(8),
                session_generation: 1,
                token: multi_launcher::radial::session::DispatchToken {
                    session_generation: 1,
                    ordinal: 1,
                },
                config_revision: ConfigRevision(1),
                preparation_generation: PreparationGeneration(12),
            },
            binding: FrozenBinding::Informational,
            requirement: InteractionRequirement::None,
            deferred_origin: None,
            history_query: "captured".into(),
            context: multi_launcher::radial::context::InvocationContext::empty(8),
            after_action: AfterActionPolicy::CloseTree,
            source: multi_launcher::commands::ActivationSource::RadialRelease,
        }
    }

    #[::core::prelude::v1::test]
    fn automatic_query_preserves_root_even_when_radial_remains_open() {
        use multi_launcher::universal_actions::RootLauncherPolicy;
        let mut request = dispatch();
        request.deferred_origin = Some(DeferredDispatchOrigin::Query {
            query: "tool".into(), mode: multi_launcher::radial::model::QueryRunMode::ExecuteFirst,
            selected_action: Some(Action { label: "Tool".into(), desc: String::new(), action: "tool.exe".into(), args: None }),
            provider_revision: Some(1), result_catalog_versions: None, explanation: None,
        });
        for policy in [AfterActionPolicy::KeepOpen, AfterActionPolicy::CloseTree] {
            request.after_action = policy;
            assert_eq!(external_root_policy(&request), RootLauncherPolicy::PreserveOrdinaryState);
        }
        request.deferred_origin = None;
        assert_eq!(external_root_policy(&request), RootLauncherPolicy::Legacy);
    }

    #[::core::prelude::v1::test]
    fn active_actions_and_closed_handoffs_consume_only_the_current_token() {
        let mut request = dispatch();
        let mut lease = Lease {
            current: Some((
                InvocationId(8),
                PreparationGeneration(12),
                ConfigRevision(1),
            )),
            opened: Some(request.identity.session_id.clone()),
            ..Default::default()
        };
        assert!(!lease.consume(&request));
        request.after_action = AfterActionPolicy::KeepOpen;
        request.requirement = InteractionRequirement::ExternalInput;
        assert!(!lease.consume(&request));
        request.requirement = InteractionRequirement::None;
        assert!(lease.consume(&request));
        assert!(!lease.consume(&request));
        request.identity.token.ordinal += 1;
        assert!(lease.consume(&request));
        request.identity.token.ordinal += 1;
        request.after_action = AfterActionPolicy::CloseTree;
        lease.closed = Some(SessionId::new("stale"));
        assert!(!lease.consume(&request));
        lease.closed = lease.opened.clone();
        request.identity.preparation_generation.0 += 1;
        assert!(!lease.consume(&request));
        request.identity.preparation_generation.0 -= 1;
        assert!(lease.consume(&request));
        assert!(!lease.consume(&request));
    }

    #[::core::prelude::v1::test]
    fn restart_and_revision_changes_block_even_acknowledged_dispatch() {
        let request = dispatch();
        let admission = Arc::new(super::super::RestartAdmission::default());
        assert!(admit_dispatch(&request, ConfigRevision(2), &admission).is_none());
        assert!(admit_dispatch(&request, ConfigRevision(1), &admission).is_some());
        admission.fence();
        assert!(admit_dispatch(&request, ConfigRevision(1), &admission).is_none());
    }

    #[::core::prelude::v1::test]
    fn stable_action_revalidates_against_the_live_catalog() {
        use multi_launcher::universal_actions::{PersistedUniversalActionRef, PersistableActionTargetRef,
            ResolvedActionTarget};
        let mut request = dispatch();
        let action = Action { label: "Close radial menu".into(), desc: "Radial menu".into(),
            action: "radial close".into(), args: None };
        let catalog = PersistedActionCatalog::new(vec![ResolvedActionTarget {
            target: ActionTarget::Generic { action: action.clone() }, selected_action: action.clone(),
            custom_action_index: None,
        }]);
        let resolver = RadialBindingResolver::new(&catalog, &UniversalActionRegistry);
        request.binding = FrozenBinding::Stable(ActionBinding::Persisted {
            action: PersistedUniversalActionRef { target: Some(PersistableActionTargetRef::LegacyAction { action }),
                action_id: action_ids::RESULT_EXECUTE },
        });
        assert!(matches!(dispatch_command(&request, &resolver), Some((_, Command::Radial(RadialCommand::Close)))));
        let empty = PersistedActionCatalog::new(Vec::new());
        assert!(dispatch_command(&request, &RadialBindingResolver::new(&empty, &UniversalActionRegistry)).is_none());
    }

    #[::core::prelude::v1::test]
    fn prepared_exact_command_round_trips_to_typed_dispatch_without_effects() {
        let mut request = dispatch();
        let mut document = RadialDocument::starter();
        let menu = &mut document.menus[0];
        let cell = &mut menu.rings[0].cells[0];
        cell.content = CellContent::Action {
            binding: ActionBinding::ExactCommand {
                command: "radial close".into(),
                args: None,
            },
        };
        cell.after_action = AfterActionPolicy::CloseTree;
        let id = cell.id.clone();
        let prepare_request = RadialPrepareRequest {
            generation: request.identity.preparation_generation,
            invocation_id: request.identity.invocation_id,
            requested_menu_id: menu.id.clone(),
            document: Arc::new(document),
            context: request.context.clone(),
            invocation_query: request.history_query.clone(),
            allow_context_rules: false,
        };
        let catalog = PersistedActionCatalog::new(Vec::new());
        let resolver = RadialBindingResolver::new(&catalog, &UniversalActionRegistry);
        let prepared = prepare(&prepare_request, &resolver, &DynamicSnapshots::default()).unwrap();
        assert_eq!(prepared.frames.len(), prepare_request.document.menus.len());
        let cell = &prepared.frame.cells[&id];
        assert!(cell.availability.is_selectable());
        assert_eq!(cell.history_query, "captured");
        let envelope = DeferredResolutionEnvelope {
            identity: request.identity.clone(),
            attempt: 4,
            binding: cell.binding.clone(),
            history_query: cell.history_query.clone(),
            last_provider_revision: None,
            wait_for_provider_change: false,
            force_open_query: None,
            cancellation: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            reply: std::sync::mpsc::channel().0,
            wake: std::sync::mpsc::channel().0,
        };
        let DeferredResolutionResult::Ready(result) = deferred(&envelope) else {
            panic!("expected typed resolution")
        };
        request.binding = result.binding;
        request.requirement = result.requirement;
        request.deferred_origin = Some(result.origin);
        assert!(matches!(
            dispatch_command(&request, &resolver),
            Some((_, Command::Radial(RadialCommand::Close)))
        ));
        request.deferred_origin = Some(DeferredDispatchOrigin::ExactCommand {
            command: "radial".into(),
            args: None,
        });
        assert!(dispatch_command(&request, &resolver).is_none());
    }

    #[::core::prelude::v1::test]
    fn typed_controls_resolve_once_reject_unknown_and_retire_pending_commands() {
        let document = Arc::new(RadialDocument::starter());
        let default_menu = document.menus[0].id.clone();
        let (wake, receiver) = std::sync::mpsc::channel();
        let mut runtime = Runtime {
            launcher_notices: invocation::PendingLauncherToggles::default(),
            publication: None,
            dashboard_source: None,
            macro_source: Default::default(),
            sources: sources::Sources::default(),
            controller: RadialController::new(document.clone(), false, wake.clone()),
            document,
            default_menu: default_menu.clone(),
            enabled: true,
            available: true,
            always_on_top: false,
            wake,
            next_command: FIRST_COMMAND,
            pending: Vec::new(),
            work: Vec::new(),
            lease: Lease::default(),
            foreground: None,
            keyboard_target: None,
            external: HashMap::new(),
            saved_invocation_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            query_active: false,
            query_receipt: None,
            query_configuration_epoch: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        let old_invocation = runtime.saved_invocation_current();
        assert!(old_invocation());
        runtime.work.push(Work::Dispatch(dispatch(), old_invocation.clone()));
        runtime.command(&RadialCommand::ShowDefault).unwrap();
        assert!(!old_invocation(), "a new request retires the prior prompt before preparation");
        let Some(Work::Dispatch(_, queued_current)) = runtime.work.pop() else { panic!("queued dispatch"); };
        assert!(!queued_current(), "a queued dispatch retains its original invocation receipt");
        let next_invocation = runtime.saved_invocation_current();
        assert!(next_invocation());
        runtime
            .command(&RadialCommand::Show(default_menu.as_str().into()))
            .unwrap();
        assert!(!next_invocation(), "a second request retires the preceding invocation");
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
