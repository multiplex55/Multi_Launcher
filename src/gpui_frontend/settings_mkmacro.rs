//! MkMacro's stock checkbox gates Search, independently of membership and playback.
use super::*;
use multi_launcher::settings::{ScopedSetting, Settings};
use settings_shell::{BooleanPreference, BooleanSettings};

pub(super) const WAIT: &str = "Wait for MkMacro Settings to finish.";
pub(super) const DRAFT_CLOSE: &str = "Save MkMacro Settings or cancel Settings before closing.";

pub(super) struct MkMacro;
pub(super) type MkMacroSettings = BooleanSettings<MkMacro>;

impl BooleanPreference for MkMacro {
    const SECTION: settings_editor::MainSection = settings_editor::MainSection::MkMacro;
    const FIELD: ScopedSetting = ScopedSetting::MkMacroEnabled;
    const TITLE: &'static str = "MkMacro Settings";
    const LABEL: &'static str = "Enable mouse/keyboard macros";
    const PANEL_ID: &'static str = "settings-mkmacro";
    const CONTROL_ID: &'static str = "mkmacro-enabled";
    const SAVE_ID: &'static str = "mkmacro-settings-save";
    const RETRY_ID: &'static str = "mkmacro-settings-retry-read";
    const WAIT: &'static str = self::WAIT;
    const HELP: Option<&'static str> = Some(
        "Show mouse and keyboard macros in Search. Existing hotkeys and running macros are unaffected.",
    );

    fn owner(root: &RootWindow) -> Option<&Entity<MkMacroSettings>> {
        root.settings_mkmacro.as_ref()
    }

    fn read(settings: &Settings) -> Result<bool, String> {
        settings.mkmacro_enabled_preference()
    }

    fn apply(root: &mut RootWindow, enabled: bool, cx: &mut Context<RootWindow>) {
        root.apply_mkmacro_search_preference(enabled, cx);
    }
}

impl RootWindow {
    pub(super) fn open_settings_mkmacro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_mkmacro.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.weak_entity();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| MkMacroSettings::new(root, host, window, cx));
        self.settings_mkmacro = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        view.update(cx, |view, cx| {
            view.read(path, workers, permit, revision, window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{BooleanPreference, MkMacro, MkMacroSettings, ScopedSetting, Settings};
    use multi_launcher::settings::{ScopedSettingValue, ScopedSettingsAcknowledgement};

    #[test]
    fn search_checkbox_requires_the_exact_enabled_receipt() {
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(
                ScopedSetting::MkMacroEnabled,
                ScopedSettingValue::Bool(false),
            )],
            persisted: false,
        };
        assert!(MkMacroSettings::acknowledgement_matches(false, &ack));
        assert!(!MkMacroSettings::acknowledgement_matches(true, &ack));
        ack.persisted = true;
        ack.values.push((
            ScopedSetting::ShellOpenInWezTerm,
            ScopedSettingValue::Bool(false),
        ));
        assert!(!MkMacroSettings::acknowledgement_matches(false, &ack));
        ack.values.remove(0);
        assert!(!MkMacroSettings::acknowledgement_matches(false, &ack));
    }

    #[test]
    fn search_checkbox_uses_stock_enabled_default_and_rejects_invalid_values() {
        let mut settings = Settings::default();
        assert_eq!(MkMacro::read(&settings), Ok(true));
        settings
            .plugin_settings
            .insert("mkmacro".into(), serde_json::json!({"enabled":false}));
        assert_eq!(MkMacro::read(&settings), Ok(false));
        settings
            .plugin_settings
            .insert("mkmacro".into(), serde_json::json!({"enabled":"false"}));
        assert!(MkMacro::read(&settings).is_err());
    }
}
