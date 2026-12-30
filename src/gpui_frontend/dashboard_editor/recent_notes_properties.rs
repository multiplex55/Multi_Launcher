use super::*;
use super::jump::NotesControl;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use std::cell::RefCell;
use gpui_kit::component::{Sizable as _, Size};
use multi_launcher::dashboard::checked_editor::RecentNotesProperty;
use multi_launcher::dashboard::widgets::RecentNotesConfig;

pub(super) const TAG: usize = 0;
pub(super) const COUNT: usize = 1;

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) inputs: [Entity<InputState>; 2],
    pub(super) mode_focus: FocusHandle,
    pub(super) mode_popup: FocusHandle,
    pub(super) mode_above: Rc<std::cell::Cell<bool>>,
    drag: Rc<RefCell<Option<NumberDrag>>>,
    count_settlement: Option<(u64, u64)>,
    _count_event: Subscription,
    _tag_event: Subscription,
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.editor
            .update(app, |editor, cx| {
                editor.recent_notes_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

pub(super) struct Transfer {
    ticket: u64,
    source: utility_mount::MountReceipt,
    revision: u64,
    token: Option<SlotToken>,
    inputs: Vec<Entity<InputState>>,
    refresh: Option<(SlotToken, [Entity<InputState>; 2])>,
    focused: Option<usize>,
    kind: PropertyKind,
    source_scroll: ScrollHandle,
    source_offset: Point<Pixels>,
    prepared: Option<(
        utility_mount::MountReceipt,
        Vec<(Entity<InputState>, InputTransferReceipt)>,
    )>,
    quick_tools_rows: Option<Vec<u64>>,
    quick_tools_next_row_id: Option<u64>,
    quick_tools_materialize_pending: bool,
}

#[derive(Clone, Copy)]
enum PropertyKind {
    Grid,
    SlotLabel,
    SlotPlacement,
    Refresh,
    RecentNotes,
    Weather,
    Scratchpad,
    Tempfiles,
    PinnedResults,
    QueryList,
    Calendar,
    Todo,
    CommandHistory,
    RecentCommands,
    FrequentCommands,
    ClipboardRecent,
    NotesTags,
    Reference(multi_launcher::dashboard::checked_editor::reference_properties::ReferenceWidget),
    Timers,
    ClipboardSnippets,
    QuickTools,
}

fn new_property_input(value: String, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).default_value(value))
}

fn transfer_error(error: TextareaTransferError) -> String {
    format!("Could not move the Dashboard property input. {error:?}")
}

