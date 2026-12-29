//! Retained Theme Settings editor and checked preview lifecycle.
use super::*;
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
            // The GPUI Accent button edits the override itself.
            "theme.accent" | "theme.accent.color" => Self::Color(Accent),
            _ => return None,
        })
    }

    fn available(self, current: bool, busy: bool, draft: Option<&ThemeSettings>) -> bool {
        current
            && !busy
            && draft
                .is_some_and(|draft| self != Self::SavedPalette || !draft.named_presets.is_empty())
    }
}

// Search focuses a button, never its activation handler. In particular,
// choosing a field would replace an unfinished edit in the shared hex input.
struct SearchFocus {
    handle: FocusHandle,
    target: Option<SearchTarget>,
    reveal: Option<WindowId>,
    scroll: ScrollHandle,
}

impl SearchFocus {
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
        Self::Warning,
        Self::Error,
        Self::Success,
        Self::Accent,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Window => "Window",
            Self::Panel => "Panel",
            Self::Text => "Text",
            Self::Link => "Link",
            Self::Control => "Control fill",
            Self::Border => "Control border",
            Self::Hover => "Hover fill",
            Self::HoverBorder => "Hover border",
            Self::Active => "Active fill",
            Self::ActiveBorder => "Active border",
            Self::Selection => "Selection fill",
            Self::SelectionBorder => "Selection border",
            Self::Warning => "Warning",
            Self::Error => "Error",
            Self::Success => "Success",
            Self::Accent => "Accent",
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

fn preview_draft(
    baseline: Option<&ThemeSettings>,
    draft: Option<&ThemeSettings>,
) -> Option<ThemeSettings> {
    baseline
        .zip(draft)
        .and_then(|(baseline, draft)| (baseline != draft).then(|| draft.clone()))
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
    draft
        .named_preset_typography_scales
        .entry(name.clone())
        .or_insert(scale);
    draft.mode = ThemeMode::Custom;
    draft.preferences.active_preset = Some(name);
    draft.preferences.typography_scale = scale;
    true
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
    family: PaletteFamily,
    field: ColorField,
    update_target: Option<String>,
    hex: Entity<InputState>,
    name: Entity<InputState>,
    focus: FocusHandle,
    search: SearchFocus,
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
                scroll: ScrollHandle::new(),
            },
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
            .is_some_and(|(a, b)| a != b)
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
        self.search.target = Some(target);
        self.search.reveal = Some(window.window_handle().window_id());
        self.search.handle.focus(window, cx);
        cx.notify();
        true
    }
    pub(super) fn editor_focus(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub(super) fn retire(&mut self, _: &mut Context<Self>) {
        self.owner.retire();
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.search.handle.is_focused(window)
            || self.hex.focus_handle(cx).is_focused(window)
            || self.name.focus_handle(cx).is_focused(window)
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
        self.hex = controls[0].input.clone();
        self.name = controls[1].input.clone();
        self._subscriptions = Self::subscribe_inputs(&self.hex, &self.name, cx);
        self.search.reveal = None;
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
                        view.update_target = theme.preferences.active_preset.clone();
                        let id = cx.entity_id();
                        if let Some(root) = view.root.upgrade() {
                            let _ = root
                                .update(cx, |root, cx| root.commit_theme(id, theme.clone(), cx));
                        }
                        view.baseline = Some(theme.clone());
                        view.draft = Some(theme);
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

    fn save(&mut self, close_preview: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.conflict || !self.current(window, cx) || !self.dirty() {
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
                        view.draft = Some(theme.clone());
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
        self.field = field;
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
            if matches!(field, ColorField::Accent) {
                draft.preferences.accent = Some(color);
                return;
            }
            let mut scheme = effective_color_scheme(draft, system);
            *field.color(&mut scheme) = color;
            draft.mode = ThemeMode::Custom;
            draft.preferences.active_preset = None;
            draft.custom_scheme = scheme;
        });
    }

    fn save_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(draft) = &self.draft else {
            return;
        };
        if name.is_empty() || draft.named_presets.contains_key(&name) {
            self.status = Some("Enter a unique palette name.".into());
            cx.notify();
            return;
        }
        let system = appearance::current_system(cx);
        let selected = name.clone();
        self.edit(window, cx, |draft| {
            let scheme = effective_color_scheme(draft, system);
            draft.named_presets.insert(name.clone(), scheme);
            draft.named_preset_typography_scales.insert(
                name.clone(),
                draft.preferences.normalized().typography_scale,
            );
            draft.mode = ThemeMode::Custom;
            draft.preferences.active_preset = Some(name);
        });
        self.update_target = Some(selected);
    }
}

