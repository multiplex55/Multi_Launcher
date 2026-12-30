//! Failure-safe settings edits coordinated with the main-owned hotkey route.

use crate::gui::LauncherApp;
use crate::hotkey::reconfiguration::{
    AppliedHotkeyReconfiguration, HotkeyApplySubmissionError, HotkeyReconfigurationError,
};
use crate::settings::{
    LauncherClosePreferences, Settings, SettingsBooleanPreference, SettingsBooleanSaveToken,
};
use crate::settings::utility_dialog_sizes::{
    UtilitySizeAcknowledgement, UtilitySizeMutation, UtilitySizePreference, UtilitySizeRevision,
    UtilityToolKey, persist_mutation,
};
use crate::settings::utility_presentations::{RememberedPresentation, persist_presentation};
use eframe::egui;
use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const PREPARATION_TIMEOUT: Duration = Duration::from_secs(30);
const TERMINAL_TIMEOUT: Duration = Duration::from_secs(30);
const CANCELLATION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsSaveSource {
    General,
    PluginSelection,
    CalculationPadRecovery,
    CalculationPadDisplay,
    ProgrammerInspector,
}

macro_rules! rollback_field {
    ($latest:ident, $before:ident, $written:ident, $field:ident, $conflicts:ident) => {
        rollback_setting_field(
            &mut $latest.$field,
            &$before.$field,
            &$written.$field,
            stringify!($field),
            &mut $conflicts,
        );
    };
}

fn rollback_setting_field<T: serde::Serialize + Clone>(
    latest: &mut T,
    before: &T,
    written: &T,
    field: &str,
    conflicts: &mut Vec<String>,
) {
    let before_json = serde_json::to_value(before).expect("settings fields are serializable");
    let written_json = serde_json::to_value(written).expect("settings fields are serializable");
    if before_json == written_json {
        return;
    }
    let latest_json = serde_json::to_value(&*latest).expect("settings fields are serializable");
    if latest_json == written_json {
        *latest = before.clone();
    } else {
        conflicts.push(field.to_owned());
    }
}

macro_rules! define_general_settings_fields {
    ($($field:ident),+ $(,)?) => {
        const GENERAL_SETTINGS_FIELDS: &[&str] = &[$(stringify!($field)),+];

        fn copy_general_fields(target: &mut Settings, desired: &Settings) {
            $(target.$field = desired.$field.clone();)+
        }

        fn rollback_general_fields(
            latest: &mut Settings,
            before: &Settings,
            written: &Settings,
            conflicts: &mut Vec<String>,
        ) {
            let mut field_conflicts = Vec::new();
            $(rollback_field!(latest, before, written, $field, field_conflicts);)+
            conflicts.extend(field_conflicts);
        }
    };
}

define_general_settings_fields!(
    hotkey,
    quit_hotkey,
    help_hotkey,
    recording_stop_hotkey,
    paste_sequence,
    debug_logging,
    enable_toasts,
    show_inline_errors,
    show_error_toasts,
    toast_duration,
    offscreen_pos,
    window_size,
    note_panel_default_size,
    note_save_on_close,
    note_confirm_discard_unsaved_changes,
    note_always_overwrite,
    calculation_pad_remember_source,
    programmer_inspector,
    note_images_as_links,
    note_show_details,
    note_more_limit,
    query_scale,
    list_scale,
    history_limit,
    clipboard_limit,
    fuzzy_weight,
    usage_weight,
    match_exact,
    page_jump,
    query_results_layout,
    follow_mouse,
    static_location_enabled,
    static_pos,
    static_size,
    hide_after_run,
    always_on_top,
    show_launcher_icon,
    show_launcher_title,
    experimental_jump_mode_enabled,
    jump_mode_activation_chord,
    jump_mode_hint_alphabet,
    timer_refresh,
    disable_timer_updates,
    preserve_command,
    clear_query_after_run,
    require_confirm_destructive,
    query_autocomplete,
    net_refresh,
    net_unit,
    screenshot_dir,
    screenshot_save_file,
    screenshot_auto_save,
    screenshot_use_editor,
    reduce_dashboard_work_when_unfocused,
    show_dashboard_diagnostics,
    dashboard,
    note,
    radial,
);

#[derive(Clone, Debug)]
enum SaveOwnership {
    General {
        plugin_settings: HashMap<String, Option<serde_json::Value>>,
    },
    PluginSelection,
    CalculationPadRecovery,
    CalculationPadDisplay,
    ProgrammerInspector,
}

#[derive(Clone, Debug, PartialEq)]
struct InvocationSettingsBaseline {
    jump_enabled: bool,
    jump_chord: crate::settings::JumpModeChord,
    jump_alphabet: crate::settings::HintAlphabet,
    paste_sequence: crate::settings::PasteSequencePreferences,
    hotkey: Option<String>,
    quit_hotkey: Option<String>,
    help_hotkey: Option<String>,
    recording_stop_hotkey: Option<String>,
    radial: crate::radial::model::RadialFeatureSettings,
    screen_draw: ScreenDrawChordBaseline,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ScreenDrawChordBaseline {
    Parsed {
        launch: Option<String>,
        emergency: String,
    },
    Invalid(serde_json::Value),
}

impl InvocationSettingsBaseline {
    fn from_settings(settings: &Settings) -> Self {
        let screen_draw = match settings.plugin_settings.get("screen_draw") {
            Some(value) => match serde_json::from_value::<crate::screen_draw::ScreenDrawSettings>(
                value.clone(),
            ) {
                Ok(screen_draw) => ScreenDrawChordBaseline::Parsed {
                    launch: screen_draw
                        .launch_hotkey
                        .map(|hotkey| hotkey.as_str().to_owned()),
                    emergency: screen_draw.emergency_hotkey.as_str().to_owned(),
                },
                Err(_) => ScreenDrawChordBaseline::Invalid(value.clone()),
            },
            None => {
                let screen_draw = crate::screen_draw::ScreenDrawSettings::default();
                ScreenDrawChordBaseline::Parsed {
                    launch: None,
                    emergency: screen_draw.emergency_hotkey.as_str().to_owned(),
                }
            }
        };
        Self {
            jump_enabled: settings.experimental_jump_mode_enabled,
            jump_chord: settings.jump_mode_activation_chord,
            jump_alphabet: settings.jump_mode_hint_alphabet.clone(),
            hotkey: settings.hotkey.clone(),
            paste_sequence: settings.paste_sequence.clone(),
            quit_hotkey: settings.quit_hotkey.clone(),
            help_hotkey: settings.help_hotkey.clone(),
            recording_stop_hotkey: settings.recording_stop_hotkey.clone(),
            radial: settings.radial.clone(),
            screen_draw,
        }
    }
}

/// Frozen editor values and the exact settings fields this submission owns.
/// Independent settings writers can continue to update other fields while the
/// hotkey runtime prepares and acknowledges this candidate.
#[derive(Clone, Debug)]
pub(crate) struct SettingsSaveIntent {
    desired: Settings,
    ownership: SaveOwnership,
    source: SettingsSaveSource,
    invocation_baseline: Option<InvocationSettingsBaseline>,
    calculation_pad_remember_source_baseline: Option<bool>,
    programmer_inspector_baseline: Option<crate::settings::ProgrammerInspectorPreferences>,
}

impl SettingsSaveIntent {
    pub(crate) fn general(desired: Settings, baseline: &Settings) -> Self {
        let mut keys = baseline
            .plugin_settings
            .keys()
            .chain(desired.plugin_settings.keys())
            .cloned()
            .collect::<HashSet<_>>();
        let plugin_settings = keys
            .drain()
            .filter_map(|key| {
                let before = baseline.plugin_settings.get(&key);
                let after = desired.plugin_settings.get(&key);
                (before != after).then(|| (key, after.cloned()))
            })
            .collect();
        Self {
            desired,
            ownership: SaveOwnership::General { plugin_settings },
            source: SettingsSaveSource::General,
            invocation_baseline: Some(InvocationSettingsBaseline::from_settings(baseline)),
            calculation_pad_remember_source_baseline: Some(
                baseline.calculation_pad_remember_source,
            ),
            programmer_inspector_baseline: Some(baseline.programmer_inspector),
        }
    }

    pub(crate) fn plugin_selection(
        enabled_plugins: Option<HashSet<String>>,
        enabled_capabilities: Option<HashMap<String, Vec<String>>>,
    ) -> Self {
        let mut desired = Settings::default();
        desired.enabled_plugins = enabled_plugins;
        desired.enabled_capabilities = enabled_capabilities;
        Self {
            desired,
            ownership: SaveOwnership::PluginSelection,
            source: SettingsSaveSource::PluginSelection,
            invocation_baseline: None,
            calculation_pad_remember_source_baseline: None,
            programmer_inspector_baseline: None,
        }
    }

    pub(crate) fn calculation_pad_recovery(enabled: bool) -> Self {
        let mut desired = Settings::default();
        desired.calculation_pad_remember_source = enabled;
        Self {
            desired,
            ownership: SaveOwnership::CalculationPadRecovery,
            source: SettingsSaveSource::CalculationPadRecovery,
            invocation_baseline: None,
            calculation_pad_remember_source_baseline: None,
            programmer_inspector_baseline: None,
        }
    }

    pub(crate) fn programmer_inspector(
        mut preferences: crate::settings::ProgrammerInspectorPreferences,
    ) -> Self {
        preferences.grouping = preferences.grouping.min(128);
        let mut desired = Settings::default();
        desired.programmer_inspector = preferences;
        Self {
            desired,
            ownership: SaveOwnership::ProgrammerInspector,
            source: SettingsSaveSource::ProgrammerInspector,
            invocation_baseline: None,
            calculation_pad_remember_source_baseline: None,
            programmer_inspector_baseline: None,
        }
    }

    pub(crate) fn calculation_pad_display(
        preferences: crate::settings::CalculationPadDisplayPreferences,
    ) -> Self {
        let mut desired = Settings::default();
        desired.calculation_pad_display = preferences;
        Self {
            desired,
            ownership: SaveOwnership::CalculationPadDisplay,
            source: SettingsSaveSource::CalculationPadDisplay,
            invocation_baseline: None,
            calculation_pad_remember_source_baseline: None,
            programmer_inspector_baseline: None,
        }
    }

    fn owns_programmer_inspector(&self) -> bool {
        match &self.ownership {
            SaveOwnership::General { .. } => {
                self.programmer_inspector_baseline != Some(self.desired.programmer_inspector)
            }
            SaveOwnership::ProgrammerInspector => true,
            _ => false,
        }
    }

    fn source(&self) -> SettingsSaveSource {
        self.source
    }

    fn owns_calculation_pad_recovery_preference(&self) -> bool {
        match &self.ownership {
            SaveOwnership::General { .. } => {
                self.calculation_pad_remember_source_baseline
                    != Some(self.desired.calculation_pad_remember_source)
            }
            SaveOwnership::PluginSelection => false,
            SaveOwnership::CalculationPadRecovery => true,
            SaveOwnership::CalculationPadDisplay => false,
            SaveOwnership::ProgrammerInspector => false,
        }
    }

    fn apply(&self, latest: &mut Settings) {
        match &self.ownership {
            SaveOwnership::General { plugin_settings } => {
                let latest_recovery_preference = latest.calculation_pad_remember_source;
                let latest_inspector = latest.programmer_inspector;
                copy_general_fields(latest, &self.desired);
                if !self.owns_programmer_inspector() {
                    latest.programmer_inspector = latest_inspector;
                }
                if !self.owns_calculation_pad_recovery_preference() {
                    latest.calculation_pad_remember_source = latest_recovery_preference;
                }
                for (key, value) in plugin_settings {
                    if let Some(value) = value {
                        latest.plugin_settings.insert(key.clone(), value.clone());
                    } else {
                        latest.plugin_settings.remove(key);
                    }
                }
            }
            SaveOwnership::PluginSelection => {
                latest.enabled_plugins = self.desired.enabled_plugins.clone();
                latest.enabled_capabilities = self.desired.enabled_capabilities.clone();
            }
            SaveOwnership::CalculationPadRecovery => {
                latest.calculation_pad_remember_source =
                    self.desired.calculation_pad_remember_source;
            }
            SaveOwnership::CalculationPadDisplay => {
                latest.calculation_pad_display = self.desired.calculation_pad_display;
            }
            SaveOwnership::ProgrammerInspector => {
                latest.programmer_inspector = self.desired.programmer_inspector;
            }
        }
    }

    fn verify_invocation_baseline(&self, latest: &Settings) -> anyhow::Result<()> {
        if self
            .invocation_baseline
            .as_ref()
            .is_some_and(|expected| *expected != InvocationSettingsBaseline::from_settings(latest))
        {
            anyhow::bail!(
                "launcher, recorder, Jump, radial, Screen Draw, or Paste Sequence settings changed since this editor was opened"
            );
        }
        Ok(())
    }

    fn overlay_applied(&self, latest: &mut Settings, committed: &Settings) {
        match &self.ownership {
            SaveOwnership::General { plugin_settings } => {
                let latest_recovery_preference = latest.calculation_pad_remember_source;
                let latest_inspector = latest.programmer_inspector;
                copy_general_fields(latest, committed);
                if !self.owns_programmer_inspector() {
                    latest.programmer_inspector = latest_inspector;
                }
                if !self.owns_calculation_pad_recovery_preference() {
                    latest.calculation_pad_remember_source = latest_recovery_preference;
                }
                for key in plugin_settings.keys() {
                    restore_map_value(
                        &mut latest.plugin_settings,
                        key,
                        committed.plugin_settings.get(key),
                    );
                }
            }
            SaveOwnership::PluginSelection => {
                latest.enabled_plugins = committed.enabled_plugins.clone();
                latest.enabled_capabilities = committed.enabled_capabilities.clone();
            }
            SaveOwnership::CalculationPadRecovery => {
                latest.calculation_pad_remember_source = committed.calculation_pad_remember_source;
            }
            SaveOwnership::CalculationPadDisplay => {
                latest.calculation_pad_display = committed.calculation_pad_display;
            }
            SaveOwnership::ProgrammerInspector => {
                latest.programmer_inspector = committed.programmer_inspector;
            }
        }
        overlay_acknowledged_invocation(latest, committed);
    }

    fn changed_owned_fields(&self, latest: &Settings, committed: &Settings) -> Vec<String> {
        let latest_value = serde_json::to_value(latest).ok();
        let committed_value = serde_json::to_value(committed).ok();
        let fields = match &self.ownership {
            SaveOwnership::General { .. } => GENERAL_SETTINGS_FIELDS,
            SaveOwnership::PluginSelection => &["enabled_plugins", "enabled_capabilities"],
            SaveOwnership::CalculationPadRecovery => &["calculation_pad_remember_source"],
            SaveOwnership::CalculationPadDisplay => &["calculation_pad_display"],
            SaveOwnership::ProgrammerInspector => &["programmer_inspector"],
        };
        let mut changed = Vec::new();
        if let (Some(latest_value), Some(committed_value)) = (latest_value, committed_value) {
            for field in fields {
                if *field == "programmer_inspector" && !self.owns_programmer_inspector() {
                    continue;
                }
                if *field == "calculation_pad_remember_source"
                    && !self.owns_calculation_pad_recovery_preference()
                {
                    continue;
                }
                if Self::owned_field_changed(field, latest, committed, &latest_value, &committed_value) {
                    changed.push((*field).to_owned());
                }
            }
        }
        if let SaveOwnership::General { plugin_settings } = &self.ownership {
            for key in plugin_settings.keys() {
                if latest.plugin_settings.get(key) != committed.plugin_settings.get(key) {
                    push_changed_field(&mut changed, format!("plugin_settings.{key}"));
                }
            }
        }
        append_invocation_route_changes(&mut changed, latest, committed);
        changed
    }

    fn owned_field_changed(
        field: &str,
        latest: &Settings,
        committed: &Settings,
        latest_value: &serde_json::Value,
        committed_value: &serde_json::Value,
    ) -> bool {
        if field == "enabled_plugins" {
            // HashSet serialization has no stable order.
            return latest.enabled_plugins != committed.enabled_plugins;
        }
        latest_value.get(field) != committed_value.get(field)
    }

    fn rollback_owned(
        &self,
        latest: &mut Settings,
        before: &Settings,
        written: &Settings,
    ) -> Vec<String> {
        let mut conflicts = Vec::new();
        match &self.ownership {
            SaveOwnership::General { plugin_settings } => {
                rollback_general_fields(latest, before, written, &mut conflicts);
                for key in plugin_settings.keys() {
                    if before.plugin_settings.get(key) == written.plugin_settings.get(key) {
                        continue;
                    }
                    if latest.plugin_settings.get(key) == written.plugin_settings.get(key) {
                        restore_map_value(
                            &mut latest.plugin_settings,
                            key,
                            before.plugin_settings.get(key),
                        );
                    } else {
                        conflicts.push(format!("plugin_settings.{key}"));
                    }
                }
            }
            SaveOwnership::PluginSelection => {
                if before.enabled_plugins != written.enabled_plugins {
                    if latest.enabled_plugins == written.enabled_plugins {
                        latest.enabled_plugins = before.enabled_plugins.clone();
                    } else {
                        conflicts.push("enabled_plugins".to_owned());
                    }
                }
                rollback_field!(latest, before, written, enabled_capabilities, conflicts);
            }
            SaveOwnership::CalculationPadRecovery => {
                rollback_field!(
                    latest,
                    before,
                    written,
                    calculation_pad_remember_source,
                    conflicts
                );
            }
            SaveOwnership::CalculationPadDisplay => {
                rollback_field!(latest, before, written, calculation_pad_display, conflicts);
            }
            SaveOwnership::ProgrammerInspector => {
                rollback_field!(latest, before, written, programmer_inspector, conflicts);
            }
        }
        conflicts
    }
}

fn overlay_acknowledged_invocation(latest: &mut Settings, committed: &Settings) {
    latest.experimental_jump_mode_enabled = committed.experimental_jump_mode_enabled;
    latest.jump_mode_activation_chord = committed.jump_mode_activation_chord;
    latest.jump_mode_hint_alphabet = committed.jump_mode_hint_alphabet.clone();
    latest.paste_sequence = committed.paste_sequence.clone();
    latest.hotkey = committed.hotkey.clone();
    latest.quit_hotkey = committed.quit_hotkey.clone();
    latest.help_hotkey = committed.help_hotkey.clone();
    latest.recording_stop_hotkey = committed.recording_stop_hotkey.clone();
    latest.radial = committed.radial.clone();
    overlay_screen_draw_route_chords(latest, committed);
}

fn overlay_screen_draw_route_chords(latest: &mut Settings, committed: &Settings) {
    const SCREEN_DRAW: &str = "screen_draw";
    let default = serde_json::to_value(crate::screen_draw::ScreenDrawSettings::default())
        .unwrap_or(serde_json::Value::Null);
    let committed_value = committed
        .plugin_settings
        .get(SCREEN_DRAW)
        .cloned()
        .unwrap_or(default.clone());
    let Some(committed_object) = committed_value.as_object() else {
        return;
    };
    let launch_hotkey = committed_object
        .get("launch_hotkey")
        .cloned()
        .or_else(|| default.get("launch_hotkey").cloned());
    let emergency_hotkey = committed_object
        .get("emergency_hotkey")
        .cloned()
        .or_else(|| default.get("emergency_hotkey").cloned());
    let Some(launch_hotkey) = launch_hotkey else {
        return;
    };
    let Some(emergency_hotkey) = emergency_hotkey else {
        return;
    };

    match latest.plugin_settings.get_mut(SCREEN_DRAW) {
        Some(latest_value) => {
            if let Some(latest_object) = latest_value.as_object_mut() {
                latest_object.insert("launch_hotkey".into(), launch_hotkey);
                latest_object.insert("emergency_hotkey".into(), emergency_hotkey);
            } else {
                *latest_value = committed_value;
            }
        }
        None if committed.plugin_settings.contains_key(SCREEN_DRAW) => {
            latest
                .plugin_settings
                .insert(SCREEN_DRAW.into(), committed_value);
        }
        None => {}
    }
}

fn append_invocation_route_changes(
    changed: &mut Vec<String>,
    latest: &Settings,
    committed: &Settings,
) {
    let latest = InvocationSettingsBaseline::from_settings(latest);
    let committed = InvocationSettingsBaseline::from_settings(committed);
    if latest.jump_enabled != committed.jump_enabled {
        push_changed_field(changed, "experimental_jump_mode_enabled".into());
    }
    if latest.jump_chord != committed.jump_chord {
        push_changed_field(changed, "jump_mode_activation_chord".into());
    }
    if latest.jump_alphabet != committed.jump_alphabet {
        push_changed_field(changed, "jump_mode_hint_alphabet".into());
    }
    if latest.paste_sequence != committed.paste_sequence {
        push_changed_field(changed, "paste_sequence".into());
    }
    if latest.hotkey != committed.hotkey {
        push_changed_field(changed, "hotkey".into());
    }
    if latest.quit_hotkey != committed.quit_hotkey {
        push_changed_field(changed, "quit_hotkey".into());
    }
    if latest.help_hotkey != committed.help_hotkey {
        push_changed_field(changed, "help_hotkey".into());
    }
    if latest.recording_stop_hotkey != committed.recording_stop_hotkey {
        push_changed_field(changed, "recording_stop_hotkey".into());
    }
    if latest.radial != committed.radial {
        push_changed_field(changed, "radial".into());
    }
    match (latest.screen_draw, committed.screen_draw) {
        (
            ScreenDrawChordBaseline::Parsed {
                launch: latest_launch,
                emergency: latest_emergency,
            },
            ScreenDrawChordBaseline::Parsed {
                launch: committed_launch,
                emergency: committed_emergency,
            },
        ) => {
            if latest_launch != committed_launch {
                push_changed_field(changed, "plugin_settings.screen_draw.launch_hotkey".into());
            }
            if latest_emergency != committed_emergency {
                push_changed_field(
                    changed,
                    "plugin_settings.screen_draw.emergency_hotkey".into(),
                );
            }
        }
        (latest, committed) if latest != committed => {
            push_changed_field(changed, "plugin_settings.screen_draw.hotkeys".into());
        }
        _ => {}
    }
}

fn push_changed_field(changed: &mut Vec<String>, field: String) {
    if !changed.contains(&field) {
        changed.push(field);
    }
}

fn restore_map_value(
    map: &mut HashMap<String, serde_json::Value>,
    key: &str,
    value: Option<&serde_json::Value>,
) {
    if let Some(value) = value {
        map.insert(key.to_owned(), value.clone());
    } else {
        map.remove(key);
    }
}

#[derive(Default)]
struct ShutdownPreferencesSlot {
    complete: bool,
    preferences: Option<LauncherClosePreferences>,
}

#[derive(Default)]
struct WorkerRegistryState {
    accepting: bool,
    workers: Vec<JoinHandle<()>>,
    shutdown_worker_panics: Vec<String>,
    shutdown_close_preference_failures: Vec<String>,
    shutdown_final_utility_size_enqueue_failures: Vec<(UtilityToolKey, String)>,
    boolean_preference_next_id: u64,
    boolean_preference_pending: HashMap<u64, SettingsBooleanSaveToken>,
    boolean_preference_failures: HashMap<u64, String>,
    boolean_preference_shutdown_failures: Vec<(u64, String)>,
    utility_sizes_path: Option<String>,
    utility_sizes_next_revision: HashMap<UtilityToolKey, u64>,
    utility_sizes_latest_revision: HashMap<UtilityToolKey, UtilitySizeRevision>,
    utility_sizes_pending: HashMap<UtilityToolKey, PendingUtilitySizeMutation>,
    utility_sizes_failed: HashMap<UtilityToolKey, PendingUtilitySizeMutation>,
    utility_sizes_errors: HashMap<UtilityToolKey, (UtilitySizeRevision, String)>,
    utility_sizes_acknowledgements: HashMap<UtilityToolKey, UtilitySizeAcknowledgement>,
    utility_sizes_shutdown_failures: Vec<UtilitySizeShutdownFailure>,
    utility_sizes_worker_active: bool,
    utility_presentations_path: Option<String>,
    utility_presentations_next_revision: HashMap<UtilityToolKey, u64>,
    utility_presentations_latest: HashMap<UtilityToolKey, u64>,
    utility_presentations_pending: HashMap<UtilityToolKey, (u64, RememberedPresentation)>,
    utility_presentations_failed: HashMap<UtilityToolKey, (u64, RememberedPresentation)>,
    utility_presentations_errors: HashMap<UtilityToolKey, (u64, String)>,
    utility_presentations_acks: HashMap<UtilityToolKey, (u64, RememberedPresentation)>,
    utility_presentations_shutdown_failures: Vec<(UtilityToolKey, u64, String)>,
    utility_presentations_worker_active: bool,
    #[cfg(test)]
    utility_presentation_before_write_hook: Option<Arc<dyn Fn(UtilityToolKey, u64) + Send + Sync>>,
    #[cfg(test)]
    utility_size_before_write_hook:
        Option<Arc<dyn Fn(UtilityToolKey, UtilitySizeRevision) + Send + Sync>>,
}

#[derive(Clone, Copy, Debug)]
struct PendingUtilitySizeMutation {
    revision: UtilitySizeRevision,
    mutation: UtilitySizeMutation,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct UtilitySizeShutdownFailure {
    pub key: UtilityToolKey,
    pub revision: UtilitySizeRevision,
    pub error: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SettingsSaveShutdownReceipt {
    utility_size_failures: Vec<UtilitySizeShutdownFailure>,
    utility_presentation_failures: Vec<(UtilityToolKey, u64, String)>,
    boolean_preference_failures: Vec<(u64, String)>,
    worker_panics: Vec<String>,
    close_preference_failures: Vec<String>,
    final_utility_size_enqueue_failures: Vec<(UtilityToolKey, String)>,
}

impl SettingsSaveShutdownReceipt {
    pub fn is_clean(&self) -> bool {
        self.utility_size_failures.is_empty()
            && self.utility_presentation_failures.is_empty()
            && self.boolean_preference_failures.is_empty()
            && self.worker_panics.is_empty()
            && self.close_preference_failures.is_empty()
            && self.final_utility_size_enqueue_failures.is_empty()
    }

    pub fn failure_summary(&self) -> Option<String> {
        let mut failures = Vec::new();
        for failure in &self.utility_size_failures {
            failures.push(format!(
                "{} size revision {}: {}",
                failure.key.as_str(),
                failure.revision.0,
                failure.error
            ));
        }
        for (key, revision, error) in &self.utility_presentation_failures {
            failures.push(format!(
                "{} presentation revision {revision}: {error}",
                key.as_str()
            ));
        }
        for (request, error) in &self.boolean_preference_failures {
            failures.push(format!("Settings Boolean save request {request}: {error}"));
        }
        for error in &self.close_preference_failures {
            failures.push(error.clone());
        }
        for (key, error) in &self.final_utility_size_enqueue_failures {
            failures.push(format!("{} final size enqueue: {error}", key.as_str()));
        }
        for panic in &self.worker_panics {
            failures.push(format!("settings save worker panicked: {panic}"));
        }
        (!failures.is_empty()).then(|| failures.join("; "))
    }

    pub fn ensure_clean(&self) -> Result<(), String> {
        self.failure_summary().map_or(Ok(()), Err)
    }
}

fn worker_panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| {
            payload
                .downcast_ref::<&'static str>()
                .map(|message| (*message).to_owned())
        })
        .unwrap_or_else(|| "non-string panic payload".to_owned())
}

fn bind_utility_settings_path(
    state: &mut WorkerRegistryState,
    settings_path: &str,
) -> Result<(), String> {
    if let Some(bound_path) = &state.utility_sizes_path {
        if bound_path != settings_path {
            return Err("utility size writer is already bound to a different settings file".into());
        }
    } else {
        state.utility_sizes_path = Some(settings_path.to_owned());
    }
    Ok(())
}

fn next_utility_size_revision(
    state: &mut WorkerRegistryState,
    key: UtilityToolKey,
) -> Result<UtilitySizeRevision, String> {
    let next = state
        .utility_sizes_next_revision
        .get(&key)
        .copied()
        .unwrap_or_default()
        .checked_add(1)
        .ok_or_else(|| "utility size revision counter is exhausted".to_owned())?;
    state.utility_sizes_next_revision.insert(key, next);
    Ok(UtilitySizeRevision(next))
}

#[derive(Clone)]
pub struct SettingsSaveWorkerRegistry(Arc<Mutex<WorkerRegistryState>>, Arc<Mutex<()>>);

type MainPlaybackResult = Result<
    (crate::settings::MainPreferencesAcknowledgement, crate::settings::PlaybackChordSnapshot),
    crate::settings::ScopedSettingsError,
>;

#[derive(Clone, Debug)]
pub struct LauncherHotkeySaveAcknowledgement<S = crate::settings::LauncherHotkeySnapshot> {
    pub snapshot: S,
    pub applied: AppliedHotkeyReconfiguration,
}

#[derive(Clone, Debug)]
pub struct MainRouteReceipt {
    pub preferences: crate::settings::MainPreferencesAcknowledgement,
    pub route: crate::settings::MainRouteSnapshot,
    pub playback: Option<(
        crate::settings::PlaybackChordSnapshot,
        crate::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutInstallation,
    )>,
}

#[derive(Clone, Debug)]
pub enum LauncherHotkeySaveEvent<S = crate::settings::LauncherHotkeySnapshot> {
    ReconciliationRequired(String),
    Completed { result: Result<LauncherHotkeySaveAcknowledgement<S>, String>, reconciliation_required: bool },
}

pub struct LauncherHotkeySaveTicket<S = crate::settings::LauncherHotkeySnapshot> {
    receiver: Receiver<LauncherHotkeySaveEvent<S>>,
    token: SettingsBooleanSaveToken,
}

struct LauncherHotkeyEventProducer<S> {
    sender: Option<mpsc::Sender<LauncherHotkeySaveEvent<S>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl<S> LauncherHotkeyEventProducer<S> {
    fn send(&self, event: LauncherHotkeySaveEvent<S>) {
        if let Some(sender) = &self.sender { let _ = sender.send(event); }
    }
    fn notify(&self) { (self.wake)(); }
}

impl<S> Drop for LauncherHotkeyEventProducer<S> {
    fn drop(&mut self) {
        drop(self.sender.take());
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.wake)()));
    }
}