impl Editor {
    pub(super) fn recent_notes_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<RecentNotesConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        if slot.widget != "recent_notes" {
            return None;
        }
        Some(if slot.settings.is_null() {
            Ok(RecentNotesConfig::default())
        } else {
            serde_json::from_value(slot.settings.clone())
        })
    }

    pub(in crate::gpui_frontend) fn schedule_recent_notes_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.selected else {
            self.calendar_fields = None;
            self.recent_notes_fields = None;
            self.weather_fields = None;
            self.scratchpad_fields = None;
            self.tempfiles_fields = None;
            self.refresh_fields = None;
            self.pinned_results_fields = None;
            self.query_list_fields = None;
            self.todo_fields = None;
            self.recent_commands_fields = None;
            return;
        };
        if self
            .recent_notes_fields
            .as_ref()
            .is_some_and(|fields| fields.token == token && self.mount_is_current(&fields.mount))
            || self.current_weather_fields().is_some()
            || self.current_scratchpad_fields().is_some()
            || self.current_tempfiles_fields().is_some()
            || self.current_refresh_fields().is_some()
            || self.current_pinned_results_fields().is_some()
            || self.current_query_list_fields().is_some()
            || self.current_calendar_fields().is_some()
            || self.todo_fields.as_ref()
                .is_some_and(|fields| fields.token == token && self.mount_is_current(&fields.mount))
            || self.recent_commands_fields.as_ref()
                .is_some_and(|fields| fields.token == token && self.mount_is_current(&fields.mount))
        {
            return;
        }
        let mount = self.mount.clone();
        let revision = self.revision;
        let weak = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if view.mount_is_current(&mount)
                    && view.selected == Some(token)
                    && view.revision == revision
                {
                    view.sync_recent_notes_fields(window, cx);
                    cx.notify();
                }
            });
        });
    }

    fn sync_recent_notes_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || self.busy {
            return;
        }
        self.sync_refresh_fields(window, cx);
        if let Some(fields) = self.recent_notes_fields.as_ref()
            && self.selected == Some(fields.token)
            && self.mount_is_current(&fields.mount)
        {
            return;
        }
        self.recent_notes_fields = None;
        self.sync_calendar_fields(window, cx);
        self.sync_weather_fields(window, cx);
        self.sync_scratchpad_fields(window, cx);
        self.sync_tempfiles_fields(window, cx);
        self.sync_pinned_results_fields(window, cx);
        self.sync_query_list_fields(window, cx);
        self.sync_todo_fields(window, cx);
        self.sync_timers_fields(window, cx);
        self.sync_clipboard_snippets_fields(window, cx);
        self.sync_recent_commands_fields(window, cx);
        if let Some(token) = self.selected
            && let Some(config) = self.recent_notes_config(token)
        {
            let config = config.unwrap_or_default();
            let tag = new_property_input(config.filter_tag.unwrap_or_default(), window, cx);
            let count = new_property_input(config.count.to_string(), window, cx);
            self.install_recent_notes_fields(token, [tag, count], window, cx);
        }
    }

    fn install_recent_notes_fields(
        &mut self,
        token: SlotToken,
        inputs: [Entity<InputState>; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let tag_mount = mount.clone();
        let tag_event = cx.subscribe_in(
            &inputs[TAG],
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change)
                    && view
                        .recent_notes_fields
                        .as_ref()
                        .is_some_and(|fields| fields.inputs[TAG] == *input)
                    && !input.read(cx).has_active_composition()
                {
                    let tag = input.read(cx).value().to_string();
                    view.apply_recent_notes_property(
                        token,
                        &tag_mount,
                        RecentNotesProperty::FilterTag(tag),
                        window,
                        cx,
                    );
                }
            },
        );
        let source_mount = mount.clone();
        let count_event = cx.subscribe_in(
            &inputs[COUNT],
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !view.current_recent_notes_fields().is_some_and(|fields| {
                    fields.token == token
                        && fields.mount.matches(&source_mount)
                        && &fields.inputs[COUNT] == input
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
                        if view.settle_recent_notes_fields(window, cx)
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
        self.recent_notes_fields = Some(Fields {
            token,
            mount,
            inputs,
            mode_focus: cx.focus_handle(),
            mode_popup: cx.focus_handle(),
            mode_above: Default::default(),
            drag: Default::default(),
            count_settlement: None,
            _count_event: count_event,
            _tag_event: tag_event,
        });
    }

    fn apply_recent_notes_property(
        &mut self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        property: RecentNotesProperty,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy
            || self.unverified
            || self.rehosting
            || !self.mount_is_current(mount)
            || self.selected != Some(token)
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        self.set_recent_notes_property(token, property, cx);
    }

    pub(super) fn set_recent_notes_property(
        &mut self,
        token: SlotToken,
        property: RecentNotesProperty,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_recent_notes_property(token, property)
                    .map_err(|error| error.to_string())
            });
        let accepted = match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous_revision = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous_revision);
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

    fn review_recent_notes_reset(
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
        if !self.settle_recent_notes_fields(window, cx) {
            return;
        }
        let receipt = self.recent_notes_receipt(cx);
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
                    || view.recent_notes_composing(cx)
                    || view.recent_notes_receipt(cx) != receipt
                    || !view.review_is_current(&authority, revision, window, cx)
                {
                    return false;
                }
                if !view.set_recent_notes_property(token, RecentNotesProperty::Reset, cx) {
                    return false;
                }
                view.recent_notes_fields = None;
                view.schedule_recent_notes_fields(window, cx);
                true
            })
            .unwrap_or(false)
        });
    }

    #[inline(never)]
    pub(super) fn recent_notes_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields = self.recent_notes_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })?;
        let token = fields.token;
        let mount = fields.mount.clone();
        let result = self.recent_notes_config(token)?;
        let revision = self.revision;
        let disabled = disabled || self.rehosting || !self.mount_is_current(&mount);
        let reset_inputs = fields.inputs.clone();
        let reset = Button::new("dashboard-recent-notes-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.notes_control_current(&mount, revision, &reset_inputs) {
                    view.review_recent_notes_reset(token, window, cx);
                }
            }));
        let panel = div()
            .id("dashboard-recent-notes-settings")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: recent_notes"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(token, "recent_notes", disabled, reset, cx)),
            );
        let config = match result {
            Ok(config) => config,
            Err(_) => return Some(
                panel
                    .child(Label::new(
                        "Recent Notes settings are invalid. Reset to defaults to edit this widget.",
                    ))
                    .into_any_element(),
            ),
        };
        let mount = fields.mount.clone();
        let toggle_inputs = fields.inputs.clone();
        let jump = self.notes_bindings(token, disabled);
        let snippet_editor = cx.weak_entity();
        let colors = appearance::current(cx).palette;
        let count = config.count.clamp(1, 50);
        let show = config.show_snippet;
        Some(
            panel
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(Label::new("Show"))
                        .child(jump.notes_control(NotesControl::Count,
                            count_input(fields, count, disabled, cx), cx))
                        .child(Label::new("notes")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Filter by tag"))
                        .child(
                            div().flex_1().min_w(px(0.0)).max_w(px(280.)).child(jump.notes_control(
                                NotesControl::Tag,
                                Input::new(&fields.inputs[TAG])
                                    .with_size(Size::Small)
                                    .aria_label("Filter by tag")
                                    .readonly(disabled), cx,
                            )),
                        ),
                )
                .child(jump.notes_control(NotesControl::Snippet,
                    Checkbox::new("dashboard-recent-notes-snippet")
                        .when_some(jump.notes_focus(NotesControl::Snippet), |checkbox, focus| {
                            checkbox.track_focus(focus).tab_stop(true).min_h(px(26.))
                        })
                        .accessibility_label("Show snippet")
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    CheckboxIndicator::new()
                                        .checked(show)
                                        .size(px(16.0))
                                        .rounded(px(3.0))
                                        .border_1()
                                        .border_color(appearance::to_hsla(colors.control_border))
                                        .when(show, |indicator| {
                                            indicator
                                                .bg(appearance::to_hsla(colors.accent))
                                                .text_color(appearance::to_hsla(
                                                    colors.primary_text,
                                                ))
                                        })
                                        .text_xs()
                                        .child(if show { "✓" } else { "" }),
                                )
                                .child(Label::new("Show snippet")),
                        )
                        .checked(show)
                        .disabled(disabled)
                        .on_change(move |checked, _, window, app| {
                            let _ = snippet_editor.update(app, |view, cx| {
                                if view.notes_control_current(&mount, revision, &toggle_inputs)
                                    && view.settle_recent_notes_fields(window, cx)
                                {
                                    view.apply_recent_notes_property(
                                        token,
                                        &mount,
                                        RecentNotesProperty::ShowSnippet(
                                            checked == CheckboxState::Checked,
                                        ),
                                        window,
                                        cx,
                                    );
                                }
                            });
                        }), cx,
                ))
                .child(jump.notes_control(NotesControl::Mode,
                    self.notes_mode_menu(fields, config.open_mode, disabled, cx), cx,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn current_recent_notes_fields(&self) -> Option<&Fields> {
        self.recent_notes_fields.as_ref().filter(|fields| {
            self.selected == Some(fields.token) && self.mount_is_current(&fields.mount)
        })
    }

    pub(super) fn notes_control_current(
        &self,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        inputs: &[Entity<InputState>; 2],
    ) -> bool {
        self.current_recent_notes_fields().is_some_and(|fields| {
            fields.mount.matches(mount) && &fields.inputs == inputs
                && notes_revision_current(revision, self.revision, fields.count_settlement)
        })
    }

    pub(super) fn focused_recent_notes_field(&self, window: &Window, cx: &App) -> Option<usize> {
        self.current_recent_notes_fields()?.inputs.iter()
            .position(|input| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn recent_notes_drag_active(&self) -> bool {
        self.current_recent_notes_fields().is_some_and(|fields| fields.drag.borrow().is_some())
    }

    pub(super) fn recent_notes_composing(&self, cx: &App) -> bool {
        self.current_recent_notes_fields().is_some_and(|fields| {
            fields.inputs.iter().any(|input| input.read(cx).has_active_composition())
        })
    }

    pub(super) fn recent_notes_receipt(
        &self,
        cx: &App,
    ) -> Option<[(Entity<InputState>, SharedString); 2]> {
        Some(self.current_recent_notes_fields()?.inputs.each_ref()
            .map(|input| (input.clone(), input.read(cx).value())))
    }

    pub(super) fn recent_notes_pending(&self, cx: &App) -> bool {
        let Some(fields) = self.current_recent_notes_fields() else {
            return false;
        };
        self.recent_notes_config(fields.token).and_then(Result::ok).is_some_and(|config| {
            notes_pending(&config, fields.inputs[TAG].read(cx).value().as_str(),
                fields.inputs[COUNT].read(cx).value().as_str())
        })
    }

    pub(super) fn settle_recent_notes_fields(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.current_recent_notes_fields() else {
            return true;
        };
        if self.recent_notes_composing(cx) {
            self.status = Some("Finish composing the Recent Notes field before continuing.".into());
            cx.notify();
            return false;
        }
        let token = fields.token;
        let Some(result) = self.recent_notes_config(token) else {
            return false;
        };
        // Invalid settings only mount Reset. Their placeholder fields have no draft edits.
        let Ok(config) = result else {
            return true;
        };
        let tag = fields.inputs[TAG].read(cx).value();
        let input = fields.inputs[COUNT].clone();
        let value = input.read(cx).value();
        if !notes_pending(&config, tag.as_str(), value.as_str()) {
            return true;
        }
        if self.busy || self.unverified || self.rehosting
            || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return false;
        }
        let before = self.revision;
        if tag.trim() != config.filter_tag.as_deref().unwrap_or_default().trim()
            && !self.set_recent_notes_property(token, RecentNotesProperty::FilterTag(tag.to_string()), cx)
        {
            return false;
        }
        let count = normalized_count(value.as_str(), config.count);
        if count != config.count
            && !self.set_recent_notes_property(token, RecentNotesProperty::Count(count), cx)
        {
            return false;
        }
        if self.revision != before
            && let Some(fields) = &mut self.recent_notes_fields
            && fields.token == token && fields.inputs[COUNT] == input
        {
            fields.count_settlement = Some((before, self.revision));
        }
        let normalized = count.to_string();
        if normalized.as_str() != value.as_str() {
            input.update(cx, |field, cx| field.set_value(normalized, window, cx));
        }
        true
    }

    pub(in crate::gpui_frontend) fn focus_recent_notes_after_transfer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.schedule_recent_notes_fields(window, cx);
        self.schedule_pinned_commands_activation(window, cx);
        if let Some(index) = self.refresh_focused_field.take()
            && let Some(fields) = self.current_refresh_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(axis) = self.grid_field_focused.take()
            && let Some(fields) = self.grid_fields.as_ref()
            && self.mount_is_current(&fields.mount)
        {
            fields.inputs[axis].focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some((token, index)) = self.placement_field_focused.take()
            && let Some(fields) = self.placement_fields.get(&token)
            && self.mount_is_current(&fields.mount)
        {
            fields.inputs[index].focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(token) = self.slot_label_focused.take()
            && let Some(field) = self.slot_labels.get(&token)
            && self.mount_is_current(&field.mount)
        {
            field.input.focus_handle(cx).focus(window, cx);
            return;
        }
        if std::mem::take(&mut self.recent_commands_count_focused)
            && let Some(fields) = self.recent_commands_fields.as_ref()
            && self.mount_is_current(&fields.mount)
        {
            fields.input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.clipboard_snippets_focused.take()
            && let Some(fields) = self.clipboard_snippets_fields.as_ref()
            && self.mount_is_current(&fields.mount)
        {
            fields.inputs[index].focus_handle(cx).focus(window, cx);
            return;
        }
        if std::mem::take(&mut self.timers_count_focused)
            && let Some(fields) = self.timers_fields.as_ref()
            && self.mount_is_current(&fields.mount)
        {
            fields.input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.todo_focused_field.take()
            && let Some(fields) = self.todo_fields.as_ref()
            && self.mount_is_current(&fields.mount)
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.weather_focused_field.take()
            && let Some(fields) = self.current_weather_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.scratchpad_focused_field.take()
            && let Some(fields) = self.current_scratchpad_fields()
            && let Some(input) = fields.all_inputs().get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.tempfiles_focused_field.take()
            && let Some(fields) = self.current_tempfiles_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.pinned_results_focused_field.take()
            && let Some(fields) = self.current_pinned_results_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.calendar_focused_field.take()
            && let Some(fields) = self.current_calendar_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.query_list_focused_field.take()
            && let Some(fields) = self.current_query_list_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
            return;
        }
        if let Some(index) = self.recent_notes_focused_field.take()
            && let Some(fields) = self.current_recent_notes_fields()
            && let Some(input) = fields.inputs.get(index)
        {
            input.focus_handle(cx).focus(window, cx);
        } else if let Some(index) = self.quick_tools_focused.take()
            && let Some(fields) = self.quick_tools_fields.as_ref()
            && self.mount_is_current(&fields.mount)
            && let Some(input) = fields.inputs().into_iter().nth(index)
        {
            input.focus_handle(cx).focus(window, cx);
        } else {
            self.focus_host(window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn recent_notes_begin_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
        _cx: &mut Context<Self>,
    ) -> Result<Option<u64>, String> {
        let todo = self.todo_fields.as_ref().filter(|fields| Some(fields.token) == self.selected);
        let notes = self.recent_notes_fields.as_ref().filter(|fields| Some(fields.token) == self.selected);
        let recent_commands = self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == self.selected);
        let timers = self.timers_fields.as_ref().filter(|fields| Some(fields.token) == self.selected);
        let clipboard_snippets = self.clipboard_snippets_fields.as_ref().filter(|fields| Some(fields.token) == self.selected);
        let quick_tools = self.quick_tools_fields.as_ref().filter(|fields| Some(fields.token) == self.selected);
        let active_label = self.slot_label_focused.and_then(|token| {
            self.slot_labels.get(&token).map(|field| (token, field))
        });
        let active_placement = self.placement_field_focused.and_then(|(token, index)| {
            self.placement_fields.get(&token).map(|fields| (token, index, fields))
        });
        let (token, mount, inputs, focused, kind, quick_tools_rows, quick_tools_next_row_id) = if let Some(axis) = self.grid_field_focused
            && let Some(fields) = &self.grid_fields
        {
            (None, &fields.mount, fields.inputs.to_vec(), Some(axis), PropertyKind::Grid, None, None)
        } else if let Some((token, index, fields)) = active_placement {
            (Some(token), &fields.mount, fields.inputs.to_vec(), Some(index), PropertyKind::SlotPlacement, None, None)
        } else if let Some((token, field)) = active_label {
            (Some(token), &field.mount, vec![field.input.clone()], Some(0), PropertyKind::SlotLabel, None, None)
        } else if let Some(fields) = self.current_refresh_fields() {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.refresh_focused_field, PropertyKind::Refresh, None, None)
        } else if let Some(fields) = todo {
            (Some(fields.token), &fields.mount, fields.inputs.clone(), self.todo_focused_field, PropertyKind::Todo, None, None)
        } else if let Some(fields) = self.current_weather_fields().filter(|fields| fields.valid) {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.weather_focused_field, PropertyKind::Weather, None, None)
        } else if let Some(fields) = self.current_scratchpad_fields() {
            (Some(fields.token), &fields.mount, fields.all_inputs().to_vec(), self.scratchpad_focused_field, PropertyKind::Scratchpad, None, None)
        } else if let Some(fields) = self.current_tempfiles_fields().filter(|fields| fields.valid) {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.tempfiles_focused_field, PropertyKind::Tempfiles, None, None)
        } else if let Some(fields) = self.current_pinned_results_fields().filter(|fields| fields.valid) {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.pinned_results_focused_field, PropertyKind::PinnedResults, None, None)
        } else if let Some(fields) = self.current_calendar_fields().filter(|fields| fields.valid) {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.calendar_focused_field, PropertyKind::Calendar, None, None)
        } else if let Some(fields) = self.current_query_list_fields().filter(|fields| fields.valid) {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.query_list_focused_field, PropertyKind::QueryList, None, None)
        } else if let Some(fields) = notes {
            if !self.recent_notes_config(fields.token).is_some_and(|config| config.is_ok()) {
                return Ok(None);
            }
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.recent_notes_focused_field, PropertyKind::RecentNotes, None, None)
        } else if let Some(fields) = recent_commands {
            let kind = match fields.kind {
                recent_commands_properties::CountWidget::CommandHistory => PropertyKind::CommandHistory,
                recent_commands_properties::CountWidget::RecentCommands => PropertyKind::RecentCommands,
                recent_commands_properties::CountWidget::FrequentCommands => PropertyKind::FrequentCommands,
                recent_commands_properties::CountWidget::ClipboardRecent => PropertyKind::ClipboardRecent,
                recent_commands_properties::CountWidget::NotesTags => PropertyKind::NotesTags,
                recent_commands_properties::CountWidget::Reference(widget) => PropertyKind::Reference(widget),
            };
            (Some(fields.token), &fields.mount, vec![fields.input.clone()], self.recent_commands_count_focused.then_some(0), kind, None, None)
        } else if let Some(fields) = clipboard_snippets {
            (Some(fields.token), &fields.mount, fields.inputs.to_vec(), self.clipboard_snippets_focused, PropertyKind::ClipboardSnippets, None, None)
        } else if let Some(fields) = quick_tools {
            (Some(fields.token), &fields.mount, fields.inputs(), self.quick_tools_focused, PropertyKind::QuickTools, Some(fields.row_ids()), Some(fields.next_row_id))
        } else if let Some(fields) = timers {
            (Some(fields.token), &fields.mount, vec![fields.input.clone()], self.timers_count_focused.then_some(0), PropertyKind::Timers, None, None)
        } else {
            return Ok(None);
        };
        if !self.mount_is_current(source)
            || !source.matches(mount)
        {
            return Err("The selected property editor changed before rehosting.".into());
        }
        self.recent_notes_transfer_id = self.recent_notes_transfer_id.wrapping_add(1);
        let ticket = self.recent_notes_transfer_id;
        let quick_tools_materialize_pending = matches!(kind, PropertyKind::QuickTools)
            && self.quick_tools_fields.as_ref().is_some_and(|fields| {
                Some(fields.token) == token && fields.materialize_pending
            });
        self.recent_notes_transfer = Some(Transfer {
            ticket,
            source: source.clone(),
            revision: self.revision,
            token,
            inputs,
            refresh: if matches!(kind, PropertyKind::Refresh) {
                None
            } else {
                self.current_refresh_fields()
                    .filter(|fields| fields.mount.matches(source))
                    .map(|fields| (fields.token, fields.inputs.clone()))
            },
            focused,
            kind,
            source_scroll: self.body_scroll.clone(),
            source_offset: self.body_scroll.offset(),
            prepared: None,
            quick_tools_rows,
            quick_tools_next_row_id,
            quick_tools_materialize_pending,
        });
        Ok(Some(ticket))
    }

    pub(in crate::gpui_frontend) fn recent_notes_prepare_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if ticket.is_none() {
            return Ok(());
        }
        if !self.mount_is_current(destination)
            || self.host.window_id() != window.window_handle().window_id()
        {
            return Err("The Recent Notes destination changed.".into());
        }
        let transfer = self
            .recent_notes_transfer
            .as_mut()
            .filter(|transfer| Some(transfer.ticket) == ticket && transfer.source.matches(source))
            .ok_or_else(|| "The Recent Notes transfer changed.".to_owned())?;
        let refresh_inputs = transfer.refresh.iter().flat_map(|(_, inputs)| inputs.iter());
        let mut inputs = Vec::with_capacity(transfer.inputs.len() + 2);
        for source in transfer.inputs.iter().chain(refresh_inputs) {
            let input = new_property_input(source.read(cx).value().to_string(), window, cx);
            let receipt = source.read(cx).preflight_transfer_to(input.read(cx))
                .map_err(transfer_error)?;
            inputs.push((input, receipt));
        }
        transfer.prepared = Some((destination.clone(), inputs));
        Ok(())
    }

    pub(in crate::gpui_frontend) fn recent_notes_commit_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if ticket.is_none() {
            return Ok(());
        }
        let transfer = self
            .recent_notes_transfer
            .as_ref()
            .filter(|transfer| {
                Some(transfer.ticket) == ticket
                    && transfer.source.matches(source)
                    && transfer.revision == self.revision
                    && transfer.refresh.as_ref().is_none_or(|(token, inputs)| {
                        self.selected == Some(*token) && self.refresh_fields.as_ref().is_some_and(|fields| {
                            fields.token == *token && fields.mount.matches(source) && fields.inputs == *inputs
                        })
                    })
                    && match transfer.kind {
                        PropertyKind::Grid => self.grid_fields.as_ref()
                            .is_some_and(|fields| fields.mount.matches(source) && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::SlotLabel => transfer.token.and_then(|token| self.slot_labels.get(&token))
                            .is_some_and(|field| field.mount.matches(source) && transfer.inputs.first() == Some(&field.input)),
                        PropertyKind::SlotPlacement => transfer.token.and_then(|token| self.placement_fields.get(&token))
                            .is_some_and(|fields| fields.mount.matches(source) && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::Refresh => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.refresh_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::Weather => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.weather_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.valid && fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::Scratchpad => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.scratchpad_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.mount.matches(source)
                                && fields.all_inputs().as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::Tempfiles => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.tempfiles_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.valid && fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::PinnedResults => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.pinned_results_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.valid && fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::Calendar => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.calendar_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.valid && fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::QueryList => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.query_list_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.valid && fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::RecentNotes => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_notes_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.mount.matches(source)
                                && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::QuickTools => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.quick_tools_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.mount.matches(source)
                                && fields.inputs().as_slice() == transfer.inputs.as_slice()
                                && transfer.quick_tools_rows.as_ref().is_some_and(|rows| rows == &fields.row_ids())
                                && Some(fields.next_row_id) == transfer.quick_tools_next_row_id
                                && fields.materialize_pending == transfer.quick_tools_materialize_pending),
                        PropertyKind::RecentCommands => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_commands_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.kind == recent_commands_properties::CountWidget::RecentCommands
                                && fields.mount.matches(source) && transfer.inputs.len() == 1
                                && transfer.inputs.first() == Some(&fields.input)),
                        PropertyKind::FrequentCommands => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_commands_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.kind == recent_commands_properties::CountWidget::FrequentCommands
                                && fields.mount.matches(source) && transfer.inputs.len() == 1
                                && transfer.inputs.first() == Some(&fields.input)),
                        PropertyKind::CommandHistory => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_commands_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.kind == recent_commands_properties::CountWidget::CommandHistory
                                && fields.mount.matches(source) && transfer.inputs.len() == 1
                                && transfer.inputs.first() == Some(&fields.input)),
                        PropertyKind::NotesTags => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_commands_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.kind == recent_commands_properties::CountWidget::NotesTags
                                && fields.mount.matches(source) && transfer.inputs.len() == 1
                                && transfer.inputs.first() == Some(&fields.input)),
                        PropertyKind::Reference(widget) => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_commands_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.kind == recent_commands_properties::CountWidget::Reference(widget)
                                && fields.mount.matches(source) && transfer.inputs.len() == 1
                                && transfer.inputs.first() == Some(&fields.input)),
                        PropertyKind::ClipboardRecent => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.recent_commands_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.kind == recent_commands_properties::CountWidget::ClipboardRecent
                                && fields.mount.matches(source) && transfer.inputs.len() == 1
                                && transfer.inputs.first() == Some(&fields.input)),
                        _ => self.selected == transfer.token,
                    }
            })
            .ok_or_else(|| "The selected Recent Notes slot changed.".to_owned())?;
        let token = transfer.token;
        let primary_count = transfer.inputs.len();
        let refresh_token = transfer.refresh.as_ref().map(|(token, _)| *token);
        let mut source_inputs = transfer.inputs.clone();
        if let Some((_, inputs)) = &transfer.refresh {
            source_inputs.extend(inputs.iter().cloned());
        }
        let focused = transfer.focused;
        let kind = transfer.kind;
        let quick_tools_rows = transfer.quick_tools_rows.clone();
        let quick_tools_next_row_id = transfer.quick_tools_next_row_id;
        let quick_tools_materialize_pending = transfer.quick_tools_materialize_pending;
        let offset = transfer.source_offset;
        let (_, prepared) = self
            .recent_notes_transfer
            .as_mut()
            .and_then(|transfer| transfer.prepared.take())
            .filter(|(mount, _)| mount.matches(destination) && self.mount_is_current(mount))
            .ok_or_else(|| "The prepared Dashboard properties window changed.".to_owned())?;
        let mut destination_inputs = transfer_fields(&source_inputs, prepared, cx)?;
        let refresh_inputs = destination_inputs.split_off(primary_count);
        self.install_property_transfer(
            token, kind, destination_inputs, quick_tools_rows, quick_tools_next_row_id,
            quick_tools_materialize_pending, focused, window, cx,
        )?;
        if let Some(token) = refresh_token {
            self.install_refresh_transfer(token, refresh_inputs, window, cx)?;
        }
        // The interim destination can prepaint before the inputs have been mounted and
        // clamp the source handle against its shorter body. Install a fresh handle
        // only with the settled fields, so prepaint clamps against the full body.
        self.body_scroll = ScrollHandle::new();
        self.body_scroll.set_offset(offset);
        Ok(())
    }

    pub(in crate::gpui_frontend) fn recent_notes_restore_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if ticket.is_none() {
            return Ok(());
        }
        if !self.mount_is_current(restored) {
            return Err("The restored Recent Notes window changed.".into());
        }
        let transfer = self
            .recent_notes_transfer
            .as_ref()
            .filter(|transfer| Some(transfer.ticket) == ticket && transfer.source.matches(source))
            .ok_or_else(|| "The Recent Notes transfer changed.".to_owned())?;
        let token = transfer.token;
        let inputs = transfer.inputs.clone();
        let focused = transfer.focused;
        let kind = transfer.kind;
        let quick_tools_rows = transfer.quick_tools_rows.clone();
        let quick_tools_next_row_id = transfer.quick_tools_next_row_id;
        let quick_tools_materialize_pending = transfer.quick_tools_materialize_pending;
        let source_scroll = transfer.source_scroll.clone();
        let source_offset = transfer.source_offset;
        let refresh = transfer.refresh.clone();
        let current = match kind {
            PropertyKind::Grid => self.grid_fields.as_ref().map(|fields| fields.inputs.to_vec()),
            PropertyKind::SlotLabel => token.and_then(|token| self.slot_labels.get(&token)).map(|field| vec![field.input.clone()]),
            PropertyKind::SlotPlacement => token.and_then(|token| self.placement_fields.get(&token)).map(|fields| fields.inputs.to_vec()),
            PropertyKind::Refresh => self.refresh_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::Todo => self.todo_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.clone()),
            PropertyKind::Weather => self.weather_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::Scratchpad => self.scratchpad_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.all_inputs().to_vec()),
            PropertyKind::Tempfiles => self.tempfiles_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::PinnedResults => self.pinned_results_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::Calendar => self.calendar_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::QueryList => self.query_list_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::RecentNotes => self.recent_notes_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::RecentCommands => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::RecentCommands)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::FrequentCommands => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::FrequentCommands)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::CommandHistory => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::CommandHistory)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::NotesTags => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::NotesTags)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::Reference(widget) => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::Reference(widget))
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::ClipboardRecent => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::ClipboardRecent)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::ClipboardSnippets => self.clipboard_snippets_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::Timers => self.timers_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::QuickTools => self.quick_tools_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs()),
        };
        let mut targets = inputs.clone();
        if let Some((_, fields)) = &refresh {
            targets.extend(fields.iter().cloned());
        }
        let current = current.map(|mut current| {
            if let Some((token, _)) = &refresh {
                let fields = self.refresh_fields.as_ref().filter(|fields| fields.token == *token)
                    .ok_or_else(|| "The restored refresh property fields changed.".to_owned())?;
                current.extend(fields.inputs.iter().cloned());
            }
            Ok::<_, String>(current)
        }).transpose()?;
        if let Some(current) = current.filter(|current| *current != targets) {
            if current.len() != targets.len() {
                return Err("The restored Dashboard property fields changed.".to_owned());
            }
            let prepared = current.iter().zip(&targets).map(|(source, target)| {
                source.read(cx).preflight_transfer_to(target.read(cx))
                    .map(|receipt| (target.clone(), receipt)).map_err(transfer_error)
            }).collect::<Result<_, _>>()?;
            transfer_fields(&current, prepared, cx)?;
        }
        self.install_property_transfer(
            token, kind, inputs, quick_tools_rows, quick_tools_next_row_id,
            quick_tools_materialize_pending, focused, window, cx,
        )?;
        if let Some((token, fields)) = refresh {
            self.install_refresh_transfer(token, fields.to_vec(), window, cx)?;
        }
        self.body_scroll = source_scroll;
        self.body_scroll.set_offset(source_offset);
        Ok(())
    }

    fn install_property_transfer(
        &mut self,
        token: Option<SlotToken>,
        kind: PropertyKind,
        fields: Vec<Entity<InputState>>,
        quick_tools_rows: Option<Vec<u64>>,
        quick_tools_next_row_id: Option<u64>,
        quick_tools_materialize_pending: bool,
        focused: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let focus = focused.and_then(|index| fields.get(index)).map(|input| input.focus_handle(cx));
        let slot = || token.ok_or_else(|| "The prepared Dashboard slot changed.".to_owned());
        match kind {
            PropertyKind::Grid => {
                let grid = self.live_grid().ok_or_else(|| "The Dashboard grid changed.".to_owned())?;
                let inputs = fields.try_into().map_err(|_| "The prepared Dashboard grid fields changed.".to_owned())?;
                self.install_grid_fields(grid, inputs, window, cx);
            }
            PropertyKind::SlotPlacement => {
                let token = slot()?;
                let (_, placement) = self.geometry(token)
                    .ok_or_else(|| "The Dashboard slot for placement changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Dashboard placement fields changed.".to_owned())?;
                self.install_placement_fields(token, placement, inputs, window, cx);
            }
            PropertyKind::SlotLabel => {
                let token = slot()?;
                let (_, label) = self.slot_metadata(token)
                    .ok_or_else(|| "The Dashboard slot for the label changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Dashboard slot label changed.".to_owned())?;
                self.install_slot_label(token, label, input, window, cx);
            }
            PropertyKind::Refresh => {
                let token = slot()?;
                self.install_refresh_transfer(token, fields, window, cx)?;
            }
            PropertyKind::Todo => {
                let token = slot()?;
                self.todo_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Todo slot changed.".to_owned())?;
                self.install_todo_fields(token, fields, window, cx);
            }
            PropertyKind::Weather => {
                let token = slot()?;
                self.weather_config(token)
                    .ok_or_else(|| "The selected Weather slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Weather fields changed.".to_owned())?;
                self.install_weather_fields(token, inputs, true, window, cx);
            }
            PropertyKind::Scratchpad => {
                let token = slot()?;
                self.scratchpad_effective_mode(token)
                    .ok_or_else(|| "The selected Scratchpad slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Scratchpad fields changed.".to_owned())?;
                self.install_scratchpad_fields(token, inputs, window, cx);
            }
            PropertyKind::Tempfiles => {
                let token = slot()?;
                self.tempfiles_config(token)
                    .ok_or_else(|| "The selected Tempfiles slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Tempfiles fields changed.".to_owned())?;
                self.install_tempfiles_fields(token, inputs, true, window, cx);
            }
            PropertyKind::PinnedResults => {
                let token = slot()?;
                self.pinned_results_config(token)
                    .ok_or_else(|| "The selected Pinned Query Results slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Pinned Query Results fields changed.".to_owned())?;
                self.install_pinned_results_fields(token, inputs, true, window, cx);
            }
            PropertyKind::Calendar => {
                let token = slot()?;
                self.calendar_config(token)
                    .ok_or_else(|| "The selected Calendar slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Calendar fields changed.".to_owned())?;
                self.install_calendar_fields(token, inputs, true, window, cx);
            }
            PropertyKind::QueryList => {
                let token = slot()?;
                self.query_list_config(token)
                    .ok_or_else(|| "The selected Query List slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Query List fields changed.".to_owned())?;
                self.install_query_list_fields(token, inputs, true, window, cx);
            }
            PropertyKind::RecentNotes => {
                let token = slot()?;
                self.recent_notes_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Recent Notes slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Recent Notes fields changed.".to_owned())?;
                self.install_recent_notes_fields(token, inputs, window, cx);
            }
            PropertyKind::RecentCommands => {
                let token = slot()?;
                self.recent_commands_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Recent Commands slot changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Recent Commands count changed.".to_owned())?;
                self.install_recent_commands_fields(token, input, window, cx);
            }
            PropertyKind::FrequentCommands => {
                let token = slot()?;
                self.frequent_commands_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Frequent Commands slot changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Frequent Commands count changed.".to_owned())?;
                self.install_count_fields(token, recent_commands_properties::CountWidget::FrequentCommands, input, window, cx);
            }
            PropertyKind::CommandHistory => {
                let token = slot()?;
                self.command_history_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Command History slot changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Command History count changed.".to_owned())?;
                self.install_count_fields(token, recent_commands_properties::CountWidget::CommandHistory, input, window, cx);
            }
            PropertyKind::NotesTags => {
                let token = slot()?;
                self.notes_tags_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Notes Tags slot changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Notes Tags count changed.".to_owned())?;
                self.install_count_fields(token, recent_commands_properties::CountWidget::NotesTags, input, window, cx);
            }
            PropertyKind::Reference(widget) => {
                let token = slot()?;
                self.reference_config(token).filter(|(kind, _)| *kind == widget).and_then(|(_, config)| config.ok())
                    .ok_or_else(|| "The selected reference widget changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared reference widget count changed.".to_owned())?;
                self.install_count_fields(token, recent_commands_properties::CountWidget::Reference(widget), input, window, cx);
            }
            PropertyKind::ClipboardRecent => {
                let token = slot()?;
                self.clipboard_recent_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Recent Clipboard Items slot changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Recent Clipboard Items count changed.".to_owned())?;
                self.install_count_fields(
                    token,
                    recent_commands_properties::CountWidget::ClipboardRecent,
                    input,
                    window,
                    cx,
                );
            }
            PropertyKind::ClipboardSnippets => {
                let token = slot()?;
                self.clipboard_snippets_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Clipboard and Snippets slot changed.".to_owned())?;
                let inputs = fields.try_into()
                    .map_err(|_| "The prepared Clipboard and Snippets fields changed.".to_owned())?;
                self.install_clipboard_snippets_fields(token, inputs, window, cx);
            }
            PropertyKind::Timers => {
                let token = slot()?;
                self.timers_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Timers slot changed.".to_owned())?;
                let input = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Timers count changed.".to_owned())?;
                self.install_timers_fields(token, input, window, cx);
            }
            PropertyKind::QuickTools => {
                let token = slot()?;
                self.quick_tools_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Quick Tools slot changed.".to_owned())?;
                let row_ids = quick_tools_rows.ok_or_else(|| "The prepared Quick Tools row identities changed.".to_owned())?;
                let next_row_id = quick_tools_next_row_id.ok_or_else(|| "The prepared Quick Tools row identity changed.".to_owned())?;
                self.install_quick_tools_transfer(
                    token, row_ids, next_row_id, fields, quick_tools_materialize_pending, window, cx,
                )?;
            }
        }
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
        Ok(())
    }

    fn install_refresh_transfer(
        &mut self,
        token: SlotToken,
        fields: Vec<Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (widget, base) = self.refresh_transfer_config(token)
            .ok_or_else(|| "The selected refresh property slot changed.".to_owned())?;
        let inputs = fields.try_into()
            .map_err(|_| "The prepared refresh property fields changed.".to_owned())?;
        self.install_refresh_fields(token, widget, base, inputs, window, cx);
        Ok(())
    }

    pub(in crate::gpui_frontend) fn recent_notes_recover_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if ticket.is_none() {
            return Ok(false);
        }
        let refresh_mounted = self.recent_notes_transfer.as_ref().is_none_or(|transfer| {
            transfer.refresh.as_ref().is_none_or(|(token, _)| {
                self.current_refresh_fields().is_some_and(|fields| fields.token == *token)
            })
        });
        if let Some(transfer) = self.recent_notes_transfer.as_ref()
            && matches!(transfer.kind, PropertyKind::Grid | PropertyKind::SlotLabel | PropertyKind::SlotPlacement)
        {
            let mounted = match transfer.kind {
                PropertyKind::Grid => self.grid_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount)),
                PropertyKind::SlotLabel => transfer.token.and_then(|token| self.slot_labels.get(&token)).is_some_and(|field| self.mount_is_current(&field.mount)),
                _ => transfer.token.and_then(|token| self.placement_fields.get(&token)).is_some_and(|fields| self.mount_is_current(&fields.mount)),
            };
            if mounted && refresh_mounted {
                return Ok(true);
            }
            self.recent_notes_prepare_transfer(ticket, source, destination, window, cx)?;
            self.recent_notes_commit_transfer(ticket, source, destination, window, cx)?;
            return Ok(true);
        }
        if refresh_mounted && (self
            .recent_notes_fields
            .as_ref()
            .is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.current_weather_fields().is_some()
            || self.current_scratchpad_fields().is_some()
            || self.current_tempfiles_fields().is_some()
            || self.current_refresh_fields().is_some()
            || self.current_pinned_results_fields().is_some()
            || self.current_query_list_fields().is_some()
            || self.current_calendar_fields().is_some()
            || self.todo_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.recent_commands_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.timers_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.clipboard_snippets_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.quick_tools_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount)))
        {
            return Ok(true);
        }
        self.recent_notes_prepare_transfer(ticket, source, destination, window, cx)?;
        self.recent_notes_commit_transfer(ticket, source, destination, window, cx)?;
        Ok(true)
    }
}

