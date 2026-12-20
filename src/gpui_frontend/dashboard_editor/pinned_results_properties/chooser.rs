//! Pinned Results menus edit typed properties only. An opening keeps its
//! original ordered options and mount across its own checked keyboard edits.
use super::*;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{Icon, IconName};
use multi_launcher::launcher::jump_mode::TargetId;

fn viewport_height(count: usize) -> Pixels {
    px(32. * count.clamp(1, 6) as f32)
}

fn place_above(trigger: Bounds<Pixels>, viewport: Pixels, gap: Pixels, count: usize) -> bool {
    // Four pixels of padding and one border per side, plus Kit's 8px
    // window margin. Keep the default below placement whenever it fits.
    let needed = viewport_height(count) + px(10. + 8.) + gap;
    viewport - trigger.bottom() < needed && trigger.origin.y >= needed
}

impl Choice {
    fn spec(&self) -> (Control, &'static str, &'static str, f32) {
        match self {
            Self::Engine(_) => (Control::Engine, "results-engine", "Search engine", 152.),
            Self::Suggestion(_) => (
                Control::Suggestions,
                "results-suggestions",
                "Pinned query suggestions",
                240.,
            ),
            Self::Mode(_) => (Control::Mode, "results-mode", "Refresh mode", 136.),
            Self::Click(_) => (
                Control::Click,
                "results-click",
                "Pinned result click behavior",
                158.,
            ),
        }
    }

    fn id(&self) -> String {
        // Match the stock opaque key without disclosing a user-authored query.
        let opaque = |s: &str| {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hasher = DefaultHasher::new();
            s.hash(&mut hasher);
            format!("key-{:016x}", hasher.finish())
        };
        match self {
            Self::Engine(value) => format!("pinned-query-results/engine/{}", opaque(value)),
            Self::Suggestion(value) => format!("pinned-query-results/suggestion/{}", opaque(value)),
            Self::Mode(mode) => format!(
                "pinned_query_results/refresh-mode-option/{}",
                mode.to_string().to_ascii_lowercase()
            ),
            Self::Click(ClickBehavior::RunAction) => {
                "pinned-query-results/click-behavior/run".into()
            }
            Self::Click(ClickBehavior::FillQuery) => {
                "pinned-query-results/click-behavior/fill".into()
            }
        }
    }

    fn checked(&self, config: &Config) -> bool {
        match self {
            Self::Engine(name) => name == &config.engine,
            Self::Suggestion(text) => text == &config.query,
            Self::Mode(mode) => *mode == config.refresh_mode,
            Self::Click(action) => *action == config.click_behavior,
        }
    }
}

#[derive(Clone)]
struct MenuReceipt {
    fields: Receipt,
    trigger: FocusHandle,
    popup: FocusHandle,
    choices: Arc<[Choice]>,
}

fn same_options(frozen: &[Choice], current: &[Choice]) -> bool {
    !frozen.is_empty() && frozen == current
}

impl MenuReceipt {
    fn options_current(&self, editor: &Editor, cx: &App) -> bool {
        let Some(choice) = self.choices.first() else {
            return false;
        };
        editor
            .pinned_results_config(self.fields.token)
            .is_some_and(|config| {
                same_options(&self.choices, &editor.result_options(&config, choice, cx))
            })
    }

