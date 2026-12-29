//! Retained Actions and Feedback preferences backed by checked scoped Settings writes.
use super::*;
use multi_launcher::launcher::jump_mode::TargetKind;
use settings_editor::{MainSection, jump};
use gpui_kit::component::select::{Select, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{NumberInput, NumberInputEvent, StepAction};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use super::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::{plugins::note::NoteExternalOpen, settings::NoteViewMode};
use multi_launcher::clipboard_modify::{
    model::ClipboardModifierCatalog,
    store::{CheckedCatalogError, CheckedCatalogRead, ClipboardModifierStore},
};
use multi_launcher::settings::{
    ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
    PlaybackChordSnapshot, ScopedSettingsAcknowledgement, ScopedSettingsError, Settings, SettingsBooleanSaveToken,
};

fn normalize_playback_chords(chords: [Option<String>; 2]) -> [Option<String>; 2] {
    chords.map(|chord| chord.and_then(|chord| {
        let trimmed = chord.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }))
}

type FooterPlayback = (PlaybackChordSnapshot, PlaybackChordSnapshot);
type FooterActions = (settings_footer::Participant, Option<FooterPlayback>);

fn footer_playback(
    baseline: &Values, desired: &Values, exact: Option<&Result<PlaybackChordSnapshot, String>>,
) -> Result<Option<FooterPlayback>, String> {
    let chords = desired.playback_chords();
    if chords == baseline.playback_chords() {
        return Ok(None);
    }
    if !cfg!(windows) {
        return Err("Playback shortcut edits require Windows.".into());
    }
    let before = exact.ok_or("Reopen Settings to read the playback shortcuts.")?.as_ref()
        .map_err(|reason| format!("Could not validate the saved playback shortcuts: {reason}"))?;
    if before.chords != baseline.playback_chords() {
        return Err("Playback shortcuts changed. Reopen Settings before saving.".into());
    }
    let expected = before.replacement(chords).map_err(|error| error.to_string())?;
    Ok(Some((before.clone(), expected)))
}

pub(super) const WAIT: &str = "Wait for Actions and Feedback settings to finish.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveSection { Actions, Playback, Notes }

fn actions_footer_status(section: SaveSection, status: Option<&str>) -> Option<&str> {
    status.filter(|_| section == SaveSection::Actions)
}

const CLIPBOARD_LAYOUT_FIELDS: [Field; 4] = [Field::ClipboardModifyWidth, Field::ClipboardModifyHeight, Field::ClipboardModifyNavigationWidth, Field::ClipboardModifySplitRatio];
const CLIPBOARD_MANAGEMENT_FIELDS: [Field; 3] = [
    Field::ClipboardModifyTemplateFilter,
    Field::ClipboardModifyPipelineFilter,
    Field::ClipboardModifyManagementSort,
];
const CLIPBOARD_MANAGEMENT_LABELS: [&str; 3] = ["Template filter", "Pipeline filter", "Management sort"];

// Label defaults to its caller's source location. A shared constructor must
// give sibling headings distinct identities when Windows accessibility is active.
const ACTION_HEADINGS: [(&str, &str); 5] = [
    ("actions-after-run-heading", "After running an action"),
    ("actions-safety-heading", "Safety"),
    ("pad-recovery-heading", "Draft recovery"),
    ("actions-notifications-heading", "Notifications and errors"),
    ("actions-diagnostics-heading", "Diagnostics and refresh"),
];

fn clipboard_layout_ids(index: usize) -> [ElementId; 2] {
    // These are siblings in the scroll panel. Label's default call-site ID
    // would collide on the second iteration when accessibility is active.
    [("clipboard-layout-label", index).into(), ("clipboard-layout-input", index).into()]
}

fn clipboard_layout_number(index: usize, text: &str) -> Result<f32, &'static str> {
    let value = text.trim().parse::<f32>().ok().filter(|value| match index {
        0 => (320.0..=2400.0).contains(value),
        1 => (240.0..=1600.0).contains(value),
        2 => (80.0..=500.0).contains(value),
        3 => (0.1..=0.9).contains(value),
        _ => false,
    });
    value.ok_or("Enter a valid Clipboard Modify layout value within the displayed range.")
}

#[derive(Clone, Debug, PartialEq)]
struct Values {
    note_show_details: bool,
    note_more_limit: String,
    note_panel_width: String,
    note_panel_height: String,
    note_save_on_close: bool,
    note_confirm_discard: bool,
    note_always_overwrite: bool,
    note_images_as_links: bool,
    note_rich_markdown: bool,
    note_split_view: bool,
    note_task_lists: bool,
    note_interactive_checkboxes: bool,
    note_collapsible_sections: bool,
    note_remember_collapsed_sections: bool,
    note_callouts: bool,
    note_backlinks: bool,
    note_aliases: bool,
    note_templates: bool,
    note_default_view_mode: NoteViewMode,
    note_external_open: Option<NoteExternalOpen>,
    note_outline_enabled: bool,
    note_outline_default_open: bool,
    note_outline_depth: String,
    preserve: bool,
    clear: bool,
    hide: bool,
    require_confirm_destructive: bool,
    remember_pad_source: bool,
    clipboard_hide: bool,
    clipboard_layout: [String; 4],
    clipboard_management: [String; 3],
    clipboard_ascending: bool,
    paste_keep_visible: bool,
    paste_escape: bool,
    paste_next_chord: Option<String>,
    paste_cancel_chord: Option<String>,
    toasts: bool,
    duration: f32,
    debug_logging: bool,
    disable_timer_updates: bool,
    timer_refresh: f32,
    inline: bool,
    errors: bool,
}

#[derive(Clone)]
struct NoteModeChoice {
    mode: NoteViewMode,
    label: &'static str,
    disabled: bool,
}

impl SelectItem for NoteModeChoice {
    type Value = NoteViewMode;
    fn value(&self) -> &NoteViewMode { &self.mode }
    fn title(&self) -> SharedString { self.label.into() }
    fn disabled(&self) -> bool { self.disabled }
}

fn note_view_mode_choices(split_enabled: bool) -> Vec<NoteModeChoice> {
    use NoteViewMode::*;
    [(Edit, "Edit"), (Preview, "Preview"), (Split, "Split")].into_iter()
        .map(|(mode, label)| NoteModeChoice { mode, label, disabled: mode == Split && !split_enabled })
        .collect()
}

struct NoteViewModeControl {
    window: WindowId,
    select: Entity<SelectState<Vec<NoteModeChoice>>>,
    split_enabled: bool,
    _subscription: Subscription,
}

#[derive(Clone)]
struct ExternalOpenChoice(NoteExternalOpen, &'static str);

impl SelectItem for ExternalOpenChoice {
    type Value = NoteExternalOpen;
    fn value(&self) -> &NoteExternalOpen { &self.0 }
    fn title(&self) -> SharedString { self.1.into() }
}

fn note_external_open_choices() -> Vec<ExternalOpenChoice> {
    use NoteExternalOpen::*;
    vec![ExternalOpenChoice(Neither, "Neither"), ExternalOpenChoice(Powershell, "Powershell"),
        ExternalOpenChoice(Notepad, "Notepad"), ExternalOpenChoice(Wezterm, "WezTerm")]
}

struct NoteExternalOpenControl {
    window: WindowId,
    select: Entity<SelectState<Vec<ExternalOpenChoice>>>,
    _subscription: Subscription,
}

#[derive(Clone)]
struct DebugLoggingChoice(bool);

impl SelectItem for DebugLoggingChoice {
    type Value = bool;
    fn value(&self) -> &bool { &self.0 }
    fn title(&self) -> SharedString { if self.0 { "Enabled" } else { "Disabled" }.into() }
}

struct DebugLoggingControl {
    window: WindowId,
    select: Entity<SelectState<Vec<DebugLoggingChoice>>>,
    _subscription: Subscription,
}

struct DurationSlider {
    window: WindowId,
    state: Entity<SliderState>,
    _subscription: Subscription,
}

struct OutlineDepthControl {
    window: WindowId,
    input: Entity<InputState>,
    drag: Option<NumberDrag>,
    _input: Subscription,
    _steps: Subscription,
}

struct NoteNumberControl {
    window: WindowId,
    input: Entity<InputState>,
    _subscription: Subscription,
}
impl Values {
    // The section-specific Actions button must leave the separate plugin draft
    // for the main Settings Save, even when the plugin section is collapsed.
    fn exclude_clipboard_draft(&mut self, baseline: &Self) {
        self.clipboard_hide = baseline.clipboard_hide;
        self.clipboard_layout.clone_from(&baseline.clipboard_layout);
        self.clipboard_management.clone_from(&baseline.clipboard_management);
        self.clipboard_ascending = baseline.clipboard_ascending;
    }

    fn validate_actions(&mut self, baseline: &Self, duration: &str, timer: &str) -> Result<(), &'static str> {
        for index in 0..CLIPBOARD_LAYOUT_FIELDS.len() {
            if !same_note_number::<f32>(&baseline.clipboard_layout[index], &self.clipboard_layout[index]) {
                clipboard_layout_number(index, &self.clipboard_layout[index])?;
            }
        }
        self.timer_refresh = resolve_timer_refresh(timer, baseline.timer_refresh, self.disable_timer_updates)?;
        self.duration = resolve_duration(duration, baseline.duration, self.toasts)?;
        Ok(())
    }

    fn validate_notes(&self, baseline: &Self) -> Result<(), &'static str> {
        if !same_note_number::<usize>(&baseline.note_more_limit, &self.note_more_limit) {
            resolve_note_limit(&self.note_more_limit)?;
        }
        if !same_note_number::<f32>(&baseline.note_panel_width, &self.note_panel_width)
            || !same_note_number::<f32>(&baseline.note_panel_height, &self.note_panel_height)
        {
            self.note_panel_size()?;
        }
        resolve_outline_depth(&baseline.note_outline_depth, &self.note_outline_depth)?;
        Ok(())
    }

    fn footer_changes(&mut self, baseline: &Self, duration: &str, timer: &str) -> Result<Vec<Change>, &'static str> {
        self.validate_actions(baseline, duration, timer)?;
        self.validate_notes(baseline)?;
        if self.playback_chords() != baseline.playback_chords() {
            let chords = normalize_playback_chords(self.playback_chords());
            for (index, chord) in chords.iter().enumerate() {
                if chord.as_deref().is_some_and(|value| parse_hotkey(value).is_none()) {
                    return Err(if index == 0 { "Enter a valid Next shortcut." } else { "Enter a valid Cancel shortcut." });
                }
            }
            if let [Some(next), Some(cancel)] = &chords
                && parse_hotkey(next) == parse_hotkey(cancel)
            {
                return Err("Choose different Next and Cancel shortcuts.");
            }
            self.set_playback_chords(chords);
        }
        Ok(baseline.changes(self))
    }

    fn copy_notes_from(&mut self, source: &Self) {
        self.note_show_details = source.note_show_details;
        self.note_more_limit.clone_from(&source.note_more_limit);
        self.note_panel_width.clone_from(&source.note_panel_width);
        self.note_panel_height.clone_from(&source.note_panel_height);
        self.note_save_on_close = source.note_save_on_close;
        self.note_confirm_discard = source.note_confirm_discard;
        self.note_always_overwrite = source.note_always_overwrite;
        self.note_images_as_links = source.note_images_as_links;
        self.note_rich_markdown = source.note_rich_markdown;
        self.note_split_view = source.note_split_view;
        self.note_task_lists = source.note_task_lists;
        self.note_interactive_checkboxes = source.note_interactive_checkboxes;
        self.note_collapsible_sections = source.note_collapsible_sections;
        self.note_remember_collapsed_sections = source.note_remember_collapsed_sections;
        self.note_callouts = source.note_callouts;
        self.note_backlinks = source.note_backlinks;
        self.note_aliases = source.note_aliases;
        self.note_templates = source.note_templates;
        self.note_default_view_mode = source.note_default_view_mode;
        self.note_external_open = source.note_external_open;
        self.note_outline_enabled = source.note_outline_enabled;
        self.note_outline_default_open = source.note_outline_default_open;
        self.note_outline_depth.clone_from(&source.note_outline_depth);
    }
    fn playback_chords(&self) -> [Option<String>; 2] {
        [self.paste_next_chord.clone(), self.paste_cancel_chord.clone()]
    }
    fn set_playback_chords(&mut self, [next, cancel]: [Option<String>; 2]) {
        self.paste_next_chord = next;
        self.paste_cancel_chord = cancel;
    }
    fn from_settings(settings: &Settings) -> Self {
        Self {
            note_show_details: settings.note_show_details,
            note_more_limit: settings.note_more_limit.to_string(),
            note_panel_width: settings.note_panel_default_size.0.to_string(),
            note_panel_height: settings.note_panel_default_size.1.to_string(),
            note_save_on_close: settings.note_save_on_close,
            note_confirm_discard: settings.note_confirm_discard_unsaved_changes,
            note_always_overwrite: settings.note_always_overwrite,
            note_images_as_links: settings.note_images_as_links,
            note_rich_markdown: settings.note.rich_markdown_enabled,
            note_split_view: settings.note.split_view_enabled,
            note_task_lists: settings.note.task_lists_enabled,
            note_interactive_checkboxes: settings.note.interactive_checkboxes_enabled,
            note_collapsible_sections: settings.note.collapsible_sections_enabled,
            note_remember_collapsed_sections: settings.note.collapsed_sections_persist,
            note_callouts: settings.note.callouts_enabled,
            note_backlinks: settings.note.backlinks_enabled,
            note_aliases: settings.note.aliases_enabled,
            note_templates: settings.note.templates_enabled,
            note_default_view_mode: settings.note.default_view_mode,
            note_external_open: None,
            note_outline_enabled: settings.note.outline_sidebar_enabled,
            note_outline_default_open: settings.note.outline_sidebar_default_open,
            note_outline_depth: settings.note.max_outline_depth.to_string(),
            preserve: settings.preserve_command,
            clear: settings.clear_query_after_run,
            hide: settings.hide_after_run,
            require_confirm_destructive: settings.require_confirm_destructive,
            remember_pad_source: settings.calculation_pad_remember_source,
            clipboard_hide: matches!(Field::ClipboardModifyHideAfterApply.value(settings), Value::Bool(true)),
            clipboard_layout: CLIPBOARD_LAYOUT_FIELDS.map(|field| match field.value(settings) {
                Value::Float(value) => value.to_string(),
                _ => String::new(),
            }),
            clipboard_management: CLIPBOARD_MANAGEMENT_FIELDS.map(|field| match field.value(settings) {
                Value::OptionalText(Some(value)) => value,
                _ => String::new(),
            }),
            clipboard_ascending: matches!(Field::ClipboardModifyManagementSortAscending.value(settings), Value::Bool(true)),
            paste_keep_visible: settings.paste_sequence.keep_dialog_visible_during_playback,
            paste_escape: settings.paste_sequence.escape_cancel_enabled,
            paste_next_chord: settings.paste_sequence.next_hotkey.clone(),
            paste_cancel_chord: settings.paste_sequence.cancel_hotkey.clone(),
            toasts: settings.enable_toasts,
            duration: settings.toast_duration,
            debug_logging: settings.debug_logging,
            disable_timer_updates: settings.disable_timer_updates,
            timer_refresh: settings.timer_refresh,
            inline: settings.show_inline_errors,
            errors: settings.show_error_toasts,
        }
    }
    fn changes(&self, desired: &Self) -> Vec<Change> {
        let mut changes: Vec<_> = [
            (Field::NoteShowDetails, Value::Bool(self.note_show_details), Value::Bool(desired.note_show_details)),
            (Field::NoteSaveOnClose, Value::Bool(self.note_save_on_close), Value::Bool(desired.note_save_on_close)),
            (Field::NoteConfirmDiscard, Value::Bool(self.note_confirm_discard), Value::Bool(desired.note_confirm_discard)),
            (Field::NoteAlwaysOverwrite, Value::Bool(self.note_always_overwrite), Value::Bool(desired.note_always_overwrite)),
            (Field::NoteImagesAsLinks, Value::Bool(self.note_images_as_links), Value::Bool(desired.note_images_as_links)),
            (Field::NoteRichMarkdownEnabled, Value::Bool(self.note_rich_markdown), Value::Bool(desired.note_rich_markdown)),
            (Field::NoteSplitViewEnabled, Value::Bool(self.note_split_view), Value::Bool(desired.note_split_view)),
            (Field::NoteTaskListsEnabled, Value::Bool(self.note_task_lists), Value::Bool(desired.note_task_lists)),
            (Field::NoteInteractiveCheckboxesEnabled, Value::Bool(self.note_interactive_checkboxes), Value::Bool(desired.note_interactive_checkboxes)),
            (Field::NoteCollapsibleSectionsEnabled, Value::Bool(self.note_collapsible_sections), Value::Bool(desired.note_collapsible_sections)),
            (Field::NoteCollapsedSectionsPersist, Value::Bool(self.note_remember_collapsed_sections), Value::Bool(desired.note_remember_collapsed_sections)),
            (Field::NoteCalloutsEnabled, Value::Bool(self.note_callouts), Value::Bool(desired.note_callouts)),
            (Field::NoteBacklinksEnabled, Value::Bool(self.note_backlinks), Value::Bool(desired.note_backlinks)),
            (Field::NoteAliasesEnabled, Value::Bool(self.note_aliases), Value::Bool(desired.note_aliases)),
            (Field::NoteTemplatesEnabled, Value::Bool(self.note_templates), Value::Bool(desired.note_templates)),
            (Field::NoteDefaultViewMode, Value::NoteViewMode(self.note_default_view_mode), Value::NoteViewMode(desired.note_default_view_mode)),
            (Field::NoteOutlineSidebarEnabled, Value::Bool(self.note_outline_enabled), Value::Bool(desired.note_outline_enabled)),
            (Field::NoteOutlineSidebarDefaultOpen, Value::Bool(self.note_outline_default_open), Value::Bool(desired.note_outline_default_open)),
            (Field::PreserveCommand, Value::Bool(self.preserve), Value::Bool(desired.preserve)),
            (Field::PasteSequencesKeepDialogVisible, Value::Bool(self.paste_keep_visible), Value::Bool(desired.paste_keep_visible)),
            (Field::PasteSequencesEscapeCancelEnabled, Value::Bool(self.paste_escape), Value::Bool(desired.paste_escape)),
            (
                Field::RequireConfirmDestructive,
                Value::Bool(self.require_confirm_destructive),
                Value::Bool(desired.require_confirm_destructive),
            ),
            (
                Field::CalculationPadRememberSource,
                Value::Bool(self.remember_pad_source),
                Value::Bool(desired.remember_pad_source),
            ),
            (
                Field::ClearQueryAfterRun,
                Value::Bool(self.clear),
                Value::Bool(desired.clear),
            ),
            (
                Field::HideAfterRun,
                Value::Bool(self.hide),
                Value::Bool(desired.hide),
            ),
            (
                Field::ClipboardModifyHideAfterApply,
                Value::Bool(self.clipboard_hide),
                Value::Bool(desired.clipboard_hide),
            ),
            (
                Field::ClipboardModifyManagementSortAscending,
                Value::Bool(self.clipboard_ascending),
                Value::Bool(desired.clipboard_ascending),
            ),
            (Field::DisableTimerUpdates, Value::Bool(self.disable_timer_updates), Value::Bool(desired.disable_timer_updates)),
            (Field::TimerRefresh, Value::Float(self.timer_refresh), Value::Float(desired.timer_refresh)),
            (
                Field::EnableToasts,
                Value::Bool(self.toasts),
                Value::Bool(desired.toasts),
            ),
            (
                Field::ToastDuration,
                Value::Float(self.duration),
                Value::Float(desired.duration),
            ),
            (Field::DebugLogging, Value::Bool(self.debug_logging), Value::Bool(desired.debug_logging)),
            (
                Field::ShowInlineErrors,
                Value::Bool(self.inline),
                Value::Bool(desired.inline),
            ),
            (
                Field::ShowErrorToasts,
                Value::Bool(self.errors),
                Value::Bool(desired.errors),
            ),
        ]
        .into_iter()
        .filter(|(_, baseline, desired)| baseline != desired)
        .map(|(field, baseline, desired)| Change {
            field,
            baseline,
            desired,
        })
        .collect();
        for (index, field) in CLIPBOARD_MANAGEMENT_FIELDS.into_iter().enumerate() {
            let before = &self.clipboard_management[index];
            let after = &desired.clipboard_management[index];
            if before != after {
                changes.push(Change {
                    field,
                    baseline: Value::OptionalText(Some(before.clone())),
                    desired: Value::OptionalText(Some(after.clone())),
                });
            }
        }
        for (index, field) in CLIPBOARD_LAYOUT_FIELDS.into_iter().enumerate() {
            if let (Ok(before), Ok(after)) = (self.clipboard_layout[index].trim().parse::<f32>(), desired.clipboard_layout[index].trim().parse::<f32>())
                && before != after
            {
                changes.push(Change { field, baseline: Value::Float(before), desired: Value::Float(after) });
            }
        }
        if let (Ok(before), Ok(after)) = (self.note_outline_depth.trim().parse::<usize>(), resolve_outline_depth(&self.note_outline_depth, &desired.note_outline_depth))
            && before != after
        {
            changes.push(Change { field: Field::NoteMaxOutlineDepth, baseline: Value::Count(before), desired: Value::Count(after) });
        }
        if let (Ok(before), Ok(after)) = (self.note_more_limit.trim().parse::<usize>(), resolve_note_limit(&desired.note_more_limit)) && before != after {
            changes.push(Change { field: Field::NoteMoreLimit, baseline: Value::Count(before), desired: Value::Count(after) });
        }
        if let ((Ok(width), Ok(height)), Ok(after)) = ((self.note_panel_width.trim().parse::<f32>(), self.note_panel_height.trim().parse::<f32>()), desired.note_panel_size())
            && (width, height) != after {
            let before = (width, height);
            changes.push(Change { field: Field::NotePanelSize, baseline: Value::FloatPair(before), desired: Value::FloatPair(after) });
        }
        if let (Some(before), Some(after)) = (self.note_external_open, desired.note_external_open) && before != after {
            changes.push(Change { field: Field::NoteExternalOpen, baseline: Value::NoteExternalOpen(before), desired: Value::NoteExternalOpen(after) });
        }
        changes
    }
}

fn resolve_note_limit(text: &str) -> Result<usize, &'static str> {
    text.trim().parse::<usize>().ok().filter(|value| *value >= 1)
        .ok_or("Tag/link preview limit must be a positive integer.")
}

fn same_note_number<T: std::str::FromStr + PartialEq>(before: &str, after: &str) -> bool {
    before == after || matches!((before.trim().parse::<T>(), after.trim().parse::<T>()), (Ok(a), Ok(b)) if a == b)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct NoteCreationPreferences {
    pub(super) show_details: bool,
    pub(super) more_limit: usize,
    pub(super) panel_size: (f32, f32),
}

impl NoteCreationPreferences {
    pub(super) fn from_catalog(catalog: &LauncherSearchCatalog) -> Self {
        Self {
            show_details: catalog.note_show_details,
            more_limit: catalog.note_more_limit,
            panel_size: catalog.note_panel_default_size,
        }
    }

    fn apply_acknowledgement(&mut self, ack: &ScopedSettingsAcknowledgement) {
        for (field, value) in &ack.values {
            match (field, value) {
                (Field::NoteShowDetails, Value::Bool(value)) => self.show_details = *value,
                (Field::NoteMoreLimit, Value::Count(value)) => self.more_limit = *value,
                (Field::NotePanelSize, Value::FloatPair(value)) => self.panel_size = *value,
                _ => {}
            }
        }
    }

    fn write_catalog(self, catalog: &mut LauncherSearchCatalog) {
        catalog.note_show_details = self.show_details;
        catalog.note_more_limit = self.more_limit;
        catalog.note_panel_default_size = self.panel_size;
    }
}

impl Values {
    fn note_panel_size(&self) -> Result<(f32, f32), &'static str> {
        let width = self.note_panel_width.trim().parse::<f32>().ok();
        let height = self.note_panel_height.trim().parse::<f32>().ok();
        match (width, height) {
            (Some(width), Some(height)) if (200.0..=2000.0).contains(&width) && (150.0..=1600.0).contains(&height) => Ok((width, height)),
            _ => Err("Note panel width must be 200–2000 and height 150–1600."),
        }
    }
}

fn timer_settings_focus(target: settings_navigation::Target, disabled: bool) -> settings_navigation::Target {
    use settings_navigation::Target::*;
    if disabled && target == TimerRefresh { DisableTimerUpdates } else { target }
}

fn feedback_search_focus(target: settings_navigation::Target, toasts: bool, timer_disabled: bool) -> settings_navigation::Target {
    use settings_navigation::Target::*;
    match target {
        Duration | DurationValue if !toasts => Toasts,
        _ => timer_settings_focus(target, timer_disabled),
    }
}

fn resolve_timer_refresh(text: &str, baseline: f32, disabled: bool) -> Result<f32, &'static str> {
    if text == baseline.to_string() { return Ok(baseline); }
    match text.trim().parse::<f32>() {
        Ok(value) if (0.1..=60.0).contains(&value) => Ok(value),
        _ if disabled => Ok(baseline),
        _ => Err("Timer refresh rate must be a number from 0.1 to 60 seconds."),
    }
}

fn resolve_duration(text: &str, baseline: f32, toasts: bool) -> Result<f32, &'static str> {
    if text == baseline.to_string() {
        return Ok(baseline);
    }
    match text.trim().parse::<f32>() {
        Ok(value) if value.is_finite() && (0.1..=5.0).contains(&value) => Ok(value),
        _ if !toasts => Ok(baseline),
        _ => Err("Toast duration must be a number from 0.1 to 5.0 seconds."),
    }
}

fn resolve_outline_depth(baseline: &str, text: &str) -> Result<usize, &'static str> {
    match text.trim().parse::<usize>() {
        Ok(value) if text == baseline || (1..=6).contains(&value) => Ok(value),
        _ => Err("Max outline depth must be a whole number from 1 to 6."),
    }
}

