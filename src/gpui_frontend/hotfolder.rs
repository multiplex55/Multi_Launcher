//! Attached, passive Hot Folder rule authoring. Only explicit Save calls the store.
use super::*;
mod history;
mod jump;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::{
    commands::HotFolderCommand,
    hotfolder::{
        HotFolderRule, HotFolderRulesSnapshot, RuleAction, RuleTrigger, RuleId, HotFolderEventKind,
        ActionCapability, relative_path_beneath, evaluate_rule_conditions,
        StrongActionConfirmation, HotFolderExternalActionAdapter, HotFolderExternalActionRequest,
        HotFolderExternalActionOutcome, HotFolderTerminalStatus, HotFolderExecutionPhase,
    },
    gui::hotfolder_runtime::{HotFolderRuntimeDriver, HotFolderCapabilityInputs, HotFolderEnablePreview, HotFolderRequestStatus, HotFolderMembershipReservation},
    plugin::Plugin,
    plugins::hotfolder::HotFolderPlugin,
};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::HotFolder;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 680.,
    height: 420.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 940.,
    height: 660.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::HotFolder(HotFolderCommand::Open))
    ) && search_providers::search_routed(
        [&HotFolderPlugin as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == HotFolderPlugin.name() && current == *action)
}

pub(super) fn cached_command_is_current(
    commands: &[Action],
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|plugins| plugins.contains("hotfolder"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "hotfolder")
        && matches!(parse_action(action), Ok(Command::HotFolder(_)))
        && HotFolderPlugin.commands().contains(action)
        && commands.contains(action)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Receipt {
    mount: MountIdentity,
    generation: u64,
}

#[derive(Clone, Copy)]
enum Intent {
    New,
    Choose,
    ChooseDestination,
    ChooseSample,
    TestSample,
    Save,
    Cancel,
    Reload,
}

struct Editor {
    edits: u64,
    mode: EditorMode,
    expected_revision: u64,
    rule: HotFolderRule,
    name: Entity<InputState>,
    prefix: Entity<InputState>,
    suffix: Entity<InputState>,
    glob: Entity<InputState>,
    extensions: Entity<InputState>,
    interval: Entity<InputState>,
    observations: Entity<InputState>,
    timeout: Entity<InputState>,
    sample: Option<PathBuf>,
    sample_event: HotFolderEventKind,
    sample_result: Option<SampleResult>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorMode {
    New,
    Existing,
}

struct DeleteConfirmation {
    receipt: Receipt,
    revision: u64,
    id: RuleId,
    name: String,
}

fn reviewed_delete<'a>(confirmation: &DeleteConfirmation, receipt: Receipt, snapshot: &'a HotFolderRulesSnapshot, confirmed: bool) -> Option<&'a HotFolderRule> {
    if !confirmed || confirmation.receipt != receipt || snapshot.revision != confirmation.revision || snapshot.is_write_blocked() {
        return None;
    }
    snapshot.rules.iter().find(|rule| rule.id == confirmation.id && rule.name == confirmation.name)
}

fn edited_rule(mut rule: HotFolderRule, name: String, rename: Option<(String, String)>) -> HotFolderRule {
    rule.name = name;
    if let (RuleAction::Rename { prefix, suffix }, Some((new_prefix, new_suffix))) = (&mut rule.action, rename) {
        *prefix = new_prefix;
        *suffix = new_suffix;
    }
    rule.enabled = false;
    rule
}

fn new_rule() -> HotFolderRule {
    HotFolderRule::new(
        "",
        PathBuf::new(),
        RuleAction::Rename {
            prefix: String::new(),
            suffix: String::new(),
        },
    )
}

impl Editor {
    fn new(expected_revision: u64, window: &mut Window, cx: &mut Context<HotFolderView>) -> Self {
        Self::from_rule(EditorMode::New, expected_revision, new_rule(), window, cx)
    }

    fn from_rule(mode: EditorMode, expected_revision: u64, rule: HotFolderRule, window: &mut Window, cx: &mut Context<HotFolderView>) -> Self {
        let (prefix, suffix) = match &rule.action {
            RuleAction::Rename { prefix, suffix } => (prefix.clone(), suffix.clone()),
            _ => (String::new(), String::new()),
        };
        let mut field = |limit, value: String| {
            cx.new(|cx| {
                InputState::new(window, cx).default_value(value).validate(move |value, _| value.chars().count() <= limit)
            })
        };
        let mut editor = Self {
            edits: 0,
            mode,
            expected_revision,
            name: field(128usize, rule.name.clone()),
            prefix: field(64, prefix),
            suffix: field(64, suffix),
            glob: field(128, rule.filter.glob.clone().unwrap_or_default()),
            extensions: field(4096, rule.filter.extensions.join(", ")),
            interval: field(20, rule.settle.sample_interval_ms.to_string()),
            observations: field(3, rule.settle.stable_observations.to_string()),
            timeout: field(20, rule.settle.timeout_ms.to_string()),
            sample: None,
            sample_event: HotFolderEventKind::Created,
            sample_result: None,
            _subscriptions: Vec::new(),
            rule,
        };
        for input in [&editor.name, &editor.prefix, &editor.suffix, &editor.glob, &editor.extensions,
            &editor.interval, &editor.observations, &editor.timeout] {
            editor._subscriptions.push(cx.subscribe(input, |view: &mut HotFolderView, source, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) && view.editor.as_ref().is_some_and(|editor|
                    [&editor.name, &editor.prefix, &editor.suffix, &editor.glob, &editor.extensions,
                     &editor.interval, &editor.observations, &editor.timeout].into_iter().any(|field| *field == source)) {
                    if let Some(editor) = &mut view.editor {
                        editor.sample_result = None;
                        editor.edits = editor.edits.wrapping_add(1);
                    }
                    cx.notify();
                }
            }));
        }
        editor
    }

    fn draft(&self, cx: &App) -> HotFolderRule {
        let rename = matches!(self.rule.action, RuleAction::Rename { .. }).then(|| (
            self.prefix.read(cx).value().to_string(),
            self.suffix.read(cx).value().to_string(),
        ));
        let rule = edited_rule(self.rule.clone(), self.name.read(cx).value().to_string(), rename);
        apply_editor_fields(rule, &self.glob.read(cx).value().to_string(), &self.extensions.read(cx).value().to_string(),
            &self.interval.read(cx).value().to_string(), &self.observations.read(cx).value().to_string(),
            &self.timeout.read(cx).value().to_string())
    }

    fn select_action(&mut self, choice: NativeActionChoice, window: &mut Window, cx: &mut Context<HotFolderView>) {
        let entering_rename = choice == NativeActionChoice::Rename && !matches!(self.rule.action, RuleAction::Rename { .. });
        select_native_action(&mut self.rule, choice);
        if entering_rename {
            self.prefix.update(cx, |input, cx| input.set_value("", window, cx));
            self.suffix.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }
}

