//! Checked projection of the existing asynchronous Missing provider.
use super::*;
use std::future::Future;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::missing::{MissingFrontend, MissingMaintenance, MissingProjection, MissingRowSource, MissingStatus};

const RECHECKING: &str = "Missing-target results expired or changed; checking again.";
const ACTION_HINT: &str = "Open actions to edit or repair this missing saved target.";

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
    removing: bool,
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

fn unique_saved_row(rows: &[multi_launcher::plugins::missing::MissingRow], actions: &[Action], action: &Action) -> Option<usize> {
    let mut matches = rows.iter().filter(|row| row.action == *action);
    let row = matches.next()?;
    if matches.next().is_some() { return None; }
    let MissingRowSource::Custom { index } = row.source else { return None; };
    (actions.get(index) == Some(action) && actions.iter().filter(|row| *row == action).count() == 1).then_some(index)
}

fn unique_repair_row(rows: &[multi_launcher::plugins::missing::MissingRow], actions: &[Action], action: &Action) -> Option<usize> {
    let index = unique_saved_row(rows, actions, action)?;
    std::path::Path::new(&action.action).is_absolute().then_some(index)
}

fn unique_custom_row(rows: &[multi_launcher::plugins::missing::MissingRow], actions: &[Action], action: &Action) -> Option<usize> {
    edit_command(action)?;
    unique_saved_row(rows, actions, action)
}

fn maintenance_target(projection: &MissingProjection, action: &Action) -> Option<MissingMaintenance> {
    let mut matching = projection.rows.iter().filter(|row| row.action == *action);
    let MissingRowSource::Maintenance(target) = &matching.next()?.source else { return None };
    matching.next().is_none().then(|| target.clone())
}

impl Owner {
    pub(super) fn maintenance_pending(&self) -> bool { self.removing }

    pub(super) fn epoch(&self) -> u64 { self.epoch.load(Ordering::Acquire) }

    pub(super) fn witness(&self) -> MembershipWitness {
        MembershipWitness { owner: self.epoch.clone(), expected: self.epoch() }
    }