fn outline_settings_focus(target: settings_navigation::Target, enabled: bool) -> settings_navigation::Target {
    use settings_navigation::Target::*;
    if target == NoteOutlineDefaultOpen && !enabled { NoteOutlineSidebar } else { target }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RestartDraft {
    baseline: Option<Values>,
    draft: Option<Values>,
    duration_text: String,
    timer_text: String,
    busy: bool,
}
impl RestartDraft {
    pub(super) fn dirty(&self) -> bool {
        self.baseline != self.draft
            || self
                .baseline
                .as_ref()
                .is_some_and(|base| self.duration_text != base.duration.to_string()
                    || self.timer_text != base.timer_refresh.to_string())
    }
}

struct ClipboardResetReview {
    operation: settings_editor::SettingsOperationReceipt,
    attempt: u64,
    disclosure: u64,
    path: std::path::PathBuf,
    catalog: Arc<ClipboardModifierCatalog>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResetDecision { Confirm, Cancel }

impl ClipboardResetReview {
    fn take(
        pending: &mut Option<Arc<Self>>,
        issued: &Arc<Self>,
        decision: ResetDecision,
    ) -> Option<Arc<Self>> {
        if !pending.as_ref().is_some_and(|review| Arc::ptr_eq(review, issued)) { return None; }
        pending.take().filter(|_| decision == ResetDecision::Confirm)
    }
}

fn run_clipboard_configuration(
    store: &ClipboardModifierStore,
    reset: Option<&ClipboardResetReview>,
    current: &dyn Fn() -> bool,
) -> Result<CheckedCatalogRead, String> {
    if let Some(reset) = reset {
        if reset.path != store.path { return Ok(CheckedCatalogRead::Changed); }
        return store.reset_to_factory_defaults_checked(&reset.catalog, current)
            .map_err(|error| format!("Could not reset Clipboard Modify. Previous settings retained. Check the configuration and backup folder, then retry. {error:#}"));
    }
    store.refresh_checked(current).map_err(|error| match error {
        CheckedCatalogError::InvalidCurrent => "Configuration is invalid; previous settings retained.",
        _ => "Configuration unavailable; previous settings retained.",
    }.to_owned())
}

#[derive(Clone)]
pub(super) struct ClipboardOpenOrigin {
    operation: settings_editor::SettingsOperationReceipt,
    host: settings_editor::SettingsHostOwner,
    section: EntityId,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    disclosure: u64,
}

impl ClipboardOpenOrigin {
    pub(super) fn shell(&self) -> &settings_editor::SettingsShellReceipt {
        self.operation.shell_receipt()
    }

    pub(super) fn lease_current(&self) -> bool {
        self.operation.host_current(&self.host, self.section, &self.mount, self.attempt, self.shell().window)
    }

    // Activation deliberately moves the foreground to the child. Settlement
    // still requires the original section and shell, without requiring focus.
    pub(super) fn retained(&self, root: &RootWindow, cx: &App) -> bool {
        !root.restart_admission.is_fenced() && !root.settings_host.transition_pending()
            && self.lease_current() && root.settings_shell_session_current(self.shell())
            && root.settings_editor.disclosure_revision() == self.disclosure
            && root.settings_section_present(MainSection::ClipboardModify)
            && root.settings_editor.section_expanded(MainSection::ClipboardModify)
            && !root.settings_editor.attached_collapsed()
            && root.settings_actions.as_ref().is_some_and(|actions| {
                let view = actions.read(cx);
                !view.busy() && view.clipboard_reset.is_none()
                    && self.operation.session_current(actions.entity_id(), &view.mount, view.aux_attempt)
            })
    }

    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.retained(root, cx)
            && root.settings_operation_visible_current(&self.operation, self.section,
                &self.mount, self.attempt, self.shell().window, cx)
            && current_foreground_identity() == Some(self.shell().native.identity)
    }
}

pub(super) struct ActionsSettings {
    root: WeakEntity<RootWindow>,
    host: settings_editor::SettingsHostOwner,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    aux_attempt: u64,
    pending_duration_sync: Option<(settings_editor::SettingsOperationReceipt, String, Option<String>)>,
    pad_preference_during_read: Option<bool>,
    checkbox_focus: HashMap<Field, FocusHandle>,
    note_view_mode_control: Option<NoteViewModeControl>,
    note_external_open_control: Option<NoteExternalOpenControl>,
    debug_logging_control: Option<DebugLoggingControl>,
    duration_slider: Option<DurationSlider>,
    duration_slider_focus: FocusHandle,
    outline_depth_control: Option<OutlineDepthControl>,
    note_number_controls: std::collections::HashMap<usize, NoteNumberControl>,
    note_rows: MeasuredRows,
    playback_rows: MeasuredRows,
    action_rows: MeasuredRows,
    clipboard_rows: MeasuredRows,
    scroll: ScrollHandle,
    baseline: Option<Values>,
    draft: Option<Values>,
    duration: Entity<InputState>,
    _duration_sub: Subscription,
    timer_rate: Entity<InputState>,
    _timer_sub: Subscription,
    clipboard_management: [Entity<InputState>; 3],
    _clipboard_management_subs: [Subscription; 3],
    reading: bool,
    pending: Option<(SettingsBooleanSaveToken, Vec<Change>)>,
    playback_edit_pending: bool,
    playback_chord_baseline: Option<Result<PlaybackChordSnapshot, String>>,
    playback_chord_controls: Option<(WindowId, [Entity<InputState>; 2], Vec<Subscription>)>,
    playback_enable_focus: [FocusHandle; 2],
    playback_cancel_focus: FocusHandle,
    playback_save_focus: FocusHandle,
    status: Option<String>,
    status_section: SaveSection,
    clipboard_status: Option<String>,
    clipboard_reset: Option<Arc<ClipboardResetReview>>,
    clipboard_focus: FocusHandle,
    clipboard_button_focus: [FocusHandle; 6],
}
impl ActionsSettings {
    pub(super) fn clipboard_draft_pending(&self) -> bool {
        self.baseline.as_ref().zip(self.draft.as_ref()).is_some_and(|(base, draft)| {
            base.clipboard_hide != draft.clipboard_hide || base.clipboard_ascending != draft.clipboard_ascending
                || base.clipboard_layout != draft.clipboard_layout || base.clipboard_management != draft.clipboard_management
        })
    }

    pub(super) fn notes_membership_blocked(&self) -> bool {
        self.busy() || self.baseline.as_ref().zip(self.draft.as_ref()).is_some_and(|(base, draft)| {
            resolve_outline_depth(&base.note_outline_depth, &draft.note_outline_depth).is_err()
                || !same_note_number::<usize>(&base.note_more_limit, &draft.note_more_limit)
                || !same_note_number::<f32>(&base.note_panel_width, &draft.note_panel_width)
                || !same_note_number::<f32>(&base.note_panel_height, &draft.note_panel_height)
                || base.changes(draft).iter().any(|change| is_note_field(change.field))
        })
    }
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        host: settings_editor::SettingsHostOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let duration = cx.new(|cx| InputState::new(window, cx).placeholder("0.1–5.0 seconds"));
        let sub = cx.subscribe(&duration, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let timer_rate = cx.new(|cx| InputState::new(window, cx).placeholder("0.1–60 seconds"));
        let timer_sub = cx.subscribe(&timer_rate, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        let clipboard_management = std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx)));
        let clipboard_management_subs = Self::subscribe_clipboard_management(&clipboard_management, window.window_handle(), cx);
        let checkbox_focus = [
            Field::NoteShowDetails,
            Field::NoteSaveOnClose,
            Field::NoteConfirmDiscard,
            Field::NoteAlwaysOverwrite,
            Field::NoteImagesAsLinks,
            Field::NoteRichMarkdownEnabled,
            Field::NoteSplitViewEnabled,
            Field::NoteTaskListsEnabled,
            Field::NoteInteractiveCheckboxesEnabled,
            Field::NoteCollapsibleSectionsEnabled,
            Field::NoteCollapsedSectionsPersist,
            Field::NoteCalloutsEnabled,
            Field::NoteBacklinksEnabled,
            Field::NoteAliasesEnabled,
            Field::NoteTemplatesEnabled,
            Field::NoteOutlineSidebarEnabled,
            Field::NoteOutlineSidebarDefaultOpen,
            Field::PreserveCommand,
            Field::ClearQueryAfterRun,
            Field::HideAfterRun,
            Field::RequireConfirmDestructive,
            Field::CalculationPadRememberSource,
            Field::ClipboardModifyHideAfterApply,
            Field::ClipboardModifyManagementSortAscending,
            Field::EnableToasts,
            Field::PasteSequencesKeepDialogVisible,
            Field::PasteSequencesEscapeCancelEnabled,
            Field::ShowInlineErrors,
            Field::ShowErrorToasts,
            Field::DisableTimerUpdates,
        ]
        .into_iter()
        .map(|field| (field, cx.focus_handle()))
        .collect();
        Self {
            root,
            host,
            owner,
            mount,
            attempt: 0,
            aux_attempt: 0,
            pending_duration_sync: None,
            pad_preference_during_read: None,
            checkbox_focus,
            note_view_mode_control: None,
            note_external_open_control: None,
            debug_logging_control: None,
            duration_slider: None,
            duration_slider_focus: cx.focus_handle(),
            outline_depth_control: None,
            note_number_controls: Default::default(),
            note_rows: Default::default(),
            playback_rows: Default::default(),
            action_rows: Default::default(),
            clipboard_rows: Default::default(),
            scroll: ScrollHandle::new(),
            baseline: None,
            draft: None,
            duration,
            _duration_sub: sub,
            timer_rate,
            _timer_sub: timer_sub,
            clipboard_management,
            _clipboard_management_subs: clipboard_management_subs,
            reading: false,
            pending: None,
            playback_edit_pending: false,
            playback_chord_baseline: None,
            playback_chord_controls: None,
            playback_enable_focus: [cx.focus_handle(), cx.focus_handle()],
            playback_cancel_focus: cx.focus_handle(),
            playback_save_focus: cx.focus_handle(),
            status: None,
            status_section: SaveSection::Actions,
            clipboard_status: None,
            clipboard_reset: None,
            clipboard_focus: cx.focus_handle(),
            clipboard_button_focus: std::array::from_fn(|_| cx.focus_handle()),
        }
    }

    fn subscribe_clipboard_management(
        inputs: &[Entity<InputState>; 3], window: AnyWindowHandle, cx: &mut Context<Self>,
    ) -> [Subscription; 3] {
        std::array::from_fn(|index| {
            cx.subscribe(&inputs[index], move |view: &mut Self, source, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) || view.clipboard_management[index] != source
                    || !view.mount.is_current() || view.busy()
                    || !view.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.settings_actions.as_ref().is_some_and(|owner| owner.entity_id() == cx.entity_id())
                            && root.settings_editor.shell_receipt().is_some_and(|shell| {
                                root.settings_shell_host_current(&shell, window.window_id(), cx)
                            })
                    })
                {
                    return;
                }
                let Some(draft) = &mut view.draft else { return; };
                let value = source.read(cx).value();
                if draft.clipboard_management[index] != value.as_str() {
                    draft.clipboard_management[index] = value.to_string();
                    view.status = None;
                    cx.notify();
                }
            })
        })
    }

    pub(super) fn native_transfer_controls(&self, cx: &App) -> [settings_host::InputControl; 5] {
        use settings_host::InputSlot;
        [(InputSlot::ActionsDuration, &self.duration), (InputSlot::ActionsTimerRate, &self.timer_rate),
            (InputSlot::ClipboardTemplateFilter, &self.clipboard_management[0]),
            (InputSlot::ClipboardPipelineFilter, &self.clipboard_management[1]),
            (InputSlot::ClipboardManagementSort, &self.clipboard_management[2])]
            .map(|(slot, input)| settings_host::InputControl {
                slot, input: input.clone(), readonly: input.read(cx).presentation().is_readonly(),
            })
    }

    fn sync_duration_slider(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.as_ref().filter(|draft| draft.toasts) else {
            self.duration_slider = None;
            return;
        };
        let window_id = window.window_handle().window_id();
        let value = self.duration.read(cx).value().as_str().trim().parse::<f32>().ok()
            .filter(|value| (0.1..=5.0).contains(value));
        if let Some(slider) = self.duration_slider.as_ref().filter(|slider| slider.window == window_id) {
            if let Some(value) = value
                && !matches!(slider.state.read(cx).value(), SliderValue::Single(old) if old == value)
            {
                slider.state.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            return;
        }
        // The slider is presentation only until the user moves it. Preserve any
        // stored out-of-range value in the numeric editor until then.
        let state = cx.new(|_| SliderState::new().min(0.1).max(5.0).step(0.01)
            .default_value(value.unwrap_or(draft.duration.clamp(0.1, 5.0))));
        let mount = self.mount.clone();
        let subscription = cx.subscribe_in(&state, window, move |view, source, event: &SliderEvent, window, cx| {
            let SliderEvent::Change(SliderValue::Single(value)) = event else { return; };
            if !value.is_finite() || !view.control_current(&mount, window, cx) || window.has_active_prompt()
                || !view.draft.as_ref().is_some_and(|draft| draft.toasts)
                || !view.duration_slider.as_ref().is_some_and(|slider| slider.window == window.window_handle().window_id() && slider.state == *source)
                || view.duration.read(cx).presentation().is_readonly()
            { return; }
            let text = ((*value * 100.0).round() / 100.0).clamp(0.1, 5.0).to_string();
            view.duration.update(cx, |input, cx| input.set_value(text, window, cx));
            view.status = None;
            cx.notify();
        });
        self.duration_slider = Some(DurationSlider { window: window_id, state, _subscription: subscription });
    }

    fn debug_logging_select(&mut self, selected: bool, window: &mut Window, cx: &mut Context<Self>)
        -> Entity<SelectState<Vec<DebugLoggingChoice>>>
    {
        let window_id = window.window_handle().window_id();
        if let Some(control) = self.debug_logging_control.as_ref().filter(|control| control.window == window_id) {
            let select = control.select.clone();
            if select.read(cx).selected_value() != Some(&selected) {
                select.update(cx, |state, cx| state.set_selected_value(&selected, window, cx));
            }
            return select;
        }
        let choices = vec![DebugLoggingChoice(false), DebugLoggingChoice(true)];
        let index = Some(IndexPath::new(if selected { 1 } else { 0 }));
        let select = cx.new(|cx| SelectState::new(choices, index, window, cx));
        let mount = self.mount.clone();
        let subscription = cx.subscribe_in(&select, window, move |view, source, event: &SelectEvent<Vec<DebugLoggingChoice>>, window, cx| {
            let SelectEvent::Confirm(Some(selected)) = event else { return; };
            if !view.control_current(&mount, window, cx) || window.has_active_prompt()
                || !view.debug_logging_control.as_ref().is_some_and(|control| control.window == window.window_handle().window_id() && control.select == *source)
            { return; }
            if let Some(draft) = &mut view.draft {
                draft.debug_logging = *selected;
                view.status = None;
                cx.notify();
            }
        });
        self.debug_logging_control = Some(DebugLoggingControl { window: window_id, select: select.clone(), _subscription: subscription });
        select
    }

    #[inline(never)]
    fn note_view_mode_select(
        &mut self, selected: NoteViewMode, split_enabled: bool, window: &mut Window, cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<NoteModeChoice>>> {
        let window_id = window.window_handle().window_id();
        if let Some(control) = self.note_view_mode_control.as_mut().filter(|control| control.window == window_id) {
            let select = control.select.clone();
            if control.split_enabled != split_enabled || select.read(cx).selected_value() != Some(&selected) {
                select.update(cx, |state, cx| {
                    if control.split_enabled != split_enabled {
                        state.set_items(note_view_mode_choices(split_enabled), window, cx);
                    }
                    if state.selected_value() != Some(&selected) { state.set_selected_value(&selected, window, cx); }
                });
                control.split_enabled = split_enabled;
            }
            return select;
        }

        let choices = note_view_mode_choices(split_enabled);
        let index = choices.iter().position(|choice| choice.mode == selected).map(IndexPath::new);
        let select = cx.new(|cx| SelectState::new(choices, index, window, cx));
        let mount = self.mount.clone();
        let subscription = cx.subscribe_in(&select, window, move |view: &mut Self, source, event: &SelectEvent<Vec<NoteModeChoice>>, window, cx| {
            let SelectEvent::Confirm(Some(selected)) = event else { return; };
            if !view.control_current(&mount, window, cx)
                || !view.note_view_mode_control.as_ref().is_some_and(|control| {
                    control.window == window.window_handle().window_id() && control.select == *source
                })
            { return; }
            let Some(draft) = &mut view.draft else { return; };
            if *selected != NoteViewMode::Split || draft.note_split_view {
                draft.note_default_view_mode = *selected;
                view.status = None;
            }
            cx.notify();
        });
        self.note_view_mode_control = Some(NoteViewModeControl { window: window_id, select: select.clone(),
            split_enabled, _subscription: subscription });
        select
    }

    #[inline(never)]
    fn note_external_open_select(
        &mut self, choice: Option<NoteExternalOpen>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Entity<SelectState<Vec<ExternalOpenChoice>>> {
        let window_id = window.window_handle().window_id();
        let selected = choice.unwrap_or(NoteExternalOpen::Wezterm);
        if let Some(control) = self.note_external_open_control.as_ref().filter(|control| control.window == window_id) {
            let select = control.select.clone();
            if select.read(cx).selected_value() != Some(&selected) {
                select.update(cx, |state, cx| state.set_selected_value(&selected, window, cx));
            }
            return select;
        }
        let choices = note_external_open_choices();
        let index = choices.iter().position(|choice| choice.0 == selected).map(IndexPath::new);
        let select = cx.new(|cx| SelectState::new(choices, index, window, cx));
        let mount = self.mount.clone();
        let subscription = cx.subscribe_in(&select, window, move |view: &mut Self, source, event: &SelectEvent<Vec<ExternalOpenChoice>>, window, cx| {
            let SelectEvent::Confirm(Some(selected)) = event else { return; };
            if !view.control_current(&mount, window, cx) || !view.note_external_open_control.as_ref().is_some_and(|control| {
                control.window == window.window_handle().window_id() && control.select == *source
            }) { return; }
            let Some(draft) = &mut view.draft else { return; };
            if draft.note_external_open.is_some() {
                draft.note_external_open = Some(*selected);
                view.status = None;
                cx.notify();
            }
        });
        self.note_external_open_control = Some(NoteExternalOpenControl { window: window_id, select: select.clone(), _subscription: subscription });
        select
    }

    fn note_number_input(&mut self, index: usize, text: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let window_id = window.window_handle().window_id();
        if let Some(control) = self.note_number_controls.get(&index).filter(|control| control.window == window_id) {
            return control.input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let mount = self.mount.clone();
        let subscription = cx.subscribe_in(&input, window, move |view: &mut Self, source, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change)
                || !view.note_number_controls.get(&index).is_some_and(|control| control.input == *source && control.window == window.window_handle().window_id())
                || !view.control_current(&mount, window, cx) { return; }
            let Some(draft) = &mut view.draft else { return; };
            let text = source.read(cx).value().to_string();
            match index {
                0 => draft.note_more_limit = text,
                1 => draft.note_panel_width = text,
                2 => draft.note_panel_height = text,
                3..=6 => draft.clipboard_layout[index - 3] = text,
                _ => return,
            }
            view.status = None;
            cx.notify();
        });
        self.note_number_controls.insert(index, NoteNumberControl { window: window_id, input: input.clone(), _subscription: subscription });
        input
    }

    fn depth_control_current(&self, input: &Entity<InputState>, window: &Window) -> bool {
        self.outline_depth_control.as_ref().is_some_and(|control| {
            control.window == window.window_handle().window_id() && control.input == *input
        })
    }

    #[inline(never)]
    fn outline_depth_input(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let window_id = window.window_handle().window_id();
        if let Some(control) = self.outline_depth_control.as_ref().filter(|control| control.window == window_id) {
            return control.input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let mount = self.mount.clone();
        let input_events = cx.subscribe_in(&input, window, move |view: &mut Self, source, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change) || !view.depth_control_current(source, window)
                || !view.control_current(&mount, window, cx) { return; }
            let Some(draft) = &mut view.draft else { return; };
            let text = source.read(cx).value().to_string();
            if draft.note_outline_depth != text {
                draft.note_outline_depth = text;
                view.status = None;
                cx.notify();
            }
        });
        let mount = self.mount.clone();
        let steps = cx.subscribe_in(&input, window, move |view: &mut Self, source, event: &NumberInputEvent, window, cx| {
            if !view.depth_control_current(source, window) || !view.control_current(&mount, window, cx) { return; }
            let NumberInputEvent::Step(step) = event;
            let baseline = view.baseline.as_ref().and_then(|values| values.note_outline_depth.parse::<usize>().ok()).unwrap_or(1);
            let current = source.read(cx).value().trim().parse::<usize>().unwrap_or(baseline);
            let next = match step {
                StepAction::Increment => current.saturating_add(1),
                StepAction::Decrement => current.saturating_sub(1),
            }.clamp(1, 6);
            view.set_outline_depth(source, next, window, cx);
        });
        self.outline_depth_control = Some(OutlineDepthControl { window: window_id, input: input.clone(), drag: None,
            _input: input_events, _steps: steps });
        input
    }

    fn set_outline_depth(&mut self, input: &Entity<InputState>, depth: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else { return; };
        let next = depth.to_string();
        if draft.note_outline_depth != next {
            draft.note_outline_depth.clone_from(&next);
            self.status = None;
            input.update(cx, |input, cx| input.set_value(next, window, cx));
            cx.notify();
        }
    }

    #[inline(never)]
    fn render_outline_depth(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let press_owner = owner.clone();
        let motion_owner = owner.clone();
        let press_input = input.clone();
        let motion_input = input.clone();
        let release_input = input.clone();
        let mount = self.mount.clone();
        let motion_mount = mount.clone();
        let release_mount = mount.clone();
        let capture = number_drag_area(
            move |event, window, app| {
                let _ = press_owner.update(app, |view, cx| {
                    if !view.depth_control_current(&press_input, window) || !view.control_current(&mount, window, cx)
                        || press_input.focus_handle(cx).is_focused(window) { return; }
                    let value = press_input.read(cx).value().trim().parse::<usize>().ok()
                        .or_else(|| view.baseline.as_ref()?.note_outline_depth.trim().parse().ok()).unwrap_or(1);
                    if let Some(control) = &mut view.outline_depth_control {
                        control.drag = Some(NumberDrag::new(event.position, value as f64, 1., Precision::Whole, 1. ..=6.));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
            move |event, inside, window, app| {
                let _ = motion_owner.update(app, |view, cx| {
                    if !view.depth_control_current(&motion_input, window) { return; }
                    let admitted = event.pressed_button == Some(MouseButton::Left) && view.control_current(&motion_mount, window, cx);
                    let Some(control) = &mut view.outline_depth_control else { return; };
                    if !admitted { control.drag = None; return; }
                    if let Some(value) = control.drag.as_mut().and_then(|drag| {
                        drag.update(event.position, inside, event.modifiers.shift, window.scale_factor())
                    }) { view.set_outline_depth(&motion_input, value as usize, window, cx); }
                });
            },
            move |event, inside, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view.depth_control_current(&release_input, window) { return; }
                    let Some(drag) = view.outline_depth_control.as_mut().and_then(|control| control.drag.take()) else { return; };
                    if !view.control_current(&release_mount, window, cx) { return; }
                    if drag.is_click(event.position, inside) {
                        release_input.focus_handle(cx).focus(window, cx);
                        release_input.update(cx, |input, cx| input.select_all(window, cx));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
        );
        self.measure_note_row(input.focus_handle(cx), div().flex().items_center().gap_2().child(Label::new("Max outline depth"))
            .child(div().relative().w(px(52.)).child(NumberInput::new(input).small().stepper(false)
                .disabled(self.busy()).accessibility_label("Max outline depth"))
                .child(capture))).into_any_element()
    }

    pub(super) fn stage_native_transfer_controls(
        &self, window: &mut Window, cx: &mut Context<Self>,
    ) -> [settings_host::InputControl; 5] {
        self.native_transfer_controls(cx).map(|mut control| {
            let value = control.input.read(cx).value().to_string();
            control.input = cx.new(|cx| {
                let input = InputState::new(window, cx);
                let mut input = match control.slot {
                    settings_host::InputSlot::ActionsDuration => input.placeholder("0.1–5.0 seconds"),
                    settings_host::InputSlot::ActionsTimerRate => input.placeholder("0.1–60 seconds"),
                    _ => input,
                };
                input.set_value(value, window, cx);
                input.set_readonly(true, cx);
                input
            });
            control
        })
    }

    pub(super) fn install_native_transfer_controls(
        &mut self, [duration, rate, template, pipeline, sort]: [Entity<InputState>; 5],
        window: AnyWindowHandle, cx: &mut Context<Self>,
    ) {
        self.duration = duration;
        self.timer_rate = rate;
        self.clipboard_management = [template, pipeline, sort];
        self._clipboard_management_subs = Self::subscribe_clipboard_management(&self.clipboard_management, window, cx);
        self.duration_slider = None;
        [self._duration_sub, self._timer_sub] = [&self.duration, &self.timer_rate].map(|input| {
            cx.subscribe(input, |_: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            })
        });
    }


    pub(super) fn search_destination(&self, target: settings_navigation::Target) -> Option<settings_navigation::Target> {
        let draft = self.draft.as_ref()?;
        let destination = feedback_search_focus(target, draft.toasts, draft.disable_timer_updates);
        self.can_focus(destination).then_some(destination)
    }

    pub(super) fn can_focus(&self, target: settings_navigation::Target) -> bool {
        use settings_navigation::Target::*;
        if self.busy() || !self.mount.is_current() {
            return false;
        }
        let Some(draft) = &self.draft else {
            return false;
        };
        match target {
            PasteNextEnabled | PasteNextHotkey | PasteCancelEnabled | PasteCancelHotkey
            | PasteEscapeCancel | PasteKeepVisible => true,
            PreserveCommand | ClearQuery | HideWindow | RequireConfirmDestructive | CalculationPadRememberSource | ClipboardHideAfterApply | Toasts | Inline | ErrorToasts | PasteSequences | NoteImagesAsLinks | NoteRichMarkdown | NoteSplitView | NoteTaskLists | NoteInteractiveCheckboxes | NoteCollapsibleSections | NoteRememberCollapsedSections | NoteCallouts
            | NoteBacklinks | NoteAliases | NoteTemplates => true,
            NoteSaveOnClose | NoteConfirmDiscard | NoteAlwaysOverwrite | NoteShowDetails
            | NoteMoreLimit | NotePanelWidth | NotePanelHeight => true,
            NoteDefaultViewMode | NoteOutlineSidebar | NoteOutlineDefaultOpen | NoteMaxOutlineDepth => true,
            NoteExternalOpen => draft.note_external_open.is_some(),
            ClipboardWidth | ClipboardHeight | ClipboardNavigationWidth | ClipboardSplitRatio => true,
            ClipboardTemplateFilter | ClipboardPipelineFilter | ClipboardManagementSort | ClipboardManagementSortAscending => true,
            Duration | DurationValue => draft.toasts,
            DebugLogging => true,
            DisableTimerUpdates | TimerRefresh => true,
            _ => false,
        }
    }

    pub(super) fn note_external_open_is_malformed(&self) -> bool {
        self.draft.as_ref().is_some_and(|draft| draft.note_external_open.is_none())
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.clipboard_focus.is_focused(window)
            || self.clipboard_button_focus.iter().any(|focus| focus.is_focused(window))
            || self.checkbox_focus.values().any(|focus| focus.is_focused(window))
            || self.note_view_mode_control.as_ref().is_some_and(|control| control.window == window.window_handle().window_id()
                && control.select.focus_handle(cx).contains_focused(window, cx))
            || self.outline_depth_control.as_ref().is_some_and(|control| control.window == window.window_handle().window_id()
                && control.input.focus_handle(cx).is_focused(window))
            || self.note_number_controls.values().any(|control| control.window == window.window_handle().window_id()
                && control.input.focus_handle(cx).is_focused(window))
            || self.note_external_open_control.as_ref().is_some_and(|control| control.window == window.window_handle().window_id()
                && control.select.focus_handle(cx).contains_focused(window, cx))
            || self.debug_logging_control.as_ref().is_some_and(|control| control.window == window.window_handle().window_id()
                && control.select.focus_handle(cx).contains_focused(window, cx))
            || (self.duration_slider.as_ref().is_some_and(|slider| slider.window == window.window_handle().window_id())
                && self.duration_slider_focus.is_focused(window))
            || self.duration.focus_handle(cx).is_focused(window)
            || self.timer_rate.focus_handle(cx).is_focused(window)
            || self.clipboard_management.iter().any(|input| input.focus_handle(cx).is_focused(window))
            || self.playback_enable_focus.iter().any(|focus| focus.is_focused(window))
            || self.playback_cancel_focus.is_focused(window)
            || self.playback_save_focus.is_focused(window)
            || self.playback_chord_controls.as_ref().is_some_and(|(_, inputs, _)| inputs.iter().any(|input| input.focus_handle(cx).is_focused(window)))
    }
    fn measure_note_row(&self, focus: FocusHandle, row: Div) -> Div {
        Self::measure_row(self.note_rows.clone(), focus, row)
    }

    fn measure_row(rows: MeasuredRows, focus: FocusHandle, row: Div) -> Div {
        row.on_children_prepainted(move |bounds, window, _| {
            let mut rows = rows.borrow_mut();
            rows.retain(|(_, previous, _)| previous != &focus);
            if let Some(bounds) = bounds.into_iter().reduce(|a, b| a.union(&b)) {
                rows.push((window.window_handle().window_id(), focus.clone(), bounds));
            }
        })
    }

    pub(super) fn focused_note_row(&self, window: &Window) -> Option<Bounds<Pixels>> {
        self.note_rows.borrow().iter().find_map(|(host, focus, bounds)| {
            (*host == window.window_handle().window_id() && focus.is_focused(window)).then_some(*bounds)
        })
    }

    pub(super) fn focused_playback_row(&self, window: &Window) -> Option<Bounds<Pixels>> {
        self.playback_rows.borrow().iter().find_map(|(host, focus, bounds)| {
            (*host == window.window_handle().window_id() && focus.is_focused(window)).then_some(*bounds)
        })
    }

    pub(super) fn focused_clipboard_row(&self, window: &Window) -> Option<Bounds<Pixels>> {
        self.clipboard_rows.borrow().iter().find_map(|(host, focus, bounds)| {
            (*host == window.window_handle().window_id() && focus.is_focused(window)).then_some(*bounds)
        })
    }

    pub(super) fn focused_action_row(&self, window: &Window) -> Option<Bounds<Pixels>> {
        let row = self.action_rows.borrow().iter().find_map(|(host, focus, bounds)| {
            (*host == window.window_handle().window_id() && focus.is_focused(window)).then_some(*bounds)
        })?;
        let mut offset = self.scroll.offset();
        let (next, projected) = reveal_action_row(self.scroll.bounds(), row, offset.y, self.scroll.max_offset().y);
        offset.y = next;
        self.scroll.set_offset(offset);
        Some(projected)
    }

    pub(super) fn focus_control(
        &mut self,
        target: settings_navigation::Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use settings_navigation::Target::*;
        if !self.can_focus(target) {
            return false;
        }
        let target = outline_settings_focus(target, self.draft.as_ref().is_some_and(|draft| draft.note_outline_enabled));
        let target = timer_settings_focus(target, self.draft.as_ref().is_some_and(|draft| draft.disable_timer_updates));
        let (duration_row, after_diagnostics) = action_optional_rows(
            self.draft.as_ref().is_some_and(|draft| draft.toasts) && self.duration_slider.is_some(),
            self.debug_logging_control.is_some(),
        );
        let (index, focus) = match target {
            PreserveCommand => (1, self.checkbox_focus.get(&Field::PreserveCommand).cloned()),
            ClearQuery => (
                1,
                self.checkbox_focus.get(&Field::ClearQueryAfterRun).cloned(),
            ),
            HideWindow => (1, self.checkbox_focus.get(&Field::HideAfterRun).cloned()),
            RequireConfirmDestructive => (3, self.checkbox_focus.get(&Field::RequireConfirmDestructive).cloned()),
            CalculationPadRememberSource => (4, self.checkbox_focus.get(&Field::CalculationPadRememberSource).cloned()),
            ClipboardHideAfterApply => (0, self.checkbox_focus.get(&Field::ClipboardModifyHideAfterApply).cloned()),
            ClipboardTemplateFilter => (0, Some(self.clipboard_management[0].focus_handle(cx))),
            ClipboardPipelineFilter => (0, Some(self.clipboard_management[1].focus_handle(cx))),
            ClipboardManagementSort => (0, Some(self.clipboard_management[2].focus_handle(cx))),
            ClipboardManagementSortAscending => (0, self.checkbox_focus.get(&Field::ClipboardModifyManagementSortAscending).cloned()),
            Toasts => (6, self.checkbox_focus.get(&Field::EnableToasts).cloned()),
            Inline => (
                7 + duration_row,
                self.checkbox_focus.get(&Field::ShowInlineErrors).cloned(),
            ),
            ErrorToasts => (7 + duration_row, self.checkbox_focus.get(&Field::ShowErrorToasts).cloned()),
            PasteSequences | PasteEscapeCancel => (0, self.checkbox_focus.get(&Field::PasteSequencesEscapeCancelEnabled).cloned()),
            PasteKeepVisible => (0, self.checkbox_focus.get(&Field::PasteSequencesKeepDialogVisible).cloned()),
            PasteNextEnabled | PasteNextHotkey | PasteCancelEnabled | PasteCancelHotkey => {
                let index = usize::from(matches!(target, PasteCancelEnabled | PasteCancelHotkey));
                let Some((host, inputs, _)) = &self.playback_chord_controls else { return false; };
                let enabled = self.draft.as_ref().is_some_and(|draft| draft.playback_chords()[index].is_some());
                let Some(input) = playback_focus_input(target, enabled, *host == window.window_handle().window_id()) else {
                    return false;
                };
                (0, Some(if input { inputs[index].focus_handle(cx) } else { self.playback_enable_focus[index].clone() }))
            }
            NoteSaveOnClose => (0, self.checkbox_focus.get(&Field::NoteSaveOnClose).cloned()),
            NoteShowDetails => (0, self.checkbox_focus.get(&Field::NoteShowDetails).cloned()),
            NoteMoreLimit | NotePanelWidth | NotePanelHeight => {
                let index = match target { NoteMoreLimit => 0, NotePanelWidth => 1, _ => 2 };
                (0, self.note_number_controls.get(&index)
                    .filter(|control| control.window == window.window_handle().window_id())
                    .map(|control| control.input.focus_handle(cx)))
            }
            ClipboardWidth | ClipboardHeight | ClipboardNavigationWidth | ClipboardSplitRatio => {
                let index = match target {
                    ClipboardWidth => 3,
                    ClipboardHeight => 4,
                    ClipboardNavigationWidth => 5,
                    _ => 6,
                };
                (0, self.note_number_controls.get(&index)
                    .filter(|control| control.window == window.window_handle().window_id())
                    .map(|control| control.input.focus_handle(cx)))
            }
            NoteConfirmDiscard => (0, self.checkbox_focus.get(&Field::NoteConfirmDiscard).cloned()),
            NoteAlwaysOverwrite => (0, self.checkbox_focus.get(&Field::NoteAlwaysOverwrite).cloned()),
            NoteImagesAsLinks => (0, self.checkbox_focus.get(&Field::NoteImagesAsLinks).cloned()),
            NoteRichMarkdown => (0, self.checkbox_focus.get(&Field::NoteRichMarkdownEnabled).cloned()),
            NoteSplitView => (0, self.checkbox_focus.get(&Field::NoteSplitViewEnabled).cloned()),
            NoteTaskLists => (0, self.checkbox_focus.get(&Field::NoteTaskListsEnabled).cloned()),
            NoteInteractiveCheckboxes => (0, self.checkbox_focus.get(&Field::NoteInteractiveCheckboxesEnabled).cloned()),
            NoteCollapsibleSections => (0, self.checkbox_focus.get(&Field::NoteCollapsibleSectionsEnabled).cloned()),
            NoteRememberCollapsedSections => (0, self.checkbox_focus.get(&Field::NoteCollapsedSectionsPersist).cloned()),
            NoteCallouts => (0, self.checkbox_focus.get(&Field::NoteCalloutsEnabled).cloned()),
            NoteBacklinks => (0, self.checkbox_focus.get(&Field::NoteBacklinksEnabled).cloned()),
            NoteAliases => (0, self.checkbox_focus.get(&Field::NoteAliasesEnabled).cloned()),
            NoteTemplates => (0, self.checkbox_focus.get(&Field::NoteTemplatesEnabled).cloned()),
            NoteOutlineSidebar => (0, self.checkbox_focus.get(&Field::NoteOutlineSidebarEnabled).cloned()),
            NoteOutlineDefaultOpen => (0, self.checkbox_focus.get(&Field::NoteOutlineSidebarDefaultOpen).cloned()),
            NoteMaxOutlineDepth => (0, self.outline_depth_control.as_ref()
                .filter(|control| control.window == window.window_handle().window_id())
                .map(|control| control.input.focus_handle(cx))),
            NoteDefaultViewMode => (0, self.note_view_mode_control.as_ref()
                .filter(|control| control.window == window.window_handle().window_id())
                .map(|control| control.select.focus_handle(cx))),
            NoteExternalOpen => (0, self.note_external_open_control.as_ref()
                .filter(|control| control.window == window.window_handle().window_id())
                .map(|control| control.select.focus_handle(cx))),
            TimerRefresh => (10 + after_diagnostics, Some(self.timer_rate.focus_handle(cx))),
            DisableTimerUpdates => (9 + after_diagnostics, self.checkbox_focus.get(&Field::DisableTimerUpdates).cloned()),
            Duration => (7, self.duration_slider.as_ref()
                .filter(|slider| slider.window == window.window_handle().window_id())
                .map(|_| self.duration_slider_focus.clone())),
            DurationValue => (7, Some(self.duration.focus_handle(cx))),
            DebugLogging => (9 + duration_row, self.debug_logging_control.as_ref()
                .filter(|control| control.window == window.window_handle().window_id())
                .map(|control| control.select.focus_handle(cx))),
            _ => return false,
        };
        let Some(focus) = focus else {
            return false;
        };
        if target.main_section() == Some(settings_editor::MainSection::ActionsFeedback)
            && !self.action_rows.borrow().iter().any(|(host, handle, _)| {
                *host == window.window_handle().window_id() && *handle == focus
            })
        {
            self.scroll.scroll_to_top_of_item(index);
        }
        focus.focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn busy(&self) -> bool {
        self.reading || self.pending.is_some() || self.playback_edit_pending
    }
    pub(super) fn attempt_is_current(&self, attempt: u64) -> bool {
        self.attempt == attempt
    }
    fn auxiliary_attempt_is_current(&self, attempt: u64) -> bool {
        self.aux_attempt == attempt
    }
    pub(super) fn restart_draft(&self, cx: &App) -> RestartDraft {
        let mut duration_text = self.duration.read(cx).value().to_string();
        let mut timer_text = self.timer_rate.read(cx).value().to_string();
        if let Some((receipt, text, timer)) = &self.pending_duration_sync
            && receipt.section_attempt_current(&self.mount, self.attempt)
        {
            duration_text.clone_from(text);
            if let Some(timer) = timer { timer_text.clone_from(timer); }
        }
        RestartDraft {
            baseline: self.baseline.clone(),
            draft: self.draft.clone(),
            duration_text,
            timer_text,
            busy: self.busy(),
        }
    }
    fn sync_pending_control(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((receipt, text, timer)) = self.pending_duration_sync.take() else {
            return;
        };
        if !receipt.section_attempt_current(&self.mount, self.attempt) {
            return;
        }
        let current = self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            root.settings_shell_session_current(receipt.shell_receipt())
                && root
                    .settings_editor
                    .shell_receipt()
                    .is_some_and(|shell| {
                        root.settings_shell_host_current(
                            &shell,
                            window.window_handle().window_id(),
                            cx,
                        )
                    })
        });
        if !current {
            self.pending_duration_sync = Some((receipt, text, timer));
            return;
        }
        self.duration
            .update(cx, |input, cx| input.set_value(text, window, cx));
        if let Some(timer) = timer {
            self.timer_rate.update(cx, |input, cx| input.set_value(timer, window, cx));
        }
        if let Some(draft) = &self.draft {
            for (input, text) in self.clipboard_management.iter().zip(&draft.clipboard_management) {
                if input.read(cx).value().as_str() != text.as_str() {
                    input.update(cx, |input, cx| input.set_value(text.clone(), window, cx));
                }
            }
        }
    }
    pub(super) fn retire(&mut self) {
        self.clipboard_reset = None;
        self.owner.retire();
    }
    pub(super) fn adopt_pad_preference(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.reading {
            self.pad_preference_during_read = Some(enabled);
        } else if let (Some(baseline), Some(draft)) = (&mut self.baseline, &mut self.draft) {
            reconcile_pad_preference(baseline, draft, enabled);
        }
        cx.notify();
    }
    fn clear_wait(&self, cx: &mut Context<Self>) {
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
            if root.settings_editor.status.as_deref() == Some(WAIT) {
                root.settings_editor.status = None;
            }
            cx.notify();
        });
    }
    pub(super) fn read(
        &mut self,
        path: String,
        workers: SettingsSaveWorkerRegistry,
        permit: EffectPermit,
        visibility_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = self.host.operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            visibility_revision,
            window.window_handle().window_id(),
        ) else {
            return;
        };
        self.attempt = attempt;
        self.reading = true;
        self.pad_preference_during_read = None;
        self.status_section = SaveSection::Actions;
        self.status = None;
        let receiver = match workers.begin_actions_preferences_read(path) {
            Ok(receiver) => receiver,
            Err(error) => {
                self.reading = false;
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        break Err("Settings reader ended without a receipt.".into());
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let _ = entity.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt) || !view.reading {
                    return;
                }
                let valid = view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    root.settings_operation_session_current(
                        &receipt,
                        cx.entity_id(),
                        &view.mount,
                        view.attempt,
                    )
                        && root
                            .settings_actions
                            .as_ref()
                            .is_some_and(|current| current.entity_id() == cx.entity_id())
                });
                if !valid {
                    return;
                }
                view.reading = false;
                match result {
                    Ok((settings, chords, external_open)) => {
                        let mut values = Values::from_settings(&settings);
                        if let Some(enabled) = view.pad_preference_during_read.take() {
                            values.remember_pad_source = enabled;
                        }
                        values.note_external_open = external_open;
                        view.pending_duration_sync = Some((
                            receipt.clone(),
                            values.duration.to_string(),
                            Some(values.timer_refresh.to_string()),
                        ));
                        view.baseline = Some(values.clone());
                        view.draft = Some(values);
                        view.playback_chord_controls = None;
                        view.outline_depth_control = None;
                        view.note_number_controls.clear();
                        view.note_external_open_control = None;
                        view.playback_chord_baseline = Some(chords);
                        view.status = None;
                    }
                    Err(error) => {
                        view.status = Some(format!(
                            "Could not read Actions and Feedback settings: {error}"
                        ))
                    }
                }
                view.clear_wait(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn open_clipboard_configuration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_reset.is_some() { return; }
        if self.busy() || !self.mount.is_current() || !window.is_window_active() || window.has_active_dialog(cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        if !state.settings_section_present(MainSection::ClipboardModify)
            || !state.settings_editor.section_expanded(MainSection::ClipboardModify) || state.settings_editor.attached_collapsed()
            || !state.settings_editor.open || state.restart_admission.is_fenced() || state.clipboard_modify_startup.pending
            || state.clipboard_modify_startup.refresh_pending
            || !state.settings_actions.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
            || !state.settings_interaction_current(window, cx)
            || !state.settings_editor.shell_receipt().is_some_and(|shell| state.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)) { return; }
        let Some(shell) = state.settings_editor.shell_receipt() else { return; };
        let native = shell.native;
        let popout = shell.presentation == super::settings_editor::SettingsPresentation::Popout;
        let Some(path) = state.clipboard_modify_startup.runtime.as_ref().map(|runtime| runtime.store.path.clone()) else { return; };
        let Some(permit) = state.restart_admission.admit() else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let attempt = self.aux_attempt.wrapping_add(1).max(1);
        let entity_id = cx.entity_id();
        let Some(operation) = state.capture_settings_operation(
            entity_id,
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ) else { return; };
        self.aux_attempt = attempt;
        let host_owner = self.host.clone();
        let visibility = state.root_visibility.clone(); let admission = state.restart_admission.clone();
        let host_revision = operation.visibility_revision();
        let mount = self.mount.clone(); let worker_mount = mount.clone();
        let lease = Arc::new(AtomicBool::new(true)); let revoked = lease.clone();
        let guard = cx.on_blur(&focus, window, move |_, _, _| { revoked.store(false, Ordering::Release); });
        if !root.update(cx, |root, cx| {
            if root.clipboard_modify_startup.refresh_pending || !root.external_launch.begin_auxiliary_effect(lease.clone(), false) { return false; }
            root.clipboard_modify_startup.refresh_pending = true; cx.notify(); true
        }) { return; }
        self.clipboard_status = None;
        let worker_lease = lease.clone();
        let worker_operation = operation.clone();
        let task = cx.background_executor().spawn(async move {
            clipboard_modify_startup::open_configuration_with(&path, &|| worker_mount.is_current()
                && worker_operation.session_current(entity_id, &worker_mount, attempt)
                && host_owner.matches(worker_operation.shell_receipt())
                && worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&visibility, host_revision, Some(native), popout),
                |path, current| multi_launcher::actions::exec::launch_association_if_current(path, current))
        });
        let host = window.window_handle(); let weak_root = root.downgrade();
        cx.spawn(async move |weak, cx| {
            let result = task.await; let _permit = permit; let _guard = guard;
            let _ = weak_root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease); root.clipboard_modify_startup.refresh_pending = false;
                if root.restart_status.as_deref() == Some(clipboard_modify_view::BLOCK_WAIT) { root.restart_status = None; }
                if root.launcher_search_error.as_deref() == Some(clipboard_modify_view::BLOCK_WAIT) || root.launcher_search_error.as_deref() == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT) { root.launcher_search_error = None; }
                cx.notify();
            });
            let _ = host.update(cx, |_, window, cx| {
                let active = lease.load(Ordering::Acquire) && focus.is_focused(window) && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && weak.upgrade().is_some_and(|view| view.read(cx).root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        root.settings_operation_visible_current(&operation, entity_id, &mount, attempt, window.window_handle().window_id(), cx)
                            && root.settings_actions.as_ref().is_some_and(|current| current.entity_id() == entity_id)
                    }));
                if active {
                    let _ = weak.update(cx, |view, cx| {
                        if operation.session_current(entity_id, &mount, attempt)
                            && view.auxiliary_attempt_is_current(attempt)
                        {
                            view.clipboard_status = Some(if result.is_ok() { "Opened configuration." } else { "Configuration could not be opened." }.into()); cx.notify();
                        }
                    });
                }
            });
        }).detach();
        cx.notify();
    }
    fn open_clipboard_utility(
        &mut self,
        issued: &settings_editor::SettingsOperationReceipt,
        disclosure: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clipboard_reset.is_some() || !self.control_current(&self.mount, window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let id = window.window_handle().window_id();
        if disclosure != state.settings_editor.disclosure_revision()
            || !state.settings_section_present(MainSection::ClipboardModify)
            || !state.settings_editor.section_expanded(MainSection::ClipboardModify)
            || state.settings_editor.attached_collapsed()
            || !state.settings_operation_visible_current(issued, cx.entity_id(), &self.mount, self.aux_attempt, id, cx)
            || state.clipboard_modify_startup.refresh_pending
            || state.external_launch.clipboard_effect_pending()
        { return; }
        let Some(host) = state.root_window else { return; };
        let attempt = self.aux_attempt.wrapping_add(1).max(1);
        let Some(operation) = state.capture_settings_operation(cx.entity_id(), self.mount.clone(), attempt, id, cx) else { return; };
        self.aux_attempt = attempt;
        let origin = ClipboardOpenOrigin {
            operation, disclosure, attempt, section: cx.entity_id(), mount: self.mount.clone(), host: self.host.clone(),
        };
        // Release the section update before checking the live receipt. Native
        // Settings supplies activation authority, never the editor's root host.
        window.defer(cx, move |window, cx| {
            if !window.is_window_active() || window.has_active_dialog(cx)
                || !root.read(cx).settings_interaction_current(window, cx)
                || !origin.current(root.read(cx), cx)
            { return; }
            let open = |window: &mut Window, cx: &mut App| {
                if window.window_handle().window_id() == host.window_id() && !window.has_active_dialog(cx) {
                    root.update(cx, |root, cx| root.open_clipboard_modify_from_settings(origin, window, cx));
                }
            };
            if id == host.window_id() {
                open(window, cx);
            } else {
                let _ = host.update(cx, |_, window, cx| open(window, cx));
            }
        });
        cx.notify();
    }

    fn stage_clipboard_reset(
        &mut self,
        issued: &settings_editor::SettingsOperationReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.clipboard_reset.is_some() || !self.control_current(&self.mount, window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let window_id = window.window_handle().window_id();
        if !state.settings_operation_visible_current(issued, cx.entity_id(), &self.mount, self.aux_attempt, window_id, cx)
            || !state.settings_section_present(MainSection::ClipboardModify)
            || !state.settings_editor.section_expanded(MainSection::ClipboardModify)
            || state.settings_editor.attached_collapsed()
            || state.clipboard_modify_startup.pending || state.clipboard_modify_startup.refresh_pending
            || state.external_launch.clipboard_effect_pending()
            || state.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).configuration_reload_blocked())
        { return; }
        let Some(runtime) = state.clipboard_modify_startup.runtime.as_ref() else { return; };
        let attempt = self.aux_attempt.wrapping_add(1).max(1);
        let Some(operation) = state.capture_settings_operation(
            cx.entity_id(), self.mount.clone(), attempt, window_id, cx,
        ) else { return; };
        self.aux_attempt = attempt;
        self.clipboard_reset = Some(Arc::new(ClipboardResetReview {
            operation, attempt, disclosure: state.settings_editor.disclosure_revision(),
            path: runtime.store.path.clone(), catalog: runtime.catalog_snapshot(),
        }));
        self.clipboard_status = None;
        cx.notify();
    }

    fn decide_clipboard_reset(
        &mut self,
        issued: &Arc<ClipboardResetReview>,
        decision: ResetDecision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.control_current(&self.mount, window, cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        if !state.settings_operation_visible_current(&issued.operation, cx.entity_id(), &self.mount,
            self.aux_attempt, window.window_handle().window_id(), cx)
            || issued.attempt != self.aux_attempt
            || !state.settings_section_present(MainSection::ClipboardModify)
            || !state.settings_editor.section_expanded(MainSection::ClipboardModify)
            || state.settings_editor.attached_collapsed()
            || state.settings_editor.disclosure_revision() != issued.disclosure
        { return; }
        let confirmed = ClipboardResetReview::take(&mut self.clipboard_reset, issued, decision);
        cx.notify();
        if let Some(review) = confirmed {
            // The inline confirmation is unmounted on selection. Anchor the
            // worker lease to the retained section instead of a disappearing button.
            self.clipboard_focus.focus(window, cx);
            self.clipboard_status = Some("Reset not started. Finish other Clipboard Modify operations and try again.".into());
            self.update_clipboard_configuration(Some(review), window, cx);
        }
    }

    fn update_clipboard_configuration(&mut self, reset: Option<Arc<ClipboardResetReview>>, window: &mut Window, cx: &mut Context<Self>) {
        if self.clipboard_reset.is_some() { return; }
        if self.busy() || !self.mount.is_current() || !window.is_window_active() || window.has_active_dialog(cx) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        if !state.settings_section_present(MainSection::ClipboardModify)
            || !state.settings_editor.section_expanded(MainSection::ClipboardModify) || state.settings_editor.attached_collapsed()
            || !state.settings_editor.open || state.restart_admission.is_fenced() || state.clipboard_modify_startup.pending
            || state.clipboard_modify_startup.refresh_pending || state.external_launch.clipboard_effect_pending()
            || state.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).configuration_reload_blocked())
            || !state.settings_actions.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
            || !state.settings_interaction_current(window, cx)
            || !state.settings_editor.shell_receipt().is_some_and(|shell| state.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)) { return; }
        let Some(shell) = state.settings_editor.shell_receipt() else { return; };
        let native = shell.native;
        let popout = shell.presentation == super::settings_editor::SettingsPresentation::Popout;
        let Some(runtime) = state.clipboard_modify_startup.runtime.clone() else { return; };
        let Some(permit) = state.restart_admission.admit() else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let attempt = self.aux_attempt.wrapping_add(1).max(1);
        let entity_id = cx.entity_id();
        let Some(operation) = state.capture_settings_operation(
            entity_id,
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ) else { return; };
        self.aux_attempt = attempt;
        let host_owner = self.host.clone();
        let visibility = state.root_visibility.clone(); let admission = state.restart_admission.clone();
        let revision = operation.visibility_revision();
        let mount = self.mount.clone(); let worker_mount = mount.clone();
        let lease = Arc::new(AtomicBool::new(true)); let revoked = lease.clone();
        let guard = cx.on_blur(&focus, window, move |_, _, _| { revoked.store(false, Ordering::Release); });
        if !root.update(cx, |root, cx| {
            if root.clipboard_modify_startup.refresh_pending || !root.external_launch.begin_auxiliary_effect(lease.clone(), true) { return false; }
            root.clipboard_modify_startup.refresh_pending = true;
            cx.notify(); true
        }) { return; }
        self.clipboard_status = None;
        let worker_lease = lease.clone();
        let worker_operation = operation.clone();
        let resetting = reset.is_some();
        let task = cx.background_executor().spawn(async move {
            run_clipboard_configuration(&runtime.store, reset.as_deref(), &|| worker_mount.is_current()
                && worker_operation.session_current(entity_id, &worker_mount, attempt)
                && host_owner.matches(worker_operation.shell_receipt())
                && worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced() && current_foreground_identity() == Some(native.identity)
                && native_window_is_valid(native)
                && json_utility::native_host_current(&visibility, revision, Some(native), popout))
        });
        let host = window.window_handle(); let weak_root = root.downgrade();
        cx.spawn(async move |weak, cx| {
            let result = task.await; let _permit = permit; let _guard = guard;
            let mut status = match &result {
                Ok(CheckedCatalogRead::Loaded(_)) if resetting => "Clipboard Modify reset to factory defaults.".to_owned(),
                Ok(CheckedCatalogRead::Changed) if resetting => "Configuration changed. Review it before confirming another reset.".to_owned(),
                Ok(CheckedCatalogRead::Superseded) if resetting => "Reset cancelled.".to_owned(),
                Ok(CheckedCatalogRead::Loaded(_)) => "Configuration reloaded.".to_owned(),
                Ok(CheckedCatalogRead::Changed) => "Configuration changed during reload; try again.".to_owned(),
                Ok(CheckedCatalogRead::Superseded) => "Reload cancelled.".to_owned(),
                Err(error) => error.clone(),
            };
            let presentation_current = host.update(cx, |_, window, cx| {
                let active = lease.load(Ordering::Acquire) && window.is_window_active() && !window.has_active_dialog(cx)
                    && current_foreground_identity() == Some(native.identity);
                weak.upgrade().is_some_and(|view| {
                    let view = view.read(cx);
                    mount.is_current() && mount.matches(&view.mount) && focus.is_focused(window)
                        && active
                        && view.root.upgrade().is_some_and(|root| {
                            let root = root.read(cx);
                            root.settings_operation_visible_current(&operation, entity_id, &mount, attempt, window.window_handle().window_id(), cx)
                                && root.settings_actions.as_ref().is_some_and(|current| current.entity_id() == entity_id)
                        })
                })
            }).unwrap_or(false);
            let mut target = None;
            let _ = weak_root.update(cx, |root, cx| {
                // A successful checked reload or reset publishes a catalog independently of
                // whether Settings stayed open. Its exact runtime/catalog receipt is
                // the authority for the live adoption and Search refresh.
                if let Ok(CheckedCatalogRead::Loaded(catalog)) = &result {
                    if root.clipboard_modify_startup.runtime.as_ref().is_some_and(|runtime| clipboard_modify_startup::catalog_is_current(runtime, catalog)) {
                        root.clipboard_modify_startup.diagnostic = None;
                        let query = root.query.read(cx).value().to_string();
                        if clipboard_modify_startup::is_clipboard_modify_search(&query) { root.refresh_launcher_results_with_viewport(query, false, cx); }
                        target = root.clipboard_modify_view.clone();
                    } else {
                        status = "The configuration changed again. Reload to review the current version.".into();
                    }
                }
                cx.notify();
            });
            if let (Some(view), Ok(CheckedCatalogRead::Loaded(catalog))) = (target, result) {
                let _ = view.update(cx, |view, cx| view.adopt_configuration_reload(catalog, cx));
            }
            let _ = weak_root.update(cx, |root, cx| {
                root.external_launch.finish_auxiliary_effect(&lease);
                root.clipboard_modify_startup.refresh_pending = false;
                if root.restart_status.as_deref() == Some(clipboard_modify_view::BLOCK_WAIT) { root.restart_status = None; }
                if root.launcher_search_error.as_deref() == Some(clipboard_modify_view::BLOCK_WAIT) || root.launcher_search_error.as_deref() == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT) { root.launcher_search_error = None; }
                cx.notify();
            });
            if presentation_current { let _ = host.update(cx, |_, _, cx| { let _ = weak.update(cx, |view, cx| {
                if operation.session_current(entity_id, &mount, attempt)
                    && view.auxiliary_attempt_is_current(attempt)
                { view.clipboard_status = Some(status); cx.notify(); }
            }); }); }
        }).detach();
        cx.notify();
    }
    fn read_outline_depth(&self, desired: &mut Values, window: &Window, cx: &App) {
        if let Some(control) = self.outline_depth_control.as_ref()
            .filter(|control| control.window == window.window_handle().window_id())
        {
            desired.note_outline_depth = control.input.read(cx).value().to_string();
        }
    }

    fn set_pending_inputs(&self, pending: bool, cx: &mut App) {
        for input in [&self.duration, &self.timer_rate].into_iter()
            .chain(&self.clipboard_management)
            .chain(self.note_number_controls.values().map(|control| &control.input))
            .chain(self.outline_depth_control.iter().map(|control| &control.input))
        {
            input.update(cx, |input, cx| input.set_readonly(pending, cx));
        }
        if let Some((_, inputs, _)) = &self.playback_chord_controls {
            for (index, input) in inputs.iter().enumerate() {
                let enabled = self.draft.as_ref().is_some_and(|draft| draft.playback_chords()[index].is_some());
                input.update(cx, |input, cx| input.set_readonly(pending || !enabled, cx));
            }
        }
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<FooterActions>, String> {
        if self.busy() || !self.mount.is_current() {
            return Err(WAIT.into());
        }
        self.sync_pending_control(window, cx);
        let (Some(baseline), Some(mut desired)) = (&self.baseline, self.draft.clone()) else {
            return Err("Reopen Settings to read Actions and Feedback before saving.".into());
        };
        self.read_outline_depth(&mut desired, window, cx);
        let changes = desired.footer_changes(
            baseline, self.duration.read(cx).value().as_ref(), self.timer_rate.read(cx).value().as_ref(),
        )?;
        let playback = footer_playback(baseline, &desired, self.playback_chord_baseline.as_ref())?;
        let expected = playback.as_ref().map(|(_, expected)| expected.clone());
        let reset_inputs = self.draft.as_ref().is_some_and(|draft| draft.playback_chords() != desired.playback_chords());
        if changes.is_empty() && playback.is_none() {
            // Canonicalize equivalent input spellings, including disabled timer and toast fields.
            if self.restart_draft(cx).dirty() {
                self.duration.update(cx, |input, cx| input.set_value(baseline.duration.to_string(), window, cx));
                self.timer_rate.update(cx, |input, cx| input.set_value(baseline.timer_refresh.to_string(), window, cx));
                self.draft = Some(baseline.clone());
                if reset_inputs { self.playback_chord_controls = None; }
                self.note_number_controls.clear();
                self.outline_depth_control = None;
                cx.notify();
            }
            return Ok(None);
        }
        let root = self.root.upgrade().ok_or(WAIT)?;
        if root.read(cx).settings_actions.as_ref().is_none_or(|owner| owner.entity_id() != cx.entity_id()) {
            return Err(WAIT.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = root.read(cx).capture_settings_operation(
            cx.entity_id(), self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ).ok_or(WAIT)?;
        let owner = cx.entity();
        let freeze_owner = owner.clone();
        let check_owner = owner.clone();
        let check_root = root.clone();
        let check_receipt = receipt.clone();
        let frozen = changes.clone();
        let participant = settings_footer::Participant {
            readback: None,
            changes: changes.clone(),
            freeze: Box::new(move |token, cx| {
                freeze_owner.update(cx, |view, cx| {
                    view.attempt = attempt;
                    view.pending = Some((token.clone(), frozen));
                    view.status = None;
                    view.status_section = SaveSection::Actions;
                    view.set_pending_inputs(true, cx);
                    cx.notify();
                });
            }),
            current: Box::new(move |token, cx| {
                let root = check_root.read(cx);
                let view = check_owner.read(cx);
                root.settings_actions.as_ref().is_some_and(|owner| owner.entity_id() == check_owner.entity_id())
                    && root.settings_operation_session_current(
                        &check_receipt, check_owner.entity_id(), &view.mount, view.attempt,
                    )
                    && view.pending.as_ref().is_some_and(|(pending, _)| pending.id() == token)
            }),
            settle: Box::new(move |result, cx, _| {
                let accepted = owner.update(cx, |view, cx| {
                    if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt) || view.pending.is_none() {
                        return None;
                    }
                    view.pending = None;
                    view.set_pending_inputs(false, cx);
                    cx.notify();
                    match result {
                        Ok(ack) if ack_matches(&changes, &ack) => {
                            let current = view.baseline.as_ref()?;
                            let saved = footer_saved_values(current, desired, &changes);
                            if expected.is_some() || reset_inputs {
                                view.playback_chord_controls = None;
                            }
                            if let Some(exact) = expected {
                                view.playback_chord_baseline = Some(Ok(exact));
                            }
                            view.pending_duration_sync = Some((receipt, saved.duration.to_string(),
                                Some(saved.timer_refresh.to_string())));
                            view.baseline = Some(saved.clone());
                            view.draft = Some(saved);
                            Some(ack)
                        }
                        Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_)) => {
                            view.playback_chord_baseline = None;
                            view.playback_chord_controls = None;
                            view.baseline = None;
                            view.draft = None;
                            view.status = Some("Could not verify Settings. Reopen Settings and restart to reconcile live behavior.".into());
                            None
                        }
                        Err(error) => {
                            view.status = Some(format!("Could not save Settings: {error}"));
                            None
                        }
                    }
                });
                if let Some(ack) = accepted {
                    root.update(cx, |root, cx| apply_live_preferences(root, &changes, &ack, cx));
                }
            }),
            // Pad reservations belong to the transaction and settle independently of this view.
            abort: Box::new(|_| {}),
        };
        Ok(Some((participant, playback)))
    }

    fn save(&mut self, section: SaveSection, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.mount.is_current() {
            return;
        }
        if let Some(root) = self.root.upgrade() {
            root.read(cx).settings_footer.retire_feedback();
        }
        if section == SaveSection::Actions && !self.root.upgrade().is_some_and(|root| {
            root.read(cx).settings_editor.section_expanded(settings_editor::MainSection::ActionsFeedback)
        }) {
            return;
        }
        // Playback can save before the Actions section renders its loaded duration.
        self.sync_pending_control(window, cx);
        let (Some(baseline), Some(mut desired)) = (self.baseline.clone(), self.draft.clone())
        else {
            return;
        };
        self.status_section = section;
        let paste_only = section == SaveSection::Playback;
        if paste_only {
            let chords = normalize_playback_chords(desired.playback_chords());
            if chords != desired.playback_chords() {
                desired.set_playback_chords(chords.clone());
                if let Some(draft) = &mut self.draft { draft.set_playback_chords(chords); }
                self.playback_chord_controls = None;
            }
        }
        if section == SaveSection::Actions {
            desired.exclude_clipboard_draft(&baseline);
        }
        if section == SaveSection::Actions
            && let Err(error) = desired.validate_actions(
                &baseline, self.duration.read(cx).value().as_ref(), self.timer_rate.read(cx).value().as_ref(),
            )
        {
            self.status = Some(error.into());
            cx.notify();
            return;
        }
        if section == SaveSection::Notes {
            self.read_outline_depth(&mut desired, window, cx);
            if let Err(error) = desired.validate_notes(&baseline) {
                self.status = Some(error.into());
                cx.notify();
                return;
            }
        }
        let changes: Vec<_> = baseline.changes(&desired).into_iter()
            .filter(|change| match section {
                SaveSection::Actions => !is_playback_field(change.field) && !is_note_field(change.field),
                SaveSection::Playback => is_playback_field(change.field),
                SaveSection::Notes => is_note_field(change.field),
            })
            .collect();
        let chord_change = paste_only && baseline.playback_chords() != desired.playback_chords();
        if changes.is_empty() && !chord_change {
            if section == SaveSection::Actions {
                self.duration.update(cx, |input, cx| {
                    input.set_value(baseline.duration.to_string(), window, cx)
                });
                self.timer_rate.update(cx, |input, cx| input.set_value(baseline.timer_refresh.to_string(), window, cx));
            }
            self.status = Some(match section {
                SaveSection::Actions => "No Actions and Feedback changes to save.",
                SaveSection::Playback => "No Playback changes to save.",
                SaveSection::Notes => "No Notes changes to save.",
            }.into());
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let has_active_dialog = window.has_active_dialog(cx);
        let state = root.read(cx);
        if !state.settings_editor.open
            || state.restart_admission.is_fenced()
            || !window.is_window_active()
            || has_active_dialog
            || !state
                .settings_actions
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            || !state.settings_interaction_current(window, cx)
            || !state.settings_editor.shell_receipt().is_some_and(|shell| {
                state.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
            })
        {
            return;
        }
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(
            cx.entity_id(),
            self.mount.clone(),
            attempt,
            window.window_handle().window_id(),
            cx,
        ) else {
            return;
        };
        self.attempt = attempt;
        if chord_change {
            #[cfg(windows)]
            if let Some(Ok(exact)) = self.playback_chord_baseline.clone()
            {
                use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::RunEditFence;

                match root.update(cx, |root, cx| root.reserve_paste_settings_edit(cx)) {
                    Ok(edit) => {
                        self.save_playback_chord_changes(&root, receipt, permit, edit, exact, desired, changes, cx);
                        return;
                    }
                    Err(RunEditFence::Cancelled) => {
                        self.status = Some("Playback was cancelled before the shortcuts could be changed.".into());
                        cx.notify();
                        return;
                    }
                    Err(_) => {}
                }
            }
            if changes.is_empty() {
                let reason = self.playback_chord_baseline.as_ref().and_then(|value| value.as_ref().err()).map(String::as_str);
                self.status = Some(reason.map_or_else(|| "Finish playback or its preparation before changing Next or Cancel. If reconciliation is pending, restart first.".into(),
                    |error| format!("Could not validate the saved playback shortcuts: {error}")));
                cx.notify();
                return;
            }
        }
        let state = root.read(cx);
        let workers = state.settings_save_workers.clone();
        let path = state.settings_path.clone();
        let pad = if let Some(desired) = pad_preference_change(&changes) {
            match calculation_pad::recovery::SettingsPreference::reserve(&root, desired, cx) {
                Ok(reservation) => Some(reservation),
                Err(error) => {
                    self.status = Some(error.into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let (receiver, token) = match workers.begin_scoped_preferences_save(path, changes.clone()) {
            Ok(pending) => pending,
            Err(error) => {
                if let Some(pad) = pad { pad.cancel(cx); }
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.pending = Some((token.clone(), changes.clone()));
        self.status = None;
        self.set_pending_inputs(true, cx);
        let mount = self.mount.clone();
        let section_id = cx.entity_id();
        let root_owner = self.root.clone();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = loop {
                match receiver.try_recv() {
                    Ok(result) => break result,
                    Err(TryRecvError::Disconnected) => {
                        let error = "Settings writer ended without an acknowledgement.".to_owned();
                        break Err(if pad.is_some() {
                            ScopedSettingsError::CommittedUnverified(error)
                        } else {
                            ScopedSettingsError::Store(error)
                        });
                    }
                    Err(TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(20))
                            .await
                    }
                }
            };
            workers.acknowledge_boolean_preference_save(token.id());
            // The Settings host may have retired after the checked write. Its
            // presentation receipt only gates UI feedback, never committed I/O.
            let mut recovery_error = None;
            if let Some(pad) = pad {
                if result.as_ref().is_ok_and(|ack| ack_matches(&changes, ack)) {
                    if let Err(error) = pad.committed(cx).await {
                        tracing::warn!(%error, "Could not settle Calculation Pad recovery");
                        recovery_error = Some(error);
                    }
                } else if matches!(&result, Ok(_) | Err(ScopedSettingsError::CommittedUnverified(_))) {
                    pad.unverified(cx).await;
                } else {
                    cx.update(|app| pad.cancel(app));
                }
            }
            let Some(entity) = weak.upgrade() else {
                return;
            };
            let mut acknowledged = None;
            let _ = entity.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &view.mount, view.attempt)
                    || !mount.matches(&view.mount)
                    || view
                        .pending
                        .as_ref()
                        .is_none_or(|(pending, _)| pending.id() != token.id())
                {
                    return;
                }
                view.pending = None;
                view.set_pending_inputs(false, cx);
                match &result {
                    Ok(ack) if ack_matches(&changes, &ack) => {
                        if paste_only {
                            if let Some(baseline) = &mut view.baseline {
                                baseline.paste_keep_visible = desired.paste_keep_visible;
                                baseline.paste_escape = desired.paste_escape;
                            }
                            view.status = Some(match (escape_ack_requires_restart(&changes, ack), chord_change) {
                                (true, true) => "Escape already matched on disk. Restart to apply it to playback. Shortcut changes remain unsaved.",
                                (true, false) => "Escape already matched on disk. Restart to apply it to playback.",
                                (false, true) => "Playback preferences saved. Shortcut changes remain unsaved. Finish playback or resolve the shortcut settings before trying again.",
                                (false, false) => "Playback Settings saved.",
                            }.into());
                        } else if section == SaveSection::Notes {
                            if let Some(baseline) = &mut view.baseline {
                                baseline.copy_notes_from(&desired);
                            }
                            if let Some(draft) = &mut view.draft { draft.copy_notes_from(&desired); }
                            view.status = Some("Notes Settings saved.".into());
                        } else {
                            // Config Menu may have settled an independent Pad
                            // write while another Actions preference was saving.
                            if pad_preference_change(&changes).is_none()
                                && let Some(current) = &view.baseline
                            {
                                desired.remember_pad_source = current.remember_pad_source;
                            }
                            desired.paste_keep_visible = baseline.paste_keep_visible;
                            desired.paste_escape = baseline.paste_escape;
                            desired.copy_notes_from(&baseline);
                            desired.set_playback_chords(baseline.playback_chords());
                            view.baseline = Some(desired.clone());
                            if let Some(draft) = &mut view.draft {
                                draft.duration = desired.duration;
                                draft.timer_refresh = desired.timer_refresh;
                            }
                            view.pending_duration_sync = Some((receipt.clone(), desired.duration.to_string(),
                                Some(desired.timer_refresh.to_string())));
                            let mut status = recovery_error.unwrap_or_else(|| "Actions and Feedback settings saved.".into());
                            if changes.iter().any(|change| change.field == Field::DebugLogging) {
                                status.push_str(" Restart to apply debug logging.");
                            }
                            view.status = Some(status);
                        }
                        acknowledged = Some(ack.clone());
                    }
                    Ok(_) => {
                        view.status = Some(
                            "Settings acknowledgement did not match the requested values.".into(),
                        )
                    }
                    Err(ScopedSettingsError::CommittedUnverified(error)) => {
                        view.baseline = None;
                        view.draft = None;
                        view.status = Some(format!("Settings were written but could not be verified: {error}. Close and reopen Settings to read the file; relaunch to reconcile live behavior."));
                    }
                    Err(error) => {
                        let section = match section {
                            SaveSection::Actions => "Actions and Feedback",
                            SaveSection::Playback => "Playback Settings",
                            SaveSection::Notes => "Notes Settings",
                        };
                        view.status = Some(format!("Could not save {section}: {error}"))
                    }
                }
                view.clear_wait(cx);
                cx.notify();
            });
            if let Some(ack) = acknowledged {
                let _ = root_owner.update(cx, |root, cx| {
                    if root.settings_operation_session_current(
                        &receipt,
                        section_id,
                        &mount,
                        attempt,
                    ) && root.settings_actions.as_ref().is_some_and(|current| {
                        current.entity_id() == section_id
                            && current.read(cx).attempt_is_current(attempt)
                    })
                    {
                        apply_live_preferences(root, &changes, &ack, cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }

    #[cfg(windows)]
    fn save_playback_chord_changes(
        &mut self, root: &Entity<RootWindow>, receipt: settings_editor::SettingsOperationReceipt,
        permit: EffectPermit, edit: paste_sequences::runtime::SettingsPlaybackEdit, baseline: PlaybackChordSnapshot,
        desired: Values, changes: Vec<Change>, cx: &mut Context<Self>,
    ) {
        let state = root.read(cx);
        let owner = state.invocation.clone();
        let profile = state.app_data_root.clone();
        let path = state.settings_path.clone();
        let admission = state.restart_admission.clone();
        let mount = self.mount.clone();
        let attempt = self.attempt;
        let section_id = cx.entity_id();
        let workers = state.settings_save_workers.clone();
        let root_owner = self.root.clone();
        let preference_path = path.clone();
        let desired_chords = desired.playback_chords();
        self.playback_edit_pending = true;
        self.status = None;
        cx.spawn(async move |section, cx| {
            let _permit = permit;
            let (mut result, installation, edit) = cx.background_executor().spawn(async move {
                let mut edit = edit;
                let (result, installation) = invocation_reconfigure::save_playback_chords(
                    &owner, &profile, &path, baseline, desired_chords, &admission,
                    edit.paused_run.as_ref().map(|(_, installed)| installed),
                );
                if result.as_ref().is_err_and(|error| error.uncertain) { edit.lease.mark_uncertain(); }
                (result, installation, edit)
            }).await;
            let adopted_routes = root_owner.update(cx, |root, cx| {
                root.finish_paste_settings_edit(edit, installation.as_ref(), cx)
            }).unwrap_or(false);
            if !adopted_routes && !result.as_ref().is_err_and(|error| error.uncertain) {
                result = Err(invocation_reconfigure::PlaybackChordEditError::uncertain(
                    "The effective playback shortcut installation changed before it could be adopted.",
                ));
            }
            let preferences = if result.is_ok() && !changes.is_empty() {
                let result = match workers.begin_scoped_preferences_save(preference_path, changes.clone()) {
                    Ok((receiver, token)) => {
                        let result = loop { match receiver.try_recv() {
                            Ok(result) => break result,
                            Err(TryRecvError::Disconnected) => break Err(ScopedSettingsError::Store("Settings writer ended without an acknowledgement.".into())),
                            Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                        }};
                        workers.acknowledge_boolean_preference_save(token.id());
                        result
                    }
                    Err(error) => Err(ScopedSettingsError::Store(error)),
                };
                Some(result)
            } else { None };
            let mut adopted = false;
            let _ = section.update(cx, |view, cx| {
                if !receipt.session_current(cx.entity_id(), &mount, attempt)
                    || !view.mount.matches(&mount) || view.attempt != attempt || !view.playback_edit_pending
                { return; }
                view.playback_edit_pending = false;
                match result {
                    Ok(exact) => {
                        let chords = exact.chords.clone();
                        if let Some(baseline) = &mut view.baseline { baseline.set_playback_chords(chords.clone()); }
                        if let Some(draft) = &mut view.draft { draft.set_playback_chords(chords); }
                        view.playback_chord_controls = None;
                        view.playback_chord_baseline = Some(Ok(exact));
                        view.status = Some(match &preferences {
                            Some(Ok(ack)) if ack_matches(&changes, ack) => {
                                if let Some(baseline) = &mut view.baseline {
                                    baseline.paste_escape = desired.paste_escape;
                                    baseline.paste_keep_visible = desired.paste_keep_visible;
                                }
                                adopted = true;
                                if escape_ack_requires_restart(&changes, ack) {
                                    "Playback shortcuts saved. Escape already matched on disk. Restart to apply it to playback.".into()
                                } else {
                                    "Playback Settings saved.".into()
                                }
                            }
                            Some(Ok(_)) => "Playback shortcuts saved. The other preferences were not acknowledged. Reopen Settings before retrying.".into(),
                            Some(Err(ScopedSettingsError::CommittedUnverified(error))) => {
                                view.baseline = None;
                                view.draft = None;
                                format!("Playback shortcuts saved. Other preferences were written but could not be verified: {error}. Reopen Settings to read the file, and restart to reconcile live behavior.")
                            }
                            Some(Err(error)) => format!("Playback shortcuts saved. Could not verify the other preferences: {error}"),
                            None => "Playback shortcuts saved.".into(),
                        });
                    }
                    Err(error) => view.status = Some(error.message),
                }
                view.clear_wait(cx);
                cx.notify();
            });
            if adopted && let Some(Ok(ack)) = preferences {
                let _ = root_owner.update(cx, |root, cx| {
                    if root.settings_operation_session_current(&receipt, section_id, &mount, attempt)
                        && let Some(enabled) = acknowledged_escape_preference(&changes, &ack)
                    {
                        root.apply_paste_escape_preference(enabled, cx);
                    }
                });
            }
        }).detach();
        cx.notify();
    }
}

fn apply_clipboard_preferences(
    preferences: &mut multi_launcher::settings::ClipboardModifyPluginSettings,
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
) {
    if !ack_matches(changes, ack) { return; }
    for (field, value) in &ack.values {
        match (field, value) {
            (Field::ClipboardModifyWidth, Value::Float(value)) => preferences.dialog_width = *value,
            (Field::ClipboardModifyHeight, Value::Float(value)) => preferences.dialog_height = *value,
            (Field::ClipboardModifyNavigationWidth, Value::Float(value)) => preferences.navigation_width = *value,
            (Field::ClipboardModifySplitRatio, Value::Float(value)) => preferences.source_preview_split_ratio = *value,
            (Field::ClipboardModifyTemplateFilter, Value::OptionalText(Some(value))) => preferences.template_filter.clone_from(value),
            (Field::ClipboardModifyPipelineFilter, Value::OptionalText(Some(value))) => preferences.pipeline_filter.clone_from(value),
            (Field::ClipboardModifyManagementSort, Value::OptionalText(Some(value))) => preferences.management_sort_field.clone_from(value),
            (Field::ClipboardModifyManagementSortAscending, Value::Bool(value)) => preferences.management_sort_ascending = *value,
            _ => {}
        }
    }
}

fn apply_live_preferences(
    root: &mut RootWindow,
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
    cx: &mut Context<RootWindow>,
) {
    if !ack_matches(changes, ack) {
        return;
    }
    if let Some((seconds, disabled)) = acknowledged_timer_preferences(changes, ack) {
        root.apply_timer_list_preferences(seconds, disabled, cx);
    }
    apply_clipboard_preferences(&mut root.clipboard_modify_preferences, changes, ack);
    if let Some(value) = acknowledged_confirmation_policy(changes, ack) {
        if root.require_confirm_destructive != value {
            root.radial_runtime.invalidate_query_configuration();
            root.recycle_clean.retire();
        }
        root.require_confirm_destructive = value;
    }
    if let Some(enabled) = acknowledged_escape_preference(changes, ack) {
        root.apply_paste_escape_preference(enabled, cx);
    }
    if let Some(policy) = acknowledged_note_save_policy(changes, ack) {
        let catalog = &mut root.search_catalog;
        policy.apply(&mut catalog.note_save_on_close, &mut catalog.note_confirm_discard,
            &mut catalog.note_always_overwrite);
        root.note_editors.apply_save_policy(policy, cx);
    }
    let mut note_defaults = NoteCreationPreferences::from_catalog(&root.search_catalog);
    note_defaults.apply_acknowledgement(ack);
    note_defaults.write_catalog(&mut root.search_catalog);
    if let Some((_, Value::Bool(enabled))) = ack.values.iter().find(|(field, _)| *field == Field::NoteImagesAsLinks) {
        root.search_catalog.note_images_as_links = *enabled;
        root.note_editors.set_images_as_links(*enabled, cx);
    }
    if let Some(mode) = acknowledged_note_default_view_mode(ack) {
        root.search_catalog.note_settings.default_view_mode = mode;
    }
    if let Some(open) = acknowledged_note_outline_default_open(ack) {
        root.search_catalog.note_settings.outline_sidebar_default_open = open;
    }
    if let Some(choice) = acknowledged_note_external_open(ack) {
        root.search_catalog.note_external_open = choice;
        root.note_editors.set_external_open(choice, cx);
    }
    if apply_acknowledged_note_preview(&mut root.search_catalog.note_settings, ack) {
        root.note_editors.apply_view_settings(&root.search_catalog.note_settings, cx);
    }
    if apply_acknowledged_note_features(&mut root.search_catalog.note_settings, changes, ack) {
        root.refresh_note_feature_preferences(cx);
    }
    apply_if_acknowledged(
        &mut root.external_launch_preferences,
        changes,
        ack,
    );
    if root.restart_status.as_deref() == Some(WAIT) {
        root.restart_status = None;
    }
    cx.notify();
}

fn footer_saved_values(current: &Values, mut desired: Values, changes: &[Change]) -> Values {
    // Config Menu can settle an independent Pad edit during an unrelated main save.
    if pad_preference_change(changes).is_none() {
        desired.remember_pad_source = current.remember_pad_source;
    }
    desired
}

fn reconcile_pad_preference(baseline: &mut Values, draft: &mut Values, enabled: bool) {
    if baseline.remember_pad_source == draft.remember_pad_source {
        draft.remember_pad_source = enabled;
    }
    baseline.remember_pad_source = enabled;
}

pub(super) fn pad_preference_change(changes: &[Change]) -> Option<bool> {
    changes.iter().find_map(|change| match (&change.field, &change.desired) {
        (Field::CalculationPadRememberSource, Value::Bool(enabled)) => Some(*enabled),
        _ => None,
    })
}

fn acknowledged_timer_preferences(
    changes: &[Change], ack: &ScopedSettingsAcknowledgement,
) -> Option<(Option<f32>, Option<bool>)> {
    if !ack_matches(changes, ack) { return None; }
    let mut seconds = None;
    let mut disabled = None;
    for (field, value) in &ack.values {
        match (field, value) {
            (Field::TimerRefresh, Value::Float(rate)) => seconds = Some(*rate),
            (Field::DisableTimerUpdates, Value::Bool(flag)) => disabled = Some(*flag),
            _ => {}
        }
    }
    (seconds.is_some() || disabled.is_some()).then_some((seconds, disabled))
}

pub(super) fn ack_matches(changes: &[Change], ack: &ScopedSettingsAcknowledgement) -> bool {
    ack.values.len() == changes.len()
        && changes.iter().all(|change| {
            ack.values
                .iter()
                .any(|(field, value)| *field == change.field && *value == change.desired)
        })
}

fn is_note_field(field: Field) -> bool {
    matches!(field, Field::NoteSaveOnClose | Field::NoteConfirmDiscard | Field::NoteAlwaysOverwrite
        | Field::NoteImagesAsLinks | Field::NoteRichMarkdownEnabled | Field::NoteSplitViewEnabled
        | Field::NoteTaskListsEnabled | Field::NoteInteractiveCheckboxesEnabled
        | Field::NoteCollapsibleSectionsEnabled | Field::NoteCollapsedSectionsPersist | Field::NoteCalloutsEnabled
        | Field::NoteBacklinksEnabled | Field::NoteAliasesEnabled | Field::NoteTemplatesEnabled | Field::NoteDefaultViewMode
        | Field::NoteOutlineSidebarEnabled | Field::NoteOutlineSidebarDefaultOpen | Field::NoteMaxOutlineDepth | Field::NoteExternalOpen
        | Field::NoteShowDetails | Field::NoteMoreLimit | Field::NotePanelSize)
}

fn acknowledged_note_save_policy(
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
) -> Option<note_editor::SavePolicyUpdate> {
    if !ack_matches(changes, ack) { return None; }
    let mut policy = note_editor::SavePolicyUpdate::default();
    for (field, value) in &ack.values {
        match (field, value) {
            (Field::NoteSaveOnClose, Value::Bool(value)) => policy.save_on_close = Some(*value),
            (Field::NoteConfirmDiscard, Value::Bool(value)) => policy.confirm_discard = Some(*value),
            (Field::NoteAlwaysOverwrite, Value::Bool(value)) => policy.always_overwrite = Some(*value),
            _ => {}
        }
    }
    (policy != note_editor::SavePolicyUpdate::default()).then_some(policy)
}

fn acknowledged_note_default_view_mode(ack: &ScopedSettingsAcknowledgement) -> Option<NoteViewMode> {
    ack.values.iter().find_map(|(field, value)| match (field, value) {
        (Field::NoteDefaultViewMode, Value::NoteViewMode(mode)) => Some(*mode),
        _ => None,
    })
}

fn acknowledged_note_external_open(ack: &ScopedSettingsAcknowledgement) -> Option<NoteExternalOpen> {
    ack.values.iter().find_map(|(field, value)| match (field, value) {
        (Field::NoteExternalOpen, Value::NoteExternalOpen(choice)) => Some(*choice),
        _ => None,
    })
}

fn acknowledged_note_outline_default_open(ack: &ScopedSettingsAcknowledgement) -> Option<bool> {
    ack.values.iter().find_map(|(field, value)| match (field, value) {
        (Field::NoteOutlineSidebarDefaultOpen, Value::Bool(open)) => Some(*open),
        _ => None,
    })
}

fn apply_acknowledged_note_features(
    settings: &mut multi_launcher::settings::NoteSettings,
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
) -> bool {
    if !ack_matches(changes, ack) {
        return false;
    }
    let mut refresh = false;
    for (field, value) in &ack.values {
        let Value::Bool(value) = value else { continue };
        let current = match field {
            Field::NoteBacklinksEnabled => &mut settings.backlinks_enabled,
            Field::NoteAliasesEnabled => &mut settings.aliases_enabled,
            Field::NoteTemplatesEnabled => &mut settings.templates_enabled,
            _ => continue,
        };
        refresh |= *current != *value;
        *current = *value;
    }
    refresh
}

fn apply_acknowledged_note_preview(
    settings: &mut multi_launcher::settings::NoteSettings,
    ack: &ScopedSettingsAcknowledgement,
) -> bool {
    let old = settings.clone();
    for (field, value) in &ack.values {
        match (field, value) {
            (Field::NoteRichMarkdownEnabled, Value::Bool(value)) => settings.rich_markdown_enabled = *value,
            (Field::NoteSplitViewEnabled, Value::Bool(value)) => settings.split_view_enabled = *value,
            (Field::NoteTaskListsEnabled, Value::Bool(value)) => settings.task_lists_enabled = *value,
            (Field::NoteInteractiveCheckboxesEnabled, Value::Bool(value)) => settings.interactive_checkboxes_enabled = *value,
            (Field::NoteCollapsibleSectionsEnabled, Value::Bool(value)) => settings.collapsible_sections_enabled = *value,
            (Field::NoteCollapsedSectionsPersist, Value::Bool(value)) => settings.collapsed_sections_persist = *value,
            (Field::NoteCalloutsEnabled, Value::Bool(value)) => settings.callouts_enabled = *value,
            (Field::NoteOutlineSidebarEnabled, Value::Bool(value)) => settings.outline_sidebar_enabled = *value,
            (Field::NoteMaxOutlineDepth, Value::Count(value)) => settings.max_outline_depth = *value,
            _ => {}
        }
    }
    old != *settings
}

fn is_playback_field(field: Field) -> bool {
    matches!(field, Field::PasteSequencesEscapeCancelEnabled | Field::PasteSequencesKeepDialogVisible)
}

pub(super) fn acknowledged_escape_preference(changes: &[Change], ack: &ScopedSettingsAcknowledgement) -> Option<bool> {
    if !ack.persisted || !ack_matches(changes, ack) { return None; }
    ack.values.iter().find_map(|(field, value)| match (field, value) {
        (Field::PasteSequencesEscapeCancelEnabled, Value::Bool(enabled)) => Some(*enabled),
        _ => None,
    })
}

fn escape_ack_requires_restart(changes: &[Change], ack: &ScopedSettingsAcknowledgement) -> bool {
    !ack.persisted && changes.iter().any(|change| change.field == Field::PasteSequencesEscapeCancelEnabled)
}
fn apply_if_acknowledged(
    settings: &mut external_launch::Settings,
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
) -> bool {
    if !ack_matches(changes, ack) {
        return false;
    }
    apply_acknowledged(settings, changes);
    true
}

fn acknowledged_confirmation_policy(
    changes: &[Change],
    ack: &ScopedSettingsAcknowledgement,
) -> Option<bool> {
    if !ack_matches(changes, ack) {
        return None;
    }
    changes.iter().find_map(|change| {
        if change.field != Field::RequireConfirmDestructive {
            return None;
        }
        match &change.desired {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    })
}

fn apply_acknowledged(settings: &mut external_launch::Settings, changes: &[Change]) {
    for change in changes {
        match (&change.field, &change.desired) {
            (Field::PreserveCommand, Value::Bool(value)) => settings.preserve_command = *value,
            (Field::ClearQueryAfterRun, Value::Bool(value)) => {
                settings.clear_query_after_run = *value
            }
            (Field::HideAfterRun, Value::Bool(value)) => settings.hide_after_run = *value,
            (Field::ClipboardModifyHideAfterApply, Value::Bool(value)) => settings.clipboard_modify_hide_after_apply = *value,
            (Field::EnableToasts, Value::Bool(value)) => settings.enable_toasts = *value,
            (Field::ToastDuration, Value::Float(value)) => settings.toast_duration = *value,
            (Field::ShowInlineErrors, Value::Bool(value)) => settings.show_inline_errors = *value,
            (Field::ShowErrorToasts, Value::Bool(value)) => settings.show_error_toasts = *value,
            _ => {}
        }
    }
}

type MeasuredRows = Rc<RefCell<Vec<(WindowId, FocusHandle, Bounds<Pixels>)>>>;

// Both scroll containers move in the same frame. Pass the translated row to
// the outer Settings viewport so it does not compensate for the inner move twice.
fn reveal_action_row(viewport: Bounds<Pixels>, mut row: Bounds<Pixels>, offset: Pixels, max: Pixels) -> (Pixels, Bounds<Pixels>) {
    let next = settings_navigation::reveal_control_offset(viewport, row, offset, max);
    row.origin.y += next - offset;
    (next, row)
}

// Fallback scroll indexes count direct panel children. Debug logging adds a
// selector and a restart notice, while both duration controls share one row.
fn action_optional_rows(duration: bool, debug: bool) -> (usize, usize) {
    let duration = usize::from(duration);
    (duration, duration + 2 * usize::from(debug))
}

// Slots are tied to controls, including when the optional toast row is absent.
fn action_jump_kind(order: u16, busy: bool, timer_disabled: bool) -> Option<TargetKind> {
    if busy { return None; }
    match order {
        1..=6 | 9 | 10 | 12 => Some(TargetKind::Checkbox),
        7 => Some(TargetKind::Slider),
        8 => Some(TargetKind::TextEntry),
        11 => Some(TargetKind::ComboBox),
        13 if !timer_disabled => Some(TargetKind::TextEntry),
        _ => None,
    }
}

fn clipboard_jump_kind(order: u16, busy: bool) -> Option<TargetKind> {
    if busy { return None; }
    match order {
        1..=6 => Some(TargetKind::Button),
        7 | 15 => Some(TargetKind::Checkbox),
        8..=14 => Some(TargetKind::TextEntry),
        _ => None,
    }
}

impl Render for ActionsSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_pending_control(window, cx);
        self.sync_duration_slider(window, cx);
        let debug_logging = self.draft.as_ref().map(|draft| draft.debug_logging)
            .map(|selected| self.debug_logging_select(selected, window, cx));
        self.action_rows = Default::default();
        let busy = self.busy();
        let jump = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let scroll = self.scroll.clone();
        let line_height = px(appearance::current(cx).metrics.line_height);
        let mut panel = div()
            .id("settings-actions-feedback")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .max_h(px(350.0))
            .line_height(line_height)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll(move |event, _, cx| {
                settings_editor::settings_wheel_handoff(&scroll, event.delta, line_height, cx);
            });
        if let Some(draft) = &self.draft {
            let timer_disabled = draft.disable_timer_updates;
            let bind = |order, focus, element: AnyElement, app: &App| {
                let Some(kind) = action_jump_kind(order, busy, timer_disabled) else { return element; };
                jump::field(jump.as_ref(), MainSection::ActionsFeedback, order, kind, focus, element, app)
            };
            let [after_run, safety, recovery, notifications, diagnostics] =
                ACTION_HEADINGS.map(|(id, label)| Label::new(label).id(id).font_weight(FontWeight::SEMIBOLD));
            let checkbox = |order: u16, field: Field, label: &'static str, checked: bool| {
                let weak = cx.entity().downgrade();
                let mount = self.mount.clone();
                let focus = self.checkbox_focus[&field].clone();
                let palette = appearance::current(cx).palette;
                let focused = focus.is_focused(window);
                let checkbox = Checkbox::new(SharedString::from(format!("actions-setting-{field:?}")))
                        .checked(checked)
                        .track_focus(&focus)
                        .disabled(busy)
                        .accessibility_label(label)
                        .on_change(move |state, _, _, app| {
                            let _ = weak.update(app, |view, cx| {
                                if view.busy() || !mount.is_current() || !mount.matches(&view.mount)
                                {
                                    return;
                                }
                                if let Some(draft) = &mut view.draft {
                                    let value = state == CheckboxState::Checked;
                                    match field {
                                        Field::PreserveCommand => draft.preserve = value,
                                        Field::ClearQueryAfterRun => draft.clear = value,
                                        Field::HideAfterRun => draft.hide = value,
                                        Field::RequireConfirmDestructive => draft.require_confirm_destructive = value,
                                        Field::CalculationPadRememberSource => draft.remember_pad_source = value,
                                        Field::EnableToasts => draft.toasts = value,
                                        Field::ShowInlineErrors => draft.inline = value,
                                        Field::ShowErrorToasts => draft.errors = value,
                                        Field::DisableTimerUpdates => draft.disable_timer_updates = value,
                                        _ => {}
                                    }
                                }
                                view.status = None;
                                cx.notify();
                            });
                        })
                        .child(
                            Self::measure_row(self.action_rows.clone(), focus.clone(), div())
                                .flex()
                                .gap_2()
                                .child(CheckboxIndicator::new().checked(checked)
                                    .size(px(18.0)).rounded(px(3.0)).border_1()
                                    .border_color(appearance::to_hsla(if focused { palette.focus } else { palette.control_border }))
                                    .when(checked, |indicator| indicator.bg(appearance::to_hsla(palette.accent)).text_color(appearance::to_hsla(palette.primary_text)))
                                    .items_center().justify_center().child(if checked { "✓" } else { "" }))
                                .child(Label::new(label).id(format!("actions-setting-label-{field:?}"))),
                        );
                bind(order, focus, checkbox.into_any_element(), cx)
            };
            panel = panel
                .child(after_run)
                .child(div().flex().flex_wrap().items_center().gap_2().flex_shrink_0()
                    .child(checkbox(1, Field::HideAfterRun, "Hide window after running action", draft.hide))
                    .child(checkbox(2, Field::PreserveCommand, "Preserve command after run", draft.preserve))
                    .child(checkbox(3, Field::ClearQueryAfterRun, "Clear query after run", draft.clear)))
                .child(safety)
                .child(checkbox(4, Field::RequireConfirmDestructive, "Require confirm for destructive actions", draft.require_confirm_destructive))
                .child(div().id("settings-pad-recovery").flex().flex_col().flex_shrink_0().gap_1()
                    .child(recovery)
                    .child(checkbox(5, Field::CalculationPadRememberSource, "Remember last Calculation Pad source", draft.remember_pad_source))
                    .child(Label::new("Restored source remains an unsaved draft. Saved Calculation Pad documents are kept separately.")
                        .id("pad-recovery-description").text_sm().whitespace_normal()))
                .child(notifications)
                .child(checkbox(6, Field::EnableToasts, "Enable toast notifications", draft.toasts));
            if draft.toasts {
                if let Some(slider) = &self.duration_slider {
                    let state = &slider.state;
                    let progress = gpui::relative(state.read(cx).percentage().end);
                    let palette = appearance::current(cx).palette;
                    let fill = appearance::to_hsla(palette.control_fill);
                    let outline = appearance::to_hsla(palette.primary_text);
                    let slider = Slider::new(state).track_focus(&self.duration_slider_focus)
                        .accessibility_label("Toast duration").disabled(busy)
                        .w(px(150.0)).h(px(24.0)).flex().items_center()
                        .child(SliderTrack::new(state).disabled(busy).w_full().h(px(24.0)).flex().items_center()
                            .child(SliderIndicator::new(state).relative().w_full().h(px(8.0)).bg(fill).rounded(px(4.0))
                                .child(SliderThumb::new(state).disabled(busy).absolute().left(progress).top(px(-7.0)).ml(px(-8.0))
                                    .w(px(16.0)).h(px(22.0)).rounded(px(4.0)).border_1().border_color(outline).bg(fill))));
                    let numeric = Self::measure_row(self.action_rows.clone(), self.duration.focus_handle(cx), div())
                        .id("toast-duration-numeric-editor").w(px(72.0))
                        .child(Input::new(&self.duration).small().readonly(busy).aria_label("Toast duration value"));
                    panel = panel.child(Self::measure_row(self.action_rows.clone(), self.duration_slider_focus.clone(), div())
                        .id("settings-toast-duration-row").flex().flex_wrap().items_center().gap_2().flex_shrink_0()
                        .child(Label::new("Toast duration (s)"))
                        .child(bind(7, self.duration_slider_focus.clone(), slider.into_any_element(), cx))
                        .child(bind(8, self.duration.focus_handle(cx), numeric.into_any_element(), cx)));
                }
            }
            panel = panel
                .child(div().flex().flex_wrap().items_center().gap_2().flex_shrink_0()
                    .child(checkbox(9, Field::ShowInlineErrors, "Show inline errors", draft.inline))
                    .child(checkbox(10, Field::ShowErrorToasts, "Show error toasts", draft.errors)))
                .child(diagnostics);
            if let Some(select) = &debug_logging {
                panel = panel.child(Self::measure_row(self.action_rows.clone(), select.focus_handle(cx), div())
                    .flex().items_center().gap_2().flex_shrink_0()
                    .child(Label::new("Debug logging"))
                    .child(bind(11, select.focus_handle(cx),
                        Select::new(select).id("settings-debug-logging").accessibility_label("Debug logging")
                            .w(px(120.0)).disabled(busy).into_any_element(), cx)));
                panel = panel.child(Label::new("Debug logging changes take effect after restart.").text_sm());
            }
            let timer_focus = self.checkbox_focus[&Field::DisableTimerUpdates].clone();
            let timer = section_checkbox(self, Field::DisableTimerUpdates, "settings-disable-timer-updates",
                "Disable timer auto refresh", draft.disable_timer_updates, cx).into_any_element();
            panel = panel.child(Self::measure_row(self.action_rows.clone(), timer_focus.clone(), div())
                .child(bind(12, timer_focus, timer, cx)));
            panel = panel.child(Self::measure_row(self.action_rows.clone(), self.timer_rate.focus_handle(cx), div())
                .flex().items_center().gap_2().flex_shrink_0()
                .child(Label::new("Timer refresh rate (s)"))
                .child(bind(13, self.timer_rate.focus_handle(cx), div().w(px(110.0)).child(Input::new(&self.timer_rate)
                    .aria_label("Timer refresh rate (s)").disabled(draft.disable_timer_updates).readonly(busy)).into_any_element(), cx)));
        } else if self.reading {
            panel = panel.child(Label::new("Reading Actions and Feedback…"));
        }
        panel
    }
}

#[derive(IntoElement)]
pub(super) struct ClipboardModifySettings {
    pub owner: Entity<ActionsSettings>,
}

impl RenderOnce for ClipboardModifySettings {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |view, cx| view.render_clipboard_settings(window, cx))
    }
}

impl ActionsSettings {
    fn render_clipboard_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_pending_control(window, cx);
        self.clipboard_rows = Default::default();
        let busy = self.busy();
        let jump = self.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump());
        let mut panel = div().id("settings-clipboard-modify").track_focus(&self.clipboard_focus)
            .flex().flex_col().flex_shrink_0().gap_2();
        if let Some(draft) = &self.draft {
            let bind = |order, focus, element: AnyElement, app: &App| {
                let Some(kind) = clipboard_jump_kind(order, busy) else { return element; };
                jump::field(jump.as_ref(), MainSection::ClipboardModify, order, kind, focus, element, app)
            };
            if let Some(root) = self.root.upgrade() {
                let root = root.read(cx);
                let startup = &root.clipboard_modify_startup;
                let enabled = root.settings_section_present(MainSection::ClipboardModify);
                let loading = !enabled || busy || startup.pending || startup.refresh_pending || startup.runtime.is_none();
                let blocked = loading || root.external_launch.clipboard_effect_pending()
                    || root.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).configuration_reload_blocked());
                let window_id = window.window_handle().window_id();
                let visibility = root.root_visibility.request_revision.load(Ordering::Acquire);
                if self.clipboard_reset.as_ref().is_some_and(|review| {
                    !enabled || !review.operation.host_current(&self.host, cx.entity_id(), &self.mount, self.aux_attempt, window_id)
                        || review.disclosure != root.settings_editor.disclosure_revision()
                        || (review.operation.shell_receipt().presentation == settings_editor::SettingsPresentation::Attached
                            && review.operation.visibility_revision() != visibility)
                        || startup.runtime.as_ref().is_none_or(|runtime| runtime.store.path != review.path
                            || !clipboard_modify_startup::catalog_is_current(runtime, &review.catalog))
                }) {
                    self.clipboard_reset = None;
                    self.clipboard_status = Some("Reset cancelled because the configuration or Settings host changed. Review it again.".into());
                }
                let reviewing = self.clipboard_reset.is_some();
                let issued = self.host.operation(cx.entity_id(), self.mount.clone(), self.aux_attempt, visibility, window_id);
                let open = issued.clone();
                let disclosure = root.settings_editor.disclosure_revision();
                let button = |slot: usize, disabled: bool, button: Button, app: &App| {
                    let focus = self.clipboard_button_focus[slot].clone();
                    let element = button.disabled(disabled).track_focus(&focus).into_any_element();
                    if disabled { element } else { bind(1 + slot as u16, focus, element, app) }
                };
                let open_disabled = !enabled || busy || reviewing || open.is_none() || startup.refresh_pending
                    || root.external_launch.clipboard_effect_pending();
                panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                    .child(button(0, open_disabled, Button::new("clipboard-modify-utility-open").label("Open Clipboard Modify")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(issued) = &open { view.open_clipboard_utility(issued, disclosure, window, cx); }
                        })), cx))
                    .child(button(1, loading || reviewing, Button::new("clipboard-modify-config-open").label("Open clipboard_modifiers.json")
                        .on_click(cx.listener(|view, _, window, cx| view.open_clipboard_configuration(window, cx))), cx))
                    .child(button(2, blocked || reviewing, Button::new("clipboard-modify-config-reload").label("Reload configuration")
                        .on_click(cx.listener(|view, _, window, cx| view.update_clipboard_configuration(None, window, cx))), cx))
                    .child(button(3, blocked || reviewing || issued.is_none(),
                        Button::new("clipboard-modify-config-reset").label("Reset to factory defaults")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(issued) = &issued { view.stage_clipboard_reset(issued, window, cx); }
                        })), cx)));
                if let Some(review) = self.clipboard_reset.clone() {
                    let cancel = review.clone();
                    panel = panel.child(div().id("clipboard-modify-confirm-reset").flex().flex_col().gap_2()
                        .child(Label::new("Replace the configuration with factory defaults? A timestamped backup will be created first.").whitespace_normal())
                        .child(div().flex().gap_2()
                            .child(button(4, blocked, Button::new("clipboard-modify-config-confirm").label("Confirm reset")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.decide_clipboard_reset(&review, ResetDecision::Confirm, window, cx);
                                })), cx))
                            .child(button(5, busy, Button::new("clipboard-modify-config-cancel").label("Cancel")
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.decide_clipboard_reset(&cancel, ResetDecision::Cancel, window, cx);
                                })), cx))));
                }
                let status = if !enabled { "Plugin disabled" } else { self.clipboard_status.as_deref().or(startup.diagnostic.as_deref()).unwrap_or_else(|| {
                    if startup.pending || startup.refresh_pending { "Loading…" }
                    else if startup.runtime.is_some() { "Ready" } else { "Unavailable" }
                }) };
                panel = panel.child(Label::new(format!("Configuration status: {status}")).whitespace_normal());
            }
            let clipboard_layout = draft.clipboard_layout.clone();
            let checkbox = |order, field, id, label, checked, cx: &mut Context<Self>| {
                let focus = self.checkbox_focus[&field].clone();
                let control = section_checkbox(self, field, id, label, checked, cx).into_any_element();
                Self::measure_row(self.clipboard_rows.clone(), focus.clone(), div())
                    .child(bind(order, focus, control, cx))
            };
            let clipboard_hide = checkbox(7, Field::ClipboardModifyHideAfterApply, "clipboard-hide-after-apply",
                "Hide Launcher after applying template or pipeline", draft.clipboard_hide, cx);
            let clipboard_ascending = checkbox(15, Field::ClipboardModifyManagementSortAscending, "clipboard-sort-ascending",
                "Sort ascending", draft.clipboard_ascending, cx);
            panel = panel.child(Label::new("Clipboard Modify stores only UI preferences here; templates, pipelines, source text, previews, and undo text are not stored in settings.")
                .text_sm().whitespace_normal()).child(clipboard_hide);
            let mut layout = |index: usize, label: &'static str| {
                let input = self.note_number_input(index + 3, clipboard_layout[index].clone(), window, cx);
                let [label_id, input_id] = clipboard_layout_ids(index);
                let focus = input.focus_handle(cx);
                Self::measure_row(self.clipboard_rows.clone(), focus.clone(), div())
                    .flex().items_center().gap_2().flex_shrink_0()
                    .child(Label::new(label).id(label_id))
                    .child(div().w(px(88.)).child(bind(8 + index as u16, focus,
                        Input::new(&input).id(input_id).aria_label(label).readonly(busy).into_any_element(), cx)))
            };
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2().flex_shrink_0()
                .child(layout(0, "Dialog width (320–2400)"))
                .child(layout(1, "Dialog height (240–1600)")))
                .child(layout(2, "Navigation width (80–500)"))
                .child(layout(3, "Source/preview split (0.1–0.9)"));
            for (index, label) in CLIPBOARD_MANAGEMENT_LABELS.into_iter().enumerate() {
                let input = &self.clipboard_management[index];
                let focus = input.focus_handle(cx);
                panel = panel.child(Self::measure_row(self.clipboard_rows.clone(), focus.clone(), div())
                    .flex().items_center().gap_2().flex_shrink_0()
                    .child(Label::new(label).id(("clipboard-management-label", index)))
                    .child(div().flex_1().min_w_0().child(bind(12 + index as u16, focus,
                        Input::new(input).id(("clipboard-management", index)).aria_label(label)
                            .readonly(busy).into_any_element(), cx))));
            }
            panel = panel.child(clipboard_ascending);
        } else {
            panel = panel.child(Label::new(self.status.clone().unwrap_or_else(|| "Reading Clipboard Modify settings…".into())));
        }
        panel.into_any_element()
    }
}

