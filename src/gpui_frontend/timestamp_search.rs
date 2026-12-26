//! Stock Timestamp Search projection and clipboard result admission.
use multi_launcher::actions::Action;
use multi_launcher::commands::{ClipboardCommand, Command, parse_action};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::timestamp::TimestampPlugin;
use std::collections::{HashMap, HashSet};
use multi_launcher::settings::PluginMembershipTarget;

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::Timestamp)
        && enabled.is_none_or(|set| set.contains(PluginMembershipTarget::Timestamp.id()))
}

impl super::RootWindow {
    pub(super) fn timestamp_direct_current(&self, query: &str, action: &Action) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            && is_current(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

pub(super) fn classify(name: &str, action: &Action) -> Option<String> {
    if name != "timestamp" || action.args.is_some()
        || !matches!(action.desc.as_str(), "Timestamp" | "Midnight TS")
    {
        return None;
    }
    match parse_action(action).ok()? {
        Command::Clipboard(ClipboardCommand::SetText { text })
            if action.label == text && !text.contains('\0')
                && action.action.strip_prefix("clipboard:") == Some(text.as_str()) => Some(text),
        _ => None,
    }
}

/// Compare the entire stock row after applying the same routing and capability
/// filters used at publication. Timestamp conversion uses the local timezone.
pub(super) fn is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    classify("timestamp", action).is_some()
        && super::search_providers::search_routed(
            [&TimestampPlugin as &dyn Plugin], query, enabled, caps,
        ).iter().any(|(name, row)| name == "timestamp" && row == action)
}

/// Gesture Copy accepts only the actual first published Timestamp result.
pub(super) fn gesture_copy(
    query: &str, result: &super::LauncherSearchResult, rank: usize,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
    pending: Option<PluginMembershipTarget>,
) -> Option<String> {
    if rank != 0 || !matches!(&result.origin, super::LauncherResultOrigin::Provider(name) if name == "timestamp")
        || !membership_enabled(enabled, pending) || !is_current(query, &result.action, enabled, caps)
    { return None; }
    classify("timestamp", &result.action)
}

impl super::RootWindow {
    pub(super) fn timestamp_gesture_copy_current(
        &self, query: &str, action: &Action, generation: u64, cx: &super::Context<Self>,
    ) -> Option<String> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) {
            return None;
        }
        let result = self.launcher_results.resolve_result(generation, 0, query)?;
        if result.action != *action { return None; }
        gesture_copy(query, &result, 0, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
            self.plugin_membership_pending)
    }
}

#[cfg(test)]
mod tests {
    use super::{classify, is_current, membership_enabled, PluginMembershipTarget};
    use chrono::{Local, TimeZone};
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::timestamp::TimestampPlugin;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn gesture_copy_requires_the_exact_first_timestamp_row_and_enabled_membership() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult};
        let query = "tsm 01:02:03.456";
        let mut result = LauncherSearchResult {
            action: TimestampPlugin.search(query).remove(0),
            origin: LauncherResultOrigin::Provider("timestamp".into()),
            display_label: None, hide_description: false,
        };
        assert_eq!(super::gesture_copy(query, &result, 0, None, None, None).as_deref(), Some("3723456"));
        assert!(super::gesture_copy(query, &result, 1, None, None, None).is_none());
        assert!(super::gesture_copy("tsm 01:02:04", &result, 0, None, None, None).is_none());
        assert!(super::gesture_copy(query, &result, 0, Some(&HashSet::new()), None, None).is_none());
        assert!(super::gesture_copy(query, &result, 0, None, None, Some(PluginMembershipTarget::Timestamp)).is_none());
        let caps = HashMap::from([("timestamp".to_owned(), Vec::new())]);
        assert!(super::gesture_copy(query, &result, 0, None, Some(&caps), None).is_none());
        result.origin = LauncherResultOrigin::Provider("other".into());
        assert!(super::gesture_copy(query, &result, 0, None, None, None).is_none());
        result.origin = LauncherResultOrigin::Provider("timestamp".into());
        result.action.args = Some("forged".into());
        assert!(super::gesture_copy(query, &result, 0, None, None, None).is_none());
    }

    #[test]
    fn pending_timestamp_membership_fences_only_its_stock_rows() {
        let enabled = HashSet::from(["timestamp".to_owned(), "ip".to_owned()]);
        let row = TimestampPlugin.search("tsm 01:02:03.456").remove(0);
        assert!(membership_enabled(Some(&enabled), None) && is_current("tsm 01:02:03.456", &row, Some(&enabled), None));
        assert!(!membership_enabled(Some(&enabled), Some(PluginMembershipTarget::Timestamp)));
        assert!(!membership_enabled(None, Some(PluginMembershipTarget::Timestamp)));
        assert!(membership_enabled(Some(&enabled), Some(PluginMembershipTarget::Ip)));
        assert!(!membership_enabled(Some(&HashSet::new()), None));
        assert!(membership_enabled(Some(&enabled), None));
        assert!(!is_current("tsm 01:02:04", &row, Some(&enabled), None));
    }

    #[test]
    fn stock_timestamp_and_midnight_conversions_are_preserved() {
        let local = |seconds| Local.timestamp_opt(seconds, 0).single().unwrap()
            .format("%Y-%m-%d %H:%M:%S").to_string();
        for (query, expected) in [
            ("ts 0".to_owned(), local(0)),
            ("TS 1700000000123".to_owned(), local(1_700_000_000)),
            ("tsm 3723456".to_owned(), "01:02:03".into()),
            ("tsm 86399999".to_owned(), "23:59:59".into()),
            ("tsm 00:00".to_owned(), "0".into()),
            ("tsm 01:02:03.456".to_owned(), "3723456".into()),
            ("tsm 2024-01-02 01:02:03.456".to_owned(), "3723456".into()),
            ("tsm 86400000".to_owned(), local(86_400)),
        ] {
            let row = TimestampPlugin.search(&query).remove(0);
            assert_eq!(classify("timestamp", &row).as_deref(), Some(expected.as_str()));
            assert!(is_current(&query, &row, None, None));
        }
        let date = "2024-01-02 01:02:03";
        let naive = chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S").unwrap();
        if let Some(local_date) = Local.from_local_datetime(&naive).single() {
            let row = TimestampPlugin.search(&format!("ts {date}")).remove(0);
            assert_eq!(classify("timestamp", &row), Some(local_date.timestamp().to_string()));
        }
    }

    #[test]
    fn rejects_malformed_stale_forged_and_disabled_rows() {
        for query in ["ts ", "ts invalid", "tsm -1", "tsm 25:00", "tsm invalid"] {
            assert!(TimestampPlugin.search(query).is_empty(), "{query}");
        }
        // The minimum signed integer must be handled without overflow.
        let _ = TimestampPlugin.search("ts -9223372036854775808");
        let query = "tsm 01:02:03.456";
        let row = TimestampPlugin.search(query).remove(0);
        assert!(classify("other", &row).is_none());
        assert!(!is_current("tsm 01:02:04", &row, None, None));
        assert!(!is_current(query, &row, Some(&HashSet::new()), None));
        let enabled = HashSet::from(["timestamp".to_owned()]);
        let caps = HashMap::from([("timestamp".to_owned(), Vec::new())]);
        assert!(!is_current(query, &row, Some(&enabled), Some(&caps)));
        let mut forged = row.clone();
        forged.args = Some(String::new());
        assert!(!is_current(query, &forged, None, None));
        forged = row;
        forged.label.push('!');
        assert!(classify("timestamp", &forged).is_none());
    }
}