    fn current(&self, editor: &Editor, cx: &App) -> bool {
        let Some(index) = self.choices.first().and_then(|c| c.spec().0.trigger()) else {
            return false;
        };
        editor.open
            && !editor.busy
            && !editor.unverified
            && !editor.rehosting
            && self.fields.revision == editor.revision
            && self.fields.current(editor)
            && editor
                .current_pinned_results_fields()
                .is_some_and(|fields| {
                    fields.valid
                        && fields.triggers[index] == self.trigger
                        && fields.popups[index] == self.popup
                })
            && !editor.pinned_results_composing(cx)
            && !editor.pinned_results_drag_active()
            && !editor.placement_drag_active()
            && editor.preview_pointer.is_none()
            && self.options_current(editor, cx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    opening: u64,
    revision: u64,
}

pub(in crate::gpui_frontend::dashboard_editor) struct ResultsChooser {
    receipt: MenuReceipt,
    host: HostAuthority,
    jump: scoped_jump::ScopedJump,
    status: jump::Status,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl ResultsChooser {
    fn stamp(&self) -> Stamp {
        Stamp {
            opening: self.jump.generation,
            revision: self.receipt.fields.revision,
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
    choices: &[Choice],
) -> Option<usize> {
    if frame.generation != core.generation {
        return None;
    }
    let index = frame.target_geometry(id)?.metadata.visual_order() as usize;
    (core.id(choices.get(index)?.id()) == *id).then_some(index)
}

fn retain_after_choice(
    pointer: bool,
    before: &Config,
    selected: &Choice,
    after: &Config,
    revision: u64,
    live: u64,
) -> bool {
    if pointer {
        return false;
    }
    let no_op = selected.checked(before)
        || (before.manual_refresh_only
            && before.refresh_mode == RefreshMode::Manual
            && *selected == Choice::Mode(RefreshMode::Auto));
    if no_op {
        before == after && revision == live
    } else {
        live == revision.wrapping_add(1)
            && selected.checked(after)
            && (matches!(selected, Choice::Suggestion(_)) || before.query == after.query)
    }
}

impl Editor {
    pub(super) fn results_options_changed(&self, cx: &App) -> bool {
        self.results_chooser
            .as_ref()
            .is_some_and(|menu| !menu.receipt.options_current(self, cx))
    }

    pub(super) fn results_choice_allowed(
        &self,
        choice: &Choice,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.results_chooser.as_ref().is_some_and(|menu| {
            menu.receipt.choices.contains(choice)
                && self.results_chooser_current(menu.stamp(), window, cx)
        })
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn prune_results_chooser(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.results_chooser.as_ref().is_some_and(|menu| {
            !menu.host.owns(self, window)
                || menu
                    .host
                    .visibility
                    .request_revision
                    .load(Ordering::Acquire)
                    != menu.host.visibility_revision
                || self.host_authority(cx).is_none()
                || window.has_active_dialog(cx)
                || !menu.receipt.current(self, cx)
                || self.pinned_results_pending(cx)
        }) {
            self.results_chooser = None;
        }
    }

    fn dismiss_results_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .results_chooser
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == opening)
        {
            self.results_chooser = None;
            cx.notify();
        }
    }

    fn results_chooser_current(&self, stamp: Stamp, window: &mut Window, cx: &mut App) -> bool {
        self.results_chooser.as_ref().is_some_and(|menu| {
            menu.stamp() == stamp
                && menu.receipt.current(self, cx)
                && !self.pinned_results_pending(cx)
                && self.chooser_owns_input(
                    &menu.host,
                    &menu.receipt.trigger,
                    &menu.receipt.popup,
                    "DashboardResultsChooser",
                    window,
                    cx,
                )
        })
    }

    fn open_results_chooser(
        &mut self,
        mut receipt: MenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A pointer press may have settled these same inputs before the opening.
        if !receipt.fields.current(self) {
            return;
        }
        receipt.fields.revision = self.revision;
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
        // Settle only this mount’s pending values before the popup takes authority.
        if !self.settle_pinned_results_fields(window, cx) {
            return;
        }
        receipt.fields.revision = self.revision;
        if !receipt.current(self, cx)
            || self.pinned_results_pending(cx)
            || !host.owns(self, window)
            || !receipt.popup.is_focused(window)
        {
            return;
        }
        self.jump.retire();
        let jump =
            scoped_jump::ScopedJump::new("dashboard-results-chooser", self.jump.fresh_controller());
        let opening = jump.generation;
        let rows = (0..receipt.choices.len())
            .map(|_| cx.focus_handle())
            .collect();
        let blur = cx.on_focus_out(&receipt.popup, window, move |view, _, _, cx| {
            view.dismiss_results_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_results_chooser(opening, cx);
            }
        });
        self.results_chooser = Some(ResultsChooser {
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

    pub(super) fn result_menu(
        &self,
        jump: &PinnedResultsBindings<'_>,
        fields: &Fields,
        identity: Receipt,
        selected: Choice,
        choices: Arc<[Choice]>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (role, id, accessible_name, width) = selected.spec();
        let Some(index) = role.trigger() else {
            return Empty.into_any_element();
        };
        let trigger = &fields.triggers[index];
        let receipt = MenuReceipt {
            fields: identity,
            trigger: trigger.clone(),
            popup: fields.popups[index].clone(),
            choices,
        };
        let menu = self.results_chooser.as_ref().filter(|menu| {
            menu.receipt.fields.token == fields.token
                && menu.receipt.fields.revision == self.revision
                && menu.receipt.fields.mount.matches(&fields.mount)
                && menu.receipt.trigger == *trigger
                && menu.receipt.popup == receipt.popup
                && menu.receipt.choices == receipt.choices
                && menu.receipt.fields.inputs == receipt.fields.inputs
        });
        let opening = menu.map(|m| m.jump.generation);
        let content = menu.map(|m| self.results_choice_rows(m, &selected, cx));
        let caption = if matches!(&selected, Choice::Suggestion(text) if text.trim().is_empty()) {
            "Pick a query".to_owned()
        } else {
            selected.caption()
        };
        let button = Button::new(id)
            .small()
            .w(px(width))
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
                        Label::new(caption)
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
        let above = fields.above[index].clone();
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
        .track_focus(&fields.popups[index])
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if *open && !disabled && opening.is_none() {
                    view.open_results_chooser(receipt.clone(), window, cx);
                } else if let Some(opening) = opening {
                    view.dismiss_results_chooser(opening, cx);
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
        jump.pinned_result_control(role, trigger, cx)
    }

    fn activate_results_choice(
        &mut self,
        stamp: Stamp,
        index: usize,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.results_chooser_current(stamp, window, cx) {
            return;
        }
        let Some(menu) = &self.results_chooser else {
            return;
        };
        if !pointer && menu.focused(window) != Some(index) {
            return;
        }
        let mut receipt = menu.receipt.clone();
        let Some(selected) = receipt.choices.get(index) else {
            return;
        };
        let Some(before) = self.pinned_results_config(receipt.fields.token) else {
            return;
        };
        let accepted = self.apply_pinned_results_fields(Some(selected.clone()), window, cx)
            && self
                .pinned_results_config(receipt.fields.token)
                .is_some_and(|after| {
                    retain_after_choice(
                        pointer,
                        &before,
                        selected,
                        &after,
                        stamp.revision,
                        self.revision,
                    )
                });
        receipt.fields.revision = self.revision;
        if !accepted || !receipt.current(self, cx) || self.pinned_results_pending(cx) {
            self.dismiss_results_chooser(stamp.opening, cx);
            return;
        }
        if let Some(menu) = self
            .results_chooser
            .as_mut()
            .filter(|menu| menu.stamp() == stamp)
        {
            menu.receipt = receipt;
            menu.status.retire_child(&mut menu.jump);
            menu.jump.frame = Default::default();
            cx.notify();
        }
    }

    fn move_results_choice(
        &self,
        stamp: Stamp,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.results_chooser_current(stamp, window, cx)
            && let Some(menu) = &self.results_chooser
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

    fn confirm_results_choice(
        &mut self,
        stamp: Stamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(index) = self
            .results_chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            self.activate_results_choice(stamp, index, false, window, cx);
        }
    }

    #[inline(never)]
    fn results_choice_rows(
        &self,
        menu: &ResultsChooser,
        selected: &Choice,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let stamp = menu.stamp();
        let mut options = chooser_rows::ChoiceRows::new(&menu.jump, theme);
        let mut list = div()
            .id("dashboard-results-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        for (index, focus) in menu.rows.iter().enumerate() {
            let choice = &menu.receipt.choices[index];
            let label = choice.caption();
            let checked = choice == selected;
            list = list.child(options.row(
                index,
                &label,
                choice.id(),
                checked,
                focus,
                cx,
                move |view, window, cx| {
                    view.activate_results_choice(stamp, index, true, window, cx);
                },
            ));
        }
        let status = menu
            .status
            .child_overlay(&menu.jump, cx, move |view, window, cx| {
                if !view.results_chooser_current(stamp, window, cx) {
                    return None;
                }
                let live = view.results_chooser.as_ref()?;
                Some((&live.status, &live.jump))
            });
        let publisher = options.draft.map(|draft| {
            let published = menu.jump.frame.clone();
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.results_chooser.as_mut().filter(|menu| {
                        Rc::ptr_eq(&published, &menu.jump.frame)
                            && menu.stamp() == stamp
                            && menu.receipt.fields.mount.is_current()
                            && menu.receipt.fields.mount.matches(&view.mount)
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
            .id("dashboard-results-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label(selected.spec().2)
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_results_choice(stamp, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_results_choice(stamp, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.confirm_results_choice(stamp, window, cx);
            }))
            .w(px(selected.spec().3))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("dashboard-results-viewport")
                    .track_focus(&menu.receipt.popup)
                    .key_context("DashboardResultsChooser")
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

    pub(in crate::gpui_frontend) fn handle_results_chooser_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stamp) = self.results_chooser.as_ref().map(ResultsChooser::stamp) else {
            return false;
        };
        if window.default_prevented() || !self.results_chooser_current(stamp, window, cx) {
            return false;
        }
        let Some(menu) = self.results_chooser.as_mut() else {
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
                    self.confirm_results_choice(stamp, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_results_chooser(stamp.opening, cx);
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
        Choice, ClickBehavior, Config, RefreshMode, edited, retain_after_choice, same_options,
        selected_option, texts,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown,
        scoped_jump::{ScopedJump, badge_slot},
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn core() -> ScopedJump {
        ScopedJump::new(
            "dashboard-results-chooser",
            JumpModeController::new(true, Default::default(), Default::default()),
        )
    }

    #[test]
    fn disappearing_or_reordered_options_reject_the_old_opening() {
        for choices in [
            vec![
                Choice::Engine("folders".into()),
                Choice::Engine("omni_search".into()),
            ],
            vec![
                Choice::Suggestion("foldersize".into()),
                Choice::Suggestion("folders list".into()),
            ],
        ] {
            assert!(same_options(&choices, &choices));
            assert!(!same_options(&choices, &[]));
            assert!(!same_options(&choices, &choices[..1]));
            let mut live = choices.clone();
            live.swap(0, 1);
            assert!(!same_options(&choices, &live));
            assert_ne!(choices[0].id(), choices[1].id());
            assert!(!choices[0].id().contains("folders"));
        }
        assert!(!same_options(&[], &[]));
    }

    #[test]
    fn result_selection_rebinds_only_its_exact_revision_and_effective_value() {
        let cfg = Config {
            engine: "folders".into(),
            query: "f list witness".into(),
            refresh_mode: RefreshMode::Throttled,
            refresh_throttle_secs: 7.5,
            click_behavior: ClickBehavior::FillQuery,
            ..Default::default()
        };
        let mut values = texts(&cfg);
        values[super::QUERY] = "f list pending".into();
        let settled = edited(cfg, values, None);
        for choice in [
            Choice::Engine("omni_search".into()),
            Choice::Suggestion("folders list".into()),
            Choice::Click(ClickBehavior::RunAction),
            Choice::Mode(RefreshMode::Manual),
        ] {
            let after = edited(settled.clone(), texts(&settled), Some(&choice));
            assert!(retain_after_choice(false, &settled, &choice, &after, 8, 9));
            assert!(!retain_after_choice(true, &settled, &choice, &after, 8, 9));
            assert!(!retain_after_choice(
                false, &settled, &choice, &after, 8, 10
            ));
            assert!(!retain_after_choice(
                false, &settled, &choice, &settled, 8, 9
            ));
            if !matches!(choice, Choice::Suggestion(_)) {
                assert_eq!(after.query, "f list pending");
            }
        }
        let manual = Config {
            refresh_mode: RefreshMode::Manual,
            manual_refresh_only: true,
            ..settled
        };
        let auto = Choice::Mode(RefreshMode::Auto);
        assert!(retain_after_choice(false, &manual, &auto, &manual, 9, 9));
        assert!(!retain_after_choice(false, &manual, &auto, &manual, 9, 10));
        assert!(!retain_after_choice(
            false,
            &manual,
            &auto,
            &Config::default(),
            9,
            9
        ));
    }

    #[test]
    fn results_hints_use_six_measured_items_and_the_exact_opening_before_fresh_activation() {
        let mut jump = core();
        let choices: Vec<_> = (0..7)
            .map(|i| Choice::Suggestion(format!("folders {i}")))
            .collect();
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
                jump.id(choices[index].id()),
                choices[index].caption(),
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
                    .hint_for(&jump.id(choices[index].id()))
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
        assert_eq!(
            selected_option(&jump, &frame, &id, &[Choice::Mode(RefreshMode::Auto)]),
            None
        );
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
