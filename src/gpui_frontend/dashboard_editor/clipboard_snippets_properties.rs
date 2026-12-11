//! Checked retained controls for Clipboard and Snippets dashboard slots.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::checked_editor::ClipboardSnippetsProperty as Property;
use multi_launcher::dashboard::widgets::ClipboardSnippetsConfig;

#[derive(Clone, Copy)]
enum Count {
    Clipboard = 0,
    Snippets = 1,
}

const COUNTS: [Count; 2] = [Count::Clipboard, Count::Snippets];

impl Count {
    fn lower(self) -> usize {
        match self {
            Self::Clipboard => 1,
            Self::Snippets => 0,
        }
    }
    fn value(self, config: &ClipboardSnippetsConfig) -> usize {
        match self {
            Self::Clipboard => config.clipboard_count,
            Self::Snippets => config.snippet_count,
        }
    }
    fn property(self, count: usize) -> Property {
        match self {
            Self::Clipboard => Property::ClipboardCount(count),
            Self::Snippets => Property::SnippetCount(count),
        }
    }
    fn labels(self) -> (&'static str, &'static str) {
        match self {
            Self::Clipboard => ("Clipboard items", "Clipboard item count"),
            Self::Snippets => ("Snippets", "Snippet count"),
        }
    }
}

struct ActiveDrag {
    gesture: NumberDrag,
    revision: u64,
    accepted: usize,
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 2],
    drags: [Rc<RefCell<Option<ActiveDrag>>>; 2],
    settled: Option<(u64, u64)>,
    _events: Vec<Subscription>,
}