fn apply_editor_fields(mut rule: HotFolderRule, glob: &str, extensions: &str, interval: &str, observations: &str, timeout: &str) -> HotFolderRule {
    rule.filter.glob = (!glob.trim().is_empty()).then(|| glob.trim().to_owned());
    rule.filter.extensions = extensions.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
    rule.settle.sample_interval_ms = interval.trim().parse().unwrap_or(0);
    rule.settle.stable_observations = observations.trim().parse().unwrap_or(0);
    rule.settle.timeout_ms = timeout.trim().parse().unwrap_or(0);
    rule
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerTarget { Root, Destination, Sample }

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeActionChoice { Copy, Move, Rename }

fn select_native_action(rule: &mut HotFolderRule, choice: NativeActionChoice) {
    let destination = match &rule.action {
        RuleAction::Copy { destination } | RuleAction::Move { destination } => destination.clone(),
        _ => PathBuf::new(),
    };
    if matches!((&rule.action, choice),
        (RuleAction::Copy { .. }, NativeActionChoice::Copy) |
        (RuleAction::Move { .. }, NativeActionChoice::Move) |
        (RuleAction::Rename { .. }, NativeActionChoice::Rename)) { return; }
    rule.action = match choice {
        NativeActionChoice::Copy => RuleAction::Copy { destination },
        NativeActionChoice::Move => RuleAction::Move { destination },
        NativeActionChoice::Rename => RuleAction::Rename { prefix: String::new(), suffix: String::new() },
    };
}

#[derive(Clone, PartialEq)]
struct SampleRequest {
    mount: MountIdentity,
    rule: HotFolderRule,
    sample: PathBuf,
    event: HotFolderEventKind,
}

impl SampleRequest {
    fn matches(&self, mount: MountIdentity, rule: &HotFolderRule, sample: Option<&PathBuf>, event: HotFolderEventKind) -> bool {
        self.mount == mount && self.rule == *rule && Some(&self.sample) == sample && self.event == event
    }
}

struct SampleResult {
    request: SampleRequest,
    description: String,
    sources: Option<SampleSources>,
}

struct SampleSources {
    launcher: Option<Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>>,
    document: Option<Arc<multi_launcher::mkmacro::MkMacroDocument>>,
    macro_available: bool,
}

impl SampleSources {
    fn launcher_current(&self, live: Option<&Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>>) -> bool {
        same_optional_snapshot(self.launcher.as_ref(), live)
    }
}

#[derive(Clone, Copy)]
struct SampleActions {
    macro_available: bool,
    launcher_available: bool,
}

impl HotFolderExternalActionAdapter for SampleActions {
    fn supports(&self, action: &RuleAction) -> bool {
        match action {
            RuleAction::MkMacro { .. } => self.macro_available,
            RuleAction::RegisteredLauncherAction { reference, .. } => self.launcher_available
                && matches!(reference.target.as_ref(),
                    Some(multi_launcher::universal_actions::PersistableActionTargetRef::CustomAction { action })
                        if saved_application(action).is_some()),
            _ => false,
        }
    }

    fn dispatch(&self, request: HotFolderExternalActionRequest, _: &multi_launcher::file_operations::ScanCancellation) -> HotFolderExternalActionOutcome {
        HotFolderExternalActionOutcome {
            operation_id: request.operation_id, macro_run_id: None,
            status: HotFolderTerminalStatus::Failure, phase: HotFolderExecutionPhase::Admission,
            reason: Some("Sample previews cannot execute actions.".into()),
        }
    }
}

#[cfg(test)]
fn evaluate_native_sample(request: SampleRequest) -> SampleResult {
    evaluate_sample_with_inputs(request, &HotFolderCapabilityInputs::empty(), SampleActions {
        macro_available: false, launcher_available: false,
    })
}

fn evaluate_sample_with_inputs(request: SampleRequest, inputs: &HotFolderCapabilityInputs, adapter: SampleActions) -> SampleResult {
    let condition = (|| -> Result<String, String> {
        let root = std::fs::canonicalize(&request.rule.watched_root).map_err(|_| "Watched root is unavailable".to_owned())?;
        if !std::fs::metadata(&root).is_ok_and(|m| m.is_dir()) { return Err("Watched root is not a directory".into()); }
        let sample = std::fs::canonicalize(&request.sample).map_err(|_| "Sample is unavailable".to_owned())?;
        let relative = relative_path_beneath(&root, &sample).ok_or("Sample is outside the watched root")?;
        let metadata = std::fs::metadata(&sample).map_err(|_| "Sample metadata is unavailable".to_owned())?;
        if !metadata.is_file() { return Err("Sample is not a file".into()); }
        evaluate_rule_conditions(&request.rule, request.event, &relative)
            .map_err(str::to_owned)?;
        let filename = sample.file_name().ok_or("Sample has no filename")?;
        let plan = match &request.rule.action {
            RuleAction::Copy { destination } => format!("Copy to {}", destination.join(filename).display()),
            RuleAction::Move { destination } => format!("Move to {}", destination.join(filename).display()),
            RuleAction::Rename { prefix, suffix } => {
                let next = multi_launcher::batch_rename::transform_filename_with_prefix_suffix(filename, prefix, suffix)
                    .map_err(|_| "Rename plan is invalid".to_owned())?;
                format!("Rename to {}", sample.with_file_name(next).display())
            }
            action @ RuleAction::RegisteredLauncherAction { .. } =>
                format!("Run the exact registered primary action · {}", action_summary(action)),
            RuleAction::MkMacro { macro_id, .. } =>
                format!("Run exact MkMacro ID {macro_id} with its validated defaults"),
        };
        Ok(format!("Sample matches · {} bytes · {plan}", metadata.len()))
    })();
    let capability = match inputs.evaluate_rule(&request.rule, &adapter) {
        ActionCapability::Supported { .. } => "Action available".to_owned(),
        ActionCapability::Unsupported { reason } | ActionCapability::Unavailable { reason } |
        ActionCapability::Invalid { reason } => reason.to_owned(),
    };
    let description = format!("{} · {capability}", condition.unwrap_or_else(|error| error));
    SampleResult { request, description, sources: None }
}

struct NativeActions;

/// The launcher owner publishes only canonical saved application identities. A
/// snapshot is also the dispatch lease, so replacement revokes in-flight work.
#[derive(Clone, Default)]
pub(super) struct LauncherPublication(
    Arc<std::sync::RwLock<Option<Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>>>>,
    Arc<std::sync::atomic::AtomicUsize>,
);

impl LauncherPublication {
    pub(super) fn publish(&self, rows: &[Action], folders: &HashMap<String, Option<String>>, bookmarks: &HashMap<String, Option<String>>) {
        let context = ActionTargetResolverContext::new(folders, bookmarks, rows);
        let mut targets = Vec::new();
        let mut omitted_aliases = 0;
        for row in rows.iter().filter(|row| saved_application(row).is_some()) {
            let target = ActionTargetResolver.resolve(row, &context);
            match &target.target {
                multi_launcher::universal_actions::ActionTarget::CustomAction { .. } => targets.push(target),
                // These identities can also occur in current results, favorites
                // and history, which this saved-row publication cannot inspect.
                multi_launcher::universal_actions::ActionTarget::Folder { .. }
                | multi_launcher::universal_actions::ActionTarget::Bookmark { .. }
                | multi_launcher::universal_actions::ActionTarget::Tempfile { .. } => omitted_aliases += 1,
                _ => {}
            }
        }
        let mut publication = self.0.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.1.store(omitted_aliases, std::sync::atomic::Ordering::Relaxed);
        *publication = Some(targets.into());
    }

    pub(super) fn revoke(&self) {
        *self.0.write().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn snapshot(&self) -> Option<Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>> {
        self.0.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn picker_snapshot(&self) -> Option<(Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>, usize)> {
        let publication = self.0.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        Some((publication.as_ref()?.clone(), self.1.load(std::sync::atomic::Ordering::Relaxed)))
    }

    #[cfg(test)]
    fn current(&self, snapshot: &Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>) -> bool {
        self.snapshot().is_some_and(|current| Arc::ptr_eq(&current, snapshot))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RegisteredPath {
    LocalAbsolute,
    Relative,
    Unc,
}

// Classify the literal Windows target without resolving it. Relative targets
// retain the launcher's working-directory/PATH behavior and UNC targets may
// access a network share when launched.
fn registered_path(target: &str) -> Option<RegisteredPath> {
    if target.is_empty() || target.trim() != target
        || target.chars().any(|c| c.is_control() || matches!(c, '"' | '<' | '>' | '|' | '?' | '*' | '%'))
    {
        return None;
    }
    let bytes = target.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        #[cfg(windows)]
        return (multi_launcher::actions::exec::ordinary_local_path_is_admissible(
            std::path::Path::new(target),
        )).then_some(RegisteredPath::LocalAbsolute);
        #[cfg(not(windows))]
        return None;
    }
    if target.contains(':') {
        return None;
    }
    let normalized = target.replace('/', "\\");
    let (kind, rest) = if let Some(rest) = normalized.strip_prefix("\\\\") {
        (RegisteredPath::Unc, rest)
    } else {
        if normalized.starts_with('\\') {
            return None;
        }
        (RegisteredPath::Relative, normalized.as_str())
    };
    let parts: Vec<_> = rest.split('\\').collect();
    if parts.iter().any(|part| part.is_empty()) || (kind == RegisteredPath::Unc && parts.len() < 3) {
        return None;
    }
    for (index, part) in parts.iter().enumerate() {
        if kind == RegisteredPath::Relative && matches!(*part, "." | "..") && index + 1 < parts.len() {
            continue;
        }
        if part.ends_with(' ') || part.ends_with('.') {
            return None;
        }
        let stem = part.split('.').next()?.trim_end_matches(' ').to_ascii_uppercase();
        let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$")
            || port.is_some_and(|suffix| matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
        {
            return None;
        }
    }
    Some(kind)
}

fn check_registered_path(command: &multi_launcher::commands::ExternalCommand) -> Result<(), String> {
    match registered_path(&command.target) {
        Some(RegisteredPath::LocalAbsolute) => {
            #[cfg(windows)]
            multi_launcher::actions::exec::checked_local_file(std::path::Path::new(&command.target))
                .map_err(|e| e.to_string())?;
            Ok(())
        }
        // The stock launcher resolves these literal strings at launch. There
        // is no stable local file identity to check without changing that behavior.
        Some(RegisteredPath::Relative | RegisteredPath::Unc) => Ok(()),
        None => Err("Registered application path is unsupported".into()),
    }
}

fn saved_application(action: &Action) -> Option<multi_launcher::commands::ExternalCommand> {
    #[cfg(windows)]
    {
        let multi_launcher::commands::Command::External(command) =
            multi_launcher::commands::parse_action(action).ok()? else { return None; };
        (command.target == action.action
            && command.args == action.args
            && multi_launcher::hotfolder::is_registered_process_target(&command)
            && registered_path(&command.target).is_some())
            .then_some(command)
    }
    #[cfg(not(windows))]
    { let _ = action; None }
}

fn launch_registered_application(
    launcher: &LauncherPublication,
    admission: &Arc<RestartAdmission>,
    reference: &multi_launcher::universal_actions::PersistedUniversalActionRef,
    fingerprint: &multi_launcher::hotfolder::ConfigurationFingerprint,
    cancelled: &dyn Fn() -> bool,
    prepare: impl FnOnce(&multi_launcher::commands::ExternalCommand) -> Result<(), String>,
    launch: impl FnOnce(&multi_launcher::commands::ExternalCommand, &dyn Fn() -> bool) -> Result<(), String>,
) -> Result<(), String> {
    let _permit = admission.admit().ok_or("Application is closing")?;
    let snapshot = launcher.snapshot().ok_or("Launcher catalog is unavailable")?;
    let resolution = ActionResolutionContext::new(ActionSurface::LauncherList, "");
    let command = multi_launcher::hotfolder::resolve_registered_launcher_action(reference, fingerprint, &snapshot, &resolution)
        .map_err(|_| "Launcher action changed or is unavailable")?;
    let Some(multi_launcher::universal_actions::PersistableActionTargetRef::CustomAction { action }) = reference.target.as_ref() else {
        return Err("Launcher target is unavailable".into());
    };
    if saved_application(action).as_ref() != Some(&command) {
        return Err("Launcher target is unavailable".into());
    }
    prepare(&command)?;
    // Publication and revocation must wait until the spawn has completed.
    let lease = launcher.0.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, &snapshot)) {
        return Err("Launcher action changed".into());
    }
    let current = || !cancelled();
    let result = admission.claim_if_unfenced(|| {
        if !current() { return Err("Launcher action was cancelled".into()); }
        launch(&command, &current)
    }).ok_or("Application is closing")?;
    drop(lease);
    result
}

/// Uses the same playback owner as the macro editor and recorder.
struct MacroActions {
    lifetime: super::mkmacro::playback::Lifetime,
    directory: PathBuf,
    launcher: LauncherPublication,
    admission: Arc<RestartAdmission>,
}

impl HotFolderExternalActionAdapter for MacroActions {
    fn current_launcher_targets(&self) -> Option<Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>> {
        Some(self.launcher.snapshot().unwrap_or_else(|| Arc::from([])))
    }

    fn current_macro_document(&self) -> Option<Arc<multi_launcher::mkmacro::MkMacroDocument>> {
        let Ok(store) = self.lifetime.source.open(self.directory.clone()) else {
            return Some(Arc::new(Default::default()));
        };
        super::mkmacro::playback::runtime_for_store(&self.lifetime, store.clone());
        Some(store.snapshot())
    }

    fn supports(&self, action: &RuleAction) -> bool {
        match action {
            RuleAction::MkMacro { .. } => self.lifetime.get().is_some_and(|pair| pair.playback().is_available()),
            RuleAction::RegisteredLauncherAction { reference, .. } => matches!(reference.target.as_ref(),
                Some(multi_launcher::universal_actions::PersistableActionTargetRef::CustomAction { action })
                    if saved_application(action).is_some()) && self.launcher.snapshot().is_some(),
            _ => false,
        }
    }

    fn dispatch(&self, request: HotFolderExternalActionRequest, cancellation: &multi_launcher::file_operations::ScanCancellation) -> HotFolderExternalActionOutcome {
        let rejected = |reason: &str, status| HotFolderExternalActionOutcome {
            operation_id: request.operation_id, macro_run_id: None, status,
            phase: HotFolderExecutionPhase::Admission, reason: Some(reason.to_owned()),
        };
        if cancellation.is_cancelled() { return rejected("Cancelled before macro admission", HotFolderTerminalStatus::Cancelled); }
        if let RuleAction::RegisteredLauncherAction { reference, configuration_fingerprint } = &request.action {
            if request.authorization.rule_fingerprint != request.rule_fingerprint
                || request.authorization.enablement != multi_launcher::hotfolder::ActionEnablement::StrongConfirmationRequired {
                return rejected("Hot Folder authorization changed", HotFolderTerminalStatus::Failure);
            }
            let result = launch_registered_application(&self.launcher, &self.admission, reference, configuration_fingerprint,
                &|| cancellation.is_cancelled(), check_registered_path, |command, current| {
                    multi_launcher::actions::exec::launch_with_identity_if_current(&command.target, command.args.as_deref(), || {
                        if !current() { return false; }
                        if check_registered_path(command).is_err() { return false; }
                        current()
                    })
                        .map(|_| ()).map_err(|e| e.to_string())
                });
            return match result {
                Ok(_) => HotFolderExternalActionOutcome { operation_id: request.operation_id, macro_run_id: None,
                    status: HotFolderTerminalStatus::Success, phase: HotFolderExecutionPhase::Complete, reason: None },
                Err(_) if cancellation.is_cancelled() => rejected("Cancelled before application launch", HotFolderTerminalStatus::Cancelled),
                Err(error) => rejected(&format!("Application launch failed: {error}"), HotFolderTerminalStatus::Failure),
            };
        }
        let RuleAction::MkMacro { macro_id, configuration_fingerprint } = &request.action else {
            return rejected("External action is unavailable", HotFolderTerminalStatus::Failure);
        };
        if request.authorization.rule_fingerprint != request.rule_fingerprint {
            return rejected("Hot Folder authorization changed", HotFolderTerminalStatus::Failure);
        }
        let Some(pair) = self.lifetime.get() else {
            return rejected("MkMacro runtime is unavailable", HotFolderTerminalStatus::Failure);
        };
        let document = pair.store().snapshot();
        let capability = multi_launcher::hotfolder::validate_unattended_mkmacro(*macro_id, configuration_fingerprint, &document);
        if !matches!(capability, ActionCapability::Supported { enablement } if enablement == request.authorization.enablement) {
            return rejected("MkMacro capability or authorization changed", HotFolderTerminalStatus::Failure);
        }
        let run = match pair.playback().start_hotfolder_action(*macro_id, configuration_fingerprint) {
            Ok(run) => run,
            Err(_) => return rejected("MkMacro could not be admitted", HotFolderTerminalStatus::Failure),
        };
        let run_id = run.run_id();
        if !run.activate_if_not_cancelled(cancellation) { run.stop_if_current(); }
        let status = loop {
            if cancellation.is_cancelled() { run.stop_if_current(); }
            match run.wait_completion(std::time::Duration::from_millis(50)) {
                Ok(completion) if completion.macro_id == *macro_id => break match completion.state {
                    multi_launcher::mkmacro::runtime::RuntimeState::Completed => HotFolderTerminalStatus::Success,
                    multi_launcher::mkmacro::runtime::RuntimeState::Stopped => HotFolderTerminalStatus::Cancelled,
                    _ => HotFolderTerminalStatus::Failure,
                },
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                _ => break HotFolderTerminalStatus::Failure,
            }
        };
        HotFolderExternalActionOutcome {
            operation_id: request.operation_id, macro_run_id: Some(run_id), status,
            phase: HotFolderExecutionPhase::Complete,
            reason: (status == HotFolderTerminalStatus::Failure).then(|| "MkMacro execution failed".into()),
        }
    }
}

impl HotFolderExternalActionAdapter for NativeActions {
    fn supports(&self, _: &RuleAction) -> bool { false }

    fn dispatch(&self, request: HotFolderExternalActionRequest, _: &multi_launcher::file_operations::ScanCancellation) -> HotFolderExternalActionOutcome {
        HotFolderExternalActionOutcome {
            operation_id: request.operation_id,
            macro_run_id: None,
            status: HotFolderTerminalStatus::Failure,
            phase: HotFolderExecutionPhase::Admission,
            reason: Some("External Hot Folder actions are unavailable in GPUI.".into()),
        }
    }
}

pub(super) fn start_runtime(root: &multi_launcher::platform::app_data::AppDataRoot, activity: multi_launcher::activity::ActivityCenter, enabled: bool, lifetime: super::mkmacro::playback::Lifetime, launcher: LauncherPublication, admission: Arc<RestartAdmission>, timer: Option<&multi_launcher::plugins::timer_session::TimerSession>) -> Arc<Mutex<HotFolderRuntimeDriver>> {
    let adapter = Arc::new(MacroActions { lifetime, directory: root.path().to_path_buf(), launcher, admission });
    let driver = match timer {
        Some(timer) => timer.hotfolder_runtime(root.clone(), adapter, activity),
        None => HotFolderRuntimeDriver::new_with_activity(root.clone(), adapter, activity),
    };
    if enabled { let _ = driver.start(HotFolderCapabilityInputs::empty()); }
    Arc::new(Mutex::new(driver))
}

fn chosen_path(
    issued: &HotFolderRule,
    current: &HotFolderRule,
    path: Option<PathBuf>,
) -> Option<PathBuf> {
    path.filter(|_| issued == current)
}

fn inbox_rule_at<'a>(store: &'a HotFolderRulesSnapshot, revision: u64, id: &str) -> Option<&'a HotFolderRule> {
    if store.revision != revision || store.is_write_blocked() { return None; }
    store.rules.iter().find(|rule| rule.id.as_str() == id)
}

fn inbox_draft_matches(mode: EditorMode, revision: u64, id: &RuleId, expected: u64, requested: &str) -> bool {
    mode == EditorMode::Existing && revision == expected && id.as_str() == requested
}

fn inbox_provider_available(
    enabled: Option<&HashSet<String>>,
    pending: Option<multi_launcher::settings::PluginMembershipTarget>,
    membership_uncertain: bool,
    control_pending: bool,
) -> bool {
    // Search controls discovery. An existing Inbox notification can still open its rule.
    !membership_uncertain && !control_pending
        && plugin_editor::effective_membership(enabled, pending)
            .as_deref().is_none_or(|plugins| plugins.contains("hotfolder"))
}

pub(super) struct HotFolderView {
    jump: jump::Paint,
    body_scroll: ScrollHandle,
    rules_scroll: ScrollHandle,
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    runtime: Arc<Mutex<HotFolderRuntimeDriver>>,
    preview: Option<HotFolderEnablePreview>,
    paused: bool,
    report: Option<history::RuntimeReport>,
    show_full_paths: bool,
    snapshot: Option<HotFolderRulesSnapshot>,
    editor: Option<Editor>,
    delete_confirmation: Option<DeleteConfirmation>,
    clear_confirmation: Option<Receipt>,
    last_deleted: Option<HotFolderRule>,
    notice: Option<String>,
    generation: u64,
    pending: Option<Pending>,
    macro_picker: Option<MacroPicker>,
    launcher_picker: Option<LauncherPicker>,
}

struct LauncherPicker {
    receipt: Receipt,
    snapshot: Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>,
    choices: Vec<(String, RuleAction)>,
    omitted_aliases: usize,
}

struct MacroPicker {
    receipt: Receipt,
    document: Arc<multi_launcher::mkmacro::MkMacroDocument>,
    choices: Vec<(String, RuleAction)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pending {
    Choose,
    Sample,
    MacroPicker,
    Control(u64),
}

#[derive(Clone, Copy)]
enum EditorChange {
    Action(NativeActionChoice),
    Trigger(RuleTrigger),
    Subfolders,
    Temporary,
    SampleEvent(HotFolderEventKind),
}

#[derive(Clone)]
enum ControlKind { Load, Reload, Pause, Resume, ClearHistory, Save { mode: EditorMode, expected: u64, issued: HotFolderRule }, Delete { rule: HotFolderRule }, Undo { rule: HotFolderRule }, Prepare, Confirm, Cancel, Disable }

impl HotFolderView {
    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        runtime: Arc<Mutex<HotFolderRuntimeDriver>>,
        mount: MountIdentity,
        load: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            jump: Default::default(), body_scroll: ScrollHandle::new(), rules_scroll: ScrollHandle::new(),
            open: true,
            root,
            admission,
            mount,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            runtime,
            preview: None,
            paused: false,
            report: None,
            show_full_paths: false,
            snapshot: None,
            editor: None,
            delete_confirmation: None,
            clear_confirmation: None,
            last_deleted: None,
            generation: 0,
            pending: None,
            macro_picker: None,
            launcher_picker: None,
            notice: None,
        };
        if load { view.load(window, cx); }
        view
    }

    fn accepts_inbox_rule(&self, revision: u64, rule: &str) -> bool {
        self.pending.is_none() && self.preview.is_none() && self.delete_confirmation.is_none()
            && self.clear_confirmation.is_none() && self.macro_picker.is_none() && self.launcher_picker.is_none()
            && self.editor.as_ref().is_none_or(|editor| inbox_draft_matches(
                editor.mode, editor.expected_revision, &editor.rule.id, revision, rule))
    }

    pub(super) fn restart_blocker(&self, _: &App) -> Option<&'static str> {
        match self.pending {
            Some(Pending::Control(_)) => Some("Hot Folder is waiting for a control request."),
            Some(Pending::Choose) => Some("Close the Hot Folder picker first."),
            Some(Pending::Sample) => Some("Wait for the Hot Folder sample preview."),
            Some(Pending::MacroPicker) => Some("Wait for the MkMacro picker."),
            _ if self.preview.is_some() => Some("Cancel the Hot Folder enable confirmation first."),
            _ if self.editor.is_some() => Some("Hot Folder has an unsaved rule draft."),
            _ if self.delete_confirmation.is_some() => Some("Cancel the Hot Folder delete confirmation first."),
            _ if self.clear_confirmation.is_some() => Some("Finish reviewing the Hot Folder history confirmation first."),
            _ => None,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    fn receipt(&self) -> Receipt {
        Receipt {
            mount: self.mount,
            generation: self.generation,
        }
    }

    fn current(&self, receipt: Receipt, window: &Window, cx: &Context<Self>) -> bool {
        self.open
            && self.receipt() == receipt
            && !self.admission.is_fenced()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.root_window
                    .is_some_and(|host| host.window_id() == window.window_handle().window_id())
                    && root.floating_workspace.is_mounted(KEY, receipt.mount)
                    && root
                        .hotfolder_view
                        .as_ref()
                        .is_some_and(|owner| owner.entity_id() == cx.entity_id())
            })
    }

    fn can_publish(&self, window: &mut Window, cx: &Context<Self>) -> bool {
        if !window.is_window_active() || window.has_active_prompt() || !self.owns_focus(window, cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        if root.plugin_membership_uncertain || root.hotfolder_control_pending.is_some() { return false; }
        plugin_editor::effective_membership(
            root.enabled_plugins.as_ref(),
            root.plugin_membership_pending,
        )
        .as_deref()
        .is_none_or(|enabled| enabled.contains("hotfolder"))
            && multi_launcher::settings::provider_search_capability_enabled(
                root.enabled_capabilities.as_ref(),
                "hotfolder",
            )
            && root.floating_workspace.focused_window() == Some(KEY)
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && root.floating_workspace_host_is_current()
            && checked_active_dialog_owner(window)
                .is_ok_and(|native| native.is_some() && native == root.native_window)
    }

    fn finish(
        &mut self,
        receipt: Receipt,
        pending: Pending,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending != Some(pending) || !self.current(receipt, window, cx) {
            return false;
        }
        self.pending = None;
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
        true
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.control(ControlKind::Load, |driver| driver.ensure_loaded(), window, cx);
    }

    fn control(&mut self, kind: ControlKind, submit: impl FnOnce(&HotFolderRuntimeDriver) -> Result<u64, &'static str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else { return; };
        let result = self.runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let id = match submit(&result) {
            Ok(id) => id,
            Err(error) => { self.notice = Some(error.into()); return; }
        };
        drop(result);
        self.pending = Some(Pending::Control(id));
        let receipt = self.receipt();
        let runtime = self.runtime.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let outcome = loop {
                let status = runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner).request_status(id);
                match status {
                    Ok(HotFolderRequestStatus::Pending) => cx.background_executor().timer(std::time::Duration::from_millis(25)).await,
                    Ok(HotFolderRequestStatus::Completed(snapshot)) => break Ok((snapshot, true)),
                    Ok(HotFolderRequestStatus::OutcomeUnavailable(snapshot)) => break Ok((snapshot, false)),
                    Err(error) => break Err(error),
                }
            };
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::Control(id), window, cx) { return; }
                view.report = None;
                let (snapshot, completed) = match outcome {
                    Ok(value) => value,
                    Err(error) => {
                        view.snapshot = None;
                        view.notice = Some(format!("{error}. Reload and review the stored rules."));
                        return;
                    }
                };
                if !completed {
                    if matches!(kind, ControlKind::Prepare) {
                        view.preview = snapshot.enable_previews.iter().find(|p| p.request_id == id).cloned();
                    } else if view.preview.as_ref().is_some_and(|p| !snapshot.enable_previews.iter().any(|current| current.request_id == p.request_id)) {
                        view.preview = None;
                    }
                    view.snapshot = None;
                    view.notice = Some("Hot Folder request outcome is unavailable. Reload and review the stored rules.".into());
                    return;
                }
                let result = snapshot.acknowledgements.iter().find(|ack| ack.request_id == id).map(|ack| ack.result.clone());
                view.report = Some(history::RuntimeReport::from_snapshot(&snapshot));
                view.paused = snapshot.paused;
                view.snapshot = if snapshot.loaded { snapshot.store } else { None };
                match result {
                    Some(Err(error)) => {
                        if view.preview.as_ref().is_some_and(|p| !snapshot.enable_previews.iter().any(|current| current.request_id == p.request_id)) { view.preview = None; }
                        view.notice = Some(error); return;
                    }
                    Some(Ok(())) => {}
                    None => {
                        view.snapshot = None;
                        view.notice = Some("Hot Folder acknowledgement is unavailable. Reload and review the stored rules.".into());
                        return;
                    }
                }
                match kind {
                    ControlKind::Save { mode, expected, issued } => {
                        if view.editor.as_ref().is_some_and(|e| e.mode == mode && e.expected_revision == expected && e.draft(cx) == issued) {
                            view.editor = None;
                            view.notice = Some("Rule saved disabled. Enable it explicitly after review.".into());
                        } else {
                            view.notice = Some("The submitted rule was saved disabled. The draft changed after submission.".into());
                        }
                    }
                    ControlKind::Delete { rule } => {
                        view.delete_confirmation = None;
                        view.last_deleted = Some(rule);
                        view.notice = Some("Rule deleted. Watched files were left untouched.".into());
                    }
                    ControlKind::Undo { rule } => {
                        if view.last_deleted.as_ref().is_some_and(|last| last.id == rule.id) {
                            view.last_deleted = None;
                        }
                        view.notice = Some("Rule restored disabled. Enable it explicitly after review.".into());
                    }
                    ControlKind::Prepare => { view.preview = snapshot.enable_previews.into_iter().find(|p| p.request_id == id); if view.preview.is_none() { view.notice = Some("Rule enabled.".into()); } }
                    ControlKind::Confirm => { view.preview = None; view.notice = Some("Rule enabled.".into()); }
                    ControlKind::Cancel => { view.preview = None; view.notice = Some("Enable canceled.".into()); }
                    ControlKind::Disable => view.notice = Some("Rule disabled.".into()),
                    ControlKind::Pause => view.notice = Some("Hot Folder paused. Cancellation of owned work was requested.".into()),
                    ControlKind::Resume => view.notice = Some("Hot Folder resumed.".into()),
                    ControlKind::ClearHistory => view.notice = Some("History cleared. Recovery and duplicate detection records were kept.".into()),
                    ControlKind::Load | ControlKind::Reload => view.notice = snapshot.error,
                }
            });
        })
        .detach();
    }

    fn choose(&mut self, target: PickerTarget, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(native) = root.native_window else {
            return;
        };
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let admission = self.admission.clone();
        let issued = editor.draft(cx);
        let issued_sample = editor.sample.clone();
        let issued_event = editor.sample_event;
        let mut picker = rfd::FileDialog::new().set_parent(&*window);
        let directory = match (&target, &issued.action) {
            (PickerTarget::Destination, RuleAction::Copy { destination } | RuleAction::Move { destination }) if !destination.as_os_str().is_empty() => destination,
            _ => &issued.watched_root,
        };
        if !directory.as_os_str().is_empty() {
            picker = picker.set_directory(directory);
        }
        self.pending = Some(Pending::Choose);
        let receipt = self.receipt();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            if admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    false,
                )
            {
                return None;
            }
            if target == PickerTarget::Sample { picker.pick_file() } else { picker.pick_folder() }
        });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let path = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::Choose, window, cx)
                    || !json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        false,
                    )
                    || !view
                        .root
                        .upgrade()
                        .is_some_and(|root| root.read(cx).native_window == Some(native))
                {
                    return;
                }
                if let Some(editor) = &mut view.editor
                    && editor.sample == issued_sample && editor.sample_event == issued_event
                    && let Some(path) = chosen_path(&issued, &editor.draft(cx), path)
                {
                    match target {
                        PickerTarget::Root => editor.rule.watched_root = path,
                        PickerTarget::Destination => match &mut editor.rule.action {
                            RuleAction::Copy { destination } | RuleAction::Move { destination } => *destination = path,
                            _ => {},
                        },
                        PickerTarget::Sample => editor.sample = Some(path),
                    }
                    editor.sample_result = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn editor_change(&mut self, receipt: Receipt, change: EditorChange, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || self.pending.is_some() || window.has_active_dialog(cx) { return; }
        let Some(editor) = &mut self.editor else { return; };
        self.macro_picker = None;
        self.launcher_picker = None;
        match change {
            EditorChange::Action(choice) => editor.select_action(choice, window, cx),
            EditorChange::Trigger(trigger) => editor.rule.trigger = trigger,
            EditorChange::Subfolders => editor.rule.include_subfolders = !editor.rule.include_subfolders,
            EditorChange::Temporary => editor.rule.include_temporary_files = !editor.rule.include_temporary_files,
            EditorChange::SampleEvent(event) => editor.sample_event = event,
        }
        editor.sample_result = None;
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
    }

    fn launcher_snapshot(&self, cx: &App) -> Option<Arc<[multi_launcher::universal_actions::ResolvedActionTarget]>> {
        self.root.upgrade()?.read(cx).search_catalog.hotfolder_launcher.snapshot()
    }

    fn open_launcher_picker(&mut self, receipt: Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || self.pending.is_some() || self.editor.is_none() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some((snapshot, omitted_aliases)) = root.read(cx).search_catalog.hotfolder_launcher.picker_snapshot() else { return; };
        let resolution = ActionResolutionContext::new(ActionSurface::LauncherList, "");
        let choices = snapshot.iter().filter_map(|target| {
            let action = multi_launcher::hotfolder::bind_registered_launcher_action(target).ok()?;
            let RuleAction::RegisteredLauncherAction { reference, configuration_fingerprint } = &action else { return None; };
            multi_launcher::hotfolder::resolve_registered_launcher_action(reference, configuration_fingerprint, &snapshot, &resolution).ok()?;
            Some((target.selected_action.label.clone(), action))
        }).collect();
        self.macro_picker = None;
        // Choice indexes only identify targets inside this exact picker snapshot.
        self.jump = Default::default();
        self.launcher_picker = Some(LauncherPicker { receipt, snapshot, choices, omitted_aliases });
        cx.notify();
    }

    fn select_launcher(&mut self, receipt: Receipt, action: RuleAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || self.pending.is_some() { return; }
        let current = self.launcher_snapshot(cx);
        let valid = self.launcher_picker.as_ref().is_some_and(|picker| picker.receipt == receipt
            && current.as_ref().is_some_and(|snapshot| Arc::ptr_eq(snapshot, &picker.snapshot))
            && picker.choices.iter().any(|(_, choice)| *choice == action));
        self.launcher_picker = None;
        if valid {
            if let Some(editor) = &mut self.editor { editor.rule.action = action; editor.sample_result = None; }
        } else { self.notice = Some("Saved applications changed. Open the picker again.".into()); }
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
    }

    fn macro_document(&self, cx: &App) -> Option<Arc<multi_launcher::mkmacro::MkMacroDocument>> {
        let root = self.root.upgrade()?;
        let pair = root.read(cx).mkmacro_playback.lifetime.get()?.clone();
        Some(pair.store().snapshot())
    }

    fn open_macro_picker(&mut self, receipt: Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || self.pending.is_some() || self.editor.is_none() { return; }
        self.launcher_picker = None;
        let Some(document) = self.macro_document(cx) else {
            self.notice = Some("MkMacro store is unavailable.".into());
            cx.notify();
            return;
        };
        let Some(permit) = self.admission.admit() else { return; };
        self.pending = Some(Pending::MacroPicker);
        let source = document.clone();
        let task = cx.background_executor().spawn(async move {
            let mut choices = Vec::new();
            for item in &source.macros {
                let Ok(action) = multi_launcher::hotfolder::bind_mkmacro_action(&source, item.id) else { continue; };
                let RuleAction::MkMacro { configuration_fingerprint, .. } = &action else { continue; };
                if matches!(multi_launcher::hotfolder::validate_unattended_mkmacro(item.id, configuration_fingerprint, &source), ActionCapability::Supported { .. }) {
                    choices.push((format!("{} · ID {}", item.name, item.id), action));
                }
            }
            choices
        });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let choices = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::MacroPicker, window, cx) { return; }
                if !view.macro_document(cx).is_some_and(|current| Arc::ptr_eq(&current, &document)) {
                    view.notice = Some("MkMacro definitions changed. Open the picker again.".into());
                    return;
                }
                view.macro_picker = Some(MacroPicker { receipt: view.receipt(), document, choices });
                cx.notify();
            });
        }).detach();
    }

    fn select_macro(&mut self, receipt: Receipt, action: RuleAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || self.pending.is_some() { return; }
        let current = self.macro_document(cx);
        let valid = self.macro_picker.as_ref().is_some_and(|picker| picker.receipt == receipt
            && current.as_ref().is_some_and(|doc| Arc::ptr_eq(doc, &picker.document))
            && picker.choices.iter().any(|(_, choice)| *choice == action));
        self.macro_picker = None;
        if valid {
            if let Some(editor) = &mut self.editor { editor.rule.action = action; editor.sample_result = None; }
        } else { self.notice = Some("MkMacro definitions changed. Open the picker again.".into()); }
        self.generation = self.generation.wrapping_add(1);
        cx.notify();
    }

    fn test_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else { return; };
        let Some(sample) = editor.sample.clone() else { return; };
        let request = SampleRequest { mount: self.mount, rule: editor.draft(cx), sample, event: editor.sample_event };
        let Some(permit) = self.admission.admit() else { return; };
        let launcher = self.launcher_snapshot(cx);
        let document = self.macro_document(cx);
        let macro_available = self.root.upgrade().is_some_and(|root| {
            root.read(cx).mkmacro_playback.lifetime.get().is_some_and(|pair| pair.playback().is_available())
        });
        let inputs = HotFolderCapabilityInputs {
            launcher_targets: launcher.as_deref().map_or_else(Vec::new, |rows| rows.to_vec()),
            mkmacro_document: document.as_deref().cloned().unwrap_or_default(),
        };
        let adapter = SampleActions { macro_available, launcher_available: launcher.is_some() };
        let receipt = self.receipt();
        self.pending = Some(Pending::Sample);
        let task = cx.background_executor().spawn(async move { evaluate_sample_with_inputs(request, &inputs, adapter) });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let mut result = task.await;
            result.sources = Some(SampleSources { launcher, document, macro_available });
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.finish(receipt, Pending::Sample, window, cx) { return; }
                if !view.sample_sources_current(&result, cx) { view.notice = Some("Action definitions changed. Test the rule again.".into()); cx.notify(); return; }
                if let Some(editor) = &mut view.editor
                    && result.request.matches(view.mount, &editor.draft(cx), editor.sample.as_ref(), editor.sample_event)
                {
                    editor.sample_result = Some(result);
                    cx.notify();
                }
            });
        }).detach();
    }

    fn sample_sources_current(&self, result: &SampleResult, cx: &App) -> bool {
        let Some(sources) = &result.sources else { return false; };
        match &result.request.rule.action {
            RuleAction::RegisteredLauncherAction { .. } =>
                sources.launcher_current(self.launcher_snapshot(cx).as_ref()),
            RuleAction::MkMacro { .. } => same_optional_snapshot(sources.document.as_ref(), self.macro_document(cx).as_ref())
                && self.root.upgrade().is_some_and(|root| root.read(cx).mkmacro_playback.lifetime.get()
                    .is_some_and(|pair| pair.playback().is_available()) == sources.macro_available),
            _ => true,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let issued = editor.draft(cx);
        let expected = editor.expected_revision;
        if self
            .snapshot
            .as_ref()
            .is_none_or(|s| s.revision != expected || s.is_write_blocked())
        {
            self.notice = Some("Stored rules changed. Cancel the draft and reload.".into());
            return;
        }
        let mode = editor.mode;
        self.control(ControlKind::Save { mode, expected, issued: issued.clone() }, |driver| match mode {
            EditorMode::New => driver.save_new(expected, issued, HotFolderCapabilityInputs::empty()),
            EditorMode::Existing => driver.save_edit(expected, issued, HotFolderCapabilityInputs::empty()),
        }, window, cx);
    }
    fn act(
        &mut self,
        receipt: Receipt,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(receipt, window, cx)
            || self.pending.is_some()
            || window.has_active_dialog(cx)
        {
            return;
        }
        if matches!(intent, Intent::Choose | Intent::ChooseDestination | Intent::ChooseSample | Intent::TestSample | Intent::Save) && !self.can_publish(window, cx) {
            self.notice =
                Some("Activate Hot Folder Manager and check that the plugin is enabled.".into());
            cx.notify();
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.focus.focus(window, cx);
        self.notice = None;
        match intent {
            Intent::New if self.editor.is_none() && self.delete_confirmation.is_none() && self.preview.is_none() => {
                if let Some(snapshot) = self.snapshot.as_ref().filter(|s| !s.is_write_blocked()) {
                    self.editor = Some(Editor::new(snapshot.revision, window, cx));
                }
            }
            Intent::Choose => self.choose(PickerTarget::Root, window, cx),
            Intent::ChooseDestination => self.choose(PickerTarget::Destination, window, cx),
            Intent::ChooseSample => self.choose(PickerTarget::Sample, window, cx),
            Intent::TestSample => self.test_sample(window, cx),
            Intent::Save => self.save(window, cx),
            Intent::Cancel => self.editor = None,
            Intent::Reload if self.preview.is_none() => self.control(ControlKind::Reload, |driver| driver.reload(HotFolderCapabilityInputs::empty()), window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn begin_edit_or_delete(&mut self, receipt: Receipt, revision: u64, id: RuleId, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx)
            || self.pending.is_some() || self.preview.is_some() || self.editor.is_some()
            || self.delete_confirmation.is_some() || window.has_active_dialog(cx) { return; }
        let Some(rule) = self.snapshot.as_ref()
            .filter(|s| s.revision == revision && !s.is_write_blocked())
            .and_then(|s| s.rules.iter().find(|r| r.id == id)).cloned() else { return; };
        self.generation = self.generation.wrapping_add(1);
        self.notice = None;
        self.focus.focus(window, cx);
        if edit {
            self.editor = Some(Editor::from_rule(EditorMode::Existing, revision, rule, window, cx));
        } else {
            self.delete_confirmation = Some(DeleteConfirmation {
                receipt: self.receipt(), revision, id, name: rule.name,
            });
        }
        cx.notify();
    }

    fn delete_action(&mut self, receipt: Receipt, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || self.pending.is_some() || window.has_active_dialog(cx) { return; }
        let Some(confirmation) = &self.delete_confirmation else { return; };
        if !confirm {
            self.cancel_delete(receipt, cx);
            return;
        }
        if !self.can_publish(window, cx) || confirmation.receipt != receipt { return; }
        let revision = confirmation.revision;
        let Some(rule) = self.snapshot.as_ref()
            .and_then(|s| reviewed_delete(confirmation, receipt, s, true)).cloned() else {
                self.notice = Some("Stored rules changed. Cancel and reload before deleting.".into());
                cx.notify();
                return;
            };
        self.generation = self.generation.wrapping_add(1);
        let id = rule.id.clone();
        self.control(ControlKind::Delete { rule }, |driver| driver.delete(revision, id, HotFolderCapabilityInputs::empty()), window, cx);
        cx.notify();
    }

    fn cancel_delete(&mut self, receipt: Receipt, cx: &mut Context<Self>) -> bool {
        if self.receipt() != receipt || self.pending.is_some() || self.delete_confirmation.is_none() {
            return false;
        }
        self.delete_confirmation = None;
        self.generation = self.generation.wrapping_add(1);
        self.notice = Some("Delete canceled.".into());
        cx.notify();
        true
    }

    fn undo_delete(&mut self, receipt: Receipt, revision: u64, id: RuleId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx)
            || self.pending.is_some() || self.preview.is_some() || self.editor.is_some()
            || self.delete_confirmation.is_some() || window.has_active_dialog(cx) { return; }
        let Some(rule) = self.last_deleted.as_ref().filter(|r| r.id == id).cloned() else { return; };
        if !self.snapshot.as_ref().is_some_and(|s| s.revision == revision && !s.is_write_blocked() && !s.rules.iter().any(|r| r.id == id)) {
            self.notice = Some("Cannot restore this rule. Reload and review the stored rules.".into());
            cx.notify();
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let mut restored = rule.clone();
        restored.enabled = false;
        self.control(ControlKind::Undo { rule }, |driver| driver.save_new(revision, restored, HotFolderCapabilityInputs::empty()), window, cx);
        cx.notify();
    }

    fn rule_action(&mut self, receipt: Receipt, revision: u64, id: RuleId, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || self.pending.is_some() || self.preview.is_some() || self.editor.is_some() || self.delete_confirmation.is_some() || window.has_active_dialog(cx) { return; }
        if !self.snapshot.as_ref().is_some_and(|s| s.revision == revision && !s.is_write_blocked() && s.rules.iter().any(|r| r.id == id && r.enabled == enabled)) { return; }
        self.generation = self.generation.wrapping_add(1);
        self.notice = None;
        if enabled {
            self.control(ControlKind::Disable, |driver| driver.disable(revision, id, HotFolderCapabilityInputs::empty()), window, cx);
        } else {
            self.control(ControlKind::Prepare, |driver| driver.prepare_enable(revision, id, HotFolderCapabilityInputs::empty()), window, cx);
        }
        cx.notify();
    }

    fn preview_action(&mut self, receipt: Receipt, preview_id: u64, confirm: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || self.pending.is_some() || window.has_active_dialog(cx) { return; }
        let Some(preview) = self.preview.as_ref().filter(|p| p.request_id == preview_id).cloned() else { return; };
        if confirm && (!self.can_publish(window, cx) || !self.snapshot.as_ref().is_some_and(|s| s.revision == preview.expected_revision)) { return; }
        self.generation = self.generation.wrapping_add(1);
        if confirm {
            let confirmation = StrongActionConfirmation::from_explicit_confirmation(preview.rule.id, preview.resulting_revision, preview.fingerprint);
            self.control(ControlKind::Confirm, |driver| driver.confirm_enable(preview_id, confirmation, HotFolderCapabilityInputs::empty()), window, cx);
        } else {
            self.control(ControlKind::Cancel, |driver| driver.cancel_enable(preview_id), window, cx);
        }
        cx.notify();
    }

    fn resume(&mut self, receipt: Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || !self.paused || self.pending.is_some() || self.editor.is_some() || self.preview.is_some() || self.delete_confirmation.is_some() || self.snapshot.is_none() || window.has_active_dialog(cx) { return; }
        self.generation = self.generation.wrapping_add(1);
        self.control(ControlKind::Resume, |driver| driver.resume(HotFolderCapabilityInputs::empty()), window, cx);
        cx.notify();
    }

    fn pause(&mut self, receipt: Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(receipt, window, cx) || !self.can_publish(window, cx) || self.paused || self.pending.is_some() || self.editor.is_some() || self.preview.is_some() || self.delete_confirmation.is_some() || self.snapshot.is_none() || window.has_active_dialog(cx) { return; }
        self.generation = self.generation.wrapping_add(1);
        self.control(ControlKind::Pause, |driver| driver.pause(), window, cx);
        cx.notify();
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        intent: Intent,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = self.receipt();
        let button = Button::new(id)
            .small()
            .label(label)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(receipt, intent, window, cx);
            }));
        let button = if matches!(intent, Intent::Choose) {
            button.accessibility_label("Choose watched directory")
        } else { button };
        let enabled = match intent {
            Intent::Save => self.jump.can_save(),
            Intent::TestSample => self.editor.as_ref().is_some_and(|editor| editor.sample.is_some()),
            _ => true,
        };
        self.jump.button(button, id, label, enabled, cx)
    }
}

