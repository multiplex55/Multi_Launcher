//! Dashboard property controls for Windows, Windows Overview, Processes and Recycle Bin.
use super::jump::{MonitorBindings, MonitorControl as Role};
use super::*;
use multi_launcher::dashboard::{
    checked_editor::{MonitorProperty as Property, MonitorSettings},
    config::SlotConfig,
    widgets::RefreshMode,
};

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                editor.monitor_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[derive(Clone, Copy)]
enum Number {
    Limit,
    Interval,
    Throttle,
}

impl Number {
    fn row_id(self) -> &'static str {
        match self {
            Self::Limit => "dashboard-monitor-limit",
            Self::Interval => "dashboard-monitor-interval",
            Self::Throttle => "dashboard-monitor-throttle",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Limit => "Show up to",
            Self::Interval => "Refresh every",
            Self::Throttle => "Minimum interval",
        }
    }
    fn parse(self, text: &str) -> Option<Property> {
        match self {
            Self::Limit => text
                .trim()
                .parse::<usize>()
                .ok()
                .filter(|value| (1..=25).contains(value))
                .map(Property::Limit),
            Self::Interval | Self::Throttle => {
                let value = text
                    .trim()
                    .parse::<f32>()
                    .ok()
                    .filter(|value| (1.0..=300.0).contains(value))?;
                Some(match self {
                    Self::Throttle => Property::Throttle(value),
                    _ => Property::Interval(value),
                })
            }
        }
    }
    fn step(self, value: f32, direction: f32) -> Property {
        match self {
            Self::Limit => Property::Limit((value + direction).clamp(1., 25.) as usize),
            Self::Interval => Property::Interval((value + direction * 0.5).clamp(1., 300.)),
            Self::Throttle => Property::Throttle((value + direction * 0.5).clamp(1., 300.)),
        }
    }
}

#[derive(Clone)]
struct Target {
    token: SlotToken,
    expected: SlotConfig,
    revision: u64,
    mount: utility_mount::MountReceipt,
}

impl Target {
    fn matches(&self, editor: &Editor) -> bool {
        editor.selected == Some(self.token)
            && editor.revision == self.revision
            && !editor.busy
            && !editor.unverified
            && !editor.rehosting
            && editor.mount_is_current(&self.mount)
            && editor
                .slot_metadata(self.token)
                .is_some_and(|(slot, _)| slot == self.expected)
    }

    fn button(
        &self,
        id: &str,
        label: String,
        disabled: bool,
        action: Action,
        cx: &Context<Editor>,
    ) -> Button {
        let target = self.clone();
        Button::new(SharedString::from(format!("dashboard-monitor-{id}")))
            .small()
            .label(label)
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !target.matches(view)
                    || !view.current(window, cx)
                    || window.has_active_dialog(cx)
                    || view.fields_composing(cx)
                {
                    return;
                }
                match action {
                    Action::Set(property) => {
                        view.set_monitor_property(&target, property, cx);
                    }
                    Action::Edit(number, value) => {
                        view.edit_monitor_number(target.clone(), number, value, window, cx)
                    }
                    Action::Reset => {
                        let weak = cx.weak_entity();
                        let reviewed = target.clone();
                        view.open_widget_reset_confirmation(window, cx, move |_, app| {
                            weak.update(app, |editor, cx| {
                                editor.set_monitor_property(&reviewed, Property::Reset, cx)
                            })
                            .unwrap_or(false)
                        });
                    }
                }
            }))
    }

    fn number_row(
        &self,
        bindings: &MonitorBindings<'_>,
        number: Number,
        value: f32,
        unit: &str,
        disabled: bool,
        cx: &Context<Editor>,
    ) -> AnyElement {
        let [less, edit, more] = match number {
            Number::Limit => [Role::LimitLess, Role::Limit, Role::LimitMore],
            Number::Interval => [Role::IntervalLess, Role::Interval, Role::IntervalMore],
            Number::Throttle => [Role::ThrottleLess, Role::Throttle, Role::ThrottleMore],
        };
        let label = number.label();
        let max = if matches!(number, Number::Limit) {
            25.
        } else {
            300.
        };
        div()
            .id(number.row_id())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new(label).id("caption"))
            .child(
                bindings.button(
                    less,
                    self.button(
                        &format!("{label}-less"),
                        "−".into(),
                        disabled || value <= 1.,
                        Action::Set(number.step(value, -1.)),
                        cx,
                    )
                    .accessibility_label(format!("Decrease {label}")),
                    cx,
                ),
            )
            .child(
                bindings.button(
                    edit,
                    self.button(
                        label,
                        format!("{value} {unit}"),
                        disabled,
                        Action::Edit(number, value),
                        cx,
                    )
                    .accessibility_label(format!("Edit {label}: {value} {unit}")),
                    cx,
                ),
            )
            .child(
                bindings.button(
                    more,
                    self.button(
                        &format!("{label}-more"),
                        "+".into(),
                        disabled || value >= max,
                        Action::Set(number.step(value, 1.)),
                        cx,
                    )
                    .accessibility_label(format!("Increase {label}")),
                    cx,
                ),
            )
            .into_any_element()
    }
}

#[derive(Clone, Copy)]
enum Action {
    Set(Property),
    Edit(Number, f32),
    Reset,
}

