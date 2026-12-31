use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use gpui_kit::base::{LogicalStyledExt, Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::input::InputEvent;
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::mkmacro::MkPlayback;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Speed,
    Delay,
    Offset,
}

impl Field {
    const ALL: [Self; 3] = [Self::Speed, Self::Delay, Self::Offset];

    fn index(self) -> usize {
        match self {
            Self::Speed => 3,
            Self::Delay => 4,
            Self::Offset => 5,
        }
    }

    fn bounds(self) -> (u32, u32) {
        match self {
            Self::Speed => (1, 1000),
            Self::Delay => (0, 60_000),
            Self::Offset => (0, 10_000),
        }
    }

    fn gesture(self, origin: Point<Pixels>, value: u64) -> NumberDrag {
        let (min, max) = self.bounds();
        NumberDrag::new(origin, value as f64, 0.25, Precision::Whole, f64::from(min)..=f64::from(max))
    }

    fn label(self) -> &'static str {
        match self {
            Self::Speed => "Speed percentage",
            Self::Delay => "Random delay",
            Self::Offset => "Random offset",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Speed => "%",
            Self::Delay => "ms random delay",
            Self::Offset => "px random offset",
        }
    }

    fn control_width(self) -> (f32, f32) {
        // Reserve the full digit run (1000 / 60000 / 10000) separately
        // from the unit caption and the input's side padding.
        match self {
            Self::Speed => (72., 16.),
            Self::Delay => (175., 112.),
            Self::Offset => (177., 114.),
        }
    }

    fn parse(self, text: &str) -> Option<u32> {
        let cleaned: String = text
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| if c == '−' { '-' } else { c })
            .collect();
        let value = cleaned.parse::<f64>().ok()?.round();
        let (min, max) = self.bounds();
        value
            .is_finite()
            .then(|| value.clamp(f64::from(min), f64::from(max)) as u32)
    }

    fn value(self, playback: &MkPlayback) -> u64 {
        match self {
            Self::Speed => u64::from(playback.speed_percent),
            Self::Delay => playback.random_delay_ms,
            Self::Offset => u64::from(playback.random_offset_px),
        }
    }

    fn edit(self, playback: &MkPlayback, raw: &str) -> Option<Option<u32>> {
        (raw != self.value(playback).to_string()).then(|| self.parse(raw))
    }

    fn set(self, playback: &mut MkPlayback, value: u32) {
        match self {
            Self::Speed => playback.speed_percent = value,
            Self::Delay => playback.random_delay_ms = u64::from(value),
            Self::Offset => playback.random_offset_px = value,
        }
    }
}

// Navigation replaces the controls, so only the settled model values survive.
// Keep them off the live draft until the caller's checked edit has succeeded.
fn staged_playback(original: &MkPlayback, raw: [&str; 3]) -> MkPlayback {
    let mut staged = original.clone();
    for (field, text) in Field::ALL.into_iter().zip(raw) {
        if let Some(Some(value)) = field.edit(original, text) {
            field.set(&mut staged, value);
        }
    }
    staged
}

#[derive(Default)]
pub(super) struct Properties {
    epoch: Arc<()>,
    slider: Option<Entity<SliderState>>,
    subscriptions: Vec<Subscription>,
    mount: Option<utility_mount::MountReceipt>,
    drags: [Rc<RefCell<Option<Drag>>>; 3],
    pub(super) slider_focus: Option<FocusHandle>,
}

#[derive(Clone)]
struct Receipt {
    id: u64,
    epoch: Arc<()>,
    mount: utility_mount::MountReceipt,
}

impl Receipt {
    fn matches(&self, selected: Option<u64>, epoch: &Arc<()>) -> bool {
        selected == Some(self.id) && Arc::ptr_eq(&self.epoch, epoch)
    }

    fn current(&self, view: &Manager, window: &mut Window, cx: &mut Context<Manager>) -> bool {
        self.matches(view.selected, &view.playback_properties.epoch)
            && view.live(&self.mount, window)
            && view.field_host == window.window_handle().window_id()
            && view.property_presentation.show_sections()
            && view.authoring_unblocked(cx)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
    }
}

struct Drag {
    gesture: NumberDrag,
    expected: u64,
}

