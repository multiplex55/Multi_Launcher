use super::{
    BackgroundLoader, RefreshMode, TimedCache, Widget, WidgetAction, WidgetSettingsContext,
    WidgetSettingsUiResult, default_refresh_throttle_secs, edit_typed_settings, refresh_schedule,
    refresh_settings_ui, run_refresh_schedule,
};
use crate::actions::Action;
use crate::dashboard::dashboard::{DashboardContext, WidgetActivation};
use crate::plugins::layouts_storage::{
    self, Layout, LayoutMatch, LayoutStore, layouts_config_path,
};
use crate::windows_layout::{LayoutWindowOptions, collect_layout_windows};
use chrono::Utc;
use eframe::egui;
use rfd::FileDialog;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

fn default_refresh_interval() -> f32 {
    30.0
}

fn default_show_health_indicator() -> bool {
    true
}

fn default_autosave_on_change() -> bool {
    false
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayoutsConfig {
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval_secs: f32,
    #[serde(default)]
    pub refresh_mode: RefreshMode,
    #[serde(default = "default_refresh_throttle_secs")]
    pub refresh_throttle_secs: f32,
    #[serde(default = "default_show_health_indicator")]
    pub show_health_indicator: bool,
    #[serde(default = "default_autosave_on_change")]
    pub autosave_on_change: bool,
}

impl Default for LayoutsConfig {
    fn default() -> Self {
        Self {
            refresh_interval_secs: default_refresh_interval(),
            refresh_mode: RefreshMode::Auto,
            refresh_throttle_secs: default_refresh_throttle_secs(),
            show_health_indicator: default_show_health_indicator(),
            autosave_on_change: default_autosave_on_change(),
        }
    }
}

#[derive(Debug, Clone)]
struct LayoutHealth {
    matched: usize,
    expected: usize,
}

#[derive(Debug, Clone)]
struct LayoutSummary {
    name: String,
    created_at: Option<String>,
    notes: Option<String>,
    health: Option<LayoutHealth>,
}

#[derive(Debug, Clone)]
struct LayoutsData {
    layouts: Vec<LayoutSummary>,
    store: LayoutStore,
    config_exists: bool,
}

#[derive(Debug, Clone)]
struct StatusMessage {
    text: String,
    color: egui::Color32,
}

#[derive(Debug, Clone)]
struct PendingImport {
    layout: Layout,
    source: PathBuf,
}

#[derive(Debug)]
enum LayoutRequestKind {
    Refresh,
    Save(Layout),
    Duplicate(Layout),
    Rename {
        from: String,
        to: String,
        select: bool,
    },
    ImportNew(Layout),
    ReadImport(PathBuf),
    Export {
        path: PathBuf,
        layout: Layout,
    },
}

#[derive(Debug)]
struct LayoutRequest {
    generation: u64,
    cfg: LayoutsConfig,
    path: PathBuf,
    kind: LayoutRequestKind,
}

#[derive(Debug)]
struct LayoutResult {
    generation: u64,
    class: LayoutOperationClass,
    data: Option<LayoutsData>,
    selected: Option<Layout>,
    imported: Option<PendingImport>,
    message: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LayoutOperationClass {
    Snapshot,
    Mutation,
    ImportRead,
    Export,
}

pub struct LayoutsWidget {
    cfg: LayoutsConfig,
    cache: TimedCache<LayoutsData>,
    error: Option<String>,
    loader: BackgroundLoader<LayoutRequest, LayoutResult>,
    pending_requests: VecDeque<LayoutRequest>,
    next_generation: u64,
    applied_generation: u64,
    latest_mutation_generation: u64,
    refresh_pending: bool,
    rename_target: Option<String>,
    rename_value: String,
    active_layout_name: Option<String>,
    active_layout: Option<Layout>,
    last_saved_layout: Option<Layout>,
    dirty: bool,
    status: Option<StatusMessage>,
    pending_import: Option<PendingImport>,
}

impl LayoutsWidget {
    pub fn new(cfg: LayoutsConfig) -> Self {
        let interval = Duration::from_secs_f32(cfg.refresh_interval_secs.max(1.0));
        Self {
            cfg,
            cache: TimedCache::new(
                LayoutsData {
                    layouts: Vec::new(),
                    store: LayoutStore::default(),
                    config_exists: false,
                },
                interval,
            ),
            error: None,
            loader: BackgroundLoader::new(Self::execute_request),
            pending_requests: VecDeque::new(),
            next_generation: 0,
            applied_generation: 0,
            latest_mutation_generation: 0,
            refresh_pending: false,
            rename_target: None,
            rename_value: String::new(),
            active_layout_name: None,
            active_layout: None,
            last_saved_layout: None,
            dirty: false,
            status: None,
            pending_import: None,
        }
    }

    pub fn settings_ui(
        ui: &mut egui::Ui,
        value: &mut serde_json::Value,
        ctx: &WidgetSettingsContext<'_>,
    ) -> WidgetSettingsUiResult {
        edit_typed_settings(ui, value, ctx, |ui, cfg: &mut LayoutsConfig, _ctx| {
            let mut changed = false;
            changed |= refresh_settings_ui(
                ui,
                ctx,
                "layouts",
                &mut cfg.refresh_interval_secs,
                &mut cfg.refresh_mode,
                &mut cfg.refresh_throttle_secs,
                None,
                "Layouts are cached between refreshes.",
            );
            let response = ui.checkbox(&mut cfg.show_health_indicator, "Show health indicator");
            ctx.register_jump_mode_target(
                ui,
                &response,
                "layouts/show-health",
                "Show health indicator",
                crate::gui::jump_mode::TargetKind::Checkbox,
            );
            changed |= response.changed();
            let response = ui.checkbox(&mut cfg.autosave_on_change, "Autosave on change");
            ctx.register_jump_mode_target(
                ui,
                &response,
                "layouts/autosave",
                "Autosave on change",
                crate::gui::jump_mode::TargetKind::Checkbox,
            );
            changed |= response.changed();
            changed
        })
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_secs_f32(self.cfg.refresh_interval_secs.max(1.0))
    }

    fn update_interval(&mut self) {
        self.cache.set_interval(self.refresh_interval());
    }

    fn set_status(&mut self, text: impl Into<String>, color: egui::Color32) {
        self.status = Some(StatusMessage {
            text: text.into(),
            color,
        });
    }

    fn update_dirty(&mut self) {
        self.dirty = self.active_layout != self.last_saved_layout;
    }

    fn enqueue(&mut self, kind: LayoutRequestKind) -> Result<(), String> {
        const MAX_PENDING_OPERATIONS: usize = 32;
        if self.pending_requests.len() >= MAX_PENDING_OPERATIONS {
            if let Some(index) = self
                .pending_requests
                .iter()
                .position(|request| matches!(request.kind, LayoutRequestKind::Refresh))
            {
                self.pending_requests.remove(index);
            } else {
                return Err("Layout operation queue is busy; retry shortly.".into());
            }
        }
        self.next_generation += 1;
        let generation = self.next_generation;
        if matches!(
            kind,
            LayoutRequestKind::Save(_)
                | LayoutRequestKind::Duplicate(_)
                | LayoutRequestKind::Rename { .. }
                | LayoutRequestKind::ImportNew(_)
        ) {
            self.latest_mutation_generation = generation;
        }
        self.pending_requests.push_back(LayoutRequest {
            generation,
            cfg: self.cfg.clone(),
            path: layouts_config_path().to_path_buf(),
            kind,
        });
        Ok(())
    }

    fn load_active_layout(&mut self, name: &str) -> Result<(), String> {
        let layout = layouts_storage::get_layout(&self.cache.data.store, name)
            .ok_or_else(|| "Layout not found.".to_string())?
            .clone();
        self.active_layout_name = Some(name.to_string());
        self.active_layout = Some(layout.clone());
        self.last_saved_layout = Some(layout);
        self.dirty = false;
        Ok(())
    }

    fn save_layout(&mut self, layout: Layout) -> Result<(), String> {
        self.enqueue(LayoutRequestKind::Save(layout))
    }

    fn apply_layout_change(&mut self, layout: Layout) -> Result<(), String> {
        self.active_layout_name = Some(layout.name.clone());
        self.active_layout = Some(layout.clone());
        if self.cfg.autosave_on_change {
            self.save_layout(layout)?;
        } else {
            self.update_dirty();
        }
        Ok(())
    }

    fn unique_layout_name(base: &str, store: &LayoutStore, suffix: &str) -> String {
        if !store.layouts.iter().any(|layout| layout.name == base) {
            return base.to_string();
        }
        let mut idx = 1;
        loop {
            let candidate = if idx == 1 {
                format!("{base}{suffix}")
            } else {
                format!("{base}{suffix} {idx}")
            };
            if !store.layouts.iter().any(|layout| layout.name == candidate) {
                return candidate;
            }
            idx += 1;
        }
    }

    fn duplicate_active_layout(&mut self) -> Result<String, String> {
        let Some(layout) = self.active_layout.clone() else {
            return Err("No active layout selected.".to_string());
        };
        let display_name = format!("{} (copy)", layout.name);
        self.enqueue(LayoutRequestKind::Duplicate(layout))?;
        Ok(display_name)
    }

    fn revert_active_layout(&mut self) -> Result<(), String> {
        let Some(name) = self.active_layout_name.clone() else {
            return Err("No active layout selected.".to_string());
        };
        self.load_active_layout(&name)?;
        Ok(())
    }

    fn export_active_layout(&mut self) -> Result<bool, String> {
        let Some(layout) = self.active_layout.clone() else {
            return Err("No active layout selected.".to_string());
        };
        let path = FileDialog::new()
            .set_file_name(format!("{}.json", layout.name))
            .save_file();
        self.enqueue_export_choice(layout, path)
    }

    fn enqueue_export_choice(
        &mut self,
        layout: Layout,
        path: Option<PathBuf>,
    ) -> Result<bool, String> {
        let Some(path) = path else {
            return Ok(false);
        };
        self.enqueue(LayoutRequestKind::Export { path, layout })?;
        Ok(true)
    }

    fn parse_layout_json(contents: &str) -> Result<Layout, String> {
        if let Ok(layout) = serde_json::from_str::<Layout>(contents) {
            return Ok(layout);
        }
        let store = serde_json::from_str::<LayoutStore>(contents)
            .map_err(|err| format!("Invalid layout JSON: {err}"))?;
        if store.layouts.len() == 1 {
            return Ok(store.layouts[0].clone());
        }
        Err("JSON must contain a single layout.".to_string())
    }

    fn begin_import(&mut self, path: PathBuf) -> Result<(), String> {
        self.enqueue(LayoutRequestKind::ReadImport(path))
    }

    fn maybe_refresh(
        &mut self,
        ctx: &DashboardContext<'_>,
        repaint: &egui::Context,
        visible: bool,
    ) {
        if !visible {
            return;
        }
        self.update_interval();
        if let Some(result) = self.loader.poll() {
            self.apply_result(result);
        }
        let schedule = refresh_schedule(
            self.refresh_interval(),
            self.cfg.refresh_mode,
            false,
            self.cfg.refresh_throttle_secs,
        );
        if run_refresh_schedule(
            ctx,
            schedule,
            &mut self.refresh_pending,
            &mut self.cache.last_refresh,
        ) && !self
            .pending_requests
            .iter()
            .any(|request| matches!(request.kind, LayoutRequestKind::Refresh))
        {
            let _ = self.enqueue(LayoutRequestKind::Refresh);
        }
        if !self.loader.is_in_flight()
            && let Some(request) = self.pending_requests.pop_front()
            && self.loader.request(request, repaint)
        {
            self.cache.last_refresh = std::time::Instant::now();
        }
    }

    fn apply_result(&mut self, result: LayoutResult) {
        let snapshot_result = matches!(
            result.class,
            LayoutOperationClass::Snapshot | LayoutOperationClass::Mutation
        );
        if snapshot_result
            && (result.generation < self.applied_generation
                || result.generation < self.latest_mutation_generation)
        {
            return;
        }
        if snapshot_result {
            self.applied_generation = result.generation;
        }
        self.error = result.error;
        if let Some(data) = result.data {
            self.cache.refresh(|cache| *cache = data);
        }
        if let Some(layout) = result.selected {
            self.active_layout_name = Some(layout.name.clone());
            self.active_layout = Some(layout.clone());
            self.last_saved_layout = Some(layout);
            self.dirty = false;
        }
        if let Some(imported) = result.imported {
            self.pending_import = Some(imported);
        }
        if let Some(message) = result.message {
            self.set_status(message, egui::Color32::GREEN);
        }
    }

    fn load_layouts_at(
        cfg: &LayoutsConfig,
        path: &std::path::Path,
    ) -> (LayoutsData, Option<String>) {
        let config_exists = path.exists();
        let store = match layouts_storage::load_layouts(path) {
            Ok(store) => store,
            Err(err) => {
                return (
                    LayoutsData {
                        layouts: Vec::new(),
                        store: LayoutStore::default(),
                        config_exists,
                    },
                    Some(format!("Failed to load layouts: {err}")),
                );
            }
        };
        (Self::data_from_store(cfg, store, config_exists), None)
    }

    fn data_from_store(
        cfg: &LayoutsConfig,
        store: LayoutStore,
        config_exists: bool,
    ) -> LayoutsData {
        let health = if cfg.show_health_indicator {
            Self::collect_health(&store.layouts)
        } else {
            vec![None; store.layouts.len()]
        };
        let layouts = store
            .layouts
            .iter()
            .zip(health)
            .map(|(layout, health)| LayoutSummary {
                name: layout.name.clone(),
                created_at: layout.created_at.clone(),
                notes: if layout.notes.trim().is_empty() {
                    None
                } else {
                    Some(layout.notes.trim().to_string())
                },
                health,
            })
            .collect();
        LayoutsData {
            layouts,
            store,
            config_exists,
        }
    }

    fn execute_request(request: LayoutRequest) -> LayoutResult {
        let generation = request.generation;
        let class = match &request.kind {
            LayoutRequestKind::Refresh => LayoutOperationClass::Snapshot,
            LayoutRequestKind::ReadImport(_) => LayoutOperationClass::ImportRead,
            LayoutRequestKind::Export { .. } => LayoutOperationClass::Export,
            _ => LayoutOperationClass::Mutation,
        };
        let result = (|| -> Result<(Option<LayoutsData>, Option<Layout>, Option<PendingImport>, Option<String>), String> {
            match request.kind {
                LayoutRequestKind::Refresh => {
                    let (data, error) = Self::load_layouts_at(&request.cfg, &request.path);
                    if let Some(error) = error {
                        return Err(error);
                    }
                    Ok((Some(data), None, None, None))
                }
                LayoutRequestKind::ReadImport(path) => {
                    let contents = std::fs::read_to_string(&path)
                        .map_err(|err| format!("Failed to read file: {err}"))?;
                    let layout = Self::parse_layout_json(&contents)?;
                    Ok((None, None, Some(PendingImport { layout, source: path }), Some("Layout loaded. Choose how to import.".into())))
                }
                LayoutRequestKind::Export { path, layout } => {
                    let json = serde_json::to_string_pretty(&layout)
                        .map_err(|err| format!("Serialize failed: {err}"))?;
                    std::fs::write(path, json)
                        .map_err(|err| format!("Failed to write layout: {err}"))?;
                    Ok((None, None, None, Some("Exported layout.".into())))
                }
                kind => {
                    let mut selected = None;
                    let mut message = String::new();
                    let store = layouts_storage::update_layouts(&request.path, |store| {
                        (selected, message) = match kind {
                            LayoutRequestKind::Save(layout) => {
                                layouts_storage::upsert_layout(store, layout.clone());
                                (Some(layout), "Layout updated.".to_string())
                            }
                            LayoutRequestKind::Duplicate(mut layout) => {
                                layout.name =
                                    Self::unique_layout_name(&layout.name, store, " (copy)");
                                layout.created_at = Some(Utc::now().to_rfc3339());
                                layouts_storage::upsert_layout(store, layout.clone());
                                let message = format!("Duplicated layout as '{}'.", layout.name);
                                (Some(layout), message)
                            }
                            LayoutRequestKind::Rename { from, to, select } => {
                                if store.layouts.iter().any(|layout| layout.name == to) {
                                    return Err(anyhow::anyhow!(
                                        "A layout with that name already exists."
                                    ));
                                }
                                let layout = store
                                    .layouts
                                    .iter_mut()
                                    .find(|layout| layout.name == from)
                                    .ok_or_else(|| anyhow::anyhow!("Layout not found."))?;
                                layout.name = to;
                                (
                                    select.then(|| layout.clone()),
                                    "Layout renamed.".to_string(),
                                )
                            }
                            LayoutRequestKind::ImportNew(mut layout) => {
                                layout.name =
                                    Self::unique_layout_name(&layout.name, store, " (imported)");
                                layouts_storage::upsert_layout(store, layout.clone());
                                (Some(layout), "Layout imported.".to_string())
                            }
                            _ => unreachable!(),
                        };
                        Ok(true)
                    })
                    .map_err(|err| format!("Failed to update layouts: {err}"))?;
                    let data = Self::data_from_store(&request.cfg, store, true);
                    Ok((Some(data), selected, None, Some(message)))
                }
            }
        })();
        match result {
            Ok((data, selected, imported, message)) => LayoutResult {
                generation,
                class,
                data,
                selected,
                imported,
                message,
                error: None,
            },
            Err(error) => LayoutResult {
                generation,
                class,
                data: None,
                selected: None,
                imported: None,
                message: None,
                error: Some(error),
            },
        }
    }

    fn collect_health(layouts: &[Layout]) -> Vec<Option<LayoutHealth>> {
        if layouts.is_empty() {
            return Vec::new();
        }
        let windows = collect_layout_windows(LayoutWindowOptions::default()).unwrap_or_default();
        let candidates: Vec<LayoutMatch> =
            windows.into_iter().map(|window| window.matcher).collect();
        layouts
            .iter()
            .map(|layout| Self::layout_health(layout, &candidates))
            .collect()
    }

    fn layout_health(layout: &Layout, candidates: &[LayoutMatch]) -> Option<LayoutHealth> {
        layout_health(layout, candidates)
    }

    fn metadata_text(layout: &LayoutSummary) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(created) = &layout.created_at {
            parts.push(format!("Created {created}"));
        }
        if let Some(notes) = &layout.notes {
            parts.push(notes.clone());
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" · "))
        }
    }

    fn action(label: String, action: String) -> WidgetAction {
        WidgetAction {
            action: Action {
                label,
                desc: "Layout".into(),
                action,
                args: None,
            },
            query_override: None,
        }
    }

    fn rename_layout(&mut self, from: &str, to: &str) -> Result<(), String> {
        let new_name = to.trim();
        if new_name.is_empty() {
            return Err("Layout name cannot be empty.".to_string());
        }
        if new_name == from {
            return Ok(());
        }
        self.enqueue(LayoutRequestKind::Rename {
            from: from.to_string(),
            to: new_name.to_string(),
            select: self.active_layout_name.as_deref() == Some(from),
        })
    }

    fn health_label(health: &LayoutHealth) -> (String, egui::Color32) {
        let text = format!("{}/{}", health.matched, health.expected);
        let color = if health.expected == 0 || health.matched == health.expected {
            egui::Color32::GREEN
        } else if health.matched == 0 {
            egui::Color32::RED
        } else {
            egui::Color32::YELLOW
        };
        (text, color)
    }
}

