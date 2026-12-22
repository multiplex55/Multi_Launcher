use crate::actions::Action;
use crate::plugin::Plugin;
use crate::plugins::layouts_storage::{
    Layout, LayoutMatch, LayoutStore, get_layout, layouts_config_path, load_layouts,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Default, Debug, Clone)]
struct LayoutFlags {
    dry_run: bool,
    no_launch: bool,
    only_active_monitor: bool,
    include_minimized: bool,
    exclude_minimized: bool,
    filter: Option<String>,
    only_groups: Vec<String>,
}

impl LayoutFlags {
    fn is_empty(&self) -> bool {
        !self.dry_run
            && !self.no_launch
            && !self.only_active_monitor
            && !self.include_minimized
            && !self.exclude_minimized
            && self.filter.is_none()
            && self.only_groups.is_empty()
    }

    fn serialize(&self) -> String {
        let mut parts = Vec::new();
        if self.dry_run {
            parts.push("dry_run".to_string());
        }
        if self.no_launch {
            parts.push("no_launch".to_string());
        }
        if self.only_active_monitor {
            parts.push("only_active_monitor".to_string());
        }
        if self.include_minimized {
            parts.push("include_minimized".to_string());
        }
        if self.exclude_minimized {
            parts.push("exclude_minimized".to_string());
        }
        if let Some(filter) = &self.filter {
            parts.push(format!("filter={filter}"));
        }
        for group in &self.only_groups {
            parts.push(format!("only={group}"));
        }
        parts.join(",")
    }
}

fn parse_name_and_flags(input: &str) -> (String, LayoutFlags) {
    let mut name_parts = Vec::new();
    let mut flags = LayoutFlags::default();
    let mut iter = input.split_whitespace().peekable();
    while let Some(token) = iter.next() {
        if token == "--dry-run" {
            flags.dry_run = true;
            continue;
        }
        if token == "--no-launch" {
            flags.no_launch = true;
            continue;
        }
        if token == "--only-active-monitor" {
            flags.only_active_monitor = true;
            continue;
        }
        if token == "--include-minimized" {
            flags.include_minimized = true;
            continue;
        }
        if token == "--exclude-minimized" {
            flags.exclude_minimized = true;
            continue;
        }
        if token == "--filter" {
            if let Some(value) = iter.next() {
                flags.filter = Some(value.to_string());
            }
            continue;
        }
        if let Some(value) = token.strip_prefix("--filter=") {
            flags.filter = Some(value.to_string());
            continue;
        }
        if token == "--only" {
            if let Some(value) = iter.next() {
                for entry in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                    flags.only_groups.push(entry.to_string());
                }
            }
            continue;
        }
        if let Some(value) = token.strip_prefix("--only=") {
            for entry in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                flags.only_groups.push(entry.to_string());
            }
            continue;
        }
        name_parts.push(token.to_string());
    }
    (name_parts.join(" "), flags)
}

fn build_action(action: String, flags: &LayoutFlags) -> String {
    if flags.is_empty() {
        action
    } else {
        format!("{action}|{}", flags.serialize())
    }
}

fn format_match(matcher: &LayoutMatch) -> String {
    let mut parts = Vec::new();
    if let Some(app_id) = &matcher.app_id {
        parts.push(format!("app_id={app_id}"));
    }
    if let Some(title) = &matcher.title {
        parts.push(format!("title={title}"));
    }
    if let Some(class) = &matcher.class {
        parts.push(format!("class={class}"));
    }
    if let Some(process) = &matcher.process {
        parts.push(format!("process={process}"));
    }
    if parts.is_empty() {
        "any window".to_string()
    } else {
        parts.join(", ")
    }
}

pub(crate) fn matches_group_filter(window_group: Option<&str>, only_groups: &[String]) -> bool {
    if only_groups.is_empty() {
        return true;
    }
    let Some(window_group) = window_group else {
        return false;
    };
    let window_group = window_group.to_lowercase();
    only_groups
        .iter()
        .any(|group| window_group == group.to_lowercase())
}