fn transfer_fields(
    sources: &[Entity<InputState>],
    prepared: Vec<(Entity<InputState>, InputTransferReceipt)>,
    cx: &mut App,
) -> Result<Vec<Entity<InputState>>, String> {
    if sources.len() != prepared.len() {
        return Err("The Dashboard property fields changed during rehosting.".to_owned());
    }
    let transfers = sources.iter().zip(prepared).map(|(source, (target, receipt))| {
        source.read(cx).validate_transfer_to(target.read(cx), receipt)
            .map(|receipt| (source, target, receipt))
            .map_err(transfer_error)
    }).collect::<Result<Vec<_>, _>>()?;
    transfers.into_iter().map(|(source, target, receipt)| {
        source.update(cx, |source, cx| {
            target.update(cx, |target, cx| target.apply_prevalidated_transfer_from(source, receipt, cx))
        }).map_err(transfer_error)?;
        Ok(target)
    }).collect()
}

fn notes_revision_current(rendered: u64, current: u64, settlement: Option<(u64, u64)>) -> bool {
    rendered == current || settlement == Some((rendered, current))
}

fn notes_pending(config: &RecentNotesConfig, tag: &str, count: &str) -> bool {
    tag.trim() != config.filter_tag.as_deref().unwrap_or_default().trim()
        || count != config.count.to_string()
}

