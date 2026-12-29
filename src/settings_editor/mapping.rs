use super::state::SettingsEditor;
use crate::hotkey::parse_hotkey;
use crate::plugins::screenshot::ScreenshotPluginSettings;
use crate::settings::{NoteSettings, QueryResultsLayoutSettings, Settings};

impl SettingsEditor {
    pub fn from_settings(settings: &Settings) -> Self {
        let hotkey = settings.hotkey.clone().unwrap_or_default();
        let hotkey_valid = parse_hotkey(&hotkey).is_some();
        let default_hotkey = Settings::default().hotkey.unwrap_or_else(|| "F2".into());
        let last_valid_hotkey = if hotkey_valid {
            hotkey.clone()
        } else {
            default_hotkey.clone()
        };
        let quit_hotkey = settings.quit_hotkey.clone().unwrap_or_default();
        let quit_hotkey_enabled = settings.quit_hotkey.is_some();
        let quit_hotkey_valid = if quit_hotkey_enabled {
            parse_hotkey(&quit_hotkey).is_some()
        } else {
            true
        };
        let last_valid_quit_hotkey = if quit_hotkey_valid {
            quit_hotkey.clone()
        } else {
            String::new()
        };
        let help_hotkey = settings.help_hotkey.clone().unwrap_or_default();
        let help_hotkey_enabled = settings.help_hotkey.is_some();
        let help_hotkey_valid = if help_hotkey_enabled {
            parse_hotkey(&help_hotkey).is_some()
        } else {
            true
        };
        let last_valid_help_hotkey = if help_hotkey_valid {
            help_hotkey.clone()
        } else {
            String::new()
        };
        let recording_stop_hotkey = settings.recording_stop_hotkey.clone().unwrap_or_default();
        let recording_stop_hotkey_enabled = settings.recording_stop_hotkey.is_some();
        let recording_stop_hotkey_valid = if recording_stop_hotkey_enabled {
            parse_hotkey(&recording_stop_hotkey).is_some()
                && parse_hotkey(&recording_stop_hotkey)
                    .is_none_or(|hotkey| hotkey.key != crate::hotkey::Key::Escape)
        } else {
            true
        };
        let last_valid_recording_stop_hotkey = if recording_stop_hotkey_valid {
            recording_stop_hotkey.clone()
        } else {
            String::new()
        };
        let follow_mouse = settings.follow_mouse;
        let (static_enabled, _, _) = Self::normalized_static_settings(
            follow_mouse,
            settings.static_location_enabled,
            settings.static_pos.unwrap_or((0, 0)),
            settings.static_size.unwrap_or((400, 220)),
        );
        let mut s = Self {
            hosted_actions: None,
            search_catalog: super::catalog::SettingsCatalog::default(),
            catalog_plugin_revision: None,
            settings_search_query: String::new(),
            settings_search_match_query: String::new(),
            settings_search_match_revision: None,
            settings_search_match_ids: Vec::new(),
            settings_search_selected_id: None,
            settings_search_page: 0,
            settings_search_response_owner_instance: None,
            settings_search_query_response_id: None,
            settings_search_result_response_ids: Vec::new(),
            pending_settings_navigation: None,
            restart_confirmation: None,
            next_restart_confirmation_generation: 0,
            settings_navigation_highlight: None,
            #[cfg(feature = "qa-framebuffer-capture")]
            settings_navigation_qa_paint: None,
            next_settings_navigation_token: 1,
            search_enter_consumption_pending: false,
            baseline_settings: settings.clone(),
            utility_dialog_size_selected_tool:
                crate::settings::utility_dialog_sizes::UtilityToolKey::parse("action-sheet").ok(),
            paste_sequence: settings.paste_sequence.clone(),
            paste_next_enabled: settings.paste_sequence.next_hotkey.is_some(),
            paste_cancel_enabled: settings.paste_sequence.cancel_hotkey.is_some(),
            hotkey,
            hotkey_valid,
            last_valid_hotkey,
            quit_hotkey_enabled,
            quit_hotkey,
            quit_hotkey_valid,
            last_valid_quit_hotkey,
            help_hotkey_enabled,
            help_hotkey,
            help_hotkey_valid,
            last_valid_help_hotkey,
            recording_stop_hotkey_enabled,
            recording_stop_hotkey,
            recording_stop_hotkey_valid,
            last_valid_recording_stop_hotkey,
            radial_enabled: settings.radial.enabled,
            radial_shared_tap_hold: settings.radial.shared_tap_hold,
            radial_hold_threshold_ms: settings.radial.hold_threshold_ms,
            radial_tooltip_scope: settings.radial.tooltip_scope,
            radial_tooltip_delay_ms: settings.radial.tooltip_delay_ms,
            radial_show_expected_layout_diagnostics: settings
                .radial
                .show_expected_layout_diagnostics,
            radial_default_menu_id: settings
                .radial
                .default_menu_id
                .as_ref()
                .map(|id| id.as_str().to_owned())
                .unwrap_or_default(),
            radial_default_interaction: settings.radial.default_interaction,
            radial_default_submenu_presentation: settings.radial.default_submenu_presentation,
            radial_safety_policy: settings.radial.safety_policy,
            radial_default_item_input_scope: settings.radial.default_item_input_scope,
            radial_global_item_inputs: settings.radial.global_item_inputs,
            radial_designer: settings.radial_designer.clone(),
            debug_logging: settings.debug_logging,
            show_toasts: settings.enable_toasts,
            show_inline_errors: settings.show_inline_errors,
            show_error_toasts: settings.show_error_toasts,
            toast_duration: settings.toast_duration,
            offscreen_x: settings.offscreen_pos.unwrap_or((2000, 2000)).0,
            offscreen_y: settings.offscreen_pos.unwrap_or((2000, 2000)).1,
            window_w: settings.window_size.unwrap_or((400, 220)).0,
            window_h: settings.window_size.unwrap_or((400, 220)).1,
            note_panel_w: settings.note_panel_default_size.0,
            note_panel_h: settings.note_panel_default_size.1,
            note_save_on_close: settings.note_save_on_close,
            note_confirm_discard_unsaved_changes: settings.note_confirm_discard_unsaved_changes,
            note_always_overwrite: settings.note_always_overwrite,
            calculation_pad_remember_source: settings.calculation_pad_remember_source,
            programmer_inspector: settings.programmer_inspector,
            note_images_as_links: settings.note_images_as_links,
            note_show_details: settings.note_show_details,
            note_more_limit: settings.note_more_limit,
            note_rich_markdown_enabled: settings.note.rich_markdown_enabled,
            note_task_lists_enabled: settings.note.task_lists_enabled,
            note_interactive_checkboxes_enabled: settings.note.interactive_checkboxes_enabled,
            note_collapsible_sections_enabled: settings.note.collapsible_sections_enabled,
            note_outline_sidebar_enabled: settings.note.outline_sidebar_enabled,
            note_outline_sidebar_default_open: settings.note.outline_sidebar_default_open,
            note_split_view_enabled: settings.note.split_view_enabled,
            note_default_view_mode: settings.note.default_view_mode,
            note_callouts_enabled: settings.note.callouts_enabled,
            note_backlinks_enabled: settings.note.backlinks_enabled,
            note_aliases_enabled: settings.note.aliases_enabled,
            note_templates_enabled: settings.note.templates_enabled,
            note_max_outline_depth: settings.note.max_outline_depth.clamp(1, 6),
            note_collapsed_sections_persist: settings.note.collapsed_sections_persist,
            query_scale: settings.query_scale.unwrap_or(1.0),
            list_scale: settings.list_scale.unwrap_or(1.0),
            history_limit: settings.history_limit,
            clipboard_limit: settings.clipboard_limit,
            fuzzy_weight: settings.fuzzy_weight,
            usage_weight: settings.usage_weight,
            match_exact: settings.match_exact,
            page_jump: settings.page_jump,
            query_results_layout_enabled: settings.query_results_layout.enabled,
            query_results_layout_rows: settings.query_results_layout.rows.max(1),
            query_results_layout_cols: settings.query_results_layout.cols.max(1),
            query_results_layout_respect_plugin_capability: settings
                .query_results_layout
                .respect_plugin_capability,
            query_results_layout_plugin_opt_out: settings
                .query_results_layout
                .plugin_opt_out
                .join(", "),
            follow_mouse,
            static_enabled,
            static_x: settings.static_pos.unwrap_or((0, 0)).0,
            static_y: settings.static_pos.unwrap_or((0, 0)).1,
            static_w: settings.static_size.unwrap_or((400, 220)).0,
            static_h: settings.static_size.unwrap_or((400, 220)).1,
            hide_after_run: settings.hide_after_run,
            always_on_top: settings.always_on_top,
            show_launcher_icon: settings.show_launcher_icon,
            show_launcher_title: settings.show_launcher_title,
            experimental_jump_mode_enabled: settings.experimental_jump_mode_enabled,
            jump_mode_activation_chord: settings.jump_mode_activation_chord.canonical_text(),
            jump_mode_hint_alphabet: settings.jump_mode_hint_alphabet.canonical_text(),
            timer_refresh: settings.timer_refresh,
            disable_timer_updates: settings.disable_timer_updates,
            preserve_command: settings.preserve_command,
            clear_query_after_run: settings.clear_query_after_run,
            require_confirm_destructive: settings.require_confirm_destructive,
            query_autocomplete: settings.query_autocomplete,
            net_refresh: settings.net_refresh,
            net_unit: settings.net_unit,
            screenshot_dir: settings.screenshot_dir.clone().unwrap_or_default(),
            screenshot_save_file: settings.screenshot_save_file,
            screenshot_auto_save: settings.screenshot_auto_save,
            screenshot_use_editor: settings.screenshot_use_editor,
            reduce_dashboard_work_when_unfocused: settings.reduce_dashboard_work_when_unfocused,
            show_dashboard_diagnostics: settings.show_dashboard_diagnostics,
            dashboard_enabled: settings.dashboard.enabled,
            dashboard_path: settings
                .dashboard
                .config_path
                .clone()
                .unwrap_or_else(|| "dashboard.json".into()),
            dashboard_default_location: settings
                .dashboard
                .default_location
                .clone()
                .unwrap_or_default(),
            dashboard_show_when_empty: settings.dashboard.show_when_query_empty,
            plugin_settings: settings.plugin_settings.clone(),
            plugins_expanded: false,
            expand_request: None,
            confirm_clipboard_modify_factory_reset: false,
            #[cfg(test)]
            test_search_query_response: None,
            #[cfg(test)]
            test_search_query_clip_rect: None,
            #[cfg(test)]
            test_settings_window_state: None,
            #[cfg(test)]
            test_search_result_responses: Vec::new(),
            #[cfg(test)]
            test_search_page_responses: Vec::new(),
            #[cfg(test)]
            test_fuzzy_weight_response_ids: None,
            #[cfg(test)]
            test_last_navigation_focus: None,
            #[cfg(test)]
            test_last_dedicated_navigation_focus: None,
            #[cfg(test)]
            test_last_navigation_highlight: None,
            #[cfg(test)]
            test_last_navigation_diagnostic: None,
            #[cfg(test)]
            test_root_escape_preflight: None,
            #[cfg(test)]
            test_search_navigation_history: Vec::new(),
            #[cfg(test)]
            test_search_navigation_trace_started: false,
            #[cfg(test)]
            test_hotkey_directory_button: None,
            #[cfg(test)]
            test_notes_external_open_response: None,
        };
        s.plugin_settings
            .entry("screenshot".into())
            .or_insert_with(|| {
                serde_json::json!({
                    "screenshot_dir": s.screenshot_dir.clone(),
                    "screenshot_save_file": s.screenshot_save_file,
                    "screenshot_auto_save": s.screenshot_auto_save,
                    "screenshot_use_editor": s.screenshot_use_editor,
                })
            });
        s
    }

