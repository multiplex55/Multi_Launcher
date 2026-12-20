//! A Pinned Commands chooser owns its opening and frozen option order. Only a
//! checked settings edit can update its expected value while it remains open.
use super::*;
use gpui_kit::base::actions::{Confirm, SelectDown, SelectUp};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::TargetId;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    Action(Row),
    Layout(PinnedLayout),
}

impl Selection {
    fn matches(
        &self,
        rows: &[Row],
        layout: PinnedLayout,
        issued: Option<CatalogRevision>,
        current: Option<CatalogRevision>,
    ) -> bool {
        match self {
            Self::Action(expected) => {
                issued.is_some() && issued == current && rows.contains(expected)
            }
            Self::Layout(expected) => *expected == layout,
        }
    }

    fn current(&self, receipt: &Receipt, view: &Editor, cx: &App) -> bool {
        if !receipt.current(view) {
            return false;
        }
        let Some(Ok(config)) = view.pinned_commands_config(receipt.slot) else {
            return false;
        };
        let Some(rows) = view
            .pinned_commands
            .matching_rows(receipt.slot, &config.action_ids)
        else {
            return false;
        };
        let current = match self {
            Self::Action(_) => view
                .pinned_commands
                .catalog
                .as_ref()
                .map(|c| c.revision)
                .filter(|revision| Some(*revision) == view.pinned_catalog_revision(cx)),
            Self::Layout(_) => None,
        };
        self.matches(rows, config.layout, receipt.catalog, current)
    }
}

enum Choices {
    Actions(Arc<[(String, String)]>),
    Layout,
}

const LAYOUTS: [PinnedLayout; 2] = [PinnedLayout::Grid, PinnedLayout::List];

impl Choices {
    fn len(&self) -> usize {
        match self {
            Self::Actions(items) => items.len(),
            Self::Layout => LAYOUTS.len(),
        }
    }

    // Indices are scoped to this one frozen opening, including duplicate labels.
    fn id(&self, index: usize) -> String {
        match self {
            Self::Actions(_) => format!("action/{index}"),
            Self::Layout => format!("layout/{index}"),
        }
    }

    fn option(&self, index: usize, selected: &Selection) -> Option<(&str, bool)> {
        match (self, selected) {
            (Self::Actions(items), Selection::Action(row)) => {
                let (key, label) = items.get(index)?;
                Some((label, key == &row.key))
            }
            (Self::Layout, Selection::Layout(current)) => {
                let layout = *LAYOUTS.get(index)?;
                Some((layout_caption(layout), layout == *current))
            }
            _ => None,
        }
    }