#[derive(IntoElement)]
pub(super) struct ActionsSave {
    pub owner: Entity<ActionsSettings>,
    pub compact: bool,
    pub jump: Option<settings_editor::jump::PanelJump>,
}

impl RenderOnce for ActionsSave {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |view, cx| {
            let button = Button::new("settings-actions-save")
                .label(if view.status_section == SaveSection::Actions && view.pending.is_some() {
                    "Saving…"
                } else if self.compact {
                    "Save Actions"
                } else {
                    "Save Actions and Feedback"
                })
                .accessibility_label("Save Actions and Feedback")
                .small()
                .disabled(view.busy() || view.draft.is_none())
                .on_click(cx.listener(|view, _, window, cx| view.save(SaveSection::Actions, window, cx)));
            if let Some(jump) = self.jump.as_ref().filter(|_| !view.busy() && view.draft.is_some()) {
                let role = settings_editor::jump::Role::ActionsSave;
                let focus = jump.focus(role);
                jump.wrap(button.track_focus(&focus), role, focus, cx)
            } else {
                button.into_any_element()
            }
        })
    }
}

#[derive(IntoElement)]
pub(super) struct ActionsSaveStatus {
    pub owner: Entity<ActionsSettings>,
}

impl RenderOnce for ActionsSaveStatus {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        let view = self.owner.read(app);
        let Some(message) = actions_footer_status(view.status_section, view.status.as_deref()) else {
            return Empty.into_any_element();
        };
        div().id("settings-actions-save-acknowledgement").max_h(px(66.0)).overflow_y_scroll()
            .child(Label::new(message.to_owned()).id("settings-actions-status").whitespace_normal())
            .into_any_element()
    }
}
#[derive(IntoElement)]
pub(super) struct PastePlaybackSettings {
    pub owner: Entity<ActionsSettings>,
}