    pub(crate) fn sync_from_plugin_settings(&mut self) {
        if let Some(val) = self.plugin_settings.get("clipboard")
            && let Ok(cfg) = serde_json::from_value::<
                crate::plugins::clipboard::ClipboardPluginSettings,
            >(val.clone())
        {
            self.clipboard_limit = cfg.max_entries;
        }
        if let Some(val) = self.plugin_settings.get("network")
            && let Ok(cfg) = serde_json::from_value::<crate::plugins::network::NetworkPluginSettings>(
                val.clone(),
            )
        {
            self.net_refresh = cfg.refresh_rate;
            self.net_unit = cfg.unit;
        }
        if let Some(val) = self.plugin_settings.get("history")
            && let Ok(cfg) = serde_json::from_value::<crate::plugins::history::HistoryPluginSettings>(
                val.clone(),
            )
        {
            self.history_limit = cfg.max_entries;
        }
        if let Some(val) = self.plugin_settings.get("screenshot")
            && let Ok(cfg) = serde_json::from_value::<ScreenshotPluginSettings>(val.clone())
        {
            self.screenshot_dir = cfg.screenshot_dir;
            self.screenshot_save_file = cfg.screenshot_save_file;
            self.screenshot_auto_save = cfg.screenshot_auto_save;
            self.screenshot_use_editor = cfg.screenshot_use_editor;
        }
    }

