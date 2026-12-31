use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Zoom,
    Size,
    Blur,
    Block,
}

const FIELDS: [Field; 4] = [Field::Zoom, Field::Size, Field::Blur, Field::Block];

impl Field {
    fn parse(self, text: &str) -> Option<f32> {
        let value = text.trim().parse::<f32>().ok()?;
        if !value.is_finite() {
            return None;
        }
        Some(match self {
            Self::Zoom => value.clamp(0.1, 4.),
            Self::Size => value.clamp(6., 48.),
            Self::Blur => value
                .round()
                .clamp(MIN_BLUR_RADIUS.into(), MAX_BLUR_RADIUS.into()),
            Self::Block => value
                .round()
                .clamp(MIN_PIXEL_BLOCK_SIZE.into(), MAX_PIXEL_BLOCK_SIZE.into()),
        })
    }

    fn value(self, editor: &ScreenshotEditor) -> f32 {
        match self {
            Self::Zoom => editor.zoom,
            Self::Size => editor.text_size,
            Self::Blur => editor.blur_radius.into(),
            Self::Block => editor.pixel_block_size.into(),
        }
    }

    fn visible(self, tool: ActiveTool, mode: RedactionMode) -> bool {
        match self {
            Self::Zoom | Self::Size => true,
            Self::Blur => tool == ActiveTool::Redact && mode == RedactionMode::Blur,
            Self::Block => tool == ActiveTool::Redact && mode == RedactionMode::Pixelate,
        }
    }