impl<S> LauncherHotkeySaveTicket<S> {
    pub fn id(&self) -> u64 { self.token.id() }
    pub fn token(&self) -> SettingsBooleanSaveToken { self.token.clone() }
    pub fn request_cancel(&self) -> bool { self.token.request_cancel() }
    pub fn try_recv(&self) -> Result<LauncherHotkeySaveEvent<S>, TryRecvError> { self.receiver.try_recv() }
}

pub type JumpSaveTicket = LauncherHotkeySaveTicket<crate::settings::JumpPreferencesSnapshot>;
pub type JumpSaveEvent = LauncherHotkeySaveEvent<crate::settings::JumpPreferencesSnapshot>;
pub type JumpSaveAcknowledgement = LauncherHotkeySaveAcknowledgement<crate::settings::JumpPreferencesSnapshot>;
pub type StockShortcutSaveTicket = LauncherHotkeySaveTicket<crate::settings::StockShortcutSnapshot>;

impl Default for SettingsSaveWorkerRegistry {
    fn default() -> Self {
        Self(
            Arc::new(Mutex::new(WorkerRegistryState {
                accepting: true,
                workers: Vec::new(),
                shutdown_worker_panics: Vec::new(),
                shutdown_close_preference_failures: Vec::new(),
                shutdown_final_utility_size_enqueue_failures: Vec::new(),
                boolean_preference_next_id: 0,
                boolean_preference_pending: HashMap::new(),
                boolean_preference_failures: HashMap::new(),
                boolean_preference_shutdown_failures: Vec::new(),
                utility_sizes_path: None,
                utility_sizes_next_revision: HashMap::new(),
                utility_sizes_latest_revision: HashMap::new(),
                utility_sizes_pending: HashMap::new(),
                utility_sizes_failed: HashMap::new(),
                utility_sizes_errors: HashMap::new(),
                utility_sizes_acknowledgements: HashMap::new(),
                utility_sizes_shutdown_failures: Vec::new(),
                utility_sizes_worker_active: false,
                utility_presentations_path: None,
                utility_presentations_next_revision: HashMap::new(),
                utility_presentations_latest: HashMap::new(),
                utility_presentations_pending: HashMap::new(),
                utility_presentations_failed: HashMap::new(),
                utility_presentations_errors: HashMap::new(),
                utility_presentations_acks: HashMap::new(),
                utility_presentations_shutdown_failures: Vec::new(),
                utility_presentations_worker_active: false,
                #[cfg(test)]
                utility_presentation_before_write_hook: None,
                #[cfg(test)]
                utility_size_before_write_hook: None,
            })),
            Arc::new(Mutex::new(())),
        )
    }
}

impl SettingsSaveWorkerRegistry {
    /// Read checked stateless plugin membership on the registered worker.
    pub fn begin_plugin_membership_read(&self, settings_path: String) -> Result<Receiver<Result<crate::settings::PluginMembershipSnapshot, crate::settings::PluginMembershipError>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || { let _ = sender.send(Settings::plugin_membership_snapshot(settings_path)); })
            .map_err(|error| format!("could not start plugin membership reader: {error}"))?;
        Ok(receiver)
    }

    /// Register a membership transaction that also settles an owned runtime route.
    pub fn begin_plugin_membership_route_save<T: Send + 'static>(
        &self,
        save: impl FnOnce(&SettingsBooleanSaveToken) -> (Result<crate::settings::PluginMembershipAcknowledgement, crate::settings::PluginMembershipError>, T) + Send + 'static,
    ) -> Result<(Receiver<(Result<crate::settings::PluginMembershipAcknowledgement, crate::settings::PluginMembershipError>, T)>, SettingsBooleanSaveToken), String> {
        self.begin_route_worker(save, |error| matches!(error, crate::settings::PluginMembershipError::Canceled), "plugin membership")
    }

    /// Return the observer's effective installation even when the draft is refused.
    pub fn begin_main_playback_save<T: Send + 'static>(
        &self,
        save: impl FnOnce(&SettingsBooleanSaveToken) -> (MainPlaybackResult, T) + Send + 'static,
    ) -> Result<(Receiver<(MainPlaybackResult, T)>, SettingsBooleanSaveToken), String> {
        self.begin_route_worker(save, |error| matches!(error, crate::settings::ScopedSettingsError::Cancelled), "playback shortcut")
    }

    fn begin_route_worker<A: Send + 'static, E: std::fmt::Display + Send + 'static, T: Send + 'static>(
        &self,
        save: impl FnOnce(&SettingsBooleanSaveToken) -> (Result<A, E>, T) + Send + 'static,
        cancelled: fn(&E) -> bool,
        label: &str,
    ) -> Result<(Receiver<(Result<A, E>, T)>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let worker_token = token.clone();
        let registry = self.clone();
        let (sender, receiver) = mpsc::channel();
        if let Err(error) = self.spawn(move || {
            let result = save(&worker_token);
            let failure = result.0.as_ref().err().filter(|error| !cancelled(error)).map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start {label} route writer: {error}"));
        }
        Ok((receiver, token))
    }

    /// Save one reviewed plugin membership change on the registered worker.
    pub fn begin_plugin_membership_save(&self, settings_path: String, baseline: crate::settings::PluginMembershipSnapshot, request: crate::settings::PluginMembershipRequest, current: Arc<dyn Fn() -> bool + Send + Sync>)
        -> Result<(Receiver<Result<crate::settings::PluginMembershipAcknowledgement, crate::settings::PluginMembershipError>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let worker_token = token.clone(); let registry = self.clone(); let (sender, receiver) = mpsc::channel();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_plugin_membership_cancellable(std::path::Path::new(&settings_path), &baseline, request, &worker_token, || current());
            let failure = result.as_ref().err().filter(|error| !matches!(error, crate::settings::PluginMembershipError::Canceled)).map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start plugin membership writer: {error}"));
        }
        Ok((receiver, token))
    }
    /// Read a Dashboard draft on the registered worker without changing the file.
    pub fn begin_dashboard_editor_read(&self, path: std::path::PathBuf) -> Result<Receiver<anyhow::Result<crate::dashboard::checked_editor::DashboardDraft>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || { let _ = sender.send(crate::dashboard::checked_editor::DashboardDraft::load(&path)); })
            .map_err(|error| format!("could not start the Dashboard reader: {error}"))?;
        Ok(receiver)
    }

    /// Save the exclusively borrowed draft on the registered writer.
    pub fn begin_dashboard_editor_save(&self, draft: Arc<Mutex<crate::dashboard::checked_editor::DashboardDraft>>, current: Arc<dyn Fn() -> bool + Send + Sync>)
        -> Result<(Receiver<Result<(), crate::dashboard::checked_editor::SaveError>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = draft.lock().map_err(|_| crate::dashboard::checked_editor::SaveError::Store("Dashboard draft unavailable".into()))
                .and_then(|mut draft| draft.save_with_claim(|| !worker_token.is_canceled() && current(), || worker_token.begin_irrevocable_commit()));
            let failure = result.as_ref().err().filter(|_| !worker_token.is_canceled()).map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start the Dashboard writer: {error}"));
        }
        Ok((receiver, token))
    }
    /// Start the one-leaf GPUI launcher transaction on the registered worker.
    pub fn begin_launcher_hotkey_save(
        &self, path: String, baseline: crate::settings::LauncherHotkeySnapshot,
        desired: Option<String>, wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<LauncherHotkeySaveTicket, String> {
        self.begin_invocation_save(wake, move |token, reconciliation, events, notify| {
            run_launcher_hotkey_save(&path, &baseline, desired, token, reconciliation, events, notify,
                crate::paste_sequence::admission::physical_paste_bridge(),
                crate::hotkey::reconfiguration::prepare_hotkey_reconfiguration)
        })
    }

    pub fn begin_stock_shortcut_save(
        &self, path: String, baseline: crate::settings::StockShortcutSnapshot,
        desired: Option<String>, wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<StockShortcutSaveTicket, String> {
        self.begin_invocation_save(wake, move |token, reconciliation, events, notify| {
            let observed = Settings::stock_shortcut_snapshot(&path, baseline.shortcut)
                .map_err(|error| error.to_string())?;
            if observed != baseline { return Err("Shortcut changed since this editor was opened.".into()); }
            let replacement = baseline.replacement(desired.clone()).map_err(|error| error.to_string())?;
            let mut candidate = Settings::read_current(&path).map_err(|error| error.to_string())?;
            baseline.shortcut.apply(&mut candidate, desired);
            run_invocation_save(&path, &baseline, replacement, candidate, token, reconciliation, events, notify,
                crate::paste_sequence::admission::physical_paste_bridge(),
                crate::hotkey::reconfiguration::prepare_hotkey_reconfiguration,
                |path, expected, replacement, current| Settings::compare_exchange_stock_shortcut(path, expected, replacement, current))
        })
    }

    pub fn begin_shortcut_edit_save(
        &self, path: String, baseline: crate::settings::ShortcutEditSnapshot,
        desired: Option<String>, wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<LauncherHotkeySaveTicket<crate::settings::ShortcutEditSnapshot>, String> {
        use crate::settings::ShortcutEditSnapshot as Snapshot;
        self.begin_invocation_save(wake, move |token, reconciliation, events, notify| {
            let mut candidate = Settings::read_current(&path).map_err(|error| error.to_string())?;
            let replacement = match &baseline {
                Snapshot::Launcher(before) => {
                    if Settings::launcher_hotkey_snapshot(&path).map_err(|e| e.to_string())? != *before {
                        return Err("Launcher shortcut changed since opening.".into());
                    }
                    candidate.hotkey = desired.clone();
                    Snapshot::Launcher(before.replacement(desired).map_err(|e| e.to_string())?)
                }
                Snapshot::Stock(before) => {
                    if Settings::stock_shortcut_snapshot(&path, before.shortcut).map_err(|e| e.to_string())? != *before {
                        return Err("Shortcut changed since opening.".into());
                    }
                    before.shortcut.apply(&mut candidate, desired.clone());
                    Snapshot::Stock(before.replacement(desired).map_err(|e| e.to_string())?)
                }
            };
            run_invocation_save(&path, &baseline, replacement, candidate, token, reconciliation, events, notify,
                crate::paste_sequence::admission::physical_paste_bridge(),
                crate::hotkey::reconfiguration::prepare_hotkey_reconfiguration,
                |path, expected, replacement, current| match (expected, replacement) {
                    (Snapshot::Launcher(before), Snapshot::Launcher(after)) =>
                        Settings::compare_exchange_launcher_hotkey(path, before, after, current)
                            .map(|(snapshot, settings)| (Snapshot::Launcher(snapshot), settings)),
                    (Snapshot::Stock(before), Snapshot::Stock(after)) =>
                        Settings::compare_exchange_stock_shortcut(path, before, after, current)
                            .map(|(snapshot, settings)| (Snapshot::Stock(snapshot), settings)),
                    _ => anyhow::bail!("Shortcut owner changed."),
                })
        })
    }

    pub fn begin_jump_preferences_read(&self, path: String)
        -> Result<Receiver<Result<crate::settings::JumpPreferencesSnapshot, String>>, String>
    {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::jump_preferences_snapshot(&path).map_err(|error| error.to_string()));
        }).map_err(|error| format!("could not read Jump preferences: {error}"))?;
        Ok(receiver)
    }

    pub fn begin_jump_preferences_save(
        &self, path: String, baseline: crate::settings::JumpPreferencesSnapshot,
        desired: crate::settings::JumpPreferences, wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<JumpSaveTicket, String> {
        self.begin_invocation_save(wake, move |token, reconciliation, events, notify| {
            run_jump_save(&path, &baseline, desired, token, reconciliation, events, notify,
                crate::paste_sequence::admission::physical_paste_bridge(),
                |settings| crate::hotkey::reconfiguration::prepare_jump_reconfiguration(settings, baseline.values.clone()))
        })
    }

    pub fn begin_main_route_save(
        &self,
        path: String,
        changes: Vec<crate::settings::ScopedSettingChange>,
        omni: Option<(crate::settings::OmniPreferencesSnapshot, crate::plugins::omni_search::OmniSearchSettings)>,
        screenshot: Option<(crate::settings::ScreenshotPreferencesSnapshot, crate::plugins::screenshot::ScreenshotPluginSettings)>,
        route: crate::settings::MainRouteEdit,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<LauncherHotkeySaveTicket<MainRouteReceipt>, String> {
        self.begin_invocation_save(wake, move |token, reconciliation, events, notify| {
            let prepared = Settings::prepare_main_route(
                std::path::Path::new(&path), &changes, omni.as_ref(), screenshot.as_ref(), &route,
            ).map_err(|error| error.to_string())?;
            run_main_route_save(&prepared, route, token, reconciliation, events, notify,
                crate::paste_sequence::admission::physical_paste_bridge(),
                |settings, jump| match jump {
                    None => crate::hotkey::reconfiguration::prepare_hotkey_reconfiguration(settings),
                    Some(scope) => crate::hotkey::reconfiguration::prepare_jump_scope(settings, scope),
                })
        })
    }

    pub fn begin_main_route_playback_save(
        &self,
        path: String,
        changes: Vec<crate::settings::ScopedSettingChange>,
        omni: Option<(crate::settings::OmniPreferencesSnapshot, crate::plugins::omni_search::OmniSearchSettings)>,
        screenshot: Option<(crate::settings::ScreenshotPreferencesSnapshot, crate::plugins::screenshot::ScreenshotPluginSettings)>,
        route: crate::settings::MainRouteEdit,
        chords: (crate::settings::PlaybackChordSnapshot, crate::settings::PlaybackChordSnapshot),
        authority: Arc<()>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<LauncherHotkeySaveTicket<MainRouteReceipt>, String> {
        self.begin_invocation_save(wake, move |token, reconciliation, events, notify| {
            let prepared = Settings::prepare_main_route_with_playback(
                std::path::Path::new(&path), &changes, omni.as_ref(), screenshot.as_ref(), &route, Some(&chords),
            ).map_err(|error| error.to_string())?;
            run_main_route_playback_save(&prepared, route, chords, authority, token, reconciliation,
                events, notify, crate::paste_sequence::admission::physical_paste_bridge(),
                crate::hotkey::reconfiguration::prepare_main_playback_scope)
        })
    }

    fn begin_invocation_save<S: Send + 'static>(
        &self, wake: Arc<dyn Fn() + Send + Sync>,
        run: impl FnOnce(&SettingsBooleanSaveToken, &AtomicBool, &mpsc::Sender<SettingsSaveWorkerMessage>, &dyn Fn())
            -> Result<LauncherHotkeySaveAcknowledgement<S>, String> + Send + 'static,
    ) -> Result<LauncherHotkeySaveTicket<S>, String> {
        let token = self.reserve_preference_token()?;
        let worker_token = token.clone();
        let (sender, receiver) = mpsc::channel();
        let workers = self.clone();
        if let Err(error) = self.spawn(move || {
            let producer = LauncherHotkeyEventProducer { sender: Some(sender), wake };
            let reconciliation = AtomicBool::new(false);
            let (internal_tx, internal_rx) = mpsc::channel();
            let internal_rx = Mutex::new(internal_rx);
            let notify = || {
                if let Ok(receiver) = internal_rx.lock() {
                    while let Ok(SettingsSaveWorkerMessage::ReconciliationRequired { message, .. }) = receiver.try_recv() {
                        producer.send(LauncherHotkeySaveEvent::ReconciliationRequired(message));
                    }
                }
                producer.notify();
            };
            let result = run(&worker_token, &reconciliation, &internal_tx, &notify);
            let requires_reconciliation = reconciliation.load(std::sync::atomic::Ordering::Acquire);
            workers.complete_preference_token(worker_token.id(), result.as_ref().err().cloned());
            producer.send(LauncherHotkeySaveEvent::Completed { result, reconciliation_required: requires_reconciliation });
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start shortcut save: {error}"));
        }
        Ok(LauncherHotkeySaveTicket { receiver, token })
    }
    /// Read a provider capability on the registered Settings worker.
    pub fn begin_plugin_capability_read(
        &self,
        settings_path: String,
        provider: String,
        leaf: crate::settings::PluginCapabilityLeaf,
    ) -> Result<Receiver<Result<crate::settings::PluginCapabilitySnapshot, crate::settings::PluginCapabilityError>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let result = Settings::read_plugin_capability(settings_path, &provider, leaf);
            let _ = sender.send(result);
        }).map_err(|error| format!("could not start the plugin capability reader: {error}"))?;
        Ok(receiver)
    }

    /// Save one provider capability on the registered Settings worker.
    pub fn begin_plugin_capability_save(
        &self,
        settings_path: String,
        request: crate::settings::PluginCapabilitySaveRequest,
    ) -> Result<Receiver<Result<crate::settings::PluginCapabilitySaveAcknowledgement, crate::settings::PluginCapabilityError>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let result = Settings::save_plugin_capability_checked(settings_path, request);
            let _ = sender.send(result);
        }).map_err(|error| format!("could not start the plugin capability writer: {error}"))?;
        Ok(receiver)
    }

    fn reserve_preference_token(&self) -> Result<SettingsBooleanSaveToken, String> {
        let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.accepting { return Err("launcher is shutting down".into()); }
        let id = state.boolean_preference_next_id.checked_add(1)
            .ok_or_else(|| "Settings save request identity is exhausted".to_owned())?;
        state.boolean_preference_next_id = id;
        let token = SettingsBooleanSaveToken::new(id);
        state.boolean_preference_pending.insert(id, token.clone());
        Ok(token)
    }

    fn complete_preference_token(&self, request_id: u64, failure: Option<String>) {
        let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        state.boolean_preference_pending.remove(&request_id);
        if let Some(failure) = failure { state.boolean_preference_failures.insert(request_id, failure); }
    }

    /// Read the current canonical Settings for a scoped editor on the registered worker.
    pub fn begin_scoped_preferences_read(&self, settings_path: String) -> Result<Receiver<Result<Settings, String>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || { let _ = sender.send(Settings::read_current(&settings_path).map_err(|error| error.to_string())); })
            .map_err(|error| format!("could not start the Settings baseline reader: {error}"))?;
        Ok(receiver)
    }

    pub fn begin_actions_preferences_read(&self, settings_path: String)
        -> Result<Receiver<Result<(Settings, Result<crate::settings::PlaybackChordSnapshot, String>, Option<crate::plugins::note::NoteExternalOpen>), String>>, String>
    {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::read_current_with_actions_options(&settings_path).map_err(|error| error.to_string()));
        }).map_err(|error| format!("could not start the Settings baseline reader: {error}"))?;
        Ok(receiver)
    }

    /// Read the exact Omni Search baseline under the registered Settings owner.
    pub fn begin_omni_preferences_read(&self, settings_path: String) -> Result<Receiver<Result<crate::settings::OmniPreferencesSnapshot, String>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || { let _ = sender.send(Settings::omni_preferences_snapshot(&settings_path).map_err(|error| error.to_string())); })
            .map_err(|error| format!("could not start the Omni Search baseline reader: {error}"))?;
        Ok(receiver)
    }

    /// Register the complete Omni Search category transaction under the Settings owner.
    pub fn begin_multi_manager_paths_read(&self, settings_path: String) -> Result<Receiver<Result<crate::settings::MultiManagerPathsSnapshot, crate::settings::MultiManagerPathsError>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || { let _ = sender.send(Settings::multi_manager_paths_snapshot(&settings_path)); })
            .map_err(|error| format!("could not start the MultiManager paths reader: {error}"))?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_format_read(
        &self,
        settings_path: String,
    ) -> Result<Receiver<Result<crate::settings::CalculationPadFormatSnapshot, crate::settings::CalculationPadFormatError>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::calculation_pad_format_snapshot(&settings_path));
        })
            .map_err(|error| format!("could not start the Calculation Pad format reader: {error}"))?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_format_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadFormatSnapshot,
        desired: crate::settings::CalculationPadResultFormat,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(Receiver<Result<crate::settings::CalculationPadFormatAcknowledgement, crate::settings::CalculationPadFormatError>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_format_cancellable(
                std::path::Path::new(&settings_path), &baseline, desired, &worker_token, || current(),
            );
            let failure = result.as_ref().err()
                .filter(|error| !matches!(error, crate::settings::CalculationPadFormatError::Canceled))
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start the Calculation Pad format writer: {error}"));
        }
        Ok((receiver, token))
    }

    pub fn begin_programmer_inspector_save(
        &self,
        settings_path: String,
        baseline: crate::settings::ProgrammerInspectorPreferences,
        desired: crate::settings::ProgrammerInspectorPreferences,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(Receiver<Result<(), String>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_programmer_inspector_checked(
                std::path::Path::new(&settings_path), baseline, desired, &worker_token, || current(),
            ).map_err(|error| error.to_string());
            let failure = result.as_ref().err().filter(|_| !worker_token.is_canceled()).cloned();
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!("Could not start Inspector preference writer: {error}"));
        }
        Ok((receiver, token))
    }

    pub fn begin_calculation_pad_source_display_read(
        &self,
        settings_path: String,
    ) -> Result<Receiver<Result<crate::settings::CalculationPadSourceDisplaySnapshot, crate::settings::CalculationPadSourceDisplayError>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::calculation_pad_source_display_snapshot(&settings_path));
        })
            .map_err(|error| format!("could not start the Calculation Pad source display reader: {error}"))?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_source_display_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadSourceDisplaySnapshot,
        desired: crate::settings::CalculationPadSourceDisplay,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(Receiver<Result<crate::settings::CalculationPadSourceDisplayAcknowledgement, crate::settings::CalculationPadSourceDisplayError>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_source_display_cancellable(
                std::path::Path::new(&settings_path), &baseline, desired, &worker_token, || current(),
            );
            let failure = result.as_ref().err()
                .filter(|error| !matches!(error, crate::settings::CalculationPadSourceDisplayError::Canceled))
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start the Calculation Pad source display writer: {error}"));
        }
        Ok((receiver, token))
    }

    pub fn begin_calculation_pad_document_usage_read(
        &self,
        settings_path: String,
    ) -> Result<
        Receiver<
            Result<
                crate::settings::CalculationPadDocumentUsageSnapshot,
                crate::settings::CalculationPadDocumentUsageError,
            >,
        >,
        String,
    > {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::calculation_pad_document_usage_snapshot(&settings_path));
        })
        .map_err(|error| {
            format!("could not start the Calculation Pad document usage reader: {error}")
        })?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_document_usage_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadDocumentUsageSnapshot,
        desired: crate::settings::CalculationPadDocumentUsage,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<
        (
            Receiver<
                Result<
                    crate::settings::CalculationPadDocumentUsageAcknowledgement,
                    crate::settings::CalculationPadDocumentUsageError,
                >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_document_usage_cancellable(
                std::path::Path::new(&settings_path),
                &baseline,
                desired,
                &worker_token,
                || current(),
            );
            let failure = result
                .as_ref()
                .err()
                .filter(|error| {
                    !matches!(
                        error,
                        crate::settings::CalculationPadDocumentUsageError::Canceled
                    )
                })
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!(
                "could not start the Calculation Pad document usage writer: {error}"
            ));
        }
        Ok((receiver, token))
    }

    pub fn begin_calculation_pad_parameter_hints_read(
        &self,
        settings_path: String,
    ) -> Result<
        Receiver<
            Result<
                crate::settings::CalculationPadParameterHintsSnapshot,
                crate::settings::CalculationPadParameterHintsError,
            >,
        >,
        String,
    > {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::calculation_pad_parameter_hints_snapshot(&settings_path));
        })
        .map_err(|error| {
            format!("could not start the Calculation Pad parameter hints reader: {error}")
        })?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_parameter_hints_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadParameterHintsSnapshot,
        desired: crate::settings::CalculationPadParameterHints,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<
        (
            Receiver<
                Result<
                    crate::settings::CalculationPadParameterHintsAcknowledgement,
                    crate::settings::CalculationPadParameterHintsError,
                >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_parameter_hints_cancellable(
                std::path::Path::new(&settings_path),
                &baseline,
                desired,
                &worker_token,
                || current(),
            );
            let failure = result
                .as_ref()
                .err()
                .filter(|error| {
                    !matches!(
                        error,
                        crate::settings::CalculationPadParameterHintsError::Canceled
                    )
                })
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!(
                "could not start the Calculation Pad parameter hints writer: {error}"
            ));
        }
        Ok((receiver, token))
    }

    pub fn begin_calculation_pad_split_read(
        &self,
        settings_path: String,
        axis: crate::settings::CalculationPadSplitAxis,
    ) -> Result<
        Receiver<
            Result<
                crate::settings::CalculationPadSplitSnapshot,
                crate::settings::CalculationPadSplitError,
            >,
        >,
        String,
    > {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::calculation_pad_split_snapshot(&settings_path, axis));
        })
        .map_err(|error| {
            format!("could not start the Calculation Pad split ratio reader: {error}")
        })?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_split_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadSplitSnapshot,
        desired_ratio: f32,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<
        (
            Receiver<
                Result<
                    crate::settings::CalculationPadSplitAcknowledgement,
                    crate::settings::CalculationPadSplitError,
                >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_split_cancellable(
                std::path::Path::new(&settings_path),
                &baseline,
                desired_ratio,
                &worker_token,
                || current(),
            );
            let failure = result
                .as_ref()
                .err()
                .filter(|error| {
                    !matches!(error, crate::settings::CalculationPadSplitError::Canceled)
                })
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!(
                "could not start the Calculation Pad split ratio writer: {error}"
            ));
        }
        Ok((receiver, token))
    }

    pub fn begin_calculation_pad_completion_read(
        &self,
        settings_path: String,
    ) -> Result<
        Receiver<
            Result<
                crate::settings::CalculationPadCompletionSnapshot,
                crate::settings::CalculationPadCompletionError,
            >,
        >,
        String,
    > {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(Settings::calculation_pad_completion_snapshot(&settings_path));
        })
        .map_err(|error| {
            format!("could not start the Calculation Pad completion reader: {error}")
        })?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_completion_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadCompletionSnapshot,
        desired: crate::settings::CalculationPadCompletion,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<
        (
            Receiver<
                Result<
                    crate::settings::CalculationPadCompletionAcknowledgement,
                    crate::settings::CalculationPadCompletionError,
                >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_completion_cancellable(
                std::path::Path::new(&settings_path),
                &baseline,
                desired,
                &worker_token,
                || current(),
            );
            let failure = result
                .as_ref()
                .err()
                .filter(|error| {
                    !matches!(
                        error,
                        crate::settings::CalculationPadCompletionError::Canceled
                    )
                })
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!(
                "could not start the Calculation Pad completion writer: {error}"
            ));
        }
        Ok((receiver, token))
    }

    pub fn begin_calculation_pad_auto_close_delimiters_read(
        &self,
        settings_path: String,
    ) -> Result<
        Receiver<
            Result<
                crate::settings::CalculationPadAutoCloseDelimitersSnapshot,
                crate::settings::CalculationPadAutoCloseDelimitersError,
            >,
        >,
        String,
    > {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let _ = sender.send(
                Settings::calculation_pad_auto_close_delimiters_snapshot(&settings_path),
            );
        })
        .map_err(|error| {
            format!("could not start the Calculation Pad auto-close delimiters reader: {error}")
        })?;
        Ok(receiver)
    }

    pub fn begin_calculation_pad_auto_close_delimiters_save(
        &self,
        settings_path: String,
        baseline: crate::settings::CalculationPadAutoCloseDelimitersSnapshot,
        desired: crate::settings::CalculationPadAutoCloseDelimiters,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<
        (
            Receiver<
                Result<
                    crate::settings::CalculationPadAutoCloseDelimitersAcknowledgement,
                    crate::settings::CalculationPadAutoCloseDelimitersError,
                >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_calculation_pad_auto_close_delimiters_cancellable(
                std::path::Path::new(&settings_path),
                &baseline,
                desired,
                &worker_token,
                || current(),
            );
            let failure = result
                .as_ref()
                .err()
                .filter(|error| {
                    !matches!(
                        error,
                        crate::settings::CalculationPadAutoCloseDelimitersError::Canceled
                    )
                })
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending.remove(&token.id());
            return Err(format!(
                "could not start the Calculation Pad auto-close delimiters writer: {error}"
            ));
        }
        Ok((receiver, token))
    }

    pub fn begin_multi_manager_paths_save(
        &self, settings_path: String, baseline: crate::settings::MultiManagerPathsSnapshot,
        desired: crate::settings::MultiManagerPaths, current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(Receiver<Result<crate::settings::MultiManagerPathsAcknowledgement, crate::settings::MultiManagerPathsError>>, SettingsBooleanSaveToken), String> {
        self.begin_multi_manager_save_scoped(settings_path, baseline, desired, None, None, None, None, None, None, None, None, current)
    }

    pub fn begin_multi_manager_settings_save(
        &self, settings_path: String, baseline: crate::settings::MultiManagerPathsSnapshot,
        desired: crate::settings::MultiManagerPaths, auto_reconnect_on_load: bool,
        ignore_launcher_capture: bool,
        runtime_enabled: bool,
        hotkey_poll_ms: u64,
        auto_save: bool,
        save_on_exit: bool,
        hide_launcher_before_toggle: bool,
        diagnostics: crate::settings::MultiManagerDiagnostics,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(Receiver<Result<crate::settings::MultiManagerPathsAcknowledgement, crate::settings::MultiManagerPathsError>>, SettingsBooleanSaveToken), String> {
        self.begin_multi_manager_save_scoped(
            settings_path, baseline, desired, Some(auto_reconnect_on_load), Some(ignore_launcher_capture), Some(runtime_enabled), Some(hotkey_poll_ms), Some(auto_save), Some(save_on_exit), Some(hide_launcher_before_toggle), Some(diagnostics), current,
        )
    }

    fn begin_multi_manager_save_scoped(
        &self, settings_path: String, baseline: crate::settings::MultiManagerPathsSnapshot,
        desired: crate::settings::MultiManagerPaths, auto_reconnect_on_load: Option<bool>,
        ignore_launcher_capture: Option<bool>,
        runtime_enabled: Option<bool>,
        hotkey_poll_ms: Option<u64>,
        auto_save: Option<bool>,
        save_on_exit: Option<bool>,
        hide_launcher_before_toggle: Option<bool>,
        diagnostics: Option<crate::settings::MultiManagerDiagnostics>,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(Receiver<Result<crate::settings::MultiManagerPathsAcknowledgement, crate::settings::MultiManagerPathsError>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone(); let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_multi_manager_paths_cancellable(std::path::Path::new(&settings_path), &baseline, &desired, auto_reconnect_on_load, ignore_launcher_capture, runtime_enabled, hotkey_poll_ms, auto_save, save_on_exit, hide_launcher_before_toggle, diagnostics, &worker_token, || current());
            let failure = result.as_ref().err().filter(|error| !matches!(error, crate::settings::MultiManagerPathsError::Canceled)).map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure); let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start the MultiManager paths writer: {error}"));
        }
        Ok((receiver, token))
    }

    pub fn begin_omni_preferences_save(&self, settings_path: String, baseline: crate::settings::OmniPreferencesSnapshot, desired: crate::plugins::omni_search::OmniSearchSettings)
        -> Result<(Receiver<anyhow::Result<crate::settings::OmniPreferencesAcknowledgement>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_omni_preferences_cancellable(std::path::Path::new(&settings_path), &baseline, &desired, &worker_token);
            let failure = result.as_ref().err().filter(|_| !worker_token.is_canceled()).map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start the Omni Search preference writer: {error}"));
        }
        Ok((receiver, token))
    }

    /// Register a cancellable multi-field Settings transaction under the same shutdown owner.
    pub fn begin_scoped_preferences_save(&self, settings_path: String, changes: Vec<crate::settings::ScopedSettingChange>)
        -> Result<(Receiver<Result<crate::settings::ScopedSettingsAcknowledgement, crate::settings::ScopedSettingsError>>, SettingsBooleanSaveToken), String> {
        self.begin_checked_preferences_save(move |token| {
            Settings::save_scoped_preferences_cancellable(std::path::Path::new(&settings_path), &changes, token)
        })
    }

    pub fn begin_main_preferences_save(
        &self,
        settings_path: String,
        changes: Vec<crate::settings::ScopedSettingChange>,
        omni: Option<(crate::settings::OmniPreferencesSnapshot, crate::plugins::omni_search::OmniSearchSettings)>,
        screenshot: Option<(crate::settings::ScreenshotPreferencesSnapshot, crate::plugins::screenshot::ScreenshotPluginSettings)>,
    ) -> Result<(Receiver<Result<crate::settings::MainPreferencesAcknowledgement, crate::settings::ScopedSettingsError>>, SettingsBooleanSaveToken), String> {
        self.begin_checked_preferences_save(move |token| {
            Settings::save_main_preferences_cancellable(
                std::path::Path::new(&settings_path), &changes, omni.as_ref(), screenshot.as_ref(), token,
            )
        })
    }

    fn begin_checked_preferences_save<T: Send + 'static>(
        &self,
        save: impl FnOnce(&SettingsBooleanSaveToken) -> Result<T, crate::settings::ScopedSettingsError> + Send + 'static,
    ) -> Result<(Receiver<Result<T, crate::settings::ScopedSettingsError>>, SettingsBooleanSaveToken), String> {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = save(&worker_token);
            let failure = result.as_ref().err().filter(|error| !matches!(error, crate::settings::ScopedSettingsError::Cancelled)).map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).boolean_preference_pending.remove(&token.id());
            return Err(format!("could not start the Settings preference writer: {error}"));
        }
        Ok((receiver, token))
    }

    pub fn begin_screenshot_preferences_read(
        &self,
        settings_path: String,
    ) -> Result<
        Receiver<
            Result<
                crate::settings::ScreenshotPreferencesSnapshot,
                crate::settings::ScreenshotPreferencesError,
            >,
        >,
        String,
    > {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let result = Settings::screenshot_preferences_snapshot(&settings_path);
            let _ = sender.send(result);
        })
        .map_err(|error| format!("could not start the Screenshot Settings reader: {error}"))?;
        Ok(receiver)
    }

    pub fn begin_screenshot_preferences_save(
        &self,
        settings_path: String,
        baseline: crate::settings::ScreenshotPreferencesSnapshot,
        desired: crate::plugins::screenshot::ScreenshotPluginSettings,
    ) -> Result<
        (
            Receiver<
                Result<
                    crate::settings::ScreenshotPreferencesAcknowledgement,
                    crate::settings::ScreenshotPreferencesError,
                >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_screenshot_preferences_cancellable(
                std::path::Path::new(&settings_path),
                &baseline,
                &desired,
                &worker_token,
            );
            let failure = result
                .as_ref()
                .err()
                .filter(|error| {
                    !matches!(
                        error,
                        crate::settings::ScreenshotPreferencesError::Cancelled
                    )
                })
                .map(ToString::to_string);
            registry.complete_preference_token(worker_token.id(), failure);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending
                .remove(&token.id());
            return Err(format!(
                "could not start the Screenshot Settings writer: {error}"
            ));
        }
        Ok((receiver, token))
    }

    /// Read a Boolean preference on a registered Settings worker.
    /// The caller owns the typed receipt and keeps any admission it needs
    /// until this receiver settles.
    pub fn begin_boolean_preference_read(
        &self,
        settings_path: String,
        preference: SettingsBooleanPreference,
    ) -> Result<Receiver<Result<bool, String>>, String> {
        let (sender, receiver) = mpsc::channel();
        self.spawn(move || {
            let result = Settings::read_current(&settings_path)
                .map(|settings| match preference {
                    SettingsBooleanPreference::QueryAutocomplete => settings.query_autocomplete,
                    SettingsBooleanPreference::ShowExamples => settings.show_examples,
                    SettingsBooleanPreference::CalculationPadRememberSource => settings.calculation_pad_remember_source,
                })
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        })
        .map_err(|error| format!("could not start the Settings baseline reader: {error}"))?;
        Ok(receiver)
    }

    /// Save one closed Boolean preference on the shared Settings writer
    /// registry. The returned receiver carries the terminal store
    /// acknowledgement to the owning frontend.
    pub fn begin_boolean_preference_save(
        &self,
        settings_path: String,
        request: crate::settings::SettingsBooleanSaveRequest,
    ) -> Result<
        (
            Receiver<
            Result<
                crate::settings::SettingsBooleanSaveAcknowledgement,
                crate::settings::SettingsBooleanSaveError,
            >,
            >,
            SettingsBooleanSaveToken,
        ),
        String,
    > {
        let token = self.reserve_preference_token()?;
        let (sender, receiver) = mpsc::channel();
        let registry = self.clone();
        let worker_token = token.clone();
        if let Err(error) = self.spawn(move || {
            let result = Settings::save_boolean_preference_checked_cancellable(
                &settings_path,
                request,
                &worker_token,
            );
            registry.complete_boolean_preference_save(worker_token.id(), &result);
            let _ = sender.send(result);
        }) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .boolean_preference_pending
                .remove(&token.id());
            return Err(format!("could not start the Settings preference writer: {error}"));
        }
        Ok((receiver, token))
    }

    fn complete_boolean_preference_save(
        &self,
        request_id: u64,
        result: &Result<
            crate::settings::SettingsBooleanSaveAcknowledgement,
            crate::settings::SettingsBooleanSaveError,
        >,
    ) {
        let failure = result.as_ref().err()
            .filter(|error| !matches!(error, crate::settings::SettingsBooleanSaveError::Cancelled))
            .map(ToString::to_string);
        self.complete_preference_token(request_id, failure);
    }

    pub fn acknowledge_boolean_preference_save(&self, request_id: u64) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .boolean_preference_failures
            .remove(&request_id);
    }

    pub fn reverse_restart_preflight(&self) -> Result<(), String> {
        let state = self
            .0
            .lock()
            .map_err(|_| "settings writer registry is unavailable".to_owned())?;
        if !state.accepting {
            return Err("settings writer admission is already closed".to_owned());
        }
        if state.utility_sizes_worker_active
            || state.utility_presentations_worker_active
            || !state.utility_sizes_pending.is_empty()
            || !state.utility_sizes_failed.is_empty()
            || !state.utility_presentations_pending.is_empty()
            || !state.utility_presentations_failed.is_empty()
        {
            return Err("a Settings geometry or presentation write is pending or failed".to_owned());
        }
        if !state.shutdown_worker_panics.is_empty()
            || !state.shutdown_close_preference_failures.is_empty()
            || !state.shutdown_final_utility_size_enqueue_failures.is_empty()
            || !state.utility_sizes_shutdown_failures.is_empty()
            || !state.utility_presentations_shutdown_failures.is_empty()
        {
            return Err("a previous Settings writer failed and requires recovery".to_owned());
        }
        Ok(())
    }

    pub(crate) fn queue_utility_presentation(
        &self,
        path: String,
        key: UtilityToolKey,
        value: RememberedPresentation,
    ) -> Result<u64, String> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.accepting {
            return Err(
                "utility presentation updates are closed because the launcher is shutting down"
                    .into(),
            );
        }
        if state
            .utility_presentations_path
            .as_ref()
            .is_some_and(|bound| bound != &path)
        {
            return Err(
                "utility presentation writer is already bound to a different settings file".into(),
            );
        }
        state
            .utility_presentations_path
            .get_or_insert_with(|| path.clone());
        let revision = state
            .utility_presentations_next_revision
            .get(&key)
            .copied()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| "utility presentation revision counter is exhausted".to_owned())?;
        state
            .utility_presentations_next_revision
            .insert(key, revision);
        state.utility_presentations_latest.insert(key, revision);
        state
            .utility_presentations_pending
            .insert(key, (revision, value));
        state.utility_presentations_failed.remove(&key);
        state.utility_presentations_errors.remove(&key);
        if !state.utility_presentations_worker_active {
            state.utility_presentations_worker_active = true;
            let registry = self.clone();
            let worker = thread::Builder::new()
                .name("utility-presentation-settings-save".into())
                .spawn(move || registry.drain_utility_presentations(path))
                .map_err(|error| {
                    state.utility_presentations_worker_active = false;
                    let message = format!("failed to start utility presentation writer: {error}");
                    state
                        .utility_presentations_errors
                        .insert(key, (revision, message.clone()));
                    message
                })?;
            state.workers.push(worker);
        }
        drop(state);
        self.reap_finished();
        Ok(revision)
    }

    pub(crate) fn drain_utility_presentation_acks(
        &self,
    ) -> Vec<(UtilityToolKey, u64, RememberedPresentation)> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let acks = std::mem::take(&mut state.utility_presentations_acks);
        let mut result = acks
            .into_iter()
            .filter_map(|(key, (revision, value))| {
                (state.utility_presentations_latest.get(&key) == Some(&revision))
                    .then_some((key, revision, value))
            })
            .collect::<Vec<_>>();
        result.sort_by_key(|entry| entry.0);
        result
    }

    pub(crate) fn utility_presentation_failure(
        &self,
        key: UtilityToolKey,
    ) -> Option<(u64, String)> {
        let state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (revision, error) = state.utility_presentations_errors.get(&key)?;
        (state.utility_presentations_latest.get(&key) == Some(revision))
            .then(|| (*revision, error.clone()))
    }

    fn drain_utility_presentations(&self, path: String) {
        loop {
            let batch = {
                let mut state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.utility_presentations_pending.is_empty() {
                    state.utility_presentations_worker_active = false;
                    return;
                }
                std::mem::take(&mut state.utility_presentations_pending)
            };
            for (key, (revision, value)) in batch {
                #[cfg(test)]
                {
                    let hook = self
                        .0
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .utility_presentation_before_write_hook
                        .clone();
                    if let Some(hook) = hook {
                        hook(key, revision);
                    }
                }
                let result = persist_presentation(&path, key, value);
                let mut state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.utility_presentations_latest.get(&key) != Some(&revision) {
                    continue;
                }
                match result {
                    Ok(()) => {
                        state
                            .utility_presentations_acks
                            .insert(key, (revision, value));
                        state.utility_presentations_errors.remove(&key);
                    }
                    Err(error) => {
                        state
                            .utility_presentations_failed
                            .insert(key, (revision, value));
                        state
                            .utility_presentations_errors
                            .insert(key, (revision, format!("{error:#}")));
                    }
                }
            }
        }
    }

    #[cfg(test)]
    fn set_utility_presentation_before_write_hook(
        &self,
        hook: Arc<dyn Fn(UtilityToolKey, u64) + Send + Sync>,
    ) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .utility_presentation_before_write_hook = Some(hook);
    }

    #[cfg(test)]
    pub(crate) fn utility_presentation_shutdown_failures(
        &self,
    ) -> Vec<(UtilityToolKey, u64, String)> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .utility_presentations_shutdown_failures
            .clone()
    }

    pub(crate) fn spawn(&self, run: impl FnOnce() + Send + 'static) -> Result<(), std::io::Error> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.accepting {
            return Err(std::io::Error::other("launcher is shutting down"));
        }
        let worker = thread::Builder::new()
            .name("settings-save-transaction".into())
            .spawn(run)?;
        state.workers.push(worker);
        drop(state);
        self.reap_finished();
        Ok(())
    }

    /// Coalesce one newest accepted size mutation per stable tool key. The
    /// single tracked worker drains these alongside ordinary settings writes.
    pub(crate) fn queue_utility_size_mutation(
        &self,
        settings_path: String,
        key: UtilityToolKey,
        mutation: UtilitySizeMutation,
    ) -> Result<UtilitySizeRevision, String> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.accepting {
            return Err(
                "utility size updates are closed because the launcher is shutting down".into(),
            );
        }
        bind_utility_settings_path(&mut state, &settings_path)?;
        let revision = next_utility_size_revision(&mut state, key)?;
        let mut mutation = mutation;
        if let Some(failed) = state.utility_sizes_failed.remove(&key) {
            mutation = failed.mutation.followed_by(mutation);
        }
        if let Some(pending) = state.utility_sizes_pending.remove(&key) {
            mutation = pending.mutation.followed_by(mutation);
        }
        state.utility_sizes_latest_revision.insert(key, revision);
        state
            .utility_sizes_pending
            .insert(key, PendingUtilitySizeMutation { revision, mutation });
        state.utility_sizes_failed.remove(&key);
        state.utility_sizes_errors.remove(&key);
        if !state.utility_sizes_worker_active {
            state.utility_sizes_worker_active = true;
            let registry = self.clone();
            let worker = thread::Builder::new()
                .name("utility-size-settings-save".into())
                .spawn(move || registry.drain_utility_size_mutations(settings_path))
                .map_err(|error| {
                    state.utility_sizes_worker_active = false;
                    let message = format!("failed to start utility size settings writer: {error}");
                    state
                        .utility_sizes_errors
                        .insert(key, (revision, message.clone()));
                    message
                })?;
            state.workers.push(worker);
        }
        drop(state);
        self.reap_finished();
        Ok(revision)
    }

    /// Retry retained failures after an explicit user action or later
    /// controlled size event. This never starts a per-frame retry loop.
    pub(crate) fn retry_utility_size_mutations(&self, settings_path: String) -> Result<(), String> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.accepting {
            return Err(
                "utility size updates are closed because the launcher is shutting down".into(),
            );
        }
        if state.utility_sizes_pending.is_empty() && state.utility_sizes_failed.is_empty() {
            return Ok(());
        }
        bind_utility_settings_path(&mut state, &settings_path)?;
        let failed = std::mem::take(&mut state.utility_sizes_failed);
        for (key, mutation) in failed {
            state.utility_sizes_pending.entry(key).or_insert(mutation);
            if state.utility_sizes_latest_revision.get(&key) == Some(&mutation.revision) {
                state.utility_sizes_errors.remove(&key);
            }
        }
        if state.utility_sizes_worker_active {
            return Ok(());
        }
        if state.utility_sizes_pending.is_empty() {
            return Ok(());
        }
        state.utility_sizes_worker_active = true;
        let registry = self.clone();
        let worker = thread::Builder::new()
            .name("utility-size-settings-save".into())
            .spawn(move || registry.drain_utility_size_mutations(settings_path))
            .map_err(|error| {
                state.utility_sizes_worker_active = false;
                let message = format!("failed to start utility size settings retry: {error}");
                let pending_revisions: Vec<_> = state
                    .utility_sizes_pending
                    .iter()
                    .map(|(key, pending)| (*key, pending.revision))
                    .collect();
                for (key, revision) in pending_revisions {
                    state
                        .utility_sizes_errors
                        .insert(key, (revision, message.clone()));
                }
                message
            })?;
        state.workers.push(worker);
        drop(state);
        self.reap_finished();
        Ok(())
    }

    pub(crate) fn utility_size_write_error(&self, key: UtilityToolKey) -> Option<String> {
        self.utility_size_write_failure(key).map(|(_, error)| error)
    }

    pub(crate) fn utility_size_write_failure(
        &self,
        key: UtilityToolKey,
    ) -> Option<(UtilitySizeRevision, String)> {
        let state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (revision, error) = state.utility_sizes_errors.get(&key)?;
        (state.utility_sizes_latest_revision.get(&key) == Some(revision))
            .then(|| (*revision, error.clone()))
    }

    pub(crate) fn utility_size_latest_revision(
        &self,
        key: UtilityToolKey,
    ) -> Option<UtilitySizeRevision> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .utility_sizes_latest_revision
            .get(&key)
            .copied()
    }

    /// Take only successful acknowledgements that still match each key's
    /// latest requested revision. An older in-flight write cannot publish over
    /// a newer queued size.
    pub(crate) fn drain_utility_size_acknowledgements(&self) -> Vec<UtilitySizeAcknowledgement> {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut acknowledgements = std::mem::take(&mut state.utility_sizes_acknowledgements)
            .into_values()
            .filter(|acknowledgement| {
                state
                    .utility_sizes_latest_revision
                    .get(&acknowledgement.key)
                    == Some(&acknowledgement.revision)
            })
            .collect::<Vec<_>>();
        acknowledgements.sort_by_key(|acknowledgement| acknowledgement.key);
        acknowledgements
    }

    pub(crate) fn utility_size_shutdown_failures(&self) -> Vec<UtilitySizeShutdownFailure> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .utility_sizes_shutdown_failures
            .clone()
    }

    #[cfg(test)]
    fn utility_size_writer_active(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .utility_sizes_worker_active
    }

    #[cfg(test)]
    pub(crate) fn set_utility_size_before_write_hook(
        &self,
        hook: Arc<dyn Fn(UtilityToolKey, UtilitySizeRevision) + Send + Sync>,
    ) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .utility_size_before_write_hook = Some(hook);
    }

    fn drain_utility_size_mutations(&self, settings_path: String) {
        loop {
            let batch = {
                let mut state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.utility_sizes_pending.is_empty() {
                    state.utility_sizes_worker_active = false;
                    return;
                }
                std::mem::take(&mut state.utility_sizes_pending)
            };

            for (key, pending) in batch {
                #[cfg(test)]
                {
                    let hook = self
                        .0
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .utility_size_before_write_hook
                        .clone();
                    if let Some(hook) = hook {
                        hook(key, pending.revision);
                    }
                }
                let result = persist_mutation(&settings_path, key, pending.mutation);
                let mut state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match result {
                    Ok((preference, native_geometry)) => {
                        if state.utility_sizes_latest_revision.get(&key) == Some(&pending.revision)
                        {
                            state.utility_sizes_acknowledgements.insert(
                                key,
                                UtilitySizeAcknowledgement {
                                    key,
                                    revision: pending.revision,
                                    preference,
                                    native_geometry,
                                    affects_size: pending.mutation.affects_size(),
                                },
                            );
                            if state
                                .utility_sizes_errors
                                .get(&key)
                                .is_some_and(|(revision, _)| *revision <= pending.revision)
                            {
                                state.utility_sizes_errors.remove(&key);
                            }
                        }
                    }
                    Err(error) => {
                        // Keep the failed intent separately so the worker
                        // cannot spin on it. A new event replaces it; retry
                        // explicitly moves it back to the pending queue.
                        if let Some(newer_pending) = state.utility_sizes_pending.get_mut(&key) {
                            // A later component write can recover a failed
                            // in-flight write. Carry forward any unaffected
                            // component from that failed intent.
                            newer_pending.mutation =
                                pending.mutation.followed_by(newer_pending.mutation);
                        } else if state.utility_sizes_latest_revision.get(&key)
                            == Some(&pending.revision)
                        {
                            state.utility_sizes_failed.insert(key, pending);
                            state
                                .utility_sizes_errors
                                .insert(key, (pending.revision, format!("{error:#}")));
                        }
                    }
                }
            }
        }
    }

    fn reap_finished(&self) {
        let mut panics = Vec::new();
        let mut panic_payloads = Vec::new();
        {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut index = 0;
            while index < state.workers.len() {
                if state.workers[index].is_finished() {
                    // Join only completed workers while holding the registry
                    // lock so checked shutdown cannot miss a panic between
                    // handle removal and receipt publication.
                    let worker = state.workers.swap_remove(index);
                    if let Err(payload) = worker.join() {
                        let message = worker_panic_message(payload.as_ref());
                        state.shutdown_worker_panics.push(message.clone());
                        panics.push(message);
                        // Panic payloads are arbitrary user values. Keep them
                        // alive until after the registry lock is released, so
                        // their destructors can safely re-enter this registry.
                        panic_payloads.push(payload);
                    }
                } else {
                    index += 1;
                }
            }
        }
        drop(panic_payloads);
        for message in panics {
            tracing::error!(panic = %message, "settings save worker panicked");
        }
    }

    fn record_close_preference_failure(&self, error: impl Into<String>) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .shutdown_close_preference_failures
            .push(error.into());
    }

    fn record_final_utility_size_enqueue_failure(
        &self,
        key: UtilityToolKey,
        error: impl Into<String>,
    ) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .shutdown_final_utility_size_enqueue_failures
            .push((key, error.into()));
    }

    pub fn begin_shutdown(&self) {
        let pending = {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.accepting = false;
            state
                .boolean_preference_pending
                .values()
                .cloned()
                .collect::<Vec<_>>()
        };
        for token in pending {
            token.request_cancel();
        }
    }

    pub fn join_all(&self) {
        let _ = self.join_all_checked();
    }

    pub fn join_all_checked(&self) -> SettingsSaveShutdownReceipt {
        // Cloned registries can request final drain concurrently. Keep a
        // second caller from observing an empty handle list while the first
        // caller is still joining the removed workers.
        let serialized_join = self
            .1
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.begin_shutdown();
        let workers = {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut state.workers)
        };
        let mut panic_payloads = Vec::new();
        let mut panics = Vec::new();
        for worker in workers {
            if let Err(payload) = worker.join() {
                let message = worker_panic_message(payload.as_ref());
                self.0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .shutdown_worker_panics
                    .push(message.clone());
                panics.push(message);
                // Defer arbitrary payload destruction until both registry
                // locks are released. The failure string is already visible
                // to any concurrent checked-join caller.
                panic_payloads.push(payload);
            }
        }

        let failures = {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut unresolved = HashMap::<UtilityToolKey, PendingUtilitySizeMutation>::new();
            for (key, pending) in state
                .utility_sizes_pending
                .iter()
                .chain(state.utility_sizes_failed.iter())
            {
                unresolved
                    .entry(*key)
                    .and_modify(|current| {
                        if current.revision < pending.revision {
                            *current = *pending;
                        }
                    })
                    .or_insert(*pending);
            }
            let mut failures = unresolved
                .into_iter()
                .map(|(key, pending)| {
                    let error = state
                        .utility_sizes_errors
                        .get(&key)
                        .filter(|(revision, _)| *revision == pending.revision)
                        .map(|(_, error)| error.clone())
                        .unwrap_or_else(|| {
                            "accepted utility size was not persisted before shutdown".into()
                        });
                    UtilitySizeShutdownFailure {
                        key,
                        revision: pending.revision,
                        error,
                    }
                })
                .collect::<Vec<_>>();
            failures.sort_by_key(|failure| failure.key);
            state.utility_sizes_shutdown_failures = failures.clone();
            failures
        };
        for failure in &failures {
            tracing::error!(
                key = failure.key.as_str(),
                revision = failure.revision.0,
                error = %failure.error,
                "utility size preference remains unsaved at shutdown"
            );
        }
        let presentation_failures = {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut unresolved = HashMap::new();
            for (key, (revision, _)) in state
                .utility_presentations_pending
                .iter()
                .chain(state.utility_presentations_failed.iter())
            {
                if state.utility_presentations_latest.get(key) == Some(revision) {
                    let error = state
                        .utility_presentations_errors
                        .get(key)
                        .filter(|(failed_revision, _)| failed_revision == revision)
                        .map(|(_, error)| error.clone())
                        .unwrap_or_else(|| {
                            "accepted utility presentation was not persisted before shutdown".into()
                        });
                    unresolved.insert(*key, (*revision, error));
                }
            }
            let mut failures = unresolved
                .into_iter()
                .map(|(key, (revision, error))| (key, revision, error))
                .collect::<Vec<_>>();
            failures.sort_by_key(|failure| failure.0);
            state.utility_presentations_shutdown_failures = failures.clone();
            failures
        };
        for (key, revision, error) in presentation_failures {
            tracing::error!(tool = key.as_str(), revision, %error, "utility presentation remains unsaved at shutdown");
        }

        let boolean_preference_failures = {
            let mut state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut failures = state
                .boolean_preference_failures
                .iter()
                .map(|(request_id, error)| (*request_id, error.clone()))
                .collect::<Vec<_>>();
            failures.sort_by_key(|(request_id, _)| *request_id);
            state.boolean_preference_shutdown_failures = failures.clone();
            failures
        };
        for (request_id, error) in &boolean_preference_failures {
            tracing::error!(request_id, %error, "Settings Boolean preference write did not complete successfully at shutdown");
        }

        let receipt = {
            let state = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            SettingsSaveShutdownReceipt {
                utility_size_failures: state.utility_sizes_shutdown_failures.clone(),
                utility_presentation_failures: state
                    .utility_presentations_shutdown_failures
                    .clone(),
                boolean_preference_failures: state
                    .boolean_preference_shutdown_failures
                    .clone(),
                worker_panics: state.shutdown_worker_panics.clone(),
                close_preference_failures: state.shutdown_close_preference_failures.clone(),
                final_utility_size_enqueue_failures: state
                    .shutdown_final_utility_size_enqueue_failures
                    .clone(),
            }
        };
        drop(serialized_join);
        for message in panics {
            tracing::error!(panic = %message, "settings save worker panicked during shutdown");
        }
        drop(panic_payloads);
        receipt
    }
}