    /// A Quick Tool can follow only this frontend's exact scan and inputs.
    /// `false` denotes an in-progress scan, `true` a current completed scan.
    pub(super) fn quick_tool_state(&self, witness: &MembershipWitness, query: &str,
        revision: u64, actions: &[Action]) -> Option<bool> {
        if !witness.current() || !Arc::ptr_eq(&witness.owner, &self.epoch) { return None; }
        let (raw, issued, projection) = self.projection.as_ref()?;
        if raw != query || *issued != revision || projection.custom_actions.as_slice() != actions { return None; }
        match &projection.status {
            MissingStatus::Checking => Some(false),
            MissingStatus::Unavailable => None,
            _ => self.frontend.as_ref()?.is_current(projection, actions).then_some(true),
        }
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
        unique_repair_row(&projection.rows, actions, action)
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
    fn missing_maintenance_enabled(&self, target: &MissingMaintenance) -> bool {
        let provider = match target {
            MissingMaintenance::Folder(_) => "folders",
            MissingMaintenance::Bookmark(_) => "bookmarks",
            MissingMaintenance::Favorite(_) => "favorites",
        };
        !self.missing_search.removing && self.missing_search_enabled()
            && !self.plugin_membership_uncertain && self.plugin_membership_pending.is_none()
            && !self.pending_search_save.pending_for(provider) && !self.pending_search_save.pending_for("missing")
            && self.enabled_plugins.as_ref().is_none_or(|set| set.contains(provider))
            && multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), provider)
            && !self.folder_authoring.busy() && !self.bookmark_authoring.busy()
            && !self.result_favorites.write_pending() && !self.external_drop.busy()
            && !self.external_launch.usage_repair_pending()
    }

    pub(super) fn activate_missing_row(
        &mut self, result: &LauncherSearchResult, query: &str, origin: LauncherResultActivationOrigin,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let LauncherResultOrigin::Missing { index, epoch } = &result.origin else { return };
        if !ordinary_result_activation_is_supported(origin, source) || self.restart_admission.is_fenced()
            || !self.missing_search_enabled() || self.query.read(cx).value().as_str() != query
            || window.has_active_prompt() || window.has_active_dialog(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx) { return; }
        if index.is_some() {
            if !self.missing_row_current(query, &result.action, *index, *epoch) {
                self.recheck_expired_missing(query, cx);
            } else {
                show_action_hint(&mut self.launcher_search_error);
            }
            cx.notify();
            return;
        }
        let Some((raw, revision, scan)) = &self.missing_search.projection else { return };
        let Some(target) = maintenance_target(scan, &result.action) else { return };
        if raw != query || *revision != self.search_catalog.canonical_revision
            || self.missing_search.epoch() != *epoch
            || !self.missing_search.frontend.as_ref().is_some_and(|owner|
                owner.is_current(scan, &self.search_catalog.canonical_saved))
        {
            self.recheck_expired_missing(query, cx);
            return;
        }
        if !self.missing_maintenance_enabled(&target) {
            self.launcher_search_error = Some("Saved entry unavailable. Check the provider and pending changes.".into());
            cx.notify();
            return;
        }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return };
        let visibility = self.root_visibility.clone();
        let visible = visibility.request_revision.load(Ordering::Acquire);
        let generation = self.launcher_results.generation;
        let membership = self.missing_search.witness();
        let scan = scan.clone();
        let query = query.to_owned();
        let action = result.action.clone();
        let root = cx.weak_entity();
        let first = std::cell::Cell::new(true);
        let focus = cx.focus_handle();
        let cancel = cx.focus_handle();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel.focus(window, cx); }
            let root = root.clone();
            let target = target.clone();
            let scan = scan.clone();
            let query = query.clone();
            let action = action.clone();
            let visibility = visibility.clone();
            let membership = membership.clone();
            let owner = focus.clone();
            dialog.title("Remove saved entry?")
                .child(div().track_focus(&focus).flex().flex_col().gap_2()
                    .child(Label::new(target.description()).whitespace_normal())
                    .child(Label::new("Only the saved entry will be removed."))
                    .child(div().flex().gap_2()
                        .child(Button::new("missing-cancel").label("Cancel").track_focus(&cancel)
                            .on_click(|_, window, cx| { window.close_dialog(cx); }))
                        .child(Button::new("missing-remove").label("Remove").on_click(move |_, window, cx| {
                            let _ = root.update(cx, |root, cx| {
                                if !window.has_active_dialog(cx) || !window.is_window_active() || window.has_active_prompt()
                                    || !owner.contains_focused(window, cx) || !membership.current()
                                    || root.native_window != Some(native) || current_foreground_identity() != Some(native.identity)
                                    || !json_utility::native_host_current(&visibility, visible, Some(native), false)
                                { return; }
                                window.close_dialog(cx);
                                if root.launcher_results.generation != generation || root.query.read(cx).value().as_str() != query
                                    || !root.missing_maintenance_enabled(&target)
                                    || !root.missing_search.projection.as_ref().is_some_and(|(raw, rev, current)|
                                        raw == &query && *rev == root.search_catalog.canonical_revision && Arc::ptr_eq(current, &scan))
                                {
                                    root.recheck_expired_missing(&query, cx);
                                    return;
                                }
                                let Some(permit) = root.restart_admission.admit() else { return };
                                root.missing_search.removing = true;
                                let path = root.app_data_root.path().to_path_buf();
                                let membership = membership.clone();
                                let visibility = visibility.clone();
                                let admission = root.restart_admission.clone();
                                let target = target.clone();
                                let task = cx.background_executor().spawn(async move {
                                    target.remove(&path, || membership.current() && !admission.is_fenced()
                                        && current_foreground_identity() == Some(native.identity)
                                        && json_utility::native_host_current(&visibility, visible, Some(native), false))
                                });
                                let query = query.clone();
                                let action = action.clone();
                                cx.spawn(async move |root, cx| {
                                    let _permit = permit;
                                    let result = task.await;
                                    let _ = root.update(cx, |root, cx| {
                                        root.missing_search.removing = false;
                                        root.missing_search.invalidate(&query, root.search_catalog.canonical_revision, &action);
                                        if root.query.read(cx).value().as_str() == query {
                                            root.recheck_expired_missing(&query, cx);
                                            if let Err(error) = result {
                                                root.launcher_search_error = Some(format!("Saved entry not removed: {error}"));
                                            }
                                        }
                                        cx.notify();
                                    });
                                }).detach();
                            });
                        }))))
        });
    }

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
                let accepted = root.update(cx, |root, cx| {
                    let query = root.query.read(cx).value().to_string();
                    if membership.current() && !root.restart_admission.is_fenced() && query_is_missing(&query)
                        && root.missing_search_enabled() {
                        let generation = root.launcher_results.generation;
                        let request = root.refresh_quick_tool_projection(
                            dashboard::ProjectionOwner::Missing, &query, generation, false, cx,
                        );
                        cx.notify();
                        request
                    } else { None }
                });
                let Ok(request) = accepted else { break; };
                if let Some(request) = request && let Some(root) = root.upgrade() {
                    let host = cx.update(|app| root.read(app).root_window);
                    if let Some(host) = host {
                        let _ = super::update_kit_window_content(host, &root, cx, |root, window, cx| {
                            root.deliver_quick_tool_projection(request, window, cx);
                        });
                    }
                }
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
    fn missing_repair_uses_absolute_saved_identity_without_launch_permission() {
        let dir = tempfile::tempdir().unwrap();
        for leaf in ["gone.txt", "gone-directory"] {
            let action = Action { label: "Missing".into(), desc: "Saved".into(),
                action: dir.path().join(leaf).to_string_lossy().into_owned(), args: None };
            let row = MissingRow { action: action.clone(), source: MissingRowSource::Custom { index: 0 } };
            let rows = std::slice::from_ref(&row);
            let saved = std::slice::from_ref(&action);
            assert_eq!(unique_repair_row(rows, saved, &action), Some(0));
            assert_eq!(unique_custom_row(rows, saved, &action), None);
            assert_eq!(unique_repair_row(rows, &[action.clone(), action.clone()], &action), None);
            let mut changed = action.clone();
            changed.args = Some("changed".to_owned());
            assert_eq!(unique_repair_row(rows, &[changed], &action), None);
        }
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