impl ActionsSettings {
    fn chord_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> [Entity<InputState>; 2] {
        let host = window.window_handle().window_id();
        if let Some((current, inputs, _)) = &self.playback_chord_controls && *current == host {
            return inputs.clone();
        }
        let chords = self.draft.as_ref().map(Values::playback_chords).unwrap_or_default();
        let defaults = multi_launcher::settings::PasteSequencePreferences::default();
        let mut defaults = [defaults.next_hotkey, defaults.cancel_hotkey].into_iter();
        let inputs = chords.map(|chord| {
            let default = defaults.next().flatten();
            cx.new(|cx| InputState::new(window, cx).default_value(chord.or(default).unwrap_or_default()))
        });
        let subscriptions = inputs.iter().enumerate().map(|(index, input)| {
            let mount = self.mount.clone();
            cx.subscribe_in(input, window, move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change) || !view.control_current(&mount, window, cx)
                    || view.playback_chord_controls.as_ref().is_none_or(|(current, controls, _)| {
                        *current != host || controls[index].entity_id() != input.entity_id()
                    })
                { return; }
                if let Some(draft) = &mut view.draft {
                    let mut chords = draft.playback_chords();
                    if chords[index].is_some() {
                        chords[index] = Some(input.read(cx).value().to_string());
                        draft.set_playback_chords(chords);
                        view.status = None;
                        cx.notify();
                    }
                }
            })
        }).collect();
        self.playback_chord_controls = Some((host, inputs.clone(), subscriptions));
        inputs
    }
}

