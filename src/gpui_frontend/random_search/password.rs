//! Search publishes only the requested length. Generation belongs to the checked copy worker.
use super::*;
use multi_launcher::commands::ClipboardCommand;

pub(super) fn is_password_query(query: &str) -> bool {
    let query = query.trim();
    multi_launcher::common::strip_prefix_ci(query, "rand ")
        .or_else(|| multi_launcher::common::strip_prefix_ci(query, "random "))
        .and_then(|rest| rest.split_whitespace().next())
        .is_some_and(|kind| matches!(kind, "pw" | "password"))
}

impl Provider {
    pub(in crate::gpui_frontend) fn password_length(
        &self,
        query: &str,
        action: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<usize> {
        let Command::Clipboard(ClipboardCommand::CopyGeneratedPassword { length }) =
            parse_action(action).ok()?
        else {
            return None;
        };
        // Recheck through the stock parser without rolling dice or retiring an issued number.
        if action.args.is_some() || !is_password_query(&split_action_filters(query).0) {
            return None;
        }
        search_providers::search_routed([&self.plugin as &dyn Plugin], query, enabled, caps)
            .into_iter()
            .any(|(name, row)| name == "random" && row == *action)
            .then_some(length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn password_copy_requires_exact_stock_length_row_and_live_search_permission() {
        let provider = Provider::new(RandomPlugin::from_seed(9));
        let query = "rand pw 20";
        let mut row = provider.search(query).pop().unwrap();
        assert_eq!(row.action, "password:copy:20");
        assert_eq!(row.desc, "Password length: 20");
        assert!(row.args.is_none());
        assert!(provider.receipt(query, &row, None, None).is_none());
        let caps = HashMap::from([("random".into(), Vec::new())]);
        assert_eq!(
            provider.password_length(query, &row, None, Some(&caps)),
            None
        );
        assert_eq!(
            provider.password_length(query, &row, Some(&HashSet::new()), None),
            None
        );
        for input in [query, "RANDOM password 020"] {
            assert_eq!(provider.password_length(input, &row, None, None), Some(20));
        }
        for input in [
            "rand pw 21",
            "password",
            "rand dice",
            "rand pw 20 !id:password:copy:20",
        ] {
            assert_eq!(provider.password_length(input, &row, None, None), None);
        }
        for input in ["rand pw -20", "rand pw 0", "random password 20 extra"] {
            assert!(provider.search(input).is_empty());
        }
        row.label.push('!');
        assert_eq!(provider.password_length(query, &row, None, None), None);
    }
}
