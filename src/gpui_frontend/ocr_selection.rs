//! Visible-launcher OCR admission and native effects. The shared controller
//! owns all transitions, including cancellation racing a rectangle terminal.
use super::*;
use multi_launcher::{
    gui::mkmacro_dialog::visual_capture_workflow::GeneralOcrOperation,
    hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners},
    launcher_parking::LauncherParkingTransaction,
    mkmacro::{OcrBackend, ScreenCaptureBackend, ScreenRect},
    ocr::{OcrGeneration, SelectionEffect, SelectionOutcome},
    plugins::ocr::OcrPlugin,
};
use std::time::{Duration, Instant};

pub(super) const WAIT: &str =
    "Finish or cancel OCR with Escape, or close OCR Results before continuing.";

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    search_providers::search_routed(
        [&OcrPlugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        capabilities,
    )
    .iter()
    .any(|(provider, row)| provider == "ocr" && row == action)
}

#[derive(Clone)]
struct Source {
    query: String,
    // A click need not change the keyboard selection. Capture both receipts.
    activated_index: usize,
    activated_action: Action,
    revoked: bool,
    selected: Option<usize>,
    revision: u64,
}

impl Source {
    fn row_current(
        &self,
        rows: &[LauncherSearchResult],
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        !self.revoked
            && enabled.is_none_or(|plugins| plugins.contains("ocr"))
            && multi_launcher::settings::provider_search_capability_enabled(capabilities, "ocr")
            && rows.get(self.activated_index).is_some_and(|row| {
                matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "ocr")
                    && row.action == self.activated_action
            })
    }

    fn observe_publication(
        &mut self,
        rows: &[LauncherSearchResult],
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) {
        // Publication can run twice before the next render. A later matching
        // row must never revive an admission lost between those two calls.
        self.revoked = !self.row_current(rows, enabled, capabilities);
    }

    fn retained_index(
        &self,
        query: &str,
        selected: Option<usize>,
        visibility: &RootVisibility,
        old: &[LauncherSearchResult],
        new: &[LauncherSearchResult],
    ) -> Option<usize> {
        let index = self.selected?;
        (self.matches(query, selected, visibility) && old.get(index)? == new.get(index)?)
            .then_some(index)
    }

    fn matches(&self, query: &str, selected: Option<usize>, visibility: &RootVisibility) -> bool {
        !self.revoked
            && self.query == query
            && self.selected == selected
            && visibility.is_current(self.revision, true)
    }
}

pub(super) struct Session {
    generation: OcrGeneration,
    root: NativeWindow,
    source: Source,
    desktop: Arc<dyn ScreenCaptureBackend>,
    recognizer: Arc<dyn OcrBackend>,
    bounds: Option<ScreenRect>,
    parking: Option<LauncherParkingTransaction<OcrGeneration>>,
    parked_foreground: Option<ForegroundIdentity>,
    operation: Option<GeneralOcrOperation>,
    superseded: bool,
    retirement: OcrRetirement,
    restore_error: Option<String>,
    wake: Arc<HashWakeSignal>,
    _permit: EffectPermit,
}

struct OcrRetirement {
    history_pending: bool,
    recapture_pending: bool,
}

impl OcrRetirement {
    fn new(history_pending: bool) -> Self {
        Self { history_pending, recapture_pending: false }
    }

    fn ready(&self, controller_active: bool, job_running: bool) -> bool {
        !controller_active && !job_running && !self.history_pending
    }

    fn cancel(&mut self) {
        self.recapture_pending = false;
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(operation) = &self.operation {
            operation.cancel();
        }
        // Normal completion consumes parking explicitly. Forced teardown must
        // never let the transaction's fallback restore a retiring launcher.
        if let Some(parking) = &mut self.parking {
            parking.commit_hidden();
        }
        self.wake.close();
    }
}

enum Next {
    Native(Duration),
    Worker,
}

fn competing_owner(owners: u32, owns_selector: bool) -> bool {
    let allowed = if owns_selector {
        ExclusiveOwner::VisualSelection as u32
    } else {
        0
    };
    owners & !allowed != 0
}

