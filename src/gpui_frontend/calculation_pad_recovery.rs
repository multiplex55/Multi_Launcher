//! Retained Calculation Pad scratch recovery and its scoped preference.
use super::*;
use multi_launcher::calculation_pad::{
    DocumentId, DocumentIncarnation, PadRecoverySnapshot, PadRecoveryStore,
    PadRecoveryWriteFailure, PadRecoveryWriter, PendingTransition, TransitionDecision,
};
use multi_launcher::platform::app_data::AppDataRoot;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Identity {
    incarnation: DocumentIncarnation,
    document: DocumentId,
    revision: u64,
    options: DocumentOptions,
}

impl Identity {
    fn of(session: &CalculationPadSession) -> Option<Self> {
        Some(Self {
            incarnation: session.document_incarnation()?,
            document: session.current_id()?,
            revision: session.revision()?,
            options: session.document_options()?,
        })
    }

    fn snapshot(self, session: &CalculationPadSession) -> Option<PadRecoverySnapshot> {
        Some(PadRecoverySnapshot {
            document_id: self.document,
            revision: self.revision,
            source: session.source()?.to_owned(),
            options: self.options,
        })
    }

    fn owns_error(self, failure: &PadRecoveryWriteFailure) -> bool {
        (self.document, self.revision, self.options)
            == (failure.document_id, failure.revision, failure.options)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LoanPolicy {
    Ordinary,
    SaveScratchThenClose,
    ClearBeforeDiscard,
}

fn loan_policy(
    enabled: bool,
    has_source: bool,
    saved: bool,
    metadata_dirty: bool,
    pending: Option<PendingTransition>,
    command: &DocumentCommand,
) -> LoanPolicy {
    if !enabled {
        return LoanPolicy::Ordinary;
    }
    match command {
        DocumentCommand::Close if has_source && !saved && !metadata_dirty && pending.is_none() => {
            LoanPolicy::SaveScratchThenClose
        }
        DocumentCommand::Resolve(TransitionDecision::Discard) if pending.is_some() => {
            LoanPolicy::ClearBeforeDiscard
        }
        _ => LoanPolicy::Ordinary,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Operation {
    generation: u64,
    document: Option<Identity>,
}

#[derive(Clone)]
pub(super) struct Writer {
    handle: Arc<Mutex<PadRecoveryWriter>>,
    path: PathBuf,
}

impl Writer {
    fn lock(&self) -> anyhow::Result<std::sync::MutexGuard<'_, PadRecoveryWriter>> {
        self.handle
            .lock()
            .map_err(|_| anyhow::anyhow!("Calculation Pad recovery writer lock failed"))
    }

    pub(super) fn load(&self) -> anyhow::Result<Option<PadRecoverySnapshot>> {
        self.lock()?.load()
    }

    pub(super) fn save(&self, snapshot: PadRecoverySnapshot) -> anyhow::Result<()> {
        self.lock()?.save_now(snapshot)
    }

    pub(super) fn clear(&self) -> anyhow::Result<()> {
        self.lock()?.clear_now()
    }

    fn store_preference(&self, enabled: bool, snapshot: Option<PadRecoverySnapshot>) -> anyhow::Result<()> {
        if enabled {
            snapshot.map_or(Ok(()), |snapshot| self.save(snapshot))
        } else {
            self.clear()
        }
    }

    fn session_error(
        &self,
        operation: &'static str,
        error: anyhow::Error,
    ) -> calculation_pad::SessionError {
        calculation_pad::SessionError::Store(calculation_pad::PadStoreError::Io {
            operation,
            path: self.path.clone(),
            source: std::io::Error::other(error),
        })
    }
}

pub(in crate::gpui_frontend) struct Drain {
    writer: Writer,
    snapshot: Option<PadRecoverySnapshot>,
    identity: Option<Identity>,
}

impl Drain {
    /// The root fences new Pad operations before running this off the UI thread.
    /// A restart can still fail later, so only final quit retires the writer.
    pub(in crate::gpui_frontend) fn finish(self, stop: bool) -> Result<(), String> {
        let mut writer = self.writer.lock().map_err(|error| error.to_string())?;
        let mut failures = writer.take_async_errors();
        let mut errors = Vec::new();
        let latest_saved = if let Some(snapshot) = self.snapshot {
            match writer.save_now(snapshot) {
                Ok(()) => true,
                Err(error) => {
                    errors.push(error.to_string());
                    false
                }
            }
        } else {
            false
        };
        let barrier = if stop {
            writer.shutdown()
        } else {
            writer.flush()
        };
        match barrier {
            Ok(mut pending) => failures.append(&mut pending),
            Err(error) => errors.push(error.to_string()),
        }
        if !latest_saved && let Some(identity) = self.identity {
            errors.extend(
                failures
                    .into_iter()
                    .filter(|failure| identity.owns_error(failure))
                    .map(|failure| failure.message),
            );
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(format!(
                "Calculation Pad recovery failed: {}",
                errors.join("; ")
            ))
        }
    }
}

pub(super) struct DocumentRecovery {
    writer: Writer,
    policy: LoanPolicy,
    before: Option<Identity>,
    final_snapshot: Option<PadRecoverySnapshot>,
    discard_snapshot: Option<PadRecoverySnapshot>,
    saved: Option<Identity>,
    cleared: bool,
}

impl DocumentRecovery {
    pub(super) fn before(
        &mut self,
        session: &mut CalculationPadSession,
        current: impl Fn() -> bool,
    ) -> Result<bool, calculation_pad::SessionError> {
        if !current() {
            return Err(calculation_pad::SessionError::Store(
                calculation_pad::PadStoreError::Revoked,
            ));
        }
        match self.policy {
            LoanPolicy::Ordinary => return Ok(false),
            LoanPolicy::ClearBeforeDiscard => {
                self.writer
                    .clear()
                    .map_err(|error| self.writer.session_error("clear recovery", error))?;
                self.cleared = true;
            }
            LoanPolicy::SaveScratchThenClose => {
                let snapshot = self
                    .final_snapshot
                    .take()
                    .ok_or(calculation_pad::SessionError::NoActiveDocument)?;
                self.writer
                    .save(snapshot)
                    .map_err(|error| self.writer.session_error("save recovery", error))?;
                self.saved = self.before;
            }
        }
        if !current() {
            self.rollback_discard()?;
            return Err(calculation_pad::SessionError::Store(
                calculation_pad::PadStoreError::Revoked,
            ));
        }
        if self.policy == LoanPolicy::SaveScratchThenClose {
            session.close_recovered_scratch()?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn rollback_discard(&mut self) -> Result<(), calculation_pad::SessionError> {
        if self.cleared
            && let Some(snapshot) = self.discard_snapshot.take()
        {
            self.writer.save(snapshot).map_err(|error| {
                self.writer
                    .session_error("restore recovery after canceled discard", error)
            })?;
            self.cleared = false;
            self.saved = self.before;
        }
        Ok(())
    }

    pub(super) fn after(&mut self, session: &CalculationPadSession) -> anyhow::Result<()> {
        let after = Identity::of(session);
        if after == self.before || self.policy == LoanPolicy::SaveScratchThenClose {
            return Ok(());
        }
        if let Some((identity, snapshot)) = after.and_then(|identity| {
            identity
                .snapshot(session)
                .map(|snapshot| (identity, snapshot))
        }) {
            self.writer.save(snapshot)?;
            self.saved = Some(identity);
        } else if let Some(snapshot) = self.final_snapshot.take() {
            self.writer.save(snapshot)?;
            self.saved = self.before;
        }
        Ok(())
    }
}

pub(super) struct Owner {
    writer: Writer,
    baseline: Option<bool>,
    reading: bool,
    preference_pending: Option<bool>,
    restoring: bool,
    restore_attempted: bool,
    generation: u64,
    last_scheduled: Option<Identity>,
    auto_retried: Option<Identity>,
    final_flush: Option<Operation>,
    flushed: Option<Operation>,
    status: Option<String>,
}

impl Owner {
    pub(super) fn new(data: &AppDataRoot) -> Self {
        let store = PadRecoveryStore::new(data);
        let path = store.path().to_owned();
        Self {
            writer: Writer {
                handle: Arc::new(Mutex::new(PadRecoveryWriter::new(store))),
                path,
            },
            baseline: None,
            reading: false,
            preference_pending: None,
            restoring: false,
            restore_attempted: false,
            generation: 0,
            last_scheduled: None,
            auto_retried: None,
            final_flush: None,
            flushed: None,
            status: None,
        }
    }

    pub(super) fn enabled(&self) -> bool {
        self.baseline == Some(true)
    }

    pub(super) fn busy(&self) -> bool {
        self.reading
            || self.preference_pending.is_some()
            || self.restoring
            || self.final_flush.is_some()
    }

    pub(super) fn writer(&self) -> Writer {
        self.writer.clone()
    }

    pub(super) fn drain(&self, open_session: Option<&CalculationPadSession>) -> Drain {
        let current = self
            .enabled()
            .then(|| open_session.and_then(Identity::of))
            .flatten();
        Drain {
            writer: self.writer(),
            snapshot: current
                .zip(open_session)
                .and_then(|(identity, session)| identity.snapshot(session)),
            identity: if self.enabled() {
                current.or(self.last_scheduled)
            } else {
                None
            },
        }
    }

    pub(super) fn document_loan(
        &self,
        session: &CalculationPadSession,
        command: &DocumentCommand,
    ) -> Option<DocumentRecovery> {
        if !self.enabled() || matches!(command, DocumentCommand::List) {
            return None;
        }
        let before = Identity::of(session);
        let pending = session.pending_transition();
        let policy = loan_policy(
            true,
            before.is_some(),
            session.is_saved(),
            session.is_view_dirty(),
            pending,
            command,
        );
        let keep_before = matches!(command, DocumentCommand::Close)
            || pending == Some(PendingTransition::Close)
                && matches!(
                    command,
                    DocumentCommand::SaveAs(_) | DocumentCommand::Resolve(TransitionDecision::Save)
                );
        Some(DocumentRecovery {
            writer: self.writer(),
            policy,
            final_snapshot: if keep_before {
                before.and_then(|identity| identity.snapshot(session))
            } else {
                None
            },
            discard_snapshot: if policy == LoanPolicy::ClearBeforeDiscard {
                before.and_then(|identity| identity.snapshot(session))
            } else {
                None
            },
            before,
            saved: None,
            cleared: false,
        })
    }

    pub(super) fn settle_document_loan(&mut self, work: DocumentRecovery, error: Option<String>) {
        if let Some(identity) = work.saved {
            self.last_scheduled = Some(identity);
            self.status = None;
        } else if work.cleared {
            self.last_scheduled = None;
        }
        if let Some(error) = error {
            self.set_error(error);
        }
    }

    fn operation(&self, session: Option<&CalculationPadSession>) -> Operation {
        Operation {
            generation: self.generation,
            document: session.and_then(Identity::of),
        }
    }

    fn owns(&self, operation: Operation, session: Option<&CalculationPadSession>) -> bool {
        self.operation(session) == operation
    }

    fn reserve_preference(&mut self, desired: bool) -> Result<u64, &'static str> {
        let busy = "Wait for Calculation Pad recovery to finish, then try again.";
        if self.busy() {
            return Err(busy);
        }
        if self.writer.handle.try_lock().map_err(|_| busy)?.cancel_pending_snapshot() {
            // A refused save must schedule the latest accepted source again.
            self.last_scheduled = None;
        }
        self.preference_pending = Some(desired);
        self.generation = self.generation.wrapping_add(1);
        Ok(self.generation)
    }

    fn pending(&self, generation: u64, desired: bool) -> bool {
        self.generation == generation && self.preference_pending == Some(desired)
    }

    fn invalidate_preference(&mut self) {
        self.baseline = None;
        self.last_scheduled = None;
        self.auto_retried = None;
        self.restore_attempted = false;
        self.flushed = None;
    }

    fn begin_preference_storage(
        &mut self,
        generation: u64,
        desired: bool,
        session: Option<&CalculationPadSession>,
    ) -> Option<(Operation, Option<PadRecoverySnapshot>)> {
        if !self.pending(generation, desired) {
            return None;
        }
        self.status = None;
        self.accept_preference(desired);
        let operation = self.operation(session);
        let snapshot = if desired {
            operation
                .document
                .zip(session)
                .and_then(|(identity, session)| identity.snapshot(session))
        } else {
            None
        };
        Some((operation, snapshot))
    }

    fn finish_preference_storage(&mut self, operation: Operation, desired: bool, result: &anyhow::Result<()>) {
        if !self.pending(operation.generation, desired) {
            return;
        }
        self.preference_pending = None;
        match result {
            Ok(()) if desired => self.last_scheduled = operation.document,
            Ok(()) => {}
            Err(error) => self.set_error(error),
        }
    }

    fn accept_preference(&mut self, enabled: bool) {
        if self.baseline != Some(enabled) {
            self.generation = self.generation.wrapping_add(1);
            self.last_scheduled = None;
            self.auto_retried = None;
            self.baseline = Some(enabled);
            if !enabled {
                self.restore_attempted = false;
            }
        }
    }

    pub(super) fn note_closed(&mut self) {
        self.restore_attempted = false;
    }

    fn set_error(&mut self, error: impl std::fmt::Display) {
        self.status = Some(format!("Calculation Pad recovery failed: {error}"));
    }

    fn collect_errors(&mut self, expected: Option<Identity>) {
        let Ok(mut writer) = self.writer.handle.try_lock() else {
            return;
        };
        let failures = writer.take_async_errors();
        drop(writer);
        if !self.enabled() {
            return;
        }
        let Some(identity) = expected.or(self.last_scheduled) else {
            return;
        };
        let messages: Vec<_> = failures
            .into_iter()
            .filter(|failure| identity.owns_error(failure))
            .map(|failure| failure.message)
            .collect();
        if !messages.is_empty() {
            if self.last_scheduled == Some(identity) && self.auto_retried != Some(identity) {
                // One retry for this exact live snapshot. A persistent I/O
                // failure must not start an endless debounce loop.
                self.auto_retried = Some(identity);
                self.last_scheduled = None;
            }
            self.set_error(messages.join("; "));
        }
    }

    pub(super) fn schedule(&mut self, session: &CalculationPadSession) -> bool {
        let identity = Identity::of(session);
        self.collect_errors(identity);
        if !self.enabled() || self.busy() || session.pending_transition().is_some() {
            return false;
        }
        let Some(identity) = identity else {
            return false;
        };
        if self.last_scheduled == Some(identity) {
            return false;
        }
        let Some(snapshot) = identity.snapshot(session) else {
            return false;
        };
        let result = {
            let Ok(mut writer) = self.writer.handle.try_lock() else {
                return false;
            };
            writer.schedule(snapshot)
        };
        match result {
            Ok(()) => {
                self.last_scheduled = Some(identity);
                true
            }
            Err(error) => {
                self.set_error(error);
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppDataRoot, CalculationPadSession, DocumentCommand, LoanPolicy, Owner, PadRecoveryStore,
        PendingTransition, TransitionDecision, loan_policy,
    };

    #[test]
    fn pad_remember_source_unverified_disable_fences_scheduling_and_final_flush_without_clearing() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut owner = Owner::new(&data);
        let mut session = CalculationPadSession::new(&data);
        owner.accept_preference(true);
        session.replace_source("kept = 9").unwrap();
        owner.drain(Some(&session)).finish(false).unwrap();
        let generation = owner.reserve_preference(false).unwrap();
        session.replace_source("live = 12").unwrap();
        assert!(!owner.schedule(&session));
        owner.invalidate_preference();
        assert!(owner.pending(generation, false));
        assert_eq!(owner.preference(), None);
        owner.preference_pending = None;
        assert!(!owner.schedule(&session));
        owner.drain(Some(&session)).finish(false).unwrap();
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "kept = 9");
        assert_eq!(session.source(), Some("live = 12"));
        owner.accept_preference(true);
        assert!(owner.schedule(&session));
        owner.drain(None).finish(false).unwrap();
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "live = 12");
    }

    #[test]
    fn pad_remember_source_refused_disable_resumes_latest_accepted_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut owner = Owner::new(&data);
        let mut session = CalculationPadSession::new(&data);
        owner.accept_preference(true);
        session.replace_source("old = 2").unwrap();
        assert!(owner.schedule(&session));
        owner.reserve_preference(false).unwrap();
        session.replace_source("latest = 5").unwrap();
        assert!(!owner.schedule(&session));
        owner.preference_pending = None;
        assert!(owner.enabled());
        assert!(owner.schedule(&session));
        owner.drain(None).finish(false).unwrap();
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "latest = 5");
    }

    #[test]
    fn pad_remember_source_unopened_disable_clears_only_recovery_and_reports_failure() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("named = 7").unwrap();
        session.save_as("Named").unwrap();
        let id = session.current_id().unwrap();
        session.replace_source("scratch = 11").unwrap();
        let mut owner = Owner::new(&data);
        owner.accept_preference(true);
        owner.drain(Some(&session)).finish(true).unwrap();
        drop(owner);
        let store = PadRecoveryStore::new(&data);
        assert!(store.path().is_file());
        super::clear_unopened_pad(&data).unwrap();
        assert!(!store.path().exists());
        assert_eq!(session.source(), Some("scratch = 11"));
        let mut reopened = CalculationPadSession::new(&data);
        reopened.request_open(id).unwrap();
        assert_eq!(reopened.source(), Some("named = 7"));
        std::fs::create_dir(store.path()).unwrap();
        assert!(super::clear_unopened_pad(&data).is_err());
        assert!(store.path().is_dir());
    }