impl Default for LayoutsWidget {
    fn default() -> Self {
        Self::new(LayoutsConfig::default())
    }
}

impl Widget for LayoutsWidget {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        let visible = ui.is_rect_visible(ui.available_rect_before_wrap());
        self.maybe_refresh(ctx, ui.ctx(), visible);

        if let Some(err) = &self.error {
            ui.colored_label(egui::Color32::YELLOW, err);
        }
        if let Some(status) = &self.status {
            ui.colored_label(status.color, &status.text);
        }

        if self.cache.data.layouts.is_empty() {
            ui.label("No layouts saved.");
            return None;
        }

        let layout_names: Vec<String> = self
            .cache
            .data
            .layouts
            .iter()
            .map(|layout| layout.name.clone())
            .collect();
        if self.active_layout_name.is_none() {
            if let Some(first) = layout_names.first()
                && let Err(err) = self.load_active_layout(first)
            {
                self.error = Some(err);
            }
        } else if let Some(active) = &self.active_layout_name
            && !layout_names.iter().any(|name| name == active)
        {
            self.active_layout_name = None;
            self.active_layout = None;
            self.last_saved_layout = None;
            self.dirty = false;
        }

        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label("Active layout");
                let mut selected = self.active_layout_name.clone().unwrap_or_default();
                egui::ComboBox::from_id_salt("active_layout_combo")
                    .selected_text(selected.clone())
                    .show_ui(ui, |ui| {
                        for name in &layout_names {
                            if ui.selectable_label(name == &selected, name).clicked() {
                                selected = name.clone();
                            }
                        }
                    });
                if !selected.is_empty()
                    && self.active_layout_name.as_deref() != Some(selected.as_str())
                    && let Err(err) = self.load_active_layout(&selected)
                {
                    self.error = Some(err);
                }
                if self.dirty {
                    ui.colored_label(egui::Color32::YELLOW, "Unsaved changes");
                }
            });
            ui.horizontal(|ui| {
                let has_active = self.active_layout.is_some();
                ui.add_enabled_ui(has_active, |ui| {
                    if ui.button("Update layout").clicked()
                        && let Some(layout) = self.active_layout.clone()
                    {
                        if let Err(err) = self.save_layout(layout) {
                            self.set_status(err, egui::Color32::YELLOW);
                        } else {
                            self.set_status("Update queued.", egui::Color32::YELLOW);
                        }
                    }
                    if ui.button("Duplicate layout").clicked() {
                        match self.duplicate_active_layout() {
                            Ok(_) => self.set_status("Duplicate queued.", egui::Color32::YELLOW),
                            Err(err) => self.set_status(err, egui::Color32::YELLOW),
                        }
                    }
                    if ui.button("Revert layout").clicked() {
                        match self.revert_active_layout() {
                            Ok(()) => {
                                self.set_status("Reverted layout.", egui::Color32::GREEN);
                            }
                            Err(err) => self.set_status(err, egui::Color32::YELLOW),
                        }
                    }
                    if ui.button("Export layout").clicked() {
                        match self.export_active_layout() {
                            Ok(true) => {
                                self.set_status("Export queued.", egui::Color32::YELLOW);
                            }
                            Ok(false) => {}
                            Err(err) => self.set_status(err, egui::Color32::YELLOW),
                        }
                    }
                    if ui.button("Import layout").clicked()
                        && let Some(path) = FileDialog::new().pick_file()
                    {
                        match self.begin_import(path) {
                            Ok(()) => {
                                self.set_status("Import read queued.", egui::Color32::YELLOW);
                            }
                            Err(err) => self.set_status(err, egui::Color32::YELLOW),
                        }
                    }
                });
            });
            if let Some(pending) = self.pending_import.clone() {
                ui.separator();
                ui.label(format!(
                    "Import layout '{}' from {}",
                    pending.layout.name,
                    pending.source.display()
                ));
                ui.horizontal(|ui| {
                    if ui.button("Replace current").clicked() {
                        let Some(active_name) = self.active_layout_name.clone() else {
                            self.set_status(
                                "No active layout selected for replace.",
                                egui::Color32::YELLOW,
                            );
                            self.pending_import = None;
                            return;
                        };
                        let mut imported = pending.layout.clone();
                        imported.name = active_name;
                        match self.apply_layout_change(imported) {
                            Ok(()) => {
                                self.set_status("Layout replaced.", egui::Color32::GREEN);
                                if !self.cfg.autosave_on_change {
                                    self.dirty = true;
                                }
                            }
                            Err(err) => self.set_status(err, egui::Color32::YELLOW),
                        }
                        self.pending_import = None;
                    }
                    if ui.button("Import as new").clicked() {
                        match self.enqueue(LayoutRequestKind::ImportNew(pending.layout.clone())) {
                            Ok(()) => self.set_status("Import queued.", egui::Color32::YELLOW),
                            Err(error) => self.set_status(error, egui::Color32::YELLOW),
                        }
                        self.pending_import = None;
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending_import = None;
                    }
                });
            }
        });
        ui.add_space(6.0);

        let mut selected = None;
        let layouts = self.cache.data.layouts.clone();
        for layout in layouts {
            let is_renaming = self.rename_target.as_deref() == Some(layout.name.as_str());
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(&layout.name);
                        if let Some(meta) = Self::metadata_text(&layout) {
                            ui.label(egui::RichText::new(meta).small());
                        }
                    });

                    if let Some(health) = &layout.health {
                        let (text, color) = Self::health_label(health);
                        ui.colored_label(color, text)
                            .on_hover_text("Matched windows / expected windows");
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("⋯", |ui| {
                            if ui.button("Dry run").clicked() {
                                selected = Some(Self::action(
                                    format!("Dry run layout {}", layout.name),
                                    format!("layout:load:{}|dry_run", layout.name),
                                ));
                                ui.close();
                            }
                            let layouts_path = layouts_config_path();
                            let layouts_exists = self.cache.data.config_exists;
                            let layouts_label = if layouts_exists {
                                "Edit layouts.json"
                            } else {
                                "Create layouts.json"
                            };
                            if ui.button(layouts_label).clicked() {
                                selected = Some(Self::action(
                                    format!(
                                        "{} ({})",
                                        layouts_label,
                                        layouts_path.to_string_lossy()
                                    ),
                                    "layout:edit".to_string(),
                                ));
                                ui.close();
                            }
                            if ui.button("Rename").clicked() {
                                self.rename_target = Some(layout.name.clone());
                                self.rename_value = layout.name.clone();
                                ui.close();
                            }
                            if ui.button("Delete").clicked() {
                                selected = Some(Self::action(
                                    format!("Remove layout {}", layout.name),
                                    format!("layout:rm:{}", layout.name),
                                ));
                                ui.close();
                            }
                        });

                        if ui.button("Restore").clicked() {
                            selected = Some(Self::action(
                                format!("Load layout {}", layout.name),
                                format!("layout:load:{}", layout.name),
                            ));
                        }
                    });
                });

                if is_renaming {
                    ui.horizontal(|ui| {
                        ui.label("Rename to");
                        ui.text_edit_singleline(&mut self.rename_value);
                        if ui.button("Save").clicked() {
                            let target = layout.name.clone();
                            let rename_value = self.rename_value.clone();
                            match self.rename_layout(&target, &rename_value) {
                                Ok(()) => {
                                    self.error = None;
                                    self.refresh_pending = true;
                                    self.cache.invalidate();
                                }
                                Err(err) => {
                                    self.error = Some(err);
                                }
                            }
                            self.rename_target = None;
                        }
                        if ui.button("Cancel").clicked() {
                            self.rename_target = None;
                        }
                    });
                }
            });
            ui.add_space(4.0);
        }

        selected
    }

    fn on_config_updated(&mut self, settings: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<LayoutsConfig>(settings.clone()) {
            self.cfg = cfg;
            self.update_interval();
            self.cache.invalidate();
            self.refresh_pending = true;
        }
    }

    fn header_ui(
        &mut self,
        ui: &mut egui::Ui,
        _ctx: &DashboardContext<'_>,
    ) -> Option<WidgetAction> {
        let schedule = refresh_schedule(
            self.refresh_interval(),
            self.cfg.refresh_mode,
            false,
            self.cfg.refresh_throttle_secs,
        );
        let tooltip = match schedule.mode {
            RefreshMode::Manual => "Manual refresh only.".to_string(),
            RefreshMode::Throttled => {
                format!(
                    "Minimum refresh interval {:.0}s.",
                    schedule.throttle.as_secs_f32()
                )
            }
            RefreshMode::Auto => format!(
                "Cached for {:.0}s. Refresh to rescan layouts.",
                self.cfg.refresh_interval_secs
            ),
        };
        let mut action = None;
        ui.horizontal(|ui| {
            if ui.small_button("Refresh").on_hover_text(tooltip).clicked() {
                self.refresh_pending = true;
            }
            if ui.small_button("Create new").clicked() {
                action = Some(Self::action(
                    "layout save <name>".into(),
                    "query:layout save ".into(),
                ));
            }
        });
        action
    }
}

