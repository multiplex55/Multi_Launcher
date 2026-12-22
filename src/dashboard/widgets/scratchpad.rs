use super::{
    BackgroundLoader, RefreshMode, Widget, WidgetAction, WidgetSettingsContext,
    WidgetSettingsUiResult, default_refresh_throttle_secs, edit_typed_settings,
    jump_response_clicked, refresh_schedule, refresh_settings_ui, register_jump_response,
    run_refresh_schedule,
};
use crate::common::persistence::{LoadState, load_json, save_json_atomic};
use crate::dashboard::dashboard::{DashboardContext, WidgetActivation};
use chrono::NaiveDateTime;
use eframe::egui;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static SCRATCHPAD_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

fn default_refresh_interval() -> f32 {
    30.0
}

fn default_debounce_secs() -> f32 {
    0.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScratchpadConfig {
    #[serde(default = "default_refresh_interval")]
    pub refresh_interval_secs: f32,
    #[serde(default)]
    pub refresh_mode: RefreshMode,
    #[serde(default = "default_refresh_throttle_secs")]
    pub refresh_throttle_secs: f32,
    #[serde(default)]
    pub manual_refresh_only: bool,
    #[serde(default = "default_debounce_secs")]
    pub debounce_secs: f32,
    #[serde(default)]
    pub storage_path: Option<String>,
}

impl Default for ScratchpadConfig {
    fn default() -> Self {
        Self {
            refresh_interval_secs: default_refresh_interval(),
            refresh_mode: RefreshMode::Auto,
            refresh_throttle_secs: default_refresh_throttle_secs(),
            manual_refresh_only: false,
            debounce_secs: default_debounce_secs(),
            storage_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
struct ScratchpadStorage {
    content: String,
}

/// Exact disk state observed by a scratchpad editor. Empty files retain their
/// bytes so an external rewrite cannot be mistaken for the original baseline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScratchpadBaseline {
    Missing,
    Empty(Vec<u8>),
    Loaded(Vec<u8>),
}

fn read_checked_storage(path: &Path) -> Result<(String, ScratchpadBaseline), String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((String::new(), ScratchpadBaseline::Missing)),
        Err(error) => return Err(format!("Could not read {}: {error}", path.display())),
    };
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok((String::new(), ScratchpadBaseline::Empty(bytes)));
    }
    let storage: ScratchpadStorage = serde_json::from_slice(&bytes)
        .map_err(|error| format!("Could not parse {}: {error}", path.display()))?;
    Ok((storage.content, ScratchpadBaseline::Loaded(bytes)))
}

pub fn load_scratchpad_checked(path: &Path) -> Result<(String, ScratchpadBaseline), String> {
    let _transaction = SCRATCHPAD_TRANSACTION.lock().unwrap_or_else(|error| error.into_inner());
    read_checked_storage(path)
}

/// Serialize the final comparison and atomic replacement with stock writes.
pub fn save_scratchpad_checked(path: &Path, expected: &ScratchpadBaseline, content: &str) -> Result<ScratchpadBaseline, String> {
    save_scratchpad_checked_if(path, expected, content, || true)
}

pub fn save_scratchpad_checked_if(path: &Path, expected: &ScratchpadBaseline, content: &str, current: impl Fn() -> bool) -> Result<ScratchpadBaseline, String> {
    use std::io::Write;
    let _transaction = SCRATCHPAD_TRANSACTION.lock().unwrap_or_else(|error| error.into_inner());
    if !current() { return Err("Scratchpad save was superseded.".into()); }
    let (_, disk) = read_checked_storage(path)?;
    if &disk != expected {
        return Err("The scratchpad file changed. Reload or discard the draft before saving.".into());
    }
    let storage = ScratchpadStorage { content: content.to_owned() };
    let bytes = serde_json::to_vec_pretty(&storage).map_err(|error| error.to_string())?;
    let final_check = || current() && read_checked_storage(path).is_ok_and(|(_, disk)| &disk == expected);
    if matches!(expected, ScratchpadBaseline::Missing) {
        let parent = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        let mut staged = tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
        staged.write_all(&bytes).and_then(|_| staged.flush()).and_then(|_| staged.as_file().sync_all())
            .map_err(|error| error.to_string())?;
        if !final_check() { return Err("Scratchpad save was superseded or the file changed.".into()); }
        staged.persist_noclobber(path).map_err(|error| error.error.to_string())?;
    } else {
        crate::common::atomic_file::save_atomic_if(path, &bytes, final_check).map_err(|error| error.to_string())?;
    }
    Ok(ScratchpadBaseline::Loaded(bytes))
}