    #[test]
    fn pad_remember_source_reservation_excludes_config_and_rejects_stale_storage() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut owner = Owner::new(&data);
        owner.accept_preference(true);
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("pending = 2").unwrap();
        assert!(owner.schedule(&session));
        let generation = owner.reserve_preference(false).unwrap();
        assert!(owner.busy());
        assert!(owner.reserve_preference(true).is_err());
        assert!(owner.begin_preference_storage(generation, true, Some(&session)).is_none());
        assert!(owner.enabled());
        let (operation, snapshot) = owner.begin_preference_storage(generation, false, None).unwrap();
        assert!(snapshot.is_none());
        assert!(!owner.enabled());
        let result = owner.writer().store_preference(false, snapshot);
        owner.finish_preference_storage(operation, false, &result);
        assert!(result.is_ok() && !owner.busy());
        owner.drain(None).finish(false).unwrap();
        assert!(owner.writer().load().unwrap().is_none());
        assert!(session.is_dirty());
        let next = owner.reserve_preference(true).unwrap();
        owner.finish_preference_storage(operation, false, &Err(anyhow::anyhow!("stale")));
        assert!(owner.pending(next, true));
        assert!(owner.status().is_none());
        let (operation, _) = owner.begin_preference_storage(next, true, Some(&session)).unwrap();
        owner.finish_preference_storage(operation, true, &Err(anyhow::anyhow!("save failed")));
        assert!(owner.enabled() && !owner.busy());
        assert!(owner.status().unwrap().contains("save failed"));
        assert_eq!(session.source(), Some("pending = 2"));
    }

    #[test]
    fn pad_remember_source_keeps_named_and_metadata_dirty_close_in_normal_flow() {
        assert_eq!(
            loan_policy(true, true, false, false, None, &DocumentCommand::Close),
            LoanPolicy::SaveScratchThenClose
        );
        for (enabled, has_source, saved, metadata_dirty, pending) in [
            (false, true, false, false, None),
            (true, false, false, false, None),
            (true, true, true, false, None),
            (true, true, false, true, None),
            (true, true, false, false, Some(PendingTransition::Close)),
        ] {
            assert_eq!(
                loan_policy(
                    enabled,
                    has_source,
                    saved,
                    metadata_dirty,
                    pending,
                    &DocumentCommand::Close
                ),
                LoanPolicy::Ordinary
            );
        }
    }

    #[test]
    fn pad_remember_source_clears_only_an_enabled_pending_discard() {
        let discard = DocumentCommand::Resolve(TransitionDecision::Discard);
        assert_eq!(
            loan_policy(
                true,
                true,
                false,
                false,
                Some(PendingTransition::New),
                &discard
            ),
            LoanPolicy::ClearBeforeDiscard
        );
        assert_eq!(
            loan_policy(true, true, false, false, None, &discard),
            LoanPolicy::Ordinary
        );
        assert_eq!(
            loan_policy(
                false,
                true,
                false,
                false,
                Some(PendingTransition::New),
                &discard
            ),
            LoanPolicy::Ordinary
        );
        assert_eq!(
            loan_policy(
                true,
                true,
                false,
                false,
                Some(PendingTransition::Close),
                &DocumentCommand::Resolve(TransitionDecision::Save),
            ),
            LoanPolicy::Ordinary
        );
    }

    #[test]
    fn pad_remember_source_enable_ack_captures_latest_accepted_source() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut owner = Owner::new(&data);
        let mut session = CalculationPadSession::new(&data);
        owner.accept_preference(false);
        session.replace_source("previous source").unwrap();
        owner.preference_pending = Some(true);
        let admitted = owner.operation(Some(&session));
        session.replace_source("latest accepted source").unwrap();

        let (written, snapshot) = owner
            .begin_preference_storage(admitted.generation, true, Some(&session))
            .unwrap();
        assert!(owner.enabled());
        assert_ne!(admitted.document, written.document);
        assert_eq!(snapshot.unwrap().source, "latest accepted source");
        assert!(
            owner
                .begin_preference_storage(admitted.generation, true, Some(&session))
                .is_none()
        );
    }

    #[test]
    fn pad_remember_source_restart_flushes_the_latest_snapshot_and_disable_clears_the_queue() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&data);
        let mut owner = Owner::new(&data);
        owner.accept_preference(true);
        session.replace_source("old draft").unwrap();
        assert!(owner.schedule(&session));
        let stale = owner.operation(Some(&session));

        session.replace_source("final λ\n42").unwrap();
        assert!(!owner.owns(stale, Some(&session)));
        owner.drain(Some(&session)).finish(false).unwrap();
        assert_eq!(
            owner.writer().load().unwrap().unwrap().source,
            "final λ\n42"
        );

        let stale = owner.operation(Some(&session));
        assert!(owner.schedule(&session));
        owner.accept_preference(false);
        assert!(!owner.owns(stale, Some(&session)));
        owner.writer().clear().unwrap();
        owner.drain(Some(&session)).finish(false).unwrap();
        assert!(owner.writer().load().unwrap().is_none());
        assert_eq!(session.source(), Some("final λ\n42"));
        owner.drain(Some(&session)).finish(true).unwrap();
    }

    #[test]
    fn pad_remember_source_failed_close_barrier_retains_the_open_draft() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let store = PadRecoveryStore::new(&data);
        std::fs::create_dir_all(store.path()).unwrap();

        let mut owner = Owner::new(&data);
        owner.accept_preference(true);
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("draft to retain").unwrap();
        let mut loan = owner
            .document_loan(&session, &DocumentCommand::Close)
            .unwrap();

        assert!(loan.before(&mut session, || true).is_err());
        assert_eq!(session.source(), Some("draft to retain"));
        assert_eq!(session.pending_transition(), None);
        assert!(session.is_dirty());
    }

    #[test]
    fn pad_remember_source_revoked_discard_restores_the_preclear_draft() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut owner = Owner::new(&data);
        owner.accept_preference(true);
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("live draft").unwrap();
        assert!(owner.schedule(&session));
        session.request_new().unwrap();

        let discard = DocumentCommand::Resolve(TransitionDecision::Discard);
        let mut loan = owner.document_loan(&session, &discard).unwrap();
        let checks = std::cell::Cell::new(0);
        let current = || {
            let before = checks.get();
            checks.set(before + 1);
            before == 0
        };
        assert!(loan.before(&mut session, current).is_err());
        assert_eq!(session.source(), Some("live draft"));
        assert_eq!(session.pending_transition(), Some(PendingTransition::New));
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "live draft");
        owner.drain(Some(&session)).finish(true).unwrap();
    }

    #[test]
    fn conflict_reload_preserves_recovery_until_discard_is_accepted() {
        let directory = tempfile::tempdir().unwrap();
        let data = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut owner = Owner::new(&data);
        owner.accept_preference(true);
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("1").unwrap();
        session.save_as("Original").unwrap();
        let id = session.current_id().unwrap();
        let mut writer = CalculationPadSession::new(&data);
        writer.request_open(id).unwrap();
        writer.replace_source("3").unwrap();
        writer.save().unwrap();
        session.replace_source("2").unwrap();
        assert!(session.save().is_err());
        owner.drain(Some(&session)).finish(false).unwrap();

        let mut reload = owner.document_loan(&session, &DocumentCommand::Open(id)).unwrap();
        assert!(!reload.before(&mut session, || true).unwrap());
        session.request_open(id).unwrap();
        reload.after(&session).unwrap();
        assert_eq!(session.pending_transition(), Some(PendingTransition::Open(id)));
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "2");

        let discard = DocumentCommand::Resolve(TransitionDecision::Discard);
        let mut revoked = owner.document_loan(&session, &discard).unwrap();
        let checks = std::cell::Cell::new(0);
        assert!(revoked.before(&mut session, || {
            let count = checks.get();
            checks.set(count + 1);
            count == 0
        }).is_err());
        assert_eq!(session.source(), Some("2"));
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "2");

        let mut accepted = owner.document_loan(&session, &discard).unwrap();
        assert!(!accepted.before(&mut session, || true).unwrap());
        session.resolve_pending(TransitionDecision::Discard).unwrap();
        accepted.after(&session).unwrap();
        assert_eq!(session.source(), Some("3"));
        assert_eq!(owner.writer().load().unwrap().unwrap().source, "3");
        owner.drain(Some(&session)).finish(true).unwrap();
    }
}