pub(crate) fn report_final_utility_size_enqueue_failures(
    workers: &SettingsSaveWorkerRegistry,
    failures: Vec<(UtilityToolKey, String)>,
) {
    for (key, error) in failures {
        tracing::error!(tool = key.as_str(), %error, "could not queue final utility window size before shutdown");
        workers.record_final_utility_size_enqueue_failure(key, error);
    }
}

pub(crate) struct PendingSettingsSave {
    receiver: Receiver<SettingsSaveWorkerMessage>,
    shutdown_preferences: Arc<Mutex<ShutdownPreferencesSlot>>,
    cancel_requested: Arc<std::sync::atomic::AtomicBool>,
}

struct SettingsSaveWorkerResult {
    source: SettingsSaveSource,
    result: Result<SettingsSaveCompletion, String>,
    reconciliation_required: bool,
}

enum SettingsSaveWorkerMessage {
    ReconciliationRequired {
        source: SettingsSaveSource,
        message: String,
    },
    Completed(Box<SettingsSaveWorkerResult>),
}

#[derive(Debug)]
struct SettingsSaveCompletion {
    settings: Settings,
    warning: Option<String>,
}

impl PendingSettingsSave {
    fn defer_shutdown_preferences(&self, preferences: LauncherClosePreferences) -> bool {
        let mut slot = self
            .shutdown_preferences
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.complete {
            true
        } else {
            slot.preferences = Some(preferences);
            false
        }
    }

    fn request_cancel(&self) {
        self.cancel_requested
            .store(true, std::sync::atomic::Ordering::Release);
    }
}

impl LauncherApp {
    pub fn install_settings_save_worker_registry(&mut self, workers: SettingsSaveWorkerRegistry) {
        self.utility_dialog_size_manager
            .rebind(self.settings_path.clone(), workers.clone());
        self.utility_presentation_manager
            .rebind(self.settings_path.clone(), workers.clone());
        self.settings_save_workers = workers.clone();
    }

    pub(crate) fn settings_save_pending(&self) -> bool {
        self.pending_settings_save.is_some() || self.settings_save_reconciliation_required
    }

    pub(crate) fn settings_save_reconciliation_required(&self) -> bool {
        self.settings_save_reconciliation_required
    }

    pub(crate) fn begin_settings_save(
        &mut self,
        context: &egui::Context,
        intent: SettingsSaveIntent,
    ) {
        self.begin_settings_save_with_prepare(context, intent, |settings| {
            crate::hotkey::reconfiguration::prepare_hotkey_reconfiguration(settings)
        });
    }

    pub(crate) fn request_calculation_pad_recovery_preference_save(
        &mut self,
        context: &egui::Context,
        enabled: bool,
    ) {
        self.pending_calculation_pad_recovery_preference = Some(enabled);
        self.start_pending_calculation_pad_recovery_preference_save(context);
    }

    pub(crate) fn request_programmer_inspector_preference_save(
        &mut self,
        context: &egui::Context,
        preferences: crate::settings::ProgrammerInspectorPreferences,
    ) {
        self.pending_programmer_inspector_preference = Some(preferences);
        self.start_pending_programmer_inspector_preference_save(context);
    }