fn show_actions(store: &LayoutStore, name: &str, flags: &LayoutFlags) -> Vec<Action> {
    if !name.is_empty()
        && let Some(layout) = get_layout(store, name)
    {
        let action = build_action(format!("layout:show:{}", layout.name), flags);
        let layout_name = layout.name.as_str();
        return layout
            .windows
            .iter()
            .filter(|window| matches_group_filter(window.group.as_deref(), &flags.only_groups))
            .enumerate()
            .map(|(idx, window)| {
                let rect = window.placement.rect;
                let monitor = window.placement.monitor.as_deref().unwrap_or("any monitor");
                let desktop = window.desktop.as_deref().unwrap_or("any desktop");
                let match_label = format_match(&window.matcher);
                let group_label = window.group.as_deref().unwrap_or("ungrouped");
                Action {
                    label: format!(
                        "Window {}: {} @ {} [{}] [{:.2}, {:.2}, {:.2}, {:.2}] ({})",
                        idx + 1,
                        match_label,
                        monitor,
                        desktop,
                        rect[0],
                        rect[1],
                        rect[2],
                        rect[3],
                        group_label
                    ),
                    desc: format!("Layout preview: {layout_name}"),
                    action: action.clone(),
                    args: None,
                }
            })
            .collect();
    }

    let filter = name.to_lowercase();
    store
        .layouts
        .iter()
        .filter(|layout| filter.is_empty() || layout.name.to_lowercase().contains(&filter))
        .map(|layout| Action {
            label: format!("Show layout {}", layout.name),
            desc: "Layout".into(),
            action: format!("query:layout show {}", layout.name),
            args: None,
        })
        .collect()
}

fn show_query(query: &str) -> Option<(String, LayoutFlags)> {
    if query.contains(['|', '\r', '\n', '\0']) {
        return None;
    }
    let tail = crate::common::strip_prefix_ci(query.trim(), "layout")?;
    if !tail.starts_with(char::is_whitespace) {
        return None;
    }
    let arguments = crate::common::strip_prefix_ci(tail.trim_start(), "show")?;
    if !arguments.is_empty() && !arguments.starts_with(char::is_whitespace) {
        return None;
    }
    // The display-only route accepts only the stock group selectors. In
    // particular, a dry run would enumerate live windows and plan a restore.
    let mut tokens = arguments.split_whitespace();
    while let Some(token) = tokens.next() {
        if !token.starts_with("--") {
            continue;
        }
        let groups = if token == "--only" {
            tokens.next()?
        } else {
            token.strip_prefix("--only=")?
        };
        if groups
            .split(',')
            .any(|part| part.is_empty() || part.starts_with("--"))
        {
            return None;
        }
    }
    Some(parse_name_and_flags(arguments))
}

pub fn is_layout_show_query(query: &str) -> bool {
    show_query(query).is_some()
}

#[derive(Clone, Debug)]
pub struct LayoutPreviewRow {
    pub action: Action,
    /// Suggestions only change the query and carry no viewing authority.
    pub receipt: Option<LayoutPreviewReceipt>,
    pub command: Option<LayoutCommandReceipt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutOperation {
    Save,
    Load,
    Remove,
    Edit,
}

#[derive(Clone, Debug)]
pub struct LayoutCommandReceipt {
    query: String,
    row: Action,
    path: PathBuf,
    resolved: Option<PathBuf>,
    name: String,
    flags: Option<String>,
    operation: LayoutOperation,
    snapshot: Option<Layout>,
    dashboard_store_version: Option<u32>,
    edit_bytes: Option<Vec<u8>>,
}

impl LayoutCommandReceipt {
    pub fn matches(&self, query: &str, row: &Action) -> bool {
        self.query == query && self.row == *row
    }