impl Session {
    fn park(&mut self) -> Result<(), String> {
        let desktop = self.desktop.virtual_desktop().map_err(|e| e.to_string())?;
        desktop.validate_capture().map_err(|e| e.to_string())?;
        if current_foreground_identity() != Some(self.root.identity)
            || !native_window_is_visible(self.root)?
        {
            return Err("The launcher lost foreground before OCR selection.".into());
        }
        self.bounds = Some(desktop);
        self.parking = Some(LauncherParkingTransaction::begin(
            self.generation,
            self.root.identity.hwnd,
            desktop,
        )?);
        set_native_window_visible(self.root, false)?;
        self.parked_foreground = current_foreground_identity();
        Ok(())
    }

    fn verify_parking(&self) -> Result<bool, String> {
        let parking = self
            .parking
            .as_ref()
            .ok_or("OCR lost launcher parking ownership")?;
        Ok(!native_window_is_visible(self.root)? && parking.verify()?)
    }

    fn restore(&mut self, visibility: &RootVisibility) -> Result<(), String> {
        let Some(parking) = &mut self.parking else {
            return Ok(());
        };
        if !native_window_is_valid(self.root) {
            parking.commit_hidden();
            self.superseded = true;
            return Ok(());
        }
        if !visibility.is_current(self.source.revision, true) {
            self.superseded = true;
            return parking.restore_if_still_parked();
        }
        parking.restore()?;
        if visibility.is_current(self.source.revision, true) {
            set_native_window_visible(self.root, true)?;
        }
        self.superseded |= !visibility.is_current(self.source.revision, true);
        Ok(())
    }
}

impl RootWindow {
    /// Retire the previous result before admitting a fresh selection. The old
    /// worker and History write retain ownership until their acknowledgements.
    pub(super) fn recapture_ocr(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.live_ocr_source(cx) {
            return;
        }
        let Some(session) = self.ocr_session.as_ref() else { return };
        let source = session.source.clone();
        self.cancel_ocr_selection(cx);
        if let Some(session) = self.ocr_session.as_mut() {
            session.retirement.recapture_pending = true;
        } else {
            self.start_ocr_recapture(source, window, cx);
        }
    }