#[cfg(windows)]
fn matches_title_regex(pattern: &str, title: &str) -> bool {
    regex::RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .map(|re| re.is_match(title))
        .unwrap_or(false)
}

#[cfg(windows)]
fn is_rule_match(rule: &LayoutMatch, candidate: &LayoutMatch) -> bool {
    if rule.app_id.is_none()
        && rule.process.is_none()
        && rule.class.is_none()
        && rule.title.is_none()
    {
        return false;
    }
    let app_ok = match (&rule.app_id, &candidate.app_id) {
        (Some(rule), Some(candidate)) => rule.eq_ignore_ascii_case(candidate),
        (Some(_), None) => false,
        (None, _) => true,
    };
    let process_ok = match (&rule.process, &candidate.process) {
        (Some(rule), Some(candidate)) => rule.eq_ignore_ascii_case(candidate),
        (Some(_), None) => false,
        (None, _) => true,
    };
    let class_ok = match (&rule.class, &candidate.class) {
        (Some(rule), Some(candidate)) => rule.eq_ignore_ascii_case(candidate),
        (Some(_), None) => false,
        (None, _) => true,
    };
    let title_ok = match (&rule.title, &candidate.title) {
        (Some(rule), Some(candidate)) => matches_title_regex(rule, candidate),
        (Some(_), None) => false,
        (None, _) => true,
    };
    app_ok && process_ok && class_ok && title_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout(name: &str) -> Layout {
        Layout {
            name: name.into(),
            windows: Vec::new(),
            launches: Vec::new(),
            created_at: None,
            notes: String::new(),
            options: Default::default(),
            ignore: Vec::new(),
        }
    }

    #[test]
    fn active_layout_is_selected_from_worker_snapshot() {
        let layout = layout("Snapshot layout");
        let mut widget = LayoutsWidget::default();
        widget.cache.data.store.layouts.push(layout.clone());

        widget.load_active_layout("Snapshot layout").unwrap();

        assert_eq!(widget.active_layout, Some(layout.clone()));
        assert_eq!(widget.last_saved_layout, Some(layout));
        assert!(!widget.dirty);
    }

    #[test]
    fn mutation_merges_external_edit_and_stale_refresh_cannot_replace_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        layouts_storage::save_layouts(
            &path,
            &LayoutStore {
                layouts: vec![layout("initial")],
                ..LayoutStore::default()
            },
        )
        .unwrap();
        let cfg = LayoutsConfig {
            show_health_indicator: false,
            ..LayoutsConfig::default()
        };
        let stale = LayoutsWidget::execute_request(LayoutRequest {
            generation: 1,
            cfg: cfg.clone(),
            path: path.clone(),
            kind: LayoutRequestKind::Refresh,
        });
        layouts_storage::save_layouts(
            &path,
            &LayoutStore {
                layouts: vec![layout("initial"), layout("external")],
                ..LayoutStore::default()
            },
        )
        .unwrap();
        let mutation = LayoutsWidget::execute_request(LayoutRequest {
            generation: 2,
            cfg,
            path: path.clone(),
            kind: LayoutRequestKind::Save(layout("widget")),
        });
        let disk = layouts_storage::load_layouts(&path).unwrap();
        assert_eq!(
            disk.layouts
                .iter()
                .map(|layout| layout.name.as_str())
                .collect::<Vec<_>>(),
            vec!["initial", "external", "widget"]
        );

        let mut widget = LayoutsWidget::default();
        widget.apply_result(mutation);
        widget.apply_result(stale);
        assert_eq!(widget.applied_generation, 2);
        assert!(
            widget
                .cache
                .data
                .store
                .layouts
                .iter()
                .any(|layout| layout.name == "external")
        );
        assert!(
            widget
                .cache
                .data
                .store
                .layouts
                .iter()
                .any(|layout| layout.name == "widget")
        );
    }

    #[test]
    fn invalid_store_rejects_mutation_and_refresh_retains_last_good_then_recovers() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("layouts.json");
        let original = b"{broken";
        std::fs::write(&path, original).unwrap();
        let config = LayoutsConfig {
            show_health_indicator: false,
            ..LayoutsConfig::default()
        };
        let mutation = LayoutsWidget::execute_request(LayoutRequest {
            generation: 1,
            cfg: config.clone(),
            path: path.clone(),
            kind: LayoutRequestKind::Save(layout("rejected")),
        });
        assert!(mutation.error.is_some());
        assert!(mutation.data.is_none());
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let mut widget = LayoutsWidget::default();
        widget.cache.data.store.layouts.push(layout("last-good"));
        widget.apply_result(LayoutsWidget::execute_request(LayoutRequest {
            generation: 2,
            cfg: config.clone(),
            path: path.clone(),
            kind: LayoutRequestKind::Refresh,
        }));
        assert!(widget.error.is_some());
        assert!(layouts_storage::get_layout(&widget.cache.data.store, "last-good").is_some());

        crate::common::persistence::save_json_atomic(
            &path,
            &LayoutStore {
                layouts: vec![layout("recovered")],
                ..LayoutStore::default()
            },
        )
        .unwrap();
        widget.apply_result(LayoutsWidget::execute_request(LayoutRequest {
            generation: 3,
            cfg: config,
            path,
            kind: LayoutRequestKind::Refresh,
        }));
        assert!(widget.error.is_none());
        assert!(layouts_storage::get_layout(&widget.cache.data.store, "recovered").is_some());
    }

    #[test]
    fn newer_queued_edit_suppresses_older_fifo_status_and_snapshot() {
        let mut widget = LayoutsWidget::default();
        widget.latest_mutation_generation = 2;
        widget.apply_result(LayoutResult {
            generation: 1,
            class: LayoutOperationClass::Mutation,
            data: Some(LayoutsWidget::data_from_store(
                &LayoutsConfig::default(),
                LayoutStore {
                    layouts: vec![layout("older")],
                    ..LayoutStore::default()
                },
                true,
            )),
            selected: Some(layout("older")),
            imported: None,
            message: Some("older saved".into()),
            error: None,
        });
        assert!(widget.cache.data.store.layouts.is_empty());
        assert!(widget.status.is_none());

        widget.apply_result(LayoutResult {
            generation: 2,
            class: LayoutOperationClass::Mutation,
            data: None,
            selected: None,
            imported: None,
            message: None,
            error: Some("newer failed".into()),
        });
        assert_eq!(widget.error.as_deref(), Some("newer failed"));
        assert!(widget.status.is_none());

        widget.latest_mutation_generation = 3;
        widget.apply_result(LayoutResult {
            generation: 3,
            class: LayoutOperationClass::Mutation,
            data: None,
            selected: None,
            imported: None,
            message: Some("newest saved".into()),
            error: None,
        });
        assert!(widget.error.is_none());
        assert_eq!(
            widget.status.as_ref().map(|status| status.text.as_str()),
            Some("newest saved")
        );
    }

    #[test]
    fn two_fifo_edits_merge_at_execution_and_only_latest_result_is_visible() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layouts.json");
        layouts_storage::save_layouts(&path, &LayoutStore::default()).unwrap();
        let cfg = LayoutsConfig {
            show_health_indicator: false,
            ..LayoutsConfig::default()
        };
        let first = LayoutsWidget::execute_request(LayoutRequest {
            generation: 1,
            cfg: cfg.clone(),
            path: path.clone(),
            kind: LayoutRequestKind::Save(layout("first")),
        });
        let second = LayoutsWidget::execute_request(LayoutRequest {
            generation: 2,
            cfg,
            path: path.clone(),
            kind: LayoutRequestKind::Save(layout("second")),
        });
        let disk = layouts_storage::load_layouts(&path).unwrap();
        assert_eq!(
            disk.layouts
                .iter()
                .map(|layout| layout.name.as_str())
                .collect::<Vec<_>>(),
            vec!["first", "second"]
        );

        let mut widget = LayoutsWidget::default();
        widget.latest_mutation_generation = 2;
        widget.apply_result(first);
        assert!(widget.status.is_none());
        widget.apply_result(second);
        assert_eq!(widget.error, None);
        assert_eq!(
            widget.status.as_ref().map(|status| status.text.as_str()),
            Some("Layout updated.")
        );
        assert_eq!(
            widget
                .cache
                .data
                .store
                .layouts
                .iter()
                .map(|layout| layout.name.as_str())
                .collect::<Vec<_>>(),
            vec!["first", "second"]
        );
    }

    #[test]
    fn auxiliary_fifo_results_are_not_suppressed_by_newer_mutations() {
        let mut widget = LayoutsWidget::default();
        widget.latest_mutation_generation = 3;
        widget.apply_result(LayoutResult {
            generation: 1,
            class: LayoutOperationClass::Export,
            data: None,
            selected: None,
            imported: None,
            message: None,
            error: Some("export failed".into()),
        });
        assert_eq!(widget.error.as_deref(), Some("export failed"));

        widget.apply_result(LayoutResult {
            generation: 2,
            class: LayoutOperationClass::ImportRead,
            data: None,
            selected: None,
            imported: Some(PendingImport {
                layout: layout("imported"),
                source: PathBuf::from("import.json"),
            }),
            message: Some("Layout loaded. Choose how to import.".into()),
            error: None,
        });
        assert_eq!(
            widget
                .pending_import
                .as_ref()
                .map(|pending| pending.layout.name.as_str()),
            Some("imported")
        );
        assert_eq!(
            widget.status.as_ref().map(|status| status.text.as_str()),
            Some("Layout loaded. Choose how to import.")
        );
    }

    #[test]
    fn cancelled_export_is_not_queued() {
        let mut widget = LayoutsWidget::default();
        assert!(
            !widget
                .enqueue_export_choice(layout("cancelled"), None)
                .unwrap()
        );
        assert!(widget.pending_requests.is_empty());
        assert_eq!(widget.next_generation, 0);
    }
}

