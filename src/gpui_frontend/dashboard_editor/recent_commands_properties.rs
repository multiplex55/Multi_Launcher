use super::*;
use multi_launcher::dashboard::checked_editor::reference_properties::{ReferenceProperty, ReferenceWidget};
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use multi_launcher::dashboard::checked_editor::{
    ClipboardRecentProperty, CommandHistoryProperty, FrequentCommandsProperty,
    NotesTagsProperty, RecentCommandsProperty,
};
use multi_launcher::dashboard::widgets::{
    ClipboardRecentConfig, CommandHistoryConfig, FrequentCommandsConfig, RecentCommandsConfig,
};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CountWidget {
    CommandHistory,
    RecentCommands,
    FrequentCommands,
    ClipboardRecent,
    NotesTags,
    Reference(ReferenceWidget),
}

impl CountWidget {
    pub(super) fn widget_name(self) -> &'static str {
        match self {
            Self::CommandHistory => "command_history",
            Self::RecentCommands => "recent_commands",
            Self::FrequentCommands => "frequent_commands",
            Self::ClipboardRecent => "clipboard_recent",
            Self::NotesTags => "notes_tags",
            Self::Reference(widget) => widget.id(),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::CommandHistory => "Command History",
            Self::RecentCommands => "Recent Commands",
            Self::FrequentCommands => "Frequent Commands",
            Self::ClipboardRecent => "Recent Clipboard Items",
            Self::NotesTags => "Notes Tags",
            Self::Reference(widget) => reference_properties::label(widget),
        }
    }

    fn count_accessibility_label(self) -> &'static str {
        match self {
            Self::CommandHistory => "Command History count",
            Self::RecentCommands => "Recent Commands count",
            Self::FrequentCommands => "Frequent Commands count",
            Self::ClipboardRecent => "Clipboard item count",
            Self::NotesTags => "Tag count",
            Self::Reference(widget) => reference_properties::count_label(widget),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryToggle {
    PinnedOnly,
    ShowFilter,
}

impl HistoryToggle {
    pub(super) fn index(self) -> usize {
        match self {
            Self::PinnedOnly => 0,
            Self::ShowFilter => 1,
        }
    }

    fn property(self, checked: bool) -> CommandHistoryProperty {
        match self {
            Self::PinnedOnly => CommandHistoryProperty::ShowPinnedOnly(checked),
            Self::ShowFilter => CommandHistoryProperty::ShowFilter(checked),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::PinnedOnly => "Show pinned only",
            Self::ShowFilter => "Show filter",
        }
    }
}

pub(super) struct Fields {
    pub(super) token: SlotToken,
    pub(super) kind: CountWidget,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) input: Entity<InputState>,
    count_blur: Option<(u64, u64)>,
    drag: Rc<RefCell<Option<NumberDrag>>>,
    _events: Subscription,
}

fn count_blur_revision(
    kind: CountWidget,
    event: &InputEvent,
    before: u64,
    after: u64,
) -> Option<(u64, u64)> {
    (matches!(kind, CountWidget::CommandHistory | CountWidget::ClipboardRecent | CountWidget::NotesTags | CountWidget::Reference(_))
        && matches!(event, InputEvent::Blur)
        && before != after)
    .then_some((before, after))
}