    pub fn get_plugin_setting_value(&self, name: &str) -> Option<&serde_json::Value> {
        self.plugin_settings.get(name)
    }

    pub fn set_plugin_setting_value(&mut self, name: &str, value: serde_json::Value) {
        self.plugin_settings.insert(name.to_string(), value);
        self.sync_from_plugin_settings();
    }

    pub fn to_settings(&self, current: &Settings) -> Result<Settings, String> {
        let (jump_mode_activation_chord, jump_mode_hint_alphabet) = self.jump_preferences()?;
        let (static_location_enabled, static_pos, static_size) = Self::normalized_static_settings(
            self.follow_mouse,
            self.static_enabled,
            (self.static_x, self.static_y),
            (self.static_w, self.static_h),
        );
        Ok(Settings {
            paste_sequence: self.paste_sequence_preferences(),
            hotkey: if self.hotkey.trim().is_empty() {
                None
            } else {
                Some(self.hotkey.clone())
            },
            quit_hotkey: if !self.quit_hotkey_enabled || self.quit_hotkey.trim().is_empty() {
                None
            } else {
                Some(self.quit_hotkey.clone())
            },
            help_hotkey: if !self.help_hotkey_enabled || self.help_hotkey.trim().is_empty() {
                None
            } else {
                Some(self.help_hotkey.clone())
            },
            recording_stop_hotkey: if !self.recording_stop_hotkey_enabled
                || self.recording_stop_hotkey.trim().is_empty()
            {
                None
            } else {
                Some(self.recording_stop_hotkey.clone())
            },
            index_paths: current.index_paths.clone(),
            max_indexed_items: current.max_indexed_items,
            plugin_dirs: current.plugin_dirs.clone(),
            enabled_plugins: current.enabled_plugins.clone(),
            enabled_capabilities: current.enabled_capabilities.clone(),
            debug_logging: self.debug_logging,
            log_file: current.log_file.clone(),
            enable_toasts: self.show_toasts,
            show_inline_errors: self.show_inline_errors,
            show_error_toasts: self.show_error_toasts,
            toast_duration: self.toast_duration,
            offscreen_pos: Some((self.offscreen_x, self.offscreen_y)),
            window_size: Some((self.window_w, self.window_h)),
            note_panel_default_size: (
                self.note_panel_w.clamp(200.0, 2000.0),
                self.note_panel_h.clamp(150.0, 1600.0),
            ),
            note_save_on_close: self.note_save_on_close,
            note_confirm_discard_unsaved_changes: self.note_confirm_discard_unsaved_changes,
            note_always_overwrite: self.note_always_overwrite,
            calculation_pad_remember_source: self.calculation_pad_remember_source,
            programmer_inspector: self.programmer_inspector,
            calculation_pad_display: current.calculation_pad_display,
            password_generator: current.password_generator.clone(),
            note_images_as_links: self.note_images_as_links,
            note_show_details: self.note_show_details,
            note_more_limit: self.note_more_limit,
            query_scale: Some(self.query_scale),
            list_scale: Some(self.list_scale),
            history_limit: self.history_limit,
            clipboard_limit: self.clipboard_limit,
            fuzzy_weight: self.fuzzy_weight,
            usage_weight: self.usage_weight,
            match_exact: self.match_exact,
            page_jump: self.page_jump,
            query_results_layout: QueryResultsLayoutSettings {
                enabled: self.query_results_layout_enabled,
                rows: self.query_results_layout_rows.max(1),
                cols: self.query_results_layout_cols.max(1),
                respect_plugin_capability: self.query_results_layout_respect_plugin_capability,
                plugin_opt_out: self
                    .query_results_layout_plugin_opt_out
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect(),
            },
            follow_mouse: self.follow_mouse,
            static_location_enabled,
            static_pos,
            static_size,
            hide_after_run: self.hide_after_run,
            always_on_top: self.always_on_top,
            show_launcher_icon: self.show_launcher_icon,
            show_launcher_title: self.show_launcher_title,
            experimental_jump_mode_enabled: self.experimental_jump_mode_enabled,
            jump_mode_activation_chord,
            jump_mode_hint_alphabet,
            timer_refresh: self.timer_refresh,
            disable_timer_updates: self.disable_timer_updates,
            preserve_command: self.preserve_command,
            clear_query_after_run: self.clear_query_after_run,
            require_confirm_destructive: self.require_confirm_destructive,
            query_autocomplete: self.query_autocomplete,
            net_refresh: self.net_refresh,
            net_unit: self.net_unit,
            screenshot_dir: if self.screenshot_dir.trim().is_empty() {
                None
            } else {
                Some(self.screenshot_dir.clone())
            },
            screenshot_save_file: self.screenshot_save_file,
            screenshot_auto_save: self.screenshot_auto_save,
            screenshot_use_editor: self.screenshot_use_editor,
            plugin_settings: self.plugin_settings.clone(),
            show_examples: current.show_examples,
            pinned_panels: current.pinned_panels.clone(),
            reduce_dashboard_work_when_unfocused: self.reduce_dashboard_work_when_unfocused,
            show_dashboard_diagnostics: self.show_dashboard_diagnostics,
            dashboard: crate::settings::DashboardSettings {
                enabled: self.dashboard_enabled,
                config_path: if self.dashboard_path.trim().is_empty() {
                    None
                } else {
                    Some(self.dashboard_path.clone())
                },
                default_location: if self.dashboard_default_location.trim().is_empty() {
                    None
                } else {
                    Some(self.dashboard_default_location.clone())
                },
                show_when_query_empty: self.dashboard_show_when_empty,
            },
            theme: current.theme.clone(),
            note: NoteSettings {
                rich_markdown_enabled: self.note_rich_markdown_enabled,
                task_lists_enabled: self.note_task_lists_enabled,
                interactive_checkboxes_enabled: self.note_interactive_checkboxes_enabled,
                collapsible_sections_enabled: self.note_collapsible_sections_enabled,
                outline_sidebar_enabled: self.note_outline_sidebar_enabled,
                outline_sidebar_default_open: self.note_outline_sidebar_default_open,
                split_view_enabled: self.note_split_view_enabled,
                default_view_mode: self.note_default_view_mode,
                callouts_enabled: self.note_callouts_enabled,
                backlinks_enabled: self.note_backlinks_enabled,
                aliases_enabled: self.note_aliases_enabled,
                templates_enabled: self.note_templates_enabled,
                max_outline_depth: self.note_max_outline_depth.clamp(1, 6),
                collapsed_sections_persist: self.note_collapsed_sections_persist,
            },
            note_graph: current.note_graph.clone(),
            multi_manager: current.multi_manager.clone(),
            coordinate_tool: current.coordinate_tool.clone(),
            radial: self.radial_settings(),
            // The Designer persists independently from this editor.  Use the
            // latest settings snapshot supplied by the caller so an older
            // SettingsEditor cannot overwrite a concurrent Designer update.
            radial_designer: current.radial_designer.clone(),
            // MkMacro view preferences are independent of this editor's
            // draft and may have changed while the dialog was open.
            mkmacro_properties: current.mkmacro_properties.clone(),
            // Utility sizes are independent of this editor draft and can be
            // updated while the Settings window is open.
            utility_dialog_sizes: current.utility_dialog_sizes.clone(),
            utility_presentations: current.utility_presentations.clone(),
            table_utility_resources: current.table_utility_resources,
            radial_submenu_migration: current.radial_submenu_migration.clone(),
        })
    }