fn same_optional_snapshot<T: ?Sized>(old: Option<&Arc<T>>, live: Option<&Arc<T>>) -> bool {
    match (old, live) {
        (Some(old), Some(live)) => Arc::ptr_eq(old, live),
        (None, None) => true,
        _ => false,
    }
}

fn row(label: &'static str, content: impl IntoElement) -> impl IntoElement {
    div()
        .id(label)
        .flex()
        .items_center()
        .flex_shrink_0()
        .gap_2()
        .child(div().w(px(145.)).flex_shrink_0().child(Label::new(label).id(format!("hf-field-caption-{label}"))))
        .child(div().min_w(px(0.)).flex_1().child(content))
}

fn directory_label(text: String) -> Label {
    Label::new(text).w_full().min_w(px(0.)).whitespace_normal()
}

fn action_summary(action: &RuleAction) -> String {
    match action {
        RuleAction::Rename { prefix, suffix } => {
            format!("Rename with prefix {prefix:?} and suffix {suffix:?}")
        }
        RuleAction::Copy { destination } => format!("Copy → {}", destination.display()),
        RuleAction::Move { destination } => format!("Move → {}", destination.display()),
        RuleAction::RegisteredLauncherAction { reference, .. } => {
            use multi_launcher::universal_actions::PersistableActionTargetRef;
            match reference.target.as_ref() {
                Some(PersistableActionTargetRef::CustomAction { action }) => {
                    let arguments = if action.args.is_some() { " · saved arguments hidden" } else { "" };
                    format!("Registered action {} · {} · {}{arguments}", reference.action_id, action.label, action.action)
                }
                _ => format!("Registered action {} · target unavailable", reference.action_id),
            }
        }
        RuleAction::MkMacro { macro_id, .. } => format!("MkMacro ID {macro_id}"),
    }
}

