//! Checked projection of the existing asynchronous Missing provider.
use super::*;
use std::future::Future;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::missing::{MissingFrontend, MissingProjection, MissingRowSource, MissingStatus};

const RECHECKING: &str = "Missing-target results expired or changed; checking again.";
const ACTION_HINT: &str = "Open actions to edit or repair this missing application.";

fn set_missing_status(error: &mut Option<String>, message: Option<&str>) {
    if matches!(error.as_deref(), None | Some(RECHECKING | ACTION_HINT)) {
        *error = message.map(str::to_owned);
    }
}

pub(super) fn show_action_hint(error: &mut Option<String>) {
    set_missing_status(error, Some(ACTION_HINT));
}

fn settle_recheck(error: &mut Option<String>, status: &MissingStatus) {
    if *status != MissingStatus::Checking {
        set_missing_status(error, None);
    }
}

#[derive(Default)]
pub(super) struct Owner {
    frontend: Option<MissingFrontend>,
    wake: Arc<HashWakeSignal>,
    watching: bool,
    projection: Option<(String, u64, Arc<MissingProjection>)>,
    epoch: Arc<AtomicU64>,
}
impl Drop for Owner { fn drop(&mut self) { self.wake.close(); } }

struct Rows<'a>(&'a MissingProjection);
impl Plugin for Rows<'_> {
    fn name(&self) -> &str { "missing" }
    fn description(&self) -> &str { "Check saved entries for missing targets" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn search(&self, _: &str) -> Vec<Action> { self.0.rows.iter().map(|row| row.action.clone()).collect() }
}

