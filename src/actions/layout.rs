//! Layout action helpers.
//!
//! Action format (flags are optional and must use a single delimiter):
//! - `layout:save:<name>|<flags>`
//! - `layout:load:<name>|<flags>`
//! - `layout:show:<name>|<flags>`
//! - `layout:rm:<name>|<flags>`
//! - `layout:list|<flags>`
//! - `layout:edit`
//!
//! Flags are comma-separated (`,`) and values use `key=value`, for example:
//! `layout:load:Work|dry_run,only_active_monitor,filter=chrome`.
use super::tempfiles::{CreateAndOpenOutcome, PublishedReason, open_created_with};
use crate::common::config_files::{ConfigFileResult, ensure_config_file};
use crate::plugins::layout::{LayoutCommandReceipt, LayoutOperation, LayoutPreviewReceipt, matches_group_filter};
use crate::plugins::layouts_storage::{
    self, LAYOUTS_CONFIG, Layout, LayoutCoordMode, LayoutOptions, LayoutWindowLaunch,
    layouts_config_path, list_layouts as list_saved_layouts, remove_layout as remove_saved_layout,
};
use crate::plugins::tempfile::{CreatedTempFile, create_named_file_checked};
use crate::settings;
use crate::windows_layout::{
    LayoutMatchResult, LayoutRestoreSummary, LayoutWindowOptions, apply_layout_restore_plan,
    collect_layout_windows, plan_layout_restore,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Default)]
struct LayoutFlags {
    dry_run: bool,
    no_launch: bool,
    only_active_monitor: bool,
    include_minimized: bool,
    exclude_minimized: bool,
    filter: Option<String>,
    only_groups: Vec<String>,
}

fn parse_flags(raw: Option<&str>) -> LayoutFlags {
    let mut flags = LayoutFlags::default();
    let Some(raw) = raw else {
        return flags;
    };
    for flag in raw.split(',').map(str::trim).filter(|f| !f.is_empty()) {
        match flag {
            "dry_run" => flags.dry_run = true,
            "no_launch" => flags.no_launch = true,
            "only_active_monitor" => flags.only_active_monitor = true,
            "include_minimized" => flags.include_minimized = true,
            "exclude_minimized" => flags.exclude_minimized = true,
            _ => {
                if let Some(value) = flag.strip_prefix("filter=") {
                    flags.filter = Some(value.to_string());
                } else if let Some(value) = flag.strip_prefix("only=") {
                    let trimmed = value.trim();
                    if !trimmed.is_empty() {
                        flags.only_groups.push(trimmed.to_string());
                    }
                }
            }
        }
    }
    flags
}

fn sanitize_alias(name: &str) -> String {
    #[cfg(windows)]
    let invalid = ['\\', '/', ':', '*', '?', '"', '<', '>', '|'];
    #[cfg(not(windows))]
    let invalid = ['\\', '/'];
    let mut alias = String::with_capacity(name.len());
    for c in name.chars() {
        if invalid.contains(&c) {
            alias.push('_');
        } else {
            alias.push(c);
        }
    }
    if alias.is_empty() {
        "layout".to_string()
    } else {
        alias
    }
}

fn ensure_layout_name(name: &str) -> anyhow::Result<()> {
    if name.trim().is_empty() {
        anyhow::bail!("layout name cannot be empty");
    }
    Ok(())
}