    pub fn operation(&self) -> LayoutOperation { self.operation }
    pub fn is_dashboard_action(&self, action: &Action) -> bool {
        self.query.is_empty() && self.dashboard_store_version.is_some() && self.row == *action
            && match self.operation {
                LayoutOperation::Load => self.snapshot.as_ref().is_some_and(|l| l.name == self.name)
                    && (self.flags.is_none() || self.flags.as_deref() == Some("dry_run")),
                LayoutOperation::Remove => self.flags.is_none() && self.snapshot.as_ref().is_some_and(|l| l.name == self.name),
                LayoutOperation::Edit => self.flags.is_none() && self.snapshot.is_none(),
                LayoutOperation::Save => false,
            }
    }
    pub fn is_dashboard_remove(&self) -> bool { self.dashboard_store_version.is_some() && self.operation == LayoutOperation::Remove }
    pub fn name_for_dashboard(&self) -> &str { &self.name }
    pub(crate) fn dashboard_version(&self) -> Option<u32> { self.dashboard_store_version }
    pub(crate) fn resolved_path(&self) -> Option<&Path> { self.resolved.as_deref() }
    pub fn is_dashboard_restore(&self, action: &Action) -> bool {
        self.query.is_empty() && self.operation == LayoutOperation::Load
            && self.dashboard_store_version.is_some() && self.flags.is_none()
            && self.snapshot.as_ref().is_some_and(|layout| layout.name == self.name)
            && self.row == *action
    }
    pub(crate) fn name(&self) -> &str { &self.name }
    pub(crate) fn flags(&self) -> Option<&str> { self.flags.as_deref() }
    pub(crate) fn snapshot(&self) -> Option<&Layout> { self.snapshot.as_ref() }

    pub(crate) fn check_path(&self, path: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(path == self.path, "The saved layouts location changed. Search again.");
        if let Some(resolved) = &self.resolved {
            anyhow::ensure!(std::fs::canonicalize(path)? == *resolved, "The saved layouts location changed. Search again.");
        }
        Ok(())
    }

    pub(crate) fn check_store(&self, store: &LayoutStore) -> anyhow::Result<()> {
        if self.dashboard_store_version.is_some() && matches!(self.operation, LayoutOperation::Load | LayoutOperation::Remove) {
            anyhow::ensure!(self.dashboard_store_version == Some(store.version), "The layouts version changed. Refresh Dashboard.");
            anyhow::ensure!(store.layouts.iter().filter(|layout| layout.name == self.name).count() == 1,
                "The saved layout is missing or ambiguous. Refresh Dashboard.");
        }
        anyhow::ensure!(get_layout(store, &self.name) == self.snapshot.as_ref(), "The saved layout changed. Search again.");
        Ok(())
    }

