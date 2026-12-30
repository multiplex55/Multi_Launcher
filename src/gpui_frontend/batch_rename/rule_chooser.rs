//! The rule type is a retained choice. Adding a rule remains a separate action.
use super::*;
use super::super::{
    dashboard_editor::{ChoiceRows, DashboardJumpStatus},
    scoped_jump::ScopedJump,
};
use gpui_kit::component::popover::Popover;
use multi_launcher::launcher::jump_mode::TargetId;
use std::rc::Rc;

fn label(kind: RuleKind) -> &'static str {
    match kind {
        RuleKind::Number => "Number sequence",
        other => other.label(),
    }
}

fn target(kind: RuleKind) -> &'static str {
    match kind {
        RuleKind::Prefix => "option/prefix",
        RuleKind::Suffix => "option/suffix",
        RuleKind::Number => "option/number",
        RuleKind::LiteralReplace => "option/literal-replace",
        RuleKind::RegexReplace => "option/regex-replace",
        RuleKind::Lowercase => "option/lowercase",
        RuleKind::Uppercase => "option/uppercase",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    mount: MountIdentity,
    revision: u64,
    selected: RuleKind,
}

pub(super) struct Chooser {
    stamp: Stamp,
    popup: FocusHandle,
    rows: [FocusHandle; 7],
    jump: ScopedJump,
    status: DashboardJumpStatus,
    _blur: Subscription,
    _activation: Subscription,
}

impl Chooser {
    pub(super) fn opening(&self) -> u64 {
        self.jump.generation
    }

    fn focused(&self, window: &Window) -> Option<usize> {
        self.rows.iter().position(|row| row.is_focused(window))
    }

    fn focus(&self, index: usize, window: &mut Window, cx: &mut Context<BatchRenameView>) {
        if let Some(row) = self.rows.get(index) {
            row.focus(window, cx);
            cx.notify();
        }
    }
}

fn selected_target(core: &ScopedJump, frame: &JumpGeometryFrame, id: &TargetId) -> Option<RuleKind> {
    if frame.generation != core.generation {
        return None;
    }
    let index = usize::try_from(frame.target_geometry(id)?.metadata.visual_order()).ok()?;
    let kind = *RuleKind::ALL.get(index)?;
    (core.id(target(kind)) == *id).then_some(kind)
}

impl BatchRenameView {
    fn rule_choice_stamp(&self) -> Stamp {
        Stamp { mount: self.mount, revision: self.revision, selected: self.new_rule_kind }
    }

    pub(super) fn rule_controls_enabled(&self) -> bool {
        self.current(self.mount) && self.picker.is_none() && self.confirmation.is_none()
            && !runtime(&self.worker).operation_active
    }

