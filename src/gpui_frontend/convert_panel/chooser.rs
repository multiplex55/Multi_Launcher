//! Controlled unit and format choices with focus-only Jump navigation.
use super::*;
use super::super::dashboard_editor::{ChoiceRows, DashboardJumpStatus};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::{TargetId, TargetKind};

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    mount: MountIdentity,
    revision: u64,
    id: SharedString,
}

pub(super) struct Chooser {
    stamp: Stamp,
    options: Vec<(&'static str, Change)>,
    selected: Option<Change>,
    trigger: FocusHandle,
    popup: FocusHandle,
    rows: Vec<FocusHandle>,
    scroll: ScrollHandle,
    jump: scoped_jump::ScopedJump,
    status: DashboardJumpStatus,
    _blur: Subscription,
    _activation: Subscription,
}

impl Chooser {
    fn opening(&self) -> u64 { self.jump.generation }

    fn target(jump: &scoped_jump::ScopedJump, count: usize, frame: &JumpGeometryFrame, id: &TargetId) -> Option<usize> {
        if frame.generation != jump.generation { return None; }
        let index = usize::try_from(frame.target_geometry(id)?.metadata.visual_order()).ok()?;
        (index < count && jump.id(format!("option/{index}")) == *id).then_some(index)
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<ConvertPanel>) {
        if let Some(row) = self.rows.get(index) {
            self.scroll.scroll_to_item(index);
            row.focus(window, cx);
            cx.notify();
        }
    }
}

impl ConvertPanel {
    pub(super) fn reconcile_chooser(&mut self, mount: MountIdentity, cx: &mut Context<Self>) {
        if let Some(opening) = self.chooser.as_ref().filter(|chooser| {
            chooser.stamp.mount != mount || chooser.stamp.revision != self.session.revision
        }).map(Chooser::opening) {
            self.dismiss_chooser(opening, cx);
        }
    }

