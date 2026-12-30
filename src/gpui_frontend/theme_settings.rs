//! Retained Theme Settings editor and checked preview lifecycle.
use super::*;
mod controls;
mod color_picker;
use controls::{EditorSlider, preview_panel, swatch};
use color_picker::{ColorPopupHost as _, NumericChannels, Picker};

fn field_color(draft: &ThemeSettings, scheme: &mut ColorScheme, field: ColorField) -> ThemeColor {
    if field == ColorField::Accent {
        draft
            .preferences
            .accent
            .unwrap_or(scheme.widget_active_fill)
    } else {
        *field.color(scheme)
    }
}
fn set_color(
    draft: &mut ThemeSettings,
    mut scheme: ColorScheme,
    field: ColorField,
    color: ThemeColor,
) {
    if field == ColorField::Accent {
        if draft.preferences.accent == Some(color) {
            return;
        }
        draft.preferences.accent = Some(color);
        return;
    }
    if *field.color(&mut scheme) == color {
        return;
    }
    *field.color(&mut scheme) = color;
    draft.mode = ThemeMode::Custom;
    draft.preferences.active_preset = None;
    draft.custom_scheme = scheme;
}
fn set_scale(
    draft: &mut ThemeSettings,
    value: f32,
    system: multi_launcher::gui::theme::SystemAppearance,
) {
    let scale = ThemePreferences::normalize_typography_scale(value);
    if draft.preferences.typography_scale == scale {
        return;
    }
    if draft.mode == ThemeMode::Custom && draft.preferences.active_preset.is_some() {
        draft.custom_scheme = effective_color_scheme(draft, system);
        draft.preferences.active_preset = None;
    }
    draft.preferences.typography_scale = scale;
}
fn reset_all(draft: &mut ThemeSettings) {
    *draft = ThemeSettings {
        named_presets: std::mem::take(&mut draft.named_presets),
        named_preset_typography_scales: std::mem::take(&mut draft.named_preset_typography_scales),
        ..ThemeSettings::default()
    };
}
fn reset_group(
    draft: &mut ThemeSettings,
    fields: &[ColorField],
    system: multi_launcher::gui::theme::SystemAppearance,
) {
    let mut defaults = if draft.mode == ThemeMode::Light {
        ColorScheme::light()
    } else {
        ColorScheme::dark()
    };
    let mut scheme = effective_color_scheme(draft, system);
    for field in fields {
        *field.color(&mut scheme) = *field.color(&mut defaults);
    }
    if fields.contains(&ColorField::Text) {
        draft.preferences.typography_scale = 1.0;
    }
    draft.mode = ThemeMode::Custom;
    draft.preferences.active_preset = None;
    draft.custom_scheme = scheme;
}

fn commit_allowed(dirty: bool, busy: bool, conflict: bool) -> bool {
    dirty && !busy && !conflict
}

fn heading(text: &'static str) -> AnyElement {
    div()
        .mt_1()
        .pt_1()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text)
        .into_any_element()
}

use multi_launcher::gui::theme::{
    effective_color_scheme,
    presets::{PaletteFamily, curated_presets, find_curated_preset},
};
use multi_launcher::settings::store::ThemeSaveError;
use multi_launcher::settings::{
    ColorScheme, ThemeColor, ThemeDensity, ThemeMode, ThemePreferences, ThemeSettings,
};

pub(super) const WAIT: &str = "Wait for Theme Settings to finish.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ColorField {
    Window,
    Panel,
    Text,
    Link,
    Control,
    Border,
    Hover,
    HoverBorder,
    Active,
    ActiveBorder,
    Selection,
    SelectionBorder,
    Warning,
    Error,
    Success,
    Accent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SearchTarget {
    Mode,
    SavedPalette,
    TextSize,
    AccentOverride,
    Color(ColorField),
}

impl SearchTarget {
    pub(super) fn from_id(id: &str) -> Option<Self> {
        use ColorField::*;
        Some(match id {
            "theme.mode" => Self::Mode,
            "theme.saved_palette" => Self::SavedPalette,
            "theme.typography_scale" => Self::TextSize,
            "theme.window_background" => Self::Color(Window),
            "theme.panel_background" => Self::Color(Panel),
            "theme.text_color" => Self::Color(Text),
            "theme.hyperlink_color" => Self::Color(Link),
            "theme.widget.inactive_fill" => Self::Color(Control),
            "theme.widget.inactive_stroke" => Self::Color(Border),
            "theme.widget.hovered_fill" => Self::Color(Hover),
            "theme.widget.hovered_stroke" => Self::Color(HoverBorder),
            "theme.widget.active_fill" => Self::Color(Active),
            "theme.widget.active_stroke" => Self::Color(ActiveBorder),
            "theme.selection_background" => Self::Color(Selection),
            "theme.selection_stroke" => Self::Color(SelectionBorder),
            "theme.status.warning" => Self::Color(Warning),
            "theme.status.error" => Self::Color(Error),
            "theme.status.success" => Self::Color(Success),
            "theme.accent" => Self::AccentOverride,
            "theme.accent.color" => Self::Color(Accent),
            _ => return None,
        })
    }

    fn destination(self, draft: &ThemeSettings) -> Self {
        if self == Self::Color(ColorField::Accent) && draft.preferences.accent.is_none() {
            Self::AccentOverride
        } else {
            self
        }
    }

    fn available(self, current: bool, busy: bool, draft: Option<&ThemeSettings>) -> bool {
        current && !busy && draft.is_some()
    }
}

// Search focuses a button, never its activation handler. In particular,
// choosing a field would replace an unfinished edit in the shared hex input.
struct SearchFocus {
    handle: FocusHandle,
    target: Option<SearchTarget>,
    reveal: Option<WindowId>,
    serial: u64,
    scroll: ScrollHandle,
}

impl SearchFocus {
    fn reveal_bounds(&self, row: gpui::Bounds<Pixels>) -> bool {
        let offset = self.scroll.offset();
        let y = settings_navigation::reveal_control_offset(
            self.scroll.bounds(),
            row,
            offset.y,
            self.scroll.max_offset().y,
        );
        if y == offset.y {
            return false;
        }
        self.scroll.set_offset(point(offset.x, y));
        true
    }

    fn button(&self, target: SearchTarget, button: Button) -> Button {
        if self.target == Some(target) {
            button.track_focus(&self.handle)
        } else {
            button
        }
    }
}

impl ColorField {
    const ALL: [Self; 16] = [
        Self::Window,
        Self::Panel,
        Self::Text,
        Self::Link,
        Self::Control,
        Self::Border,
        Self::Hover,
        Self::HoverBorder,
        Self::Active,
        Self::ActiveBorder,
        Self::Selection,
        Self::SelectionBorder,
        Self::Success,
        Self::Warning,
        Self::Error,
        Self::Accent,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Window => "Window background",
            Self::Panel => "Panel background",
            Self::Text => "Text",
            Self::Link => "Hyperlink",
            Self::Control => "Inactive fill",
            Self::Border => "Inactive stroke",
            Self::Hover => "Hovered fill",
            Self::HoverBorder => "Hovered stroke",
            Self::Active => "Active fill",
            Self::ActiveBorder => "Active stroke",
            Self::Selection => "Selection background",
            Self::SelectionBorder => "Selection stroke",
            Self::Warning => "Warning",
            Self::Error => "Error",
            Self::Success => "Success",
            Self::Accent => "Accent color",
        }
    }

    fn color(self, scheme: &mut ColorScheme) -> &mut ThemeColor {
        match self {
            Self::Window => &mut scheme.window_fill,
            Self::Panel => &mut scheme.panel_fill,
            Self::Text => &mut scheme.text,
            Self::Link => &mut scheme.hyperlink,
            Self::Control => &mut scheme.widget_inactive_fill,
            Self::Border => &mut scheme.widget_inactive_stroke,
            Self::Hover => &mut scheme.widget_hovered_fill,
            Self::HoverBorder => &mut scheme.widget_hovered_stroke,
            Self::Active => &mut scheme.widget_active_fill,
            Self::ActiveBorder => &mut scheme.widget_active_stroke,
            Self::Selection => &mut scheme.selection_bg,
            Self::SelectionBorder => &mut scheme.selection_stroke,
            Self::Warning => &mut scheme.warn_accent,
            Self::Error => &mut scheme.error_accent,
            Self::Success => &mut scheme.success_accent,
            Self::Accent => unreachable!("accent is a separate preference"),
        }
    }
}