impl Editor {
    fn set_monitor_property(
        &mut self,
        target: &Target,
        property: Property,
        cx: &mut Context<Self>,
    ) -> bool {
        if !target.matches(self) {
            return false;
        }
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_monitor_property(target.token, &target.expected, property)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(message) => {
                self.status = Some(message);
                cx.notify();
                false
            }
        }
    }

    fn edit_monitor_number(
        &self,
        target: Target,
        number: Number,
        value: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()));
        let editor = cx.weak_entity();
        let initial = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, app| {
            if initial.replace(false) {
                input.focus_handle(app).focus(window, app);
                input.update(app, |input, cx| input.select_all(window, cx));
            }
            let field = input.clone();
            let editor = editor.clone();
            let authority = authority.clone();
            let target = target.clone();
            dialog
                .title(number.label())
                .overlay_closable(false)
                .child(Label::new(if matches!(number, Number::Limit) {
                    "Enter a whole number from 1 to 25."
                } else {
                    "Enter 1 to 300 seconds. Decimal values are allowed."
                }))
                .child(Input::new(&input).aria_label(number.label()))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            Button::new("monitor-number-apply")
                                .label("Apply")
                                .primary()
                                .on_click(move |_, window, app| {
                                    if field.read(app).has_active_composition()
                                        || !window.has_active_dialog(app)
                                    {
                                        return;
                                    }
                                    let Some(property) = number.parse(&field.read(app).value())
                                    else {
                                        field.focus_handle(app).focus(window, app);
                                        field.update(app, |input, cx| input.select_all(window, cx));
                                        return;
                                    };
                                    if editor
                                        .update(app, |editor, cx| {
                                            editor.review_is_current(
                                                &authority,
                                                target.revision,
                                                window,
                                                cx,
                                            ) && editor.set_monitor_property(&target, property, cx)
                                        })
                                        .unwrap_or(false)
                                    {
                                        window.close_dialog(app);
                                    }
                                }),
                        )
                        .child(
                            Button::new("monitor-number-cancel")
                                .label("Cancel")
                                .on_click(|_, window, app| window.close_dialog(app)),
                        ),
                )
        });
    }

    fn monitor_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let (expected, _) = self.slot_metadata(token)?;
        let unit = match expected.widget.as_str() {
            "windows" | "windows_overview" => "windows",
            "processes" => "processes",
            "recycle_bin" => "",
            _ => return None,
        };
        let disabled = disabled || self.rehosting;
        let target = Target {
            token,
            expected,
            revision: self.revision,
            mount: self.mount.clone(),
        };
        let mut body = div()
            .id("dashboard-monitor-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings").id("monitor-settings-heading"))
            .child(Label::new(format!("Widget: {}", target.expected.widget)).id("monitor-widget"))
            .child(self.jump_reset(
                token,
                &target.expected.widget,
                disabled,
                target.button(
                    "reset",
                    "Reset to defaults".into(),
                    disabled,
                    Action::Reset,
                    cx,
                ),
                cx,
            ));
        let Ok(settings) = MonitorSettings::read(&target.expected) else {
            return Some(
                body.child(Label::new(
                    "Invalid widget settings. Reset to defaults to edit.",
                ))
                .into_any_element(),
            );
        };
        let bindings = self.monitor_bindings(token, &target.expected.widget, disabled);
        if let Some(limit) = settings.limit {
            body = body.child(target.number_row(
                &bindings,
                Number::Limit,
                limit as f32,
                unit,
                disabled,
                cx,
            ));
        }
        if let Some(show) = settings.show_close {
            body = body.child(
                bindings.button(
                    Role::Close,
                    target
                        .button(
                            "show-close",
                            format!("Show close buttons: {}", if show { "On" } else { "Off" }),
                            disabled,
                            Action::Set(Property::ShowClose(!show)),
                            cx,
                        )
                        .selected(show),
                    cx,
                ),
            );
        }
        body = body.child(target.number_row(
            &bindings,
            Number::Interval,
            settings.interval,
            "s",
            disabled,
            cx,
        ));
        let mut modes = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Refresh mode").id("monitor-refresh-mode"));
        for (mode, role) in [
            (RefreshMode::Auto, Role::Auto),
            (RefreshMode::Manual, Role::Manual),
            (RefreshMode::Throttled, Role::Throttled),
        ] {
            modes = modes.child(
                bindings.button(
                    role,
                    target
                        .button(
                            &format!("mode-{mode}"),
                            mode.to_string(),
                            disabled,
                            Action::Set(Property::Mode(mode)),
                            cx,
                        )
                        .selected(settings.mode == mode),
                    cx,
                ),
            );
        }
        body = body.child(modes);
        if settings.mode == RefreshMode::Throttled {
            body = body.child(target.number_row(
                &bindings,
                Number::Throttle,
                settings.throttle,
                "s",
                disabled,
                cx,
            ));
        }
        Some(body.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Number, Property};
    #[test]
    fn monitor_properties_numeric_rows_have_distinct_accessibility_parents() {
        let rows = [Number::Limit, Number::Interval, Number::Throttle].map(Number::row_id);
        assert_eq!(std::collections::HashSet::from(rows).len(), 3);
    }
    #[test]
    fn monitor_properties_fractional_entry_steps_and_stock_bounds() {
        assert_eq!(
            Number::Interval.parse(" 2.25 "),
            Some(Property::Interval(2.25))
        );
        assert_eq!(Number::Throttle.step(2.25, 1.), Property::Throttle(2.75));
        assert_eq!(Number::Interval.step(299.75, 1.), Property::Interval(300.));
        assert_eq!(Number::Throttle.step(1.25, -1.), Property::Throttle(1.));
        assert_eq!(Number::Limit.step(24., 1.), Property::Limit(25));
        assert_eq!(Number::Limit.parse("25"), Some(Property::Limit(25)));
        for text in ["0", "26", "1.5", "NaN"] {
            assert_eq!(Number::Limit.parse(text), None);
        }
        for text in ["0.99", "300.01", "NaN", "inf"] {
            assert_eq!(Number::Interval.parse(text), None);
        }
    }
}