    fn chooser_host_current(&self, mount: MountIdentity, window: &Window, cx: &App) -> bool {
        self.mount() == Some(mount)
            && self.editors.as_ref().is_some_and(|editors| editors.host == window.window_handle().window_id())
            && window.is_window_active() && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.floating_workspace.is_mounted(KEY, mount)
                    && root.floating_workspace.focused_window() == Some(KEY)
                    && root.floating_workspace_host_is_current()
            })
    }

    fn chooser_current(&self, opening: u64, window: &Window, cx: &App) -> bool {
        let contexts = window.context_stack();
        self.chooser.as_ref().is_some_and(|chooser| {
            chooser.opening() == opening && chooser.stamp.revision == self.session.revision
                && self.jump.popup.as_ref() == Some(&chooser.stamp.id)
                && self.chooser_host_current(chooser.stamp.mount, window, cx)
                && chooser.popup.contains_focused(window, cx)
        }) && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && context_stack_has_primary(&contexts, "PopupMenu")
            && context_stack_has_primary(&contexts, "ConvertUnitChooser")
    }

    fn dismiss_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self.chooser.as_ref().is_some_and(|chooser| chooser.opening() == opening) {
            self.chooser = None;
            self.jump.popup = None;
            cx.notify();
        }
    }

    fn open_chooser(&mut self, stamp: Stamp, options: Vec<(&'static str, Change)>,
        selected: Option<Change>, trigger: FocusHandle, popup: FocusHandle, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.chooser.is_some() || stamp.revision != self.session.revision || options.is_empty()
            || !self.chooser_host_current(stamp.mount, window, cx) || window.has_active_dialog(cx)
            || !(trigger.is_focused(window) || popup.is_focused(window))
        { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let jump = scoped_jump::ScopedJump::new("convert-unit-chooser", root.read(cx).search_jump_mode.fresh());
        let opening = jump.generation;
        let blur = cx.on_focus_out(&popup, window, move |view, _, _, cx| view.dismiss_chooser(opening, cx));
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() { view.dismiss_chooser(opening, cx); }
        });
        let index = options.iter().position(|(_, change)| Some(*change) == selected).unwrap_or(0);
        let rows = (0..options.len()).map(|_| cx.focus_handle()).collect();
        self.jump.reset();
        self.jump.popup = Some(stamp.id.clone());
        self.chooser = Some(Chooser { stamp, options, selected, trigger, popup, rows,
            scroll: ScrollHandle::new(), jump, status: Default::default(), _blur: blur, _activation: activation });
        let weak = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if view.chooser_current(opening, window, cx) && !window.has_active_dialog(cx)
                    && let Some(chooser) = &view.chooser { chooser.focus(index, window, cx); }
            });
        });
        cx.notify();
    }

    fn choose_option(&mut self, opening: u64, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || !self.chooser_current(opening, window, cx) { return; }
        let Some(chooser) = &self.chooser else { return; };
        let Some((_, change)) = chooser.options.get(index).copied() else { return; };
        let stamp = chooser.stamp.clone();
        let trigger = chooser.trigger.clone();
        self.selection.select(stamp.id.clone(), stamp.mount, stamp.revision, change);
        let choice = self.selection.dismiss(&stamp.id, stamp.mount);
        self.dismiss_chooser(opening, cx);
        trigger.focus(window, cx);
        if let Some(choice) = choice { self.apply(choice.mount, choice.revision, choice.change, window, cx); }
    }

    pub(super) fn unit_chooser_selector(&self, id: String, label: &'static str, selected: Option<Change>,
        options: Vec<(&'static str, Change)>, mount: MountIdentity, cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = SharedString::from(id);
        let name = id.to_string();
        let format = matches!(selected, Some(Change::Preference(prefs::Edit::Format(_))));
        let focus = if format { self.reveal.format.clone() } else { self.jump.selector_focus(&name, cx) };
        let popup = self.jump.selector_focus(&format!("popup/{name}"), cx);
        let opening = self.chooser.as_ref().filter(|c| c.stamp.id == id).map(Chooser::opening);
        let content = self.chooser.as_ref().filter(|c| Some(c.opening()) == opening
            && c.stamp.revision == self.session.revision).map(|c| chooser_options(c, cx));
        let trigger = Button::new(id.clone()).track_focus(&focus).small()
            .label(format!("{label}  ▾")).disabled(options.is_empty());
        let weak = cx.weak_entity();
        let pointer = weak.clone();
        let stamp = Stamp { mount, revision: self.session.revision, id: id.clone() };
        let trigger_focus = focus.clone();
        let open_focus = popup.clone();
        let popover = Popover::new(format!("{name}-popover")).appearance(false).trigger(trigger)
            .track_focus(&popup).open(opening.is_some() && !options.is_empty())
            .on_open_change(move |open, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if *open && opening.is_none() {
                        view.open_chooser(stamp.clone(), options.clone(), selected,
                            trigger_focus.clone(), open_focus.clone(), window, cx);
                    } else if !*open && let Some(opening) = opening { view.dismiss_chooser(opening, cx); }
                });
            }).children(content);
        let trigger_focus = focus.clone();
        let trigger = div().capture_any_mouse_down(move |event, window, app| {
            if event.button == MouseButton::Left && pointer.upgrade().is_some_and(|view| {
                let view = view.read(app);
                view.mount() == Some(mount)
            }) { trigger_focus.focus(window, app); }
        }).child(popover);
        let trigger = self.reveal_wrapper(&focus, false, mount, cx).child(trigger);
        self.jump.wrap(&name, label, TargetKind::ComboBox, focus, trigger, opening.is_none(), cx)
    }

    pub(in crate::gpui_frontend) fn handle_convert_chooser_key(
        &mut self, key: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(opening) = self.chooser.as_ref().map(Chooser::opening) else { return false; };
        if !self.chooser_current(opening, window, cx) || window.has_active_dialog(cx) || window.default_prevented() {
            return false;
        }
        let Some(chooser) = self.chooser.as_mut() else { return false; };
        let count = chooser.rows.len();
        let result = chooser.status.child_key(&mut chooser.jump, key, |jump, frame, id| Chooser::target(jump, count, frame, id));
        if let Some(index) = result.selection { chooser.focus(index, window, cx); }
        if result.repaint { cx.notify(); }
        if result.consumed { return true; }
        if key.modifiers != Modifiers::default() { return false; }
        match key.virtual_key {
            0x26 | 0x28 => {
                let count = chooser.rows.len();
                if count == 0 { return false; }
                let index = chooser.focused(window).unwrap_or(0);
                chooser.focus(if key.virtual_key == 0x28 { (index + 1) % count }
                    else { (index + count - 1) % count }, window, cx);
            }
            0x0d | 0x20 if !key.held => {
                if let Some(index) = chooser.focused(window) { self.choose_option(opening, index, window, cx); }
            }
            0x1b if !key.held => {
                let trigger = chooser.trigger.clone();
                self.dismiss_chooser(opening, cx);
                trigger.focus(window, cx);
            }
            0x0d | 0x20 | 0x1b => {}
            _ => return false,
        }
        true
    }
}