    pub(crate) fn check_edit(&self, path: &Path) -> anyhow::Result<bool> {
        self.check_path(path)?;
        let bytes = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        anyhow::ensure!(bytes == self.edit_bytes, "The layouts configuration changed. Search again.");
        Ok(bytes.is_some())
    }
}

/// Construct Dashboard commands only from the same reviewed store projection.
pub fn dashboard_dry_run_receipt(path: &Path, resolved: &Path, store: &LayoutStore, index: usize)
    -> Option<(Action, LayoutCommandReceipt)> {
    let (_, mut receipt) = dashboard_restore_receipt(path, resolved, store, index)?;
    let action = Action { label: format!("Dry run layout {}", receipt.name), desc: "Layout".into(),
        action: format!("layout:load:{}|dry_run", receipt.name), args: None };
    receipt.row = action.clone(); receipt.flags = Some("dry_run".into());
    Some((action, receipt))
}

pub fn dashboard_remove_receipt(path: &Path, resolved: &Path, store: &LayoutStore, index: usize)
    -> Option<(Action, LayoutCommandReceipt)> {
    let (_, mut receipt) = dashboard_restore_receipt(path, resolved, store, index)?;
    let action = Action { label: format!("Remove layout {}", receipt.name), desc: "Layout".into(),
        action: format!("layout:rm:{}", receipt.name), args: None };
    receipt.row = action.clone(); receipt.operation = LayoutOperation::Remove;
    Some((action, receipt))
}

pub fn dashboard_edit_receipt(path: &Path, resolved: Option<&Path>, bytes: Option<&[u8]>, version: u32)
    -> (Action, LayoutCommandReceipt) {
    let label = if bytes.is_some() { "Edit" } else { "Create" };
    let action = Action { label: format!("{label} layouts.json ({})", path.display()), desc: "Layout config".into(),
        action: "layout:edit".into(), args: None };
    let receipt = LayoutCommandReceipt { query: String::new(), row: action.clone(), path: path.into(),
        resolved: resolved.map(Path::to_path_buf), name: String::new(), flags: None, operation: LayoutOperation::Edit,
        snapshot: None, dashboard_store_version: Some(version), edit_bytes: bytes.map(<[u8]>::to_vec) };
    (action, receipt)
}

/// Build a restore receipt from the exact store already read by Dashboard.
pub fn dashboard_restore_receipt(
    path: &Path, resolved: &Path, store: &LayoutStore, index: usize,
) -> Option<(Action, LayoutCommandReceipt)> {
    let layout = store.layouts.get(index)?;
    let name = &layout.name;
    if name.is_empty() || name.contains(['|', '\r', '\n', '\0'])
        || store.layouts.iter().filter(|other| other.name == *name).count() != 1 {
        return None;
    }
    let (parsed_name, flags) = parse_name_and_flags(name);
    if parsed_name != *name || !flags.is_empty() { return None; }
    let action = Action { label: format!("Load layout {name}"), desc: "Layout".into(),
        action: format!("layout:load:{name}"), args: None };
    let receipt = LayoutCommandReceipt { query: String::new(), row: action.clone(),
        path: path.into(), resolved: Some(resolved.into()), name: name.clone(), flags: None,
        operation: LayoutOperation::Load, snapshot: Some(layout.clone()), dashboard_store_version: Some(store.version), edit_bytes: None };
    Some((action, receipt))
}

fn layout_subquery(query: &str, verb: &str) -> Option<String> {
    if query.contains(['|', '\r', '\n', '\0']) { return None; }
    let tail = crate::common::strip_prefix_ci(query.trim(), "layout")?;
    if !tail.starts_with(char::is_whitespace) { return None; }
    let rest = crate::common::strip_prefix_ci(tail.trim_start(), verb)?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) { return None; }
    Some(rest.trim().to_owned())
}

fn command_query(query: &str) -> Option<(LayoutOperation, String, LayoutFlags)> {
    if query.contains(['|', '\r', '\n', '\0']) { return None; }
    let tail = crate::common::strip_prefix_ci(query.trim(), "layout")?;
    if !tail.starts_with(char::is_whitespace) { return None; }
    let tail = tail.trim_start();
    let (operation, rest) = if let Some(rest) = crate::common::strip_prefix_ci(tail, "save") {
        (LayoutOperation::Save, rest)
    } else if let Some(rest) = crate::common::strip_prefix_ci(tail, "rm") {
        (LayoutOperation::Remove, rest)
    } else {
        (LayoutOperation::Load, crate::common::strip_prefix_ci(tail, "load")?)
    };
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) { return None; }
    let (name, flags) = parse_name_and_flags(rest.trim());
    if name.is_empty() || name.chars().any(char::is_control) { return None; }
    Some((operation, name, flags))
}

pub fn is_layout_command_query(query: &str) -> bool {
    command_query(query).is_some() || layout_subquery(query, "list").is_some()
        || layout_subquery(query, "edit").is_some_and(|rest| rest.is_empty())
}