    fn rule_chooser_current(&self, opening: u64, window: &Window, cx: &App) -> bool {
        let contexts = window.context_stack();
        self.rule_chooser.as_ref().is_some_and(|chooser| {
            chooser.opening() == opening && chooser.stamp == self.rule_choice_stamp()
        }) && self.rule_controls_enabled()
            && self.is_mounted_in(window.window_handle().window_id(), self.popout)
            && window.is_window_active() && !window.has_active_prompt()
            && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.rule_popup_focus.contains_focused(window, cx)
            && context_stack_has_primary(&contexts, "PopupMenu")
            && context_stack_has_primary(&contexts, "BatchRenameRuleChooser")
            && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                && checked_active_dialog_owner(window).ok().flatten() == Some(native))
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                self.popout || (root.floating_workspace.active_capture().is_none()
                    && root.floating_workspace.focused_window() == Some(KEY))
            })
    }

    fn open_rule_chooser(&mut self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        let contexts = window.context_stack();
        // The popover moves focus to its tracked handle before reporting the
        // opening. The trigger or that exact popup must own the transition.
        let opening_focused = self.rule_trigger.is_focused(window)
            || self.rule_popup_focus.is_focused(window);
        if !self.current(mount) || !self.rule_controls_enabled() || self.rule_chooser.is_some()
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !opening_focused || !window.is_window_active() || window.has_active_prompt()
            || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")
        {
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let jump = ScopedJump::new("batch-rename-rule-chooser", root.read(cx).search_jump_mode.fresh());
        let opening = jump.generation;
        let popup = self.rule_popup_focus.clone();
        let blur = cx.on_focus_out(&popup, window, move |view, _, _, cx| {
            view.dismiss_rule_chooser(opening, cx);
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() {
                view.dismiss_rule_chooser(opening, cx);
            }
        });
        self.rule_chooser = Some(Chooser {
            stamp: self.rule_choice_stamp(), popup,
            rows: std::array::from_fn(|_| cx.focus_handle()), jump,
            status: Default::default(), _blur: blur, _activation: activation,
        });
        let weak = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if !window.has_active_dialog(cx) && view.rule_chooser_current(opening, window, cx)
                    && let Some(chooser) = &view.rule_chooser
                    && let Some(index) = RuleKind::ALL.iter().position(|kind| *kind == chooser.stamp.selected)
                {
                    chooser.focus(index, window, cx);
                }
            });
        });
        cx.notify();
    }

    fn dismiss_rule_chooser(&mut self, opening: u64, cx: &mut Context<Self>) {
        if self.rule_chooser.as_ref().is_some_and(|chooser| chooser.opening() == opening) {
            self.rule_chooser = None;
            cx.notify();
        }
    }

    fn choose_rule_kind(&mut self, opening: u64, kind: RuleKind, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) || !self.rule_chooser_current(opening, window, cx) {
            return;
        }
        self.new_rule_kind = kind;
        self.dismiss_rule_chooser(opening, cx);
        self.rule_trigger.focus(window, cx);
    }

    pub(super) fn rule_type_selector(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount;
        let enabled = self.rule_controls_enabled();
        let opening = self.rule_chooser.as_ref().map(Chooser::opening);
        let content = self.rule_chooser.as_ref().filter(|_| enabled).map(|chooser| options(chooser, cx));
        let trigger = Button::new("rename-rule-type")
            .label(label(self.new_rule_kind))
            .accessibility_label("New rule type")
            .track_focus(&self.rule_trigger)
            .disabled(!enabled);
        let weak = cx.weak_entity();
        let pointer = weak.clone();
        let popover = Popover::new("rename-rule-type-popover")
            .appearance(false)
            .trigger(trigger)
            .track_focus(&self.rule_popup_focus)
            .open(opening.is_some() && enabled)
            .on_open_change(move |open, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if *open && opening.is_none() {
                        view.open_rule_chooser(mount, window, cx);
                    } else if let Some(opening) = opening {
                        view.dismiss_rule_chooser(opening, cx);
                    }
                });
            })
            .children(content);
        let focus = self.rule_trigger.clone();
        let trigger = div()
            .capture_any_mouse_down(move |event, window, app| {
                if event.button == MouseButton::Left && pointer.upgrade().is_some_and(|view| {
                    let view = view.read(app);
                    view.current(mount) && view.rule_controls_enabled()
                }) {
                    focus.focus(window, app);
                }
            })
            .child(popover);
        self.jump.selector(trigger, &self.rule_trigger, "new-rule-kind", "New rule type", 100_001, cx)
    }

    pub(in crate::gpui_frontend) fn handle_batch_rename_rule_chooser_key(
        &mut self, key: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(opening) = self.rule_chooser.as_ref().map(Chooser::opening) else { return false; };
        if window.has_active_dialog(cx) || !self.rule_chooser_current(opening, window, cx) || window.default_prevented() {
            return false;
        }
        let Some(chooser) = self.rule_chooser.as_mut() else { return false; };
        let result = chooser.status.child_key(&mut chooser.jump, key, selected_target);
        if let Some(kind) = result.selection
            && let Some(index) = RuleKind::ALL.iter().position(|candidate| *candidate == kind)
        {
            chooser.focus(index, window, cx);
        }
        if result.repaint { cx.notify(); }
        if result.consumed { return true; }
        if key.modifiers != Modifiers::default() { return false; }
        match key.virtual_key {
            0x26 | 0x28 => {
                let index = chooser.focused(window).unwrap_or_else(|| {
                    RuleKind::ALL.iter().position(|kind| *kind == chooser.stamp.selected).unwrap_or(0)
                });
                let next = if key.virtual_key == 0x28 { (index + 1) % chooser.rows.len() }
                    else { (index + chooser.rows.len() - 1) % chooser.rows.len() };
                chooser.focus(next, window, cx);
            }
            0x0d | 0x20 if !key.held => {
                if let Some(kind) = chooser.focused(window).and_then(|index| RuleKind::ALL.get(index)).copied() {
                    self.choose_rule_kind(opening, kind, window, cx);
                }
            }
            0x1b if !key.held => {
                self.dismiss_rule_chooser(opening, cx);
                self.rule_trigger.focus(window, cx);
            }
            0x0d | 0x20 | 0x1b => {}
            _ => return false,
        }
        true
    }
}

