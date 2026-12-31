//! Screen Draw toolbar presentation.
//!
//! The launcher owns the controller and the native window. This view keeps a
//! short-lived settings snapshot for presentation and reports explicit effects
//! so the owner can update that single controller or retire the toolbar.

use super::screen_draw_host::ToolbarMoves;
use super::*;
use gpui_kit::base::Selectable as _;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use gpui_kit::component::select::{SelectItem, SelectState};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use multi_launcher::screen_draw::{
    CanvasBackground, DesktopPoint, ExportBackground, ExportDestination, NativeRuntimeState,
    RgbaColor, ScreenDrawMode,
    ScreenDrawGeneration, ScreenDrawSettings, ScreenDrawState, ScreenDrawTool, ToolbarOrientation,
};
use multi_launcher::screen_draw::hotkeys::{
    LocalShortcutAction, LocalShortcutInput, LocalShortcutKey, LocalShortcutModifiers,
    resolve_local_shortcut,
};
use std::time::Duration;

const SETTINGS_DEBOUNCE: Duration = Duration::from_millis(750);

/// Admit only the exact current action emitted by the restricted stock provider.
pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&std::collections::HashSet<String>>,
    capabilities: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("screen_draw"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "screen_draw")
        && action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::ScreenDraw(
                ScreenDrawCommand::OpenToolbar
                    | ScreenDrawCommand::Start
                    | ScreenDrawCommand::Close
            ))
        )
        && search_providers::search_routed(
            [&search_providers::ScreenDrawBare as &dyn multi_launcher::plugin::Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "screen_draw" && row == *action)
}

const TOOLS: [ScreenDrawTool; 10] = [
    ScreenDrawTool::Pen,
    ScreenDrawTool::Highlighter,
    ScreenDrawTool::StraightLine,
    ScreenDrawTool::Arrow,
    ScreenDrawTool::Rectangle,
    ScreenDrawTool::Ellipse,
    ScreenDrawTool::Text,
    ScreenDrawTool::Eraser,
    ScreenDrawTool::FadingInk,
    ScreenDrawTool::Eyedropper,
];

