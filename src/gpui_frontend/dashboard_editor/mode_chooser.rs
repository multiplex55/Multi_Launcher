//! Dashboard mode menus share one controlled three-row popup. A typed
//! input receipt keeps each widget's checked edits and identities separate.
use super::*;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Icon, IconName};
use multi_launcher::dashboard::checked_editor::{CalendarMode, CalendarProperty, RecentNotesProperty};
use multi_launcher::dashboard::widgets::{NoteOpenMode, RefreshMode};
use multi_launcher::launcher::jump_mode::TargetId;

const CALENDAR_MODES: [(CalendarMode, &str, &str); 3] = [
    (CalendarMode::Day, "Day", "mode/day"),
    (CalendarMode::Week, "Week", "mode/week"),
    (CalendarMode::Month, "Month", "mode/month"),
];

const MODES: [(NoteOpenMode, &str, &str); 3] = [
    (
        NoteOpenMode::Panel,
        "Open note panel",
        "recent-notes/open-mode/panel",
    ),
    (
        NoteOpenMode::Dialog,
        "Open note dialog",
        "recent-notes/open-mode/dialog",
    ),
    (
        NoteOpenMode::Query,
        "Fill query only",
        "recent-notes/open-mode/query",
    ),
];

fn choice(index: usize) -> Option<RecentNotesProperty> {
    MODES
        .get(index)
        .map(|&(mode, _, _)| RecentNotesProperty::OpenMode(mode))
}

const REFRESH_MODES: [(RefreshMode, &str, &str, &str); 3] = [
    (
        RefreshMode::Auto,
        "Auto",
        "tempfiles/refresh-mode-option/auto",
        "query_list/refresh-mode-option/auto",
    ),
    (
        RefreshMode::Manual,
        "Manual",
        "tempfiles/refresh-mode-option/manual",
        "query_list/refresh-mode-option/manual",
    ),
    (
        RefreshMode::Throttled,
        "Throttled",
        "tempfiles/refresh-mode-option/throttled",
        "query_list/refresh-mode-option/throttled",
    ),
];

#[derive(Clone, PartialEq, Eq)]
enum Inputs {
    Calendar([Entity<InputState>; 3]),
    Notes([Entity<InputState>; 2]),
    Tempfiles([Entity<InputState>; 3]),
    Scratchpad([Entity<InputState>; 3]),
    QueryList([Entity<InputState>; 4]),
}

type Options = [(&'static str, &'static str); 3];

impl Inputs {
    fn options(&self) -> Options {
        match self {
            Self::Notes(_) => MODES.map(|(_, label, id)| (label, id)),
            Self::Calendar(_) => CALENDAR_MODES.map(|(_, label, id)| (label, id)),
            Self::Tempfiles(_) => REFRESH_MODES.map(|(_, label, id, _)| (label, id)),
            Self::Scratchpad(_) => [
                ("Auto", "scratchpad/refresh-mode-option/auto"),
                ("Manual", "scratchpad/refresh-mode-option/manual"),
                ("Throttled", "scratchpad/refresh-mode-option/throttled"),
            ],
            Self::QueryList(_) => REFRESH_MODES.map(|(_, label, _, id)| (label, id)),
        }
    }

    fn pending(&self, editor: &Editor, cx: &App) -> bool {
        match self {
            Self::Notes(_) => editor.recent_notes_pending(cx),
            Self::Calendar(_) => editor.calendar_pending(cx),
            Self::Tempfiles(_) => editor.tempfiles_pending(cx),
            Self::Scratchpad(_) => editor.scratchpad_pending(cx),
            Self::QueryList(_) => editor.query_list_pending(cx),
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Notes(_) => "Open mode",
            Self::Calendar(_) => "Calendar mode",
            Self::Tempfiles(_) | Self::Scratchpad(_) | Self::QueryList(_) => "Refresh mode",
        }
    }
}

#[derive(Clone)]
struct Receipt {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    revision: u64,
    inputs: Inputs,
    trigger: FocusHandle,
    popup: FocusHandle,
}

