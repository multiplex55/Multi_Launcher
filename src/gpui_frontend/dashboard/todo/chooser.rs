//! Session-local Todo filters. A popup owns its input and hints until dismissal.
use super::*;
use crate::gpui_frontend::{
    dashboard_editor::{ChoiceRows, DashboardJumpStatus},
    scoped_jump::ScopedJump,
};
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};
use multi_launcher::plugins::todo::CheckedTodoOwner;

const STATUS: [TodoStatusFilter; 3] = [
    TodoStatusFilter::All,
    TodoStatusFilter::Open,
    TodoStatusFilter::Done,
];

#[derive(Clone, PartialEq, Eq)]
enum Choices {
    Status,
    Tags(Vec<String>),
}

impl Choices {
    fn len(&self) -> usize {
        match self {
            Self::Status => STATUS.len(),
            Self::Tags(tags) => 1 + tags.len(),
        }
    }

    fn labels(&self) -> (&'static str, &'static str) {
        match self {
            Self::Status => ("todo-status", "Todo status filter"),
            Self::Tags(_) => ("todo-tags", "Todo tag filter"),
        }
    }

    fn label(&self, index: usize) -> &str {
        match self {
            Self::Status => status_label(STATUS[index]),
            Self::Tags(_) if index == 0 => "Clear tags",
            Self::Tags(tags) => &tags[index - 1],
        }
    }

    fn target(&self, index: usize) -> (String, TargetKind) {
        match self {
            Self::Status => (
                format!("option/{}", self.label(index).to_lowercase()),
                TargetKind::Selectable,
            ),
            Self::Tags(_) if index == 0 => ("clear".into(), TargetKind::Button),
            // The exact ordered tag list is frozen for this opening. Do not put tag text into IDs.
            Self::Tags(_) => (format!("tag/{index}"), TargetKind::Checkbox),
        }
    }

    fn caption(&self, config: &TodoWidgetConfig) -> String {
        match self {
            Self::Status => status_label(config.status).into(),
            Self::Tags(_) if config.filter_tags.is_empty() => "Tag: any".into(),
            Self::Tags(_) => format!("Tags: {}", config.filter_tags.join(",")),
        }
    }

    fn checked(&self, index: usize, config: &TodoWidgetConfig) -> bool {
        match self {
            Self::Status => config.status == STATUS[index],
            Self::Tags(_) => {
                index != 0
                    && config
                        .filter_tags
                        .iter()
                        .any(|tag| tag.eq_ignore_ascii_case(self.label(index)))
            }
        }
    }

    fn filter(&self, index: usize) -> Option<Filter> {
        match self {
            Self::Status => STATUS.get(index).copied().map(Filter::Status),
            Self::Tags(_) if index == 0 => Some(Filter::ClearTags),
            Self::Tags(tags) => tags.get(index - 1).cloned().map(Filter::ToggleTag),
        }
    }

    fn matches_entries(&self, entries: &[TodoEntry]) -> bool {
        match self {
            Self::Status => true,
            Self::Tags(tags) => *tags == TodoWidget::available_tags(entries),
        }
    }
}

#[derive(Clone)]
struct Receipt {
    origin: Origin,
    config: TodoWidgetConfig,
    source: Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)>,
    trigger: FocusHandle,
    popup: FocusHandle,
    choices: Choices,
}