type InputReceipt = [(Entity<InputState>, SharedString); 2];

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.editor
            .update(app, |view, cx| {
                view.render_clipboard_snippets_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn clipboard_snippets_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<ClipboardSnippetsConfig, serde_json::Error>> {
        let (slot, _) = self.slot_metadata(token)?;
        (slot.widget == "clipboard_snippets").then(|| {
            if slot.settings.is_null() {
                Ok(ClipboardSnippetsConfig::default())
            } else {
                serde_json::from_value(slot.settings)
            }
        })
    }

    fn current_clipboard_snippets_fields(&self) -> Option<&Fields> {
        self.clipboard_snippets_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn clipboard_snippets_receipt(&self, cx: &App) -> Option<InputReceipt> {
        let fields = self.current_clipboard_snippets_fields()?;
        Some(std::array::from_fn(|index| {
            let input = fields.inputs[index].clone();
            let value = input.read(cx).value();
            (input, value)
        }))
    }

    pub(super) fn clipboard_snippets_pending(&self, cx: &App) -> bool {
        self.current_clipboard_snippets_fields()
            .is_some_and(|fields| {
                self.clipboard_snippets_config(fields.token)
                    .and_then(Result::ok)
                    .is_some_and(|config| {
                        COUNTS.into_iter().any(|count| {
                            fields.inputs[count as usize].read(cx).value().as_str()
                                != count.value(&config).to_string()
                        })
                    })
            })
    }

    pub(super) fn clipboard_snippets_composing(&self, cx: &App) -> bool {
        self.current_clipboard_snippets_fields()
            .is_some_and(|fields| {
                fields
                    .inputs
                    .iter()
                    .any(|input| input.read(cx).has_active_composition())
            })
    }

    pub(super) fn focused_clipboard_snippets_field(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<usize> {
        self.current_clipboard_snippets_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn sync_clipboard_snippets_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.current_clipboard_snippets_fields().is_some() {
            return;
        }
        self.clipboard_snippets_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        let Some(Ok(config)) = self.clipboard_snippets_config(token) else {
            return;
        };
        if !self.unverified
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
            && !self.change_clipboard_snippets(token, Property::Materialize, cx)
        {
            return;
        }
        let inputs = COUNTS.map(|count| {
            cx.new(|cx| InputState::new(window, cx).default_value(count.value(&config).to_string()))
        });
        self.install_clipboard_snippets_fields(token, inputs, window, cx);
    }

    pub(super) fn install_clipboard_snippets_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let events = COUNTS
            .into_iter()
            .map(|count| {
                let issued = mount.clone();
                let index = count as usize;
                cx.subscribe_in(
                    &inputs[index],
                    window,
                    move |view, origin, event: &InputEvent, window, cx| {
                        if !view
                            .current_clipboard_snippets_fields()
                            .is_some_and(|fields| {
                                fields.token == token
                                    && fields.mount.matches(&issued)
                                    && &fields.inputs[index] == origin
                            })
                        {
                            return;
                        }
                        match event {
                            InputEvent::Change => cx.notify(),
                            InputEvent::PressEnter {
                                secondary: false,
                                shift: false,
                            }
                            | InputEvent::Blur => {
                                if view.settle_clipboard_snippets_count(count, window, cx)
                                    && matches!(event, InputEvent::PressEnter { .. })
                                    && origin.focus_handle(cx).is_focused(window)
                                {
                                    view.focus.focus(window, cx);
                                }
                            }
                            _ => {}
                        }
                    },
                )
            })
            .collect();
        self.clipboard_snippets_fields = Some(Fields {
            token,
            mount,
            inputs,
            drags: std::array::from_fn(|_| Default::default()),
            settled: None,
            _events: events,
        });
    }

    pub(super) fn settle_clipboard_snippets_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.clipboard_snippets_composing(cx) {
            self.status =
                Some("Finish composing the Clipboard and Snippets count before continuing.".into());
            cx.notify();
            return false;
        }
        COUNTS
            .into_iter()
            .all(|count| self.settle_clipboard_snippets_count(count, window, cx))
    }

    fn settle_clipboard_snippets_count(
        &mut self,
        count: Count,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_clipboard_snippets_fields() else {
            return true;
        };
        let token = fields.token;
        let input = fields.inputs[count as usize].clone();
        if input.read(cx).has_active_composition() {
            return false;
        }
        let Some(Ok(config)) = self.clipboard_snippets_config(token) else {
            return false;
        };
        let accepted = count.value(&config);
        let text = input.read(cx).value();
        if text.as_str() == accepted.to_string() {
            return true;
        }
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return false;
        }
        let accepted = if let Some(value) = placement_fields::parse_dimension(text.as_str()) {
            let value = value.clamp(count.lower() as i64, 50) as usize;
            let before = self.revision;
            if !self.change_clipboard_snippets(token, count.property(value), cx) {
                return false;
            }
            let after = self.revision;
            if before != after
                && let Some(fields) = &mut self.clipboard_snippets_fields
            {
                fields.settled = Some((before, after));
            }
            value
        } else {
            accepted
        };
        let normalized = accepted.to_string();
        if text.as_str() != normalized {
            input.update(cx, |input, cx| input.set_value(normalized, window, cx));
        }
        true
    }

    fn change_clipboard_snippets(
        &mut self,
        token: SlotToken,
        property: Property,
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
            .try_lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_clipboard_snippets_property(token, &expected, property)
                    .map_err(|e| e.to_string())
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
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn clipboard_snippets_controls_current(
        &self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        inputs: Option<&[Entity<InputState>; 2]>,
    ) -> bool {
        if self.selected != Some(token) || !self.mount_is_current(mount) {
            return false;
        }
        match (self.current_clipboard_snippets_fields(), inputs) {
            (Some(fields), Some(inputs)) if &fields.inputs == inputs => {
                self.revision == revision || fields.settled == Some((revision, self.revision))
            }
            (None, None) => self.revision == revision,
            _ => false,
        }
    }

    fn reset_clipboard_snippets(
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
            || !self.settle_clipboard_snippets_fields(window, cx)
        {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let Some((expected, _)) = self.slot_metadata(token) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.clipboard_snippets_receipt(cx);
        let weak = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (authority, expected, receipt, weak) = (
                authority.clone(),
                expected.clone(),
                receipt.clone(),
                weak.clone(),
            );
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
                            || view.clipboard_snippets_composing(cx)
                            || view.clipboard_snippets_receipt(cx) != receipt
                            || !view.review_is_current(&authority, revision, window, cx)
                            || !view
                                .slot_metadata(token)
                                .is_some_and(|(slot, _)| slot == expected)
                            || !view.change_clipboard_snippets(token, Property::Reset, cx)
                        {
                            return false;
                        }
                        view.clipboard_snippets_fields = None;
                        view.schedule_recent_notes_fields(window, cx);
                        true
                    })
                    .unwrap_or(false)
                })
        });
    }

    fn render_clipboard_snippets_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let token = self.selected?;
        let config = self.clipboard_snippets_config(token)?;
        let disabled = disabled || self.rehosting;
        let revision = self.revision;
        let mount = self.mount.clone();
        let reset_inputs = self
            .current_clipboard_snippets_fields()
            .map(|fields| fields.inputs.clone());
        let panel = div()
            .id("dashboard-clipboard-snippets-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: clipboard_snippets"))
                    .child(settings_available(cx))
                    .child(
                        Button::new("dashboard-clipboard-snippets-reset")
                            .small()
                            .label("Reset to defaults")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.clipboard_snippets_controls_current(
                                    token,
                                    &mount,
                                    revision,
                                    reset_inputs.as_ref(),
                                ) {
                                    view.reset_clipboard_snippets(token, window, cx);
                                }
                            })),
                    ),
            );
        let Ok(config) = config else {
            return Some(panel.child(Label::new("Clipboard and Snippets settings are invalid. Reset to defaults to edit this widget.")).into_any_element());
        };
        let Some(fields) = self.current_clipboard_snippets_fields() else {
            return Some(panel.into_any_element());
        };
        let inputs = fields.inputs.clone();
        let mount = fields.mount.clone();
        let weak = cx.weak_entity();
        let checked = config.show_system;
        let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
        Some(
            panel
                .children(COUNTS.map(|count| {
                    count_input(fields, count, count.value(&config), revision, disabled, cx)
                }))
                .child(
                    Checkbox::new("dashboard-clipboard-snippets-show-system")
                        .accessibility_label("Show system snapshot")
                        .checked(checked)
                        .disabled(disabled)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .child(
                                    CheckboxIndicator::new()
                                        .checked(checked)
                                        .size(px(16.0))
                                        .rounded(px(3.0))
                                        .border_1()
                                        .border_color(border)
                                        .text_xs()
                                        .child(if checked { "✓" } else { "" }),
                                )
                                .child(
                                    Label::new("Show system snapshot")
                                        .id("dashboard-clipboard-snippets-system-label")
                                        .text_sm(),
                                ),
                        )
                        .on_change(move |value, _, window, app| {
                            let _ = weak.update(app, |view, cx| {
                                if view.clipboard_snippets_controls_current(
                                    token,
                                    &mount,
                                    revision,
                                    Some(&inputs),
                                ) && !view.busy
                                    && !view.unverified
                                    && view.current(window, cx)
                                    && !window.has_active_dialog(cx)
                                    && view.settle_clipboard_snippets_fields(window, cx)
                                {
                                    view.change_clipboard_snippets(
                                        token,
                                        Property::ShowSystem(value == CheckboxState::Checked),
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

fn count_input(
    fields: &Fields,
    count: Count,
    value: usize,
    revision: u64,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let index = count as usize;
    let input = fields.inputs[index].clone();
    let token = fields.token;
    let mount = fields.mount.clone();
    let origin = input.clone();
    let current = move |view: &Editor,
                        revision: u64,
                        accepted: usize,
                        window: &mut Window,
                        cx: &mut Context<Editor>| {
        view.revision == revision
            && !view.busy
            && !view.unverified
            && view.current(window, cx)
            && !window.has_active_dialog(cx)
            && view
                .current_clipboard_snippets_fields()
                .is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&mount)
                        && fields.inputs[index] == origin
                })
            && view
                .clipboard_snippets_config(token)
                .and_then(Result::ok)
                .is_some_and(|config| count.value(&config) == accepted)
    };
    let weak = cx.weak_entity();
    let drag = fields.drags[index].clone();
    let (press, motion, release) = (
        (weak.clone(), current.clone(), drag.clone(), input.clone()),
        (weak.clone(), current.clone(), drag.clone(), input.clone()),
        (weak, current, drag, input.clone()),
    );
    let capture = number_drag_area(
        move |event, window, app| {
            let (weak, current, drag, input) = &press;
            if disabled
                || input.focus_handle(app).is_focused(window)
                || !weak
                    .update(app, |view, cx| current(view, revision, value, window, cx))
                    .unwrap_or(false)
            {
                return;
            }
            *drag.borrow_mut() = Some(ActiveDrag {
                gesture: NumberDrag::new(
                    event.position,
                    value as f64,
                    0.25,
                    Precision::Whole,
                    count.lower() as f64..=50.0,
                ),
                revision,
                accepted: value,
            });
            window.prevent_default();
            app.stop_propagation();
        },
        move |event, inside, window, app| {
            let (weak, current, drag, input) = &motion;
            let Some(mut active) = drag.borrow_mut().take() else {
                return;
            };
            if disabled || event.pressed_button != Some(MouseButton::Left) {
                return;
            }
            let next = active.gesture.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            );
            let valid = weak
                .update(app, |view, cx| {
                    if !current(view, active.revision, active.accepted, window, cx) {
                        return false;
                    }
                    if let Some(next) = next {
                        let next = next as usize;
                        if !view.change_clipboard_snippets(token, count.property(next), cx) {
                            return false;
                        }
                        active.accepted = next;
                        active.revision = view.revision;
                        input.update(cx, |input, cx| {
                            input.set_value(next.to_string(), window, cx)
                        });
                    }
                    true
                })
                .unwrap_or(false);
            if valid {
                *drag.borrow_mut() = Some(active);
            }
        },
        move |event, inside, window, app| {
            let (weak, current, drag, input) = &release;
            let Some(active) = drag.borrow_mut().take() else {
                return;
            };
            if !disabled
                && active.gesture.is_click(event.position, inside)
                && weak
                    .update(app, |view, cx| {
                        current(view, active.revision, active.accepted, window, cx)
                    })
                    .unwrap_or(false)
            {
                input.focus_handle(app).focus(window, app);
                input.update(app, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            app.stop_propagation();
        },
    );
    let (caption, name) = count.labels();
    placement_fields::numeric_element(caption, name, &input, disabled, capture)
}
