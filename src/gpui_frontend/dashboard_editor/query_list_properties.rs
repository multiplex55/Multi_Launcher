//! Query List edits stay in the selected Dashboard draft. Query text is literal.
use super::jump::{QueryListBindings, QueryListControl as Role};
use super::tempfiles_properties::{ActiveDrag, Number, refresh_number_capture};
use super::*;
use gpui_kit::component::select::SelectItem;
use multi_launcher::dashboard::checked_editor::QueryListProperty as Property;
use multi_launcher::dashboard::widgets::{QueryListConfig as Config, RefreshMode};

const NUMBERS: [Number; 3] = [Number::Limit, Number::Interval, Number::Throttle];
pub(super) const QUERY: usize = 3;

fn value(number: Number, config: &Config) -> f64 {
    match number {
        Number::Limit => config.count as f64,
        Number::Interval => config.refresh_seconds().into(),
        Number::Throttle => config.refresh_throttle_secs.into(),
    }
}

fn assign(config: &mut Config, number: Number, value: f64) {
    match number {
        Number::Limit => config.count = (value as usize).clamp(1, 25),
        Number::Interval => config.set_refresh_seconds(value as f32),
        Number::Throttle => config.refresh_throttle_secs = value as f32,
    }
}

fn texts(config: &Config) -> [String; 4] {
    let [limit, interval, throttle] = NUMBERS.map(|n| n.text(value(n, config)));
    [limit, interval, throttle, config.query.clone()]
}

#[derive(Clone, Copy)]
struct Mode(RefreshMode);

impl SelectItem for Mode {
    type Value = RefreshMode;
    fn value(&self) -> &Self::Value {
        &self.0
    }
    fn title(&self) -> SharedString {
        self.0.to_string().into()
    }
}

#[derive(Clone, Copy)]
enum Choice {
    Mode(RefreshMode),
    ShowDescriptions(bool),
}

fn edited(mut config: Config, values: [String; 4], choice: Option<Choice>) -> Config {
    for number in NUMBERS {
        let current = value(number, &config);
        if number.visible(config.refresh_mode) && values[number as usize] != number.text(current) {
            assign(
                &mut config,
                number,
                number.parse(&values[number as usize], current),
            );
        }
    }
    config.query = values[QUERY].clone();
    match choice {
        Some(Choice::Mode(mode)) => config.refresh_mode = mode,
        Some(Choice::ShowDescriptions(show)) => config.show_desc = show,
        None => {}
    }
    config
}

#[derive(Clone)]
struct Receipt {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    inputs: [EntityId; 4],
    revision: u64,
}

fn same_fields<T: PartialEq>(
    issued: &[T; 4],
    current: &[T; 4],
    revision: u64,
    live: u64,
    settled: Option<(u64, u64)>,
) -> bool {
    issued == current && (live == revision || settled == Some((revision, live)))
}

impl Receipt {
    fn current(&self, view: &Editor) -> bool {
        view.current_query_list_fields().is_some_and(|fields| {
            fields.token == self.token
                && fields.mount.matches(&self.mount)
                && same_fields(
                    &self.inputs,
                    &fields.inputs.each_ref().map(|input| input.entity_id()),
                    self.revision,
                    view.revision,
                    fields.settled,
                )
        })
    }
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 4],
    pub(super) valid: bool,
    mode: Entity<SelectState<Vec<Mode>>>,
    pub(super) mode_focus: FocusHandle,
    pub(super) descriptions_focus: FocusHandle,
    drags: [Rc<RefCell<Option<ActiveDrag>>>; 3],
    settled: Option<(u64, u64)>,
    _events: Vec<Subscription>,
}

impl Fields {
    pub(super) fn select_id(&self) -> EntityId {
        self.mode.entity_id()
    }
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                // A widget change can first mount the panel while its chooser owns input.
                // Retry initialization only after the editor has regained authority.
                if editor.current_query_list_fields().is_none()
                    && !self.disabled
                    && editor.query_list_edit_allowed(window, cx)
                {
                    editor.schedule_recent_notes_fields(window, cx);
                }
                editor.render_query_list_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn query_list_config(&self, token: SlotToken) -> Option<Config> {
        let (slot, _) = self.slot_metadata(token)?;
        if slot.widget != "query_list" || !slot.settings.is_object() {
            return None;
        }
        serde_json::from_value(slot.settings).ok()
    }

