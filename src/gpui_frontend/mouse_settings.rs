use super::*;
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};

use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::coordinate_tool::{
    ClickEffectStyle, CoordinateEffectsStatus, CoordinateSpace, CoordinateToolPreferences,
    CoordinateToolRuntimeState, HudDetail, ZoomMode,
};
use utility_host::HostedUtility;
use utility_mount::{MountOwner, MountReceipt, UtilityPopup};
use floating_workspace::PointerKind;
mod jump;

pub(super) const KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::MouseSettings;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 600.,
    height: 680.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 400.,
    height: 280.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

fn gesture_mouse_settings_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    let action = if effective.eq_ignore_ascii_case("mouse settings") { "mouse:settings" }
        else if effective.eq_ignore_ascii_case("mouse click settings") { "mouse:click:settings" } else { return false; };
    let plugin = multi_launcher::plugins::mouse::MousePlugin;
    results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "mouse")
        && row.action.action == action && row.action.args.is_none()
        && search_providers::search_routed([&plugin as &dyn multi_launcher::plugin::Plugin], &effective, enabled, caps)
            .iter().any(|(name, current)| name == "mouse" && current == &row.action)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

struct GestureMouseOpen {
    receipt: gesture_query::GestureMouseSettingsReceipt,
    source: utility_host::ColdUtilityOrigin,
    owner: EntityId,
    mount: MountReceipt,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

fn mouse_gesture_rollback_current<T: PartialEq>(owner: T, current: Option<T>, mount_owned: bool, popup_conflict: bool) -> bool {
    current == Some(owner) && mount_owned && !popup_conflict
}

fn mouse_gesture_popup_current(panel: &Panel, mount: &MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<Panel>) -> bool {
    let contexts = window.context_stack();
    mount.is_current() && mount.matches(&panel.mount) && panel.open && !panel.pending && !panel.rehosting && panel.gesture_open.is_none()
        && panel.popout && panel.host == window.window_handle().window_id() && panel.native == Some(native)
        && checked_native_window(window).ok().flatten() == Some(native) && checked_hash_popup_visible(native)
        && !window.has_active_dialog(cx) && !window.has_active_prompt()
        && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
        && !context_stack_has_primary(&contexts, "AlertDialog")
}

#[derive(Clone)]
pub(super) struct Draft {
    baseline: CoordinateToolPreferences,
    draft: CoordinateToolPreferences,
    error: Option<String>,
}
impl Draft {
    fn new(current: CoordinateToolPreferences) -> Self {
        Self {
            baseline: current.clone(),
            draft: current,
            error: None,
        }
    }
    fn dirty(&self) -> bool {
        self.baseline != self.draft
    }
    fn sync(&mut self, current: CoordinateToolPreferences) {
        if !self.dirty() {
            self.reset(current);
        }
    }
    fn reset(&mut self, current: CoordinateToolPreferences) {
        *self = Self::new(current);
    }
    fn settle(&mut self, result: Result<CoordinateToolPreferences, String>) {
        match result {
            Ok(current) => self.reset(current),
            Err(error) => self.error = Some(error),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Group {
    Coordinates,
    Click,
    Crosshair,
    Halo,
    Magnifier,
}
pub(super) fn control_id(id: &str) -> Option<&'static str> {
    const IDS: &[&str] = &[
        "mouse.coordinate_space",
        "mouse.hud_detail",
        "mouse.cursor_offset.x",
        "mouse.cursor_offset.y",
        "mouse.click.style",
        "mouse.click.color",
        "mouse.click.size",
        "mouse.click.opacity",
        "mouse.click.duration",
        "mouse.crosshair.color",
        "mouse.crosshair.thickness",
        "mouse.crosshair.arm_length",
        "mouse.crosshair.center_gap",
        "mouse.crosshair.opacity",
        "mouse.crosshair.virtual_desktop_guides",
        "mouse.crosshair.high_contrast_outline",
        "mouse.halo.radius",
        "mouse.halo.inversion_strength",
        "mouse.halo.outline_enabled",
        "mouse.halo.outline_color",
        "mouse.halo.outline_thickness",
        "mouse.magnifier.mode",
        "mouse.magnifier.zoom_factor",
        "mouse.magnifier.diameter",
        "mouse.magnifier.offset_x",
        "mouse.magnifier.offset_y",
        "mouse.magnifier.outline_enabled",
        "mouse.magnifier.outline_color",
        "mouse.magnifier.outline_thickness",
        "mouse.click.session_enabled",
        "mouse.crosshair.session_enabled",
        "mouse.halo.session_enabled",
        "mouse.magnifier.session_enabled",
        "mouse.hud.session_enabled",
        "mouse.cursor_offset",
        "mouse.session_effects",
    ];
    IDS.iter().copied().find(|candidate| *candidate == id)
}

pub(super) fn control_group(id: &str) -> Group {
    if id.starts_with("mouse.click.") {
        Group::Click
    } else if id.starts_with("mouse.crosshair.") {
        Group::Crosshair
    } else if id.starts_with("mouse.halo.") {
        Group::Halo
    } else if id.starts_with("mouse.magnifier.") {
        Group::Magnifier
    } else {
        Group::Coordinates
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Hud,
    Click,
    Crosshair,
    Halo,
    Magnifier,
}
trait SessionModes {
    fn set_hud(&mut self, enabled: bool) -> Result<(), String>;
    fn set_click(&mut self, enabled: bool) -> Result<(), String>;
    fn set_crosshair(&mut self, enabled: bool) -> Result<(), String>;
    fn set_halo(&mut self, enabled: bool) -> Result<(), String>;
    fn set_magnifier(&mut self, enabled: bool) -> Result<(), String>;
}
impl SessionModes for CoordinateToolController {
    fn set_hud(&mut self, enabled: bool) -> Result<(), String> {
        self.set_hud_enabled(enabled)
    }
    fn set_click(&mut self, enabled: bool) -> Result<(), String> {
        self.set_click_enabled(enabled)
    }
    fn set_crosshair(&mut self, enabled: bool) -> Result<(), String> {
        self.set_crosshair_enabled(enabled)
    }
    fn set_halo(&mut self, enabled: bool) -> Result<(), String> {
        self.set_halo_enabled(enabled)
    }
    fn set_magnifier(&mut self, enabled: bool) -> Result<(), String> {
        self.set_zoom_enabled(enabled)
    }
}
impl Mode {
    fn enabled(self, s: &CoordinateToolRuntimeState) -> bool {
        match self {
            Self::Hud => s.hud_enabled(),
            Self::Click => s.click_enabled(),
            Self::Crosshair => s.crosshair_enabled(),
            Self::Halo => s.halo_enabled(),
            Self::Magnifier => s.zoom_enabled(),
        }
    }
    fn set(self, c: &mut impl SessionModes, enabled: bool) -> Result<(), String> {
        match self {
            Self::Hud => c.set_hud(enabled),
            Self::Click => c.set_click(enabled),
            Self::Crosshair => c.set_crosshair(enabled),
            Self::Halo => c.set_halo(enabled),
            Self::Magnifier => c.set_magnifier(enabled),
        }
    }
}

macro_rules! fields {
    ($( $name:ident, $group:ident, $label:literal, $($path:ident).+, $ty:ty, $scale:literal, $min:literal, $max:literal; )*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Field { $( $name, )* }
        impl Field {
            const ALL: &'static [Self] = &[$(Self::$name,)*];
            fn group(self) -> Group { match self { $(Self::$name => Group::$group,)* } }
            fn label(self) -> &'static str { match self { $(Self::$name => $label,)* } }
            fn range(self) -> (f32, f32, f32) { match self { $(Self::$name => ($min as f32, $max as f32, $scale as f32),)* } }
            fn value(self, p: &CoordinateToolPreferences) -> f32 {
                match self { $(Self::$name => (p.$($path).+ as f32 * $scale as f32).round(),)* }
            }
            fn set(self, p: &mut CoordinateToolPreferences, value: f32) {
                if !value.is_finite() { return; }
                let (min, max, _) = self.range();
                let value = value.round().clamp(min, max);
                match self { $(Self::$name => p.$($path).+ = (value / $scale as f32) as $ty,)* }
            }
        }
    }
}
fields! {
    CursorX, Coordinates, "Cursor offset X", cursor_offset.x, i32, 1, -512, 512;
    CursorY, Coordinates, "Cursor offset Y", cursor_offset.y, i32, 1, -512, 512;
    ClickSize, Click, "Size", click.size_px, i32, 1, 4, 256;
    ClickOpacity, Click, "Opacity (%)", click.opacity, f32, 100, 10, 100;
    ClickDuration, Click, "Duration (ms)", click.duration_ms, u32, 1, 50, 2000;
    ClickR, Click, "Red", click.color.red, u8, 1, 0, 255;
    ClickG, Click, "Green", click.color.green, u8, 1, 0, 255;
    ClickB, Click, "Blue", click.color.blue, u8, 1, 0, 255;
    CrossR, Crosshair, "Red", crosshair.color.red, u8, 1, 0, 255;
    CrossG, Crosshair, "Green", crosshair.color.green, u8, 1, 0, 255;
    CrossB, Crosshair, "Blue", crosshair.color.blue, u8, 1, 0, 255;
    CrossThickness, Crosshair, "Thickness", crosshair.thickness, i32, 1, 1, 16;
    CrossLength, Crosshair, "Arm length", crosshair.arm_length, i32, 1, 2, 256;
    CrossGap, Crosshair, "Center gap", crosshair.center_gap, i32, 1, 0, 128;
    CrossOpacity, Crosshair, "Opacity (%)", crosshair.opacity, f32, 100, 10, 100;
    HaloRadius, Halo, "Radius", halo.radius, i32, 1, 8, 256;
    HaloStrength, Halo, "Inversion (%)", halo.inversion_strength, f32, 100, 0, 100;
    HaloR, Halo, "Outline red", halo.outline_color.red, u8, 1, 0, 255;
    HaloG, Halo, "Outline green", halo.outline_color.green, u8, 1, 0, 255;
    HaloB, Halo, "Outline blue", halo.outline_color.blue, u8, 1, 0, 255;
    HaloThickness, Halo, "Outline thickness", halo.outline_thickness, i32, 1, 1, 8;
    ZoomFactor, Magnifier, "Magnification (×100)", zoom.zoom_factor, f32, 100, 125, 400;
    ZoomDiameter, Magnifier, "Diameter", zoom.diameter, i32, 1, 64, 480;
    ZoomX, Magnifier, "Destination X", zoom.destination_offset.x, i32, 1, -2048, 2048;
    ZoomY, Magnifier, "Destination Y", zoom.destination_offset.y, i32, 1, -2048, 2048;
    ZoomR, Magnifier, "Outline red", zoom.outline_color.red, u8, 1, 0, 255;
    ZoomG, Magnifier, "Outline green", zoom.outline_color.green, u8, 1, 0, 255;
    ZoomB, Magnifier, "Outline blue", zoom.outline_color.blue, u8, 1, 0, 255;
    ZoomThickness, Magnifier, "Outline thickness", zoom.outline_thickness, i32, 1, 1, 8;
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Readout {
    runtime: CoordinateToolRuntimeState,
    effects: CoordinateEffectsStatus,
    error: Option<String>,
}
impl Readout {
    fn from_controller(c: &CoordinateToolController) -> Self {
        Self {
            runtime: c.runtime_state(),
            effects: c.effects_status(),
            error: c.last_error(),
        }
    }
}
#[derive(Clone)]
pub(super) enum Action {
    Apply(
        MountReceipt,
        CoordinateToolPreferences,
        CoordinateToolPreferences,
    ),
    Toggle(MountReceipt, Mode, bool),
    Close(MountReceipt),
}
enum WorkOutcome {
    Apply(Result<(CoordinateToolPreferences, Option<String>), String>),
    Toggle(Option<String>),
    Cancelled,
}
fn claim_work(
    admission: &RestartAdmission,
    gate: &external_launch::EffectGate,
    mount: &MountReceipt,
) -> bool {
    admission
        .claim_if_unfenced(|| gate.claim(|| mount.is_current()))
        .unwrap_or(false)
}
fn settle_apply(
    draft: &mut Draft,
    result: Result<(CoordinateToolPreferences, Option<String>), String>,
) -> Option<String> {
    match result {
        Ok((persisted, runtime_error)) => {
            draft.settle(Ok(persisted));
            runtime_error
        }
        Err(error) => {
            draft.settle(Err(error));
            None
        }
    }
}
pub(super) struct Panel {
    mount: MountReceipt,
    host: WindowId,
    pub(super) focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
    draft: Draft,
    readout: Readout,
    sliders: Vec<(Field, Entity<SliderState>, Subscription)>,
    jump: jump::Paint,
    body_scroll: ScrollHandle,
    section: Group,
    pending: bool,
    ready: bool,
    root: WeakEntity<RootWindow>,
    owner: MountOwner,
    host_handle: AnyWindowHandle,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    open: bool,
    session_error: Option<String>,
    host_error: Option<String>,
    gesture_open: Option<GestureMouseOpen>,
}
impl EventEmitter<Action> for Panel {}
impl Panel {
    pub(super) fn dock_destination_current(
        &self,
        receipt: &MountReceipt,
        window: WindowId,
    ) -> bool {
        self.rehosting
            && self.open
            && !self.popout
            && self.host == window
            && receipt.is_current()
            && self.mount.matches(receipt)
    }
    fn new(
        mount: MountReceipt,
        owner: MountOwner,
        root: WeakEntity<RootWindow>,
        host_handle: AnyWindowHandle,
        native: Option<NativeWindow>,
        draft: Draft,
        readout: Readout,
        ready: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let sliders = Field::ALL
            .iter()
            .map(|&field| {
                let (min, max, _) = field.range();
                let value = field.value(&draft.draft);
                let state = cx.new(|_| {
                    SliderState::new()
                        .min(min)
                        .max(max)
                        .step(1.)
                        .default_value(value)
                });
                let sub = cx.subscribe(&state, move |panel, state, event: &SliderEvent, cx| {
                    if !panel.mount.is_current()
                        || !panel.ready
                        || panel.pending
                        || panel.rehosting
                        || !panel.open
                        || !panel
                            .sliders
                            .iter()
                            .any(|(f, s, _)| *f == field && **s == *state)
                    {
                        return;
                    }
                    if let SliderEvent::Change(SliderValue::Single(value)) = event {
                        field.set(&mut panel.draft.draft, *value);
                        cx.notify();
                    }
                });
                (field, state, sub)
            })
            .collect();
        Self {
            host: host_handle.window_id(),
            mount,
            owner,
            root,
            host_handle,
            native,
            popout: false,
            rehosting: false,
            open: true,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            draft,
            readout,
            sliders,
            jump: jump::Paint::default(),
            body_scroll: ScrollHandle::new(),
            section: Group::Coordinates,
            pending: false,
            ready,
            session_error: None,
            host_error: None,
            gesture_open: None,
        }
    }

    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }

    fn mounted_for_gesture(&self, host: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host == host && self.popout == popout
    }

    fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_some_and(|open| self.open && self.mount.is_current()
            && open.mount.is_current() && open.mount.matches(&self.mount)
            && root.mouse_settings.work.is_none()
            && root.mouse_settings.view.as_ref().is_some_and(|view| view.entity_id() == open.owner)
            && open.receipt.current(root, cx))
    }

    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_some_and(|open| {
            let staged_host_current = if self.popout {
                self.host != open.source.host.window_id() && root.mouse_settings.popup.as_ref().is_some_and(|popup|
                    popup.window.window_id() == self.host && popup.native == self.native)
            } else {
                self.host == open.source.host.window_id() && self.native == Some(open.source.native)
            };
            self.rehosting && !self.pending && staged_host_current && !modal && !window.has_active_prompt()
                && !root.root_menu_or_dialog_open(&window.context_stack()) && open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && open.source.host.window_id() == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity) && window.is_window_active()
                && open.source.focus.is_focused(window) && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    pub(super) fn gesture_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && self.rehosting && self.popout && !self.pending
            && self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
                && root.mouse_settings.popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host && popup.native == Some(native)))
    }