#[derive(Debug, Clone)]
enum ScratchpadRequest {
    Load {
        path: PathBuf,
        generation: u64,
    },
    Save {
        path: PathBuf,
        generation: u64,
        content: String,
    },
}

enum ScratchpadResult {
    Loaded {
        path: PathBuf,
        generation: u64,
        content: String,
        error: Option<String>,
    },
    Saved {
        path: PathBuf,
        generation: u64,
        content: String,
        error: Option<String>,
    },
}

pub struct ScratchpadWidget {
    cfg: ScratchpadConfig,
    content: String,
    dirty: bool,
    last_edit: Option<Instant>,
    refresh_pending: bool,
    last_refresh: Instant,
    error: Option<String>,
    storage_generation: u64,
    loader: BackgroundLoader<ScratchpadRequest, ScratchpadResult>,
}

impl ScratchpadWidget {
    pub fn new(cfg: ScratchpadConfig) -> Self {
        Self::with_loader(
            cfg,
            BackgroundLoader::new(|request| match request {
                ScratchpadRequest::Load { path, generation } => {
                    let (content, error) = load_storage(&path);
                    ScratchpadResult::Loaded {
                        path,
                        generation,
                        content,
                        error,
                    }
                }
                ScratchpadRequest::Save {
                    path,
                    generation,
                    content,
                } => {
                    let error = save_storage(&path, &content).err();
                    ScratchpadResult::Saved {
                        path,
                        generation,
                        content,
                        error,
                    }
                }
            }),
        )
    }

    fn with_loader(
        cfg: ScratchpadConfig,
        loader: BackgroundLoader<ScratchpadRequest, ScratchpadResult>,
    ) -> Self {
        let interval = Duration::from_secs_f32(cfg.refresh_interval_secs.max(1.0));
        Self {
            cfg,
            content: String::new(),
            dirty: false,
            last_edit: None,
            refresh_pending: true,
            last_refresh: Instant::now() - interval,
            error: None,
            storage_generation: 0,
            loader,
        }
    }

    fn apply_result(&mut self, result: ScratchpadResult) {
        let current_path = storage_path_for(&self.cfg);
        match result {
            ScratchpadResult::Loaded {
                path,
                generation,
                content,
                error,
            } => {
                if path != current_path || generation != self.storage_generation {
                    self.refresh_pending = true;
                    return;
                }
                if !self.dirty && error.is_none() {
                    self.content = content;
                    self.last_edit = None;
                }
                self.error = error;
            }
            ScratchpadResult::Saved {
                path,
                generation,
                content,
                error,
            } => {
                if path != current_path || generation != self.storage_generation {
                    if self.dirty && self.last_edit.is_none() {
                        self.last_edit = Some(Instant::now());
                    }
                    return;
                }
                if error.is_none() && self.content == content {
                    self.dirty = false;
                } else if error.is_some() && self.dirty && self.last_edit.is_none() {
                    self.last_edit = Some(Instant::now());
                }
                self.error = error;
            }
        }
    }

