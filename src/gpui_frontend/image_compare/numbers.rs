//! Numeric controls for the image camera and wipe position.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Field {
    Wipe,
    Zoom,
}

impl Field {
    fn index(self) -> usize {
        match self {
            Self::Wipe => 0,
            Self::Zoom => 1,
        }
    }

    fn parse(self, text: &str) -> Option<f32> {
        let value: f32 = text.trim().parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        Some(match self {
            Self::Wipe => value.clamp(0., 1.),
            Self::Zoom => value.clamp(0.1, 8.),
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wipe => "A to B wipe fraction",
            Self::Zoom => "Image zoom factor",
        }
    }
}

struct Basis {
    mount: MountReceipt,
    revisions: [u64; 2],
    frame: Option<PairKey>,
    displayed: String,
}

impl Basis {
    fn capture(view: &CompareView, displayed: String) -> Self {
        Self {
            mount: view.mount.clone(),
            revisions: view.session.snapshot().revisions(),
            frame: view.frame.as_ref().map(|frame| frame.key),
            displayed,
        }
    }

    fn current(&self, view: &CompareView) -> bool {
        self.mount.is_current()
            && view.mount.matches(&self.mount)
            && view.session.snapshot().revisions() == self.revisions
            && view.frame.as_ref().map(|frame| frame.key) == self.frame
    }
}

pub(super) struct Fields {
    inputs: [Entity<InputState>; 2],
    _subscriptions: [Subscription; 2],
    basis: [Option<Basis>; 2],
}

impl Fields {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<CompareView>,
        wipe: f32,
        zoom: f32,
    ) -> Self {
        let values = [wipe, zoom];
        let inputs = std::array::from_fn(|i| {
            cx.new(|cx| InputState::new(window, cx).default_value(format!("{:.2}", values[i])))
        });
        let subscriptions = std::array::from_fn(|i| {
            let field = [Field::Wipe, Field::Zoom][i];
            cx.subscribe_in(
                &inputs[i],
                window,
                move |view, input, event: &InputEvent, window, cx| {
                    if input != &view.numbers.inputs[i] {
                        return;
                    }
                    if matches!(event, InputEvent::Focus) {
                        let displayed = input.read(cx).value().to_string();
                        view.numbers.basis[i] = Some(Basis::capture(view, displayed));
                    } else if matches!(
                        event,
                        InputEvent::Blur
                            | InputEvent::PressEnter {
                                secondary: false,
                                shift: false
                            }
                    ) {
                        if input.read(cx).has_active_composition() {
                            return;
                        }
                        let entered = matches!(event, InputEvent::PressEnter { .. });
                        let text = input.read(cx).value().to_string();
                        let basis = view.numbers.basis[i].take();
                        if view.current(window, cx)
                            && (field != Field::Wipe || view.mode == Mode::Wipe)
                            && basis
                                .as_ref()
                                .is_some_and(|basis| basis.current(view) && basis.displayed != text)
                            && let Some(value) = field.parse(&text)
                        {
                            match field {
                                Field::Wipe => {
                                    view.wipe = value;
                                    view.sync_wipe(window, cx);
                                }
                                Field::Zoom => {
                                    view.camera.zoom_to(value);
                                    view.sync_zoom(window, cx);
                                }
                            }
                        } else {
                            let value = match field {
                                Field::Wipe => view.wipe,
                                Field::Zoom => view.camera.zoom,
                            };
                            view.numbers.sync(field, value, window, cx);
                        }
                        if entered {
                            let displayed = input.read(cx).value().to_string();
                            view.numbers.basis[i] = Some(Basis::capture(view, displayed));
                        }
                        cx.notify();
                    }
                },
            )
        });
        Self {
            inputs,
            _subscriptions: subscriptions,
            basis: [None, None],
        }
    }

    pub(super) fn sync(
        &self,
        field: Field,
        value: f32,
        window: &mut Window,
        cx: &mut Context<CompareView>,
    ) {
        let input = &self.inputs[field.index()];
        let text = format!("{value:.2}");
        if input.read(cx).value().as_str() != text {
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
    }

    pub(super) fn input(&self, field: Field, disabled: bool) -> impl IntoElement {
        div().w(px(76.)).child(
            Input::new(&self.inputs[field.index()])
                .aria_label(field.label())
                .disabled(disabled),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn numeric_controls_clamp_finite_values_and_reject_invalid_text() {
        assert_eq!(Field::Wipe.parse(" 0.25 "), Some(0.25));
        assert_eq!(Field::Wipe.parse("1"), Some(1.));
        assert_eq!(Field::Wipe.parse("-1"), Some(0.));
        assert_eq!(Field::Wipe.parse("120"), Some(1.));
        assert_eq!(
            Field::Wipe.parse("0.25").map(|value| value * 100.),
            Some(25.)
        );
        assert_eq!(Field::Zoom.parse("1.25"), Some(1.25));
        assert_eq!(Field::Zoom.parse("0"), Some(0.1));
        assert_eq!(Field::Zoom.parse("9"), Some(8.));
        for value in ["", "NaN", "inf", "-inf", "abc"] {
            assert_eq!(Field::Wipe.parse(value), None);
            assert_eq!(Field::Zoom.parse(value), None);
        }
    }
}