fn format_match(matcher: &crate::plugins::layouts_storage::LayoutMatch) -> String {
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

fn format_restore_summary(
    name: &str,
    summary: &LayoutRestoreSummary,
    launches: &[crate::plugins::layouts_storage::LayoutLaunch],
    window_launches: &[String],
    will_launch: bool,
) -> String {
    use std::fmt::Write as _;

    let mut contents = String::new();
    writeln!(&mut contents, "Layout restore plan: {name}").ok();
    for (idx, entry) in summary.entries.iter().enumerate() {
        let saved = format_match(&entry.saved_matcher);
        if let Some(matched) = &entry.matched_matcher {
            let matched_label = format_match(matched);
            let rect = entry
                .target_rect
                .map(|rect| format!("[{}, {}, {}, {}]", rect[0], rect[1], rect[2], rect[3]))
                .unwrap_or_else(|| "unknown".to_string());
            let monitor = entry
                .target_monitor
                .clone()
                .unwrap_or_else(|| "any monitor".to_string());
            let desktop = entry
                .target_desktop
                .clone()
                .unwrap_or_else(|| "any desktop".to_string());
            writeln!(
                &mut contents,
                "- Window {}: {} -> {} @ {} {} on {} ({}, {})",
                idx + 1,
                saved,
                matched_label,
                monitor,
                rect,
                desktop,
                entry.state,
                entry.result
            )
            .ok();
            if let Some(error) = &entry.desktop_error {
                writeln!(&mut contents, "  desktop placement skipped: {error}").ok();
            }
        } else {
            writeln!(
                &mut contents,
                "- Window {}: {} -> no match ({}, {})",
                idx + 1,
                saved,
                entry.state,
                entry.result
            )
            .ok();
        }
    }
    writeln!(
        &mut contents,
        "Results: found {}, launched {}, missing {}",
        summary.found_windows, summary.launched_windows, summary.missing_windows
    )
    .ok();
    if launches.is_empty() && window_launches.is_empty() {
        writeln!(&mut contents, "Launches: none").ok();
    } else if will_launch {
        writeln!(&mut contents, "Launches:").ok();
        for launch in window_launches {
            writeln!(&mut contents, "- {}", launch).ok();
        }
        for launch in launches {
            if launch.args.is_empty() {
                writeln!(&mut contents, "- {}", launch.command).ok();
            } else {
                writeln!(
                    &mut contents,
                    "- {} {}",
                    launch.command,
                    launch.args.join(" ")
                )
                .ok();
            }
        }
    } else {
        let reason = if summary.missing_windows == 0 {
            "no missing windows"
        } else {
            "--no-launch"
        };
        writeln!(&mut contents, "Launches: skipped ({reason})").ok();
    }
    contents
}

fn format_layout_match_inline(matcher: &crate::plugins::layouts_storage::LayoutMatch) -> String {
    let mut parts = Vec::new();
    if let Some(app_id) = &matcher.app_id {
        parts.push(format!("exe={app_id}"));
    }
    if let Some(class) = &matcher.class {
        parts.push(format!("class={class}"));
    }
    if let Some(title) = &matcher.title {
        parts.push(format!("title={title}"));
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

fn format_coord_mode(mode: &LayoutCoordMode) -> &'static str {
    match mode {
        LayoutCoordMode::MonitorWorkareaRelative => "monitor_workarea_relative",
    }
}

fn format_layout_view(layout: &Layout) -> String {
    use std::fmt::Write as _;

    let mut contents = String::new();
    let mut group_names: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut has_ungrouped = false;
    for window in &layout.windows {
        if let Some(group) = &window.group {
            if !group.trim().is_empty() {
                group_names.insert(group.trim().to_string());
            } else {
                has_ungrouped = true;
            }
        } else {
            has_ungrouped = true;
        }
    }
    writeln!(&mut contents, "Layout: {}", layout.name).ok();
    if let Some(created_at) = &layout.created_at {
        writeln!(&mut contents, "Created: {created_at}").ok();
    }
    if !layout.notes.trim().is_empty() {
        writeln!(&mut contents, "Notes: {}", layout.notes.trim()).ok();
    }
    writeln!(&mut contents, "Options:").ok();
    writeln!(
        &mut contents,
        "- launch_missing: {}",
        layout.options.launch_missing
    )
    .ok();
    writeln!(
        &mut contents,
        "- coord_mode: {}",
        format_coord_mode(&layout.options.coord_mode)
    )
    .ok();
    if group_names.is_empty() && !has_ungrouped {
        writeln!(&mut contents, "Groups: none").ok();
    } else {
        let mut groups: Vec<String> = group_names.into_iter().collect();
        if has_ungrouped {
            groups.push("ungrouped".to_string());
        }
        writeln!(&mut contents, "Groups: {}", groups.join(", ")).ok();
    }

    if layout.ignore.is_empty() {
        writeln!(&mut contents, "Ignore rules: none").ok();
    } else {
        writeln!(&mut contents, "Ignore rules:").ok();
        for (idx, rule) in layout.ignore.iter().enumerate() {
            writeln!(
                &mut contents,
                "- Rule {}: {}",
                idx + 1,
                format_layout_match_inline(rule)
            )
            .ok();
        }
    }

    if layout.launches.is_empty() {
        writeln!(&mut contents, "Global launches: none").ok();
    } else {
        writeln!(&mut contents, "Global launches:").ok();
        for launch in &layout.launches {
            if launch.args.is_empty() {
                writeln!(&mut contents, "- {}", launch.command).ok();
            } else {
                writeln!(
                    &mut contents,
                    "- {} {}",
                    launch.command,
                    launch.args.join(" ")
                )
                .ok();
            }
        }
    }

    if layout.windows.is_empty() {
        writeln!(&mut contents, "Windows: none").ok();
    } else {
        writeln!(&mut contents, "Windows:").ok();
        for (idx, window) in layout.windows.iter().enumerate() {
            writeln!(&mut contents, "Window {}:", idx + 1).ok();
            writeln!(&mut contents, "  Match:").ok();
            writeln!(
                &mut contents,
                "    exe path: {}",
                window.matcher.app_id.as_deref().unwrap_or("any")
            )
            .ok();
            writeln!(
                &mut contents,
                "    class name: {}",
                window.matcher.class.as_deref().unwrap_or("any")
            )
            .ok();
            writeln!(
                &mut contents,
                "    title regex: {}",
                window.matcher.title.as_deref().unwrap_or("any")
            )
            .ok();
            if let Some(process) = &window.matcher.process {
                writeln!(&mut contents, "    process name: {process}").ok();
            }
            writeln!(&mut contents, "  Placement:").ok();
            writeln!(
                &mut contents,
                "    monitor: {}",
                window.placement.monitor.as_deref().unwrap_or("any monitor")
            )
            .ok();
            writeln!(
                &mut contents,
                "    desktop: {}",
                window.desktop.as_deref().unwrap_or("any desktop")
            )
            .ok();
            writeln!(
                &mut contents,
                "    rect: [{:.2}, {:.2}, {:.2}, {:.2}]",
                window.placement.rect[0],
                window.placement.rect[1],
                window.placement.rect[2],
                window.placement.rect[3]
            )
            .ok();
            writeln!(&mut contents, "    state: {}", window.placement.state).ok();
            writeln!(
                &mut contents,
                "  Group: {}",
                window.group.as_deref().unwrap_or("ungrouped")
            )
            .ok();
            if let Some(launch) = &window.launch {
                writeln!(
                    &mut contents,
                    "  Launch: {}",
                    layout_window_launch_label(launch)
                )
                .ok();
                if let Some(cwd) = &launch.cwd {
                    writeln!(&mut contents, "    cwd: {cwd}").ok();
                }
            }
        }
    }

    contents
}

fn layout_window_launch_label(launch: &LayoutWindowLaunch) -> String {
    let label = match launch.kind.trim().to_lowercase().as_str() {
        "path" => launch
            .path
            .as_deref()
            .or(launch.command.as_deref())
            .unwrap_or("path"),
        "cmd" => launch
            .command
            .as_deref()
            .or(launch.path.as_deref())
            .unwrap_or("cmd"),
        _ => "unknown",
    };
    if launch.args.is_empty() {
        label.to_string()
    } else {
        format!("{} {}", label, launch.args.join(" "))
    }
}

fn validate_launch_kind(kind: &str) -> anyhow::Result<&str> {
    match kind.trim().to_lowercase().as_str() {
        "path" | "cmd" => Ok(kind),
        other => anyhow::bail!("unsupported launch kind '{other}'"),
    }
}

fn run_window_launch(launch: &LayoutWindowLaunch) -> anyhow::Result<()> {
    validate_launch_kind(&launch.kind)?;
    match launch.kind.trim().to_lowercase().as_str() {
        "path" => {
            let path = launch
                .path
                .as_deref()
                .or(launch.command.as_deref())
                .ok_or_else(|| anyhow::anyhow!("missing path for launch"))?;
            let needs_command = !launch.args.is_empty() || launch.cwd.is_some();
            if needs_command {
                let mut cmd = std::process::Command::new(path);
                if let Some(cwd) = &launch.cwd {
                    cmd.current_dir(cwd);
                }
                if !launch.args.is_empty() {
                    cmd.args(&launch.args);
                }
                cmd.spawn()?;
            } else {
                crate::actions::exec::launch(path, None)?;
            }
        }
        "cmd" => {
            let command = launch
                .command
                .as_deref()
                .or(launch.path.as_deref())
                .ok_or_else(|| anyhow::anyhow!("missing command for launch"))?;
            let mut cmd = std::process::Command::new(command);
            if let Some(cwd) = &launch.cwd {
                cmd.current_dir(cwd);
            }
            if !launch.args.is_empty() {
                cmd.args(&launch.args);
            }
            cmd.spawn()?;
        }
        _ => {}
    }
    Ok(())
}

fn rescan_layout_with_backoff(
    layout: &Layout,
    options: LayoutWindowOptions,
    max_attempts: usize,
    total_budget: Duration,
) -> anyhow::Result<crate::windows_layout::LayoutRestorePlan> {
    let start = Instant::now();
    let mut attempt = 0;
    let mut plan = plan_layout_restore(layout, options)?;
    while plan.missing_windows > 0 && attempt < max_attempts && start.elapsed() < total_budget {
        let wait = Duration::from_millis(150 * (attempt as u64 + 1));
        std::thread::sleep(wait);
        plan = plan_layout_restore(layout, options)?;
        attempt += 1;
    }
    Ok(plan)
}

fn apply_launch_results(
    initial: &LayoutRestoreSummary,
    mut final_summary: LayoutRestoreSummary,
) -> LayoutRestoreSummary {
    let mut found = 0;
    let mut launched = 0;
    let mut missing = 0;
    for (idx, entry) in final_summary.entries.iter_mut().enumerate() {
        let initial_missing = initial
            .entries
            .get(idx)
            .map(|entry| entry.result == LayoutMatchResult::Missing)
            .unwrap_or(false);
        if initial_missing && entry.result == LayoutMatchResult::Found {
            entry.result = LayoutMatchResult::Launched;
        }
        match entry.result {
            LayoutMatchResult::Found => found += 1,
            LayoutMatchResult::Launched => launched += 1,
            LayoutMatchResult::Missing => missing += 1,
        }
    }
    final_summary.found_windows = found;
    final_summary.launched_windows = launched;
    final_summary.missing_windows = missing;
    final_summary
}

fn collect_window_launches(
    layout: &Layout,
    summary: &LayoutRestoreSummary,
    only_missing: bool,
) -> Vec<String> {
    layout
        .windows
        .iter()
        .enumerate()
        .filter_map(|(idx, window)| {
            let launch = window.launch.as_ref()?;
            if only_missing {
                let missing = summary
                    .entries
                    .get(idx)
                    .map(|entry| entry.matched_matcher.is_none())
                    .unwrap_or(false);
                if !missing {
                    return None;
                }
            }
            Some(layout_window_launch_label(launch))
        })
        .collect()
}

fn filter_layout_by_groups(layout: &Layout, only_groups: &[String]) -> Layout {
    if only_groups.is_empty() {
        return layout.clone();
    }
    let mut filtered = layout.clone();
    filtered
        .windows
        .retain(|window| matches_group_filter(window.group.as_deref(), only_groups));
    filtered
}

pub fn save_layout(name: &str, flags: Option<&str>) -> anyhow::Result<()> {
    ensure_layout_name(name)?;
    let flags = parse_flags(flags);
    if flags.dry_run {
        return Ok(());
    }

    let layout = capture_layout(name, &flags)?;
    layouts_storage::update_layouts(layouts_config_path(), move |store| {
        layouts_storage::upsert_layout(store, layout);
        Ok(true)
    })?;
    Ok(())
}

fn capture_layout(name: &str, flags: &LayoutFlags) -> anyhow::Result<Layout> {
    let windows = collect_layout_windows(LayoutWindowOptions {
        only_active_monitor: flags.only_active_monitor,
        include_minimized: flags.include_minimized,
        exclude_minimized: flags.exclude_minimized,
    })?;
    Ok(Layout {
        name: name.to_string(),
        windows,
        launches: Vec::new(),
        created_at: Some(chrono::Utc::now().to_rfc3339()),
        notes: String::new(),
        options: LayoutOptions::default(),
        ignore: Vec::new(),
    })
}

/// Execute exactly the reviewed Layout action. The caller supplies a revocable
/// authority and a one-shot effect claim. Call only from a worker.
pub fn layout_command_checked(
    receipt: &LayoutCommandReceipt,
    current: impl Fn() -> bool,
    claim: impl Fn() -> bool,
) -> anyhow::Result<()> {
    match receipt.operation() {
        LayoutOperation::Remove => {
            let path = layouts_config_path();
            let live = || current() && layouts_config_path() == path;
            if receipt.is_dashboard_remove() {
                receipt.check_path(&path)?;
                let resolved = receipt.resolved_path().ok_or_else(|| anyhow::anyhow!("Layouts file missing."))?;
                let original = receipt.snapshot().ok_or_else(|| anyhow::anyhow!("Layout not found."))?;
                let version = receipt.dashboard_version().ok_or_else(|| anyhow::anyhow!("Invalid layout receipt."))?;
                layouts_storage::remove_layout_snapshot_checked(&path, resolved, original, version, live, claim)
            } else { remove_layout_checked_with(receipt, &path, live, claim) }
        }
        LayoutOperation::Edit => edit_layout_checked_with(receipt, layouts_config_path, current, claim,
            |path, guard| crate::actions::exec::launch_association_if_current(path.as_os_str(), guard)),
        LayoutOperation::Save => save_layout_checked_with(
            receipt, layouts_config_path, &current, &claim, capture_layout,
        ),
        LayoutOperation::Load => {
            let path = layouts_config_path();
            receipt.check_path(&path)?;
            let store = layouts_storage::load_layouts(&path)?;
            receipt.check_store(&store)?;
            let layout = receipt.snapshot().ok_or_else(|| anyhow::anyhow!("Layout not found"))?;
            let flags = parse_flags(receipt.flags());
            anyhow::ensure!(current(), "Layout request was superseded");
            restore_layout(receipt.name(), &flags, layout, Some(&current), || {
                let path = layouts_config_path();
                receipt.check_path(&path)?;
                receipt.check_store(&layouts_storage::load_layouts(path)?)?;
                anyhow::ensure!(current() && claim() && current(), "Layout request was superseded");
                Ok(())
            })
        }
    }
}

fn remove_layout_checked_with(
    receipt: &LayoutCommandReceipt, path: &Path, current: impl Fn() -> bool, claim: impl Fn() -> bool,
) -> anyhow::Result<()> {
    receipt.check_path(path)?;
    let flags = parse_flags(receipt.flags());
    if flags.dry_run {
        receipt.check_store(&layouts_storage::load_layouts(path)?)?;
        anyhow::ensure!(current() && claim() && current(), "Layout request was superseded");
        return Ok(());
    }
    layouts_storage::update_layouts(path, |store| {
        receipt.check_path(path)?;
        receipt.check_store(store)?;
        anyhow::ensure!(receipt.snapshot().is_some(), "Layout not found");
        anyhow::ensure!(current() && claim() && current(), "Layout request was superseded");
        Ok(layouts_storage::remove_layout(store, receipt.name()))
    })?;
    Ok(())
}

// Keep the version publication after the guarded open, including every error
// path following successful create_new.
struct LayoutCreationPublication;
impl Drop for LayoutCreationPublication {
    fn drop(&mut self) { layouts_storage::bump_layouts_version(); }
}

fn initialize_created_layout(
    path: &Path, mut file: std::fs::File,
    initialize: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> anyhow::Result<LayoutCreationPublication> {
    let publication = LayoutCreationPublication;
    initialize(&mut file).and_then(|()| file.sync_all())
        .map_err(|error| anyhow::anyhow!("Created {} but could not initialize it: {error}", path.display()))?;
    Ok(publication)
}

fn edit_layout_checked_with(
    receipt: &LayoutCommandReceipt, config_path: impl Fn() -> PathBuf,
    current: impl Fn() -> bool, claim: impl Fn() -> bool,
    open: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use std::io::Write as _;
    let path = config_path();
    let exists = receipt.check_edit(&path)?;
    anyhow::ensure!(current() && claim() && current(), "Layout request was superseded");
    let _created = if !exists {
        if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
        anyhow::ensure!(current() && config_path() == path, "Layout request was superseded");
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        Some(initialize_created_layout(&path, file, |file|
            file.write_all(layouts_storage::DEFAULT_LAYOUTS_TEMPLATE.as_bytes()))?)
    } else { None };
    let valid = || current() && config_path() == path && if exists {
        receipt.check_edit(&path).is_ok()
    } else {
        std::fs::read(&path).is_ok_and(|bytes| bytes == layouts_storage::DEFAULT_LAYOUTS_TEMPLATE.as_bytes())
    };
    let result = open(&path, &valid).map_err(|error| if exists { error } else {
        anyhow::anyhow!("Created {} but could not open it: {error}", path.display())
    });
    result
}

fn save_layout_checked_with(
    receipt: &LayoutCommandReceipt,
    config_path: impl Fn() -> PathBuf,
    current: impl Fn() -> bool,
    claim: impl Fn() -> bool,
    capture: impl FnOnce(&str, &LayoutFlags) -> anyhow::Result<Layout>,
) -> anyhow::Result<()> {
    let path = config_path();
    receipt.check_path(&path)?;
    receipt.check_store(&layouts_storage::load_layouts(&path)?)?;
    anyhow::ensure!(current(), "Layout request was superseded");
    let flags = parse_flags(receipt.flags());
    if flags.dry_run {
        anyhow::ensure!(claim() && current(), "Layout request was superseded");
        return Ok(());
    }
    let layout = capture(receipt.name(), &flags)?;
    layouts_storage::update_layouts(&path, |store| {
        receipt.check_path(&config_path())?;
        receipt.check_store(store)?;
        anyhow::ensure!(current() && claim() && current(), "Layout request was superseded");
        layouts_storage::upsert_layout(store, layout);
        Ok(true)
    })?;
    Ok(())
}

#[cfg(test)]
mod checked_command_tests {
    use super::*;
    use crate::plugins::layout::load_layout_command_in;
    use std::cell::Cell;

    fn receipt(query: &str, path: &Path) -> LayoutCommandReceipt {
        load_layout_command_in(query, path).unwrap().remove(0).command.unwrap()
    }

    fn layout(name: &str) -> Layout {
        Layout { name: name.into(), windows: vec![], launches: vec![], created_at: None,
            notes: String::new(), options: LayoutOptions::default(), ignore: vec![] }
    }

    #[::core::prelude::v1::test]
    fn failed_initialization_publishes_partial_creation_without_clobber() {
        use std::io::Write as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let before = layouts_storage::layouts_version();
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).unwrap();
        let error = initialize_created_layout(&path, file, |file| {
            file.write_all(b"partial")?;
            Err(std::io::Error::other("injected write failure"))
        }).err().unwrap();
        assert!(error.to_string().contains("Created"));
        assert_ne!(layouts_storage::layouts_version(), before);
        assert_eq!(std::fs::read(&path).unwrap(), b"partial");
        assert!(std::fs::OpenOptions::new().write(true).create_new(true).open(&path).is_err());
    }

    #[test]
    fn checked_save_preserves_other_layouts_and_rejects_stale_target() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let save = receipt("layout save Desk --only-active-monitor --include-minimized", &path);
        let claims = Cell::new(0);
        save_layout_checked_with(&save, || path.clone(), || true, || { claims.set(claims.get()+1); true },
            |name, flags| {
                assert!(flags.only_active_monitor && flags.include_minimized);
                Ok(layout(name))
            }).unwrap();
        assert_eq!(claims.get(), 1);
        assert!(save_layout_checked_with(&save, || path.clone(), || true, || panic!("stale claim"),
            |_, _| panic!("stale capture")).is_err());
        let next = receipt("layout save Desk", &path);
        layouts_storage::update_layouts(&path, |store| {
            layouts_storage::upsert_layout(store, layout("Other")); Ok(true)
        }).unwrap();
        save_layout_checked_with(&next, || path.clone(), || true, || true, |name, _| Ok(layout(name))).unwrap();
        assert!(layouts_storage::get_layout(&layouts_storage::load_layouts(&path).unwrap(), "Other").is_some());
    }

    #[test]
    fn checked_save_failure_and_dry_run_never_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let dry = receipt("layout save Desk --dry-run", &path);
        save_layout_checked_with(&dry, || path.clone(), || true, || true, |_, _| panic!("dry capture")).unwrap();
        assert!(!path.exists());
        let save = receipt("layout save Desk", &path);
        let claims = Cell::new(0);
        assert!(save_layout_checked_with(&save, || path.clone(), || true,
            || { claims.set(claims.get()+1); false }, |name, _| Ok(layout(name))).is_err());
        assert_eq!(claims.get(), 1);
        assert!(!path.exists());
    }

    #[test]
    fn checked_load_binds_flags_action_and_full_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        layouts_storage::update_layouts(&path, |store| {
            layouts_storage::upsert_layout(store, layout("Desk")); Ok(true)
        }).unwrap();
        let rows = load_layout_command_in("layout load Desk --only Main --no-launch --dry-run", &path).unwrap();
        let command = rows[0].command.as_ref().unwrap();
        assert!(command.matches("layout load Desk --only Main --no-launch --dry-run", &rows[0].action));
        let flags = parse_flags(command.flags());
        assert!(flags.dry_run && flags.no_launch && flags.only_groups == ["Main"]);
        let mut store = layouts_storage::load_layouts(&path).unwrap();
        assert!(command.check_store(&store).is_ok());
        store.layouts[0].notes = "changed".into();
        assert!(command.check_store(&store).is_err());
        assert!(load_layout_command_in("layout load Missing", &path).unwrap().is_empty());
    }

    #[test]
    fn filtered_queries_finalize_with_effective_query_and_preserve_policy() {
        use crate::commands::{ActivationSource, CommandBus, HistoryPolicy, LauncherRunPreferences, QueryPolicy, VisibilityPolicy};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        layouts_storage::update_layouts(&path, |store| {
            layouts_storage::upsert_layout(store, layout("Desk")); Ok(true)
        }).unwrap();
        for effective in ["layout save Desk --only-active-monitor", "layout load Desk --no-launch"] {
            let row = load_layout_command_in(effective, &path).unwrap().remove(0);
            let receipt = row.command.unwrap();
            let prefs = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
            let outcome = CommandBus.complete_checked_layout_search_action(&receipt, effective, &row.action,
                ActivationSource::Enter, prefs, Ok(())).unwrap();
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert_eq!(outcome.query, QueryPolicy::Set(String::new()));
            assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
            assert!(CommandBus.complete_checked_layout_search_action(&receipt, &format!("{effective} !id:foo"),
                &row.action, ActivationSource::Enter, prefs, Ok(())).is_err());
        }
    }

    #[test]
    fn list_filters_load_rows_and_remove_rejects_changed_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        layouts_storage::update_layouts(&path, |store| {
            layouts_storage::upsert_layout(store, layout("Work"));
            layouts_storage::upsert_layout(store, layout("Home")); Ok(true)
        }).unwrap();
        let rows = load_layout_command_in("layout list wor", &path).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].action.action, "layout:load:Work");
        assert_eq!(rows[0].command.as_ref().unwrap().operation(), LayoutOperation::Load);
        let remove = receipt("layout rm Work", &path);
        layouts_storage::update_layouts(&path, |store| {
            store.layouts[0].notes = "changed".into(); Ok(true)
        }).unwrap();
        assert!(remove_layout_checked_with(&remove, &path, || true, || panic!("stale claim")).is_err());
        let remove = receipt("layout rm Work", &path);
        remove_layout_checked_with(&remove, &path, || true, || true).unwrap();
        let store = layouts_storage::load_layouts(&path).unwrap();
        assert!(layouts_storage::get_layout(&store, "Work").is_none());
        assert!(layouts_storage::get_layout(&store, "Home").is_some());
    }

    #[test]
    fn edit_creates_without_overwriting_and_reports_open_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        let missing = receipt("layout edit", &path);
        let calls = Cell::new(0);
        let error = edit_layout_checked_with(&missing, || path.clone(), || true, || true, |_, guard| {
            assert!(guard()); calls.set(calls.get()+1); anyhow::bail!("open failed")
        }).unwrap_err();
        assert!(error.to_string().contains("Created"));
        assert_eq!(calls.get(), 1);
        let original = std::fs::read(&path).unwrap();
        assert!(edit_layout_checked_with(&missing, || path.clone(), || true, || panic!("stale claim"),
            |_, _| panic!("stale open")).is_err());
        let existing = receipt("layout edit", &path);
        edit_layout_checked_with(&existing, || path.clone(), || true, || true, |_, guard| {
            assert!(guard()); Ok(())
        }).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), original);
        std::fs::write(&path, b"edited").unwrap();
        assert!(edit_layout_checked_with(&existing, || path.clone(), || true, || panic!("stale claim"),
            |_, _| panic!("stale open")).is_err());
    }
}

