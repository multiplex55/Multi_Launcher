//! Checked named Search admission and the scoped legacy step runner.

use super::*;
use multi_launcher::commands::MacroCommand;
use multi_launcher::plugins::macros::{
    legacy_macro_delay_after, project_legacy_macro_search, resolve_legacy_macro_step,
    verify_legacy_macro_document,
};
use std::time::Duration;

const PROVIDER: &str = "macros";

fn step_count(total: usize) -> String {
    let unit = if total == 1 { "step" } else { "steps" };
    format!("{total} {unit}")
}

struct Progress {
    completed: usize,
    total: usize,
}

impl Progress {
    fn record_success(&mut self) -> SharedString {
        self.completed += 1;
        tracing::info!(step = self.completed, total = self.total, "Legacy macro step completed");
        format!("Macro running · {}/{}", self.completed, step_count(self.total)).into()
    }

    fn terminal(&self) -> SharedString {
        if self.completed == self.total {
            format!("Macro completed · {}", step_count(self.completed))
        } else {
            format!("Macro interrupted · {}/{}", self.completed, step_count(self.total))
        }
        .into()
    }
}

#[derive(Default)]
pub(in crate::gpui_frontend) struct NamedRun {
    active: Option<Arc<()>>,
    effect_lease: Option<EffectLease>,
    status: Option<(u64, String, SharedString)>,
}

impl NamedRun {
    #[inline(never)]
    pub(in crate::gpui_frontend) fn status_element(
        &self,
        epoch: u64,
        query: &str,
        text_size: f32,
    ) -> Option<AnyElement> {
        let (_, _, status) = self
            .status
            .as_ref()
            .filter(|(issued, source, _)| *issued == epoch && source == query)?;
        Some(
            Label::new(status.clone())
                .id("launcher-legacy-macro-status")
                .text_size(px(text_size))
                .into_any_element(),
        )
    }

    pub(in crate::gpui_frontend) fn retire(&mut self) {
        self.active = None;
        self.effect_lease = None;
        self.status = None;
    }

    fn owns(&self, token: &Arc<()>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, token))
    }
}

fn named_entry<'a>(query: &str, row: &Action, entries: &'a [MacroEntry]) -> Option<&'a MacroEntry> {
    let Ok(Command::Macro(MacroCommand::RunLegacy(name))) = parse_action(row) else {
        return None;
    };
    if name != row.label
        || name.is_empty()
        || name.trim() != name
        || row.args.is_some()
        || row.action.eq_ignore_ascii_case("macro:dialog")
    {
        return None;
    }
    let (base, _) = multi_launcher::common::query::split_action_filters(query);
    if !project_legacy_macro_search(entries, &base).contains(row) {
        return None;
    }
    let mut candidates = entries
        .iter()
        .filter(|entry| entry.label.eq_ignore_ascii_case(&name));
    let entry = candidates.next()?;
    (entry.label == name && candidates.next().is_none()).then_some(entry)
}

#[derive(Clone, Debug)]
enum Step {
    MissingScanComplete,
    Folder(external_launch::GuardedFolder),
    AppDirectory(external_launch::GuardedSavedFile),
    SavedFile(external_launch::GuardedSavedFile),
}

#[derive(Debug)]
struct Plan {
    steps: Vec<(Step, Option<Duration>)>,
}

// A directory may have a file extension and appear in both stores. Only
// disambiguate on a verified local path, before attempting either launch.
fn local_directory(target: &str) -> bool {
    let path = std::path::Path::new(target);
    #[cfg(windows)]
    { multi_launcher::actions::exec::checked_local_directory(path).is_ok() }
    #[cfg(not(windows))]
    { path.is_absolute() && !target.starts_with("//") && path.is_dir() }
}