    pub(crate) fn request_calculation_pad_display_preference_save(
        &mut self,
        context: &egui::Context,
        preferences: crate::settings::CalculationPadDisplayPreferences,
    ) {
        self.calculation_pad_display_unacknowledged = true;
        self.pending_calculation_pad_display_preference = Some(preferences);
        self.start_pending_calculation_pad_display_preference_save(context);
    }

    fn start_pending_calculation_pad_display_preference_save(&mut self, context: &egui::Context) {
        if self.settings_save_pending() {
            return;
        }
        let Some(preferences) = self.pending_calculation_pad_display_preference.take() else {
            return;
        };
        if self
            .settings_editor
            .baseline_settings
            .calculation_pad_display
            != preferences
        {
            self.begin_settings_save(
                context,
                SettingsSaveIntent::calculation_pad_display(preferences),
            );
        } else {
            self.calculation_pad_display_unacknowledged = false;
        }
    }

    fn start_pending_programmer_inspector_preference_save(&mut self, context: &egui::Context) {
        if self.settings_save_pending() {
            return;
        }
        let Some(preferences) = self.pending_programmer_inspector_preference.take() else {
            return;
        };
        if self.settings_editor.baseline_settings.programmer_inspector == preferences {
            return;
        }
        self.begin_settings_save(
            context,
            SettingsSaveIntent::programmer_inspector(preferences),
        );
    }

    fn start_pending_calculation_pad_recovery_preference_save(&mut self, context: &egui::Context) {
        if self.settings_save_pending() {
            return;
        }
        let Some(enabled) = self.pending_calculation_pad_recovery_preference.take() else {
            return;
        };
        if self
            .settings_editor
            .baseline_settings
            .calculation_pad_remember_source
            == enabled
        {
            return;
        }
        self.begin_settings_save(
            context,
            SettingsSaveIntent::calculation_pad_recovery(enabled),
        );
    }

    fn begin_settings_save_with_prepare<F>(
        &mut self,
        context: &egui::Context,
        intent: SettingsSaveIntent,
        prepare: F,
    ) where
        F: FnOnce(
                Settings,
            ) -> Result<
                crate::hotkey::reconfiguration::HotkeyReconfigurationTicket,
                HotkeyReconfigurationError,
            > + Send
            + 'static,
    {
        if self.settings_save_pending() {
            return;
        }
        let path = self.settings_path.clone();
        let source = intent.source();
        let (sender, receiver) = mpsc::channel();
        let repaint = context.clone();
        let shutdown_preferences = Arc::new(Mutex::new(ShutdownPreferencesSlot::default()));
        let cancel_requested = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_shutdown_preferences = Arc::clone(&shutdown_preferences);
        let worker_cancel_requested = Arc::clone(&cancel_requested);
        let reconciliation_required = Arc::new(AtomicBool::new(false));
        let worker_reconciliation_required = Arc::clone(&reconciliation_required);
        let worker_settings_save_workers = self.settings_save_workers.clone();
        let worker = self.settings_save_workers.spawn(move || {
            let result = run_settings_save(
                &path,
                &intent,
                source,
                &worker_cancel_requested,
                &worker_reconciliation_required,
                &sender,
                &repaint,
                prepare,
                PREPARATION_TIMEOUT,
                TERMINAL_TIMEOUT,
                CANCELLATION_TIMEOUT,
            );
            let preferences = {
                let mut slot = worker_shutdown_preferences
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                slot.complete = true;
                slot.preferences.take()
            };
            if let Some(preferences) = preferences
                && let Err(error) = Settings::save_launcher_close_preferences(&path, &preferences)
            {
                tracing::error!(%error, "failed to persist launcher preferences during settings-save shutdown");
                worker_settings_save_workers.record_close_preference_failure(format!(
                    "failed to persist launcher preferences during settings-save shutdown: {error:#}"
                ));
            }
            let _ = sender.send(SettingsSaveWorkerMessage::Completed(Box::new(
                SettingsSaveWorkerResult {
                source,
                result,
                reconciliation_required: worker_reconciliation_required.load(
                    std::sync::atomic::Ordering::Acquire,
                ),
                },
            )));
            repaint.request_repaint();
            repaint.request_repaint_of(egui::ViewportId::ROOT);
        });
        match worker {
            Ok(()) => {
                self.pending_settings_save = Some(PendingSettingsSave {
                    receiver,
                    shutdown_preferences,
                    cancel_requested,
                });
            }
            Err(error) => {
                if source == SettingsSaveSource::ProgrammerInspector {
                    self.programmer_inspector_dialog
                        .preference_save_failed(&error.to_string());
                }
                self.report_ui_error(crate::gui::UiErrorEvent::new(
                    match source {
                        SettingsSaveSource::General => "settings_editor.save",
                        SettingsSaveSource::PluginSelection => "plugin_editor.save",
                        SettingsSaveSource::CalculationPadRecovery => {
                            "calculation_pad.recovery.preference"
                        }
                        SettingsSaveSource::CalculationPadDisplay => {
                            "calculation_pad.display.preference"
                        }
                        SettingsSaveSource::ProgrammerInspector => {
                            "programmer_inspector.preferences"
                        }
                    },
                    format!("Could not start settings save worker: {error}"),
                ));
            }
        }
    }

    pub(crate) fn drain_settings_save(&mut self, context: &egui::Context) {
        if self.pending_settings_save.is_none() {
            self.start_pending_calculation_pad_recovery_preference_save(context);
            self.start_pending_programmer_inspector_preference_save(context);
            self.start_pending_calculation_pad_display_preference_save(context);
        }
        let Some(pending) = self.pending_settings_save.as_ref() else {
            return;
        };
        let message = match pending.receiver.try_recv() {
            Ok(message) => Some(message),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(SettingsSaveWorkerMessage::Completed(
                Box::new(SettingsSaveWorkerResult {
                    source: SettingsSaveSource::General,
                    result: Err("settings save worker ended without a completion result".into()),
                    reconciliation_required: true,
                }),
            )),
        };
        let Some(message) = message else {
            return;
        };
        let result = match message {
            SettingsSaveWorkerMessage::ReconciliationRequired { source, message } => {
                self.settings_save_reconciliation_required = true;
                self.report_ui_error(crate::gui::UiErrorEvent::new(
                    match source {
                        SettingsSaveSource::General => "settings_editor.save",
                        SettingsSaveSource::PluginSelection => "plugin_editor.save",
                        SettingsSaveSource::CalculationPadRecovery => {
                            "calculation_pad.recovery.preference"
                        }
                        SettingsSaveSource::CalculationPadDisplay => {
                            "calculation_pad.display.preference"
                        }
                        SettingsSaveSource::ProgrammerInspector => {
                            "programmer_inspector.preferences"
                        }
                    },
                    message,
                ));
                return;
            }
            SettingsSaveWorkerMessage::Completed(result) => *result,
        };
        self.pending_settings_save = None;
        self.settings_save_reconciliation_required = result.reconciliation_required;
        self.settings_save_workers.reap_finished();
        match result.result {
            Ok(completion) => {
                let show_success_toast =
                    result.source == SettingsSaveSource::General && completion.warning.is_none();
                if result.source == SettingsSaveSource::CalculationPadRecovery {
                    crate::settings_editor::SettingsEditor::apply_committed_calculation_pad_preference(
                        self,
                        completion.settings.calculation_pad_remember_source,
                    );
                } else if result.source == SettingsSaveSource::ProgrammerInspector {
                    crate::settings_editor::SettingsEditor::apply_committed_programmer_inspector_preference(self, completion.settings.programmer_inspector);
                } else if result.source == SettingsSaveSource::CalculationPadDisplay {
                    crate::settings_editor::SettingsEditor::apply_committed_calculation_pad_display_preference(self, completion.settings.calculation_pad_display);
                } else {
                    crate::settings_editor::SettingsEditor::apply_saved_settings(
                        context,
                        self,
                        completion.settings,
                        show_success_toast,
                    );
                }
                if let Some(warning) = completion.warning {
                    self.report_ui_error(crate::gui::UiErrorEvent::new(
                        match result.source {
                            SettingsSaveSource::General => "settings_editor.save",
                            SettingsSaveSource::PluginSelection => "plugin_editor.save",
                            SettingsSaveSource::CalculationPadRecovery => {
                                "calculation_pad.recovery.preference"
                            }
                            SettingsSaveSource::CalculationPadDisplay => {
                                "calculation_pad.display.preference"
                            }
                            SettingsSaveSource::ProgrammerInspector => {
                                "programmer_inspector.preferences"
                            }
                        },
                        warning,
                    ));
                }
            }
            Err(message) => {
                if result.source == SettingsSaveSource::ProgrammerInspector {
                    self.programmer_inspector_dialog
                        .preference_save_failed(&message);
                }
                self.report_ui_error(crate::gui::UiErrorEvent::new(
                    match result.source {
                        SettingsSaveSource::General => "settings_editor.save",
                        SettingsSaveSource::PluginSelection => "plugin_editor.save",
                        SettingsSaveSource::CalculationPadRecovery => {
                            "calculation_pad.recovery.preference"
                        }
                        SettingsSaveSource::CalculationPadDisplay => {
                            "calculation_pad.display.preference"
                        }
                        SettingsSaveSource::ProgrammerInspector => {
                            "programmer_inspector.preferences"
                        }
                    },
                    message,
                ));
            }
        }
        self.start_pending_calculation_pad_recovery_preference_save(context);
        self.start_pending_programmer_inspector_preference_save(context);
        self.start_pending_calculation_pad_display_preference_save(context);
    }

    pub(crate) fn prepare_settings_save_shutdown(&mut self) {
        let preferences = self.settings_save_close_preferences();
        report_final_utility_size_enqueue_failures(
            &self.settings_save_workers,
            self.utility_dialog_size_manager
                .flush_released_resizes_for_shutdown(),
        );
        self.settings_save_workers.begin_shutdown();
        if let Some(pending) = self.pending_settings_save.as_ref() {
            pending.request_cancel();
            if !pending.defer_shutdown_preferences(preferences.clone()) {
                return;
            }
        }
        if let Err(error) =
            Settings::save_launcher_close_preferences(&self.settings_path, &preferences)
        {
            tracing::error!(%error, "failed to persist launcher close preferences");
            self.settings_save_workers
                .record_close_preference_failure(format!(
                    "failed to persist launcher close preferences: {error:#}"
                ));
        }
    }
}

fn run_launcher_hotkey_save<P>(
    path: &str, baseline: &crate::settings::LauncherHotkeySnapshot, desired: Option<String>,
    token: &SettingsBooleanSaveToken, reconciliation: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>, notify: &dyn Fn(),
    paste_admission: &crate::paste_sequence::admission::PasteAdmissionBridge, prepare: P,
) -> Result<LauncherHotkeySaveAcknowledgement, String>
where P: FnOnce(Settings) -> Result<crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, HotkeyReconfigurationError> {
    let observed = Settings::launcher_hotkey_snapshot(path).map_err(|error| error.to_string())?;
    if observed != *baseline { return Err("Launcher hotkey changed since this editor was opened.".into()); }
    let replacement = baseline.replacement(desired.clone()).map_err(|error| error.to_string())?;
    let mut candidate = Settings::read_current(path).map_err(|error| error.to_string())?;
    candidate.hotkey = desired;
    run_invocation_save(path, baseline, replacement, candidate, token, reconciliation, sender, notify, paste_admission,
        prepare, |path, expected, replacement, current| Settings::compare_exchange_launcher_hotkey(path, expected, replacement, current))
}

fn run_jump_save<P>(
    path: &str, baseline: &crate::settings::JumpPreferencesSnapshot, desired: crate::settings::JumpPreferences,
    token: &SettingsBooleanSaveToken, reconciliation: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>, notify: &dyn Fn(),
    paste_admission: &crate::paste_sequence::admission::PasteAdmissionBridge, prepare: P,
) -> Result<JumpSaveAcknowledgement, String>
where P: FnOnce(Settings) -> Result<crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, HotkeyReconfigurationError> {
    let observed = Settings::jump_preferences_snapshot(path).map_err(|error| error.to_string())?;
    if observed != *baseline { return Err("Jump preferences changed since this editor was opened.".into()); }
    let replacement = baseline.replacement(desired.clone()).map_err(|error| error.to_string())?;
    let mut candidate = Settings::read_current(path).map_err(|error| error.to_string())?;
    desired.apply_to(&mut candidate);
    desired.validate_for(&candidate)?;
    run_invocation_save(path, baseline, replacement, candidate, token, reconciliation, sender, notify, paste_admission,
        prepare, |path, expected, replacement, current| Settings::compare_exchange_jump_preferences(path, expected, replacement, current))
}

fn run_invocation_save<S, P>(
    path: &str, baseline: &S, replacement: S, candidate: Settings,
    token: &SettingsBooleanSaveToken, reconciliation: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>, notify: &dyn Fn(),
    paste_admission: &crate::paste_sequence::admission::PasteAdmissionBridge, prepare: P,
    exchange: impl Fn(&str, &S, &S, &dyn Fn() -> bool) -> anyhow::Result<(S, Settings)>,
) -> Result<LauncherHotkeySaveAcknowledgement<S>, String>
where P: FnOnce(Settings) -> Result<crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, HotkeyReconfigurationError> {
    run_invocation_transaction(candidate, token, reconciliation, sender, notify, paste_admission, prepare,
        |current| exchange(path, baseline, &replacement, current),
        |written| exchange(path, written, baseline, &|| true).map(|_| ()))
}

fn run_main_route_playback_save<P>(
    prepared: &crate::settings::PreparedMainRoute, route: crate::settings::MainRouteEdit,
    (before, after): (crate::settings::PlaybackChordSnapshot, crate::settings::PlaybackChordSnapshot),
    authority: Arc<()>, token: &SettingsBooleanSaveToken, reconciliation: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>, notify: &dyn Fn(),
    paste_admission: &crate::paste_sequence::admission::PasteAdmissionBridge, prepare: P,
) -> Result<LauncherHotkeySaveAcknowledgement<MainRouteReceipt>, String>
where P: FnOnce(Settings, Option<crate::hotkey::reconfiguration::JumpPreparation>,
    crate::hotkey::reconfiguration::PlaybackPreparation)
    -> Result<crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, HotkeyReconfigurationError> {
    let installed = Arc::new(std::sync::OnceLock::new());
    let scope = crate::hotkey::reconfiguration::PlaybackPreparation {
        authority, before: before.chords, after: after.chords.clone(), installed: installed.clone(),
    };
    let mut receipt = run_main_route_save(prepared, route, token, reconciliation, sender, notify,
        paste_admission, |settings, jump| prepare(settings, jump, scope))?;
    // An applied listener is irreversible here. Missing observer proof must
    // fence the editor, never roll back storage underneath a live listener.
    let Some(installation) = installed.get() else {
        reconciliation.store(true, std::sync::atomic::Ordering::Release);
        return Err("The listener applied without a playback installation receipt.".into());
    };
    receipt.snapshot.playback = Some((after, installation.clone()));
    Ok(receipt)
}

fn run_main_route_save<P>(
    prepared: &crate::settings::PreparedMainRoute, route: crate::settings::MainRouteEdit,
    token: &SettingsBooleanSaveToken, reconciliation: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>, notify: &dyn Fn(),
    paste_admission: &crate::paste_sequence::admission::PasteAdmissionBridge, prepare: P,
) -> Result<LauncherHotkeySaveAcknowledgement<MainRouteReceipt>, String>
where P: FnOnce(Settings, Option<crate::hotkey::reconfiguration::JumpPreparation>) -> Result<crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, HotkeyReconfigurationError> {
    use crate::hotkey::reconfiguration::JumpPreparation;
    use crate::settings::MainRouteEdit;
    let jump = match route {
        MainRouteEdit::Shortcut(..) => None,
        MainRouteEdit::Jump(before, _) => Some(JumpPreparation { baseline: before.values, shortcut: None }),
        MainRouteEdit::ShortcutAndJump { shortcut: (shortcut, _), jump: (before, _) } => {
            Some(JumpPreparation { baseline: before.values, shortcut: Some(shortcut) })
        }
    };
    run_invocation_transaction(prepared.settings.clone(), token, reconciliation, sender, notify, paste_admission,
        |settings| prepare(settings, jump),
        |current| {
            let installed = prepared.install(current)?;
            Ok((MainRouteReceipt { preferences: prepared.preferences.clone(), route: prepared.route.clone(), playback: None }, installed))
        },
        |_| prepared.rollback())
}

fn run_invocation_transaction<S, P>(
    candidate: Settings, token: &SettingsBooleanSaveToken, reconciliation: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>, notify: &dyn Fn(),
    paste_admission: &crate::paste_sequence::admission::PasteAdmissionBridge, prepare: P,
    install: impl FnOnce(&dyn Fn() -> bool) -> anyhow::Result<(S, Settings)>,
    rollback: impl FnOnce(&S) -> anyhow::Result<()>,
) -> Result<LauncherHotkeySaveAcknowledgement<S>, String>
where P: FnOnce(Settings) -> Result<crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, HotkeyReconfigurationError> {
    use crate::hotkey::reconfiguration::HotkeyTerminalDisposition as Disposition;
    if token.is_canceled() { return Err("Shortcut save was cancelled before preparation.".into()); }
    let mut ticket = prepare(candidate).map_err(|error| error.to_string())?;
    let cancel = |ticket: &mut crate::hotkey::reconfiguration::HotkeyReconfigurationTicket, message: &str| {
        cancel_and_resolve(ticket, SettingsSaveSource::General, reconciliation, sender, notify, CANCELLATION_TIMEOUT, message)
    };
    let prepared = match ticket.wait_prepared(PREPARATION_TIMEOUT) {
        Ok(prepared) => prepared,
        Err(error) => {
        if matches!(error, HotkeyReconfigurationError::TimedOut | HotkeyReconfigurationError::Disconnected) {
            let terminal = cancel(&mut ticket, "Hotkey preparation cancellation is awaiting confirmation.");
            reconciliation.store(!matches!(terminal, Ok(Disposition::ConfirmedNotAppliedOrRestored(_))), std::sync::atomic::Ordering::Release);
            return Err(format_resolution_error("hotkey preparation failed", error, &terminal));
        }
        return Err(format!("hotkey route preparation failed before persistence: {error}"));
        }
    };
    if prepared.request_id != ticket.request_id() {
        let terminal = cancel(&mut ticket, "Unexpected hotkey preparation acknowledgement; cancellation is awaiting confirmation.");
        reconciliation.store(!matches!(terminal, Ok(Disposition::ConfirmedNotAppliedOrRestored(_))), std::sync::atomic::Ordering::Release);
        return Err(format!("hotkey preparation acknowledged an unexpected request; {}", resolution_description(&terminal)));
    }
    if token.is_canceled() || !token.mark_waiting_for_settings() {
        let terminal = cancel(&mut ticket, "Hotkey preparation cancellation is awaiting confirmation.");
        reconciliation.store(!matches!(terminal, Ok(Disposition::ConfirmedNotAppliedOrRestored(_))), std::sync::atomic::Ordering::Release);
        return Err(format!("settings save cancelled before persistence; {}", resolution_description(&terminal)));
    }
    let committed = std::cell::Cell::new(false);
    let persisted = install(&|| {
        if committed.get() { return true; }
        if !token.begin_irrevocable_commit() { return false; }
        paste_admission.invalidate_route_policy();
        committed.set(true);
        true
    });
    let (written, settings) = match persisted {
        Ok(value) => value,
        Err(error) => {
            let terminal = cancel(&mut ticket, "Settings persistence failed; hotkey cancellation is awaiting confirmation.");
            // Runtime cancellation cannot resolve an unverified disk replacement.
            let uncertain = matches!(error.downcast_ref::<crate::settings::ScopedSettingsError>(),
                Some(crate::settings::ScopedSettingsError::CommittedUnverified(_)));
            reconciliation.store(uncertain || !matches!(terminal, Ok(Disposition::ConfirmedNotAppliedOrRestored(_))), std::sync::atomic::Ordering::Release);
            return Err(format!("settings persistence failed after preparation ({error}); {}", resolution_description(&terminal)));
        }
    };
    let terminal = match ticket.apply(settings) {
        Ok(()) => match ticket.wait_terminal_disposition(TERMINAL_TIMEOUT) {
            Ok(terminal) => Ok(terminal),
            Err(error) => {
                let terminal = cancel(&mut ticket, "Hotkey apply is awaiting an authoritative result.");
                if terminal.is_err() { reconciliation.store(true, std::sync::atomic::Ordering::Release); return Err(format_resolution_error("hotkey apply did not complete", error, &terminal)); }
                terminal
            }
        },
        Err(HotkeyApplySubmissionError::NotEnqueued(error)) => {
            let _ = ticket.cancel();
            return match rollback(&written) {
                Ok(_) => Err(format!("hotkey apply was not enqueued; prior shortcut settings restored: {error}")),
                Err(rollback) => { reconciliation.store(true, std::sync::atomic::Ordering::Release); Err(format!("hotkey apply was not enqueued ({error}); rollback failed: {rollback}")) }
            };
        }
        Err(HotkeyApplySubmissionError::AlreadyEnqueued(_)) => cancel(&mut ticket, "Hotkey Apply is awaiting an authoritative result."),
    };
    match terminal {
        Ok(Disposition::Applied(applied)) if applied.request_id == prepared.request_id && applied.generation == prepared.generation => {
            reconciliation.store(false, std::sync::atomic::Ordering::Release);
            Ok(LauncherHotkeySaveAcknowledgement { snapshot: written, applied })
        }
        Ok(Disposition::ConfirmedNotAppliedOrRestored(error)) => match rollback(&written) {
            Ok(_) => { reconciliation.store(false, std::sync::atomic::Ordering::Release); Err(format!("hotkey application failed; prior shortcut settings restored: {error}")) }
            Err(rollback) => { reconciliation.store(true, std::sync::atomic::Ordering::Release); Err(format!("hotkey application failed ({error}); rollback failed: {rollback}")) }
        },
        other => { reconciliation.store(true, std::sync::atomic::Ordering::Release); Err(format!("Hotkey runtime could not be reconciled; persisted shortcut settings were retained: {other:?}")) }
    }
}

fn run_settings_save<P>(
    path: &str,
    intent: &SettingsSaveIntent,
    source: SettingsSaveSource,
    cancel_requested: &AtomicBool,
    reconciliation_required: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>,
    repaint: &egui::Context,
    prepare: P,
    preparation_timeout: Duration,
    terminal_timeout: Duration,
    cancellation_timeout: Duration,
) -> Result<SettingsSaveCompletion, String>
where
    P: FnOnce(
        Settings,
    ) -> Result<
        crate::hotkey::reconfiguration::HotkeyReconfigurationTicket,
        HotkeyReconfigurationError,
    >,
{
    let notify = || { repaint.request_repaint(); repaint.request_repaint_of(egui::ViewportId::ROOT); };
    let mut candidate = Settings::read_current(path).map_err(|error| error.to_string())?;
    intent
        .verify_invocation_baseline(&candidate)
        .map_err(|error| error.to_string())?;
    intent.apply(&mut candidate);
    candidate.paste_sequence.validate().map_err(str::to_owned)?;
    let mut ticket = prepare(candidate).map_err(|error| error.to_string())?;
    if cancel_requested.load(std::sync::atomic::Ordering::Acquire) {
        return cancel_before_apply(
            &mut ticket,
            source,
            reconciliation_required,
            sender,
            &notify,
            cancellation_timeout,
        );
    }

    if let Err(error) = ticket.wait_prepared(preparation_timeout) {
        if !matches!(
            error,
            HotkeyReconfigurationError::TimedOut | HotkeyReconfigurationError::Disconnected
        ) {
            return Err(format!(
                "hotkey route preparation failed before persistence: {error}"
            ));
        }
        let terminal = cancel_and_resolve(
            &mut ticket,
            source,
            reconciliation_required,
            sender,
            &notify,
            cancellation_timeout,
            "Hotkey preparation cancellation is awaiting confirmation; this save remains pending.",
        );
        if !matches!(
            &terminal,
            Ok(crate::hotkey::reconfiguration::HotkeyTerminalDisposition::ConfirmedNotAppliedOrRestored(_))
        ) {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
        }
        return Err(format_resolution_error(
            "hotkey route preparation failed",
            error,
            &terminal,
        ));
    }
    if cancel_requested.load(std::sync::atomic::Ordering::Acquire) {
        return cancel_before_apply(
            &mut ticket,
            source,
            reconciliation_required,
            sender,
            &notify,
            cancellation_timeout,
        );
    }

    let mut before = None;
    let committed = match Settings::update(path, |latest| {
        intent.verify_invocation_baseline(latest)?;
        before = Some(latest.clone());
        intent.apply(latest);
        Ok(())
    }) {
        Ok(committed) => committed,
        Err(error) => {
            let terminal = cancel_and_resolve(
                &mut ticket,
                source,
                reconciliation_required,
                sender,
                &notify,
                cancellation_timeout,
                "Settings persistence failed; hotkey cancellation is awaiting confirmation.",
            );
            if !matches!(
                &terminal,
                Ok(crate::hotkey::reconfiguration::HotkeyTerminalDisposition::ConfirmedNotAppliedOrRestored(_))
            ) {
                reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            }
            return Err(format!(
                "settings persistence failed after preparation ({error}); {}",
                resolution_description(&terminal)
            ));
        }
    };
    let before = before.expect("Settings::update invokes its mutator before returning");

    match ticket.apply(committed.clone()) {
        Ok(()) => {}
        Err(HotkeyApplySubmissionError::NotEnqueued(apply_error)) => {
            // A prepared listener is dormant. Since the Apply command is
            // proven absent from the owner queue, no runtime receipt is needed
            // to restore the settings fields this transaction actually wrote.
            let _ = ticket.cancel();
            return match rollback_after_failure(
                path,
                intent,
                &before,
                &committed,
                format!("hotkey apply was not enqueued: {apply_error}"),
            ) {
                Ok(message) => {
                    reconciliation_required.store(false, std::sync::atomic::Ordering::Release);
                    Err(message)
                }
                Err(error) => {
                    reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
                    Err(error)
                }
            };
        }
        Err(HotkeyApplySubmissionError::AlreadyEnqueued(apply_error)) => {
            let terminal = cancel_and_resolve(
                &mut ticket,
                source,
                reconciliation_required,
                sender,
                &notify,
                cancellation_timeout,
                "Apply submission was already accepted; hotkey route ownership is awaiting confirmation.",
            );
            return resolve_persisted_failure(
                path,
                intent,
                &before,
                &committed,
                &ticket,
                reconciliation_required,
                format!("hotkey apply submission failed: {apply_error}"),
                terminal,
            );
        }
    }

    let terminal = match ticket.wait_terminal_disposition(terminal_timeout) {
        Ok(disposition) => Ok(disposition),
        Err(error) => {
            let terminal = cancel_and_resolve(
                &mut ticket,
                source,
                reconciliation_required,
                sender,
                &notify,
                cancellation_timeout,
                "Hotkey apply timed out; cancellation is awaiting an authoritative route result. This save remains pending.",
            );
            return resolve_persisted_failure(
                path,
                intent,
                &before,
                &committed,
                &ticket,
                reconciliation_required,
                format!("hotkey apply did not complete: {error}"),
                terminal,
            );
        }
    };

    resolve_persisted_failure(
        path,
        intent,
        &before,
        &committed,
        &ticket,
        reconciliation_required,
        "hotkey route application failed".into(),
        terminal,
    )
}

fn finish_applied(
    path: &str,
    intent: &SettingsSaveIntent,
    committed: &Settings,
    applied: AppliedHotkeyReconfiguration,
) -> SettingsSaveCompletion {
    match Settings::read_current(path) {
        Ok(mut latest) => {
            let changed_fields = intent.changed_owned_fields(&latest, committed);
            intent.overlay_applied(&mut latest, committed);
            SettingsSaveCompletion {
                settings: latest,
                warning: (!changed_fields.is_empty()).then(|| {
                    format!(
                        "The hotkey route was applied from save request {}, but later writes changed these same saved fields: {}. The acknowledged values are active until another save is confirmed.",
                        applied.request_id.get(),
                        changed_fields.join(", ")
                    )
                }),
            }
        }
        Err(error) => SettingsSaveCompletion {
            settings: committed.clone(),
            warning: Some(format!(
                "The hotkey route was applied, but the latest unrelated saved settings could not be read for GUI publication: {error}"
            )),
        },
    }
}

fn cancel_before_apply(
    ticket: &mut crate::hotkey::reconfiguration::HotkeyReconfigurationTicket,
    source: SettingsSaveSource,
    reconciliation_required: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>,
    notify: &dyn Fn(),
    timeout: Duration,
) -> Result<SettingsSaveCompletion, String> {
    use crate::hotkey::reconfiguration::HotkeyTerminalDisposition as Disposition;
    match cancel_and_resolve(
        ticket,
        source,
        reconciliation_required,
        sender,
        notify,
        timeout,
        "Hotkey preparation cancellation is awaiting confirmation; this save remains pending.",
    ) {
        Ok(Disposition::ConfirmedNotAppliedOrRestored(error)) => {
            reconciliation_required.store(false, std::sync::atomic::Ordering::Release);
            Err(format!(
                "settings save cancelled before persistence: {error}"
            ))
        }
        Ok(Disposition::Applied(applied)) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            Err(format!(
                "settings save was cancelled before persistence, but the runtime reports request {} Applied; runtime and disk need reconciliation",
                applied.request_id.get()
            ))
        }
        Ok(Disposition::RestorationUnavailable(error)) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            Err(format!(
                "settings save was cancelled before persistence, but the runtime could not confirm restoration: {error}"
            ))
        }
        Err(error) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            Err(format!(
                "settings save cancellation before persistence could not be confirmed: {error}"
            ))
        }
    }
}