    pub fn settings_ui(
        ui: &mut egui::Ui,
        value: &mut serde_json::Value,
        ctx: &WidgetSettingsContext<'_>,
    ) -> WidgetSettingsUiResult {
        edit_typed_settings(ui, value, ctx, |ui, cfg: &mut ScratchpadConfig, _ctx| {
            let mut changed = false;
            changed |= refresh_settings_ui(
                ui,
                ctx,
                "scratchpad",
                &mut cfg.refresh_interval_secs,
                &mut cfg.refresh_mode,
                &mut cfg.refresh_throttle_secs,
                Some(&mut cfg.manual_refresh_only),
                "Scratchpad reloads from disk. Use Refresh to reload immediately.",
            );
            ui.horizontal(|ui| {
                ui.label("Save debounce (secs)");
                let response = ui.add(
                    egui::DragValue::new(&mut cfg.debounce_secs)
                        .range(0.1..=5.0)
                        .speed(0.1),
                );
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "scratchpad/debounce",
                    "Save debounce",
                    crate::gui::jump_mode::TargetKind::Slider,
                );
                changed |= response.changed();
            });
            ui.horizontal(|ui| {
                ui.label("Storage file");
                let mut path = cfg.storage_path.clone().unwrap_or_default();
                let response = ui.text_edit_singleline(&mut path);
                ctx.register_jump_mode_target(
                    ui,
                    &response,
                    "scratchpad/storage-path",
                    "Scratchpad storage file",
                    crate::gui::jump_mode::TargetKind::TextEntry,
                );
                if response.changed() {
                    cfg.storage_path = if path.trim().is_empty() {
                        None
                    } else {
                        Some(path)
                    };
                    changed = true;
                }
            });
            changed
        })
    }

    fn refresh_interval(&self) -> Duration {
        Duration::from_secs_f32(self.cfg.refresh_interval_secs.max(1.0))
    }

    fn text_edit_id(&self, ui: &egui::Ui) -> egui::Id {
        ui.id().with("scratchpad_text")
    }

    fn reload_from_storage(&mut self, repaint: &egui::Context) -> bool {
        let path = storage_path_for(&self.cfg);
        self.loader.request(
            ScratchpadRequest::Load {
                path,
                generation: self.storage_generation,
            },
            repaint,
        )
    }

    fn schedule_save(&mut self) {
        self.dirty = true;
        self.last_edit = Some(Instant::now());
    }

    fn save_if_ready(&mut self, repaint: &egui::Context) {
        if !self.dirty {
            return;
        }
        let Some(last_edit) = self.last_edit else {
            return;
        };
        let debounce = Duration::from_secs_f32(self.cfg.debounce_secs.max(0.1));
        if last_edit.elapsed() < debounce {
            return;
        }
        let path = storage_path_for(&self.cfg);
        if self.loader.request(
            ScratchpadRequest::Save {
                path,
                generation: self.storage_generation,
                content: self.content.clone(),
            },
            repaint,
        ) {
            self.last_edit = None;
        }
    }

    fn insert_timestamp(&mut self, ui: &egui::Ui) {
        let timestamp = format_timestamp(chrono::Local::now().naive_local());
        let id = self.text_edit_id(ui);
        let ctx = ui.ctx();
        let mut state = egui::widgets::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
        let cursor_index = state
            .cursor
            .char_range()
            .map(|range| range.primary.index)
            .unwrap_or_else(|| egui::text::CharIndex(self.content.chars().count()));
        let new_cursor = insert_at_char_index(&mut self.content, &timestamp, cursor_index.0);
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::one(
                egui::text::CCursor::new(new_cursor),
            )));
        state.store(ctx, id);
        self.schedule_save();
    }
}

impl Default for ScratchpadWidget {
    fn default() -> Self {
        Self::new(ScratchpadConfig::default())
    }
}

impl Widget for ScratchpadWidget {
    fn render(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &DashboardContext<'_>,
        _activation: WidgetActivation,
    ) -> Option<WidgetAction> {
        if let Some(result) = self.loader.poll() {
            self.apply_result(result);
        }
        let schedule = refresh_schedule(
            self.refresh_interval(),
            self.cfg.refresh_mode,
            self.cfg.manual_refresh_only,
            self.cfg.refresh_throttle_secs,
        );
        if run_refresh_schedule(
            ctx,
            schedule,
            &mut self.refresh_pending,
            &mut self.last_refresh,
        ) {
            if !self.dirty {
                if self.reload_from_storage(ui.ctx()) {
                    self.last_refresh = Instant::now();
                } else {
                    self.refresh_pending = true;
                }
            } else {
                self.refresh_pending = true;
            }
        }

        ui.horizontal(|ui| {
            let copy_response = ui.button("Copy");
            if jump_response_clicked(
                ui,
                ctx,
                &copy_response,
                || "scratchpad:copy".into(),
                || "Copy".into(),
                0,
            ) {
                ui.ctx().output_mut(|output| {
                    output
                        .commands
                        .push(egui::OutputCommand::CopyText(self.content.clone()));
                });
            }
            let append_response = ui.button("Append timestamp");
            if jump_response_clicked(
                ui,
                ctx,
                &append_response,
                || "scratchpad:append-timestamp".into(),
                || "Append timestamp".into(),
                1,
            ) {
                self.insert_timestamp(ui);
            }
        });

        if let Some(error) = &self.error {
            ui.colored_label(egui::Color32::YELLOW, error);
        }

        let text_id = self.text_edit_id(ui);
        let mut discarded_content = None;
        let content = if ctx.jump_mode_activation_allowed {
            &mut self.content
        } else {
            discarded_content.insert(self.content.clone())
        };
        let resp = ui.add(
            egui::TextEdit::multiline(content)
                .id_salt(text_id)
                .desired_rows(8)
                .desired_width(f32::INFINITY),
        );
        register_jump_response(
            ui,
            ctx,
            &resp,
            || "scratchpad:text".to_owned(),
            || "Scratchpad text".to_owned(),
            crate::gui::jump_mode::TargetKind::TextEntry,
            2,
        );
        if resp.changed() && ctx.jump_mode_activation_allowed {
            self.schedule_save();
        }

        self.save_if_ready(ui.ctx());

        None
    }

