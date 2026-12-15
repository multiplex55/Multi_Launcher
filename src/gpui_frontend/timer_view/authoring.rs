use super::jump::Role;
use super::*;
use gpui_kit::component::Side;

fn preview_sound_name(index: usize) -> Result<&'static str, &'static str> {
    match multi_launcher::sound::SOUND_NAMES.get(index).copied() {
        Some(name) if name != "None" => Ok(name),
        _ => Err("'None' is not a valid sound."),
    }
}

#[derive(Clone)]
struct SoundChoice {
    editor: WeakEntity<TimerView>,
    mount: utility_mount::MountReceipt,
    trigger: FocusHandle,
    epoch: u64,
    index: usize,
}

impl SoundChoice {
    fn deliver(
        self,
        popup_focus: Option<FocusHandle>,
        retries: u8,
        window: &mut Window,
        app: &mut App,
    ) {
        let waiting = self
            .editor
            .update(app, |view, cx| {
                if view.sound_menu_epoch.get() != self.epoch
                    || !self.mount.is_current()
                    || !self.mount.matches(&view.mount)
                    || view.rehosting
                    || view.busy.load(Ordering::Acquire)
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                    || !view.host_current(window, cx, true)
                {
                    return false;
                }
                let stack = window.context_stack();
                let focus = window.focused(cx);
                if context_stack_has_primary(&stack, "PopupMenu") {
                    return popup_focus.is_some() && popup_focus == focus;
                }
                if context_stack_has_primary(&stack, "Dialog")
                    || context_stack_has_primary(&stack, "AlertDialog")
                    || !view.focus.contains(&self.trigger, window)
                    || (focus.is_some()
                        && !view.focus.is_focused(window)
                        && !view.focus.contains_focused(window, cx))
                    || !view.current(window, cx)
                {
                    return false;
                }
                // The popover owns focus restoration. Its previous focus can
                // be Duration or another live control in this Timer form.
                if view.sound != self.index {
                    view.sound = self.index;
                    view.feedback = None;
                }
                cx.notify();
                false
            })
            .unwrap_or(false);
        if waiting && retries > 0 {
            window.on_next_frame(move |window, app| {
                self.deliver(popup_focus, retries - 1, window, app)
            });
        }
    }
}