fn count_revision_current(rendered: u64, current: u64, blur: Option<(u64, u64)>) -> bool {
    rendered == current || blur == Some((rendered, current))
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

fn history_config_for_slot(
    draft: &DashboardDraft,
    token: SlotToken,
) -> Option<Result<CommandHistoryConfig, String>> {
    let slot = draft.slots().iter().find(|slot| slot.token == token)?;
    // A different widget must fall through; only malformed History owns an error panel.
    (slot.slot.widget == CountWidget::CommandHistory.widget_name()).then(|| {
        draft
            .command_history_config(token)
            .map_err(|error| error.to_string())
    })
}

fn clipboard_recent_config_for_slot(
    draft: &DashboardDraft,
    token: SlotToken,
) -> Option<Result<ClipboardRecentConfig, String>> {
    let slot = draft.slots().iter().find(|slot| slot.token == token)?;
    (slot.slot.widget == CountWidget::ClipboardRecent.widget_name()).then(|| {
        draft
            .clipboard_recent_config(token)
            .map_err(|error| error.to_string())
    })
}

impl Editor {
    pub(super) fn command_history_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<CommandHistoryConfig, String>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        history_config_for_slot(&draft, token)
    }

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

    pub(super) fn clipboard_recent_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<ClipboardRecentConfig, String>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        clipboard_recent_config_for_slot(&draft, token)
    }

    pub(super) fn notes_tags_config(
        &self, token: SlotToken,
    ) -> Option<Result<multi_launcher::dashboard::widgets::NotesTagsConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        (slot.widget == "notes_tags").then(|| {
            if slot.settings.is_null() { Ok(Default::default()) }
            else { serde_json::from_value(slot.settings.clone()) }
        })
    }

    fn count_configuration(
        &self,
        token: SlotToken,
    ) -> Option<(CountWidget, Result<usize, String>)> {
        if let Some(config) = self.command_history_config(token) {
            return Some((
                CountWidget::CommandHistory,
                config.map(|config| config.count),
            ));
        }
        if let Some(config) = self.recent_commands_config(token) {
            return Some((
                CountWidget::RecentCommands,
                config
                    .map(|config| config.count)
                    .map_err(|error| error.to_string()),
            ));
        }
        if let Some(config) = self.frequent_commands_config(token) {
            return Some((
                CountWidget::FrequentCommands,
                config
                    .map(|config| config.count)
                    .map_err(|error| error.to_string()),
            ));
        }
        if let Some((widget, config)) = self.reference_config(token) {
            return Some((CountWidget::Reference(widget), config.map(|(count, _)| count).map_err(|e| e.to_string())));
        }
        if let Some(config) = self.notes_tags_config(token) {
            return Some((CountWidget::NotesTags, config.map(|config| config.count).map_err(|e| e.to_string())));
        }
        self.clipboard_recent_config(token)
            .map(|config| (CountWidget::ClipboardRecent, config.map(|config| config.count)))
    }

    fn selected_count(&self, token: SlotToken) -> Option<(CountWidget, usize)> {
        let (kind, count) = self.count_configuration(token)?;
        count.ok().map(|count| (kind, count))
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
                    .and_then(|token| self.selected_count(token))
                    .filter(|(current_kind, _)| *current_kind == kind)
                    .is_some_and(|(_, count)| text.as_str() != count.to_string())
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
        let Some((kind, mut count)) = self.selected_count(token) else {
            return;
        };
        if kind == CountWidget::ClipboardRecent {
            count = count.clamp(1, 50);
            if !self.unverified && self.current(window, cx) && !window.has_active_dialog(cx) {
                if !self.change_clipboard_recent_property(
                    token,
                    ClipboardRecentProperty::Materialize,
                    cx,
                ) {
                    return;
                }
                let Some((materialized_kind, materialized_count)) = self.selected_count(token) else {
                    return;
                };
                if materialized_kind != kind {
                    return;
                }
                count = materialized_count;
            }
        }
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
                        let before = view.revision;
                        if !view.settle_recent_commands_count(window, cx) {
                            return;
                        }
                        // Count blur may precede a sibling property action in the same frame.
                        if let Some(blur) = count_blur_revision(kind, event, before, view.revision)
                            && let Some(fields) = &mut view.recent_commands_fields
                            && &fields.input == input
                        {
                            fields.count_blur = Some(blur);
                        }
                        if matches!(event, InputEvent::PressEnter { .. })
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
            count_blur: None,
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
        if kind == CountWidget::ClipboardRecent {
            return self.change_clipboard_recent_property(
                token,
                ClipboardRecentProperty::Count(count),
                cx,
            );
        }
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                match kind {
                    CountWidget::CommandHistory => draft
                        .set_command_history_property(token, CommandHistoryProperty::Count(count)),
                    CountWidget::RecentCommands => draft.set_recent_commands_property(token, RecentCommandsProperty::Count(count)),
                    CountWidget::FrequentCommands => draft.set_frequent_commands_property(token, FrequentCommandsProperty::Count(count)),
                    CountWidget::NotesTags => draft.set_notes_tags_property(token, NotesTagsProperty::Count(count)),
                    CountWidget::Reference(widget) => draft.set_reference_property(token, widget, ReferenceProperty::Count(count)),
                    CountWidget::ClipboardRecent => unreachable!(),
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

    fn change_clipboard_recent_property(
        &mut self,
        token: SlotToken,
        property: ClipboardRecentProperty,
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
                    .set_clipboard_recent_property(token, &expected, property)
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
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn apply_command_history_property(
        &mut self,
        token: SlotToken,
        property: CommandHistoryProperty,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected != Some(token) {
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
                    .set_command_history_property(token, property)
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
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn command_history_controls_current(
        &self,
        token: SlotToken,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        input: &Entity<InputState>,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.selected == Some(token)
            && self.mount_is_current(mount)
            && self.current_count_fields().is_some_and(|fields| {
                fields.token == token
                    && fields.kind == CountWidget::CommandHistory
                    && fields.mount.matches(mount)
                    && &fields.input == input
                    && count_revision_current(revision, self.revision, fields.count_blur)
            })
            && self.current(window, cx)
    }

    fn reset_count_controls_current(
        &self,
        token: SlotToken,
        kind: CountWidget,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        input: Option<&Entity<InputState>>,
    ) -> bool {
        if self.selected != Some(token) || !self.mount_is_current(mount) {
            return false;
        }
        match (self.recent_commands_fields.as_ref(), input) {
            (Some(fields), Some(input))
                if fields.token == token
                    && fields.kind == kind
                    && fields.mount.matches(mount)
                    && &fields.input == input =>
            {
                if matches!(kind, CountWidget::ClipboardRecent | CountWidget::NotesTags | CountWidget::Reference(_)) {
                    count_revision_current(revision, self.revision, fields.count_blur)
                } else {
                    self.revision == revision
                }
            }
            (None, None) => self.revision == revision,
            _ => false,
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
        let (kind, config) = self.count_configuration(token)?;
        let fields = self.current_count_fields();
        let mount = self.mount.clone();
        let revision = self.revision;
        let disabled = disabled || self.rehosting;
        let reset_input = fields
            .filter(|fields| fields.kind == kind)
            .map(|fields| fields.input.clone());
        let panel = div()
            .id(match kind {
                CountWidget::CommandHistory => "dashboard-command-history-properties",
                CountWidget::RecentCommands | CountWidget::FrequentCommands => {
                    "dashboard-recent-commands-properties"
                }
                CountWidget::ClipboardRecent => "dashboard-clipboard-recent-properties",
                CountWidget::NotesTags => "dashboard-notes-tags-properties",
                CountWidget::Reference(_) => "dashboard-reference-properties",
            })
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
                        Button::new(match kind {
                            CountWidget::CommandHistory => "dashboard-command-history-reset",
                            CountWidget::RecentCommands | CountWidget::FrequentCommands => {
                                "dashboard-recent-commands-reset"
                            }
                            CountWidget::ClipboardRecent => "dashboard-clipboard-recent-reset",
                            CountWidget::NotesTags => "dashboard-notes-tags-reset",
                            CountWidget::Reference(_) => "dashboard-reference-reset",
                        })
                            .small()
                            .label("Reset to defaults")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.reset_count_controls_current(
                                    token,
                                    kind,
                                    &mount,
                                    revision,
                                    reset_input.as_ref(),
                                ) {
                                    view.reset_recent_commands_properties(token, kind, window, cx);
                                }
                            })),
                        cx,
                    )),
            );
        let count = match config {
            Ok(count) => count,
            Err(_) => {
                let message = match kind {
                    CountWidget::CommandHistory => {
                        "Command History settings are invalid. Reset to defaults to edit this widget."
                    }
                    CountWidget::RecentCommands | CountWidget::FrequentCommands | CountWidget::Reference(_) => {
                        "Settings are invalid. Reset to defaults to edit this widget."
                    }
                    CountWidget::NotesTags => "Notes Tags settings are invalid. Reset to defaults to edit this widget.",
                    CountWidget::ClipboardRecent => {
                        "Recent Clipboard Items settings are invalid. Reset to defaults to edit this widget."
                    }
                };
                return Some(
                    panel
                        .child(Label::new(message))
                        .into_any_element(),
                );
            }
        };
        let Some(fields) = fields.filter(|fields| fields.kind == kind) else {
            return Some(panel.into_any_element());
        };
        let count = self.jump_count_widget(
            token,
            kind,
            disabled,
            count_input(fields, kind, count, disabled, cx),
            cx,
        );
        let count_row = match kind {
            CountWidget::ClipboardRecent | CountWidget::Reference(ReferenceWidget::SnippetsFavorites) => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(Label::new("Show").text_sm())
                .child(count)
                .child(Label::new(if kind == CountWidget::ClipboardRecent { "clipboard items" } else { "favorite snippets" }).text_sm()),
            _ => div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(Label::new("Count").text_sm())
                .child(count),
        };
        let panel = panel.child(count_row);
        if matches!(kind, CountWidget::NotesTags | CountWidget::Reference(ReferenceWidget::GestureCheatSheet)) {
            let (id, label, checked) = if kind == CountWidget::NotesTags {
                let Some(Ok(config)) = self.notes_tags_config(token) else { return Some(panel.into_any_element()); };
                ("dashboard-notes-tags-show-counts", "Show counts", config.show_counts)
            } else {
                let Some((_, Ok((_, Some(show))))) = self.reference_config(token) else { return Some(panel.into_any_element()); };
                ("dashboard-gesture-cheat-sheet-show-disabled", "Show disabled", show)
            };
            let weak = cx.weak_entity();
            let mount = self.mount.clone();
            let input = fields.input.clone();
            let palette = appearance::current(cx).palette;
            let checkbox = Checkbox::new(id)
                .accessibility_label(label).checked(checked).disabled(disabled)
                .child(div().flex().items_center().gap(px(4.))
                    .child(CheckboxIndicator::new().checked(checked).size(px(16.)).rounded(px(3.))
                        .border_1().border_color(appearance::to_hsla(palette.control_border))
                        .when(checked, |indicator| indicator.bg(appearance::to_hsla(palette.accent))
                            .text_color(appearance::to_hsla(palette.primary_text)))
                        .flex().items_center().justify_center().text_xs()
                        .child(if checked { "✓" } else { "" }))
                    .child(Label::new(label).text_sm()))
                .on_change(move |value, _, window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if view.busy || view.unverified || view.rehosting || window.has_active_dialog(cx)
                            || !view.current(window, cx) || view.selected != Some(token)
                            || !view.mount_is_current(&mount)
                            || !view.current_count_fields().is_some_and(|fields|
                                fields.token == token && fields.kind == kind
                                    && fields.mount.matches(&mount) && fields.input == input
                                    && count_revision_current(revision, view.revision, fields.count_blur))
                            || !view.settle_recent_commands_count(window, cx)
                        { return; }
                        let Some(draft) = view.draft.clone() else { return; };
                        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned())
                            .and_then(|mut draft| {
                                let checked = value == CheckboxState::Checked;
                                if kind == CountWidget::NotesTags {
                                    draft.set_notes_tags_property(token, NotesTagsProperty::ShowCounts(checked))
                                } else {
                                    draft.set_reference_property(token, ReferenceWidget::GestureCheatSheet, ReferenceProperty::ShowDisabled(checked))
                                }.map_err(|e| e.to_string())
                            });
                        match result {
                            Ok(true) => {
                                view.preview_pointer = None;
                                view.dirty = true;
                                let previous = view.revision;
                                view.revision = view.revision.wrapping_add(1);
                                view.rebase_unchanged_numeric_edits(previous);
                                view.status = None;
                            }
                            Ok(false) => {}
                            Err(error) => view.status = Some(error),
                        }
                        cx.notify();
                    });
                });
            let toggle = if kind == CountWidget::NotesTags {
                self.jump_notes_show_counts(token, disabled, checkbox, cx)
            } else {
                self.jump_gesture_show_disabled(token, disabled, checkbox, cx)
            };
            return Some(panel.child(toggle).into_any_element());
        }
        if kind == CountWidget::CommandHistory {
            let Some(Ok(config)) = self.command_history_config(token) else {
                return Some(panel.into_any_element());
            };
            return Some(
                panel
                    .child(self.command_history_toggle(
                        token,
                        HistoryToggle::PinnedOnly,
                        config.show_pinned_only,
                        &fields.input,
                        disabled,
                        cx,
                    ))
                    .child(self.command_history_toggle(
                        token,
                        HistoryToggle::ShowFilter,
                        config.show_filter,
                        &fields.input,
                        disabled,
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        Some(panel.into_any_element())
    }

    fn command_history_toggle(
        &self,
        token: SlotToken,
        toggle: HistoryToggle,
        checked: bool,
        input: &Entity<InputState>,
        disabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        let mount = self.mount.clone();
        let revision = self.revision;
        let input = input.clone();
        let label = toggle.label();
        let id = match toggle {
            HistoryToggle::PinnedOnly => "dashboard-command-history-show-pinned-only",
            HistoryToggle::ShowFilter => "dashboard-command-history-show-filter",
        };
        let palette = appearance::current(cx).palette;
        let checkbox = Checkbox::new(id)
            .accessibility_label(label)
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
                            .border_color(appearance::to_hsla(palette.control_border))
                            .when(checked, |indicator| {
                                indicator
                                    .bg(appearance::to_hsla(palette.accent))
                                    .text_color(appearance::to_hsla(palette.primary_text))
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_xs()
                            .child(if checked { "✓" } else { "" }),
                    )
                    .child(Label::new(label).text_sm()),
            )
            .on_change(move |value, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if view.busy
                        || view.unverified
                        || view.rehosting
                        || window.has_active_dialog(cx)
                        || !view.command_history_controls_current(
                            token, &mount, revision, &input, window, cx,
                        )
                        || !view.settle_recent_commands_count(window, cx)
                    {
                        return;
                    }
                    view.apply_command_history_property(
                        token,
                        toggle.property(value == CheckboxState::Checked),
                        cx,
                    );
                });
            });
        self.jump_command_history_toggle(token, toggle, disabled, checkbox, cx)
    }
}