/// Construct a reviewed stock action from the exact effective query on a worker.
pub fn load_layout_command_in(query: &str, path: &Path) -> anyhow::Result<Vec<LayoutPreviewRow>> {
    if let Some(filter) = layout_subquery(query, "list") {
        let store = load_layouts(path)?;
        let filter = filter.to_lowercase();
        let mut rows = Vec::new();
        for layout in store.layouts.iter().filter(|layout| layout.name.to_lowercase().contains(&filter)) {
            if layout.name.contains(['|', '\r', '\n', '\0']) { continue; }
            let action = Action { label: format!("Load layout {}", layout.name), desc: "Layout".into(),
                action: format!("layout:load:{}", layout.name), args: None };
            let receipt = LayoutCommandReceipt { query: query.into(), row: action.clone(), path: path.into(),
                resolved: Some(std::fs::canonicalize(path)?), name: layout.name.clone(), flags: None,
                operation: LayoutOperation::Load, snapshot: Some(layout.clone()), dashboard_store_version: None, edit_bytes: None };
            rows.push(LayoutPreviewRow { action, receipt: None, command: Some(receipt) });
        }
        return Ok(rows);
    }
    if layout_subquery(query, "edit").is_some_and(|rest| rest.is_empty()) {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let label = if bytes.is_some() { "Edit" } else { "Create" };
        let action = Action { label: format!("{label} layouts.json ({})", path.display()),
            desc: "Layout config".into(), action: "layout:edit".into(), args: None };
        let receipt = LayoutCommandReceipt { query: query.into(), row: action.clone(), path: path.into(),
            resolved: if bytes.is_some() { Some(std::fs::canonicalize(path)?) } else { None },
            name: String::new(), flags: None, operation: LayoutOperation::Edit, snapshot: None, dashboard_store_version: None, edit_bytes: bytes };
        return Ok(vec![LayoutPreviewRow { action, receipt: None, command: Some(receipt) }]);
    }
    let Some((operation, name, flags)) = command_query(query) else { return Ok(Vec::new()); };
    let store = load_layouts(path)?;
    let snapshot = get_layout(&store, &name).cloned();
    if operation != LayoutOperation::Save && snapshot.is_none() { return Ok(Vec::new()); }
    let (verb, label) = match operation {
        LayoutOperation::Save => ("save", "Save"), LayoutOperation::Load => ("load", "Load"),
        LayoutOperation::Remove => ("rm", "Remove"), LayoutOperation::Edit => unreachable!(),
    };
    let action = Action {
        label: format!("{label} layout {name}"),
        desc: "Layout".into(),
        action: build_action(format!("layout:{verb}:{name}"), &flags),
        args: None,
    };
    let receipt = LayoutCommandReceipt {
        query: query.to_owned(), row: action.clone(), path: path.to_owned(),
        resolved: if path.exists() { Some(std::fs::canonicalize(path)?) } else { None },
        name, flags: (!flags.is_empty()).then(|| flags.serialize()), operation, snapshot, dashboard_store_version: None, edit_bytes: None,
    };
    Ok(vec![LayoutPreviewRow { action, receipt: None, command: Some(receipt) }])
}

pub fn load_layout_command(query: &str) -> anyhow::Result<Vec<LayoutPreviewRow>> {
    load_layout_command_in(query, &layouts_config_path())
}

#[derive(Debug)]
struct PreviewSource {
    query: String,
    path: PathBuf,
    resolved: PathBuf,
    layout: Layout,
    groups: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct LayoutPreviewReceipt {
    source: Arc<PreviewSource>,
    row: Action,
}

impl LayoutPreviewReceipt {
    pub fn matches(&self, query: &str, row: &Action) -> bool {
        self.source.query == query && self.row == *row
    }

    pub(crate) fn saved(&self) -> (&Layout, &[String]) {
        (&self.source.layout, &self.source.groups)
    }