pub fn load_layout(name: &str, flags: Option<&str>) -> anyhow::Result<()> {
    ensure_layout_name(name)?;
    let flags = parse_flags(flags);
    let store = layouts_storage::load_layouts(layouts_config_path())?;
    let layout = layouts_storage::get_layout(&store, name)
        .ok_or_else(|| anyhow::anyhow!("layout '{name}' not found"))?;
    restore_layout(name, &flags, layout, None, || Ok(()))
}

fn restore_layout(
    name: &str,
    flags: &LayoutFlags,
    layout: &Layout,
    current: Option<&dyn Fn() -> bool>,
    before_effect: impl FnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let layout = filter_layout_by_groups(layout, &flags.only_groups);
    let plan = plan_layout_restore(
        &layout,
        LayoutWindowOptions {
            only_active_monitor: flags.only_active_monitor,
            include_minimized: flags.include_minimized,
            exclude_minimized: flags.exclude_minimized,
        },
    )?;
    let should_launch_missing =
        plan.missing_windows > 0 && !flags.no_launch && layout.options.launch_missing;
    let should_launch_global = plan.missing_windows > 0 && !flags.no_launch;
    let will_launch =
        should_launch_missing || (should_launch_global && !layout.launches.is_empty());
    before_effect()?;
    if flags.dry_run {
        let window_launches = if layout.options.launch_missing {
            collect_window_launches(&layout, &plan.summary, true)
        } else {
            Vec::new()
        };
        let contents = format_restore_summary(
            name,
            &plan.summary,
            &layout.launches,
            &window_launches,
            will_launch,
        );
        let alias = sanitize_alias(&format!("layout_restore_{name}"));
        if let Some(current) = current {
            match crate::actions::tempfiles::create_and_open_checked(&alias, &contents, current)? {
                crate::actions::tempfiles::CreateAndOpenOutcome::Opened(_) => {}
                crate::actions::tempfiles::CreateAndOpenOutcome::Published { path, reason } =>
                    anyhow::bail!("Created layout report {} but could not open it: {reason:?}", path.display()),
            }
        } else {
            let path = crate::plugins::tempfile::create_named_file(&alias, &contents)?;
            open::that(&path)?;
        }
        return Ok(());
    }
    apply_layout_restore_plan(&plan)?;
    let initial_summary = plan.summary.clone();
    let mut launched_missing: HashSet<usize> = HashSet::new();
    if should_launch_missing {
        for (idx, window) in layout.windows.iter().enumerate() {
            let missing = initial_summary
                .entries
                .get(idx)
                .map(|entry| entry.matched_matcher.is_none())
                .unwrap_or(false);
            if !missing {
                continue;
            }
            if let Some(launch) = &window.launch {
                run_window_launch(launch)?;
                launched_missing.insert(idx);
            }
        }
    }
    if should_launch_global && !layout.launches.is_empty() {
        for launch in &layout.launches {
            let mut cmd = std::process::Command::new(&launch.command);
            if let Some(cwd) = &launch.cwd {
                cmd.current_dir(cwd);
            }
            if !launch.args.is_empty() {
                cmd.args(&launch.args);
            }
            cmd.spawn()?;
        }
    }
    if should_launch_missing && !launched_missing.is_empty() {
        let refreshed = rescan_layout_with_backoff(
            &layout,
            LayoutWindowOptions {
                only_active_monitor: flags.only_active_monitor,
                include_minimized: flags.include_minimized,
                exclude_minimized: flags.exclude_minimized,
            },
            6,
            Duration::from_secs(5),
        )?;
        apply_layout_restore_plan(&refreshed)?;
        let _ = apply_launch_results(&initial_summary, refreshed.summary);
    }
    Ok(())
}