/// Effects the Screen Draw owner must apply to its canonical controller.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Effect {
    Start,
    Session(ScreenDrawGeneration, SessionAction),
    SettingsChanged(ScreenDrawSettings),
    NativePositionChanged {
        native: NativeWindow,
        position: DesktopPoint,
    },
    CloseToolbar(Option<ScreenDrawGeneration>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum SessionAction {
    Discard(ScreenDrawMode),
    Live(ScreenDrawMode, LiveAction),
    Finish,
    Resume,
    Shortcut(LocalShortcutAction),
    Export {
        destination: ExportDestination,
        background: ExportBackground,
        region: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum LiveAction {
    Palette(usize, RgbaColor, RgbaColor),
    Tool(ScreenDrawTool),
    Color(RgbaColor),
    Thickness(f32),
    Undo,
    Redo,
    Ghost,
    Clear,
    Visibility(bool),
    Background(CanvasBackground),
}

impl LiveAction {
    pub(super) fn preferences(self, baseline: &ScreenDrawSettings) -> Option<ScreenDrawSettings> {
        let mut desired = baseline.clone();
        match self {
            Self::Palette(index, expected, color) => {
                let slot = desired.palette.get_mut(index)?;
                if *slot != expected {
                    return None;
                }
                *slot = color;
                desired.default_color = color;
            }
            Self::Tool(tool) => desired.default_tool = tool,
            Self::Color(color) => desired.default_color = color,
            Self::Thickness(value) => desired.default_thickness = value,
            Self::Background(background) => {
                desired.default_background = background;
                if let CanvasBackground::Solid(color) = background {
                    desired.custom_background = color;
                }
            }
            Self::Undo | Self::Redo | Self::Clear | Self::Ghost | Self::Visibility(_) => return None,
        }
        (desired != *baseline).then_some(desired)
    }
}

pub(super) fn reconcile_export_background(
    selected: ExportBackground,
    settings: &ScreenDrawSettings,
) -> ExportBackground {
    match selected {
        ExportBackground::Solid(_) => ExportBackground::Solid(settings.custom_background),
        other => other,
    }
}

fn live_mode(state: &ScreenDrawState) -> Option<ScreenDrawMode> {
    match state {
        ScreenDrawState::Drawing { .. } => Some(ScreenDrawMode::Drawing),
        ScreenDrawState::Ghost { .. } => Some(ScreenDrawMode::Ghost),
        ScreenDrawState::Finish { .. } => Some(ScreenDrawMode::Finish),
        _ => None,
    }
}

fn palette_slot_current(
    state: &ScreenDrawState,
    exporting: bool,
    expanded: bool,
    generation: ScreenDrawGeneration,
    editor_generation: Option<ScreenDrawGeneration>,
    source: gpui::EntityId,
    bound: Option<gpui::EntityId>,
) -> bool {
    expanded && !exporting && active_generation(state) == Some(generation)
        && live_mode(state) == Some(ScreenDrawMode::Drawing)
        && editor_generation == Some(generation) && bound == Some(source)
}

fn export_heading(state: &ScreenDrawState) -> &'static str {
    if matches!(state, ScreenDrawState::DisplayChanged { .. }) {
        "Export Original Capture"
    } else {
        "Export"
    }
}

impl SessionAction {
    pub(super) fn allowed(self, state: &ScreenDrawState, busy: bool) -> bool {
        if busy {
            return false;
        }
        match self {
            Self::Discard(mode) => discard_mode(state) == Some(mode),
            Self::Live(mode, action) => live_mode(state) == Some(mode) && match action {
                LiveAction::Palette(index, _, _) => mode == ScreenDrawMode::Drawing
                    && index < multi_launcher::screen_draw::PALETTE_SLOT_COUNT,
                LiveAction::Tool(_) | LiveAction::Color(_) | LiveAction::Ghost =>
                    mode == ScreenDrawMode::Drawing,
                LiveAction::Thickness(value) =>
                    mode == ScreenDrawMode::Drawing && (0.5..=64.).contains(&value),
                LiveAction::Visibility(_) => true,
                LiveAction::Undo | LiveAction::Redo | LiveAction::Clear | LiveAction::Background(_) =>
                    mode != ScreenDrawMode::Finish,
            },
            Self::Shortcut(_) => matches!(state, ScreenDrawState::Drawing { .. }),
            Self::Finish => matches!(
                state,
                ScreenDrawState::Drawing { .. } | ScreenDrawState::Ghost { .. }
            ),
            Self::Resume => matches!(
                state,
                ScreenDrawState::Finish { .. } | ScreenDrawState::Ghost { .. }
            ),
            Self::Export { region: true, .. } => matches!(state, ScreenDrawState::Finish { .. }),
            Self::Export { region: false, .. } => matches!(
                state,
                ScreenDrawState::Finish { .. } | ScreenDrawState::DisplayChanged { .. }
            ),
        }
    }
}

fn discard_mode(state: &ScreenDrawState) -> Option<ScreenDrawMode> {
    match state {
        ScreenDrawState::DisplayChanged { .. } => Some(ScreenDrawMode::DisplayChanged),
        _ => live_mode(state),
    }
}

#[derive(Clone, Copy)]
enum DebouncedEffect {
    Settings,
    Position,
}

pub(super) type EffectHandler =
    Rc<dyn Fn(Effect, &mut Window, &mut App) -> Result<Option<ScreenDrawSettings>, String>>;

fn merge_acknowledged_settings(
    acknowledged: &ScreenDrawSettings,
    pending_settings: Option<&ScreenDrawSettings>,
    pending_position: Option<DesktopPoint>,
) -> ScreenDrawSettings {
    let mut presented = pending_settings
        .cloned()
        .unwrap_or_else(|| acknowledged.clone());
    presented.toolbar_position = pending_position.or(acknowledged.toolbar_position);
    presented
}

fn retain_failed_effect(
    effect: &Effect,
    pending_settings: &mut Option<ScreenDrawSettings>,
    pending_position: &mut Option<(NativeWindow, DesktopPoint)>,
) {
    match effect {
        Effect::SettingsChanged(settings) => {
            if pending_settings.is_none() {
                *pending_settings = Some(settings.clone());
            }
        }
        Effect::NativePositionChanged { native, position } => {
            if pending_position.is_none() {
                *pending_position = Some((*native, *position));
            }
        }
        Effect::Start | Effect::Session(..) | Effect::CloseToolbar(_) => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ToolChoice(ScreenDrawTool);

impl SelectItem for ToolChoice {
    type Value = ScreenDrawTool;

    fn value(&self) -> &Self::Value {
        &self.0
    }

    fn title(&self) -> SharedString {
        tool_label(self.0).into()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackgroundChoice {
    Frozen,
    White,
    Black,
    Custom,
}

impl SelectItem for BackgroundChoice {
    type Value = Self;

    fn value(&self) -> &Self::Value {
        self
    }

    fn title(&self) -> SharedString {
        match self {
            Self::Frozen => "Frozen",
            Self::White => "Whiteboard",
            Self::Black => "Blackboard",
            Self::Custom => "Custom",
        }
        .into()
    }
}

const BACKGROUNDS: [BackgroundChoice; 4] = [
    BackgroundChoice::Frozen,
    BackgroundChoice::White,
    BackgroundChoice::Black,
    BackgroundChoice::Custom,
];

struct CanvasEditors {
    snapshot: NativeRuntimeState,
    thickness: Entity<SliderState>,
    color: Entity<ColorPickerState>,
    background: Entity<ColorPickerState>,
    _subscriptions: Vec<Subscription>,
}

struct PaletteEditors {
    generation: ScreenDrawGeneration,
    colors: [RgbaColor; multi_launcher::screen_draw::PALETTE_SLOT_COUNT],
    pickers: Vec<Entity<ColorPickerState>>,
    _subscriptions: Vec<Subscription>,
}

pub(super) struct ScreenDrawToolbar {
    runtime: Option<NativeRuntimeState>,
    editors: Option<CanvasEditors>,
    palette_editors: Option<PaletteEditors>,
    palette_expanded: bool,
    export_background: ExportBackground,
    exporting: bool,
    state: ScreenDrawState,
    settings: ScreenDrawSettings,
    persisted_settings: ScreenDrawSettings,
    effects: EffectHandler,
    native: Option<NativeWindow>,
    moves: Option<ToolbarMoves>,
    focus: FocusHandle,
    error: Option<String>,
    pending_settings: Option<ScreenDrawSettings>,
    pending_position: Option<(NativeWindow, DesktopPoint)>,
    settings_epoch: u64,
    position_epoch: u64,
    defaults_expanded: bool,
    tool_select: Entity<SelectState<Vec<ToolChoice>>>,
    background_select: Entity<SelectState<Vec<BackgroundChoice>>>,
    thickness: Entity<SliderState>,
    color_picker: Entity<ColorPickerState>,
    _subscriptions: Vec<Subscription>,
}

impl ScreenDrawToolbar {
    pub(super) fn new(
        mut settings: ScreenDrawSettings,
        effects: EffectHandler,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        settings.normalize();
        let focus = cx.focus_handle();

        let tool_choices = TOOLS.into_iter().map(ToolChoice).collect::<Vec<_>>();
        let tool_index = TOOLS
            .iter()
            .position(|tool| *tool == settings.default_tool)
            .unwrap_or(0);
        let tool_select = cx
            .new(|cx| SelectState::new(tool_choices, Some(IndexPath::new(tool_index)), window, cx));

        let background_choices = BACKGROUNDS.to_vec();
        let background_index = background_choice(settings.default_background)
            .and_then(|choice| BACKGROUNDS.iter().position(|item| *item == choice))
            .unwrap_or(0);
        let background_select = cx.new(|cx| {
            SelectState::new(
                background_choices,
                Some(IndexPath::new(background_index)),
                window,
                cx,
            )
        });

        let thickness = cx.new(|_| {
            SliderState::new()
                .min(0.5)
                .max(64.0)
                .step(0.1)
                .default_value(settings.default_thickness)
        });
        let color_picker = cx.new(|cx| {
            ColorPickerState::new(window, cx).default_value(to_hsla(settings.default_color))
        });

        let mut subscriptions = Vec::with_capacity(4);
        subscriptions.push(cx.subscribe_in(
            &tool_select,
            window,
            |view, selector, event: &SelectEvent<Vec<ToolChoice>>, window, cx| {
                if let SelectEvent::Confirm(Some(tool)) = event
                    && active_generation(&view.state).is_none()
                    && selector.read(cx).selected_value() == Some(tool)
                    && view.settings.default_tool != *tool
                {
                    view.settings.default_tool = *tool;
                    view.emit_settings(window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &background_select,
            window,
            |view, selector, event: &SelectEvent<Vec<BackgroundChoice>>, window, cx| {
                if let SelectEvent::Confirm(Some(choice)) = event
                    && active_generation(&view.state).is_none()
                    && selector.read(cx).selected_value() == Some(choice)
                {
                    let background = match choice {
                        BackgroundChoice::Frozen => CanvasBackground::FrozenDesktop,
                        BackgroundChoice::White => CanvasBackground::White,
                        BackgroundChoice::Black => CanvasBackground::Black,
                        BackgroundChoice::Custom => {
                            CanvasBackground::Solid(view.settings.custom_background)
                        }
                    };
                    if view.settings.default_background != background {
                        view.settings.default_background = background;
                        view.emit_settings(window, cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &thickness,
            window,
            |view, _, event: &SliderEvent, window, cx| {
                if let SliderEvent::Change(SliderValue::Single(value))
                | SliderEvent::Release(SliderValue::Single(value)) = event
                    && active_generation(&view.state).is_none()
                {
                    let value = value.clamp(0.5, 64.0);
                    if view.settings.default_thickness != value {
                        view.settings.default_thickness = value;
                        view.emit_settings_debounced(window, cx);
                    }
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &color_picker,
            window,
            |view, _, event: &ColorPickerEvent, window, cx| {
                if let ColorPickerEvent::Change(Some(color)) = event
                    && active_generation(&view.state).is_none()
                {
                    let color = from_hsla(*color);
                    if view.settings.default_color != color {
                        view.settings.default_color = color;
                        view.emit_settings_debounced(window, cx);
                    }
                }
            },
        ));

        Self {
            state: ScreenDrawState::NoSession,
            runtime: None,
            editors: None,
            palette_editors: None,
            palette_expanded: false,
            export_background: ExportBackground::default(),
            exporting: false,
            persisted_settings: settings.clone(),
            settings,
            effects,
            native,
            moves: None,
            focus,
            error: None,
            pending_settings: None,
            pending_position: None,
            settings_epoch: 0,
            position_epoch: 0,
            defaults_expanded: false,
            tool_select,
            background_select,
            thickness,
            color_picker,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn present(
        &mut self,
        state: ScreenDrawState,
        runtime: Option<NativeRuntimeState>,
        exporting: bool,
        diagnostic: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.state != state || self.exporting != exporting {
            self.editors = None;
            self.palette_editors = None;
            self.palette_expanded = false;
        }
        if self.runtime != runtime {
            self.runtime = runtime;
            cx.notify();
        }
        if self.state != state || diagnostic.is_some() || self.exporting != exporting {
            self.exporting = exporting;
            self.state = state;
            self.error = diagnostic;
            cx.notify();
        }
    }

    pub(super) fn observe_moves(
        &mut self,
        moves: ToolbarMoves,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wake = moves.wake.clone();
        self.moves = Some(moves);
        cx.spawn_in(window, async move |view, cx| {
            while wake.wait().await {
                if view
                    .update_in(cx, |view, window, cx| {
                        if let Some((native, position)) = view.take_move() {
                            view.schedule_effect(
                                Effect::NativePositionChanged { native, position },
                                window,
                                cx,
                            );
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn take_move(&self) -> Option<(NativeWindow, DesktopPoint)> {
        Some((self.native?, self.moves.as_ref()?.take()?))
    }

    /// Reconcile a new snapshot from the owning controller without emitting an
    /// effect. The host remains the only canonical owner of Screen Draw state.
    pub(super) fn sync_settings(
        &mut self,
        mut settings: ScreenDrawSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        settings.normalize();
        self.export_background = reconcile_export_background(self.export_background, &settings);
        self.tool_select.update(cx, |selector, cx| {
            selector.set_selected_value(&settings.default_tool, window, cx);
        });
        let background =
            background_choice(settings.default_background).unwrap_or(BackgroundChoice::Frozen);
        self.background_select.update(cx, |selector, cx| {
            selector.set_selected_value(&background, window, cx);
        });
        self.thickness.update(cx, |slider, cx| {
            slider.set_value(settings.default_thickness, window, cx);
        });
        self.color_picker.update(cx, |picker, cx| {
            picker.set_value(to_hsla(settings.default_color), window, cx);
        });
        self.settings = settings.clone();
        self.persisted_settings = settings;
        self.error = None;
        cx.notify();
    }

    pub(super) fn sync_settings_if_no_pending_change(
        &mut self,
        settings: ScreenDrawSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_settings.is_none() && self.pending_position.is_none() {
            self.sync_settings(settings, window, cx);
        }
    }

    fn emit_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.normalize();
        self.settings_epoch = self.settings_epoch.wrapping_add(1).max(1);
        self.pending_settings = None;
        let effect = Effect::SettingsChanged(self.settings.clone());
        let result = (self.effects)(effect.clone(), window, cx);
        self.complete_effect(effect, result, window, cx);
    }

    fn emit_settings_debounced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings.normalize();
        self.schedule_effect(Effect::SettingsChanged(self.settings.clone()), window, cx);
    }

    fn schedule_effect(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        let (kind, epoch) = match &effect {
            Effect::SettingsChanged(settings) => {
                self.settings_epoch = self.settings_epoch.wrapping_add(1).max(1);
                self.pending_settings = Some(settings.clone());
                (DebouncedEffect::Settings, self.settings_epoch)
            }
            Effect::NativePositionChanged { native, position } => {
                self.position_epoch = self.position_epoch.wrapping_add(1).max(1);
                self.pending_position = Some((*native, *position));
                (DebouncedEffect::Position, self.position_epoch)
            }
            Effect::Start | Effect::Session(..) | Effect::CloseToolbar(_) => return,
        };

        let view = cx.entity().downgrade();
        let window_handle = window.window_handle();
        let timer = cx.background_executor().timer(SETTINGS_DEBOUNCE);
        cx.spawn(async move |_, cx| {
            timer.await;
            let _ = window_handle.update(cx, |_, window, app| {
                let Some((effect, handler)) = view
                    .update(app, |view, _| {
                        view.take_debounced_effect(kind, epoch)
                            .map(|effect| (effect, view.effects.clone()))
                    })
                    .ok()
                    .flatten()
                else {
                    return;
                };
                let result = handler(effect.clone(), window, app);
                let _ = view.update(app, |view, cx| {
                    view.complete_effect(effect, result, window, cx);
                });
            });
        })
        .detach();
    }

    fn take_debounced_effect(
        &mut self,
        kind: DebouncedEffect,
        expected_epoch: u64,
    ) -> Option<Effect> {
        match kind {
            DebouncedEffect::Settings if self.settings_epoch == expected_epoch => {
                self.pending_settings.take().map(Effect::SettingsChanged)
            }
            DebouncedEffect::Position if self.position_epoch == expected_epoch => self
                .pending_position
                .take()
                .map(|(native, position)| Effect::NativePositionChanged { native, position }),
            _ => None,
        }
    }

    fn complete_effect(
        &mut self,
        effect: Effect,
        result: Result<Option<ScreenDrawSettings>, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(Some(settings)) => {
                let acknowledged_position = self
                    .pending_position
                    .map(|(_, position)| position)
                    .or_else(|| match &effect {
                        Effect::NativePositionChanged { position, .. } => Some(*position),
                        _ => None,
                    });
                let has_pending_settings = self.pending_settings.is_some();
                let presented = merge_acknowledged_settings(
                    &settings,
                    self.pending_settings.as_ref(),
                    acknowledged_position,
                );
                if has_pending_settings {
                    self.settings = presented.clone();
                    self.pending_settings = Some(presented);
                    self.persisted_settings = settings;
                    self.error = None;
                    cx.notify();
                } else {
                    self.sync_settings(settings.clone(), window, cx);
                    self.settings.toolbar_position = presented.toolbar_position;
                    self.persisted_settings = settings;
                }
            }
            Ok(None) => {
                self.error = None;
                cx.notify();
            }
            Err(error) => {
                retain_failed_effect(
                    &effect,
                    &mut self.pending_settings,
                    &mut self.pending_position,
                );
                if let Some(settings) = &self.pending_settings {
                    self.settings = settings.clone();
                }
                if let Some((_, position)) = self.pending_position {
                    self.settings.toolbar_position = Some(position);
                    if let Some(settings) = &mut self.pending_settings {
                        settings.toolbar_position = Some(position);
                    }
                }
                self.error = Some(error);
                cx.notify();
            }
        }
    }

    pub(super) fn cancel_pending_effects(&mut self, cx: &mut Context<Self>) {
        self.settings_epoch = self.settings_epoch.wrapping_add(1).max(1);
        self.position_epoch = self.position_epoch.wrapping_add(1).max(1);
        self.pending_settings = None;
        self.pending_position = None;
        cx.notify();
    }

    /// Persist already-made user preference and verified position changes
    /// before the toolbar retires. Closing itself still emits no settings
    /// write. Invalidating both timers ensures they cannot duplicate a flush.
    pub(super) fn flush_pending_effects(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.settings_epoch = self.settings_epoch.wrapping_add(1).max(1);
        self.position_epoch = self.position_epoch.wrapping_add(1).max(1);

        let mut effects = Vec::with_capacity(2);
        if let Some(settings) = self.pending_settings.take() {
            effects.push(Effect::SettingsChanged(settings));
        }
        // A close or restart may arrive after WM_EXITSIZEMOVE and before
        // the wake task. The newest completion supersedes the older draft.
        if let Some((native, position)) = self.take_move().or(self.pending_position.take()) {
            effects.push(Effect::NativePositionChanged { native, position });
        }

        let mut first_error = None;
        for effect in effects {
            let result = (self.effects)(effect.clone(), window, cx);
            if let Err(error) = &result {
                first_error.get_or_insert_with(|| error.clone());
            }
            self.complete_effect(effect, result, window, cx);
        }

        if let Some(error) = first_error {
            self.error = Some(error.clone());
            cx.notify();
            Err(error)
        } else {
            Ok(())
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub(super) fn native(&self) -> Option<NativeWindow> {
        self.native
    }

    fn lifecycle(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        // Active Close must disarm native input even if saving a recent move
        // fails. The host settles that move after the worker acknowledges.
        if !matches!(effect, Effect::CloseToolbar(Some(_)))
            && self.flush_pending_effects(window, cx).is_err()
        {
            return;
        }
        let result = (self.effects)(effect.clone(), window, cx);
        self.complete_effect(effect, result, window, cx);
    }

    fn apply_live(
        &mut self,
        generation: ScreenDrawGeneration,
        mode: ScreenDrawMode,
        change: LiveAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let action = SessionAction::Live(mode, change);
        if active_generation(&self.state) == Some(generation)
            && self.runtime.is_some_and(|state| state.mode == mode)
            && action.allowed(&self.state, self.exporting)
        {
            self.lifecycle(Effect::Session(generation, action), window, cx);
        }
    }

    fn sync_canvas_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((generation, runtime)) = active_generation(&self.state).zip(self.runtime)
            .filter(|(_, runtime)| !self.exporting && live_mode(&self.state) == Some(runtime.mode)
                && runtime.mode != ScreenDrawMode::Finish)
        else {
            self.editors = None;
            return;
        };
        let custom = match runtime.background {
            CanvasBackground::Solid(color) => color,
            _ => self.settings.custom_background,
        };
        if let Some(editors) = &mut self.editors {
            let previous = std::mem::replace(&mut editors.snapshot, runtime);
            if previous.thickness != runtime.thickness {
                editors.thickness.update(cx, |slider, cx| slider.set_value(runtime.thickness, window, cx));
            }
            if previous.color != runtime.color {
                editors.color.update(cx, |picker, cx| picker.set_value(to_hsla(runtime.color), window, cx));
            }
            if previous.background != runtime.background {
                editors.background.update(cx, |picker, cx| picker.set_value(to_hsla(custom), window, cx));
            }
            return;
        }

        // Recreate subscriptions on each session or mode change. A delayed event
        // from a detached picker must never reach its replacement canvas.
        let mode = runtime.mode;
        let thickness = cx.new(|_| SliderState::new().min(0.5).max(64.).step(0.1).default_value(runtime.thickness));
        let color = cx.new(|cx| ColorPickerState::new(window, cx).default_value(to_hsla(runtime.color)));
        let background = cx.new(|cx| ColorPickerState::new(window, cx).default_value(to_hsla(custom)));
        let mut subscriptions = vec![cx.subscribe_in(
            &thickness, window, move |view, source, event: &SliderEvent, window, cx| {
                if !view.editors.as_ref().is_some_and(|e| e.thickness.entity_id() == source.entity_id()) {
                    return;
                }
                // Preview the drag locally and persist once per completed gesture.
                if let SliderEvent::Release(SliderValue::Single(value)) = event {
                    view.apply_live(generation, mode, LiveAction::Thickness(*value), window, cx);
                } else {
                    cx.notify();
                }
            },
        )];
        for (picker, is_background) in [(&color, false), (&background, true)] {
            subscriptions.push(cx.subscribe_in(
                picker, window, move |view, source, event: &ColorPickerEvent, window, cx| {
                    let ColorPickerEvent::Change(Some(value)) = event else { return };
                    let Some(editors) = &view.editors else { return };
                    let color = from_hsla(*value);
                    let change = if is_background && source.entity_id() == editors.background.entity_id() {
                        LiveAction::Background(CanvasBackground::Solid(color))
                    } else if !is_background && source.entity_id() == editors.color.entity_id() {
                        LiveAction::Color(color)
                    } else {
                        return;
                    };
                    view.apply_live(generation, mode, change, window, cx);
                },
            ));
        }
        self.editors = Some(CanvasEditors {
            snapshot: runtime, thickness, color, background, _subscriptions: subscriptions,
        });
    }

    fn sync_palette_editors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(generation) = active_generation(&self.state).filter(|_| {
            self.palette_expanded && !self.exporting
                && live_mode(&self.state) == Some(ScreenDrawMode::Drawing)
                && self.runtime.is_some_and(|runtime| runtime.mode == ScreenDrawMode::Drawing)
        }) else {
            self.palette_editors = None;
            return;
        };
        if let Some(editors) = self.palette_editors.as_mut().filter(|e| e.generation == generation) {
            for (index, color) in self.settings.palette.iter().copied().enumerate() {
                if editors.colors[index] != color {
                    let picker = &editors.pickers[index];
                    // Keep the active slider's position while its own change
                    // is acknowledged. External changes still update it.
                    if !picker.read(cx).value().is_some_and(|value| from_hsla(value) == color) {
                        picker.update(cx, |picker, cx| picker.set_value(to_hsla(color), window, cx));
                    }
                    editors.colors[index] = color;
                }
            }
            return;
        }

        let mut pickers = Vec::with_capacity(self.settings.palette.len());
        let mut subscriptions = Vec::with_capacity(self.settings.palette.len());
        for (index, color) in self.settings.palette.iter().copied().enumerate() {
            let picker = cx.new(|cx| ColorPickerState::new(window, cx).default_value(to_hsla(color)));
            subscriptions.push(cx.subscribe_in(
                &picker, window, move |view, source, event: &ColorPickerEvent, window, cx| {
                    let ColorPickerEvent::Change(Some(value)) = event else { return };
                    let editors = view.palette_editors.as_ref();
                    if !palette_slot_current(
                        &view.state, view.exporting, view.palette_expanded, generation,
                        editors.map(|editors| editors.generation), source.entity_id(),
                        editors.and_then(|editors| editors.pickers.get(index)).map(|picker| picker.entity_id()),
                    ) {
                        return;
                    }
                    let color = from_hsla(*value);
                    let expected = editors.and_then(|editors| editors.colors.get(index)).copied();
                    let Some(expected) = expected else { return; };
                    if view.settings.palette.get(index) != Some(&expected) || expected == color {
                        return;
                    }
                    view.apply_live(generation, ScreenDrawMode::Drawing,
                        LiveAction::Palette(index, expected, color), window, cx);
                    // A failed persistence attempt must leave the slot at the
                    // acknowledged value, including the open picker.
                    if let Some(acknowledged) = view.settings.palette.get(index).copied()
                    {
                        if acknowledged != color {
                            source.update(cx, |picker, cx| picker.set_value(to_hsla(acknowledged), window, cx));
                        }
                        if let Some(editors) = &mut view.palette_editors
                            && editors.generation == generation
                        {
                            editors.colors[index] = acknowledged;
                        }
                    }
                },
            ));
            pickers.push(picker);
        }
        self.palette_editors = Some(PaletteEditors {
            generation, colors: self.settings.palette, pickers, _subscriptions: subscriptions,
        });
    }

    fn canvas_controls(
        &self,
        generation: ScreenDrawGeneration,
        runtime: NativeRuntimeState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = runtime.mode;
        let button = |id: &'static str, label: &'static str, change: LiveAction, cx: &mut Context<Self>| {
            Button::new(id).small().label(label).on_click(cx.listener(move |view, _, window, cx| {
                view.apply_live(generation, mode, change, window, cx);
            }))
        };
        let column = || div().flex().flex_col().gap_1().flex_shrink_0();
        let mut controls = column().when(self.settings.toolbar_orientation == ToolbarOrientation::Horizontal,
            |panel| panel.flex_row().gap_2());
        if let Some(editors) = &self.editors && mode == ScreenDrawMode::Drawing {
            let mut tools = column().child(Label::new("Tool").id("screen-draw-live-tool"));
            for pair in TOOLS.chunks(2) {
                tools = tools.child(div().flex().gap_1().children(pair.iter().copied().map(|tool| {
                    let label = tool_label(tool);
                    button(label, label, LiveAction::Tool(tool), cx)
                        .selected(tool == runtime.tool).w(px(110.))
                })));
            }
            let mut ink = column().w(px(214.))
                .child(Label::new(format!("Thickness {:.1}", editors.thickness.read(cx).value().end())).id("screen-draw-live-thickness"))
                .child(Slider::new(&editors.thickness).accessibility_label("Thickness").w_full())
                .child(Label::new("Color").id("screen-draw-live-color"));
            for range in [0..6, 6..9] {
                ink = ink.child(div().flex().gap_1().children(range.map(|index| {
                    let color = self.settings.palette[index];
                    Button::new(("screen-draw-live-palette", index)).ghost().small()
                        .accessibility_label(format!("Color {}", index + 1))
                        .tooltip(format!("Color {}", index + 1))
                        .selected(runtime.color == color)
                        .child(div().size(px(18.)).bg(to_hsla(color)).border_1()
                            .border_color(to_hsla(if runtime.color == color {
                                RgbaColor::WHITE
                            } else { RgbaColor::rgba(128, 128, 128, 255) })))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.apply_live(generation, mode, LiveAction::Color(color), window, cx);
                        }))
                })));
            }
            controls = controls.child(tools).child(ink
                .child(ColorPicker::new(&editors.color).accessibility_label("Custom ink color").small())
                .child(Button::new("screen-draw-expand-palette").small()
                    .label("Edit palette").selected(self.palette_expanded)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if active_generation(&view.state) == Some(generation)
                            && live_mode(&view.state) == Some(mode) && !view.exporting
                        {
                            view.palette_expanded = !view.palette_expanded;
                            if !view.palette_expanded {
                                view.palette_editors = None;
                            }
                            cx.notify();
                        }
                    }))));
            if self.palette_expanded && let Some(palette_editors) = &self.palette_editors {
                let mut palette = column()
                    .child(Label::new("Expanded palette").id("screen-draw-expanded-palette"))
                    .child(Label::new("Click a swatch to edit that persisted slot.").id("screen-draw-palette-hint"));
                for (row, pickers) in palette_editors.pickers.chunks(6).enumerate() {
                    palette = palette.child(div().flex().gap_1().children(
                        pickers.iter().enumerate().map(|(offset, picker)| {
                            let index = row * 6 + offset;
                            let label = format!("Color {}", index + 1);
                            div().id(("screen-draw-edit-palette-slot", index))
                                .tooltip({
                                    let label = label.clone();
                                    move |_, cx| cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(label.clone())).into()
                                })
                                .child(ColorPicker::new(picker).accessibility_label(label).small())
                        }),
                    ));
                }
                controls = controls.child(palette);
            }
        }
        let mut history = column();
        if mode != ScreenDrawMode::Finish {
            history = history.child(div().flex().gap_1()
                .child(button("screen-draw-undo", "Undo", LiveAction::Undo, cx))
                .child(button("screen-draw-redo", "Redo", LiveAction::Redo, cx)));
        }
        history = history.child(button("screen-draw-eye", "Show annotations",
            LiveAction::Visibility(!runtime.annotations_visible), cx).selected(runtime.annotations_visible));
        if let Some(editors) = &self.editors {
            let mut backgrounds = column().child(Label::new("Canvas background").id("screen-draw-canvas-heading"));
            let custom = match runtime.background {
                CanvasBackground::Solid(color) => color,
                _ => self.settings.custom_background,
            };
            for (id, label, value) in [
                ("screen-draw-frozen", "Frozen desktop", CanvasBackground::FrozenDesktop),
                ("screen-draw-white", "Whiteboard", CanvasBackground::White),
                ("screen-draw-black", "Blackboard", CanvasBackground::Black),
                ("screen-draw-custom", "Custom", CanvasBackground::Solid(custom)),
            ] {
                backgrounds = backgrounds.child(button(id, label, LiveAction::Background(value), cx)
                    .selected(runtime.background == value));
            }
            controls = controls.child(backgrounds.child(
                ColorPicker::new(&editors.background).accessibility_label("Custom canvas color").small()
            ));
            history = history.child(button("screen-draw-clear", "Clear", LiveAction::Clear, cx));
            if mode == ScreenDrawMode::Drawing {
                history = history.child(button("screen-draw-ghost", "Ghost", LiveAction::Ghost, cx));
            }
        }
        controls.child(history)
    }

    fn session_controls(
        &self,
        generation: ScreenDrawGeneration,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let horizontal = self.settings.toolbar_orientation == ToolbarOrientation::Horizontal;
        let mut controls = div()
            .flex()
            .flex_col()
            .gap_2()
            .flex_shrink_0()
            .when(horizontal, |controls| controls.flex_row());
        if self.exporting {
            return controls.child(Label::new("Exporting…").id("screen-draw-exporting"));
        }
        if let Some(runtime) = self.runtime.filter(|s| live_mode(&self.state) == Some(s.mode)) {
            controls = controls.child(self.canvas_controls(generation, runtime, cx));
        }
        let mut actions = vec![
            ("Finish", SessionAction::Finish),
            ("Resume Drawing", SessionAction::Resume),
        ];
        if matches!(
            self.state,
            ScreenDrawState::Finish { .. } | ScreenDrawState::DisplayChanged { .. }
        ) {
            if matches!(self.state, ScreenDrawState::DisplayChanged { .. }) {
                controls = controls
                    .child(Label::new("Display layout changed. The session is safely paused.")
                        .id("screen-draw-display-changed").text_color(rgb(0xB7791F)))
                    .child(Label::new("Drawing cannot resume, but the original capture and annotations remain exportable.")
                        .id("screen-draw-retained-capture"));
            }
            let mut backgrounds = div()
                .flex()
                .flex_col()
                .gap_1()
                .flex_shrink_0()
                .child(Label::new(export_heading(&self.state)).id("screen-draw-export-title"))
                .child(Label::new("Export background").id("screen-draw-export-heading"));
            for (index, (label, background)) in [
                ("Frozen desktop", ExportBackground::FrozenDesktop),
                ("Transparent", ExportBackground::Transparent),
                ("White", ExportBackground::White),
                ("Black", ExportBackground::Black),
                (
                    "Custom color",
                    ExportBackground::Solid(self.settings.custom_background),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                backgrounds = backgrounds.child(
                    Button::new(("screen-draw-export-background", index))
                        .small()
                        .label(label)
                        .selected(self.export_background == background)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if active_generation(&view.state) == Some(generation) && !view.exporting
                            {
                                view.export_background = background;
                                cx.notify();
                            }
                        })),
                );
            }
            controls = controls.child(backgrounds);
            for (label, destination, region) in [
                ("Copy full image", ExportDestination::Clipboard, false),
                ("Save full image", ExportDestination::File, false),
                (
                    "Open full image in Screenshot Editor",
                    ExportDestination::ScreenshotEditor,
                    false,
                ),
                ("Copy region", ExportDestination::Clipboard, true),
                ("Save region", ExportDestination::File, true),
                (
                    "Open region in Screenshot Editor",
                    ExportDestination::ScreenshotEditor,
                    true,
                ),
            ] {
                actions.push((
                    label,
                    SessionAction::Export {
                        destination,
                        background: self.export_background,
                        region,
                    },
                ));
            }
        }
        if let Some(mode) = discard_mode(&self.state) {
            actions.push(("Discard / New Capture", SessionAction::Discard(mode)));
        }
        let mut column = div().flex().flex_col().gap_1().flex_shrink_0();
        for (index, (label, action)) in actions.into_iter().enumerate() {
            if index == 5 {
                controls = controls.child(column);
                column = div().flex().flex_col().gap_1().flex_shrink_0();
            }
            if action.allowed(&self.state, self.exporting) {
                column = column.child(Button::new(("screen-draw-session-action", index))
                    .small().label(label).on_click(cx.listener(move |view, _, window, cx| {
                        if active_generation(&view.state) == Some(generation)
                            && action.allowed(&view.state, view.exporting)
                            && !matches!(action, SessionAction::Export { background, .. } if background != view.export_background)
                        {
                            view.lifecycle(Effect::Session(generation, action), window, cx);
                        }
                    })));
            }
        }
        controls.child(column)
    }

    fn select_palette_color(
        &mut self,
        color: RgbaColor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if active_generation(&self.state).is_some() || self.settings.default_color == color {
            return;
        }
        self.settings.default_color = color;
        self.color_picker.update(cx, |picker, cx| {
            picker.set_value(to_hsla(color), window, cx);
        });
        self.emit_settings(window, cx);
    }

    fn palette_row(
        &self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div().flex().gap_1().children(range.map(|index| {
            let color = self.settings.palette[index];
            let selected = self.settings.default_color == color;
            Button::new(SharedString::from(format!("screen-draw-palette-{index}")))
                .accessibility_label(format!("Color {}", index + 1))
                .tooltip(format!("Color {}", index + 1))
                .ghost()
                .selected(selected)
                .child(
                    div()
                        .size(px(18.))
                        .bg(to_hsla(color))
                        .border_1()
                        .border_color(to_hsla(if selected {
                            RgbaColor::WHITE
                        } else {
                            RgbaColor::rgba(128, 128, 128, 255)
                        })),
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.select_palette_color(color, window, cx);
                }))
        }))
    }

    fn render_defaults(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("screen-draw-idle-defaults")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Label::new("Tool").id("screen-draw-tool-label"))
                    .child(
                        Select::new(&self.tool_select)
                            .id("screen-draw-default-tool")
                            .accessibility_label("Default tool")
                            .w(px(150.)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Label::new("Thickness").id("screen-draw-thickness-label"))
                    .child(
                        Label::new(format!("{:.1}", self.settings.default_thickness))
                            .id("screen-draw-thickness-value"),
                    ),
            )
            .child(
                Slider::new(&self.thickness)
                    .accessibility_label("Default thickness")
                    .w_full(),
            )
            .child(self.palette_row(0..6, cx))
            .child(self.palette_row(6..9, cx))
            .child(
                ColorPicker::new(&self.color_picker)
                    .accessibility_label("Default color")
                    .small(),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Label::new("Background").id("screen-draw-background-label"))
                    .child(
                        Select::new(&self.background_select)
                            .id("screen-draw-default-background")
                            .accessibility_label("Default background")
                            .w(px(150.)),
                    ),
            )
    }
}

fn active_generation(state: &ScreenDrawState) -> Option<ScreenDrawGeneration> {
    match state {
        ScreenDrawState::NoSession | ScreenDrawState::Failed { .. } => None,
        state => state.generation(),
    }
}

fn state_label(state: &ScreenDrawState) -> &'static str {
    match state {
        ScreenDrawState::NoSession => "Idle",
        ScreenDrawState::AwaitingLauncherParking { .. } => "Preparing capture",
        ScreenDrawState::Capturing { .. } => "Capturing",
        ScreenDrawState::Drawing { .. } => "Drawing",
        ScreenDrawState::Ghost { .. } => "Ghost",
        ScreenDrawState::Finish { .. } => "Finish",
        ScreenDrawState::SelectingRegion { .. } => "Selecting region",
        ScreenDrawState::AwaitingNativeTeardown { .. } => "Closing previous capture",
        ScreenDrawState::DisplayChanged { .. } => "Display changed",
        ScreenDrawState::Failed { .. } => "Capture failed",
    }
}

impl Render for ScreenDrawToolbar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_canvas_editors(window, cx);
        self.sync_palette_editors(window, cx);
        let horizontal = self.settings.toolbar_orientation == ToolbarOrientation::Horizontal;
        let generation = active_generation(&self.state);
        let idle = generation.is_none();
        let mut contents = div()
            .id("screen-draw-idle-toolbar")
            .size_full()
            .flex()
            .gap_2()
            .p_2();
        contents = if horizontal {
            contents.flex_row().overflow_x_scroll()
        } else {
            contents.flex_col().overflow_y_scroll()
        };

        contents
            .track_focus(&self.focus)
            .key_context("ScreenDrawToolbar")
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.is_held || window.default_prevented() || view.exporting
                    || view.editors.as_ref().is_some_and(|e| {
                        e.color.read(cx).is_open() || e.background.read(cx).is_open()
                    })
                    || view.palette_editors.as_ref().is_some_and(|e| {
                        e.pickers.iter().any(|picker| picker.read(cx).is_open())
                    })
                    || !matches!(view.state, ScreenDrawState::Drawing { .. })
                    || window.has_active_dialog(cx) || window.has_active_prompt()
                    || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                {
                    return;
                }
                let Some(generation) = active_generation(&view.state) else { return };
                let Some(input) = toolbar_shortcut_input(&event.keystroke.key, event.keystroke.modifiers) else { return };
                let Some(action) = resolve_local_shortcut(&view.settings, input) else { return };
                window.prevent_default();
                cx.stop_propagation();
                view.lifecycle(Effect::Session(generation, SessionAction::Shortcut(action)), window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(Label::new("Screen Draw").id("screen-draw-title"))
                            .when(idle, |title| {
                                title.child(
                                    Button::new("screen-draw-toggle-orientation")
                                        .accessibility_label(
                                            match self.settings.toolbar_orientation {
                                                ToolbarOrientation::Vertical => {
                                                    "Use horizontal layout"
                                                }
                                                ToolbarOrientation::Horizontal => {
                                                    "Use vertical layout"
                                                }
                                            },
                                        )
                                        .ghost()
                                        .small()
                                        .label("↔")
                                        .on_click(cx.listener(|view, _, window, cx| {
                                            if active_generation(&view.state).is_some() {
                                                return;
                                            }
                                            view.settings.toolbar_orientation =
                                                match view.settings.toolbar_orientation {
                                                    ToolbarOrientation::Vertical => {
                                                        ToolbarOrientation::Horizontal
                                                    }
                                                    ToolbarOrientation::Horizontal => {
                                                        ToolbarOrientation::Vertical
                                                    }
                                                };
                                            view.emit_settings(window, cx);
                                        })),
                                )
                            }),
                    )
                    .child(Label::new(state_label(&self.state)).id("screen-draw-state")),
            )
            .when(idle, |contents| {
                contents
                    .child(
                        Button::new("screen-draw-start")
                            .when(!horizontal, |button| {
                                button.self_start().h(px(28.)).mt(px(4.))
                            })
                            .label("Start / New Capture")
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.lifecycle(Effect::Start, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                Button::new("screen-draw-defaults-toggle")
                                    .ghost()
                                    .accessibility_label("Defaults")
                                    .when(!horizontal, |button| button.self_start().h(px(28.)))
                                    .label(if horizontal {
                                        "Defaults"
                                    } else if self.defaults_expanded {
                                        "▼ Defaults"
                                    } else {
                                        "▶ Defaults"
                                    })
                                    .on_click(cx.listener(|view, _, _, cx| {
                                        view.defaults_expanded = !view.defaults_expanded;
                                        cx.notify();
                                    })),
                            )
                            .when(self.defaults_expanded, |panel| {
                                panel.child(self.render_defaults(cx))
                            }),
                    )
            })
            .when_some(generation, |contents, generation| {
                contents.child(self.session_controls(generation, cx))
            })
            .child(
                Button::new("screen-draw-close-toolbar")
                    .when(idle && !horizontal, |button| {
                        button.self_start().h(px(28.)).mt(px(2.))
                    })
                    .label(if idle {
                        "Close Toolbar"
                    } else {
                        "Close Screen Draw"
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.lifecycle(Effect::CloseToolbar(generation), window, cx);
                    })),
            )
            .when_some(self.error.clone(), |content, error| {
                content.child(
                    Label::new(error)
                        .id("screen-draw-toolbar-error")
                        .text_color(rgb(0xB42318)),
                )
            })
    }
}

fn toolbar_shortcut_input(key: &str, modifiers: Modifiers) -> Option<LocalShortcutInput> {
    let key = match key {
        "[" | "openbracket" => LocalShortcutKey::OpenBracket,
        "]" | "closebracket" => LocalShortcutKey::CloseBracket,
        _ => LocalShortcutKey::Standard(multi_launcher::hotkey::parse_hotkey(key)?.key),
    };
    Some(LocalShortcutInput {
        key,
        modifiers: LocalShortcutModifiers {
            ctrl: modifiers.control,
            shift: modifiers.shift,
            alt: modifiers.alt,
            win: modifiers.platform,
        },
        text_editing: false,
    })
}

fn background_choice(background: CanvasBackground) -> Option<BackgroundChoice> {
    match background {
        CanvasBackground::FrozenDesktop => Some(BackgroundChoice::Frozen),
        CanvasBackground::White => Some(BackgroundChoice::White),
        CanvasBackground::Black => Some(BackgroundChoice::Black),
        CanvasBackground::Solid(_) => Some(BackgroundChoice::Custom),
    }
}

fn tool_label(tool: ScreenDrawTool) -> &'static str {
    match tool {
        ScreenDrawTool::Pen => "Pen",
        ScreenDrawTool::Highlighter => "Highlighter",
        ScreenDrawTool::StraightLine => "Line",
        ScreenDrawTool::Arrow => "Arrow",
        ScreenDrawTool::Rectangle => "Rectangle",
        ScreenDrawTool::Ellipse => "Ellipse",
        ScreenDrawTool::Text => "Text",
        ScreenDrawTool::Eraser => "Eraser",
        ScreenDrawTool::FadingInk => "Fading Ink",
        ScreenDrawTool::Eyedropper => "Eyedropper",
    }
}

fn to_hsla(color: RgbaColor) -> Hsla {
    let [red, green, blue, alpha] = color.channels();
    Rgba {
        r: f32::from(red) / 255.0,
        g: f32::from(green) / 255.0,
        b: f32::from(blue) / 255.0,
        a: f32::from(alpha) / 255.0,
    }
    .into()
}

fn from_hsla(color: Hsla) -> RgbaColor {
    let color = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    RgbaColor::rgba(
        channel(color.r),
        channel(color.g),
        channel(color.b),
        channel(color.a),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        Effect, ForegroundIdentity, NativeWindow, merge_acknowledged_settings, retain_failed_effect,
    };
    use multi_launcher::screen_draw::{DesktopPoint, ScreenDrawSettings, ScreenDrawTool};

    #[test]
    fn screen_draw_palette_edits_require_the_current_slot_and_drawing_session() {
        use super::{LiveAction, RgbaColor, ScreenDrawMode, ScreenDrawState, palette_slot_current};
        let generation = multi_launcher::screen_draw::ScreenDrawController::default()
            .request_start().unwrap();
        let drawing = ScreenDrawState::Drawing { generation };
        let slot = super::gpui::EntityId::from(7);
        let other_slot = super::gpui::EntityId::from(8);
        assert!(palette_slot_current(&drawing, false, true, generation, Some(generation), slot, Some(slot)));
        assert!(!palette_slot_current(&drawing, true, true, generation, Some(generation), slot, Some(slot)));
        assert!(!palette_slot_current(&drawing, false, false, generation, Some(generation), slot, Some(slot)));
        assert!(!palette_slot_current(&drawing, false, true, generation, None, slot, Some(slot)));
        assert!(!palette_slot_current(&drawing, false, true, generation, Some(generation), slot, Some(other_slot)));
        for state in [
            ScreenDrawState::Ghost { generation },
            ScreenDrawState::Finish { generation },
            ScreenDrawState::DisplayChanged { generation },
        ] {
            assert!(!palette_slot_current(&state, false, true, generation, Some(generation), slot, Some(slot)));
        }

        let baseline = ScreenDrawSettings::default();
        let ink = RgbaColor::rgba(17, 93, 201, 127);
        let edited = LiveAction::Palette(23, baseline.palette[23], ink).preferences(&baseline).unwrap();
        assert_eq!(edited.palette[23], ink);
        assert_eq!(edited.palette[..23], baseline.palette[..23]);
        assert_eq!(edited.default_color, ink);
        assert!(LiveAction::Palette(24, baseline.palette[23], ink).preferences(&baseline).is_none());
        assert!(LiveAction::Palette(23, ink, RgbaColor::WHITE).preferences(&baseline).is_none());
        assert_eq!(super::live_mode(&drawing), Some(ScreenDrawMode::Drawing));
    }

    #[test]
    fn screen_draw_display_change_keeps_original_capture_export_only() {
        use super::{ScreenDrawState, SessionAction, export_heading};
        use multi_launcher::screen_draw::{ExportBackground, ExportDestination};
        let generation = multi_launcher::screen_draw::ScreenDrawController::default()
            .request_start().unwrap();
        let changed = ScreenDrawState::DisplayChanged { generation };
        assert_eq!(export_heading(&changed), "Export Original Capture");
        assert_eq!(export_heading(&ScreenDrawState::Finish { generation }), "Export");
        for destination in [
            ExportDestination::Clipboard,
            ExportDestination::File,
            ExportDestination::ScreenshotEditor,
        ] {
            let export = |region| SessionAction::Export {
                destination, background: ExportBackground::FrozenDesktop, region,
            };
            assert!(export(false).allowed(&changed, false));
            assert!(!export(false).allowed(&changed, true));
            assert!(!export(true).allowed(&changed, false));
        }
        assert!(!SessionAction::Resume.allowed(&changed, false));
    }

    #[::core::prelude::v1::test]
    fn screen_draw_discard_requires_exact_active_mode_and_no_export() {
        use super::{ScreenDrawMode, ScreenDrawState, SessionAction};
        let generation = multi_launcher::screen_draw::ScreenDrawController::default()
            .request_start().unwrap();
        for (mode, state) in [
            (ScreenDrawMode::Drawing, ScreenDrawState::Drawing { generation }),
            (ScreenDrawMode::Ghost, ScreenDrawState::Ghost { generation }),
            (ScreenDrawMode::Finish, ScreenDrawState::Finish { generation }),
            (ScreenDrawMode::DisplayChanged, ScreenDrawState::DisplayChanged { generation }),
        ] {
            let discard = SessionAction::Discard(mode);
            assert!(discard.allowed(&state, false));
            assert!(!discard.allowed(&state, true));
            assert!(!discard.allowed(&ScreenDrawState::AwaitingNativeTeardown { generation }, false));
            assert!(!discard.allowed(&ScreenDrawState::SelectingRegion { generation }, false));
            assert!(!discard.allowed(&ScreenDrawState::NoSession, false));
            assert_eq!(discard.allowed(&ScreenDrawState::Drawing { generation }, false),
                mode == ScreenDrawMode::Drawing);
        }
    }

    #[test]
    fn screen_draw_live_controls_follow_mode_and_reject_stale_or_busy_actions() {
        use super::{CanvasBackground, LiveAction::*, RgbaColor, ScreenDrawMode, ScreenDrawState, SessionAction};
        let generation = multi_launcher::screen_draw::ScreenDrawController::default()
            .request_start().unwrap();
        let drawing = ScreenDrawState::Drawing { generation };
        let ghost = ScreenDrawState::Ghost { generation };
        let finish = ScreenDrawState::Finish { generation };
        for (change, in_ghost, in_finish) in [
            (Tool(ScreenDrawTool::Pen), false, false),
            (Color(RgbaColor::WHITE), false, false),
            (Palette(23, RgbaColor::WHITE, RgbaColor::BLACK), false, false),
            (Thickness(0.5), false, false),
            (Thickness(64.), false, false),
            (Ghost, false, false),
            (Undo, true, false),
            (Redo, true, false),
            (Clear, true, false),
            (Background(CanvasBackground::White), true, false),
            (Visibility(false), true, true),
        ] {
            for (mode, state, expected) in [
                (ScreenDrawMode::Drawing, &drawing, true),
                (ScreenDrawMode::Ghost, &ghost, in_ghost),
                (ScreenDrawMode::Finish, &finish, in_finish),
            ] {
                let action = SessionAction::Live(mode, change);
                assert_eq!(action.allowed(state, false), expected, "{action:?}");
                assert!(!action.allowed(state, true));
                for stale in [&drawing, &ghost, &finish, &ScreenDrawState::NoSession,
                    &ScreenDrawState::DisplayChanged { generation },
                    &ScreenDrawState::SelectingRegion { generation },
                    &ScreenDrawState::AwaitingNativeTeardown { generation }] {
                    if stale != state {
                        assert!(!action.allowed(stale, false));
                    }
                }
            }
        }
        for value in [0.4, 64.1, f32::NAN, f32::INFINITY] {
            assert!(!SessionAction::Live(ScreenDrawMode::Drawing, Thickness(value))
                .allowed(&drawing, false));
        }
    }

    #[test]
    fn toolbar_keys_use_the_canvas_shortcut_table_and_exact_modifiers() {
        use multi_launcher::screen_draw::hotkeys::{LocalShortcutAction, resolve_local_shortcut};
        let settings = ScreenDrawSettings::default();
        let resolve = |key, modifiers| {
            let input = super::toolbar_shortcut_input(key, modifiers).unwrap();
            resolve_local_shortcut(&settings, input)
        };
        assert_eq!(resolve("p", super::Modifiers::default()), Some(LocalShortcutAction::Tool(ScreenDrawTool::Pen)));
        assert_eq!(resolve("[", super::Modifiers::default()), Some(LocalShortcutAction::DecreaseThickness));
        assert_eq!(resolve("z", super::Modifiers { control: true, ..Default::default() }), Some(LocalShortcutAction::Undo));
        assert_eq!(resolve("z", super::Modifiers { control: true, alt: true, ..Default::default() }), None);
        assert!(!super::SessionAction::Shortcut(LocalShortcutAction::Undo).allowed(
            &multi_launcher::screen_draw::ScreenDrawState::NoSession, false
        ));
    }

    #[test]
    fn screen_draw_export_actions_require_finish_or_original_capture() {
        use multi_launcher::screen_draw::{
            ExportBackground, ExportDestination, ScreenDrawController, ScreenDrawState,
        };
        let generation = ScreenDrawController::default().request_start().unwrap();
        for destination in [
            ExportDestination::Clipboard,
            ExportDestination::File,
            ExportDestination::ScreenshotEditor,
        ] {
            for region in [false, true] {
                let action = super::SessionAction::Export {
                    destination,
                    background: ExportBackground::Transparent,
                    region,
                };
                assert!(action.allowed(&ScreenDrawState::Finish { generation }, false));
                assert!(!action.allowed(&ScreenDrawState::Finish { generation }, true));
                assert!(!action.allowed(&ScreenDrawState::Drawing { generation }, false));
                assert!(!action.allowed(&ScreenDrawState::SelectingRegion { generation }, false));
                assert_eq!(
                    action.allowed(&ScreenDrawState::DisplayChanged { generation }, false),
                    !region
                );
            }
        }
    }

    #[test]
    fn toolbar_close_tracks_the_live_generation_and_failure_restores_idle_actions() {
        use multi_launcher::screen_draw::{ScreenDrawController, ScreenDrawState};

        let mut controller = ScreenDrawController::default();
        let generation = controller.request_start().unwrap();
        assert_eq!(
            super::active_generation(controller.state()),
            Some(generation)
        );
        controller.launcher_parked(generation).unwrap();
        assert_eq!(
            super::active_generation(controller.state()),
            Some(generation)
        );
        controller
            .capture_failed(generation, "capture failed")
            .unwrap();
        assert_eq!(super::active_generation(controller.state()), None);
        let replacement = controller.request_start().unwrap();
        controller.launcher_parked(replacement).unwrap();
        controller.capture_succeeded(replacement).unwrap();
        assert_eq!(
            super::active_generation(controller.state()),
            Some(replacement)
        );
        assert_ne!(generation, replacement);
        assert_eq!(
            super::active_generation(&ScreenDrawState::AwaitingNativeTeardown {
                generation: replacement
            }),
            Some(replacement)
        );
        controller.close();
        assert_eq!(super::active_generation(controller.state()), None);
    }

    #[test]
    fn position_acknowledgement_preserves_a_newer_pending_preference_draft() {
        let acknowledged = ScreenDrawSettings::default();
        let mut pending = acknowledged.clone();
        pending.default_tool = ScreenDrawTool::Arrow;
        pending.default_thickness = 4.5;
        let position = DesktopPoint::new(-1200, 48);

        let presented = merge_acknowledged_settings(&acknowledged, Some(&pending), Some(position));

        assert_eq!(presented.default_tool, ScreenDrawTool::Arrow);
        assert_eq!(presented.default_thickness, 4.5);
        assert_eq!(presented.toolbar_position, Some(position));
    }

    #[test]
    fn failed_settings_write_remains_pending_and_does_not_replace_a_newer_request() {
        let failed = ScreenDrawSettings::default();
        let mut newer = failed.clone();
        newer.default_tool = ScreenDrawTool::Arrow;
        let mut pending = None;
        let mut pending_position = None;

        retain_failed_effect(
            &Effect::SettingsChanged(failed.clone()),
            &mut pending,
            &mut pending_position,
        );
        assert_eq!(pending, Some(failed.clone()));

        pending = Some(newer.clone());
        retain_failed_effect(
            &Effect::SettingsChanged(failed),
            &mut pending,
            &mut pending_position,
        );
        assert_eq!(pending, Some(newer));
    }

    #[test]
    fn failed_position_write_remains_pending_without_replacing_a_newer_position() {
        let native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 1,
                process_id: 2,
                thread_id: 3,
            },
        };
        let failed = DesktopPoint::new(-1200, 48);
        let newer = DesktopPoint::new(-1000, 60);
        let mut pending_settings = None;
        let mut pending_position = None;

        retain_failed_effect(
            &Effect::NativePositionChanged {
                native,
                position: failed,
            },
            &mut pending_settings,
            &mut pending_position,
        );
        assert_eq!(pending_position, Some((native, failed)));

        pending_position = Some((native, newer));
        retain_failed_effect(
            &Effect::NativePositionChanged {
                native,
                position: failed,
            },
            &mut pending_settings,
            &mut pending_position,
        );
        assert_eq!(pending_position, Some((native, newer)));
    }
}