impl Editor {
    fn reset_count_property(&mut self, token: SlotToken, kind: CountWidget, cx: &mut Context<Self>) -> bool {
        if kind == CountWidget::ClipboardRecent {
            return self.change_clipboard_recent_property(
                token,
                ClipboardRecentProperty::Reset,
                cx,
            );
        }
        let Some(draft) = self.draft.clone() else { return false; };
        let result = draft.lock().map_err(|_| "Dashboard draft unavailable".to_owned()).and_then(|mut draft| {
            match kind {
                CountWidget::CommandHistory => draft.set_command_history_property(token, CommandHistoryProperty::Reset),
                CountWidget::RecentCommands => draft.set_recent_commands_property(token, RecentCommandsProperty::Reset),
                CountWidget::FrequentCommands => draft.set_frequent_commands_property(token, FrequentCommandsProperty::Reset),
                CountWidget::NotesTags => draft.set_notes_tags_property(token, NotesTagsProperty::Reset),
                CountWidget::Reference(widget) => draft.set_reference_property(token, widget, ReferenceProperty::Reset),
                CountWidget::ClipboardRecent => unreachable!(),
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
                .aria_label(kind.count_accessibility_label())
                .small()
                .px(px(5.))
                .text_align(gpui::TextAlign::Center)
                .readonly(disabled),
            px(28.),
        ))
        .child(capture)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        CommandHistoryProperty, CountWidget, DashboardDraft, HistoryToggle, InputEvent,
        clipboard_recent_config_for_slot, count_blur_revision, count_revision_current,
        history_config_for_slot,
    };

    #[test]
    fn command_history_config_leaves_recent_and_frequent_commands_to_their_own_panels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = serde_json::json!({"slots":[
            {"widget":"recent_commands","row":0,"col":0,"settings":{"count":3}},
            {"widget":"frequent_commands","row":1,"col":0,"settings":{"count":7}},
            {"widget":"command_history","row":2,"col":0,"settings":[1,2]},
            {"widget":"command_history","row":3,"col":0,"settings":{"count":9}}
        ]});
        std::fs::write(&path, original.to_string()).unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let config = |index: usize| history_config_for_slot(&draft, draft.slots()[index].token);
        assert!(config(0).is_none());
        assert!(config(1).is_none());
        assert!(matches!(config(2), Some(Err(_))));
        assert_eq!(config(3).unwrap().unwrap().count, 9);
    }

