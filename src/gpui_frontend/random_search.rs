//! Ordinary random results retain their issued value until Search publishes again.
use super::*;
use multi_launcher::common::query::{
    ActionFilterMetadata, action_matches_filters, split_action_filters,
};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::random::RandomPlugin;
mod password;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy)]
enum Query {
    Number(u64),
    Dice,
}

fn ordinary_query(query: &str) -> Option<Query> {
    let query = query.trim();
    let rest = multi_launcher::common::strip_prefix_ci(query, "rand ")
        .or_else(|| multi_launcher::common::strip_prefix_ci(query, "random "))?;
    let parts: Vec<_> = rest.split_whitespace().collect();
    match parts.as_slice() {
        ["number" | "num", max] => max.parse().ok().map(Query::Number),
        ["dice", ..] => Some(Query::Dice),
        _ => None,
    }
}

fn ordinary_text(query: &str, action: &Action) -> Option<String> {
    if action.args.is_some() || action.action.strip_prefix("clipboard:")? != action.label {
        return None;
    }
    let value: u64 = action.label.parse().ok()?;
    if value.to_string() != action.label {
        return None;
    }
    match ordinary_query(query)? {
        Query::Number(max) if action.desc == "Random number" && value <= max => {}
        Query::Dice if action.desc == "Dice roll" && (1..=6).contains(&value) => {}
        _ => return None,
    }
    Some(action.label.clone())
}

struct Publication {
    query: String,
    action: Action,
    text: String,
}

type PublicationSlot = Arc<Mutex<Option<Arc<Publication>>>>;

pub(super) struct Provider {
    plugin: RandomPlugin,
    publication: PublicationSlot,
}

impl Default for Provider {
    fn default() -> Self {
        Self::new(RandomPlugin::new())
    }
}

impl Provider {
    fn new(plugin: RandomPlugin) -> Self {
        Self {
            plugin,
            publication: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn receipt(
        &self,
        query: &str,
        action: &Action,
        enabled: Option<&HashSet<String>>,
        caps: Option<&HashMap<String, Vec<String>>>,
    ) -> Option<Receipt> {
        if enabled.is_some_and(|set| !set.contains("random"))
            || !multi_launcher::settings::provider_search_capability_enabled(caps, "random")
        {
            return None;
        }
        let (effective, filters) = split_action_filters(query);
        if !action_matches_filters(&ActionFilterMetadata::from_action(action), &filters) {
            return None;
        }
        let slot = self.publication.lock().ok()?;
        let issued = slot.as_ref()?;
        if issued.query != effective.trim()
            || issued.action != *action
            || ordinary_text(&effective, action).as_ref() != Some(&issued.text)
        {
            return None;
        }
        Some(Receipt {
            slot: self.publication.clone(),
            issued: issued.clone(),
        })
    }
}

#[derive(Clone)]
pub(super) struct Receipt {
    slot: PublicationSlot,
    issued: Arc<Publication>,
}

impl Receipt {
    pub(super) fn text(&self) -> &str {
        &self.issued.text
    }

    pub(super) fn current(&self) -> bool {
        self.slot
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .is_some_and(|current| Arc::ptr_eq(&current, &self.issued))
    }
}

impl Plugin for Provider {
    fn name(&self) -> &str {
        self.plugin.name()
    }
    fn description(&self) -> &str {
        self.plugin.description()
    }
    fn capabilities(&self) -> &[&str] {
        self.plugin.capabilities()
    }

    fn search(&self, query: &str) -> Vec<Action> {
        let Ok(mut slot) = self.publication.lock() else {
            return Vec::new();
        };
        *slot = None;
        if query.trim().eq_ignore_ascii_case("password") || password::is_password_query(query) {
            return self.plugin.search(query);
        }
        if ordinary_query(query).is_none() {
            return Vec::new();
        }
        let rows = self.plugin.search(query);
        if let [action] = rows.as_slice()
            && let Some(text) = ordinary_text(query, action)
        {
            *slot = Some(Arc::new(Publication {
                query: query.trim().to_owned(),
                action: action.clone(),
                text,
            }));
            rows
        } else {
            Vec::new()
        }
    }

    fn commands(&self) -> Vec<Action> {
        self.plugin.commands()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn ordinary_random_receipts_bind_the_issued_value_query_and_filters() {
        let provider = Provider::new(RandomPlugin::from_seed(42));
        let enabled = HashSet::from(["random".to_owned()]);
        let denied = HashMap::from([("random".to_owned(), Vec::new())]);
        for query in [
            "rand number 10",
            "random num 0",
            "RAND dice",
            "rand dice extra",
        ] {
            let rows = provider.search(query);
            let [row] = rows.as_slice() else {
                panic!("expected one ordinary result")
            };
            let receipt = provider.receipt(query, row, Some(&enabled), None).unwrap();
            assert_eq!(receipt.text(), row.label);
            assert!(receipt.current());
            assert!(
                provider
                    .receipt(query, row, Some(&HashSet::new()), None)
                    .is_none()
            );
            assert!(
                provider
                    .receipt(query, row, Some(&enabled), Some(&denied))
                    .is_none()
            );
            assert!(
                provider
                    .receipt("rand number 99", row, Some(&enabled), None)
                    .is_none()
            );
            assert!(
                provider
                    .receipt(
                        &format!("{query} kind:clipboard"),
                        row,
                        Some(&enabled),
                        None
                    )
                    .is_some()
            );
            assert!(
                provider
                    .receipt(
                        &format!("{query} !kind:clipboard"),
                        row,
                        Some(&enabled),
                        None
                    )
                    .is_none()
            );
            let mut forged = row.clone();
            forged.label = if row.label == "0" {
                "1".into()
            } else {
                "0".into()
            };
            forged.action = format!("clipboard:{}", forged.label);
            assert!(
                provider
                    .receipt(query, &forged, Some(&enabled), None)
                    .is_none()
            );
            forged = row.clone();
            forged.args = Some("unexpected".into());
            assert!(
                provider
                    .receipt(query, &forged, Some(&enabled), None)
                    .is_none()
            );
            // Validation never draws again. Even an identical later result retires the receipt.
            assert!(provider.receipt(query, row, Some(&enabled), None).is_some());
            let _next = provider.search(query);
            assert!(!receipt.current());
        }
    }

    #[::core::prelude::v1::test]
    fn ordinary_random_never_generates_or_copies_passwords() {
        let provider = Provider::new(RandomPlugin::from_seed(7));
        let opener = provider.search("password");
        assert_eq!(opener[0].action, "password:generator");
        assert!(
            provider
                .receipt("password", &opener[0], None, None)
                .is_none()
        );
        for query in [
            "rand pw 999",
            "password extra",
            "rand number",
            "rand number -1",
            "rand number 1 extra",
            "rand Number 1",
        ] {
            assert!(provider.search(query).is_empty(), "{query}");
        }
        let number = provider.search("rand number 10").remove(0);
        assert!(
            provider
                .receipt("rand pw 20", &number, None, None)
                .is_none()
        );
        assert!(
            provider
                .receipt("random password 20", &number, None, None)
                .is_none()
        );
    }
}
