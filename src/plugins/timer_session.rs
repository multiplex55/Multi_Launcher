//! GPUI's session-scoped admission to the shared timer and Inbox owners.
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::notifications::{
    Category, Content, FactId, InboxCommand, InboxCommandOutcome, InboxService, InboxServiceSnapshot, Source,
    PersistenceStatus, Record, RelatedItem, Settings, Status, SubmitError,
};
use crate::platform::app_data::AppDataRoot;
use crate::plugins::timer::{self, ACTIVE_TIMERS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerKind {
    Countdown,
    Alarm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionRead {
    /// A bounded, newest-first view of the pending queue.
    Recent(usize),
    /// Consume the pending batch in completion order.
    Drain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerRow {
    pub id: u64,
    pub generation: u64,
    pub label: String,
    pub remaining: Duration,
    pub start_ts: u64,
    pub kind: TimerKind,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashboardTimerAction {
    Pause(u64),
    Cancel(u64),
}

impl DashboardTimerAction {
    pub fn id(self) -> u64 {
        match self {
            Self::Pause(id) | Self::Cancel(id) => id,
        }
    }

    pub fn query(self) -> &'static str {
        match self {
            Self::Pause(_) => "timer pause",
            Self::Cancel(_) => "timer cancel",
        }
    }

    pub fn command(self) -> crate::commands::TimerCommand {
        match self {
            Self::Pause(id) => crate::commands::TimerCommand::Pause(id),
            Self::Cancel(id) => crate::commands::TimerCommand::Cancel(id),
        }
    }

    pub fn action(self) -> crate::actions::Action {
        let (verb, wire) = match self {
            Self::Pause(_) => ("Pause", "pause"),
            Self::Cancel(_) => ("Cancel", "cancel"),
        };
        let id = self.id();
        crate::actions::Action {
            label: format!("{verb} timer {id}"),
            desc: "Timer".into(),
            action: format!("timer:{wire}:{id}"),
            args: None,
        }
    }
}

/// Opaque identity of a fact in one live profile. Row positions are never identities.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct InboxFactId {
    session: [u8; 16],
    fact: FactId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxPersistence {
    Loading,
    Durable,
    MemoryOnly,
    WriteFailed,
}

/// Retain only in the view that submitted the change. Closing that view discards
/// its receipt ownership without cancelling work already accepted by the worker.
#[derive(Debug, PartialEq, Eq)]
pub struct InboxReadRequest {
    id: InboxFactId,
    request: u64,
    expected: InboxFlag,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxFlag {
    Read(bool),
    Pinned(bool),
}

impl InboxFlag {
    pub fn matches(self, row: InboxRecord<'_>) -> bool {
        match self {
            Self::Read(value) => row.read() == value,
            Self::Pinned(value) => row.pinned() == value,
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Read(value) => Self::Read(!value),
            Self::Pinned(value) => Self::Pinned(!value),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboxClearTarget {
    session: [u8; 16],
    scope: ClearScope,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ClearScope {
    Dismiss(InboxFactId),
    Source(InboxFactId),
    App(InboxFactId, String),
    All,
}

impl InboxClearTarget {
    pub fn prompt(&self) -> &'static str {
        match self.scope {
            ClearScope::Dismiss(_) => "Dismiss this notification from the local Inbox?",
            ClearScope::Source(_) => "Clear this source from the local Inbox?",
            ClearScope::App(..) => "Clear this app from the local Inbox?",
            ClearScope::All => "Clear all local Inbox records?",
        }
    }

    pub fn matches_selection(&self, selected: Option<&InboxFactId>) -> bool {
        match &self.scope {
            ClearScope::Dismiss(id) | ClearScope::Source(id) | ClearScope::App(id, _) => selected == Some(id),
            ClearScope::All => true,
        }
    }
}

#[derive(Debug)]
pub struct InboxWriteRequest {
    session: [u8; 16],
    request: u64,
}

pub type InboxClearRequest = InboxWriteRequest;

#[derive(Debug, PartialEq, Eq)]
pub enum InboxWriteOutcome {
    Local(InboxReadOutcome),
    Rejected,
    TodoCreated,
    TodoFailed,
    Snoozed,
    SnoozeFailed,
    SourceOpened,
    SourceDismissRequested,
    SourceUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxWindowsAction {
    Open,
    Dismiss,
}

/// An exact, session-bound Windows source action shown for a live record.
#[derive(Clone, PartialEq, Eq)]
pub struct InboxWindowsActionReceipt {
    id: InboxFactId,
    record: Record,
    action: InboxWindowsAction,
}

impl InboxWindowsActionReceipt {
    pub fn matches_selection(&self, selected: Option<&InboxFactId>) -> bool { selected == Some(&self.id) }

    fn command(&self, snapshot: &InboxSnapshot) -> Option<InboxCommand> {
        let current = snapshot.windows_action(&self.id, self.action)?;
        if current.record != self.record { return None; }
        Some(InboxCommand::WindowsAction {
            expected: self.record.clone(),
            action: match self.action {
                InboxWindowsAction::Open => crate::notifications::WindowsSourceAction::Open,
                InboxWindowsAction::Dismiss => crate::notifications::WindowsSourceAction::Dismiss,
            },
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct InboxAction {
    session: [u8; 16],
    record: Record,
    minutes: Option<u8>,
}

/// Navigation is a read-only capability, separate from worker write commands.
#[derive(Clone, PartialEq, Eq)]
pub struct InboxRelated {
    id: InboxFactId,
    record: Record,
}

#[derive(Debug, PartialEq, Eq)]
pub enum InboxRelatedRoute {
    Timer { alarm: bool },
    Macro { id: u64 },
    Activity { id: u64, generation: u64 },
    HotFolder { rule: String },
    Transfer { job: u64 },
    Calendar(InboxFactId),
}

impl InboxFactId {
    pub fn calendar_occurrence(&self, profile: &AppDataRoot, events: &[crate::plugins::calendar::CalendarEvent])
        -> Option<crate::plugins::calendar::EventInstance> {
        crate::plugins::calendar::related_inbox_calendar_occurrence_from_events(profile, &self.fact, events)
    }
}

impl InboxRelated {
    pub fn matches_selection(&self, selected: Option<&InboxFactId>) -> bool {
        selected == Some(&self.id)
    }

    fn current(&self, persistence: InboxPersistence, row: Option<InboxRecord<'_>>) -> bool {
        persistence != InboxPersistence::Loading && row.is_some_and(|row|
            row.session == self.id.session && row.record == &self.record
                && row.record.status != Status::SourceRemoved && row.record.related.is_some())
    }

    fn resolve(&self, timer_kind: impl FnOnce(&FactId) -> Option<bool>) -> Option<InboxRelatedRoute> {
        use InboxRelatedRoute as Route;
        let Content::Internal(fact) = &self.record.content else { return None; };
        let related = self.record.related.as_ref()?;
        if !crate::notifications::internal_event_valid(&self.record.id, *fact, Some(related)) { return None; }
        Some(match &self.record.id {
            FactId::Timer { session, .. } if *session == self.id.session =>
                Route::Timer { alarm: timer_kind(&self.record.id)? },
            FactId::Macro { id, .. } => Route::Macro { id: *id },
            FactId::Activity { session, id, generation } if *session == self.id.session =>
                Route::Activity { id: *id, generation: *generation },
            FactId::Transfer { session, job } if *session == self.id.session => Route::Transfer { job: *job },
            FactId::HotFolder { rule, .. } => Route::HotFolder { rule: rule.clone() },
            FactId::Calendar { .. } => Route::Calendar(self.id.clone()),
            _ => return None,
        })
    }
}

impl InboxAction {
    pub fn matches_selection(&self, selected: Option<&InboxFactId>) -> bool {
        selected.is_some_and(|id| id.session == self.session && id.fact == self.record.id)
    }

    fn command(&self, snapshot: &InboxSnapshot) -> Option<InboxCommand> {
        let row = snapshot.record(&InboxFactId { session: self.session, fact: self.record.id.clone() })?;
        if row.record != &self.record { return None; }
        Some(match self.minutes {
            None => InboxCommand::CreateTodo { expected: self.record.clone() },
            Some(minutes) => {
                row.snooze(minutes)?;
                InboxCommand::Snooze { expected: self.record.clone(), minutes }
            }
        })
    }
}

impl InboxRecord<'_> {
    pub fn open_related(&self) -> Option<InboxRelated> {
        (self.record.related.is_some() && self.record.status != Status::SourceRemoved)
            .then(|| InboxRelated { id: self.id(), record: self.record.clone() })
    }

    pub fn create_todo(&self) -> InboxAction {
        InboxAction { session: self.session, record: self.record.clone(), minutes: None }
    }

    pub fn snooze(&self, minutes: u8) -> Option<InboxAction> {
        if !matches!(minutes, 5 | 10 | 15) || self.record.status == Status::SourceRemoved
            || !matches!(&self.record.related, Some(RelatedItem::Timer { .. } | RelatedItem::Calendar { .. })) {
            return None;
        }
        Some(InboxAction { minutes: Some(minutes), ..self.create_todo() })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct InboxPreferences {
    session: [u8; 16],
    base: Settings,
    draft: Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxWindowsFlag {
    Capture,
    RetainText,
    Persist,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxWindowsAccess {
    Off,
    SetupRequired,
    PermissionNotGranted,
    Requesting,
    Denied,
    Allowed,
    Active,
    Disconnected,
    Unsupported,
    Error,
}

impl InboxWindowsAccess {
    fn from_access(access: crate::notifications::WindowsAccess) -> Self {
        use crate::notifications::WindowsAccess as W;
        match access {
            W::Off => Self::Off,
            W::SetupRequired => Self::SetupRequired,
            W::PermissionNotGranted => Self::PermissionNotGranted,
            W::Requesting => Self::Requesting,
            W::Denied => Self::Denied,
            W::Allowed => Self::Allowed,
            W::Active => Self::Active,
            W::Disconnected => Self::Disconnected,
            W::Unsupported => Self::Unsupported,
            W::Error => Self::Error,
        }
    }
}

impl InboxWindowsAccess {
    pub fn label(self) -> &'static str {
        use crate::notifications::WindowsAccess as W;
        match self {
            Self::Off => W::Off,
            Self::SetupRequired => W::SetupRequired,
            Self::PermissionNotGranted => W::PermissionNotGranted,
            Self::Requesting => W::Requesting,
            Self::Denied => W::Denied,
            Self::Allowed => W::Allowed,
            Self::Active => W::Active,
            Self::Disconnected => W::Disconnected,
            Self::Unsupported => W::Unsupported,
            Self::Error => W::Error,
        }.label()
    }
}

/// Foreground-thread owner for the explicit Windows permission request.
#[derive(Default)]
pub struct InboxWindowsConsent(crate::notifications::WindowsConsent);

impl InboxWindowsConsent {
    pub fn access(&self) -> InboxWindowsAccess { InboxWindowsAccess::from_access(self.0.access()) }
    pub fn tick(&mut self, enabled: bool) -> Option<Duration> { self.0.tick(enabled) }
    pub fn request(&mut self, enabled: bool, wake: impl Fn() + Send + 'static) -> Result<(), &'static str> {
        self.0.request(enabled, wake)
    }
    pub fn stop(&mut self) { self.0.stop(); }
}

impl InboxPreferences {
    pub fn current(&self, snapshot: &InboxSnapshot) -> bool {
        self.session == snapshot.session && &self.base == snapshot.published.inbox.settings()
    }
    pub fn days(&self) -> u16 { self.draft.retention_days }
    pub fn maximum(&self) -> u16 { self.draft.max_records }
    pub fn set_limits(&mut self, days: u16, maximum: u16) -> bool {
        self.draft.retention_days = days;
        self.draft.max_records = maximum;
        self.draft.valid()
    }
    pub fn source_flags(&self, source: InboxSource) -> (bool, bool) {
        (self.draft.muted.contains(&source.0), self.draft.excluded.contains(&source.0))
    }
    pub fn app_flags(&self, app: &str) -> (bool, bool) {
        (self.draft.muted_apps.contains(app), self.draft.excluded_apps.contains(app))
    }
    pub fn toggle_source(&mut self, source: InboxSource, exclude: bool) {
        let set = if exclude { &mut self.draft.excluded } else { &mut self.draft.muted };
        if !set.remove(&source.0) { set.insert(source.0); }
    }
    pub fn toggle_app(&mut self, app: &str, exclude: bool) {
        let set = if exclude { &mut self.draft.excluded_apps } else { &mut self.draft.muted_apps };
        if !set.remove(app) { set.insert(app.to_owned()); }
    }
    pub fn windows_flags(&self) -> (bool, bool, bool) {
        (self.draft.external_enabled, self.draft.retain_external_text, self.draft.persist_external)
    }
    pub fn toggle_windows_flag(&mut self, flag: InboxWindowsFlag) {
        let value = match flag {
            InboxWindowsFlag::Capture => &mut self.draft.external_enabled,
            InboxWindowsFlag::RetainText => &mut self.draft.retain_external_text,
            InboxWindowsFlag::Persist => &mut self.draft.persist_external,
        };
        *value = !*value;
    }
}

impl InboxSnapshot {
    pub fn preferences(&self) -> InboxPreferences {
        let base = self.published.inbox.settings().clone();
        InboxPreferences { session: self.session, draft: base.clone(), base }
    }
    pub fn write_outcome(&self, pending: &InboxWriteRequest) -> Option<InboxWriteOutcome> {
        use InboxWriteOutcome as W;
        if pending.session == self.session && let Some(receipt) = self.published.receipts.iter().find(|r| r.request == pending.request) {
            match receipt.outcome {
                InboxCommandOutcome::Invalid => return Some(W::Rejected),
                InboxCommandOutcome::TodoCreated => return Some(W::TodoCreated),
                InboxCommandOutcome::TodoFailed => return Some(W::TodoFailed),
                InboxCommandOutcome::Snoozed => return Some(W::Snoozed),
                InboxCommandOutcome::SnoozeFailed => return Some(W::SnoozeFailed),
                InboxCommandOutcome::SourceOpened => return Some(W::SourceOpened),
                InboxCommandOutcome::SourceDismissRequested => return Some(W::SourceDismissRequested),
                InboxCommandOutcome::SourceUnavailable => return Some(W::SourceUnavailable),
                _ => {}
            }
        }
        self.clear_outcome(pending).map(W::Local)
    }
}

impl TimerSession {
    pub fn submit_inbox_action(&self, action: &InboxAction) -> Result<InboxWriteRequest, String> {
        self.submit_checked_inbox(|snapshot| action.command(snapshot))
    }

    pub fn submit_inbox_windows_action(&self, action: &InboxWindowsActionReceipt) -> Result<InboxWriteRequest, String> {
        self.submit_checked_inbox(|snapshot| action.command(snapshot))
    }

    pub fn apply_inbox_preferences(&self, settings: &InboxPreferences) -> Result<InboxWriteRequest, String> {
        self.submit_checked_inbox(|snapshot| (settings.current(snapshot) && settings.draft.valid())
            .then(|| InboxCommand::CheckedSettings { base: settings.base.clone(), draft: settings.draft.clone() }))
    }

    fn submit_checked_inbox(&self, command: impl FnOnce(&InboxSnapshot) -> Option<InboxCommand>) -> Result<InboxWriteRequest, String> {
        let inbox = self.inbox.try_lock().map_err(|_| "Inbox is busy.")?;
        let inbox = inbox.as_ref().ok_or("Inbox is closed.")?;
        let snapshot = InboxSnapshot { session: self.session, published: inbox.try_snapshot().ok_or("Inbox is busy.")? };
        if snapshot.persistence() == InboxPersistence::Loading { return Err("Inbox is loading.".into()); }
        let command = command(&snapshot).ok_or("The notification or Inbox settings changed.")?;

        let request = inbox.submit(command).map_err(|error| match error {
            SubmitError::Full => "Inbox is busy.",
            SubmitError::Closed => "Inbox is closed.",
            SubmitError::Invalid => "Invalid Inbox change.",
            SubmitError::Exhausted => "Inbox request limit reached.",
        })?;
        Ok(InboxWriteRequest { session: self.session, request })
    }
}

impl InboxRecord<'_> {
    pub fn dismiss(&self) -> InboxClearTarget {
        InboxClearTarget { session: self.session, scope: ClearScope::Dismiss(self.id()) }
    }

    pub fn pinned(&self) -> bool { self.record.pinned }

    pub fn clear_source(&self) -> InboxClearTarget {
        InboxClearTarget { session: self.session, scope: ClearScope::Source(self.id()) }
    }

    pub fn clear_app(&self) -> Option<InboxClearTarget> {
        Some(InboxClearTarget {
            session: self.session,
            scope: ClearScope::App(self.id(), self.app()?.to_owned()),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboxReadOutcome {
    Applied,
    MemoryOnly,
    WriteFailed,
    Stale,
}

#[derive(Clone)]
pub struct InboxSnapshot {
    session: [u8; 16],
    published: Arc<InboxServiceSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboxSource(Source);

impl InboxSource {
    pub const ALL: [Self; 8] = [
        Self(Source::Launcher), Self(Source::Timer), Self(Source::Macro), Self(Source::Activity),
        Self(Source::Calendar), Self(Source::HotFolder), Self(Source::Transfer), Self(Source::Windows),
    ];

    pub fn label(self) -> String { format!("{:?}", self.0) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboxCategory(Category);

impl InboxCategory {
    pub const ALL: [Self; 5] = [
        Self(Category::Reminder), Self(Category::Completed), Self(Category::Failed),
        Self(Category::Warning), Self(Category::Information),
    ];

    pub fn label(self) -> String { format!("{:?}", self.0) }
}

#[derive(Clone, Copy)]
pub struct InboxRecord<'a> {
    session: [u8; 16],
    record: &'a Record,
}

impl<'a> InboxRecord<'a> {
    pub fn source(&self) -> InboxSource { InboxSource(self.record.id.source()) }
    pub fn category(&self) -> InboxCategory { InboxCategory(self.record.category) }

    pub fn id(&self) -> InboxFactId {
        InboxFactId {
            session: self.session,
            fact: self.record.id.clone(),
        }
    }

    pub fn read(&self) -> bool {
        self.record.read
    }

    pub fn occurred_at(&self) -> i64 {
        self.record.occurred_at
    }

    pub fn updated_at(&self) -> i64 {
        self.record.updated_at
    }

    pub fn summary(&self) -> &'a str {
        match &self.record.content {
            Content::Internal(fact) => fact.summary(),
            Content::External { title, .. } => title.as_deref().unwrap_or("Windows notification"),
        }
    }

    pub fn app(&self) -> Option<&'a str> {
        match &self.record.id {
            FactId::Windows { app, .. } => Some(app),
            _ => None,
        }
    }

    pub fn windows_source_removed(&self) -> bool {
        matches!(&self.record.id, FactId::Windows { .. }) && self.record.status == Status::SourceRemoved
    }

    pub fn body(&self) -> Option<&'a str> {
        match &self.record.content {
            Content::External { body, .. } => body.as_deref(),
            _ => None,
        }
    }

    pub fn source_details(&self) -> String {
        format!(
            "{:?} · {:?} · {:?}",
            self.record.id.source(),
            self.record.category,
            self.record.status
        )
    }
}

impl InboxSnapshot {
    pub fn dropped_events(&self) -> u64 { self.published.dropped_events }
    pub fn omitted(&self) -> u64 { self.published.inbox.omitted() }
    pub fn calendar_warning(&self) -> bool { self.published.calendar_warning }
    pub fn windows_started_at(&self) -> Option<i64> { self.published.windows_capture.started_at }
    pub fn windows_incomplete(&self) -> bool { self.published.windows_capture.incomplete }
    pub fn windows_access(&self) -> InboxWindowsAccess { InboxWindowsAccess::from_access(self.published.windows_capture.access) }
    pub fn windows_capture_enabled(&self) -> bool { self.published.inbox.settings().external_enabled }

    pub fn windows_action(&self, id: &InboxFactId, action: InboxWindowsAction) -> Option<InboxWindowsActionReceipt> {
        let row = self.record(id)?;
        let FactId::Windows { app, .. } = &row.record.id else { return None; };
        let settings = self.published.inbox.settings();
        let capture = &self.published.windows_capture;
        if self.persistence() == InboxPersistence::Loading || !settings.external_enabled
            || settings.excluded.contains(&Source::Windows) || settings.excluded_apps.contains(app)
            || capture.access != crate::notifications::WindowsAccess::Active || row.record.status != Status::Current
            || (action == InboxWindowsAction::Open && !capture.can_open_source(row.record))
        { return None; }
        Some(InboxWindowsActionReceipt { id: id.clone(), record: row.record.clone(), action })
    }

    pub fn clear_target_current(&self, target: &InboxClearTarget) -> bool {
        self.clear_command(target).is_some()
    }

    pub fn clear_all(&self) -> InboxClearTarget {
        InboxClearTarget { session: self.session, scope: ClearScope::All }
    }

    fn clear_command(&self, target: &InboxClearTarget) -> Option<InboxCommand> {
        if self.session != target.session { return None; }
        match &target.scope {
            ClearScope::Dismiss(id) => {
                self.record(id)?;
                Some(InboxCommand::Dismiss(id.fact.clone()))
            }
            ClearScope::Source(id) => {
                self.record(id)?;
                Some(InboxCommand::ClearSource(id.fact.source()))
            }
            ClearScope::App(id, app) if self.record(id)?.app() == Some(app.as_str()) =>
                Some(InboxCommand::ClearWindowsApp(app.clone())),
            ClearScope::App(..) => None,
            ClearScope::All => Some(InboxCommand::ClearAll),
        }
    }

    pub fn clear_outcome(&self, pending: &InboxClearRequest) -> Option<InboxReadOutcome> {
        if pending.session != self.session { return Some(InboxReadOutcome::Stale); }
        let receipts = &self.published.receipts;
        let Some(receipt) = receipts.iter().find(|r| r.request == pending.request) else {
            return receipts.last().filter(|r| r.request > pending.request).map(|_| InboxReadOutcome::Stale);
        };
        Some(match receipt.outcome {
            InboxCommandOutcome::Applied if self.persistence() == InboxPersistence::MemoryOnly => InboxReadOutcome::MemoryOnly,
            InboxCommandOutcome::Applied => InboxReadOutcome::Applied,
            InboxCommandOutcome::StoreFailed => InboxReadOutcome::WriteFailed,
            _ => InboxReadOutcome::Stale,
        })
    }
    pub fn persistence(&self) -> InboxPersistence {
        match self.published.persistence {
            PersistenceStatus::Loading => InboxPersistence::Loading,
            PersistenceStatus::Durable => InboxPersistence::Durable,
            PersistenceStatus::MemoryOnly => InboxPersistence::MemoryOnly,
            PersistenceStatus::WriteFailed => InboxPersistence::WriteFailed,
        }
    }

    pub fn windows_access_label(&self) -> &'static str {
        self.published.windows_capture.access.label()
    }

    pub fn unread_count(&self) -> usize {
        self.published.inbox.unmuted_unread_count()
    }

    pub fn records(&self) -> impl ExactSizeIterator<Item = InboxRecord<'_>> {
        self.published.inbox.records().iter().map(move |record| InboxRecord {
            session: self.session,
            record,
        })
    }

    pub fn record(&self, id: &InboxFactId) -> Option<InboxRecord<'_>> {
        if id.session != self.session {
            return None;
        }
        self.records().find(|row| row.record.id == id.fact)
    }

    /// None means pending. Never infer success from the read flag in isolation.
    pub fn read_outcome(&self, pending: &InboxReadRequest) -> Option<InboxReadOutcome> {
        if pending.id.session != self.session {
            return Some(InboxReadOutcome::Stale);
        }
        let receipts = &self.published.receipts;
        let Some(receipt) = receipts.iter().find(|r| r.request == pending.request) else {
            // TimerSession serializes submissions to this worker. A later receipt
            // in the bounded history means this request has already aged out.
            return receipts
                .last()
                .filter(|r| r.request > pending.request)
                .map(|_| InboxReadOutcome::Stale);
        };
        Some(match receipt.outcome {
            InboxCommandOutcome::StoreFailed => InboxReadOutcome::WriteFailed,
            InboxCommandOutcome::Applied
                if self.record(&pending.id).is_some_and(|row| pending.expected.matches(row)) =>
            {
                if self.persistence() == InboxPersistence::MemoryOnly {
                    InboxReadOutcome::MemoryOnly
                } else {
                    InboxReadOutcome::Applied
                }
            }
            _ => InboxReadOutcome::Stale,
        })
    }
}

pub struct TimerSession {
    session: [u8; 16],
    alarm_path: String,
    owned: timer::SessionTimerIds,
    inbox: Mutex<Option<InboxService>>,
    publisher: crate::notifications::InboxPublisher,
    restore_started: AtomicBool,
}

impl TimerSession {
    pub fn start(root: AppDataRoot, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let alarm_path = root
            .path()
            .join(timer::ALARMS_FILE)
            .to_str()
            .ok_or("Alarm path is not valid Unicode")?
            .to_owned();
        let session = rand::random::<u128>().max(1).to_le_bytes();
        if !timer::reserve_gpui_timer(session) {
            return Err("Timer notifications already have an owner".into());
        }
        let mut inbox = match InboxService::start(root, wake.clone()) {
            Ok(inbox) => inbox,
            Err(error) => {
                timer::release_gpui_timer(session);
                return Err(error.to_string());
            }
        };
        let owned = Arc::new(Mutex::new(Some(HashSet::new())));
        if !timer::attach_gpui_timer_inbox(inbox.publisher(), session, wake, alarm_path.clone(), owned.clone()) {
            let _ = inbox.shutdown_checked();
            timer::release_gpui_timer(session);
            return Err("Timer notifications already have an owner".into());
        }
        Ok(Self {
            session,
            alarm_path,
            owned,
            publisher: inbox.publisher(),
            inbox: Mutex::new(Some(inbox)),
            restore_started: AtomicBool::new(false),
        })
    }

    /// Opt in only at launcher startup. The existing Inbox worker owns deadlines
    /// and deduplication, including any local snoozes.
    pub fn enable_calendar(&self) -> bool {
        self.publisher.enable_calendar()
    }

    pub fn calendar_changed(&self) -> bool {
        self.publisher.calendar_changed()
    }

    fn live_publisher(&self) -> Option<crate::notifications::InboxPublisher> {
        let owned = self.owned.try_lock().ok()?;
        owned.as_ref()?;
        Some(self.inbox.try_lock().ok()?.as_ref()?.publisher())
    }

    pub fn attach_activity_inbox(&self, center: &crate::activity::ActivityCenter) -> bool {
        let Some(publisher) = self.live_publisher() else { return false; };
        crate::notifications::attach_activity_inbox(center, publisher, self.session);
        true
    }

    pub fn macro_inbox_registration(&self)
        -> Option<impl Fn(&crate::mkmacro::runtime::PlaybackRecorderPair) + Send + Sync + 'static + use<>> {
        let publisher = self.live_publisher()?;
        let session = self.session;
        Some(move |pair: &crate::mkmacro::runtime::PlaybackRecorderPair| {
            pair.playback().attach_inbox_macro(publisher.clone(), session);
        })
    }

    pub fn hotfolder_runtime(&self, root: AppDataRoot,
        adapter: Arc<dyn crate::hotfolder::HotFolderExternalActionAdapter>,
        activity: crate::activity::ActivityCenter) -> crate::gui::hotfolder_runtime::HotFolderRuntimeDriver {
        crate::gui::hotfolder_runtime::HotFolderRuntimeDriver::new_with_activity_and_inbox(
            root, adapter, activity, self.live_publisher())
    }

    pub fn resolve_inbox_related(&self, receipt: &InboxRelated, selected: Option<&InboxFactId>) -> Option<InboxRelatedRoute> {
        if !receipt.matches_selection(selected) || self.session != receipt.id.session { return None; }
        let snapshot = self.try_inbox_snapshot()?;
        if !receipt.current(snapshot.persistence(), snapshot.record(&receipt.id)) { return None; }
        receipt.resolve(timer::try_related_inbox_timer)
    }

    /// During publication keep the previous view and retry on the worker wake.
    pub fn try_inbox_snapshot(&self) -> Option<InboxSnapshot> {
        let inbox = self.inbox.try_lock().ok()?;
        Some(InboxSnapshot {
            session: self.session,
            published: inbox.as_ref()?.try_snapshot()?,
        })
    }

    /// Submit only an explicit read change for an exact, currently displayed fact.
    /// The worker checks retention and commits the canonical store before publishing.
    pub fn set_inbox_read(&self, id: &InboxFactId, read: bool) -> Result<InboxReadRequest, String> {
        self.set_inbox_flag(id, InboxFlag::Read(read))
    }

    pub fn set_inbox_flag(&self, id: &InboxFactId, expected: InboxFlag) -> Result<InboxReadRequest, String> {
        if id.session != self.session {
            return Err("This notification belongs to a previous session.".into());
        }
        let inbox = self.inbox.try_lock().map_err(|_| "Inbox is busy.")?;
        let inbox = inbox.as_ref().ok_or("Inbox is closed.")?;
        let request = inbox
            .submit(match expected {
                InboxFlag::Read(read) => InboxCommand::SetRead { id: id.fact.clone(), read },
                InboxFlag::Pinned(pinned) => InboxCommand::SetPinned { id: id.fact.clone(), pinned },
            })
            .map_err(|error| match error {
                SubmitError::Full => "Inbox is busy.",
                SubmitError::Closed => "Inbox is closed.",
                SubmitError::Invalid => "Invalid notification.",
                SubmitError::Exhausted => "Inbox request limit reached.",
            })?;
        Ok(InboxReadRequest { id: id.clone(), request, expected })
    }

    pub fn clear_inbox(&self, target: &InboxClearTarget) -> Result<InboxClearRequest, String> {
        if target.session != self.session { return Err("This clear belongs to a previous session.".into()); }
        let inbox = self.inbox.try_lock().map_err(|_| "Inbox is busy.")?;
        let inbox = inbox.as_ref().ok_or("Inbox is closed.")?;
        let snapshot = InboxSnapshot { session: self.session, published: inbox.try_snapshot().ok_or("Inbox is busy.")? };
        let command = snapshot.clear_command(target).ok_or("The notification changed.")?;
        let request = inbox.submit(command).map_err(|_| "Could not submit the local clear.")?;
        Ok(InboxClearRequest { session: self.session, request })
    }

    pub fn restore_alarms(&self) -> Result<(), String> {
        if self.restore_started.swap(true, Ordering::AcqRel) {
            return Err("Alarms were already restored".into());
        }
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        owned.extend(
            timer::restore_session_alarms(&self.alarm_path).map_err(|error| error.to_string())?,
        );
        Ok(())
    }

    pub fn start_alarm(&self, input: &str, label: &str, sound: &str) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let spec = timer::parse_alarm_spec(input).map_err(|error| error.to_string())?;
        if !crate::sound::SOUND_NAMES.contains(&sound) {
            return Err("Choose a valid sound".into());
        }
        let name = (!label.is_empty()).then(|| label.to_owned());
        let id = timer::start_session_alarm(&self.alarm_path, spec, name, sound.to_owned())
            .map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    pub fn start_timer(&self, duration: &str, label: &str, sound: &str) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let duration =
            timer::parse_duration(duration).ok_or("Enter a positive, valid duration.")?;
        if !crate::sound::SOUND_NAMES.contains(&sound) {
            return Err("Choose a valid sound".into());
        }
        let label = if label.is_empty() {
            None
        } else {
            Some(label.to_owned())
        };
        let id = timer::try_start_timer_named(duration, label, sound.to_owned())
            .map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    /// Start a typed countdown only after the caller's final effect claim.
    pub fn start_typed_timer_if(
        &self,
        duration: &str,
        label: &str,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let duration = timer::parse_duration(duration)
            .ok_or("invalid or non-positive timer duration")?;
        let name = (!label.is_empty()).then(|| label.to_owned());
        let id = timer::start_session_timer_if(duration, name, "None".into(), current, claim)
            .map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    /// Persist a typed alarm before publishing its exact session occurrence.
    /// `current` must remain a liveness check after `claim` succeeds, because
    /// a transient atomic rename failure can retry without claiming twice.
    pub fn start_typed_alarm_if(
        &self,
        input: &str,
        label: &str,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let spec = timer::parse_alarm_spec(input).map_err(|error| error.to_string())?;
        let name = (!label.is_empty()).then(|| label.to_owned());
        let id = timer::start_session_alarm_if(
            &self.alarm_path, spec, name, "None".into(), current, claim,
        ).map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    pub fn rows(&self) -> Vec<TimerRow> {
        self.try_rows().unwrap_or_default()
    }

    /// None means the snapshot is temporarily unavailable, not that timers ended.
    pub fn try_rows(&self) -> Option<Vec<TimerRow>> {
        let owned = self.owned.try_lock().ok()?;
        let Some(owned) = owned.as_ref() else {
            return Some(Vec::new());
        };
        let active = ACTIVE_TIMERS.try_lock().ok()?;
        let now = Instant::now();
        let mut rows: Vec<_> = owned
            .iter()
            .filter_map(|id| active.get(id))
            .map(|entry| TimerRow {
                id: entry.id,
                generation: entry.generation,
                label: entry.label.clone(),
                start_ts: entry.start_ts,
                kind: if entry.persist { TimerKind::Alarm } else { TimerKind::Countdown },
                paused: entry.paused,
                remaining: if entry.paused {
                    entry.remaining
                } else {
                    entry.deadline.saturating_duration_since(now)
                },
            })
            .collect();
        rows.sort_by_key(|row| row.id);
        Some(rows)
    }

    pub fn cancel(&self, id: u64, generation: u64) -> Result<bool, String> {
        self.cancel_if(id, generation, || true, || true)
    }

    pub fn cancel_if(
        &self,
        id: u64,
        generation: u64,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<bool, String> {
        self.cancel_matching_if(id, generation, None, current, claim)
    }

    pub fn cancel_typed_if(&self, id: u64, generation: u64, kind: TimerKind, paused: bool,
        current: impl Fn() -> bool, claim: impl Fn() -> bool,
    ) -> Result<bool, String> {
        self.cancel_matching_if(id, generation, Some((kind == TimerKind::Alarm, paused)), current, claim)
    }

    fn cancel_matching_if(&self, id: u64, generation: u64, expected: Option<(bool, bool)>,
        current: impl Fn() -> bool, claim: impl Fn() -> bool,
    ) -> Result<bool, String> {
        let Ok(mut owned) = self.owned.lock() else {
            return Err("Timer session unavailable".into());
        };
        let Some(owned) = owned.as_mut() else {
            return Err("Timer session closed".into());
        };
        if !owned.contains(&id) {
            return Ok(false);
        }
        let changed = if expected.is_some() {
            timer::cancel_session_entry_matching_if(&self.alarm_path, id, generation, expected, current, claim)
        } else {
            timer::cancel_session_entry_if(&self.alarm_path, id, generation, current, claim)
        };
        if !changed
            .map_err(|error| error.to_string())?
        {
            return Ok(false);
        }
        owned.remove(&id);
        Ok(true)
    }

    /// Toggle an exact countdown receipt from the Timer form.
    pub fn set_countdown_paused_if(&self, id: u64, generation: u64, expected_paused: bool, current: impl Fn() -> bool) -> Result<bool, String> {
        self.set_timer_paused_if(id, generation, TimerKind::Countdown, expected_paused, current, || true)
    }

    /// Toggle the captured live occurrence without changing the alarm file.
    pub fn set_timer_paused_if(
        &self,
        id: u64,
        generation: u64,
        kind: TimerKind,
        expected_paused: bool,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<bool, String> {
        let owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_ref().ok_or("Timer session closed")?;
        if !owned.contains(&id) { return Ok(false); }
        timer::set_session_timer_paused_if(
            std::path::Path::new(&self.alarm_path), id, generation, kind == TimerKind::Alarm,
            expected_paused, current, claim,
        ).map_err(|error| error.to_string())
    }

    /// None means the exact session queue is temporarily locked. The UI uses
    /// this nonblocking boundary to check capability at the point of consumption.
    pub fn try_completion_messages(&self, read: CompletionRead) -> Option<Vec<String>> {
        timer::try_gpui_timer_messages(self.session, read)
    }

    /// Keep blocking session maintenance on the timer wake worker.
    pub fn settle_wake(&self) -> Option<String> {
        if let Ok(mut owned) = self.owned.lock()
            && let Some(owned) = owned.as_mut()
            && let Ok(active) = ACTIVE_TIMERS.lock()
        {
            owned.retain(|id| active.contains_key(id));
        }
        timer::take_gpui_alarm_error(self.session)
    }

    /// Retire the exact timer/Inbox session; call off the UI thread.
    pub fn shutdown(&self) -> Result<(), String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        if let Some(ids) = owned.take() {
            timer::detach_gpui_timer_inbox(self.session, &ids.into_iter().collect::<Vec<_>>());
        }
        drop(owned); // A queued snooze must be able to observe retirement before the worker joins.
        let result = if let Some(mut inbox) = self
            .inbox
            .lock()
            .map_err(|_| "Timer Inbox unavailable")?
            .take()
        {
            inbox.shutdown_checked()
        } else {
            Ok(())
        };
        timer::release_gpui_timer(self.session);
        result
    }
}

impl Drop for TimerSession {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::{CompletionRead, InboxPersistence, InboxReadOutcome, InboxSnapshot, TimerSession};
    use crate::platform::app_data::AppDataRoot;
    use crate::plugins::timer;
    use std::sync::Arc;

    #[test]
    fn inbox_windows_preferences_require_independent_explicit_choices() {
        use super::{InboxPreferences, InboxWindowsFlag, Settings};

        let base = Settings::default();
        let mut draft = InboxPreferences { session: [0; 16], base: base.clone(), draft: base.clone() };
        assert_eq!(draft.windows_flags(), (false, false, false));
        draft.toggle_windows_flag(InboxWindowsFlag::Capture);
        assert_eq!(draft.windows_flags(), (true, false, false));
        draft.toggle_windows_flag(InboxWindowsFlag::RetainText);
        draft.toggle_windows_flag(InboxWindowsFlag::Persist);
        assert_eq!(draft.windows_flags(), (true, true, true));
        assert_eq!(draft.base, base);
        assert!(draft.draft.valid());
        draft.toggle_windows_flag(InboxWindowsFlag::Capture);
        assert_eq!(draft.windows_flags(), (false, true, true));
    }

    #[test]
    fn inbox_windows_actions_require_exact_live_authority() {
        use super::{InboxFactId, InboxWindowsAction as Action};
        use crate::notifications::{Category, FactId, Inbox, InboxCommand, InboxServiceSnapshot, PersistenceStatus, Settings, Status, WindowsAccess};

        let fact = FactId::Windows { app: "Example.App".into(), notification: 1, created: 2 };
        let mut inbox = Inbox::default();
        let settings = Settings { external_enabled: true, ..Settings::default() };
        inbox.set_settings(settings, 2).unwrap();
        inbox.ingest_windows(fact.clone(), 1, 2, Category::Information, Status::Current, None, None, 2);
        let mut published = InboxServiceSnapshot::default();
        published.inbox = Arc::new(inbox);
        published.persistence = PersistenceStatus::Durable;
        published.windows_capture.access = WindowsAccess::Active;
        let id = InboxFactId { session: [1; 16], fact: fact.clone() };
        let snapshot = InboxSnapshot { session: id.session, published: Arc::new(published.clone()) };
        let receipt = snapshot.windows_action(&id, Action::Dismiss).unwrap();
        assert!(receipt.matches_selection(Some(&id)));
        assert!(!receipt.matches_selection(None));
        assert!(matches!(receipt.command(&snapshot), Some(InboxCommand::WindowsAction { .. })));
        assert!(snapshot.windows_action(&id, Action::Open).is_none());
        assert!(snapshot.windows_action(&InboxFactId { session: [2; 16], ..id.clone() }, Action::Dismiss).is_none());

        published.windows_capture.access = WindowsAccess::Denied;
        let denied = InboxSnapshot { session: id.session, published: Arc::new(published.clone()) };
        assert!(receipt.command(&denied).is_none());
        published.windows_capture.access = WindowsAccess::Active;
        Arc::make_mut(&mut published.inbox).set_pinned(&fact, true);
        let changed = InboxSnapshot { session: id.session, published: Arc::new(published.clone()) };
        assert!(receipt.command(&changed).is_none());
        Arc::make_mut(&mut published.inbox).mark_source_removed(&fact, 3);
        let removed = InboxSnapshot { session: id.session, published: Arc::new(published) };
        assert!(removed.record(&id).unwrap().windows_source_removed());
        assert!(removed.windows_action(&id, Action::Dismiss).is_none());
    }

    fn wait_for_inbox(session: &TimerSession, ready: impl Fn(&InboxSnapshot) -> bool) -> InboxSnapshot {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(snapshot) = session.try_inbox_snapshot()
                && ready(&snapshot)
            {
                return snapshot;
            }
            assert!(std::time::Instant::now() < limit, "Inbox publication timed out");
            std::thread::yield_now();
        }
    }

    fn completed_timer_inbox(session: &TimerSession) -> InboxSnapshot {
        let id = session.start_timer("1h", "local timer", "None").unwrap();
        let generation = timer::session_heap_generation_for_test(id).unwrap();
        timer::fire_session_timer_for_test(id, generation);
        wait_for_inbox(session, |snapshot| snapshot.records().len() == 1)
    }

    #[test]
    fn inbox_calendar_startup_and_persisted_changes_share_one_worker() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path());
        std::fs::create_dir(dir.path().join("calendar")).unwrap();
        let path = dir.path().join(crate::plugins::calendar::CALENDAR_EVENTS_FILE);
        let started = chrono::Local::now().naive_local() - chrono::TimeDelta::minutes(1);
        let event = |id: &str| serde_json::json!({
            "id": id, "title": "fixture", "start": started.format("%Y-%m-%dT%H:%M:%S").to_string(),
            "reminders": [{"minutes_before": 0}]
        });
        std::fs::write(&path, serde_json::to_vec(&[event("fixture-one")]).unwrap()).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        assert!(!session.calendar_changed());
        assert!(session.enable_calendar());
        let first = wait_for_inbox(&session, |s| s.records().len() == 1);
        let original = first.records().next().unwrap().id();
        let events = [event("fixture-one"), event("fixture-two")];
        std::fs::write(path, serde_json::to_vec(&events).unwrap()).unwrap();
        {
            let _busy = session.inbox.lock().unwrap();
            assert!(session.calendar_changed());
        }
        let next = wait_for_inbox(&session, |s| s.records().len() == 2);
        assert!(next.record(&original).is_some());
        assert!(next.records().all(|row| row.source().label() == "Calendar" && !row.read()));
        session.shutdown().unwrap();
        assert!(!session.calendar_changed());
        assert!(!session.enable_calendar());
    }

    #[test]
    fn inbox_related_checks_exact_record_selection_and_owned_timer_kind() {
        use super::{InboxRecord, InboxRelatedRoute as Route};
        use crate::notifications::{Category, Content, FactId, Record, RelatedItem, Severity, Status};
        let session = [1; 16];
        let record = Record {
            id: FactId::Timer { session, id: 7, occurrence: 4 },
            occurred_at: 2, updated_at: 2, category: Category::Information,
            severity: Severity::Info, status: Status::Current, read: false, pinned: false,
            content: Content::Internal(crate::notifications::InternalFact::TimerFinished),
            related: Some(RelatedItem::Timer { session, id: 7 }),
        };
        let row = InboxRecord { session, record: &record };
        let receipt = row.open_related().unwrap();
        let other = InboxRecord { session: [2; 16], ..row };
        assert!(receipt.matches_selection(Some(&row.id())));
        assert!(!receipt.matches_selection(Some(&other.id())));
        assert!(!receipt.matches_selection(None));
        assert!(receipt.current(InboxPersistence::Durable, Some(row)));
        assert!(!receipt.current(InboxPersistence::Loading, Some(row)));
        assert!(!receipt.current(InboxPersistence::MemoryOnly, None));
        assert!(!receipt.current(InboxPersistence::Durable, Some(other)));
        assert!(other.open_related().unwrap().resolve(|_| Some(true)).is_none());
        for alarm in [false, true] {
            assert_eq!(receipt.resolve(|id| (id == &record.id).then_some(alarm)), Some(Route::Timer { alarm }));
        }
        assert!(receipt.resolve(|_| None).is_none());
        let mut changed = record.clone();
        changed.pinned = true;
        assert!(!receipt.current(InboxPersistence::Durable, Some(InboxRecord { record: &changed, ..row })));
        changed.status = Status::SourceRemoved;
        assert!(InboxRecord { record: &changed, ..row }.open_related().is_none());
        changed.status = Status::Current;
        changed.related = None;
        assert!(InboxRecord { record: &changed, ..row }.open_related().is_none());
        assert!(!row.read());
    }

    #[test]
    fn inbox_worker_actions_check_record_session_and_own_snoozed_timer() {
        use super::{InboxWriteOutcome as Outcome, InboxRecord, RelatedItem, Status};
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path());
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        let snapshot = completed_timer_inbox(&session);
        let row = snapshot.records().next().unwrap();
        let old = row.create_todo();
        let related = row.open_related().unwrap();
        assert_eq!(session.resolve_inbox_related(&related, Some(&row.id())),
            Some(super::InboxRelatedRoute::Timer { alarm: false }));
        assert!(session.resolve_inbox_related(&related, None).is_none());
        {
            let _busy = session.inbox.lock().unwrap();
            assert!(session.resolve_inbox_related(&related, Some(&row.id())).is_none());
        }
        assert!(old.matches_selection(Some(&row.id())));
        assert!(!old.matches_selection(None));
        for minutes in [5, 10, 15] { assert!(row.snooze(minutes).is_some()); }
        for minutes in [0, 6, 20] { assert!(row.snooze(minutes).is_none()); }
        let mut sample = row.record.clone();
        sample.related = None;
        assert!(InboxRecord { record: &sample, ..row }.snooze(5).is_none());
        sample.related = Some(RelatedItem::Calendar { calendar: [1; 16], event: "sample".into(), occurrence: 1 });
        assert!(InboxRecord { record: &sample, ..row }.snooze(15).is_some());
        sample.status = Status::SourceRemoved;
        assert!(InboxRecord { record: &sample, ..row }.snooze(15).is_none());

        let mark = session.set_inbox_read(&row.id(), true).unwrap();
        let changed = wait_for_inbox(&session, |s| s.read_outcome(&mark).is_some());
        assert!(session.resolve_inbox_related(&related, Some(&row.id())).is_none());
        assert!(session.submit_inbox_action(&old).is_err());
        assert!(session.submit_inbox_action(&row.snooze(5).unwrap()).is_err());
        let current = changed.record(&row.id()).unwrap();
        let todo = session.submit_inbox_action(&current.create_todo()).unwrap();
        let after = wait_for_inbox(&session, |s| s.write_outcome(&todo).is_some());
        assert_eq!(after.write_outcome(&todo), Some(Outcome::TodoCreated));
        let snooze = after.record(&row.id()).unwrap().snooze(10).unwrap();
        let request = session.submit_inbox_action(&snooze).unwrap();
        let after = wait_for_inbox(&session, |s| s.write_outcome(&request).is_some());
        assert_eq!(after.write_outcome(&request), Some(Outcome::Snoozed));
        let rows = session.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "local timer");
        assert!((590..=600).contains(&rows[0].remaining.as_secs()));
        session.shutdown().unwrap();
        assert!(!timer::ACTIVE_TIMERS.lock().unwrap().contains_key(&rows[0].id));
        let reopened = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let fresh = wait_for_inbox(&reopened, |s| s.persistence() != InboxPersistence::Loading);
        assert_eq!(fresh.write_outcome(&request), Some(Outcome::Local(InboxReadOutcome::Stale)));
        assert!(reopened.submit_inbox_action(&snooze).is_err());
        reopened.shutdown().unwrap();
    }

    #[test]
    fn inbox_alarm_snooze_uses_session_profile_and_survives_restart() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path());
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let id = session.start_alarm("1d 12:00", "snoozed alarm", "None").unwrap();
        timer::fire_session_timer_for_test(id, timer::session_heap_generation_for_test(id).unwrap());
        let snapshot = wait_for_inbox(&session, |s| s.records().len() == 1);
        let action = snapshot.records().next().unwrap().snooze(15).unwrap();
        let request = session.submit_inbox_action(&action).unwrap();
        let after = wait_for_inbox(&session, |s| s.write_outcome(&request).is_some());
        assert_eq!(after.write_outcome(&request), Some(super::InboxWriteOutcome::Snoozed));
        assert_eq!(session.rows().len(), 1);
        session.shutdown().unwrap();
        let restored = TimerSession::start(root, Arc::new(|| {})).unwrap();
        restored.restore_alarms().unwrap();
        let rows = restored.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "snoozed alarm");
        assert_eq!(rows[0].kind, super::TimerKind::Alarm);
        restored.shutdown().unwrap();
    }

    #[test]
    fn inbox_settings_validate_limits_preserve_external_flags_and_reject_old_draft() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path());
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        let snapshot = completed_timer_inbox(&session);
        let source = snapshot.records().next().unwrap().source();
        let mut draft = snapshot.preferences();
        for (days, maximum) in [(0, 1), (91, 1), (7, 0), (7, 5001)] {
            assert!(!draft.set_limits(days, maximum));
            assert!(session.apply_inbox_preferences(&draft).is_err());
        }
        assert!(draft.set_limits(1, 1));
        assert!(draft.set_limits(90, 5000));
        draft.toggle_source(source, false);
        draft.toggle_app("Example.App", true);
        let request = session.apply_inbox_preferences(&draft).unwrap();
        let after = wait_for_inbox(&session, |s| s.write_outcome(&request).is_some());
        assert_eq!(after.write_outcome(&request), Some(super::InboxWriteOutcome::Local(InboxReadOutcome::Applied)));
        let saved = after.preferences();
        assert_eq!(saved.draft, draft.draft);
        assert_eq!(saved.source_flags(source), (true, false));
        assert_eq!(saved.app_flags("Example.App"), (false, true));
        assert_eq!(saved.draft.external_enabled, draft.base.external_enabled);
        assert_eq!(saved.draft.retain_external_text, draft.base.retain_external_text);
        assert_eq!(saved.draft.persist_external, draft.base.persist_external);
        assert!(session.apply_inbox_preferences(&draft).is_err());
        session.shutdown().unwrap();
        let reopened = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let fresh = wait_for_inbox(&reopened, |s| s.persistence() != InboxPersistence::Loading);
        assert_eq!(fresh.preferences().draft, saved.draft);
        assert!(reopened.apply_inbox_preferences(&saved).is_err());
        reopened.shutdown().unwrap();
    }

    #[test]
    fn inbox_local_clear_is_scoped_and_bound_to_session() {
        use super::{ClearScope, InboxClearTarget, InboxCommand};
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path());
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        let snapshot = completed_timer_inbox(&session);
        let row = snapshot.records().next().unwrap();
        let id = row.id();
        let source = row.clear_source();
        assert!(row.clear_app().is_none());
        assert!(source.matches_selection(Some(&id)));
        assert!(!source.matches_selection(None));
        assert!(matches!(snapshot.clear_command(&source), Some(InboxCommand::ClearSource(_))));
        assert!(matches!(snapshot.clear_command(&snapshot.clear_all()), Some(InboxCommand::ClearAll)));
        let invalid_app = InboxClearTarget {
            session: snapshot.session,
            scope: ClearScope::App(id.clone(), "other app".into()),
        };
        assert!(snapshot.clear_command(&invalid_app).is_none());
        assert!(session.clear_inbox(&invalid_app).is_err());
        let request = session.clear_inbox(&source).unwrap();
        let after = wait_for_inbox(&session, |s| s.clear_outcome(&request).is_some());
        assert_eq!(after.clear_outcome(&request), Some(InboxReadOutcome::Applied));
        assert!(after.record(&id).is_none());
        assert!(session.clear_inbox(&source).is_err());
        session.shutdown().unwrap();
        assert!(session.clear_inbox(&snapshot.clear_all()).is_err());
        let reopened = TimerSession::start(root, Arc::new(|| {})).unwrap();
        assert!(reopened.clear_inbox(&snapshot.clear_all()).is_err());
        reopened.shutdown().unwrap();
    }

    #[test]
    fn inbox_local_clear_app_uses_exact_displayed_windows_app() {
        use super::{ClearScope, InboxRecord};
        use crate::notifications::{Category, Content, FactId, Record, Severity, Status};
        let record = Record {
            id: FactId::Windows { app: "Example.App".into(), notification: 1, created: 2 },
            occurred_at: 2, updated_at: 2, category: Category::Information,
            severity: Severity::Info, status: Status::Current, read: false, pinned: false,
            content: Content::External { generation: 1, title: None, body: None }, related: None,
        };
        let row = InboxRecord { session: [1; 16], record: &record };
        assert_eq!(row.source().label(), "Windows");
        assert_eq!(row.category().label(), "Information");
        assert!(super::InboxSource::ALL.contains(&row.source()));
        assert!(super::InboxCategory::ALL.contains(&row.category()));
        let target = row.clear_app().unwrap();
        assert!(target.matches_selection(Some(&row.id())));
        assert!(!target.matches_selection(None));
        assert!(matches!(target.scope, ClearScope::App(_, ref app) if app == "Example.App"));
        assert!(matches!(row.clear_source().scope, ClearScope::Source(_)));
        assert!(!row.read());
    }

    #[test]
    fn inbox_pin_and_dismiss_are_local_and_receipt_bound() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let session = TimerSession::start(AppDataRoot::from_path(dir.path()), Arc::new(|| {})).unwrap();
        let before = completed_timer_inbox(&session);
        let row = before.records().next().unwrap();
        let id = row.id();
        let dismiss = row.dismiss();
        assert!(dismiss.matches_selection(Some(&id)));
        assert!(!dismiss.matches_selection(None));
        for pinned in [true, false] {
            let request = session.set_inbox_flag(&id, super::InboxFlag::Pinned(pinned)).unwrap();
            let after = wait_for_inbox(&session, |view| view.read_outcome(&request).is_some());
            assert_eq!(after.read_outcome(&request), Some(InboxReadOutcome::Applied));
            assert_eq!(after.record(&id).unwrap().pinned(), pinned);
            assert!(!after.record(&id).unwrap().read());
        }
        let clear = session.clear_inbox(&dismiss).unwrap();
        let after = wait_for_inbox(&session, |view| view.clear_outcome(&clear).is_some());
        assert_eq!(after.clear_outcome(&clear), Some(InboxReadOutcome::Applied));
        assert!(after.record(&id).is_none());
        assert!(session.clear_inbox(&dismiss).is_err());
        session.shutdown().unwrap();
    }

    #[test]
    fn inbox_read_is_explicit_durable_and_bound_to_its_worker() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_path(dir.path());
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        let before = completed_timer_inbox(&session);
        assert_eq!(before.windows_access_label(), "Off");
        assert_eq!(before.unread_count(), 1);
        let id = before.records().next().unwrap().id();
        let selected = before.record(&id).unwrap();
        assert_eq!(selected.summary(), "Timer finished");
        assert!(!selected.read());
        let mark = session.set_inbox_read(&id, true).unwrap();
        assert_eq!(before.read_outcome(&mark), None);
        let after = wait_for_inbox(&session, |view| view.read_outcome(&mark).is_some());
        assert_eq!(after.read_outcome(&mark), Some(InboxReadOutcome::Applied));
        assert_eq!(after.unread_count(), 0);
        assert!(after.record(&id).unwrap().read());
        assert!(!selected.read());
        session.shutdown().unwrap();
        assert!(session.try_inbox_snapshot().is_none());
        assert!(session.set_inbox_read(&id, false).is_err());

        let reopened = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let restored = wait_for_inbox(&reopened, |view| view.records().len() == 1);
        assert!(restored.record(&id).is_none());
        assert!(reopened.set_inbox_read(&id, false).is_err());
        let row = restored.records().next().unwrap();
        assert!(row.read());
        let undo = reopened.set_inbox_read(&row.id(), false).unwrap();
        let unread = wait_for_inbox(&reopened, |view| view.read_outcome(&undo).is_some());
        assert_eq!(unread.read_outcome(&undo), Some(InboxReadOutcome::Applied));
        assert_eq!(unread.read_outcome(&mark), Some(InboxReadOutcome::Stale));
        assert_eq!(unread.unread_count(), 1);
        // Simulate a removal queued before the view's stale click is processed.
        let restored_id = row.id();
        reopened
            .inbox
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .submit(super::InboxCommand::Dismiss(restored_id.fact.clone()))
            .unwrap();
        let deleted = reopened.set_inbox_read(&restored_id, true).unwrap();
        let empty = wait_for_inbox(&reopened, |view| view.read_outcome(&deleted).is_some());
        assert_eq!(empty.read_outcome(&deleted), Some(InboxReadOutcome::Stale));
        assert_eq!(empty.read_outcome(&undo), Some(InboxReadOutcome::Stale));
        assert_eq!(empty.records().len(), 0);
        reopened.shutdown().unwrap();
    }

    #[test]
    fn inbox_read_distinguishes_memory_only_from_failed_commit() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        for memory_only in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(crate::notifications::HISTORY_FILE);
            if memory_only {
                std::fs::write(&path, b"{broken").unwrap();
            }
            let session = TimerSession::start(AppDataRoot::from_path(dir.path()), Arc::new(|| {})).unwrap();
            let before = completed_timer_inbox(&session);
            let id = before.records().next().unwrap().id();
            if !memory_only {
                // Block atomic replacement of the disposable history after initial adoption.
                std::fs::rename(&path, dir.path().join("original.json")).unwrap();
                std::fs::create_dir(&path).unwrap();
            }
            let mark = session.set_inbox_read(&id, true).unwrap();
            let after = wait_for_inbox(&session, |view| view.read_outcome(&mark).is_some());
            if memory_only {
                assert_eq!(after.persistence(), InboxPersistence::MemoryOnly);
                assert_eq!(after.read_outcome(&mark), Some(InboxReadOutcome::MemoryOnly));
                assert!(after.record(&id).unwrap().read());
                assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
            } else {
                assert_eq!(after.persistence(), InboxPersistence::WriteFailed);
                assert_eq!(after.read_outcome(&mark), Some(InboxReadOutcome::WriteFailed));
                assert!(!after.record(&id).unwrap().read());
            }
            session.shutdown().unwrap();
        }
    }

    #[test]
    fn typed_creation_checks_effect_before_publish_and_preserves_alarm_bytes() {
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let claims = std::cell::Cell::new(0);
        assert!(session.start_typed_timer_if("1h", "tea", || false, || { claims.set(claims.get() + 1); true }).is_err());
        assert_eq!(claims.get(), 0);
        assert!(session.start_typed_timer_if("1h", "tea", || true, || false).is_err());
        assert!(session.rows().is_empty());
        assert!(session.start_typed_alarm_if("1d 12:00", "alarm", || true, || false).is_err());
        assert!(session.rows().is_empty());
        let alarm_path = dir.path().join("alarms.json");
        assert!(!alarm_path.exists());

        let timer_id = session.start_typed_timer_if("1h", "tea", || true, || true).unwrap();
        assert_eq!(timer::ACTIVE_TIMERS.lock().unwrap().get(&timer_id).unwrap().sound, "None");
        let alarm_claims = std::cell::Cell::new(0);
        let alarm_id = session.start_typed_alarm_if("1d 12:00", "alarm", || true, || {
            alarm_claims.set(alarm_claims.get() + 1);
            true
        }).unwrap();
        assert_eq!(alarm_claims.get(), 1);
        assert_eq!(timer::ACTIVE_TIMERS.lock().unwrap().get(&alarm_id).unwrap().sound, "None");
        let changed = b"[]";
        std::fs::write(&alarm_path, changed).unwrap();
        let before = session.rows();
        assert!(session.start_typed_alarm_if("1d 13:00", "other", || true, || { claims.set(claims.get() + 1); true }).is_err());
        assert_eq!(claims.get(), 0);
        assert_eq!(session.rows().iter().map(|row| row.id).collect::<Vec<_>>(), before.iter().map(|row| row.id).collect::<Vec<_>>());
        assert_eq!(std::fs::read(&alarm_path).unwrap(), changed);
        session.shutdown().unwrap();
    }

    #[test]
    fn session_start_cancel_is_generation_checked_and_retired() {
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let second = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        assert!(TimerSession::start(second, Arc::new(|| {})).is_err());
        assert!(session.start_timer("invalid", "label", "None").is_err());
        assert!(session.rows().is_empty());
        let id = session.start_timer("1h", "exact label", "None").unwrap();
        let row = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(row.label, "exact label");
        assert!(!session.cancel(id, row.generation.wrapping_add(1)).unwrap());
        assert!(session.cancel(id, row.generation).unwrap());
        assert!(!session.cancel(id, row.generation).unwrap());
        let still_active = session.start_timer("1h", "retire", "None").unwrap();
        session.shutdown().unwrap();
        assert!(
            !crate::plugins::timer::ACTIVE_TIMERS
                .lock()
                .unwrap()
                .contains_key(&still_active)
        );
        assert!(session.start_timer("1h", "", "None").is_err());
        let next_root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let next = TimerSession::start(next_root.clone(), Arc::new(|| {})).unwrap();
        drop(session);
        assert!(TimerSession::start(next_root, Arc::new(|| {})).is_err());
        drop(next);
        let final_root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let last = TimerSession::start(final_root, Arc::new(|| {})).unwrap();
        last.shutdown().unwrap();
    }

    #[test]
    fn dashboard_timer_cancel_checks_occurrence_and_effect_before_mutation() {
        use super::TimerKind;
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let id = session.start_timer("1h", "owned", "None").unwrap();
        let row = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(Some(row.start_ts), timer::timer_start_ts(id));
        assert!(!session.cancel_if(id, row.generation + 1, || true, || panic!("stale row claimed")).unwrap());
        assert!(session.cancel_if(id, row.generation, || false, || panic!("revoked row claimed")).is_err());
        assert!(session.cancel_if(id, row.generation, || true, || false).is_err());
        assert!(!session.cancel_typed_if(id, row.generation, TimerKind::Alarm, false,
            || true, || panic!("wrong kind claimed")).unwrap());
        assert!(!session.cancel_typed_if(id, row.generation, TimerKind::Countdown, true,
            || true, || panic!("wrong pause state claimed")).unwrap());
        assert_eq!(session.rows().into_iter().find(|current| current.id == id).unwrap().generation, row.generation);
        assert!(session.cancel_typed_if(id, row.generation, TimerKind::Countdown, false, || true, || true).unwrap());
        assert!(!session.cancel_if(id, row.generation, || true, || panic!("missing row claimed")).unwrap());
        session.shutdown().unwrap();
    }

    #[test]
    fn countdown_pause_resume_rejects_stale_receipts_and_preserves_alarm_bytes() {
        use super::TimerKind;
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let alarm = session.start_alarm("1d 12:00", "alarm", "None").unwrap();
        let alarm_bytes = std::fs::read(dir.path().join("alarms.json")).unwrap();
        let id = session.start_timer("1h", "timer", "None").unwrap();
        let original = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(original.kind, TimerKind::Countdown);
        assert!(!original.paused);
        assert!(!session.set_countdown_paused_if(id, original.generation + 1, false, || true).unwrap());
        assert!(session.set_countdown_paused_if(id, original.generation, false, || false).is_err());
        assert!(session.set_countdown_paused_if(id, original.generation, false, || true).unwrap());
        assert_eq!(timer::session_heap_generation_for_test(id), None);
        let paused = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(paused.paused);
        assert_eq!(paused.generation, original.generation.wrapping_add(1));
        assert_eq!(session.rows().into_iter().find(|row| row.id == id).unwrap().remaining, paused.remaining);
        crate::plugins::timer::fire_session_timer_for_test(id, original.generation);
        assert!(session.try_completion_messages(CompletionRead::Drain).unwrap().is_empty());
        assert!(!session.set_countdown_paused_if(id, original.generation, false, || true).unwrap());
        assert!(session.set_countdown_paused_if(id, paused.generation, true, || true).unwrap());
        assert_eq!(timer::session_heap_generation_for_test(id), Some(paused.generation.wrapping_add(1)));
        let resumed = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(!resumed.paused);
        assert_eq!(resumed.generation, paused.generation.wrapping_add(1));
        crate::plugins::timer::fire_session_timer_for_test(id, paused.generation);
        assert!(session.try_completion_messages(CompletionRead::Drain).unwrap().is_empty());
        let alarm_row = session.rows().into_iter().find(|row| row.id == alarm).unwrap();
        assert_eq!(alarm_row.kind, TimerKind::Alarm);
        assert!(session.set_countdown_paused_if(alarm, alarm_row.generation, false, || true).is_err());
        assert_eq!(std::fs::read(dir.path().join("alarms.json")).unwrap(), alarm_bytes);
        session.shutdown().unwrap();
        assert!(session.set_countdown_paused_if(id, resumed.generation, false, || true).is_err());
    }

    #[test]
    fn dashboard_alarm_pause_keeps_wall_preimage_and_rejects_due_or_stale_occurrences() {
        use super::TimerKind;
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join("alarms.json");
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let id = session.start_alarm("1d 12:00", "pause target", "None").unwrap();
        let before = session.rows().into_iter().find(|row| row.id == id).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut external = original.clone();
        external.push(b' ');
        let no_claim = || -> bool { panic!("stale alarm attempted to claim pause") };
        assert!(!session.set_timer_paused_if(id, before.generation + 1, TimerKind::Alarm, false, || true, no_claim).unwrap());
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Countdown, false, || true, no_claim).is_err());
        std::fs::write(&path, &external).unwrap();
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Alarm, false, || true, no_claim).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), external);
        std::fs::write(&path, &original).unwrap();
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Alarm, false, || true, || {
            std::fs::write(&path, &external).unwrap();
            true
        }).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), external);
        let unchanged = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(unchanged.generation, before.generation);
        assert!(!unchanged.paused);

        std::fs::write(&path, &original).unwrap();
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Alarm, false, || true, || true).unwrap());
        let paused = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(paused.paused);
        assert_eq!(paused.generation, before.generation + 1);
        assert_eq!(paused.start_ts, before.start_ts);
        assert_eq!(timer::session_heap_generation_for_test(id), None);
        timer::fire_session_timer_for_test(id, before.generation);
        timer::fire_session_timer_for_test(id, paused.generation);
        let still_paused = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(still_paused, paused);
        assert!(session.try_completion_messages(CompletionRead::Drain).unwrap().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), original);

        assert!(session.set_timer_paused_if(id, paused.generation, TimerKind::Alarm, true, || true, || true).unwrap());
        let resumed = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(!resumed.paused);
        assert_eq!(resumed.start_ts, paused.start_ts);
        assert_eq!(timer::session_heap_generation_for_test(id), Some(resumed.generation));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(session.set_timer_paused_if(id, resumed.generation, TimerKind::Alarm, false, || true, || true).unwrap());
        session.shutdown().unwrap();

        let next = TimerSession::start(root, Arc::new(|| {})).unwrap();
        next.restore_alarms().unwrap();
        let restored = next.rows().into_iter().find(|row| row.label == "pause target").unwrap();
        assert!(!restored.paused);
        assert_eq!(restored.start_ts, before.start_ts);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        timer::fire_session_timer_for_test(restored.id, restored.generation);
        assert!(!next.set_timer_paused_if(restored.id, restored.generation, TimerKind::Alarm, false, || true, no_claim).unwrap());
        timer::fire_session_timer_for_test(restored.id, restored.generation);
        assert_eq!(next.try_completion_messages(CompletionRead::Drain).unwrap(), ["Alarm triggered: pause target"]);
        next.shutdown().unwrap();
    }

    #[test]
    fn alarm_persists_restores_and_failed_cancel_keeps_exact_bytes_and_entry() {
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let first = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        std::fs::write(dir.path().join("alarms.json"), b" \r\n").unwrap();
        first.restore_alarms().unwrap();
        let id = first.start_alarm("1d 12:00", "saved", "None").unwrap();
        first.start_alarm("1d 13:00", "untouched", "None").unwrap();
        let path = dir.path().join("alarms.json");
        let saved = std::fs::read(&path).unwrap();
        first.shutdown().unwrap();
        assert!(
            !crate::plugins::timer::ACTIVE_TIMERS
                .lock()
                .unwrap()
                .contains_key(&id)
        );
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        let second = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        second.restore_alarms().unwrap();
        assert!(second.restore_alarms().is_err());
        let row = second
            .rows()
            .into_iter()
            .find(|row| row.label == "saved")
            .unwrap();
        let still_live = || second.rows().into_iter().any(|current| {
            current.id == row.id && current.generation == row.generation
        });
        assert!(!second.cancel_if(row.id, row.generation.wrapping_add(1), || true, || {
            panic!("stale alarm receipt attempted to claim the write")
        }).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert!(still_live());

        for replacement in [b"[]".as_slice(), b"{broken".as_slice()] {
            std::fs::write(&path, replacement).unwrap();
            assert!(second.cancel_if(row.id, row.generation, || true, || {
                panic!("changed alarm file attempted to claim the write")
            }).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), replacement);
            assert!(still_live());
        }
        std::fs::write(&path, &saved).unwrap();
        assert!(second.cancel_if(row.id, row.generation, || false, || {
            panic!("revoked alarm receipt attempted to claim the write")
        }).is_err());
        assert!(second.cancel_if(row.id, row.generation, || true, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert!(still_live());

        let claims = std::cell::Cell::new(0);
        assert!(second.cancel_if(row.id, row.generation, || true, || {
            claims.set(claims.get() + 1);
            true
        }).unwrap());
        assert_eq!(claims.get(), 1);
        assert!(!still_live());
        let committed = std::fs::read(&path).unwrap();
        second.shutdown().unwrap();

        let third = TimerSession::start(root, Arc::new(|| {})).unwrap();
        third.restore_alarms().unwrap();
        let restored = third.rows();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].label, "untouched");
        assert_eq!(std::fs::read(&path).unwrap(), committed);
        third.shutdown().unwrap();
    }
}