    pub(crate) fn reverse_restart_preflight(&self) -> Result<(), String> {
        let mut candidate = self.clone();
        candidate
            .validate_before_save()
            .map_err(|error| format!("{error}. Correct or cancel the Settings draft before restarting."))?;
        candidate.sync_from_plugin_settings();
        let current = candidate
            .to_settings(&self.baseline_settings)
            .map_err(|error| format!("Settings could not be validated: {error}"))?;

        // Constructing the baseline through the same editor projection keeps
        // synthesized defaults (such as Screenshot plugin settings) from
        // creating a false dirty result.
        let mut baseline_editor = Self::new_with_plugins(&self.baseline_settings);
        baseline_editor.sync_from_plugin_settings();
        let baseline = baseline_editor
            .to_settings(&self.baseline_settings)
            .map_err(|error| format!("Saved Settings could not be projected: {error}"))?;
        let current = serde_json::to_value(current)
            .map_err(|error| format!("Settings projection failed: {error}"))?;
        let baseline = serde_json::to_value(baseline)
            .map_err(|error| format!("Saved Settings projection failed: {error}"))?;
        if current != baseline {
            return Err(
                "Settings has unsaved changes. Save or Cancel the draft before restarting."
                    .to_owned(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::SettingsEditor;
    use crate::plugins::clipboard_modify::ClipboardModifyPluginSettings;
    use crate::plugins::note::NotePluginSettings;
    use crate::plugins::screenshot::ScreenshotPluginSettings;
    use crate::settings::Settings;

    #[test]
    fn recording_stop_shortcut_round_trips_and_can_be_disabled() {
        let mut settings = Settings::default();
        assert_eq!(settings.recording_stop_hotkey, None);
        let editor = SettingsEditor::from_settings(&settings);
        assert!(!editor.recording_stop_hotkey_enabled);
        let default_saved = editor.to_settings(&settings).unwrap();
        assert_eq!(default_saved.recording_stop_hotkey, None);

        settings.recording_stop_hotkey = Some("Ctrl+Shift+F10".into());
        let mut editor = SettingsEditor::from_settings(&settings);
        assert!(editor.recording_stop_hotkey_enabled);
        assert_eq!(editor.recording_stop_hotkey, "Ctrl+Shift+F10");
        assert_eq!(
            editor.to_settings(&settings).unwrap().recording_stop_hotkey,
            settings.recording_stop_hotkey
        );

        editor.recording_stop_hotkey_enabled = false;
        assert_eq!(
            editor.to_settings(&settings).unwrap().recording_stop_hotkey,
            None
        );

        editor.recording_stop_hotkey_enabled = true;
        editor.recording_stop_hotkey = "Ctrl+Escape".into();
        assert!(editor.validate_before_save().is_err());
    }

    #[test]
    fn calculation_pad_recovery_preference_round_trips_through_the_editor() {
        let mut settings = Settings::default();
        assert!(!settings.calculation_pad_remember_source);
        settings.calculation_pad_remember_source = true;
        let mut editor = SettingsEditor::from_settings(&settings);
        assert!(editor.calculation_pad_remember_source);

        editor.calculation_pad_remember_source = false;
        let saved = editor.to_settings(&settings).expect("valid settings draft");
        assert!(!saved.calculation_pad_remember_source);
    }

    #[test]
    fn reverse_restart_checks_equivalent_clean_projection_and_preserves_dirty_draft() {
        let baseline = Settings::default();
        let mut editor = SettingsEditor::new_with_plugins(&baseline);

        assert!(editor.reverse_restart_preflight().is_ok());

        editor.hotkey = "F3".to_owned();
        editor.hotkey_valid = true;
        editor.last_valid_hotkey = "F3".to_owned();
        assert!(editor
            .reverse_restart_preflight()
            .unwrap_err()
            .contains("unsaved changes"));
        assert_eq!(editor.hotkey, "F3");
    }

    #[test]
    fn utility_dialog_size_selection_is_session_only_and_save_preserves_latest_sizes() {
        use crate::settings::utility_dialog_sizes::{
            NativeWindowGeometry, PreferredWindowSize, SavedWindowPosition, UtilityToolKey,
        };

        let key = UtilityToolKey::parse("diff").unwrap();
        let size = PreferredWindowSize::new(700.0, 510.0).unwrap();
        let old_geometry = NativeWindowGeometry::new(
            SavedWindowPosition::new(-1280.0, -100.0).unwrap(),
            PreferredWindowSize::new(760.0, 520.0).unwrap(),
            1.0,
        )
        .unwrap();
        let latest_geometry = NativeWindowGeometry::new(
            SavedWindowPosition::new(-1920.0, -120.0).unwrap(),
            PreferredWindowSize::new(920.0, 700.0).unwrap(),
            1.5,
        )
        .unwrap();
        let mut stale_draft = Settings::default();
        stale_draft.utility_dialog_sizes.set(key, size).unwrap();
        stale_draft
            .utility_dialog_sizes
            .set_native_geometry(key, old_geometry)
            .unwrap();
        let mut editor = SettingsEditor::from_settings(&stale_draft);
        assert_eq!(
            editor.utility_dialog_size_selected_tool,
            UtilityToolKey::parse("action-sheet").ok()
        );
        editor.utility_dialog_size_selected_tool = Some(key);

        let mut latest = stale_draft.clone();
        latest
            .utility_dialog_sizes
            .set(key, PreferredWindowSize::new(840.0, 620.0).unwrap())
            .unwrap();
        latest
            .utility_dialog_sizes
            .set_native_geometry(key, latest_geometry)
            .unwrap();
        let saved = editor.to_settings(&latest).unwrap();
        assert_eq!(saved.utility_dialog_sizes, latest.utility_dialog_sizes);
        assert_eq!(
            saved.utility_dialog_sizes.native_geometry(key),
            Some(latest_geometry)
        );

        latest.utility_dialog_sizes.reset(key).unwrap();
        let saved = editor.to_settings(&latest).unwrap();
        assert_eq!(saved.utility_dialog_sizes, latest.utility_dialog_sizes);
        assert_eq!(
            saved.utility_dialog_sizes.preference(key),
            crate::settings::UtilitySizePreference::Reset,
            "a stale editor draft cannot restore its older preferred size"
        );
        assert_eq!(saved.utility_dialog_sizes.native_geometry(key), None);
    }

    #[test]
    fn discard_confirmation_round_trips_both_values() {
        for expected in [true, false] {
            let mut settings = Settings::default();
            settings.note_confirm_discard_unsaved_changes = expected;
            let editor = SettingsEditor::from_settings(&settings);
            assert_eq!(editor.note_confirm_discard_unsaved_changes, expected);
            let restored = editor.to_settings(&settings).unwrap();
            assert_eq!(restored.note_confirm_discard_unsaved_changes, expected);
        }
    }

    #[test]
    fn query_results_layout_round_trip_editor_conversion() {
        let mut initial = Settings::default();
        initial.query_results_layout.enabled = true;
        initial.query_results_layout.rows = 6;
        initial.query_results_layout.cols = 4;
        initial.query_results_layout.respect_plugin_capability = false;
        initial.query_results_layout.plugin_opt_out = vec!["note".into(), "todo".into()];

        let editor = SettingsEditor::new(&initial);
        let saved = editor.to_settings(&initial).unwrap();
        assert_eq!(saved.query_results_layout, initial.query_results_layout);
    }

    #[test]
    fn settings_editor_save_preserves_coordinate_tool_preferences() {
        let mut initial = Settings::default();
        initial.coordinate_tool.space = crate::coordinate_tool::CoordinateSpace::ForegroundClient;
        initial.coordinate_tool.hud_detail = crate::coordinate_tool::HudDetail::Detailed;
        initial.coordinate_tool.cursor_offset =
            crate::coordinate_tool::CoordinateOffset::new(-32, 48);
        initial.coordinate_tool.crosshair.virtual_desktop_guides = true;

        let editor = SettingsEditor::new(&initial);
        let saved = editor.to_settings(&initial).unwrap();

        assert_eq!(saved.coordinate_tool, initial.coordinate_tool);
    }

    #[test]
    fn settings_editor_save_preserves_current_table_resource_preferences() {
        let opening = Settings::default();
        let editor = SettingsEditor::new(&opening);
        let mut current = opening.clone();
        current.table_utility_resources = crate::settings::TableUtilityResourcePreferences {
            ram_limit_mib: 512,
            temp_limit_gib: 16,
        };

        let saved = editor.to_settings(&current).unwrap();

        assert_eq!(
            saved.table_utility_resources,
            current.table_utility_resources
        );
    }

    #[test]
    fn every_radial_setting_round_trips_through_explicit_editor_fields() {
        let mut initial = Settings::default();
        initial.radial.enabled = false;
        initial.radial.shared_tap_hold = false;
        initial.radial.hold_threshold_ms = 725;
        initial.radial.default_menu_id = Some(crate::radial::model::MenuId::new("work"));
        initial.radial.default_interaction = crate::radial::model::InteractionMode::ReleaseToSelect;
        initial.radial.default_submenu_presentation =
            crate::radial::model::SubmenuPresentation::SameCenter;
        initial.radial.safety_policy =
            crate::radial::model::RadialSafetyPolicy::AlwaysConfirmDestructive;
        initial.radial.default_item_input_scope = crate::radial::model::TriggerScope::Global;
        initial.radial.global_item_inputs = true;
        initial.radial.tooltip_scope = crate::radial::model::TooltipScope::TruncatedOnly;
        initial.radial.tooltip_delay_ms = 725;
        initial.radial.show_expected_layout_diagnostics = true;

        let editor = SettingsEditor::from_settings(&initial);
        let restored = editor.to_settings(&Settings::default()).unwrap();
        assert_eq!(restored.radial, initial.radial);
    }

    #[test]
    fn settings_editor_preserves_concurrent_radial_designer_preferences() {
        let mut opening = Settings::default();
        opening.radial_designer.show_skins = true;
        opening.radial_designer.tree_visible = false;
        opening.radial_designer.window_size = (1_200.0, 800.0);
        opening
            .radial_designer
            .expanded_sections
            .insert("menu:work".into(), false);

        let editor = SettingsEditor::from_settings(&opening);
        let mut current = Settings::default();
        current.radial_designer.show_skins = false;
        current.radial_designer.tree_visible = true;
        current.radial_designer.window_position = Some((-1_440.0, 80.0));
        current.radial_designer.window_scale_factor = Some(1.5);
        current
            .radial_designer
            .expanded_sections
            .insert("inspector:cell-content".into(), true);
        let restored = editor.to_settings(&current).unwrap();

        assert_eq!(restored.radial_designer, current.radial_designer);
    }

    #[test]
    fn settings_editor_preserves_current_mkmacro_presentation_preferences() {
        let opening = Settings::default();
        let editor = SettingsEditor::from_settings(&opening);
        let mut current = Settings::default();
        current.mkmacro_properties.master_open = true;
        current.mkmacro_properties.focus_steps = true;
        current.mkmacro_properties.activation_open = false;

        let restored = editor.to_settings(&current).unwrap();

        assert_eq!(
            restored.mkmacro_properties, current.mkmacro_properties,
            "a stale General Settings draft must preserve independent MkMacro view choices"
        );
    }

    #[test]
    fn launcher_brand_visibility_round_trips_through_settings_editor() {
        let mut settings = Settings::default();
        settings.show_launcher_icon = false;
        settings.show_launcher_title = true;

        let mut editor = SettingsEditor::from_settings(&settings);
        assert!(!editor.show_launcher_icon);
        assert!(editor.show_launcher_title);

        editor.show_launcher_icon = true;
        editor.show_launcher_title = false;
        let restored = editor.to_settings(&settings).unwrap();
        assert!(restored.show_launcher_icon);
        assert!(!restored.show_launcher_title);
        assert_eq!(restored.mkmacro_properties, settings.mkmacro_properties);
    }

    #[test]
    fn experimental_jump_mode_toggle_round_trips_without_changing_other_settings() {
        let mut initial = Settings::default();
        initial.show_examples = true;
        initial.theme.mode = crate::settings::ThemeMode::Custom;
        initial
            .plugin_settings
            .insert("fixture-setting".into(), serde_json::json!({"kept": true}));

        let mut editor = SettingsEditor::from_settings(&initial);
        assert!(!editor.experimental_jump_mode_enabled);

        editor.experimental_jump_mode_enabled = true;
        let enabled = editor.to_settings(&initial).unwrap();
        assert!(enabled.experimental_jump_mode_enabled);
        assert!(enabled.show_examples);
        assert_eq!(enabled.theme, initial.theme);
        assert_eq!(
            enabled.plugin_settings.get("fixture-setting"),
            initial.plugin_settings.get("fixture-setting")
        );

        editor.experimental_jump_mode_enabled = false;
        let disabled = editor.to_settings(&enabled).unwrap();
        assert!(!disabled.experimental_jump_mode_enabled);
        assert!(disabled.show_examples);
        assert_eq!(disabled.theme, initial.theme);
        assert_eq!(
            disabled.plugin_settings.get("fixture-setting"),
            initial.plugin_settings.get("fixture-setting")
        );
    }

    #[test]
    fn jump_preferences_survive_unrelated_settings_editor_save() {
        let mut initial = Settings::default();
        initial.jump_mode_activation_chord =
            crate::gui::jump_mode::config::JumpModeChord::parse("Ctrl+Shift+F8").unwrap();
        initial.jump_mode_hint_alphabet =
            crate::gui::jump_mode::config::HintAlphabet::parse("ASDFJKLQ").unwrap();

        let mut editor = SettingsEditor::new(&initial);
        assert_eq!(editor.jump_mode_activation_chord, "Ctrl+Shift+F8");
        assert_eq!(editor.jump_mode_hint_alphabet, "ASDFJKLQ");
        editor.show_launcher_icon = !initial.show_launcher_icon;
        let saved = editor.to_settings(&initial).unwrap();

        assert_eq!(saved.show_launcher_icon, editor.show_launcher_icon);
        assert_ne!(saved.show_launcher_icon, initial.show_launcher_icon);
        assert_eq!(
            saved.jump_mode_activation_chord,
            initial.jump_mode_activation_chord
        );
        assert_eq!(
            saved.jump_mode_hint_alphabet,
            initial.jump_mode_hint_alphabet
        );
    }

    #[test]
    fn g06_jump_drafts_validate_canonicalize_and_reset_without_changing_baseline() {
        let initial = Settings::default();
        let mut editor = SettingsEditor::new(&initial);
        editor.experimental_jump_mode_enabled = true;
        editor.jump_mode_activation_chord = " shift + control + f8 ".into();
        editor.jump_mode_hint_alphabet = "zyxw".into();
        let saved = editor.to_settings(&initial).unwrap();
        assert_eq!(
            saved.jump_mode_activation_chord.canonical_text(),
            "Ctrl+Shift+F8"
        );
        assert_eq!(saved.jump_mode_hint_alphabet.canonical_text(), "ZYXW");
        assert_eq!(editor.jump_mode_hint_alphabet, "zyxw");
        for invalid in ["", "Enter", "Ctrl+Alt+A", "Shift++Space"] {
            editor.jump_mode_activation_chord = invalid.into();
            assert!(editor.to_settings(&initial).is_err());
            assert_eq!(editor.jump_mode_activation_chord, invalid);
            assert_eq!(
                editor.baseline_settings.jump_mode_activation_chord,
                initial.jump_mode_activation_chord
            );
        }
        editor.jump_mode_activation_chord = "Ctrl+F8".into();
        for invalid in ["", "A", "AA", "A1", "éA"] {
            editor.jump_mode_hint_alphabet = invalid.into();
            assert!(editor.to_settings(&initial).is_err());
            assert_eq!(editor.jump_mode_hint_alphabet, invalid);
            assert_eq!(
                editor.baseline_settings.jump_mode_hint_alphabet,
                initial.jump_mode_hint_alphabet
            );
        }
        editor.reset_jump_preferences();
        let reset = editor.to_settings(&initial).unwrap();
        assert!(!reset.experimental_jump_mode_enabled);
        assert_eq!(
            reset.jump_mode_activation_chord,
            initial.jump_mode_activation_chord
        );
        assert_eq!(
            reset.jump_mode_hint_alphabet,
            initial.jump_mode_hint_alphabet
        );
    }

    #[test]
    fn g06_jump_draft_conflicts_respect_enabled_routes_and_modifier_subsets() {
        let mut editor = SettingsEditor::new(&Settings::default());
        editor.experimental_jump_mode_enabled = true;
        editor.jump_mode_activation_chord = "Ctrl+Shift+F8".into();
        editor.hotkey = "Ctrl+F8".into();
        assert!(
            editor
                .to_settings(&Settings::default())
                .unwrap_err()
                .contains("launcher")
        );
        editor.hotkey = "Alt+F8".into();
        assert!(editor.to_settings(&Settings::default()).is_ok());
        editor.quit_hotkey = "F8".into();
        editor.quit_hotkey_enabled = true;
        assert!(editor.jump_preferences().unwrap_err().contains("quit"));
        editor.quit_hotkey_enabled = false;
        editor.help_hotkey = "Shift+F8".into();
        editor.help_hotkey_enabled = true;
        assert!(editor.jump_preferences().unwrap_err().contains("help"));
        editor.help_hotkey_enabled = false;
        assert!(editor.jump_preferences().is_ok());
        editor.hotkey = "F8".into();
        editor.experimental_jump_mode_enabled = false;
        assert!(editor.jump_preferences().is_ok());
    }

    #[test]
    fn g06_jump_r1_editor_rejects_applicable_custom_paste_controls() {
        let mut settings = Settings::default();
        settings.experimental_jump_mode_enabled = true;
        settings.jump_mode_activation_chord =
            crate::settings::JumpModeChord::parse("Ctrl+Shift+F8").unwrap();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = Some("Ctrl+F8".into());
        let mut editor = SettingsEditor::new(&settings);
        assert!(
            editor
                .to_settings(&settings)
                .unwrap_err()
                .contains("Paste Sequence Cancel")
        );
        assert_eq!(editor.jump_mode_activation_chord, "Ctrl+Shift+F8");
        editor.paste_cancel_enabled = false;
        assert!(editor.to_settings(&settings).is_ok());
        editor.paste_next_enabled = true;
        editor.paste_sequence.next_hotkey = Some("Ctrl+F8".into());
        assert!(
            editor
                .to_settings(&settings)
                .unwrap_err()
                .contains("Paste Sequence Next")
        );
        editor.paste_sequence.next_hotkey = Some("Alt+F8".into());
        assert!(editor.to_settings(&settings).is_ok());
        editor.paste_sequence.next_hotkey = Some("Ctrl+F8".into());
        editor.experimental_jump_mode_enabled = false;
        assert!(editor.to_settings(&settings).is_ok());
        settings.enabled_plugins = Some(std::collections::HashSet::new());
        let disabled = SettingsEditor::new(&settings);
        assert!(disabled.to_settings(&settings).is_ok());
        settings.enabled_plugins = None;
        settings.paste_sequence = crate::settings::PasteSequencePreferences::default();
        assert!(
            SettingsEditor::new(&settings)
                .to_settings(&settings)
                .is_ok()
        );
    }

    #[test]
    fn g06_jump_sample_uses_stable_allocator_and_catalog_control_ids() {
        use crate::gui::jump_mode::{
            HintMap, TargetGeneration, TargetId, TargetKind, TargetMetadata,
        };
        use crate::settings_editor::catalog::ids;
        let mut editor = SettingsEditor::new(&Settings::default());
        editor.jump_mode_hint_alphabet = "ZY".into();
        let alphabet = crate::settings::HintAlphabet::parse("ZY").unwrap();
        let map = HintMap::assign_with_alphabet(
            (0..5).map(|index| {
                TargetMetadata::new(
                    TargetId::root_result(TargetGeneration(0), index),
                    "example",
                    TargetKind::Button,
                    index as u64,
                )
            }),
            &alphabet,
        )
        .unwrap();
        let expected: Vec<_> = map
            .assignments()
            .iter()
            .map(|a| a.hint().to_string())
            .collect();
        assert_eq!(editor.jump_hint_sample().unwrap(), expected);
        assert_eq!(editor.jump_hint_sample().unwrap(), expected);
        let results = editor.search_catalog().search("jump");
        for id in [
            ids::LAUNCHER_JUMP_CHORD,
            ids::LAUNCHER_JUMP_ALPHABET,
            ids::LAUNCHER_JUMP_RESET,
        ] {
            assert!(results.iter().any(|entry| entry.id.as_str() == id));
        }
        editor.jump_mode_hint_alphabet = "AA".into();
        assert!(editor.jump_hint_sample().is_err());
    }

    #[test]
    fn settings_editor_preserves_hidden_radial_migration_receipt() {
        let mut initial = Settings::default();
        initial.radial_submenu_migration =
            Some(crate::settings::SubmenuPresentationMigrationReceipt {
                migration_id: "radial-submenu-same-center-v1".into(),
                version: 1,
                state: crate::settings::SubmenuMigrationState::Applied,
                source_settings_sha256: "settings-source".into(),
                source_radial_sha256: "radial-source".into(),
                settings_backup_path: "settings.bak".into(),
                settings_backup_sha256: "settings-backup".into(),
                settings_source_existed: true,
                radial_backup_path: "radial.bak".into(),
                radial_backup_sha256: "radial-backup".into(),
                settings_default_before: crate::radial::model::SubmenuPresentation::Cascade,
                settings_default_target: crate::radial::model::SubmenuPresentation::SameCenter,
                changed_menus: Vec::new(),
                target_radial_revision: 2,
                target_radial_sha256: "radial-target".into(),
                target_settings_content_sha256: "settings-target".into(),
                undo_restored_menu_ids: Vec::new(),
                undo_source_radial_sha256: None,
                undo_target_radial_revision: None,
                undo_target_radial_sha256: None,
                undo_source_settings_content_sha256: None,
                undo_target_settings_content_sha256: None,
                undo_settings_default_source: None,
                undo_restores_settings_default: false,
                failure: None,
            });

        let editor = SettingsEditor::from_settings(&initial);
        let restored = editor.to_settings(&initial).unwrap();

        assert_eq!(
            restored.radial_submenu_migration,
            initial.radial_submenu_migration
        );
    }

    #[test]
    fn clipboard_modify_settings_round_trip_editor_conversion() {
        let mut initial = Settings::default();
        let cfg = ClipboardModifyPluginSettings {
            hide_launcher_after_apply: false,
            dialog_width: 777.0,
            dialog_height: 555.0,
            navigation_width: 123.0,
            source_preview_split_ratio: 0.65,
            template_filter: "templ".into(),
            pipeline_filter: "pipe".into(),
            management_sort_field: "label".into(),
            management_sort_ascending: false,
        };
        initial.plugin_settings.insert(
            "clipboard_modify".into(),
            serde_json::to_value(&cfg).unwrap(),
        );
        let editor = SettingsEditor::new(&initial);
        let saved = editor.to_settings(&initial).unwrap();
        let round_trip: ClipboardModifyPluginSettings = serde_json::from_value(
            saved
                .plugin_settings
                .get("clipboard_modify")
                .unwrap()
                .clone(),
        )
        .unwrap();
        assert_eq!(round_trip, cfg);
    }

    #[test]
    fn note_settings_round_trip_editor_conversion() {
        let mut initial = Settings::default();
        initial.note.rich_markdown_enabled = false;
        initial.note.task_lists_enabled = false;
        initial.note.interactive_checkboxes_enabled = false;
        initial.note.collapsible_sections_enabled = false;
        initial.note.outline_sidebar_enabled = false;
        initial.note.outline_sidebar_default_open = true;
        initial.note.split_view_enabled = false;
        initial.note.default_view_mode = crate::settings::NoteViewMode::Edit;
        initial.note.callouts_enabled = false;
        initial.note.backlinks_enabled = false;
        initial.note.aliases_enabled = false;
        initial.note.templates_enabled = false;
        initial.note.max_outline_depth = 3;
        initial.note.collapsed_sections_persist = false;

        let editor = SettingsEditor::new(&initial);
        let saved = editor.to_settings(&initial).unwrap();

        assert_eq!(saved.note, initial.note);
    }

    #[test]
    fn note_settings_editor_updates_saved_note_block_and_clamps_depth() {
        let initial = Settings::default();
        let mut editor = SettingsEditor::new(&initial);
        editor.note_rich_markdown_enabled = false;
        editor.note_task_lists_enabled = false;
        editor.note_interactive_checkboxes_enabled = false;
        editor.note_collapsible_sections_enabled = false;
        editor.note_outline_sidebar_enabled = false;
        editor.note_outline_sidebar_default_open = true;
        editor.note_split_view_enabled = false;
        editor.note_default_view_mode = crate::settings::NoteViewMode::Split;
        editor.note_callouts_enabled = false;
        editor.note_backlinks_enabled = false;
        editor.note_aliases_enabled = false;
        editor.note_templates_enabled = false;
        editor.note_max_outline_depth = 99;
        editor.note_collapsed_sections_persist = false;

        let saved = editor.to_settings(&initial).unwrap();

        assert!(!saved.note.rich_markdown_enabled);
        assert!(!saved.note.task_lists_enabled);
        assert!(!saved.note.interactive_checkboxes_enabled);
        assert!(!saved.note.collapsible_sections_enabled);
        assert!(!saved.note.outline_sidebar_enabled);
        assert!(saved.note.outline_sidebar_default_open);
        assert!(!saved.note.split_view_enabled);
        assert_eq!(
            saved.note.default_view_mode,
            crate::settings::NoteViewMode::Split
        );
        assert!(!saved.note.callouts_enabled);
        assert!(!saved.note.backlinks_enabled);
        assert!(!saved.note.aliases_enabled);
        assert!(!saved.note.templates_enabled);
        assert_eq!(saved.note.max_outline_depth, 6);
        assert!(!saved.note.collapsed_sections_persist);
    }

    #[test]
    fn query_results_layout_clamps_rows_and_cols_to_one() {
        let initial = Settings::default();
        let mut editor = SettingsEditor::new(&initial);
        editor.query_results_layout_enabled = true;
        editor.query_results_layout_rows = 0;
        editor.query_results_layout_cols = 0;

        let saved = editor.to_settings(&initial).unwrap();
        assert_eq!(saved.query_results_layout.rows, 1);
        assert_eq!(saved.query_results_layout.cols, 1);
    }

    #[test]
    fn note_panel_default_size_clamps_to_allowed_bounds() {
        let initial = Settings::default();
        let mut editor = SettingsEditor::new(&initial);

        editor.note_panel_w = 199.0;
        editor.note_panel_h = 149.0;
        let saved_min = editor.to_settings(&initial).unwrap();
        assert_eq!(saved_min.note_panel_default_size, (200.0, 150.0));

        editor.note_panel_w = 2001.0;
        editor.note_panel_h = 1601.0;
        let saved_max = editor.to_settings(&initial).unwrap();
        assert_eq!(saved_max.note_panel_default_size, (2000.0, 1600.0));
    }

    #[test]
    fn offscreen_position_from_scoped_launcher_save_round_trips_through_egui() {
        use crate::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let position = Some((-3120, 2100));
        Settings::save_scoped_preferences_checked(&path, &[ScopedSettingChange {
            field: ScopedSetting::OffscreenPosition,
            baseline: ScopedSettingValue::OptionalPair(Settings::default().offscreen_pos),
            desired: ScopedSettingValue::OptionalPair(position),
        }]).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        let editor = SettingsEditor::new(&loaded);
        assert_eq!(editor.to_settings(&loaded).unwrap().offscreen_pos, position);
    }

    #[test]
    fn error_visibility_round_trip_editor_conversion() {
        let mut initial = Settings::default();
        initial.show_inline_errors = false;
        initial.show_error_toasts = false;

        let editor = SettingsEditor::new(&initial);
        let saved = editor.to_settings(&initial).unwrap();
        assert!(!saved.show_inline_errors);
        assert!(!saved.show_error_toasts);
    }

    #[test]
    fn screenshot_plugin_settings_round_trip_syncs_editor_state() {
        let initial = Settings::default();
        let mut editor = SettingsEditor::new(&initial);
        let value = serde_json::to_value(ScreenshotPluginSettings {
            screenshot_dir: "shots".into(),
            screenshot_save_file: false,
            screenshot_auto_save: true,
            screenshot_use_editor: true,
        })
        .unwrap();

        editor.set_plugin_setting_value("screenshot", value.clone());

        assert_eq!(editor.get_plugin_setting_value("screenshot"), Some(&value));
        assert_eq!(editor.screenshot_dir, "shots");
        assert!(!editor.screenshot_save_file);
        assert!(editor.screenshot_auto_save);
        assert!(editor.screenshot_use_editor);
    }

    #[test]
    fn note_plugin_settings_survive_round_trip() {
        let initial = Settings::default();
        let mut editor = SettingsEditor::new(&initial);
        let note_value = serde_json::to_value(NotePluginSettings::default()).unwrap();
        editor.set_plugin_setting_value("note", note_value.clone());

        let saved = editor.to_settings(&initial).unwrap();

        assert_eq!(saved.plugin_settings.get("note"), Some(&note_value));
    }
}
