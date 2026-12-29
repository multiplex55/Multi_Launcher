use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::convert_panel::preferences::{MAX_DECIMAL_PLACES, NumberFormat};

fn parse(text: &str) -> Option<u8> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u8>().ok().filter(|n| *n <= MAX_DECIMAL_PLACES)
}

pub(super) struct Digits {
    pub(super) input: Entity<InputState>,
    drag: Option<(u64, NumberDrag)>,
    _subscription: Subscription,
}

impl ConvertPanel {
    pub(super) fn ensure_digits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mount) = self.mount() else {
            return;
        };
        if self.loading_preferences || self.digits.is_some() {
            return;
        }
        let text = self.preferences.current.decimal_places.to_string();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change)
                    || view.mount() != Some(mount)
                    || input.read(cx).has_active_composition()
                {
                    return;
                }
                let digits = parse(input.read(cx).value().as_str());
                if !view.digits_enabled() || !view.current(mount, window, cx) {
                    view.sync_digits(window, cx);
                    return;
                }
                if let Some(n) = digits {
                    if n != view.preferences.current.decimal_places {
                        view.copy.invalidate();
                        view.session
                            .edit_preferences(&mut view.preferences, prefs::Edit::Digits(n));
                    }
                }
                cx.notify();
            },
        );
        self.digits = Some(Digits {
            input,
            drag: None,
            _subscription: subscription,
        });
    }

    pub(super) fn sync_digits(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = &self.digits {
            let value = self.preferences.current.decimal_places.to_string();
            if d.input.read(cx).value().as_str() != value {
                d.input
                    .update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
    }

    pub(super) fn digits_enabled(&self) -> bool {
        !self.loading_preferences
            && !self.saving_preferences
            && self.preferences.current.number_format != NumberFormat::Smart
    }
    pub(super) fn digits_invalid(&self, cx: &App) -> bool {
        self.digits_enabled()
            && self.digits.as_ref().is_some_and(|d| {
                d.input.read(cx).has_active_composition()
                    || parse(d.input.read(cx).value().as_str())
                        != Some(self.preferences.current.decimal_places)
            })
    }

    fn drag_current(
        &self,
        mount: MountIdentity,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.session.revision == revision
            && self.digits_enabled()
            && self.current(mount, window, cx)
            && self
                .digits
                .as_ref()
                .is_some_and(|d| !d.input.read(cx).has_active_composition())
    }

    pub(super) fn digits_control(&self, mount: MountIdentity, cx: &Context<Self>) -> AnyElement {
        let Some(d) = &self.digits else {
            return Empty.into_any_element();
        };
        let focus = d.input.focus_handle(cx);
        let press = cx.weak_entity();
        let motion = press.clone();
        let release = press.clone();
        let enabled = self.digits_enabled();
        let revision = self.session.revision;
        let input = div()
            .relative()
            .w(px(54.))
            .child(
                Input::new(&d.input)
                    .small()
                    .h(px(28.))
                    .aria_label("Digits")
                    .disabled(!enabled),
            )
            .when(enabled, |row| {
                row.child(number_drag_area(
                    move |event, window, app| {
                        let _ = press.update(app, |view, cx| {
                            if !view.drag_current(mount, revision, window, cx) {
                                return;
                            }
                            let Some(d) = &mut view.digits else {
                                return;
                            };
                            if d.input.focus_handle(cx).is_focused(window) {
                                return;
                            }
                            d.drag = Some((
                                revision,
                                NumberDrag::new(
                                    event.position,
                                    view.preferences.current.decimal_places.into(),
                                    1.,
                                    Precision::Whole,
                                    0.0..=MAX_DECIMAL_PLACES.into(),
                                ),
                            ));
                            window.prevent_default();
                            cx.stop_propagation();
                        });
                    },
                    move |event, inside, window, app| {
                        let _ = motion.update(app, |view, cx| {
                            let Some((rev, mut drag)) =
                                view.digits.as_mut().and_then(|d| d.drag.take())
                            else {
                                return;
                            };
                            if event.pressed_button != Some(MouseButton::Left)
                                || !view.drag_current(mount, rev, window, cx)
                            {
                                return;
                            }
                            if let Some(n) = drag.update(
                                event.position,
                                inside,
                                event.modifiers.shift,
                                window.scale_factor(),
                            ) {
                                view.apply(
                                    mount,
                                    rev,
                                    Change::Preference(prefs::Edit::Digits(n as u8)),
                                    window,
                                    cx,
                                );
                            }
                            if let Some(d) = &mut view.digits {
                                d.drag = Some((view.session.revision, drag));
                            }
                        });
                    },
                    move |event, inside, window, app| {
                        let _ = release.update(app, |view, cx| {
                            let Some((rev, drag)) =
                                view.digits.as_mut().and_then(|d| d.drag.take())
                            else {
                                return;
                            };
                            if !view.drag_current(mount, rev, window, cx) {
                                return;
                            }
                            if drag.is_click(event.position, inside)
                                && let Some(d) = &view.digits
                            {
                                d.input.focus_handle(cx).focus(window, cx);
                                d.input.update(cx, |input, cx| input.select_all(window, cx));
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                        });
                    },
                ))
            });
        let field = self.reveal_wrapper(&focus, false, mount, cx).child(input);
        let field = self.jump.input("Digits", focus, field, enabled, cx);
        div()
            .flex()
            .items_center()
            .gap_1()
            .child("Digits")
            .child(field)
            .when(self.digits_invalid(cx), |row| {
                row.child(format!("Enter 0–{MAX_DECIMAL_PLACES}"))
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_DECIMAL_PLACES, parse};
    #[::core::prelude::v1::test]
    fn convert_panel_digits_accept_only_bounded_decimal_integers() {
        assert_eq!(parse("0"), Some(0));
        assert_eq!(
            parse(&MAX_DECIMAL_PLACES.to_string()),
            Some(MAX_DECIMAL_PLACES)
        );
        for invalid in ["", "-1", "+2", "x", "1.2", " 3", "256"] {
            assert_eq!(parse(invalid), None);
        }
        assert_eq!(
            parse(&(u16::from(MAX_DECIMAL_PLACES) + 1).to_string()),
            None
        );
    }
}
