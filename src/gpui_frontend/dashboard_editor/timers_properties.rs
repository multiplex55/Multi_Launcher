use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::checked_editor::TimersProperty;
use multi_launcher::dashboard::widgets::ActiveTimersConfig;
use std::cell::RefCell;

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) input: Entity<InputState>,
    drag: Rc<RefCell<Option<NumberDrag>>>,
    count_settlement: Option<(u64, u64)>,
    _events: Subscription,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                editor.render_timers_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn timers_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<ActiveTimersConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        (slot.widget == "timers").then(|| {
            if slot.settings.is_null() {
                Ok(ActiveTimersConfig::default())
            } else {
                serde_json::from_value(slot.settings.clone())
            }
        })
    }

    fn current_timers_fields(&self) -> Option<&Fields> {
        self.timers_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn timers_count_focus(&self, window: &Window, cx: &App) -> bool {
        self.current_timers_fields()
            .is_some_and(|fields| fields.input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn timers_count_composing(&self, cx: &App) -> bool {
        self.current_timers_fields()
            .is_some_and(|fields| fields.input.read(cx).has_active_composition())
    }

    pub(super) fn timers_count_receipt(
        &self,
        cx: &App,
    ) -> Option<(Entity<InputState>, SharedString)> {
        let input = self.current_timers_fields()?.input.clone();
        let text = input.read(cx).value();
        Some((input, text))
    }

    pub(super) fn timers_count_pending(&self, cx: &App) -> bool {
        self.timers_count_receipt(cx).is_some_and(|(_, text)| {
            self.selected
                .and_then(|token| self.timers_config(token))
                .and_then(Result::ok)
                .is_some_and(|config| text.as_str() != config.count.to_string())
        })
    }

    pub(super) fn sync_timers_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_timers_fields().is_some() {
            return;
        }
        self.timers_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        let Some(Ok(config)) = self.timers_config(token) else {
            return;
        };
        if !self.unverified
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
            && !self.set_timers_property(token, TimersProperty::Materialize, cx)
        {
            return;
        }
        let input =
            cx.new(|cx| InputState::new(window, cx).default_value(config.count.to_string()));
        self.install_timers_fields(token, input, window, cx);
    }

    pub(super) fn install_timers_fields(
        &mut self,
        token: SlotToken,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let source_mount = mount.clone();
        let events = cx.subscribe_in(
            &input,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !view.current_timers_fields().is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&source_mount)
                        && &fields.input == input
                }) {
                    return;
                }
                match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    }
                    | InputEvent::Blur => {
                        if view.settle_timers_count(window, cx)
                            && matches!(event, InputEvent::PressEnter { .. })
                            && input.focus_handle(cx).is_focused(window)
                        {
                            view.focus.focus(window, cx);
                        }
                    }
                    _ => {}
                }
            },
        );
        self.timers_fields = Some(Fields {
            token,
            mount,
            input,
            drag: Default::default(),
            count_settlement: None,
            _events: events,
        });
    }

    pub(super) fn settle_timers_count(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_timers_fields() else {
            return true;
        };
        let token = fields.token;
        let input = fields.input.clone();
        if input.read(cx).has_active_composition() {
            self.status = Some("Finish composing the Timers count before continuing.".into());
            cx.notify();
            return false;
        }
        let Some(Ok(config)) = self.timers_config(token) else {
            return false;
        };
        let saved = config.count.to_string();
        let value = input.read(cx).value();
        if value.as_str() == saved {
            return true;
        }
        if self.busy
            || self.unverified
            || self.rehosting
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let normalized = if let Some(count) = placement_fields::parse_dimension(value.as_str()) {
            let count = count.clamp(1, 20) as usize;
            let before = self.revision;
            if !self.set_timers_property(token, TimersProperty::Count(count), cx) {
                return false;
            }
            let after = self.revision;
            if before != after
                && let Some(fields) = &mut self.timers_fields
                && fields.token == token
                && fields.input == input
            {
                fields.count_settlement = Some((before, after));
            }
            count.to_string()
        } else {
            saved
        };
        if normalized.as_str() != value.as_str() {
            input.update(cx, |field, cx| field.set_value(normalized, window, cx));
        }
        true
    }

    fn set_timers_property(
        &mut self,
        token: SlotToken,
        property: TimersProperty,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected != Some(token) {
            return false;
        }
        let Some((expected, _)) = self.slot_metadata(token) else {
            return false;
        };
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_timers_property(token, &expected, property)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous_revision = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous_revision);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn reset_timers_properties(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected != Some(token)
            || self.busy
            || self.unverified
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        if self.timers_count_composing(cx) {
            self.status = Some("Finish composing the Timers count before resetting.".into());
            cx.notify();
            return;
        }
        if !self.settle_timers_count(window, cx) {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let count = self.timers_count_receipt(cx);
        let weak = cx.weak_entity();
        let Some((expected, _)) = self.slot_metadata(token) else {
            return;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let authority = authority.clone();
            let count = count.clone();
            let weak = weak.clone();
            let expected = expected.clone();
            alert
                .title(Label::new("Reset widget settings"))
                .description(Label::new(
                    "Restore the default settings for the selected widget.",
                ))
                .confirm()
                .close_button(true)
                .keyboard(true)
                .on_ok(move |_, window, app| {
                    weak.update(app, |view, cx| {
                        if view.selected != Some(token)
                            || view.unverified
                            || view.timers_count_composing(cx)
                            || view.timers_count_receipt(cx) != count
                            || !view
                                .slot_metadata(token)
                                .is_some_and(|(slot, _)| slot == expected)
                            || !view.review_is_current(&authority, revision, window, cx)
                            || !view.set_timers_property(token, TimersProperty::Reset, cx)
                        {
                            return false;
                        }
                        view.timers_fields = None;
                        view.schedule_recent_notes_fields(window, cx);
                        true
                    })
                    .unwrap_or(false)
                })
        });
    }

    fn timers_control_current(
        &self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        input: Option<&Entity<InputState>>,
    ) -> bool {
        if self.selected != Some(token) || !self.mount_is_current(mount) {
            return false;
        }
        match (self.current_timers_fields(), input) {
            (Some(fields), Some(input)) if &fields.input == input => {
                self.revision == revision
                    || fields.count_settlement == Some((revision, self.revision))
            }
            (None, None) => self.revision == revision,
            _ => false,
        }
    }

    fn render_timers_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.timers_config(token)?;
        let mount = self.mount.clone();
        let revision = self.revision;
        let reset_input = self
            .current_timers_fields()
            .map(|fields| fields.input.clone());
        let disabled = disabled || self.rehosting;
        let panel = div()
            .id("dashboard-timers-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: timers"))
                    .child(settings_available(cx))
                    .child(
                        Button::new("dashboard-timers-reset")
                            .small()
                            .label("Reset to defaults")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.timers_control_current(
                                    token,
                                    &mount,
                                    revision,
                                    reset_input.as_ref(),
                                ) {
                                    view.reset_timers_properties(token, window, cx);
                                }
                            })),
                    ),
            );
        let Ok(config) = config else {
            return Some(
                panel
                    .child(Label::new(
                        "Timers settings are invalid. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            );
        };
        let Some(fields) = self.current_timers_fields() else {
            return Some(panel.into_any_element());
        };
        let checked = config.show_completed_recently;
        let checkbox_mount = self.mount.clone();
        let checkbox_input = fields.input.clone();
        let weak = cx.weak_entity();
        let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
        Some(
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            Label::new("Show up to")
                                .id("dashboard-timers-count-caption")
                                .text_sm(),
                        )
                        .child(count_input(fields, config.count, disabled, cx))
                        .child(
                            Label::new("timers")
                                .id("dashboard-timers-count-unit")
                                .text_sm(),
                        ),
                )
                .child(
                    Checkbox::new("dashboard-timers-recent-completions")
                        .accessibility_label("Show recent completions")
                        .checked(checked)
                        .disabled(disabled)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(
                                    CheckboxIndicator::new()
                                        .checked(checked)
                                        .size(px(16.))
                                        .rounded(px(3.))
                                        .border_1()
                                        .border_color(border)
                                        .text_xs()
                                        .child(if checked { "✓" } else { "" }),
                                )
                                .child(
                                    Label::new("Show recent completions")
                                        .id("dashboard-timers-completions-label")
                                        .text_sm(),
                                ),
                        )
                        .on_change(move |value, _, window, app| {
                            let _ = weak.update(app, |view, cx| {
                                if view.timers_control_current(
                                    token,
                                    &checkbox_mount,
                                    revision,
                                    Some(&checkbox_input),
                                ) && !view.busy
                                    && !view.unverified
                                    && view.current(window, cx)
                                    && !window.has_active_dialog(cx)
                                    && view.settle_timers_count(window, cx)
                                {
                                    view.set_timers_property(
                                        token,
                                        TimersProperty::ShowRecentCompletions(
                                            value == CheckboxState::Checked,
                                        ),
                                        cx,
                                    );
                                }
                            });
                        }),
                )
                .into_any_element(),
        )
    }
}