pub(super) fn enabled(plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    plugins.is_none_or(|plugins| plugins.contains("missing"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "missing")
}
pub(super) fn query_is_missing(query: &str) -> bool {
    let (effective, _) = multi_launcher::common::query::split_action_filters(query);
    effective.trim().eq_ignore_ascii_case("check missing")
}

/// Missing checks start or consult an asynchronous filesystem owner. The
/// foreground metadata provider itself always returns no rows.
pub(super) fn retained_metadata(query: &str) -> Result<Vec<Action>, String> {
    if query.trim().eq_ignore_ascii_case("check missing") {
        Err("Missing check requires a terminal owner receipt".into())
    } else {
        Ok(Vec::new())
    }
}

pub(super) fn edit_command(action: &Action) -> Option<multi_launcher::commands::Command> {
    let external = external_launch::saved_external(action).or_else(|| {
        #[cfg(windows)] { external_launch::saved_shortcut(action) }
        #[cfg(not(windows))] { None }
    })?;
    Some(multi_launcher::commands::Command::External(external))
}

fn unique_custom_index(projection: &MissingProjection, actions: &[Action], action: &Action) -> Option<usize> {
    unique_custom_row(&projection.rows, actions, action)
}

fn clean_status(status: &MissingStatus) -> bool { *status == MissingStatus::NoIssues }

fn unique_custom_row(rows: &[multi_launcher::plugins::missing::MissingRow], actions: &[Action], action: &Action) -> Option<usize> {
    let mut matches = rows.iter().filter(|row| row.action == *action);
    let row = matches.next()?;
    if matches.next().is_some() { return None; }
    let MissingRowSource::Custom { index } = row.source else { return None; };
    let supported = external_launch::saved_external(action).is_some() || {
        #[cfg(windows)] { external_launch::saved_shortcut(action).is_some() }
        #[cfg(not(windows))] { false }
    };
    (actions.get(index) == Some(action) && actions.iter().filter(|row| *row == action).count() == 1
        && supported).then_some(index)
}

impl Owner {
    pub(super) fn epoch(&self) -> u64 { self.epoch.load(Ordering::Acquire) }

    pub(super) fn witness(&self) -> MembershipWitness {
        MembershipWitness { owner: self.epoch.clone(), expected: self.epoch() }
    }

    /// Invalidate receipts before dropping the frontend. Its worker is canceled
    /// and handed to the existing reaper by MissingPlugin's drop implementation.
    pub(super) fn retire(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.projection = None;
        self.wake.close();
        self.wake = Arc::default();
        self.watching = false;
        self.frontend = None;
    }

    pub(super) fn request(&mut self, root: &multi_launcher::platform::app_data::AppDataRoot, query: &str,
        revision: u64, actions: &[Action], plugins: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Vec<(String, Action)> {
        self.projection = None;
        if !enabled(plugins, caps) || !query_is_missing(query) { return Vec::new(); }
        let frontend = self.frontend.get_or_insert_with(|| {
            let wake = self.wake.clone();
            MissingFrontend::new(root, Arc::new(move || wake.notify()))
        });
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        let Some(projection) = frontend.request(&effective, Arc::new(actions.to_vec())) else { return Vec::new(); };
        let rows = search_providers::search_routed([&Rows(&projection) as &dyn Plugin], query, plugins, caps);
        self.projection = Some((query.to_owned(), revision, projection));
        rows
    }
    pub(super) fn row_index(&self, query: &str, revision: u64, actions: &[Action], action: &Action) -> Option<usize> {
        let (raw, issued, projection) = self.projection.as_ref()?;
        if raw != query || *issued != revision || projection.status != MissingStatus::Ready
            && projection.status != MissingStatus::Uncertain
            || !self.frontend.as_ref()?.is_current(projection, actions) { return None; }
        unique_custom_index(projection, actions, action)
    }
    pub(super) fn settle_recheck(&self, error: &mut Option<String>) {
        if let Some((_, _, projection)) = &self.projection {
            settle_recheck(error, &projection.status);
        }
    }
    pub(super) fn contains(&self, query: &str, revision: u64, action: &Action) -> bool {
        self.projection.as_ref().is_some_and(|(raw, issued, projection)| raw == query && *issued == revision
            && projection.rows.iter().any(|row| row.action == *action))
    }
    pub(super) fn invalidate(&self, query: &str, revision: u64, action: &Action) -> bool {
        self.projection.as_ref().is_some_and(|(raw, issued, projection)| raw == query && *issued == revision
            && projection.rows.iter().any(|row| row.action == *action)
            && self.frontend.as_ref().is_some_and(|frontend| frontend.invalidate(projection)))
    }
}

#[derive(Clone)]
pub(super) struct MembershipWitness { owner: Arc<AtomicU64>, expected: u64 }
impl MembershipWitness {
    pub(super) fn current(&self) -> bool { self.owner.load(Ordering::Acquire) == self.expected }
}

/// An independent scan retains its own frontend and exact canonical input.
pub(super) struct RadialProjection {
    frontend: Arc<MissingFrontend>,
    projection: Arc<MissingProjection>,
    query: String,
    revision: u64,
    actions: Arc<[Action]>,
    rows: Vec<(String, Action)>,
    membership: MembershipWitness,
}

#[derive(Clone, Copy)]
pub(super) enum RadialDispatch {
    Other,
    Reject,
    Edit(usize),
}

pub(super) fn radial_dispatch(row: &LauncherSearchResult, projection: Option<&RadialProjection>) -> RadialDispatch {
    if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "missing") {
        return RadialDispatch::Other;
    }
    match projection.and_then(|projection| projection.select(row)) {
        Some(index) => RadialDispatch::Edit(index),
        None => RadialDispatch::Reject,
    }
}

impl RadialProjection {
    pub(super) async fn project<F: Future<Output = ()>>(
        root: multi_launcher::platform::app_data::AppDataRoot,
        query: String, revision: u64, actions: Arc<[Action]>,
        plugins: Option<HashSet<String>>, caps: Option<HashMap<String, Vec<String>>>, membership: MembershipWitness,
        current: impl Fn() -> bool, tick: impl Fn() -> F,
    ) -> Result<Self, String> {
        let wake = Arc::new(HashWakeSignal::default());
        let signal = wake.clone();
        let frontend = Arc::new(MissingFrontend::new(&root, Arc::new(move || signal.notify())));
        let scan_actions = Arc::new(actions.to_vec());
        let effective = multi_launcher::common::query::split_action_filters(&query).0;
        loop {
            if !membership.current() || !current() { return Err("Missing request retired".into()); }
            let projection = frontend.request(&effective, scan_actions.clone())
                .ok_or_else(|| "Missing request unavailable".to_owned())?;
            if projection.status != MissingStatus::Checking {
                if projection.status == MissingStatus::Unavailable {
                    return Err("Missing scan unavailable".into());
                }
                let rows = search_providers::search_routed(
                    [&Rows(&projection) as &dyn Plugin], &query, plugins.as_ref(), caps.as_ref());
                if !membership.current() || !current() { return Err("Missing request retired".into()); }
                return Ok(Self { frontend, projection, query, revision, actions, rows, membership });
            }
            // A cancelled invocation must release the query slot even if a
            // filesystem scan has yet to publish its completion.
            let notification = wake.wait();
            let mut notification = std::pin::pin!(notification);
            loop {
                if !membership.current() || !current() { return Err("Missing request retired".into()); }
                let timer = tick();
                let mut timer = std::pin::pin!(timer);
                let notified = std::future::poll_fn(|cx| {
                    if let Poll::Ready(open) = notification.as_mut().poll(cx) {
                        return Poll::Ready(Some(open));
                    }
                    if timer.as_mut().poll(cx).is_ready() { return Poll::Ready(None); }
                    Poll::Pending
                }).await;
                match notified {
                    Some(true) => break,
                    Some(false) => return Err("Missing scan retired".into()),
                    None => {}
                }
            }
        }
    }

    pub(super) fn rows(&self) -> Vec<(String, Action)> { self.rows.clone() }

    pub(super) fn current(&self) -> bool {
        self.membership.current() && self.frontend.is_current(&self.projection, &self.actions)
    }

    pub(super) fn completed_clean(&self) -> bool {
        clean_status(&self.projection.status) && self.current()
    }

    pub(super) fn query_current(&self, root: &RootWindow, query: &str) -> bool {
        self.query == query && query_is_missing(query)
            && root.missing_search_enabled()
            && self.revision == root.search_catalog.canonical_revision
            && self.actions.as_ref() == root.search_catalog.canonical_saved.as_ref() && self.current()
    }

    pub(super) fn select(&self, row: &LauncherSearchResult) -> Option<usize> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "missing")
            || !matches!(self.projection.status, MissingStatus::Ready | MissingStatus::Uncertain)
            || !self.current() { return None; }
        unique_custom_index(&self.projection, &self.actions, &row.action)
    }

    pub(super) fn matches(&self, query: &str, revision: u64, actions: &[Action], action: &Action, index: usize) -> bool {
        self.query == query && self.revision == revision && self.actions.as_ref() == actions
            && self.current() && unique_custom_index(&self.projection, actions, action) == Some(index)
    }

    pub(super) fn invalidate(&self) { self.frontend.invalidate(&self.projection); }

    pub(super) fn root_matches(&self, root: &RootWindow, action: &Action, index: usize) -> bool {
        root.missing_search_enabled()
            && self.matches(&self.query, root.search_catalog.canonical_revision,
                &root.search_catalog.canonical_saved, action, index)
    }
}

