//! Todo child menus own focus independently from the checked widget settings.
//! A suggestion is always a settings value, never a command to dispatch.
use super::*;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::TargetId;
use std::cell::Cell;

fn viewport_height(count: usize) -> Pixels {
    px(32. * count.clamp(1, 6) as f32)
}

fn place_above(trigger: Bounds<Pixels>, viewport: Pixels, gap: Pixels, count: usize) -> bool {
    // Four pixels of padding and one border per side, plus Kit's 8px
    // window margin. Keep the default below placement whenever it fits.
    let needed = viewport_height(count) + px(10. + 8.) + gap;
    viewport - trigger.bottom() < needed && trigger.origin.y >= needed
}

pub(super) struct MenuHandles {
    trigger: FocusHandle,
    popup: FocusHandle,
    above: Rc<Cell<bool>>,
}

impl MenuHandles {
    pub(super) fn new(cx: &mut Context<Editor>) -> Self {
        Self {
            trigger: cx.focus_handle(),
            popup: cx.focus_handle(),
            above: Default::default(),
        }
    }
}

const STATUSES: [(TodoStatusFilter, &str, &str); 3] = [
    (TodoStatusFilter::All, "All", "all"),
    (TodoStatusFilter::Open, "Open", "open"),
    (TodoStatusFilter::Done, "Done", "done"),
];

const SORTS: [(TodoSort, &str, &str); 3] = [
    (TodoSort::Priority, "Priority", "priority"),
    (TodoSort::Created, "Created order", "created"),
    (TodoSort::Alphabetical, "Alphabetical", "alphabetical"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Choices {
    Status,
    Sort,
    Suggestions(Arc<[String]>),
}

impl Choices {
    fn spec(&self) -> (usize, TodoControl, &'static str, &'static str) {
        match self {
            Self::Status => (
                0,
                TodoControl::Status,
                "todo-properties-status",
                "Todo status",
            ),
            Self::Sort => (
                1,
                TodoControl::Sort,
                "todo-properties-sort",
                "Todo sort order",
            ),
            Self::Suggestions(_) => (
                2,
                TodoControl::Suggestions,
                "todo-properties-query",
                "Todo query suggestions",
            ),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Status => STATUSES.len(),
            Self::Sort => SORTS.len(),
            Self::Suggestions(options) => options.len(),
        }
    }

    fn id(&self, index: usize) -> String {
        match self {
            Self::Status => format!("todo/status/{}", STATUSES[index].2),
            Self::Sort => format!("todo/sort/{}", SORTS[index].2),
            // Ordered options are immutable for this opening. Do not include
            // user-entered query content in a target ID.
            Self::Suggestions(_) => format!("todo/query-suggestion/{index}"),
        }
    }

    fn label(&self, index: usize) -> &str {
        match self {
            Self::Status => STATUSES[index].1,
            Self::Sort => SORTS[index].1,
            Self::Suggestions(options) => &options[index],
        }
    }

    fn caption<'a>(&self, config: &'a TodoWidgetConfig) -> &'a str {
        match self {
            Self::Status => STATUSES
                .iter()
                .find(|s| s.0 == config.status)
                .map_or("All", |s| s.1),
            Self::Sort => SORTS
                .iter()
                .find(|s| s.0 == config.sort)
                .map_or("Priority", |s| s.1),
            Self::Suggestions(_) => config
                .query
                .as_deref()
                .unwrap_or("Pick a todo query from your plugins"),
        }
    }

    fn checked(&self, index: usize, config: &TodoWidgetConfig) -> bool {
        match self {
            Self::Status => STATUSES[index].0 == config.status,
            Self::Sort => SORTS[index].0 == config.sort,
            Self::Suggestions(options) => config.query.as_ref() == options.get(index),
        }
    }

    fn property(&self, index: usize) -> Option<TodoProperty> {
        Some(match self {
            Self::Status => TodoProperty::Status(STATUSES.get(index)?.0),
            Self::Sort => TodoProperty::Sort(SORTS.get(index)?.0),
            Self::Suggestions(options) => TodoProperty::Query(options.get(index)?.clone()),
        })
    }

    fn current(&self, suggestions: impl FnOnce() -> Vec<String>) -> bool {
        match self {
            Self::Suggestions(options) => {
                !options.is_empty() && options.as_ref() == suggestions().as_slice()
            }
            _ => true,
        }
    }
}

#[derive(Clone)]
struct Receipt {
    token: SlotToken,
    mount: utility_mount::MountReceipt,
    revision: u64,
    query: Entity<InputState>,
    trigger: FocusHandle,
    popup: FocusHandle,
    choices: Choices,
}