impl Plan {
    fn prepare(
        entry: &MacroEntry,
        missing_enabled: bool,
        folder_store: Option<&str>,
        saved_files: Option<&external_launch::SavedFileCatalog>,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!entry.steps.is_empty(), "This macro has no steps.");
        let mut has_target = false;
        let mut literal_prefix = true;
        let steps = entry.steps.iter().enumerate().map(|(index, step)| {
            let action = resolve_legacy_macro_step(step, |_| None);
            let inert = missing_enabled && step.command.trim() == "missing:status:complete"
                && action.action == "missing:status:complete" && action.args.is_none();
            let sequential = has_target || index + 1 < entry.steps.len();
            has_target |= !inert;
            let step = if inert {
                anyhow::ensure!(!has_target, "Status steps must precede saved targets. The macro did not run.");
                literal_prefix &= step.args.is_none() && step.command.trim() == step.command;
                Step::MissingScanComplete
            } else if let Some(catalog) = saved_files
                && step.command == action.action && step.args.is_none() && action.args.is_none()
                && catalog.rows.iter().any(|row| row.label == action.label && row.action == action.action && row.args.is_none())
                && crate::gpui_frontend::saved_folder::candidate(&action).is_some()
            {
                anyhow::ensure!(literal_prefix,
                    "Saved directory macros require literal prefixes without arguments.");
                Step::AppDirectory(external_launch::GuardedSavedFile::prepare_directory(catalog, &action, folder_store)
                    .map_err(|error| anyhow::anyhow!("Step {} could not open the saved App directory. The macro did not run: {error}", index + 1))?)
            } else if let Some(saved_files) = saved_files
                && step.command == action.action && step.args == action.args
                && (external_launch::saved_document(&action).is_some()
                    || external_launch::saved_local_application(&action).is_some())
                && (index + 1 == entry.steps.len() || (step.args.is_none()
                    && external_launch::saved_local_application(&action).is_none()))
                && saved_files.rows.iter().any(|row| row.action == action.action)
                && !(folder_store.is_some() && local_directory(&action.action))
            {
                anyhow::ensure!(literal_prefix,
                    "Saved file macros require literal prefixes without arguments.");
                Step::SavedFile(external_launch::GuardedSavedFile::prepare(saved_files, &action)
                    .map_err(|error| anyhow::anyhow!("Step {} could not open the saved file. The macro did not run: {error}", index + 1))?)
            } else if let Some(store) = folder_store
                && step.command == action.action && step.args.is_none() && action.args.is_none()
            {
                anyhow::ensure!(literal_prefix || index + 1 == entry.steps.len(),
                    "Sequential Folder macros require literal prefixes without arguments.");
                let row = Action { desc: action.action.clone(), ..action };
                Step::Folder(external_launch::GuardedFolder::prepare_named(store, row, saved_files)
                    // Preserve the original final-only Folder route, including network shares.
                    .and_then(|folder| if sequential { folder.pin_for_sequence() } else { Ok(folder) })
                    .map_err(|error| anyhow::anyhow!("Step {} could not open the saved Folder. The macro did not run: {error}", index + 1))?)
            } else {
                anyhow::bail!("Step {} is unavailable in GPUI. The macro did not run.", index + 1);
            };
            Ok((step, legacy_macro_delay_after(entry, index)))
        }).collect::<anyhow::Result<_>>()?;
        Ok(Self { steps })
    }

    fn requires_missing(&self) -> bool {
        self.steps
            .iter()
            .any(|(step, _)| matches!(step, Step::MissingScanComplete))
    }

    fn effects(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().map(|(step, _)| step).filter(|step| !matches!(step, Step::MissingScanComplete))
    }

    fn requires_folders(&self) -> bool {
        self.effects().any(|step| matches!(step, Step::Folder(_)))
    }
}

// UI-owned slot keeps revocation connected to the current worker even between
// launches. A claimed gate never becomes pending again.
#[derive(Clone)]
struct Sequence {
    gate: std::rc::Rc<std::cell::RefCell<Arc<external_launch::EffectGate>>>,
    live: Arc<AtomicBool>,
}

impl Sequence {
    fn new(gate: Arc<external_launch::EffectGate>, live: Arc<AtomicBool>) -> Self {
        Self { gate: std::rc::Rc::new(std::cell::RefCell::new(gate)), live }
    }

    fn next_gate(&self) -> Option<Arc<external_launch::EffectGate>> {
        if !self.live.load(Ordering::Acquire) { return None; }
        let next = Arc::new(external_launch::EffectGate::default());
        self.gate.replace(next.clone()).revoke_pending();
        Some(next)
    }

    fn revoke(&self) {
        self.live.store(false, Ordering::Release);
        self.gate.borrow().revoke_pending();
    }
}

struct EffectLease {
    sequence: Sequence,
    _blur: Subscription,
    _query_change: Subscription,
}

impl Drop for EffectLease {
    fn drop(&mut self) {
        self.sequence.revoke();
    }
}

#[derive(Clone)]
struct EffectAuthority {
    guard: external_launch::OmniGuard,
    epoch_signal: Arc<AtomicU64>,
    epoch: u64,
    settings_path: String,
}

impl EffectAuthority {
    fn epoch_current(&self) -> bool {
        self.epoch_signal.load(Ordering::Acquire) == self.epoch
    }

    fn saved_sources_are_current(
        &self,
        macro_document: &LegacyMacroDocument,
        requires_missing: bool,
        requires_folders: bool,
    ) -> bool {
        self.epoch_current()
            && saved_sources_current(&self.settings_path, macro_document, requires_missing, requires_folders)
            && self.epoch_current()
    }
}

fn saved_sources_current(
    settings_path: &str, macro_document: &LegacyMacroDocument, requires_missing: bool, requires_folders: bool,
) -> bool {
    verify_legacy_macro_document(macro_document).is_ok()
            && multi_launcher::settings::Settings::load(settings_path).is_ok_and(|settings| {
                [
                    Some(PROVIDER),
                    requires_folders.then_some("folders"),
                    requires_missing.then_some("missing"),
                ]
                .into_iter()
                .flatten()
                .all(|provider| {
                    settings
                        .enabled_plugins
                        .as_ref()
                        .is_none_or(|enabled| enabled.contains(provider))
                        && multi_launcher::settings::provider_search_capability_enabled(
                            settings.enabled_capabilities.as_ref(),
                            provider,
                        )
                })
            })
}

fn prepare_canonical(
    path: &std::path::Path,
    query: &str,
    row: &Action,
    projected: &[MacroEntry],
    missing_enabled: bool,
    folder_store: Option<&str>,
    saved_files: Option<&external_launch::SavedFileCatalog>,
) -> anyhow::Result<(LegacyMacroDocument, Plan)> {
    let opened = open_legacy_macro_document(path)?;
    anyhow::ensure!(
        opened.entries() == projected,
        "Macros changed. Search again before running this macro."
    );
    let Some(entry) = named_entry(query, row, opened.entries()) else {
        anyhow::bail!("This saved macro is no longer uniquely available.");
    };
    let plan = Plan::prepare(entry, missing_enabled, folder_store, saved_files)?;
    verify_legacy_macro_document(&opened)?;
    Ok((opened, plan))
}