fn parse_color(text: &str) -> Option<ThemeColor> {
    let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if !hex.is_ascii() || !matches!(hex.len(), 6 | 8) {
        return None;
    }
    let byte = |start| u8::from_str_radix(&hex[start..start + 2], 16).ok();
    Some(ThemeColor {
        r: byte(0)?,
        g: byte(2)?,
        b: byte(4)?,
        a: if hex.len() == 8 { byte(6)? } else { 255 },
    })
}

fn color_text(c: ThemeColor) -> String {
    format!("#{:02X}{:02X}{:02X}{:02X}", c.r, c.g, c.b, c.a)
}

fn editable_theme(persisted: &ThemeSettings) -> ThemeSettings {
    let mut draft = persisted.clone();
    // Legacy palettes inherit the size in effect when Settings opened.
    // Keep the persisted value untouched for the checked save.
    draft.inherit_missing_named_preset_typography_scales();
    draft
}

fn preview_draft(
    baseline: Option<&ThemeSettings>,
    draft: Option<&ThemeSettings>,
) -> Option<ThemeSettings> {
    baseline
        .zip(draft)
        .and_then(|(baseline, draft)| (editable_theme(baseline) != *draft).then(|| draft.clone()))
}

fn select_curated(draft: &mut ThemeSettings, id: &str) -> bool {
    let Some(preset) = find_curated_preset(id) else {
        return false;
    };
    let scheme = preset.scheme();
    let name = draft
        .named_presets
        .iter()
        .filter(|(_, s)| *s == &scheme)
        .map(|(name, _)| name)
        .min()
        .cloned()
        .unwrap_or_else(|| {
            let base = format!("curated.{id}");
            let mut name = base.clone();
            let mut suffix = 2;
            while draft.named_presets.get(&name).is_some_and(|s| s != &scheme) {
                name = format!("{base}.{suffix}");
                suffix += 1;
            }
            name
        });
    let existed = draft.named_presets.contains_key(&name);
    let scale = if existed {
        draft.named_preset_typography_scale(&name)
    } else {
        1.0
    };
    draft.named_presets.entry(name.clone()).or_insert(scheme);
    if existed {
        draft
            .named_preset_typography_scales
            .entry(name.clone())
            .or_insert(scale);
        if draft.mode == ThemeMode::Custom
            && draft.preferences.active_preset.as_ref() == Some(&name)
        {
            return false;
        }
    } else {
        draft
            .named_preset_typography_scales
            .insert(name.clone(), scale);
    }
    draft.mode = ThemeMode::Custom;
    draft.preferences.active_preset = Some(name);
    draft.preferences.typography_scale = scale;
    true
}

fn save_as_palette(
    draft: &mut ThemeSettings,
    requested_name: &str,
    system: multi_launcher::gui::theme::SystemAppearance,
) -> Result<(), String> {
    let name = requested_name.trim();
    if name.is_empty() {
        return Err("Enter a name for the new palette.".into());
    }
    if draft.named_presets.contains_key(name) {
        return Err(format!("A saved palette named '{name}' already exists."));
    }
    let scheme = effective_color_scheme(draft, system);
    let scale = draft.preferences.normalized().typography_scale;
    draft.named_presets.insert(name.to_owned(), scheme.clone());
    draft.named_preset_typography_scales.insert(name.to_owned(), scale);
    draft.mode = ThemeMode::Custom;
    draft.custom_scheme = scheme;
    draft.preferences.active_preset = Some(name.to_owned());
    draft.preferences.typography_scale = scale;
    Ok(())
}

fn update_palette(
    draft: &mut ThemeSettings,
    target: Option<&str>,
    system: multi_launcher::gui::theme::SystemAppearance,
) -> Result<bool, String> {
    let name = target.ok_or("Select a saved palette before updating it.")?;
    let saved = draft.named_presets.get(name)
        .ok_or_else(|| format!("The saved palette '{name}' no longer exists."))?;
    let scheme = effective_color_scheme(draft, system);
    let scale = draft.preferences.normalized().typography_scale;
    if saved == &scheme && draft.named_preset_typography_scales.get(name).is_some_and(|existing| {
        ThemePreferences::normalize_typography_scale(*existing) == scale
    }) {
        return Ok(false);
    }
    draft.named_presets.insert(name.to_owned(), scheme.clone());
    draft.named_preset_typography_scales.insert(name.to_owned(), scale);
    draft.mode = ThemeMode::Custom;
    draft.custom_scheme = scheme;
    draft.preferences.active_preset = Some(name.to_owned());
    draft.preferences.typography_scale = scale;
    Ok(true)
}

pub(super) struct ThemeSettingsEditor {
    root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    baseline: Option<ThemeSettings>,
    draft: Option<ThemeSettings>,
    busy: bool,
    conflict: bool,
    status: Option<String>,
    sliders: Vec<EditorSlider>,
    editing_color: bool,
    show_saved: bool,
    show_families: bool,
    family: PaletteFamily,
    field: ColorField,
    update_target: Option<String>,
    hex: Entity<InputState>,
    name: Entity<InputState>,
    focus: FocusHandle,
    search: SearchFocus,
    saved_focus: FocusHandle,
    family_focus: FocusHandle,
    picker: Picker,
    picker_host: WindowId,
    picker_source: Option<ThemeColor>,
    popup_channels: Option<NumericChannels>,
    revision: u64,
    painted_inputs: (String, String),
    _subscriptions: Vec<Subscription>,
}

fn accepts_revision(busy: bool, current: u64, painted: u64) -> bool {
    !busy && current == painted
}

impl ThemeSettingsEditor {
    fn new(root: WeakEntity<RootWindow>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let hex = cx.new(|cx| InputState::new(window, cx).placeholder("#RRGGBBAA"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Palette name"));
        let subscriptions = Self::subscribe_inputs(&hex, &name, cx);
        Self {
            root,
            owner,
            mount,
            baseline: None,
            draft: None,
            busy: true,
            conflict: false,
            status: None,
            sliders: Vec::new(),
            editing_color: false,
            show_saved: false,
            show_families: false,
            family: PaletteFamily::Oled,
            field: ColorField::Window,
            update_target: None,
            hex,
            name,
            focus: cx.focus_handle(),
            search: SearchFocus {
                handle: cx.focus_handle(),
                target: None,
                reveal: None,
                serial: 0,
                scroll: ScrollHandle::new(),
            },
            saved_focus: cx.focus_handle(),
            family_focus: cx.focus_handle(),
            picker: Picker::new(window, cx),
            picker_host: window.window_handle().window_id(),
            picker_source: None,
            popup_channels: None,
            revision: 0,
            painted_inputs: (String::new(), String::new()),
            _subscriptions: subscriptions,
        }
    }

    fn subscribe_inputs(
        hex: &Entity<InputState>,
        name: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        [hex, name]
            .into_iter()
            .map(|input| {
                cx.subscribe(input, |view: &mut Self, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.revision = view.revision.wrapping_add(1);
                        cx.notify();
                    }
                })
            })
            .collect()
    }