const PREFERENCE: multi_launcher::settings::SettingsBooleanPreference =
    multi_launcher::settings::SettingsBooleanPreference::CalculationPadRememberSource;

/// A checked Settings write outlives its shell. Keep the same Pad and writer
/// reserved from admission through the ordered snapshot or clear.
pub(in crate::gpui_frontend) struct SettingsPreference {
    root: Entity<RootWindow>,
    pad: Option<(Entity<CalculationPadView>, u64)>,
    desired: bool,
}

impl SettingsPreference {
    pub(in crate::gpui_frontend) fn reserve(
        root: &Entity<RootWindow>,
        desired: bool,
        cx: &mut App,
    ) -> Result<Self, &'static str> {
        let state = root.read(cx);
        let busy = "Wait for Calculation Pad to finish its current operation, then save again.";
        if state.calculation_pad_settings_pending || state.restart_admission.is_fenced() {
            return Err(busy);
        }
        let pad = if let Some(pad) = state.calculation_pad_view.clone() {
            let view = pad.read(cx);
            if view.has_issued_host_work() || view.transition_pending || view.gesture_open.is_some()
                || view.document_lease.is_some()
                || view.session.as_ref().is_some_and(|session| session.pending_transition().is_some())
                || (view.open && view.editor.read(cx).has_active_composition())
            {
                return Err(busy);
            }
            let generation = pad.update(cx, |view, cx| {
                let generation = view.recovery.reserve_preference(desired)?;
                cx.notify();
                Ok::<_, &'static str>(generation)
            })?;
            Some((pad, generation))
        } else {
            None
        };
        root.update(cx, |state, _| state.calculation_pad_settings_pending = true);
        Ok(Self { root: root.clone(), pad, desired })
    }

    fn release(self, cx: &mut App) {
        self.root.update(cx, |root, cx| {
            root.calculation_pad_settings_pending = false;
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
            cx.notify();
        });
    }

    pub(in crate::gpui_frontend) fn cancel(self, cx: &mut App) {
        if let Some((pad, generation)) = &self.pad {
            pad.update(cx, |view, cx| {
                if view.recovery.pending(*generation, self.desired) {
                    view.recovery.preference_pending = None;
                    view.settle_format_wait(cx);
                    cx.notify();
                }
            });
        }
        self.release(cx);
    }

    /// A replacement may already be on disk. Until a checked reread resolves
    /// authority, neither an old enabled baseline nor a requested clear is safe.
    pub(in crate::gpui_frontend) async fn unverified(self, cx: &mut AsyncApp) {
        if let Some((pad, generation)) = &self.pad {
            let current = pad.update(cx, |view, cx| {
                if !view.recovery.pending(*generation, self.desired) {
                    return false;
                }
                view.recovery.invalidate_preference();
                cx.notify();
                true
            });
            if current {
                let read = cx.update(|app| {
                    let root = self.root.read(app);
                    root.settings_save_workers.begin_boolean_preference_read(root.settings_path.clone(), PREFERENCE)
                });
                let checked = cx.background_executor().spawn(async move {
                    read.and_then(|receiver| receiver.recv().map_err(|error| error.to_string())?)
                }).await;
                pad.update(cx, |view, cx| {
                    if !view.recovery.pending(*generation, self.desired) { return; }
                    view.recovery.preference_pending = None;
                    match checked {
                        Ok(enabled) => view.recovery.accept_preference(enabled),
                        Err(error) => view.recovery.set_error(format!("{error}. Reopen the Pad to check the saved preference.")),
                    }
                    view.settle_format_wait(cx);
                    cx.notify();
                });
            }
        }
        cx.update(|cx| self.release(cx));
    }

    pub(in crate::gpui_frontend) async fn committed(self, cx: &mut AsyncApp) -> Result<(), String> {
        let desired = self.desired;
        let result = if let Some((pad, generation)) = &self.pad {
            let storage = pad.update(cx, |view, cx| {
                let session = view.open.then_some(view.session.as_ref()).flatten();
                let (operation, snapshot) = view.recovery.begin_preference_storage(*generation, desired, session)?;
                cx.notify();
                Some((view.recovery.writer(), operation, snapshot))
            });
            if let Some((writer, operation, snapshot)) = storage {
                let result = cx.background_executor()
                    .spawn(async move { writer.store_preference(desired, snapshot) }).await;
                pad.update(cx, |view, cx| {
                    view.recovery.finish_preference_storage(operation, desired, &result);
                    view.settle_format_wait(cx);
                    cx.notify();
                });
                result
            } else {
                Err(anyhow::anyhow!("Calculation Pad changed before recovery could be updated"))
            }
        } else if !desired {
            // No Pad has been constructed, so there is no retained writer.
            // New opens stay fenced until this clear has completed.
            let data = cx.update(|cx| self.root.read(cx).app_data_root.clone());
            cx.background_executor().spawn(async move { clear_unopened_pad(&data) }).await
        } else {
            Ok(())
        };
        cx.update(|cx| self.release(cx));
        result.map_err(|error| format!("Settings saved. Calculation Pad recovery failed: {error}"))
    }
}