fn layout_view_document(layout: &Layout) -> (String, String) {
    let alias = sanitize_alias(&format!("layout_view_{}", layout.name));
    (alias, format_layout_view(layout))
}

/// Render only the selected saved layout. This path never plans a restore or
/// inspects live windows. Publication and association are separate outcomes.
pub fn show_layout_checked(
    receipt: &LayoutPreviewReceipt,
    current: impl Fn() -> bool,
    claim: impl Fn() -> bool,
) -> anyhow::Result<CreateAndOpenOutcome> {
    show_layout_with(
        receipt,
        layouts_config_path,
        current,
        claim,
        |alias, contents, guard| create_named_file_checked(alias, contents, guard),
        |path, guard| crate::actions::exec::launch_association_if_current(path.as_os_str(), guard),
    )
}

fn show_layout_with(
    receipt: &LayoutPreviewReceipt,
    config_path: impl Fn() -> PathBuf,
    current: impl Fn() -> bool,
    claim: impl Fn() -> bool,
    create: impl FnOnce(&str, &str, &dyn Fn() -> bool) -> anyhow::Result<CreatedTempFile>,
    launch: impl FnOnce(&Path, &dyn Fn() -> bool) -> anyhow::Result<()>,
) -> anyhow::Result<CreateAndOpenOutcome> {
    anyhow::ensure!(current(), "Layout preview was superseded");
    receipt.revalidate(&config_path())?;
    let (layout, groups) = receipt.saved();
    let (alias, contents) = layout_view_document(&filter_layout_by_groups(layout, groups));
    let valid = || current() && receipt.revalidate(&config_path()).is_ok() && current();
    let created = create(&alias, &contents, &valid)?;
    let denied = std::cell::Cell::new(false);
    let outcome = open_created_with(created, &valid, |path, guard| {
        launch(path, &|| {
            if !guard() {
                return false;
            }
            if !claim() {
                denied.set(true);
                return false;
            }
            guard()
        })
    });
    Ok(match outcome {
        CreateAndOpenOutcome::Published {
            path,
            reason: PublishedReason::OpenFailed,
        } if denied.get() => CreateAndOpenOutcome::Published {
            path,
            reason: PublishedReason::Superseded,
        },
        outcome => outcome,
    })
}