fn normalized_count(value: &str, saved: usize) -> usize {
    placement_fields::parse_dimension(value)
        .map(|count| count.clamp(1, 50) as usize)
        .unwrap_or(saved)
}

fn count_input(fields: &Fields, value: usize, disabled: bool, cx: &Context<Editor>) -> AnyElement {
    let editor = cx.weak_entity();
    let input = fields.inputs[COUNT].clone();
    let token = fields.token;
    let mount = fields.mount.clone();
    let current = move |view: &Editor, window: &mut Window, cx: &mut Context<Editor>| {
        view.current_recent_notes_fields().is_some_and(|active| {
            active.token == token && active.mount.matches(&mount) && active.inputs[COUNT] == input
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
        fields.inputs[COUNT].clone(),
    );
    let step = (
        editor.clone(),
        current.clone(),
        fields.drag.clone(),
        fields.inputs[COUNT].clone(),
    );
    let release = (editor, current, fields.drag.clone(), fields.inputs[COUNT].clone());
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
                1.0,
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
                    } else if view.set_recent_notes_property(
                        token,
                        RecentNotesProperty::Count(next as usize),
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
    placement_fields::numeric_input("Recent note count", &fields.inputs[COUNT], disabled, capture)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{RecentNotesConfig, normalized_count, notes_pending, notes_revision_current};

    #[test]
    fn recent_notes_control_accepts_only_its_exact_text_settlement_before_open() {
        assert!(notes_revision_current(5, 5, None));
        assert!(notes_revision_current(5, 7, Some((5, 7))));
        assert!(!notes_revision_current(5, 7, None));
        assert!(!notes_revision_current(5, 7, Some((6, 7))));
        assert!(!notes_revision_current(5, 8, Some((5, 7))));
    }

    #[test]
    fn recent_notes_count_clamps_stock_numbers_and_restores_invalid_text() {
        for (value, expected) in [("−3", 1), ("0", 1), ("12.8", 12), ("50", 50),
            ("1e3", 50), ("bad", 7), ("NaN", 7), ("", 7)] {
            assert_eq!(normalized_count(value, 7), expected, "{value}");
        }
    }

    #[test]
    fn recent_notes_pending_tracks_tag_and_unsettled_number_independently() {
        let config = RecentNotesConfig { count: 7, filter_tag: Some("fixture-tag".into()),
            ..Default::default() };
        assert!(!notes_pending(&config, " fixture-tag ", "7"));
        assert!(notes_pending(&config, "fixture-tagx", "7"));
        assert!(notes_pending(&config, "fixture-tag", "09"));
        assert!(notes_pending(&config, "fixture-tag", ""));
    }
}