impl Receipt {
    fn current(&self, editor: &Editor, cx: &App) -> bool {
        editor.open
            && !editor.busy
            && !editor.unverified
            && !editor.rehosting
            && self.revision == editor.revision
            && editor.mount_is_current(&self.mount)
            && editor.current_todo_query_field().is_some_and(|fields| {
                fields.token == self.token
                    && fields.mount.matches(&self.mount)
                    && fields.inputs.get(QUERY) == Some(&self.query)
                    && fields.menus[self.choices.spec().0].popup == self.popup
            })
            && !editor.todo_has_composition(cx)
            && !editor.todo_drag_active()
            && matches!(editor.todo_config(self.token), Some(Ok(_)))
            && self.choices.current(|| editor.todo_suggestions(cx))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    opening: u64,
    revision: u64,
}

pub(in crate::gpui_frontend::dashboard_editor) struct TodoChooser {
    receipt: Receipt,
    host: HostAuthority,
    jump: scoped_jump::ScopedJump,
    status: jump::Status,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl TodoChooser {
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

fn selected_option(
    core: &scoped_jump::ScopedJump,
    frame: &JumpGeometryFrame,
    id: &TargetId,
    choices: &Choices,
) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = frame.target_geometry(id)?.metadata.visual_order() as usize;
    (index < choices.len() && core.id(choices.id(index)) == *id).then_some(index)
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn prune_todo_chooser(&mut self, cx: &App) {
        if self
            .todo_chooser
            .as_ref()
            .is_some_and(|menu| !menu.receipt.current(self, cx) || self.todo_query_pending(cx))
        {
            self.todo_chooser = None;
        }
    }

    fn dismiss_todo_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .todo_chooser
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == opening)
        {
            self.todo_chooser = None;
            cx.notify();
        }
    }

    fn todo_chooser_current(&self, stamp: Stamp, window: &mut Window, cx: &mut App) -> bool {
        self.todo_chooser.as_ref().is_some_and(|menu| {
            menu.stamp() == stamp
                && menu.receipt.current(self, cx)
                && !self.todo_query_pending(cx)
                && self.chooser_owns_input(
                    &menu.host,
                    &menu.receipt.trigger,
                    &menu.receipt.popup,
                    "DashboardTodoChooser",
                    window,
                    cx,
                )
        })
    }