    pub(crate) fn revalidate(&self, path: &Path) -> anyhow::Result<()> {
        let source = &self.source;
        anyhow::ensure!(
            path == source.path && std::fs::canonicalize(path)? == source.resolved,
            "The saved layouts location changed. Search again."
        );
        let store = load_layouts(path)?;
        anyhow::ensure!(
            get_layout(&store, &source.layout.name) == Some(&source.layout),
            "The saved layout changed. Search again."
        );
        Ok(())
    }
}

/// Read only saved layout data. Call on a worker with the effective Search query.
pub fn load_layout_preview(query: &str) -> anyhow::Result<Vec<LayoutPreviewRow>> {
    load_layout_preview_in(query, &layouts_config_path())
}

pub fn load_layout_preview_in(query: &str, path: &Path) -> anyhow::Result<Vec<LayoutPreviewRow>> {
    let Some((name, flags)) = show_query(query) else {
        return Ok(Vec::new());
    };
    let store = load_layouts(path)?;
    let actions = show_actions(&store, &name, &flags);
    let selected = (!name.is_empty())
        .then(|| get_layout(&store, &name))
        .flatten();
    let Some(layout) = selected else {
        return Ok(actions
            .into_iter()
            .filter(|action| {
                // Re-entering a suggestion must resolve to the literal saved name,
                // without promoting name text into a flag or a second wire field.
                action
                    .action
                    .strip_prefix("query:layout show ")
                    .is_some_and(|name| {
                        !name.is_empty()
                            && !name.contains('|')
                            && !name.chars().any(char::is_control)
                            && !name.split_whitespace().any(|word| word.starts_with("--"))
                            && name.split_whitespace().collect::<Vec<_>>().join(" ") == name
                    })
            })
            .map(|action| LayoutPreviewRow {
                action,
                receipt: None,
                command: None,
            })
            .collect());
    };
    let source = Arc::new(PreviewSource {
        query: query.to_owned(),
        path: path.to_owned(),
        resolved: std::fs::canonicalize(path)?,
        layout: layout.clone(),
        groups: flags.only_groups,
    });
    Ok(actions
        .into_iter()
        .map(|action| LayoutPreviewRow {
            receipt: Some(LayoutPreviewReceipt {
                source: source.clone(),
                row: action.clone(),
            }),
            action,
            command: None,
        })
        .collect())
}

pub struct LayoutPlugin;

impl Plugin for LayoutPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        let config_path = layouts_config_path();
        let config_exists = config_path.exists();
        let config_label = if config_exists {
            "Edit layouts.json"
        } else {
            "Create layouts.json"
        };
        let config_desc = config_path.to_string_lossy();
        let trimmed = query.trim();
        let rest = match crate::common::strip_prefix_ci(trimmed, "layout") {
            Some(rest) => rest.trim(),
            None => return Vec::new(),
        };

        if rest.is_empty() {
            return vec![
                Action {
                    label: "layout list".into(),
                    desc: "Layout".into(),
                    action: "query:layout list".into(),
                    args: None,
                },
                Action {
                    label: "layout save <name>".into(),
                    desc: "Layout".into(),
                    action: "query:layout save ".into(),
                    args: None,
                },
                Action {
                    label: "layout load <name>".into(),
                    desc: "Layout".into(),
                    action: "query:layout load ".into(),
                    args: None,
                },
                Action {
                    label: "layout show <name>".into(),
                    desc: "Layout".into(),
                    action: "query:layout show ".into(),
                    args: None,
                },
                Action {
                    label: format!("{config_label} ({config_desc})"),
                    desc: "Layout config".into(),
                    action: "layout:edit".into(),
                    args: None,
                },
                Action {
                    label: "layout rm <name>".into(),
                    desc: "Layout".into(),
                    action: "query:layout rm ".into(),
                    args: None,
                },
            ];
        }

        if let Some(rest) = crate::common::strip_prefix_ci(rest, "list") {
            let filter = rest.trim().to_lowercase();
            if let Ok(store) = load_layouts(layouts_config_path()) {
                return store
                    .layouts
                    .iter()
                    .filter(|layout| {
                        filter.is_empty() || layout.name.to_lowercase().contains(&filter)
                    })
                    .map(|layout| Action {
                        label: format!("Load layout {}", layout.name),
                        desc: "Layout".into(),
                        action: build_action(
                            format!("layout:load:{}", layout.name),
                            &LayoutFlags::default(),
                        ),
                        args: None,
                    })
                    .collect();
            }
            return Vec::new();
        }

        if let Some(rest) = crate::common::strip_prefix_ci(rest, "save") {
            let (name, flags) = parse_name_and_flags(rest.trim());
            if name.is_empty() {
                return Vec::new();
            }
            return vec![Action {
                label: format!("Save layout {name}"),
                desc: "Layout".into(),
                action: build_action(format!("layout:save:{name}"), &flags),
                args: None,
            }];
        }