fn count_input(fields: &Fields, value: usize, disabled: bool, cx: &Context<Editor>) -> AnyElement {
    let editor = cx.weak_entity();
    let input = fields.input.clone();
    let token = fields.token;
    let mount = fields.mount.clone();
    let current = move |view: &Editor, window: &mut Window, cx: &mut Context<Editor>| {
        view.current_timers_fields().is_some_and(|active| {
            active.token == token && active.mount.matches(&mount) && active.input == input
        }) && !view.busy
            && !view.unverified
            && !view.rehosting
            && view.current(window, cx)
            && !window.has_active_dialog(cx)
    };
    let press = (
        editor.clone(),
        current.clone(),
        fields.drag.clone(),
        fields.input.clone(),
    );
    let step = (
        editor.clone(),
        current.clone(),
        fields.drag.clone(),
        fields.input.clone(),
    );
    let release = (editor, current, fields.drag.clone(), fields.input.clone());
    let capture = number_drag_area(
        move |event, window, cx| {
            let (editor, current, drag, input) = &press;
            if disabled
                || input.focus_handle(cx).is_focused(window)
                || !editor
                    .update(cx, |view, cx| current(view, window, cx))
                    .unwrap_or(false)
            {
                return;
            }
            *drag.borrow_mut() = Some(NumberDrag::new(
                event.position,
                value as f64,
                0.25,
                Precision::Whole,
                1. ..=20.,
            ));
            window.prevent_default();
            cx.stop_propagation();
        },
        move |event, inside, window, cx| {
            let (editor, current, drag, input) = &step;
            if disabled
                || !window.is_window_active()
                || event.pressed_button != Some(MouseButton::Left)
            {
                drag.borrow_mut().take();
                return;
            }
            let next = drag.borrow_mut().as_mut().and_then(|active| {
                active.update(
                    event.position,
                    inside,
                    event.modifiers.shift,
                    window.scale_factor(),
                )
            });
            if let Some(next) = next {
                let _ = editor.update(cx, |view, cx| {
                    if !current(view, window, cx) {
                        drag.borrow_mut().take();
                    } else if view.set_timers_property(
                        token,
                        TimersProperty::Count(next as usize),
                        cx,
                    ) {
                        input.update(cx, |field, cx| {
                            field.set_value(format!("{next:.0}"), window, cx)
                        });
                    }
                });
            }
        },
        move |event, inside, window, cx| {
            let (editor, current, drag, input) = &release;
            let Some(drag) = drag.borrow_mut().take() else {
                return;
            };
            if !disabled
                && drag.is_click(event.position, inside)
                && editor
                    .update(cx, |view, cx| current(view, window, cx))
                    .unwrap_or(false)
            {
                input.focus_handle(cx).focus(window, cx);
                input.update(cx, |field, cx| field.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        },
    );
    div()
        .relative()
        .w(px(40.))
        .child(Styled::h(
            Input::new(&fields.input)
                .aria_label("Timer count")
                .small()
                .px(px(5.))
                .text_align(gpui::TextAlign::Center)
                .readonly(disabled),
            px(28.),
        ))
        .child(capture)
        .into_any_element()
}