fn playback_shortcut_slots(index: usize, busy: bool, enabled: bool) -> (Option<u16>, Option<u16>) {
    let toggle = 1 + 2 * index as u16;
    ((!busy).then_some(toggle), (!busy && enabled).then_some(toggle + 1))
}

fn playback_shortcut_control(
    view: &ActionsSettings, index: usize, id: &'static str, label: &'static str,
    enabled: bool, input: Entity<InputState>, jump: Option<&jump::PanelJump>, cx: &mut Context<ActionsSettings>,
) -> impl IntoElement {
    let mount = view.mount.clone();
    let owner = cx.entity().downgrade();
    let field = input.clone();
    let busy = view.busy() || !cfg!(windows);
    let (toggle_slot, input_slot) = playback_shortcut_slots(index, busy, enabled);
    let toggle = Checkbox::new(id).checked(enabled).track_focus(&view.playback_enable_focus[index])
            .disabled(busy).accessibility_label(label)
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view.control_current(&mount, window, cx) { return; }
                    let Some(draft) = &mut view.draft else { return; };
                    let mut chords = draft.playback_chords();
                    chords[index] = (state == CheckboxState::Checked).then(|| field.read(cx).value().to_string());
                    draft.set_playback_chords(chords);
                    view.status = None;
                    cx.notify();
                });
            })
            .child(settings_editor::checkbox_content(label, enabled, cx));
    let chord = Input::new(&input).aria_label(if index == 0 { "Next shortcut chord" } else { "Cancel shortcut chord" })
        .tab_index(0).readonly(busy || !enabled);
    ActionsSettings::measure_row(view.playback_rows.clone(), view.playback_enable_focus[index].clone(), div())
        .flex().items_center().gap_2()
        .child(match toggle_slot {
            Some(slot) => jump::field(jump, MainSection::PasteSequences, slot, TargetKind::Checkbox,
                view.playback_enable_focus[index].clone(), toggle, cx),
            None => toggle.into_any_element(),
        })
        // Keep the same flexible column when Jump wraps an enabled input.
        .child(ActionsSettings::measure_row(view.playback_rows.clone(), input.focus_handle(cx), div())
            .flex_1().min_w_0().child(match input_slot {
            Some(slot) => jump::field(jump, MainSection::PasteSequences, slot, TargetKind::TextEntry,
                input.focus_handle(cx), chord, cx),
            None => chord.into_any_element(),
        }))
}