impl Manager {
    pub(super) fn install_playback_properties(
        &mut self,
        sync_text: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.playback_properties.subscriptions.clear();
        self.playback_properties.mount = Some(self.mount.clone());
        self.playback_properties.drags = Default::default();
        self.playback_properties
            .slider_focus
            .get_or_insert_with(|| cx.focus_handle());
        self.playback_properties.slider = None;
        self.playback_properties.epoch = Arc::new(());
        let Some(item) = self.selected() else {
            return;
        };
        let playback = item.playback.clone();
        let receipt = Receipt {
            id: item.id,
            epoch: self.playback_properties.epoch.clone(),
            mount: self.mount.clone(),
        };
        let speed = playback.speed_percent.clamp(1, 1000) as f32;
        let slider = cx.new(|_| {
            SliderState::new()
                .min(1.)
                .max(1000.)
                .step(1.)
                .default_value(speed)
        });
        let issued = receipt.clone();
        self.playback_properties.subscriptions.push(cx.subscribe_in(
            &slider,
            window,
            move |view, state, event, window, cx| {
                let (SliderEvent::Change(SliderValue::Single(value))
                | SliderEvent::Release(SliderValue::Single(value))) = event
                else {
                    return;
                };
                if !issued.current(view, window, cx)
                    || !view.property_presentation.playback_open()
                    || view.playback_properties.slider.as_ref() != Some(&state)
                    || view.fields[Field::Speed.index()]
                        .read(cx)
                        .has_active_composition()
                {
                    return;
                }
                view.set_playback_field(
                    Field::Speed,
                    value.round().clamp(1., 1000.) as u32,
                    window,
                    cx,
                    true,
                );
            },
        ));
        self.playback_properties.slider = Some(slider);
        for field in Field::ALL {
            let input = &self.fields[field.index()];
            if sync_text {
                input.update(cx, |input, cx| {
                    input.set_value(field.value(&playback).to_string(), window, cx)
                });
            }
            let issued = receipt.clone();
            self.playback_properties.subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |view, input, event, window, cx| {
                    if !issued.current(view, window, cx)
                        || &view.fields[field.index()] != input
                        || input.read(cx).has_active_composition()
                    {
                        return;
                    }
                    let normalize = matches!(
                        event,
                        InputEvent::Blur
                            | InputEvent::PressEnter {
                                secondary: false,
                                shift: false
                            }
                    );
                    if !normalize && !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let raw = input.read(cx).value().to_string();
                    if let Some(value) = field.parse(&raw) {
                        view.set_playback_field(field, value, window, cx, normalize);
                    } else if normalize && let Some(item) = view.selected() {
                        let text = field.value(&item.playback).to_string();
                        input.update(cx, |input, cx| input.set_value(text, window, cx));
                    }
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        view.focus.focus(window, cx);
                    }
                },
            ));
        }
    }

    pub(super) fn ensure_playback_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .playback_properties
            .mount
            .as_ref()
            .is_some_and(|mount| mount.matches(&self.mount))
        {
            self.install_playback_properties(false, window, cx);
        }
    }

    pub(super) fn pending_playback_value(&self, cx: &App) -> bool {
        self.selected().is_some_and(|item| {
            Field::ALL.into_iter().any(|field| {
                let input = self.fields[field.index()].read(cx);
                input.has_active_composition()
                    || (input.value().as_str() != field.value(&item.playback).to_string().as_str()
                        && field
                            .parse(input.value().as_str())
                            .is_some_and(|value| u64::from(value) != field.value(&item.playback)))
            })
        })
    }

    pub(super) fn playback_for_navigation(&self, cx: &App) -> Option<MkPlayback> {
        let playback = &self.selected()?.playback;
        let inputs = Field::ALL.map(|field| self.fields[field.index()].read(cx));
        if inputs.iter().any(|input| input.has_active_composition()) {
            return None;
        }
        let raw = inputs.map(|input| input.value());
        Some(staged_playback(playback, raw.each_ref().map(|text| text.as_str())))
    }

    pub(super) fn settle_playback_values(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(playback) = self.selected().map(|item| &item.playback) else {
            return true;
        };
        if Field::ALL
            .into_iter()
            .any(|field| self.fields[field.index()].read(cx).has_active_composition())
        {
            self.status = Some("Finish entering the playback value first.".into());
            cx.notify();
            return false;
        }
        let values = Field::ALL.map(|field| {
            let raw = self.fields[field.index()].read(cx).value();
            field.edit(playback, raw.as_str())
        });
        for (field, value) in Field::ALL.into_iter().zip(values) {
            match value {
                Some(Some(value)) => self.set_playback_field(field, value, window, cx, true),
                Some(None) => {
                    let Some(item) = self.selected() else {
                        return false;
                    };
                    let retained = field.value(&item.playback).to_string();
                    self.fields[field.index()]
                        .update(cx, |input, cx| input.set_value(retained, window, cx));
                }
                None => {}
            }
        }
        true
    }

    fn set_playback_field(
        &mut self,
        field: Field,
        value: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
        normalize: bool,
    ) {
        let Some(item) = self.selected() else {
            return;
        };
        let changed = field.value(&item.playback) != u64::from(value);
        if changed && let Some(item) = self.selected_mut() {
            field.set(&mut item.playback, value);
        }
        if normalize {
            let input = &self.fields[field.index()];
            let text = value.to_string();
            if input.read(cx).value().as_str() != text.as_str() {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        if field == Field::Speed
            && let Some(slider) = &self.playback_properties.slider
            && slider.read(cx).value() != SliderValue::Single(value as f32)
        {
            slider.update(cx, |slider, cx| slider.set_value(value as f32, window, cx));
        }
        if changed {
            cx.notify();
        }
    }

    pub(super) fn playback_properties_view(
        &self,
        item: &MkMacro,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            id: item.id,
            epoch: self.playback_properties.epoch.clone(),
            mount: self.mount.clone(),
        };
        let expanded = self.property_presentation.playback_open();
        let press = receipt.clone();
        let mut section = div()
            .id("mkmacro-playback-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                self.jump.button(Button::new("mkmacro-playback-disclosure")
                    .small()
                    .self_start()
                    .w(px(88.))
                    .h(px(28.))
                    .label(if expanded {
                        "▼ Playback"
                    } else {
                        "▶ Playback"
                    })
                    .when(expanded, |button| button.primary())
                    .when(!expanded, |button| button.ghost())
                    .accessibility_label("Playback")
                    .disabled(locked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if press.current(view, window, cx) {
                            view.change_property_disclosure(
                                properties_presentation::Disclosure::Playback,
                                expanded,
                                !expanded,
                                &press.mount,
                                window,
                                cx,
                            );
                        }
                    })), "group/playback", "Playback", !locked, cx),
            );
        if expanded
            && let Some(slider) = &self.playback_properties.slider
            && let Some(focus) = &self.playback_properties.slider_focus
        {
            let palette = appearance::current(cx).palette;
            let track = appearance::to_hsla(palette.control_border);
            let progress = gpui::relative(slider.read(cx).percentage().end);
            let thumb = appearance::to_hsla(palette.accent);
            section = section
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(
                            self.jump.target(Slider::new(slider)
                                .track_focus(focus)
                                .accessibility_label("Speed")
                                .disabled(locked)
                                .w(px(100.))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .child(
                                    SliderTrack::new(slider)
                                        .disabled(locked)
                                        .w_full()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .child(
                                            SliderIndicator::new(slider)
                                                .relative()
                                                .w_full()
                                                .h(px(8.))
                                                .rounded_full()
                                                .bg(track)
                                                .child(
                                                    SliderThumb::new(slider)
                                                        .absolute()
                                                        .inset_s(progress, cx)
                                                        .top(px(-7.))
                                                        .ms(px(-8.), cx)
                                                        .disabled(locked)
                                                        .w(px(16.))
                                                        .h(px(22.))
                                                        .rounded(px(4.))
                                                        .bg(thumb),
                                                ),
                                        ),
                                ), "speed", "Speed", TargetKind::Slider, (!locked).then(|| focus.clone()), cx),
                        )
                        .child(
                            Label::new("Speed %")
                                .id("mkmacro-playback-speed-caption")
                                .text_sm(),
                        )
                        .child(self.playback_number(Field::Speed, &receipt, locked, cx)),
                )
                .child(self.playback_number(Field::Delay, &receipt, locked, cx))
                .child(self.playback_number(Field::Offset, &receipt, locked, cx));
        }
        section.into_any_element()
    }

    fn playback_number(
        &self,
        field: Field,
        receipt: &Receipt,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.fields[field.index()].clone();
        let drag = self.playback_properties.drags[field.index() - Field::Speed.index()].clone();
        let press_drag = drag.clone();
        let motion_drag = drag.clone();
        let pressed_input = input.clone();
        let motion_input = input.clone();
        let release_input = input.clone();
        let pressed_receipt = receipt.clone();
        let motion_receipt = receipt.clone();
        let release_receipt = receipt.clone();
        let owner = cx.weak_entity();
        let motion_owner = owner.clone();
        let release_owner = owner.clone();
        let pointer = number_drag_area(
            move |event, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !pressed_receipt.current(view, window, cx)
                        || !view.property_presentation.playback_open()
                        || view.fields[field.index()] != pressed_input
                        || pressed_input.focus_handle(cx).is_focused(window)
                    {
                        return;
                    }
                    let Some(item) = view.selected() else {
                        return;
                    };
                    let value = field.value(&item.playback);
                    *press_drag.borrow_mut() = Some(Drag {
                        gesture: field.gesture(event.position, value),
                        expected: value,
                    });
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
            move |event, inside, window, app| {
                let mut drag = motion_drag.borrow_mut();
                let Some(gesture) = drag.as_mut() else {
                    return;
                };
                let current = motion_owner
                    .update(app, |view, cx| {
                        if !motion_receipt.current(view, window, cx)
                            || !view.property_presentation.playback_open()
                            || view.fields[field.index()] != motion_input
                            || view
                                .selected()
                                .is_none_or(|item| field.value(&item.playback) != gesture.expected)
                        {
                            return false;
                        }
                        if let Some(value) = gesture.gesture.update(
                            event.position,
                            inside,
                            event.modifiers.shift,
                            window.scale_factor(),
                        ) {
                            gesture.expected = value as u64;
                            view.set_playback_field(field, value as u32, window, cx, true);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !current {
                    *drag = None;
                }
            },
            move |event, inside, window, app| {
                let Some(drag) = drag.borrow_mut().take() else {
                    return;
                };
                if !drag.gesture.is_click(event.position, inside) {
                    return;
                }
                let _ = release_owner.update(app, |view, cx| {
                    if release_receipt.current(view, window, cx)
                        && view.property_presentation.playback_open()
                        && view.fields[field.index()] == release_input
                        && view
                            .selected()
                            .is_some_and(|item| field.value(&item.playback) == drag.expected)
                    {
                        release_input.focus_handle(cx).focus(window, cx);
                        release_input.update(cx, |input, cx| input.select_all(window, cx));
                    }
                });
            },
        );
        let (width, suffix_width) = field.control_width();
        div()
            .id(("mkmacro-playback-number", field.index() as u64))
            .relative()
            .self_start()
            .w(px(width))
            .max_w_full()
            .h(px(28.))
            .child(self.jump.target(Styled::h(
                Input::new(&input)
                    .small()
                    .w_full()
                    .pl(px(5.))
                    .pr(px(suffix_width + 6.))
                    .aria_label(field.label())
                    .disabled(locked),
                px(28.),
            ), format!("input/{}", field.index()), field.label(), TargetKind::TextEntry,
                (!locked).then(|| input.focus_handle(cx)), cx))
            .child(
                div()
                    .absolute()
                    .top(px(0.))
                    .bottom(px(0.))
                    .right(px(5.))
                    .w(px(suffix_width))
                    .flex()
                    .items_center()
                    .child(
                        Label::new(field.suffix())
                            .id("mkmacro-playback-number-suffix")
                            .text_size(px(13.))
                            .whitespace_nowrap(),
                    ),
            )
            .when(!locked, |row| row.child(pointer))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, Receipt, utility_mount};
    use std::sync::Arc;

    #[test]
    fn playback_integer_drag_moves_one_unit_per_four_pixels() {
        use gpui_kit::{point, px};
        for field in Field::ALL {
            let mut drag = field.gesture(point(px(0.), px(0.)), 100);
            assert_eq!(drag.update(point(px(8.), px(0.)), false, false, 2.), Some(102.));
        }
    }

    #[test]
    fn playback_receipt_rejects_another_selection_or_reissued_editor() {
        let epoch = Arc::new(());
        let owner = utility_mount::MountOwner::default();
        let receipt = Receipt {
            id: 17,
            epoch: epoch.clone(),
            mount: owner.attach(),
        };
        assert!(receipt.matches(Some(17), &epoch));
        assert!(!receipt.matches(Some(18), &epoch));
        assert!(!receipt.matches(Some(17), &Arc::new(())));
    }
    use multi_launcher::mkmacro::MkPlayback;

    #[test]
    fn mkmacro_call_navigation_stages_playback_without_mutating_caller() {
        let caller = MkPlayback { random_delay_ms: 90_000, random_offset_px: 17, ..Default::default() };
        let before = caller.clone();
        let staged = super::staged_playback(&caller, ["125.6", "90000", "-"]);
        assert_eq!(caller, before);
        assert_eq!(staged.speed_percent, 126);
        assert_eq!(staged.random_delay_ms, 90_000);
        assert_eq!(staged.random_offset_px, 17);
    }

    #[test]
    fn playback_numbers_clamp_and_apply_only_the_requested_field() {
        assert_eq!(Field::Speed.parse("0"), Some(1));
        assert_eq!(Field::Speed.parse(" 1 e 4 "), Some(1000));
        assert_eq!(Field::Delay.parse("60001"), Some(60_000));
        assert_eq!(Field::Offset.parse(" − 10 "), Some(0));
        assert_eq!(Field::Delay.parse("inf"), None);
        let mut playback = MkPlayback::default();
        Field::Offset.set(&mut playback, 748);
        assert_eq!(playback.speed_percent, 100);
        assert_eq!(playback.random_delay_ms, 0);
        assert_eq!(playback.random_offset_px, 748);
    }
}