impl RootWindow {
    /// Refresh only the still-present Search request. A new row requires a fresh user action.
    pub(super) fn recheck_expired_missing(&mut self, query: &str, cx: &mut Context<Self>) {
        if !self.missing_search_enabled() || self.restart_admission.is_fenced()
            || !query_is_missing(query) || self.query.read(cx).value().as_str() != query {
            return;
        }
        set_missing_status(&mut self.launcher_search_error, Some(RECHECKING));
        self.refresh_launcher_results_with_viewport(query.to_owned(), false, cx);
        cx.notify();
    }

    pub(super) fn missing_search_enabled(&self) -> bool {
        let effective = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        enabled(effective.as_deref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn missing_row_current(&self, query: &str, action: &Action, index: Option<usize>, epoch: u64) -> bool {
        index.is_some() && self.missing_search.epoch() == epoch && self.missing_row_index(query, action) == index
    }

    pub(super) fn start_missing_watch(&mut self, cx: &mut Context<Self>) {
        if self.missing_search.watching { return; }
        self.missing_search.watching = true;
        let wake = self.missing_search.wake.clone(); let membership = self.missing_search.witness();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while wake.wait().await {
                if root.update(cx, |root, cx| {
                    let query = root.query.read(cx).value().to_string();
                    if membership.current() && !root.restart_admission.is_fenced() && query_is_missing(&query)
                        && root.missing_search_enabled() {
                        root.refresh_launcher_results_with_viewport(query, false, cx); cx.notify();
                    }
                }).is_err() { break; }
            }
        }).detach();
    }
    pub(super) fn missing_row_index(&self, query: &str, action: &Action) -> Option<usize> {
        if !self.missing_search_enabled() { return None; }
        self.missing_search.row_index(query, self.search_catalog.canonical_revision, &self.search_catalog.canonical_saved, action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn missing_enter_hint_yields_to_recheck_and_disappears_with_the_row() {
        let mut error = None;
        show_action_hint(&mut error);
        assert_eq!(error.as_deref(), Some(ACTION_HINT));
        set_missing_status(&mut error, Some(RECHECKING));
        assert_eq!(error.as_deref(), Some(RECHECKING));
        settle_recheck(&mut error, &MissingStatus::NoIssues);
        assert_eq!(error, None);
        show_action_hint(&mut error);
        settle_recheck(&mut error, &MissingStatus::NoIssues);
        assert_eq!(error, None);
        error = Some("Other Search error".into());
        show_action_hint(&mut error);
        set_missing_status(&mut error, Some(RECHECKING));
        assert_eq!(error.as_deref(), Some("Other Search error"));
    }

    #[::core::prelude::v1::test]
    fn terminal_missing_scan_clears_only_its_own_recheck_message() {
        for status in [MissingStatus::Ready, MissingStatus::NoIssues, MissingStatus::Uncertain, MissingStatus::Unavailable] {
            let mut error = Some(RECHECKING.to_owned());
            settle_recheck(&mut error, &MissingStatus::Checking);
            assert_eq!(error.as_deref(), Some(RECHECKING));
            settle_recheck(&mut error, &status);
            assert_eq!(error, None);
            let mut unrelated = Some("Other Search error".to_owned());
            settle_recheck(&mut unrelated, &status);
            assert_eq!(unrelated.as_deref(), Some("Other Search error"));
        }
    }
    use multi_launcher::plugins::missing::MissingRow;

    #[::core::prelude::v1::test]
    fn membership_retirement_invalidates_scan_and_wake_before_reenable() {
        let mut owner = Owner::default();
        let old = owner.witness();
        let old_epoch = owner.epoch();
        let wake = owner.wake.clone();
        assert!(old.current());
        owner.retire();
        assert!(!old.current());
        assert_ne!(old_epoch, owner.epoch());
        assert!(wake.state.lock().unwrap().closed);
        assert!(!Arc::ptr_eq(&wake, &owner.wake));
        let renewed = owner.witness();
        assert!(renewed.current());
        owner.retire(); // acknowledgment or cancellation also revokes interim work
        assert!(!renewed.current());
        assert!(!old.current());
        assert!(owner.witness().current());
    }

    #[::core::prelude::v1::test]
    fn designer_empty_requires_completed_clean_scan() {
        assert!(clean_status(&MissingStatus::NoIssues));
        for status in [MissingStatus::Checking, MissingStatus::Unavailable, MissingStatus::Ready, MissingStatus::Uncertain] {
            assert!(!clean_status(&status));
        }
    }

    #[::core::prelude::v1::test]
    fn radial_missing_without_live_projection_rejects_dispatch() {
        let row = LauncherSearchResult {
            action: Action { label: "Missing".into(), desc: "App".into(), action: "gone.exe".into(), args: None },
            origin: LauncherResultOrigin::Provider("missing".into()),
            display_label: None,
            hide_description: false,
        };
        assert!(matches!(radial_dispatch(&row, None), RadialDispatch::Reject));
        let other = LauncherSearchResult { origin: LauncherResultOrigin::Provider("other".into()), ..row };
        assert!(matches!(radial_dispatch(&other, None), RadialDispatch::Other));
    }

    #[::core::prelude::v1::test]
    fn radial_missing_requires_unique_custom_saved_row() {
        let action = Action { label: "Missing".into(), desc: "App".into(),
            action: r"C:\fixture\gone.exe".into(), args: None };
        let custom = MissingRow { action: action.clone(), source: MissingRowSource::Custom { index: 0 } };
        let diagnostic = MissingRow { action: action.clone(), source: MissingRowSource::Diagnostic };
        assert_eq!(unique_custom_row(&[custom.clone()], &[action.clone()], &action), Some(0));
        assert_eq!(unique_custom_row(&[diagnostic], &[action.clone()], &action), None);
        assert_eq!(unique_custom_row(&[custom.clone(), custom.clone()], &[action.clone()], &action), None);
        let mut changed = action.clone();
        changed.action = r"C:\fixture\different.exe".into();
        assert_eq!(unique_custom_row(&[custom.clone()], &[changed], &action), None);
        assert_eq!(unique_custom_row(&[custom], &[action.clone(), action.clone()], &action), None);
    }
    #[::core::prelude::v1::test]
    fn missing_query_and_capability_require_exact_route() {
        assert!(super::query_is_missing("check missing"));
        assert!(super::query_is_missing("!id:other check missing"));
        assert!(!super::query_is_missing("-id:other check missing"));
        assert!(!super::query_is_missing("check miss"));
        assert!(!super::query_is_missing("check missing extra"));
        let enabled = std::collections::HashSet::from(["missing".to_owned()]);
        assert!(super::enabled(Some(&enabled), None));
        assert!(!super::enabled(Some(&std::collections::HashSet::new()), None));
        let caps = std::collections::HashMap::from([("missing".to_owned(), Vec::new())]);
        assert!(!super::enabled(Some(&enabled), Some(&caps)));
    }
}
