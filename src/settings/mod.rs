pub mod defaults;
pub mod io;
pub mod model;
pub mod mkmacro_properties;
pub mod store;
pub mod utility_dialog_sizes;
pub mod utility_presentations;

pub fn normalize_static_window_config(
    follow_mouse: bool,
    static_location_enabled: bool,
    static_pos: Option<(i32, i32)>,
    static_size: Option<(i32, i32)>,
) -> (bool, Option<(i32, i32)>, Option<(i32, i32)>) {
    if follow_mouse { (false, None, None) } else { (static_location_enabled, static_pos, static_size) }
}

pub use defaults::*;
pub use io::{set_settings_path, settings_path};
pub use model::*;
pub(crate) use store::LauncherClosePreferences;
pub(crate) use store::PreparedMainRoute;
pub use store::{
    MainRouteEdit, MainRouteSnapshot, PreparedMainPlayback,
    JumpPreferences, JumpPreferencesSnapshot, LauncherHotkeySnapshot, PlaybackChordSnapshot, StockShortcut, StockShortcutSnapshot, ShortcutEditSnapshot,
    OmniPreferencesSnapshot, OmniPreferencesAcknowledgement, OmniCommittedUnverified,
    FileSearchConfiguration, MainPreferencesAcknowledgement, ScopedSetting, ScopedSettingChange, ScopedSettingValue, ScopedSettingsAcknowledgement, ScopedSettingsError,
    ScreenshotPreference, ScreenshotPreferencesAcknowledgement, ScreenshotPreferencesError,
    ScreenshotPreferencesSnapshot,
    PluginCapabilityError, PluginCapabilityLeaf, PluginCapabilitySaveAcknowledgement, PluginCapabilitySaveRequest,
    PluginCapabilitySnapshot, provider_capability_enabled, provider_search_capability_enabled,
    SettingsBooleanPreference, SettingsBooleanSaveAcknowledgement, SettingsBooleanSaveError,
    SettingsBooleanSaveRequest, SettingsBooleanSaveToken,
    PluginMembershipTarget, StatelessPlugin, PluginMembershipSnapshot, PluginMembershipRequest, PluginMembershipError, PluginMembershipAcknowledgement,
    MultiManagerDiagnostics, MultiManagerPaths, MultiManagerPathsSnapshot, MultiManagerPathsAcknowledgement, MultiManagerPathsError,
    CalculationPadDocumentUsage, CalculationPadDocumentUsageAcknowledgement,
    CalculationPadDocumentUsageError, CalculationPadDocumentUsageSnapshot,
    CalculationPadParameterHints, CalculationPadParameterHintsAcknowledgement,
    CalculationPadParameterHintsError, CalculationPadParameterHintsSnapshot,
    CalculationPadCompletion, CalculationPadCompletionAcknowledgement,
    CalculationPadCompletionError, CalculationPadCompletionSnapshot,
    CalculationPadAutoCloseDelimiters, CalculationPadAutoCloseDelimitersAcknowledgement,
    CalculationPadAutoCloseDelimitersError, CalculationPadAutoCloseDelimitersSnapshot,
    CalculationPadFormatAcknowledgement, CalculationPadFormatError, CalculationPadFormatSnapshot,
    CalculationPadResultFormat, CalculationPadSourceDisplay,
    CalculationPadSplitAxis, CalculationPadSplitAcknowledgement, CalculationPadSplitError,
    CalculationPadSplitSnapshot,
    CalculationPadSourceDisplayAcknowledgement, CalculationPadSourceDisplayError,
    CalculationPadSourceDisplaySnapshot,
};
pub use utility_dialog_sizes::{
    AppliedWindowSize, NativeWindowGeometry, ObservedWindowSize, PreferredWindowSize,
    SavedWindowPosition, UtilityDialogSizes, UtilitySizeAcknowledgement, UtilitySizePreference,
    UtilitySizeRevision, UtilityToolKey, UtilitySizeChoice, UTILITY_SIZE_CHOICES, ADDITIONAL_UTILITY_SIZE_CHOICES,
};
pub use utility_presentations::{RememberedPresentation, UtilityPresentations};

pub use crate::launcher::jump_mode::config::{
    HintAlphabet, HintAlphabetError, JumpChordError, JumpModeChord,
};