#[cfg(windows)]
fn match_score(saved: &LayoutMatch, candidate: &LayoutMatch) -> Option<u8> {
    if saved.app_id.is_none()
        && saved.process.is_none()
        && saved.class.is_none()
        && saved.title.is_none()
    {
        return None;
    }
    if let (Some(saved), Some(candidate)) = (&saved.app_id, &candidate.app_id)
        && saved.eq_ignore_ascii_case(candidate)
    {
        return Some(4);
    }
    if let (Some(saved), Some(candidate)) = (&saved.process, &candidate.process)
        && saved.eq_ignore_ascii_case(candidate)
    {
        return Some(3);
    }
    if let (Some(saved), Some(candidate)) = (&saved.class, &candidate.class)
        && saved.eq_ignore_ascii_case(candidate)
    {
        return Some(2);
    }
    if let (Some(saved), Some(candidate)) = (&saved.title, &candidate.title)
        && matches_title_regex(saved, candidate)
    {
        return Some(1);
    }
    None
}

#[cfg(windows)]
fn layout_health(layout: &Layout, candidates: &[LayoutMatch]) -> Option<LayoutHealth> {
    let available: Vec<LayoutMatch> = candidates
        .iter()
        .filter(|candidate| {
            !layout
                .ignore
                .iter()
                .any(|rule| is_rule_match(rule, candidate))
        })
        .cloned()
        .collect();
    let mut used = vec![false; available.len()];
    let mut matched = 0;

    for saved in &layout.windows {
        let mut best_idx = None;
        let mut best_score = 0u8;
        for (idx, candidate) in available.iter().enumerate() {
            if used[idx] {
                continue;
            }
            if let Some(score) = match_score(&saved.matcher, candidate)
                && score > best_score
            {
                best_score = score;
                best_idx = Some(idx);
            }
        }
        if let Some(idx) = best_idx {
            used[idx] = true;
            matched += 1;
        }
    }

    Some(LayoutHealth {
        matched,
        expected: layout.windows.len(),
    })
}

#[cfg(not(windows))]
fn layout_health(_layout: &Layout, _candidates: &[LayoutMatch]) -> Option<LayoutHealth> {
    None
}

/// Stock health matching for an already collected window inventory.
pub fn layout_health_counts(layout: &Layout, candidates: &[LayoutMatch]) -> Option<(usize, usize)> {
    layout_health(layout, candidates).map(|health| (health.matched, health.expected))
}
