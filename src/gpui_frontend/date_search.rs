//! Provenance-bound Date Arithmetic Search result admission.
use super::{LauncherResultActivationOrigin, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
use multi_launcher::actions::Action;
use multi_launcher::commands::{
    ActivationSource, ClipboardCommand, Command, DialogCommand, parse_action,
};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::date_arithmetic::DateArithmeticPlugin;
use std::collections::{HashMap, HashSet};

/// The stock command catalog advertises Studio with a different label and
/// description from the live `date studio` search result.
pub(super) fn is_cached_studio_action(action: &Action) -> bool {
    action.action == "date:studio"
        && DateArithmeticPlugin.commands().iter().any(|candidate| candidate == action)
}

pub(super) fn cached_studio_current(
    action: &Action,
    commands: &[Action],
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
    pending: Option<multi_launcher::settings::PluginMembershipTarget>,
) -> bool {
    pending.is_none_or(|target| target.id() != "date_arithmetic")
        && enabled.is_none_or(|plugins| plugins.contains("date_arithmetic"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "date_arithmetic")
        && is_cached_studio_action(action)
        && commands.contains(action)
}

pub(super) fn studio_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) && matches!(&result.origin, LauncherResultOrigin::Provider(name)
            if current_studio(name, query, &result.action, enabled, capabilities))
}

// The Studio opener is a provider-owned dialog, never an inline Copy/diagnostic.
pub(super) fn current_studio(
    name: &str,
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    name == "date_arithmetic"
        && action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::Dialog(DialogCommand::DateTimeStudio))
        )
        && super::search_providers::search_routed(
            [&DateArithmeticPlugin as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(provider, row)| provider == name && row == *action)
}

/// Studio is an exact constant opener. Check the effective query before calling
/// the provider so no date expression is evaluated during admission.
fn gesture_published_studio(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, capabilities: Option<&HashMap<String, Vec<String>>>,
    pending: Option<multi_launcher::settings::PluginMembershipTarget>) -> bool {
    if pending.is_some_and(|target| target.id() == "date_arithmetic") { return false; }
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    if !effective.trim().eq_ignore_ascii_case("date studio") { return false; }
    results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "date_arithmetic")
        && row.action.action == "date:studio" && row.action.args.is_none()
        && current_studio("date_arithmetic", &effective, &row.action, enabled, capabilities)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DateRoute {
    Copy(String),
    Diagnostic(String),
}

pub(super) fn classify(name: &str, action: &Action) -> Option<DateRoute> {
    if name != "date_arithmetic" || action.args.is_some() || action.desc != "Date Arithmetic" {
        return None;
    }
    if let Some(message) = action.action.strip_prefix("noop:") {
        return (!message.is_empty() && action.label == message)
            .then(|| DateRoute::Diagnostic(message.to_owned()));
    }
    match parse_action(action).ok()? {
        Command::Clipboard(ClipboardCommand::SetText { text })
            if action.action == format!("clipboard:{text}") =>
        {
            Some(DateRoute::Copy(text))
        }
        _ => None,
    }
}

/// The published row owns the reference time used to calculate its value.
/// Re-running the provider here could change a relative date at midnight.
fn gesture_published_copy(
    results: &super::LauncherSearchResults, query: &str, action: &Action, generation: u64,
    enabled: Option<&HashSet<String>>, capabilities: Option<&HashMap<String, Vec<String>>>,
    pending: Option<multi_launcher::settings::PluginMembershipTarget>,
) -> Option<String> {
    if pending.is_some_and(|target| target.id() == "date_arithmetic")
        || enabled.is_some_and(|enabled| !enabled.contains("date_arithmetic"))
        || !multi_launcher::settings::provider_search_capability_enabled(capabilities, "date_arithmetic")
    { return None; }
    let row = results.resolve_result(generation, 0, query)?;
    let (effective, _) = multi_launcher::common::query::split_action_filters(query);
    if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "date_arithmetic")
        || row.action != *action
        || !multi_launcher::actions::search::date_resolved_postfilter_bypass(&effective, &row.action.action)
    { return None; }
    let DateRoute::Copy(text) = classify("date_arithmetic", &row.action)? else { return None; };
    (!text.is_empty() && !text.contains('\0')).then_some(text)
}

impl super::RootWindow {
    pub(super) fn date_gesture_studio_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &super::App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_published_studio(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(), self.plugin_membership_pending)
    }
    pub(super) fn date_gesture_copy_current(
        &self, query: &str, action: &Action, generation: u64, cx: &super::Context<Self>,
    ) -> Option<String> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query { return None; }
        gesture_published_copy(&self.launcher_results, query, action, generation, self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(), self.plugin_membership_pending)
    }
}

#[cfg(test)]
mod tests {
    use super::{DateRoute, cached_studio_current, classify, gesture_published_copy, gesture_published_studio};
    use multi_launcher::{plugin::Plugin, plugins::date_arithmetic::DateArithmeticPlugin};
    use std::collections::{HashMap, HashSet};