fn playback_focus_input(target: settings_navigation::Target, enabled: bool, current_host: bool) -> Option<bool> {
    use settings_navigation::Target::*;
    current_host.then_some(enabled && matches!(target, PasteNextHotkey | PasteCancelHotkey))
}

impl ActionsSettings {
    pub(super) fn focus_directory_playback(
        &mut self, setting: multi_launcher::hotkey::directory::PasteSetting,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        use multi_launcher::hotkey::directory::PasteSetting;
        let target = match setting {
            PasteSetting::Next => settings_navigation::Target::PasteNextHotkey,
            PasteSetting::Cancel => settings_navigation::Target::PasteCancelHotkey,
            PasteSetting::Start => return,
        };
        if self.busy() || !window.is_window_active() || window.has_active_dialog(cx) {
            return;
        }
        self.focus_control(target, window, cx);
    }
}

fn playback_binding_status(configured: Option<&str>, binding: (Option<Hotkey>, bool)) -> &'static str {
    let Some(configured) = configured.filter(|chord| !chord.trim().is_empty()) else { return "Disabled"; };
    let (candidate, observer_live) = binding;
    if candidate.is_none() || parse_hotkey(configured) != candidate {
        return "Configured, listener unavailable in GPUI";
    }
    if observer_live { "Active" } else { "Validated at startup, listener unavailable in GPUI" }
}

fn section_checkbox(
    view: &ActionsSettings, field: Field, id: &'static str, label: &'static str,
    checked: bool, cx: &mut Context<ActionsSettings>,
) -> impl IntoElement {
    let focus = view.checkbox_focus[&field].clone();
    let palette = appearance::current(cx).palette;
    let owner = cx.entity().downgrade();
    let mount = view.mount.clone();
    let prerequisite_disabled = field == Field::NoteOutlineSidebarDefaultOpen
        && view.draft.as_ref().is_none_or(|draft| !draft.note_outline_enabled);
    Checkbox::new(id)
        .checked(checked)
        .track_focus(&focus)
        .disabled(view.busy() || prerequisite_disabled)
        .accessibility_label(label)
        .on_change(move |state, _, window, app| {
            let _ = owner.update(app, |view, cx| {
                if view.control_current(&mount, window, cx)
                    && let Some(draft) = &mut view.draft
                {
                    let value = state == CheckboxState::Checked;
                    match field {
                        Field::ClipboardModifyHideAfterApply => draft.clipboard_hide = value,
                        Field::ClipboardModifyManagementSortAscending => draft.clipboard_ascending = value,
                        Field::PasteSequencesEscapeCancelEnabled => draft.paste_escape = value,
                        Field::PasteSequencesKeepDialogVisible => draft.paste_keep_visible = value,
                        Field::NoteSaveOnClose => draft.note_save_on_close = value,
                        Field::NoteConfirmDiscard => draft.note_confirm_discard = value,
                        Field::NoteAlwaysOverwrite => draft.note_always_overwrite = value,
                        Field::NoteImagesAsLinks => draft.note_images_as_links = value,
                        Field::NoteShowDetails => draft.note_show_details = value,
                        Field::NoteRichMarkdownEnabled => draft.note_rich_markdown = value,
                        Field::NoteSplitViewEnabled => draft.note_split_view = value,
                        Field::NoteTaskListsEnabled => draft.note_task_lists = value,
                        Field::NoteInteractiveCheckboxesEnabled => draft.note_interactive_checkboxes = value,
                        Field::NoteCollapsibleSectionsEnabled => draft.note_collapsible_sections = value,
                        Field::NoteCollapsedSectionsPersist => draft.note_remember_collapsed_sections = value,
                        Field::NoteCalloutsEnabled => draft.note_callouts = value,
                        Field::NoteBacklinksEnabled => draft.note_backlinks = value,
                        Field::NoteAliasesEnabled => draft.note_aliases = value,
                        Field::NoteTemplatesEnabled => draft.note_templates = value,
                        Field::NoteOutlineSidebarEnabled => draft.note_outline_enabled = value,
                        Field::NoteOutlineSidebarDefaultOpen if draft.note_outline_enabled => draft.note_outline_default_open = value,
                        Field::DisableTimerUpdates => draft.disable_timer_updates = value,
                        _ => return,
                    }
                    view.status = None;
                    cx.notify();
                }
            });
        })
        .child(div().flex().items_center().gap_2()
            .when(is_note_field(field), |row| view.measure_note_row(focus.clone(), row))
            .when(is_playback_field(field), |row| ActionsSettings::measure_row(view.playback_rows.clone(), focus.clone(), row))
            .child(CheckboxIndicator::new().checked(checked)
                .size(px(18.0)).rounded(px(3.0)).border_1()
                .border_color(appearance::to_hsla(palette.control_border))
                .bg(appearance::to_hsla(palette.control_fill))
                .when(checked, |indicator| indicator.bg(appearance::to_hsla(palette.accent))
                    .text_color(appearance::to_hsla(palette.primary_text)))
                .items_center().justify_center().child(if checked { "✓" } else { "" }))
            .child(Label::new(label)))
}

impl RenderOnce for PastePlaybackSettings {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |view, cx| {
            let mut panel = div().id("settings-paste-playback").flex().flex_col().gap_2();
            view.playback_rows = Default::default();
            let [next_input, cancel_input] = view.chord_inputs(window, cx);
            let (Some(draft), Some(baseline)) = (&view.draft, &view.baseline) else {
                return panel.child(Label::new(view.status.clone().unwrap_or_else(|| "Reading Playback Settings…".into())));
            };
            let dirty = draft.paste_keep_visible != baseline.paste_keep_visible || draft.paste_escape != baseline.paste_escape
                || draft.playback_chords() != baseline.playback_chords();
            let busy = view.busy();
            let jump = view.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump())
                .filter(|_| !busy && view.mount.is_current());
            let binding = |shortcut| view.root.upgrade().map(|root| {
                let root = root.read(cx);
                let (candidate, active) = root.invocation.playback_binding(shortcut);
                (candidate, active && root.playback_shortcut_owner_current())
            }).unwrap_or_default();
            let live_escape = view.root.upgrade().map_or(baseline.paste_escape, |root| root.read(cx).paste_escape_preference());
            let escape = if live_escape != baseline.paste_escape { "Saved preference awaits restart" }
                else if !live_escape { "Disabled" }
                else if multi_launcher::paste_sequence::admission::physical_paste_bridge().live_observer_epoch().is_some() {
                    "Enabled for active playback"
                } else { "Configured, input observer unavailable" };
            let advancement = if cfg!(windows) {
                multi_launcher::paste_sequence::admission::physical_paste_bridge()
                    .route_availability()
                    .reason()
                    .unwrap_or_else(|| "Available when Start verifies shortcut ownership.".into())
            } else {
                "Unavailable on this platform.".into()
            };
            let saved_start = view.root.upgrade().and_then(|root| {
                let root = root.read(cx);
                (root.playback_shortcut_owner_current() && root.invocation.playback_installation().is_some())
                    .then(|| root.invocation.installed_saved_starts())
            }).map_or_else(|| "Observer unavailable".to_owned(), |count| format!("{count} installed"));
            panel = panel
                .child(Label::new(format!("Next shortcut · {}", playback_binding_status(baseline.paste_next_chord.as_deref(), binding(invocation::PlaybackShortcut::Next)))))
                .child(Label::new(format!("Cancel shortcut · {}", playback_binding_status(baseline.paste_cancel_chord.as_deref(), binding(invocation::PlaybackShortcut::Cancel)))))
                .child(Label::new(format!("Escape cancellation · {escape}")))
                .child(Label::new(format!("Ctrl+V advancement · {advancement}")))
                .child(Label::new(format!("Saved sequence Start shortcuts · {saved_start}")))
                .child(playback_shortcut_control(view, 0, "settings-paste-enable-next", "Enable Next shortcut", draft.paste_next_chord.is_some(), next_input, jump.as_ref(), cx))
                .child(playback_shortcut_control(view, 1, "settings-paste-enable-cancel", "Enable Cancel shortcut", draft.paste_cancel_chord.is_some(), cancel_input, jump.as_ref(), cx))
                .child(jump::field(jump.as_ref(), MainSection::PasteSequences, 5, TargetKind::Checkbox,
                    view.checkbox_focus[&Field::PasteSequencesEscapeCancelEnabled].clone(),
                    section_checkbox(view, Field::PasteSequencesEscapeCancelEnabled,
                        "settings-paste-escape", "Escape cancels active playback", draft.paste_escape, cx).into_any_element(), cx))
                .child(jump::field(jump.as_ref(), MainSection::PasteSequences, 6, TargetKind::Checkbox,
                    view.checkbox_focus[&Field::PasteSequencesKeepDialogVisible].clone(),
                    section_checkbox(view, Field::PasteSequencesKeepDialogVisible,
                        "settings-paste-keep-visible", "Keep dialog visible during playback", draft.paste_keep_visible, cx).into_any_element(), cx))
                .child(Label::new("Leave this editor open when starting playback into another application."));
            panel.children(view.status.clone().map(|message| Label::new(message).id("settings-paste-status")))
                .children(view.playback_chord_baseline.as_ref().and_then(|baseline| baseline.as_ref().err())
                    .map(|error| Label::new(format!("Could not validate the saved playback shortcuts: {error}"))))
                .child(div().flex().gap_2()
                    .child(jump::field(jump.as_ref().filter(|_| dirty), MainSection::PasteSequences,
                        7, TargetKind::Button, view.playback_cancel_focus.clone(),
                        Button::new("settings-paste-cancel").label("Cancel changes")
                        .track_focus(&view.playback_cancel_focus)
                        .disabled(busy || !dirty)
                        .on_click(cx.listener(|view, _, window, cx| {
                            if view.control_current(&view.mount, window, cx)
                                && let (Some(draft), Some(baseline)) = (&mut view.draft, &view.baseline)
                            {
                                draft.paste_keep_visible = baseline.paste_keep_visible;
                                draft.paste_escape = baseline.paste_escape;
                                draft.set_playback_chords(baseline.playback_chords());
                                view.playback_chord_controls = None;
                                view.status = None;
                                cx.notify();
                            }
                        })), cx)))
        })
    }
}

#[derive(IntoElement)]
pub(super) struct NotesSettings {
    pub owner: Entity<ActionsSettings>,
}

impl RenderOnce for NotesSettings {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |view, cx| {
            let Some(draft) = view.draft.as_ref() else {
                return div().p_2().child(view.status.clone().unwrap_or_else(|| "Reading Notes Settings…".into()));
            };
            let save_on_close = draft.note_save_on_close;
            let confirm_discard = draft.note_confirm_discard;
            let always_overwrite = draft.note_always_overwrite;
            let enabled = draft.note_images_as_links;
            let rich_markdown = draft.note_rich_markdown;
            let split_view = draft.note_split_view;
            let task_lists = draft.note_task_lists;
            let interactive_checkboxes = draft.note_interactive_checkboxes;
            let collapsible_sections = draft.note_collapsible_sections;
            let remember_collapsed_sections = draft.note_remember_collapsed_sections;
            let callouts = draft.note_callouts;
            let backlinks = draft.note_backlinks;
            let aliases = draft.note_aliases;
            let templates = draft.note_templates;
            let outline_enabled = draft.note_outline_enabled;
            let outline_default = draft.note_outline_default_open;
            let outline_depth = draft.note_outline_depth.clone();
            let show_details = draft.note_show_details;
            let limit = draft.note_more_limit.clone();
            let width = draft.note_panel_width.clone();
            let height = draft.note_panel_height.clone();
            let external_open = draft.note_external_open;
            let dirty = view.baseline.as_ref().is_some_and(|base| resolve_outline_depth(&base.note_outline_depth, &outline_depth).is_err()
                || !same_note_number::<usize>(&base.note_more_limit, &limit)
                || !same_note_number::<f32>(&base.note_panel_width, &width)
                || !same_note_number::<f32>(&base.note_panel_height, &height)
                || base.changes(draft).iter().any(|change| is_note_field(change.field)));
            let selected = draft.note_default_view_mode;
            let default_view_mode = view.note_view_mode_select(selected, split_view, window, cx);
            let outline_depth = view.outline_depth_input(outline_depth, window, cx);
            let external_selection = view.note_external_open_select(external_open, window, cx);
            let limit_input = view.note_number_input(0, limit, window, cx);
            let width_input = view.note_number_input(1, width, window, cx);
            let height_input = view.note_number_input(2, height, window, cx);
            // A replacement render or host must never inherit old row geometry.
            view.note_rows = Default::default();
            div().p_2().flex().flex_col().gap_2()
                .child(div().child("Notes / Markdown"))
                .child(section_checkbox(view, Field::NoteRichMarkdownEnabled, "notes-markdown",
                    "Enable rich Markdown", rich_markdown, cx))
                .child(section_checkbox(view, Field::NoteTaskListsEnabled, "notes-task-lists",
                    "Enable task lists", task_lists, cx))
                .child(section_checkbox(view, Field::NoteInteractiveCheckboxesEnabled, "notes-interactive-checkboxes",
                    "Enable interactive checkboxes", interactive_checkboxes, cx))
                .child(section_checkbox(view, Field::NoteCollapsibleSectionsEnabled, "notes-collapsible-sections",
                    "Enable collapsible sections", collapsible_sections, cx))
                .child(section_checkbox(view, Field::NoteOutlineSidebarEnabled, "notes-outline-sidebar",
                    "Enable outline sidebar", outline_enabled, cx))
                .child(div().pl_4().child(section_checkbox(view, Field::NoteOutlineSidebarDefaultOpen, "notes-outline-default-open",
                    "Open outline sidebar by default", outline_default, cx)))
                .child(section_checkbox(view, Field::NoteSplitViewEnabled, "notes-split-view",
                    "Enable split view", split_view, cx))
                .child(view.measure_note_row(default_view_mode.focus_handle(cx), div().flex().items_center().gap_2())
                    .child(Select::new(&default_view_mode).id("notes-default-view-mode")
                        .accessibility_label("Default view mode").w(px(120.)).disabled(view.busy()))
                    .child(Label::new("Default view mode")))
                .child(section_checkbox(view, Field::NoteCalloutsEnabled, "notes-callouts",
                    "Enable callouts", callouts, cx))
                .child(section_checkbox(view, Field::NoteBacklinksEnabled, "notes-backlinks",
                    "Enable backlinks", backlinks, cx))
                .child(section_checkbox(view, Field::NoteAliasesEnabled, "notes-aliases",
                    "Enable aliases", aliases, cx))
                .child(section_checkbox(view, Field::NoteTemplatesEnabled, "notes-templates",
                    "Enable templates", templates, cx))
                .child(section_checkbox(view, Field::NoteCollapsedSectionsPersist, "notes-remember-collapsed-sections",
                    "Remember collapsed sections", remember_collapsed_sections, cx))
                .child(view.render_outline_depth(&outline_depth, cx))
                .child(Label::new("Legacy note options").font_weight(FontWeight::SEMIBOLD))
                .child(section_checkbox(view, Field::NoteSaveOnClose, "notes.save_on_close",
                    "Save note on close (Esc)", save_on_close, cx))
                .child(section_checkbox(view, Field::NoteConfirmDiscard, "notes.confirm_discard",
                    "Confirm before discarding unsaved note changes", confirm_discard, cx))
                .child(section_checkbox(view, Field::NoteAlwaysOverwrite, "notes.always_overwrite",
                    "Always overwrite existing notes", always_overwrite, cx))
                .child(section_checkbox(view, Field::NoteImagesAsLinks, "notes-images-as-links",
                    "Display images as links", enabled, cx))
                .child(section_checkbox(view, Field::NoteShowDetails, "notes.show_details",
                    "Show note details by default", show_details, cx))
                .child(view.measure_note_row(limit_input.focus_handle(cx), div().flex().items_center().gap_2())
                    .child(Label::new("Tag/link preview limit"))
                    .child(div().w(px(96.)).child(Input::new(&limit_input).aria_label("Tag/link preview limit"))))
                .child(div().flex().flex_wrap().items_center().gap_2()
                    .child(view.measure_note_row(width_input.focus_handle(cx), div().flex().items_center().gap_2())
                        .child(Label::new("Note panel W"))
                        .child(div().w(px(96.)).child(Input::new(&width_input).aria_label("Note panel width"))))
                    .child(view.measure_note_row(height_input.focus_handle(cx), div().flex().items_center().gap_2())
                        .child(Label::new("H"))
                        .child(div().w(px(96.)).child(Input::new(&height_input).aria_label("Note panel height")))))
                .when(external_open.is_none(), |panel| panel.child(Label::new(
                    "Stored Notes options are malformed; the original value is preserved.")
                    .text_color(rgb(0xcd9146))))
                .child(view.measure_note_row(external_selection.focus_handle(cx), div().flex().items_center().gap_2())
                    .child(Select::new(&external_selection).id("plugin.notes.external_open")
                        .accessibility_label("Open externally").w(px(120.)).disabled(view.busy() || external_open.is_none()))
                    .child(Label::new("Open externally")))
                .child(Button::new("settings-notes-save").label("Save Notes Settings").small()
                    .disabled(view.busy() || !dirty)
                    .on_click(cx.listener(|view, _, window, cx| view.save(SaveSection::Notes, window, cx))))
                .children(view.status.clone().map(|message| div().child(message)))
        })
    }
}

#[derive(IntoElement)]
pub(super) struct PastePlaybackSave {
    pub owner: Entity<ActionsSettings>,
}

impl RenderOnce for PastePlaybackSave {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.owner.update(app, |view, cx| {
            let dirty = view.baseline.as_ref().zip(view.draft.as_ref())
                .is_some_and(|(base, draft)| base.paste_keep_visible != draft.paste_keep_visible || base.paste_escape != draft.paste_escape
                    || base.playback_chords() != draft.playback_chords());
            let jump = view.root.upgrade().and_then(|root| root.read(cx).settings_editor.panel_jump())
                .filter(|_| !view.busy() && dirty && view.mount.is_current());
            let button = Button::new("settings-paste-save")
                .track_focus(&view.playback_save_focus)
                .label(if view.playback_edit_pending || view.pending.as_ref().is_some_and(|(_, changes)| {
                    changes.iter().any(|change| is_playback_field(change.field))
                }) { "Saving…" } else { "Save Playback Settings" })
                .small()
                .disabled(view.busy() || !dirty)
                .on_click(cx.listener(|view, _, window, cx| view.save(SaveSection::Playback, window, cx)));
            jump::field(jump.as_ref(), MainSection::PasteSequences, 8, TargetKind::Button,
                view.playback_save_focus.clone(), button, cx)
        })
    }
}

impl ActionsSettings {
    fn control_current(&self, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy() || !self.mount.matches(mount) || window.has_active_dialog(cx) || !window.is_window_active() {
            return false;
        }
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            !root.restart_admission.is_fenced()
                && root.settings_actions.as_ref().is_some_and(|owner| owner.entity_id() == cx.entity_id())
                && root.settings_interaction_current(window, cx)
                && root.settings_editor.shell_receipt().is_some_and(|shell| {
                    root.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
                })
        })
    }
}

impl RootWindow {
    pub(super) fn open_actions_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_actions.is_some() {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let host = self.settings_editor.host_owner();
        let view = cx.new(|cx| ActionsSettings::new(root, host, window, cx));
        self.settings_actions = Some(view.clone());
        let path = self.settings_path.clone();
        let workers = self.settings_save_workers.clone();
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        view.update(cx, |view, cx| view.read(path, workers, permit, revision, window, cx));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn settings_conditional_feedback_resolves_only_disabled_duration_and_timer_fields() {
        use super::{feedback_search_focus as resolve, settings_navigation::Target::*};
        for target in [Duration, DurationValue] {
            assert_eq!(resolve(target, false, true), Toasts);
            assert_eq!(resolve(target, true, true), target);
        }
        assert_eq!(resolve(TimerRefresh, false, true), DisableTimerUpdates);
        assert_eq!(resolve(TimerRefresh, false, false), TimerRefresh);
        assert_eq!(resolve(NoteExternalOpen, false, true), NoteExternalOpen);
    }

    #[test]
    fn playback_jump_excludes_readonly_chords_without_renumbering_cancel() {
        use super::playback_shortcut_slots;
        assert_eq!(playback_shortcut_slots(0, false, false), (Some(1), None));
        assert_eq!(playback_shortcut_slots(0, false, true), (Some(1), Some(2)));
        assert_eq!(playback_shortcut_slots(1, false, false), (Some(3), None));
        assert_eq!(playback_shortcut_slots(1, false, true), (Some(3), Some(4)));
        for index in 0..2 {
            assert_eq!(playback_shortcut_slots(index, true, true), (None, None));
        }
    }

    #[test]
    fn actions_fallback_offsets_count_optional_rows_without_splitting_wrapped_controls() {
        use super::action_optional_rows;
        assert_eq!(action_optional_rows(false, false), (0, 0));
        assert_eq!(action_optional_rows(true, false), (1, 1));
        assert_eq!(action_optional_rows(false, true), (0, 2));
        assert_eq!(action_optional_rows(true, true), (1, 3));
    }

    #[test]
    fn actions_jump_distinguishes_duration_controls_and_skips_disabled_fields() {
        use super::{action_jump_kind, TargetKind};
        for slot in [1, 2, 3, 4, 5, 6, 9, 10, 12] {
            assert_eq!(action_jump_kind(slot, false, true), Some(TargetKind::Checkbox));
        }
        assert_eq!(action_jump_kind(7, false, false), Some(TargetKind::Slider));
        assert_eq!(action_jump_kind(8, false, false), Some(TargetKind::TextEntry));
        assert_eq!(action_jump_kind(11, false, false), Some(TargetKind::ComboBox));
        assert_eq!(action_jump_kind(13, false, true), None);
        assert_eq!(action_jump_kind(13, false, false), Some(TargetKind::TextEntry));
        for slot in 1..=13 {
            assert!(action_jump_kind(slot, false, false).is_some());
            assert!(action_jump_kind(slot, true, false).is_none());
        }
        assert_eq!(action_jump_kind(14, false, false), None);
    }

    #[test]
    fn clipboard_modify_jump_orders_configuration_before_preferences_and_skips_busy() {
        use super::{clipboard_jump_kind, TargetKind};
        for slot in 1..=6 {
            assert_eq!(clipboard_jump_kind(slot, false), Some(TargetKind::Button));
        }
        for slot in [7, 15] {
            assert_eq!(clipboard_jump_kind(slot, false), Some(TargetKind::Checkbox));
        }
        for slot in 8..=14 {
            assert_eq!(clipboard_jump_kind(slot, false), Some(TargetKind::TextEntry));
        }
        for slot in 1..=15 {
            assert_eq!(clipboard_jump_kind(slot, true), None);
        }
    }

    #[test]
    fn clipboard_layout_input_accepts_stock_bounds() {
        for (index, min, max) in [
            (0, "320", "2400"),
            (1, "240", "1600"),
            (2, "80", "500"),
            (3, "0.1", "0.9"),
        ] {
            assert!(super::clipboard_layout_number(index, min).is_ok());
            assert!(super::clipboard_layout_number(index, max).is_ok());
            for invalid in ["", "NaN", "inf", "-1", "99999"] {
                assert!(super::clipboard_layout_number(index, invalid).is_err());
            }
        }
    }

    use super::{
        Values, ack_matches, acknowledged_confirmation_policy, acknowledged_escape_preference,
        apply_if_acknowledged, playback_binding_status, resolve_duration,
    };
    use multi_launcher::settings::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
        ScopedSettingsAcknowledgement, Settings,
    };