pub fn show_layout(name: &str, flags: Option<&str>) -> anyhow::Result<()> {
    ensure_layout_name(name)?;
    let flags = parse_flags(flags);
    let store = layouts_storage::load_layouts(layouts_config_path())?;
    let layout = layouts_storage::get_layout(&store, name)
        .ok_or_else(|| anyhow::anyhow!("layout '{name}' not found"))?;
    let layout = filter_layout_by_groups(layout, &flags.only_groups);
    if flags.dry_run {
        let plan = plan_layout_restore(
            &layout,
            LayoutWindowOptions {
                only_active_monitor: flags.only_active_monitor,
                include_minimized: flags.include_minimized,
                exclude_minimized: flags.exclude_minimized,
            },
        )?;
        let should_launch_missing =
            plan.missing_windows > 0 && !flags.no_launch && layout.options.launch_missing;
        let should_launch_global = plan.missing_windows > 0 && !flags.no_launch;
        let will_launch =
            should_launch_missing || (should_launch_global && !layout.launches.is_empty());
        let window_launches = if layout.options.launch_missing {
            collect_window_launches(&layout, &plan.summary, true)
        } else {
            Vec::new()
        };
        let contents = format_restore_summary(
            name,
            &plan.summary,
            &layout.launches,
            &window_launches,
            will_launch,
        );
        let alias = sanitize_alias(&format!("layout_restore_{name}"));
        let path = crate::plugins::tempfile::create_named_file(&alias, &contents)?;
        open::that(&path)?;
        return Ok(());
    }
    let (alias, contents) = layout_view_document(&layout);
    let path = crate::plugins::tempfile::create_named_file(&alias, &contents)?;
    open::that(&path)?;
    Ok(())
}