    #[::core::prelude::v1::test]
    fn cached_studio_requires_exact_stock_catalog_and_enabled_owner() {
        use multi_launcher::settings::{PluginMembershipTarget, StatelessPlugin};
        let commands = DateArithmeticPlugin.commands();
        let studio = commands.iter().find(|row| row.action == "date:studio").unwrap();
        assert!(cached_studio_current(studio, &commands, None, None, None));
        assert!(!cached_studio_current(studio, &[], None, None, None));
        assert!(!cached_studio_current(studio, &commands, Some(&HashSet::new()), None, None));
        let caps = HashMap::from([("date_arithmetic".into(), Vec::new())]);
        assert!(!cached_studio_current(studio, &commands, None, Some(&caps), None));
        assert!(!cached_studio_current(studio, &commands, None, None,
            Some(PluginMembershipTarget::Stateless(StatelessPlugin::DateArithmetic))));
        assert!(cached_studio_current(studio, &commands, None, None, Some(PluginMembershipTarget::Diff)));
        let mut forged = studio.clone();
        forged.label.push('!');
        assert!(!cached_studio_current(&forged, &[forged.clone()], None, None, None));
        let live = DateArithmeticPlugin.search("date studio").remove(0);
        assert!(!cached_studio_current(&live, &[live.clone()], None, None, None));
    }

    #[::core::prelude::v1::test]
    fn gesture_studio_requires_exact_first_stock_row_and_effective_query() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::settings::{PluginMembershipTarget, StatelessPlugin};
        for query in ["date studio", "  Date Studio\t", "kind:date date studio"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult {
                action: DateArithmeticPlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("date_arithmetic".into()),
                display_label: None, hide_description: false,
            };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 3;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_published_studio(&results, query, &row, 3, None, None, None));
            assert!(!gesture_published_studio(&results, query, &row, 2, None, None, None));
            assert!(!gesture_published_studio(&results, "date studio + 1 day", &row, 3, None, None, None));
            assert!(!gesture_published_studio(&results, query, &row, 3, Some(&HashSet::new()), None, None));
            let caps = HashMap::from([("date_arithmetic".into(), Vec::new())]);
            assert!(!gesture_published_studio(&results, query, &row, 3, None, Some(&caps), None));
            assert!(!gesture_published_studio(&results, query, &row, 3, None, None,
                Some(PluginMembershipTarget::Stateless(StatelessPlugin::DateArithmetic))));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_published_studio(&results, query, &forged, 3, None, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_published_studio(&results, query, &forged, 3, None, None, None));
            forged = row.clone();
            forged.action.args = Some("extra".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_published_studio(&results, query, &forged, 3, None, None, None));
            forged = row.clone();
            forged.action.label = "Forged".into();
            results.actions[0] = forged.clone();
            assert!(!gesture_published_studio(&results, query, &forged, 3, None, None, None));
        }
    }

    #[test]
    fn gesture_copy_uses_the_published_reference_and_exact_first_row() {
        use super::super::{LauncherResultOrigin, LauncherSearchResults};
        use multi_launcher::settings::{PluginMembershipTarget, StatelessPlugin};
        let query = "date today + 1 day";
        let reference = |day| chrono::NaiveDate::from_ymd_opt(2026, 10, day).unwrap().and_hms_opt(12, 0, 0).unwrap();
        let plugin = DateArithmeticPlugin;
        let row = plugin.search_with_reference(query, reference(5)).remove(0);
        let tomorrow = plugin.search_with_reference(query, reference(6)).remove(0);
        assert_ne!(row, tomorrow);
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions(query.into(), vec![row.clone(), tomorrow.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider("date_arithmetic".into());
        results.actions[1].origin = LauncherResultOrigin::Provider("date_arithmetic".into());
        let generation = results.generation;
        let enabled = HashSet::from(["date_arithmetic".to_owned()]);
        let denied = HashMap::from([("date_arithmetic".to_owned(), Vec::new())]);
        assert_eq!(gesture_published_copy(&results, query, &row, generation, Some(&enabled), None, None).as_deref(), Some("2026-10-06"));
        assert!(gesture_published_copy(&results, query, &tomorrow, generation, None, None, None).is_none());
        assert!(gesture_published_copy(&results, query, &row, generation + 1, None, None, None).is_none());
        assert!(gesture_published_copy(&results, "date tomorrow", &row, generation, None, None, None).is_none());
        assert!(gesture_published_copy(&results, query, &row, generation, Some(&HashSet::new()), None, None).is_none());
        assert!(gesture_published_copy(&results, query, &row, generation, None, Some(&denied), None).is_none());
        assert!(gesture_published_copy(&results, query, &row, generation, None, None,
            Some(PluginMembershipTarget::Stateless(StatelessPlugin::DateArithmetic))).is_none());
        results.actions[0].origin = LauncherResultOrigin::Provider("other".into());
        assert!(gesture_published_copy(&results, query, &row, generation, None, None, None).is_none());
        for query in ["date studio", "date invalid input"] {
            let row = plugin.search_with_reference(query, reference(5)).remove(0);
            results.replace_test_actions(query.into(), vec![row.clone()], Default::default(), 10);
            results.actions[0].origin = LauncherResultOrigin::Provider("date_arithmetic".into());
            assert!(gesture_published_copy(&results, query, &row, results.generation, None, None, None).is_none());
        }
    }

    #[test]
    fn published_date_result_keeps_exact_payload_and_origin() {
        let query = "date days between 2026-10-05 and 2026-12-25";
        let now = chrono::NaiveDate::from_ymd_opt(2026, 10, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let action = DateArithmeticPlugin
            .search_with_reference(query, now)
            .remove(0);
        assert_eq!(action.action, "clipboard:81 days");
        assert_eq!(
            classify("date_arithmetic", &action),
            Some(DateRoute::Copy("81 days".into()))
        );
        assert!(classify("other", &action).is_none());
        let mut altered = action.clone();
        altered.args = Some(String::new());
        assert!(classify("date_arithmetic", &altered).is_none());
        let bad = DateArithmeticPlugin.search("date invalid input").remove(0);
        assert!(matches!(
            classify("date_arithmetic", &bad),
            Some(DateRoute::Diagnostic(_))
        ));
    }
}
