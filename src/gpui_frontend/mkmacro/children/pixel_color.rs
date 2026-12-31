use super::*;
use gpui_kit::component::color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState};
use multi_launcher::mkmacro::screen::{format_rgb, parse_rgb};

pub(super) struct Control {
    state: Entity<ColorPickerState>,
    _subscriptions: Vec<Subscription>,
}

fn hsla([r, g, b]: [u8; 3]) -> Hsla {
    Rgba { r: f32::from(r) / 255., g: f32::from(g) / 255., b: f32::from(b) / 255., a: 1. }.into()
}

fn rgb_channels(color: Hsla) -> [u8; 3] {
    let color = Rgba::from(color);
    let channel = |value: f32| (value.clamp(0., 1.) * 255.).round() as u8;
    [channel(color.r), channel(color.g), channel(color.b)]
}

fn color_field_index(payload: &action_draft::Payload) -> Option<usize> {
    match payload {
        action_draft::Payload::PixelFind(_) => Some(10),
        action_draft::Payload::PixelCheck(_) => Some(7),
        _ => None,
    }
}

fn binding_current(expected: EntityId, active: Option<EntityId>) -> bool {
    active == Some(expected)
}

fn color_presentation(value: &str, show_error: bool) -> (Option<[u8; 3]>, Option<String>) {
    match parse_rgb(value) {
        Ok(color) => (Some(color), None),
        Err(error) => (None, show_error.then(|| error.to_string())),
    }
}

fn field_is_current(pane: &Pane, field: EntityId) -> bool {
    let active = pane.editor.as_ref().and_then(|editor| {
        let index = color_field_index(&editor.payload)?;
        editor.fields.get(index).map(|field| field.entity_id())
    });
    binding_current(field, active)
}

impl Control {
    pub(super) fn new(field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Pane>) -> Self {
        let initial = parse_rgb(field.read(cx).value().as_str()).unwrap_or([0, 0, 0]);
        let state = cx.new(|cx| ColorPickerState::new(window, cx).default_value(hsla(initial)));
        let field_id = field.entity_id();
        let picker = state.clone();
        let input_subscription = cx.subscribe_in(field, window, move |pane, source, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change) || !field_is_current(pane, field_id) { return; }
            if let Ok(rgb) = parse_rgb(source.read(cx).value().as_str()) {
                picker.update(cx, |state, cx| state.set_value(hsla(rgb), window, cx));
            }
            cx.notify();
        });
        let field = field.clone();
        let picker_subscription = cx.subscribe_in(&state, window, move |pane, picker, event: &ColorPickerEvent, window, cx| {
            if !pane.interactive(cx) || !field_is_current(pane, field_id) { return; }
            if let ColorPickerEvent::Change(Some(color)) = event {
                let channels = rgb_channels(*color);
                let value = format_rgb(channels);
                picker.update(cx, |state, cx| state.set_value(hsla(channels), window, cx));
                field.update(cx, |input, cx| input.set_value(value, window, cx));
                cx.notify();
            }
        });
        Self { state, _subscriptions: vec![input_subscription, picker_subscription] }
    }

    pub(super) fn sync(&self, value: &str, window: &mut Window, cx: &mut Context<Pane>) {
        if let Ok(rgb) = parse_rgb(value) {
            self.state.update(cx, |state, cx| state.set_value(hsla(rgb), window, cx));
        }
    }
}

impl Pane {
    pub(super) fn rebind_pixel_color(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.editor.as_ref().and_then(|editor| {
            let index = color_field_index(&editor.payload)?;
            editor.fields.get(index).cloned()
        });
        self.pixel_color = field.as_ref().map(|field| Control::new(field, window, cx));
    }

    pub(super) fn pixel_color_control(&self, enabled: bool, cx: &App) -> AnyElement {
        let Some(control) = &self.pixel_color else { return Empty.into_any_element(); };
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let Some(index) = color_field_index(&editor.payload) else { return Empty.into_any_element(); };
        let (color, error) = color_presentation(
            editor.fields[index].read(cx).value().as_str(),
            matches!(editor.payload, action_draft::Payload::PixelCheck(_)),
        );
        div().flex().flex_col().gap_1()
            .child(div().flex().items_center().gap_2()
                .when(enabled, |row| row.child(
                    ColorPicker::new(&control.state).label("Edit RGB color").accessibility_label("Edit RGB color").small()
                ))
                .when_some(color, |row, [r, g, b]| row.child(
                    div().id("pixel-color-swatch").size(px(20.)).bg(rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)))
                )))
            .children(error.map(|error| Label::new(error).id("pixel-color-validation")
                .text_sm().text_color(appearance::to_hsla(appearance::current(cx).palette.error))))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{binding_current, color_presentation, EntityId};

    #[::core::prelude::v1::test]
    fn pixel_check_reports_invalid_rgb_without_changing_find_feedback() {
        assert_eq!(color_presentation("#00a1FF", true), (Some([0, 161, 255]), None));
        let (color, error) = color_presentation("#GG0000", true);
        assert_eq!(color, None);
        assert!(error.unwrap().contains("expected hexadecimal #RRGGBB"));
        assert_eq!(color_presentation("#GG0000", false), (None, None));
        assert_eq!(color_presentation("", true).0, None);
        assert!(color_presentation("", true).1.is_some());
    }

    #[::core::prelude::v1::test]
    fn transferred_color_field_rejects_source_callbacks() {
        let source = EntityId::from(7);
        let destination = EntityId::from(8);
        assert!(binding_current(source, Some(source)));
        assert!(!binding_current(source, Some(destination)));
        assert!(binding_current(destination, Some(destination)));
        assert!(!binding_current(destination, None));
    }
}