    fn open_todo_chooser(
        &mut self,
        mut receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        // A queued input Change may not have settled before focus moved.
        // Settle only the captured field before PopupMenu takes authority.
        if !self.settle_todo_query(window, cx) {
            return;
        }
        receipt.revision = self.revision;
        if !receipt.current(self, cx)
            || self.todo_query_pending(cx)
            || !host.owns(self, window)
            || !receipt.popup.is_focused(window)
        {
            return;
        }
        self.jump.retire();
        let jump =
            scoped_jump::ScopedJump::new("dashboard-todo-chooser", self.jump.fresh_controller());
        let opening = jump.generation;
        let rows = (0..receipt.choices.len())
            .map(|_| cx.focus_handle())
            .collect();
        let blur = cx.on_focus_out(&receipt.popup, window, move |view, _, _, cx| {
            view.dismiss_todo_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_todo_chooser(opening, cx);
            }
        });
        self.todo_chooser = Some(TodoChooser {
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

    pub(super) fn todo_property_menu(
        &self,
        jump: &TodoBindings<'_>,
        fields: &Fields,
        choices: Choices,
        config: &TodoWidgetConfig,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (index, role, id, accessible_name) = choices.spec();
        let handles = &fields.menus[index];
        let trigger = jump.todo_focus(role).unwrap_or(&handles.trigger);
        let receipt = Receipt {
            token: fields.token,
            mount: fields.mount.clone(),
            revision: self.revision,
            query: fields.inputs[QUERY].clone(),
            trigger: trigger.clone(),
            popup: handles.popup.clone(),
            choices,
        };
        let menu = self.todo_chooser.as_ref().filter(|menu| {
            menu.receipt.token == fields.token
                && menu.receipt.revision == self.revision
                && menu.receipt.trigger == *trigger
                && menu.receipt.popup == handles.popup
                && menu.receipt.choices == receipt.choices
                && menu.receipt.query == receipt.query
        });
        let opening = menu.map(|m| m.jump.generation);
        let content = menu.map(|m| self.todo_choice_rows(m, config, cx));
        let button = Button::new(id)
            .small()
            .w(px(100.))
            .h(px(28.))
            .px(px(6.))
            .track_focus(trigger)
            .tab_stop(true)
            .disabled(disabled)
            .accessibility_label(accessible_name)
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(3.))
                    .child(
                        Label::new(receipt.choices.caption(config).to_owned())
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
        let above = handles.above.clone();
        let count = receipt.choices.len();
        let pressed = receipt.clone();
        let owner = editor.clone();
        let popover = Popover::new(SharedString::from(format!(
            "{id}-{:?}-{}",
            fields.token,
            fields.mount.generation()
        )))
        .appearance(false)
        .when(above.get(), |popover| {
            popover.anchor(gpui::Anchor::BottomLeft)
        })
        .trigger(button)
        .track_focus(&handles.popup)
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if *open && !disabled && opening.is_none() {
                    view.open_todo_chooser(receipt.clone(), window, cx);
                } else if let Some(opening) = opening {
                    view.dismiss_todo_chooser(opening, cx);
                }
            });
        })
        .children(content);
        let trigger = div()
            .on_children_prepainted(move |bounds, window, app| {
                let Some(trigger) = bounds.first().copied() else {
                    return;
                };
                let next = place_above(
                    trigger,
                    window.viewport_size().height,
                    window.rem_size() * 0.25,
                    count,
                );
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
        jump.todo_control(role, trigger, cx)
    }

    fn activate_todo_choice(
        &mut self,
        stamp: Stamp,
        index: usize,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.todo_chooser_current(stamp, window, cx) {
            return;
        }
        let Some(menu) = &self.todo_chooser else {
            return;
        };
        if !pointer && menu.focused(window) != Some(index) {
            return;
        }
        let mut receipt = menu.receipt.clone();
        let Some(property) = receipt.choices.property(index) else {
            return;
        };
        let query = match &property {
            TodoProperty::Query(query) => Some(query.clone()),
            _ => None,
        };
        // The parent refuses edits while PopupMenu owns input. The exact
        // child authority above gates the same checked draft setter.
        if !self.set_todo_property(receipt.token, property, cx) {
            self.dismiss_todo_chooser(stamp.opening, cx);
            return;
        }
        if let Some(query) = query {
            receipt
                .query
                .update(cx, |input, cx| input.set_value(query, window, cx));
        }
        receipt.revision = self.revision;
        if pointer
            || !receipt.current(self, cx)
            || self.todo_query_pending(cx)
            || !self
                .todo_config(receipt.token)
                .and_then(Result::ok)
                .is_some_and(|config| receipt.choices.checked(index, &config))
        {
            self.dismiss_todo_chooser(stamp.opening, cx);
            return;
        }
        if let Some(menu) = self
            .todo_chooser
            .as_mut()
            .filter(|menu| menu.stamp() == stamp)
        {
            menu.receipt = receipt;
            menu.status.retire_child(&mut menu.jump);
            menu.jump.frame = Default::default();
            cx.notify();
        }
    }
    fn move_todo_choice(
        &self,
        stamp: Stamp,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.todo_chooser_current(stamp, window, cx)
            && let Some(menu) = &self.todo_chooser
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

    fn confirm_todo_choice(&mut self, stamp: Stamp, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .todo_chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            self.activate_todo_choice(stamp, index, false, window, cx);
        }
    }

    #[inline(never)]
    fn todo_choice_rows(
        &self,
        menu: &TodoChooser,
        config: &TodoWidgetConfig,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let stamp = menu.stamp();
        let mut options = chooser_rows::ChoiceRows::new(&menu.jump, theme);
        let mut list = div()
            .id("dashboard-todo-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        for (index, focus) in menu.rows.iter().enumerate() {
            let label = menu.receipt.choices.label(index);
            let checked = menu.receipt.choices.checked(index, config);
            list = list.child(options.row(
                index,
                label,
                menu.receipt.choices.id(index),
                checked,
                focus,
                cx,
                move |view, window, cx| {
                    view.activate_todo_choice(stamp, index, true, window, cx);
                },
            ));
        }
        let status = menu
            .status
            .child_overlay(&menu.jump, cx, move |view, window, cx| {
                if !view.todo_chooser_current(stamp, window, cx) {
                    return None;
                }
                let live = view.todo_chooser.as_ref()?;
                Some((&live.status, &live.jump))
            });
        let publisher = options.draft.map(|draft| {
            let published = menu.jump.frame.clone();
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.todo_chooser.as_mut().filter(|menu| {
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
            .id("dashboard-todo-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label(menu.receipt.choices.spec().3)
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_todo_choice(stamp, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_todo_choice(stamp, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.confirm_todo_choice(stamp, window, cx);
            }))
            .w(px(match &menu.receipt.choices {
                Choices::Suggestions(_) => 220.,
                Choices::Status => 110.,
                Choices::Sort => 152.,
            }))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("dashboard-todo-viewport")
                    .track_focus(&menu.receipt.popup)
                    .key_context("DashboardTodoChooser")
                    .relative()
                    .w_full()
                    .h(viewport_height(menu.rows.len()))
                    .child(list)
                    .children(options.badges)
                    .children(publisher)
                    .children(status),
            )
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_todo_chooser_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stamp) = self.todo_chooser.as_ref().map(TodoChooser::stamp) else {
            return false;
        };
        if window.default_prevented() || !self.todo_chooser_current(stamp, window, cx) {
            return false;
        }
        let Some(menu) = self.todo_chooser.as_mut() else {
            return false;
        };
        let result = menu
            .status
            .child_key(&mut menu.jump, receipt, |core, frame, id| {
                selected_option(core, frame, id, &menu.receipt.choices)
                    .filter(|&index| index < menu.rows.len())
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
                    self.confirm_todo_choice(stamp, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_todo_chooser(stamp.opening, cx);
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
        Choices, TodoProperty, TodoSort, TodoStatusFilter, TodoWidgetConfig, place_above,
        selected_option,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown,
        scoped_jump::{ScopedJump, badge_slot},
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    #[test]
    fn todo_chooser_flips_only_when_the_bounded_list_fits_above_but_not_below() {
        let trigger = |y| Bounds::new(point(px(10.), px(y)), size(px(100.), px(28.)));
        assert!(place_above(trigger(600.), px(752.), px(4.), 15));
        assert!(!place_above(trigger(480.), px(752.), px(4.), 6));
        assert!(!place_above(trigger(600.), px(752.), px(4.), 3));
        assert!(!place_above(trigger(90.), px(240.), px(4.), 6));
    }

    fn suggestions() -> Vec<String> {
        [
            "todo",
            "todo add",
            "todo list",
            "todo rm",
            "todo clear",
            "todo pset",
            "todo next",
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn core() -> ScopedJump {
        ScopedJump::new(
            "dashboard-todo-chooser",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    #[test]
    fn todo_choices_bind_status_sort_and_exact_query_without_dispatch() {
        let config = TodoWidgetConfig {
            query: Some("todo list".to_owned()),
            ..Default::default()
        };
        let labels = |choices: &Choices| {
            (0..choices.len())
                .map(|i| choices.label(i).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&Choices::Status), ["All", "Open", "Done"]);
        assert_eq!(
            labels(&Choices::Sort),
            ["Priority", "Created order", "Alphabetical"]
        );
        assert!(Choices::Status.checked(1, &config));
        assert!(Choices::Sort.checked(0, &config));
        assert!(matches!(
            Choices::Status.property(2),
            Some(TodoProperty::Status(TodoStatusFilter::Done))
        ));
        assert!(matches!(
            Choices::Sort.property(2),
            Some(TodoProperty::Sort(TodoSort::Alphabetical))
        ));
        let queries = Choices::Suggestions(suggestions().into());
        assert!(queries.checked(2, &config));
        assert!(!queries.checked(3, &config));
        assert!(matches!(queries.property(3),Some(TodoProperty::Query(q)) if q=="todo rm"));
        assert!(queries.property(queries.len()).is_none());
    }

    #[test]
    fn todo_suggestions_reject_reordered_replaced_or_empty_options() {
        let choices = Choices::Suggestions(suggestions().into());
        assert!(choices.current(suggestions));
        assert!(!choices.current(|| {
            let mut options = suggestions();
            options.swap(1, 2);
            options
        }));
        assert!(!choices.current(|| {
            let mut options = suggestions();
            options[2] = "todo changed".into();
            options
        }));
        assert!(!choices.current(Vec::new));
        assert!(!Choices::Suggestions(Vec::new().into()).current(Vec::new));
        assert!(Choices::Sort.current(|| panic!("sort must not query plugins")));
        assert!(Choices::Status.current(|| panic!("status must not query plugins")));
    }

    #[test]
    fn todo_hints_use_six_measured_items_and_the_exact_opening_before_fresh_activation() {
        let mut jump = core();
        let choices = Choices::Suggestions(suggestions().into());
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(184.), px(192.)));
        for index in (0..choices.len()).rev() {
            let bounds = Bounds::new(
                point(px(0.), px((index * 32) as f32)),
                size(px(184.), px(32.)),
            );
            let Some(visible_bounds) = badge_slot(bounds, viewport, px(22.), px(44.), 1.) else {
                continue;
            };
            let metadata = TargetMetadata::new(
                jump.id(choices.id(index)),
                choices.label(index).to_owned(),
                TargetKind::Selectable,
                index as u64,
            );
            draft.targets.push(JumpTargetGeometry {
                metadata,
                bounds: viewport,
                visible_bounds,
            });
        }
        let frame = draft.finish(
            None,
            &[],
            &jump.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert_eq!(frame.targets.len(), 6);
        assert!(jump.controller.start(&frame));
        for (index, letter) in ["A", "B", "C", "D", "E", "F"].into_iter().enumerate() {
            assert_eq!(
                jump.controller
                    .hint_for(&jump.id(choices.id(index)))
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
        assert_eq!(selected_option(&jump, &frame, &id, &choices), Some(2));
        assert_eq!(selected_option(&jump, &frame, &id, &Choices::Status), None);
        assert_eq!(selected_option(&core(), &frame, &id, &choices), None);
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