fn cancel_and_resolve(
    ticket: &mut crate::hotkey::reconfiguration::HotkeyReconfigurationTicket,
    source: SettingsSaveSource,
    reconciliation_required: &AtomicBool,
    sender: &mpsc::Sender<SettingsSaveWorkerMessage>,
    notify: &dyn Fn(),
    timeout: Duration,
    pending_message: &str,
) -> Result<crate::hotkey::reconfiguration::HotkeyTerminalDisposition, HotkeyReconfigurationError> {
    if let Some(terminal) = ticket.try_terminal_disposition() {
        return terminal;
    }
    let _ = ticket.cancel();
    if let Some(terminal) = ticket.try_terminal_disposition() {
        return terminal;
    }
    match ticket.wait_terminal_disposition(timeout) {
        Ok(terminal) => Ok(terminal),
        Err(HotkeyReconfigurationError::TimedOut) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            let _ = sender.send(SettingsSaveWorkerMessage::ReconciliationRequired {
                source,
                message: pending_message.to_owned(),
            });
            notify();
            loop {
                match ticket.wait_terminal_disposition(TERMINAL_TIMEOUT) {
                    Ok(terminal) => return Ok(terminal),
                    Err(HotkeyReconfigurationError::TimedOut) => continue,
                    Err(error) => return Err(error),
                }
            }
        }
        Err(error) => Err(error),
    }
}

fn format_resolution_error(
    operation: &str,
    error: HotkeyReconfigurationError,
    terminal: &Result<
        crate::hotkey::reconfiguration::HotkeyTerminalDisposition,
        HotkeyReconfigurationError,
    >,
) -> String {
    use crate::hotkey::reconfiguration::HotkeyTerminalDisposition as Disposition;
    match terminal {
        Ok(Disposition::Applied(applied)) => format!(
            "{operation}: {error}; the runtime reports request {} Applied despite no persisted candidate",
            applied.request_id.get()
        ),
        Ok(Disposition::ConfirmedNotAppliedOrRestored(terminal)) => {
            format!("{operation}: {error}; runtime confirmed the prior route: {terminal}")
        }
        Ok(Disposition::RestorationUnavailable(terminal)) => {
            format!("{operation}: {error}; runtime could not restore its prior route: {terminal}")
        }
        Err(terminal) => {
            format!("{operation}: {error}; runtime state could not be confirmed: {terminal}")
        }
    }
}

fn resolution_description(
    terminal: &Result<
        crate::hotkey::reconfiguration::HotkeyTerminalDisposition,
        HotkeyReconfigurationError,
    >,
) -> String {
    use crate::hotkey::reconfiguration::HotkeyTerminalDisposition as Disposition;
    match terminal {
        Ok(Disposition::Applied(applied)) => format!(
            "the runtime reports request {} Applied despite persistence failure",
            applied.request_id.get()
        ),
        Ok(Disposition::ConfirmedNotAppliedOrRestored(error)) => {
            format!("the prior route was restored ({error})")
        }
        Ok(Disposition::RestorationUnavailable(error)) => {
            format!("the prior route could not be restored ({error})")
        }
        Err(error) => format!("runtime state could not be confirmed ({error})"),
    }
}

fn resolve_persisted_failure(
    path: &str,
    intent: &SettingsSaveIntent,
    before: &Settings,
    written: &Settings,
    ticket: &crate::hotkey::reconfiguration::HotkeyReconfigurationTicket,
    reconciliation_required: &AtomicBool,
    operation_error: String,
    terminal: Result<
        crate::hotkey::reconfiguration::HotkeyTerminalDisposition,
        HotkeyReconfigurationError,
    >,
) -> Result<SettingsSaveCompletion, String> {
    use crate::hotkey::reconfiguration::HotkeyTerminalDisposition as Disposition;
    match terminal {
        Ok(Disposition::Applied(applied)) if applied.request_id == ticket.request_id() => {
            reconciliation_required.store(false, std::sync::atomic::Ordering::Release);
            Ok(finish_applied(path, intent, written, applied))
        }
        Ok(Disposition::Applied(applied)) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            Err(format!(
                "{operation_error}; runtime acknowledged unexpected request {} instead of {}; persisted fields were retained for reconciliation",
                applied.request_id.get(),
                ticket.request_id().get()
            ))
        }
        Ok(Disposition::ConfirmedNotAppliedOrRestored(runtime_error)) => {
            match rollback_after_failure(path, intent, before, written, operation_error) {
                Ok(message) => {
                    reconciliation_required.store(false, std::sync::atomic::Ordering::Release);
                    Err(format!(
                        "{message}; runtime confirmed the prior route: {runtime_error}"
                    ))
                }
                Err(error) => {
                    reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
                    Err(error)
                }
            }
        }
        Ok(Disposition::RestorationUnavailable(runtime_error)) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            Err(format!(
                "{operation_error}; runtime could not confirm restoration ({runtime_error}), so persisted fields were retained for reconciliation"
            ))
        }
        Err(transport_error) => {
            reconciliation_required.store(true, std::sync::atomic::Ordering::Release);
            Err(format!(
                "{operation_error}; no authoritative hotkey terminal result arrived ({transport_error}), so persisted fields were retained for reconciliation"
            ))
        }
    }
}

