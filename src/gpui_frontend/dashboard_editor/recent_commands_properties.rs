use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::checked_editor::{FrequentCommandsProperty, RecentCommandsProperty};
use multi_launcher::dashboard::widgets::{FrequentCommandsConfig, RecentCommandsConfig};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CountWidget { RecentCommands, FrequentCommands }

impl CountWidget {
    pub(super) fn widget_name(self) -> &'static str {
        match self { Self::RecentCommands => "recent_commands", Self::FrequentCommands => "frequent_commands" }
    }
    fn label(self) -> &'static str {
        match self { Self::RecentCommands => "Recent Commands", Self::FrequentCommands => "Frequent Commands" }
    }
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) kind: CountWidget,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) input: Entity<InputState>,
    drag: Rc<RefCell<Option<NumberDrag>>>,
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
                editor.render_recent_commands_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn recent_commands_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<RecentCommandsConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        (slot.widget == "recent_commands").then(|| {
            if slot.settings.is_null() {
                Ok(RecentCommandsConfig::default())
            } else {
                serde_json::from_value(slot.settings.clone())
            }
        })
    }

    pub(super) fn frequent_commands_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<FrequentCommandsConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        (slot.widget == "frequent_commands").then(|| {
            if slot.settings.is_null() { Ok(FrequentCommandsConfig::default()) }
            else { serde_json::from_value(slot.settings.clone()) }
        })
    }

    fn selected_count(&self, token: SlotToken) -> Option<(CountWidget, usize)> {
        if let Some(result) = self.recent_commands_config(token) {
            return result.ok().map(|config| (CountWidget::RecentCommands, config.count));
        }
        self.frequent_commands_config(token)?.ok()
            .map(|config| (CountWidget::FrequentCommands, config.count))
    }

    pub(super) fn current_count_fields(&self) -> Option<&Fields> {
        self.recent_commands_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token)
                && self.mount_is_current(&fields.mount)
                && self.selected_count(fields.token).is_some_and(|(kind, _)| kind == fields.kind)
        })
    }

    pub(super) fn command_count_drag_active(&self) -> bool {
        self.current_count_fields().is_some_and(|fields| fields.drag.borrow().is_some())
    }

    pub(super) fn recent_commands_count_focus(&self, window: &Window, cx: &App) -> bool {
        self.current_count_fields()
            .is_some_and(|fields| fields.input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn recent_commands_count_composing(&self, cx: &App) -> bool {
        self.current_count_fields()
            .is_some_and(|fields| fields.input.read(cx).has_active_composition())
    }

    pub(super) fn recent_commands_count_receipt(
        &self,
        cx: &App,
    ) -> Option<(CountWidget, Entity<InputState>, SharedString)> {
        let fields = self.current_count_fields()?;
        let input = fields.input.clone();
        let text = input.read(cx).value();
        Some((fields.kind, input, text))
    }

    pub(super) fn recent_commands_count_pending(&self, cx: &App) -> bool {
        self.recent_commands_count_receipt(cx)
            .is_some_and(|(kind, _, text)| {
                self.selected
                    .and_then(|token| self.recent_commands_config(token))
                    .and_then(Result::ok)
                    .filter(|_| kind == CountWidget::RecentCommands)
                    .is_some_and(|config| text.as_str() != config.count.to_string())
                    || self.selected
                        .and_then(|token| self.frequent_commands_config(token))
                        .and_then(Result::ok)
                        .filter(|_| kind == CountWidget::FrequentCommands)
                        .is_some_and(|config| text.as_str() != config.count.to_string())
            })
    }

    pub(super) fn sync_recent_commands_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_count_fields().is_some() {
            return;
        }
        self.recent_commands_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        let Some((kind, count)) = self.selected_count(token) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(count.to_string()));
        self.install_count_fields(token, kind, input, window, cx);
    }

    pub(super) fn install_recent_commands_fields(
        &mut self,
        token: SlotToken,
        input: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.install_count_fields(token, CountWidget::RecentCommands, input, window, cx);
    }

    pub(super) fn install_count_fields(
        &mut self,
        token: SlotToken,
        kind: CountWidget,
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
                if !view.current_count_fields().is_some_and(|fields| {
                    fields.token == token && fields.kind == kind
                        && fields.mount.matches(&source_mount) && &fields.input == input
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
                        if view.settle_recent_commands_count(window, cx)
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
        self.recent_commands_fields = Some(Fields {
            token,
            kind,
            mount,
            input,
            drag: Default::default(),
            _events: events,
        });
    }

    pub(super) fn settle_recent_commands_count(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_count_fields() else {
            return true;
        };
        let token = fields.token;
        let kind = fields.kind;
        let input = fields.input.clone();
        if input.read(cx).has_active_composition() {
            self.status = Some(format!("Finish composing the {} count before continuing.", fields.kind.label()).into());
            cx.notify();
            return false;
        }
        let Some((current_kind, count)) = self.selected_count(token) else {
            return false;
        };
        if current_kind != kind { return false; }
        let saved = count.to_string();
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
        let normalized = if let Ok(count) = value.trim().parse::<i128>() {
            let count = count.clamp(1, 50) as usize;
            if !self.set_count_property(token, kind, count, cx) {
                return false;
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

    pub(super) fn set_count_property(
        &mut self,
        token: SlotToken,
        kind: CountWidget,
        count: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                match kind {
                    CountWidget::RecentCommands => draft.set_recent_commands_property(token, RecentCommandsProperty::Count(count)),
                    CountWidget::FrequentCommands => draft.set_frequent_commands_property(token, FrequentCommandsProperty::Count(count)),
                }.map_err(|error| error.to_string())
            });
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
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

    fn reset_recent_commands_properties(
        &mut self,
        token: SlotToken,
        kind: CountWidget,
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
        if self.recent_commands_count_composing(cx) {
            self.status = Some(format!("Finish composing the {} count before resetting.", kind.label()).into());
            cx.notify();
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let count = self.recent_commands_count_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || view.recent_commands_count_composing(cx)
                    || view.recent_commands_count_receipt(cx) != count
                    || !view.review_is_current(&authority, revision, window, cx)
                    || !view.reset_count_property(token, kind, cx)
                {
                    return false;
                }
                view.recent_commands_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    fn render_recent_commands_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.recent_commands_config(token)
            .map(|result| result.map(|config| (CountWidget::RecentCommands, config.count)))
            .or_else(|| self.frequent_commands_config(token)
                .map(|result| result.map(|config| (CountWidget::FrequentCommands, config.count))));
        let config = config?;
        let kind = match &config {
            Ok((kind, _)) => *kind,
            Err(_) if self.frequent_commands_config(token).is_some() => CountWidget::FrequentCommands,
            Err(_) => CountWidget::RecentCommands,
        };
        let fields = self.current_count_fields();
        let mount = self.mount.clone();
        let revision = self.revision;
        let disabled = disabled || self.rehosting;
        let panel = div()
            .id("dashboard-recent-commands-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(format!("Widget: {}", kind.widget_name())))
                    .child(settings_available(cx))
                    .child(self.jump_reset(
                        token, kind.widget_name(), disabled,
                        Button::new("dashboard-recent-commands-reset")
                            .small()
                            .label("Reset to defaults")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.mount_is_current(&mount) && view.revision == revision {
                                    view.reset_recent_commands_properties(token, kind, window, cx);
                                }
                            })),
                        cx,
                    )),
            );
        let (kind, count) = match config {
            Ok((kind, count)) => (kind, count),
            Err(_) => return Some(panel.child(Label::new("Settings are invalid. Reset to defaults to edit this widget.")).into_any_element()),
        };
        let Some(fields) = fields.filter(|fields| fields.kind == kind) else {
            return Some(panel.into_any_element());
        };
        Some(
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(Label::new("Count").text_sm())
                        .child(self.jump_command_count(
                            token, kind, disabled, count_input(fields, kind, count, disabled, cx), cx,
                        )),
                )
                .into_any_element(),
        )
    }
}