    #[test]
    fn clipboard_modify_management_drafts_preserve_text_and_require_a_complete_footer_ack() {
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let baseline = Values::from_settings(&settings);
        assert_eq!(baseline.clipboard_management, ["", "", "name"]);
        assert!(baseline.clipboard_ascending);
        let mut draft = baseline.clone();
        draft.clipboard_management = ["  東  ".into(), "β".into(), String::new()];
        draft.clipboard_ascending = false;
        draft.clear = !baseline.clear;
        let changes = draft.footer_changes(
            &baseline, &baseline.duration.to_string(), &baseline.timer_refresh.to_string(),
        ).unwrap();
        assert_eq!(changes.len(), 5);
        assert!(changes.iter().any(|change| change.field == Field::ClearQueryAfterRun));
        for (index, field) in super::CLIPBOARD_MANAGEMENT_FIELDS.into_iter().enumerate() {
            let change = changes.iter().find(|change| change.field == field).unwrap();
            assert_eq!(change.baseline, Value::OptionalText(Some(baseline.clipboard_management[index].clone())));
            assert_eq!(change.desired, Value::OptionalText(Some(draft.clipboard_management[index].clone())));
        }
        let mut preferences = multi_launcher::settings::ClipboardModifyPluginSettings::default();
        let mut ack = ScopedSettingsAcknowledgement {
            values: changes.iter().map(|change| (change.field, change.desired.clone())).collect(),
            persisted: true,
        };
        let omitted = ack.values.pop().unwrap();
        super::apply_clipboard_preferences(&mut preferences, &changes, &ack);
        assert!(preferences.management_sort_ascending);
        assert_eq!(preferences.template_filter, "");
        assert_eq!(preferences.management_sort_field, "name");
        ack.values.push(omitted);
        super::apply_clipboard_preferences(&mut preferences, &changes, &ack);
        assert_eq!(preferences.template_filter, "  東  ");
        assert_eq!(preferences.pipeline_filter, "β");
        assert_eq!(preferences.management_sort_field, "");
        assert!(!preferences.management_sort_ascending);
        assert!(baseline.changes(&baseline).is_empty());
    }

    #[test]
    fn clipboard_modify_draft_survives_scoped_actions_save_until_main_save() {
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let baseline = Values::from_settings(&settings);
        let mut draft = baseline.clone();
        draft.clear = !baseline.clear;
        draft.clipboard_hide = !baseline.clipboard_hide;
        draft.clipboard_ascending = !baseline.clipboard_ascending;
        draft.clipboard_layout[0] = "invalid".into();
        draft.clipboard_management[1] = "filter".into();
        let mut scoped = draft.clone();
        scoped.exclude_clipboard_draft(&baseline);
        let changes = baseline.changes(&scoped);
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].field, Field::ClearQueryAfterRun);
        let save = |draft: &mut Values| draft.footer_changes(
            &scoped, &scoped.duration.to_string(), &scoped.timer_refresh.to_string(),
        );
        assert!(save(&mut draft).is_err());
        draft.clipboard_layout[0] = scoped.clipboard_layout[0].clone();
        let pending = save(&mut draft).unwrap();
        assert_eq!(pending.len(), 3);
        assert!(pending.iter().all(|change| matches!(change.field,
            Field::ClipboardModifyHideAfterApply | Field::ClipboardModifyManagementSortAscending
            | Field::ClipboardModifyPipelineFilter)));
    }

    #[test]
    fn settings_footer_batches_actions_playback_and_notes_with_one_exact_ack() {
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let baseline = Values::from_settings(&settings);
        let mut draft = baseline.clone();
        draft.clear = !draft.clear;
        draft.paste_escape = !draft.paste_escape;
        draft.note_aliases = !draft.note_aliases;
        draft.clipboard_layout[0] = if baseline.clipboard_layout[0] == "820" { "810" } else { "820" }.into();
        let changes = draft.footer_changes(
            &baseline, &baseline.duration.to_string(), &baseline.timer_refresh.to_string(),
        ).unwrap();
        assert_eq!(changes.len(), 4);
        for field in [Field::ClearQueryAfterRun, Field::PasteSequencesEscapeCancelEnabled,
            Field::NoteAliasesEnabled, Field::ClipboardModifyWidth]
        {
            assert!(changes.iter().any(|change| change.field == field));
        }
        let mut ack = ScopedSettingsAcknowledgement {
            values: changes.iter().map(|change| (change.field, change.desired.clone())).collect(),
            persisted: true,
        };
        assert!(ack_matches(&changes, &ack));
        assert_eq!(acknowledged_escape_preference(&changes, &ack), Some(draft.paste_escape));
        ack.values.pop();
        assert!(!ack_matches(&changes, &ack));
        assert_eq!(acknowledged_escape_preference(&changes, &ack), None);
    }

    #[test]
    fn settings_footer_rejects_invalid_hidden_fields_and_invalid_shortcuts_before_dispatch() {
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let baseline = Values::from_settings(&settings);
        let mut draft = baseline.clone();
        draft.preserve = !draft.preserve;
        draft.toasts = true;
        draft.disable_timer_updates = false;
        let validate = |draft: &mut Values| draft.footer_changes(&baseline, "1.5", "0.5");
        for invalid in [&mut draft.note_more_limit, &mut draft.note_panel_width,
            &mut draft.note_outline_depth, &mut draft.clipboard_layout[2]]
        {
            *invalid = "invalid".into();
        }
        assert!(validate(&mut draft).is_err());
        draft.clipboard_layout = baseline.clipboard_layout.clone();
        assert!(validate(&mut draft).is_err());
        draft.note_more_limit = baseline.note_more_limit.clone();
        assert!(validate(&mut draft).is_err());
        draft.note_panel_width = baseline.note_panel_width.clone();
        assert!(validate(&mut draft).is_err());
        draft.note_outline_depth = baseline.note_outline_depth.clone();
        assert!(draft.footer_changes(&baseline, "NaN", "0.5").is_err());
        assert!(draft.footer_changes(&baseline, "1.5", "0.0").is_err());
        assert!(validate(&mut draft).is_ok());
        for chords in [[Some("NotARealKey".into()), None], [Some("F12".into()), Some("F12".into())]] {
            draft.set_playback_chords(chords);
            assert!(validate(&mut draft).is_err());
        }
    }

    #[test]
    fn settings_footer_playback_chord_only_uses_raw_baseline_and_normalized_replacement() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
        let (settings, opened) = Settings::read_current_with_playback_chords(&path).unwrap();
        let baseline = Values::from_settings(&settings);
        let mut draft = baseline.clone();
        draft.set_playback_chords([Some("  ".into()), Some(" F12 ".into())]);
        let changes = draft.footer_changes(
            &baseline, &baseline.duration.to_string(), &baseline.timer_refresh.to_string(),
        ).unwrap();
        assert!(changes.is_empty());
        assert_eq!(draft.playback_chords(), [None, Some("F12".into())]);
        assert!(super::footer_playback(&baseline, &draft, None).is_err());
        let planned = super::footer_playback(&baseline, &draft, Some(&opened));
        if cfg!(windows) {
            let (before, expected) = planned.unwrap().unwrap();
            assert_eq!(before, opened.unwrap());
            assert_eq!(expected, before.replacement(draft.playback_chords()).unwrap());
            assert!(super::footer_playback(&baseline, &draft, Some(&Ok(expected))).is_err());
        } else {
            assert!(planned.is_err());
        }
        assert!(super::footer_playback(&baseline, &baseline, None).unwrap().is_none());
    }

    #[test]
    fn settings_footer_preserves_independent_pad_adoption_unless_reserved() {
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let baseline = Values::from_settings(&settings);
        let mut desired = baseline.clone();
        desired.clear = !desired.clear;
        let mut current = baseline.clone();
        current.remember_pad_source = !baseline.remember_pad_source;
        let changes = baseline.changes(&desired);
        let saved = super::footer_saved_values(&current, desired.clone(), &changes);
        assert_eq!(saved.remember_pad_source, current.remember_pad_source);
        assert_eq!(saved.clear, desired.clear);
        desired.remember_pad_source = !baseline.remember_pad_source;
        let changes = baseline.changes(&desired);
        assert_eq!(super::footer_saved_values(&baseline, desired.clone(), &changes), desired);
    }

    #[test]
    fn actions_compact_reveal_accounts_for_both_scroll_offsets() {
        use super::{Bounds, point, px, reveal_action_row, settings_navigation::reveal_control_offset, size};
        let rect = |top, height| Bounds::new(point(px(0.), px(top)), size(px(360.), px(height)));
        let outer = rect(90., 74.);
        let inner = rect(122., 350.);
        for (top, old, expected) in [
            (260., 0., 0.),     // Visible inside Actions, clipped by the footer.
            (540., 0., -253.),  // Below both viewports.
            (10., -300., -23.), // Above both viewports after manual scrolling.
        ] {
            let (next, row) = reveal_action_row(inner, rect(top, 20.), px(old), px(400.));
            assert_eq!(next, px(expected));
            assert!(row.top() >= inner.top() && row.bottom() <= inner.bottom());
            let offset = reveal_control_offset(outer, row, px(-100.), px(900.));
            let delta = offset + px(100.);
            assert!(row.top() + delta >= outer.top() && row.bottom() + delta <= outer.bottom());
        }
    }

    #[test]
    fn actions_footer_shows_only_its_own_feedback() {
        use super::{SaveSection, actions_footer_status};
        assert_eq!(actions_footer_status(SaveSection::Actions, Some("Settings saved.")), Some("Settings saved."));
        assert_eq!(actions_footer_status(SaveSection::Actions, None), None);
        for section in [SaveSection::Playback, SaveSection::Notes] {
            assert_eq!(actions_footer_status(section, Some("No changes to save.")), None);
        }
    }

    #[test]
    fn debug_logging_is_an_actions_draft_and_requires_the_requested_acknowledgement() {
        let baseline = Values::from_settings(&Settings::default());
        let mut draft = baseline.clone();
        draft.debug_logging = !baseline.debug_logging;
        let changes = baseline.changes(&draft);
        assert_eq!(changes, vec![Change {
            field: Field::DebugLogging,
            baseline: Value::Bool(baseline.debug_logging),
            desired: Value::Bool(draft.debug_logging),
        }]);
        assert!(!super::is_note_field(changes[0].field));
        assert!(!super::is_playback_field(changes[0].field));
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::DebugLogging, Value::Bool(baseline.debug_logging))], persisted: true,
        };
        assert!(!ack_matches(&changes, &ack));
        ack.values[0].1 = Value::Bool(draft.debug_logging);
        assert!(ack_matches(&changes, &ack));
        let restart = super::RestartDraft {
            baseline: Some(baseline.clone()), draft: Some(draft),
            duration_text: baseline.duration.to_string(), timer_text: baseline.timer_refresh.to_string(), busy: false,
        };
        assert!(restart.dirty());
    }

    #[test]
    fn toast_duration_edit_is_separate_from_debug_logging() {
        let baseline = Values::from_settings(&Settings::default());
        let mut draft = baseline.clone();
        draft.duration = 3.25;
        let changes = baseline.changes(&draft);
        assert_eq!(changes, vec![Change {
            field: Field::ToastDuration,
            baseline: Value::Float(baseline.duration),
            desired: Value::Float(3.25),
        }]);
        assert_eq!(resolve_duration("3.25", baseline.duration, true), Ok(3.25));
        assert!(resolve_duration("5.01", baseline.duration, true).is_err());
    }

    #[test]
    fn actions_headings_have_distinct_accessibility_ids_at_the_shared_label_call_site() {
        let mut ids = std::collections::HashSet::new();
        for (id, label) in super::ACTION_HEADINGS {
            assert!(ids.insert(super::ElementId::from(id)), "duplicate heading ID for {label}");
        }
    }

    #[test]
    fn actions_clipboard_layout_has_distinct_accessible_labels_and_editors() {
        let mut ids = std::collections::HashSet::new();
        for index in 0..super::CLIPBOARD_LAYOUT_FIELDS.len() {
            for id in super::clipboard_layout_ids(index) {
                assert!(ids.insert(id));
            }
        }
    }

    #[test]
    fn pad_remember_source_only_changes_the_checked_actions_leaf() {
        use super::{RestartDraft, pad_preference_change};
        let before = Values::from_settings(&Settings::default());
        assert!(!before.remember_pad_source);
        let mut after = before.clone();
        after.remember_pad_source = true;
        let changes = before.changes(&after);
        assert_eq!(changes.len(), 1);
        assert_eq!(pad_preference_change(&changes), Some(true));
        assert_eq!(pad_preference_change(&after.changes(&before)), Some(false));
        assert!(!super::is_note_field(changes[0].field));
        assert!(!super::is_playback_field(changes[0].field));
        let mut draft = RestartDraft {
            baseline: Some(before.clone()), draft: Some(after.clone()),
            duration_text: before.duration.to_string(), busy: false,
            timer_text: before.timer_refresh.to_string(),
        };
        assert!(draft.dirty());
        draft.draft = draft.baseline.clone();
        assert!(!draft.dirty());
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::CalculationPadRememberSource, Value::Bool(true))], persisted: true,
        };
        assert!(ack_matches(&changes, &ack));
        ack.values[0].1 = Value::Bool(false);
        assert!(!ack_matches(&changes, &ack));
        after.preserve = !before.preserve;
        assert!(!ack_matches(&before.changes(&after), &ack));
        after.remember_pad_source = false;
        assert_eq!(pad_preference_change(&before.changes(&after)), None);
    }

    #[test]
    fn pad_remember_source_config_adoption_does_not_replace_edited_settings() {
        let mut baseline = Values::from_settings(&Settings::default());
        let mut draft = baseline.clone();
        draft.hide = !baseline.hide;
        super::reconcile_pad_preference(&mut baseline, &mut draft, true);
        assert!(baseline.remember_pad_source && draft.remember_pad_source);
        assert_eq!(baseline.changes(&draft).len(), 1);
        draft.remember_pad_source = false;
        super::reconcile_pad_preference(&mut baseline, &mut draft, true);
        assert!(baseline.remember_pad_source && !draft.remember_pad_source);
        super::reconcile_pad_preference(&mut baseline, &mut draft, false);
        assert!(!baseline.remember_pad_source && !draft.remember_pad_source);
        assert_eq!(super::pad_preference_change(&baseline.changes(&draft)), None);
        draft.remember_pad_source = true;
        let changes = baseline.changes(&draft);
        assert_eq!(super::pad_preference_change(&changes), Some(true));
        assert!(changes.iter().any(|change| change.field == Field::CalculationPadRememberSource
            && change.baseline == Value::Bool(false) && change.desired == Value::Bool(true)));
        assert_ne!(baseline.hide, draft.hide);
    }

    #[test]
    fn clipboard_open_requires_the_issuing_settings_and_section_mounts() {
        use super::{ClipboardOpenOrigin, settings_editor::SettingsEditorState, utility_mount,
            ForegroundIdentity, NativeWindow, WindowId};
        let mut shell = SettingsEditorState::default();
        let window = WindowId::from(7);
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 11, process_id: 12, thread_id: 13 } };
        shell.attach(window, native);
        let section = gpui_kit::EntityId::from(99);
        let owner = utility_mount::MountOwner::default();
        let issue = |shell: &SettingsEditorState| {
            let mount = owner.attach();
            let host = shell.host_owner();
            let operation = host.operation(section, mount.clone(), 1, 21, window).unwrap();
            ClipboardOpenOrigin { operation, host, mount, section, attempt: 1, disclosure: shell.disclosure_revision() }
        };
        let first = issue(&shell);
        assert!(first.lease_current());
        let second = issue(&shell);
        assert!(!first.lease_current());
        assert!(second.lease_current());
        shell.retire();
        shell.attach(window, native);
        assert!(!second.lease_current());
    }

    #[test]
    fn clipboard_factory_reset_cancel_and_stale_buttons_never_authorize_a_write() {
        use super::{ClipboardResetReview, ResetDecision, run_clipboard_configuration,
            settings_editor::SettingsEditorState, utility_mount, ForegroundIdentity, NativeWindow, WindowId};
        use multi_launcher::clipboard_modify::{
            defaults::default_catalog, runtime::ClipboardModifyRuntime, store::CheckedCatalogRead,
        };
        use std::sync::{Arc, RwLock};
        let directory = tempfile::tempdir().unwrap();
        let shared = Arc::new(RwLock::new(Arc::new(default_catalog())));
        let (runtime, _) = ClipboardModifyRuntime::new(&directory.path().join("settings.json"), shared);
        let path = runtime.store.path.clone();
        std::fs::write(&path, b"configuration to recover").unwrap();
        let mut shell = SettingsEditorState::default();
        let window = WindowId::from(7);
        shell.attach(window, NativeWindow { identity: ForegroundIdentity {
            hwnd: 11, process_id: 12, thread_id: 13,
        }});
        let section = gpui_kit::EntityId::from(99);
        let mount = utility_mount::MountOwner::default().attach();
        let review = |attempt| Arc::new(ClipboardResetReview {
            operation: shell.host_owner().operation(section, mount.clone(), attempt, 21, window).unwrap(),
            attempt,
            disclosure: shell.disclosure_revision(),
            path: path.clone(),
            catalog: runtime.catalog_snapshot(),
        });
        let first = review(1);
        let mut pending = Some(first.clone());
        assert!(ClipboardResetReview::take(&mut pending, &first, ResetDecision::Cancel).is_none());
        assert!(pending.is_none());
        let second = review(2);
        pending = Some(second.clone());
        for decision in [ResetDecision::Cancel, ResetDecision::Confirm] {
            assert!(ClipboardResetReview::take(&mut pending, &first, decision).is_none());
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"configuration to recover");
        assert!(!std::fs::read_dir(directory.path()).unwrap()
            .any(|entry| entry.unwrap().file_name().to_string_lossy().contains("factory-reset")));
        let accepted = ClipboardResetReview::take(&mut pending, &second, ResetDecision::Confirm).unwrap();
        assert!(ClipboardResetReview::take(&mut pending, &second, ResetDecision::Confirm).is_none());
        let current = || accepted.operation.host_current(&shell.host_owner(), section, &mount, 2, window);
        let CheckedCatalogRead::Loaded(catalog) =
            run_clipboard_configuration(&runtime.store, Some(&accepted), &current).unwrap()
        else { panic!("expected admitted reset") };
        assert!(super::clipboard_modify_startup::catalog_is_current(&runtime, &catalog));
        assert!(!super::clipboard_modify_startup::catalog_is_current(&runtime, &first.catalog));
        let expired = review(3);
        shell.retire();
        assert!(matches!(run_clipboard_configuration(&runtime.store, Some(&expired), &|| {
            expired.operation.host_current(&shell.host_owner(), section, &mount, 3, window)
        }).unwrap(), CheckedCatalogRead::Superseded));
        assert!(super::clipboard_modify_startup::catalog_is_current(&runtime, &catalog));
    }

    #[test]
    fn live_actions_change_only_after_exact_acknowledgement() {
        let mut settings = super::external_launch::Settings {
            preserve_command: false,
            clear_query_after_run: false,
            hide_after_run: false,
            history_limit: 10,
            enable_toasts: true,
            show_error_toasts: true,
            show_inline_errors: true,
            toast_duration: 2.0,
            clipboard_modify_hide_after_apply: true,
        };
        let changes = vec![Change {
            field: Field::HideAfterRun,
            baseline: Value::Bool(false),
            desired: Value::Bool(true),
        }];
        let wrong = ScopedSettingsAcknowledgement {
            values: vec![(Field::HideAfterRun, Value::Bool(false))],
            persisted: true,
        };
        assert!(!ack_matches(&changes, &wrong));
        assert!(!apply_if_acknowledged(&mut settings, &changes, &wrong));
        assert!(!settings.hide_after_run);
        let right = ScopedSettingsAcknowledgement {
            values: vec![(Field::HideAfterRun, Value::Bool(true))],
            persisted: true,
        };
        assert!(ack_matches(&changes, &right));
        assert!(apply_if_acknowledged(&mut settings, &changes, &right));
        assert!(settings.hide_after_run);
        assert!(settings.enable_toasts);
    }

    #[test]
    fn preserve_command_requires_exact_ack_before_live_adoption() {
        let mut settings = super::external_launch::Settings {
            preserve_command: false, clear_query_after_run: false, hide_after_run: false,
            history_limit: 10, enable_toasts: true, show_error_toasts: true,
            show_inline_errors: true, toast_duration: 2.0, clipboard_modify_hide_after_apply: true,
        };
        let changes = vec![Change { field: Field::PreserveCommand, baseline: Value::Bool(false), desired: Value::Bool(true) }];
        let wrong = ScopedSettingsAcknowledgement { values: vec![(Field::PreserveCommand, Value::Bool(false))], persisted: true };
        assert!(!apply_if_acknowledged(&mut settings, &changes, &wrong)); assert!(!settings.preserve_command);
        let right = ScopedSettingsAcknowledgement { values: vec![(Field::PreserveCommand, Value::Bool(true))], persisted: true };
        assert!(apply_if_acknowledged(&mut settings, &changes, &right)); assert!(settings.preserve_command);
        let disable = vec![Change { field: Field::PreserveCommand, baseline: Value::Bool(true), desired: Value::Bool(false) }];
        let ack = ScopedSettingsAcknowledgement { values: vec![(Field::PreserveCommand, Value::Bool(false))], persisted: true };
        assert!(apply_if_acknowledged(&mut settings, &disable, &ack)); assert!(!settings.preserve_command);
    }

    #[test]
    fn destructive_confirmation_uses_only_exact_scoped_save_acknowledgement() {
        let baseline = Values::from_settings(&multi_launcher::settings::Settings::default());
        let mut desired = baseline.clone();
        desired.require_confirm_destructive = false;
        let changes = baseline.changes(&desired);
        assert_eq!(
            changes,
            vec![Change {
                field: Field::RequireConfirmDestructive,
                baseline: Value::Bool(true),
                desired: Value::Bool(false),
            }]
        );

        let stale = ScopedSettingsAcknowledgement {
            values: vec![(Field::RequireConfirmDestructive, Value::Bool(true))],
            persisted: true,
        };
        let mut live_policy = true;
        if let Some(value) = acknowledged_confirmation_policy(&changes, &stale) {
            live_policy = value;
        }
        assert!(live_policy);

        let exact = ScopedSettingsAcknowledgement {
            values: vec![(Field::RequireConfirmDestructive, Value::Bool(false))],
            persisted: true,
        };
        if let Some(value) = acknowledged_confirmation_policy(&changes, &exact) {
            live_policy = value;
        }
        assert!(!live_policy);

        let mut enabled_baseline = baseline;
        enabled_baseline.require_confirm_destructive = false;
        let mut enabled_desired = enabled_baseline.clone();
        enabled_desired.require_confirm_destructive = true;
        let enable = enabled_baseline.changes(&enabled_desired);
        assert_eq!(
            enable,
            vec![Change {
                field: Field::RequireConfirmDestructive,
                baseline: Value::Bool(false),
                desired: Value::Bool(true),
            }]
        );
        let ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::RequireConfirmDestructive, Value::Bool(true))],
            persisted: true,
        };
        assert_eq!(acknowledged_confirmation_policy(&enable, &ack), Some(true));
    }

    #[test]
    fn clipboard_visibility_requires_exact_ack_before_live_adoption() {
        let mut settings = super::external_launch::Settings {
            preserve_command: false, clear_query_after_run: false, hide_after_run: false,
            history_limit: 10, enable_toasts: true, show_error_toasts: true,
            show_inline_errors: true, toast_duration: 2.0, clipboard_modify_hide_after_apply: true,
        };
        let changes = vec![Change { field: Field::ClipboardModifyHideAfterApply, baseline: Value::Bool(true), desired: Value::Bool(false) }];
        let wrong = ScopedSettingsAcknowledgement { values: vec![(Field::ClipboardModifyHideAfterApply, Value::Bool(true))], persisted: true };
        assert!(!apply_if_acknowledged(&mut settings, &changes, &wrong));
        assert!(settings.clipboard_modify_hide_after_apply);
        let right = ScopedSettingsAcknowledgement { values: vec![(Field::ClipboardModifyHideAfterApply, Value::Bool(false))], persisted: true };
        assert!(apply_if_acknowledged(&mut settings, &changes, &right));
        assert!(!settings.clipboard_modify_hide_after_apply);
    }

    #[test]
    fn paste_escape_preference_only_updates_from_a_persisted_exact_ack() {
        let baseline = Values::from_settings(&Settings::default());
        let mut desired = baseline.clone();
        desired.paste_escape = !baseline.paste_escape;
        let field = Field::PasteSequencesEscapeCancelEnabled;
        let changes = baseline.changes(&desired);
        assert_eq!(changes, [Change { field, baseline: Value::Bool(baseline.paste_escape), desired: Value::Bool(desired.paste_escape) }]);
        let mut ack = ScopedSettingsAcknowledgement { values: vec![(field, Value::Bool(desired.paste_escape))], persisted: false };
        assert_eq!(acknowledged_escape_preference(&changes, &ack), None);
        assert!(super::escape_ack_requires_restart(&changes, &ack));
        ack.persisted = true;
        assert_eq!(acknowledged_escape_preference(&changes, &ack), Some(desired.paste_escape));
        assert!(!super::escape_ack_requires_restart(&changes, &ack));
        ack.values[0].1 = Value::Bool(baseline.paste_escape);
        assert_eq!(acknowledged_escape_preference(&changes, &ack), None);
    }

    #[test]
    fn paste_playback_settings_focus_respects_the_requested_control_and_current_host() {
        use super::{playback_focus_input, settings_navigation::Target::*};
        for (toggle, chord) in [(PasteNextEnabled, PasteNextHotkey), (PasteCancelEnabled, PasteCancelHotkey)] {
            assert_eq!(playback_focus_input(toggle, true, true), Some(false));
            assert_eq!(playback_focus_input(chord, false, true), Some(false));
            assert_eq!(playback_focus_input(chord, true, true), Some(true));
            assert_eq!(playback_focus_input(chord, true, false), None);
            assert_eq!(playback_focus_input(toggle, false, false), None);
        }
    }

    #[test]
    fn paste_playback_visibility_requires_an_exact_ack_and_leaves_shortcuts_untouched() {
        let baseline = Values::from_settings(&Settings::default());
        let mut desired = baseline.clone();
        desired.paste_keep_visible = !baseline.paste_keep_visible;
        let field = Field::PasteSequencesKeepDialogVisible;
        let changes = baseline.changes(&desired);
        assert_eq!(changes, vec![Change {
            field,
            baseline: Value::Bool(baseline.paste_keep_visible),
            desired: Value::Bool(desired.paste_keep_visible),
        }]);
        let right = ScopedSettingsAcknowledgement {
            values: vec![(field, Value::Bool(desired.paste_keep_visible))],
            persisted: true,
        };
        assert!(ack_matches(&changes, &right));
        let wrong = ScopedSettingsAcknowledgement {
            values: vec![(field, Value::Bool(baseline.paste_keep_visible))],
            persisted: true,
        };
        assert!(!ack_matches(&changes, &wrong));
        assert!(!ack_matches(&changes, &ScopedSettingsAcknowledgement {
            values: Vec::new(),
            persisted: false,
        }));
        assert_eq!(playback_binding_status(None, (None, true)), "Disabled");
        assert_eq!(playback_binding_status(Some("Ctrl+F10"), (None, true)), "Configured, listener unavailable in GPUI");
        assert_eq!(playback_binding_status(Some("Ctrl+F10"), (super::parse_hotkey("Ctrl+F9"), true)), "Configured, listener unavailable in GPUI");
        assert_eq!(playback_binding_status(Some("Ctrl+F10"), (super::parse_hotkey("Ctrl+F10"), false)), "Validated at startup, listener unavailable in GPUI");
        assert_eq!(playback_binding_status(Some("Ctrl+F10"), (super::parse_hotkey("Ctrl+F10"), true)), "Active");
    }

    #[test]
    fn timer_refresh_validation_disabled_scratch_and_redirect() {
        use super::{resolve_timer_refresh, timer_settings_focus, settings_navigation::Target::*};
        for text in ["", "NaN", "inf", "0.09", "60.01"] {
            assert!(resolve_timer_refresh(text, 1.0, false).is_err());
            assert_eq!(resolve_timer_refresh(text, 1.0, true), Ok(1.0));
        }
        assert_eq!(resolve_timer_refresh("0.1", 1.0, false), Ok(0.1));
        assert_eq!(resolve_timer_refresh("60", 1.0, false), Ok(60.0));
        assert_eq!(resolve_timer_refresh("3", 1.0, true), Ok(3.0));
        assert_eq!(resolve_timer_refresh("90", 90.0, false), Ok(90.0));
        assert_eq!(timer_settings_focus(TimerRefresh, true), DisableTimerUpdates);
        assert_eq!(timer_settings_focus(TimerRefresh, false), TimerRefresh);
        let before = Values::from_settings(&Settings::default());
        let mut draft = super::RestartDraft {
            baseline: Some(before.clone()), draft: Some(before.clone()), busy: false,
            duration_text: before.duration.to_string(), timer_text: "incomplete".into(),
        };
        assert!(draft.dirty());
        draft.timer_text = before.timer_refresh.to_string();
        assert!(!draft.dirty());
    }

    #[test]
    fn timer_refresh_adopts_only_exact_changed_leaves() {
        use super::acknowledged_timer_preferences;
        let before = Values::from_settings(&Settings::default());
        let mut after = before.clone();
        after.disable_timer_updates = true;
        let changes = before.changes(&after);
        let mut ack = ScopedSettingsAcknowledgement {
            values: vec![(Field::DisableTimerUpdates, Value::Bool(true))], persisted: true,
        };
        assert_eq!(acknowledged_timer_preferences(&changes, &ack), Some((None, Some(true))));
        after.disable_timer_updates = false;
        after.timer_refresh = 2.5;
        let changes = before.changes(&after);
        assert_eq!(acknowledged_timer_preferences(&changes, &ack), None);
        ack.values[0] = (Field::TimerRefresh, Value::Float(2.5));
        assert_eq!(acknowledged_timer_preferences(&changes, &ack), Some((Some(2.5), None)));
    }

    #[test]
    fn hidden_invalid_duration_preserves_baseline_but_valid_edit_survives() {
        assert_eq!(resolve_duration("invalid", 2.0, false), Ok(2.0));
        assert_eq!(resolve_duration("3.25", 2.0, false), Ok(3.25));
        assert!(resolve_duration("invalid", 2.0, true).is_err());
        assert_eq!(resolve_duration("7", 7.0, true), Ok(7.0));
        assert_eq!(resolve_duration("0.10", 0.1, true), Ok(0.1));
    }

    #[test]
    fn unchanged_actions_produce_no_patch() {
        let settings = multi_launcher::settings::Settings::default();
        let baseline = Values::from_settings(&settings);
        assert!(baseline.changes(&baseline).is_empty());
    }

    #[test]
    fn note_detail_preferences_project_only_valid_edits() {
        let baseline = Values::from_settings(&Settings::default());
        let mut desired = baseline.clone();
        desired.note_show_details = !baseline.note_show_details;
        desired.note_more_limit = "17".into();
        desired.note_panel_width = "200".into();
        desired.note_panel_height = "1600".into();
        let changes = baseline.changes(&desired);
        assert!(changes.iter().any(|change| change.field == Field::NoteShowDetails));
        assert!(changes.iter().any(|change| change.field == Field::NoteMoreLimit
            && change.desired == Value::Count(17)));
        assert!(changes.iter().any(|change| change.field == Field::NotePanelSize
            && change.desired == Value::FloatPair((200.0, 1600.0))));
        assert_eq!(desired.note_panel_size(), Ok((200.0, 1600.0)));
        for (width, height) in [("199", "150"), ("2001", "150"), ("200", "149"), ("200", "1601"), ("NaN", "150")] {
            desired.note_panel_width = width.into();
            desired.note_panel_height = height.into();
            assert!(desired.note_panel_size().is_err());
            assert!(!baseline.changes(&desired).iter().any(|change| change.field == Field::NotePanelSize));
        }
        assert!(super::resolve_note_limit("0").is_err());
        assert!(super::resolve_note_limit("-1").is_err());
        assert!(super::resolve_note_limit("invalid").is_err());
        assert_eq!(super::resolve_note_limit(&usize::MAX.to_string()), Ok(usize::MAX));
    }

    #[test]
    fn acknowledged_note_defaults_are_projected_to_new_editors() {
        let mut catalog = super::super::tests::completion_catalog(Vec::new(), true, None);
        let mut defaults = super::NoteCreationPreferences::from_catalog(&catalog);
        let ack = ScopedSettingsAcknowledgement {
            values: vec![
                (Field::NoteShowDetails, Value::Bool(true)),
                (Field::NoteMoreLimit, Value::Count(9)),
                (Field::NotePanelSize, Value::FloatPair((700.0, 450.0))),
                (Field::NoteSaveOnClose, Value::Bool(false)),
            ],
            persisted: true,
        };
        defaults.apply_acknowledgement(&ack);
        defaults.write_catalog(&mut catalog);
        let defaults = super::NoteCreationPreferences::from_catalog(&catalog);
        assert_eq!(defaults, super::NoteCreationPreferences {
            show_details: true, more_limit: 9, panel_size: (700.0, 450.0),
        });
    }

    #[test]
    fn note_numeric_formatting_does_not_mark_preferences_dirty() {
        let baseline = Values::from_settings(&Settings::default());
        let mut desired = baseline.clone();
        desired.note_more_limit = format!(" {} ", baseline.note_more_limit);
        desired.note_panel_width = format!(" {} ", baseline.note_panel_width);
        desired.note_panel_height = format!("{} ", baseline.note_panel_height);
        assert!(super::same_note_number::<usize>(&baseline.note_more_limit, &desired.note_more_limit));
        assert!(super::same_note_number::<f32>(&baseline.note_panel_width, &desired.note_panel_width));
        assert!(super::same_note_number::<f32>(&baseline.note_panel_height, &desired.note_panel_height));
        assert!(baseline.changes(&desired).is_empty());
        desired.note_panel_height = "invalid".into();
        assert!(!super::same_note_number::<f32>(&baseline.note_panel_height, &desired.note_panel_height));
    }

    #[test]
    fn playback_shortcut_blank_enabled_text_disables_binding_like_stock() {
        assert_eq!(super::normalize_playback_chords([Some(" \t ".into()), Some(" F14 ".into())]), [None, Some("F14".into())]);
        assert_eq!(super::normalize_playback_chords([None, Some(String::new())]), [None, None]);
    }
}