impl Render for ThemeSettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let reveal = self.search.reveal.take() == Some(window.window_handle().window_id())
            && self.search.handle.is_focused(window)
            && enabled;
        // Record the actual row while composing it. Saved and curated palette
        // counts vary, and GPUI resolves the scroll request at prepaint.
        let mut rows = Vec::new();
        let mut push = |target: Option<SearchTarget>, row: AnyElement| {
            if reveal && target.is_some() && target == self.search.target {
                self.search.scroll.scroll_to_item(rows.len());
            }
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
            let mut modes = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Label::new("Appearance"));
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
                            if option != ThemeMode::Custom {
                                view.update_target = None;
                            }
                            view.edit(window, cx, |draft| {
                                draft.mode = option;
                                if option == ThemeMode::Custom {
                                    draft.preferences.active_preset = None;
                                }
                            });
                        })),
                );
            }
            let mut densities = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Label::new("Density"));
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
            let mut sizes = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Label::new(format!("Text size: {:.0}%", scale * 100.0)));
            for (index, (delta, label)) in
                [(-0.05, "Decrease text size"), (0.05, "Increase text size")]
                    .into_iter()
                    .enumerate()
            {
                sizes = sizes.child(
                    Button::new(("theme-scale", index))
                        .when(index == 0, |button| {
                            self.search.button(SearchTarget::TextSize, button)
                        })
                        .label(label)
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            let system = appearance::current_system(cx);
                            view.edit(window, cx, |draft| {
                                let scale = draft.preferences.normalized().typography_scale;
                                draft.preferences.typography_scale =
                                    ThemePreferences::normalize_typography_scale(scale + delta);
                                if draft.mode == ThemeMode::Custom
                                    && draft.preferences.active_preset.is_some()
                                {
                                    let scheme = effective_color_scheme(draft, system);
                                    draft.custom_scheme = scheme;
                                    draft.preferences.active_preset = None;
                                }
                            });
                        })),
                );
            }
            push(Some(SearchTarget::Mode), modes.into_any_element());
            push(None, densities.into_any_element());
            push(Some(SearchTarget::TextSize), sizes.into_any_element());
            push(None, Label::new("Saved palettes").into_any_element());
            let saved_index = names
                .iter()
                .position(|name| mode == ThemeMode::Custom && active.as_ref() == Some(name))
                .unwrap_or(0);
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
                push(
                    (index == saved_index).then_some(SearchTarget::SavedPalette),
                    Button::new(("theme-saved-palette", index))
                        .when(index == saved_index, |button| {
                            self.search.button(SearchTarget::SavedPalette, button)
                        })
                        .label(label)
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.update_target = Some(name.clone());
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
            push(None, Label::new("Curated palettes").into_any_element());
            for (index, family) in PaletteFamily::ALL.into_iter().enumerate() {
                let selected = self.family == family;
                push(
                    None,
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
                            view.family = family;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            for (index, preset) in curated_presets()
                .iter()
                .filter(|p| p.family == self.family)
                .enumerate()
            {
                let id = preset.id;
                push(
                    None,
                    Button::new(("theme-curated", index))
                        .label(preset.label)
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.edit(window, cx, |draft| {
                                select_curated(draft, id);
                            });
                            view.update_target = view
                                .draft
                                .as_ref()
                                .and_then(|d| d.preferences.active_preset.clone());
                        }))
                        .into_any_element(),
                );
            }
            push(None, Label::new("Edit palette colors").into_any_element());
            for (index, field) in ColorField::ALL.into_iter().enumerate() {
                let target = SearchTarget::Color(field);
                push(
                    Some(target),
                    self.search
                        .button(target, Button::new(("theme-color-field", index)))
                        .label(field.label())
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.choose_field(field, window, cx)
                        }))
                        .into_any_element(),
                );
            }
            panel = panel
                .children(rows)
                .child(Label::new(format!(
                    "{} (hexadecimal RGBA)",
                    self.field.label()
                )))
                .child(
                    Input::new(&self.hex)
                        .aria_label("Color in hexadecimal RGBA")
                        .disabled(!enabled),
                )
                .child(
                    Button::new("theme-color-apply")
                        .label("Set color")
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.apply_color(window, cx);
                        })),
                )
                .child(
                    Input::new(&self.name)
                        .aria_label("New palette name")
                        .disabled(!enabled),
                )
                .child(
                    Button::new("theme-palette-create")
                        .label("Save as palette")
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.save_palette(window, cx);
                        })),
                )
                .child(
                    Button::new("theme-palette-update")
                        .label("Update selected palette")
                        .disabled(!enabled || self.update_target.is_none())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            let Some(name) = view.update_target.clone() else {
                                return;
                            };
                            let system = appearance::current_system(cx);
                            view.edit(window, cx, |draft| {
                                let scheme = effective_color_scheme(draft, system);
                                if draft.named_presets.contains_key(&name) {
                                    draft.named_presets.insert(name.clone(), scheme.clone());
                                    draft.named_preset_typography_scales.insert(
                                        name.clone(),
                                        draft.preferences.normalized().typography_scale,
                                    );
                                    draft.mode = ThemeMode::Custom;
                                    draft.custom_scheme = scheme;
                                    draft.preferences.active_preset = Some(name);
                                }
                            });
                        })),
                );
            footer = footer
                .child(
                    Button::new("theme-cancel")
                        .label("Cancel changes")
                        .disabled(!enabled || !self.dirty())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            if !view.current(window, cx) {
                                return;
                            }
                            view.draft = view.baseline.clone();
                            view.update_target = view
                                .draft
                                .as_ref()
                                .and_then(|d| d.preferences.active_preset.clone());
                            view.preview(window, cx);
                        })),
                )
                .child(
                    Button::new("theme-apply")
                        .label("Apply")
                        .disabled(!enabled || !self.dirty() || self.conflict)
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
                        .disabled(!enabled || !self.dirty() || self.conflict)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.accept(revision, window, cx) {
                                return;
                            }
                            view.save(true, window, cx);
                        })),
                );
        } else {
            panel = panel.children(rows);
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
            "theme.status.warning",
            "theme.status.error",
            "theme.status.success",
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
            ("theme.accent", SearchTarget::Color(ColorField::Accent)),
        ] {
            assert!(catalog.entry(id).is_some());
            assert_eq!(SearchTarget::from_id(id), Some(target));
        }
        assert_eq!(SearchTarget::from_id("theme.widget.other"), None);
        assert_eq!(SearchTarget::from_id("mouse.coordinate_space"), None);
    }

    #[::core::prelude::v1::test]
    fn theme_search_requires_a_live_ready_control_without_selecting_a_palette() {
        let mut draft = ThemeSettings::default();
        draft.named_presets.clear();
        assert!(!SearchTarget::SavedPalette.available(true, false, Some(&draft)));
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
        assert!(select_curated(&mut theme, preset.id));
        assert_eq!(theme.preferences.active_preset.as_ref(), Some(&selected));
        assert_eq!(theme.preferences.typography_scale, 1.5);
        assert!(!select_curated(&mut theme, "unknown-palette"));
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