impl Receipt {
    fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        let origin = &self.origin;
        if !root.dashboard_scope_current(
            origin.generation,
            &origin.slot,
            origin.epoch,
            origin.revision,
            window,
            cx,
        ) || !root.root_visibility.visible.load(Ordering::Acquire)
            || root.root_menu_or_dialog_open(&window.context_stack())
            || root.floating_workspace.active_capture().is_some()
        {
            return false;
        }
        let Some(card) = root.dashboard_ui.todo.slots.get(&origin.slot) else {
            return false;
        };
        let (trigger, popup) = match self.choices {
            Choices::Status => (&card.focuses.status, &card.popups[0]),
            Choices::Tags(_) => (&card.focuses.tags, &card.popups[1]),
        };
        if card.generation != origin.generation
            || card.config != self.config
            || self.trigger != *trigger
            || self.popup != *popup
            || !card.focus.contains(trigger, window)
            || card.priority.dragging()
            || card.priority.input.read(cx).has_active_composition()
        {
            return false;
        }
        let current = root
            .todo_owner
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .and_then(Result::ok);
        match (&self.source, current) {
            (Some((owner, snapshot)), Some(live)) => {
                Arc::ptr_eq(owner, &live)
                    && Arc::ptr_eq(snapshot, &owner.snapshot())
                    && self.choices.matches_entries(&snapshot.entries)
            }
            (None, None) => self.choices.matches_entries(&[]),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    opening: u64,
    revision: u64,
}

pub(super) struct Menu {
    receipt: Receipt,
    stamp: Stamp,
    jump: ScopedJump,
    status: DashboardJumpStatus,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl Menu {
    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<RootWindow>) {
        if let Some(row) = self.rows.get(index) {
            self.scroll.scroll_to_item(index);
            row.focus(window, cx);
            cx.notify();
        }
    }

    fn owns_input(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        let contexts = window.context_stack();
        self.receipt.current(root, window, cx)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && self.receipt.popup.contains_focused(window, cx)
            && context_stack_has_primary(&contexts, "PopupMenu")
            && context_stack_has_primary(&contexts, "DashboardTodoFilter")
    }
}

pub(super) fn triggers(
    origin: &Origin,
    card: &CardState,
    owner: Option<&Arc<CheckedTodoOwner>>,
    snapshot: Option<&Arc<CheckedTodoSnapshot>>,
    menu: Option<&Menu>,
    cx: &mut Context<RootWindow>,
) -> [AnyElement; 2] {
    let tags = TodoWidget::available_tags(snapshot.map_or(&[][..], |s| s.entries.as_ref()));
    [
        (Choices::Status, &card.focuses.status, &card.popups[0]),
        (Choices::Tags(tags), &card.focuses.tags, &card.popups[1]),
    ]
    .map(|(choices, trigger, popup)| {
        let (id, label) = choices.labels();
        let receipt = Receipt {
            origin: origin.clone(),
            config: card.config.clone(),
            source: owner.cloned().zip(snapshot.cloned()),
            trigger: trigger.clone(),
            popup: popup.clone(),
            choices,
        };
        let active = menu.filter(|m| {
            m.receipt.origin == *origin
                && m.receipt.trigger == *trigger
                && m.receipt.popup == *popup
                && m.receipt.choices == receipt.choices
                && m.receipt.config == card.config
        });
        let opening = active.map(|m| m.stamp.opening);
        let button = Button::new(id)
            .small()
            .h(px(26.))
            .track_focus(trigger)
            .label(receipt.choices.caption(&card.config))
            .accessibility_label(label);
        let root = cx.weak_entity();
        let pointer = root.clone();
        let pressed = receipt.clone();
        let popover = Popover::new(SharedString::from(format!("{id}-filter-popover")))
            .appearance(false)
            .trigger(button)
            .track_focus(popup)
            .open(opening.is_some())
            .on_open_change(move |open, window, app| {
                let _ = root.update(app, |root, cx| {
                    if *open && opening.is_none() {
                        root.open_todo_filter(receipt.clone(), window, cx);
                    } else if let Some(opening) = opening {
                        root.dismiss_todo_filter(opening, cx);
                    }
                });
            })
            .children(active.map(|menu| option_rows(menu, cx)));
        div()
            .capture_any_mouse_down(move |event, window, app| {
                if event.button == MouseButton::Left
                    && pointer
                        .upgrade()
                        .is_some_and(|root| pressed.current(root.read(app), window, app))
                {
                    pressed.trigger.focus(window, app);
                }
            })
            .child(popover)
            .into_any_element()
    })
}

fn selected_option(
    core: &ScopedJump,
    frame: &JumpGeometryFrame,
    id: &TargetId,
    choices: &Choices,
) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = frame.target_geometry(id)?.metadata.visual_order() as usize;
    (index < choices.len() && core.id(choices.target(index).0) == *id).then_some(index)
}