impl Receipt {
    fn current(&self, editor: &Editor, cx: &App) -> bool {
        editor.open
            && !editor.busy
            && !editor.unverified
            && !editor.rehosting
            && self.revision == editor.revision
            && match &self.inputs {
                Inputs::Calendar(inputs) => {
                    editor.current_calendar_fields().is_some_and(|fields| {
                        fields.valid
                            && fields.token == self.token
                            && fields.mount.matches(&self.mount)
                            && &fields.inputs == inputs
                            && fields.mode_focus == self.trigger
                            && fields.mode_popup == self.popup
                    }) && !editor.calendar_composing(cx)
                        && editor.calendar_config(self.token).is_some()
                }
                Inputs::Notes(inputs) => {
                    editor.current_recent_notes_fields().is_some_and(|fields| {
                        fields.token == self.token
                            && fields.mount.matches(&self.mount)
                            && &fields.inputs == inputs
                            && fields.mode_focus == self.trigger
                            && fields.mode_popup == self.popup
                    }) && !editor.recent_notes_composing(cx)
                        && !editor.recent_notes_drag_active()
                        && matches!(editor.recent_notes_config(self.token), Some(Ok(_)))
                }
                Inputs::Tempfiles(inputs) => {
                    editor.current_tempfiles_fields().is_some_and(|fields| {
                        fields.valid
                            && fields.token == self.token
                            && fields.mount.matches(&self.mount)
                            && &fields.inputs == inputs
                            && fields.mode_focus == self.trigger
                            && fields.mode_popup == self.popup
                    }) && !editor.tempfiles_composing(cx)
                        && !editor.tempfiles_drag_active()
                        && editor.tempfiles_config(self.token).is_some()
                }
                Inputs::Scratchpad(inputs) => {
                    editor.current_scratchpad_fields().is_some_and(|fields| {
                        fields.token == self.token
                            && fields.mount.matches(&self.mount)
                            && &fields.inputs == inputs
                            && fields.mode_focus == self.trigger
                            && fields.mode_popup == self.popup
                    }) && !editor.scratchpad_composing(cx)
                        && !editor.scratchpad_drag_active()
                        && matches!(editor.scratchpad_config(self.token), Some(Ok(_)))
                }
                Inputs::QueryList(inputs) => {
                    editor.current_query_list_fields().is_some_and(|fields| {
                        fields.valid
                            && fields.token == self.token
                            && fields.mount.matches(&self.mount)
                            && &fields.inputs == inputs
                            && fields.mode_focus == self.trigger
                            && fields.mode_popup == self.popup
                    }) && !editor.query_list_composing(cx)
                        && !editor.query_list_drag_active()
                        && editor.query_list_config(self.token).is_some()
                }
            }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    opening: u64,
    revision: u64,
}

pub(in crate::gpui_frontend::dashboard_editor) struct ModeChooser {
    receipt: Receipt,
    host: HostAuthority,
    jump: scoped_jump::ScopedJump,
    status: jump::Status,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl ModeChooser {
    fn stamp(&self) -> Stamp {
        Stamp {
            opening: self.jump.generation,
            revision: self.receipt.revision,
        }
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<Editor>) {
        if let Some(row) = self.rows.get(index) {
            self.scroll.scroll_to_item(index);
            row.focus(window, cx);
            cx.notify();
        }
    }
}

// A direct Manual -> Auto request is an intentional stock no-op.
// Any actual mode change must advance exactly this checked draft edit.
fn refresh_rebind(
    before: RefreshMode,
    requested: RefreshMode,
    after: RefreshMode,
    revision: u64,
    live: u64,
) -> bool {
    if before == requested || (before == RefreshMode::Manual && requested == RefreshMode::Auto) {
        before == after && live == revision
    } else {
        after == requested && live == revision.wrapping_add(1)
    }
}

fn selected_option(
    core: &scoped_jump::ScopedJump,
    frame: &JumpGeometryFrame,
    id: &TargetId,
    options: &Options,
) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = frame.target_geometry(id)?.metadata.visual_order() as usize;
    (core.id(options.get(index)?.1) == *id).then_some(index)
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn prune_mode_chooser(&mut self, cx: &App) {
        if self.mode_chooser.as_ref().is_some_and(|menu| {
            !menu.receipt.current(self, cx) || menu.receipt.inputs.pending(self, cx)
        }) {
            self.mode_chooser = None;
        }
    }