fn clear_unopened_pad(data: &AppDataRoot) -> anyhow::Result<()> {
    PadRecoveryWriter::new(PadRecoveryStore::new(data)).clear_now()
}

impl Owner {
    pub(super) fn preference(&self) -> Option<bool> {
        self.baseline
    }

    pub(super) fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }
}

impl CalculationPadView {
    pub(super) fn begin_recovery_explicit_open(
        &mut self,
        restore_popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.recovery.busy() {
            return;
        }
        if self.recovery.restore_attempted || self.recovery.preference() == Some(false) {
            self.finish_recovery_open_presentation(restore_popout, window, cx);
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let read = if self.recovery.preference().is_none() {
            match root
                .settings_save_workers
                .begin_boolean_preference_read(root.settings_path.clone(), PREFERENCE)
            {
                Ok(receiver) => Some(receiver),
                Err(error) => {
                    self.recovery.set_error(error);
                    self.finish_recovery_open_presentation(restore_popout, window, cx);
                    return;
                }
            }
        } else {
            None
        };
        self.recovery.reading = read.is_some();
        self.recovery.restoring = true;
        self.recovery.restore_attempted = true;
        let operation = self.recovery.operation(self.session.as_ref());
        let snapshot_writer = self.recovery.writer();
        let captured_preference = self.recovery.preference();
        let mount = self.mount.clone();
        let host = self.host;
        let presentation_epoch = self.presentation_epoch;
        let work = cx.background_executor().spawn(async move {
            let enabled = match (read, captured_preference) {
                (Some(read), _) => read
                    .recv()
                    .map_err(|error| error.to_string())
                    .and_then(|result| result),
                (None, Some(enabled)) => Ok(enabled),
                (None, None) => Err("Remember last source has no checked preference.".into()),
            };
            let loaded = if enabled == Ok(true) {
                snapshot_writer.load().map_err(|error| error.to_string())
            } else {
                Ok(None)
            };
            (enabled, loaded)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let (enabled, loaded) = work.await;
            let checked_preference = enabled.as_ref().ok().copied();
            let Some(editor) = weak.upgrade() else {
                return;
            };
            let mut settled = false;
            let _ = update_kit_window_content(host, &editor, cx, |view, window, cx| {
                if !view.open
                    || !mount.is_current()
                    || !mount.matches(&view.mount)
                    || view.host.window_id() != host.window_id()
                    || view.presentation_epoch != presentation_epoch
                    || view.recovery.generation != operation.generation
                {
                    return;
                }
                settled = true;
                let source_current = view.recovery.owns(operation, view.session.as_ref())
                    && (view.gesture_open.is_none() || {
                        let modal = window.has_active_dialog(cx);
                        view.root.upgrade().is_some_and(|root| view.gesture_source_current(root.read(cx), window, cx, modal))
                    })
                    && !view.editor.read(cx).has_active_composition()
                    && view
                        .session
                        .as_ref()
                        .and_then(CalculationPadSession::source)
                        .is_some_and(|source| view.editor.read(cx).value().as_str() == source);
                view.recovery.reading = false;
                view.recovery.restoring = false;
                match enabled {
                    Ok(enabled) => {
                        view.recovery.accept_preference(enabled);
                        if enabled && source_current {
                            match loaded {
                                Ok(Some(snapshot)) => {
                                    if let Some(session) = view.session.as_mut() {
                                        match session.restore_recovered_document(
                                            snapshot.source,
                                            snapshot.options,
                                        ) {
                                            Ok(true) => view.set_editor_from_session(window, cx),
                                            Ok(false) => {}
                                            Err(error) => view.recovery.set_error(error),
                                        }
                                    }
                                }
                                Ok(None) => {}
                                Err(error) => view.recovery.set_error(error),
                            }
                            // Do not replace an older or malformed file merely
                            // because its untouched fallback editor rendered.
                            view.recovery.last_scheduled =
                                view.session.as_ref().and_then(Identity::of);
                        } else if enabled
                            && view.recovery.operation(view.session.as_ref()).document
                                == operation.document
                        {
                            view.recovery.last_scheduled = operation.document;
                        }
                    }
                    Err(error) => {
                        view.recovery.restore_attempted = false;
                        view.recovery.set_error(error);
                    }
                }
                view.finish_recovery_open_presentation(restore_popout, window, cx);
                cx.notify();
            });
            if !settled {
                editor.update(cx, |view, cx| {
                    if !view.recovery.restoring || view.recovery.generation != operation.generation
                    {
                        return;
                    }
                    view.recovery.reading = false;
                    view.recovery.restoring = false;
                    view.recovery.restore_attempted = false;
                    if let Some(enabled) = checked_preference {
                        view.recovery.accept_preference(enabled);
                        if enabled
                            && view.recovery.operation(view.session.as_ref()).document
                                == operation.document
                        {
                            view.recovery.last_scheduled = operation.document;
                        }
                    }
                    view.recovery.set_error(
                        "the Pad window changed before the saved source could be restored",
                    );
                    if !view.transition_pending
                        && view.gesture_open.as_ref().is_some_and(|open| open.mount.matches(&mount))
                    {
                        if mount.is_current() && mount.matches(&view.mount)
                            && view.host.window_id() == host.window_id()
                            && view.presentation_epoch == presentation_epoch
                        {
                            view.rollback_gesture_open(cx);
                        } else {
                            view.gesture_open = None;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn finish_recovery_open_presentation(
        &mut self,
        restore_popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.gesture_open.is_some() {
            let modal = window.has_active_dialog(cx);
            let current = self.root.upgrade().is_some_and(|root| self.gesture_source_current(root.read(cx), window, cx, modal));
            if !current {
                self.rollback_gesture_open(cx);
                return;
            }
        }
        if restore_popout && self.presentation == calculation_pad_host::Presentation::Attached {
            self.request_transition(calculation_pad_host::Presentation::Popout, window, cx);
            if self.gesture_open.is_some() && !self.transition_pending {
                self.rollback_gesture_open(cx);
            }
        } else {
            self.load_format_if_missing(cx);
            self.finish_gesture_attached(window, cx);
        }
    }

    pub(super) fn save_recovery_preference(
        &mut self,
        receipt: &ConfigMenuReceipt,
        desired: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use multi_launcher::settings::{SettingsBooleanSaveError, SettingsBooleanSaveRequest};
        if self.recovery.busy()
            || self.editor.read(cx).has_active_composition()
            || !self.config_menu_action_is_current(receipt, window, cx)
        {
            return;
        }
        let Some(baseline) = self.recovery.preference() else {
            return;
        };
        if baseline == desired {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let workers = root.settings_save_workers.clone();
        let generation = match self.recovery.reserve_preference(desired) {
            Ok(generation) => generation,
            Err(error) => {
                self.recovery.set_error(error);
                cx.notify();
                return;
            }
        };
        let request = SettingsBooleanSaveRequest::new(PREFERENCE, baseline, desired);
        let (receiver, token) =
            match workers.begin_boolean_preference_save(root.settings_path.clone(), request) {
                Ok(pending) => pending,
                Err(error) => {
                    self.recovery.preference_pending = None;
                    self.recovery.set_error(error);
                    cx.notify();
                    return;
                }
            };
        self.recovery.status = None;
        let root_owner = self.root.clone();
        let admitted_writer = self.recovery.writer();
        let watch_token = token.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                watch_token.request_cancel();
            }
        });
        let task = cx.background_executor().spawn(async move {
            receiver
                .recv()
                .map_err(|error| SettingsBooleanSaveError::Store(error.to_string()))
                .and_then(|result| result)
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let acknowledgement = task.await;
            drop(activation);
            workers.acknowledge_boolean_preference_save(token.id());
            let acknowledged_disable = !desired && acknowledgement.as_ref().is_ok_and(|ack| {
                ack.preference() == PREFERENCE && !ack.value()
            });
            let storage = weak.update(cx, |view, cx| {
                    if view.recovery.preference_pending != Some(desired)
                        || view.recovery.generation != generation
                    {
                        return None;
                    }
                    match acknowledgement {
                        Ok(ack) if ack.preference() == PREFERENCE && ack.value() == desired => {
                            let session = view.open.then_some(view.session.as_ref()).flatten();
                            let (operation, snapshot) = view
                                .recovery
                                .begin_preference_storage(generation, desired, session)?;
                            cx.notify();
                            return Some((view.recovery.writer(), operation, snapshot));
                        }
                        Ok(_) => {
                            view.recovery.invalidate_preference();
                            view.recovery
                                .set_error("the saved preference acknowledgement did not match");
                        }
                        Err(SettingsBooleanSaveError::Conflict { actual, .. }) => {
                            view.recovery.accept_preference(actual);
                            view.recovery
                                .set_error("Remember last source changed on disk");
                        }
                        Err(SettingsBooleanSaveError::Cancelled) => {}
                        Err(error) => {
                            view.recovery.invalidate_preference();
                            view.recovery
                                .set_error(format!("{error}; reopen to read the saved preference"));
                        }
                    }
                    view.recovery.preference_pending = None;
                    view.settle_format_wait(cx);
                    cx.notify();
                    None
            });
            let (writer, operation, snapshot) = match storage {
                Ok(Some(storage)) => storage,
                Err(_) if acknowledged_disable => {
                    // Settings committed even though the Pad was dropped.
                    // Its retained writer still owns the ordered clear.
                    if let Err(error) = cx.background_executor()
                        .spawn(async move { admitted_writer.clear() })
                        .await
                    {
                        tracing::warn!(%error, "Calculation Pad recovery clear failed after the Pad closed");
                    }
                    return;
                }
                _ => return,
            };
            let _ = root_owner.update(cx, |root, cx| {
                if let Some(actions) = &root.settings_actions {
                    actions.update(cx, |view, cx| view.adopt_pad_preference(desired, cx));
                }
            });
            let result = cx
                .background_executor()
                .spawn(async move { writer.store_preference(desired, snapshot) })
                .await;
            let _ = weak.update(cx, |view, cx| {
                view.recovery.finish_preference_storage(operation, desired, &result);
                view.settle_format_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn recovery_drain(&self) -> Drain {
        self.recovery
            .drain(self.open.then_some(self.session.as_ref()).flatten())
    }

    pub(in crate::gpui_frontend) fn recovery_shutdown_drain(&self) -> Drain {
        if self.recovery.flushed == Some(self.recovery.operation(self.session.as_ref())) {
            self.recovery.drain(None)
        } else {
            self.recovery_drain()
        }
    }

    pub(super) fn recovery_covers_dirty_scratch(&self, session: &CalculationPadSession) -> bool {
        self.recovery.enabled()
            && session.source().is_some()
            && !session.is_saved()
            && !session.is_view_dirty()
            && session.pending_transition().is_none()
    }

    pub(in crate::gpui_frontend) fn recovery_needs_exit_route(&self) -> bool {
        self.open && self.recovery.enabled()
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn begin_pad_recovery_exit_flush(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.calculation_pad_view.clone() else {
            return false;
        };
        let Some((operation, mount, work)) = view.update(cx, |view, cx| {
            if !view.recovery_needs_exit_route() || view.recovery.busy() {
                return None;
            }
            let operation = view.recovery.operation(view.session.as_ref());
            if operation.document.is_none() || view.recovery.flushed == Some(operation) {
                return None;
            }
            view.recovery.final_flush = Some(operation);
            cx.notify();
            Some((operation, view.mount.clone(), view.recovery_drain()))
        }) else {
            return view.read(cx).recovery.final_flush.is_some();
        };
        let work = cx
            .background_executor()
            .spawn(async move { work.finish(false) });
        cx.spawn(async move |root, cx| {
            let result = work.await;
            let _ = root.update(cx, |root, cx| {
                if !root
                    .calculation_pad_view
                    .as_ref()
                    .is_some_and(|active| active == &view)
                {
                    return;
                }
                let exit = view.update(cx, |view, cx| {
                    if view.recovery.final_flush != Some(operation) {
                        return false;
                    }
                    view.recovery.final_flush = None;
                    if !mount.matches(&view.mount)
                        || !mount.is_current()
                        || !view.recovery.owns(operation, view.session.as_ref())
                    {
                        cx.notify();
                        return false;
                    }
                    match &result {
                        Ok(()) => view.recovery.flushed = Some(operation),
                        Err(error) => view.recovery.status = Some(error.clone()),
                    }
                    cx.notify();
                    result.is_ok()
                });
                if exit {
                    root.request_quit(cx);
                } else {
                    root.restart_status = Some(result.err().unwrap_or_else(|| {
                        "The Calculation Pad changed before Quit. Try again.".into()
                    }));
                    cx.notify();
                }
            });
        })
        .detach();
        true
    }
}