    #[test]
    fn command_history_checkbox_accepts_only_its_count_blur_before_dispatch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let original = serde_json::json!({"slots":[{"widget":"command_history","row":0,"col":0}]});
        std::fs::write(&path, original.to_string()).unwrap();
        for toggle in [HistoryToggle::PinnedOnly, HistoryToggle::ShowFilter] {
            let mut draft = DashboardDraft::load(&path).unwrap();
            let token = draft.slots()[0].token;
            let initial = draft.command_history_config(token).unwrap();
            let checked = match toggle {
                HistoryToggle::PinnedOnly => initial.show_pinned_only,
                HistoryToggle::ShowFilter => initial.show_filter,
            };
            let rendered = 5;
            assert!(count_revision_current(rendered, rendered, None));

            // Count blur commits before dispatch of the already rendered checkbox.
            let count = if initial.count == 17 { 18 } else { 17 };
            assert!(
                draft
                    .set_command_history_property(token, CommandHistoryProperty::Count(count))
                    .unwrap()
            );
            let current = rendered + 1;
            let kind = CountWidget::CommandHistory;
            let blur = count_blur_revision(kind, &InputEvent::Blur, rendered, current);
            let enter = InputEvent::PressEnter { secondary: false, shift: false };
            assert_eq!(count_blur_revision(kind, &enter, rendered, current), None);
            assert!(!count_revision_current(rendered, current, None));
            assert!(!count_revision_current(rendered - 1, current, blur));
            assert!(count_revision_current(rendered, current, blur));
            assert!(
                draft
                    .set_command_history_property(token, toggle.property(!checked))
                    .unwrap()
            );
            let config = draft.command_history_config(token).unwrap();
            assert_eq!(config.count, count);
            match toggle {
                HistoryToggle::PinnedOnly => assert_eq!(config.show_pinned_only, !checked),
                HistoryToggle::ShowFilter => assert_eq!(config.show_filter, !checked),
            }
            assert!(!count_revision_current(rendered, current + 1, blur));
        }
    }

    #[test]
    fn clipboard_recent_reset_accepts_only_its_own_count_blur_revision() {
        let kind = CountWidget::ClipboardRecent;
        let rendered = 7;
        let current = rendered + 1;
        let blur = count_blur_revision(kind, &InputEvent::Blur, rendered, current);
        assert_eq!(blur, Some((rendered, current)));
        assert!(count_revision_current(rendered, current, blur));
        assert!(!count_revision_current(rendered - 1, current, blur));
        assert!(!count_revision_current(rendered, current + 1, blur));
        assert_eq!(
            count_blur_revision(
                kind,
                &InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                },
                rendered,
                current,
            ),
            None
        );
        assert_eq!(
            count_blur_revision(
                CountWidget::RecentCommands,
                &InputEvent::Blur,
                rendered,
                current,
            ),
            None
        );
    }

    #[test]
    fn clipboard_recent_config_uses_the_stock_default_and_stays_on_its_own_slot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let source = br#"{"slots":[
            {"widget":"clipboard_recent","row":0,"col":0},
            {"widget":"clipboard_recent","row":1,"col":0,"settings":{"count":12}},
            {"widget":"clipboard_snippets","row":2,"col":0,"settings":{"clipboard_count":4}},
            {"widget":"clipboard_recent","row":3,"col":0,"settings":{"count":"invalid"}},
            {"widget":"clipboard_recent","row":4,"col":0,"settings":{"count":6,"count":6}}
        ]}"#;
        std::fs::write(&path, source).unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let config = |index: usize| {
            clipboard_recent_config_for_slot(&draft, draft.slots()[index].token)
        };
        assert_eq!(config(0).unwrap().unwrap().count, 6);
        assert_eq!(config(1).unwrap().unwrap().count, 12);
        assert!(config(2).is_none());
        assert!(config(3).unwrap().is_err());
        assert!(config(4).unwrap().is_err());
    }
}