    fn edit(&self, index: usize, selected: &Selection) -> Option<(Edit, Selection)> {
        match (self, selected) {
            (Self::Actions(items), Selection::Action(row)) => {
                let key = items.get(index)?.0.clone();
                Some((
                    Edit::Replace(row.clone(), key.clone()),
                    Selection::Action(Row {
                        token: row.token,
                        key,
                    }),
                ))
            }
            (Self::Layout, Selection::Layout(_)) => {
                let layout = *LAYOUTS.get(index)?;
                Some((Edit::Layout(layout), Selection::Layout(layout)))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Stamp {
    opening: u64,
    revision: u64,
}

pub(in crate::gpui_frontend::dashboard_editor) struct PinnedChooser {
    receipt: Receipt,
    selection: Selection,
    host: HostAuthority,
    trigger: FocusHandle,
    popup: FocusHandle,
    jump: scoped_jump::ScopedJump,
    status: jump::Status,
    choices: Choices,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    _blur: Subscription,
    _activation: Subscription,
}

impl PinnedChooser {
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
    pub(in crate::gpui_frontend::dashboard_editor) fn prune_pinned_chooser(&mut self, cx: &App) {
        if self
            .pinned_chooser
            .as_ref()
            .is_some_and(|menu| !menu.selection.current(&menu.receipt, self, cx))
        {
            self.pinned_chooser = None;
        }
    }

    pub(super) fn refresh_pinned_chooser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = &self.pinned_chooser else {
            return;
        };
        let catalog = self
            .pinned_commands
            .catalog
            .as_ref()
            .map(|catalog| catalog.revision);
        if !matches!(menu.selection, Selection::Action(_)) || catalog == menu.receipt.catalog {
            return;
        }
        let receipt = Receipt {
            catalog,
            ..menu.receipt.clone()
        };
        let current = menu.selection.current(&receipt, self, cx)
            && self.chooser_owns_input(
                &menu.host,
                &menu.trigger,
                &menu.popup,
                "DashboardPinnedChooser",
                window,
                cx,
            );
        let Some(old) = self.pinned_chooser.take() else {
            return;
        };
        if current {
            // Catalog order can change. The old item focus, key session,
            // row callbacks and frame all belong to the previous opening.
            old.popup.focus(window, cx);
            self.open_pinned_chooser(receipt, old.selection, old.trigger, old.popup, window, cx);
        }
        cx.notify();
    }

    fn dismiss_pinned_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self
            .pinned_chooser
            .as_ref()
            .is_some_and(|menu| menu.jump.generation == opening)
        {
            self.pinned_chooser = None;
            cx.notify();
        }
    }

    fn pinned_chooser_current(&self, stamp: Stamp, window: &mut Window, cx: &mut App) -> bool {
        self.pinned_chooser.as_ref().is_some_and(|menu| {
            menu.stamp() == stamp
                && menu.selection.current(&menu.receipt, self, cx)
                && self.chooser_owns_input(
                    &menu.host,
                    &menu.trigger,
                    &menu.popup,
                    "DashboardPinnedChooser",
                    window,
                    cx,
                )
        })
    }

    fn open_pinned_chooser(
        &mut self,
        receipt: Receipt,
        selection: Selection,
        trigger: FocusHandle,
        popup: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !selection.current(&receipt, self, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.focus.contains(&trigger, window)
            || !popup.is_focused(window)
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
        let choices = match &selection {
            Selection::Action(_) => {
                let Some(catalog) = self.pinned_commands.catalog.as_ref() else {
                    return;
                };
                Choices::Actions(catalog.choices.clone())
            }
            Selection::Layout(_) => Choices::Layout,
        };
        self.jump.retire();
        let jump =
            scoped_jump::ScopedJump::new("dashboard-pinned-chooser", self.jump.fresh_controller());
        let opening = jump.generation;
        let rows = (0..choices.len()).map(|_| cx.focus_handle()).collect();
        let blur = cx.on_focus_out(&popup, window, move |view, _, _, cx| {
            view.dismiss_pinned_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_pinned_chooser(opening, cx);
            }
        });
        self.pinned_chooser = Some(PinnedChooser {
            receipt,
            selection,
            host,
            trigger,
            popup,
            jump,
            status: Default::default(),
            choices,
            rows,
            scroll: ScrollHandle::default(),
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    pub(super) fn pinned_popover(
        &self,
        button: Button,
        receipt: Receipt,
        selection: Selection,
        trigger: FocusHandle,
        popup: FocusHandle,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let menu = self.pinned_chooser.as_ref().filter(|menu| {
            menu.trigger == trigger
                && menu.popup == popup
                && menu.receipt.slot == receipt.slot
                && menu.selection == selection
                && menu.receipt.revision == receipt.revision
        });
        let opening = menu.map(|menu| menu.jump.generation);
        let content = menu.map(|menu| self.pinned_choice_rows(menu, cx));
        let editor = cx.weak_entity();
        let key = match &selection {
            Selection::Action(row) => format!("action-{}", row.token.0),
            Selection::Layout(_) => "layout".into(),
        };
        Popover::new(SharedString::from(format!(
            "dashboard-pinned-{:?}-{key}-{}",
            receipt.slot,
            receipt.mount.generation()
        )))
        .appearance(false)
        .trigger(button)
        .track_focus(&popup)
        .open(opening.is_some() && !disabled)
        .on_open_change(move |open, window, app| {
            let _ = editor.update(app, |view, cx| {
                if *open && !disabled && opening.is_none() {
                    view.open_pinned_chooser(
                        receipt.clone(),
                        selection.clone(),
                        trigger.clone(),
                        popup.clone(),
                        window,
                        cx,
                    );
                } else if let Some(opening) = opening {
                    view.dismiss_pinned_chooser(opening, cx);
                }
            });
        })
        .children(content)
        .into_any_element()
    }

    fn activate_pinned_choice(
        &mut self,
        stamp: Stamp,
        index: usize,
        pointer: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pinned_chooser_current(stamp, window, cx) {
            return;
        }
        let Some(menu) = &self.pinned_chooser else {
            return;
        };
        if !pointer && menu.focused(window) != Some(index) {
            return;
        }
        let Some((edit, next)) = menu.choices.edit(index, &menu.selection) else {
            return;
        };
        let receipt = menu.receipt.clone();
        if !self.apply_pinned_commands_edit(&receipt, edit, window, cx) || pointer {
            self.dismiss_pinned_chooser(stamp.opening, cx);
            return;
        }
        // Advance only this edit's revision. In particular, never adopt a new
        // action catalog, row identity, selection epoch, or host.
        let advanced = Receipt {
            revision: self.revision,
            ..receipt
        };
        if !next.current(&advanced, self, cx) {
            self.dismiss_pinned_chooser(stamp.opening, cx);
            return;
        }
        if let Some(menu) = self
            .pinned_chooser
            .as_mut()
            .filter(|menu| menu.stamp() == stamp)
        {
            menu.receipt = advanced;
            menu.selection = next;
            menu.status.retire_child(&mut menu.jump);
            menu.jump.frame = Default::default();
            cx.notify();
        }
    }

    fn move_pinned_choice(
        &self,
        stamp: Stamp,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pinned_chooser_current(stamp, window, cx)
            && let Some(menu) = &self.pinned_chooser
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

    fn confirm_pinned_choice(&mut self, stamp: Stamp, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self
            .pinned_chooser
            .as_ref()
            .and_then(|menu| menu.focused(window))
        {
            self.activate_pinned_choice(stamp, index, false, window, cx);
        }
    }

    #[inline(never)]
    fn pinned_choice_rows(&self, menu: &PinnedChooser, cx: &mut Context<Self>) -> AnyElement {
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let stamp = menu.stamp();
        let mut options = chooser_rows::ChoiceRows::new(&menu.jump, theme);
        let mut list = div()
            .id("dashboard-pinned-options")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&menu.scroll);
        for (index, focus) in menu.rows.iter().enumerate() {
            let Some((label, checked)) = menu.choices.option(index, &menu.selection) else {
                continue;
            };
            list = list.child(options.row(
                index,
                label,
                menu.choices.id(index),
                checked,
                focus,
                cx,
                move |view, window, cx| {
                    view.activate_pinned_choice(stamp, index, true, window, cx);
                },
            ));
        }
        let status = menu
            .status
            .child_overlay(&menu.jump, cx, move |view, window, cx| {
                if !view.pinned_chooser_current(stamp, window, cx) {
                    return None;
                }
                let live = view.pinned_chooser.as_ref()?;
                Some((&live.status, &live.jump))
            });
        let publisher = options.draft.map(|draft| {
            let published = menu.jump.frame.clone();
            menu.jump
                .publish(draft, cx, move |view, frame, window, cx, changed| {
                    let Some(menu) = view.pinned_chooser.as_mut().filter(|menu| {
                        Rc::ptr_eq(&published, &menu.jump.frame)
                            && menu.stamp() == stamp
                            && menu.receipt.mount.is_current()
                            && menu.receipt.mount.matches(&view.mount)
                    }) else {
                        return;
                    };
                    let owned =
                        window.is_window_active() && menu.popup.contains_focused(window, cx);
                    if menu
                        .status
                        .child_frame(&mut menu.jump, frame, changed, owned)
                    {
                        cx.notify();
                    }
                })
        });
        div()
            .id("dashboard-pinned-chooser")
            .key_context("PopupMenu")
            .role(Role::Menu)
            .aria_label(match &menu.choices {
                Choices::Actions(_) => "Pinned action",
                Choices::Layout => "Pinned layout",
            })
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_pinned_choice(stamp, false, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.move_pinned_choice(stamp, true, window, cx);
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if window.default_prevented() {
                    return;
                }
                cx.stop_propagation();
                view.confirm_pinned_choice(stamp, window, cx);
            }))
            .w(px(match &menu.choices {
                Choices::Actions(_) => 280.,
                Choices::Layout => 110.,
            }))
            .p(px(4.))
            .rounded(px(5.))
            .bg(appearance::to_hsla(palette.panel_surface))
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .child(
                div()
                    .id("dashboard-pinned-viewport")
                    .track_focus(&menu.popup)
                    .key_context("DashboardPinnedChooser")
                    .relative()
                    .w_full()
                    .h(px(32. * menu.rows.len().clamp(1, 6) as f32))
                    .child(list)
                    .children(options.badges)
                    .children(publisher)
                    .children(status),
            )
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn handle_pinned_chooser_key(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stamp) = self.pinned_chooser.as_ref().map(PinnedChooser::stamp) else {
            return false;
        };
        if window.default_prevented() || !self.pinned_chooser_current(stamp, window, cx) {
            return false;
        }
        let Some(menu) = self.pinned_chooser.as_mut() else {
            return false;
        };
        let result = menu
            .status
            .child_key(&mut menu.jump, receipt, |core, frame, id| {
                selected_option(core, frame, id, &menu.choices)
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
                    self.confirm_pinned_choice(stamp, window, cx);
                }
            }
            0x1b => {
                if !receipt.held {
                    self.dismiss_pinned_chooser(stamp.opening, cx);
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
        CatalogRevision, Choices, Edit, PinnedLayout, Row, RowToken, Selection, selected_option,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown,
        scoped_jump::{ScopedJump, badge_slot},
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};

    fn actions() -> Choices {
        Choices::Actions(
            ["Cedar", "Jade", "Linen", "Onyx"]
                .map(|label| (format!("key-{label}"), label.to_owned()))
                .to_vec()
                .into(),
        )
    }

    fn row(token: u64) -> Row {
        Row {
            token: RowToken(token),
            key: "unresolved".into(),
        }
    }

    #[test]
    fn pinned_action_rebinds_only_the_checked_row_and_rejects_stale_catalogs() {
        let catalog = CatalogRevision {
            actions: 12,
            favorites: 4,
        };
        let selected = Selection::Action(row(2));
        let rows = [row(1), row(2)];
        assert!(selected.matches(&rows, PinnedLayout::List, Some(catalog), Some(catalog)));
        assert!(!selected.matches(&rows[..1], PinnedLayout::List, Some(catalog), Some(catalog)));
        for changed in [
            None,
            Some(CatalogRevision {
                actions: 13,
                ..catalog
            }),
            Some(CatalogRevision {
                favorites: 5,
                ..catalog
            }),
        ] {
            assert!(!selected.matches(&rows, PinnedLayout::List, Some(catalog), changed));
        }
        let choices = actions();
        assert_eq!(choices.option(1, &selected), Some(("Jade", false)));
        let (Edit::Replace(expected, key), next) = choices.edit(1, &selected).unwrap() else {
            panic!()
        };
        assert_eq!(expected, rows[1]);
        assert_eq!(key, "key-Jade");
        let updated = [row(1), Row { key, ..row(2) }];
        assert!(!selected.matches(&updated, PinnedLayout::List, Some(catalog), Some(catalog)));
        assert!(next.matches(&updated, PinnedLayout::List, Some(catalog), Some(catalog)));
        assert_eq!(choices.option(1, &next), Some(("Jade", true)));
        assert!(choices.edit(choices.len(), &next).is_none());
    }

    #[test]
    fn pinned_layout_is_independent_of_actions_and_preserves_grid_list_order() {
        let selected = Selection::Layout(PinnedLayout::List);
        assert!(selected.matches(&[], PinnedLayout::List, None, None));
        assert!(!selected.matches(&[], PinnedLayout::Grid, None, None));
        let choices = Choices::Layout;
        assert_eq!(choices.option(0, &selected), Some(("Grid", false)));
        assert_eq!(choices.option(1, &selected), Some(("List", true)));
        assert!(actions().edit(0, &selected).is_none());
        assert!(choices.edit(0, &Selection::Action(row(1))).is_none());
        let (Edit::Layout(PinnedLayout::Grid), next) = choices.edit(0, &selected).unwrap() else {
            panic!()
        };
        assert_eq!(choices.option(0, &next), Some(("Grid", true)));
        assert_eq!(choices.option(1, &next), Some(("List", false)));
    }

    #[test]
    fn pinned_hint_focus_uses_intersecting_rows_and_rejects_a_reopened_catalog() {
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let core = || {
            ScopedJump::new(
                "dashboard-pinned-chooser",
                JumpModeController::new(true, Default::default(), Default::default()),
            )
        };
        let choices = actions();
        let mut jump = core();
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(152.), px(64.)));
        for index in (0..choices.len()).rev() {
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 32. - 17.)),
                size(px(152.), px(32.)),
            );
            let Some(visible_bounds) = badge_slot(bounds, viewport, px(22.), px(44.), 1.) else {
                continue;
            };
            draft.targets.push(JumpTargetGeometry {
                metadata: TargetMetadata::new(
                    jump.id(choices.id(index)),
                    choices
                        .option(index, &Selection::Action(row(1)))
                        .unwrap()
                        .0
                        .to_owned(),
                    TargetKind::Selectable,
                    index as u64,
                ),
                bounds: viewport,
                visible_bounds,
            });
        }
        let frame = draft.finish(None, &[], &jump.controller.alphabet(), metrics);
        assert_eq!(frame.targets.len(), 3);
        assert!(jump.controller.start(&frame));
        for (index, code) in ["A", "B", "C"].into_iter().enumerate() {
            assert_eq!(
                jump.controller
                    .hint_for(&jump.id(choices.id(index)))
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
        assert_eq!(selected_option(&jump, &frame, &id, &choices), Some(1));
        assert_eq!(selected_option(&jump, &frame, &id, &Choices::Layout), None);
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
        for virtual_key in [0x20, 0x0d] {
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
