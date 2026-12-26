//! Provenance-bound Base Convert clipboard result admission.
use multi_launcher::actions::Action;
use multi_launcher::commands::{ClipboardCommand, Command, parse_action};

pub(super) fn classify(name: &str, action: &Action) -> Option<String> {
    if name != "base_convert" || action.desc != "Base Convert" || action.args.is_some() {
        return None;
    }
    match parse_action(action).ok()? {
        Command::Clipboard(ClipboardCommand::SetText { text })
            if action.action.strip_prefix("clipboard:") == Some(text.as_str()) =>
        {
            #[cfg(windows)]
            if text.contains('\0') {
                return None;
            }
            Some(text)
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
    let plugin = multi_launcher::plugins::base_convert::BaseConvertPlugin;
    super::search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        caps,
    )
    .iter()
    .any(|(name, row)| name == "base_convert" && row == action)
}

fn gesture_published_copy(
    results: &super::LauncherSearchResults, query: &str, action: &Action, generation: u64,
    enabled: Option<&std::collections::HashSet<String>>,
    caps: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> Option<String> {
    let row = results.resolve_result(generation, 0, query)?;
    if !matches!(&row.origin, super::LauncherResultOrigin::Provider(name) if name == "base_convert")
        || row.action != *action { return None; }
    let text = classify("base_convert", action)?;
    // Literal spaces and Unicode belong to the conversion. Native text cannot
    // represent a NUL, and reserved clipboard commands never classify as text.
    (!text.contains('\0') && is_current(query, action, enabled, caps)).then_some(text)
}

impl super::RootWindow {
    pub(super) fn base_gesture_copy_current(
        &self, query: &str, action: &Action, generation: u64, cx: &super::Context<Self>,
    ) -> Option<String> {
        if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || self.query.read(cx).value().as_str() != query { return None; }
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        gesture_published_copy(&self.launcher_results, query, action, generation, effective.as_deref(), self.enabled_capabilities.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::{classify, gesture_published_copy};
    use multi_launcher::{
        actions::Action, plugin::Plugin, plugins::base_convert::BaseConvertPlugin,
    };

    #[test]
    fn base_convert_copies_exact_payload_but_refuses_reserved_commands() {
        let plugin = BaseConvertPlugin;
        for (query, expected) in [
            ("conv 255 dec to hex", "ff"),
            ("convert 4869c3a9 hex to text", "Hié"),
            ("CONVERT 20436166c3a920 hex to text", " Café "),
            ("conv 636f70793a6e6f7065 hex to text", "copy:nope"),
        ] {
            let action = plugin.search(query).remove(0);
            assert_eq!(classify("base_convert", &action).as_deref(), Some(expected));
            assert!(classify("other", &action).is_none());
            let mut changed = action.clone();
            changed.args = Some(String::new());
            assert!(classify("base_convert", &changed).is_none());
        }
        #[cfg(windows)]
        {
            let action = plugin.search("conv 610062 hex to text").remove(0);
            assert_eq!(action.action, "clipboard:a\0b");
            assert!(classify("base_convert", &action).is_none());
        }
        for payload in ["clear", "dialog", "copy:0", "copy:123"] {
            let action = Action {
                label: String::new(),
                desc: "Base Convert".into(),
                action: format!("clipboard:{payload}"),
                args: None,
            };
            assert!(classify("base_convert", &action).is_none());
        }
    }

    #[test]
    fn gesture_copy_preserves_literal_payload_and_requires_exact_enabled_first_row() {
        use super::super::{LauncherResultOrigin, LauncherSearchResults};
        use std::collections::{HashMap, HashSet};
        let plugin = BaseConvertPlugin;
        let enabled = HashSet::from(["base_convert".to_owned()]);
        let disabled = HashMap::from([("base_convert".to_owned(), Vec::new())]);
        for (query, expected) in [
            ("CONVERT 20436166c3a920 hex to text", " Café "),
            ("conv 200a436166c3a920 hex to text", " \nCafé "),
            ("conv 636f70793a6e6f7065 hex to text", "copy:nope"),
        ] {
            let action = plugin.search(query).remove(0);
            let mut results = LauncherSearchResults::default();
            results.replace_test_actions(query.into(), vec![action.clone(), action.clone()], Default::default(), 10);
            results.actions[0].origin = LauncherResultOrigin::Provider("base_convert".into());
            results.actions[1].origin = LauncherResultOrigin::Provider("base_convert".into());
            let generation = results.generation;
            assert_eq!(gesture_published_copy(&results, query, &action, generation, Some(&enabled), None).as_deref(), Some(expected));
            assert!(gesture_published_copy(&results, query, &action, generation, Some(&enabled), Some(&disabled)).is_none());
            assert!(gesture_published_copy(&results, query, &action, generation, Some(&HashSet::new()), None).is_none());
            assert!(gesture_published_copy(&results, "changed", &action, generation, None, None).is_none());
            assert!(gesture_published_copy(&results, query, &action, generation.wrapping_add(1), None, None).is_none());
            results.actions[0].origin = LauncherResultOrigin::Provider("unit_convert".into());
            assert!(gesture_published_copy(&results, query, &action, generation, None, None).is_none());
            let mut forged = action.clone();
            forged.label.push('!');
            results.actions[0].origin = LauncherResultOrigin::Provider("base_convert".into());
            results.actions[0].action = forged.clone();
            assert!(gesture_published_copy(&results, query, &forged, generation, None, None).is_none());
        }
    }

    #[test]
    fn gesture_copy_refuses_reserved_commands_and_nul_on_all_platforms() {
        use super::super::{LauncherResultOrigin, LauncherSearchResults};
        let plugin = BaseConvertPlugin;
        for query in ["conv 636c656172 hex to text", "conv 6469616c6f67 hex to text",
            "conv 636f70793a30 hex to text", "conv 610062 hex to text"] {
            let action = plugin.search(query).remove(0);
            let mut results = LauncherSearchResults::default();
            results.replace_test_actions(query.into(), vec![action.clone()], Default::default(), 10);
            results.actions[0].origin = LauncherResultOrigin::Provider("base_convert".into());
            assert!(gesture_published_copy(&results, query, &action, results.generation, None, None).is_none());
        }
    }
}