#[inline(never)]
fn options(chooser: &Chooser, cx: &mut Context<BatchRenameView>) -> AnyElement {
    let opening = chooser.opening();
    let theme = appearance::current(cx);
    let palette = theme.palette;
    let mut choices = ChoiceRows::new(&chooser.jump, theme);
    let mut list = div().id("batch-rename-rule-options").flex().flex_col().w_full();
    for (index, kind) in RuleKind::ALL.into_iter().enumerate() {
        list = list.child(choices.row_with_kind(index, label(kind), target(kind).into(),
            kind == chooser.stamp.selected, &chooser.rows[index],
            multi_launcher::launcher::jump_mode::TargetKind::Selectable, cx,
            move |view, window, cx| view.choose_rule_kind(opening, kind, window, cx)));
    }
    let status = chooser.status.child_overlay(&chooser.jump, cx, move |view: &BatchRenameView, window, cx| {
        if !view.rule_chooser_current(opening, window, cx) { return None; }
        let chooser = view.rule_chooser.as_ref()?;
        Some((&chooser.status, &chooser.jump))
    });
    let publisher = choices.draft.map(|draft| {
        let frame_slot = chooser.jump.frame.clone();
        chooser.jump.publish(draft, cx, move |view: &mut BatchRenameView, frame, window, cx, changed| {
            let owned = view.rule_chooser_current(opening, window, cx);
            let Some(chooser) = view.rule_chooser.as_mut().filter(|chooser| {
                chooser.opening() == opening && Rc::ptr_eq(&frame_slot, &chooser.jump.frame)
            }) else { return; };
            if chooser.status.child_frame(&mut chooser.jump, frame, changed, owned) { cx.notify(); }
        })
    });
    div()
        .id("batch-rename-rule-popup")
        .key_context("PopupMenu")
        .role(Role::Menu)
        .aria_label("New rule type")
        .w(px(180.))
        .p(px(4.))
        .rounded(px(5.))
        .bg(appearance::to_hsla(palette.panel_surface))
        .border_1()
        .border_color(appearance::to_hsla(palette.control_border))
        .child(div().id("batch-rename-rule-viewport").track_focus(&chooser.popup)
            .key_context("BatchRenameRuleChooser").relative().child(list).children(choices.badges))
        .children(publisher)
        .children(status)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn rule_type_targets_follow_stock_order_and_are_unique() {
        assert_eq!(RuleKind::ALL.map(label), [
            "Prefix", "Suffix", "Number sequence", "Literal replace",
            "Regex replace", "Lowercase", "Uppercase",
        ]);
        let targets: HashSet<_> = RuleKind::ALL.into_iter().map(target).collect();
        assert_eq!(targets.len(), RuleKind::ALL.len());
    }

    #[::core::prelude::v1::test]
    fn rule_chooser_stamp_retires_on_mount_revision_or_selection_change() {
        let stamp = Stamp {
            mount: MountIdentity { generation: 1, session_epoch: 1 },
            revision: 4,
            selected: RuleKind::Prefix,
        };
        assert_ne!(stamp, Stamp { revision: 5, ..stamp });
        assert_ne!(stamp, Stamp { selected: RuleKind::Number, ..stamp });
        assert_ne!(stamp, Stamp {
            mount: MountIdentity { generation: 2, session_epoch: 1 }, ..stamp
        });
    }

    #[::core::prelude::v1::test]
    fn selecting_a_type_preserves_existing_rules_until_add() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
        });
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| {
            BatchRenameView::new(WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()),
                Arc::new(Mutex::new(None)), mount, window, cx)
        });
        handle.update(&mut app, |view, window, cx| {
            assert_eq!(view.new_rule_kind, RuleKind::Prefix);
            let revision = view.revision;
            view.new_rule_kind = RuleKind::Number;
            assert!(view.rules.is_empty());
            assert_eq!(view.revision, revision);
            view.add_rule(RuleKind::Number, window, cx);
            assert_eq!(view.rules.len(), 1);
            assert_eq!(view.rules[0].kind, RuleKind::Number);
            assert_eq!(view.rules[0].fields.len(), 3);
            let revision = view.revision;
            view.new_rule_kind = RuleKind::Suffix;
            assert_eq!(view.rules.len(), 1);
            assert_eq!(view.revision, revision);
            view.add_rule(RuleKind::Suffix, window, cx);
            assert_eq!(view.rules[0].kind, RuleKind::Number);
            assert_eq!(view.rules[1].kind, RuleKind::Suffix);
            assert_eq!(view.new_rule_kind, RuleKind::Suffix);
            view.rehosting = true;
            assert!(!view.rule_controls_enabled());
        }).unwrap();
    }
}