    fn on_config_updated(&mut self, settings: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<ScratchpadConfig>(settings.clone()) {
            if storage_path_for(&cfg) != storage_path_for(&self.cfg) {
                self.storage_generation = self.storage_generation.wrapping_add(1);
            }
            self.cfg = cfg;
            self.refresh_pending = true;
        }
    }

    fn header_ui(&mut self, ui: &mut egui::Ui, ctx: &DashboardContext<'_>) -> Option<WidgetAction> {
        let schedule = refresh_schedule(
            self.refresh_interval(),
            self.cfg.refresh_mode,
            self.cfg.manual_refresh_only,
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
                "Reloads from disk every {:.0}s.",
                self.cfg.refresh_interval_secs
            ),
        };
        let response = ui.small_button("Refresh").on_hover_text(tooltip);
        if jump_response_clicked(
            ui,
            ctx,
            &response,
            || "refresh".into(),
            || "Refresh".into(),
            0,
        ) {
            self.refresh_pending = true;
        }
        None
    }
}

pub fn scratchpad_storage_path(cfg: &ScratchpadConfig) -> PathBuf {
    cfg.storage_path
        .as_ref()
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("scratchpad.json"))
}

fn storage_path_for(cfg: &ScratchpadConfig) -> PathBuf { scratchpad_storage_path(cfg) }

fn load_storage(path: &Path) -> (String, Option<String>) {
    let _transaction = SCRATCHPAD_TRANSACTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match load_json::<ScratchpadStorage>(path) {
        Ok(LoadState::Missing | LoadState::Empty) => (String::new(), None),
        Ok(LoadState::Loaded(storage)) => (storage.content, None),
        Err(error) => (String::new(), Some(error.to_string())),
    }
}

fn save_storage(path: &Path, content: &str) -> Result<(), String> {
    let _transaction = SCRATCHPAD_TRANSACTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = load_json::<ScratchpadStorage>(path).map_err(|error| error.to_string())?;
    let payload = ScratchpadStorage {
        content: content.to_string(),
    };
    save_json_atomic(path, &payload).map_err(|error| error.to_string())
}