    fn dismiss_mode_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .mode_chooser
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == opening)
        {
            self.mode_chooser = None;
            cx.notify();
        }
    }

    fn mode_chooser_current(&self, stamp: Stamp, window: &mut Window, cx: &mut App) -> bool {
        self.mode_chooser.as_ref().is_some_and(|menu| {
            menu.stamp() == stamp
                && menu.receipt.current(self, cx)
                && !menu.receipt.inputs.pending(self, cx)
                && self.chooser_owns_input(
                    &menu.host,
                    &menu.receipt.trigger,
                    &menu.receipt.popup,
                    "DashboardModeChooser",
                    window,
                    cx,
                )
        })
    }

    pub(super) fn tempfiles_mode_owns_input(&self, window: &mut Window, cx: &mut App) -> bool {
        self.mode_chooser.as_ref().is_some_and(|menu| {
            matches!(menu.receipt.inputs, Inputs::Tempfiles(_))
                && self.mode_chooser_current(menu.stamp(), window, cx)
        })
    }

    pub(super) fn query_list_mode_owns_input(&self, window: &mut Window, cx: &mut App) -> bool {
        self.mode_chooser.as_ref().is_some_and(|menu| {
            matches!(menu.receipt.inputs, Inputs::QueryList(_))
                && self.mode_chooser_current(menu.stamp(), window, cx)
        })
    }

    fn open_mode_chooser(
        &mut self,
        mut receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Pointer press can blur a number before Popover announces opening.
        // Accept only the settlement of these exact retained fields.
        let current = match &receipt.inputs {
            Inputs::Calendar(_) => receipt.current(self, cx),
            Inputs::Notes(inputs) => {
                self.notes_control_current(&receipt.mount, receipt.revision, inputs)
            }
            Inputs::Tempfiles(inputs) => self.current_tempfiles_fields().is_some_and(|fields| {
                fields.mount.matches(&receipt.mount)
                    && &fields.inputs == inputs
                    && (receipt.revision == self.revision
                        || fields.settled == Some((receipt.revision, self.revision)))
            }),
            Inputs::Scratchpad(inputs) => self.current_scratchpad_fields().is_some_and(|fields| {
                fields.mount.matches(&receipt.mount)
                    && &fields.inputs == inputs
                    && (receipt.revision == self.revision
                        || fields.settled == Some((receipt.revision, self.revision)))
            }),
            Inputs::QueryList(inputs) => self.current_query_list_fields().is_some_and(|fields| {
                fields.mount.matches(&receipt.mount)
                    && query_list_properties::same_fields(
                        inputs,
                        &fields.inputs,
                        receipt.revision,
                        self.revision,
                        fields.settled,
                    )
            }),
        };
        if !current {
            return;
        }
        receipt.revision = self.revision;
        if !receipt.current(self, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.focus.contains(&receipt.trigger, window)
            || !receipt.popup.is_focused(window)
            || self.slot_chooser.is_some()
            || self.pinned_chooser.is_some()
            || self.todo_chooser.is_some()
            || self.mode_chooser.is_some()
            || self.results_chooser.is_some()
        {
            return;
        }
        let Some(host) = self
            .host_authority(cx)
            .filter(|host| host.owns(self, window))
        else {
            return;
        };
        let settled = match &receipt.inputs {
            Inputs::Calendar(_) => !self.calendar_pending(cx) || self.settle_calendar_fields(window, cx),
            Inputs::Notes(_) => self.settle_recent_notes_fields(window, cx),
            Inputs::Tempfiles(_) => self.settle_tempfiles_fields(window, cx),
            Inputs::Scratchpad(_) => self.settle_scratchpad_fields(window, cx),
            Inputs::QueryList(_) => self.settle_query_list_fields(window, cx),
        };
        if !settled {
            return;
        }
        receipt.revision = self.revision;
        if !receipt.current(self, cx)
            || receipt.inputs.pending(self, cx)
            || !host.owns(self, window)
            || !receipt.popup.is_focused(window)
        {
            return;
        }
        self.jump.retire();
        let jump =
            scoped_jump::ScopedJump::new("dashboard-mode-chooser", self.jump.fresh_controller());
        let opening = jump.generation;
        let rows = (0..MODES.len()).map(|_| cx.focus_handle()).collect();
        let blur = cx.on_focus_out(&receipt.popup, window, move |view, _, _, cx| {
            view.dismiss_mode_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_mode_chooser(opening, cx);
            }
        });
        self.mode_chooser = Some(ModeChooser {
            receipt,
            host,
            jump,
            status: Default::default(),
            rows,
            scroll: ScrollHandle::default(),
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    pub(super) fn calendar_mode_menu(
        &self,
        fields: &calendar_properties::Fields,
        mode: CalendarMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            inputs: Inputs::Calendar(fields.inputs.clone()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
        };
        let Some(index) = CALENDAR_MODES.iter().position(|(value, _, _)| *value == mode) else {
            return Empty.into_any_element();
        };
        self.mode_menu(receipt, fields.mode_above.clone(), index, disabled, cx)
    }

    pub(super) fn notes_mode_menu(
        &self,
        fields: &recent_notes_properties::Fields,
        mode: NoteOpenMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            inputs: Inputs::Notes(fields.inputs.clone()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
        };
        let Some(index) = MODES.iter().position(|(value, _, _)| *value == mode) else {
            return Empty.into_any_element();
        };
        self.mode_menu(receipt, fields.mode_above.clone(), index, disabled, cx)
    }

    pub(super) fn tempfiles_mode_menu(
        &self,
        fields: &tempfiles_properties::Fields,
        mode: RefreshMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            inputs: Inputs::Tempfiles(fields.inputs.clone()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
        };
        let Some(index) = REFRESH_MODES
            .iter()
            .position(|(value, _, _, _)| *value == mode)
        else {
            return Empty.into_any_element();
        };
        self.mode_menu(receipt, fields.mode_above.clone(), index, disabled, cx)
    }

    pub(super) fn scratchpad_mode_menu(
        &self,
        fields: &scratchpad_properties::Fields,
        mode: RefreshMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            inputs: Inputs::Scratchpad(fields.inputs.clone()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
        };
        let Some(index) = REFRESH_MODES
            .iter()
            .position(|(value, _, _, _)| *value == mode)
        else {
            return Empty.into_any_element();
        };
        self.mode_menu(receipt, fields.mode_above.clone(), index, disabled, cx)
    }

    pub(super) fn query_list_mode_menu(
        &self,
        fields: &query_list_properties::Fields,
        mode: RefreshMode,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            inputs: Inputs::QueryList(fields.inputs.clone()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
        };
        let Some(index) = REFRESH_MODES
            .iter()
            .position(|(value, _, _, _)| *value == mode)
        else {
            return Empty.into_any_element();
        };
        self.mode_menu(receipt, fields.mode_above.clone(), index, disabled, cx)
    }

    fn mode_menu(
        &self,
        receipt: Receipt,
        above: Rc<std::cell::Cell<bool>>,
        selected: usize,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (id, width) = match &receipt.inputs {
            Inputs::Calendar(_) => ("dashboard-calendar-mode", 100.),
            Inputs::Notes(_) => ("dashboard-recent-notes-mode", 190.),
            Inputs::Tempfiles(_) => ("dashboard-tempfiles-mode", 100.),
            Inputs::Scratchpad(_) => ("dashboard-scratchpad-mode", 100.),
            Inputs::QueryList(_) => ("query-list-mode", 120.),
        };
        let menu = self.mode_chooser.as_ref().filter(|menu| {
            menu.receipt.token == receipt.token
                && menu.receipt.revision == receipt.revision
                && menu.receipt.mount.matches(&receipt.mount)
                && menu.receipt.trigger == receipt.trigger
                && menu.receipt.popup == receipt.popup
                && menu.receipt.inputs == receipt.inputs
        });
        let opening = menu.map(|m| m.jump.generation);
        let content = menu.map(|m| self.mode_choice_rows(m, selected, cx));
        let button = Button::new(id)
            .small()
            .w(px(width))
            .h(px(28.))
            .px(px(6.))
            .track_focus(&receipt.trigger)
            .tab_stop(true)
            .disabled(disabled)
            .accessibility_label(receipt.inputs.name())
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(3.))
                    .child(
                        Label::new(receipt.inputs.options()[selected].0)
                            .id(format!("{id}-caption"))
                            .text_sm()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Icon::new(IconName::ChevronDown).size_3()),
                    ),
            );
        let editor = cx.weak_entity();
        let pressed = receipt.clone();
        let owner = editor.clone();
        let popover = Popover::new(SharedString::from(format!(
            "{id}-{:?}-{}",
            receipt.token,
            receipt.mount.generation()
        )))
        .appearance(false)
        .when(above.get(), |popover| {
            popover.anchor(gpui::Anchor::BottomLeft)
        })
        .trigger(button)
        .track_focus(&receipt.popup)
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if *open && !disabled && opening.is_none() {
                    view.open_mode_chooser(receipt.clone(), window, cx);
                } else if let Some(opening) = opening {
                    view.dismiss_mode_chooser(opening, cx);
                }
            });
        })
        .children(content);
        let trigger = div()
            .on_children_prepainted(move |bounds, window, app| {
                let Some(trigger) = bounds.first().copied() else {
                    return;
                };
                // Three 32 px rows, padding, border, Kit margin and trigger gap.
                let needed = px(32. * MODES.len() as f32 + 18.) + window.rem_size() * 0.25;
                let next = window.viewport_size().height - trigger.bottom() < needed
                    && trigger.origin.y >= needed;
                if above.replace(next) != next && opening.is_some() {
                    window.defer(app, |window, _| window.refresh());
                }
            })
            .capture_any_mouse_down(move |event, window, app| {
                if !disabled
                    && event.button == MouseButton::Left
                    && owner.upgrade().is_some_and(|owner| {
                        let view = owner.read(app);
                        pressed.current(view, app) && view.current(window, app)
                    })
                {
                    pressed.trigger.focus(window, app);
                }
            })
            .child(popover);
        trigger.into_any_element()
    }

    fn activate_mode_choice(
        &mut self,
        stamp: Stamp,
        index: usize,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mode_chooser_current(stamp, window, cx) {
            return;
        }
        let Some(menu) = &self.mode_chooser else {
            return;
        };
        if !pointer && menu.focused(window) != Some(index) {
            return;
        }
        let mut receipt = menu.receipt.clone();
        // The exact popup owner authorizes the widget's existing checked edit.
        // Only the accepted effective value may rebind this opening.
        let accepted = match &receipt.inputs {
            Inputs::Calendar(_) => {
                let Some(&(mode, _, _)) = CALENDAR_MODES.get(index) else {
                    return;
                };
                let Some(mut config) = self.calendar_config(receipt.token) else {
                    return;
                };
                config.mode = mode;
                self.set_calendar_property(receipt.token, CalendarProperty::Edit(config), cx)
                    .is_some_and(|updated| updated.mode == mode)
            }
            Inputs::Notes(_) => {
                let Some(property) = choice(index) else {
                    return;
                };
                self.set_recent_notes_property(receipt.token, property, cx)
                    && self
                        .recent_notes_config(receipt.token)
                        .and_then(Result::ok)
                        .is_some_and(|config| config.open_mode == MODES[index].0)
            }
            Inputs::Scratchpad(_) => {
                let Some(&(requested, _, _, _)) = REFRESH_MODES.get(index) else {
                    return;
                };
                self.apply_scratchpad_mode(receipt.token, requested, cx)
            }
            Inputs::Tempfiles(_) | Inputs::QueryList(_) => {
                let Some(&(requested, _, _, _)) = REFRESH_MODES.get(index) else {
                    return;
                };
                let mode = |view: &Editor| match &receipt.inputs {
                    Inputs::Tempfiles(_) => view
                        .tempfiles_config(receipt.token)
                        .map(|cfg| cfg.refresh_mode),
                    Inputs::QueryList(_) => view
                        .query_list_config(receipt.token)
                        .map(|cfg| cfg.refresh_mode),
                    Inputs::Notes(_) | Inputs::Calendar(_) | Inputs::Scratchpad(_) => None,
                };
                let Some(before) = mode(self) else {
                    return;
                };
                let applied = match &receipt.inputs {
                    Inputs::Tempfiles(_) => {
                        self.apply_tempfiles_fields(Some(requested), window, cx)
                    }
                    Inputs::QueryList(_) => self.apply_query_list_mode(requested, window, cx),
                    Inputs::Notes(_) | Inputs::Calendar(_) | Inputs::Scratchpad(_) => false,
                };
                applied
                    && mode(self).is_some_and(|after| {
                        refresh_rebind(before, requested, after, stamp.revision, self.revision)
                    })
            }
        };
        receipt.revision = self.revision;
        if pointer || !accepted || !receipt.current(self, cx) || receipt.inputs.pending(self, cx) {
            self.dismiss_mode_chooser(stamp.opening, cx);
            return;
        }
        if let Some(menu) = self
            .mode_chooser
            .as_mut()
            .filter(|menu| menu.stamp() == stamp)
        {
            menu.receipt = receipt;
            menu.status.retire_child(&mut menu.jump);
            menu.jump.frame = Default::default();
            cx.notify();
        }
    }
    fn move_mode_choice(
        &self,
        stamp: Stamp,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode_chooser_current(stamp, window, cx)
            && let Some(menu) = &self.mode_chooser
            && !menu.rows.is_empty()
        {
            let count = menu.rows.len();
            let focused = menu.focused(window);
            let next = if down {
                focused.map_or(0, |index| (index + 1) % count)
            } else {
                (focused.unwrap_or(0) + count - 1) % count
            };
            menu.focus(next, window, cx);
        }
    }

    fn confirm_mode_choice(&mut self, stamp: Stamp, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .mode_chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            self.activate_mode_choice(stamp, index, false, window, cx);
        }
    }

    #[inline(never)]
    fn mode_choice_rows(
        &self,
        menu: &ModeChooser,
        selected: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let stamp = menu.stamp();
        let mut options = chooser_rows::ChoiceRows::new(&menu.jump, theme);
        let mut list = div()
            .id("dashboard-mode-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        let choices = menu.receipt.inputs.options();
        for (index, focus) in menu.rows.iter().enumerate() {
            let (label, id) = choices[index];
            list = list.child(options.row(
                index,
                label,
                id.to_owned(),
                index == selected,
                focus,
                cx,
                move |view, window, cx| {
                    view.activate_mode_choice(stamp, index, true, window, cx);
                },
            ));
        }
        let status = menu
            .status
            .child_overlay(&menu.jump, cx, move |view, window, cx| {
                if !view.mode_chooser_current(stamp, window, cx) {
                    return None;
                }
                let live = view.mode_chooser.as_ref()?;
                Some((&live.status, &live.jump))
            });
        let publisher = options.draft.map(|draft| {
            let published = menu.jump.frame.clone();
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.mode_chooser.as_mut().filter(|menu| {
                        Rc::ptr_eq(&published, &menu.jump.frame)
                            && menu.stamp() == stamp
                            && menu.receipt.mount.is_current()
                            && menu.receipt.mount.matches(&view.mount)
                    }) else {
                        return;
                    };
                    let owned = window.is_window_active()
                        && menu.receipt.popup.contains_focused(window, cx);
                    if menu
                        .status
                        .child_frame(&mut menu.jump, frame, changed, owned)
                    {
                        cx.notify();
                    }
                })
        });
        div()
            .id("dashboard-mode-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label(menu.receipt.inputs.name())
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_mode_choice(stamp, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_mode_choice(stamp, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.confirm_mode_choice(stamp, window, cx);
            }))
            .w(px(match &menu.receipt.inputs {
                Inputs::Notes(_) => 200.,
                Inputs::Tempfiles(_) | Inputs::QueryList(_) | Inputs::Scratchpad(_) | Inputs::Calendar(_) => 136.,
            }))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("dashboard-mode-viewport")
                    .track_focus(&menu.receipt.popup)
                    .key_context("DashboardModeChooser")
                    .relative()
                    .w_full()
                    .h(px(32. * MODES.len() as f32))
                    .child(list)
                    .children(options.badges)
                    .children(publisher)
                    .children(status),
            )
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_mode_chooser_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stamp) = self.mode_chooser.as_ref().map(ModeChooser::stamp) else {
            return false;
        };
        if window.default_prevented() || !self.mode_chooser_current(stamp, window, cx) {
            return false;
        }
        let Some(menu) = self.mode_chooser.as_mut() else {
            return false;
        };
        let choices = menu.receipt.inputs.options();
        let result = menu
            .status
            .child_key(&mut menu.jump, receipt, |core, frame, id| {
                selected_option(core, frame, id, &choices).filter(|&index| index < menu.rows.len())
            });
        if let Some(index) = result.selection {
            menu.focus(index, window, cx);
        }
        if result.repaint {
            cx.notify();
        }
        if result.consumed {
            return true;
        }
        if receipt.modifiers != Modifiers::default() {
            return false;
        }
        match receipt.virtual_key {
            0x0d | 0x20 => {
                if !receipt.held {
                    self.confirm_mode_choice(stamp, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_mode_chooser(stamp.opening, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MODES, NoteOpenMode, Options, REFRESH_MODES, RecentNotesProperty, RefreshMode, choice,
        refresh_rebind, selected_option,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, JumpModeController, JumpTargetGeometry,
        PhysicalKeydown,
        scoped_jump::{ScopedJump, badge_slot},
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};
    fn core() -> ScopedJump {
        ScopedJump::new(
            "dashboard-mode-chooser",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    #[test]
    fn calendar_mode_hints_use_stock_choices_and_require_fresh_activation() {
        use super::{CALENDAR_MODES, CalendarMode};
        assert_eq!(CALENDAR_MODES, [
            (CalendarMode::Day, "Day", "mode/day"),
            (CalendarMode::Week, "Week", "mode/week"),
            (CalendarMode::Month, "Month", "mode/month"),
        ]);
        check_hints(CALENDAR_MODES.map(|(_, label, id)| (label, id)));
    }

    #[test]
    fn notes_mode_rows_are_typed_settings_in_stock_order() {
        for (index, (mode, label, path)) in [
            (NoteOpenMode::Panel, "Open note panel", "panel"),
            (NoteOpenMode::Dialog, "Open note dialog", "dialog"),
            (NoteOpenMode::Query, "Fill query only", "query"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(MODES[index].1, label);
            assert_eq!(MODES[index].2, format!("recent-notes/open-mode/{path}"));
            assert!(
                matches!(choice(index), Some(RecentNotesProperty::OpenMode(actual)) if actual == mode)
            );
        }
        assert!(choice(3).is_none());
    }

    fn measured(jump: &ScopedJump, options: &Options, height: f32) -> JumpGeometryFrame {
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(184.), px(height)));
        for index in (0..options.len()).rev() {
            let bounds = Bounds::new(
                point(px(0.), px((index * 32) as f32)),
                size(px(184.), px(32.)),
            );
            let Some(visible_bounds) = badge_slot(bounds, viewport, px(22.), px(44.), 1.) else {
                continue;
            };
            let metadata = TargetMetadata::new(
                jump.id(options[index].1),
                options[index].0.to_owned(),
                TargetKind::Selectable,
                index as u64,
            );
            draft.targets.push(JumpTargetGeometry {
                metadata,
                bounds: viewport,
                visible_bounds,
            });
        }
        draft.finish(
            None,
            &[],
            &jump.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn notes_mode_hints_require_a_measured_row_in_the_same_opening_and_fresh_activation() {
        check_hints(MODES.map(|(_, label, id)| (label, id)));
    }

    #[test]
    fn tempfiles_mode_hints_require_same_opening_and_fresh_activation() {
        for (index, (mode, path)) in [
            (RefreshMode::Auto, "auto"),
            (RefreshMode::Manual, "manual"),
            (RefreshMode::Throttled, "throttled"),
        ]
        .into_iter()
        .enumerate()
        {
            let (value, label, id, _) = REFRESH_MODES[index];
            assert_eq!(mode, value);
            assert_eq!(label, mode.to_string());
            assert_eq!(id, format!("tempfiles/refresh-mode-option/{path}"));
        }
        check_hints(REFRESH_MODES.map(|(_, label, id, _)| (label, id)));
    }

    #[test]
    fn query_list_mode_hints_are_distinct_from_tempfiles_and_require_fresh_activation() {
        let choices = REFRESH_MODES.map(|(_, label, _, id)| (label, id));
        let files = REFRESH_MODES.map(|(_, label, id, _)| (label, id));
        assert_eq!(
            choices,
            [
                ("Auto", "query_list/refresh-mode-option/auto"),
                ("Manual", "query_list/refresh-mode-option/manual"),
                ("Throttled", "query_list/refresh-mode-option/throttled"),
            ]
        );
        check_hints(choices);
        let jump = core();
        let frame = measured(&jump, &choices, 96.);
        for (_, path) in choices {
            assert!(selected_option(&jump, &frame, &jump.id(path), &files).is_none());
        }
    }

    #[test]
    fn query_list_mode_rebind_uses_the_checked_effective_value_and_exact_revision() {
        use RefreshMode::{Auto, Manual, Throttled};
        use multi_launcher::dashboard::checked_editor::{DashboardDraft, QueryListProperty};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let raw = br#"{"slots":[{"id":"list","widget":"query_list","row":0,"col":0,
            "settings":{"refresh_mode":"throttled","refresh_ms":1750,
            "refresh_throttle_secs":7.5,"query":"  o list witness  ","opaque":true}}]}"#;
        std::fs::write(&path, raw).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let token = draft.slots()[0].token;
        let apply = |draft: &mut DashboardDraft, property| {
            let expected = draft.slots()[0].slot.clone();
            draft
                .set_query_list_property(token, &expected, property)
                .unwrap()
        };
        let mut config = apply(&mut draft, QueryListProperty::Materialize).config;
        let mut revision = 5u64;
        for (request, expected, changed) in [
            (Manual, Manual, true),
            (Auto, Manual, false),
            (Throttled, Throttled, true),
            (Auto, Auto, true),
            (Auto, Auto, false),
        ] {
            let before = config.refresh_mode;
            config.refresh_mode = request;
            let edit = apply(&mut draft, QueryListProperty::Edit(config));
            let next = revision + u64::from(edit.changed);
            config = edit.config;
            assert_eq!((config.refresh_mode, edit.changed), (expected, changed));
            assert!(refresh_rebind(
                before,
                request,
                config.refresh_mode,
                revision,
                next
            ));
            assert!(!refresh_rebind(
                before,
                request,
                config.refresh_mode,
                revision,
                next + 1
            ));
            assert_eq!(config.query, "  o list witness  ");
            assert_eq!(
                (config.refresh_ms, config.refresh_throttle_secs),
                (1750, 7.5)
            );
            assert_eq!(draft.slots()[0].slot.settings["opaque"], true);
            revision = next;
        }
        assert_eq!(std::fs::read(path).unwrap(), raw);
    }

    #[test]
    fn tempfiles_rebind_only_accepts_the_checked_mode_or_same_revision_manual_noop() {
        use RefreshMode::{Auto, Manual, Throttled};
        assert!(refresh_rebind(Manual, Auto, Manual, 7, 7));
        assert!(!refresh_rebind(Manual, Auto, Auto, 7, 7));
        assert!(!refresh_rebind(Manual, Auto, Manual, 7, 8));
        assert!(refresh_rebind(Manual, Throttled, Throttled, 7, 8));
        assert!(refresh_rebind(Throttled, Auto, Auto, 8, 9));
        assert!(refresh_rebind(Throttled, Throttled, Throttled, 8, 8));
        assert!(!refresh_rebind(Throttled, Manual, Manual, 8, 10));
        assert!(!refresh_rebind(Throttled, Manual, Auto, 8, 9));
    }

    fn check_hints(options: Options) {
        let mut jump = core();
        let clipped = measured(&jump, &options, 64.);
        assert_eq!(clipped.targets.len(), 2);
        assert!(selected_option(&jump, &clipped, &jump.id(options[2].1), &options).is_none());
        let frame = measured(&jump, &options, 96.);
        assert_eq!(frame.targets.len(), 3);
        assert!(jump.controller.start(&frame));
        for (index, letter) in ["A", "B", "C"].into_iter().enumerate() {
            assert_eq!(
                jump.controller
                    .hint_for(&jump.id(options[index].1))
                    .unwrap()
                    .as_str(),
                letter
            );
        }
        let event = PhysicalKeydown {
            hwnd: 1,
            virtual_key: b'C'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = jump
            .controller
            .process_key_down(event, Some(&frame), jump.generation);
        let id = result.selected_target.unwrap();
        assert_eq!(selected_option(&jump, &frame, &id, &options), Some(2));
        assert_eq!(selected_option(&core(), &frame, &id, &options), None);
        let held = jump.controller.process_key_down(
            PhysicalKeydown {
                held: true,
                ..event
            },
            Some(&frame),
            jump.generation,
        );
        assert!(held.consumed && held.selected_target.is_none());
        for virtual_key in [0x0d, 0x20] {
            let fresh = jump.controller.process_key_down(
                PhysicalKeydown {
                    virtual_key,
                    ..event
                },
                Some(&frame),
                jump.generation,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }
}