    pub(super) fn replace_gesture_mount(&mut self, previous: &MountReceipt) {
        if let Some(open) = self.gesture_open.as_mut() && open.mount.matches(previous) && self.mount.is_current() {
            open.mount = self.mount.clone();
        }
    }

    pub(super) fn settle_gesture_open(&mut self, cx: &mut Context<Self>) {
        if self.gesture_open.is_none() { return; }
        if self.popout { self.gesture_open = None; }
        else { self.rollback_gesture_open(cx); }
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.gesture_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) { return; }
        let host = self.host;
        let native = self.native;
        self.shutdown(cx);
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owned = root.mouse_settings.view.as_ref().is_some_and(|view| {
                    let panel = view.read(cx);
                    !panel.open && !retired.is_current() && retired.matches(&panel.mount)
                });
                let popup_conflict = root.mouse_settings.popup.as_ref().is_some_and(|popup|
                    popup.window.window_id() != host || popup.native != native);
                if !mouse_gesture_rollback_current(open.owner, root.mouse_settings.view.as_ref().map(|view| view.entity_id()), owned, popup_conflict) { return; }
                root.mouse_settings.retire();
                root.floating_workspace.unmount(KEY);
                if let Some(popup) = root.mouse_settings.popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.mouse_settings.retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.mouse_settings.retiring.retain(|item| item.window.window_id() != host));
                        }
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
    }
    pub(super) fn mount(&self) -> Option<floating_workspace::MountIdentity> {
        self.mount
            .is_current()
            .then(|| floating_workspace::MountIdentity {
                generation: self.mount.generation(),
                session_epoch: self.mount.owner_identity(),
            })
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }
    fn sync_sliders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, slider, _) in &self.sliders {
            let value = field.value(&self.draft.draft);
            if slider.read(cx).value().end() != value {
                slider.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
    }
    fn current(&self, window: &Window) -> bool {
        self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_prompt()
            && !self.pending
            && self.ready
            && !self.rehosting
            && self.open
    }
    fn group_button(
        &self,
        group: Group,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = Button::new(label)
            .small()
            .label(label)
            .on_click(cx.listener(move |panel, _, window, cx| {
                if panel.current(window) {
                    panel.section = group;
                    cx.notify();
                }
            }));
        self.jump.button(button, jump::Control::Group(group), true, cx)
    }
    fn toggle(&self, mode: Mode, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let enabled = mode.enabled(&self.readout.runtime);
        let mount = self.mount.clone();
        let weak = cx.entity().downgrade();
        let checkbox = Checkbox::new(label)
            .checked(enabled)
            .accessibility_label(label)
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |panel, cx| {
                    if panel.current(window) && mount.matches(&panel.mount) {
                        panel.pending = true;
                        cx.emit(Action::Toggle(
                            mount.clone(),
                            mode,
                            state == CheckboxState::Checked,
                        ));
                    }
                });
            })
            .child(settings_editor::checkbox_content(label, enabled, cx));
        self.jump.checkbox(checkbox, jump::Control::Session(mode), true, cx)
    }
    fn choice(
        &self,
        control: jump::Control,
        label: &'static str,
        value: String,
        edit: fn(&mut CoordinateToolPreferences),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        let button = Button::new(label)
            .small()
            .label(format!("{label}  {value}"))
            .on_click(cx.listener(move |panel, _, window, cx| {
                if panel.current(window) && mount.matches(&panel.mount) {
                    edit(&mut panel.draft.draft);
                    cx.notify();
                }
            }));
        self.jump.button(button, control, true, cx)
    }
    fn render_field(&self, field: Field, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, state, _) = self.sliders.iter().find(|(f, _, _)| *f == field)?;
        let value = field.value(&self.draft.draft).round();
        let progress = gpui::relative(state.read(cx).percentage().end);
        let palette = appearance::current(cx).palette;
        let fill = appearance::to_hsla(palette.control_fill);
        let outline = appearance::to_hsla(palette.primary_text);
        Some(
            div()
                .id(("mouse-field", field as usize))
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(150.))
                        .child(Label::new(format!("{}  {value}", field.label()))),
                )
                .child(
                    self.jump.slider(Slider::new(state)
                        .accessibility_label(field.label())
                        .w(px(160.))
                        .h(px(24.))
                        .flex()
                        .items_center()
                        .child(
                            SliderTrack::new(state)
                                .w_full()
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .child(
                                    SliderIndicator::new(state)
                                        .relative()
                                        .w_full()
                                        .h(px(8.))
                                        .bg(fill)
                                        .rounded(px(4.))
                                        .child(
                                            SliderThumb::new(state)
                                                .absolute()
                                                .left(progress)
                                                .top(px(-7.))
                                                .ml(px(-8.))
                                                .w(px(16.))
                                                .h(px(22.))
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(outline)
                                                .bg(fill),
                                        ),
                                ),
                        ), field, cx),
                )
                .into_any_element(),
        )
    }
}
impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mount.is_current() {
            return Empty.into_any_element();
        }
        self.sync_sliders(window, cx);
        let publisher = self.prepare_mouse_settings_jump(cx);
        let mut body = div()
            .id("mouse-settings-body")
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .when(self.popout, |d| {
                d.child(self.jump.button(
                    Button::new("mouse-settings-dock")
                        .label("Dock to launcher")
                        .small()
                        .on_click(cx.listener(|panel, _, window, cx| {
                            panel.request_rehost(false, window, cx)
                        })),
                    jump::Control::Dock, true, cx,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.group_button(Group::Coordinates, "Coordinates", cx))
                    .child(self.group_button(Group::Click, "Click", cx))
                    .child(self.group_button(Group::Crosshair, "Crosshair", cx))
                    .child(self.group_button(Group::Halo, "Halo", cx))
                    .child(self.group_button(Group::Magnifier, "Magnifier", cx)),
            );
        let mode = match self.section {
            Group::Coordinates => Mode::Hud,
            Group::Click => Mode::Click,
            Group::Crosshair => Mode::Crosshair,
            Group::Halo => Mode::Halo,
            Group::Magnifier => Mode::Magnifier,
        };
        let label = match self.section {
            Group::Coordinates => "Coordinate HUD for this session",
            Group::Click => "Click feedback for this session",
            Group::Crosshair => "Crosshair for this session",
            Group::Halo => "Halo for this session",
            Group::Magnifier => "Magnifier for this session",
        };
        body = body.child(self.toggle(mode, label, cx));
        match self.section {
            Group::Coordinates => {
                body = body
                    .child(self.choice(
                        jump::Control::Space,
                        "Coordinate space",
                        format!("{:?}", self.draft.draft.space),
                        |p| {
                            p.space = match p.space {
                                CoordinateSpace::Desktop => CoordinateSpace::Monitor,
                                CoordinateSpace::Monitor => CoordinateSpace::ForegroundClient,
                                CoordinateSpace::ForegroundClient => CoordinateSpace::Desktop,
                            };
                        },
                        cx,
                    ))
                    .child(self.choice(
                        jump::Control::HudDetail,
                        "HUD detail",
                        format!("{:?}", self.draft.draft.hud_detail),
                        |p| {
                            p.hud_detail = match p.hud_detail {
                                HudDetail::Compact => HudDetail::Detailed,
                                HudDetail::Detailed => HudDetail::Compact,
                            };
                        },
                        cx,
                    ));
            }
            Group::Click => {
                body = body.child(self.choice(
                    jump::Control::ClickStyle,
                    "Style",
                    format!("{:?}", self.draft.draft.click.style),
                    |p| {
                        p.click.style = match p.click.style {
                            ClickEffectStyle::Ripple => ClickEffectStyle::Circle,
                            ClickEffectStyle::Circle => ClickEffectStyle::Flash,
                            ClickEffectStyle::Flash => ClickEffectStyle::Ripple,
                        };
                    },
                    cx,
                ));
            }
            Group::Crosshair => {
                body = body
                    .child(self.bool_choice(
                        jump::Control::CrossGuides,
                        "Virtual desktop guides",
                        self.draft.draft.crosshair.virtual_desktop_guides,
                        |p| {
                            p.crosshair.virtual_desktop_guides = !p.crosshair.virtual_desktop_guides
                        },
                        cx,
                    ))
                    .child(self.bool_choice(
                        jump::Control::CrossOutline,
                        "High contrast outline",
                        self.draft.draft.crosshair.high_contrast_outline,
                        |p| p.crosshair.high_contrast_outline = !p.crosshair.high_contrast_outline,
                        cx,
                    ));
            }
            Group::Halo => {
                body = body.child(self.bool_choice(
                    jump::Control::HaloOutline,
                    "Outline",
                    self.draft.draft.halo.outline_enabled,
                    |p| p.halo.outline_enabled = !p.halo.outline_enabled,
                    cx,
                ));
            }
            Group::Magnifier => {
                body = body
                    .child(self.choice(
                        jump::Control::ZoomMode,
                        "Destination",
                        format!("{:?}", self.draft.draft.zoom.mode),
                        |p| {
                            p.zoom.mode = match p.zoom.mode {
                                ZoomMode::Centered => ZoomMode::Offset,
                                ZoomMode::Offset => ZoomMode::Centered,
                            };
                        },
                        cx,
                    ))
                    .child(self.bool_choice(
                        jump::Control::ZoomOutline,
                        "Outline",
                        self.draft.draft.zoom.outline_enabled,
                        |p| p.zoom.outline_enabled = !p.zoom.outline_enabled,
                        cx,
                    ));
            }
        }
        let reset: Option<fn(&mut CoordinateToolPreferences)> = match self.section {
            Group::Click => Some(|p| p.click = Default::default()),
            Group::Halo => Some(|p| p.halo = Default::default()),
            Group::Magnifier => Some(|p| p.zoom = Default::default()),
            _ => None,
        };
        if let Some(reset) = reset {
            body = body.child(self.choice(jump::Control::Reset(self.section), "Reset draft", String::new(), reset, cx));
        }
        for &field in Field::ALL.iter().filter(|f| f.group() == self.section) {
            if let Some(row) = self.render_field(field, cx) {
                body = body.child(row);
            }
        }
        let status = format!(
            "Click: {:?}  ·  Halo: {:?}  ·  Magnifier: {:?}",
            self.readout.effects.click(),
            self.readout.effects.halo(),
            self.readout.effects.zoom()
        );
        let apply_mount = self.mount.clone();
        let close_mount = self.mount.clone();
        let cancel_mount = self.mount.clone();
        let draft = self.draft.clone();
        let footer = div()
            .flex()
            .gap_2()
            .child(self.jump.button(
                Button::new("mouse-apply")
                    .label("Apply")
                    .primary()
                    .disabled(!self.draft.dirty())
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        if panel.current(window)
                            && apply_mount.matches(&panel.mount)
                            && panel.draft.baseline == draft.baseline
                            && panel.draft.draft == draft.draft
                        {
                            panel.pending = true;
                            cx.emit(Action::Apply(
                                apply_mount.clone(),
                                draft.baseline.clone(),
                                draft.draft.clone(),
                            ));
                        }
                    })),
                jump::Control::Apply, self.draft.dirty(), cx,
            ))
            .child(self.jump.button(
                Button::new("mouse-cancel")
                    .label("Cancel")
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        if panel.current(window) && cancel_mount.matches(&panel.mount) {
                            cx.emit(Action::Close(cancel_mount.clone()));
                        }
                    })),
                jump::Control::Cancel, true, cx,
            ))
            .child(self.jump.button(
                Button::new("mouse-close")
                    .label("Close")
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        if panel.current(window) && close_mount.matches(&panel.mount) {
                            cx.emit(Action::Close(close_mount.clone()));
                        }
                    })),
                jump::Control::Close, true, cx,
            ));
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("MouseSettingsPane")
            .child(
                div()
                    .id("mouse-settings-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.body_scroll)
                    .child(
                        body.child(Label::new(status))
                            .when_some(self.readout.error.clone(), |d, error| {
                                d.child(Label::new(error))
                            })
                            .when_some(self.session_error.clone(), |d, error| {
                                d.child(Label::new(error))
                            })
                            .when_some(self.host_error.clone(), |d, error| {
                                d.child(Label::new(error))
                            })
                            .when_some(self.draft.error.clone(), |d, error| {
                                d.child(Label::new(error))
                            }),
                    ),
            )
            .child(div().p_3().child(footer))
            .children(publisher)
            .into_any_element()
    }
}
impl Panel {
    fn request_rehost(&mut self, popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window)
            || self.popout == popout
            || !window.is_window_active()
            || window.has_active_dialog(cx)
        {
            return;
        }
        let (Some(root), Some(native)) = (self.root.upgrade(), self.native) else {
            return;
        };
        let state = root.read(cx);
        let revision = state
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let tracked = if self.popout {
            state
                .mouse_settings
                .popup
                .as_ref()
                .is_some_and(|p| p.window.window_id() == self.host && p.native == Some(native))
        } else {
            state
                .root_window
                .is_some_and(|w| w.window_id() == self.host)
                && state.floating_workspace.is_mounted(
                    KEY,
                    self.mount().unwrap_or(floating_workspace::MountIdentity {
                        generation: 0,
                        session_epoch: 0,
                    }),
                )
        };
        if state.restart_admission.is_fenced()
            || !tracked
            || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
        {
            return;
        }
        let source = self.mount.clone();
        self.rehosting = true;
        self.host_error = None;
        let weak = self.root.clone();
        let gesture = hash_dock::Gesture {
            source: native,
            foreground_authorized: true,
            visibility_revision: revision,
        };
        cx.spawn(async move |_, cx| {
            let _ = weak.update(cx, |root, cx| {
                if root
                    .mouse_settings
                    .view
                    .as_ref()
                    .is_some_and(|v| v.read(cx).mount.matches(&source))
                {
                    root.start_hosted_rehost::<Panel>(
                        popout,
                        Some(gesture),
                        source,
                        None,
                        None,
                        cx,
                    );
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn bool_choice(
        &self,
        control: jump::Control,
        label: &'static str,
        enabled: bool,
        edit: fn(&mut CoordinateToolPreferences),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.choice(
            control,
            label,
            if enabled { "On".into() } else { "Off".into() },
            edit,
            cx,
        )
    }
}

pub(super) struct Host {
    owner: MountOwner,
    pub(super) view: Option<Entity<Panel>>,
    subscription: Option<Subscription>,
    poll: Option<gpui::Task<()>>,
    work: Option<Arc<external_launch::EffectGate>>,
    popup: Option<UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
}
impl Default for Host {
    fn default() -> Self {
        Self {
            owner: MountOwner::default(),
            view: None,
            subscription: None,
            poll: None,
            work: None,
            popup: None,
            retiring: Vec::new(),
        }
    }
}
impl Host {
    pub(super) fn retire(&mut self) {
        if let Some(gate) = self.work.take() {
            gate.revoke_pending();
        }
        self.owner.retire();
        self.subscription = None;
        self.poll = None;
        self.view = None;
    }
}
impl RootWindow {
    pub(super) fn gesture_mouse_settings_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "mouse")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_mouse_settings_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_mouse_settings(&mut self, receipt: gesture_query::GestureMouseSettingsReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.current(self, cx) || !self.floating_workspace_host_is_current()
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility,
                self.root_visibility.request_revision.load(Ordering::Acquire), Some(native), false) { return; }
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        let existing = self.mouse_settings.view.clone();
        if let Some(popup) = &self.mouse_settings.popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || state.pending || state.has_gesture_open() || !state.mounted_for_gesture(popup.window.window_id(), true) { return; }
            let mount = state.mount.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |panel, window, cx|
                mouse_gesture_popup_current(panel, &mount, target, window, cx)).unwrap_or(false);
            if !target_current || !receipt.current(self, cx)
                || !self.mouse_settings.view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.mouse_settings.popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
                || !focus.is_focused(window) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let guard = Arc::new(AtomicU64::new(1));
            let source_dialog_clear = !window.has_active_dialog(cx);
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !source_dialog_clear || !activate_for_secondary_window_if(&guard, 1, target, Some(native.identity), &||
                mount.is_current() && receipt.current(self, app) && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack()) && focus.is_focused(source_window)
                    && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx) && root.mouse_settings_source_retained(&source, cx)
                    && root.mouse_settings.view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                    && root.mouse_settings.popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |panel, window, cx| {
                    if mouse_gesture_popup_current(panel, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) { <Panel as HostedUtility>::focus(panel, window, cx); }
                });
            }).detach();
            return;
        }
        if self.mouse_settings.work.is_some() || existing.as_ref().is_some_and(|view| {
            let panel = view.read(cx);
            panel.pending || panel.rehosting || panel.has_gesture_open() || !panel.mounted_for_gesture(window.window_handle().window_id(), false)
                || panel.mount().is_none_or(|mount| !self.floating_workspace.is_mounted(KEY, mount))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        let Some(view) = self.ensure_mouse_settings(window, cx) else { return; };
        if existing.is_some() {
            self.floating_workspace.raise(KEY);
            self.focus_mouse_settings(false, window, cx);
            cx.notify();
            return;
        }
        let popout = UtilityToolKey::parse("mouse-settings").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        if !popout {
            let Some(mount) = view.read(cx).mount() else { return; };
            self.floating_workspace.mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.floating_workspace.raise(KEY);
            self.focus_mouse_settings(false, window, cx);
            cx.notify();
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let mount = view.update(cx, |panel, cx| {
            panel.rehosting = true;
            panel.gesture_open = Some(GestureMouseOpen { receipt, source: source.clone(), owner: cx.entity().entity_id(),
                mount: panel.mount.clone(), focus_lease: lease, _focus_guard: focus_guard });
            panel.mount.clone()
        });
        // The root Window is leased by the caller until this returns.
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && root.mouse_settings.popup.is_none()
                    && root.mouse_settings.view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        let panel = view.read(app);
                        panel.rehosting && panel.mounted_for_gesture(source.host.window_id(), false) && panel.native == Some(source.native)
                            && mount.matches(&panel.mount) && panel.gesture_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    root.start_hosted_rehost::<Panel>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |panel, cx| {
                    if mount.is_current() && mount.matches(&panel.mount) && !panel.popout
                        && panel.gesture_open.as_ref().is_some_and(|open| open.owner == cx.entity().entity_id() && open.mount.matches(&mount))
                        && (!current || !panel.rehosting) {
                        panel.rehosting = false;
                        panel.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_mouse_settings_from_request(
        &mut self,
        request: settings_navigation::MouseOpenRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.current(self, cx) { return; }
        let group = request.group();
        if self.mouse_settings.popup.is_some() {
            if self.mouse_settings.view.as_ref().is_none_or(|view| {
                let panel = view.read(cx);
                !panel.mount.is_current() || panel.pending || panel.rehosting || !panel.open
            }) { return; }
            self.reveal_hosted_popup_if::<Panel>(
                window, cx,
                move |root, cx| request.current(root, cx),
                move |panel, window, cx| {
                    if let Some(group) = group { panel.section = group; }
                    <Panel as HostedUtility>::focus(panel, window, cx);
                },
            );
            return;
        }
        if !self.open_mouse_settings(window, cx) { return; }
        if let Some(view) = &self.mouse_settings.view {
            view.update(cx, |panel, cx| {
                if let Some(group) = group && panel.mount.is_current() && !panel.pending && !panel.rehosting {
                    panel.section = group;
                    cx.notify();
                }
            });
        }
    }
    pub(super) fn mouse_settings_restart_window(
        &mut self,
        cx: &App,
    ) -> Result<Option<(AnyWindowHandle, Option<NativeWindow>)>, String> {
        if self.mouse_settings.work.is_some()
            || self
                .mouse_settings
                .view
                .as_ref()
                .is_some_and(|v| v.read(cx).rehosting)
        {
            return Err("Mouse Settings is still changing. Wait before restarting.".into());
        }
        self.mouse_settings
            .retiring
            .retain(|window| window.native_window.is_none_or(native_window_is_valid));
        if !self.mouse_settings.retiring.is_empty() {
            return Err("A previous Mouse Settings window has not retired.".into());
        }
        Ok(self
            .mouse_settings
            .popup
            .as_ref()
            .map(|popup| (popup.window, popup.native)))
    }

    pub(super) fn shutdown_mouse_settings(&mut self, cx: &mut Context<Self>) {
        self.drain_host_geometry::<Panel>(cx, true);
        if let Some(view) = self.mouse_settings.view.clone() {
            view.update(cx, |view, cx| view.shutdown(cx));
        }
        if let Some(popup) = self.mouse_settings.popup.take() {
            let _ = popup
                .window
                .update(cx, |_, window, _| window.remove_window());
            self.mouse_settings.retiring.push(RetiringHashWindow {
                window: popup.window,
                native_window: popup.native,
            });
        }
        self.mouse_settings.retire();
        self.floating_workspace.unmount(KEY);
    }

    fn ensure_mouse_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<Panel>> {
        let view = if let Some(view) = &self.mouse_settings.view {
            view.clone()
        } else {
            if self.mouse_settings.work.is_some() {
                return None;
            }
            let initial = self
                .coordinate_hud_probe_controller
                .try_lock()
                .map(|controller| {
                    (
                        Draft::new(controller.preferences()),
                        Readout::from_controller(&controller),
                    )
                })
                .ok();
            let ready = initial.is_some();
            let (draft, readout) = initial.unwrap_or_else(|| {
                (
                    Draft::new(CoordinateToolPreferences::default()),
                    Readout::default(),
                )
            });
            let mount = self.mouse_settings.owner.attach();
            let owner = self.mouse_settings.owner.clone();
            let root = cx.weak_entity();
            let host = window.window_handle();
            let native = self.native_window;
            let view = cx
                .new(|cx| Panel::new(mount, owner, root, host, native, draft, readout, ready, cx));
            self.mouse_settings.subscription =
                Some(cx.subscribe(&view, |root, view, action: &Action, cx| {
                    root.mouse_settings_action(view, action, cx);
                }));
            self.mouse_settings.view = Some(view.clone());
            let weak = cx.entity().downgrade();
            self.mouse_settings.poll = Some(cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let result = weak.update(cx, |root, cx| {
                        let Some(view) = root.mouse_settings.view.clone() else {
                            return false;
                        };
                        let Ok(controller) = root.coordinate_hud_probe_controller.try_lock() else {
                            return true;
                        };
                        let current = controller.preferences();
                        let readout = Readout::from_controller(&controller);
                        drop(controller);
                        view.update(cx, |panel, cx| {
                            if !panel.mount.is_current() {
                                return;
                            }
                            let changed = panel.readout != readout
                                || !panel.ready
                                || (!panel.pending
                                    && !panel.draft.dirty()
                                    && panel.draft.baseline != current);
                            if !panel.pending {
                                panel.draft.sync(current);
                            }
                            panel.ready = true;
                            panel.readout = readout;
                            if changed {
                                cx.notify();
                            }
                        });
                        true
                    });
                    if !result.unwrap_or(false) {
                        break;
                    }
                }
            }));
            view
        };
        Some(view)
    }

    pub(super) fn open_mouse_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return false;
        };
        if self.mouse_settings.view.as_ref().is_some_and(|view| view.read(cx).has_gesture_open()) { return false; }
        if self.mouse_settings.popup.is_some() {
            if self.mouse_settings.view.as_ref().is_none_or(|view| {
                let view = view.read(cx);
                !view.mount.is_current() || view.pending || view.rehosting || !view.open
            }) { return false; }
            self.reveal_hosted_popup::<Panel>(window, cx);
            return true;
        }
        let Some(view) = self.ensure_mouse_settings(window, cx) else { return false; };
        let Some(mount) = view.read(cx).mount() else {
            return false;
        };
        self.floating_workspace
            .mount_at_initial_position(KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(KEY);
        self.focus_mouse_settings(false, window, cx);
        let prefers_popup = UtilityToolKey::parse("mouse-settings")
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
            });
        if prefers_popup && !view.read(cx).popout {
            let view = view.downgrade();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| view.request_rehost(true, window, cx));
            });
        }
        cx.notify();
        true
    }

    fn mouse_settings_action(
        &mut self,
        view: Entity<Panel>,
        action: &Action,
        cx: &mut Context<Self>,
    ) {
        let mount = match action {
            Action::Apply(m, ..) | Action::Toggle(m, ..) | Action::Close(m) => m,
        };
        if !mount.is_current()
            || self.restart_admission.is_fenced()
            || self
                .mouse_settings
                .view
                .as_ref()
                .is_none_or(|v| v.entity_id() != view.entity_id())
            || !mount.matches(&view.read(cx).mount)
        {
            return;
        }
        if matches!(action, Action::Close(_)) {
            if let Some(popup) = self.mouse_settings.popup.as_ref() {
                let _ = popup
                    .window
                    .update(cx, |_, window, _| window.remove_window());
            } else {
                self.mouse_settings.retire();
                self.floating_workspace.unmount(KEY);
                cx.notify();
            }
            return;
        }
        if self.mouse_settings.work.is_some() {
            return;
        }
        if let Action::Apply(_, baseline, draft) = action
            && (view.read(cx).draft.baseline != *baseline || view.read(cx).draft.draft != *draft)
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            view.update(cx, |panel, cx| {
                panel.pending = false;
                cx.notify();
            });
            return;
        };
        let action = action.clone();
        let receipt = mount.clone();
        let path = self.settings_path.clone();
        let controller = self.coordinate_hud_probe_controller.clone();
        let admission = self.restart_admission.clone();
        let gate = Arc::new(external_launch::EffectGate::default());
        let worker_gate = gate.clone();
        let receipt_for_settlement = receipt.clone();
        let worker = std::thread::Builder::new().name("mouse-settings".into()).spawn(move || {
            let outcome = if !claim_work(&admission, &worker_gate, &receipt) {
                WorkOutcome::Cancelled
            } else {
                match action {
                    Action::Apply(_, baseline, draft) => {
                        // Serialize persistence and application with coordinate
                        // commands using the same controller lock.
                        let saved = controller.lock()
                            .map_err(|_| "Coordinate controller unavailable".to_owned())
                            .and_then(|mut controller| {
                            let persisted = multi_launcher::settings::Settings::update(&path, |settings| {
                            settings.coordinate_tool.merge_draft_checked(&baseline, &draft).map_err(anyhow::Error::msg)?;
                            settings.coordinate_tool = settings.coordinate_tool.clone().normalized();
                            Ok(())
                        }).map(|settings| settings.coordinate_tool)
                          .map_err(|error| format!("Could not save coordinate preferences: {error}"))?;
                            let runtime_error = controller.set_preferences(persisted.clone())
                                .map_err(|e| format!("Preferences were saved. Could not apply them to the coordinate controller: {e}"))
                                .err();
                            Ok((persisted, runtime_error))
                        });
                        match saved {
                            Err(error) => WorkOutcome::Apply(Err(error)),
                            Ok(result) => WorkOutcome::Apply(Ok(result)),
                        }
                    }
                    Action::Toggle(_, mode, enabled) => {
                        let result = controller.lock()
                            .map_err(|_| "Coordinate controller unavailable".to_owned())
                            .and_then(|mut c| mode.set(&mut *c, enabled));
                        WorkOutcome::Toggle(result.err())
                    }
                    Action::Close(_) => WorkOutcome::Cancelled,
                }
            };
            let readout = controller.lock().ok().map(|c| Readout::from_controller(&c));
            (outcome, readout, permit)
        });
        let worker = match worker {
            Ok(worker) => worker,
            Err(error) => {
                view.update(cx, |panel, cx| {
                    panel.pending = false;
                    panel.session_error =
                        Some(format!("Could not start mouse settings operation: {error}"));
                    cx.notify();
                });
                return;
            }
        };
        self.mouse_settings.work = Some(gate.clone());
        let root = cx.weak_entity();
        let view = view.downgrade();
        cx.spawn(async move |_, cx| {
            while !worker.is_finished() {
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
            let result = worker.join();
            let _ = root.update(cx, |root, cx| {
                if !root
                    .mouse_settings
                    .work
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &gate))
                {
                    return;
                }
                root.mouse_settings.work = None;
                let Some(view) = view.upgrade() else {
                    return;
                };
                if !receipt_for_settlement.is_current()
                    || !receipt_for_settlement.matches(&view.read(cx).mount)
                {
                    return;
                }
                view.update(cx, |panel, cx| {
                    panel.pending = false;
                    match result {
                        Ok((outcome, readout, _permit)) => {
                            if let Some(readout) = readout {
                                panel.readout = readout;
                            }
                            match outcome {
                                WorkOutcome::Apply(result) => {
                                    panel.session_error = settle_apply(&mut panel.draft, result);
                                }
                                WorkOutcome::Toggle(error) => panel.session_error = error,
                                WorkOutcome::Cancelled => {
                                    panel.session_error =
                                        Some("Mouse settings operation was cancelled.".into())
                                }
                            }
                        }
                        Err(_) => {
                            panel.session_error =
                                Some("Mouse settings worker stopped unexpectedly.".into())
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }
    pub(super) fn focus_mouse_settings(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.mouse_settings.view {
            view.update(cx, |panel, cx| {
                if resize {
                    panel.resize_focus.focus(window, cx);
                } else if !panel.owns_focus(window, cx) {
                    panel.focus.focus(window, cx);
                }
            });
        }
    }
    fn close_mouse_settings(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !receipt.is_current()
            || self
                .mouse_settings
                .view
                .as_ref()
                .is_none_or(|v| !v.read(cx).mount.matches(receipt))
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || self
                .mouse_settings
                .view
                .as_ref()
                .is_some_and(|v| v.read(cx).pending)
        {
            return;
        }
        self.mouse_settings.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.mouse_settings.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Mouse Settings";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("mouse-settings-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("mouse-settings-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("mouse-settings-popout")
                .small()
                .ghost()
                .label("Pop out")
                .on_click(cx.listener(|root, _, window, cx| {
                    if let Some(view) = root.mouse_settings.view.clone() {
                        view.update(cx, |view, cx| view.request_rehost(true, window, cx));
                    }
                })),
        )
        .child(
            Button::new("mouse-settings-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_mouse_settings(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("mouse-settings-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("MouseSettingsResize")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "mouse-settings-frame".into(),
            title_text,
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("MouseSettingsPane")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}
impl HostedUtility for Panel {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::MouseSettings;
    const PANEL: Option<super::Panel> = None;
    const KEY: &'static str = "mouse-settings";
    const TITLE: &'static str = "Mouse Settings";
    const INITIAL: (f32, f32) = (600., 680.);
    const MINIMUM: (f32, f32) = (400., 280.);
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.mouse_settings.view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&UtilityPopup> {
        root.mouse_settings.popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<UtilityPopup> {
        &mut root.mouse_settings.popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.mouse_settings.retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_host_geometry::<Self>(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = &root.mouse_settings.view {
            view.update(cx, |p, cx| {
                p.host_error = message;
                cx.notify();
            });
        }
    }
    fn remember(root: &mut RootWindow, mode: RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == RememberedPresentation::Popout {
            root.floating_workspace.unmount(KEY);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(
        root: &mut RootWindow,
        destination: &MountReceipt,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        let Some(view) = &root.mouse_settings.view else {
            return false;
        };
        let p = view.read(cx);
        if !p.mount.matches(destination) {
            return false;
        }
        let Some(mount) = p.mount() else {
            return false;
        };
        root.floating_workspace.mount_preserving_focus(KEY, mount);
        true
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(mount) = root
            .mouse_settings
            .view
            .as_ref()
            .and_then(|v| v.read(cx).mount())
        {
            root.floating_workspace.mount_preserving_focus(KEY, mount);
            cx.notify();
        }
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.mouse_settings.retire();
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        !self.has_gesture_open() || self.gesture_source_current(root, window, cx, modal)
    }
    fn transfer_requires_activation(&self) -> bool { self.has_gesture_open() }
    fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        !self.has_gesture_open() || self.gesture_commit_current(root, cx)
    }
    fn fenced(&self) -> bool {
        self.pending
    }
    fn close_blocked(&self, _: &App) -> bool {
        self.pending || self.rehosting
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn receipt(&self) -> MountReceipt {
        self.mount.clone()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host == id && self.popout == popout
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.mount.clone();
        self.mount = self.owner.attach();
        self.replace_gesture_mount(&previous);
        self.host = host.window_id();
        self.host_handle = host;
        self.native = native;
        cx.notify();
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.settle_gesture_open(cx); }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        self.host_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        self.host_error = value;
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mount.is_current()
            && self.host == window.window_handle().window_id()
            && !window.has_active_dialog(cx)
        {
            self.focus.focus(window, cx);
        }
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.gesture_open = None;
        self.open = false;
        self.owner.retire();
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}
#[cfg(test)]
mod tests {
    use super::{
        claim_work, external_launch, settle_apply, CoordinateToolPreferences, Draft, Field, Mode,
        MountOwner, RestartAdmission, SessionModes,
    };

    #[::core::prelude::v1::test]
    fn gesture_mouse_settings_requires_exact_stock_first_row_and_provider() {
        use super::{gesture_mouse_settings_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::{plugin::Plugin, plugins::mouse::MousePlugin};
        use std::collections::{HashMap, HashSet};
        for query in ["mouse settings", "  Mouse  Settings\t", "mouse click settings", "kind:mouse mouse click settings"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: MousePlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("mouse".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 4;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_mouse_settings_row_current(&results, query, &row, 4, None, None));
            assert!(!gesture_mouse_settings_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_mouse_settings_row_current(&results, query, &row, 4, Some(&HashSet::new()), None));
            let caps = HashMap::from([("mouse".into(), Vec::new())]);
            assert!(!gesture_mouse_settings_row_current(&results, query, &row, 4, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_mouse_settings_row_current(&results, query, &forged, 4, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_mouse_settings_row_current(&results, query, &forged, 4, None, None));
            forged = row.clone();
            forged.action.args = Some("unexpected".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_mouse_settings_row_current(&results, query, &forged, 4, None, None));
            results.actions[0] = row.clone();
            assert!(!gesture_mouse_settings_row_current(&results, &format!("{query} extra"), &row, 4, None, None));
        }
        for query in ["mouse", "mouse click", "mouse click toggle", "mouse coords copy", "!kind:mouse mouse settings"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: MousePlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("mouse".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 4;
            results.actions.push(row.clone());
            assert!(!gesture_mouse_settings_row_current(&results, query, &row, 4, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_mouse_settings_rollback_preserves_newer_owner() {
        use super::mouse_gesture_rollback_current;
        assert!(mouse_gesture_rollback_current(1, Some(1), true, false));
        assert!(!mouse_gesture_rollback_current(1, Some(2), true, false));
        assert!(!mouse_gesture_rollback_current(1, Some(1), false, false));
        assert!(!mouse_gesture_rollback_current(1, Some(1), true, true));
        assert!(!mouse_gesture_rollback_current(1, None, true, false));
    }

    #[test]
    fn worker_claim_requires_current_mount_and_unfenced_admission_once() {
        let admission = RestartAdmission::default();
        let owner = MountOwner::default();
        let mount = owner.attach();
        let gate = external_launch::EffectGate::default();
        assert!(claim_work(&admission, &gate, &mount));
        assert!(!claim_work(&admission, &gate, &mount));
        let stale_gate = external_launch::EffectGate::default();
        owner.retire();
        assert!(!claim_work(&admission, &stale_gate, &mount));
        let current = owner.attach();
        admission.fence();
        assert!(!claim_work(&admission, &stale_gate, &current));
        let revoked = external_launch::EffectGate::default();
        assert!(revoked.revoke_pending());
        assert!(!claim_work(
            &RestartAdmission::default(),
            &revoked,
            &current
        ));
    }

    #[test]
    fn durable_success_advances_baseline_even_when_native_apply_fails() {
        let mut draft = Draft::new(CoordinateToolPreferences::default());
        draft.draft.click.size_px = 64;
        let persisted = draft.draft.clone();
        let error = settle_apply(
            &mut draft,
            Ok((persisted.clone(), Some("native failed".into()))),
        );
        assert_eq!(error.as_deref(), Some("native failed"));
        assert_eq!(draft.baseline, persisted);
        assert!(!draft.dirty());
    }

    #[derive(Default)]
    struct Modes(Vec<(Mode, bool)>);
    impl SessionModes for Modes {
        fn set_hud(&mut self, v: bool) -> Result<(), String> {
            self.0.push((Mode::Hud, v));
            Ok(())
        }
        fn set_click(&mut self, v: bool) -> Result<(), String> {
            self.0.push((Mode::Click, v));
            Ok(())
        }
        fn set_crosshair(&mut self, v: bool) -> Result<(), String> {
            self.0.push((Mode::Crosshair, v));
            Ok(())
        }
        fn set_halo(&mut self, v: bool) -> Result<(), String> {
            self.0.push((Mode::Halo, v));
            Ok(())
        }
        fn set_magnifier(&mut self, v: bool) -> Result<(), String> {
            self.0.push((Mode::Magnifier, v));
            Ok(())
        }
    }

    #[test]
    fn opening_is_passive_and_session_switches_are_independent() {
        let mut modes = Modes::default();
        let draft = Draft::new(CoordinateToolPreferences::default());
        assert!(!draft.dirty());
        assert!(modes.0.is_empty());
        for mode in [
            Mode::Hud,
            Mode::Click,
            Mode::Crosshair,
            Mode::Halo,
            Mode::Magnifier,
        ] {
            mode.set(&mut modes, true).unwrap();
            mode.set(&mut modes, false).unwrap();
        }
        assert_eq!(modes.0.len(), 10);
        assert_eq!(modes.0[2], (Mode::Click, true));
        assert_eq!(modes.0[9], (Mode::Magnifier, false));
    }

    #[test]
    fn failed_apply_preserves_draft_and_cancel_reloads_current() {
        let current = CoordinateToolPreferences::default();
        let mut draft = Draft::new(current.clone());
        draft.draft.crosshair.center_gap = 42;
        draft.settle(Err("save failed".into()));
        assert!(draft.dirty());
        assert_eq!(draft.draft.crosshair.center_gap, 42);
        assert_eq!(draft.error.as_deref(), Some("save failed"));
        draft.reset(current.clone());
        assert_eq!(draft.draft, current);
        assert!(!draft.dirty());
        assert!(draft.error.is_none());
    }

    #[test]
    fn clean_sync_and_dirty_rehost_preserve_the_baseline() {
        let mut current = CoordinateToolPreferences::default();
        let mut draft = Draft::new(current.clone());
        current.cursor_offset.x = 33;
        draft.sync(current.clone());
        assert_eq!(draft.baseline, current);
        draft.draft.click.size_px = 64;
        let rehosted = draft.clone();
        current.cursor_offset.y = 55;
        draft.sync(current);
        assert_eq!(draft.baseline, rehosted.baseline);
        assert_eq!(draft.draft, rehosted.draft);
    }

    #[test]
    fn merge_preserves_unrelated_updates_and_rejects_conflicts_atomically() {
        let baseline = CoordinateToolPreferences::default();
        let mut draft = baseline.clone();
        draft.crosshair.center_gap = 42;
        draft.click.size_px = 64;
        let mut latest = baseline.clone();
        latest.cursor_offset.x = 37;
        latest.merge_draft_checked(&baseline, &draft).unwrap();
        assert_eq!(latest.cursor_offset.x, 37);
        assert_eq!(latest.crosshair.center_gap, 42);
        let mut conflict = baseline.clone();
        conflict.click.size_px = 80;
        let before = conflict.clone();
        assert!(conflict.merge_draft_checked(&baseline, &draft).is_err());
        assert_eq!(conflict, before);
    }

    #[test]
    fn field_values_obey_coordinate_normalization() {
        let mut prefs = CoordinateToolPreferences::default();
        Field::CursorX.set(&mut prefs, 9999.);
        Field::ClickOpacity.set(&mut prefs, f32::NAN);
        Field::ZoomFactor.set(&mut prefs, 225.);
        assert_eq!(prefs.cursor_offset.x, 512);
        assert_eq!(prefs.zoom.zoom_factor, 2.25);
        assert_eq!(prefs, prefs.clone().normalized());
    }
}
