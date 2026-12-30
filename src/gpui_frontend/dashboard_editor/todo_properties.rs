use super::*;
use super::jump::{TodoBindings, TodoControl};
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use gpui_kit::component::{Icon, IconName, Size};
use std::cell::RefCell;
mod chooser;
pub(super) use chooser::TodoChooser;
use chooser::{Choices, MenuHandles};
use multi_launcher::dashboard::checked_editor::{TodoProperty, TodoFocusProperty};
use multi_launcher::dashboard::widgets::{
    TodoSort, TodoStatusFilter, TodoWidgetConfig, TodoFocusConfig, TodoFocusWidget,
    TodoFocusStatusFilter, parse_todo_focus_tags, WidgetSettingsContext, todo_query_suggestions,
};
#[path = "todo_focus_properties.rs"]
mod focus;
pub(super) use focus::FocusProperties;

pub(super) const QUERY: usize = 0;
pub(super) const COUNT: usize = 1;
pub(super) const PRIORITY: usize = 2;
pub(super) const TAGS: usize = 3;

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: Vec<Entity<InputState>>,
    menus: [MenuHandles; 3],
    drags: [Rc<RefCell<Option<NumberDrag>>>; 2],
    _subscriptions: Vec<Subscription>,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| editor.render_todo_properties(self.disabled, cx))
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Editor {
    pub(super) fn todo_focused_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.todo_fields.as_ref()?.inputs.iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn todo_has_composition(&self, cx: &App) -> bool {
        self.todo_fields.as_ref().is_some_and(|fields| fields.inputs.iter()
            .any(|input| input.read(cx).has_active_composition()))
    }

    pub(super) fn todo_config(&self, token: SlotToken) -> Option<Result<TodoWidgetConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        if slot.widget == "todo_focus" {
            drop(draft);
            return self.todo_focus_config(token).map(|result| result.map(|config| {
                let config = TodoFocusWidget::normalized_config(config);
                TodoWidgetConfig {
                    status: match config.status {
                        TodoFocusStatusFilter::All => TodoStatusFilter::All,
                        TodoFocusStatusFilter::Open => TodoStatusFilter::Open,
                        TodoFocusStatusFilter::Done => TodoStatusFilter::Done,
                    },
                    min_priority: config.min_priority, filter_tags: config.filter_tags,
                    query: config.query, ..TodoWidgetConfig::default()
                }
            }));
        }
        (slot.widget == "todo").then(|| {
            if slot.settings.is_null() {
                Ok(TodoWidgetConfig::default())
            } else {
                serde_json::from_value(slot.settings.clone())
            }
        })
    }

    fn todo_suggestions(&self, cx: &App) -> Vec<String> {
        let root = self.root.upgrade();
        let catalog = root.as_ref().map(|root| &root.read(cx).search_catalog);
        let mut commands = multi_launcher::plugins::todo::todo_commands();
        if let Some(catalog) = catalog {
            commands.extend(catalog.providers.plugins().flat_map(|provider| provider.commands()));
        }
        let mut context = WidgetSettingsContext::empty();
        context.plugin_commands = Some(&commands);
        context.actions = catalog.map(|catalog| catalog.actions.as_slice());
        todo_query_suggestions(&context)
    }

    pub(super) fn todo_drag_active(&self) -> bool {
        self.current_todo_query_field().is_some_and(|fields| {
            fields.drags.iter().any(|drag| drag.borrow().is_some())
        })
    }

    pub(super) fn current_todo_query_field(&self) -> Option<&Fields> {
        self.todo_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    fn pending_todo_query(&self, cx: &App) -> Option<(SlotToken, String)> {
        let fields = self.current_todo_query_field()?;
        let config = self.todo_config(fields.token)?.ok()?;
        let value = fields.inputs[QUERY].read(cx).value();
        let query = (!value.trim().is_empty()).then_some(value.as_str());
        (config.query.as_deref() != query).then(|| (fields.token, value.to_string()))
    }

    pub(super) fn todo_query_pending(&self, cx: &App) -> bool {
        self.pending_todo_query(cx).is_some()
    }

    pub(super) fn todo_query_is_composing(&self, cx: &App) -> bool {
        self.current_todo_query_field().is_some_and(|fields| {
            fields.inputs[QUERY].read(cx).has_active_composition()
        })
    }

    pub(super) fn todo_query_discard_receipt(&self, cx: &App) -> Option<(Entity<InputState>, SharedString)> {
        let query = self.current_todo_query_field()?.inputs[QUERY].clone();
        let text = query.read(cx).value();
        Some((query, text))
    }

    pub(super) fn settle_todo_query(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(fields) = self.current_todo_query_field() else { return true; };
        if self.todo_query_is_composing(cx) {
            self.status = Some("Finish composing the Todo query before continuing.".into());
            cx.notify();
            return false;
        }
        // A queued Change can lose admission as the host changes. Settle the
        // exact source field while its current slot and window still own it.
        let mount = fields.mount.clone();
        let token = fields.token;
        if let Some(tags) = fields.inputs.get(TAGS) {
            let value = tags.read(cx).value().to_string();
            let current = self.todo_focus_config(token).and_then(Result::ok);
            if current.is_some_and(|config| parse_todo_focus_tags(&value) != config.filter_tags)
                && !self.apply_todo_focus_property(token, &mount, TodoFocusProperty::FilterTags(value), window, cx)
            {
                return false;
            }
        }
        let Some((token, query)) = self.pending_todo_query(cx) else { return true; };
        self.apply_todo_property(token, &mount, TodoProperty::Query(query), window, cx)
    }

    pub(super) fn sync_todo_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = self.selected else {
            self.todo_fields = None;
            return;
        };
        if self.todo_fields.as_ref().is_some_and(|fields| {
            fields.token == token && self.mount_is_current(&fields.mount)
        }) {
            return;
        }
        self.todo_fields = None;
        let Some(config) = self.todo_config(token) else { return; };
        let valid = config.is_ok();
        let config = config.unwrap_or_default();
        let mut query = config.query;
        if valid && self.todo_focus_config(token).is_none() && query.is_none() && !self.unverified && self.current(window, cx)
            && !window.has_active_dialog(cx)
            && let Some(suggestion) = self.todo_suggestions(cx).into_iter().next()
            && self.set_todo_property(token, TodoProperty::Query(suggestion.clone()), cx)
        {
            query = Some(suggestion);
        }
        let values = [
            query.unwrap_or_default(),
            config.count.clamp(1, 50).to_string(),
            config.min_priority.to_string(),
        ];
        let mut inputs: Vec<_> = values.into_iter()
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
            .collect();
        if let Some(config) = self.todo_focus_config(token) {
            let tags = config.unwrap_or_default().filter_tags.join(", ");
            inputs.push(cx.new(|cx| InputState::new(window, cx).default_value(tags)));
        }
        self.install_todo_fields(token, inputs, window, cx);
    }

    pub(super) fn install_todo_fields(
        &mut self,
        token: SlotToken,
        inputs: Vec<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let subscriptions = inputs.iter().enumerate().map(|(index, input)| {
            let mount = mount.clone();
            cx.subscribe_in(input, window, move |view, source, event: &InputEvent, window, cx| {
                if !view.todo_input_current(token, &mount, index, &source, window, cx) {
                    if index == QUERY && matches!(event, InputEvent::Change)
                        && view.current_todo_query_field().is_some_and(|fields| {
                            fields.token == token && fields.mount.matches(&mount)
                                && fields.inputs.get(QUERY) == Some(&source)
                        })
                    {
                        cx.notify();
                    }
                    return;
                }
                let value = source.read(cx).value();
                match (index, event) {
                    (TAGS, InputEvent::Change) => {
                        view.apply_todo_focus_property(token, &mount, TodoFocusProperty::FilterTags(value.to_string()), window, cx);
                    }
                    (QUERY, InputEvent::Change) => {
                        view.apply_todo_property(token, &mount, TodoProperty::Query(value.to_string()), window, cx);
                    }
                    (COUNT | PRIORITY, InputEvent::Change) => {
                        if let Ok(value) = value.trim().parse::<i64>() {
                            view.set_todo_property(token, numeric_property(index, value), cx);
                        }
                    }
                    (COUNT | PRIORITY, InputEvent::PressEnter { secondary: false, shift: false } | InputEvent::Blur) => {
                        let Some(Ok(config)) = view.todo_config(token) else { return; };
                        let fallback = if index == COUNT {
                            config.count.clamp(1, 50) as i64
                        } else {
                            i64::from(config.min_priority)
                        };
                        let parsed = value.trim().parse::<i64>().ok();
                        if let Some(value) = parsed {
                            view.set_todo_property(token, numeric_property(index, value), cx);
                        }
                        let normalized = numeric_value(index, parsed.unwrap_or(fallback)).to_string();
                        if normalized.as_str() != value.as_str() {
                            source.update(cx, |input, cx| input.set_value(normalized, window, cx));
                        }
                        if matches!(event, InputEvent::PressEnter { .. })
                            && source.focus_handle(cx).is_focused(window)
                        {
                            view.focus.focus(window, cx);
                        }
                    }
                    _ => {}
                }
            })
        }).collect();
        self.todo_fields = Some(Fields {
            token, mount, inputs, drags: Default::default(), _subscriptions: subscriptions,
            menus: std::array::from_fn(|_| MenuHandles::new(cx)),
        });
    }

    fn todo_input_current(
        &self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        index: usize,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        !self.busy && !self.unverified && self.selected == Some(token)
            && self.mount_is_current(mount)
            && self.todo_fields.as_ref().is_some_and(|fields| {
                fields.token == token && fields.mount.matches(mount)
                    && fields.inputs.get(index) == Some(input)
            })
            && (index == QUERY || !input.read(cx).has_active_composition())
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    fn apply_todo_property(
        &mut self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        property: TodoProperty,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.busy || self.unverified || self.selected != Some(token)
            || !self.mount_is_current(mount) || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return false;
        }
        self.set_todo_property(token, property, cx)
    }

    fn set_todo_property(&mut self, token: SlotToken, property: TodoProperty, cx: &mut Context<Self>) -> bool {
        if self.todo_focus_config(token).is_some() {
            let property = match property {
                TodoProperty::Status(status) => TodoFocusProperty::Status(match status {
                    TodoStatusFilter::All => TodoFocusStatusFilter::All,
                    TodoStatusFilter::Open => TodoFocusStatusFilter::Open,
                    TodoStatusFilter::Done => TodoFocusStatusFilter::Done,
                }),
                TodoProperty::MinimumPriority(priority) => TodoFocusProperty::MinimumPriority(priority),
                TodoProperty::Query(query) => TodoFocusProperty::Query(query),
                TodoProperty::Reset => TodoFocusProperty::Reset,
                _ => return false,
            };
            return self.set_todo_focus_property(token, property, cx);
        }
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| draft.set_todo_property(token, property).map_err(|error| error.to_string()));
        let accepted = match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
                    self.status = None;
                }
                true
            }
            Err(error) => {
                self.status = Some(error);
                false
            }
        };
        cx.notify();
        accepted
    }

    fn reset_todo_properties(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(token) || self.busy || self.unverified
            || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(authority) = self.host_authority(cx) else { return; };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| weak.update(app, |view, cx| {
                if view.selected != Some(token) || view.unverified
                    || !view.review_is_current(&authority, revision, window, cx)
                    || !view.set_todo_property(token, TodoProperty::Reset, cx)
                {
                    return false;
                }
                view.todo_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            }).unwrap_or(false));
    }

    #[inline(never)]
    fn render_todo_properties(&self, disabled: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let result = self.todo_config(token)?;
        let mount = self.mount.clone();
        let revision = self.revision;
        let disabled = disabled || self.rehosting;
        let panel = div().id("dashboard-todo-properties").flex().flex_col().gap_1()
            .child(Label::new("Settings").id("todo-settings-heading"))
            .child(div().flex().items_center().gap_2()
                .child(Label::new("Widget: todo").id("todo-widget-label"))
                    .child(settings_available(cx))
                .child(self.jump_reset(token, "todo", disabled,
                    Button::new("dashboard-todo-properties-reset").small().label("Reset to defaults")
                    .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                        if view.mount_is_current(&mount) && view.revision == revision {
                            view.reset_todo_properties(token, window, cx);
                        }
                    })), cx)));
        let Ok(config) = result else {
            return Some(panel.child(Label::new("Todo settings are invalid. Reset to defaults to edit this widget.")
                .id("todo-invalid-settings")).into_any_element());
        };
        let Some(fields) = self.todo_fields.as_ref().filter(|fields| {
            fields.token == token && self.mount_is_current(&fields.mount)
        }) else { return Some(panel.into_any_element()); };
        let colors = appearance::current(cx).palette;
        let mount = fields.mount.clone();
        let weak = cx.weak_entity();
        let show_progress = config.show_progress;
        let suggestions = self.todo_suggestions(cx);
        let kind = |name| Label::new(name).id(name).text_sm();
        let jump = self.todo_bindings(token, disabled);
        Some(panel
            .child(Label::new("List").id("todo-list-heading"))
            .child(div().flex().items_center().gap(px(6.)).child(kind("Show"))
                .child(jump.todo_control(TodoControl::Count,
                    todo_number(fields, COUNT, "Todo item limit", config.count as f64, disabled, cx), cx))
                .child(kind("todos")))
            .child(jump.todo_control(TodoControl::Progress,
                Checkbox::new("todo-properties-progress").checked(show_progress)
                .when_some(jump.todo_focus(TodoControl::Progress), |checkbox, focus| {
                    checkbox.track_focus(focus).tab_stop(true).min_h(px(26.))
                })
                .disabled(disabled)
                .accessibility_label("Show progress bar")
                .child(
                    div().flex().items_center().gap(px(4.))
                        .child(CheckboxIndicator::new().checked(show_progress)
                            .size(px(16.)).rounded(px(3.))
                            .border_1().border_color(appearance::to_hsla(colors.control_border))
                            .when(show_progress, |indicator| indicator
                                .bg(appearance::to_hsla(colors.accent))
                                .text_color(appearance::to_hsla(colors.primary_text)))
                            .text_xs()
                            .child(if show_progress { "✓" } else { "" }))
                        .child(kind("Show progress bar")),
                )
                .on_change(move |state, _, window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if view.revision == revision {
                            view.apply_todo_property(token, &mount, TodoProperty::ShowProgress(state == CheckboxState::Checked), window, cx);
                        }
                    });
                }), cx))
            .child(self.todo_property_menu(&jump, fields, Choices::Status, &config, disabled, cx))
            .child(div().flex().items_center().gap(px(6.)).child(kind("Min priority"))
                .child(jump.todo_control(TodoControl::Priority,
                    todo_number(fields, PRIORITY, "Minimum priority", f64::from(config.min_priority), disabled, cx), cx)))
            .child(self.todo_property_menu(&jump, fields, Choices::Sort, &config, disabled, cx))
            .child(div().w_full().h(px(1.)).flex_shrink_0()
                .bg(appearance::to_hsla(colors.control_border)))
            .child(Label::new("Open action").id("todo-open-action-heading"))
            .child(div().flex().items_center().gap(px(6.)).child(kind("Query override"))
                .child(jump.todo_control(TodoControl::Query,
                    div().w(px(280.)).min_w_0().child(Input::new(&fields.inputs[QUERY])
                        .with_size(Size::Small).aria_label("Todo query override").readonly(disabled)), cx)))
            .when(!suggestions.is_empty(), |panel| panel.child(self.todo_property_menu(
                &jump, fields, Choices::Suggestions(suggestions.into()), &config, disabled, cx)))
            .into_any_element())
    }
}