impl RootWindow {
    fn legacy_effect_source_current(&self, step: &Step) -> bool {
        match step {
            Step::Folder(_) => self.legacy_macro_provider_enabled("folders"),
            Step::SavedFile(saved) | Step::AppDirectory(saved) => saved.projection_current(),
            Step::MissingScanComplete => false,
        }
    }

    fn legacy_macro_provider_enabled(&self, provider: &str) -> bool {
        !self
            .plugin_membership_pending
            .is_some_and(|plugin| plugin.id() == provider)
            && self
                .enabled_plugins
                .as_ref()
                .is_none_or(|enabled| enabled.contains(provider))
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                provider,
            )
    }

    pub(in crate::gpui_frontend) fn legacy_macro_row_is_current(
        &self,
        query: &str,
        row: &Action,
    ) -> bool {
        self.legacy_macro_provider_enabled(PROVIDER)
            && (current_provider(
                query,
                row,
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            ) || named_entry(
                query,
                row,
                &self.search_catalog.providers.legacy_macro_projection(),
            )
            .is_some())
    }

    fn legacy_effect_authority(
        &mut self,
        epoch: u64,
        focus: Option<&FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<EffectAuthority> {
        let native = self.native_window?;
        if !window.is_window_active()
            || current_foreground_identity() != Some(native.identity)
            || !self.external_owner_is_current(focus, window, cx)
        {
            return None;
        }
        let focus = focus?;
        let guard = external_launch::OmniGuard {
            catalog: Arc::new(AtomicBool::new(true)),
            lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            visibility: self.root_visibility.clone(),
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            native,
            admission: self.restart_admission.clone(),
        };
        let sequence = Sequence::new(guard.effect_gate.clone(), guard.lease.clone());
        let blurred = sequence.clone();
        let blur = cx.on_blur(focus, window, move |_, _, _| blurred.revoke());
        let inactive = sequence.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive.revoke(); }
        });
        let changed = sequence.clone();
        let query_change = cx.subscribe_in(
            &self.query,
            window,
            move |_: &mut RootWindow, _, event: &InputEvent, _, _| {
                if matches!(event, InputEvent::Change) {
                    changed.revoke();
                }
            },
        );
        self.legacy_macro_run.effect_lease = Some(EffectLease {
            sequence,
            _blur: Subscription::join(blur, activation),
            _query_change: query_change,
        });
        Some(EffectAuthority {
            guard,
            epoch_signal: self.search_command_epoch_signal.clone(),
            epoch,
            settings_path: self.settings_path.clone(),
        })
    }

    pub(in crate::gpui_frontend) fn start_named_legacy_macro(
        &mut self,
        query: String,
        row: Action,
        generation: u64,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let projected = self.search_catalog.providers.legacy_macro_projection();
        if !self.legacy_macro_provider_enabled(PROVIDER)
            || named_entry(&query, &row, &projected).is_none()
            || window.has_active_dialog(cx)
        {
            return;
        }
        if self.legacy_macro_run.active.is_some() {
            self.launcher_search_error = Some("A macro is already running.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let host = window.window_handle().window_id();
        let token = Arc::new(());
        self.legacy_macro_run.active = Some(token.clone());
        self.legacy_macro_run.status = None;
        self.launcher_search_error = None;
        let path = self
            .app_data_root
            .path()
            .join(multi_launcher::plugins::macros::MACROS_FILE);
        let missing_enabled = self.legacy_macro_provider_enabled("missing");

        let focus = window.focused(cx);
        let effect_authority = self.legacy_effect_authority(epoch, focus.as_ref(), window, cx);
        let saved_files = effect_authority.as_ref().map(|_| external_launch::SavedFileCatalog {
            path: self.app_data_root.path().join(crate::gpui_frontend::add_action::ACTIONS_FILE),
            rows: self.search_catalog.canonical_saved.clone(),
            revision: self.search_catalog.canonical_revision,
            epoch: self.search_catalog.canonical_epoch.clone(),
        });
        let folder_store = effect_authority.as_ref().filter(|_| self.legacy_macro_provider_enabled("folders")).and_then(|_| {
            self.app_data_root
                .path()
                .join(multi_launcher::plugins::folders::FOLDERS_FILE)
                .into_os_string()
                .into_string()
                .ok()
        });

        cx.spawn_in(window, async move |root, cx| {
            let projected_for_worker = projected.clone();
            let input_query = query.clone();
            let input_row = row.clone();
            let preflight = effect_authority.clone();
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let (document, plan) = prepare_canonical(
                        &path,
                        &input_query,
                        &input_row,
                        &projected_for_worker,
                        missing_enabled,
                        folder_store.as_deref(),
                        saved_files.as_ref(),
                    )?;
                    if plan.effects().next().is_some() {
                        anyhow::ensure!(preflight.is_some_and(|authority| authority.guard.current()
                            && authority.saved_sources_are_current(&document, plan.requires_missing(), plan.requires_folders())),
                            "The saved macro or its permissions changed. The macro did not run.");
                    }
                    Ok::<_, anyhow::Error>((document, plan))
                })
                .await;
            let plan = root
                .update_in(cx, |root, window, cx| {
                    if !root.legacy_macro_run.owns(&token) {
                        return None;
                    }
                    let current = root.search_command_epoch == epoch
                        && root.launcher_results.generation == generation
                        && root.query.read(cx).value().as_str() == query
                        && Arc::ptr_eq(
                            &root.search_catalog.providers.legacy_macro_projection(),
                            &projected,
                        )
                        && root.legacy_macro_provider_enabled(PROVIDER)
                        && !root.restart_admission.is_fenced()
                        && window.window_handle().window_id() == host
                        && window.is_window_active()
                        && !window.has_active_dialog(cx);
                    if !current {
                        root.legacy_macro_run.retire();
                        return None;
                    }
                    match prepared {
                        Ok((document, plan)) if !plan.requires_missing() || root.legacy_macro_provider_enabled("missing") => {
                            if plan.effects().next().is_some()
                                && (plan.effects().any(|effect| !root.legacy_effect_source_current(effect))
                                || !root.external_owner_is_current(focus.as_ref(), window, cx)
                                || effect_authority.as_ref().is_none_or(|authority|
                                    !authority.guard.lease.load(Ordering::Acquire)
                                        || current_foreground_identity() != Some(authority.guard.native.identity)))
                            {
                                root.legacy_macro_run.retire();
                                root.launcher_search_error = Some("The saved target is no longer current. The macro did not run.".into());
                                cx.notify();
                                None
                            } else {
                                Some((document, plan))
                            }
                        },
                        result => {
                            root.legacy_macro_run.retire();
                            root.launcher_search_error = Some(result.err().map_or_else(
                                || {
                                    "The Missing provider is unavailable. The macro did not run."
                                        .to_owned()
                                },
                                |error| error.to_string(),
                            ));
                            cx.notify();
                            None
                        }
                    }
                })
                .ok()
                .flatten();
            drop(permit);
            if let Some((document, plan)) = plan {
                let document = Arc::new(document);
                let requires_missing = plan.requires_missing();
                let requires_folders = plan.requires_folders();
                let has_effects = plan.effects().next().is_some();
                let mut progress = Progress { completed: 0, total: plan.steps.len() };
                let mut failure = None;
                'steps: for (step, delay) in plan.steps {
                    let admitted = root.update_in(cx, |root, window, cx| {
                        if !root.legacy_macro_run.owns(&token)
                            || !root.legacy_macro_provider_enabled(PROVIDER)
                            || (requires_missing && !root.legacy_macro_provider_enabled("missing"))
                        {
                            return None;
                        }
                        let mut issued = None;
                        if !matches!(step, Step::MissingScanComplete) {
                            let mut authority = effect_authority.clone()?;
                            if root.search_command_epoch != epoch || !root.legacy_effect_source_current(&step)
                                || root.launcher_results.generation != generation
                                || root.query.read(cx).value().as_str() != query
                                || !Arc::ptr_eq(&root.search_catalog.providers.legacy_macro_projection(), &projected)
                                || (requires_folders && !root.legacy_macro_provider_enabled("folders"))
                                || window.window_handle().window_id() != host
                                || !window.is_window_active() || window.has_active_dialog(cx)
                                || !root.external_owner_is_current(focus.as_ref(), window, cx)
                                || !authority.guard.lease.load(Ordering::Acquire)
                                || current_foreground_identity() != Some(authority.guard.native.identity)
                            {
                                return None;
                            }
                            authority.guard.effect_gate = root.legacy_macro_run.effect_lease.as_ref()?.sequence.next_gate()?;
                            issued = Some(authority);
                        }
                        Some((root.restart_admission.admit()?, issued))
                    }).ok().flatten();
                    let Some((permit, issued)) = admitted else { break; };
                    if let Some(authority) = issued {
                        let kind = match &step {
                            Step::Folder(_) => "Folder",
                            Step::AppDirectory(_) => "App directory",
                            _ => "file",
                        };
                        let document = document.clone();
                        let result = cx.background_executor().spawn(async move {
                            let _permit = permit;
                            match step {
                                Step::Folder(folder) => folder.run(&authority.guard,
                                    || authority.saved_sources_are_current(&document, requires_missing, true),
                                    || authority.epoch_current()),
                                Step::SavedFile(saved) | Step::AppDirectory(saved) => saved.run(&authority.guard,
                                    || authority.saved_sources_are_current(&document, requires_missing, requires_folders),
                                    || authority.epoch_current()),
                                Step::MissingScanComplete => unreachable!(),
                            }
                        }).await;
                        if let Err(error) = result {
                            failure = Some(format!("Could not open the saved {kind}: {error}"));
                            break;
                        }
                    } else {
                        drop(permit);
                    }
                    let recorded = root.update(cx, |root, cx| {
                        if !root.legacy_macro_run.owns(&token) { return false; }
                        root.legacy_macro_run.status = Some((epoch, query.clone(), progress.record_success()));
                        cx.notify();
                        true
                    }).unwrap_or(false);
                    if !recorded { break; }
                    if let Some(mut remaining) = delay {
                            // Check retirement even for long delays in hand-authored documents.
                            while !remaining.is_zero() {
                                let interval = remaining.min(Duration::from_secs(1));
                                cx.background_executor().timer(interval).await;
                                remaining -= interval;
                                if !root
                                    .update(cx, |root, _| {
                                        root.legacy_macro_run.owns(&token)
                                            && (!has_effects || effect_authority.as_ref().is_some_and(|authority|
                                                authority.epoch_current() && authority.guard.current()))
                                            && !root.restart_admission.is_fenced()
                                            && root.legacy_macro_provider_enabled(PROVIDER)
                                            && (!requires_missing || root.legacy_macro_provider_enabled("missing"))
                                    })
                                    .unwrap_or(false)
                                {
                                    break 'steps;
                                }
                            }
                    }
                }
                let _ = root.update(cx, |root, cx| {
                    if !root.legacy_macro_run.owns(&token) {
                        return;
                    }
                    root.legacy_macro_run.retire();
                    if let Some(error) = failure && root.search_command_epoch == epoch
                        && root.query.read(cx).value().as_str() == query
                    {
                        root.launcher_search_error = Some(error);
                    }
                    root.legacy_macro_run.status = Some((epoch, query.clone(), progress.terminal()));
                    cx.notify();
                });
            } else {
                let _ = root.update(cx, |root, _| {
                    if root.legacy_macro_run.owns(&token) {
                        root.legacy_macro_run.retire();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Action, MacroEntry, Plan, Step, named_entry, prepare_canonical, project_legacy_macro_search,
    };
    use multi_launcher::plugins::macros::MacroStep;
    use std::time::Duration;

    #[test]
    fn retiring_a_named_run_revokes_its_token_and_unclaimed_effect() {
        use super::{AtomicBool, Arc, EffectLease, NamedRun, Ordering, Subscription, external_launch};

        let token = Arc::new(());
        let gate = Arc::new(external_launch::EffectGate::default());
        let live = Arc::new(AtomicBool::new(true));
        let mut run = NamedRun {
            active: Some(token.clone()),
            effect_lease: Some(EffectLease {
                sequence: super::Sequence::new(gate.clone(), live.clone()),
                _blur: Subscription::new(|| {}), _query_change: Subscription::new(|| {}),
            }),
            status: Some((1, "macro list".into(), "Macro running".into())),
        };
        assert!(run.owns(&token));
        run.retire();
        assert!(!run.owns(&token));
        assert!(!live.load(Ordering::Acquire));
        assert!(!gate.claim(|| true));
        assert!(run.status.is_none());
        run.active = Some(Arc::new(()));
        assert!(!run.owns(&token));
    }

    #[test]
    fn saved_sequence_claims_each_launch_once_and_never_rearms_after_blur() {
        use super::{Arc, AtomicBool, Ordering, Sequence};
        for after_claim in [false, true] {
            let live = Arc::new(AtomicBool::new(true));
            let sequence = Sequence::new(Default::default(), live.clone());
            let blur = sequence.clone();
            let first = sequence.next_gate().unwrap();
            assert!(first.claim(|| true));
            assert!(!first.claim(|| true));
            let second = sequence.next_gate().unwrap();
            assert!(!Arc::ptr_eq(&first, &second));
            if after_claim {
                assert!(second.claim(|| true));
            }
            blur.revoke();
            assert!(!live.load(Ordering::Acquire));
            assert!(!second.claim(|| true));
            assert!(sequence.next_gate().is_none());
        }
    }

    #[test]
    fn foreground_transfer_counts_only_the_successful_saved_launch() {
        use super::{Arc, AtomicBool, Progress, Sequence};
        let sequence = Sequence::new(Default::default(), Arc::new(AtomicBool::new(true)));
        let mut progress = Progress { completed: 0, total: 3 };
        let mut launches = 0;
        for _ in 0..progress.total {
            let Some(gate) = sequence.next_gate() else { break; };
            assert!(gate.claim(|| true));
            launches += 1;
            // The association takes foreground before its success returns.
            sequence.revoke();
            let _ = progress.record_success();
        }
        assert_eq!(launches, 1);
        assert_eq!(progress.terminal().as_str(), "Macro interrupted · 1/3 steps");
    }

    #[test]
    fn legacy_macro_status_uses_the_total_for_step_count() {
        assert_eq!(super::step_count(1), "1 step");
        assert_eq!(super::step_count(2), "2 steps");
    }

    fn entry(label: &str, commands: &[&str]) -> MacroEntry {
        MacroEntry {
            label: label.into(),
            desc: "Synthetic description".into(),
            auto_delay_ms: None,
            steps: commands
                .iter()
                .enumerate()
                .map(|(index, command)| MacroStep {
                    label: format!("Step {index}"),
                    command: (*command).into(),
                    args: None,
                    delay_ms: 125,
                })
                .collect(),
        }
    }

    #[test]
    fn legacy_macro_named_rows_preserve_stock_projection_and_refuse_ambiguous_or_reserved() {
        let first = entry("First", &[]);
        let rows = [first.clone(), entry("Witness", &[])];
        let projected = project_legacy_macro_search(&rows, "macro list");
        assert_eq!(
            projected
                .iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            ["First", "Witness"]
        );
        assert_eq!(
            project_legacy_macro_search(&rows, "macro Synth desc"),
            projected
        );
        let row = &projected[0];
        assert!(row.args.is_none());
        assert_eq!(named_entry("macro list", row, &rows), Some(&first));
        assert!(named_entry("macro Witness", row, &rows).is_none());
        assert!(named_entry("macro list", row, &[first, entry("FIRST", &[])]).is_none());
        let reserved = [entry("dialog", &[])];
        let row = project_legacy_macro_search(&reserved, "macro list").remove(0);
        assert!(named_entry("macro list", &row, &reserved).is_none());
        let fake = Action {
            args: Some("arg".into()),
            ..projected[1].clone()
        };
        assert!(named_entry("macro list", &fake, &rows).is_none());
    }

    #[test]
    fn legacy_macro_named_plan_rejects_changed_canonical_steps_even_if_row_matches() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("macros.json");
        let projected = vec![entry("One", &["missing:status:complete"])];
        let row = project_legacy_macro_search(&projected, "macro list").remove(0);
        let write = |records: &[MacroEntry]| {
            std::fs::write(&path, serde_json::to_vec(records).unwrap()).unwrap()
        };
        write(&projected);
        assert!(prepare_canonical(&path, "macro list", &row, &projected, true, None, None).is_ok());
        let mut changed = projected.clone();
        changed[0].steps[0].delay_ms += 1;
        write(&changed);
        assert_eq!(
            project_legacy_macro_search(&changed, "macro list"),
            [row.clone()]
        );
        assert!(prepare_canonical(&path, "macro list", &row, &projected, true, None, None).is_err());
    }

    #[test]
    fn saved_sequence_preflights_all_targets_and_preserves_mixed_order() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Report.txt");
        let folder = dir.path().join("Work");
        std::fs::write(&file, "fixture").unwrap();
        std::fs::create_dir(&folder).unwrap();
        let target = file.to_str().unwrap();
        let folder = folder.to_str().unwrap();
        let folders = dir.path().join("folders.json");
        std::fs::write(&folders, serde_json::json!([{ "label": "Work", "path": folder }]).to_string()).unwrap();
        let row = Action { label: "Report".into(), desc: "Original".into(), action: target.into(), args: None };
        let catalog = super::external_launch::SavedFileCatalog {
            path: dir.path().join("actions.json"), rows: vec![row].into(),
            revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        std::fs::write(&catalog.path, serde_json::to_vec(&catalog.rows.as_ref()).unwrap()).unwrap();
        let mut program = entry("Sequence", &["missing:status:complete", target, folder, target]);
        program.steps[1].label = "Report".into();
        program.steps[2].label = "Work".into();
        program.steps[3].label = "Report".into();
        program.auto_delay_ms = Some(9);
        let prepare = |entry: &MacroEntry| Plan::prepare(entry, true, folders.to_str(), Some(&catalog));
        let plan = prepare(&program).unwrap();
        assert!(plan.requires_folders() && plan.requires_missing());
        assert_eq!(plan.effects().count(), 3);
        assert!(matches!(plan.steps.as_slice(), [
            (Step::MissingScanComplete, Some(_)), (Step::SavedFile(_), Some(_)),
            (Step::Folder(_), Some(_)), (Step::SavedFile(_), None)
        ]));
        assert!(plan.steps[..3].iter().all(|(_, delay)| *delay == Some(Duration::from_millis(9))));
        for index in [1, 2, 3] {
            let mut changed = program.clone();
            changed.steps[index].args = Some("--unexpected".into());
            assert!(prepare(&changed).is_err());
        }
        let mut invalid = program.clone();
        invalid.steps[3].label = "Renamed".into();
        assert!(prepare(&invalid).is_err());
        invalid.steps[3].command = "shell:unsupported".into();
        assert!(prepare(&invalid).is_err());
        catalog.epoch.store(2, super::Ordering::Release);
        assert!(prepare(&program).is_err());
        assert!(matches!(&plan.steps[3].0, Step::SavedFile(saved) if !saved.projection_current()));
    }

    #[test]
    fn legacy_macro_named_document_preflights_exact_final_literal_and_sources() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Report.txt");
        std::fs::write(&file, "test").unwrap();
        let target = file.to_str().unwrap();
        let row = Action { label: "Report".into(), desc: "Original".into(), action: target.into(), args: None };
        let mut catalog = super::external_launch::SavedFileCatalog {
            path: dir.path().join("actions.json"), rows: vec![row.clone()].into(),
            revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        std::fs::write(&catalog.path, serde_json::to_vec(&catalog.rows.as_ref()).unwrap()).unwrap();
        let mut only = entry("Report", &[target]);
        only.steps[0].label = row.label.clone();
        let plan = Plan::prepare(&only, false, None, Some(&catalog)).unwrap();
        assert!(matches!(plan.steps.as_slice(), [(Step::SavedFile(_), None)]));
        let mut delayed = entry("Report", &["missing:status:complete", target]);
        delayed.steps[1].label = row.label.clone();
        let plan = Plan::prepare(&delayed, true, None, Some(&catalog)).unwrap();
        assert!(matches!(plan.steps.as_slice(), [(Step::MissingScanComplete, Some(delay)), (Step::SavedFile(_), None)] if *delay == Duration::from_millis(125)));
        assert!(Plan::prepare(&delayed, false, None, Some(&catalog)).is_err());
        let macros = dir.path().join("macros.json");
        let settings = dir.path().join("settings.json");
        std::fs::write(&macros, serde_json::to_vec(&[delayed.clone()]).unwrap()).unwrap();
        let opened = super::open_legacy_macro_document(&macros).unwrap();
        let current = |missing, folders| super::saved_sources_current(settings.to_str().unwrap(), &opened, missing, folders);
        std::fs::write(&settings, r#"{"enabled_plugins":["macros","missing"]}"#).unwrap();
        assert!(current(true, false));
        assert!(!current(true, true));
        std::fs::write(&settings, r#"{"enabled_plugins":["macros"]}"#).unwrap();
        assert!(!current(true, false));
        assert!(current(false, false));
        std::fs::write(&macros, "[]").unwrap();
        assert!(!current(false, false));
        delayed.steps.swap(0, 1);
        assert!(Plan::prepare(&delayed, true, None, Some(&catalog)).is_err());
        for command in [format!("query:{target}"), format!(" {target}"), format!("{target} ")] {
            let mut invalid = only.clone();
            invalid.steps[0].command = command;
            assert!(Plan::prepare(&invalid, true, None, Some(&catalog)).is_err());
        }
        for args in ["", " ", "--arg"] {
            let mut invalid = only.clone();
            invalid.steps[0].args = Some(args.into());
            assert!(Plan::prepare(&invalid, true, None, Some(&catalog)).is_err());
        }
        for rows in [
            vec![Action { label: "Other".into(), ..row.clone() }],
            vec![Action { args: Some("".into()), ..row.clone() }],
            vec![row.clone(), Action { desc: "Other".into(), ..row.clone() }],
        ] {
            std::fs::write(&catalog.path, serde_json::to_vec(&rows).unwrap()).unwrap();
            catalog.rows = rows.into();
            assert!(Plan::prepare(&only, false, None, Some(&catalog)).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn legacy_macro_named_application_requires_exact_literal_and_inert_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Saved Tool.EXE");
        let literal = file.to_str().unwrap();
        let mut row = Action {
            label: "Tool".into(), desc: "Saved app".into(), action: literal.into(),
            args: Some(r#"  --title "quoted text"  "#.into()),
        };
        let mut catalog = super::external_launch::SavedFileCatalog {
            path: dir.path().join("actions.json"), rows: vec![row.clone()].into(),
            revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        let write = |catalog: &super::external_launch::SavedFileCatalog| {
            std::fs::write(&catalog.path, serde_json::to_vec(catalog.rows.as_ref()).unwrap()).unwrap();
        };
        write(&catalog);
        std::fs::write(&file, "inert fixture").unwrap();
        let mut program = entry("Macro", &["missing:status:complete", literal]);
        program.steps[1].label = row.label.clone();
        program.steps[1].args = row.args.clone();
        let prepare = |program: &MacroEntry| Plan::prepare(program, true, None, Some(&catalog));
        assert!(matches!(prepare(&program).unwrap().steps.as_slice(),
            [(Step::MissingScanComplete, Some(_)), (Step::SavedFile(_), None)]));
        for args in [None, Some("".into()), Some("  ".into()), Some("--title other".into())] {
            let mut changed = program.clone();
            changed.steps[1].args = args;
            assert!(prepare(&changed).is_err());
        }
        for command in [format!("query:{literal}"), format!(" {literal}"), format!("{literal} ")] {
            let mut changed = program.clone();
            changed.steps[1].command = command;
            assert!(prepare(&changed).is_err());
        }
        let mut changed = program.clone();
        changed.steps[1].label = "Other".into();
        assert!(prepare(&changed).is_err());
        let mut changed = program.clone();
        changed.steps.swap(0, 1);
        assert!(prepare(&changed).is_err());
        for command in ["missing:status:complete ", "query:missing:status:complete", "shell:invalid"] {
            let mut changed = program.clone();
            changed.steps[0].command = command.into();
            assert!(prepare(&changed).is_err());
        }
        catalog.rows = vec![row.clone(), Action { desc: "Duplicate".into(), ..row.clone() }].into();
        write(&catalog);
        assert!(Plan::prepare(&program, true, None, Some(&catalog)).is_err());
        row.args = None;
        catalog.rows = vec![row].into();
        write(&catalog);
        program.steps.remove(0);
        program.steps[0].args = None;
        assert!(Plan::prepare(&program, false, None, Some(&catalog)).is_ok());
        let mut repeated = program.clone();
        repeated.steps.push(program.steps[0].clone());
        assert!(Plan::prepare(&repeated, false, None, Some(&catalog)).is_err());
        std::fs::rename(&file, dir.path().join("old.exe")).unwrap();
        std::fs::create_dir(&file).unwrap();
        let folders = dir.path().join("folders.json");
        std::fs::write(&folders, serde_json::json!([{ "label": "Tool", "path": literal }]).to_string()).unwrap();
        assert!(Plan::prepare(&program, false, None, Some(&catalog)).is_err());
        assert!(matches!(Plan::prepare(&program, false, folders.to_str(), Some(&catalog)).unwrap().effects().next(), Some(Step::Folder(_))));
    }

    #[cfg(windows)]
    #[test]
    fn legacy_macro_named_app_directory_is_exact_final_and_independent_of_folders() {
        use super::external_launch::SavedFileCatalog;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Local Reports");
        let literal = path.to_str().unwrap();
        let row = Action { label: "Reports".into(), action: literal.into(), desc: "App".into(), args: None };
        let mut catalog = SavedFileCatalog {
            path: dir.path().join("actions.json"), rows: vec![row.clone()].into(),
            revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        let write = |catalog: &SavedFileCatalog| {
            std::fs::write(&catalog.path, serde_json::to_vec(catalog.rows.as_ref()).unwrap()).unwrap();
        };
        let mut program = entry("Macro", &["missing:status:complete", literal]);
        program.steps[1].label = row.label.clone();
        let prepare = |entry: &MacroEntry, catalog: &SavedFileCatalog| Plan::prepare(entry, true, None, Some(catalog));
        write(&catalog);
        assert!(prepare(&program, &catalog).is_err());
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(prepare(&program, &catalog).unwrap().steps.as_slice(),
            [(Step::MissingScanComplete, Some(_)), (Step::AppDirectory(_), None)]));
        let mut only = program.clone();
        only.steps.remove(0);
        assert!(matches!(Plan::prepare(&only, false, None, Some(&catalog)).unwrap().effects().next(), Some(Step::AppDirectory(_))));
        let mut repeated = only.clone();
        repeated.steps.push(only.steps[0].clone());
        assert!(matches!(prepare(&repeated, &catalog).unwrap().steps.as_slice(),
            [(Step::AppDirectory(_), Some(_)), (Step::AppDirectory(_), None)]));
        let mut changed = program.clone();
        changed.steps[1].label = "Other".into();
        assert!(prepare(&changed, &catalog).is_err());
        for args in ["", "  ", "--test"] {
            let mut changed = program.clone();
            changed.steps[1].args = Some(args.into());
            assert!(prepare(&changed, &catalog).is_err());
        }
        for command in [format!("query:{literal}"), format!(" {literal}"), format!("{literal} ")] {
            let mut changed = program.clone();
            changed.steps[1].command = command;
            assert!(prepare(&changed, &catalog).is_err());
        }
        let mut changed = program.clone();
        changed.steps.swap(0, 1);
        assert!(prepare(&changed, &catalog).is_err());
        let mut changed = program.clone();
        changed.steps[0].command.push(' ');
        assert!(prepare(&changed, &catalog).is_err());
        let store = dir.path().join("folders.json");
        std::fs::write(&store, serde_json::json!([{ "label": "Reports", "path": literal }]).to_string()).unwrap();
        assert!(Plan::prepare(&program, true, store.to_str(), Some(&catalog)).is_err());
        std::fs::remove_file(&catalog.path).unwrap();
        assert!(prepare(&program, &catalog).is_err());
        catalog.rows = vec![row.clone(), Action { desc: "Duplicate".into(), ..row }].into();
        write(&catalog);
        assert!(prepare(&program, &catalog).is_err());
    }

    #[test]
    fn legacy_macro_named_folder_with_document_suffix_keeps_its_exact_owner() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Reports.pdf");
        std::fs::create_dir(&target).unwrap();
        let literal = target.to_str().unwrap();
        let folders = dir.path().join("folders.json");
        std::fs::write(&folders, serde_json::json!([{ "label": "Reports", "path": literal }]).to_string()).unwrap();
        let catalog = super::external_launch::SavedFileCatalog {
            path: dir.path().join("actions.json"),
            rows: vec![Action { label: "Reports".into(), action: literal.into(), desc: "Saved".into(), args: None }].into(),
            revision: 1, epoch: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1)),
        };
        std::fs::write(&catalog.path, serde_json::to_vec(catalog.rows.as_ref()).unwrap()).unwrap();
        let mut program = entry("Macro", &[literal]);
        program.steps[0].label = "Reports".into();
        let prepare = || Plan::prepare(&program, false, folders.to_str(), Some(&catalog));
        assert!(matches!(prepare().unwrap().effects().next(), Some(Step::Folder(_))));
        assert!(Plan::prepare(&program, false, None, Some(&catalog)).is_err());
        std::fs::rename(&target, dir.path().join("old")).unwrap();
        std::fs::write(&target, "document").unwrap();
        std::fs::write(&catalog.path, "[]").unwrap();
        assert!(prepare().is_err());
    }

    #[test]
    fn legacy_macro_accepts_exact_final_saved_folder_with_or_without_inert_prefix() {
        let directory = tempfile::tempdir().unwrap();
        let store = directory.path().join("folders.json");
        let destination = directory.path().join("Owned Test");
        std::fs::create_dir(&destination).unwrap();
        let target = destination.to_str().unwrap();
        let write = |label: &str| {
            std::fs::write(
                &store,
                serde_json::json!([{ "label": label, "path": target }]).to_string(),
            )
            .unwrap();
        };
        write("Owned Folder");
        let mut program = entry("Macro", &["missing:status:complete", target]);
        program.steps[1].label = "Owned Folder".into();
        program.steps[0].delay_ms = 30;
        let store = store.to_str();
        let prepared = Plan::prepare(&program, true, store, None).unwrap();
        assert!(
            matches!(prepared.steps.as_slice(), [(Step::MissingScanComplete, Some(delay)), (Step::Folder(_), None)] if *delay == Duration::from_millis(30))
        );
        assert!(prepared.requires_missing());
        assert!(Plan::prepare(&program, false, store, None).is_err());
        let mut folder_only = entry("Folder only", &[target]);
        folder_only.steps[0].label = "Owned Folder".into();
        let folder_only = Plan::prepare(&folder_only, false, store, None).unwrap();
        assert!(!folder_only.requires_missing());
        assert!(matches!(
            folder_only.steps.as_slice(),
            [(Step::Folder(_), None)]
        ));
        assert!(Plan::prepare(&program, true, None, None).is_err());
        program.steps[1].args = Some(String::new());
        assert!(Plan::prepare(&program, true, store, None).is_err());
        program.steps[1].args = None;
        program.steps.swap(0, 1);
        assert!(Plan::prepare(&program, true, store, None).is_err());
        program.steps.swap(0, 1);
        write("Renamed Folder");
        assert!(Plan::prepare(&program, true, store, None).is_err());
    }

    #[test]
    fn legacy_macro_named_preflight_checks_every_step_then_dispatches_in_saved_order() {
        let status = "missing:status:complete";
        let mut record = entry("Inert", &[status, status]);
        record.steps[0].args = Some("  ".into());
        let plan = Plan::prepare(&record, true, None, None).unwrap();
        assert!(
            matches!(plan.steps.as_slice(), [(Step::MissingScanComplete, Some(delay)), (Step::MissingScanComplete, None)] if *delay == Duration::from_millis(125))
        );
        record.auto_delay_ms = Some(3);
        let plan = Plan::prepare(&record, true, None, None).unwrap();
        assert_eq!(plan.steps[0].1, Some(Duration::from_millis(3)));
        assert!(Plan::prepare(&record, false, None, None).is_err());
        record.steps[1].command = "shell:unavailable".into();
        assert!(Plan::prepare(&record, true, None, None).is_err());
    }
}
