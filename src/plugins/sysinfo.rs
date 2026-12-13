use crate::actions::Action;
use crate::plugin::{Plugin, PluginSearchUpdates};
use crate::plugins::system_data::{SystemDataCache, SystemDataRuntime, SystemDataSnapshot};
use std::sync::{Arc, OnceLock};

/// Display basic system usage statistics using the `info` prefix.
pub struct SysInfoPlugin {
    source: SysInfoSource,
}

enum SysInfoSource {
    Shared(SystemDataCache),
    Standalone(SystemDataRuntime),
    Aggregate {
        runtime: OnceLock<SystemDataRuntime>,
        wake: Arc<dyn Fn() + Send + Sync>,
    },
}

#[derive(Clone, Copy)]
enum AggregateQuery {
    All,
    Cpu,
    Memory,
    Disk,
}

impl AggregateQuery {
    fn parse(query: &str) -> Option<Self> {
        let mut words = query.split_whitespace();
        if !query.starts_with("info") || words.next()? != "info" {
            return None;
        }
        match (words.next(), words.next()) {
            (None, None) => Some(Self::All),
            (Some(word), None) if word.eq_ignore_ascii_case("cpu") => Some(Self::Cpu),
            (Some(word), None) if word.eq_ignore_ascii_case("mem") => Some(Self::Memory),
            (Some(word), None) if word.eq_ignore_ascii_case("disk") => Some(Self::Disk),
            _ => None,
        }
    }
}

impl SysInfoPlugin {
    pub(crate) fn new(cache: SystemDataCache) -> Self {
        Self {
            source: SysInfoSource::Shared(cache),
        }
    }

    /// The aggregate Search surface has no process-list authority. Merely
    /// installing the plugin or reading its commands starts no worker.
    pub fn aggregate_with_wake(wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            source: SysInfoSource::Aggregate {
                runtime: OnceLock::new(),
                wake,
            },
        }
    }

    pub fn is_aggregate_query(query: &str) -> bool {
        AggregateQuery::parse(query).is_some()
    }

    fn cpu_action(snapshot: &SystemDataSnapshot) -> Action {
        Action {
            label: format!("CPU usage {:.0}%", snapshot.cpu_usage),
            desc: "SysInfo".into(),
            action: "sysinfo:cpu".into(),
            args: None,
        }
    }

    fn mem_action(snapshot: &SystemDataSnapshot) -> Action {
        let percent = if snapshot.total_memory > 0 {
            snapshot.used_memory as f64 / snapshot.total_memory as f64 * 100.0
        } else {
            0.0
        };
        Action {
            label: format!("Memory usage {:.0}%", percent),
            desc: "SysInfo".into(),
            action: "sysinfo:mem".into(),
            args: None,
        }
    }

    fn disk_action(snapshot: &SystemDataSnapshot) -> Action {
        let used = snapshot.total_disk.saturating_sub(snapshot.available_disk);
        let percent = if snapshot.total_disk > 0 {
            used as f64 / snapshot.total_disk as f64 * 100.0
        } else {
            0.0
        };
        Action {
            label: format!("Disk usage {:.0}%", percent),
            desc: "SysInfo".into(),
            action: "sysinfo:disk".into(),
            args: None,
        }
    }

    fn cpu_list_action(count: usize) -> Action {
        Action {
            label: format!("Top {count} CPU processes"),
            desc: "SysInfo".into(),
            action: format!("sysinfo:cpu_list:{count}"),
            args: None,
        }
    }
}

impl Default for SysInfoPlugin {
    fn default() -> Self {
        let runtime = SystemDataRuntime::start(Arc::new(PluginSearchUpdates::default()));
        Self {
            source: SysInfoSource::Standalone(runtime),
        }
    }
}

impl Plugin for SysInfoPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        if !query.starts_with("info") {
            return Vec::new();
        }
        let query_kind = AggregateQuery::parse(query);
        if query_kind.is_none() {
            if matches!(self.source, SysInfoSource::Aggregate { .. }) {
                return Vec::new();
            }
            let trimmed = query.trim().to_lowercase();
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if let ["info", "cpu", "list", count] = parts.as_slice() {
                return count
                    .parse::<usize>()
                    .ok()
                    .map(Self::cpu_list_action)
                    .into_iter()
                    .collect();
            }
        }
        let snapshot = match &self.source {
            SysInfoSource::Shared(cache) => cache.snapshot_and_refresh(),
            SysInfoSource::Standalone(runtime) => runtime.cache().snapshot_and_refresh(),
            SysInfoSource::Aggregate { runtime, wake } => runtime
                .get_or_init(|| SystemDataRuntime::start_aggregate(Arc::clone(wake)))
                .cache()
                .snapshot_and_refresh(),
        };
        let (Some(snapshot), Some(query_kind)) = (snapshot, query_kind) else {
            return Vec::new();
        };
        match query_kind {
            AggregateQuery::All => vec![
                Self::cpu_action(&snapshot),
                Self::mem_action(&snapshot),
                Self::disk_action(&snapshot),
            ],
            AggregateQuery::Cpu => vec![Self::cpu_action(&snapshot)],
            AggregateQuery::Memory => vec![Self::mem_action(&snapshot)],
            AggregateQuery::Disk => vec![Self::disk_action(&snapshot)],
        }
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Show CPU, memory and disk usage (prefix: `info`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "info".into(),
                desc: "SysInfo".into(),
                action: "query:info".into(),
                args: None,
            },
            Action {
                label: "info cpu".into(),
                desc: "SysInfo".into(),
                action: "query:info cpu".into(),
                args: None,
            },
            Action {
                label: "info mem".into(),
                desc: "SysInfo".into(),
                action: "query:info mem".into(),
                args: None,
            },
            Action {
                label: "info disk".into(),
                desc: "SysInfo".into(),
                action: "query:info disk".into(),
                args: None,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_materialize_from_cached_snapshot() {
        let snapshot = SystemDataSnapshot {
            cpu_usage: 12.4,
            total_memory: 100,
            used_memory: 25,
            total_disk: 200,
            available_disk: 50,
            ..SystemDataSnapshot::default()
        };
        assert_eq!(SysInfoPlugin::cpu_action(&snapshot).label, "CPU usage 12%");
        assert_eq!(
            SysInfoPlugin::mem_action(&snapshot).label,
            "Memory usage 25%"
        );
        assert_eq!(
            SysInfoPlugin::disk_action(&snapshot).label,
            "Disk usage 75%"
        );
        let plugin = SysInfoPlugin::new(SystemDataCache::from_snapshot(snapshot));
        let actions = plugin.search("info");
        assert_eq!(actions.len(), 3);
        assert_eq!(actions[0].label, "CPU usage 12%");
        for (query, index) in [("info cpu", 0), ("info mem", 1), ("info disk", 2)] {
            assert_eq!(plugin.search(query), [actions[index].clone()]);
        }
        assert_eq!(
            plugin.search("info cpu list 3")[0].action,
            "sysinfo:cpu_list:3"
        );
    }

    #[test]
    fn aggregate_search_ignores_process_requests_without_starting_a_worker() {
        let plugin = SysInfoPlugin::aggregate_with_wake(Arc::new(|| {}));
        assert_eq!(plugin.commands().len(), 4);
        for query in [
            "",
            "information",
            "info cpu list 3",
            "info disk extra",
            "info m",
        ] {
            assert!(plugin.search(query).is_empty());
        }
        let SysInfoSource::Aggregate { runtime, .. } = &plugin.source else {
            unreachable!()
        };
        assert!(runtime.get().is_none());
    }
}
