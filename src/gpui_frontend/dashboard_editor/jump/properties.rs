//! Property renderers run during layout. Their weak draft lease registers only
//! mounted controls in the same frame as the toolbar and token-ordered slots.
use super::*;
use multi_launcher::dashboard::checked_editor::reference_properties::ReferenceWidget;
use calendar_properties::CalendarControl;
use clipboard_snippets_properties::Count as ClipboardCount;
use recent_commands_properties::{CountWidget, HistoryToggle};
mod pinned;
mod quick_tools;
mod recent_notes;
mod tempfiles;
mod scratchpad;
mod monitor;
mod plugin_home;
pub(in crate::gpui_frontend::dashboard_editor) use plugin_home::PluginHomeControl;
mod notes_display;
mod media;
mod system;
mod todo_focus;
mod pinned_results;
mod query_list;
pub(in crate::gpui_frontend::dashboard_editor) use query_list::{QueryListBindings, QueryListControl};
mod todo;
mod weather;
pub(in crate::gpui_frontend::dashboard_editor) use pinned::PinnedControl;
pub(in crate::gpui_frontend::dashboard_editor) use quick_tools::{QuickBindings, QuickControl};
pub(in crate::gpui_frontend::dashboard_editor) use recent_notes::NotesControl;
pub(in crate::gpui_frontend::dashboard_editor) use tempfiles::TempfilesControl;
pub(in crate::gpui_frontend::dashboard_editor) use scratchpad::ScratchpadControl;
pub(in crate::gpui_frontend::dashboard_editor) use monitor::{MonitorBindings, MonitorControl};
pub(in crate::gpui_frontend::dashboard_editor) use notes_display::NotesDisplayControl;
pub(in crate::gpui_frontend::dashboard_editor) use media::MediaControl;
pub(in crate::gpui_frontend::dashboard_editor) use todo_focus::TodoFocusControl;
pub(in crate::gpui_frontend::dashboard_editor) use pinned_results::{PinnedResultsBindings, PinnedResultsControl};
pub(in crate::gpui_frontend::dashboard_editor) use todo::{TodoBindings, TodoControl};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    TimerCount,
    Recent,
    WidgetCount(CountWidget),
    HistoryToggle(HistoryToggle),
    NotesShowCounts,
    GestureShowDisabled,
    Clipboard(ClipboardCount),
    ShowSystem,
    Reset,
}