pub fn edit_layouts() -> anyhow::Result<()> {
    let settings_path = settings::settings_path();
    let result = ensure_config_file(&settings_path, &LAYOUTS_CONFIG)?;
    match &result {
        ConfigFileResult::Opened { path } | ConfigFileResult::Created { path } => {
            open::that(path)?;
        }
    }
    Ok(())
}

pub fn remove_layout(name: &str, flags: Option<&str>) -> anyhow::Result<()> {
    ensure_layout_name(name)?;
    let flags = parse_flags(flags);
    if flags.dry_run {
        let store = layouts_storage::load_layouts(layouts_config_path())?;
        if layouts_storage::get_layout(&store, name).is_none() {
            anyhow::bail!("layout '{name}' not found");
        }
        return Ok(());
    }
    let name = name.to_string();
    layouts_storage::update_layouts(layouts_config_path(), move |store| {
        if layouts_storage::get_layout(store, &name).is_none() {
            anyhow::bail!("layout '{name}' not found");
        }
        Ok(remove_saved_layout(store, &name))
    })?;
    Ok(())
}

pub fn list_layouts(flags: Option<&str>) -> anyhow::Result<()> {
    use std::fmt::Write as _;

    let flags = parse_flags(flags);
    let store = layouts_storage::load_layouts(layouts_config_path())?;
    let mut list = list_saved_layouts(&store);
    if let Some(filter) = flags.filter {
        let needle = filter.to_lowercase();
        list.retain(|name| name.to_lowercase().contains(&needle));
    }
    let mut contents = String::new();
    if list.is_empty() {
        contents.push_str("No layouts found.\n");
    } else {
        for name in list {
            writeln!(&mut contents, "- {name}")?;
        }
    }
    if flags.dry_run {
        return Ok(());
    }
    let path = crate::plugins::tempfile::create_named_file("layouts_list", &contents)?;
    open::that(&path)?;
    Ok(())
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    use crate::plugins::layout::{is_layout_show_query, load_layout_preview_in};
    use crate::plugins::tempfile::create_named_file_in;
    use std::cell::Cell;

    fn fixture(dir: &Path) -> PathBuf {
        let path = dir.join("layouts.json");
        let store = serde_json::json!({
            "version": 1,
            "layouts": [
                {"name":"Desk", "windows":[
                    {"matcher":{"title":"OwnedAlpha"}, "placement":{"rect":[0.1,0.2,0.3,0.4]}, "group":"First"},
                    {"matcher":{"title":"OwnedBeta"}, "placement":{"rect":[0.5,0.6,0.7,0.8]}, "group":"Second"}
                ]},
                {"name":"Desk --dry-run"},
                {"name":"Desk|dry_run"}
            ]
        });
        std::fs::write(&path, store.to_string()).unwrap();
        path
    }

    fn receipt(path: &Path) -> LayoutPreviewReceipt {
        load_layout_preview_in("layout show Desk --only Second", path)
            .unwrap()
            .remove(0)
            .receipt
            .unwrap()
    }

    #[test]
    fn layout_preview_keeps_individual_rows_and_only_safe_query_suggestions() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let query = "layout show Desk";
        let rows = load_layout_preview_in(query, &path).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].action.action, "layout:show:Desk");
        assert_eq!(rows[1].action.action, rows[0].action.action);
        assert_eq!(
            rows[0].action.label,
            "Window 1: title=OwnedAlpha @ any monitor [any desktop] [0.10, 0.20, 0.30, 0.40] (First)"
        );
        let first = rows[0].receipt.as_ref().unwrap();
        assert!(first.matches(query, &rows[0].action));
        assert!(!first.matches(query, &rows[1].action));
        assert!(!first.matches("layout show Desk --only First", &rows[0].action));

        for query in ["layout show", "layout show desk", "LAYOUT SHOW De"] {
            let suggestions = load_layout_preview_in(query, &path).unwrap();
            assert_eq!(suggestions.len(), 1);
            assert_eq!(suggestions[0].action.action, "query:layout show Desk");
            assert!(suggestions[0].receipt.is_none());
        }
        for query in [
            "layout show Desk --only second",
            "layout show Desk --only=second",
        ] {
            let filtered = load_layout_preview_in(query, &path).unwrap();
            assert_eq!(filtered.len(), 1);
            assert!(
                filtered[0]
                    .action
                    .label
                    .starts_with("Window 1: title=OwnedBeta ")
            );
            assert_eq!(filtered[0].action.action, "layout:show:Desk|only=second");
        }
        for query in [
            "layout show Desk --dry-run",
            "layout show Desk --only --dry-run",
            "layout show Desk --only=",
            "layout show Desk --filter",
            "layout show Desk|dry_run",
            "layout load Desk",
            "layout save Desk",
            "layout edit",
            "layout rm Desk",
            "layoutshow Desk",
        ] {
            assert!(!is_layout_show_query(query), "{query}");
        }
    }

    #[test]
    fn layout_preview_checks_source_path_and_selected_snapshot_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let selected = receipt(&path);
        let other = dir.path().join("other.json");
        std::fs::copy(&path, &other).unwrap();
        for source in [&other, &path] {
            if source == &path {
                let changed = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("OwnedAlpha", "Updated");
                std::fs::write(&path, changed).unwrap();
            }
            let result = show_layout_with(
                &selected,
                || source.to_path_buf(),
                || true,
                || panic!("unexpected claim"),
                |_, _, _| panic!("stale layout published"),
                |_, _| panic!("stale layout opened"),
            );
            assert!(result.is_err());
        }
    }

    #[test]
    fn layout_preview_fake_viewer_opens_only_exact_filtered_document_and_keeps_failed_publication()
    {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let selected = receipt(&path);
        let claims = Cell::new(0);
        let run = |fail: bool| {
            show_layout_with(
                &selected,
                || path.clone(),
                || true,
                || {
                    claims.set(claims.get() + 1);
                    true
                },
                |alias, text, guard| create_named_file_in(dir.path(), alias, text, guard),
                |published, guard| {
                    anyhow::ensure!(guard());
                    let text = std::fs::read_to_string(published)?;
                    assert!(text.contains("Layout: Desk"));
                    assert!(text.contains("Groups: Second"));
                    assert!(text.contains("title regex: OwnedBeta"));
                    assert!(!text.contains("OwnedAlpha"));
                    anyhow::ensure!(!fail, "fake viewer failed");
                    Ok(())
                },
            )
            .unwrap()
        };
        let CreateAndOpenOutcome::Opened(first) = run(false) else {
            panic!("expected open")
        };
        let CreateAndOpenOutcome::Published {
            path: second,
            reason: PublishedReason::OpenFailed,
        } = run(true)
        else {
            panic!("expected a preserved document")
        };
        assert_eq!(claims.get(), 2);
        assert_ne!(first, second);
        assert_eq!(
            std::fs::read(first).unwrap(),
            std::fs::read(second).unwrap()
        );
    }

    #[test]
    fn layout_preview_rechecks_saved_source_after_claim_and_preserves_published_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path());
        let selected = receipt(&path);
        let result = show_layout_with(
            &selected,
            || path.clone(),
            || true,
            || {
                std::fs::write(&path, r#"{"version":1,"layouts":[]}"#).unwrap();
                true
            },
            |alias, text, guard| create_named_file_in(dir.path(), alias, text, guard),
            |_, guard| {
                anyhow::ensure!(guard(), "superseded");
                panic!("changed layout opened")
            },
        )
        .unwrap();
        let CreateAndOpenOutcome::Published {
            path,
            reason: PublishedReason::Superseded,
        } = result
        else {
            panic!("expected a superseded publication")
        };
        assert!(std::fs::read_to_string(path).unwrap().contains("OwnedBeta"));
    }
}
