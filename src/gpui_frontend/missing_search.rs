//! Checked projection of the existing asynchronous Missing provider.
use super::*;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::missing::{MissingFrontend, MissingProjection, MissingRowSource, MissingStatus};

#[derive(Default)]
pub(super) struct Owner {
    frontend: Option<MissingFrontend>,
    wake: Arc<HashWakeSignal>,
    watching: bool,
    projection: Option<(String, u64, Arc<MissingProjection>)>,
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

fn unique_custom_index(projection: &MissingProjection, actions: &[Action], action: &Action) -> Option<usize> {
    let mut matches = projection.rows.iter().filter(|row| row.action == *action);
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

impl RootWindow {
    pub(super) fn start_missing_watch(&mut self, cx: &mut Context<Self>) {
        if self.missing_search.watching { return; }
        self.missing_search.watching = true;
        let wake = self.missing_search.wake.clone(); let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            while wake.wait().await {
                if root.update(cx, |root, cx| {
                    let query = root.query.read(cx).value().to_string();
                    if !root.restart_admission.is_fenced() && query_is_missing(&query)
                        && enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()) {
                        root.refresh_launcher_results_with_viewport(query, false, cx); cx.notify();
                    }
                }).is_err() { break; }
            }
        }).detach();
    }
    pub(super) fn missing_row_index(&self, query: &str, action: &Action) -> Option<usize> {
        if self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "missing")
            || !enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) { return None; }
        self.missing_search.row_index(query, self.search_catalog.canonical_revision, &self.search_catalog.canonical_saved, action)
    }
}

#[cfg(test)]
mod tests {
    #[test]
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