fn scope_summary(rule: &HotFolderRule) -> String {
    let trigger = match rule.trigger {
        RuleTrigger::NewFile => "new file",
        RuleTrigger::ModifiedFile => "modified file",
    };
    let scope = if rule.include_subfolders {
        "root and subfolders"
    } else {
        "direct children"
    };
    let temporary = if rule.include_temporary_files {
        "included"
    } else {
        "skipped"
    };
    let filter = match (&rule.filter.glob, rule.filter.extensions.is_empty()) {
        (Some(glob), false) => format!(
            "glob {glob:?} and extensions {}",
            rule.filter.extensions.join(", ")
        ),
        (Some(glob), true) => format!("glob {glob:?}"),
        (None, false) => format!("extensions {}", rule.filter.extensions.join(", ")),
        (None, true) => "all filenames".into(),
    };
    format!("{trigger} · {scope} · {filter} · temporary files {temporary}")
}

fn capability_summary(capability: &ActionCapability) -> String {
    match capability {
        ActionCapability::Supported { enablement } => match enablement {
            multi_launcher::hotfolder::ActionEnablement::Standard => "Available".into(),
            multi_launcher::hotfolder::ActionEnablement::StrongConfirmationRequired =>
                "Available · requires explicit confirmation".into(),
        },
        ActionCapability::Unsupported { reason }
        | ActionCapability::Unavailable { reason }
        | ActionCapability::Invalid { reason } => (*reason).to_owned(),
    }
}

fn rule_row(rule: &HotFolderRule) -> impl IntoElement + use<> {
    let state = if rule.enabled { "Enabled in saved rules" } else { "Disabled" };
    let action = action_summary(&rule.action);
    let scope = scope_summary(rule);
    div()
        .id(SharedString::from(rule.id.as_str().to_owned()))
        .flex()
        .flex_col()
        .min_w(px(0.))
        .w_full()
        .flex_shrink_0()
        .p_1()
        .child(Label::new(format!("{}    {state}    {action}", rule.name)).id(format!("hf-rule-title-{}", rule.id.as_str())))
        .child(directory_label(format!(
            "Watching: {}",
            rule.watched_root.display()
        )).id(format!("hf-rule-root-{}", rule.id.as_str())))
        .child(Label::new(scope).id(format!("hf-rule-trigger-{}", rule.id.as_str())))
}

impl Render for HotFolderView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let publisher = self.prepare_jump(cx);
        self.render_panel(cx).children(publisher)
    }
}