#[cfg(test)]
mod notes_preference_tests {
    use super::{Change, Field, NoteViewMode, Settings, Value, Values, ack_matches,
        acknowledged_note_default_view_mode, acknowledged_note_outline_default_open, apply_acknowledged_note_preview,
        acknowledged_note_external_open, is_note_field, note_external_open_choices, note_view_mode_choices,
        outline_settings_focus, resolve_outline_depth, NoteExternalOpen};

    #[test]
    fn note_save_policy_ack_is_exact_sparse_and_isolated_from_other_sections() {
        use super::{ScopedSettingsAcknowledgement, acknowledged_note_save_policy};
        let settings = Settings {
            note_save_on_close: true,
            note_confirm_discard_unsaved_changes: false,
            note_always_overwrite: false,
            ..Settings::default()
        };
        let baseline = Values::from_settings(&settings);
        let mut desired = baseline.clone();
        desired.note_save_on_close = false;
        desired.note_confirm_discard = true;
        desired.note_always_overwrite = true;
        desired.preserve = !baseline.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter()
            .filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes.iter().map(|change| change.field).collect::<Vec<_>>(),
            [Field::NoteSaveOnClose, Field::NoteConfirmDiscard, Field::NoteAlwaysOverwrite]);
        let mut copy = baseline.clone();
        copy.copy_notes_from(&desired);
        assert_eq!(baseline.changes(&copy), changes);
        assert_eq!(copy.preserve, baseline.preserve);

        let mut ack = ScopedSettingsAcknowledgement {
            values: changes.iter().map(|change| (change.field, change.desired.clone())).collect(),
            persisted: true,
        };
        let mut save = true;
        let mut confirm = false;
        let mut overwrite = false;
        acknowledged_note_save_policy(&changes, &ack).unwrap().apply(&mut save, &mut confirm, &mut overwrite);
        assert_eq!((save, confirm, overwrite), (false, true, true));
        ack.values[2].1 = Value::Bool(false);
        assert!(acknowledged_note_save_policy(&changes, &ack).is_none());
        ack.values.truncate(1);
        assert!(acknowledged_note_save_policy(&changes, &ack).is_none());
        // An exact already-on-disk acknowledgement is authoritative only for
        // its requested key, even if the retained editor has different values.
        ack.persisted = false;
        let mut save = true;
        let mut confirm = false;
        acknowledged_note_save_policy(&changes[..1], &ack).unwrap().apply(&mut save, &mut confirm, &mut overwrite);
        assert_eq!((save, confirm, overwrite), (false, false, true));
    }

    #[test]
    fn note_external_open_options_write_only_the_singular_leaf_and_ack_typed_choice() {
        use NoteExternalOpen::*;
        let choices = note_external_open_choices();
        assert_eq!(choices.iter().map(|choice| (choice.0, choice.1)).collect::<Vec<_>>(),
            [(Neither, "Neither"), (Powershell, "Powershell"), (Notepad, "Notepad"), (Wezterm, "WezTerm")]);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"plugin_settings":{"note":{"external_open":"Notepad","future":{"wide":123456789012345678901}},"notes":{"external_open":"separate"}},"opaque":{"keep":7}}"#).unwrap();
        let (loaded, _, opened) = Settings::read_current_with_actions_options(&path).unwrap();
        assert_eq!(opened, Some(Notepad));
        let mut baseline = Values::from_settings(&loaded);
        baseline.note_external_open = opened;
        let mut desired = baseline.clone();
        desired.note_external_open = Some(Wezterm);
        desired.preserve = !baseline.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter().filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes, [Change { field: Field::NoteExternalOpen, baseline: Value::NoteExternalOpen(Notepad), desired: Value::NoteExternalOpen(Wezterm) }]);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack_matches(&changes, &ack));
        assert_eq!(acknowledged_note_external_open(&ack), Some(Wezterm));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(raw.contains(r#""external_open":"Wezterm""#));
        assert!(raw.contains(r#""future":{"wide":123456789012345678901}"#));
        assert!(raw.contains(r#""notes":{"external_open":"separate"}"#));
        assert!(!raw.contains("preserve_command"));

        let conflict = Change { field: Field::NoteExternalOpen, baseline: Value::NoteExternalOpen(Notepad), desired: Value::NoteExternalOpen(Powershell) };
        assert!(matches!(Settings::save_scoped_preferences_checked(&path, &[conflict]),
            Err(super::ScopedSettingsError::Conflict(Field::NoteExternalOpen))));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), raw);
    }

    #[test]
    fn note_external_open_missing_or_malformed_owners_remain_untouched_by_other_notes_saves() {
        use NoteExternalOpen::*;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        for (plugin_options, expected) in [
            (r#"{"notes":{"separate":true}}"#, Some(Wezterm)),
            (r#"{"note":{"future":3},"notes":{"separate":true}}"#, None),
            (r#"{"note":{"external_open":"Wrong"},"notes":{"separate":true}}"#, None),
            (r#"{"note":{"external_open":"Notepad","external_open":"Wezterm"}}"#, None),
            (r#"{"note":{"external_open":"Neither","backlinks_enabled":"bad"}}"#, None),
        ] {
            let original = format!(r#"{{"plugin_settings":{plugin_options},"note":{{"callouts_enabled":true}}}}"#);
            std::fs::write(&path, &original).unwrap();
            let (settings, _, opened) = Settings::read_current_with_actions_options(&path).unwrap();
            assert_eq!(opened, expected);
            let mut baseline = Values::from_settings(&settings);
            baseline.note_external_open = opened;
            let mut desired = baseline.clone();
            desired.note_callouts = false;
            let changes = baseline.changes(&desired);
            let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
            assert_eq!(acknowledged_note_external_open(&ack), None);
            let saved = std::fs::read_to_string(&path).unwrap();
            assert!(saved.contains(&format!(r#""plugin_settings":{plugin_options}"#)));
            if expected.is_none() {
                let external = Change { field: Field::NoteExternalOpen, baseline: Value::NoteExternalOpen(Wezterm), desired: Value::NoteExternalOpen(Notepad) };
                assert!(Settings::save_scoped_preferences_checked(&path, &[external]).is_err());
                assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
            } else {
                let external = Change { field: Field::NoteExternalOpen, baseline: Value::NoteExternalOpen(Wezterm), desired: Value::NoteExternalOpen(Notepad) };
                let ack = Settings::save_scoped_preferences_checked(&path, &[external]).unwrap();
                assert_eq!(acknowledged_note_external_open(&ack), Some(Notepad));
                let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                assert_eq!(saved["plugin_settings"]["note"], serde_json::json!({"external_open":"Notepad"}));
                assert_eq!(saved["plugin_settings"]["notes"], serde_json::json!({"separate":true}));
            }
        }
    }

    #[test]
    fn outline_settings_save_preserves_legacy_depth_and_applies_only_acknowledged_live_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"outline_sidebar_enabled":true,"outline_sidebar_default_open":false,"max_outline_depth":9,"opaque":{"keep":7}}}"#).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        let baseline = Values::from_settings(&loaded);
        let mut desired = baseline.clone();
        desired.note_outline_enabled = false;
        desired.note_outline_default_open = true;
        desired.preserve = !baseline.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter().filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes.iter().map(|change| change.field).collect::<Vec<_>>(),
            [Field::NoteOutlineSidebarEnabled, Field::NoteOutlineSidebarDefaultOpen]);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack_matches(&changes, &ack));
        let mut current = loaded.note;
        assert!(apply_acknowledged_note_preview(&mut current, &ack));
        assert!(!current.outline_sidebar_enabled);
        assert!(!current.outline_sidebar_default_open);
        assert_eq!(current.max_outline_depth, 9);
        assert_eq!(acknowledged_note_outline_default_open(&ack), Some(true));

        let invalid = Change { field: Field::NoteMaxOutlineDepth, baseline: Value::Count(9), desired: Value::Count(7) };
        assert!(Settings::save_scoped_preferences_checked(&path, &[invalid]).is_err());
        let depth = Change { field: Field::NoteMaxOutlineDepth, baseline: Value::Count(9), desired: Value::Count(4) };
        let ack = Settings::save_scoped_preferences_checked(&path, &[depth]).unwrap();
        assert!(apply_acknowledged_note_preview(&mut current, &ack));
        assert_eq!(current.max_outline_depth, 4);
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["note"]["outline_sidebar_default_open"], true);
        assert_eq!(saved["note"]["max_outline_depth"], 4);
        assert_eq!(saved["note"]["opaque"]["keep"], 7);
        assert!(saved.get("preserve_command").is_none());
    }

    #[test]
    fn outline_depth_validation_and_search_prerequisite_follow_the_draft() {
        use crate::gpui_frontend::settings_navigation::Target::*;
        assert_eq!(resolve_outline_depth("9", "9"), Ok(9));
        assert_eq!(resolve_outline_depth("9", " 3 "), Ok(3));
        for malformed in ["", "0", "7", "3.5", "NaN", "09"] {
            assert!(resolve_outline_depth("9", malformed).is_err());
        }
        assert_eq!(outline_settings_focus(NoteOutlineDefaultOpen, false), NoteOutlineSidebar);
        assert_eq!(outline_settings_focus(NoteOutlineDefaultOpen, true), NoteOutlineDefaultOpen);
        assert_eq!(outline_settings_focus(NoteMaxOutlineDepth, false), NoteMaxOutlineDepth);
    }

    #[test]
    fn note_default_view_choices_keep_saved_split_visible_when_disabled() {
        use NoteViewMode::*;
        let choices = note_view_mode_choices(false);
        assert_eq!(choices.iter().map(|choice| (choice.mode, choice.label, choice.disabled)).collect::<Vec<_>>(),
            [(Edit, "Edit", false), (Preview, "Preview", false), (Split, "Split", true)]);
        assert!(note_view_mode_choices(true).iter().all(|choice| !choice.disabled));
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"split_view_enabled":false,"default_view_mode":"split","rich_markdown_enabled":false}}"#).unwrap();
        let settings = Settings::read_current(&path).unwrap();
        assert_eq!(Values::from_settings(&settings).note_default_view_mode, Split);
        assert_eq!(choices.iter().find(|choice| choice.mode == settings.note.default_view_mode).unwrap().label, "Split");
    }

    #[test]
    fn note_default_view_mode_checked_save_only_updates_future_open_defaults() {
        use NoteViewMode::*;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"default_view_mode":"preview","split_view_enabled":false,"opaque":{"keep":7}}}"#).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        let baseline = Values::from_settings(&loaded);
        let mut desired = baseline.clone();
        desired.note_default_view_mode = Split;
        desired.preserve = !baseline.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter().filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes, [Change { field: Field::NoteDefaultViewMode,
            baseline: Value::NoteViewMode(Preview), desired: Value::NoteViewMode(Split) }]);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack_matches(&changes, &ack));
        let mut open_editor_settings = loaded.note;
        assert!(!apply_acknowledged_note_preview(&mut open_editor_settings, &ack));
        assert_eq!(open_editor_settings.default_view_mode, Preview);
        assert_eq!(acknowledged_note_default_view_mode(&ack), Some(Split));
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["note"]["default_view_mode"], "split");
        assert_eq!(saved["note"]["split_view_enabled"], false);
        assert_eq!(saved["note"]["opaque"]["keep"], 7);
        assert!(saved.get("preserve_command").is_none());

        let mixed = [
            Change { field: Field::NoteDefaultViewMode, baseline: Value::NoteViewMode(Split), desired: Value::NoteViewMode(Edit) },
            Change { field: Field::NoteSplitViewEnabled, baseline: Value::Bool(false), desired: Value::Bool(true) },
        ];
        let ack = Settings::save_scoped_preferences_checked(&path, &mixed).unwrap();
        assert!(ack_matches(&mixed, &ack));
        assert!(apply_acknowledged_note_preview(&mut open_editor_settings, &ack));
        assert!(open_editor_settings.split_view_enabled);
        assert_eq!(open_editor_settings.default_view_mode, Preview);
        assert_eq!(acknowledged_note_default_view_mode(&ack), Some(Edit));
    }

    #[test]
    fn note_features_save_sparsely_and_refresh_only_on_exact_acknowledgement() {
        use super::apply_acknowledged_note_features;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"backlinks_enabled":true,"aliases_enabled":false,"templates_enabled":true,"opaque":7},"plugin_settings":{"notes":{"external_open":"Neither","aliases_enabled":false}}}"#).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        let baseline = Values::from_settings(&loaded);
        let mut desired = baseline.clone();
        desired.note_backlinks = false;
        desired.note_aliases = true;
        desired.note_templates = false;
        desired.preserve = !baseline.preserve;
        let mut notes = baseline.clone();
        notes.copy_notes_from(&desired);
        let changes = baseline.changes(&notes);
        assert_eq!(changes.iter().map(|change| change.field).collect::<Vec<_>>(),
            [Field::NoteBacklinksEnabled, Field::NoteAliasesEnabled, Field::NoteTemplatesEnabled]);
        assert!(changes.iter().all(|change| is_note_field(change.field)));
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        let mut live = loaded.note;
        let original = live.clone();
        assert!(!apply_acknowledged_note_features(&mut live, &changes[..2], &ack));
        assert_eq!(live, original);
        assert!(apply_acknowledged_note_features(&mut live, &changes, &ack));
        assert!(!live.backlinks_enabled && live.aliases_enabled && !live.templates_enabled);
        assert!(!apply_acknowledged_note_features(&mut live, &changes, &ack));
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["note"]["opaque"], 7);
        assert_eq!(saved["plugin_settings"]["notes"]["aliases_enabled"], false);
        assert!(saved.get("preserve_command").is_none());
    }

    #[test]
    fn note_callouts_save_and_ack_preserve_other_note_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"callouts_enabled":true,"task_lists_enabled":false,"opaque":{"keep":7}}}"#).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        let baseline = Values::from_settings(&loaded);
        let mut desired = baseline.clone();
        desired.note_callouts = false;
        desired.preserve = !baseline.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter()
            .filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes.iter().map(|change| change.field).collect::<Vec<_>>(), [Field::NoteCalloutsEnabled]);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack_matches(&changes, &ack));
        let mut live = loaded.note;
        assert!(apply_acknowledged_note_preview(&mut live, &ack));
        assert!(!live.callouts_enabled && !live.task_lists_enabled);
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["note"]["callouts_enabled"], false);
        assert_eq!(saved["note"]["opaque"]["keep"], 7);
        assert!(saved.get("preserve_command").is_none());
    }

    #[test]
    fn note_task_and_fold_settings_save_and_ack_only_the_four_nested_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"default_view_mode":"split","templates_enabled":false,"opaque":{"keep":7}},"note_images_as_links":true}"#).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        let baseline = Values::from_settings(&loaded);
        let mut desired = baseline.clone();
        desired.note_task_lists = false;
        desired.note_interactive_checkboxes = false;
        desired.note_collapsible_sections = false;
        desired.note_remember_collapsed_sections = false;
        desired.preserve = !desired.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter()
            .filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes.iter().map(|change| change.field).collect::<Vec<_>>(), [
            Field::NoteTaskListsEnabled, Field::NoteInteractiveCheckboxesEnabled,
            Field::NoteCollapsibleSectionsEnabled, Field::NoteCollapsedSectionsPersist,
        ]);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack_matches(&changes, &ack));
        let mut live = loaded.note;
        assert!(apply_acknowledged_note_preview(&mut live, &ack));
        assert!(!live.can_render_interactive_tasks());
        assert!(!live.task_lists_enabled && !live.interactive_checkboxes_enabled);
        assert!(!live.collapsible_sections_enabled && !live.collapsed_sections_persist);
        assert!(live.rich_markdown_enabled && live.split_view_enabled);
        assert!(!live.templates_enabled);
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["note"]["default_view_mode"], "split");
        assert_eq!(saved["note"]["opaque"]["keep"], 7);
        assert_eq!(saved["note_images_as_links"], true);
        assert!(saved.get("preserve_command").is_none());
    }

    #[test]
    fn note_view_settings_save_preserves_default_and_applies_only_acknowledged_modes() {
        use multi_launcher::settings::NoteViewMode;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note":{"default_view_mode":"split","templates_enabled":false,"opaque":{"keep":7}}}"#).unwrap();
        let loaded = Settings::read_current(&path).unwrap();
        assert_eq!(loaded.note.default_view_mode, NoteViewMode::Split);
        let baseline = Values::from_settings(&loaded);
        let mut desired = baseline.clone();
        desired.note_rich_markdown = false;
        desired.note_split_view = false;
        desired.preserve = !desired.preserve;
        let changes: Vec<_> = baseline.changes(&desired).into_iter()
            .filter(|change| is_note_field(change.field)).collect();
        assert_eq!(changes.len(), 2);
        let ack = Settings::save_scoped_preferences_checked(&path, &changes).unwrap();
        assert!(ack_matches(&changes, &ack));
        let mut live = loaded.note;
        assert!(apply_acknowledged_note_preview(&mut live, &ack));
        assert!(!live.rich_markdown_enabled && !live.split_view_enabled);
        assert_eq!(live.default_view_mode, NoteViewMode::Split);
        assert!(!live.templates_enabled);
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["note"]["default_view_mode"], "split");
        assert_eq!(saved["note"]["opaque"]["keep"], 7);
        assert!(saved.get("preserve_command").is_none());
    }

    #[test]
    fn note_view_settings_save_rejects_duplicate_opaque_note_members() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let malformed = br#"{"note":{"opaque":1,"opaque":2}}"#;
        std::fs::write(&path, malformed).unwrap();
        let result = Settings::save_scoped_preferences_checked(&path, &[Change {
            field: Field::NoteRichMarkdownEnabled,
            baseline: Value::Bool(true),
            desired: Value::Bool(false),
        }]);
        assert!(matches!(result, Err(super::ScopedSettingsError::Store(_))));
        assert_eq!(std::fs::read(&path).unwrap(), malformed);
    }

    #[test]
    fn note_images_as_links_write_preserves_other_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"note_confirm_discard_unsaved_changes":false,"opaque":{"keep":7}}"#).unwrap();
        let field = Field::NoteImagesAsLinks;
        let baseline = field.value(&Settings::read_current(&path).unwrap());
        assert_eq!(baseline, Value::Bool(false));
        let ack = Settings::save_scoped_preferences_checked(&path, &[Change {
            field, baseline, desired: Value::Bool(true),
        }]).unwrap();
        assert_eq!(ack.values, vec![(field, Value::Bool(true))]);
        let bytes = std::fs::read(&path).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(saved["note_images_as_links"], true);
        assert_eq!(saved["note_confirm_discard_unsaved_changes"], false);
        assert_eq!(saved["opaque"]["keep"], 7);
    }
}
