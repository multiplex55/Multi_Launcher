//! One controlled child per editor. Popup focus and checked draft values are
//! independent, including after a keyboard edit leaves Widget type open.
use super::*;
use crate::gpui_frontend::scoped_jump::badge_slot;
use gpui_kit::accesskit::Toggled;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind, TargetMetadata};

impl MenuKind {
    fn choices(self) -> Vec<String> {
        match self {
            Self::Widget => WidgetRegistry::with_defaults().names(),
            Self::Overflow => ["scroll", "clip", "auto"].map(str::to_owned).to_vec(),
        }
    }

    fn option_name(self, value: &str) -> String {
        match self {
            Self::Widget => format!("widget/{value}"),
            Self::Overflow => format!("option/{value}"),
        }
    }

    fn caption(self) -> &'static str {
        match self {
            Self::Widget => "Widget type",
            Self::Overflow => "Overflow policy",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Activation {
    Pointer,
    Enter,
    Space,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Effect {
    Keep,
    Close,
    CommitOpen,
    CommitClosed,
}

fn effect(kind: MenuKind, activation: Activation) -> Effect {
    match (kind, activation) {
        (MenuKind::Overflow, Activation::Space) => Effect::Keep,
        (MenuKind::Overflow, _) => Effect::Close,
        (MenuKind::Widget, Activation::Pointer) => Effect::CommitClosed,
        (MenuKind::Widget, _) => Effect::CommitOpen,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Owner {
    opening: u64,
    token: SlotToken,
    kind: MenuKind,
    revision: u64,
}

#[derive(Clone, Copy)]
struct Choice {
    owner: Owner,
    index: usize,
}

impl Choice {
    fn accepts(
        self,
        live: Owner,
        count: usize,
        activation: Activation,
        focused: Option<usize>,
    ) -> bool {
        self.owner == live
            && self.index < count
            && (activation == Activation::Pointer || focused == Some(self.index))
    }
}

pub(in crate::gpui_frontend::dashboard_editor) struct SlotChooser {
    receipt: WidgetMenuReceipt,
    opening: MenuOpening,
    popup: FocusHandle,
    jump: scoped_jump::ScopedJump,
    names: Vec<String>,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl SlotChooser {
    fn owner(&self) -> Owner {
        Owner {
            opening: self.jump.generation,
            token: self.receipt.token,
            kind: self.receipt.kind,
            revision: self.receipt.target.revision,
        }
    }

    fn mounted(&self, view: &Editor) -> bool {
        self.receipt.current(view)
            && view
                .slot_labels
                .get(&self.receipt.token)
                .is_some_and(|field| {
                    let state = field.menu(self.receipt.kind);
                    state.epoch.get() == self.opening.generation && state.popup == self.popup
                })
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
    names: &[String],
    kind: MenuKind,
) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = frame.target_geometry(id)?.metadata.visual_order() as usize;
    (core.id(kind.option_name(names.get(index)?)) == *id).then_some(index)
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn prune_slot_chooser(&mut self) {
        if self
            .slot_chooser
            .as_ref()
            .is_some_and(|menu| !menu.mounted(self))
        {
            self.slot_chooser = None;
        }
    }

    fn dismiss_slot_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .slot_chooser
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == opening)
        {
            self.slot_chooser = None;
            cx.notify();
        }
    }

    pub(super) fn slot_chooser_current(
        &self,
        opening: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(menu) = &self.slot_chooser else {
            return false;
        };
        let contexts = window.context_stack();
        menu.jump.generation == opening
            && menu.mounted(self)
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && menu.opening.host.owns(self, window)
            && menu
                .opening
                .host
                .visibility
                .request_revision
                .load(Ordering::Acquire)
                == menu.opening.host.visibility_revision
            && self.focus.contains(&menu.receipt.trigger, window)
            && (menu.popup.is_focused(window) || menu.popup.contains_focused(window, cx))
            && context_stack_has_primary(&contexts, "DashboardSlotChooser")
            && context_stack_has_primary(&contexts, "PopupMenu")
            && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && self.tracked_host(root, menu.opening.host.native)
                    && (self.popout
                        || (!root.root_menu_or_dialog_open(&contexts)
                            && root
                                .floating_workspace
                                .is_mounted(FLOATING_KEY, self.floating_mount_identity())
                            && root.floating_workspace.active_capture().is_none()))
            })
    }

    fn open_slot_chooser(
        &mut self,
        mut receipt: WidgetMenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !receipt.current(self)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.focus.contains(&receipt.trigger, window)
            || self.slot_chooser.is_some()
        {
            return;
        }
        let Some(host) = self
            .host_authority(cx)
            .filter(|host| host.owns(self, window))
        else {
            return;
        };
        let Some(field) = self.slot_labels.get(&receipt.token) else {
            return;
        };
        let state = field.menu(receipt.kind);
        let popup = state.popup.clone();
        if !popup.is_focused(window) {
            return;
        }
        if receipt.kind == MenuKind::Widget {
            // An attached editor refuses parent edits while PopupMenu owns
            // input. Settle pending fields before mounting the child context,
            // then bind its first receipt to that exact resulting revision.
            if !receipt.settle_widget_fields(self, window, cx) {
                return;
            }
            let Some(target) = self.menu_target(receipt.token) else {
                return;
            };
            if target.expected.widget != receipt.target.expected.widget {
                return;
            }
            receipt.target = target;
            if !receipt.current(self) || !host.owns(self, window) || !popup.is_focused(window) {
                return;
            }
        }
        let Some(field) = self.slot_labels.get(&receipt.token) else {
            return;
        };
        let state = field.menu(receipt.kind);
        let generation = state.epoch.get().wrapping_add(1);
        state.epoch.set(generation);
        self.jump.retire();
        let jump =
            scoped_jump::ScopedJump::new("dashboard-slot-chooser", self.jump.fresh_controller());
        let opening = jump.generation;
        let names = receipt.kind.choices();
        let rows = names.iter().map(|_| cx.focus_handle()).collect();
        let blur = cx.on_focus_out(&popup, window, move |view, _, _, cx| {
            view.dismiss_slot_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_slot_chooser(opening, cx);
            }
        });
        self.slot_chooser = Some(SlotChooser {
            receipt,
            opening: MenuOpening { generation, host },
            popup,
            jump,
            names,
            rows,
            scroll: ScrollHandle::default(),
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    pub(super) fn slot_popover(
        &self,
        trigger: Button,
        state: &MenuState,
        receipt: WidgetMenuReceipt,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = self.slot_chooser.as_ref().filter(|menu| {
            menu.receipt.trigger == receipt.trigger
                && menu.receipt.token == receipt.token
                && menu.receipt.kind == receipt.kind
        });
        let opening = menu.map(|menu| menu.jump.generation);
        let content = menu.map(|menu| self.slot_choice_rows(menu, cx));
        let editor = cx.weak_entity();
        Popover::new(SharedString::from(format!(
            "dashboard-slot-{:?}-{:?}-{}",
            receipt.token,
            receipt.kind,
            receipt.mount.generation()
        )))
        .appearance(false)
        .trigger(trigger)
        .track_focus(&state.popup)
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if *open && !disabled && opening.is_none() {
                    view.open_slot_chooser(receipt.clone(), window, cx);
                } else if let Some(opening) = opening {
                    view.dismiss_slot_chooser(opening, cx);
                }
            });
        })
        .children(content)
        .into_any_element()
    }