    pub(super) fn current_query_list_fields(&self) -> Option<&Fields> {
        self.query_list_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn query_list_receipt(
        &self,
        cx: &App,
    ) -> Option<[(Entity<InputState>, SharedString); 4]> {
        Some(
            self.current_query_list_fields()?
                .inputs
                .each_ref()
                .map(|input| (input.clone(), input.read(cx).value())),
        )
    }

    pub(super) fn query_list_pending(&self, cx: &App) -> bool {
        self.current_query_list_fields()
            .filter(|fields| fields.valid)
            .is_some_and(|fields| {
                self.query_list_config(fields.token).is_some_and(|config| {
                    fields.inputs[QUERY].read(cx).value().as_str() != config.query
                        || NUMBERS.into_iter().any(|number| {
                            number.visible(config.refresh_mode)
                                && fields.inputs[number as usize].read(cx).value().as_str()
                                    != number.text(value(number, &config))
                        })
                })
            })
    }

    pub(super) fn query_list_mode_open(&self, cx: &App) -> bool {
        // Kit's Focusable switches from the trigger to the list for exactly
        // the lifetime of the popup. Never bind parent hints to that list.
        self.current_query_list_fields()
            .is_some_and(|fields| fields.mode.focus_handle(cx) != fields.mode_focus)
    }

    pub(super) fn query_list_drag_active(&self) -> bool {
        self.current_query_list_fields()
            .is_some_and(|fields| fields.drags.iter().any(|drag| drag.borrow().is_some()))
    }

    pub(super) fn query_list_composing(&self, cx: &App) -> bool {
        self.current_query_list_fields().is_some_and(|fields| {
            fields
                .inputs
                .iter()
                .any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn focused_query_list_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_query_list_fields()?
            .inputs
            .iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    fn query_list_edit_allowed(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.busy
            && !self.unverified
            && !self.rehosting
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn sync_query_list_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_query_list_fields().is_some() {
            return;
        }
        self.query_list_fields = None;
        let Some(token) = self.selected else {
            return;
        };
        if !self
            .slot_metadata(token)
            .is_some_and(|(slot, _)| slot.widget == "query_list")
            || !self.query_list_edit_allowed(window, cx)
        {
            return;
        }
        let config = self.set_query_list_property(token, Property::Materialize, cx);
        let valid = config.is_some();
        let config = config.unwrap_or_default();
        let inputs =
            texts(&config).map(|text| cx.new(|cx| InputState::new(window, cx).default_value(text)));
        self.install_query_list_fields(token, inputs, valid, window, cx);
    }

    pub(super) fn install_query_list_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 4],
        valid: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let mut events: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                let mount = mount.clone();
                cx.subscribe_in(
                    input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        if !view.current_query_list_fields().is_some_and(|fields| {
                            fields.valid
                                && fields.token == token
                                && fields.mount.matches(&mount)
                                && &fields.inputs[index] == input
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
                                if view.settle_query_list_fields(window, cx)
                                    && matches!(event, InputEvent::PressEnter { .. })
                                    && input.focus_handle(cx).is_focused(window)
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
        let choices = [
            RefreshMode::Auto,
            RefreshMode::Manual,
            RefreshMode::Throttled,
        ]
        .map(Mode)
        .to_vec();
        let active = self
            .query_list_config(token)
            .unwrap_or_default()
            .refresh_mode;
        let index = choices
            .iter()
            .position(|mode| mode.0 == active)
            .map(IndexPath::new);
        let mode = cx.new(|cx| SelectState::new(choices, index, window, cx));
        let owner = mount.clone();
        events.push(cx.subscribe_in(
            &mode,
            window,
            move |view, source, event: &SelectEvent<Vec<Mode>>, window, cx| {
                let SelectEvent::Confirm(Some(chosen)) = event else {
                    return;
                };
                if !view.current_query_list_fields().is_some_and(|fields| {
                    fields.valid
                        && fields.token == token
                        && fields.mount.matches(&owner)
                        && fields.mode == *source
                }) {
                    return;
                }
                view.apply_query_list_fields(Some(Choice::Mode(*chosen)), window, cx);
                // A legacy Manual flag can keep the accepted mode at Manual after
                // selecting Auto. Always show the accepted draft value on dismissal.
                if let Some(config) = view.query_list_config(token)
                    && source.read(cx).selected_value() != Some(&config.refresh_mode)
                {
                    source.update(cx, |state, cx| {
                        state.set_selected_value(&config.refresh_mode, window, cx)
                    });
                }
            },
        ));
        self.query_list_fields = Some(Fields {
            token,
            mount,
            inputs,
            mode_focus: mode.focus_handle(cx),
            descriptions_focus: cx.focus_handle(),
            mode,
            valid,
            drags: Default::default(),
            settled: None,
            _events: events,
        });
    }

    pub(super) fn settle_query_list_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.apply_query_list_fields(None, window, cx)
    }

    fn apply_query_list_fields(
        &mut self,
        selected: Option<Choice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self
            .current_query_list_fields()
            .filter(|fields| fields.valid)
        else {
            return true;
        };
        if self.query_list_composing(cx) {
            self.status = Some("Finish composing the Query List field before continuing.".into());
            cx.notify();
            return false;
        }
        let token = fields.token;
        let Some(config) = self.query_list_config(token) else {
            return false;
        };
        if selected.is_none() && !self.query_list_pending(cx) {
            return true;
        }
        if !self.query_list_edit_allowed(window, cx) {
            return false;
        }
        let inputs = fields.inputs.clone();
        let revision = self.revision;
        let values = inputs
            .each_ref()
            .map(|input| input.read(cx).value().to_string());
        let property = Property::Edit(edited(config, values, selected));
        let Some(updated) = self.set_query_list_property(token, property, cx) else {
            return false;
        };
        if selected.is_none()
            && self.revision != revision
            && let Some(fields) = &mut self.query_list_fields
            && fields.inputs == inputs
        {
            fields.settled = Some((revision, self.revision));
        }
        for (value, input) in texts(&updated).into_iter().zip(&inputs) {
            if input.read(cx).value().as_str() != value {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        true
    }

    fn set_query_list_property(
        &mut self,
        token: SlotToken,
        property: Property,
        cx: &mut Context<Self>,
    ) -> Option<Config> {
        if self.selected != Some(token) {
            return None;
        }
        let (expected, _) = self.slot_metadata(token)?;
        let result = self
            .draft
            .as_ref()?
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_query_list_property(token, &expected, property)
                    .map_err(|error| error.to_string())
            });
        let config = match result {
            Ok(edit) => {
                if edit.changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = edit.parse_error;
                }
                Some(edit.config)
            }
            Err(error) => {
                self.status = Some(error);
                None
            }
        };
        cx.notify();
        config
    }

    fn review_query_list_reset(
        &mut self,
        token: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.query_list_edit_allowed(window, cx) || !self.settle_query_list_fields(window, cx) {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let receipt = self.query_list_receipt(cx);
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || view.query_list_composing(cx)
                    || view.query_list_receipt(cx) != receipt
                    || view
                        .set_query_list_property(token, Property::Reset, cx)
                        .is_none()
                {
                    return false;
                }
                view.query_list_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    fn render_query_list_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.current_query_list_fields()?;
        let token = fields.token;
        let receipt = Receipt {
            token,
            mount: fields.mount.clone(),
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            revision: self.revision,
        };
        let reset_receipt = receipt.clone();
        let disabled = disabled || self.busy || self.unverified || self.rehosting;
        let reset = Button::new("query-list-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if reset_receipt.current(view) {
                    view.review_query_list_reset(token, window, cx);
                }
            }));
        let panel = div()
            .id("query-list-settings")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: query_list"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(token, "query_list", disabled, reset, cx)),
            );
        if !fields.valid {
            return Some(
                panel
                    .child(Label::new(
                        "Query List settings are invalid. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            );
        }
        let config = self.query_list_config(token)?;
        let jump = self.query_list_bindings(token, disabled);
        let numeric = |number| {
            numeric_row(
                &jump,
                fields,
                number,
                value(number, &config),
                self.revision,
                disabled,
                cx,
            )
        };
        let weak = cx.weak_entity();
        let visible = config.show_desc;
        let colors = appearance::current(cx).palette;
        Some(
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Query").id("query-list-label").text_sm())
                        .child(
                            div().flex_1().min_w_0().max_w(px(280.)).child(
                                jump.query_list_control(
                                    Role::Query,
                                    Input::new(&fields.inputs[QUERY])
                                        .small()
                                        .aria_label("Search query")
                                        .readonly(disabled),
                                    cx,
                                ),
                            ),
                        ),
                )
                .child(numeric(Number::Limit))
                .child(numeric(Number::Interval))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            Label::new("Refresh mode")
                                .id("query-list-mode-label")
                                .text_sm(),
                        )
                        .child(
                            jump.query_list_control(
                                Role::Mode,
                                Select::new(&fields.mode)
                                    .id("query-list-mode")
                                    .accessibility_label("Refresh mode")
                                    .w(px(120.))
                                    .disabled(disabled),
                                cx,
                            ),
                        ),
                )
                .when(config.refresh_mode == RefreshMode::Throttled, |panel| {
                    panel.child(numeric(Number::Throttle))
                })
                .child(
                    jump.query_list_control(
                        Role::Descriptions,
                        Checkbox::new("query-list-descriptions")
                            .track_focus(&fields.descriptions_focus)
                            .tab_stop(!disabled)
                            .checked(visible)
                            .disabled(disabled)
                            .accessibility_label("Show descriptions")
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(
                                        CheckboxIndicator::new()
                                            .checked(visible)
                                            .size(px(16.))
                                            .rounded(px(3.))
                                            .border_1()
                                            .border_color(appearance::to_hsla(
                                                colors.control_border,
                                            ))
                                            .when(visible, |indicator| {
                                                indicator
                                                    .bg(appearance::to_hsla(colors.accent))
                                                    .text_color(appearance::to_hsla(
                                                        colors.primary_text,
                                                    ))
                                            })
                                            .text_xs()
                                            .child(if visible { "✓" } else { "" }),
                                    )
                                    .child(
                                        Label::new("Show descriptions")
                                            .id("query-list-descriptions-caption")
                                            .text_sm(),
                                    ),
                            )
                            .on_change(move |state, _, window, app| {
                                let _ = weak.update(app, |view, cx| {
                                    if receipt.current(view) {
                                        view.apply_query_list_fields(
                                            Some(Choice::ShowDescriptions(
                                                state == CheckboxState::Checked,
                                            )),
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            }),
                        cx,
                    ),
                )
                .into_any_element(),
        )
    }
}

fn numeric_row(
    jump: &QueryListBindings<'_>,
    fields: &Fields,
    number: Number,
    initial: f64,
    revision: u64,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let index = number as usize;
    let token = fields.token;
    let mount = fields.mount.clone();
    let input = fields.inputs[index].clone();
    let origin = input.clone();
    let capture = refresh_number_capture(
        number,
        input.clone(),
        fields.drags[index].clone(),
        initial,
        revision,
        25.,
        disabled,
        move |view, revision, accepted, window, cx| {
            view.revision == revision
                && view.query_list_edit_allowed(window, cx)
                && !view.query_list_composing(cx)
                && view.current_query_list_fields().is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&mount)
                        && fields.inputs[index] == origin
                })
                && view.query_list_config(token).is_some_and(|cfg| {
                    number.visible(cfg.refresh_mode) && value(number, &cfg) == accepted
                })
        },
        move |view, next, cx| {
            let mut cfg = view.query_list_config(token)?;
            assign(&mut cfg, number, next);
            view.set_query_list_property(token, Property::Edit(cfg), cx)
                .map(|cfg| value(number, &cfg))
        },
        cx,
    );
    let (label, name, suffix) = match number {
        Number::Limit => ("Show up to", "Search result count", "results"),
        Number::Interval => ("Refresh every", "Refresh interval", "seconds"),
        Number::Throttle => ("Minimum interval", "Refresh throttle", "seconds"),
    };
    let field = placement_fields::numeric_input(name, &input, disabled, capture)
        .when(number != Number::Limit, |field| field.w(px(62.)))
        .id(("query-list-number", index));
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            Label::new(label)
                .id(("query-list-caption", index))
                .text_sm(),
        )
        .child(jump.query_list_control(
            match number {
                Number::Limit => Role::Count,
                Number::Interval => Role::Interval,
                Number::Throttle => Role::Throttle,
            },
            field,
            cx,
        ))
        .child(Label::new(suffix).id(("query-list-unit", index)).text_sm())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Choice, Config, RefreshMode, edited, same_fields, texts};

    #[test]
    fn query_list_settles_literal_pending_text_and_only_visible_numbers() {
        let first = edited(
            Config::default(),
            ["29", "12.5679", "29", "  f list *  "].map(String::from),
            Some(Choice::Mode(RefreshMode::Throttled)),
        );
        assert_eq!(
            (first.count, first.refresh_ms, first.refresh_throttle_secs),
            (25, 12567, 5.)
        );
        assert_eq!(first.query, "  f list *  ");
        let mut copy = texts(&first);
        copy[2] = "7.5".into();
        copy[3] = "   ".into();
        let hidden = edited(first, copy, Some(Choice::Mode(RefreshMode::Manual)));
        assert_eq!(hidden.query, "   ");
        assert_eq!(hidden.refresh_throttle_secs, 7.5);
        let changed = edited(
            hidden,
            ["0", "400", "3", ""].map(String::from),
            Some(Choice::ShowDescriptions(false)),
        );
        assert_eq!(
            (
                changed.count,
                changed.refresh_ms,
                changed.refresh_throttle_secs
            ),
            (1, 300000, 7.5)
        );
        assert!(!changed.show_desc);
        assert_eq!(changed.query, "");
        let edited = edited(
            changed,
            ["bad", "NaN", "44", "pending"].map(String::from),
            None,
        );
        assert_eq!(
            texts(&edited),
            ["1", "300.0", "7.5", "pending"].map(String::from)
        );
    }

    #[test]
    fn query_list_transfer_rejects_replaced_inputs_and_unrelated_settlement() {
        let before = [1, 2, 3, 4];
        assert!(same_fields(&before, &before, 8, 8, None));
        assert!(same_fields(&before, &before, 8, 9, Some((8, 9))));
        assert!(!same_fields(&before, &before, 8, 10, Some((8, 9))));
        for index in 0..4 {
            let mut rehosted = before;
            rehosted[index] = 10;
            assert!(!same_fields(&before, &rehosted, 8, 9, Some((8, 9))));
        }
    }
}
