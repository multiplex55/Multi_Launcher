//! Provenance-bound inline Unit Convert results.
use multi_launcher::actions::Action;
use multi_launcher::commands::{ClipboardCommand, Command, parse_action};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum UnitRoute {
    Copy(String),
    Diagnostic(String),
}

pub(super) fn classify(name: &str, action: &Action) -> Option<UnitRoute> {
    if name != "unit_convert" || action.args.is_some() {
        return None;
    }
    if let Some(message) = action.action.strip_prefix("noop:") {
        return (action.desc == "Unit convert" && !message.is_empty() && action.label == message)
            .then(|| UnitRoute::Diagnostic(message.to_owned()));
    }
    if !matches!(
        action.desc.as_str(),
        "Unit convert" | "Approximate unit conversion"
    ) {
        return None;
    }
    match parse_action(action).ok()? {
        Command::Clipboard(ClipboardCommand::SetText { text })
            if action.action.strip_prefix("clipboard:") == Some(text.as_str()) =>
        {
            Some(UnitRoute::Copy(text))
        }
        _ => None,
    }
}

pub(super) fn is_current(
    query: &str,
    action: &Action,
    enabled: Option<&std::collections::HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> bool {
    let plugin = multi_launcher::plugins::unit_convert::UnitConvertPlugin;
    super::search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        caps,
    )
    .iter()
    .any(|(name, row)| name == "unit_convert" && row == action)
}

/// Admit only a current, published Unit Convert copy row. Diagnostics remain
/// available to ordinary activation and never enter the Gesture copy path.
fn gesture_copy(
    query: &str, result: &super::LauncherSearchResult,
    enabled: Option<&std::collections::HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Option<String> {
    if !matches!(&result.origin, super::LauncherResultOrigin::Provider(name) if name == "unit_convert")
        || !is_current(query, &result.action, enabled, caps) { return None; }
    let UnitRoute::Copy(text) = classify("unit_convert", &result.action)? else { return None; };
    (!text.contains('\0')).then_some(text)
}

fn gesture_published_copy(
    results: &super::LauncherSearchResults, query: &str, action: &Action, generation: u64,
    enabled: Option<&std::collections::HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Option<String> {
    let row = results.resolve_result(generation, 0, query)?;
    if row.action != *action { return None; }
    gesture_copy(query, &row, enabled, caps)
}

impl super::RootWindow {
    pub(super) fn unit_gesture_copy_current(
        &self, query: &str, action: &Action, generation: u64, cx: &super::Context<Self>,
    ) -> Option<String> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
        if self.query.read(cx).value().as_str() != query { return None; }
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        gesture_published_copy(&self.launcher_results, query, action, generation, effective.as_deref(), self.enabled_capabilities.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::{UnitRoute, classify, gesture_published_copy};
    use multi_launcher::{plugin::Plugin, plugins::unit_convert::UnitConvertPlugin};

    #[test]
    fn unit_rows_preserve_case_approximation_and_diagnostics() {
        let plugin = UnitConvertPlugin;
        let exact = plugin.search("CONVERT 1 MB to Mb").remove(0);
        assert_eq!(
            classify("unit_convert", &exact),
            Some(UnitRoute::Copy("8 Mb".into()))
        );
        assert!(classify("base_convert", &exact).is_none());
        let approximate = plugin.search("conv 1 month to day").remove(0);
        assert_eq!(approximate.desc, "Approximate unit conversion");
        assert_eq!(
            classify("unit_convert", &approximate),
            Some(UnitRoute::Copy("30 day".into()))
        );
        let diagnostic = plugin.search("conv 3 km to kg").remove(0);
        assert!(matches!(
            classify("unit_convert", &diagnostic),
            Some(UnitRoute::Diagnostic(_))
        ));
        let mut altered = diagnostic.clone();
        altered.label.push('!');
        assert!(classify("unit_convert", &altered).is_none());
        altered = exact;
        altered.args = Some(String::new());
        assert!(classify("unit_convert", &altered).is_none());
    }

    #[test]
    fn gesture_copy_requires_exact_first_enabled_unit_row() {
        use super::super::{LauncherResultOrigin, LauncherSearchResults};
        use std::collections::{HashMap, HashSet};
        let plugin = UnitConvertPlugin;
        let enabled = HashSet::from(["unit_convert".to_owned()]);
        let disabled = HashMap::from([("unit_convert".to_owned(), Vec::new())]);
        for (query, expected) in [("CONVERT 1 MB to Mb", "8 Mb"), ("conv 1 month to day", "30 day")] {
            let row = plugin.search(query).remove(0);
            let mut results = LauncherSearchResults::default();
            results.replace_test_actions(query.into(), vec![row.clone(), row.clone()], Default::default(), 10);
            results.actions[0].origin = LauncherResultOrigin::Provider("unit_convert".into());
            results.actions[1].origin = LauncherResultOrigin::Provider("unit_convert".into());
            let generation = results.generation;
            assert_eq!(gesture_published_copy(&results, query, &row, generation, Some(&enabled), None).as_deref(), Some(expected));
            assert!(gesture_published_copy(&results, query, &row, generation, Some(&enabled), Some(&disabled)).is_none());
            assert!(gesture_published_copy(&results, query, &row, generation, Some(&HashSet::new()), None).is_none());
            assert!(gesture_published_copy(&results, "different", &row, generation, None, None).is_none());
            assert!(gesture_published_copy(&results, query, &row, generation.wrapping_add(1), None, None).is_none());
            results.actions[0].origin = LauncherResultOrigin::Provider("base_convert".into());
            assert!(gesture_published_copy(&results, query, &row, generation, None, None).is_none());
            let mut forged = row.clone();
            forged.label.push('!');
            results.actions[0].origin = LauncherResultOrigin::Provider("unit_convert".into());
            results.actions[0].action = forged.clone();
            assert!(gesture_published_copy(&results, query, &forged, generation, None, None).is_none());
        }
        let query = "conv 3 km to kg";
        let row = plugin.search(query).remove(0);
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions(query.into(), vec![row.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Provider("unit_convert".into());
        assert!(gesture_published_copy(&results, query, &row, results.generation, None, None).is_none());
    }
}