    fn accept(&mut self, painted: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let inputs = (
            self.hex.read(cx).value().to_string(),
            self.name.read(cx).value().to_string(),
        );
        if !accepts_revision(self.busy, self.revision, painted)
            || inputs != self.painted_inputs
            || !self.current(window, cx)
        {
            return false;
        }
        self.close_color_popup(cx);
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
        true
    }

    pub(super) fn busy(&self) -> bool {
        self.busy
    }
    pub(super) fn dirty(&self) -> bool {
        self.baseline
            .as_ref()
            .zip(self.draft.as_ref())
            .is_some_and(|(a, b)| editable_theme(a) != *b)
    }
    pub(super) fn can_focus(&self) -> bool {
        self.mount.is_current()
    }
    pub(super) fn can_focus_target(&self, target: SearchTarget) -> bool {
        target.available(self.mount.is_current(), self.busy, self.draft.as_ref())
    }
    pub(super) fn focus_target(
        &mut self,
        target: SearchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_focus_target(target) || window.has_active_prompt() || !self.current(window, cx)
        {
            return false;
        }
        self.search.target = self.draft.as_ref().map(|draft| target.destination(draft));
        self.search.serial = self.search.serial.wrapping_add(1);
        self.search.reveal = Some(window.window_handle().window_id());
        self.search.handle.focus(window, cx);
        cx.notify();
        true
    }
    pub(super) fn editor_focus(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub(super) fn retire(&mut self, cx: &mut Context<Self>) {
        self.close_color_popup(cx);
        self.owner.retire();
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.focus.contains_focused(window, cx)
            || self.search.handle.is_focused(window)
            || self.saved_focus.is_focused(window)
            || self.family_focus.is_focused(window)
            || self.picker.focus.contains_focused(window, cx)
            || self.hex.focus_handle(cx).is_focused(window)
            || self.name.focus_handle(cx).is_focused(window)
    }

    pub(super) fn composing(&self, window: &Window, cx: &App) -> bool {
        [&self.hex, &self.name].into_iter().any(|input| {
            input.focus_handle(cx).is_focused(window) && input.read(cx).has_active_composition()
        }) || (self.picker.focused_popup(window, cx)
            && self.popup_channels.as_ref().is_some_and(|row| row.composing(cx)))
    }

    // Called while the root is borrowed by the Settings Escape handler.
    pub(super) fn dismiss_subcontrol(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.mount.is_current() || !window.is_window_active() || !self.owns_focus(window, cx) {
            return false;
        }
        if self.composing(window, cx) {
            return true;
        }
        if self.picker.focused_popup(window, cx) {
            self.picker.focus.focus(window, cx);
            self.close_color_popup(cx);
            return true;
        }
        if !(self.show_saved || self.show_families || self.editing_color) {
            return false;
        }
        if self.show_saved {
            self.focus_saved_chooser(window, cx);
        } else if self.show_families {
            self.family_focus.focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        self.show_saved = false;
        self.show_families = false;
        self.editing_color = false;
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
        true
    }

    fn focus_saved_chooser(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.target == Some(SearchTarget::SavedPalette) {
            self.search.handle.focus(window, cx);
        } else {
            self.saved_focus.focus(window, cx);
        }
    }

    pub(super) fn transfer_controls(&self, cx: &App) -> Vec<settings_host::InputControl> {
        [
            (&self.hex, settings_host::InputSlot::ThemeHex),
            (&self.name, settings_host::InputSlot::ThemeName),
        ]
        .into_iter()
        .map(|(input, slot)| settings_host::InputControl {
            slot,
            input: input.clone(),
            readonly: input.read(cx).presentation().is_readonly(),
        })
        .collect()
    }

    pub(super) fn stage_controls(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<settings_host::InputControl> {
        let mut controls = self.transfer_controls(cx);
        for control in &mut controls {
            let value = control.input.read(cx).value().to_string();
            control.input = cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(value, window, cx);
                input.set_readonly(true, cx);
                input
            });
        }
        controls
    }

    pub(super) fn install_controls(
        &mut self,
        controls: &[settings_host::InputControl],
        cx: &mut Context<Self>,
    ) {
        self.close_color_popup(cx);
        self.hex = controls[0].input.clone();
        self.name = controls[1].input.clone();
        self._subscriptions = Self::subscribe_inputs(&self.hex, &self.name, cx);
        self.search.reveal = None;
        self.search.serial = self.search.serial.wrapping_add(1);
        self.search.scroll = ScrollHandle::new();
        self.revision = self.revision.wrapping_add(1);
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mount.is_current()
            && !window.has_active_dialog(cx)
            && window.is_window_active()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.settings_theme
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
                    && root.settings_editor.showing_theme()
                    && !root.restart_admission.is_fenced()
                    && root.settings_interaction_current(window, cx)
            })
    }

    fn preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) {
            return;
        }
        let id = cx.entity_id();
        let draft = preview_draft(self.baseline.as_ref(), self.draft.as_ref());
        if let Some(root) = self.root.upgrade() {
            let _ = root.update(cx, |root, cx| root.set_theme_preview(id, draft, cx));
        }
        self.status = None;
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ThemeSettings),
    ) {
        if self.busy || !self.current(window, cx) {
            return;
        }
        if let Some(draft) = &mut self.draft {
            change(draft);
        } else {
            return;
        }
        self.preview(window, cx);
    }

    fn load(&mut self, path: String, cx: &mut Context<Self>) {
        self.close_color_popup(cx);
        self.busy = true;
        self.revision = self.revision.wrapping_add(1);
        self.status = None;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    multi_launcher::settings::Settings::read_current(&path)
                        .map(|s| s.theme)
                        .map_err(|e| e.to_string())
                })
                .await;
            let _ = weak.update(cx, |view, cx| {
                if !view.mount.is_current() {
                    return;
                }
                view.busy = false;
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(theme) => {
                        view.update_target =
                            theme.preferences.active_preset.clone().filter(|name| {
                                theme.mode == ThemeMode::Custom
                                    && theme.named_presets.contains_key(name)
                            });
                        view.editing_color = false;
                        let id = cx.entity_id();
                        if let Some(root) = view.root.upgrade() {
                            let _ = root
                                .update(cx, |root, cx| root.commit_theme(id, theme.clone(), cx));
                        }
                        view.baseline = Some(theme.clone());
                        view.draft = Some(editable_theme(&theme));
                        view.conflict = false;
                    }
                    Err(e) => {
                        view.conflict = true;
                        view.status = Some(format!("Could not load Theme Settings: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn cancel_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_color_popup(cx);
        self.draft = self.baseline.as_ref().map(editable_theme);
        self.update_target = self
            .draft
            .as_ref()
            .filter(|d| d.mode == ThemeMode::Custom)
            .and_then(|d| d.preferences.active_preset.clone());
        self.editing_color = false;
        self.show_saved = false;
        self.show_families = false;
        self.status = None;
        self.revision = self.revision.wrapping_add(1);
        self.name.update(cx, |s, cx| s.set_value("", window, cx));
        self.hex.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        let id = cx.entity_id();
        cx.defer(move |app| {
            if let Some(root) = root.upgrade() {
                root.update(app, |root, cx| root.close_theme_editor(id, cx));
            }
        });
    }

    fn save(&mut self, close_preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !commit_allowed(self.dirty(), self.busy, self.conflict) || !self.current(window, cx) {
            return;
        }
        let (Some(baseline), Some(draft)) = (self.baseline.clone(), self.draft.clone()) else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let state = root.read(cx);
        let Some(permit) = state.restart_admission.admit() else {
            return;
        };
        let path = state.settings_path.clone();
        self.close_color_popup(cx);
        self.busy = true;
        self.revision = self.revision.wrapping_add(1);
        self.status = None;
        let id = cx.entity_id();
        let weak = cx.weak_entity();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = cx
                .background_executor()
                .spawn(async move {
                    multi_launcher::settings::Settings::save_theme_checked(&path, &baseline, &draft)
                })
                .await;
            let _ = weak.update(cx, |view, cx| {
                if !view.mount.is_current() {
                    return;
                }
                view.busy = false;
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(theme) => {
                        view.baseline = Some(theme.clone());
                        view.draft = Some(editable_theme(&theme));
                        view.conflict = false;
                        view.status = Some(
                            if close_preview {
                                "Theme saved."
                            } else {
                                "Theme applied."
                            }
                            .into(),
                        );
                        if let Some(root) = root.upgrade() {
                            let _ = root.update(cx, |root, cx| root.commit_theme(id, theme, cx));
                        }
                        if close_preview {
                            view.close(cx);
                        }
                    }
                    Err(ThemeSaveError::Conflict) => {
                        view.conflict = true;
                        view.status = Some(
                            "The saved theme changed. Reload before applying this draft.".into(),
                        );
                    }
                    Err(ThemeSaveError::Store(e)) => {
                        view.status = Some(format!("Could not save theme: {e}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let path = root.read(cx).settings_path.clone();
        let id = cx.entity_id();
        let _ = root.update(cx, |root, cx| root.set_theme_preview(id, None, cx));
        self.load(path, cx);
    }

    fn choose_field(&mut self, field: ColorField, window: &mut Window, cx: &mut Context<Self>) {
        self.close_color_popup(cx);
        // A swatch painted for the previous field must not open for this one.
        self.picker.invalidate_controls();
        self.field = field;
        self.editing_color = true;
        self.show_saved = false;
        self.show_families = false;
        if let Some(draft) = &self.draft {
            let mut scheme = effective_color_scheme(draft, appearance::current_system(cx));
            let color = if matches!(field, ColorField::Accent) {
                draft
                    .preferences
                    .accent
                    .unwrap_or(scheme.widget_active_fill)
            } else {
                *field.color(&mut scheme)
            };
            self.hex.update(cx, |input, cx| {
                input.set_value(color_text(color), window, cx)
            });
        }
        cx.notify();
    }

    fn apply_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(color) = parse_color(self.hex.read(cx).value().as_str()) else {
            self.status = Some("Enter a six- or eight-digit hexadecimal color.".into());
            cx.notify();
            return;
        };
        let field = self.field;
        let system = appearance::current_system(cx);
        self.edit(window, cx, |draft| {
            let scheme = effective_color_scheme(draft, system);
            set_color(draft, scheme, field, color);
        });
    }

    fn save_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(mut draft) = self.draft.clone() else {
            return;
        };
        let system = appearance::current_system(cx);
        match save_as_palette(&mut draft, &name, system) {
            Ok(()) => {
                self.edit(window, cx, |value| *value = draft);
                self.update_target = Some(name.clone());
                self.name.update(cx, |input, cx| input.set_value(name, window, cx));
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
            }
        }
    }

    fn update_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut draft) = self.draft.clone() else {
            return;
        };
        let system = appearance::current_system(cx);
        match update_palette(&mut draft, self.update_target.as_deref(), system) {
            Ok(true) => self.edit(window, cx, |value| *value = draft),
            Ok(false) => {}
            Err(error) => {
                self.status = Some(error);
                cx.notify();
            }
        }
    }
}

impl Render for ThemeSettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let host = window.window_handle().window_id();
        if self.picker_host != host {
            self.close_color_popup(cx);
            self.picker = Picker::new(window, cx);
            self.picker_host = host;
        }
        if self.picker_source.is_some_and(|source| {
            self.selected_color(cx).is_none_or(|current| current != source)
        }) {
            self.close_color_popup(cx);
        }
        self.sliders(window, cx);
        let inputs = (
            self.hex.read(cx).value().to_string(),
            self.name.read(cx).value().to_string(),
        );
        if inputs != self.painted_inputs {
            self.painted_inputs = inputs;
            self.revision = self.revision.wrapping_add(1);
        }
        let revision = self.revision;
        let enabled = self.mount.is_current() && !self.busy && self.draft.is_some();
        let reveal = self.search.reveal.take() == Some(host)
            && self.search.handle.is_focused(window)
            && enabled;
        // The first prepaint consumes scroll_to_item before initializing the
        // viewport. Wait for the actual row and viewport to be measured.
        let measured = settings_navigation::measured::SearchRows::default();
        let mut rows = Vec::new();
        let mut split = None;
        let mut push = |target: Option<SearchTarget>, row: AnyElement| {
            if target == Some(SearchTarget::Color(ColorField::Control)) {
                split = Some(rows.len().saturating_sub(1));
            }
            let row = if target.is_some() && target == self.search.target {
                measured.track(self.search.handle.clone(), row)
            } else {
                row
            };
            rows.push(row);
        };
        let mut panel = div()
            .id("theme-settings")
            .flex()
            .flex_col()
            .gap_2()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.search.scroll)
            .p_2();
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .flex_shrink_0();
        let cancel = Button::new("theme-cancel")
            .label("Cancel")
            .disabled(self.busy)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.accept(revision, window, cx) {
                    view.cancel_draft(window, cx);
                    view.preview(window, cx);
                    view.close(cx);
                }
            }));
        if self.conflict || self.draft.is_none() {
            push(
                None,
                Button::new("theme-settings-reload")
                    .label("Reload saved theme")
                    .disabled(self.busy)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.accept(revision, window, cx) {
                            return;
                        }
                        view.reload(window, cx);
                    }))
                    .into_any_element(),
            );
        }
        if let Some(draft) = &self.draft {
            let mode = draft.mode;
            let density = draft.preferences.density;
            let scale = draft.preferences.normalized().typography_scale;
            let active = draft.preferences.active_preset.clone();
            let names: Vec<_> = {
                let mut names: Vec<_> = draft.named_presets.keys().cloned().collect();
                names.sort();
                names
            };
            let mut modes = div().flex().flex_wrap().items_center().gap_2();
            for (index, (option, label)) in [
                (ThemeMode::System, "System"),
                (ThemeMode::Dark, "Dark"),
                (ThemeMode::Light, "Light"),
                (ThemeMode::Custom, "Custom"),
            ]
            .into_iter()
            .enumerate()
            {
                modes = modes.child(
                    Button::new(("theme-mode", index))
                        .when(mode == option, |button| {
                            self.search.button(SearchTarget::Mode, button)
                        })
                        .label(format!(
                            "{}{}",
                            if mode == option { "✓ " } else { "" },
                            label
                        ))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            if mode == option {
                                return;
                            }
                            let active = view.draft.as_ref().and_then(|d| {
                                d.preferences
                                    .active_preset
                                    .clone()
                                    .filter(|n| d.named_presets.contains_key(n))
                            });
                            view.update_target =
                                active.clone().filter(|_| option == ThemeMode::Custom);
                            view.editing_color = false;
                            view.edit(window, cx, |draft| {
                                draft.mode = option;
                                if option == ThemeMode::Custom {
                                    if let Some(name) = &active {
                                        draft.preferences.typography_scale =
                                            draft.named_preset_typography_scale(name);
                                    }
                                    draft.preferences.active_preset = active;
                                }
                            });
                        })),
                );
            }
            let mut densities = div().flex().flex_wrap().items_center().gap_2();
            for (index, (option, label)) in [
                (ThemeDensity::Compact, "Compact"),
                (ThemeDensity::Comfortable, "Comfortable"),
            ]
            .into_iter()
            .enumerate()
            {
                densities = densities.child(
                    Button::new(("theme-density", index))
                        .label(format!(
                            "{}{}",
                            if density == option { "✓ " } else { "" },
                            label
                        ))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.edit(window, cx, |draft| draft.preferences.density = option);
                        })),
                );
            }
            push(None, heading("Base mode"));
            push(
                None,
                Label::new("Follow the system setting or choose a fixed appearance.")
                    .into_any_element(),
            );
            push(Some(SearchTarget::Mode), modes.into_any_element());
            push(None, heading("Interface density"));
            push(
                None,
                Label::new("Compact fits more controls. Comfortable adds spacing.")
                    .into_any_element(),
            );
            push(None, densities.into_any_element());
            push(None, heading("Palettes"));
            push(
                None,
                Label::new("Choose a saved palette or start from a curated preset.")
                    .into_any_element(),
            );
            let current = match mode {
                ThemeMode::Dark => "Dark palette",
                ThemeMode::Light => "Light palette",
                ThemeMode::System => "System palette",
                ThemeMode::Custom => active.as_deref().unwrap_or("Custom colors"),
            };
            let trigger = self.search
                .button(SearchTarget::SavedPalette, Button::new("theme-saved").track_focus(&self.saved_focus))
                .label(format!("{current} ▾"))
                .disabled(!enabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.accept(revision, window, cx) {
                        view.editing_color = false;
                        view.show_saved = !view.show_saved;
                        view.show_families = false;
                    }
                }));
            let trigger = div().flex().gap_2().items_center().flex_wrap()
                .child(trigger).child(Label::new("Saved palette")).into_any_element();
            // Search reveals the trigger, even when the option list is open.
            let trigger = if self.search.target == Some(SearchTarget::SavedPalette) {
                measured.track(self.search.handle.clone(), trigger)
            } else {
                trigger
            };
            let mut saved_menu = div().id("theme-saved-palette-chooser").flex().flex_col().gap_1().child(trigger);
            if self.show_saved {
                saved_menu = saved_menu.child(
                    Button::new("theme-custom")
                        .label("Custom colors")
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.accept(revision, window, cx) {
                                view.show_saved = false;
                                view.editing_color = false;
                                view.update_target = None;
                                view.focus_saved_chooser(window, cx);
                                view.edit(window, cx, |d| {
                                    d.mode = ThemeMode::Custom;
                                    d.preferences.active_preset = None;
                                });
                            }
                        }))
                        .into_any_element(),
                );
                for (index, name) in names.into_iter().enumerate() {
                    let label = format!(
                        "{}{}",
                        if mode == ThemeMode::Custom && active.as_ref() == Some(&name) {
                            "✓ "
                        } else {
                            ""
                        },
                        name
                    );
                    saved_menu = saved_menu.child(
                        Button::new(("theme-saved-palette", index))
                            .label(label)
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view.accept(revision, window, cx) {
                                    return;
                                }
                                view.show_saved = false;
                                view.editing_color = false;
                                view.update_target = Some(name.clone());
                                view.focus_saved_chooser(window, cx);
                                view.edit(window, cx, |draft| {
                                    if draft.named_presets.contains_key(&name) {
                                        draft.mode = ThemeMode::Custom;
                                        draft.preferences.active_preset = Some(name.clone());
                                        draft.preferences.typography_scale =
                                            draft.named_preset_typography_scale(&name);
                                    }
                                });
                            }))
                            .into_any_element(),
                    );
                }
                saved_menu = saved_menu.on_mouse_down_out(cx.listener(move |view, _, window, cx| {
                    if view.show_saved && view.current(window, cx) {
                        view.show_saved = false;
                        cx.notify();
                    }
                }));
            }
            push(None, saved_menu.into_any_element());
            if let Some(name) = &self.update_target {
                push(
                    None,
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .flex_wrap()
                        .child(Label::new(format!("Update target: {name}")))
                        .child(
                            Button::new("theme-palette-update")
                                .label("Update Palette")
                                .disabled(!enabled || self.update_target.is_none())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if !view.accept(revision, window, cx) {
                                        return;
                                    }
                                    view.update_palette(window, cx);
                                })),
                        )
                        .into_any_element(),
                );
            }
            push(
                None,
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_1()
                    .child(Label::new("Save As Palette"))
                    .child(
                        div().flex_1().min_w(px(100.)).child(
                            Input::new(&self.name)
                                .aria_label("New palette name")
                                .disabled(!enabled),
                        ),
                    )
                    .child(
                        Button::new("theme-palette-create")
                            .label("Save As")
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.accept(revision, window, cx) {
                                    view.save_palette(window, cx);
                                }
                            })),
                    )
                    .into_any_element(),
            );
            let trigger = Button::new("theme-family-menu")
                .track_focus(&self.family_focus)
                .label(format!("{} ▾", self.family.label()))
                .disabled(!enabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.accept(revision, window, cx) {
                        view.editing_color = false;
                        view.show_families = !view.show_families;
                        view.show_saved = false;
                    }
                }));
            let trigger = div().flex().items_center().gap_2().flex_wrap()
                .child(trigger).child(Label::new("Curated group"));
            let mut family_menu = div().id("theme-curated-group-chooser").flex().flex_col().gap_1().child(trigger);
            if self.show_families {
                for (index, family) in PaletteFamily::ALL.into_iter().enumerate() {
                    let selected = self.family == family;
                    family_menu = family_menu.child(
                        Button::new(("theme-family", index))
                            .label(format!(
                                "{}{}",
                                if selected { "✓ " } else { "" },
                                family.label()
                            ))
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view.accept(revision, window, cx) {
                                    return;
                                }
                                view.show_families = false;
                                view.family = family;
                                view.family_focus.focus(window, cx);
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                }
                family_menu = family_menu.on_mouse_down_out(cx.listener(move |view, _, window, cx| {
                    if view.show_families && view.current(window, cx) {
                        view.show_families = false;
                        cx.notify();
                    }
                }));
            }
            push(None, family_menu.into_any_element());
            let presets: Vec<_> = curated_presets()
                .iter()
                .filter(|p| p.family == self.family)
                .collect();
            push(
                None,
                Label::new(format!("{} palettes", presets.len())).into_any_element(),
            );
            for (pair, choices) in presets.chunks(2).enumerate() {
                let mut row = div().flex().gap_2();
                for (i, preset) in choices.iter().enumerate() {
                    let id = preset.id;
                    let scheme = preset.scheme();
                    let selected = mode == ThemeMode::Custom
                        && active.as_ref().and_then(|a| draft.named_presets.get(a))
                            == Some(&scheme);
                    row = row.child(
                        Button::new(("theme-curated", pair * 2 + i))
                            .flex_1()
                            .min_w_0()
                            .h(px(58.))
                            .accessibility_label(preset.label)
                            .disabled(!enabled)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().min_w_0().text_ellipsis().child(format!(
                                        "{}{}",
                                        if selected { "✓ " } else { "" },
                                        preset.label
                                    )))
                                    .child(
                                        div().flex().justify_center().gap_1().children(
                                            [
                                                scheme.window_fill,
                                                scheme.panel_fill,
                                                scheme.hyperlink,
                                            ]
                                            .map(|c| swatch(c, scheme.text)),
                                        ),
                                    ),
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view.accept(revision, window, cx) {
                                    return;
                                }
                                view.editing_color = false;
                                view.show_families = false;
                                view.show_saved = false;
                                view.edit(window, cx, |draft| {
                                    select_curated(draft, id);
                                });
                                view.update_target = view
                                    .draft
                                    .as_ref()
                                    .and_then(|d| d.preferences.active_preset.clone());
                            })),
                    );
                }
                if choices.len() == 1 {
                    row = row.child(div().flex_1());
                }
                push(None, row.into_any_element());
            }
            let mut scheme = effective_color_scheme(draft, appearance::current_system(cx));
            for (section, start, end) in [
                ("Core surfaces", 0, 2),
                ("Text and links", 2, 4),
                ("Interactive widgets", 4, 10),
                ("Selection and highlight", 10, 12),
                ("Semantic accents", 12, 15),
                ("Accent", 15, 16),
            ] {
                push(None, heading(section));
                if start == 2 {
                    push(
                        Some(SearchTarget::TextSize),
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .flex_wrap()
                            .child(self.slider(0, "Overall Text Size", enabled, window, cx))
                            .child(Label::new("Overall Text Size"))
                            .into_any_element(),
                    );
                    push(
                        None,
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new(format!("{:.0}%", scale * 100.)))
                            .child(
                                Button::new("theme-reset-scale")
                                    .label("Reset to 100%")
                                    .disabled(!enabled)
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if view.accept(revision, window, cx) {
                                            let system = appearance::current_system(cx);
                                            view.edit(window, cx, |draft| {
                                                set_scale(draft, 1., system)
                                            });
                                        }
                                    })),
                            )
                            .into_any_element(),
                    );
                }
                if start == 15 {
                    let checked = draft.preferences.accent.is_some();
                    let default = scheme.widget_active_fill;
                    push(
                        Some(SearchTarget::AccentOverride),
                        Checkbox::new("theme-accent-toggle")
                            .accessibility_label("Override accent")
                            .checked(checked)
                            .when(
                                self.search.target == Some(SearchTarget::AccentOverride),
                                |c| c.track_focus(&self.search.handle),
                            )
                            .disabled(!enabled)
                            .border_1()
                            .border_color(gpui::transparent_black())
                            .focus_visible({
                                let stroke = appearance::to_hsla(scheme.text);
                                move |style| style.border_color(stroke)
                            })
                            .on_change({
                                let weak = cx.weak_entity();
                                move |state, _, window, app| {
                                    let _ = weak.update(app, |view, cx| {
                                        if view.accept(revision, window, cx) {
                                            view.editing_color = false;
                                            view.edit(window, cx, |draft| {
                                                draft.preferences.accent = (state
                                                    == CheckboxState::Checked)
                                                    .then_some(default)
                                            });
                                        }
                                    });
                                }
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        CheckboxIndicator::new()
                                            .checked(checked)
                                            .size(px(18.))
                                            .rounded(px(3.))
                                            .border_1()
                                            .border_color(appearance::to_hsla(scheme.text))
                                            .items_center()
                                            .justify_center()
                                            .child(if checked { "✓" } else { "" }),
                                    )
                                    .child(Label::new("Override accent")),
                            )
                            .into_any_element(),
                    );
                    if !checked {
                        continue;
                    }
                }
                for index in start..end {
                    let field = ColorField::ALL[index];
                    let color = field_color(draft, &mut scheme, field);
                    let target = SearchTarget::Color(field);
                    let button = Button::new(("theme-color-field", index))
                        .label(field.label())
                        .h(px(34.))
                        .child(swatch(color, scheme.text).h(px(26.)))
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            if view.editing_color && view.field == field {
                                view.editing_color = false;
                            } else {
                                view.choose_field(field, window, cx);
                            }
                        }));
                    push(
                        Some(target),
                        self.search.button(target, button).into_any_element(),
                    );
                    if self.editing_color && self.field == field {
                        push(
                            None,
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .child("Color picker")
                                .child(self.swatch(window, cx))
                                .into_any_element(),
                        );
                        push(
                            None,
                            div()
                                .flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div().flex_1().min_w_0().child(
                                        Input::new(&self.hex)
                                            .aria_label("Color in hexadecimal RGBA")
                                            .disabled(!enabled),
                                    ),
                                )
                                .child(
                                    Button::new("theme-color-apply")
                                        .label("Set color")
                                        .disabled(!enabled)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            if view.accept(revision, window, cx) {
                                                view.apply_color(window, cx);
                                            }
                                        })),
                                )
                                .into_any_element(),
                        );
                    }
                }
                if start != 15 {
                    push(
                        None,
                        Button::new(("theme-reset", start))
                            .label(format!("Reset {}", section.to_lowercase()))
                            .disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.accept(revision, window, cx) {
                                    let system = appearance::current_system(cx);
                                    view.editing_color = false;
                                    view.edit(window, cx, |draft| {
                                        reset_group(draft, &ColorField::ALL[start..end], system)
                                    });
                                }
                            }))
                            .into_any_element(),
                    );
                }
            }
            push(None, heading("Live preview"));
            push(None, preview_panel(draft, cx));
            let secondary = rows.split_off(split.unwrap_or(rows.len()));
            let column = |items: Vec<AnyElement>| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .flex_grow(1.)
                    .flex_basis(px(376.))
                    .min_w_0()
                    .children(items)
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .flex_shrink_0()
                    .items_start()
                    .child(column(rows))
                    .child(column(secondary)),
            );
            let can_commit = enabled && commit_allowed(self.dirty(), self.busy, self.conflict);
            footer = footer
                .child(
                    Button::new("theme-reset-all")
                        .label("Reset all to default")
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.update_target = None;
                            view.editing_color = false;
                            view.name
                                .update(cx, |input, cx| input.set_value("", window, cx));
                            view.edit(window, cx, reset_all);
                        })),
                )
                .child(cancel)
                .child(
                    Button::new("theme-apply")
                        .label("Apply")
                        .disabled(!can_commit)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.save(false, window, cx);
                        })),
                )
                .child(
                    Button::new("theme-save")
                        .label("Save")
                        .disabled(!can_commit)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.save(true, window, cx);
                        })),
                );
        } else {
            panel = panel.children(rows);
            footer = footer.child(cancel);
        }
        if reveal {
            let editor = cx.weak_entity();
            let serial = self.search.serial;
            let target = self.search.target;
            window.on_next_frame(move |window, app| {
                let _ = editor.update(app, |view, cx| {
                    if host == window.window_handle().window_id()
                        && serial == view.search.serial
                        && target == view.search.target
                        && accepts_revision(view.busy, view.revision, revision)
                        && view.search.handle.is_focused(window)
                        && !window.has_active_prompt()
                        && view.current(window, cx)
                        && measured
                            .focused(&view.search.handle, window)
                            .is_some_and(|row| view.search.reveal_bounds(row))
                    {
                        window.refresh();
                    }
                });
            });
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap_2()
            .track_focus(&self.focus)
            .child(panel)
            .children(self.status.clone().map(Label::new))
            .child(footer)
    }
}