    fn start_ocr_recapture(&mut self, source: Source, window: &mut Window, cx: &mut Context<Self>) {
        if self.ocr_session.is_some()
            || self.launcher_results.query != source.query
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "ocr")
            || !source.matches(self.query.read(cx).value().as_str(),
                self.launcher_results.selected, &self.root_visibility)
            || !source.row_current(&self.launcher_results.actions,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return };
        if let Err(error) = self.begin_ocr_selection(source.activated_index,
            &source.activated_action, permit, false, window, cx)
        {
            self.launcher_search_error = Some(error);
            cx.notify();
        }
    }

    /// Search already resolved the exact generation and index. Re-check the
    /// installed provider and typed command before taking any effect permit.
    pub(super) fn activate_ocr_row(
        &mut self,
        index: usize,
        action: Action,
        query: String,
        source: ActivationSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !current_provider(
            &query,
            &action,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        ) {
            return;
        }
        let Ok(invocation) = parse_command(action, None, source) else {
            return;
        };
        if !matches!(
            invocation.command,
            Command::Ocr(multi_launcher::commands::OcrCommand::Start)
        ) {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let generation = match self.begin_ocr_selection(
            index,
            &invocation.original_action,
            permit,
            true,
            window,
            cx,
        ) {
            Ok(Some(generation)) => generation,
            Ok(None) => return,
            Err(error) => {
                self.launcher_search_error = Some(error);
                cx.notify();
                return;
            }
        };
        // Stock OCR keeps query, results, selection and visibility. In
        // particular, recording an admission must not republish Search.
        self.launcher_search_error = None;
        let entry = multi_launcher::history::HistoryEntry {
            query_lc: String::new(),
            query,
            action: invocation.original_action,
            source: Some(invocation.source.label().to_owned()),
            timestamp: 0,
        };
        let limit = self.screenshot_history_limit;
        let save = cx.background_executor().spawn(async move {
            multi_launcher::history::append_history(entry, limit).map_err(|error| error.to_string())
        });
        cx.spawn_in(window, async move |root, cx| {
            let result = save.await;
            let _ = root.update_in(cx, |root, window, cx| {
                let Some(session) = root
                    .ocr_session
                    .as_mut()
                    .filter(|s| s.generation == generation)
                else {
                    return;
                };
                session.retirement.history_pending = false;
                if let Err(error) = result
                    && root.live_ocr_source(cx)
                {
                    root.launcher_search_error = Some(format!(
                        "OCR started, but History could not be saved: {error}"
                    ));
                    cx.notify();
                }
                if let Some(source) = root.release_finished_ocr(cx) {
                    root.start_ocr_recapture(source, window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn retained_ocr_selection(
        &mut self,
        query: &str,
        actions: &[LauncherSearchResult],
    ) -> Option<usize> {
        let session = self.ocr_session.as_mut()?;
        let source = &mut session.source;
        source.observe_publication(
            actions,
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
        );
        if session.superseded {
            return None;
        }
        let retained = source.retained_index(
            query,
            self.launcher_results.selected,
            &self.root_visibility,
            &self.launcher_results.actions,
            actions,
        );
        if retained != source.selected
            || !source.matches(query, self.launcher_results.selected, &self.root_visibility)
            || self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "ocr")
        {
            source.revoked = true;
            return None;
        }
        retained
    }

    pub(super) fn cancel_ocr_for_close(&mut self, cx: &mut Context<Self>) {
        self.restart_status = Some(WAIT.into());
        self.cancel_ocr_selection(cx);
        cx.notify();
    }

    fn check_ocr_admission(&self, cx: &App) -> Result<(), String> {
        self.recording.admit_capture()?;
        if self.coordinate_commands.is_busy()
            || self.color_pick.is_busy()
            || self.screenshot_countdown.is_busy()
            || self.image_crop_screenshot.is_some()
            || self.mkmacro_position_picker_active(cx)
            || competing_owner(exclusive_owners(), false)
            || self
                .mkmacro_region_overlay
                .get()
                .is_some_and(|owner| owner.has_pending_selector())
        {
            return Err("Finish the current screen capture or macro operation before OCR.".into());
        }
        Ok(())
    }

    /// A duplicate preserves its owner and returns None for the stock
    /// command's History skip policy. Only an admitted request retains a permit.
    fn begin_ocr_selection(
        &mut self,
        index: usize,
        action: &Action,
        permit: EffectPermit,
        history_pending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<OcrGeneration>, String> {
        if self.ocr_session.is_some() {
            return Ok(None);
        }
        self.check_ocr_admission(cx)?;
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let root = self
            .native_window
            .filter(|native| {
                self.root_window
                    .is_some_and(|root| root.window_id() == window.window_handle().window_id())
                    && self.root_visibility.is_current(revision, true)
                    && self.floating_workspace_host_is_current()
                    && current_foreground_identity() == Some(native.identity)
                    && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && !window.has_active_prompt()
                    && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    && !self.restart_admission.is_fenced()
            })
            .ok_or("Activate the launcher and finish the current dialog before OCR.")?;
        #[cfg(windows)]
        let (desktop, recognizer) = (
            Arc::new(multi_launcher::mkmacro::WindowsScreenCaptureBackend::system()),
            Arc::new(multi_launcher::mkmacro::WindowsOcrBackend::new()),
        );
        #[cfg(not(windows))]
        let (desktop, recognizer) = {
            let backends = multi_launcher::mkmacro::Backends::unsupported();
            (backends.screenshot_capture, backends.ocr)
        };
        let Some(generation) = self.ocr_results.controller.request(Instant::now())? else {
            return Ok(None);
        };
        let wake = Arc::new(HashWakeSignal::default());
        self.ocr_session = Some(Session {
            generation,
            source: Source {
                query: self.query.read(cx).value().to_string(),
                activated_index: index,
                activated_action: action.clone(),
                revoked: false,
                selected: self.launcher_results.selected,
                revision,
            },
            root,
            desktop,
            recognizer,
            parking: None,
            bounds: None,
            parked_foreground: None,
            operation: None,
            superseded: false,
            retirement: OcrRetirement::new(history_pending),
            restore_error: None,
            wake: wake.clone(),
            _permit: permit,
        });
        cx.spawn_in(window, async move |root, cx| {
            loop {
                let next = root
                    .update_in(cx, |root, window, cx| {
                        root.poll_ocr_selection(generation, window, cx)
                    })
                    .ok()
                    .flatten();
                match next {
                    Some(Next::Native(delay)) => cx.background_executor().timer(delay).await,
                    Some(Next::Worker) => {
                        if !wake.wait().await {
                            break;
                        }
                    }
                    None => break,
                }
            }
        })
        .detach();
        Ok(Some(generation))
    }

    pub(super) fn live_ocr_source(&self, cx: &App) -> bool {
        self.ocr_session
            .as_ref()
            .is_some_and(|session| !session.superseded && self.ocr_source_current(session, cx))
    }

    fn ocr_source_current(&self, session: &Session, cx: &App) -> bool {
        self.native_window == Some(session.root)
            && native_window_is_valid(session.root)
            && !self.restart_admission.is_fenced()
            && self.launcher_results.query == session.source.query
            && !self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "ocr")
            && session.source.row_current(
                &self.launcher_results.actions,
                self.enabled_plugins.as_ref(),
                self.enabled_capabilities.as_ref(),
            )
            && session.source.matches(
                self.query.read(cx).value().as_str(),
                self.launcher_results.selected,
                &self.root_visibility,
            )
    }

    /// Revoke the old source before publishing the new query.
    pub(super) fn revoke_ocr_changed_query(&mut self, query: &str, cx: &mut Context<Self>) {
        if self.ocr_session.as_ref().is_some_and(|session| session.source.query != query) {
            self.cancel_ocr_selection(cx);
        }
    }

    /// Called on query, selection and visibility changes, including while a
    /// completed editor is idle and no polling task remains.
    pub(super) fn reconcile_ocr_source(&mut self, cx: &mut Context<Self>) {
        if self
            .ocr_session
            .as_ref()
            .is_some_and(|session| (!session.superseded || session.retirement.recapture_pending)
                && !self.ocr_source_current(session, cx))
        {
            self.cancel_ocr_selection(cx);
        }
    }

    pub(super) fn cancel_ocr_selection(&mut self, cx: &mut Context<Self>) {
        let Some(session) = &mut self.ocr_session else {
            return;
        };
        session.superseded = true;
        session.retirement.cancel();
        if let Some(id) = self.ocr_results.cancel()
            && let Some(operation) = session.operation.as_ref().filter(|op| op.id() == id)
        {
            operation.cancel();
        }
        session.wake.notify();
        self.retire_ocr_pane(cx);
        self.release_finished_ocr(cx);
    }

    fn release_finished_ocr(&mut self, cx: &mut Context<Self>) -> Option<Source> {
        if self.ocr_session.as_ref().is_some_and(|session| {
            session.retirement.ready(self.ocr_results.controller.is_active(), self.ocr_results.has_job())
        })
        {
            let source = self.ocr_session.take().and_then(|session| {
                session.retirement.recapture_pending.then(|| session.source.clone())
            });
            self.retire_ocr_pane(cx);
            if self.restart_status.as_deref() == Some(WAIT) {
                self.restart_status = None;
            }
            cx.notify();
            return source;
        }
        None
    }

    fn poll_ocr_selection(
        &mut self,
        generation: OcrGeneration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Next> {
        let session = self
            .ocr_session
            .as_ref()
            .filter(|s| s.generation == generation)?;
        let owns_selector = session.operation.is_some();
        if !session.superseded
            && (!self.ocr_source_current(session, cx)
                || self
                    .root_window
                    .is_none_or(|root| root.window_id() != window.window_handle().window_id())
                || competing_owner(exclusive_owners(), owns_selector)
                || (owns_selector && !session.verify_parking().unwrap_or(false)))
        {
            self.cancel_ocr_selection(cx);
        }
        let session = self.ocr_session.as_mut()?;
        let controller = &mut self.ocr_results.controller;
        if let Some((id, expected)) = controller.operation()
            && id == generation
            && let Some(operation) = session.operation.as_ref().filter(|op| op.id() == expected)
            && let Some(terminal) = operation.poll()
        {
            session.operation = None;
            controller.terminal(generation, expected, terminal);
        }
        match controller.poll(Instant::now(), true) {
            Some(SelectionEffect::Park(id)) if id == generation => {
                let result = session.park();
                controller.parking_applied(id, result);
            }
            Some(SelectionEffect::Verify(id)) if id == generation => {
                if controller.parking_verified(id, session.verify_parking()) {
                    let bounds = session.bounds;
                    let operation = self.check_ocr_admission(cx).and_then(|()| {
                        self.mkmacro_region_overlay
                            .get_or_init(Default::default)
                            .begin_ocr_selection(bounds.ok_or("Missing OCR desktop bounds")?)
                    });
                    let session = self.ocr_session.as_mut()?;
                    let result = operation.map(|op| {
                        let operation_id = op.id();
                        session.operation = Some(op);
                        operation_id
                    });
                    self.ocr_results.controller.selector_started(id, result);
                }
            }
            _ => {}
        }
        self.reconcile_ocr_source(cx);
        let session = self.ocr_session.as_ref()?;
        if self.ocr_results.controller.confirmed().is_some() {
            let wake = session.wake.clone();
            self.ocr_results.start_capture(
                generation,
                self.activity_center.clone(),
                session.desktop.clone(),
                session.recognizer.clone(),
                Arc::new(move || wake.notify()),
            );
        }
        let was_running = self.ocr_results.has_job();
        self.ocr_results.drain_job(generation);
        let finished = was_running && !self.ocr_results.has_job();
        let restoring = self.ocr_results.controller.restore_outcome().is_some();
        if restoring && !self.restore_ocr_launcher(window, cx) {
            return Some(Next::Native(Duration::from_millis(250)));
        }
        self.reconcile_ocr_source(cx);
        if (restoring || finished)
            && self.ocr_results.controller.presented_generation() == Some(generation)
        {
            self.present_ocr_results(generation, window, cx);
        }
        if let Some(source) = self.release_finished_ocr(cx) {
            self.start_ocr_recapture(source, window, cx);
            return None;
        }
        self.ocr_session.as_ref()?;
        if self.ocr_results.has_job() {
            Some(Next::Worker)
        } else if !self.ocr_results.controller.is_active()
            || self.ocr_results.controller.presented_generation().is_some()
        {
            None
        } else {
            // Read the existing native terminal queue. Interactive selection
            // has no deadline, only pending parking does.
            Some(Next::Native(Duration::from_millis(25)))
        }
    }

    fn restore_ocr_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.ocr_session.as_mut() else {
            return false;
        };
        if let Err(error) = session.restore(&self.root_visibility) {
            let message = format!("Could not restore launcher after OCR: {error}");
            if session.restore_error.as_ref() != Some(&message) {
                self.launcher_search_error = Some(message.clone());
                session.restore_error = Some(message);
                cx.notify();
            }
            return false;
        }
        if session.restore_error.is_some() && session.restore_error == self.launcher_search_error {
            self.launcher_search_error = None;
        }
        let was_parked = session.parking.take().is_some();
        if session.superseded {
            self.ocr_results.cancel();
        } else {
            if let Some(SelectionOutcome::Failed(error)) =
                self.ocr_results.controller.restore_outcome()
            {
                self.launcher_search_error = Some(error.clone());
            }
            let foreground = current_foreground_identity();
            if was_parked
                && self
                    .root_visibility
                    .is_current(session.source.revision, true)
                && (foreground == Some(session.root.identity)
                    || (foreground == session.parked_foreground
                        && activate_native_window(session.root).is_ok()))
                && self
                    .root_visibility
                    .is_current(session.source.revision, true)
            {
                self.query.focus_handle(cx).focus(window, cx);
            }
        }
        self.ocr_results.controller.restored();
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ExclusiveOwner, HashMap, HashSet, LauncherResultOrigin, LauncherSearchResult, OcrPlugin,
        OcrRetirement, Ordering, RootVisibility, Source, competing_owner, current_provider,
    };
    use multi_launcher::plugin::Plugin;

    #[test]
    fn recapture_waits_for_owned_work_and_cancellation_retires_the_request() {
        let mut original = OcrRetirement::new(true);
        original.recapture_pending = true;
        assert!(!original.ready(false, false));
        original.history_pending = false;
        assert!(!original.ready(true, false));
        assert!(!original.ready(false, true));
        assert!(original.ready(false, false));
        assert!(original.recapture_pending);
        original.cancel();
        assert!(!original.recapture_pending);

        let replacement = OcrRetirement::new(false);
        assert!(!replacement.recapture_pending);
        assert!(replacement.ready(false, false));
        assert!(!replacement.ready(false, true));
    }

    fn source(selected: Option<usize>) -> Source {
        Source {
            query: "ocr".into(),
            activated_index: 0,
            activated_action: OcrPlugin.commands().remove(0),
            revoked: false,
            selected,
            revision: 0,
        }
    }

    #[test]
    fn ocr_mouse_activation_with_no_selection_retires_on_replacement_or_revocation() {
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        let mut clicked = source(None);
        let rows = [LauncherSearchResult {
            action: clicked.activated_action.clone(),
            origin: LauncherResultOrigin::Provider("ocr".into()),
            display_label: None,
            hide_description: false,
        }];
        clicked.observe_publication(&rows, None, None);
        assert!(clicked.matches("ocr", None, &visibility));
        assert!(!clicked.matches("ocr", Some(0), &visibility));
        assert!(!clicked.row_current(&[], None, None));
        assert!(!clicked.row_current(&rows, Some(&HashSet::new()), None));
        let denied = HashMap::from([("ocr".to_owned(), Vec::new())]);
        assert!(!clicked.row_current(&rows, None, Some(&denied)));

        let mut replaced = rows.clone();
        replaced[0].origin = LauncherResultOrigin::Saved;
        assert!(!clicked.row_current(&replaced, None, None));
        replaced[0] = rows[0].clone();
        replaced[0].action.label.push('!');
        assert!(!clicked.row_current(&[replaced[0].clone(), rows[0].clone()], None, None));
        clicked.observe_publication(&replaced, None, None);
        clicked.observe_publication(&rows, None, None);
        assert!(!clicked.matches("ocr", None, &visibility));
        assert!(!clicked.row_current(&rows, None, None));
    }

    #[test]
    fn ocr_keep_preserves_only_an_unchanged_selection_during_republication() {
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        let source = source(Some(0));
        let rows = [LauncherSearchResult {
            action: OcrPlugin.commands().remove(0),
            origin: LauncherResultOrigin::Provider("ocr".into()),
            display_label: None,
            hide_description: false,
        }];
        let retained = |query: &str, selected, new: &[LauncherSearchResult]| {
            source.retained_index(query, selected, &visibility, &rows, new)
        };
        assert_eq!(retained("ocr", Some(0), &rows), Some(0));
        assert_eq!(retained("ocr", None, &rows), None);
        assert_eq!(retained("ocr", Some(0), &[]), None);
        let mut changed = rows.clone();
        changed[0].origin = LauncherResultOrigin::Saved;
        assert_eq!(retained("ocr", Some(0), &changed), None);
        assert_eq!(retained("new", Some(0), &rows), None);
    }

    #[test]
    fn pending_recapture_source_cannot_revive_after_publication_changes() {
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        let mut pending = source(Some(0));
        let rows = [LauncherSearchResult {
            action: pending.activated_action.clone(),
            origin: LauncherResultOrigin::Provider("ocr".into()),
            display_label: None,
            hide_description: false,
        }];
        assert!(pending.matches("ocr", Some(0), &visibility));
        pending.observe_publication(&[], None, None);
        pending.observe_publication(&rows, None, None);
        assert!(!pending.matches("ocr", Some(0), &visibility));
        assert!(!pending.row_current(&rows, None, None));
    }

    #[test]
    fn ocr_source_rejects_reselected_rows_and_newer_show_or_hide_intent() {
        let visibility = RootVisibility::new();
        visibility.active.store(true, Ordering::Release);
        let source = source(Some(0));
        assert!(source.matches("ocr", Some(0), &visibility));
        assert!(!source.matches("ocr", Some(1), &visibility));
        assert!(!source.matches("OCR", Some(0), &visibility));
        visibility.set_visible(false);
        assert!(!source.matches("ocr", Some(0), &visibility));
        visibility.set_visible(true);
        assert!(!source.matches("ocr", Some(0), &visibility));
    }

    #[test]
    fn ocr_provider_requires_the_live_exact_enabled_search_row() {
        let row = OcrPlugin.commands().remove(0);
        let enabled = HashSet::from(["ocr".to_string()]);
        assert!(current_provider(" OCR ", &row, Some(&enabled), None));
        assert!(!current_provider("ocr start", &row, Some(&enabled), None));
        assert!(!current_provider("ocr", &row, Some(&HashSet::new()), None));
        let denied = HashMap::from([("ocr".to_owned(), Vec::new())]);
        assert!(!current_provider(
            "ocr",
            &row,
            Some(&enabled),
            Some(&denied)
        ));
        let mut stale = row;
        stale.action.push(' ');
        assert!(!current_provider("ocr", &stale, Some(&enabled), None));
    }

    #[test]
    fn ocr_only_accepts_its_own_visual_lease_while_waiting_for_terminal() {
        let visual = ExclusiveOwner::VisualSelection as u32;
        assert!(competing_owner(visual, false));
        assert!(!competing_owner(visual, true));
        assert!(!competing_owner(0, true));
        for owner in [
            ExclusiveOwner::ScreenDraw,
            ExclusiveOwner::CoordinatePick,
            ExclusiveOwner::MacroPlayback,
            ExclusiveOwner::MacroRecorder,
        ] {
            assert!(competing_owner(visual | owner as u32, true));
        }
    }
}