impl Property {
    const ALL: [Self; 18] = [
        Self::TimerCount,
        Self::Recent,
        Self::WidgetCount(CountWidget::CommandHistory),
        Self::HistoryToggle(HistoryToggle::PinnedOnly),
        Self::HistoryToggle(HistoryToggle::ShowFilter),
        Self::WidgetCount(CountWidget::RecentCommands),
        Self::WidgetCount(CountWidget::FrequentCommands),
        Self::WidgetCount(CountWidget::ClipboardRecent),
        Self::WidgetCount(CountWidget::NotesTags),
        Self::NotesShowCounts,
        Self::WidgetCount(CountWidget::Reference(ReferenceWidget::GestureRecent)),
        Self::WidgetCount(CountWidget::Reference(ReferenceWidget::GestureCheatSheet)),
        Self::GestureShowDisabled,
        Self::WidgetCount(CountWidget::Reference(ReferenceWidget::SnippetsFavorites)),
        Self::Clipboard(ClipboardCount::Clipboard),
        Self::Clipboard(ClipboardCount::Snippets),
        Self::ShowSystem,
        Self::Reset,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Counts<T> {
    Timers(T),
    Single(CountWidget, T),
    Clipboard([T; 2]),
}

impl<T> Counts<T> {
    fn map<U>(self, map: impl Fn(T) -> U) -> Counts<U> {
        match self {
            Self::Timers(input) => Counts::Timers(map(input)),
            Self::Single(kind, input) => Counts::Single(kind, map(input)),
            Self::Clipboard(inputs) => Counts::Clipboard(inputs.map(map)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Owner {
    token: SlotToken,
    widget: String,
    count: Option<Counts<EntityId>>,
    quick: Option<quick_tools_properties::JumpIdentity>,
}

impl Owner {
    fn inputs<'a>(
        editor: &'a Editor,
        token: SlotToken,
        widget: &str,
    ) -> Option<Counts<&'a Entity<InputState>>> {
        match widget {
            "timers" if editor.timers_config(token)?.is_ok() => {
                Some(Counts::Timers(&editor.current_timers_fields()?.input))
            }
            "command_history" | "recent_commands" | "frequent_commands" | "clipboard_recent" | "notes_tags"
            | "gesture_recent" | "gesture_cheat_sheet" | "snippets_favorites" => {
                let fields = editor.current_count_fields()?;
                (fields.kind.widget_name() == widget)
                    .then_some(Counts::Single(fields.kind, &fields.input))
            }
            "clipboard_snippets" if editor.clipboard_snippets_config(token)?.is_ok() => {
                Some(Counts::Clipboard(
                    editor
                        .current_clipboard_snippets_fields()?
                        .inputs
                        .each_ref(),
                ))
            }
            _ => None,
        }
    }

    fn current(editor: &Editor) -> Option<Self> {
        let token = editor.selected?;
        let widget = {
            let draft = editor.draft.as_ref()?.try_lock().ok()?;
            draft
                .slots()
                .iter()
                .find(|slot| slot.token == token)?
                .slot
                .widget
                .clone()
        };
        let count = Self::inputs(editor, token, &widget)
            .map(|fields| fields.map(|input| input.entity_id()));
        let quick = (widget == "quick_tools")
            .then(|| editor.quick_tools_jump_identity())
            .flatten();
        Some(Self {
            token,
            widget,
            count,
            quick,
        })
    }

    fn allows(&self, scope: Scope, property: Property) -> bool {
        scope.loaded
            && !scope.blocked
            && !scope.unverified
            && scope.selected == Some(self.token)
            && match (property, &self.count) {
                (Property::Reset, _) => true,
                (Property::TimerCount | Property::Recent, Some(Counts::Timers(_))) => {
                    self.widget == "timers"
                }
                (Property::WidgetCount(kind), Some(Counts::Single(current, _))) => {
                    kind == *current && self.widget == kind.widget_name()
                }
                (Property::NotesShowCounts, Some(Counts::Single(CountWidget::NotesTags, _))) => self.widget == "notes_tags",
                (Property::GestureShowDisabled, Some(Counts::Single(CountWidget::Reference(ReferenceWidget::GestureCheatSheet), _))) => self.widget == "gesture_cheat_sheet",
                (
                    Property::HistoryToggle(_),
                    Some(Counts::Single(CountWidget::CommandHistory, _)),
                ) => self.widget == "command_history",
                (Property::Clipboard(_) | Property::ShowSystem, Some(Counts::Clipboard(_))) => {
                    self.widget == "clipboard_snippets"
                }
                _ => false,
            }
    }

    fn spec(&self, property: Property) -> (String, &'static str, TargetKind, u64) {
        let token = self.token;
        match property {
            Property::TimerCount => (
                format!("slot/{token:?}/widget/timers/count"),
                "Timer count",
                TargetKind::Slider,
                1,
            ),
            Property::Recent => (
                format!("slot/{token:?}/widget/timers/show-completed-recently"),
                "Show recent completions",
                TargetKind::Checkbox,
                2,
            ),
            Property::WidgetCount(kind) => {
                let (path, label) = match kind {
                    CountWidget::CommandHistory => ("count", "History item count"),
                    CountWidget::RecentCommands => {
                        ("recent-commands/count", "Recent command count")
                    }
                    CountWidget::FrequentCommands => ("count", "Command count"),
                    CountWidget::ClipboardRecent => ("count", "Clipboard item count"),
                    CountWidget::NotesTags => ("count", "Tag count"),
                    CountWidget::Reference(widget) => (
                        if widget == ReferenceWidget::SnippetsFavorites { "snippets-favorites/count" } else { "count" },
                        reference_properties::count_label(widget),
                    ),
                };
                (
                    format!("slot/{token:?}/widget/{}/{path}", kind.widget_name()),
                    label,
                    TargetKind::Slider,
                    1,
                )
            }
            Property::NotesShowCounts => (
                format!("slot/{token:?}/widget/notes_tags/show-counts"),
                "Show counts", TargetKind::Checkbox, 2,
            ),
            Property::GestureShowDisabled => (
                format!("slot/{token:?}/widget/gesture_cheat_sheet/show-disabled"),
                "Show disabled", TargetKind::Checkbox, 2,
            ),
            Property::HistoryToggle(toggle) => {
                let (path, label) = match toggle {
                    HistoryToggle::PinnedOnly => ("show-pinned-only", "Show pinned only"),
                    HistoryToggle::ShowFilter => ("show-filter", "Show filter"),
                };
                (
                    format!("slot/{token:?}/widget/command_history/{path}"),
                    label,
                    TargetKind::Checkbox,
                    toggle.index() as u64 + 2,
                )
            }
            Property::Clipboard(count) => {
                let (path, label, order) = match count {
                    ClipboardCount::Clipboard => ("clipboard-count", "Clipboard item count", 1),
                    ClipboardCount::Snippets => ("snippet-count", "Snippet count", 2),
                };
                (
                    format!("slot/{token:?}/widget/clipboard_snippets/{path}"),
                    label,
                    TargetKind::Slider,
                    order,
                )
            }
            // Stock's third widget target ties Columns and follows its shorter semantic path.
            Property::ShowSystem => (
                format!("slot/{token:?}/widget/clipboard_snippets/show-system"),
                "Show system snapshot",
                TargetKind::Checkbox,
                Control::Columns.order() + 1,
            ),
            Property::Reset => (
                format!("slot/{token:?}/reset-settings"),
                "Reset widget settings",
                TargetKind::Button,
                u64::MAX,
            ),
        }
    }

    fn selected(
        &self,
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<Property> {
        if frame.generation != core.generation || !frame.has_target(id) {
            return None;
        }
        Property::ALL
            .into_iter()
            .find(|&property| self.allows(scope, property) && core.id(self.spec(property).0) == *id)
    }
}

/// Stock merges two independent counters and breaks ties by the length-prefixed
/// semantic path. Leave the editor's target identities and slot decoding intact.
struct Orders {
    properties: Vec<u64>,
    reset: u64,
}

impl Orders {
    fn new(scope: Scope, slots: &slots::SlotRows, widget: &str) -> Option<Self> {
        let mut parents = Control::ALL
            .into_iter()
            .filter(|&role| role != Control::FreeSlot || role.allowed(scope))
            .map(|role| (role.order(), role.spec().0.to_owned()))
            .collect::<Vec<_>>();
        let selected = slots.append_property_order(scope, &mut parents)?;
        let reset = parents.last()?.0 + Control::ORDER_STRIDE;
        parents.push((reset, format!("slot/{selected}/reset-settings")));
        let prefix = format!("slot/{selected}/widget/{widget}");
        let namespace = format!("{}:{prefix}", prefix.len());
        let properties = parents
            .into_iter()
            .map(|(order, name)| {
                if format!("{}:{name}", name.len()) < namespace {
                    order + 1
                } else {
                    order.saturating_sub(1)
                }
            })
            .collect();
        Some(Self { properties, reset })
    }

    fn at(&self, index: usize) -> u64 {
        self.properties
            .get(index)
            .copied()
            .unwrap_or_else(|| self.reset + 2 + index as u64)
    }
}

struct Target {
    name: String,
    label: &'static str,
    kind: TargetKind,
    order: u64,
    focus: FocusHandle,
}

struct RowTargets<C> {
    rows: HashMap<C, Target>,
    pub(super) reset_order: u64,
}

impl<C> RowTargets<C> {
    pub(super) fn action_focused(&self, window: &Window) -> bool {
        self.rows.values().any(|target| {
            matches!(
                target.kind,
                TargetKind::Button | TargetKind::Checkbox | TargetKind::ComboBox
            ) && target.focus.is_focused(window)
        })
    }

    pub(super) fn resolve(
        &self,
        core: &scoped_jump::ScopedJump,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<FocusHandle> {
        if frame.generation != core.generation {
            return None;
        }
        let order = frame.target_geometry(id)?.metadata.visual_order();
        self.rows
            .values()
            .find(|target| target.order == order && core.id(target.name.clone()) == *id)
            .map(|target| target.focus.clone())
    }
}

pub(in crate::gpui_frontend::dashboard_editor) struct RowBindings<'a, C> {
    core: &'a scoped_jump::ScopedJump,
    targets: Option<&'a RowTargets<C>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl<C: Eq + std::hash::Hash> RowBindings<'_, C> {
    pub(in crate::gpui_frontend::dashboard_editor) fn field(
        &self,
        role: C,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        self.wrap(target, element, cx)
    }

    fn wrap(&self, target: &Target, element: impl IntoElement, cx: &App) -> AnyElement {
        self.core.wrap(
            element,
            target.name.clone(),
            target.label,
            target.kind,
            target.order,
            self.draft.clone(),
            cx,
        )
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn button(
        &self,
        role: C,
        button: Button,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|t| t.rows.get(&role)) else {
            return button.into_any_element();
        };
        let button = button
            .track_focus(&target.focus)
            .tab_stop(true)
            .min_w(px(34.))
            .min_h(px(28.));
        self.wrap(target, button, cx)
    }
}

pub(super) struct PropertyTargets {
    owner: Owner,
    count: Option<Counts<FocusHandle>>,
    toggle: FocusHandle,
    history_toggles: Option<[FocusHandle; 2]>,
    quick: Option<RowTargets<QuickControl>>,
    pinned: Option<pinned::Targets>,
    todo: Option<todo::Targets>,
    calendar: Option<([EntityId; 3], RowTargets<CalendarControl>)>,
    notes: Option<recent_notes::Targets>,
    tempfiles: Option<tempfiles::Targets>,
    scratchpad: Option<scratchpad::Targets>,
    monitor: Option<monitor::Targets>,
    plugin_home: Option<plugin_home::Targets>,
    notes_display: Option<notes_display::Targets>,
    media: Option<media::Targets>,
    system: Option<system::Targets>,
    todo_focus: Option<todo_focus::Targets>,
    pinned_results: Option<pinned_results::Targets>,
    query_list: Option<query_list::Targets>,
    weather: Option<weather::Targets>,
    reset: FocusHandle,
    draft: std::rc::Weak<RefCell<JumpGeometryDraft>>,
}

impl PropertyTargets {
    pub(super) fn new(editor: &Editor, cx: &mut Context<Editor>) -> Option<Self> {
        let owner = Owner::current(editor)?;
        let count = Owner::inputs(editor, owner.token, &owner.widget)
            .map(|fields| fields.map(|input| input.focus_handle(cx)));
        let quick = owner
            .quick
            .as_ref()
            .and_then(|identity| RowTargets::quick_tools(editor, identity, cx));
        let pinned = pinned::Targets::new(editor, &owner, cx);
        let todo = todo::Targets::new(editor, &owner, cx);
        let calendar = editor.calendar_targets(&owner, cx);
        let notes = recent_notes::Targets::new(editor, &owner, cx);
        let tempfiles = tempfiles::Targets::new(editor, &owner, cx);
        let scratchpad = scratchpad::Targets::new(editor, &owner, cx);
        let monitor = monitor::Targets::new(editor, &owner, cx);
        let plugin_home = plugin_home::Targets::new(editor, &owner, cx);
        let notes_display = notes_display::Targets::new(editor, &owner, cx);
        let media = media::Targets::new(editor, &owner, cx);
        let system = system::Targets::new(editor, &owner, cx);
        let todo_focus = todo_focus::Targets::new(editor, &owner, cx);
        let pinned_results = pinned_results::Targets::new(editor, &owner, cx);
        let query_list = query_list::Targets::new(editor, &owner, cx);
        let weather = weather::Targets::new(editor, &owner, cx);
        let history_toggles = match owner.count.as_ref() {
            Some(Counts::Single(CountWidget::CommandHistory, _))
                if owner.widget == "command_history" =>
            {
                Some([cx.focus_handle(), cx.focus_handle()])
            }
            _ => None,
        };
        let retained = editor.jump.properties.as_ref().filter(|previous| {
            previous.owner.token == owner.token && previous.owner.widget == owner.widget
        });
        Some(Self {
            owner,
            count,
            quick,
            history_toggles,
            pinned,
            todo,
            calendar,
            notes,
            tempfiles,
            scratchpad,
            monitor,
            plugin_home,
            notes_display,
            media,
            system,
            todo_focus,
            pinned_results,
            query_list,
            weather,
            toggle: cx.focus_handle(),
            reset: retained
                .map(|p| p.reset.clone())
                .unwrap_or_else(|| cx.focus_handle()),
            draft: Default::default(),
        })
    }

    pub(super) fn has_row_controls(&self) -> bool {
        self.owner.quick.is_some()
            || self.pinned.is_some()
            || self.todo.is_some()
            || self.calendar.is_some()
            || self.notes.is_some()
            || self.tempfiles.is_some()
            || self.scratchpad.is_some()
            || self.monitor.is_some()
            || self.plugin_home.is_some()
            || self.notes_display.is_some()
            || self.media.is_some()
            || self.system.is_some()
            || self.todo_focus.is_some()
            || self.pinned_results.is_some()
            || self.query_list.is_some()
            || self.weather.is_some()
    }

    pub(super) fn bind(&mut self, draft: Option<&Rc<RefCell<JumpGeometryDraft>>>) {
        self.draft = draft.map(Rc::downgrade).unwrap_or_default();
    }

    pub(super) fn resolve(
        &self,
        core: &scoped_jump::ScopedJump,
        scope: Scope,
        frame: &JumpGeometryFrame,
        id: &TargetId,
    ) -> Option<FocusHandle> {
        if self.owner.allows(scope, Property::Reset)
            && let Some(focus) = self
                .quick
                .as_ref()
                .and_then(|quick| quick.resolve(core, frame, id))
                .or_else(|| self.calendar.as_ref()?.1.resolve(core, frame, id))
                .or_else(|| {
                    self.pinned
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
                .or_else(|| {
                    self.todo
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
                .or_else(|| {
                    self.notes
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
                .or_else(|| {
                    self.tempfiles
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
                .or_else(|| self.scratchpad.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| self.monitor.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| self.plugin_home.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| self.notes_display.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| self.media.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| self.system.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| self.todo_focus.as_ref()?.controls.resolve(core, frame, id))
                .or_else(|| {
                    self.pinned_results
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
                .or_else(|| {
                    self.query_list
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
                .or_else(|| {
                    self.weather
                        .as_ref()
                        .and_then(|p| p.controls.resolve(core, frame, id))
                })
        {
            return Some(focus);
        }
        match (self.owner.selected(core, scope, frame, id)?, &self.count) {
            (Property::TimerCount, Some(Counts::Timers(input)))
            | (Property::WidgetCount(_), Some(Counts::Single(_, input))) => Some(input.clone()),
            (Property::Clipboard(count), Some(Counts::Clipboard(inputs))) => {
                Some(inputs[count as usize].clone())
            }
            (Property::HistoryToggle(toggle), _) => self
                .history_toggles
                .as_ref()
                .map(|targets| targets[toggle.index()].clone()),
            (Property::Recent | Property::ShowSystem | Property::NotesShowCounts | Property::GestureShowDisabled, _) => Some(self.toggle.clone()),
            (Property::Reset, _) => Some(self.reset.clone()),
            _ => None,
        }
    }

    pub(super) fn action_focused(&self, window: &Window) -> bool {
        self.reset.is_focused(window)
            || self.toggle.is_focused(window)
            || self
                .history_toggles
                .as_ref()
                .is_some_and(|targets| targets.iter().any(|target| target.is_focused(window)))
            || self.calendar.as_ref().is_some_and(|(_, rows)| rows.action_focused(window))
            || self
                .weather
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .notes
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .tempfiles
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .scratchpad
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .monitor
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .plugin_home
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .notes_display
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .media
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .system
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .todo_focus
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .pinned_results
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .query_list
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .todo
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .pinned
                .as_ref()
                .is_some_and(|p| p.controls.action_focused(window))
            || self
                .quick
                .as_ref()
                .is_some_and(|quick| quick.action_focused(window))
    }
}

impl Editor {
    pub(super) fn property_frame_current(&self, cx: &App) -> bool {
        self.property_targets_current()
            && self.calendar_targets_current()
            && self.pinned_targets_current(cx)
            && self.todo_targets_current()
            && self.notes_targets_current()
            && self.tempfiles_targets_current()
            && self.scratchpad_targets_current()
            && self.monitor_targets_current()
            && self.plugin_home_targets_current(cx)
            && self.notes_display_targets_current()
            && self.media_targets_current()
            && self.system_targets_current()
            && self.todo_focus_targets_current()
            && self.pinned_results_targets_current(cx)
            && self.query_list_targets_current()
            && self.weather_targets_current(cx)
    }

    fn calendar_targets(
        &self,
        owner: &Owner,
        cx: &App,
    ) -> Option<([EntityId; 3], RowTargets<CalendarControl>)> {
        if owner.widget != "calendar" {
            return None;
        }
        let fields = self.current_calendar_fields().filter(|fields| fields.valid)?;
        let orders = Orders::new(self.jump.scope?, &self.jump.slots, "calendar")?;
        let rows = CalendarControl::ALL.into_iter().enumerate().map(|(position, role)| {
            let (path, label, kind) = role.spec();
            (role, Target {
                name: format!("slot/{:?}/widget/calendar/{path}", fields.token),
                label,
                kind,
                order: orders.at(position),
                focus: fields.focus(role, cx),
            })
        }).collect();
        Some((fields.identity(), RowTargets { rows, reset_order: orders.reset }))
    }

    fn calendar_targets_current(&self) -> bool {
        self.jump.properties.as_ref().is_none_or(|p| {
            p.owner.widget != "calendar" || p.calendar.as_ref().map(|(ids, _)| *ids)
                == self.current_calendar_fields().filter(|fields| fields.valid).map(|fields| fields.identity())
        })
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn calendar_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> RowBindings<'_, CalendarControl> {
        let bindings = self.property_target(token, "calendar", Property::Reset, disabled)
            .filter(|_| self.calendar_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings.and_then(|p| p.calendar.as_ref()).map(|(_, rows)| rows),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }

    fn property_targets_current(&self) -> bool {
        self.jump.properties.as_ref().map(|p| &p.owner) == Owner::current(self).as_ref()
    }

    fn property_target(
        &self,
        token: SlotToken,
        widget: &str,
        property: Property,
        disabled: bool,
    ) -> Option<&PropertyTargets> {
        let targets = self.jump.properties.as_ref()?;
        let scope = self.jump.scope?;
        (!disabled
            && self.mount_is_current(&self.jump.mount)
            && scope.revision == self.revision
            && self.selected == Some(token)
            && targets.owner.token == token
            && targets.owner.widget == widget
            && targets.owner.allows(scope, property)
            && self.property_targets_current())
        .then_some(targets)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_reset(
        &self,
        token: SlotToken,
        widget: &str,
        disabled: bool,
        button: Button,
        cx: &App,
    ) -> AnyElement {
        let Some(targets) = self.property_target(token, widget, Property::Reset, disabled) else {
            return button.into_any_element();
        };
        self.jump.wrap_property(
            targets,
            Property::Reset,
            button.track_focus(&targets.reset).tab_stop(true),
            cx,
        )
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_timer_count(
        &self,
        token: SlotToken,
        disabled: bool,
        input: AnyElement,
        cx: &App,
    ) -> AnyElement {
        self.jump_numeric_property(token, "timers", Property::TimerCount, disabled, input, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_count_widget(
        &self,
        token: SlotToken,
        kind: CountWidget,
        disabled: bool,
        input: AnyElement,
        cx: &App,
    ) -> AnyElement {
        self.jump_numeric_property(
            token,
            kind.widget_name(),
            Property::WidgetCount(kind),
            disabled,
            input,
            cx,
        )
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_clipboard_count(
        &self,
        token: SlotToken,
        count: ClipboardCount,
        disabled: bool,
        input: AnyElement,
        cx: &App,
    ) -> AnyElement {
        self.jump_numeric_property(
            token,
            "clipboard_snippets",
            Property::Clipboard(count),
            disabled,
            input,
            cx,
        )
    }

    fn jump_numeric_property(
        &self,
        token: SlotToken,
        widget: &str,
        property: Property,
        disabled: bool,
        input: AnyElement,
        cx: &App,
    ) -> AnyElement {
        let Some(targets) = self.property_target(token, widget, property, disabled) else {
            return input;
        };
        self.jump.wrap_property(targets, property, input, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_notes_show_counts(
        &self, token: SlotToken, disabled: bool, checkbox: Checkbox, cx: &App,
    ) -> AnyElement {
        self.jump_property_toggle(token, "notes_tags", Property::NotesShowCounts, disabled, checkbox, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_gesture_show_disabled(
        &self, token: SlotToken, disabled: bool, checkbox: Checkbox, cx: &App,
    ) -> AnyElement {
        self.jump_property_toggle(token, "gesture_cheat_sheet", Property::GestureShowDisabled, disabled, checkbox, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_timer_recent(
        &self,
        token: SlotToken,
        disabled: bool,
        checkbox: Checkbox,
        cx: &App,
    ) -> AnyElement {
        self.jump_property_toggle(token, "timers", Property::Recent, disabled, checkbox, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_clipboard_system(
        &self,
        token: SlotToken,
        disabled: bool,
        checkbox: Checkbox,
        cx: &App,
    ) -> AnyElement {
        self.jump_property_toggle(
            token,
            "clipboard_snippets",
            Property::ShowSystem,
            disabled,
            checkbox,
            cx,
        )
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn jump_command_history_toggle(
        &self,
        token: SlotToken,
        toggle: HistoryToggle,
        disabled: bool,
        checkbox: Checkbox,
        cx: &App,
    ) -> AnyElement {
        let property = Property::HistoryToggle(toggle);
        let Some(targets) = self.property_target(token, "command_history", property, disabled)
        else {
            return checkbox.into_any_element();
        };
        let Some(focus) = targets
            .history_toggles
            .as_ref()
            .map(|targets| &targets[toggle.index()])
        else {
            return checkbox.into_any_element();
        };
        let checkbox = checkbox
            .track_focus(focus)
            .tab_stop(true)
            .min_h(px(26.));
        div()
            .flex()
            .child(self.jump.wrap_property(targets, property, checkbox, cx))
            .into_any_element()
    }

    fn jump_property_toggle(
        &self,
        token: SlotToken,
        widget: &str,
        property: Property,
        disabled: bool,
        checkbox: Checkbox,
        cx: &App,
    ) -> AnyElement {
        let Some(targets) = self.property_target(token, widget, property, disabled) else {
            return checkbox.into_any_element();
        };
        let checkbox = checkbox
            .track_focus(&targets.toggle)
            .tab_stop(true)
            .min_h(px(26.));
        div()
            .flex()
            .child(self.jump.wrap_property(targets, property, checkbox, cx))
            .into_any_element()
    }
}

impl ToolbarJump {
    fn wrap_property(
        &self,
        targets: &PropertyTargets,
        property: Property,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let (name, label, kind, mut order) = targets.owner.spec(property);
        if property == Property::Reset
            && let Some(quick) = &targets.quick
        {
            order = quick.reset_order;
        } else if property == Property::Reset
            && let Some(pinned) = &targets.pinned
        {
            order = pinned.controls.reset_order;
        } else if property == Property::Reset
            && let Some((_, calendar)) = &targets.calendar
        {
            order = calendar.reset_order;
        } else if property == Property::Reset
            && let Some(todo) = &targets.todo
        {
            order = todo.controls.reset_order;
        } else if property == Property::Reset
            && let Some(notes) = &targets.notes
        {
            order = notes.controls.reset_order;
        } else if property == Property::Reset
            && let Some(tempfiles) = &targets.tempfiles
        {
            order = tempfiles.controls.reset_order;
        } else if property == Property::Reset
            && let Some(scratchpad) = &targets.scratchpad
        {
            order = scratchpad.controls.reset_order;
        } else if property == Property::Reset
            && let Some(monitor) = &targets.monitor
        {
            order = monitor.controls.reset_order;
        } else if property == Property::Reset
            && let Some(plugin_home) = &targets.plugin_home
        {
            order = plugin_home.controls.reset_order;
        } else if property == Property::Reset
            && let Some(notes_display) = &targets.notes_display
        {
            order = notes_display.controls.reset_order;
        } else if property == Property::Reset
            && let Some(media) = &targets.media
        {
            order = media.controls.reset_order;
        } else if property == Property::Reset
            && let Some(system) = &targets.system
        {
            order = system.controls.reset_order;
        } else if property == Property::Reset
            && let Some(todo_focus) = &targets.todo_focus
        {
            order = todo_focus.controls.reset_order;
        } else if property == Property::Reset
            && let Some(pinned_results) = &targets.pinned_results
        {
            order = pinned_results.controls.reset_order;
        } else if property == Property::Reset
            && let Some(query_list) = &targets.query_list
        {
            order = query_list.controls.reset_order;
        } else if property == Property::Reset
            && let Some(weather) = &targets.weather
        {
            order = weather.controls.reset_order;
        }
        self.core.wrap(
            element,
            name,
            label,
            kind,
            order,
            targets.draft.upgrade(),
            cx,
        )
    }
}

impl RowBindings<'_, CalendarControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn calendar_control(
        &self,
        role: CalendarControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        self.wrap(target, element, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Scope,
        slots::tests::{collapsed_counts, selected_pair},
        tests::mounted,
    };
    use super::{
        CalendarControl, ClipboardCount, CountWidget, Counts, HistoryToggle, Orders, Owner,
        Property, ReferenceWidget, reference_properties,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, clipped_jump_geometry, scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn with_properties(
        core: &ScopedJump,
        scope: Scope,
        owner: &Owner,
        frame: JumpGeometryFrame,
        height: f32,
    ) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(160.), px(height)));
        for (index, role) in std::iter::once(Property::Reset)
            .chain(
                Property::ALL
                    .into_iter()
                    .filter(|role| *role != Property::Reset),
            )
            .filter(|role| owner.allows(scope, *role))
            .enumerate()
        {
            let (name, label, kind, order) = owner.spec(role);
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, order);
            if let Some(geometry) = clipped_jump_geometry(meta, bounds, viewport) {
                draft.targets.push(geometry);
            }
        }
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn calendar_jump_uses_stock_property_order_and_omits_clipped_controls() {
        use super::super::slots::tests::collapsed_pair;
        use multi_launcher::launcher::jump_mode::TargetKind::{Checkbox, ComboBox, Slider, TextEntry};

        let mut core = mounted();
        let (scope, slots, frame) = collapsed_pair(&core, 0);
        let orders = Orders::new(scope, &slots, "calendar").unwrap();
        let roles = CalendarControl::ALL.map(CalendarControl::spec);
        assert_eq!(roles, [
            ("calendar/mode", "Calendar mode", ComboBox),
            ("calendar/default-date", "Default date", TextEntry),
            ("calendar/range-days", "Calendar range", Slider),
            ("calendar/max-items", "Calendar item limit", Slider),
            ("calendar/include-completed", "Include completed events", Checkbox),
            ("calendar/show-tags", "Show tags", Checkbox),
            ("calendar/compact", "Compact layout", Checkbox),
        ]);
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(240.), px(192.)));
        for (index, (path, label, kind)) in roles.into_iter().enumerate().rev() {
            let bounds = Bounds::new(point(px(0.), px(index as f32 * 32.)), size(px(120.), px(28.)));
            let meta = TargetMetadata::new(core.id(path), label, kind, orders.at(index));
            if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        let frame = draft.finish(
            None, &[], &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(core.controller.start(&frame));
        let hints = roles.map(|(path, _, _)| core.controller.hint_for(&core.id(path)).map(|hint| hint.as_str().to_owned()));
        assert!(hints[..6].iter().all(Option::is_some));
        assert!(hints[..6].windows(2).all(|pair| pair[0] < pair[1]));
        assert!(hints[6].is_none());
    }

    #[test]
    fn dashboard_timers_properties_interleave_after_host_with_one_reset_after_both_slots() {
        let mut core = mounted();
        let (scope, sibling, slots) = selected_pair(&core);
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "timers".into(),
            count: Some(Counts::Timers(EntityId::from(21))),
            quick: None,
        };
        let frame = with_properties(&core, scope, &owner, slots, 96.);
        assert_eq!(frame.targets.len(), 42);
        assert!(core.controller.start(&frame));
        for (name, hint) in [
            ("host/presentation".to_owned(), "A"),
            (owner.spec(Property::TimerCount).0, "B"),
            (owner.spec(Property::Recent).0, "C"),
            ("grid/rows".to_owned(), "D"),
            (format!("slot/{:?}/id", owner.token), "S"),
            (format!("slot/{sibling:?}/overflow"), "ZP"),
            (owner.spec(Property::Reset).0, "ZQ"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }
        assert!(!frame.has_target(&core.id(format!("slot/{sibling:?}/reset-settings"))));
        for role in [Property::TimerCount, Property::Recent, Property::Reset] {
            let id = core.id(owner.spec(role).0);
            assert_eq!(owner.selected(&core, scope, &frame, &id), Some(role));
            assert_eq!(owner.selected(&mounted(), scope, &frame, &id), None);
            assert_eq!(
                owner.selected(
                    &core,
                    Scope {
                        selected: Some(sibling),
                        ..scope
                    },
                    &frame,
                    &id
                ),
                None
            );
        }
    }

    #[test]
    fn reference_properties_jump_targets_belong_to_the_selected_widget() {
        let core = mounted();
        let (scope, _) = collapsed_counts(&core, 0);
        for widget in [ReferenceWidget::GestureRecent, ReferenceWidget::GestureCheatSheet, ReferenceWidget::SnippetsFavorites] {
            let kind = CountWidget::Reference(widget);
            let owner = Owner {
                token: scope.selected.unwrap(),
                widget: widget.id().into(),
                count: Some(Counts::Single(kind, EntityId::from(51))),
                quick: None,
            };
            assert!(owner.allows(scope, Property::WidgetCount(kind)));
            assert!(!owner.allows(scope, Property::WidgetCount(CountWidget::NotesTags)));
            assert_eq!(owner.allows(scope, Property::GestureShowDisabled), widget == ReferenceWidget::GestureCheatSheet);
            assert_eq!(owner.spec(Property::WidgetCount(kind)).1, reference_properties::count_label(widget));
        }
    }

    #[test]
    fn dashboard_command_counts_follow_the_host_and_reject_another_panel_or_input() {
        for (index, kind, other, path) in [
            (
                0,
                CountWidget::RecentCommands,
                CountWidget::FrequentCommands,
                "recent-commands/count",
            ),
            (
                1,
                CountWidget::FrequentCommands,
                CountWidget::RecentCommands,
                "count",
            ),
        ] {
            let mut core = mounted();
            let (scope, slots) = collapsed_counts(&core, index);
            let token = scope.selected.unwrap();
            let owner = Owner {
                token,
                widget: kind.widget_name().into(),
                count: Some(Counts::Single(kind, EntityId::from(51))),
                quick: None,
            };
            let frame = with_properties(&core, scope, &owner, slots.clone(), 64.);
            assert!(core.controller.start(&frame));
            let count = Property::WidgetCount(kind);
            let name = format!("slot/{token:?}/widget/{}/{path}", kind.widget_name());
            assert_eq!(owner.spec(count).0, name);
            for (name, hint) in [
                ("host/presentation".to_owned(), "A"),
                (name, "B"),
                ("grid/rows".to_owned(), "C"),
                ("grid/columns".to_owned(), "D"),
                (owner.spec(Property::Reset).0, "ZJ"),
            ] {
                assert_eq!(
                    core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                    hint
                );
            }
            let id = core.id(owner.spec(count).0);
            assert_eq!(owner.selected(&core, scope, &frame, &id), Some(count));
            assert!(!owner.allows(scope, Property::WidgetCount(other)));
            assert!(!owner.allows(
                Scope {
                    blocked: true,
                    ..scope
                },
                count
            ));
            assert!(!owner.allows(
                Scope {
                    unverified: true,
                    ..scope
                },
                count
            ));
            assert_eq!(owner.selected(&mounted(), scope, &frame, &id), None);
            assert_ne!(
                owner,
                Owner {
                    count: Some(Counts::Single(kind, EntityId::from(52))),
                    ..owner.clone()
                }
            );
            assert!(!with_properties(&core, scope, &owner, slots, 30.).has_target(&id));
        }
    }

    #[test]
    fn dashboard_command_history_settings_follow_stock_order_and_current_slot_inputs() {
        let mut core = mounted();
        let (scope, slots) = collapsed_counts(&core, 0);
        let token = scope.selected.unwrap();
        let owner = Owner {
            token,
            widget: "command_history".into(),
            count: Some(Counts::Single(
                CountWidget::CommandHistory,
                EntityId::from(71),
            )),
            quick: None,
        };
        let frame = with_properties(&core, scope, &owner, slots.clone(), 160.);
        assert!(core.controller.start(&frame));

        for (property, path, hint) in [
            (Property::WidgetCount(CountWidget::CommandHistory), "count", "B"),
            (
                Property::HistoryToggle(HistoryToggle::PinnedOnly),
                "show-pinned-only",
                "C",
            ),
            (
                Property::HistoryToggle(HistoryToggle::ShowFilter),
                "show-filter",
                "D",
            ),
        ] {
            let name = format!("slot/{token:?}/widget/command_history/{path}");
            let id = core.id(name.clone());
            assert_eq!(core.controller.hint_for(&id).unwrap().as_str(), hint);
            assert_eq!(owner.spec(property).0, name);
            assert_eq!(owner.selected(&core, scope, &frame, &id), Some(property));
            assert_eq!(owner.selected(&mounted(), scope, &frame, &id), None);
            assert!(!owner.allows(
                Scope {
                    selected: None,
                    ..scope
                },
                property
            ));
            assert!(!owner.allows(
                Scope {
                    unverified: true,
                    ..scope
                },
                property
            ));
        }
        for (name, hint) in [
            ("host/presentation".to_owned(), "A"),
            ("grid/rows".to_owned(), "E"),
            ("grid/columns".to_owned(), "F"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }

        let reset_only = Owner {
            count: None,
            ..owner.clone()
        };
        assert!(!reset_only.allows(
            scope,
            Property::WidgetCount(CountWidget::CommandHistory)
        ));
        for toggle in [HistoryToggle::PinnedOnly, HistoryToggle::ShowFilter] {
            assert!(!reset_only.allows(scope, Property::HistoryToggle(toggle)));
        }
        let invalid_settings_frame =
            with_properties(&core, scope, &reset_only, slots.clone(), 160.);
        assert!(
            invalid_settings_frame
                .has_target(&core.id(reset_only.spec(Property::Reset).0))
        );
        for property in [
            Property::WidgetCount(CountWidget::CommandHistory),
            Property::HistoryToggle(HistoryToggle::PinnedOnly),
            Property::HistoryToggle(HistoryToggle::ShowFilter),
        ] {
            assert!(
                !invalid_settings_frame
                    .has_target(&core.id(reset_only.spec(property).0))
            );
        }
        let wrong_widget = Owner {
            widget: "recent_commands".into(),
            ..owner
        };
        assert!(!wrong_widget.allows(
            scope,
            Property::WidgetCount(CountWidget::CommandHistory)
        ));
        assert!(!wrong_widget.allows(
            scope,
            Property::HistoryToggle(HistoryToggle::PinnedOnly)
        ));
    }

    #[test]
    fn dashboard_clipboard_recent_count_uses_its_own_checked_target_and_reset() {
        let mut core = mounted();
        let (scope, slots) = collapsed_counts(&core, 0);
        let token = scope.selected.unwrap();
        let owner = Owner {
            token,
            widget: "clipboard_recent".into(),
            count: Some(Counts::Single(
                CountWidget::ClipboardRecent,
                EntityId::from(81),
            )),
            quick: None,
        };
        let count = Property::WidgetCount(CountWidget::ClipboardRecent);
        let frame = with_properties(&core, scope, &owner, slots.clone(), 96.);
        assert!(core.controller.start(&frame));
        let count_name = format!("slot/{token:?}/widget/clipboard_recent/count");
        let count_id = core.id(count_name.clone());
        assert_eq!(
            owner.spec(count),
            (count_name.clone(), "Clipboard item count", TargetKind::Slider, 1)
        );
        assert_eq!(core.controller.hint_for(&count_id).unwrap().as_str(), "B");
        assert_eq!(owner.selected(&core, scope, &frame, &count_id), Some(count));
        assert_eq!(
            owner.selected(
                &mounted(),
                scope,
                &frame,
                &count_id,
            ),
            None
        );
        assert!(!owner.allows(scope, Property::WidgetCount(CountWidget::RecentCommands)));
        assert!(!owner.allows(
            Scope {
                selected: None,
                ..scope
            },
            count
        ));
        for (name, hint) in [
            ("host/presentation".to_owned(), "A"),
            (count_name, "B"),
            ("grid/rows".to_owned(), "C"),
            ("grid/columns".to_owned(), "D"),
            (owner.spec(Property::Reset).0, "ZJ"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }

        let reset_only = Owner {
            count: None,
            ..owner.clone()
        };
        // A malformed or duplicate-key settings object cannot supply a checked count input.
        let invalid_settings = with_properties(&core, scope, &reset_only, slots.clone(), 96.);
        assert!(invalid_settings.has_target(&core.id(reset_only.spec(Property::Reset).0)));
        assert!(!invalid_settings.has_target(&core.id(reset_only.spec(count).0)));
        assert!(!with_properties(&core, scope, &owner, slots, 30.).has_target(&count_id));
        assert_ne!(
            owner,
            Owner {
                count: Some(Counts::Single(
                    CountWidget::ClipboardRecent,
                    EntityId::from(82),
                )),
                ..owner.clone()
            }
        );
    }

    #[test]
    fn dashboard_clipboard_counts_precede_grid_and_show_system_follows_columns() {
        let mut core = mounted();
        let (scope, slots) = collapsed_counts(&core, 2);
        let token = scope.selected.unwrap();
        let owner = Owner {
            token,
            widget: "clipboard_snippets".into(),
            count: Some(Counts::Clipboard([EntityId::from(61), EntityId::from(62)])),
            quick: None,
        };
        let frame = with_properties(&core, scope, &owner, slots.clone(), 128.);
        assert!(core.controller.start(&frame));
        for (property, path, hint) in [
            (
                Property::Clipboard(ClipboardCount::Clipboard),
                "clipboard-count",
                "B",
            ),
            (
                Property::Clipboard(ClipboardCount::Snippets),
                "snippet-count",
                "C",
            ),
            (Property::ShowSystem, "show-system", "F"),
        ] {
            let id = core.id(format!("slot/{token:?}/widget/clipboard_snippets/{path}"));
            assert_eq!(core.controller.hint_for(&id).unwrap().as_str(), hint);
            assert_eq!(owner.selected(&core, scope, &frame, &id), Some(property));
            assert_eq!(owner.selected(&mounted(), scope, &frame, &id), None);
            assert!(!owner.allows(
                Scope {
                    selected: None,
                    ..scope
                },
                property
            ));
            assert!(!owner.allows(
                Scope {
                    unverified: true,
                    ..scope
                },
                property
            ));
        }
        for (name, hint) in [
            ("grid/rows".to_owned(), "D"),
            ("grid/columns".to_owned(), "E"),
            (owner.spec(Property::Reset).0, "ZL"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                hint
            );
        }
        let clipped = with_properties(&core, scope, &owner, slots, 96.);
        assert!(!clipped.has_target(&core.id(owner.spec(Property::ShowSystem).0)));
        assert!(
            clipped
                .has_target(&core.id(owner.spec(Property::Clipboard(ClipboardCount::Snippets)).0))
        );
        for ids in [[61, 63], [63, 62], [62, 61]] {
            let replacement = Counts::Clipboard(ids.map(|id| EntityId::from(id as u64)));
            assert_ne!(
                owner,
                Owner {
                    count: Some(replacement),
                    ..owner.clone()
                }
            );
        }
    }

    #[test]
    fn dashboard_widget_reset_survives_missing_fields_and_clipping_without_authorizing_stale_owners()
     {
        let core = mounted();
        let (scope, _, slots) = selected_pair(&core);
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "timers".into(),
            count: None,
            quick: None,
        };
        let reset = core.id(owner.spec(Property::Reset).0);
        for widget in [
            "timers",
            "calendar",
            "recent_notes",
            "tempfiles",
            "scratchpad",
            "windows",
            "windows_overview",
            "processes",
            "recycle_bin",
            "notes_graph",
            "notes_recent",
            "browser_tabs",
            "now_playing",
            "layouts",
            "system_status",
            "volume",
            "system_controls",
            "system",
            "stopwatch",
            "todo_focus",
            "plugin_home",
            "pinned_query_results",
            "query_list",
            "weather_site",
            "todo",
            "quick_tools",
            "recent_commands",
            "frequent_commands",
            "command_history",
            "clipboard_snippets",
            "pinned_commands",
        ] {
            let malformed = Owner {
                widget: widget.into(),
                ..owner.clone()
            };
            let frame = with_properties(&core, scope, &malformed, slots.clone(), 96.);
            assert_eq!(frame.targets.len(), slots.targets.len() + 1);
            assert_eq!(
                malformed.selected(&core, scope, &frame, &reset),
                Some(Property::Reset)
            );
            assert!(!malformed.allows(
                Scope {
                    unverified: true,
                    ..scope
                },
                Property::Reset
            ));
        }
        let installed = Owner {
            count: Some(Counts::Timers(EntityId::from(42))),
            ..owner.clone()
        };
        let frame = with_properties(&core, scope, &installed, slots, 35.);
        assert!(frame.has_target(&reset));
        assert!(!frame.has_target(&core.id(owner.spec(Property::TimerCount).0)));
        assert!(!frame.has_target(&core.id(owner.spec(Property::Recent).0)));
        assert_ne!(owner, installed);
        assert_ne!(
            owner,
            Owner {
                widget: "todo".into(),
                ..owner.clone()
            }
        );
        assert!(!scope.accepts(Some(Scope {
            revision: scope.revision + 1,
            ..scope
        })));
    }
}