        if let Some(rest) = crate::common::strip_prefix_ci(rest, "load") {
            let (name, flags) = parse_name_and_flags(rest.trim());
            if name.is_empty() {
                return Vec::new();
            }
            return vec![Action {
                label: format!("Load layout {name}"),
                desc: "Layout".into(),
                action: build_action(format!("layout:load:{name}"), &flags),
                args: None,
            }];
        }

        if let Some(rest) = crate::common::strip_prefix_ci(rest, "show") {
            let (name, flags) = parse_name_and_flags(rest.trim());
            return load_layouts(layouts_config_path())
                .map(|store| show_actions(&store, &name, &flags))
                .unwrap_or_default();
        }

        if let Some(rest) = crate::common::strip_prefix_ci(rest, "edit")
            && rest.trim().is_empty()
        {
            return vec![Action {
                label: format!("{config_label} ({config_desc})"),
                desc: "Layout config".into(),
                action: "layout:edit".into(),
                args: None,
            }];
        }

        if let Some(rest) = crate::common::strip_prefix_ci(rest, "rm") {
            let (name, flags) = parse_name_and_flags(rest.trim());
            if name.is_empty() {
                return Vec::new();
            }
            return vec![Action {
                label: format!("Remove layout {name}"),
                desc: "Layout".into(),
                action: build_action(format!("layout:rm:{name}"), &flags),
                args: None,
            }];
        }

        Vec::new()
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Manage saved window layouts (prefix: `layout`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![Action {
            label: "layout".into(),
            desc: "Layout".into(),
            action: "query:layout ".into(),
            args: None,
        }]
    }
}

#[cfg(test)]
mod dashboard_restore_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn dashboard_auxiliary_receipts_bind_exact_action_and_snapshot() {
        let store: LayoutStore = serde_json::from_str(r#"{"version":1,"layouts":[{"name":"Work"},{"name":"Duplicate"},{"name":"Duplicate"}]}"#).unwrap();
        let path = Path::new("layouts.json"); let resolved = Path::new("resolved.json");
        for (action, receipt) in [dashboard_dry_run_receipt(path, resolved, &store, 0).unwrap(),
            dashboard_remove_receipt(path, resolved, &store, 0).unwrap(), dashboard_edit_receipt(path, None, None, 1)] {
            assert!(receipt.is_dashboard_action(&action));
            let mut forged = action.clone(); forged.label.push('!');
            assert!(!receipt.is_dashboard_action(&forged));
        }
        assert!(dashboard_dry_run_receipt(path, resolved, &store, 1).is_none());
        assert!(dashboard_remove_receipt(path, resolved, &store, 1).is_none());
        let (action, dry) = dashboard_dry_run_receipt(path, resolved, &store, 0).unwrap();
        assert_eq!(action.action, "layout:load:Work|dry_run");
        assert_eq!(dry.flags(), Some("dry_run"));
        let mut changed = store.clone(); changed.layouts[0].notes.push('!');
        assert!(dry.check_store(&changed).is_err());
    }

    #[::core::prelude::v1::test]
    fn checked_restore_rejects_changed_version_layout_and_duplicates() {
        let store: LayoutStore = serde_json::from_str(r#"{"version":1,"layouts":[{"name":"Work","notes":"original"}]}"#).unwrap();
        let (action, receipt) = dashboard_restore_receipt(Path::new("layouts.json"), Path::new("resolved.json"), &store, 0).unwrap();
        assert!(receipt.is_dashboard_restore(&action));
        assert!(receipt.check_store(&store).is_ok());
        let mut changed = store.clone();
        changed.version += 1;
        assert!(receipt.check_store(&changed).is_err());
        changed = store.clone();
        changed.layouts[0].notes.push('!');
        assert!(receipt.check_store(&changed).is_err());
        changed = store.clone();
        changed.layouts.push(changed.layouts[0].clone());
        assert!(receipt.check_store(&changed).is_err());
        assert!(dashboard_restore_receipt(Path::new("layouts.json"), Path::new("resolved.json"), &changed, 0).is_none());
        let mut forged = action;
        forged.label.push('!');
        assert!(!receipt.is_dashboard_restore(&forged));
    }
}