    pub(super) fn control(self, editor: &ScreenshotEditor) -> AnyElement {
        let Some(fields) = &editor.numbers else {
            return Empty.into_any_element();
        };
        let label = match self {
            Self::Zoom => "Zoom factor",
            Self::Size => "Text Size",
            Self::Blur => "Blur radius (image px)",
            Self::Block => "Pixel block size (image px)",
        };
        div()
            .w(px(72.))
            .flex_shrink_0()
            .child(Input::new(&fields.inputs[self as usize]).aria_label(label))
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
struct Basis {
    mount: MountIdentity,
    value: f32,
}

impl Basis {
    fn commit(
        self,
        field: Field,
        mount: MountIdentity,
        open: bool,
        visible: bool,
        value: f32,
        text: &str,
    ) -> Option<f32> {
        self.current(mount, open, visible, value)
            .then(|| field.parse(text))
            .flatten()
    }

    fn current(self, mount: MountIdentity, open: bool, visible: bool, value: f32) -> bool {
        open && visible && self.mount == mount && self.value == value
    }
}

fn canvas_zoom_current(painted: f32, committed: f32) -> bool {
    painted == committed
}

pub(super) struct Fields {
    inputs: [Entity<InputState>; 4],
    _subscriptions: [Subscription; 4],
    basis: [Option<Basis>; 4],
    displayed: [f32; 4],
}

impl ScreenshotEditor {
    pub(super) fn prepare_numbers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = FIELDS.map(|field| field.value(self));
        if let Some(fields) = &mut self.numbers {
            for (i, field) in FIELDS.into_iter().enumerate() {
                let hidden = !field.visible(self.tool, self.redaction_mode);
                if fields.displayed[i] != values[i] || (hidden && fields.basis[i].is_some()) {
                    fields.basis[i] = None;
                    fields.displayed[i] = values[i];
                    fields.inputs[i].update(cx, |input, cx| {
                        input.set_value(values[i].to_string(), window, cx)
                    });
                }
            }
            return;
        }
        let inputs = values
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value.to_string())));
        let subscriptions = std::array::from_fn(|i| {
            let field = FIELDS[i];
            cx.subscribe_in(
                &inputs[i],
                window,
                move |editor, input, event: &InputEvent, window, cx| {
                    let value = field.value(editor);
                    let visible = field.visible(editor.tool, editor.redaction_mode);
                    let Some(fields) = &mut editor.numbers else {
                        return;
                    };
                    if !editor.open || input != &fields.inputs[i] {
                        return;
                    }
                    let focused = input.read(cx).focus_handle(cx).is_focused(window);
                    match event {
                        InputEvent::Focus if focused && visible => {
                            fields.basis[i] = Some(Basis {
                                mount: editor.mount,
                                value,
                            });
                            return;
                        }
                        InputEvent::Blur if !focused => {}
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false,
                        } if focused => {}
                        _ => return,
                    }
                    editor.commit_number(i, window, cx);
                },
            )
        });
        self.numbers = Some(Fields {
            inputs,
            _subscriptions: subscriptions,
            basis: [None; 4],
            displayed: values,
        });
    }

    fn commit_number(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let field = FIELDS[i];
        let value = field.value(self);
        let visible = field.visible(self.tool, self.redaction_mode);
        let Some(fields) = &mut self.numbers else {
            return false;
        };
        let input = fields.inputs[i].clone();
        let state = input.read(cx);
        if !self.open || state.has_active_composition() {
            return false;
        }
        let focused = state.focus_handle(cx).is_focused(window);
        let basis = fields.basis[i].take();
        if basis.is_none() && !focused {
            return true;
        }
        let parsed = basis.and_then(|basis| {
            basis.commit(
                field,
                self.mount,
                self.open,
                visible,
                value,
                state.value().as_str(),
            )
        });
        if let Some(parsed) = parsed
            && parsed != value
        {
            let slider = match field {
                Field::Zoom => {
                    self.set_zoom(parsed, cx);
                    &self.zoom_slider
                }
                Field::Size => {
                    self.text_size = parsed;
                    &self.text_size_slider
                }
                Field::Blur => {
                    self.blur_radius = parsed as u8;
                    &self.blur_slider
                }
                Field::Block => {
                    self.pixel_block_size = parsed as u8;
                    &self.pixel_block_slider
                }
            };
            slider.update(cx, |slider, cx| slider.set_value(parsed, window, cx));
            cx.notify();
        }
        let actual = field.value(self);
        if let Some(fields) = &mut self.numbers {
            fields.displayed[i] = actual;
        }
        input.update(cx, |input, cx| {
            input.set_value(actual.to_string(), window, cx)
        });
        if focused {
            self.focus.focus(window, cx);
        }
        parsed.is_some()
    }

    pub(super) fn prepare_canvas_press(
        &mut self,
        painted_zoom: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(i) = self.focused_number(window, cx)
            && !self.commit_number(i, window, cx)
        {
            return false;
        }
        // A zoom edit invalidates the bounds used by both markup and crop.
        self.open && canvas_zoom_current(painted_zoom, self.zoom)
    }

    pub(super) fn number_composing(&self, window: &Window, cx: &App) -> bool {
        self.focused_number(window, cx).is_some_and(|i| {
            self.numbers
                .as_ref()
                .is_some_and(|fields| fields.inputs[i].read(cx).has_active_composition())
        })
    }

    pub(super) fn focused_number(&self, window: &Window, cx: &App) -> Option<usize> {
        self.numbers
            .as_ref()?
            .inputs
            .iter()
            .position(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(super) fn cancel_number(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let value = FIELDS[i].value(self);
        if let Some(fields) = &mut self.numbers {
            fields.basis[i] = None;
            fields.inputs[i].update(cx, |input, cx| {
                input.set_value(value.to_string(), window, cx)
            });
            self.focus.focus(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn screenshot_first_drag_uses_numeric_draft_and_waits_for_repaint_after_zoom() {
        let mount = MountIdentity {
            generation: 2,
            session_epoch: 3,
        };
        let first = |field, value, text: &str| {
            Basis { mount, value }.commit(field, mount, true, true, value, text)
        };
        assert_eq!(first(Field::Size, 18., "23.75"), Some(23.75));
        for (field, min) in [
            (Field::Blur, MIN_BLUR_RADIUS),
            (Field::Block, MIN_PIXEL_BLOCK_SIZE),
        ] {
            assert_eq!(
                first(field, f32::from(min), &(min + 1).to_string()),
                Some(f32::from(min + 1))
            );
        }
        let zoom = first(Field::Zoom, 1., "2.5").unwrap();
        assert!(!canvas_zoom_current(1., zoom));
        assert!(canvas_zoom_current(2.5, zoom));
        assert_eq!(first(Field::Zoom, 1., "NaN"), None);
    }

    #[::core::prelude::v1::test]
    fn screenshot_numeric_entries_preserve_fractional_values_and_bound_image_pixels() {
        assert_eq!(Field::Zoom.parse(" 1.2345 "), Some(1.2345));
        assert_eq!(Field::Size.parse("18.75"), Some(18.75));
        assert_eq!(Field::Zoom.parse("-1"), Some(0.1));
        assert_eq!(Field::Zoom.parse("10"), Some(4.));
        assert_eq!(Field::Size.parse("0"), Some(6.));
        assert_eq!(Field::Size.parse("50"), Some(48.));
        for (field, min, max) in [
            (Field::Blur, MIN_BLUR_RADIUS, MAX_BLUR_RADIUS),
            (Field::Block, MIN_PIXEL_BLOCK_SIZE, MAX_PIXEL_BLOCK_SIZE),
        ] {
            assert_eq!(field.parse("-100"), Some(min.into()));
            assert_eq!(field.parse("999"), Some(max.into()));
            assert_eq!(
                field.parse(&(f32::from(min) + 0.75).to_string()),
                Some(f32::from(min) + 1.)
            );
        }
        for field in FIELDS {
            for text in ["", "NaN", "-inf", "1e100", "4px"] {
                assert_eq!(field.parse(text), None);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn screenshot_numeric_commit_rejects_retired_replaced_hidden_or_changed_fields() {
        let mount = MountIdentity {
            generation: 4,
            session_epoch: 7,
        };
        let basis = Basis { mount, value: 12. };
        assert!(basis.current(mount, true, true, 12.));
        assert!(!basis.current(mount, false, true, 12.));
        assert!(!basis.current(
            MountIdentity {
                generation: 5,
                ..mount
            },
            true,
            true,
            12.
        ));
        assert!(!basis.current(mount, true, false, 12.));
        assert!(!basis.current(mount, true, true, 13.));
        assert!(Field::Blur.visible(ActiveTool::Redact, RedactionMode::Blur));
        assert!(!Field::Block.visible(ActiveTool::Redact, RedactionMode::Blur));
        assert!(!Field::Blur.visible(ActiveTool::Text, RedactionMode::Blur));
    }
}