impl RootWindow {
    pub(super) fn open_settings_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_theme.is_some() {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        let root = cx.entity().downgrade();
        let view = cx.new(|cx| ThemeSettingsEditor::new(root, window, cx));
        self.settings_theme = Some(view.clone());
        let path = self.settings_path.clone();
        view.update(cx, |view, cx| view.load(path, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::settings::Settings;

    #[::core::prelude::v1::test]
    fn theme_search_first_paint_reveals_a_measured_offscreen_color_once() {
        struct Panel(SearchFocus, settings_navigation::measured::SearchRows);
        impl Render for Panel {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(
                    div()
                        .id("theme-search-test")
                        .w(px(220.))
                        .h(px(80.))
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .track_scroll(&self.0.scroll)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_shrink_0()
                                .child(div().h(px(240.)))
                                .child(self.1.track(
                                    self.0.handle.clone(),
                                    div().h(px(40.)).track_focus(&self.0.handle),
                                ))
                                .child(div().h(px(40.))),
                        ),
                )
            }
        }
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, panel) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| {
                    Panel(
                        SearchFocus {
                            handle: cx.focus_handle(),
                            target: Some(SearchTarget::Color(ColorField::Text)),
                            reveal: None,
                            serial: 1,
                            scroll: ScrollHandle::new(),
                        },
                        Default::default(),
                    )
                })
            })
            .unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let focus = panel.read(cx).0.handle.clone();
            focus.focus(window, cx);
            let search = &panel.read(cx).0;
            let viewport = search.scroll.bounds();
            let row = panel.read(cx).1.focused(&focus, window).unwrap();
            assert!(row.top() > viewport.bottom());
            assert!(search.reveal_bounds(row));
            let offset = search.scroll.offset().y;
            assert!(row.top() + offset >= viewport.top());
            assert!(row.bottom() + offset <= viewport.bottom());
            window.draw(cx).clear(cx);
            let search = &panel.read(cx).0;
            let row = panel.read(cx).1.focused(&focus, window).unwrap();
            assert!(!search.reveal_bounds(row));
            assert_eq!(search.scroll.offset().y, offset);
        });
    }

    #[::core::prelude::v1::test]
    fn theme_search_destinations_cover_the_stock_palette_without_crossing_sections() {
        let catalog = multi_launcher::settings_editor::catalog::SettingsCatalog::default();
        let colors = [
            "theme.window_background",
            "theme.panel_background",
            "theme.text_color",
            "theme.hyperlink_color",
            "theme.widget.inactive_fill",
            "theme.widget.inactive_stroke",
            "theme.widget.hovered_fill",
            "theme.widget.hovered_stroke",
            "theme.widget.active_fill",
            "theme.widget.active_stroke",
            "theme.selection_background",
            "theme.selection_stroke",
            "theme.status.success",
            "theme.status.warning",
            "theme.status.error",
            "theme.accent.color",
        ];
        assert_eq!(colors.len(), ColorField::ALL.len());
        for (id, field) in colors.into_iter().zip(ColorField::ALL) {
            assert!(catalog.entry(id).is_some(), "{id}");
            assert_eq!(SearchTarget::from_id(id), Some(SearchTarget::Color(field)));
        }
        for (id, target) in [
            ("theme.mode", SearchTarget::Mode),
            ("theme.typography_scale", SearchTarget::TextSize),
            ("theme.saved_palette", SearchTarget::SavedPalette),
            ("theme.accent", SearchTarget::AccentOverride),
        ] {
            assert!(catalog.entry(id).is_some());
            assert_eq!(SearchTarget::from_id(id), Some(target));
        }
        assert_eq!(SearchTarget::from_id("theme.widget.other"), None);
        assert_eq!(SearchTarget::from_id("mouse.coordinate_space"), None);
    }

    #[::core::prelude::v1::test]
    fn theme_search_accent_color_only_uses_override_when_the_picker_is_unavailable() {
        let mut draft = ThemeSettings::default();
        draft.preferences.accent = None;
        let color = SearchTarget::Color(ColorField::Accent);
        assert_eq!(color.destination(&draft), SearchTarget::AccentOverride);
        draft.preferences.accent = Some(ColorScheme::dark().widget_active_fill);
        assert_eq!(color.destination(&draft), color);
        assert_eq!(
            SearchTarget::AccentOverride.destination(&draft),
            SearchTarget::AccentOverride
        );
    }

    #[::core::prelude::v1::test]
    fn theme_search_requires_a_live_ready_control_without_selecting_a_palette() {
        let mut draft = ThemeSettings::default();
        draft.named_presets.clear();
        // Custom colors remains selectable even without any named palettes.
        assert!(SearchTarget::SavedPalette.available(true, false, Some(&draft)));
        assert!(SearchTarget::Color(ColorField::Text).available(true, false, Some(&draft)));
        draft
            .named_presets
            .insert("Test".into(), ColorScheme::light());
        let original = draft.clone();
        for target in [
            SearchTarget::Mode,
            SearchTarget::TextSize,
            SearchTarget::SavedPalette,
            SearchTarget::Color(ColorField::Accent),
        ] {
            assert!(!target.available(false, false, Some(&draft)));
            assert!(!target.available(true, true, Some(&draft)));
            assert!(!target.available(true, false, None));
            assert!(target.available(true, false, Some(&draft)));
        }
        assert_eq!(draft, original);
    }

    #[::core::prelude::v1::test]
    fn theme_editor_group_and_full_reset_preserve_saved_colors_and_sizes() {
        let mut draft = ThemeSettings::default();
        draft.mode = ThemeMode::Custom;
        draft.custom_scheme = ColorScheme::light();
        draft
            .named_presets
            .insert("keep".into(), ColorScheme::light());
        draft
            .named_preset_typography_scales
            .insert("keep".into(), 1.25);
        draft.preferences.active_preset = Some("keep".into());
        let system = multi_launcher::gui::theme::SystemAppearance::Light;
        set_scale(&mut draft, 1.5, system);
        assert_eq!(draft.preferences.active_preset, None);
        assert_eq!(draft.custom_scheme, ColorScheme::light());
        reset_group(
            &mut draft,
            &[ColorField::Control, ColorField::Border],
            system,
        );
        assert_eq!(draft.preferences.typography_scale, 1.5);
        reset_group(&mut draft, &[ColorField::Text, ColorField::Link], system);
        assert_eq!(draft.preferences.typography_scale, 1.0);
        assert_eq!(draft.custom_scheme.text, ColorScheme::dark().text);
        assert_eq!(
            draft.custom_scheme.window_fill,
            ColorScheme::light().window_fill
        );
        reset_all(&mut draft);
        assert_eq!(draft.preferences, ThemeSettings::default().preferences);
        assert_eq!(draft.named_presets["keep"], ColorScheme::light());
        assert_eq!(draft.named_preset_typography_scale("keep"), 1.25);
    }

    #[::core::prelude::v1::test]
    fn theme_editor_apply_and_save_require_dirty_ready_unconflicted_draft() {
        assert!(commit_allowed(true, false, false));
        assert!(!commit_allowed(false, false, false));
        assert!(!commit_allowed(true, true, false));
        assert!(!commit_allowed(true, false, true));
    }

    #[::core::prelude::v1::test]
    fn painted_actions_reject_pending_and_superseded_drafts() {
        assert!(accepts_revision(false, 7, 7));
        assert!(!accepts_revision(true, 7, 7));
        assert!(!accepts_revision(false, 8, 7));
        assert!(!accepts_revision(true, 8, 7));
    }

    #[::core::prelude::v1::test]
    fn color_fields_preserve_alpha_and_reject_invalid_input() {
        let color = ThemeColor {
            r: 17,
            g: 34,
            b: 51,
            a: 68,
        };
        assert_eq!(parse_color(&color_text(color)), Some(color));
        assert_eq!(parse_color("112233").unwrap().a, 255);
        assert!(parse_color("#123").is_none());
        assert!(parse_color("#GG2233").is_none());
        assert!(parse_color("é12345").is_none());
    }

    #[::core::prelude::v1::test]
    fn setting_an_unchanged_color_does_not_detach_a_palette() {
        use multi_launcher::gui::theme::SystemAppearance;

        let system = SystemAppearance::Light;
        let mut draft = ThemeSettings::default();
        draft.mode = ThemeMode::Light;
        let scheme = effective_color_scheme(&draft, system);
        let original = draft.clone();
        set_color(&mut draft, scheme.clone(), ColorField::Text, scheme.text);
        assert_eq!(draft, original);

        save_as_palette(&mut draft, "Paper", system).unwrap();
        let original = draft.clone();
        set_color(&mut draft, scheme.clone(), ColorField::Text, scheme.text);
        assert_eq!(draft, original);
        let mut changed = scheme.text;
        changed.a = changed.a.wrapping_add(1);
        set_color(&mut draft, scheme, ColorField::Text, changed);
        assert_eq!(draft.preferences.active_preset, None);
        assert_eq!(draft.custom_scheme.text, changed);
        assert_eq!(draft.named_presets["Paper"], original.named_presets["Paper"]);
    }

    #[::core::prelude::v1::test]
    fn curated_selection_keeps_existing_identity_and_avoids_name_collisions() {
        let preset = curated_presets()[0];
        let mut theme = ThemeSettings::default();
        let collision = format!("curated.{}", preset.id);
        theme
            .named_presets
            .insert(collision.clone(), ColorScheme::light());
        assert!(select_curated(&mut theme, preset.id));
        let selected = theme.preferences.active_preset.clone().unwrap();
        assert_ne!(selected, collision);
        assert_eq!(theme.named_presets[&selected], preset.scheme());
        assert_eq!(theme.named_presets[&collision], ColorScheme::light());
        theme
            .named_preset_typography_scales
            .insert(selected.clone(), 1.5);
        let before = theme.clone();
        assert!(!select_curated(&mut theme, preset.id));
        assert_eq!(theme, before);
        theme.mode = ThemeMode::Dark;
        assert!(select_curated(&mut theme, preset.id));
        assert_eq!(theme.preferences.active_preset.as_ref(), Some(&selected));
        assert_eq!(theme.preferences.typography_scale, 1.5);
        assert!(!select_curated(&mut theme, "unknown-palette"));
    }

    #[::core::prelude::v1::test]
    fn palette_save_as_and_update_preserve_independent_palette_settings() {
        use multi_launcher::gui::theme::SystemAppearance;

        let system = SystemAppearance::Light;
        let mut draft = ThemeSettings::default();
        draft.mode = ThemeMode::Light;
        draft.preferences.typography_scale = 1.25;
        let before = draft.clone();
        assert!(save_as_palette(&mut draft, "  ", system).is_err());
        assert_eq!(draft, before);
        save_as_palette(&mut draft, "  Paper  ", system).unwrap();
        assert_eq!(draft.preferences.active_preset.as_deref(), Some("Paper"));
        assert_eq!(draft.named_presets["Paper"], ColorScheme::light());
        assert_eq!(draft.named_preset_typography_scale("Paper"), 1.25);
        let saved = draft.clone();
        assert!(save_as_palette(&mut draft, "Paper", system).is_err());
        assert_eq!(draft, saved);

        // Editing a saved palette detaches the draft while retaining the update target.
        set_scale(&mut draft, 1.5, system);
        assert_eq!(draft.preferences.active_preset, None);
        assert!(update_palette(&mut draft, Some("Paper"), system).unwrap());
        assert_eq!(draft.preferences.active_preset.as_deref(), Some("Paper"));
        assert_eq!(draft.named_preset_typography_scale("Paper"), 1.5);
        assert_eq!(draft.named_presets["Paper"], ColorScheme::light());
        let updated = draft.clone();
        assert!(update_palette(&mut draft, None, system).is_err());
        assert!(update_palette(&mut draft, Some("Missing"), system).is_err());
        assert_eq!(draft, updated);
    }

    #[::core::prelude::v1::test]
    fn unchanged_palette_update_keeps_the_detached_draft() {
        use multi_launcher::gui::theme::SystemAppearance;

        let system = SystemAppearance::Dark;
        let mut draft = ThemeSettings::default();
        save_as_palette(&mut draft, "Original", system).unwrap();
        let scale = draft.preferences.typography_scale;
        set_scale(&mut draft, 1.5, system);
        set_scale(&mut draft, scale, system);
        assert_eq!(draft.preferences.active_preset, None);
        let detached = draft.clone();
        assert!(!update_palette(&mut draft, Some("Original"), system).unwrap());
        assert_eq!(draft, detached);
    }

    #[::core::prelude::v1::test]
    fn legacy_palette_sizes_are_inherited_in_the_draft_without_dirtying_or_changing_the_baseline() {
        use multi_launcher::gui::theme::SystemAppearance;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let path = path.to_str().unwrap();
        let mut settings = Settings::default();
        settings.theme.named_preset_typography_scales.clear();
        settings.theme.preferences.typography_scale = 1.4;
        std::fs::write(path, serde_json::to_vec(&settings).unwrap()).unwrap();
        let baseline = Settings::read_current(path).unwrap().theme;
        let mut draft = editable_theme(&baseline);
        assert!(baseline.named_preset_typography_scales.is_empty());
        assert_eq!(draft.named_preset_typography_scale("dark"), 1.4);
        assert_eq!(draft.named_preset_typography_scale("light"), 1.4);
        assert!(preview_draft(Some(&baseline), Some(&draft)).is_none());

        set_scale(&mut draft, 1.6, SystemAppearance::Light);
        assert_eq!(draft.named_preset_typography_scale("dark"), 1.4);
        assert_eq!(draft.named_preset_typography_scale("light"), 1.4);
        assert!(preview_draft(Some(&baseline), Some(&draft)).is_some());
        let saved = Settings::save_theme_checked(path, &baseline, &draft).unwrap();
        assert_eq!(saved.named_preset_typography_scale("dark"), 1.4);
        assert_eq!(saved.preferences.typography_scale, 1.6);
        assert!(preview_draft(Some(&saved), Some(&editable_theme(&saved))).is_none());
    }

    #[::core::prelude::v1::test]
    fn preview_ends_when_canceled_or_applied() {
        let baseline = ThemeSettings::default();
        let mut draft = baseline.clone();
        draft.mode = ThemeMode::Light;
        assert_eq!(
            preview_draft(Some(&baseline), Some(&draft)),
            Some(draft.clone())
        );
        assert_eq!(preview_draft(Some(&baseline), Some(&baseline)), None);
        assert_eq!(preview_draft(Some(&draft), Some(&draft)), None);
        assert_eq!(preview_draft(None, Some(&draft)), None);
    }

    #[::core::prelude::v1::test]
    fn checked_save_preserves_other_settings_and_rejects_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let path = path.to_str().unwrap();
        let initial = Settings::default();
        let mut raw = serde_json::to_value(&initial).unwrap();
        raw["future_setting"] = serde_json::json!({"keep": 7});
        raw["theme"]["preferences"]["future_preference"] = serde_json::json!("keep");
        std::fs::write(path, serde_json::to_vec(&raw).unwrap()).unwrap();
        let baseline = Settings::read_current(path).unwrap().theme;
        let mut desired = baseline.clone();
        desired.mode = ThemeMode::Light;
        let saved = Settings::save_theme_checked(path, &baseline, &desired).unwrap();
        assert_eq!(saved, desired);
        let bytes = std::fs::read(path).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(raw["future_setting"]["keep"], 7);
        assert_eq!(raw["theme"]["preferences"]["future_preference"], "keep");
        assert!(matches!(
            Settings::save_theme_checked(path, &baseline, &desired),
            Err(ThemeSaveError::Conflict)
        ));
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[::core::prelude::v1::test]
    fn failed_save_keeps_the_draft_and_does_not_create_a_store() {
        let dir = tempfile::tempdir().unwrap();
        let blocker = dir.path().join("not-a-directory");
        std::fs::write(&blocker, b"unchanged").unwrap();
        let path = blocker.join("settings.json");
        let baseline = ThemeSettings::default();
        let mut desired = baseline.clone();
        desired.mode = ThemeMode::Light;
        assert!(matches!(
            Settings::save_theme_checked(path.to_str().unwrap(), &baseline, &desired),
            Err(ThemeSaveError::Store(_))
        ));
        assert_eq!(
            preview_draft(Some(&baseline), Some(&desired)),
            Some(desired)
        );
        assert!(!path.exists());
        assert_eq!(std::fs::read(blocker).unwrap(), b"unchanged");
    }
}