    fn activate_slot_choice(
        &mut self,
        choice: Choice,
        activation: Activation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opening = choice.owner.opening;
        if !self.slot_chooser_current(opening, window, cx) {
            return;
        }
        let Some(menu) = &self.slot_chooser else {
            return;
        };
        if !choice.accepts(
            menu.owner(),
            menu.names.len(),
            activation,
            menu.focused(window),
        ) {
            return;
        }
        let value = menu.names[choice.index].clone();
        let receipt = menu.receipt.clone();
        match effect(receipt.kind, activation) {
            Effect::Keep => {}
            Effect::Close => self.dismiss_slot_chooser(opening, cx),
            Effect::CommitClosed => {
                let issued = menu.opening.clone();
                let focus = window.focused(cx);
                self.dismiss_slot_chooser(opening, cx);
                window.on_next_frame(move |window, app| {
                    receipt.deliver(value, issued, focus, 2, window, app)
                });
            }
            Effect::CommitOpen => {
                if receipt.apply_widget(self, &value, Some(opening), window, cx) {
                    // Only this checked edit can advance the open menu's receipt.
                    let Some(target) = self
                        .menu_target(receipt.token)
                        .filter(|target| target.expected.widget == value)
                    else {
                        self.dismiss_slot_chooser(opening, cx);
                        return;
                    };
                    if let Some(menu) = self
                        .slot_chooser
                        .as_mut()
                        .filter(|menu| menu.owner() == choice.owner)
                    {
                        menu.receipt.target = target;
                        cx.notify();
                    }
                }
            }
        }
    }