impl TimerView {
    pub(in crate::gpui_frontend) fn form_title(&self) -> &'static str {
        if self.alarm {
            "Set Alarm"
        } else {
            "Create Timer"
        }
    }

    #[inline(never)]
    fn render_sound_picker(&self, disabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let focus = self.jump.sound.clone();
        let receipt = self.mount.clone();
        let epoch = self.sound_menu_epoch.clone();
        let editor = cx.weak_entity();
        let current = self.sound;
        let palette = appearance::current(cx).palette;
        let triangle_fill = appearance::to_hsla(palette.primary_text);
        Button::new("timer-sound")
            .small()
            .w(px(160.0))
            .h(px(28.0))
            .px(px(7.0))
            .track_focus(&focus)
            .tab_stop(true)
            .accessibility_label("Sound")
            .disabled(disabled)
            .child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        Label::new(multi_launcher::sound::SOUND_NAMES[current])
                            .id("timer-sound-caption")
                            .text_sm(),
                    )
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let mut triangle = gpui::PathBuilder::fill();
                                triangle.move_to(bounds.origin);
                                triangle.line_to(point(bounds.right(), bounds.top()));
                                triangle.line_to(point(bounds.center().x, bounds.bottom()));
                                triangle.close();
                                if let Ok(path) = triangle.build() {
                                    window.paint_path(path, triangle_fill);
                                }
                            },
                        )
                        .w(px(12.0))
                        .h(px(7.0))
                        .mr(px(2.0))
                        .flex_shrink_0(),
                    ),
            )
            .dropdown_menu(move |mut menu, _, _| {
                let opening = epoch.get().wrapping_add(1);
                epoch.set(opening);
                menu = menu
                    .min_w(px(160.0))
                    .max_w(px(160.0))
                    .max_h(px(214.0))
                    .check_side(Side::Right)
                    .scrollable(true);
                for (index, label) in multi_launcher::sound::SOUND_NAMES.iter().enumerate() {
                    let choice = SoundChoice {
                        editor: editor.clone(),
                        mount: receipt.clone(),
                        trigger: focus.clone(),
                        epoch: opening,
                        index,
                    };
                    menu = menu.item(
                        PopupMenuItem::new(*label)
                            .checked(index == current)
                            .on_click(move |_, window, app| {
                                let choice = choice.clone();
                                let popup_focus = window.focused(app);
                                window.on_next_frame(move |window, app| {
                                    choice.deliver(popup_focus, 2, window, app)
                                });
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_authoring(
        &self,
        inputs: &timer_host::Inputs,
        busy: bool,
        scope: jump::Scope,
        draft: Option<jump::Draft>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let disabled = busy || self.rehosting;
        let start = self.mount.clone();
        let close = self.mount.clone();
        let preview = self.mount.clone();
        let rehost_mount = self.mount.clone();
        let rehost_click_mount = rehost_mount.clone();
        let rehost_source_popout = self.host_popout;
        let current_text = inputs.duration.read(cx).value().to_string();
        let picker_disabled = disabled || !scope.picker_enabled;
        let palette = appearance::current(cx).palette;
        let field_fill = appearance::to_hsla(palette.window_surface);
        let body_label = |id: &'static str, label: &'static str| Label::new(label).id(id).text_sm();
        let number = |field: scrub::Field,
                      id: &'static str,
                      label: &'static str,
                      accessibility: &'static str,
                      input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(body_label(id, label))
                .child(self.jump.wrap(
                    self.render_picker_number(field, input, accessibility, picker_disabled, cx),
                    Role::Number(field),
                    &draft,
                    cx,
                ))
                .into_any_element()
        };
        let rehost = Button::new("timer-rehost")
            .track_focus(&self.jump.host)
            .tab_stop(true)
            .small()
            .h(px(28.0))
            .self_start()
            .label(if rehost_source_popout {
                "Dock"
            } else {
                "Pop Out"
            })
            .disabled(disabled)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, _, window, cx| {
                    if rehost_mount.is_current()
                        && rehost_mount.matches(&view.mount)
                        && view.host_popout == rehost_source_popout
                    {
                        view.requested_focus = Some(view.focus_target(window, cx));
                    }
                }),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if rehost_click_mount.is_current()
                    && rehost_click_mount.matches(&view.mount)
                    && view.host_popout == rehost_source_popout
                {
                    view.request_rehost(!rehost_source_popout, window, cx);
                }
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .self_start()
                    .child(self.jump.wrap(rehost, Role::Host, &draft, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(body_label(
                        "timer-duration-caption",
                        if self.alarm { "Time" } else { "Duration" },
                    ))
                    .child(
                        div().w(px(220.0)).min_w_0().child(
                            self.jump.wrap(
                                Input::new(&inputs.duration)
                                    .small()
                                    .h(px(24.0))
                                    .bg(field_fill)
                                    .readonly(disabled)
                                    .aria_label(if self.alarm {
                                        "Alarm date and time"
                                    } else {
                                        "Duration"
                                    }),
                                Role::Duration,
                                &draft,
                                cx,
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(number(
                        scrub::Field::Hours,
                        "timer-hours-caption",
                        if self.alarm { "Hour" } else { "Hours" },
                        if self.alarm {
                            "Alarm hour"
                        } else {
                            "Timer hours"
                        },
                        &inputs.hours,
                    ))
                    .child(number(
                        scrub::Field::Minutes,
                        "timer-minutes-caption",
                        if self.alarm { "Minute" } else { "Minutes" },
                        if self.alarm {
                            "Alarm minute"
                        } else {
                            "Timer minutes"
                        },
                        &inputs.minutes,
                    ))
                    .when(!self.alarm, |row| {
                        row.child(number(
                            scrub::Field::Seconds,
                            "timer-seconds-caption",
                            "Seconds",
                            "Timer seconds",
                            &inputs.seconds,
                        ))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        Label::new(if self.alarm {
                            "Use HH:MM, Nd HH:MM, or YYYY-MM-DD HH:MM."
                        } else {
                            "Use Ns, Nm, Nh, mm:ss, or hh:mm:ss."
                        })
                        .id("timer-input-format")
                        .text_size(px(11.0))
                        .line_height(px(15.0))
                        .text_color(appearance::to_hsla(palette.primary_text).opacity(0.65)),
                    )
                    .when(self.alarm, |help| {
                        use chrono::TimeZone;
                        help.child(
                            Label::new(picker::alarm_preview(
                                &current_text,
                                chrono::Local::now(),
                                |time| chrono::Local.from_local_datetime(&time),
                            ))
                            .id("timer-alarm-preview")
                            .text_sm(),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(body_label("timer-name-caption", "Name"))
                    .child(
                        div().w(px(220.0)).min_w_0().child(
                            self.jump.wrap(
                                Input::new(&inputs.label)
                                    .small()
                                    .h(px(24.0))
                                    .bg(field_fill)
                                    .readonly(disabled)
                                    .aria_label("Name"),
                                Role::Name,
                                &draft,
                                cx,
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(body_label("timer-sound-label", "Sound"))
                    .child(self.jump.wrap(
                        self.render_sound_picker(disabled, cx),
                        Role::Sound,
                        &draft,
                        cx,
                    ))
                    .child(
                        self.jump.wrap(
                            Button::new("timer-preview")
                                .track_focus(&self.jump.play)
                                .tab_stop(true)
                                .small()
                                .h(px(28.0))
                                .label("Play")
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if !view.busy.load(Ordering::Acquire)
                                        && preview.is_current()
                                        && preview.matches(&view.mount)
                                        && view.current(window, cx)
                                        && window.is_window_active()
                                        && !window.has_active_dialog(cx)
                                    {
                                        match preview_sound_name(view.sound) {
                                            Ok(name) => multi_launcher::sound::play_sound(name),
                                            Err(error) => {
                                                view.feedback = Some(error.into());
                                                cx.notify();
                                            }
                                        }
                                    }
                                })),
                            Role::Play,
                            &draft,
                            cx,
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        self.jump.wrap(
                            Button::new("timer-start")
                                .track_focus(&self.jump.start)
                                .tab_stop(true)
                                .small()
                                .h(px(28.0))
                                .label("Start")
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if start.is_current() && start.matches(&view.mount) {
                                        view.start(window, cx);
                                    }
                                })),
                            Role::Start,
                            &draft,
                            cx,
                        ),
                    )
                    .child(
                        self.jump.wrap(
                            Button::new("timer-close")
                                .track_focus(&self.jump.cancel)
                                .tab_stop(true)
                                .small()
                                .h(px(28.0))
                                .label("Cancel")
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if close.is_current() && close.matches(&view.mount) {
                                        view.close(window, cx);
                                    }
                                })),
                            Role::Cancel,
                            &draft,
                            cx,
                        ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::preview_sound_name;

    #[test]
    fn timer_sound_preview_rejects_none_and_accepts_real_sounds() {
        let names = multi_launcher::sound::SOUND_NAMES;
        assert_eq!(preview_sound_name(0), Err("'None' is not a valid sound."));
        assert_eq!(preview_sound_name(1), Ok(names[1]));
        assert!(preview_sound_name(names.len()).is_err());
    }
}