impl HotFolderView {
    fn render_panel(&self, cx: &mut Context<Self>) -> impl IntoElement + ParentElement + use<> {
        let mut body = div()
            .id("hotfolder-body")
            .role(Role::Group)
            .aria_label("Hot Folder Manager")
            .key_context("HotFolderPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .track_scroll(&self.body_scroll)
            .overflow_y_scroll();
        match self.pending {
            Some(Pending::Control(_)) => return body.child(Label::new("Waiting for Hot Folder…").id("hf-waiting")),
            // Keep the issued draft visible behind its modal directory chooser.
            Some(Pending::Choose) | Some(Pending::Sample) | Some(Pending::MacroPicker) | None => {}
        }
        if let Some(message) = &self.notice {
            body = body.child(Label::new(message.clone()).id("hf-notice"));
        }
        if let Some(preview) = &self.preview {
            let receipt = self.receipt();
            let id = preview.request_id;
            let path_notice = match &preview.rule.action {
                RuleAction::RegisteredLauncherAction { reference, .. } => match reference.target.as_ref() {
                    Some(multi_launcher::universal_actions::PersistableActionTargetRef::CustomAction { action }) =>
                        match registered_path(&action.action) {
                            Some(RegisteredPath::Relative) => Some("The launcher resolves this target using its working directory or the system search path at launch. The resolved file cannot be verified in advance."),
                            Some(RegisteredPath::Unc) => Some("This target may access a network share at launch. The remote file cannot be verified in advance."),
                            _ => None,
                        },
                    _ => None,
                },
                _ => None,
            };
            return body
                .child(directory_label(format!("Confirm enabling {}", preview.rule.name)).id("hf-enable-name"))
                .child(directory_label(format!("Watching: {}", preview.rule.watched_root.display())).id("hf-enable-root"))
                .child(directory_label(format!("Action: {}", action_summary(&preview.rule.action))).id("hf-enable-action"))
                .child(directory_label(scope_summary(&preview.rule)).id("hf-enable-scope"))
                .child(directory_label(format!(
                    "This authorization is bound to rule revision {} and the selected target configuration fingerprint.",
                    preview.resulting_revision,
                )).id("hf-enable-revision"))
                .child(directory_label(format!("Capability: {}", capability_summary(&preview.capability))).id("hf-enable-capability"))
                .when_some(path_notice, |body, notice| body.child(Label::new(notice).id("hf-enable-notice").w_full().whitespace_normal()))
                .child(div().flex().gap_1()
                    .child(self.jump.button(Button::new("hotfolder-confirm-enable").small().label("Confirm Enable").on_click(cx.listener(move |view, _, window, cx| view.preview_action(receipt, id, true, window, cx))), "hotfolder-confirm-enable", "Confirm Enable", self.snapshot.as_ref().is_some_and(|s| s.revision == preview.expected_revision), cx))
                    .child(self.jump.button(Button::new("hotfolder-cancel-enable").small().label("Cancel").on_click(cx.listener(move |view, _, window, cx| view.preview_action(receipt, id, false, window, cx))), "hotfolder-cancel-enable", "Cancel", true, cx)));
        }
        if self.clear_confirmation.is_some() {
            return body.child(self.clear_history_panel(cx));
        }
        if let Some(confirmation) = &self.delete_confirmation {
            let receipt = self.receipt();
            let can_confirm = self.snapshot.as_ref().and_then(|s| reviewed_delete(confirmation, receipt, s, true)).is_some();
            let confirm = self.jump.button(Button::new("hotfolder-confirm-delete").small().label("Confirm Delete")
                .on_click(cx.listener(move |view, _, window, cx| view.delete_action(receipt, true, window, cx))), "hotfolder-confirm-delete", "Confirm Delete", can_confirm, cx);
            return body
                .child(Label::new(format!("Delete rule {:?}?", confirmation.name)).id("hf-delete-name"))
                .child(Label::new("Only the rule will be deleted. Watched files are untouched.").id("hf-delete-explanation"))
                .when(!can_confirm, |body| body.child(Label::new("Cancel and reload to review the current rules.").id("hf-delete-stale")))
                .child(div().flex().gap_1()
                    .when(can_confirm, |row| row.child(confirm))
                    .child(self.jump.button(Button::new("hotfolder-cancel-delete").small().label("Cancel")
                        .on_click(cx.listener(move |view, _, window, cx| view.delete_action(receipt, false, window, cx))), "hotfolder-cancel-delete", "Cancel", true, cx)));
        }
        if self.editor.is_none() {
            let mut bar = div().flex().gap_1().flex_shrink_0();
            if self.paused && self.snapshot.is_some() {
                let receipt = self.receipt();
                bar = bar.child(self.jump.button(Button::new("hotfolder-resume").small().label("Resume Hot Folder").on_click(cx.listener(move |view, _, window, cx| view.resume(receipt, window, cx))), "hotfolder-resume", "Resume Hot Folder", true, cx));
            } else if self.snapshot.is_some() {
                let receipt = self.receipt();
                bar = bar.child(self.jump.button(Button::new("hotfolder-pause").small().label("Pause Hot Folder").on_click(cx.listener(move |view, _, window, cx| view.pause(receipt, window, cx))), "hotfolder-pause", "Pause Hot Folder", true, cx));
            }
            if self
                .snapshot
                .as_ref()
                .is_some_and(|s| !s.is_write_blocked())
            {
                bar = bar.child(self.button("hotfolder-new", "New Rule", Intent::New, cx));
            }
            if let (Some(rule), Some(snapshot)) = (&self.last_deleted, &self.snapshot)
                && !snapshot.is_write_blocked() && !snapshot.rules.iter().any(|r| r.id == rule.id)
            {
                let receipt = self.receipt();
                let revision = snapshot.revision;
                let id = rule.id.clone();
                bar = bar.child(self.jump.button(Button::new("hotfolder-undo-delete").small().label("Undo Delete")
                    .on_click(cx.listener(move |view, _, window, cx| view.undo_delete(receipt, revision, id.clone(), window, cx))), "hotfolder-undo-delete", "Undo Delete", true, cx));
            }
            body = body.child(bar.child(self.button(
                "hotfolder-reload",
                "Reload",
                Intent::Reload,
                cx,
            )));
        }
        if let Some(editor) = &self.editor {
            let watched = div()
                .flex()
                .flex_wrap()
                .w_full()
                .min_w(px(0.))
                .items_center()
                .gap_1()
                .when(!editor.rule.watched_root.as_os_str().is_empty(), |row| {
                    row.child(
                        div()
                            .flex_basis(px(200.))
                            .flex_grow(1.)
                            .min_w(px(0.))
                            .child(directory_label(
                                editor.rule.watched_root.display().to_string(),
                            ).id("hf-draft-root")),
                    )
                })
                .child(
                    div().flex_shrink_0().child(
                        self.button("hotfolder-path", "Choose directory…", Intent::Choose, cx),
                    ),
                );
            let input = |field: &Entity<InputState>, label: &'static str, cx: &App| {
                row(
                    label,
                    div()
                        .max_w(px(280.))
                        .child(self.jump.input(field, label, cx)),
                )
            };
            let stale = self.snapshot.as_ref().is_none_or(|s| s.revision != editor.expected_revision || s.is_write_blocked());
            let receipt = self.receipt();
            let change = |id: &'static str, label: &'static str, change: EditorChange, cx: &mut Context<Self>| {
                self.jump.button(Button::new(id).small().label(label).on_click(cx.listener(move |view, _, window, cx| {
                    view.editor_change(receipt, change, window, cx);
                })), id, label, true, cx)
            };
            let draft = editor.draft(cx);
            let mut form = body
                .child(Label::new(if editor.mode == EditorMode::New { "New disabled rule" } else { "Edit rule · saving disables it" }).id("hf-draft-heading"))
                .child(input(&editor.name, "Rule name", cx))
                .child(row("Watched directory", watched))
                .child(row("Trigger", div().flex().gap_1()
                    .child(change("hf-new-trigger", if editor.rule.trigger == RuleTrigger::NewFile { "✓ New file" } else { "New file" }, EditorChange::Trigger(RuleTrigger::NewFile), cx))
                    .child(change("hf-mod-trigger", if editor.rule.trigger == RuleTrigger::ModifiedFile { "✓ Modified file" } else { "Modified file" }, EditorChange::Trigger(RuleTrigger::ModifiedFile), cx))))
                .child(row("Scope", div().flex().flex_wrap().gap_1()
                    .child(change("hf-subfolders", if editor.rule.include_subfolders { "✓ Include subfolders" } else { "Include subfolders" }, EditorChange::Subfolders, cx))
                    .child(change("hf-temporary", if editor.rule.include_temporary_files { "✓ Include temporary files" } else { "Include temporary files" }, EditorChange::Temporary, cx))))
                .child(input(&editor.glob, "Filename glob (* and ?)", cx))
                .child(input(&editor.extensions, "Extensions (comma separated)", cx))
                .child(input(&editor.interval, "Settle interval (ms)", cx))
                .child(input(&editor.observations, "Stable observations", cx))
                .child(input(&editor.timeout, "Settle timeout (ms)", cx))
                .child(row("Action", div().flex().flex_wrap().gap_1()
                    .child(change("hf-copy", if matches!(editor.rule.action, RuleAction::Copy { .. }) { "✓ Copy" } else { "Copy" }, EditorChange::Action(NativeActionChoice::Copy), cx))
                    .child(change("hf-move", if matches!(editor.rule.action, RuleAction::Move { .. }) { "✓ Move" } else { "Move" }, EditorChange::Action(NativeActionChoice::Move), cx))
                    .child(change("hf-rename", if matches!(editor.rule.action, RuleAction::Rename { .. }) { "✓ Rename" } else { "Rename" }, EditorChange::Action(NativeActionChoice::Rename), cx))));
            form = form.child(self.jump.button(Button::new("hf-select-macro").small().label("Choose MkMacro…")
                .on_click(cx.listener(move |view, _, window, cx| view.open_macro_picker(receipt, window, cx))), "hf-select-macro", "Choose MkMacro…", true, cx));
            form = form.child(self.jump.button(Button::new("hf-select-launcher").small().label("Choose saved application…")
                .on_click(cx.listener(move |view, _, window, cx| view.open_launcher_picker(receipt, window, cx))), "hf-select-launcher", "Choose saved application…", true, cx));
            if let Some(picker) = &self.launcher_picker {
                let launcher_current = self.launcher_current(cx);
                let picker_receipt = picker.receipt;
                if picker_receipt == receipt {
                    if picker.choices.is_empty() { form = form.child(Label::new("No saved local applications available.").id("hf-empty-launchers")); }
                    if picker.omitted_aliases > 0 {
                        form = form.child(directory_label("Some saved process actions use shared launcher identities. They are unavailable here because the full launcher catalog cannot be checked for conflicts.".into()).id("hf-omitted-launcher-aliases"));
                    }
                    for (index, (name, action)) in picker.choices.iter().enumerate() {
                        let action = action.clone();
                        form = form.child(self.jump.button(Button::new(SharedString::from(format!("hf-launcher-choice-{index}")))
                            .small().label(name.clone()).on_click(cx.listener(move |view, _, window, cx| {
                                view.select_launcher(picker_receipt, action.clone(), window, cx);
                            })), &format!("hf-launcher-choice-{index}"), name, launcher_current, cx));
                    }
                }
            }
            if let Some(picker) = &self.macro_picker {
                let macros_current = self.macros_current(cx);
                let picker_receipt = picker.receipt;
                if picker_receipt == receipt {
                    if picker.choices.is_empty() { form = form.child(Label::new("No unattended MkMacros available.").id("hf-empty-macros")); }
                    for (index, (name, action)) in picker.choices.iter().enumerate() {
                        let action = action.clone();
                        form = form.child(self.jump.button(Button::new(SharedString::from(format!("hf-macro-choice-{index}")))
                            .small().label(name.clone()).on_click(cx.listener(move |view, _, window, cx| {
                                view.select_macro(picker_receipt, action.clone(), window, cx);
                            })), &format!("hf-macro-choice-{index}"), name, macros_current, cx));
                    }
                }
            }
            if matches!(editor.rule.action, RuleAction::Rename { .. }) {
                form = form.child(input(&editor.prefix, "Rename prefix", cx)).child(input(&editor.suffix, "Rename suffix", cx));
            } else if let RuleAction::Copy { destination } | RuleAction::Move { destination } = &editor.rule.action {
                form = form.child(row("Destination", div().flex().flex_wrap().gap_1()
                    .child(directory_label(destination.display().to_string()).id("hf-draft-destination"))
                    .child(self.button("hf-destination", "Choose destination…", Intent::ChooseDestination, cx))));
            } else {
                form = form.child(directory_label(action_summary(&editor.rule.action)).id("hf-draft-action"));
            }
            form = form.child(row("Sample file", div().flex().flex_wrap().gap_1()
                .child(directory_label(editor.sample.as_ref().map_or_else(|| "No sample selected".into(), |p| p.display().to_string())).id("hf-draft-sample"))
                .child(self.button("hf-sample", "Choose sample…", Intent::ChooseSample, cx))))
                .child(row("Sample event", div().flex().flex_wrap().gap_1()
                    .child(change("hf-created", if editor.sample_event == HotFolderEventKind::Created { "✓ Created" } else { "Created" }, EditorChange::SampleEvent(HotFolderEventKind::Created), cx))
                    .child(change("hf-modified", if editor.sample_event == HotFolderEventKind::Modified { "✓ Modified" } else { "Modified" }, EditorChange::SampleEvent(HotFolderEventKind::Modified), cx))
                    .child(change("hf-renamed", if editor.sample_event == HotFolderEventKind::RenamedTo { "✓ Renamed to" } else { "Renamed to" }, EditorChange::SampleEvent(HotFolderEventKind::RenamedTo), cx))))
                .child(self.button("hf-test-sample", "Test sample (read only)", Intent::TestSample, cx));
            if let Some(result) = &editor.sample_result
                && result.request.matches(self.mount, &draft, editor.sample.as_ref(), editor.sample_event)
                && self.sample_sources_current(result, cx)
            {
                form = form.child(Label::new(result.description.clone()).id("hf-sample-result"));
            }
            if let Err(error) = draft.validate() { form = form.child(Label::new(format!("Validation: {error}")).id("hf-draft-validation")); }
            if stale {
                form = form.child(Label::new("Stored rules changed or are unavailable. Reload and reopen the rule before saving.").id("hf-draft-stale"))
                    .child(self.button("hotfolder-editor-reload", "Reload", Intent::Reload, cx));
            }
            return form
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .flex_shrink_0()
                        .child(self.button(
                            "hotfolder-save",
                            "Save Disabled Rule",
                            Intent::Save,
                            cx,
                        ))
                        .child(self.button("hotfolder-cancel", "Cancel Draft", Intent::Cancel, cx)),
                );
        }
        let Some(snapshot) = &self.snapshot else { return body.child(self.runtime_panel(cx)); };
        body = body.child(Label::new(format!(
            "Rules: {} · quarantined rows: {} · revision {}",
            snapshot.rules.len(), snapshot.quarantined_rows.len(), snapshot.revision
        )).id("hf-rules-count"));
        if let Some(reason) = snapshot.write_block_reason() {
            body = body.child(Label::new(format!("Rules are read-only: {reason}")).id("hf-rules-blocked"));
        }
        if snapshot.rules.is_empty() {
            body = body.child(Label::new(
                "No rules yet. Add one with an explicit watched directory and action.",
            ).id("hf-rules-empty"));
        } else {
            body = body.child(
                div()
                    .id("hotfolder-rules")
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .max_h(px(220.))
                    .track_scroll(&self.rules_scroll)
                    .overflow_y_scroll()
                    .children(snapshot.rules.iter().map(|rule| {
                        let receipt = self.receipt();
                        let revision = snapshot.revision;
                        let id = rule.id.clone();
                        let enabled = rule.enabled;
                        let edit_id = id.clone();
                        let delete_id = id.clone();
                        div().child(rule_row(rule)).child(div().flex().gap_1()
                            .child(self.jump.button(Button::new(SharedString::from(format!("hotfolder-toggle-{}", rule.id.as_str()))).small().label(if enabled { "Disable" } else { "Enable" })
                                .on_click(cx.listener(move |view, _, window, cx| view.rule_action(receipt, revision, id.clone(), enabled, window, cx))), &format!("hotfolder-toggle-{}", rule.id.as_str()), if enabled { "Disable" } else { "Enable" }, !snapshot.is_write_blocked(), cx))
                            .child(self.jump.button(Button::new(SharedString::from(format!("hotfolder-edit-{}", rule.id.as_str()))).small().label("Edit")
                                .on_click(cx.listener(move |view, _, window, cx| view.begin_edit_or_delete(receipt, revision, edit_id.clone(), true, window, cx))), &format!("hotfolder-edit-{}", rule.id.as_str()), "Edit", !snapshot.is_write_blocked(), cx))
                            .child(self.jump.button(Button::new(SharedString::from(format!("hotfolder-delete-{}", rule.id.as_str()))).small().label("Delete")
                                .on_click(cx.listener(move |view, _, window, cx| view.begin_edit_or_delete(receipt, revision, delete_id.clone(), false, window, cx))), &format!("hotfolder-delete-{}", rule.id.as_str()), "Delete", !snapshot.is_write_blocked(), cx)))
                    })),
            );
        }
        body.child(self.runtime_panel(cx))
    }
}

fn submit_control(driver: &HotFolderRuntimeDriver, command: &HotFolderCommand) -> Result<u64, &'static str> {
    let snapshot = driver.checked_snapshot().map_err(|_| "Hot Folder owner state is unavailable")?;
    if !snapshot.plugin_enabled { return Err("Hot Folder is disabled in Plugins."); }
    match command {
        HotFolderCommand::Pause if !snapshot.paused => driver.pause(),
        HotFolderCommand::Resume if snapshot.paused => driver.resume(HotFolderCapabilityInputs::empty()),
        HotFolderCommand::Pause => Err("Hot Folder is already paused."),
        HotFolderCommand::Resume => Err("Hot Folder is already running."),
        HotFolderCommand::Open => Err("Open is not a control request."),
    }
}

impl RootWindow {
    pub(super) fn fence_hotfolder_membership(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &self.hotfolder_view {
            view.update(cx, |view, cx| {
                view.generation = view.generation.wrapping_add(1);
                view.show_full_paths = false;
                view.report = None;
                cx.notify();
            });
        }
    }