fn rollback_after_failure(
    path: &str,
    intent: &SettingsSaveIntent,
    before: &Settings,
    written: &Settings,
    operation_error: String,
) -> Result<String, String> {
    let mut conflicts = Vec::new();
    let rollback = Settings::update(path, |latest| {
        conflicts = intent.rollback_owned(latest, before, written);
        Ok(())
    });
    match rollback {
        Ok(_) if conflicts.is_empty() => Ok(format!(
            "{operation_error}; persisted fields owned by this save were restored"
        )),
        Ok(_) => Err(format!(
            "{operation_error}; concurrent writes prevented rollback of owned fields: {}",
            conflicts.join(", ")
        )),
        Err(error) => Err(format!(
            "{operation_error}; restoring this save's persisted fields failed: {error}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::reconfiguration::{
        AppliedHotkeyReconfiguration, HotkeyRuntimeGeneration, HotkeyRuntimeMessage,
        PreparedHotkeyReconfiguration,
    };
    use std::path::Path;
    use std::thread::JoinHandle;
    use std::time::Instant;

    type TestSaveResult = (Result<SettingsSaveCompletion, String>, bool);

    #[test]
    fn programmer_inspector_worker_preserves_siblings_and_rejects_stale_saves() {
        use crate::settings::ProgrammerInspectorPreferences as Preferences;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut settings = serde_json::to_value(Settings::default()).unwrap();
        settings["future"] = serde_json::json!({"untouched": true});
        settings["programmer_inspector"]["future"] = serde_json::json!("keep");
        std::fs::write(&path, serde_json::to_vec(&settings).unwrap()).unwrap();
        let registry = SettingsSaveWorkerRegistry::default();
        let save = |baseline, desired, current: bool| {
            let (receiver, token) = registry.begin_programmer_inspector_save(
                path.to_string_lossy().into_owned(), baseline, desired, Arc::new(move || current),
            ).unwrap();
            let result = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            registry.acknowledge_boolean_preference_save(token.id());
            result
        };
        let original = Preferences::default();
        let chosen = Preferences { prefix: true, pad_to_width: true, grouping: 128 };
        save(original, chosen, true).unwrap();
        assert_eq!(Settings::read_current(&path).unwrap().programmer_inspector, chosen);
        let saved = std::fs::read(&path).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        assert_eq!(raw["future"], settings["future"]);
        assert_eq!(raw["programmer_inspector"]["future"], "keep");
        assert!(save(original, Preferences { grouping: 4, ..original }, true).is_err());
        assert!(save(chosen, Preferences { grouping: 129, ..chosen }, true).is_err());
        assert!(save(chosen, original, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        save(chosen, original, true).unwrap();
        assert_eq!(Settings::read_current(&path).unwrap().programmer_inspector, original);
    }

    #[test]
    fn settings_footer_playback_worker_returns_installation_and_retains_unverified_failures() {
        use crate::settings::ScopedSettingsError;
        for (failure, clean) in [
            (ScopedSettingsError::Cancelled, true),
            (ScopedSettingsError::CommittedUnverified("observer disconnected".into()), false),
        ] {
            let registry = SettingsSaveWorkerRegistry::default();
            let error = failure.clone();
            let (receiver, token) = registry.begin_main_playback_save(move |token| {
                (Err(error), token.id())
            }).unwrap();
            assert_eq!(receiver.recv_timeout(Duration::from_secs(5)).unwrap(), (Err(failure), token.id()));
            registry.begin_shutdown();
            assert_eq!(registry.join_all_checked().is_clean(), clean);
        }
    }

    #[test]
    fn retired_membership_authority_does_not_poison_worker_drain() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let registry = SettingsSaveWorkerRegistry::default();
        let (receiver, _) = registry.begin_plugin_membership_save(path.to_string_lossy().into_owned(), baseline,
            crate::settings::PluginMembershipRequest { plugin: crate::settings::StatelessPlugin::DateArithmetic.into(), enabled: false, reviewed_all_to_explicit: true }, Arc::new(|| false)).unwrap();
        assert_eq!(receiver.recv().unwrap(), Err(crate::settings::PluginMembershipError::Canceled));
        registry.begin_shutdown();
        registry.join_all_checked().ensure_clean().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn launcher_hotkey_producer_closes_before_wake_even_on_unwind() {
        let (sender, receiver) = mpsc::channel();
        let receiver = Arc::new(Mutex::new(receiver));
        let awakened = Arc::new(AtomicBool::new(false));
        let check = receiver.clone();
        let observed = awakened.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _producer = LauncherHotkeyEventProducer::<crate::settings::LauncherHotkeySnapshot> {
                sender: Some(sender),
                wake: Arc::new(move || {
                    observed.store(matches!(check.lock().unwrap().try_recv(), Err(TryRecvError::Disconnected)), std::sync::atomic::Ordering::Release);
                }),
            };
            panic!("test producer unwind");
        }));
        assert!(result.is_err());
        assert!(awakened.load(std::sync::atomic::Ordering::Acquire));
    }

    struct PanicDropGate {
        workers: SettingsSaveWorkerRegistry,
        entered: mpsc::Sender<()>,
        release: Receiver<()>,
        registry_locks_free: mpsc::Sender<bool>,
    }

    impl Drop for PanicDropGate {
        fn drop(&mut self) {
            let _ = self.entered.send(());
            let _ = self.release.recv();
            let serialized_available = self.workers.1.try_lock().is_ok();
            let state_available = self.workers.0.try_lock().is_ok();
            let _ = self
                .registry_locks_free
                .send(serialized_available && state_available);
        }
    }

    fn spawn_save<F>(
        path: String,
        intent: SettingsSaveIntent,
        source: SettingsSaveSource,
        prepare: F,
        terminal_timeout: Duration,
        cancellation_timeout: Duration,
    ) -> (
        JoinHandle<TestSaveResult>,
        Receiver<SettingsSaveWorkerMessage>,
    )
    where
        F: FnOnce(
                Settings,
            ) -> Result<
                crate::hotkey::reconfiguration::HotkeyReconfigurationTicket,
                HotkeyReconfigurationError,
            > + Send
            + 'static,
    {
        let (sender, receiver) = mpsc::channel();
        let handle = thread::spawn(move || {
            let reconciliation = AtomicBool::new(false);
            let result = run_settings_save(
                &path,
                &intent,
                source,
                &AtomicBool::new(false),
                &reconciliation,
                &sender,
                &egui::Context::default(),
                prepare,
                Duration::from_secs(2),
                terminal_timeout,
                cancellation_timeout,
            );
            (
                result,
                reconciliation.load(std::sync::atomic::Ordering::Acquire),
            )
        });
        (handle, receiver)
    }

    fn next_runtime_message(
        receiver: &crate::hotkey::reconfiguration::HotkeyReconfigurationReceiver,
    ) -> HotkeyRuntimeMessage {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match receiver.try_recv() {
                Ok(Some(message)) => return message,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
                Ok(None) => panic!("timed out waiting for hotkey request"),
                Err(error) => panic!("hotkey request receiver disconnected: {error}"),
            }
        }
    }

    fn complete_prepare(
        request: crate::hotkey::reconfiguration::HotkeyPreparationRequest,
        generation: u64,
    ) {
        let prepared = PreparedHotkeyReconfiguration {
            request_id: request.request_id(),
            generation: HotkeyRuntimeGeneration(generation),
            shared_invocation: false,
        };
        request.complete(Ok(prepared)).unwrap();
    }

    fn save_path(root: &Path) -> String {
        root.join("settings.json").to_string_lossy().into_owned()
    }

    #[test]
    fn jump_preferences_validate_stock_routes_and_custom_paste_controls_before_prepare() {
        use crate::settings::JumpPreferences;
        let desired = JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap();
        assert!(JumpPreferences::parse(false, "Ctrl+Shift+F8", "Aa").is_err());
        assert!(JumpPreferences::parse(true, "Win+F8", "ASDF").is_err());
        for (field, label) in [
            ("hotkey", "launcher"),
            ("quit_hotkey", "quit"),
            ("help_hotkey", "help"),
            ("recording_stop_hotkey", "recording Stop"),
            ("next_hotkey", "Paste Sequence Next"),
            ("cancel_hotkey", "Paste Sequence Cancel"),
        ] {
            let mut settings = Settings::default();
            settings.paste_sequence.next_hotkey = None;
            settings.paste_sequence.cancel_hotkey = None;
            let route = Some("Ctrl+F8".to_owned());
            match field {
                "hotkey" => settings.hotkey = route,
                "quit_hotkey" => settings.quit_hotkey = route,
                "help_hotkey" => settings.help_hotkey = route,
                "recording_stop_hotkey" => settings.recording_stop_hotkey = route,
                "next_hotkey" => settings.paste_sequence.next_hotkey = route,
                _ => settings.paste_sequence.cancel_hotkey = route,
            }
            assert!(desired.validate_for(&settings).unwrap_err().contains(label));
            let mut disabled = desired.clone();
            disabled.enabled = false;
            assert!(disabled.validate_for(&settings).is_ok());
        }
    }

    #[test]
    fn settings_footer_route_playback_requires_listener_and_observer_receipts() {
        use crate::hotkey::launcher_invocation::playback_shortcuts::{
            PlaybackShortcut, PlaybackShortcutGeneration, PlaybackShortcutInstallation, PlaybackShortcutRoute,
        };
        use crate::hotkey::reconfiguration::test_reconfiguration_runtime;
        use crate::paste_sequence::admission::PasteAdmissionBridge;
        use crate::settings::{MainRouteEdit, ShortcutEditSnapshot};
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Outcome { Applied, Restored, MissingObserver, Unknown }
        use Outcome::*;
        for outcome in [Applied, Restored, MissingObserver, Unknown] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("settings.json");
            let initial = br#"{ "hotkey":"F2","paste_sequence":{"next_hotkey":null,"cancel_hotkey":null,"future":123456789012345678901}}"#;
            std::fs::write(&path, initial).unwrap();
            let shortcut = ShortcutEditSnapshot::Launcher(Settings::launcher_hotkey_snapshot(&path).unwrap());
            let jump = Settings::jump_preferences_snapshot(&path).unwrap();
            let desired = crate::settings::JumpPreferences::parse(true, "Ctrl+Shift+F9", "QWER").unwrap();
            let route = MainRouteEdit::ShortcutAndJump {
                shortcut: (shortcut.clone(), Some("Ctrl+F8".into())),
                jump: (jump.clone(), desired.clone()),
            };
            let before = Settings::playback_chord_snapshot(&path).unwrap();
            let after = before.replacement([Some("Ctrl+F10".into()), None]).unwrap();
            let chords = (before.clone(), after.clone());
            let key = Arc::new(());
            let worker_key = key.clone();
            let (client, runtime, _wake) = test_reconfiguration_runtime();
            let worker_path = path.clone();
            let worker = thread::spawn(move || {
                let prepared = Settings::prepare_main_route_with_playback(
                    &worker_path, &[], None, None, &route, Some(&chords),
                ).unwrap();
                let reconciliation = AtomicBool::new(false);
                let (events, _receiver) = mpsc::channel();
                let result = run_main_route_playback_save(
                    &prepared, route, chords, worker_key, &SettingsBooleanSaveToken::new(1),
                    &reconciliation, &events, &|| {}, &PasteAdmissionBridge::default(),
                    |settings, jump, playback| client.prepare_with_playback(settings, None, jump, Some(playback)),
                );
                (result, reconciliation.load(std::sync::atomic::Ordering::Acquire))
            });
            let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&runtime) else { panic!("expected Prepare") };
            let scope = request.playback_edit().unwrap().clone();
            assert!(Arc::ptr_eq(scope.authority(), &key));
            assert_eq!(scope.before(), &before.chords);
            assert_eq!(scope.after(), &after.chords);
            assert_eq!(request.jump_baseline(), Some(&jump.values));
            assert_eq!(request.accompanying_shortcut(), Some(&shortcut));
            assert_eq!(std::fs::read(&path).unwrap(), initial);
            complete_prepare(request, 4);
            let HotkeyRuntimeMessage::Apply(request) = next_runtime_message(&runtime) else { panic!("expected Apply") };
            assert_eq!(Settings::playback_chord_snapshot(&path).unwrap(), after);
            assert_eq!(Settings::jump_preferences_snapshot(&path).unwrap().values, desired);
            assert_eq!(Settings::read_current(&path).unwrap().hotkey.as_deref(), Some("Ctrl+F8"));
            let installation = PlaybackShortcutInstallation {
                generation: PlaybackShortcutGeneration { observer: 10, routes: 5 },
                routes: vec![PlaybackShortcutRoute {
                    shortcut: PlaybackShortcut::Next, hotkey: crate::hotkey::parse_hotkey("Ctrl+F10").unwrap(),
                }],
            };
            match outcome {
                Applied | MissingObserver => {
                    if outcome == Applied {
                        assert!(scope.confirm(installation.clone()));
                        assert!(!scope.confirm(installation.clone()));
                    }
                    let receipt = AppliedHotkeyReconfiguration {
                        request_id: request.request_id(), generation: request.generation(),
                    };
                    request.complete_applied(receipt).unwrap();
                }
                Restored => request.complete_restored(HotkeyReconfigurationError::StaleGeneration).unwrap(),
                Unknown => request.complete_restoration_unavailable(HotkeyReconfigurationError::RuntimeUnavailable).unwrap(),
            }
            let (result, uncertain) = worker.join().unwrap();
            assert_eq!(uncertain, matches!(outcome, MissingObserver | Unknown));
            assert_eq!(result.is_ok(), outcome == Applied);
            if let Ok(ack) = result {
                assert_eq!(ack.snapshot.playback, Some((after.clone(), installation)));
            }
            if outcome == Restored {
                assert_eq!(std::fs::read(&path).unwrap(), initial);
            } else {
                assert_eq!(Settings::playback_chord_snapshot(&path).unwrap(), after);
                assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
            }
        }
    }

    #[test]
    fn settings_footer_route_binds_mixed_install_and_checked_inverse_to_runtime() {
        use crate::hotkey::reconfiguration::test_reconfiguration_runtime;
        use crate::paste_sequence::admission::PasteAdmissionBridge;
        use crate::settings::{
            MainRouteEdit, MainRouteSnapshot, ScopedSetting, ScopedSettingChange,
            ScopedSettingValue::Bool, ShortcutEditSnapshot,
        };
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Outcome { Rejected, Applied, Restored, Conflict, Uncertain, WrongGeneration }
        use Outcome::*;
        for (outcome, mixed) in [Rejected, Applied, Restored, Conflict, Uncertain, WrongGeneration]
            .into_iter().flat_map(|outcome| [(outcome, false), (outcome, true)])
        {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("settings.json");
            let initial = br#"{"hotkey":"F2","query_autocomplete":false,"other":123456789012345678901,"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#;
            std::fs::write(&path, initial).unwrap();
            let before = ShortcutEditSnapshot::Launcher(Settings::launcher_hotkey_snapshot(&path).unwrap());
            let jump = Settings::jump_preferences_snapshot(&path).unwrap();
            let desired = crate::settings::JumpPreferences::parse(true, "Ctrl+Shift+F9", "QWER").unwrap();
            let route = if mixed {
                MainRouteEdit::ShortcutAndJump {
                    shortcut: (before.clone(), Some("Ctrl+F8".into())),
                    jump: (jump.clone(), desired.clone()),
                }
            } else {
                MainRouteEdit::Shortcut(before.clone(), Some("Ctrl+F8".into()))
            };
            let change = ScopedSettingChange {
                field: ScopedSetting::QueryAutocomplete, baseline: Bool(false), desired: Bool(true),
            };
            let (client, runtime, _wake) = test_reconfiguration_runtime();
            let worker_path = path.clone();
            let worker = thread::spawn(move || {
                let prepared = Settings::prepare_main_route(&worker_path, &[change], None, None, &route).unwrap();
                let token = SettingsBooleanSaveToken::new(1);
                let reconciliation = AtomicBool::new(false);
                let (events, _receiver) = mpsc::channel();
                let bridge = PasteAdmissionBridge::default();
                let revision = bridge.route_revision();
                let result = run_main_route_save(&prepared, route, &token, &reconciliation, &events, &|| {},
                    &bridge, |settings, jump| client.prepare_scoped(settings, None, jump));
                assert_eq!(bridge.route_revision(), revision + if outcome == Rejected { 0 } else { 1 });
                (result, reconciliation.load(std::sync::atomic::Ordering::Acquire))
            });
            let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&runtime) else { panic!("expected Prepare") };
            assert_eq!(request.jump_baseline(), mixed.then_some(&jump.values));
            assert_eq!(request.accompanying_shortcut(), mixed.then_some(&before));
            assert_eq!(crate::settings::JumpPreferences::from_settings(request.settings()),
                if mixed { desired.clone() } else { jump.values.clone() });
            assert!(request.settings().query_autocomplete);
            assert_eq!(request.settings().hotkey.as_deref(), Some("Ctrl+F8"));
            assert_eq!(std::fs::read(&path).unwrap().as_slice(), initial);
            if outcome == Rejected {
                request.complete(Err(HotkeyReconfigurationError::StaleGeneration)).unwrap();
            } else {
                complete_prepare(request, 4);
                let HotkeyRuntimeMessage::Apply(request) = next_runtime_message(&runtime) else { panic!("expected Apply") };
                assert_eq!(request.generation(), HotkeyRuntimeGeneration(4));
                let installed = Settings::read_current(&path).unwrap();
                assert!(installed.query_autocomplete && request.settings().query_autocomplete);
                assert_eq!(installed.hotkey.as_deref(), Some("Ctrl+F8"));
                assert_eq!(request.settings().hotkey, installed.hotkey);
                if outcome == Conflict {
                    let bytes = std::fs::read_to_string(&path).unwrap();
                    std::fs::write(&path, bytes.replace("Ctrl+F8", "Ctrl+F9")).unwrap();
                }
                match outcome {
                    Applied | WrongGeneration => {
                        let receipt = AppliedHotkeyReconfiguration {
                            request_id: request.request_id(),
                            generation: if outcome == Applied { request.generation() } else { HotkeyRuntimeGeneration(5) },
                        };
                        request.complete_applied(receipt).unwrap();
                    }
                    Restored | Conflict => request.complete_restored(HotkeyReconfigurationError::StaleGeneration).unwrap(),
                    Uncertain => request.complete_restoration_unavailable(HotkeyReconfigurationError::RuntimeUnavailable).unwrap(),
                    Rejected => unreachable!(),
                }
            }
            let (result, reconciliation) = worker.join().unwrap();
            assert_eq!(result.is_ok(), outcome == Applied);
            assert_eq!(reconciliation, matches!(outcome, Conflict | Uncertain | WrongGeneration));
            let final_settings = Settings::read_current(&path).unwrap();
            assert_eq!(final_settings.query_autocomplete, !matches!(outcome, Rejected | Restored));
            assert_eq!(crate::settings::JumpPreferences::from_settings(&final_settings),
                if mixed && !matches!(outcome, Rejected | Restored) { desired } else { jump.values });
            assert_eq!(final_settings.hotkey.as_deref(), Some(match outcome {
                Rejected | Restored => "F2", Conflict => "Ctrl+F9", _ => "Ctrl+F8",
            }));
            if outcome == Applied {
                let receipt = result.unwrap().snapshot;
                assert_eq!(receipt.preferences.scoped.values, vec![(ScopedSetting::QueryAutocomplete, Bool(true))]);
                let installed = ShortcutEditSnapshot::Launcher(Settings::launcher_hotkey_snapshot(&path).unwrap());
                let expected = if mixed {
                    MainRouteSnapshot::ShortcutAndJump(installed, Settings::jump_preferences_snapshot(&path).unwrap())
                } else {
                    MainRouteSnapshot::Shortcut(installed)
                };
                assert_eq!(receipt.route, expected);
            }
            if matches!(outcome, Rejected | Restored) {
                assert_eq!(std::fs::read(&path).unwrap().as_slice(), initial);
            }
            assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        }
    }

    #[test]
    fn settings_footer_route_jump_prepares_against_original_revision() {
        use crate::hotkey::reconfiguration::test_reconfiguration_runtime;
        use crate::paste_sequence::admission::PasteAdmissionBridge;
        use crate::settings::{
            JumpPreferences, MainRouteEdit, MainRouteSnapshot, ScopedSetting, ScopedSettingChange,
            ScopedSettingValue::Bool,
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"hotkey":"F2","query_autocomplete":false,"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
        let before = Settings::jump_preferences_snapshot(&path).unwrap();
        let desired = JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap();
        let route = MainRouteEdit::Jump(before.clone(), desired.clone());
        let change = ScopedSettingChange {
            field: ScopedSetting::QueryAutocomplete, baseline: Bool(false), desired: Bool(true),
        };
        let (client, runtime, _wake) = test_reconfiguration_runtime();
        let worker_path = path.clone();
        let worker = thread::spawn(move || {
            let prepared = Settings::prepare_main_route(&worker_path, &[change], None, None, &route).unwrap();
            let (events, _receiver) = mpsc::channel();
            run_main_route_save(&prepared, route, &SettingsBooleanSaveToken::new(1), &AtomicBool::new(false),
                &events, &|| {}, &PasteAdmissionBridge::default(),
                |settings, jump| client.prepare_scoped(settings, None, jump))
        });
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&runtime) else { panic!("expected Prepare") };
        assert_eq!(request.jump_baseline(), Some(&before.values));
        assert!(request.accompanying_shortcut().is_none());
        assert_eq!(JumpPreferences::from_settings(request.settings()), desired);
        assert!(request.settings().query_autocomplete);
        assert_eq!(Settings::jump_preferences_snapshot(&path).unwrap(), before);
        complete_prepare(request, 7);
        let HotkeyRuntimeMessage::Apply(request) = next_runtime_message(&runtime) else { panic!("expected Apply") };
        let installed = Settings::jump_preferences_snapshot(&path).unwrap();
        assert_eq!(installed.values, desired);
        assert!(Settings::read_current(&path).unwrap().query_autocomplete);
        let applied = AppliedHotkeyReconfiguration { request_id: request.request_id(), generation: request.generation() };
        request.complete_applied(applied).unwrap();
        let receipt = worker.join().unwrap().unwrap().snapshot;
        let MainRouteSnapshot::Jump(snapshot) = receipt.route else { panic!("expected Jump") };
        assert_eq!(snapshot, installed);
        assert_eq!(receipt.preferences.scoped.values, vec![(ScopedSetting::QueryAutocomplete, Bool(true))]);
    }

    #[test]
    fn settings_footer_route_confirmed_cancellation_does_not_clear_storage_uncertainty() {
        use crate::hotkey::reconfiguration::test_reconfiguration_runtime;
        use crate::paste_sequence::admission::PasteAdmissionBridge;
        let (client, runtime, _wake) = test_reconfiguration_runtime();
        let worker = thread::spawn(move || {
            let token = SettingsBooleanSaveToken::new(1);
            let reconciliation = AtomicBool::new(false);
            let (events, _receiver) = mpsc::channel();
            let result = run_invocation_transaction(Settings::default(), &token, &reconciliation, &events, &|| {},
                &PasteAdmissionBridge::default(), |settings| client.prepare(settings),
                |current| {
                    assert!(current());
                    Err(crate::settings::ScopedSettingsError::CommittedUnverified("verification failed".into()).into())
                },
                |_: &()| panic!("an unverified write cannot be rolled back"));
            (result, reconciliation.load(std::sync::atomic::Ordering::Acquire))
        });
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&runtime) else { panic!("expected Prepare") };
        complete_prepare(request, 4);
        let HotkeyRuntimeMessage::Cancel(request) = next_runtime_message(&runtime) else { panic!("expected Cancel") };
        request.complete_restored(HotkeyReconfigurationError::TransactionCancelled).unwrap();
        let (result, reconciliation) = worker.join().unwrap();
        assert!(result.unwrap_err().contains("verification failed"));
        assert!(reconciliation);
    }

    #[test]
    fn jump_preferences_worker_binds_revision_and_guards_rollback() {
        use crate::hotkey::reconfiguration::{test_reconfiguration_runtime, HotkeyReconfigurationError};
        use crate::paste_sequence::admission::PasteAdmissionBridge;
        use crate::settings::JumpPreferences;
        for (apply, concurrent) in [(true, false), (false, false), (false, true)] {
            let directory = tempfile::tempdir().unwrap();
            let path = save_path(directory.path());
            std::fs::write(&path, br#"{"hotkey":"F2","other":123456789012345678901,"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
            let baseline = Settings::jump_preferences_snapshot(&path).unwrap();
            let desired = JumpPreferences::parse(true, "Ctrl+Shift+F8", "ASDF").unwrap();
            let (client, runtime, _wake) = test_reconfiguration_runtime();
            let worker_path = path.clone();
            let worker_baseline = baseline.clone();
            let worker_desired = desired.clone();
            let worker = thread::spawn(move || {
                let token = SettingsBooleanSaveToken::new(1);
                let reconciliation = AtomicBool::new(false);
                let (events, _receiver) = mpsc::channel();
                let result = run_jump_save(&worker_path, &worker_baseline, worker_desired, &token,
                    &reconciliation, &events, &|| {}, &PasteAdmissionBridge::default(),
                    |settings| client.prepare_scoped(settings, None, Some(crate::hotkey::reconfiguration::JumpPreparation {
                        baseline: worker_baseline.values.clone(), shortcut: None,
                    })));
                (result, reconciliation.load(std::sync::atomic::Ordering::Acquire))
            });
            let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&runtime) else { panic!("expected Prepare") };
            assert_eq!(request.jump_baseline(), Some(&baseline.values));
            assert_eq!(JumpPreferences::from_settings(request.settings()), desired);
            assert_eq!(Settings::jump_preferences_snapshot(&path).unwrap(), baseline);
            complete_prepare(request, 4);
            let HotkeyRuntimeMessage::Apply(request) = next_runtime_message(&runtime) else { panic!("expected Apply") };
            assert_eq!(Settings::jump_preferences_snapshot(&path).unwrap().values, desired);
            if concurrent {
                let bytes = std::fs::read_to_string(&path).unwrap();
                std::fs::write(&path, bytes.replace("ASDF", "QWER")).unwrap();
            }
            if apply {
                let receipt = AppliedHotkeyReconfiguration { request_id: request.request_id(), generation: request.generation() };
                request.complete_applied(receipt).unwrap();
            } else {
                request.complete_restored(HotkeyReconfigurationError::StaleGeneration).unwrap();
            }
            let (result, reconciliation) = worker.join().unwrap();
            assert_eq!(result.is_ok(), apply);
            assert_eq!(reconciliation, concurrent);
            let final_snapshot = Settings::jump_preferences_snapshot(&path).unwrap();
            if apply {
                assert_eq!(result.unwrap().snapshot, final_snapshot);
            } else if concurrent {
                assert_eq!(final_snapshot.values.alphabet.canonical_text(), "QWER");
            } else {
                assert_eq!(final_snapshot, baseline);
            }
            assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        }
    }

    #[test]
    fn launcher_hotkey_worker_uses_typed_apply_and_restores_only_on_confirmed_failure() {
        use crate::hotkey::reconfiguration::{test_reconfiguration_runtime, HotkeyReconfigurationError};
        use crate::paste_sequence::admission::{PasteAdmissionBridge, PhysicalPasteAvailability, PhysicalPastePolicy};
        for disposition in [0, 1, 2, 3] {
            let directory = tempfile::tempdir().unwrap();
            let path = save_path(directory.path());
            std::fs::write(&path, br#"{"other":{"opaque":123456789012345678901}}"#).unwrap();
            let baseline = Settings::launcher_hotkey_snapshot(&path).unwrap();
            let (client, runtime, _wake) = test_reconfiguration_runtime();
            let worker_path = path.clone();
            let worker_baseline = baseline.clone();
            let bridge = Arc::new(PasteAdmissionBridge::default());
            let revision = bridge.route_revision();
            bridge.observer_live(true);
            assert!(bridge.acknowledge_observed_route_policy(
                &PhysicalPastePolicy { revision, availability: PhysicalPasteAvailability::Available },
                bridge.live_observer_epoch().unwrap(),
            ));
            let worker_bridge = Arc::clone(&bridge);
            let worker = thread::spawn(move || {
                let token = SettingsBooleanSaveToken::new(1);
                let reconciliation = AtomicBool::new(false);
                let (events, _receiver) = mpsc::channel();
                let result = run_launcher_hotkey_save(&worker_path, &worker_baseline, Some("Ctrl+F8".into()), &token, &reconciliation, &events, &|| {}, &worker_bridge, |settings| client.prepare(settings));
                (result, reconciliation.load(std::sync::atomic::Ordering::Acquire))
            });
            let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&runtime) else { panic!("expected Prepare") };
            assert_eq!(bridge.route_availability(), PhysicalPasteAvailability::Available);
            complete_prepare(request, 4);
            let HotkeyRuntimeMessage::Apply(request) = next_runtime_message(&runtime) else { panic!("expected Apply") };
            assert_eq!(bridge.route_availability(), PhysicalPasteAvailability::Unknown);
            assert_eq!(bridge.route_revision(), revision + 1);
            assert_eq!(request.settings().hotkey.as_deref(), Some("Ctrl+F8"));
            if disposition == 0 || disposition == 3 {
                let result = AppliedHotkeyReconfiguration { request_id: request.request_id(), generation: if disposition == 3 { HotkeyRuntimeGeneration(5) } else { request.generation() } };
                request.complete_applied(result).unwrap();
            } else if disposition == 1 { request.complete_restored(HotkeyReconfigurationError::TransactionCancelled).unwrap(); }
            else { request.complete_restoration_unavailable(HotkeyReconfigurationError::RuntimeUnavailable).unwrap(); }
            let (result, reconciliation) = worker.join().unwrap();
            assert_eq!(result.is_ok(), disposition == 0);
            assert_eq!(reconciliation, disposition >= 2);
            let final_snapshot = Settings::launcher_hotkey_snapshot(&path).unwrap();
            if disposition != 1 { assert_eq!(final_snapshot.value.as_deref(), Some("Ctrl+F8")); } else { assert_eq!(final_snapshot, baseline); }
            assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        }
    }

    #[test]
    fn settings_baseline_read_is_registered_and_returns_the_current_value() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut settings = Settings::default();
        settings.query_autocomplete = false;
        settings.save(&path).unwrap();

        let workers = SettingsSaveWorkerRegistry::default();
        let receipt = workers
            .begin_boolean_preference_read(
                path,
                crate::settings::SettingsBooleanPreference::QueryAutocomplete,
            )
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert_eq!(receipt.unwrap(), false);
        assert!(workers.join_all_checked().is_clean());
    }

    #[test]
    fn recording_stop_shortcut_is_owned_and_tracked_as_an_invocation_route() {
        let before = Settings::default();
        let mut desired = before.clone();
        desired.recording_stop_hotkey = Some("Ctrl+Shift+F10".into());
        let intent = SettingsSaveIntent::general(desired.clone(), &before);

        let mut concurrent = before.clone();
        concurrent.recording_stop_hotkey = Some("Ctrl+Shift+F11".into());
        assert!(intent.verify_invocation_baseline(&concurrent).is_err());

        let mut written = before.clone();
        intent.apply(&mut written);
        assert_eq!(written.recording_stop_hotkey, desired.recording_stop_hotkey);
        assert!(
            intent
                .changed_owned_fields(&before, &written)
                .iter()
                .any(|field| field == "recording_stop_hotkey")
        );

        let mut acknowledged = before.clone();
        intent.overlay_applied(&mut acknowledged, &written);
        assert_eq!(
            acknowledged.recording_stop_hotkey,
            Some("Ctrl+Shift+F10".into())
        );

        let mut rollback = written.clone();
        assert!(
            intent
                .rollback_owned(&mut rollback, &before, &written)
                .is_empty()
        );
        assert_eq!(rollback.recording_stop_hotkey, before.recording_stop_hotkey);
    }

    fn intent_with_hotkey(baseline: &Settings, hotkey: &str) -> SettingsSaveIntent {
        let mut desired = baseline.clone();
        desired.hotkey = Some(hotkey.to_owned());
        SettingsSaveIntent::general(desired, baseline)
    }

    fn test_app(root: &Path, mut settings: Settings) -> (egui::Context, LauncherApp) {
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let context = egui::Context::default();
        let settings_path = save_path(root);
        let app = LauncherApp::new(
            &context,
            Arc::new(Vec::new()),
            0,
            crate::plugin::PluginManager::new_inert_for_test(),
            root.join("actions.json").to_string_lossy().into_owned(),
            settings_path,
            settings,
            None,
            None,
            Some(HashSet::new()),
            Some(HashMap::new()),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        (context, app)
    }

    #[test]
    fn pad_display_owned_save_preserves_general_draft_and_newer_choice() {
        let _guard = crate::gui::TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let (_ctx, mut app) = test_app(directory.path(), Settings::default());
        let initial = crate::settings::CalculationPadDisplayPreferences::default();
        let older = crate::settings::CalculationPadDisplayPreferences {
            word_wrap: true,
            ..initial
        };
        let newer = crate::settings::CalculationPadDisplayPreferences {
            line_numbers: false,
            ..older
        };
        let baseline = app.settings_editor.baseline_settings.clone();
        let general = SettingsSaveIntent::general(baseline.clone(), &baseline);
        let mut latest = baseline.clone();
        latest.calculation_pad_display = older;
        general.apply(&mut latest);
        assert_eq!(latest.calculation_pad_display, older);
        let intent = SettingsSaveIntent::calculation_pad_display(newer);
        latest.theme.mode = crate::settings::ThemeMode::Light;
        intent.apply(&mut latest);
        assert_eq!(latest.calculation_pad_display, newer);
        assert_eq!(latest.theme.mode, crate::settings::ThemeMode::Light);
        app.settings_editor.hotkey = "draft shortcut".into();
        app.calculation_pad_dialog
            .initialize_display_preferences(newer);
        app.pending_calculation_pad_display_preference = Some(newer);
        crate::settings_editor::SettingsEditor::apply_committed_calculation_pad_display_preference(
            &mut app, older,
        );
        assert_eq!(app.settings_editor.hotkey, "draft shortcut");
        assert_eq!(
            app.settings_editor
                .baseline_settings
                .calculation_pad_display,
            older
        );
        assert_eq!(app.calculation_pad_dialog.test_display_preferences(), newer);
        assert_eq!(app.pending_calculation_pad_display_preference, Some(newer));
    }

    #[test]
    fn inspector_preferences_owned_save_and_stale_editor_reconciliation() {
        let baseline = Settings::default();
        let general = SettingsSaveIntent::general(baseline.clone(), &baseline);
        let chosen = crate::settings::ProgrammerInspectorPreferences {
            prefix: true,
            pad_to_width: true,
            grouping: 4,
        };
        let mut latest = baseline.clone();
        latest.programmer_inspector = chosen;
        latest.theme.mode = crate::settings::ThemeMode::Light;
        let theme = latest.theme.mode;
        let mut committed = latest.clone();
        general.apply(&mut committed);
        assert_eq!(committed.programmer_inspector, chosen);
        general.overlay_applied(&mut latest, &committed);
        assert_eq!(latest.programmer_inspector, chosen);
        let intent = SettingsSaveIntent::programmer_inspector(
            crate::settings::ProgrammerInspectorPreferences {
                grouping: 8,
                ..chosen
            },
        );
        let before = latest.clone();
        intent.apply(&mut latest);
        assert_eq!(latest.programmer_inspector.grouping, 8);
        assert_eq!(latest.theme.mode, theme);
        let written = latest.clone();
        assert!(
            intent
                .rollback_owned(&mut latest, &before, &written)
                .is_empty()
        );
        assert_eq!(latest.programmer_inspector, chosen);
        assert_eq!(latest.theme.mode, theme);
    }

    #[test]
    fn inspector_queued_newer_preference_survives_older_acknowledgement() {
        let _guard = crate::gui::TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let (_ctx, mut app) = test_app(directory.path(), Settings::default());
        let original = crate::settings::ProgrammerInspectorPreferences::default();
        let older = crate::settings::ProgrammerInspectorPreferences {
            prefix: true,
            ..original
        };
        app.programmer_inspector_dialog
            .initialize_preferences(original);
        app.pending_programmer_inspector_preference = Some(original);
        crate::settings_editor::SettingsEditor::apply_committed_programmer_inspector_preference(
            &mut app, older,
        );
        assert!(!app.programmer_inspector_dialog.test_format_options().prefix);
        assert_eq!(
            app.settings_editor.baseline_settings.programmer_inspector,
            older
        );
        assert_eq!(app.pending_programmer_inspector_preference, Some(original));
        let intent = SettingsSaveIntent::programmer_inspector(original);
        let mut latest = app.settings_editor.baseline_settings.clone();
        intent.apply(&mut latest);
        assert_eq!(latest.programmer_inspector, original);
    }

    #[test]
    fn inspector_preference_runtime_failure_rolls_back_without_touching_unrelated_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let baseline = Settings::default();
        baseline.save(&path).unwrap();
        let desired = crate::settings::ProgrammerInspectorPreferences {
            prefix: true,
            grouping: 4,
            ..Default::default()
        };
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let (worker, _) = spawn_save(
            path.clone(),
            SettingsSaveIntent::programmer_inspector(desired),
            SettingsSaveSource::ProgrammerInspector,
            move |settings| client.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected preparation")
        };
        complete_prepare(request, 170);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected apply")
        };
        Settings::update(&path, |latest| {
            latest.theme.mode = crate::settings::ThemeMode::Dark;
            Ok(())
        })
        .unwrap();
        application
            .complete_restored(HotkeyReconfigurationError::RuntimeTransition(
                "injected failure".into(),
            ))
            .unwrap();
        assert!(worker.join().unwrap().0.is_err());
        let persisted = Settings::load(&path).unwrap();
        assert_eq!(
            persisted.programmer_inspector,
            baseline.programmer_inspector
        );
        assert_eq!(persisted.theme.mode, crate::settings::ThemeMode::Dark);
    }

    fn drain_until_complete(app: &mut LauncherApp, context: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.settings_save_pending() && Instant::now() < deadline {
            app.drain_settings_save(context);
            thread::sleep(Duration::from_millis(2));
        }
        app.drain_settings_save(context);
        assert!(!app.settings_save_pending(), "settings save did not finish");
    }

    #[test]
    fn general_editor_save_preserves_unknown_settings_and_deletes_owned_map_key() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut initial = Settings::default();
        initial.paste_sequence.next_hotkey = None;
        initial.paste_sequence.cancel_hotkey = None;
        initial.clear_query_after_run = false;
        initial.hide_after_run = true;
        initial.theme.mode = crate::settings::ThemeMode::Light;
        initial.show_examples = false;
        initial.plugin_settings.insert("fixture-keep".into(), serde_json::json!({"value": 2}));
        initial.plugin_settings.insert("fixture-remove".into(), serde_json::json!({"value": 1}));
        let mut raw = serde_json::to_value(&initial).unwrap();
        raw["future_top_level_probe"] = serde_json::json!({"flag": true});
        raw["paste_sequence"]["future_nested_probe"] = serde_json::json!({"value": 42});
        std::fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();

        let baseline = Settings::read_current(&path).unwrap();
        let mut editor = crate::settings_editor::SettingsEditor::from_settings(&baseline);
        editor.clear_query_after_run = true;
        editor.plugin_settings.remove("fixture-remove");
        let desired = editor.to_settings(&baseline).unwrap();
        let intent = SettingsSaveIntent::general(desired, &baseline);
        // A separate preference owner changes the theme after the editor opens.
        raw["theme"]["mode"] = serde_json::to_value(crate::settings::ThemeMode::Dark).unwrap();
        std::fs::write(&path, serde_json::to_vec_pretty(&raw).unwrap()).unwrap();
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let (worker, _messages) = spawn_save(
            path.clone(), intent, SettingsSaveSource::General,
            move |candidate| client.prepare(candidate),
            Duration::from_secs(2), Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepare")
        };
        complete_prepare(request, 1);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected apply")
        };
        assert!(application.settings().clear_query_after_run);
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();
        let (result, reconciliation) = worker.join().unwrap();
        assert!(result.is_ok());
        assert!(!reconciliation);

        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["future_top_level_probe"], raw["future_top_level_probe"]);
        assert_eq!(saved["paste_sequence"]["future_nested_probe"], raw["paste_sequence"]["future_nested_probe"]);
        assert_eq!(saved["clear_query_after_run"], true);
        assert!(saved["plugin_settings"].get("fixture-remove").is_none());
        assert_eq!(saved["plugin_settings"]["fixture-keep"], raw["plugin_settings"]["fixture-keep"]);
        let committed = Settings::read_current(&path).unwrap();
        assert!(committed.hide_after_run);
        assert_eq!(committed.theme.mode, crate::settings::ThemeMode::Dark);
        assert!(!committed.show_examples);
    }

    #[test]
    fn general_intent_changes_only_editor_owned_fields_and_plugin_keys() {
        let mut baseline = Settings::default();
        baseline.theme.mode = crate::settings::ThemeMode::Light;
        baseline.enabled_plugins = Some(HashSet::from(["old".into()]));
        baseline
            .plugin_settings
            .insert("one".into(), serde_json::json!({"v": 1}));
        baseline
            .plugin_settings
            .insert("unrelated".into(), serde_json::json!({"x": 1}));
        let mut desired = baseline.clone();
        desired.hotkey = Some("F7".into());
        desired.show_launcher_icon = false;
        desired.show_launcher_title = false;
        desired
            .plugin_settings
            .insert("one".into(), serde_json::json!({"v": 2}));
        let intent = SettingsSaveIntent::general(desired, &baseline);

        let mut latest = baseline.clone();
        latest.theme.mode = crate::settings::ThemeMode::Dark;
        latest.enabled_plugins = Some(HashSet::from(["new".into()]));
        latest
            .plugin_settings
            .insert("unrelated".into(), serde_json::json!({"x": 2}));
        latest.mkmacro_properties.master_open = true;
        latest.mkmacro_properties.focus_steps = true;
        latest.calculation_pad_remember_source = true;
        intent.apply(&mut latest);

        assert_eq!(latest.hotkey.as_deref(), Some("F7"));
        assert!(!latest.show_launcher_icon);
        assert!(!latest.show_launcher_title);
        assert_eq!(latest.theme.mode, crate::settings::ThemeMode::Dark);
        assert_eq!(latest.enabled_plugins, Some(HashSet::from(["new".into()])));
        assert_eq!(latest.plugin_settings["one"], serde_json::json!({"v": 2}));
        assert_eq!(
            latest.plugin_settings["unrelated"],
            serde_json::json!({"x": 2})
        );
        assert!(latest.mkmacro_properties.master_open);
        assert!(latest.mkmacro_properties.focus_steps);
        assert!(
            latest.calculation_pad_remember_source,
            "an untouched stale Settings draft preserves the latest Pad recovery preference"
        );

        let mut committed = baseline.clone();
        intent.apply(&mut committed);
        let changed = intent.changed_owned_fields(&latest, &committed);
        assert!(
            !changed
                .iter()
                .any(|field| field == "calculation_pad_remember_source"),
            "an unedited preference is not treated as an owned post-commit change"
        );
        intent.overlay_applied(&mut latest, &committed);
        assert!(
            latest.calculation_pad_remember_source,
            "general-save reconciliation preserves the latest unedited preference"
        );
    }

    #[test]
    fn general_intent_applies_an_explicit_pad_recovery_preference_change() {
        let baseline = Settings::default();
        let mut desired = baseline.clone();
        desired.calculation_pad_remember_source = true;
        let intent = SettingsSaveIntent::general(desired, &baseline);

        let mut latest = baseline.clone();
        intent.apply(&mut latest);

        assert!(latest.calculation_pad_remember_source);
    }

    #[test]
    fn pad_recovery_intent_owns_only_its_preference_during_apply_and_rollback() {
        let before = Settings::default();
        let intent = SettingsSaveIntent::calculation_pad_recovery(true);
        let mut written = before.clone();
        intent.apply(&mut written);

        assert!(written.calculation_pad_remember_source);
        assert_eq!(written.hotkey, before.hotkey);
        assert_eq!(
            intent.changed_owned_fields(&before, &written),
            vec!["calculation_pad_remember_source"]
        );

        let mut latest = written.clone();
        latest.hotkey = Some("F8".into());
        let conflicts = intent.rollback_owned(&mut latest, &before, &written);

        assert!(conflicts.is_empty());
        assert!(!latest.calculation_pad_remember_source);
        assert_eq!(latest.hotkey.as_deref(), Some("F8"));
    }

    #[test]
    fn jump_mode_general_save_acknowledges_and_rolls_back_owned_setting() {
        let mut before = Settings::default();
        before.theme.mode = crate::settings::ThemeMode::Light;
        assert!(!before.experimental_jump_mode_enabled);

        let mut desired = before.clone();
        desired.experimental_jump_mode_enabled = true;
        desired.jump_mode_activation_chord =
            crate::settings::JumpModeChord::parse("Ctrl+F8").unwrap();
        desired.jump_mode_hint_alphabet = crate::settings::HintAlphabet::parse("ZY").unwrap();
        let intent = SettingsSaveIntent::general(desired, &before);

        let mut written = before.clone();
        intent.apply(&mut written);
        assert!(written.experimental_jump_mode_enabled);
        assert_eq!(
            written.jump_mode_activation_chord.canonical_text(),
            "Ctrl+F8"
        );
        assert_eq!(written.jump_mode_hint_alphabet.canonical_text(), "ZY");
        let changed = intent.changed_owned_fields(&written, &before);
        for field in [
            "experimental_jump_mode_enabled",
            "jump_mode_activation_chord",
            "jump_mode_hint_alphabet",
        ] {
            assert!(changed.iter().any(|changed| changed == field));
        }

        let mut published = before.clone();
        published.theme.mode = crate::settings::ThemeMode::Dark;
        intent.overlay_applied(&mut published, &written);
        assert!(published.experimental_jump_mode_enabled);
        assert_eq!(
            published.jump_mode_activation_chord,
            written.jump_mode_activation_chord
        );
        assert_eq!(
            published.jump_mode_hint_alphabet,
            written.jump_mode_hint_alphabet
        );
        assert_eq!(published.theme.mode, crate::settings::ThemeMode::Dark);

        let mut rolled_back = written.clone();
        rolled_back.theme.mode = crate::settings::ThemeMode::Dark;
        let conflicts = intent.rollback_owned(&mut rolled_back, &before, &written);
        assert!(conflicts.is_empty());
        assert!(!rolled_back.experimental_jump_mode_enabled);
        assert_eq!(
            rolled_back.jump_mode_activation_chord,
            before.jump_mode_activation_chord
        );
        assert_eq!(
            rolled_back.jump_mode_hint_alphabet,
            before.jump_mode_hint_alphabet
        );
        assert_eq!(rolled_back.theme.mode, crate::settings::ThemeMode::Dark);

        let mut concurrent = written.clone();
        concurrent.jump_mode_activation_chord =
            crate::settings::JumpModeChord::parse("Alt+F9").unwrap();
        concurrent.jump_mode_hint_alphabet = crate::settings::HintAlphabet::parse("AB").unwrap();
        assert_eq!(
            intent.rollback_owned(&mut concurrent, &before, &written),
            vec!["jump_mode_activation_chord", "jump_mode_hint_alphabet"]
        );
        assert_eq!(
            concurrent.jump_mode_activation_chord.canonical_text(),
            "Alt+F9"
        );
        assert_eq!(concurrent.jump_mode_hint_alphabet.canonical_text(), "AB");
        assert!(intent.verify_invocation_baseline(&concurrent).is_err());

        let selection = SettingsSaveIntent::plugin_selection(None, None);
        selection.apply(&mut concurrent);
        assert_eq!(
            concurrent.jump_mode_activation_chord.canonical_text(),
            "Alt+F9"
        );
        assert_eq!(concurrent.jump_mode_hint_alphabet.canonical_text(), "AB");
        assert!(!concurrent.experimental_jump_mode_enabled);
    }

    #[test]
    fn g06_jump_acknowledgment_publishes_committed_values_and_keeps_newer_draft() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.paste_sequence.next_hotkey = None;
        baseline.paste_sequence.cancel_hotkey = None;
        baseline.save(&path).unwrap();
        let (context, mut app) = test_app(directory.path(), baseline.clone());
        app.settings_editor.experimental_jump_mode_enabled = true;
        app.settings_editor.jump_mode_activation_chord = "control + f8".into();
        app.settings_editor.jump_mode_hint_alphabet = "zyx".into();
        let desired = app.settings_editor.to_settings(&baseline).unwrap();
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        app.begin_settings_save_with_prepare(
            &context,
            SettingsSaveIntent::general(desired.clone(), &baseline),
            move |candidate| client.prepare(candidate),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepare")
        };
        assert!(!app.jump_mode_enabled());
        assert_eq!(
            app.jump_mode_configuration(),
            (
                baseline.jump_mode_activation_chord,
                baseline.jump_mode_hint_alphabet.clone()
            )
        );
        complete_prepare(request, 106);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected apply")
        };
        assert_eq!(
            Settings::load(&path).unwrap().jump_mode_activation_chord,
            desired.jump_mode_activation_chord
        );
        assert!(
            !app.jump_mode_enabled(),
            "persistence is not runtime acknowledgment"
        );
        assert_eq!(
            app.settings_editor
                .baseline_settings
                .jump_mode_activation_chord,
            baseline.jump_mode_activation_chord
        );
        app.settings_editor.jump_mode_activation_chord = "not a chord".into();
        app.settings_editor.jump_mode_hint_alphabet = "AA".into();
        app.settings_editor.experimental_jump_mode_enabled = false;
        Settings::update(&path, |latest| {
            latest.theme.mode = crate::settings::ThemeMode::Dark;
            Ok(())
        })
        .unwrap();
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();
        drain_until_complete(&mut app, &context);
        assert!(app.jump_mode_enabled());
        assert_eq!(
            app.jump_mode_configuration(),
            (
                desired.jump_mode_activation_chord,
                desired.jump_mode_hint_alphabet.clone()
            )
        );
        assert_eq!(
            app.settings_editor
                .baseline_settings
                .jump_mode_activation_chord,
            desired.jump_mode_activation_chord
        );
        assert_eq!(
            app.settings_editor.jump_mode_activation_chord,
            "not a chord"
        );
        assert_eq!(app.settings_editor.jump_mode_hint_alphabet, "AA");
        assert!(!app.settings_editor.experimental_jump_mode_enabled);
        assert_eq!(
            Settings::load(&path).unwrap().theme.mode,
            crate::settings::ThemeMode::Dark
        );
        app.show_settings = false;
        app.open_paste_sequence_settings_dialog();
        assert_eq!(app.settings_editor.jump_mode_activation_chord, "Ctrl+F8");
        assert_eq!(app.settings_editor.jump_mode_hint_alphabet, "ZYX");
        assert!(app.settings_editor.experimental_jump_mode_enabled);
    }

    #[test]
    fn g06_jump_failed_preparation_and_apply_preserve_live_baseline_and_draft() {
        for fail_apply in [false, true] {
            let directory = tempfile::tempdir().unwrap();
            let path = save_path(directory.path());
            let mut baseline = Settings::default();
            baseline.paste_sequence.next_hotkey = None;
            baseline.paste_sequence.cancel_hotkey = None;
            baseline.save(&path).unwrap();
            let (context, mut app) = test_app(directory.path(), baseline.clone());
            app.settings_editor.experimental_jump_mode_enabled = true;
            app.settings_editor.jump_mode_activation_chord = "Ctrl+F8".into();
            app.settings_editor.jump_mode_hint_alphabet = "ZY".into();
            let desired = app.settings_editor.to_settings(&baseline).unwrap();
            let (client, owner, _wake) =
                crate::hotkey::reconfiguration::test_reconfiguration_runtime();
            app.begin_settings_save_with_prepare(
                &context,
                SettingsSaveIntent::general(desired, &baseline),
                move |candidate| client.prepare(candidate),
            );
            let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
                panic!("expected prepare")
            };
            if fail_apply {
                complete_prepare(request, 107);
                let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
                    panic!("expected apply")
                };
                application
                    .complete_restored(HotkeyReconfigurationError::RuntimeTransition(
                        "g06 injected apply failure".into(),
                    ))
                    .unwrap();
            } else {
                request
                    .complete(Err(HotkeyReconfigurationError::Validation(
                        "g06 injected preparation failure".into(),
                    )))
                    .unwrap();
            }
            drain_until_complete(&mut app, &context);
            assert!(!app.jump_mode_enabled());
            assert_eq!(
                app.jump_mode_configuration(),
                (
                    baseline.jump_mode_activation_chord,
                    baseline.jump_mode_hint_alphabet.clone()
                )
            );
            assert_eq!(
                app.settings_editor
                    .baseline_settings
                    .jump_mode_activation_chord,
                baseline.jump_mode_activation_chord
            );
            assert_eq!(app.settings_editor.jump_mode_activation_chord, "Ctrl+F8");
            assert_eq!(app.settings_editor.jump_mode_hint_alphabet, "ZY");
            assert!(app.settings_editor.experimental_jump_mode_enabled);
            let persisted = Settings::load(&path).unwrap();
            assert_eq!(
                persisted.jump_mode_activation_chord,
                baseline.jump_mode_activation_chord
            );
            assert_eq!(
                persisted.jump_mode_hint_alphabet,
                baseline.jump_mode_hint_alphabet
            );
            assert!(!persisted.experimental_jump_mode_enabled);
        }
    }

    #[test]
    fn g06_jump_final_merged_candidate_is_rejected_by_preparation_before_persistence() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut latest = Settings::default();
        latest.experimental_jump_mode_enabled = true;
        latest.jump_mode_activation_chord = crate::settings::JumpModeChord::parse("F2").unwrap();
        latest.save(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        // Plugin selection does not own Jump: preparation must check the
        // current merged preferences, not just this intent's default fields.
        let intent = SettingsSaveIntent::plugin_selection(Some(HashSet::new()), None);
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::PluginSelection,
            |candidate| {
                assert!(candidate.experimental_jump_mode_enabled);
                assert_eq!(candidate.jump_mode_activation_chord.canonical_text(), "F2");
                let issues = crate::hotkey::validation::validate_hotkey_routes(
                    &candidate,
                    &crate::radial::model::RadialDocument::starter(),
                    None,
                )
                .unwrap_err();
                assert!(
                    issues
                        .iter()
                        .any(|issue| issue.field == "jump_mode_activation_chord")
                );
                Err(HotkeyReconfigurationError::Validation(
                    issues
                        .into_iter()
                        .map(|issue| issue.message)
                        .collect::<Vec<_>>()
                        .join("; "),
                ))
            },
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let (result, reconciliation) = worker.join().unwrap();
        assert!(
            result
                .unwrap_err()
                .contains("Jump activation chord conflicts with launcher")
        );
        assert!(!reconciliation);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn g06_jump_stale_prepared_draft_cannot_overwrite_concurrent_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let baseline = Settings::default();
        baseline.save(&path).unwrap();
        let mut desired = baseline.clone();
        desired.jump_mode_hint_alphabet = crate::settings::HintAlphabet::parse("ZY").unwrap();
        let intent = SettingsSaveIntent::general(desired, &baseline);
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |candidate| client_for_worker.prepare(candidate),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepare")
        };
        Settings::update(&path, |latest| {
            latest.jump_mode_hint_alphabet = crate::settings::HintAlphabet::parse("AB").unwrap();
            Ok(())
        })
        .unwrap();
        complete_prepare(request, 108);
        let HotkeyRuntimeMessage::Cancel(cancellation) = next_runtime_message(&owner) else {
            panic!("stale Jump must cancel before apply")
        };
        cancellation
            .complete_restored(HotkeyReconfigurationError::TransactionCancelled)
            .unwrap();
        let (result, reconciliation) = worker.join().unwrap();
        assert!(
            result
                .unwrap_err()
                .contains("changed since this editor was opened")
        );
        assert!(!reconciliation);
        assert_eq!(
            Settings::load(&path)
                .unwrap()
                .jump_mode_hint_alphabet
                .canonical_text(),
            "AB"
        );
        assert!(owner.try_recv().unwrap().is_none());
    }

    #[test]
    fn paste_preferences_follow_save_ownership_rollback_and_acknowledgement() {
        let mut before = Settings::default();
        before.paste_sequence.next_hotkey = Some("Alt+F8".into());
        let mut desired = before.clone();
        desired.paste_sequence.next_hotkey = None;
        let intent = SettingsSaveIntent::general(desired.clone(), &before);
        let mut written = before.clone();
        intent.apply(&mut written);
        assert_eq!(written.paste_sequence, desired.paste_sequence);

        let mut latest = written.clone();
        latest.note_more_limit += 1;
        let conflicts = intent.rollback_owned(&mut latest, &before, &written);
        assert!(conflicts.is_empty());
        assert_eq!(latest.paste_sequence, before.paste_sequence);
        assert!(latest.note_more_limit > before.note_more_limit);

        latest = written.clone();
        latest.paste_sequence.cancel_hotkey = Some("Alt+F10".into());
        assert_eq!(
            intent.rollback_owned(&mut latest, &before, &written),
            vec!["paste_sequence"]
        );
        assert_eq!(
            latest.paste_sequence.cancel_hotkey.as_deref(),
            Some("Alt+F10")
        );
        assert!(intent.verify_invocation_baseline(&latest).is_err());

        let selection = SettingsSaveIntent::plugin_selection(None, None);
        assert!(
            selection
                .changed_owned_fields(&latest, &written)
                .contains(&"paste_sequence".into())
        );
        selection.overlay_applied(&mut latest, &written);
        assert_eq!(latest.paste_sequence, written.paste_sequence);
    }

    #[test]
    fn paste_settings_save_publishes_after_acknowledgement_and_reopens_committed_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.enable_toasts = false;
        baseline.save(&path).unwrap();
        let (context, mut app) = test_app(directory.path(), baseline.clone());
        app.open_paste_sequence_settings_dialog();
        app.settings_editor.paste_sequence.next_hotkey = Some("Ctrl+F9".into());
        app.settings_editor.paste_cancel_enabled = false;
        app.settings_editor.paste_sequence.escape_cancel_enabled = false;
        app.settings_editor
            .paste_sequence
            .keep_dialog_visible_during_playback = true;
        let desired = app.settings_editor.to_settings(&baseline).unwrap();
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        app.begin_settings_save_with_prepare(
            &context,
            SettingsSaveIntent::general(desired.clone(), &baseline),
            move |settings| {
                assert_eq!(settings.paste_sequence, desired.paste_sequence);
                client.prepare(settings)
            },
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected preparation")
        };
        complete_prepare(request, 80);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected application")
        };
        assert_eq!(
            app.settings_editor.baseline_settings.paste_sequence,
            baseline.paste_sequence
        );
        assert!(!app.settings_editor.paste_cancel_enabled);
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();
        drain_until_complete(&mut app, &context);
        assert!(!app.settings_editor.paste_cancel_enabled);
        assert_eq!(
            app.settings_editor.paste_sequence.next_hotkey.as_deref(),
            Some("Ctrl+F9")
        );
        assert!(
            app.settings_editor
                .paste_sequence
                .keep_dialog_visible_during_playback
        );
        app.show_settings = false;
        app.open_paste_sequence_settings_dialog();
        let reopened = &app.settings_editor.paste_sequence;
        assert_eq!(reopened.next_hotkey.as_deref(), Some("Ctrl+F9"));
        assert!(reopened.cancel_hotkey.is_none());
        assert!(!reopened.escape_cancel_enabled);
        assert!(reopened.keep_dialog_visible_during_playback);
        assert!(
            Settings::load(&path)
                .unwrap()
                .paste_sequence
                .keep_dialog_visible_during_playback
        );
        assert_eq!(Settings::load(&path).unwrap().hotkey, baseline.hotkey);
    }

    #[test]
    fn rollback_restores_owned_fields_and_plugin_keys_without_replacing_latest_map() {
        let before = Settings::default();
        let mut desired = before.clone();
        desired.hotkey = Some("F7".into());
        desired.show_launcher_icon = false;
        desired.show_launcher_title = false;
        desired
            .plugin_settings
            .insert("owned".into(), serde_json::json!({"v": 2}));
        let intent = SettingsSaveIntent::general(desired.clone(), &before);
        let mut written = before.clone();
        intent.apply(&mut written);
        let mut latest = written.clone();
        latest.theme.mode = crate::settings::ThemeMode::Dark;
        latest
            .plugin_settings
            .insert("independent".into(), serde_json::json!(true));

        let conflicts = intent.rollback_owned(&mut latest, &before, &written);

        assert!(conflicts.is_empty());
        assert_eq!(latest.hotkey, before.hotkey);
        assert!(latest.show_launcher_icon);
        assert!(latest.show_launcher_title);
        assert!(!latest.plugin_settings.contains_key("owned"));
        assert_eq!(
            latest.plugin_settings["independent"],
            serde_json::json!(true)
        );
        assert_eq!(latest.theme.mode, crate::settings::ThemeMode::Dark);
    }

    #[test]
    fn rollback_preserves_concurrent_change_to_same_owned_plugin_key() {
        let before = Settings::default();
        let mut desired = before.clone();
        desired
            .plugin_settings
            .insert("screen_draw".into(), serde_json::json!({"v": 2}));
        let intent = SettingsSaveIntent::general(desired.clone(), &before);
        let mut written = before.clone();
        intent.apply(&mut written);
        let mut latest = written.clone();
        latest
            .plugin_settings
            .insert("screen_draw".into(), serde_json::json!({"v": 3}));

        let conflicts = intent.rollback_owned(&mut latest, &before, &written);

        assert_eq!(
            latest.plugin_settings["screen_draw"],
            serde_json::json!({"v": 3})
        );
        assert_eq!(conflicts, ["plugin_settings.screen_draw"]);
    }

    #[test]
    fn plugin_selection_rollback_compares_reloaded_membership_and_preserves_later_writes() {
        let before = Settings::default();
        let mut written = before.clone();
        written.enabled_plugins = Some(HashSet::from(["emoji".into(), "qr".into()]));
        written.enabled_capabilities = Some(HashMap::from([("emoji".into(), vec!["search".into()])]));
        let intent = SettingsSaveIntent::plugin_selection(None, None);

        let mut serialized = serde_json::to_value(&written).unwrap();
        serialized["enabled_plugins"].as_array_mut().unwrap().reverse();
        let mut reloaded: Settings = serde_json::from_value(serialized).unwrap();
        reloaded.enabled_capabilities = Some(HashMap::from([("qr".into(), vec!["search".into()])]));
        assert_eq!(intent.rollback_owned(&mut reloaded, &before, &written), ["enabled_capabilities"]);
        assert_eq!(reloaded.enabled_plugins, before.enabled_plugins);
        assert_eq!(reloaded.enabled_capabilities.as_ref().unwrap()["qr"], ["search"]);

        let mut later = written.clone();
        later.enabled_plugins = Some(HashSet::from(["qr".into()]));
        assert_eq!(intent.rollback_owned(&mut later, &before, &written), ["enabled_plugins"]);
        assert_eq!(later.enabled_plugins, Some(HashSet::from(["qr".into()])));
        assert_eq!(later.enabled_capabilities, before.enabled_capabilities);

        let mut unchanged = written.clone();
        unchanged.enabled_plugins = None;
        assert!(intent.rollback_owned(&mut unchanged, &written, &written).is_empty());
        assert_eq!(unchanged.enabled_plugins, None);
    }

    #[test]
    fn plugin_selection_compares_membership_without_serialization_order() {
        let mut committed = Settings::default();
        committed.enabled_plugins = Some(HashSet::from(["emoji".into(), "qr".into()]));
        let mut latest = committed.clone();
        let intent = SettingsSaveIntent::plugin_selection(None, None);
        let latest_value = serde_json::to_value(&latest).unwrap();
        let mut committed_value = latest_value.clone();
        committed_value["enabled_plugins"].as_array_mut().unwrap().reverse();
        assert_ne!(latest_value["enabled_plugins"], committed_value["enabled_plugins"]);
        assert!(!SettingsSaveIntent::owned_field_changed(
            "enabled_plugins", &latest, &committed, &latest_value, &committed_value
        ));
        assert!(intent.changed_owned_fields(&latest, &committed).is_empty());

        latest.enabled_plugins = Some(HashSet::from(["emoji".into()]));
        assert_eq!(intent.changed_owned_fields(&latest, &committed), ["enabled_plugins"]);
        latest.enabled_plugins = Some(HashSet::new());
        committed.enabled_plugins = None;
        assert_eq!(intent.changed_owned_fields(&latest, &committed), ["enabled_plugins"]);
        latest.enabled_plugins = None;
        latest.enabled_capabilities = Some(HashMap::from([("emoji".into(), vec!["search".into()])]));
        assert_eq!(intent.changed_owned_fields(&latest, &committed), ["enabled_capabilities"]);
    }

    #[test]
    fn plugin_selection_intent_preserves_latest_other_settings_and_plugin_settings() {
        let mut latest = Settings::default();
        latest.theme.mode = crate::settings::ThemeMode::Dark;
        latest
            .plugin_settings
            .insert("file_search".into(), serde_json::json!({"limit": 2}));
        let intent = SettingsSaveIntent::plugin_selection(
            Some(HashSet::from(["screen_draw".into()])),
            Some(HashMap::from([(
                "screen_draw".into(),
                vec!["global-shortcuts".into()],
            )])),
        );

        intent.apply(&mut latest);

        assert_eq!(
            latest.enabled_plugins,
            Some(HashSet::from(["screen_draw".into()]))
        );
        assert_eq!(latest.theme.mode, crate::settings::ThemeMode::Dark);
        assert_eq!(
            latest.plugin_settings["file_search"],
            serde_json::json!({"limit": 2})
        );
    }

    #[test]
    fn preparation_failure_does_not_change_settings_bytes() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let before_bytes = std::fs::read(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );

        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected preparation request")
        };
        request
            .complete(Err(HotkeyReconfigurationError::Validation(
                "injected route conflict".into(),
            )))
            .unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(result.unwrap_err().contains("injected route conflict"));
        assert!(!reconciliation_required);
        assert_eq!(std::fs::read(&path).unwrap(), before_bytes);
    }

    #[test]
    fn persistence_failure_cancels_prepared_route_before_returning() {
        let directory = tempfile::tempdir().unwrap();
        let settings_directory = directory.path().join("settings");
        std::fs::create_dir(&settings_directory).unwrap();
        let path = settings_directory
            .join("settings.json")
            .to_string_lossy()
            .into_owned();
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let directory_for_prepare = settings_directory.clone();
        let (worker, _messages) = spawn_save(
            path,
            intent,
            SettingsSaveSource::General,
            move |settings| {
                std::fs::remove_dir_all(&directory_for_prepare).unwrap();
                std::fs::write(&directory_for_prepare, b"blocked settings directory").unwrap();
                client_for_worker.prepare(settings)
            },
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected hotkey preparation")
        };
        complete_prepare(request, 82);
        let HotkeyRuntimeMessage::Cancel(cancellation) = next_runtime_message(&owner) else {
            panic!("persistence failure should cancel the dormant route")
        };
        cancellation
            .complete_restored(HotkeyReconfigurationError::TransactionCancelled)
            .unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(result.unwrap_err().contains("settings persistence failed"));
        assert!(!reconciliation_required);
        assert!(settings_directory.is_file());
    }

    #[test]
    fn acknowledged_apply_publication_merges_post_persistence_unrelated_writes() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        let mut screen_draw = crate::screen_draw::ScreenDrawSettings::default();
        screen_draw.emergency_hotkey =
            crate::screen_draw::HotkeyChord::from_unchecked("Ctrl+Shift+F12");
        baseline.plugin_settings.insert(
            "screen_draw".into(),
            serde_json::to_value(screen_draw).unwrap(),
        );
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );

        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepared hotkey route")
        };
        complete_prepare(request, 71);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected persisted route apply")
        };
        assert_eq!(application.settings().hotkey.as_deref(), Some("F8"));
        Settings::update(&path, |latest| {
            latest.theme.mode = crate::settings::ThemeMode::Dark;
            latest.mkmacro_properties.master_open = true;
            latest.mkmacro_properties.focus_steps = true;
            let mut screen_draw: crate::screen_draw::ScreenDrawSettings =
                serde_json::from_value(latest.plugin_settings["screen_draw"].clone())?;
            screen_draw.emergency_hotkey =
                crate::screen_draw::HotkeyChord::from_unchecked("Ctrl+Shift+F11");
            screen_draw.default_thickness = 12.0;
            latest
                .plugin_settings
                .insert("screen_draw".into(), serde_json::to_value(screen_draw)?);
            Ok(())
        })
        .unwrap();
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        let completion = result.unwrap();
        assert!(!reconciliation_required);
        assert_eq!(completion.settings.hotkey.as_deref(), Some("F8"));
        assert_eq!(
            completion.settings.theme.mode,
            crate::settings::ThemeMode::Dark
        );
        assert!(completion.settings.mkmacro_properties.master_open);
        assert!(completion.settings.mkmacro_properties.focus_steps);
        assert!(
            completion
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("screen_draw.emergency_hotkey"))
        );
        let published_screen_draw: crate::screen_draw::ScreenDrawSettings =
            serde_json::from_value(completion.settings.plugin_settings["screen_draw"].clone())
                .unwrap();
        assert_eq!(
            published_screen_draw.emergency_hotkey.as_str(),
            "Ctrl+Shift+F12"
        );
        assert_eq!(published_screen_draw.default_thickness, 12.0);
        let saved = Settings::load(&path).unwrap();
        assert_eq!(saved.hotkey.as_deref(), Some("F8"));
        assert_eq!(saved.theme.mode, crate::settings::ThemeMode::Dark);
        assert!(saved.mkmacro_properties.master_open);
        assert!(saved.mkmacro_properties.focus_steps);
        let saved_screen_draw: crate::screen_draw::ScreenDrawSettings =
            serde_json::from_value(saved.plugin_settings["screen_draw"].clone()).unwrap();
        assert_eq!(
            saved_screen_draw.emergency_hotkey.as_str(),
            "Ctrl+Shift+F11"
        );
        assert_eq!(saved_screen_draw.default_thickness, 12.0);
    }

    #[test]
    fn plugin_selection_publication_keeps_acknowledged_hotkey_after_later_route_write() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = SettingsSaveIntent::plugin_selection(
            Some(HashSet::from(["screen_draw".into()])),
            Some(HashMap::from([(
                "screen_draw".into(),
                vec!["global-shortcuts".into()],
            )])),
        );
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::PluginSelection,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected plugin-selection preparation")
        };
        complete_prepare(request, 79);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected plugin-selection Apply")
        };
        Settings::update(&path, |latest| {
            latest.hotkey = Some("F9".into());
            Ok(())
        })
        .unwrap();
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        let completion = result.unwrap();
        assert!(!reconciliation_required);
        assert_eq!(completion.settings.hotkey.as_deref(), Some("F2"));
        assert!(
            completion
                .warning
                .as_deref()
                .is_some_and(|warning| warning.contains("hotkey"))
        );
        assert_eq!(Settings::load(&path).unwrap().hotkey.as_deref(), Some("F9"));
    }

    #[test]
    fn confirmed_runtime_failure_rolls_back_owned_fields_and_keeps_concurrent_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepared hotkey route")
        };
        complete_prepare(request, 72);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected persisted route apply")
        };
        Settings::update(&path, |latest| {
            latest.theme.mode = crate::settings::ThemeMode::Dark;
            latest.mkmacro_properties.master_open = true;
            latest.mkmacro_properties.focus_steps = true;
            Ok(())
        })
        .unwrap();
        application
            .complete_restored(HotkeyReconfigurationError::RuntimeTransition(
                "injected failure".into(),
            ))
            .unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(result.is_err());
        assert!(!reconciliation_required);
        let saved = Settings::load(&path).unwrap();
        assert_eq!(saved.hotkey, baseline.hotkey);
        assert_eq!(saved.theme.mode, crate::settings::ThemeMode::Dark);
        assert!(saved.mkmacro_properties.master_open);
        assert!(saved.mkmacro_properties.focus_steps);
    }

    #[test]
    fn rollback_conflict_preserves_later_owned_field_write_and_requests_reconciliation() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected hotkey preparation")
        };
        complete_prepare(request, 80);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected route Apply")
        };
        Settings::update(&path, |latest| {
            latest.hotkey = Some("F9".into());
            Ok(())
        })
        .unwrap();
        application
            .complete_restored(HotkeyReconfigurationError::RuntimeTransition(
                "injected failure".into(),
            ))
            .unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(
            result
                .unwrap_err()
                .contains("concurrent writes prevented rollback of owned fields")
        );
        assert!(reconciliation_required);
        assert_eq!(Settings::load(&path).unwrap().hotkey.as_deref(), Some("F9"));
    }

    #[test]
    fn failed_rollback_reports_reconciliation_when_settings_storage_disappears() {
        let directory = tempfile::tempdir().unwrap();
        let settings_directory = directory.path().join("settings");
        std::fs::create_dir(&settings_directory).unwrap();
        let path = settings_directory
            .join("settings.json")
            .to_string_lossy()
            .into_owned();
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected hotkey preparation")
        };
        complete_prepare(request, 81);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected route Apply")
        };
        std::fs::remove_dir_all(&settings_directory).unwrap();
        std::fs::write(&settings_directory, b"blocked settings directory").unwrap();
        application
            .complete_restored(HotkeyReconfigurationError::RuntimeTransition(
                "injected failure".into(),
            ))
            .unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(
            result
                .unwrap_err()
                .contains("restoring this save's persisted fields failed")
        );
        assert!(reconciliation_required);
        assert!(settings_directory.is_file());
    }

    #[test]
    fn apply_never_enqueued_rolls_back_owned_fields_and_preserves_unrelated_write() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let path_for_prepare = path.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| {
                Settings::update(&path_for_prepare, |latest| {
                    latest.theme.mode = crate::settings::ThemeMode::Dark;
                    Ok(())
                })
                .unwrap();
                client_for_worker.prepare(settings)
            },
            Duration::from_secs(2),
            Duration::from_secs(2),
        );

        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected hotkey preparation")
        };
        drop(owner);
        complete_prepare(request, 78);

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(
            result
                .unwrap_err()
                .contains("hotkey apply was not enqueued"),
            "failed save should report its rejected Apply submission"
        );
        assert!(!reconciliation_required);
        let saved = Settings::load(&path).unwrap();
        assert_eq!(saved.hotkey, baseline.hotkey);
        assert_eq!(saved.theme.mode, crate::settings::ThemeMode::Dark);
    }

    #[test]
    fn apply_timeout_waits_for_authoritative_applied_receipt_before_rollback() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (worker, messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| client_for_worker.prepare(settings),
            Duration::from_millis(10),
            Duration::from_millis(100),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepared hotkey route")
        };
        complete_prepare(request, 73);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected persisted route apply")
        };
        let HotkeyRuntimeMessage::Cancel(mut cancellation) = next_runtime_message(&owner) else {
            panic!("expected timeout cancellation")
        };
        cancellation.defer_terminal();
        assert!(matches!(
            messages.recv_timeout(Duration::from_secs(1)).unwrap(),
            SettingsSaveWorkerMessage::ReconciliationRequired { .. }
        ));
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        let completion = result.unwrap();
        assert!(!reconciliation_required);
        assert_eq!(completion.settings.hotkey.as_deref(), Some("F8"));
        assert_eq!(Settings::load(&path).unwrap().hotkey.as_deref(), Some("F8"));
    }

    #[test]
    fn invocation_baseline_is_checked_inside_settings_update_after_preparation() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.save(&path).unwrap();
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let path_for_prepare = path.clone();
        let client_for_worker = client.clone();
        let (worker, _messages) = spawn_save(
            path.clone(),
            intent,
            SettingsSaveSource::General,
            move |settings| {
                Settings::update(&path_for_prepare, |latest| {
                    latest.hotkey = Some("F9".into());
                    Ok(())
                })
                .unwrap();
                client_for_worker.prepare(settings)
            },
            Duration::from_secs(2),
            Duration::from_secs(2),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected prepared hotkey route")
        };
        complete_prepare(request, 74);
        let HotkeyRuntimeMessage::Cancel(cancellation) = next_runtime_message(&owner) else {
            panic!("route baseline conflict should cancel the prepared route")
        };
        cancellation
            .complete_restored(HotkeyReconfigurationError::TransactionCancelled)
            .unwrap();

        let (result, reconciliation_required) = worker.join().unwrap();
        assert!(
            result
                .unwrap_err()
                .contains("changed since this editor was opened")
        );
        assert!(!reconciliation_required);
        assert_eq!(Settings::load(&path).unwrap().hotkey.as_deref(), Some("F9"));
        assert!(owner.try_recv().unwrap().is_none());
    }

    #[test]
    fn hidden_settings_editor_completes_and_a_second_save_uses_the_new_baseline() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.enable_toasts = false;
        baseline.mkmacro_properties.master_open = true;
        baseline.save(&path).unwrap();
        let (context, mut app) = test_app(directory.path(), baseline.clone());
        app.settings_editor.hotkey = "F7".into();
        app.settings_editor.show_launcher_icon = false;
        app.settings_editor.show_launcher_title = false;
        let mut first_desired = baseline.clone();
        first_desired.hotkey = Some("F7".into());
        first_desired.show_launcher_icon = false;
        first_desired.show_launcher_title = false;
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let first_client = client.clone();
        app.begin_settings_save_with_prepare(
            &context,
            SettingsSaveIntent::general(first_desired, &baseline),
            move |settings| first_client.prepare(settings),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected first preparation")
        };
        complete_prepare(request, 75);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected first apply")
        };
        let staged = Settings::load(&path).unwrap();
        assert!(!staged.show_launcher_icon && !staged.show_launcher_title);
        assert!(app.show_launcher_icon && app.show_launcher_title);
        app.show_settings = false;
        app.drain_settings_save(&context);
        assert_eq!(app.hotkey_str, baseline.hotkey);
        assert!(app.show_launcher_icon && app.show_launcher_title);
        assert_eq!(
            app.settings_editor.baseline_settings.hotkey,
            baseline.hotkey
        );
        app.show_settings = true;
        app.drain_settings_save(&context);
        assert_eq!(app.hotkey_str, baseline.hotkey);
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();
        drain_until_complete(&mut app, &context);
        assert_eq!(app.hotkey_str.as_deref(), Some("F7"));
        assert!(!app.show_launcher_icon && !app.show_launcher_title);
        assert_eq!(
            app.settings_editor.baseline_settings.hotkey.as_deref(),
            Some("F7")
        );
        assert!(!app.settings_editor.baseline_settings.show_launcher_icon);
        assert!(!app.settings_editor.baseline_settings.show_launcher_title);
        assert!(
            app.settings_editor
                .baseline_settings
                .mkmacro_properties
                .master_open
        );

        let second_baseline = app.settings_editor.baseline_settings.clone();
        app.settings_editor.hotkey = "F8".into();
        app.settings_editor.show_launcher_icon = true;
        app.settings_editor.show_launcher_title = true;
        let second_desired = app.settings_editor.to_settings(&second_baseline).unwrap();
        let second_client = client.clone();
        app.begin_settings_save_with_prepare(
            &context,
            SettingsSaveIntent::general(second_desired, &second_baseline),
            move |settings| second_client.prepare(settings),
        );
        let HotkeyRuntimeMessage::Prepare(request) = next_runtime_message(&owner) else {
            panic!("expected second preparation")
        };
        complete_prepare(request, 76);
        let HotkeyRuntimeMessage::Apply(application) = next_runtime_message(&owner) else {
            panic!("expected second apply")
        };
        assert!(!app.show_launcher_icon && !app.show_launcher_title);
        let applied = AppliedHotkeyReconfiguration {
            request_id: application.request_id(),
            generation: application.generation(),
        };
        application.complete_applied(applied).unwrap();
        drain_until_complete(&mut app, &context);
        assert_eq!(app.hotkey_str.as_deref(), Some("F8"));
        assert!(app.show_launcher_icon && app.show_launcher_title);
        let persisted = Settings::load(&path).unwrap();
        let (_, relaunched_app) = test_app(directory.path(), persisted.clone());
        assert!(relaunched_app.show_launcher_icon && relaunched_app.show_launcher_title);
        assert!(persisted.mkmacro_properties.master_open);
        assert!(
            relaunched_app
                .mkmacro_dialog
                .mkmacro_properties_preferences
                .master_open
        );
        assert_eq!(
            app.settings_editor.baseline_settings.hotkey.as_deref(),
            Some("F8")
        );
        assert_eq!(Settings::load(&path).unwrap().hotkey.as_deref(), Some("F8"));
        app.settings_save_workers.join_all();
    }

    #[test]
    fn shutdown_persists_latest_pad_display_choice_before_save_acknowledgement() {
        let _guard = crate::gui::TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let baseline = Settings::default();
        baseline.save(&path).unwrap();
        let (context, mut app) = test_app(directory.path(), baseline.clone());
        let old_choice = crate::settings::CalculationPadDisplayPreferences {
            word_wrap: true,
            ..baseline.calculation_pad_display
        };
        let original = baseline.calculation_pad_display;
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (continue_prepare, wait_for_prepare) = mpsc::channel();
        app.begin_settings_save_with_prepare(
            &context,
            SettingsSaveIntent::calculation_pad_display(old_choice),
            move |settings| {
                wait_for_prepare.recv().unwrap();
                client_for_worker.prepare(settings)
            },
        );
        app.calculation_pad_dialog
            .initialize_display_preferences(original);
        app.calculation_pad_display_unacknowledged = true;
        app.pending_calculation_pad_display_preference = Some(original);
        Settings::update(&path, |settings| {
            settings.calculation_pad_display = old_choice;
            Ok(())
        })
        .unwrap();
        app.window_size = (777, 555);
        app.prepare_settings_save_shutdown();
        drop(owner);
        continue_prepare.send(()).unwrap();
        app.settings_save_workers.join_all();

        let saved = Settings::load(&path).unwrap();
        assert_eq!(saved.calculation_pad_display, original);
        assert_eq!(saved.window_size, Some((777, 555)));
        assert_eq!(saved.hotkey, baseline.hotkey);
    }

    #[test]
    fn shutdown_closes_worker_admission_and_persists_deferred_close_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let mut baseline = Settings::default();
        baseline.hotkey = Some("F2".into());
        baseline.window_size = Some((430, 310));
        baseline.save(&path).unwrap();
        let (context, mut app) = test_app(directory.path(), baseline.clone());
        app.window_size = (777, 555);
        let intent = intent_with_hotkey(&baseline, "F8");
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (continue_prepare, wait_for_prepare) = mpsc::channel();
        app.begin_settings_save_with_prepare(&context, intent, move |settings| {
            wait_for_prepare.recv().unwrap();
            client_for_worker.prepare(settings)
        });

        app.prepare_settings_save_shutdown();
        drop(owner);
        continue_prepare.send(()).unwrap();
        let receipt = app.settings_save_workers.join_all_checked();
        app.drain_settings_save(&context);

        assert!(receipt.is_clean());
        let saved = Settings::load(&path).unwrap();
        assert_eq!(saved.window_size, Some((777, 555)));
        assert_eq!(saved.hotkey, baseline.hotkey);
        assert!(!app.settings_save_pending());
        assert!(
            app.settings_save_workers.spawn(|| {}).is_err(),
            "shutdown must reject new save workers"
        );
    }

    #[test]
    fn shutdown_receipt_keeps_panics_seen_by_early_reap_and_final_join() {
        for early_reap in [false, true] {
            let workers = SettingsSaveWorkerRegistry::default();
            let (entered, entered_rx) = mpsc::channel();
            let (release, release_rx) = mpsc::channel();
            workers
                .spawn(move || {
                    entered.send(()).unwrap();
                    release_rx.recv().unwrap();
                    panic!("injected settings worker panic");
                })
                .unwrap();
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            release.send(()).unwrap();

            if early_reap {
                let deadline = Instant::now() + Duration::from_secs(5);
                loop {
                    let finished = workers
                        .0
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .workers
                        .iter()
                        .any(JoinHandle::is_finished);
                    if finished {
                        break;
                    }
                    assert!(Instant::now() < deadline, "worker did not finish");
                    thread::yield_now();
                }
                workers.reap_finished();
            }

            let receipt = workers.join_all_checked();
            assert_eq!(
                receipt.worker_panics,
                vec!["injected settings worker panic".to_owned()]
            );
            assert!(
                receipt
                    .failure_summary()
                    .unwrap()
                    .contains("settings save worker panicked: injected settings worker panic")
            );
        }
    }

    #[test]
    fn checked_shutdown_sees_early_reaped_panic_while_payload_drop_is_blocked() {
        let workers = SettingsSaveWorkerRegistry::default();
        let (worker_entered, worker_entered_rx) = mpsc::channel();
        let (panic_now, panic_now_rx) = mpsc::channel();
        let (payload_drop_entered, payload_drop_entered_rx) = mpsc::channel();
        let (release_payload_drop, release_payload_drop_rx) = mpsc::channel();
        let (registry_locks_free, registry_locks_free_rx) = mpsc::channel();
        let payload_workers = workers.clone();
        workers
            .spawn(move || {
                worker_entered.send(()).unwrap();
                panic_now_rx.recv().unwrap();
                std::panic::panic_any(PanicDropGate {
                    workers: payload_workers,
                    entered: payload_drop_entered,
                    release: release_payload_drop_rx,
                    registry_locks_free,
                });
            })
            .unwrap();
        worker_entered_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        panic_now.send(()).unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let finished = workers
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .workers
                .iter()
                .any(JoinHandle::is_finished);
            if finished {
                break;
            }
            assert!(Instant::now() < deadline, "worker did not finish");
            thread::yield_now();
        }

        let reaper_workers = workers.clone();
        let reaper = thread::spawn(move || reaper_workers.reap_finished());
        payload_drop_entered_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();

        let (join_started, join_started_rx) = mpsc::channel();
        let (join_completed, join_completed_rx) = mpsc::channel();
        let join_workers = workers.clone();
        let checked_join = thread::spawn(move || {
            join_started.send(()).unwrap();
            join_completed
                .send(join_workers.join_all_checked())
                .unwrap();
        });
        join_started_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let receipt_while_drop_is_blocked = join_completed_rx.recv_timeout(Duration::from_secs(5));

        release_payload_drop.send(()).unwrap();
        let payload_locks_were_free = registry_locks_free_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        reaper.join().unwrap();
        checked_join.join().unwrap();
        let receipt = receipt_while_drop_is_blocked.unwrap_or_else(|_| {
            panic!("checked shutdown did not publish the early reaper's panic before payload drop")
        });
        assert_eq!(receipt.worker_panics, vec!["non-string panic payload"]);
        assert!(!receipt.is_clean());
        assert!(
            payload_locks_were_free,
            "panic payload destructor ran while a registry lock was held"
        );
    }

    #[test]
    fn final_join_releases_registry_locks_before_dropping_panic_payload() {
        let workers = SettingsSaveWorkerRegistry::default();
        let (payload_drop_entered, payload_drop_entered_rx) = mpsc::channel();
        let (release_payload_drop, release_payload_drop_rx) = mpsc::channel();
        let (registry_locks_free, registry_locks_free_rx) = mpsc::channel();
        let payload_workers = workers.clone();
        workers
            .spawn(move || {
                std::panic::panic_any(PanicDropGate {
                    workers: payload_workers,
                    entered: payload_drop_entered,
                    release: release_payload_drop_rx,
                    registry_locks_free,
                });
            })
            .unwrap();

        let first_workers = workers.clone();
        let first_join = thread::spawn(move || first_workers.join_all_checked());
        payload_drop_entered_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();

        let second_workers = workers.clone();
        let (second_completed, second_completed_rx) = mpsc::channel();
        let second_join = thread::spawn(move || {
            second_completed
                .send(second_workers.join_all_checked())
                .unwrap();
        });
        let second_receipt_while_drop_is_blocked =
            second_completed_rx.recv_timeout(Duration::from_secs(5));

        release_payload_drop.send(()).unwrap();
        let payload_locks_were_free = registry_locks_free_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let first_receipt = first_join.join().unwrap();
        second_join.join().unwrap();
        let second_receipt = second_receipt_while_drop_is_blocked.unwrap_or_else(|_| {
            panic!("concurrent checked join waited for arbitrary panic payload destruction")
        });
        assert_eq!(
            first_receipt.worker_panics,
            vec!["non-string panic payload"]
        );
        assert_eq!(second_receipt.worker_panics, first_receipt.worker_panics);
        assert!(
            payload_locks_were_free,
            "panic payload destructor ran while a registry lock was held"
        );
    }

    #[test]
    fn direct_close_preference_failure_is_in_checked_shutdown_receipt() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        Settings::default().save(&path).unwrap();
        let (_context, mut app) = test_app(directory.path(), Settings::default());

        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        app.prepare_settings_save_shutdown();

        let receipt = app.settings_save_workers.join_all_checked();
        let summary = receipt.failure_summary().unwrap();
        assert!(summary.contains("failed to persist launcher close preferences"));
        assert!(receipt.ensure_clean().is_err());
    }

    #[test]
    fn deferred_close_preference_failure_is_in_checked_shutdown_receipt() {
        let directory = tempfile::tempdir().unwrap();
        let path = save_path(directory.path());
        let baseline = Settings::default();
        baseline.save(&path).unwrap();
        let (context, mut app) = test_app(directory.path(), baseline.clone());
        let (client, owner, _wake) = crate::hotkey::reconfiguration::test_reconfiguration_runtime();
        let client_for_worker = client.clone();
        let (prepare_entered, prepare_entered_rx) = mpsc::channel();
        let (continue_prepare, wait_for_prepare) = mpsc::channel();
        app.begin_settings_save_with_prepare(
            &context,
            intent_with_hotkey(&baseline, "F8"),
            move |settings| {
                prepare_entered.send(()).unwrap();
                wait_for_prepare.recv().unwrap();
                client_for_worker.prepare(settings)
            },
        );
        prepare_entered_rx
            .recv_timeout(Duration::from_secs(5))
            .unwrap();

        app.prepare_settings_save_shutdown();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        drop(owner);
        continue_prepare.send(()).unwrap();

        let receipt = app.settings_save_workers.join_all_checked();
        let summary = receipt.failure_summary().unwrap();
        assert!(
            summary
                .contains("failed to persist launcher preferences during settings-save shutdown")
        );
        assert!(receipt.ensure_clean().is_err());
    }

    #[test]
    fn utility_dialog_sizes_retry_all_retained_failures() {
        use crate::settings::utility_dialog_sizes::{
            PreferredWindowSize, UtilitySizeMutation, UtilityToolKey,
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::create_dir(&path).unwrap();
        let path_text = path.to_string_lossy().into_owned();
        let workers = SettingsSaveWorkerRegistry::default();
        let first = UtilityToolKey::parse("diff").unwrap();
        let second = UtilityToolKey::parse("file-preview").unwrap();
        let wait_for_writer = || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while workers.utility_size_writer_active() && Instant::now() < deadline {
                thread::yield_now();
            }
            assert!(!workers.utility_size_writer_active());
        };
        for key in [first, second] {
            workers.queue_utility_size_mutation(
                path_text.clone(), key,
                UtilitySizeMutation::Set(PreferredWindowSize::new(720.0, 480.0).unwrap()),
            ).unwrap();
            wait_for_writer();
            assert!(workers.utility_size_write_failure(key).is_some());
        }
        std::fs::remove_dir(&path).unwrap();
        Settings::default().save(&path_text).unwrap();
        workers.retry_utility_size_mutations(path_text.clone()).unwrap();
        wait_for_writer();

        assert!(workers.utility_size_write_failure(first).is_none());
        assert!(workers.utility_size_write_failure(second).is_none());
        let saved = Settings::load(&path_text).unwrap();
        assert_eq!(saved.utility_dialog_sizes.preferred(first), Some(PreferredWindowSize::new(720.0, 480.0).unwrap()));
        assert_eq!(saved.utility_dialog_sizes.preferred(second), Some(PreferredWindowSize::new(720.0, 480.0).unwrap()));
    }

    #[test]
    fn utility_dialog_sizes_writer_coalesces_and_retries_failed_intent() {
        use crate::settings::utility_dialog_sizes::{
            PreferredWindowSize, UtilitySizeMutation, UtilityToolKey,
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::create_dir(&path).unwrap();
        let path_text = path.to_string_lossy().into_owned();
        let key = UtilityToolKey::parse("diff").unwrap();
        let workers = SettingsSaveWorkerRegistry::default();

        workers
            .queue_utility_size_mutation(
                path_text.clone(),
                key,
                UtilitySizeMutation::Set(PreferredWindowSize::new(640.0, 480.0).unwrap()),
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while workers.utility_size_writer_active() && Instant::now() < deadline {
            thread::yield_now();
        }
        assert!(
            !workers.utility_size_writer_active(),
            "failed writer must retire promptly"
        );
        assert!(workers.utility_size_write_error(key).is_some());

        std::fs::remove_dir(&path).unwrap();
        Settings::default().save(&path_text).unwrap();
        workers
            .retry_utility_size_mutations(path_text.clone())
            .unwrap();
        workers
            .queue_utility_size_mutation(
                path_text.clone(),
                key,
                UtilitySizeMutation::Set(PreferredWindowSize::new(900.0, 700.0).unwrap()),
            )
            .unwrap();
        workers.join_all();

        let saved = Settings::load(&path_text).unwrap();
        assert_eq!(
            saved.utility_dialog_sizes.preferred(key),
            Some(PreferredWindowSize::new(900.0, 700.0).unwrap())
        );
        assert_eq!(workers.utility_size_write_error(key), None);
        let acknowledgements = workers.drain_utility_size_acknowledgements();
        assert_eq!(acknowledgements.len(), 1);
        assert_eq!(acknowledgements[0].key, key);
        assert_eq!(acknowledgements[0].revision, UtilitySizeRevision(2));
        assert_eq!(
            acknowledgements[0].preference,
            UtilitySizePreference::Preferred(PreferredWindowSize::new(900.0, 700.0).unwrap())
        );
        assert!(workers.utility_size_shutdown_failures().is_empty());
        assert!(
            workers
                .queue_utility_size_mutation(path_text, key, UtilitySizeMutation::Reset,)
                .is_err()
        );
    }

    #[test]
    fn utility_dialog_sizes_writer_rejects_path_mismatch_before_queueing() {
        use crate::settings::utility_dialog_sizes::{
            PreferredWindowSize, UtilitySizeMutation, UtilityToolKey,
        };

        let directory = tempfile::tempdir().unwrap();
        let path_a = directory.path().join("a/settings.json");
        let path_b = directory.path().join("b/settings.json");
        std::fs::create_dir_all(path_a.parent().unwrap()).unwrap();
        Settings::default().save(path_a.to_str().unwrap()).unwrap();
        let workers = SettingsSaveWorkerRegistry::default();
        let diff = UtilityToolKey::parse("diff").unwrap();
        let preview = UtilityToolKey::parse("file-preview").unwrap();
        workers
            .queue_utility_size_mutation(
                path_a.to_string_lossy().into_owned(),
                diff,
                UtilitySizeMutation::Set(PreferredWindowSize::new(700.0, 500.0).unwrap()),
            )
            .unwrap();
        let mismatched = workers.queue_utility_size_mutation(
            path_b.to_string_lossy().into_owned(),
            preview,
            UtilitySizeMutation::Set(PreferredWindowSize::new(800.0, 600.0).unwrap()),
        );
        workers.join_all();

        assert!(mismatched.unwrap_err().contains("already bound"));
        assert!(!path_b.exists());
        let saved = Settings::load(path_a.to_str().unwrap()).unwrap();
        assert_eq!(
            saved.utility_dialog_sizes.preferred(diff),
            Some(PreferredWindowSize::new(700.0, 500.0).unwrap())
        );
        assert_eq!(
            saved.utility_dialog_sizes.preference(preview),
            crate::settings::UtilitySizePreference::Missing
        );
    }

    #[test]
    fn utility_dialog_sizes_newer_pending_write_survives_old_ack_and_shutdown() {
        use crate::settings::utility_dialog_sizes::{
            PreferredWindowSize, UtilitySizeMutation, UtilityToolKey,
        };
        use std::sync::atomic::{AtomicBool, Ordering};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let path_text = path.to_string_lossy().into_owned();
        Settings::default().save(&path_text).unwrap();
        let key = UtilityToolKey::parse("diff").unwrap();
        let (started_sender, started_receiver) = mpsc::channel();
        let (release_sender, release_receiver) = mpsc::channel();
        let release_receiver = Arc::new(Mutex::new(release_receiver));
        let first_write = Arc::new(AtomicBool::new(true));
        let before_write = {
            let release_receiver = Arc::clone(&release_receiver);
            let first_write = Arc::clone(&first_write);
            Arc::new(move |_key: UtilityToolKey, revision: UtilitySizeRevision| {
                if revision.0 == 1 && first_write.swap(false, Ordering::AcqRel) {
                    let _ = started_sender.send(revision);
                    let _ = release_receiver
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(5));
                }
            })
        };
        let workers = SettingsSaveWorkerRegistry::default();
        workers.set_utility_size_before_write_hook(before_write);
        let first_queued = workers.queue_utility_size_mutation(
            path_text.clone(),
            key,
            UtilitySizeMutation::Set(PreferredWindowSize::new(640.0, 480.0).unwrap()),
        );
        let entered = started_receiver.recv_timeout(Duration::from_secs(5));
        let newer_queued = workers.queue_utility_size_mutation(
            path_text.clone(),
            key,
            UtilitySizeMutation::Set(PreferredWindowSize::new(920.0, 720.0).unwrap()),
        );
        let path_mismatch = workers.queue_utility_size_mutation(
            directory
                .path()
                .join("other.json")
                .to_string_lossy()
                .into_owned(),
            UtilityToolKey::parse("file-preview").unwrap(),
            UtilitySizeMutation::Reset,
        );
        workers.begin_shutdown();
        let after_shutdown =
            workers.queue_utility_size_mutation(path_text.clone(), key, UtilitySizeMutation::Reset);
        let _ = release_sender.send(());
        workers.join_all();

        assert!(first_queued.is_ok());
        assert_eq!(entered.unwrap().0, 1);
        assert!(newer_queued.is_ok());
        assert!(path_mismatch.unwrap_err().contains("already bound"));
        assert!(after_shutdown.unwrap_err().contains("shutting down"));
        assert!(workers.utility_size_shutdown_failures().is_empty());
        let saved = Settings::load(&path_text).unwrap();
        assert_eq!(
            saved.utility_dialog_sizes.preferred(key),
            Some(PreferredWindowSize::new(920.0, 720.0).unwrap())
        );
        let acknowledgements = workers.drain_utility_size_acknowledgements();
        assert_eq!(acknowledgements.len(), 1);
        assert_eq!(acknowledgements[0].revision, UtilitySizeRevision(2));
        assert_eq!(
            acknowledgements[0].preference,
            UtilitySizePreference::Preferred(PreferredWindowSize::new(920.0, 720.0).unwrap())
        );
        assert_eq!(
            workers.utility_size_latest_revision(key),
            Some(UtilitySizeRevision(2))
        );
    }

    #[test]
    fn utility_dialog_sizes_later_native_write_recovers_failed_inflight_size() {
        use crate::settings::utility_dialog_sizes::{
            NativeWindowGeometry, PreferredWindowSize, SavedWindowPosition, UtilitySizeMutation,
            UtilityToolKey,
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let path_text = path.to_string_lossy().into_owned();
        Settings::default().save(&path_text).unwrap();
        let key = UtilityToolKey::parse("calculation-pad").unwrap();
        let size = PreferredWindowSize::new(640.0, 480.0).unwrap();
        let geometry = NativeWindowGeometry::new(
            SavedWindowPosition::new(-1280.0, -100.0).unwrap(),
            PreferredWindowSize::new(920.0, 700.0).unwrap(),
            1.5,
        )
        .unwrap();

        let (first_started_sender, first_started_receiver) = mpsc::channel();
        let (first_release_sender, first_release_receiver) = mpsc::channel();
        let (second_started_sender, second_started_receiver) = mpsc::channel();
        let (second_release_sender, second_release_receiver) = mpsc::channel();
        let first_release_receiver = Arc::new(Mutex::new(first_release_receiver));
        let second_release_receiver = Arc::new(Mutex::new(second_release_receiver));
        let before_write = {
            let first_release_receiver = Arc::clone(&first_release_receiver);
            let second_release_receiver = Arc::clone(&second_release_receiver);
            Arc::new(move |_key: UtilityToolKey, revision: UtilitySizeRevision| {
                let (sender, receiver) = match revision.0 {
                    1 => (&first_started_sender, &first_release_receiver),
                    2 => (&second_started_sender, &second_release_receiver),
                    _ => return,
                };
                let _ = sender.send(revision);
                let _ = receiver
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5));
            })
        };
        let workers = SettingsSaveWorkerRegistry::default();
        workers.set_utility_size_before_write_hook(before_write);
        workers
            .queue_utility_size_mutation(path_text.clone(), key, UtilitySizeMutation::Set(size))
            .unwrap();
        assert_eq!(
            first_started_receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap(),
            UtilitySizeRevision(1)
        );

        // Make the in-flight size write fail, then queue an independent
        // geometry update before allowing the worker to continue.
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        workers
            .queue_utility_size_mutation(
                path_text.clone(),
                key,
                UtilitySizeMutation::SetNative(geometry),
            )
            .unwrap();
        first_release_sender.send(()).unwrap();
        assert_eq!(
            second_started_receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap(),
            UtilitySizeRevision(2)
        );

        // The newer revision is now processing the merged intent. Restore a
        // valid settings file so that the retry can commit both components.
        std::fs::remove_dir(&path).unwrap();
        Settings::default().save(&path_text).unwrap();
        second_release_sender.send(()).unwrap();
        workers.join_all();

        let saved = Settings::load(&path_text).unwrap();
        assert_eq!(saved.utility_dialog_sizes.preferred(key), Some(size));
        assert_eq!(
            saved.utility_dialog_sizes.native_geometry(key),
            Some(geometry)
        );
        assert_eq!(workers.utility_size_write_error(key), None);
        assert!(workers.utility_size_shutdown_failures().is_empty());

        let acknowledgements = workers.drain_utility_size_acknowledgements();
        assert_eq!(
            acknowledgements.len(),
            1,
            "the failed stale revision is not published"
        );
        assert_eq!(acknowledgements[0].revision, UtilitySizeRevision(2));
        assert!(acknowledgements[0].affects_size);
        assert_eq!(
            acknowledgements[0].preference,
            UtilitySizePreference::Preferred(size)
        );
        assert_eq!(acknowledgements[0].native_geometry, Some(geometry));
    }

    #[test]
    fn utility_dialog_sizes_latest_size_after_reset_survives_older_write_failure() {
        use crate::settings::utility_dialog_sizes::{
            PreferredWindowSize, UtilitySizeMutation, UtilityToolKey,
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let path_text = path.to_string_lossy().into_owned();
        Settings::default().save(&path_text).unwrap();
        let key = UtilityToolKey::parse("calculation-pad").unwrap();
        let old_size = PreferredWindowSize::new(640.0, 480.0).unwrap();
        let latest_size = PreferredWindowSize::new(920.0, 720.0).unwrap();

        let (first_started_sender, first_started_receiver) = mpsc::channel();
        let (first_release_sender, first_release_receiver) = mpsc::channel();
        let (latest_started_sender, latest_started_receiver) = mpsc::channel();
        let (latest_release_sender, latest_release_receiver) = mpsc::channel();
        let first_release_receiver = Arc::new(Mutex::new(first_release_receiver));
        let latest_release_receiver = Arc::new(Mutex::new(latest_release_receiver));
        let before_write = {
            let first_release_receiver = Arc::clone(&first_release_receiver);
            let latest_release_receiver = Arc::clone(&latest_release_receiver);
            Arc::new(move |_key: UtilityToolKey, revision: UtilitySizeRevision| {
                let (sender, receiver) = match revision.0 {
                    1 => (&first_started_sender, &first_release_receiver),
                    3 => (&latest_started_sender, &latest_release_receiver),
                    _ => return,
                };
                let _ = sender.send(revision);
                let _ = receiver
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5));
            })
        };
        let workers = SettingsSaveWorkerRegistry::default();
        workers.set_utility_size_before_write_hook(before_write);
        workers
            .queue_utility_size_mutation(path_text.clone(), key, UtilitySizeMutation::Set(old_size))
            .unwrap();
        assert_eq!(
            first_started_receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap(),
            UtilitySizeRevision(1)
        );

        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        workers
            .queue_utility_size_mutation(path_text.clone(), key, UtilitySizeMutation::Reset)
            .unwrap();
        workers
            .queue_utility_size_mutation(
                path_text.clone(),
                key,
                UtilitySizeMutation::Set(latest_size),
            )
            .unwrap();
        first_release_sender.send(()).unwrap();
        assert_eq!(
            latest_started_receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap(),
            UtilitySizeRevision(3)
        );

        std::fs::remove_dir(&path).unwrap();
        Settings::default().save(&path_text).unwrap();
        latest_release_sender.send(()).unwrap();
        workers.join_all();

        let saved = Settings::load(&path_text).unwrap();
        assert_eq!(saved.utility_dialog_sizes.preferred(key), Some(latest_size));
        assert_eq!(saved.utility_dialog_sizes.native_geometry(key), None);
        assert_eq!(workers.utility_size_write_error(key), None);
        let acknowledgements = workers.drain_utility_size_acknowledgements();
        assert_eq!(acknowledgements.len(), 1);
        assert_eq!(acknowledgements[0].revision, UtilitySizeRevision(3));
        assert!(acknowledgements[0].affects_size);
        assert_eq!(
            acknowledgements[0].preference,
            UtilitySizePreference::Preferred(latest_size)
        );
    }

    #[test]
    fn utility_dialog_sizes_shutdown_reports_retained_unsaved_intent() {
        use crate::settings::utility_dialog_sizes::{
            PreferredWindowSize, UtilitySizeMutation, UtilityToolKey,
        };

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        let key = UtilityToolKey::parse("diff").unwrap();
        let workers = SettingsSaveWorkerRegistry::default();
        workers
            .queue_utility_size_mutation(
                path.to_string_lossy().into_owned(),
                key,
                UtilitySizeMutation::Set(PreferredWindowSize::new(720.0, 480.0).unwrap()),
            )
            .unwrap();

        let receipt = workers.join_all_checked();
        let failures = workers.utility_size_shutdown_failures();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].key, key);
        assert_eq!(failures[0].revision, UtilitySizeRevision(1));
        assert!(failures[0].error.contains("failed to persist"));
        assert!(
            receipt
                .failure_summary()
                .unwrap()
                .contains("diff size revision 1")
        );
        assert_eq!(workers.utility_size_shutdown_failures(), failures);
        assert!(workers.drain_utility_size_acknowledgements().is_empty());
    }

    #[test]
    fn utility_dialog_sizes_survive_stale_general_apply_ack_and_rollback() {
        use crate::settings::utility_dialog_sizes::{PreferredWindowSize, UtilityToolKey};

        let key = UtilityToolKey::parse("diff").unwrap();
        let size = |width| PreferredWindowSize::new(width, 500.0).unwrap();
        let mut baseline = Settings::default();
        baseline.utility_dialog_sizes.set(key, size(600.0)).unwrap();
        let mut desired = baseline.clone();
        desired.hotkey = Some("F8".into());
        desired.utility_dialog_sizes.set(key, size(700.0)).unwrap();
        let intent = SettingsSaveIntent::general(desired, &baseline);

        let mut latest = baseline.clone();
        latest.utility_dialog_sizes.set(key, size(800.0)).unwrap();
        intent.apply(&mut latest);
        assert_eq!(latest.hotkey.as_deref(), Some("F8"));
        assert_eq!(
            latest.utility_dialog_sizes.preferred(key),
            Some(size(800.0))
        );

        let committed = latest.clone();
        latest.utility_dialog_sizes.set(key, size(900.0)).unwrap();
        intent.overlay_applied(&mut latest, &committed);
        assert_eq!(
            latest.utility_dialog_sizes.preferred(key),
            Some(size(900.0))
        );

        let before = baseline;
        let written = committed;
        latest.utility_dialog_sizes.set(key, size(1000.0)).unwrap();
        let conflicts = intent.rollback_owned(&mut latest, &before, &written);
        assert!(conflicts.is_empty());
        assert_eq!(
            latest.utility_dialog_sizes.preferred(key),
            Some(size(1000.0))
        );
    }

    #[test]
    fn utility_presentations_survive_stale_general_apply_ack_and_rollback() {
        let key = UtilityToolKey::parse("batch-rename").unwrap();
        let mut baseline = Settings::default();
        baseline
            .utility_presentations
            .set(key, RememberedPresentation::Docked)
            .unwrap();
        let mut desired = baseline.clone();
        desired.hotkey = Some("F8".into());
        let intent = SettingsSaveIntent::general(desired, &baseline);
        let mut latest = baseline.clone();
        latest
            .utility_presentations
            .set(key, RememberedPresentation::Popout)
            .unwrap();
        intent.apply(&mut latest);
        assert_eq!(
            latest.utility_presentations.get(key),
            Some(RememberedPresentation::Popout)
        );
        let committed = latest.clone();
        latest
            .utility_presentations
            .set(key, RememberedPresentation::Docked)
            .unwrap();
        intent.overlay_applied(&mut latest, &committed);
        assert_eq!(
            latest.utility_presentations.get(key),
            Some(RememberedPresentation::Docked)
        );
        assert!(
            intent
                .rollback_owned(&mut latest, &baseline, &committed)
                .is_empty()
        );
        assert_eq!(
            latest.utility_presentations.get(key),
            Some(RememberedPresentation::Docked)
        );
    }

    #[test]
    fn utility_workers_preserve_raw_settings_and_siblings() {
        use crate::settings::utility_dialog_sizes::{PreferredWindowSize, UtilitySizeMutation};
        use std::collections::BTreeMap;

        type RawObject = BTreeMap<String, Box<serde_json::value::RawValue>>;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let source = r#"{ "opaque": { "large": 1234567890123456789012345, "escaped": "\u0061" }, "utility_dialog_sizes": { "version": 2, "entries": { "diff": { "state": "reset" }, "file-preview": { "state": "reset", "native": null } } }, "utility_presentations": { "version": 1, "entries": { "hash-generator": "docked", "batch-rename": "p\u006fpout" } } }"#;
        std::fs::write(&path, source).unwrap();
        let path_text = path.to_string_lossy().into_owned();
        let size_key = UtilityToolKey::parse("diff").unwrap();
        let presentation_key = UtilityToolKey::parse("hash-generator").unwrap();
        let size = PreferredWindowSize::new(900.0, 700.0).unwrap();
        let workers = SettingsSaveWorkerRegistry::default();

        assert_eq!(
            workers
                .queue_utility_size_mutation(
                    path_text.clone(),
                    size_key,
                    UtilitySizeMutation::Set(size)
                )
                .unwrap(),
            UtilitySizeRevision(1)
        );
        assert_eq!(
            workers
                .queue_utility_presentation(
                    path_text,
                    presentation_key,
                    RememberedPresentation::Popout
                )
                .unwrap(),
            1
        );
        workers.join_all_checked().ensure_clean().unwrap();
        assert_eq!(
            workers.drain_utility_size_acknowledgements(),
            vec![UtilitySizeAcknowledgement {
                key: size_key,
                revision: UtilitySizeRevision(1),
                preference: UtilitySizePreference::Preferred(size),
                native_geometry: None,
                affects_size: true,
            }]
        );
        assert_eq!(
            workers.drain_utility_presentation_acks(),
            vec![(presentation_key, 1, RememberedPresentation::Popout)]
        );

        let saved = Settings::load(path.to_str().unwrap()).unwrap();
        assert_eq!(saved.utility_dialog_sizes.preferred(size_key), Some(size));
        assert_eq!(
            saved.utility_presentations.get(presentation_key),
            Some(RememberedPresentation::Popout)
        );
        let root: RawObject = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            root["opaque"].get(),
            r#"{ "large": 1234567890123456789012345, "escaped": "\u0061" }"#
        );
        let sizes: RawObject = serde_json::from_str(root["utility_dialog_sizes"].get()).unwrap();
        let size_entries: RawObject = serde_json::from_str(sizes["entries"].get()).unwrap();
        assert_eq!(
            size_entries["file-preview"].get(),
            r#"{ "state": "reset", "native": null }"#
        );
        let presentations: RawObject =
            serde_json::from_str(root["utility_presentations"].get()).unwrap();
        let presentation_entries: RawObject =
            serde_json::from_str(presentations["entries"].get()).unwrap();
        assert_eq!(
            presentation_entries["batch-rename"].get(),
            r#""p\u006fpout""#
        );
    }

    #[test]
    fn utility_presentation_newer_write_wins_inflight_ack_and_shutdown() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let path = path.to_string_lossy().into_owned();
        Settings::default().save(&path).unwrap();
        let key = UtilityToolKey::parse("batch-rename").unwrap();
        let workers = SettingsSaveWorkerRegistry::default();
        let (entered, observed) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        workers.set_utility_presentation_before_write_hook(Arc::new(move |_, revision| {
            if revision == 1 {
                entered.send(()).unwrap();
                wait.lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            }
        }));
        assert_eq!(
            workers
                .queue_utility_presentation(path.clone(), key, RememberedPresentation::Popout)
                .unwrap(),
            1
        );
        observed.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            workers
                .queue_utility_presentation(path.clone(), key, RememberedPresentation::Docked)
                .unwrap(),
            2
        );
        release.send(()).unwrap();
        workers.join_all();
        assert_eq!(
            workers.drain_utility_presentation_acks(),
            vec![(key, 2, RememberedPresentation::Docked)]
        );
        assert_eq!(
            Settings::load(&path)
                .unwrap()
                .utility_presentations
                .get(key),
            Some(RememberedPresentation::Docked)
        );
        assert!(workers.utility_presentation_shutdown_failures().is_empty());
    }

    #[test]
    fn utility_presentation_failed_write_is_retained_and_reported_on_shutdown() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let original = serde_json::json!({"utility_presentations":{"version":99,"entries":{"future-tool":"other"}}});
        std::fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
        let path = path.to_string_lossy().into_owned();
        let key = UtilityToolKey::parse("batch-rename").unwrap();
        let workers = SettingsSaveWorkerRegistry::default();
        workers
            .queue_utility_presentation(path.clone(), key, RememberedPresentation::Popout)
            .unwrap();
        let receipt = workers.join_all_checked();
        let failures = workers.utility_presentation_shutdown_failures();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, key);
        assert!(failures[0].2.contains("unsupported"));
        assert!(
            receipt
                .failure_summary()
                .unwrap()
                .contains("batch-rename presentation revision 1")
        );
        let after: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(after, original);
    }
}