pub fn format_scratchpad_timestamp(value: NaiveDateTime) -> String {
    value.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn format_timestamp(value: NaiveDateTime) -> String { format_scratchpad_timestamp(value) }

pub fn insert_scratchpad_at_char_index(text: &mut String, insert: &str, char_index: usize) -> usize {
    let total_chars = text.chars().count();
    let clamped_index = char_index.min(total_chars);
    let byte_index = text
        .char_indices()
        .nth(clamped_index)
        .map(|(idx, _)| idx)
        .unwrap_or_else(|| text.len());
    text.insert_str(byte_index, insert);
    clamped_index + insert.chars().count()
}

fn insert_at_char_index(text: &mut String, insert: &str, char_index: usize) -> usize {
    insert_scratchpad_at_char_index(text, insert, char_index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::ActionIdLookup;
    use crate::dashboard::data_cache::DashboardDataCache;
    use crate::gui::jump_mode::ui::JumpModeUi;
    use crate::gui::jump_mode::{SurfaceId, TargetGeneration};
    use chrono::NaiveDate;
    use once_cell::sync::Lazy;
    use std::collections::HashMap;
    use std::sync::mpsc::channel;

    #[::core::prelude::v1::test]
    fn checked_storage_preserves_exact_baselines_and_rejects_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scratchpad.json");
        let (_, missing) = load_scratchpad_checked(&path).unwrap();
        assert_eq!(missing, ScratchpadBaseline::Missing);
        std::fs::write(&path, b" \n").unwrap();
        let (_, empty) = load_scratchpad_checked(&path).unwrap();
        assert!(save_scratchpad_checked(&path, &missing, "lost").is_err());
        std::fs::write(&path, b"\t").unwrap();
        assert!(save_scratchpad_checked(&path, &empty, "lost").is_err());
        let (_, empty) = load_scratchpad_checked(&path).unwrap();
        let saved = save_scratchpad_checked(&path, &empty, "first Ω").unwrap();
        assert_eq!(load_scratchpad_checked(&path).unwrap(), ("first Ω".into(), saved.clone()));
        save_scratchpad_checked(&path, &saved, "second").unwrap();
        assert!(save_scratchpad_checked(&path, &saved, "stale").is_err());
        std::fs::write(&path, b"{broken").unwrap();
        assert!(load_scratchpad_checked(&path).is_err());
        assert!(save_scratchpad_checked(&path, &saved, "overwrite").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{broken");
    }

    #[::core::prelude::v1::test]
    fn checked_storage_revocation_and_aliases_preserve_other_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scratchpad.json");
        let alias = dir.path().join(".").join("scratchpad.json");
        let (_, baseline) = load_scratchpad_checked(&path).unwrap();
        assert!(save_scratchpad_checked_if(&path, &baseline, "revoked", || false).is_err());
        assert!(!path.exists());
        save_scratchpad_checked(&alias, &baseline, "other slot").unwrap();
        assert!(save_scratchpad_checked(&path, &baseline, "stale slot").is_err());
        assert_eq!(load_scratchpad_checked(&path).unwrap().0, "other slot");
    }

    #[::core::prelude::v1::test]
    fn final_check_rejects_external_creation_rewrite_and_revocation() {
        use std::cell::Cell;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scratchpad.json");
        let (_, missing) = load_scratchpad_checked(&path).unwrap();
        let checks = Cell::new(0);
        assert!(save_scratchpad_checked_if(&path, &missing, "ours", || {
            checks.set(checks.get() + 1);
            if checks.get() == 2 { std::fs::write(&path, br#"{"content":"external"}"#).unwrap(); }
            true
        }).is_err());
        let (external, baseline) = load_scratchpad_checked(&path).unwrap();
        assert_eq!(external, "external");
        let checks = Cell::new(0);
        assert!(save_scratchpad_checked_if(&path, &baseline, "ours", || {
            checks.set(checks.get() + 1);
            if checks.get() == 2 { std::fs::write(&path, br#"{"content":"newer"}"#).unwrap(); }
            true
        }).is_err());
        let (newer, baseline) = load_scratchpad_checked(&path).unwrap();
        assert_eq!(newer, "newer");
        let checks = Cell::new(0);
        assert!(save_scratchpad_checked_if(&path, &baseline, "ours", || {
            checks.set(checks.get() + 1);
            checks.get() == 1
        }).is_err());
        assert_eq!(load_scratchpad_checked(&path).unwrap().0, "newer");
    }

    fn dashboard_input(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 500.0),
            )),
            focused: true,
            events,
            ..Default::default()
        }
    }

    fn dashboard_scope(jump: &JumpModeUi) -> crate::gui::JumpModeScope {
        jump.scope(
            SurfaceId::Dashboard,
            TargetGeneration(7),
            "dashboard-test",
            egui::ViewportId::ROOT,
            true,
        )
        .expect("enabled Jump Mode creates a dashboard scope")
        .child_namespace("slot-id:scratchpad")
        .child_namespace("body")
    }

    fn dashboard_context<'a>(
        plugins: &'a crate::plugin::PluginManager,
        data_cache: &'a DashboardDataCache,
        jump_mode_scope: Option<crate::gui::JumpModeScope>,
        jump_mode_activation_allowed: bool,
    ) -> DashboardContext<'a> {
        static EMPTY_USAGE: Lazy<HashMap<String, u32>> = Lazy::new(HashMap::new);
        static EMPTY_LOOKUP: Lazy<ActionIdLookup> = Lazy::new(ActionIdLookup::default);
        DashboardContext {
            actions: &[],
            actions_by_id: &EMPTY_LOOKUP,
            usage: &EMPTY_USAGE,
            plugins,
            enabled_plugins: None,
            default_location: None,
            data_cache,
            actions_version: 0,
            fav_version: 0,
            notes_version: 0,
            todo_version: 0,
            calendar_version: 0,
            clipboard_version: 0,
            snippets_version: 0,
            dashboard_visible: true,
            dashboard_focused: true,
            reduce_dashboard_work_when_unfocused: false,
            diagnostics: None,
            show_diagnostics_widget: false,
            jump_mode_scope,
            jump_mode_activation_allowed,
        }
    }

    fn render_with_input(
        widget: &mut ScratchpadWidget,
        ctx: &DashboardContext<'_>,
        egui_ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) {
        egui_ctx
            .run_ui(dashboard_input(events), |ui| {
                ui.push_id("slot-id:scratchpad", |ui| {
                    ui.push_id("body", |ui| {
                        widget.render(ui, ctx, WidgetActivation::Click);
                    });
                });
            })
            .drop_without_applying_deltas();
    }

    #[test]
    fn format_timestamp_uses_expected_pattern() {
        let date = NaiveDate::from_ymd_opt(2024, 1, 2)
            .unwrap()
            .and_hms_opt(3, 4, 5)
            .unwrap();
        assert_eq!(format_timestamp(date), "2024-01-02 03:04:05");
    }

    #[test]
    fn insert_at_char_index_inserts_at_cursor() {
        let mut text = String::from("hi 🌟");
        let new_cursor = insert_at_char_index(&mut text, "there ", 3);
        assert_eq!(text, "hi there 🌟");
        assert_eq!(new_cursor, 3 + "there ".chars().count());
    }

    #[test]
    fn save_and_load_storage_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scratchpad.json");
        save_storage(&path, "hello world").unwrap();
        let (content, error) = load_storage(&path);
        assert!(error.is_none());
        assert_eq!(content, "hello world");
    }

    #[test]
    fn missing_and_empty_initialize_but_malformed_storage_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nested/scratchpad.json");
        save_storage(&missing, "first").unwrap();
        assert_eq!(load_storage(&missing), ("first".into(), None));

        let empty = dir.path().join("empty.json");
        std::fs::write(&empty, b"").unwrap();
        save_storage(&empty, "from empty").unwrap();
        assert_eq!(load_storage(&empty), ("from empty".into(), None));

        let malformed = dir.path().join("malformed.json");
        let original = b"{private scratchpad bytes";
        std::fs::write(&malformed, original).unwrap();
        assert!(save_storage(&malformed, "replacement").is_err());
        assert_eq!(std::fs::read(&malformed).unwrap(), original);
    }

    #[test]
    fn jump_mode_dashboard_simple_controls_scratchpad_focus_and_discarded_input() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("scratchpad.json");
        let initial_content = "秘密の本文\nline two".to_owned();
        let original_bytes = serde_json::to_vec(&ScratchpadStorage {
            content: initial_content.clone(),
        })
        .unwrap();
        std::fs::write(&path, &original_bytes).unwrap();
        let mut widget = ScratchpadWidget::new(ScratchpadConfig {
            refresh_mode: RefreshMode::Manual,
            manual_refresh_only: true,
            storage_path: Some(path.display().to_string()),
            ..ScratchpadConfig::default()
        });
        widget.content = initial_content.clone();

        let plugins = crate::plugin::PluginManager::new_inert_for_test();
        let data_cache = DashboardDataCache::new();
        let egui_ctx = egui::Context::default();
        let mut jump = JumpModeUi::new(true);

        jump.begin_frame();
        jump.begin_ui_pass();
        let scope = dashboard_scope(&jump);
        let context = dashboard_context(&plugins, &data_cache, Some(scope.clone()), true);
        render_with_input(&mut widget, &context, &egui_ctx, Vec::new());
        jump.finish_ui_pass();
        let registry = jump.pass_registry().unwrap();
        assert_eq!(registry.len(), 3);
        assert!(
            registry
                .metadata()
                .any(|metadata| metadata.label() == "Copy")
        );
        assert!(
            registry
                .metadata()
                .any(|metadata| metadata.label() == "Append timestamp")
        );
        let target = scope.target_id("scratchpad:text");
        let registered = registry.get(&target).unwrap();
        assert_eq!(registered.metadata().label(), "Scratchpad text");
        assert_eq!(
            registered.metadata().kind(),
            crate::gui::jump_mode::TargetKind::TextEntry
        );
        let semantic = format!("{:?}", target.semantic());
        assert!(!semantic.contains("秘密の本文"));
        assert!(!semantic.contains("line two"));
        jump.complete_frame(&egui_ctx, true, true);

        jump.begin_frame();
        assert!(jump.queue_focus_intent(
            target.clone(),
            egui::ViewportId::ROOT,
            jump.navigation_epoch(),
        ));
        jump.begin_ui_pass();
        let scope = dashboard_scope(&jump);
        let context = dashboard_context(&plugins, &data_cache, Some(scope), true);
        render_with_input(&mut widget, &context, &egui_ctx, Vec::new());
        jump.finish_ui_pass();
        let focused_id = jump
            .pass_registry()
            .unwrap()
            .get(&target)
            .unwrap()
            .response_id();
        assert_eq!(egui_ctx.memory(|memory| memory.focused()), Some(focused_id));
        assert_eq!(widget.content, initial_content);
        jump.complete_frame(&egui_ctx, true, true);

        jump.begin_frame();
        jump.begin_ui_pass();
        let scope = dashboard_scope(&jump);
        let context = dashboard_context(&plugins, &data_cache, Some(scope), false);
        render_with_input(
            &mut widget,
            &context,
            &egui_ctx,
            vec![egui::Event::Text("discard Ω\n".into())],
        );
        jump.finish_ui_pass();
        jump.complete_frame(&egui_ctx, true, true);
        assert_eq!(widget.content, initial_content);
        assert!(!widget.dirty);
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);

        jump.begin_frame();
        jump.begin_ui_pass();
        let scope = dashboard_scope(&jump);
        let context = dashboard_context(&plugins, &data_cache, Some(scope), true);
        render_with_input(
            &mut widget,
            &context,
            &egui_ctx,
            vec![egui::Event::Text("typed Ω\n".into())],
        );
        jump.finish_ui_pass();
        jump.complete_frame(&egui_ctx, true, true);
        assert_eq!(widget.content, format!("{initial_content}typed Ω\n"));
        assert!(widget.dirty);
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
    }

    #[test]
    fn stale_load_from_previous_path_cannot_overwrite_current_edit() {
        let (request_tx, request_rx) = channel();
        let (release_tx, release_rx) = channel();
        let loader = BackgroundLoader::new(move |request: ScratchpadRequest| {
            request_tx.send(request.clone()).unwrap();
            release_rx.recv().unwrap();
            match request {
                ScratchpadRequest::Load { path, generation } => ScratchpadResult::Loaded {
                    path,
                    generation,
                    content: "old file contents".into(),
                    error: None,
                },
                ScratchpadRequest::Save {
                    path,
                    generation,
                    content,
                } => ScratchpadResult::Saved {
                    path,
                    generation,
                    content,
                    error: None,
                },
            }
        });
        let mut widget = ScratchpadWidget::with_loader(
            ScratchpadConfig {
                storage_path: Some("old.json".into()),
                ..ScratchpadConfig::default()
            },
            loader,
        );
        let repaint = egui::Context::default();

        assert!(widget.reload_from_storage(&repaint));
        assert!(matches!(
            request_rx.recv().unwrap(),
            ScratchpadRequest::Load { path, generation: 0 } if path == Path::new("old.json")
        ));
        widget.on_config_updated(
            &serde_json::to_value(ScratchpadConfig {
                storage_path: Some("new.json".into()),
                ..ScratchpadConfig::default()
            })
            .unwrap(),
        );
        widget.content = "unsaved edit".into();
        widget.dirty = true;
        widget.refresh_pending = false;
        release_tx.send(()).unwrap();

        let result = loop {
            if let Some(result) = widget.loader.poll() {
                break result;
            }
            std::thread::yield_now();
        };
        widget.apply_result(result);

        assert_eq!(widget.content, "unsaved edit");
        assert!(widget.dirty);
        assert!(widget.refresh_pending);
        assert_eq!(storage_path_for(&widget.cfg), PathBuf::from("new.json"));
    }
}