impl Editor {
    fn reset_count_property(&mut self, token: SlotToken, kind: CountWidget, cx: &mut Context<Self>) -> bool {
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned()).and_then(|mut draft| {
            match kind {
                CountWidget::RecentCommands => draft.set_recent_commands_property(token, RecentCommandsProperty::Reset),
                CountWidget::FrequentCommands => draft.set_frequent_commands_property(token, FrequentCommandsProperty::Reset),
            }.map_err(|error| error.to_string())
        });
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => { self.status = Some(error); cx.notify(); false }
        }
    }
}

fn count_input(fields: &Fields, kind: CountWidget, value: usize, disabled: bool, cx: &Context<Editor>) -> AnyElement {
    let editor = cx.weak_entity();
    let input = fields.input.clone();
    let token = fields.token;
    let mount = fields.mount.clone();
    let current = move |view: &Editor, window: &mut Window, cx: &mut Context<Editor>| {
        view.current_count_fields().is_some_and(|active| {
            active.token == token && active.kind == kind && active.mount.matches(&mount) && active.input == input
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
                1.,
                Precision::Whole,
                1. ..=50.,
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
                    } else if view.set_count_property(token, kind, next as usize, cx) {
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
                .aria_label(format!("{} count", kind.label()))
                .small()
                .px(px(5.))
                .text_align(gpui::TextAlign::Center)
                .readonly(disabled),
            px(28.),
        ))
        .child(capture)
        .into_any_element()
}
