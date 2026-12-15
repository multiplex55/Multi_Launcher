use super::*;
use gpui_kit::EntityInputHandler;
use gpui_kit::component::{Sizable as _, Size};
use multi_launcher::dashboard::checked_editor::RecentNotesProperty;
use multi_launcher::dashboard::widgets::{NoteOpenMode, RecentNotesConfig};

const MODES: [(NoteOpenMode, &str); 3] = [
    (NoteOpenMode::Panel, "Open note panel"),
    (NoteOpenMode::Dialog, "Open note dialog"),
    (NoteOpenMode::Query, "Fill query only"),
];

pub(super) struct Fields {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    tag: Entity<InputState>,
    mode: Entity<SelectState<Vec<String>>>,
    _tag_event: Subscription,
    _mode_event: Subscription,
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
}

#[derive(Clone, Copy)]
enum PropertyKind {
    Grid,
    SlotLabel,
    SlotPlacement,
    RecentNotes,
    Todo,
    RecentCommands,
    FrequentCommands,
    Timers,
    ClipboardSnippets,
    QuickTools,
}

fn new_tag(value: String, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).default_value(value))
}

fn transfer_error(error: TextareaTransferError) -> String {
    format!("Could not move the Recent Notes tag input. {error:?}")
}

impl Editor {
    fn recent_notes_config(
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
            self.recent_notes_fields = None;
            self.todo_fields = None;
            self.recent_commands_fields = None;
            return;
        };
        if self
            .recent_notes_fields
            .as_ref()
            .is_some_and(|fields| fields.token == token && self.mount_is_current(&fields.mount))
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
        if let Some(fields) = self.recent_notes_fields.as_ref()
            && self.selected == Some(fields.token)
            && self.mount_is_current(&fields.mount)
        {
            return;
        }
        self.recent_notes_fields = None;
        self.sync_todo_fields(window, cx);
        self.sync_timers_fields(window, cx);
        self.sync_clipboard_snippets_fields(window, cx);
        self.sync_recent_commands_fields(window, cx);
        if let Some(token) = self.selected
            && let Some(config) = self.recent_notes_config(token)
        {
            let config = config.unwrap_or_default();
            let tag = new_tag(config.filter_tag.unwrap_or_default(), window, cx);
            self.install_recent_notes_fields(token, config.open_mode, tag, window, cx);
        }
    }

    fn install_recent_notes_fields(
        &mut self,
        token: SlotToken,
        open_mode: NoteOpenMode,
        tag: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = self.mount.clone();
        let tag_mount = mount.clone();
        let mode_mount = mount.clone();
        let mode = cx.new(|cx| {
            SelectState::new(
                MODES
                    .iter()
                    .map(|(_, text)| (*text).to_owned())
                    .collect::<Vec<_>>(),
                MODES
                    .iter()
                    .position(|(mode, _)| *mode == open_mode)
                    .map(IndexPath::new),
                window,
                cx,
            )
        });
        let tag_event = cx.subscribe_in(
            &tag,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change)
                    && view
                        .recent_notes_fields
                        .as_ref()
                        .is_some_and(|fields| fields.tag == *input)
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
        let mode_event = cx.subscribe_in(
            &mode,
            window,
            move |view, source, event: &SelectEvent<Vec<String>>, window, cx| {
                if matches!(event, SelectEvent::Confirm(_))
                    && view
                        .recent_notes_fields
                        .as_ref()
                        .is_some_and(|fields| fields.mode == *source)
                    && let Some(label) = source.read(cx).selected_value()
                    && let Some((mode, _)) = MODES.iter().find(|(_, text)| *text == label.as_str())
                {
                    view.apply_recent_notes_property(
                        token,
                        &mode_mount,
                        RecentNotesProperty::OpenMode(*mode),
                        window,
                        cx,
                    );
                }
            },
        );
        self.recent_notes_fields = Some(Fields {
            token,
            mount,
            tag,
            mode,
            _tag_event: tag_event,
            _mode_event: mode_event,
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

    fn set_recent_notes_property(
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
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let revision = self.revision;
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if view.selected != Some(token)
                    || view.unverified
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
        let reset = Button::new("dashboard-recent-notes-reset")
            .small()
            .label("Reset to defaults")
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&mount) && view.revision == revision {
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
        let less = mount.clone();
        let more = mount.clone();
        let toggle = mount.clone();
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
                        .child(
                            Button::new("dashboard-recent-notes-count-down")
                                .small()
                                .label("−")
                                .accessibility_label("Show fewer notes")
                                .disabled(disabled || count <= 1)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.revision == revision {
                                        view.apply_recent_notes_property(
                                            token,
                                            &less,
                                            RecentNotesProperty::Count(count.saturating_sub(1)),
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(Label::new(config.count.to_string()))
                        .child(
                            Button::new("dashboard-recent-notes-count-up")
                                .small()
                                .label("+")
                                .accessibility_label("Show more notes")
                                .disabled(disabled || count >= 50)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.revision == revision {
                                        view.apply_recent_notes_property(
                                            token,
                                            &more,
                                            RecentNotesProperty::Count(count + 1),
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(Label::new("notes")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Filter by tag"))
                        .child(
                            div().flex_1().min_w(px(0.0)).child(
                                Input::new(&fields.tag)
                                    .with_size(Size::Small)
                                    .aria_label("Filter by tag")
                                    .readonly(disabled),
                            ),
                        ),
                )
                .child(
                    Checkbox::new("dashboard-recent-notes-snippet")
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
                                        }),
                                )
                                .child(Label::new("Show snippet")),
                        )
                        .checked(show)
                        .disabled(disabled)
                        .on_change(move |checked, _, window, app| {
                            let _ = snippet_editor.update(app, |view, cx| {
                                if view.revision == revision {
                                    view.apply_recent_notes_property(
                                        token,
                                        &toggle,
                                        RecentNotesProperty::ShowSnippet(
                                            checked == CheckboxState::Checked,
                                        ),
                                        window,
                                        cx,
                                    );
                                }
                            });
                        }),
                )
                .child(
                    div().w(px(190.0)).child(
                        Select::new(&fields.mode)
                            .accessibility_label("Open mode")
                            .disabled(disabled),
                    ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn recent_notes_tag_has_focus(&self, window: &Window, cx: &App) -> bool {
        self.recent_notes_fields
            .as_ref()
            .is_some_and(|fields| fields.tag.focus_handle(cx).is_focused(window))
    }

    pub(super) fn recent_notes_tag_is_composing(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.recent_notes_fields.as_ref().is_some_and(|fields| {
            fields
                .tag
                .update(cx, |tag, cx| tag.marked_text_range(window, cx).is_some())
        })
    }

    pub(in crate::gpui_frontend) fn focus_recent_notes_after_transfer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.schedule_recent_notes_fields(window, cx);
        self.schedule_pinned_commands_activation(window, cx);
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
        if std::mem::take(&mut self.recent_notes_tag_focused)
            && let Some(fields) = self.recent_notes_fields.as_ref()
            && self.mount_is_current(&fields.mount)
        {
            fields.tag.focus_handle(cx).focus(window, cx);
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
        } else if let Some(fields) = todo {
            (Some(fields.token), &fields.mount, fields.inputs.clone(), self.todo_focused_field, PropertyKind::Todo, None, None)
        } else if let Some(fields) = notes {
            if !self.recent_notes_config(fields.token).is_some_and(|config| config.is_ok()) {
                return Ok(None);
            }
            (Some(fields.token), &fields.mount, vec![fields.tag.clone()], self.recent_notes_tag_focused.then_some(0), PropertyKind::RecentNotes, None, None)
        } else if let Some(fields) = recent_commands {
            let kind = match fields.kind {
                recent_commands_properties::CountWidget::RecentCommands => PropertyKind::RecentCommands,
                recent_commands_properties::CountWidget::FrequentCommands => PropertyKind::FrequentCommands,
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
        self.recent_notes_transfer = Some(Transfer {
            ticket,
            source: source.clone(),
            revision: self.revision,
            token,
            inputs,
            focused,
            kind,
            source_scroll: self.body_scroll.clone(),
            source_offset: self.body_scroll.offset(),
            prepared: None,
            quick_tools_rows,
            quick_tools_next_row_id,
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
        let mut inputs = Vec::with_capacity(transfer.inputs.len());
        for source in &transfer.inputs {
            let input = new_tag(source.read(cx).value().to_string(), window, cx);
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
                    && match transfer.kind {
                        PropertyKind::Grid => self.grid_fields.as_ref()
                            .is_some_and(|fields| fields.mount.matches(source) && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::SlotLabel => transfer.token.and_then(|token| self.slot_labels.get(&token))
                            .is_some_and(|field| field.mount.matches(source) && transfer.inputs.first() == Some(&field.input)),
                        PropertyKind::SlotPlacement => transfer.token.and_then(|token| self.placement_fields.get(&token))
                            .is_some_and(|fields| fields.mount.matches(source) && fields.inputs.as_slice() == transfer.inputs.as_slice()),
                        PropertyKind::QuickTools => self.selected == transfer.token && transfer.token
                            .and_then(|token| self.quick_tools_fields.as_ref().filter(|fields| fields.token == token))
                            .is_some_and(|fields| fields.mount.matches(source)
                                && fields.inputs().as_slice() == transfer.inputs.as_slice()
                                && transfer.quick_tools_rows.as_ref().is_some_and(|rows| rows == &fields.row_ids())
                                && Some(fields.next_row_id) == transfer.quick_tools_next_row_id),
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
                        _ => self.selected == transfer.token,
                    }
            })
            .ok_or_else(|| "The selected Recent Notes slot changed.".to_owned())?;
        let token = transfer.token;
        let source_inputs = transfer.inputs.clone();
        let focused = transfer.focused;
        let kind = transfer.kind;
        let quick_tools_rows = transfer.quick_tools_rows.clone();
        let quick_tools_next_row_id = transfer.quick_tools_next_row_id;
        let offset = transfer.source_offset;
        let (_, prepared) = self
            .recent_notes_transfer
            .as_mut()
            .and_then(|transfer| transfer.prepared.take())
            .filter(|(mount, _)| mount.matches(destination) && self.mount_is_current(mount))
            .ok_or_else(|| "The prepared Dashboard properties window changed.".to_owned())?;
        let destination_inputs = transfer_fields(&source_inputs, prepared, cx)?;
        self.install_property_transfer(token, kind, destination_inputs, quick_tools_rows, quick_tools_next_row_id, focused, window, cx)?;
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
        let source_scroll = transfer.source_scroll.clone();
        let source_offset = transfer.source_offset;
        let current = match kind {
            PropertyKind::Grid => self.grid_fields.as_ref().map(|fields| fields.inputs.to_vec()),
            PropertyKind::SlotLabel => token.and_then(|token| self.slot_labels.get(&token)).map(|field| vec![field.input.clone()]),
            PropertyKind::SlotPlacement => token.and_then(|token| self.placement_fields.get(&token)).map(|fields| fields.inputs.to_vec()),
            PropertyKind::Todo => self.todo_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.clone()),
            PropertyKind::RecentNotes => self.recent_notes_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| vec![fields.tag.clone()]),
            PropertyKind::RecentCommands => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::RecentCommands)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::FrequentCommands => self.recent_commands_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .filter(|fields| fields.kind == recent_commands_properties::CountWidget::FrequentCommands)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::ClipboardSnippets => self.clipboard_snippets_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs.to_vec()),
            PropertyKind::Timers => self.timers_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| vec![fields.input.clone()]),
            PropertyKind::QuickTools => self.quick_tools_fields.as_ref().filter(|fields| Some(fields.token) == token)
                .map(|fields| fields.inputs()),
        };
        if let Some(current) = current.filter(|current| *current != inputs) {
            let prepared = current.iter().zip(&inputs).map(|(source, target)| {
                source.read(cx).preflight_transfer_to(target.read(cx))
                    .map(|receipt| (target.clone(), receipt)).map_err(transfer_error)
            }).collect::<Result<_, _>>()?;
            transfer_fields(&current, prepared, cx)?;
        }
        self.install_property_transfer(token, kind, inputs, quick_tools_rows, quick_tools_next_row_id, focused, window, cx)?;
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
            PropertyKind::Todo => {
                let token = slot()?;
                self.todo_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Todo slot changed.".to_owned())?;
                self.install_todo_fields(token, fields, window, cx);
            }
            PropertyKind::RecentNotes => {
                let token = slot()?;
                let config = self.recent_notes_config(token).and_then(Result::ok)
                    .ok_or_else(|| "The selected Recent Notes slot changed.".to_owned())?;
                let tag = fields.into_iter().next()
                    .ok_or_else(|| "The prepared Recent Notes tag changed.".to_owned())?;
                self.install_recent_notes_fields(token, config.open_mode, tag, window, cx);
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
                self.install_quick_tools_transfer(token, row_ids, next_row_id, fields, window, cx)?;
            }
        }
        if let Some(focus) = focus {
            focus.focus(window, cx);
        }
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
        if let Some(transfer) = self.recent_notes_transfer.as_ref()
            && matches!(transfer.kind, PropertyKind::Grid | PropertyKind::SlotLabel | PropertyKind::SlotPlacement)
        {
            let mounted = match transfer.kind {
                PropertyKind::Grid => self.grid_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount)),
                PropertyKind::SlotLabel => transfer.token.and_then(|token| self.slot_labels.get(&token)).is_some_and(|field| self.mount_is_current(&field.mount)),
                _ => transfer.token.and_then(|token| self.placement_fields.get(&token)).is_some_and(|fields| self.mount_is_current(&fields.mount)),
            };
            if mounted {
                return Ok(true);
            }
            self.recent_notes_prepare_transfer(ticket, source, destination, window, cx)?;
            self.recent_notes_commit_transfer(ticket, source, destination, window, cx)?;
            return Ok(true);
        }
        if self
            .recent_notes_fields
            .as_ref()
            .is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.todo_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.recent_commands_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.timers_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.clipboard_snippets_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
            || self.quick_tools_fields.as_ref().is_some_and(|fields| self.mount_is_current(&fields.mount))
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