    fn move_slot_choice(
        &self,
        opening: u64,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.slot_chooser_current(opening, window, cx)
            && let Some(menu) = &self.slot_chooser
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

    fn confirm_slot_choice(
        &mut self,
        opening: u64,
        activation: Activation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(menu) = self
            .slot_chooser
            .as_ref()
            .filter(|menu| menu.jump.generation == opening)
            && let Some(index) = menu.focused(window)
        {
            self.activate_slot_choice(
                Choice {
                    owner: menu.owner(),
                    index,
                },
                activation,
                window,
                cx,
            );
        }
    }

    #[inline(never)]
    fn slot_choice_rows(&self, menu: &SlotChooser, cx: &mut Context<Self>) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let opening = menu.jump.generation;
        let draft = menu.jump.begin();
        let mut list = div()
            .id("dashboard-slot-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        let mut badges = Vec::new();
        for (index, label) in menu.names.iter().enumerate() {
            let choice = Choice {
                owner: menu.owner(),
                index,
            };
            let checked = match menu.receipt.kind {
                MenuKind::Widget => label == &menu.receipt.target.expected.widget,
                MenuKind::Overflow => label == menu.receipt.target.expected.overflow.as_str(),
            };
            let row = div()
                .id(("dashboard-slot-option", index))
                .role(Role::MenuItem)
                .aria_label(label.clone())
                .aria_toggled(if checked {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .track_focus(&menu.rows[index])
                .flex()
                .items_center()
                .justify_between()
                .w_full()
                .h(px(32.))
                .px(px(6.))
                .rounded(px(3.))
                .border_1()
                .border_color(gpui::transparent_black())
                .when(checked, |row| {
                    row.bg(appearance::to_hsla(palette.selection_fill))
                })
                .hover(|row| row.bg(appearance::to_hsla(palette.control_hover_fill)))
                .focus(|row| row.border_color(appearance::to_hsla(palette.focus)))
                .child(Label::new(label.clone()).text_sm().truncate())
                .when(checked, |row| row.child("✓"))
                .on_mouse_down(MouseButton::Left, |_, _, app| app.stop_propagation())
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.activate_slot_choice(choice, Activation::Pointer, window, cx);
                }));
            let Some(draft) = draft.clone() else {
                list = list.child(row);
                continue;
            };
            let id = menu.jump.id(menu.receipt.kind.option_name(label));
            if let Some(badge) = jump_hint_badge(
                menu.jump.controller.hint_for(&id),
                &id,
                opening,
                menu.jump.frame.clone(),
                palette,
                theme.metrics,
            ) {
                // Kit labels default to their call-site ID. These badges share
                // a viewport, so each needs its own accessibility identity.
                badges.push(
                    div()
                        .id(("dashboard-slot-hint", index))
                        .absolute()
                        .inset_0()
                        .child(badge),
                );
            }
            let meta = TargetMetadata::new(id, label.clone(), TargetKind::Selectable, index as u64);
            let height = px(jump_mode::jump_badge_height(theme.metrics));
            let inset = px(jump_mode::jump_badge_width(4, theme.metrics) + 2.);
            list = list.child(JumpGeometryElement::observe(
                row,
                meta,
                move |target, window, _| {
                    let Some(mut target) = target else { return };
                    let viewport = window.content_mask().bounds;
                    let Some(slot) = badge_slot(
                        target.visible_bounds,
                        viewport,
                        height,
                        inset,
                        window.scale_factor(),
                    ) else {
                        return;
                    };
                    target.bounds = viewport;
                    target.visible_bounds = slot;
                    draft.borrow_mut().targets.push(target);
                },
            ));
        }
        let publisher = draft.map(|draft| {
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.slot_chooser.as_mut().filter(|menu| {
                        menu.jump.generation == opening
                            && menu.receipt.mount.is_current()
                            && menu.receipt.mount.matches(&view.mount)
                    }) else {
                        return;
                    };
                    let controller = &mut menu.jump.controller;
                    if !window.is_window_active() || !menu.popup.contains_focused(window, cx) {
                        if controller.retire() {
                            cx.notify();
                        }
                    } else if controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                    {
                        cx.notify();
                    }
                })
        });
        div()
            .id("dashboard-slot-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label(menu.receipt.kind.caption())
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                cx.stop_propagation();
                view.move_slot_choice(opening, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                cx.stop_propagation();
                view.move_slot_choice(opening, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                cx.stop_propagation();
                view.confirm_slot_choice(opening, Activation::Enter, window, cx);
            }))
            .w(px(match menu.receipt.kind {
                MenuKind::Widget => 164.,
                MenuKind::Overflow => 100.,
            }))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("dashboard-slot-viewport")
                    .track_focus(&menu.popup)
                    .key_context("DashboardSlotChooser")
                    .relative()
                    .w_full()
                    .h(px(32. * menu.names.len().min(6) as f32))
                    .child(list)
                    .children(badges)
                    .children(publisher),
            )
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_slot_chooser_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(opening) = self.slot_chooser.as_ref().map(|menu| menu.jump.generation) else {
            return false;
        };
        if !self.slot_chooser_current(opening, window, cx) {
            return false;
        }
        let Some(menu) = self.slot_chooser.as_mut() else {
            return false;
        };
        let core = &mut menu.jump;
        if core.controller.should_process_key_down(receipt) {
            let slot = core.frame.clone();
            let frame = slot.borrow();
            let retired = core.controller.reconcile_frame(frame.as_ref());
            let result = core
                .controller
                .process_key_down(receipt, frame.as_ref(), opening);
            let selection = result.selected_target.as_ref().and_then(|id| {
                selected_option(core, frame.as_ref()?, id, &menu.names, menu.receipt.kind)
            });
            drop(frame);
            if let Some(index) = selection {
                menu.focus(index, window, cx);
            }
            if retired || result.repaint {
                cx.notify();
            }
            if result.consumed {
                return true;
            }
        }
        if receipt.modifiers != Modifiers::default() {
            return false;
        }
        match receipt.virtual_key {
            0x0d | 0x20 => {
                if !receipt.held {
                    let activation = if receipt.virtual_key == 0x20 {
                        Activation::Space
                    } else {
                        Activation::Enter
                    };
                    self.confirm_slot_choice(opening, activation, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_slot_chooser(opening, cx);
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Activation, Choice, Effect, MenuKind, Owner, badge_slot, effect, selected_option};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown,
        scoped_jump::ScopedJump, utility_mount::MountOwner,
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::dashboard::widgets::WidgetRegistry;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn core() -> ScopedJump {
        ScopedJump::new(
            "dashboard-slot-chooser",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    fn fixture() -> DashboardDraft {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"grid":{"rows":2,"cols":2},"slots":[
            {"widget":"weather_site","row":0,"col":0},
            {"widget":"pinned_commands","row":1,"col":0}
        ]}"#,
        )
        .unwrap();
        DashboardDraft::load(&path).unwrap()
    }

    #[test]
    fn dashboard_widget_chooser_uses_the_settled_label_then_rebinds_after_keyboard_edits() {
        use super::MenuTarget;
        let mut draft = fixture();
        let token = draft.slots()[0].token;
        let registry = WidgetRegistry::with_defaults();
        let pressed = MenuTarget::read(&draft, token, 4).unwrap();
        assert!(
            draft
                .set_slot_label(token, &pressed.expected, &pressed.label, "last edit")
                .unwrap()
        );
        assert!(
            draft
                .set_slot_widget(
                    token,
                    &pressed.expected,
                    &pressed.label,
                    "calendar",
                    &registry
                )
                .is_err()
        );
        for (revision, name) in [(5, "calendar"), (6, "clipboard_recent")] {
            let settled = MenuTarget::read(&draft, token, revision).unwrap();
            assert_eq!(settled.revision, revision);
            assert_eq!(settled.label, "last edit");
            assert!(
                draft
                    .set_slot_widget(token, &settled.expected, &settled.label, name, &registry)
                    .unwrap()
            );
            assert_eq!(draft.slots()[0].slot.widget, name);
        }
        assert_eq!(draft.slots()[1].slot.widget, "pinned_commands");
    }

    #[test]
    fn dashboard_chooser_rejects_stale_popup_slot_kind_revision_and_focus() {
        let draft = fixture();
        let owner = Owner {
            opening: 5,
            token: draft.slots()[0].token,
            kind: MenuKind::Widget,
            revision: 10,
        };
        let choice = Choice { owner, index: 1 };
        assert!(choice.accepts(owner, 3, Activation::Pointer, None));
        assert!(choice.accepts(owner, 3, Activation::Space, Some(1)));
        assert!(!choice.accepts(owner, 3, Activation::Enter, Some(2)));
        assert!(!choice.accepts(owner, 1, Activation::Pointer, None));
        for stale in [
            Owner {
                opening: 6,
                ..owner
            },
            Owner {
                token: draft.slots()[1].token,
                ..owner
            },
            Owner {
                kind: MenuKind::Overflow,
                ..owner
            },
            Owner {
                revision: 11,
                ..owner
            },
        ] {
            assert!(!choice.accepts(stale, 3, Activation::Pointer, Some(1)));
            assert!(!choice.accepts(stale, 3, Activation::Space, Some(1)));
        }
        let mounts = MountOwner::default();
        let issued = mounts.attach();
        let next = mounts.attach();
        assert!(!issued.is_current() && !issued.matches(&next));
    }

    #[test]
    fn dashboard_chooser_keyboard_and_pointer_follow_stock_commit_and_close_rules() {
        for key in [Activation::Space, Activation::Enter] {
            assert_eq!(effect(MenuKind::Widget, key), Effect::CommitOpen);
        }
        assert_eq!(
            effect(MenuKind::Widget, Activation::Pointer),
            Effect::CommitClosed
        );
        assert_eq!(effect(MenuKind::Overflow, Activation::Space), Effect::Keep);
        for action in [Activation::Enter, Activation::Pointer] {
            assert_eq!(effect(MenuKind::Overflow, action), Effect::Close);
        }
    }

    #[test]
    fn dashboard_chooser_hint_resolves_only_the_intersecting_live_option() {
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        for kind in [MenuKind::Widget, MenuKind::Overflow] {
            let names = kind.choices();
            match kind {
                MenuKind::Widget => {
                    assert_eq!(names, WidgetRegistry::with_defaults().names());
                    assert_eq!(
                        &names[1..4],
                        &["calendar", "clipboard_recent", "clipboard_snippets"]
                    );
                }
                MenuKind::Overflow => assert_eq!(names, ["scroll", "clip", "auto"]),
            }
            let mut jump = core();
            let mut draft = JumpGeometryDraft::new(jump.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(152.), px(64.)));
            for (i, name) in names.iter().enumerate().rev() {
                let bounds = Bounds::new(
                    point(px(0.), px(i as f32 * 32. - 17.)),
                    size(px(152.), px(32.)),
                );
                let Some(visible_bounds) = badge_slot(bounds, viewport, px(22.), px(44.), 1.)
                else {
                    continue;
                };
                let id = jump.id(kind.option_name(name));
                draft.targets.push(JumpTargetGeometry {
                    metadata: TargetMetadata::new(
                        id,
                        name.clone(),
                        TargetKind::Selectable,
                        i as u64,
                    ),
                    bounds: viewport,
                    visible_bounds,
                });
            }
            let frame = draft.finish(None, &[], &jump.controller.alphabet, metrics);
            assert_eq!(frame.targets.len(), 3);
            assert!(jump.controller.start(&frame));
            for (name, code) in names.iter().zip(["A", "B", "C"]) {
                assert_eq!(
                    jump.controller
                        .hint_for(&jump.id(kind.option_name(name)))
                        .unwrap()
                        .as_str(),
                    code
                );
            }
            let event = PhysicalKeydown {
                hwnd: 1,
                virtual_key: b'B'.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let result = jump
                .controller
                .process_key_down(event, Some(&frame), jump.generation);
            let id = result.selected_target.unwrap();
            assert_eq!(selected_option(&jump, &frame, &id, &names, kind), Some(1));
            assert_eq!(selected_option(&core(), &frame, &id, &names, kind), None);
            let repeat = jump.controller.process_key_down(
                PhysicalKeydown {
                    held: true,
                    ..event
                },
                Some(&frame),
                jump.generation,
            );
            assert!(repeat.consumed && repeat.selected_target.is_none());
            let fresh = jump.controller.process_key_down(
                PhysicalKeydown {
                    virtual_key: 0x20,
                    ..event
                },
                Some(&frame),
                jump.generation,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }
}