fn numeric_value(index: usize, value: i64) -> i64 {
    if index == COUNT { value.clamp(1, 50) } else { value.clamp(0, 255) }
}

fn numeric_property(index: usize, value: i64) -> TodoProperty {
    let value = numeric_value(index, value);
    if index == COUNT { TodoProperty::Count(value as usize) }
    else { TodoProperty::MinimumPriority(value as u8) }
}

fn todo_number(
    fields: &Fields,
    index: usize,
    label: &'static str,
    value: f64,
    disabled: bool,
    cx: &Context<Editor>,
) -> AnyElement {
    let weak = cx.weak_entity();
    let token = fields.token;
    let mount = fields.mount.clone();
    let press_mount = mount.clone();
    let release_mount = mount.clone();
    let press_editor = weak.clone();
    let release_editor = weak.clone();
    let input = fields.inputs[index].clone();
    let press_input = input.clone();
    let move_input = input.clone();
    let release_input = input.clone();
    let press_drag = fields.drags[index - 1].clone();
    let move_drag = press_drag.clone();
    let release_drag = press_drag.clone();
    let limits = if index == COUNT { 1. ..=50. } else { 0. ..=255. };
    let capture = number_drag_area(
        move |event, window, cx| {
            if disabled || !window.is_window_active() || press_input.focus_handle(cx).is_focused(window) {
                return;
            }
            if !press_editor.update(cx, |view, cx| {
                view.todo_input_current(token, &press_mount, index, &press_input, window, cx)
            }).unwrap_or(false) {
                return;
            }
            *press_drag.borrow_mut() = Some(NumberDrag::new(
                event.position, value, 1., Precision::Whole, limits.clone(),
            ));
            window.prevent_default();
            cx.stop_propagation();
        },
        move |event, inside, window, cx| {
            if disabled || !window.is_window_active() || event.pressed_button != Some(MouseButton::Left) {
                move_drag.borrow_mut().take();
                return;
            }
            let next = move_drag.borrow_mut().as_mut().and_then(|drag| {
                drag.update(event.position, inside, event.modifiers.shift, window.scale_factor())
            });
            if let Some(next) = next {
                let _ = weak.update(cx, |view, cx| {
                    if !view.todo_input_current(token, &mount, index, &move_input, window, cx) {
                        move_drag.borrow_mut().take();
                        return;
                    }
                    if view.set_todo_property(token, numeric_property(index, next as i64), cx) {
                        move_input.update(cx, |input, cx| input.set_value(format!("{next:.0}"), window, cx));
                    }
                });
            }
        },
        move |event, inside, window, cx| {
            let Some(drag) = release_drag.borrow_mut().take() else { return; };
            if disabled || !release_editor.update(cx, |view, cx| {
                view.todo_input_current(token, &release_mount, index, &release_input, window, cx)
            }).unwrap_or(false) {
                return;
            }
            if drag.is_click(event.position, inside) {
                release_input.focus_handle(cx).focus(window, cx);
                release_input.update(cx, |input, cx| input.select_all(window, cx));
            }
            window.prevent_default();
            cx.stop_propagation();
        },
    );
    div().relative().w(px(40.)).child(Styled::h(
        Input::new(&input).aria_label(label).small().px(px(5.))
            .text_align(gpui::TextAlign::Center).readonly(disabled),
        px(28.),
    )).child(capture).into_any_element()
}