impl RootWindow {
    pub(in crate::gpui_frontend::dashboard) fn prune_todo_filter_popup(
        &mut self,
        window: &Window,
        cx: &App,
    ) {
        if self
            .dashboard_ui
            .todo
            .chooser
            .as_ref()
            .is_some_and(|menu| !menu.receipt.current(self, window, cx))
        {
            self.dashboard_ui.todo.chooser = None;
        }
    }

    pub(super) fn todo_filter_popup_current(
        &self,
        stamp: Stamp,
        origin: &Origin,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.dashboard_ui.todo.chooser.as_ref().is_some_and(|menu| {
            menu.stamp == stamp
                && &menu.receipt.origin == origin
                && menu.owns_input(self, window, cx)
        })
    }

    fn open_todo_filter(&mut self, receipt: Receipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, window, cx)
            || !receipt.popup.is_focused(window)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self.dashboard_ui.todo.chooser.is_some()
        {
            return;
        }
        self.retire_dashboard_pinned_jump();
        let jump = ScopedJump::new("dashboard-todo-filter", self.search_jump_mode.fresh());
        let opening = jump.generation;
        let rows = (0..receipt.choices.len())
            .map(|_| cx.focus_handle())
            .collect();
        let blur = cx.on_focus_out(&receipt.popup, window, move |root, _, _, cx| {
            root.dismiss_todo_filter(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |root, window, cx| {
            if !window.is_window_active() {
                root.dismiss_todo_filter(opening, cx);
            }
        });
        self.dashboard_ui.todo.chooser = Some(Menu {
            receipt,
            stamp: Stamp {
                opening,
                revision: 0,
            },
            jump,
            rows,
            scroll: ScrollHandle::default(),
            status: Default::default(),
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    fn dismiss_todo_filter(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .dashboard_ui
            .todo
            .chooser
            .as_ref()
            .is_some_and(|menu| menu.stamp.opening == opening)
        {
            self.dashboard_ui.todo.chooser = None;
            cx.notify();
        }
    }

    fn activate_todo_filter(
        &mut self,
        stamp: Stamp,
        index: usize,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self
            .dashboard_ui
            .todo
            .chooser
            .as_ref()
            .filter(|menu| menu.stamp == stamp)
        else {
            return;
        };
        if !pointer && menu.focused(window) != Some(index) {
            return;
        }
        let Some(filter) = menu.receipt.choices.filter(index) else {
            return;
        };
        let origin = menu.receipt.origin.clone();
        if !self.filter_dashboard_todos(&origin, filter, Some(stamp), window, cx) || pointer {
            self.dismiss_todo_filter(stamp.opening, cx);
            return;
        }
        // Only this checked synchronous change can advance the opening's receipt.
        let Some(card) = self.dashboard_ui.todo.slots.get(&origin.slot) else {
            return;
        };
        if let Some(menu) = self
            .dashboard_ui
            .todo
            .chooser
            .as_mut()
            .filter(|m| m.stamp == stamp)
        {
            menu.receipt.config = card.config.clone();
            menu.stamp.revision = menu.stamp.revision.wrapping_add(1);
            menu.status.retire_child(&mut menu.jump);
            menu.jump.frame = Default::default();
        }
    }

    fn move_todo_filter(
        &self,
        stamp: Stamp,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self.dashboard_ui.todo.chooser.as_ref()
            && menu.stamp == stamp
            && menu.owns_input(self, window, cx)
        {
            let count = menu.rows.len();
            let focused = menu.focused(window);
            let next = if down {
                focused.map_or(0, |i| (i + 1) % count)
            } else {
                (focused.unwrap_or(0) + count - 1) % count
            };
            menu.focus(next, window, cx);
        }
    }

    fn confirm_todo_filter(&mut self, stamp: Stamp, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .dashboard_ui
            .todo
            .chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            self.activate_todo_filter(stamp, index, false, window, cx);
        }
    }

    pub(in crate::gpui_frontend) fn handle_todo_filter_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if window.default_prevented()
            || !self
                .dashboard_ui
                .todo
                .chooser
                .as_ref()
                .is_some_and(|m| m.owns_input(self, window, cx))
        {
            return false;
        }
        let Some(menu) = self.dashboard_ui.todo.chooser.as_mut() else {
            return false;
        };
        let stamp = menu.stamp;
        let result = menu
            .status
            .child_key(&mut menu.jump, receipt, |core, frame, id| {
                selected_option(core, frame, id, &menu.receipt.choices)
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
                    self.confirm_todo_filter(stamp, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_todo_filter(stamp.opening, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

#[inline(never)]
fn option_rows(menu: &Menu, cx: &mut Context<RootWindow>) -> AnyElement {
    let theme = appearance::current(cx);
    let palette = theme.palette;
    let stamp = menu.stamp;
    let choices = &menu.receipt.choices;
    let mut options = ChoiceRows::new(&menu.jump, theme);
    let mut list = div()
        .id("todo-filter-options")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&menu.scroll);
    for (index, focus) in menu.rows.iter().enumerate() {
        let (name, kind) = choices.target(index);
        list = list.child(options.row_with_kind(
            index,
            choices.label(index),
            name,
            choices.checked(index, &menu.receipt.config),
            focus,
            kind,
            cx,
            move |root, window, cx| root.activate_todo_filter(stamp, index, true, window, cx),
        ));
    }
    let status = menu
        .status
        .child_overlay(&menu.jump, cx, move |root, window, cx| {
            let live = root.dashboard_ui.todo.chooser.as_ref()?;
            if live.stamp != stamp || !live.owns_input(root, window, cx) {
                return None;
            }
            Some((&live.status, &live.jump))
        });
    let publisher = options.draft.map(|draft| {
        let frame_slot = menu.jump.frame.clone();
        menu.jump
            .publish(draft, cx, move |root, frame, window, cx, changed| {
                let Some(menu) = root.dashboard_ui.todo.chooser.as_mut().filter(|menu| {
                    menu.stamp == stamp && Rc::ptr_eq(&frame_slot, &menu.jump.frame)
                }) else {
                    return;
                };
                let live =
                    window.is_window_active() && menu.receipt.popup.contains_focused(window, cx);
                if menu
                    .status
                    .child_frame(&mut menu.jump, frame, changed, live)
                {
                    cx.notify();
                }
            })
    });
    div()
        .id("dashboard-todo-filter-popup")
        .key_context("PopupMenu")
        .role(Role::Menu)
        .aria_label(choices.labels().1)
        .on_action(cx.listener(move |root, _: &SelectUp, window, cx| {
            if window.default_prevented() {
                return;
            }
            cx.stop_propagation();
            root.move_todo_filter(stamp, false, window, cx);
        }))
        .on_action(cx.listener(move |root, _: &SelectDown, window, cx| {
            if window.default_prevented() {
                return;
            }
            cx.stop_propagation();
            root.move_todo_filter(stamp, true, window, cx);
        }))
        .on_action(cx.listener(move |root, _: &Confirm, window, cx| {
            if window.default_prevented() {
                return;
            }
            cx.stop_propagation();
            root.confirm_todo_filter(stamp, window, cx);
        }))
        .w(px(match choices {
            Choices::Status => 110.,
            Choices::Tags(_) => 170.,
        }))
        .p(px(4.))
        .rounded(px(5.))
        .bg(appearance::to_hsla(palette.panel_surface))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .child(
            div()
                .id("todo-filter-viewport")
                .track_focus(&menu.receipt.popup)
                .key_context("DashboardTodoFilter")
                .relative()
                .w_full()
                .h(px(32. * menu.rows.len().min(6) as f32))
                .child(list)
                .children(options.badges)
                .children(publisher)
                .children(status),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Choices, DashboardJumpStatus, TodoEntry, TodoStatusFilter, TodoWidgetConfig,
        selected_option,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown,
        scoped_jump::{ScopedJump, badge_slot},
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn core() -> ScopedJump {
        ScopedJump::new(
            "dashboard-todo-filter",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    #[test]
    fn todo_runtime_options_bind_exact_status_and_canonical_case_sorted_tags() {
        let mut config = TodoWidgetConfig::default();
        let status = Choices::Status;
        assert_eq!([0, 1, 2].map(|i| status.label(i)), ["All", "Open", "Done"]);
        assert!(status.checked(1, &config));
        status.filter(2).unwrap().apply(&mut config);
        assert_eq!(config.status, TodoStatusFilter::Done);
        status.filter(1).unwrap().apply(&mut config);
        assert_eq!(config.status, TodoStatusFilter::Open);
        assert!(status.filter(3).is_none());
        let mut entries = [TodoEntry {
            id: "home".into(),
            text: "task".into(),
            priority: 3,
            done: false,
            entity_refs: vec![],
            tags: ["Work", " Home ", "home", "", "Reference"]
                .map(String::from)
                .to_vec(),
        }];
        let tags = Choices::Tags(["Home", "Reference", "Work"].map(String::from).to_vec());
        assert!(tags.matches_entries(&entries));
        assert_eq!(
            [0, 1, 2, 3].map(|i| tags.label(i)),
            ["Clear tags", "Home", "Reference", "Work"]
        );
        tags.filter(1).unwrap().apply(&mut config);
        assert_eq!(config.filter_tags, ["Home"]);
        assert!(tags.checked(1, &config));
        tags.filter(0).unwrap().apply(&mut config);
        assert!(config.filter_tags.is_empty());
        assert!(tags.filter(4).is_none());
        entries[0].tags[0] = "Changed".into();
        assert!(!tags.matches_entries(&entries));
        entries[0].tags.clear();
        assert!(!tags.matches_entries(&entries));
    }

    #[test]
    fn todo_runtime_hints_are_visible_opening_local_and_focus_only_before_activation() {
        let choices = Choices::Tags(
            ["Home", "Reference", "Work", "a", "b", "c", "d"]
                .map(String::from)
                .to_vec(),
        );
        let mut jump = core();
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(170.), px(192.)));
        for index in (0..choices.len()).rev() {
            let bounds = Bounds::new(
                point(px(0.), px((index * 32) as f32)),
                size(px(170.), px(32.)),
            );
            let Some(visible_bounds) = badge_slot(bounds, viewport, px(22.), px(44.), 1.) else {
                continue;
            };
            let (name, kind) = choices.target(index);
            let metadata = TargetMetadata::new(
                jump.id(name),
                choices.label(index).to_owned(),
                kind,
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
        let id = jump.id(choices.target(1).0);
        assert_eq!(jump.controller.hint_for(&id).unwrap().as_str(), "B");
        assert!(selected_option(&core(), &frame, &id, &choices).is_none());
        assert!(selected_option(&jump, &frame, &id, &Choices::Status).is_none());
        assert!(selected_option(&jump, &frame, &jump.id(choices.target(6).0), &choices).is_none());
        *jump.frame.borrow_mut() = Some(frame);
        let mut status = DashboardJumpStatus::default();
        let mut config = TodoWidgetConfig::default();
        let event = PhysicalKeydown {
            hwnd: 1,
            virtual_key: b'B'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let selected = status.child_key(&mut jump, event, |core, frame, id| {
            selected_option(core, frame, id, &choices)
        });
        assert_eq!(selected.selection, Some(1));
        assert!(selected.consumed);
        assert!(config.filter_tags.is_empty());
        let held = status.child_key(
            &mut jump,
            PhysicalKeydown {
                held: true,
                ..event
            },
            |core, frame, id| selected_option(core, frame, id, &choices),
        );
        assert!(held.consumed && held.selection.is_none());
        choices
            .filter(selected.selection.unwrap())
            .unwrap()
            .apply(&mut config);
        assert_eq!(config.filter_tags, ["Home"]);
    }
}