    pub(super) fn hotfolder_control_command(&mut self, action: &Action, cx: &mut Context<Self>) {
        let command = match parse_action(action) {
            Ok(Command::HotFolder(command @ (HotFolderCommand::Pause | HotFolderCommand::Resume))) => command,
            _ => return,
        };
        let epoch = self.search_command_epoch;
        let query = self.query.read(cx).value().to_string();
        if self.plugin_membership_uncertain
            || !plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
                .as_deref().is_none_or(|enabled| enabled.contains("hotfolder"))
            || self.hotfolder_control_pending.is_some()
            || self.hotfolder_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.pending.is_some() || view.editor.is_some() || view.preview.is_some() || view.delete_confirmation.is_some() || view.clear_confirmation.is_some()
            })
        {
            self.hotfolder_control_notice = Some((epoch, query, "Hot Folder is waiting for a control request.".into()));
            cx.notify();
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let runtime = self.hotfolder_runtime.clone();
        let id = {
            let driver = runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            submit_control(&driver, &command)
        };
        let id = match id {
            Ok(id) => id,
            Err(error) => {
                self.hotfolder_control_notice = Some((epoch, query, format!("Hot Folder: {error}")));
                cx.notify();
                return;
            }
        };
        self.hotfolder_control_pending = Some(id);
        self.hotfolder_control_notice = Some((epoch, query.clone(), "Waiting for Hot Folder…".into()));
        cx.notify();
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let outcome = loop {
                let status = runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner).request_status(id);
                match status {
                    Ok(HotFolderRequestStatus::Pending) => cx.background_executor().timer(std::time::Duration::from_millis(25)).await,
                    Ok(HotFolderRequestStatus::Completed(snapshot)) => {
                        let result = snapshot.acknowledgements.iter().find(|ack| ack.request_id == id)
                            .map(|ack| ack.result.clone()).unwrap_or_else(|| Err("Request acknowledgement is unavailable.".into()));
                        break (Some(snapshot), result);
                    }
                    Ok(HotFolderRequestStatus::OutcomeUnavailable(snapshot)) => break (Some(snapshot), Err("Request outcome is unavailable. Open Hot Folder to review its state.".into())),
                    Err(error) => break (None, Err(error)),
                }
            };
            let _ = root.update(cx, |root, cx| {
                if root.hotfolder_control_pending != Some(id) { return; }
                root.hotfolder_control_pending = None;
                let notice = match outcome.1 {
                    Ok(()) if matches!(command, HotFolderCommand::Pause) => "Hot Folder paused. Cancellation of owned work was requested.".into(),
                    Ok(()) => "Hot Folder resumed without backfilling existing files.".into(),
                    Err(error) => format!("Hot Folder: {error}"),
                };
                if root.search_command_epoch == epoch {
                    root.hotfolder_control_notice = Some((epoch, query, notice.clone()));
                }
                if let (Some(view), Some(snapshot)) = (&root.hotfolder_view, outcome.0) {
                    view.update(cx, |view, cx| {
                        if view.pending.is_some() { return; }
                        view.generation = view.generation.wrapping_add(1);
                        view.report = Some(history::RuntimeReport::from_snapshot(&snapshot));
                        view.paused = snapshot.paused;
                        view.snapshot = if snapshot.loaded { snapshot.store } else { None };
                        if view.preview.as_ref().is_some_and(|p| !snapshot.enable_previews.iter().any(|current| current.request_id == p.request_id)) { view.preview = None; }
                        view.notice = Some(notice);
                        cx.notify();
                    });
                }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn sync_hotfolder_runtime(&mut self, was_enabled: bool, reservation: HotFolderMembershipReservation, cx: &mut Context<Self>) {
        let enabled = self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("hotfolder"));
        if enabled == was_enabled { reservation.restore(); return; }
        let driver = self.hotfolder_runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let result = driver.reconcile_membership(&reservation, enabled);
        let id = match result {
            Ok(id) => id,
            Err(error) => { self.plugin_membership_uncertain = true; self.restart_status = Some(format!("Hot Folder runtime: {error}")); return; }
        };
        drop(driver);
        self.hotfolder_control_pending = Some(id);
        let runtime = self.hotfolder_runtime.clone();
        cx.spawn(async move |root, cx| {
            let reservation = reservation;
            loop {
                let status = runtime.lock().unwrap_or_else(std::sync::PoisonError::into_inner).request_status(id);
                let (snapshot, error) = match status {
                    Ok(HotFolderRequestStatus::Pending) => {
                        cx.background_executor().timer(std::time::Duration::from_millis(25)).await;
                        continue;
                    }
                    Ok(HotFolderRequestStatus::Completed(snapshot)) => {
                        let error = snapshot.acknowledgements.iter().find(|ack| ack.request_id == id)
                            .map(|ack| ack.result.clone().err()).unwrap_or_else(|| Some("Runtime acknowledgement is unavailable.".into()));
                        (Some(snapshot), error)
                    }
                    Ok(HotFolderRequestStatus::OutcomeUnavailable(snapshot)) => (Some(snapshot), Some("Runtime request outcome is unavailable. Check Hot Folder status.".into())),
                    Err(error) => (None, Some(error)),
                };
                if error.is_some() {
                    reservation.fail_closed();
                }
                let _ = root.update(cx, |root, cx| {
                    if root.hotfolder_control_pending != Some(id) { return; }
                    root.hotfolder_control_pending = None;
                    if let Some(error) = error {
                        root.plugin_membership_uncertain = true;
                        root.restart_status = Some(format!("Hot Folder runtime: {error}"));
                    }
                    if let (Some(view), Some(snapshot)) = (&root.hotfolder_view, snapshot) {
                        view.update(cx, |view, cx| {
                            view.generation = view.generation.wrapping_add(1);
                            view.report = Some(history::RuntimeReport::from_snapshot(&snapshot));
                            view.paused = snapshot.paused;
                            view.snapshot = if snapshot.loaded { snapshot.store } else { None };
                            cx.notify();
                        });
                    }
                    cx.notify();
                });
                break;
            }
        }).detach();
    }

    #[inline(never)]
    pub(super) fn open_hotfolder_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.mount_hotfolder_view(true, window, cx);
    }

    pub(super) fn open_inbox_rule(&mut self, rule: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !window.is_window_active() || window.has_active_prompt() || !self.floating_workspace_host_is_current()
            || !checked_active_dialog_owner(window).is_ok_and(|native| native.is_some() && native == self.native_window)
            || !inbox_provider_available(
                self.enabled_plugins.as_ref(), self.plugin_membership_pending,
                self.plugin_membership_uncertain, self.hotfolder_control_pending.is_some(),
            )
        { return false; }
        let revision = {
            let Ok(driver) = self.hotfolder_runtime.try_lock() else { return false; };
            let snapshot = driver.snapshot();
            let Some(store) = snapshot.store.filter(|_| snapshot.loaded) else { return false; };
            if inbox_rule_at(&store, store.revision, rule).is_none() { return false; }
            store.revision
        };
        if self.hotfolder_view.as_ref().is_some_and(|view| !view.read(cx).accepts_inbox_rule(revision, rule)) {
            return false;
        }
        // The runtime is already loaded. An asynchronous Load here would race the editor.
        let Some(mount) = self.mount_hotfolder_view(false, window, cx) else { return false; };
        if !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || self.floating_workspace.focused_window() != Some(KEY)
            || self.restart_admission.is_fenced() || window.has_active_dialog(cx)
        { return false; }
        let Some(view) = &self.hotfolder_view else { return false; };
        let snapshot = match self.hotfolder_runtime.try_lock() {
            Ok(driver) => driver.snapshot(),
            Err(_) => return false,
        };
        if !snapshot.loaded { return false; }
        let Some(current) = snapshot.store.as_ref().and_then(|store| inbox_rule_at(store, revision, rule)).cloned()
            else { return false; };
        view.update(cx, |view, cx| {
            if !view.open || view.mount != mount || !view.accepts_inbox_rule(revision, rule) { return false; }
            if view.editor.is_some() { return true; }
            view.report = Some(history::RuntimeReport::from_snapshot(&snapshot));
            view.paused = snapshot.paused;
            view.snapshot = snapshot.store;
            view.generation = view.generation.wrapping_add(1);
            view.notice = None;
            view.editor = Some(Editor::from_rule(EditorMode::Existing, revision, current, window, cx));
            cx.notify();
            true
        })
    }

    fn mount_hotfolder_view(&mut self, load: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<MountIdentity> {
        if self.restart_admission.is_fenced()
            || self.plugin_membership_uncertain
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "hotfolder")
            || self.hotfolder_control_pending.is_some()
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("hotfolder"))
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return None;
        }
        let mount = if let Some(view) = &self.hotfolder_view {
            view.update(cx, |view, cx| {
                if !view.open {
                    view.show_full_paths = false;
                    let next = view.mount.generation.wrapping_add(1).max(1);
                    view.mount = MountIdentity {
                        generation: next,
                        session_epoch: next,
                    };
                    view.open = true;
                    if load && view.editor.is_none() {
                        view.load(window, cx);
                    }
                    cx.notify();
                }
                view.mount
            })
        } else {
            let mount = MountIdentity {
                generation: 1,
                session_epoch: 1,
            };
            let root = cx.weak_entity();
            let runtime = self.hotfolder_runtime.clone();
            let admission = self.restart_admission.clone();
            self.hotfolder_view =
                Some(cx.new(|cx| HotFolderView::new(root, admission, runtime, mount, load, window, cx)));
            mount
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        cx.notify();
        Some(mount)
    }

    fn close_hotfolder_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        if let Some(view) = &self.hotfolder_view {
            if view.read(cx).pending.is_some() || view.read(cx).preview.is_some() || view.read(cx).delete_confirmation.is_some() || view.read(cx).clear_confirmation.is_some() {
                return;
            }
            view.update(cx, |view, cx| {
                view.open = false;
                view.show_full_paths = false;
                view.report = None;
                cx.notify();
            });
        }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_hotfolder_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(owner) = self.hotfolder_view.clone() else {
            return false;
        };
        let (mount, owns_focus, cancel_receipt) = {
            let view = owner.read(cx);
            (
                view.mount,
                view.owns_focus(window, cx),
                ((view.delete_confirmation.is_some() || view.clear_confirmation.is_some()) && view.pending.is_none()).then(|| view.receipt()),
            )
        };
        if !owns_focus
            || !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        if !held {
            self.pane_escape_latched = true;
            if let Some(receipt) = cancel_receipt {
                owner.update(cx, |view, cx| {
                    if view.clear_confirmation.is_some() {
                        view.keep_history(receipt, cx);
                    } else {
                        view.cancel_delete(receipt, cx);
                    }
                });
            } else {
                self.close_hotfolder_view(mount, window, cx);
            }
        }
        true
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.hotfolder_view.as_ref()?.read(cx);
    if !view.open {
        return None;
    }
    let mount = view.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.hotfolder_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("hotfolder-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Hot Folder Manager").id("hf-heading").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("hotfolder-close")
                .label("×")
                .accessibility_label("Close Hot Folder Manager")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_hotfolder_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("hotfolder-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Hot Folder Manager")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("HotFolderPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").id("hf-resize"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "hotfolder-floating-frame".into(),
            "Hot Folder Manager",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn replacing_launcher_publication_retires_sample_summary() {
        use super::*;
        let publication = LauncherPublication::default();
        publication.publish(&[], &HashMap::new(), &HashMap::new());
        let sources = SampleSources { launcher: publication.snapshot(), document: None, macro_available: false };
        assert!(sources.launcher_current(publication.snapshot().as_ref()));
        publication.publish(&[], &HashMap::new(), &HashMap::new());
        assert!(!sources.launcher_current(publication.snapshot().as_ref()));
        publication.revoke();
        assert!(!sources.launcher_current(publication.snapshot().as_ref()));
    }

    #[cfg(windows)]
    #[test]
    fn sample_registered_action_checks_exact_published_target_without_dispatch() {
        use super::*;
        let temp = tempfile::tempdir().unwrap();
        let publication = LauncherPublication::default();
        let row = Action { label: "Tool".into(), desc: "Application".into(),
            action: r"C:\Tools\tool.exe".into(), args: Some("--test".into()) };
        publication.publish(&[row], &HashMap::new(), &HashMap::new());
        let targets = publication.snapshot().unwrap();
        let mut rule = fixture(temp.path());
        std::fs::create_dir(&rule.watched_root).unwrap();
        let sample = rule.watched_root.join("sample.txt");
        std::fs::write(&sample, b"unchanged").unwrap();
        rule.action = multi_launcher::hotfolder::bind_registered_launcher_action(&targets[0]).unwrap();
        let inputs = HotFolderCapabilityInputs { launcher_targets: targets.to_vec(), ..HotFolderCapabilityInputs::empty() };
        let request = SampleRequest { mount: MountIdentity { generation: 1, session_epoch: 1 },
            rule, sample: sample.clone(), event: HotFolderEventKind::Created };
        let adapter = SampleActions { macro_available: false, launcher_available: true };
        assert!(matches!(inputs.evaluate_rule(&request.rule, &adapter), ActionCapability::Supported { .. }));
        let result = evaluate_sample_with_inputs(request.clone(), &inputs, adapter);
        assert!(result.description.contains("exact registered primary action"));
        assert!(result.description.contains(r"C:\Tools\tool.exe"));
        assert!(!result.description.contains("--test"));
        assert!(!matches!(inputs.evaluate_rule(&request.rule, &SampleActions { launcher_available: false, ..adapter }), ActionCapability::Supported { .. }));
        assert_eq!(std::fs::read(sample).unwrap(), b"unchanged");
    }

    #[cfg(windows)]
    #[test]
    fn saved_process_aliases_are_reported_and_remain_unavailable() {
        use super::*;
        use multi_launcher::universal_actions::ActionTarget;
        let publication = LauncherPublication::default();
        let admission = Arc::new(RestartAdmission::default());
        let row = |name: &str, desc: &str| Action {
            label: name.into(), desc: desc.into(), action: format!("{name}.exe"), args: None,
        };
        let folder = row("folder", "Application");
        let bookmark = row("bookmark", "Application");
        let tempfile = row("tempfile", "Tempfile");
        let custom = row("custom", "Application");
        let folders = HashMap::from([(folder.action.clone(), None)]);
        let bookmarks = HashMap::from([(folder.action.clone(), None), (bookmark.action.clone(), None)]);
        let rows = [folder.clone(), bookmark, tempfile, custom.clone()];
        let context = ActionTargetResolverContext::new(&folders, &bookmarks, &rows);
        let alias = ActionTargetResolver.resolve(&folder, &context);
        assert!(matches!(alias.target, ActionTarget::Folder { .. }));
        let RuleAction::RegisteredLauncherAction { reference, configuration_fingerprint } =
            multi_launcher::hotfolder::bind_registered_launcher_action(&alias).unwrap() else { panic!("expected launcher binding") };
        publication.publish(&rows, &folders, &bookmarks);
        let (snapshot, omitted) = publication.picker_snapshot().unwrap();
        assert_eq!(omitted, 3);
        assert_eq!(snapshot.len(), 1);
        assert_eq!(snapshot[0].selected_action, custom);
        let adapter = SampleActions { macro_available: false, launcher_available: true };
        assert!(!adapter.supports(&RuleAction::RegisteredLauncherAction {
            reference: reference.clone(), configuration_fingerprint: configuration_fingerprint.clone(),
        }));
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false,
            |_| panic!("unpublished alias preparation"), |_, _| panic!("unpublished alias launch")).is_err());
        publication.revoke();
        assert!(publication.picker_snapshot().is_none());
        publication.publish(&[Action { action: "https://example.com/tool.exe".into(), ..folder }], &folders, &bookmarks);
        assert_eq!(publication.picker_snapshot().unwrap().1, 0);
    }

    #[test]
    fn sample_external_summary_is_passive_and_checks_snapshot() {
        use super::*;
        let temp = tempfile::tempdir().unwrap();
        let mut rule = fixture(temp.path());
        std::fs::create_dir(&rule.watched_root).unwrap();
        let sample = rule.watched_root.join("sample.txt");
        std::fs::write(&sample, b"unchanged").unwrap();
        let fingerprint = serde_json::from_value(serde_json::json!("0".repeat(64))).unwrap();
        rule.action = RuleAction::MkMacro { macro_id: 42, configuration_fingerprint: fingerprint };
        let adapter = SampleActions { macro_available: false, launcher_available: false };
        assert!(!adapter.supports(&rule.action));
        assert!(SampleActions { macro_available: true, ..adapter }.supports(&rule.action));
        let request = SampleRequest {
            mount: MountIdentity { generation: 1, session_epoch: 1 },
            rule, sample: sample.clone(), event: HotFolderEventKind::Created,
        };
        let result = evaluate_sample_with_inputs(request, &HotFolderCapabilityInputs::empty(), adapter);
        assert!(result.description.contains("MkMacro ID 42"));
        assert_eq!(std::fs::read(sample).unwrap(), b"unchanged");
        let original = Arc::new(1);
        assert!(same_optional_snapshot(Some(&original), Some(&original)));
        assert!(!same_optional_snapshot(Some(&original), Some(&Arc::new(1))));
    }

    #[cfg(windows)]
    #[test]
    fn registered_process_types_preserve_exact_saved_arguments_and_launch_errors() {
        use super::*;
        let publication = LauncherPublication::default();
        let admission = Arc::new(RestartAdmission::default());
        let empty = HashMap::new();
        for extension in ["exe", "COM", "bat", "cmd", "ps1", "py", "sh"] {
            for args in [None, Some(""), Some("  "), Some(r#"--open "two words""#)] {
                let row = Action { label: "Tool".into(), desc: "Application".into(),
                    action: format!(r"C:\Tools\tool.{extension}"), args: args.map(str::to_owned) };
                assert!(saved_application(&row).is_some(), "{extension} {args:?}");
                publication.publish(&[row.clone()], &empty, &empty);
                let snapshot = publication.snapshot().unwrap();
                let RuleAction::RegisteredLauncherAction { reference, configuration_fingerprint } =
                    multi_launcher::hotfolder::bind_registered_launcher_action(&snapshot[0]).unwrap() else { panic!("expected launcher binding") };
                let result = launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint,
                    &|| false, |command| {
                        assert_eq!(command.target, row.action);
                        assert_eq!(command.args, row.args);
                        Ok(())
                    }, |_, current| {
                        assert!(current());
                        Err("stock launch failed".into())
                    });
                assert_eq!(result, Err("stock launch failed".into()));
            }
        }
        for target in [r"C:\Tools\tool.lnk", "https://example.com/tool.py", "C:\\Tools\\bad\n.py"] {
            let row = Action { label: "Tool".into(), desc: "Application".into(), action: target.into(), args: None };
            assert!(saved_application(&row).is_none(), "{target:?}");
        }
        for args in ["bad\nargument".to_owned(), "x".repeat(4097)] {
            let row = Action { label: "Tool".into(), desc: "Application".into(),
                action: r"C:\Tools\tool.py".into(), args: Some(args) };
            assert!(saved_application(&row).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn registered_paths_preserve_stock_literal_dispatch_without_resolving() {
        use super::*;
        use multi_launcher::actions::exec::launch_uses_process;
        let publication = LauncherPublication::default();
        let admission = Arc::new(RestartAdmission::default());
        let empty = HashMap::new();
        for (target, kind) in [
            (r"tool.exe", RegisteredPath::Relative),
            (r"tool.py", RegisteredPath::Relative),
            (r".\Tools\tool.cmd", RegisteredPath::Relative),
            (r"..\Tools\tool.ps1", RegisteredPath::Relative),
            (r"\\server\share\tool.exe", RegisteredPath::Unc),
            (r"\\server\share\folder\tool.py", RegisteredPath::Unc),
        ] {
            assert_eq!(registered_path(target), Some(kind));
            for args in [None, Some("  "), Some(r#"--open "two words""#)] {
                let row = Action { label: "Tool".into(), desc: "Application".into(),
                    action: target.into(), args: args.map(str::to_owned) };
                publication.publish(&[row], &empty, &empty);
                let snapshot = publication.snapshot().unwrap();
                let RuleAction::RegisteredLauncherAction { reference, configuration_fingerprint } =
                    multi_launcher::hotfolder::bind_registered_launcher_action(&snapshot[0]).unwrap() else { panic!("expected launcher binding") };
                launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint,
                    &|| false, check_registered_path, |command, current| {
                        assert!(current());
                        assert_eq!(command.target, target);
                        assert_eq!(command.args.as_deref(), args);
                        assert_eq!(launch_uses_process(&command.target, command.args.as_deref()),
                            target.ends_with(".exe") || args.is_some_and(|a| !a.trim().is_empty()));
                        Ok(())
                    }).unwrap();
            }
        }
        for target in [
            r"\\?\C:\tool.exe", r"\\.\pipe\tool.exe", r"\tool.exe",
            r"\\server\tool.exe", r"\\server\\share\tool.exe", r"C:tool.exe",
            r"tool.exe:stream", r"Tools\NUL.exe", r"Tools\COM1.exe",
            r"\\server\share\..\tool.exe", "tool\n.exe", "tool.exe ",
        ] {
            assert_eq!(registered_path(target), None, "{target:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn saved_application_dispatch_requires_current_unique_catalog_and_exact_arguments() {
        use super::*;
        use std::cell::Cell;
        let row = Action { label: "Editor".into(), desc: "Application".into(),
            action: r"C:\Tools\editor.exe".into(), args: Some(r#"--open "two words""#.into()) };
        let publication = LauncherPublication::default();
        let admission = Arc::new(RestartAdmission::default());
        let empty = HashMap::new();
        publication.publish(&[row.clone()], &empty, &empty);
        let snapshot = publication.snapshot().unwrap();
        let RuleAction::RegisteredLauncherAction { reference, configuration_fingerprint } =
            multi_launcher::hotfolder::bind_registered_launcher_action(&snapshot[0]).unwrap() else { panic!("expected launcher binding") };
        let calls = Cell::new(0);
        launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false, |_| Ok(()), |command, current| {
            assert!(current());
            assert_eq!(command.target, row.action);
            assert_eq!(command.args, row.args);
            calls.set(calls.get() + 1);
            Ok(())
        }).unwrap();
        std::thread::scope(|scope| {
            let (started_tx, started_rx) = std::sync::mpsc::channel();
            let (finished_tx, finished_rx) = std::sync::mpsc::channel();
            launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false, |_| Ok(()), |_, current| {
                let writer = publication.clone();
                scope.spawn(move || {
                    started_tx.send(()).unwrap();
                    writer.revoke();
                    finished_tx.send(()).unwrap();
                });
                started_rx.recv().unwrap();
                assert!(matches!(publication.0.try_write(), Err(std::sync::TryLockError::WouldBlock)));
                assert!(finished_rx.try_recv().is_err());
                assert!(current());
                Ok(())
            }).unwrap();
            finished_rx.recv().unwrap();
        });
        publication.publish(&[row.clone()], &empty, &empty);
        let fenced = Arc::new(RestartAdmission::default());
        assert!(launch_registered_application(&publication, &fenced, &reference, &configuration_fingerprint, &|| false, |_| {
            fenced.fence(); Ok(())
        }, |_, _| panic!("launch after restart fence")).is_err());
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| true, |_| Ok(()), |_, _| {
            calls.set(calls.get() + 1); Ok(())
        }).is_err());
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false, |_| {
            publication.revoke(); Ok(())
        }, |_, _| panic!("revoked before spawn")).is_err());
        assert!(!publication.current(&snapshot));
        publication.publish(&[row.clone()], &empty, &empty);
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false, |_| {
            Err("file unavailable".into())
        }, |_, _| panic!("missing file launch")).is_err());
        let mut inconsistent = publication.snapshot().unwrap().to_vec();
        inconsistent[0].selected_action.args = Some("--changed".into());
        *publication.0.write().unwrap() = Some(inconsistent.into());
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false,
            |_| panic!("stale fingerprint preparation"), |_, _| panic!("stale fingerprint launch")).is_err());
        let mut changed = row.clone();
        changed.args = Some("--different".into());
        publication.publish(&[changed], &empty, &empty);
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false, |_| Ok(()), |_, _| panic!("stale launch")).is_err());
        publication.publish(&[row.clone(), row], &empty, &empty);
        assert!(launch_registered_application(&publication, &admission, &reference, &configuration_fingerprint, &|| false, |_| Ok(()), |_, _| panic!("ambiguous launch")).is_err());
        assert_eq!(calls.get(), 1);
    }

    use super::{
        HotFolderRule, RuleAction, chosen_path,
        new_rule, provider_is_current, search_providers,
    };
    use multi_launcher::{platform::app_data::AppDataRoot, hotfolder::{HOT_FOLDER_RULES_FORMAT_VERSION, HotFolderStoreError, HotFolderRulesStore, HotFolderRulesSnapshot}};
    use std::collections::{HashMap, HashSet};

    #[::core::prelude::v1::test]
    fn enable_review_summarizes_scope_and_actions_without_configuration_data() {
        use super::{action_summary, capability_summary, scope_summary, ActionCapability, HotFolderRule, RuleAction, RuleTrigger};
        use multi_launcher::universal_actions::{action_ids, PersistableActionTargetRef, PersistedUniversalActionRef};
        let fingerprint: multi_launcher::hotfolder::ConfigurationFingerprint =
            serde_json::from_value(serde_json::json!("a".repeat(64))).unwrap();
        let mut rule = HotFolderRule::new("Review", "watch", RuleAction::Copy { destination: "out".into() });
        assert_eq!(action_summary(&rule.action), "Copy → out");
        assert!(scope_summary(&rule).contains("new file · direct children · all filenames · temporary files skipped"));
        rule.trigger = RuleTrigger::ModifiedFile;
        rule.include_subfolders = true;
        rule.include_temporary_files = true;
        rule.filter.glob = Some("*.txt".into());
        rule.filter.extensions = vec!["txt".into(), "md".into()];
        let scope = scope_summary(&rule);
        assert!(scope.contains("modified file · root and subfolders"));
        assert!(scope.contains("glob \"*.txt\" and extensions txt, md"));
        assert!(scope.contains("temporary files included"));
        assert_eq!(action_summary(&RuleAction::Move { destination: "out".into() }), "Move → out");
        assert!(action_summary(&RuleAction::Rename { prefix: "pre".into(), suffix: "post".into() }).contains("prefix \"pre\" and suffix \"post\""));
        assert_eq!(action_summary(&RuleAction::MkMacro { macro_id: 42, configuration_fingerprint: fingerprint.clone() }), "MkMacro ID 42");
        let registered = RuleAction::RegisteredLauncherAction {
            reference: PersistedUniversalActionRef {
                target: Some(PersistableActionTargetRef::CustomAction {
                    action: multi_launcher::actions::Action {
                        label: "Tool".into(), desc: String::new(), action: "tool.exe".into(),
                        args: Some("--private-argument".into()),
                    },
                }),
                action_id: action_ids::RESULT_EXECUTE,
            },
            configuration_fingerprint: fingerprint,
        };
        let summary = action_summary(&registered);
        assert!(summary.contains("Registered action"));
        assert!(summary.contains("Tool · tool.exe · saved arguments hidden"));
        assert!(!summary.contains("CustomAction"));
        assert!(!summary.contains(&"a".repeat(64)));
        assert!(!summary.contains("--private-argument"));
        assert_eq!(capability_summary(&ActionCapability::Unavailable { reason: "Unavailable" }), "Unavailable");
    }

    #[test]
    fn typed_cached_controls_pause_and_resume_the_retained_driver() {
        use super::{cached_command_is_current, submit_control, HotFolderCapabilityInputs, HotFolderCommand, HotFolderPlugin, HotFolderRuntimeDriver, NativeActions, Plugin};
        use std::{sync::Arc, time::{Duration, Instant}};
        fn wait(driver: &HotFolderRuntimeDriver, id: u64) {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match driver.request_status(id).unwrap() {
                    super::HotFolderRequestStatus::Pending => {
                        assert!(Instant::now() < deadline, "Hot Folder request timed out");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    super::HotFolderRequestStatus::Completed(snapshot) => {
                        snapshot.acknowledgements.iter().find(|ack| ack.request_id == id).unwrap().result.clone().unwrap();
                        return;
                    }
                    super::HotFolderRequestStatus::OutcomeUnavailable(_) => panic!("Request outcome unavailable"),
                }
            }
        }
        let commands = HotFolderPlugin.commands();
        let enabled = HashSet::from(["hotfolder".to_owned()]);
        let providers = search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let catalog = providers.cached_commands_for_search(Some(&enabled), None);
        let caps = HashMap::from([("hotfolder".to_owned(), Vec::new())]);
        let pause = commands.iter().find(|a| a.action == "hotfolder:pause").unwrap();
        let resume = commands.iter().find(|a| a.action == "hotfolder:resume").unwrap();
        for action in [pause, resume] {
            assert!(catalog.contains(action));
            assert!(cached_command_is_current(&commands, action, Some(&enabled), None));
            assert!(!cached_command_is_current(&commands, action, Some(&HashSet::new()), None));
            assert!(!cached_command_is_current(&commands, action, Some(&enabled), Some(&caps)));
            assert!(!cached_command_is_current(&[], action, Some(&enabled), None));
            let mut stale = action.clone();
            stale.desc.push('!');
            assert!(!cached_command_is_current(&commands, &stale, Some(&enabled), None));
        }
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut driver = HotFolderRuntimeDriver::new(root, Arc::new(NativeActions));
        assert!(submit_control(&driver, &HotFolderCommand::Pause).is_err());
        wait(&driver, driver.start(HotFolderCapabilityInputs::empty()).unwrap());
        assert!(submit_control(&driver, &HotFolderCommand::Resume).is_err());
        wait(&driver, submit_control(&driver, &HotFolderCommand::Pause).unwrap());
        assert!(driver.snapshot().paused && driver.snapshot().admission_blocked);
        assert!(submit_control(&driver, &HotFolderCommand::Pause).is_err());
        wait(&driver, submit_control(&driver, &HotFolderCommand::Resume).unwrap());
        assert!(!driver.snapshot().paused);
        driver.shutdown_and_reap();
        driver.join_reaper().unwrap();
    }

    fn add_disabled(store: &HotFolderRulesStore, expected: u64, rule: &HotFolderRule) -> Result<HotFolderRulesSnapshot, HotFolderStoreError> {
        store.add_rule(expected, rule.clone())
    }

    #[test]
    fn only_exact_enabled_hotfolder_opens_manager() {
        let enabled = HashSet::from(["hotfolder".to_owned()]);
        let providers =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let query = " HotFolder ";
        let rows =
            search_providers::search_routed(providers.plugins(), query, Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        let mut action = rows[0].1.clone();
        assert!(provider_is_current(query, &action, Some(&enabled), None));
        assert!(provider_is_current(
            "id:hotfolder:open hotfolder",
            &action,
            Some(&enabled),
            None
        ));
        for rejected in ["hotfol", "hotfolder extra", "id:hotfolder:resume hotfolder"] {
            assert!(!provider_is_current(
                rejected,
                &action,
                Some(&enabled),
                None
            ));
        }
        assert!(!provider_is_current(
            query,
            &action,
            Some(&HashSet::new()),
            None
        ));
        let caps = HashMap::from([("hotfolder".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            query,
            &action,
            Some(&enabled),
            Some(&caps)
        ));
        action.action = "hotfolder:resume".into();
        assert!(!provider_is_current(query, &action, Some(&enabled), None));
    }

    #[::core::prelude::v1::test]
    fn hotfolder_inbox_uses_membership_without_requiring_search() {
        use super::inbox_provider_available;
        use std::collections::{HashMap, HashSet};
        use multi_launcher::settings::{PluginMembershipTarget, provider_search_capability_enabled};

        let enabled = HashSet::from(["hotfolder".to_owned()]);
        let capabilities = HashMap::from([("hotfolder".to_owned(), Vec::new())]);
        assert!(!provider_search_capability_enabled(Some(&capabilities), "hotfolder"));
        assert!(inbox_provider_available(Some(&enabled), None, false, false));
        assert!(!inbox_provider_available(Some(&HashSet::new()), None, false, false));
        assert!(!inbox_provider_available(Some(&enabled), Some(PluginMembershipTarget::HotFolder), false, false));
        assert!(!inbox_provider_available(Some(&enabled), None, true, false));
        assert!(!inbox_provider_available(Some(&enabled), None, false, true));
    }

    #[test]
    fn hotfolder_inbox_requires_exact_live_rule_and_compatible_draft() {
        use super::{EditorMode, inbox_draft_matches, inbox_rule_at};
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut snapshot = HotFolderRulesStore::new(&root).load().snapshot;
        let rule = fixture(temp.path());
        let id = rule.id.as_str();
        snapshot.rules.push(rule.clone());
        let rev = snapshot.revision;
        assert!(inbox_rule_at(&snapshot, rev, id) == Some(&rule));
        assert!(inbox_rule_at(&snapshot, rev, &format!("{id} ")).is_none());
        assert!(inbox_rule_at(&snapshot, rev.wrapping_add(1), id).is_none());
        assert!(inbox_draft_matches(EditorMode::Existing, rev, &rule.id, rev, id));
        assert!(!inbox_draft_matches(EditorMode::New, rev, &rule.id, rev, id));
        assert!(!inbox_draft_matches(EditorMode::Existing, rev, &rule.id, rev, "other"));
        assert!(!inbox_draft_matches(EditorMode::Existing, rev, &rule.id, rev.wrapping_add(1), id));
        snapshot.rules.clear();
        assert!(inbox_rule_at(&snapshot, rev, id).is_none());
    }

    fn fixture(path: &std::path::Path) -> HotFolderRule {
        let mut rule = new_rule();
        rule.name = "Disabled owned rename".into();
        rule.watched_root = path.join("Owned Watch");
        let RuleAction::Rename { prefix, .. } = &mut rule.action else {
            panic!("expected Rename")
        };
        *prefix = "pre-".into();
        rule
    }

    #[test]
    fn directory_choice_requires_the_issued_draft_and_preserves_cancel() {
        let rule = fixture(std::path::Path::new("example"));
        let path = Some(std::path::PathBuf::from("choice"));
        assert_eq!(chosen_path(&rule, &rule, None), None);
        assert_eq!(chosen_path(&rule, &rule, path.clone()), path);
        let mut changed = rule.clone();
        changed.name.push('!');
        assert_eq!(chosen_path(&rule, &changed, path.clone()), None);
        assert_eq!(
            chosen_path(&rule, &fixture(std::path::Path::new("example")), path),
            None
        );
    }

    #[test]
    fn native_action_switches_and_field_roundtrip_preserve_unedited_data() {
        use super::{apply_editor_fields, select_native_action, NativeActionChoice};
        use multi_launcher::hotfolder::{InclusiveU64Range, RuleTrigger};
        let temp = tempfile::tempdir().unwrap();
        let mut rule = fixture(temp.path());
        rule.trigger = RuleTrigger::ModifiedFile;
        rule.include_subfolders = true;
        rule.include_temporary_files = true;
        rule.conditions.size_bytes = Some(InclusiveU64Range { min: Some(2), max: None });
        let id = rule.id.clone();
        select_native_action(&mut rule, NativeActionChoice::Copy);
        let destination = temp.path().join("destination");
        rule.action = RuleAction::Copy { destination: destination.clone() };
        select_native_action(&mut rule, NativeActionChoice::Move);
        assert!(matches!(&rule.action, RuleAction::Move { destination: d } if *d == destination));
        let result = apply_editor_fields(rule.clone(), "*.txt", "txt, md", "300", "4", "12000");
        assert_eq!(result.id, id);
        assert_eq!(result.trigger, RuleTrigger::ModifiedFile);
        assert!(result.include_subfolders && result.include_temporary_files);
        assert!(result.conditions == rule.conditions);
        assert_eq!(result.filter.extensions, ["txt", "md"]);
        assert_eq!(result.settle.sample_interval_ms, 300);
        assert_eq!(result.settle.stable_observations, 4);
        assert_eq!(result.settle.timeout_ms, 12000);
        assert!(apply_editor_fields(rule.clone(), "", "", "bad", "4", "12000").validate().is_err());
        select_native_action(&mut rule, NativeActionChoice::Rename);
        assert!(matches!(rule.action, RuleAction::Rename { .. }));
    }

    #[test]
    fn editor_action_switch_resets_only_when_entering_rename() {
        use super::*;
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let runtime = Arc::new(Mutex::new(HotFolderRuntimeDriver::new(root, Arc::new(NativeActions))));
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let fixture_path = temp.path().to_owned();
        let test_runtime = runtime.clone();
        let _handle = app.open_window(size(px(800.), px(650.)), move |window, cx| {
            let mut editor = Editor::from_rule(EditorMode::Existing, 1, fixture(&fixture_path), window, cx);
            editor.select_action(NativeActionChoice::Rename, window, cx);
            assert!(matches!(editor.draft(cx).action, RuleAction::Rename { prefix, .. } if prefix == "pre-"));
            editor.select_action(NativeActionChoice::Copy, window, cx);
            editor.select_action(NativeActionChoice::Move, window, cx);
            editor.select_action(NativeActionChoice::Rename, window, cx);
            assert!(matches!(editor.draft(cx).action, RuleAction::Rename { prefix, suffix } if prefix.is_empty() && suffix.is_empty()));
            editor.prefix.update(cx, |input, cx| input.set_value("new-", window, cx));
            editor.select_action(NativeActionChoice::Rename, window, cx);
            assert!(matches!(editor.draft(cx).action, RuleAction::Rename { prefix, .. } if prefix == "new-"));
            let extensions = (0..64).map(|i| format!("{i:02}{}", "x".repeat(30))).collect::<Vec<_>>();
            editor.extensions.update(cx, |input, cx| input.set_value(extensions.join(", "), window, cx));
            assert_eq!(editor.draft(cx).filter.extensions, extensions);
            HotFolderView {
                jump: Default::default(), body_scroll: super::ScrollHandle::new(), rules_scroll: super::ScrollHandle::new(),
                open: true, mount: MountIdentity { generation: 1, session_epoch: 1 },
                resize_focus: cx.focus_handle(), focus: cx.focus_handle(), root: WeakEntity::new_invalid(),
                admission: Arc::new(RestartAdmission::default()), runtime: test_runtime,
                preview: None, paused: false, report: None, show_full_paths: false, snapshot: None, editor: Some(editor),
                delete_confirmation: None, clear_confirmation: None, last_deleted: None, notice: None, generation: 0, pending: None,
                macro_picker: None,
                launcher_picker: None,
            }
        });
        let mut driver = runtime.lock().unwrap();
        driver.shutdown_and_reap();
        driver.join_reaper().unwrap();
    }

    #[test]
    fn external_action_is_preserved_until_explicit_selection() {
        use super::{edited_rule, select_native_action, NativeActionChoice};
        let mut rule = fixture(std::path::Path::new("example"));
        let fingerprint = serde_json::from_value(serde_json::json!("0".repeat(64))).unwrap();
        rule.action = RuleAction::MkMacro { macro_id: 42, configuration_fingerprint: fingerprint };
        let original = rule.action.clone();
        let mut draft = edited_rule(rule, "Changed".into(), Some(("ignored".into(), "".into())));
        assert!(draft.action == original);
        select_native_action(&mut draft, NativeActionChoice::Copy);
        assert!(matches!(draft.action, RuleAction::Copy { .. }));
    }

    #[test]
    fn sample_preview_is_read_only_and_rejects_outside_or_stale_requests() {
        use super::{evaluate_native_sample, HotFolderEventKind, MountIdentity, SampleRequest};
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("watch");
        let destination = temp.path().join("destination");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&destination).unwrap();
        let sample = root.join("sample.txt");
        let outside = temp.path().join("outside.txt");
        std::fs::write(&sample, b"unchanged").unwrap();
        std::fs::write(&outside, b"outside").unwrap();
        let mut rule = fixture(temp.path());
        rule.watched_root = root;
        rule.action = RuleAction::Move { destination: destination.clone() };
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let request = SampleRequest { mount, rule: rule.clone(), sample: sample.clone(), event: HotFolderEventKind::Created };
        assert!(request.matches(mount, &rule, Some(&sample), HotFolderEventKind::Created));
        assert!(!request.matches(MountIdentity { generation: 2, ..mount }, &rule, Some(&sample), HotFolderEventKind::Created));
        assert!(!request.matches(mount, &rule, Some(&outside), HotFolderEventKind::Created));
        assert!(!request.matches(mount, &rule, Some(&sample), HotFolderEventKind::Modified));
        let mut changed = rule.clone();
        changed.name.push('!');
        assert!(!request.matches(mount, &changed, Some(&sample), HotFolderEventKind::Created));
        let result = evaluate_native_sample(request.clone());
        assert!(result.description.contains("Sample matches"));
        let result = evaluate_native_sample(SampleRequest { sample: outside, ..request });
        assert!(result.description.contains("outside"));
        assert_eq!(std::fs::read(sample).unwrap(), b"unchanged");
        assert_eq!(std::fs::read_dir(destination).unwrap().count(), 0);
    }

    #[test]
    fn disabled_save_round_trips_without_actions_and_rejects_stale_revision() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let store = HotFolderRulesStore::new(&root);
        let revision = store.load().snapshot.revision;
        assert!(!store.path().exists());
        let rule = fixture(temp.path());
        std::fs::create_dir(&rule.watched_root).unwrap();
        let witness = rule.watched_root.join("witness.txt");
        std::fs::write(&witness, b"unchanged").unwrap();
        let saved = add_disabled(&store, revision, &rule).unwrap();
        assert_eq!(saved.revision, 1);
        assert!(!rule.enabled && !rule.include_subfolders && !rule.include_temporary_files);
        assert_eq!(
            HotFolderRulesStore::new(&root).load().snapshot.rules,
            vec![rule]
        );
        let before = std::fs::read(store.path()).unwrap();
        assert!(matches!(
            add_disabled(&store, revision, &fixture(temp.path())),
            Err(HotFolderStoreError::StaleRevision { .. })
        ));
        assert_eq!(std::fs::read(store.path()).unwrap(), before);
        assert_eq!(std::fs::read(witness).unwrap(), b"unchanged");
        assert!(!root.path().join("hotfolder_execution.json").exists());
    }

    #[test]
    fn disabled_add_preserves_quarantine_and_refuses_external_change() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let store = HotFolderRulesStore::new(&root);
        let unknown = serde_json::json!({"action": {"kind":"future", "payload":[8,9]}});
        let document = serde_json::json!({"format_version":HOT_FOLDER_RULES_FORMAT_VERSION, "revision":3, "rules":[unknown], "quarantined_rows":[]});
        std::fs::write(store.path(), serde_json::to_vec(&document).unwrap()).unwrap();
        let loaded = store.load();
        assert_eq!(loaded.snapshot.quarantined_rows.len(), 1);
        let stale = HotFolderRulesStore::new(&root);
        stale.load();
        add_disabled(&store, 3, &fixture(temp.path())).unwrap();
        let before = std::fs::read(store.path()).unwrap();
        assert!(matches!(
            add_disabled(&stale, 3, &fixture(temp.path())),
            Err(HotFolderStoreError::DiskChanged)
        ));
        assert_eq!(std::fs::read(store.path()).unwrap(), before);
        assert_eq!(store.load().snapshot.quarantined_rows[0].raw, unknown);
    }

    #[test]
    fn checked_enable_cancel_and_disable_are_bound_to_the_selected_rule() {
        use super::{HotFolderCapabilityInputs, HotFolderRuntimeDriver, HotFolderRequestStatus, NativeActions, StrongActionConfirmation};
        use std::{sync::Arc, time::{Duration, Instant}};
        fn wait(driver: &HotFolderRuntimeDriver, id: u64) -> Result<(), String> {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(ack) = driver.snapshot().acknowledgements.iter().find(|ack| ack.request_id == id) { return ack.result.clone(); }
                assert!(Instant::now() < deadline, "Hot Folder request timed out");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.jsonARM")).unwrap();
        let first = fixture(temp.path());
        std::fs::create_dir(&first.watched_root).unwrap();
        let witness = first.watched_root.join("witness.txt");
        std::fs::write(&witness, b"unchanged").unwrap();
        let mut second = fixture(temp.path());
        second.name = "Other rule".into();
        let mut driver = HotFolderRuntimeDriver::new(root, Arc::new(NativeActions));
        let inputs = HotFolderCapabilityInputs::empty;
        wait(&driver, driver.start(inputs()).unwrap()).unwrap();
        wait(&driver, driver.save_new(0, first.clone(), inputs()).unwrap()).unwrap();
        wait(&driver, driver.save_new(1, second.clone(), inputs()).unwrap()).unwrap();
        let preview_id = driver.prepare_enable(2, first.id.clone(), inputs()).unwrap();
        wait(&driver, preview_id).unwrap();
        let preview = driver.snapshot().enable_previews.into_iter().find(|p| p.request_id == preview_id).unwrap();
        assert!(!driver.snapshot().store.unwrap().rules.iter().any(|r| r.enabled));
        wait(&driver, driver.cancel_enable(preview_id).unwrap()).unwrap();
        let confirmation = StrongActionConfirmation::from_explicit_confirmation(first.id.clone(), preview.resulting_revision, preview.fingerprint);
        assert!(wait(&driver, driver.confirm_enable(preview_id, confirmation, inputs()).unwrap()).is_err());
        let preview_id = driver.prepare_enable(2, first.id.clone(), inputs()).unwrap();
        wait(&driver, preview_id).unwrap();
        let preview = driver.snapshot().enable_previews.into_iter().find(|p| p.request_id == preview_id).unwrap();
        let confirmation = StrongActionConfirmation::from_explicit_confirmation(first.id.clone(), preview.resulting_revision, preview.fingerprint);
        wait(&driver, driver.confirm_enable(preview_id, confirmation, inputs()).unwrap()).unwrap();
        let snapshot = driver.snapshot().store.unwrap();
        assert!(snapshot.rules.iter().find(|r| r.id == first.id).unwrap().enabled);
        assert!(!snapshot.rules.iter().find(|r| r.id == second.id).unwrap().enabled);
        assert!(wait(&driver, driver.disable(2, first.id.clone(), inputs()).unwrap()).is_err());
        wait(&driver, driver.disable(snapshot.revision, first.id, inputs()).unwrap()).unwrap();
        assert!(!driver.snapshot().store.unwrap().rules.iter().any(|r| r.enabled));
        let store = driver.repair_store_handle();
        let original = std::fs::read(store.path()).unwrap();
        std::fs::write(store.path(), b"invalid document").unwrap();
        assert!(wait(&driver, driver.reload(inputs()).unwrap()).is_err());
        assert!(driver.snapshot().paused && driver.snapshot().admission_blocked);
        std::fs::write(store.path(), original).unwrap();
        wait(&driver, driver.reload(inputs()).unwrap()).unwrap();
        wait(&driver, driver.resume(inputs()).unwrap()).unwrap();
        assert!(!driver.snapshot().paused);
        let retired = driver.ensure_loaded().unwrap();
        wait(&driver, retired).unwrap();
        for _ in 0..64 { wait(&driver, driver.ensure_loaded().unwrap()).unwrap(); }
        assert!(matches!(driver.request_status(retired).unwrap(), HotFolderRequestStatus::OutcomeUnavailable(_)));
        assert_eq!(std::fs::read(witness).unwrap(), b"unchanged");
        driver.shutdown_and_reap();
        driver.join_reaper().unwrap();
    }

    #[test]
    fn edit_delete_undo_preserve_rule_data_and_require_current_receipts() {
        use super::{DeleteConfirmation, MountIdentity, Receipt, edited_rule, reviewed_delete,
            HotFolderCapabilityInputs, HotFolderRuntimeDriver, NativeActions, StrongActionConfirmation};
        use multi_launcher::hotfolder::{InclusiveU64Range, RuleTrigger};
        use std::{sync::Arc, time::{Duration, Instant}};
        fn wait(driver: &HotFolderRuntimeDriver, id: u64) -> Result<(), String> {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some(ack) = driver.snapshot().acknowledgements.iter().find(|ack| ack.request_id == id) {
                    return ack.result.clone();
                }
                assert!(Instant::now() < deadline, "Hot Folder request timed out");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let store = HotFolderRulesStore::new(&root);
        let raw = serde_json::json!({"action":{"kind":"future","payload":[8,9]}});
        let document = serde_json::json!({"format_version":HOT_FOLDER_RULES_FORMAT_VERSION,"revision":3,"rules":[raw],"quarantined_rows":[]});
        std::fs::write(store.path(), serde_json::to_vec(&document).unwrap()).unwrap();
        let mut rule = fixture(temp.path());
        std::fs::create_dir(&rule.watched_root).unwrap();
        let witness = rule.watched_root.join("witness.txt");
        std::fs::write(&witness, b"unchanged").unwrap();
        rule.trigger = RuleTrigger::ModifiedFile;
        rule.filter.extensions = vec!["txt".into()];
        rule.include_subfolders = true;
        rule.include_temporary_files = true;
        rule.settle.sample_interval_ms = 300;
        let mut driver = HotFolderRuntimeDriver::new(root, Arc::new(NativeActions));
        let inputs = HotFolderCapabilityInputs::empty;
        wait(&driver, driver.start(inputs()).unwrap()).unwrap();
        wait(&driver, driver.save_new(3, rule.clone(), inputs()).unwrap()).unwrap();
        let preview_id = driver.prepare_enable(4, rule.id.clone(), inputs()).unwrap();
        wait(&driver, preview_id).unwrap();
        let preview = driver.snapshot().enable_previews.into_iter().find(|p| p.request_id == preview_id).unwrap();
        let confirmation = StrongActionConfirmation::from_explicit_confirmation(rule.id.clone(), preview.resulting_revision, preview.fingerprint);
        wait(&driver, driver.confirm_enable(preview_id, confirmation, inputs()).unwrap()).unwrap();
        let enabled = driver.snapshot().store.unwrap().rules.into_iter().find(|r| r.id == rule.id).unwrap();
        assert!(enabled.enabled);
        let revision = driver.snapshot().store.unwrap().revision;
        let edited = edited_rule(enabled.clone(), "Edited".into(), Some(("new-".into(), "suffix".into())));
        assert!(!edited.enabled);
        wait(&driver, driver.save_edit(revision, edited.clone(), inputs()).unwrap()).unwrap();
        assert!(wait(&driver, driver.save_edit(revision, edited.clone(), inputs()).unwrap()).is_err());
        let snapshot = driver.snapshot().store.unwrap();
        assert_eq!(snapshot.rules, vec![edited.clone()]);
        assert_eq!(edited.id, enabled.id);
        assert_eq!(edited.filter, enabled.filter);
        assert!(edited.conditions == enabled.conditions);
        assert_eq!(edited.settle, enabled.settle);
        assert_eq!(edited.trigger, enabled.trigger);
        assert_eq!(snapshot.quarantined_rows[0].raw, raw);
        let mut non_rename = edited.clone();
        non_rename.action = RuleAction::Copy { destination: temp.path().join("destination") };
        non_rename.conditions.size_bytes = Some(InclusiveU64Range { min: Some(1), max: None });
        let preserved = edited_rule(non_rename.clone(), "Copy".into(), Some(("ignored".into(), "".into())));
        assert!(preserved.action == non_rename.action);
        assert!(preserved.conditions == non_rename.conditions);
        wait(&driver, driver.save_edit(snapshot.revision, preserved.clone(), inputs()).unwrap()).unwrap();
        let snapshot = driver.snapshot().store.unwrap();
        let receipt = Receipt { mount: MountIdentity { generation: 1, session_epoch: 1 }, generation: 7 };
        let review = DeleteConfirmation { receipt, revision: snapshot.revision, id: rule.id.clone(), name: preserved.name.clone() };
        let bytes = std::fs::read(store.path()).unwrap();
        assert!(reviewed_delete(&review, receipt, &snapshot, false).is_none());
        assert!(reviewed_delete(&review, Receipt { generation: 8, ..receipt }, &snapshot, true).is_none());
        assert!(reviewed_delete(&review, Receipt { mount: MountIdentity { generation: 2, session_epoch: 2 }, ..receipt }, &snapshot, true).is_none());
        assert_eq!(std::fs::read(store.path()).unwrap(), bytes);
        assert!(reviewed_delete(&review, receipt, &snapshot, true).is_some());
        assert!(wait(&driver, driver.delete(revision, rule.id.clone(), inputs()).unwrap()).is_err());
        wait(&driver, driver.delete(snapshot.revision, rule.id.clone(), inputs()).unwrap()).unwrap();
        let deleted = driver.snapshot().store.unwrap();
        assert!(reviewed_delete(&review, receipt, &deleted, true).is_none());
        assert!(deleted.rules.is_empty());
        assert_eq!(deleted.quarantined_rows[0].raw, raw);
        wait(&driver, driver.save_new(deleted.revision, preserved.clone(), inputs()).unwrap()).unwrap();
        let restored = driver.snapshot().store.unwrap();
        assert!(!restored.rules[0].enabled);
        assert!(wait(&driver, driver.save_new(restored.revision, preserved, inputs()).unwrap()).is_err());
        let original = std::fs::read(store.path()).unwrap();
        std::fs::write(store.path(), b"invalid document").unwrap();
        assert!(wait(&driver, driver.reload(inputs()).unwrap()).is_err());
        assert!(wait(&driver, driver.delete(restored.revision, rule.id, inputs()).unwrap()).is_err());
        assert_eq!(std::fs::read(store.path()).unwrap(), b"invalid document");
        std::fs::write(store.path(), original).unwrap();
        assert_eq!(std::fs::read(witness).unwrap(), b"unchanged");
        driver.shutdown_and_reap();
        driver.join_reaper().unwrap();
    }
}