#[inline(never)]
fn chooser_options(chooser: &Chooser, cx: &mut Context<ConvertPanel>) -> AnyElement {
    let opening = chooser.opening();
    let theme = appearance::current(cx);
    let mut choices = ChoiceRows::new(&chooser.jump, theme);
    let mut list = div().id("convert-chooser-list").flex().flex_col().w_full()
        .max_h(px(260.)).overflow_y_scroll().track_scroll(&chooser.scroll);
    for (index, (label, change)) in chooser.options.iter().copied().enumerate() {
        list = list.child(choices.row_with_kind(index, label, format!("option/{index}"),
            Some(change) == chooser.selected, &chooser.rows[index], TargetKind::Selectable, cx,
            move |view: &mut ConvertPanel, window, cx| view.choose_option(opening, index, window, cx)));
    }
    let status = chooser.status.child_overlay(&chooser.jump, cx, move |view: &ConvertPanel, window, cx| {
        if !view.chooser_current(opening, window, cx) { return None; }
        let chooser = view.chooser.as_ref()?;
        Some((&chooser.status, &chooser.jump))
    });
    let publisher = choices.draft.map(|draft| {
        let slot = chooser.jump.frame.clone();
        chooser.jump.publish(draft, cx, move |view: &mut ConvertPanel, frame, window, cx, changed| {
            let owned = view.chooser_current(opening, window, cx);
            let Some(chooser) = view.chooser.as_mut().filter(|c| c.opening() == opening
                && Rc::ptr_eq(&slot, &c.jump.frame)) else { return; };
            if chooser.status.child_frame(&mut chooser.jump, frame, changed, owned) { cx.notify(); }
        })
    });
    div().id("convert-unit-chooser").key_context("PopupMenu").role(Role::Menu).aria_label("Conversion options")
        .w(px(200.)).p(px(4.)).rounded(px(5.))
        .bg(appearance::to_hsla(theme.palette.panel_surface)).border_1()
        .border_color(appearance::to_hsla(theme.palette.control_border))
        .child(div().id("convert-unit-chooser-viewport").track_focus(&chooser.popup)
            .key_context("ConvertUnitChooser").relative().child(list).children(choices.badges))
        .children(publisher).children(status).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn option_targets_resolve_only_their_measured_opening() {
        let jump = scoped_jump::ScopedJump::new("convert-unit-chooser",
            JumpModeController::new(true, Default::default(), Default::default()));
        let mut draft = JumpGeometryDraft::new(jump.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(100.)));
        let bounds = Bounds::new(point(px(0.), px(32.)), size(px(180.), px(32.)));
        let id = jump.id("option/1");
        let metadata = TargetMetadata::new(id.clone(), "Second", TargetKind::Selectable, 1);
        draft.targets.push(clipped_jump_geometry(metadata, bounds, viewport).unwrap());
        let frame = draft.finish(None, &[], &jump.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics);
        assert_eq!(Chooser::target(&jump, 2, &frame, &id), Some(1));
        assert_eq!(Chooser::target(&jump, 1, &frame, &id), None);
        assert_eq!(Chooser::target(&jump, 2, &frame, &jump.id("option/0")), None);
        let replacement = scoped_jump::ScopedJump::new("convert-unit-chooser",
            JumpModeController::new(true, Default::default(), Default::default()));
        assert_eq!(Chooser::target(&replacement, 2, &frame, &id), None);
    }

    #[::core::prelude::v1::test]
    fn chooser_stamp_rejects_changed_filter_revision_mount_and_selector() {
        let stamp = Stamp { mount: MountIdentity { generation: 1, session_epoch: 2 },
            revision: 3, id: "convert-from".into() };
        assert!(stamp == stamp.clone());
        assert!(stamp != Stamp { revision: 4, ..stamp.clone() });
        assert!(stamp != Stamp { mount: MountIdentity { generation: 2, ..stamp.mount }, ..stamp.clone() });
        assert!(stamp != Stamp { id: "convert-target-0".into(), ..stamp.clone() });
    }
}
