//! Mouse Settings Jump moves focus to mounted controls without applying changes.
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetKind};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, PartialEq)]
struct Scope {
    mount: floating_workspace::MountIdentity,
    popout: bool,
    group: Group,
    baseline: CoordinateToolPreferences,
    draft: CoordinateToolPreferences,
    readout: Readout,
    errors: [Option<String>; 3],
    scroll: Point<Pixels>,
}

#[derive(Clone, Copy)]
pub(super) enum Control {
    Group(Group),
    Session(Mode),
    Space,
    HudDetail,
    ClickStyle,
    CrossGuides,
    CrossOutline,
    HaloOutline,
    ZoomMode,
    ZoomOutline,
    Reset(Group),
    Field(Field),
    Dock,
    Apply,
    Cancel,
    Close,
}

impl Control {
    fn spec(self) -> (String, &'static str, TargetKind, u64) {
        use TargetKind::{Button, Checkbox, ComboBox, Slider};
        let (name, label, kind, order) = match self {
            Self::Group(group) => {
                return (
                    format!("group/{group:?}"),
                    match group {
                        Group::Coordinates => "Coordinates",
                        Group::Click => "Click",
                        Group::Crosshair => "Crosshair",
                        Group::Halo => "Halo",
                        Group::Magnifier => "Magnifier",
                    },
                    Button,
                    group as u64,
                );
            }
            Self::Session(mode) => match mode {
                Mode::Hud => ("hud/session-enabled", "HUD session switch", Checkbox, 10),
                Mode::Click => (
                    "click/session-enabled",
                    "Click feedback session switch",
                    Checkbox,
                    10,
                ),
                Mode::Crosshair => (
                    "crosshair/session-enabled",
                    "Crosshair session switch",
                    Checkbox,
                    10,
                ),
                Mode::Halo => ("halo/session-enabled", "Halo session switch", Checkbox, 10),
                Mode::Magnifier => (
                    "magnifier/session-enabled",
                    "Magnifier session switch",
                    Checkbox,
                    10,
                ),
            },
            Self::Space => ("hud/coordinate-space", "Coordinate space", ComboBox, 11),
            Self::HudDetail => ("hud/detail", "HUD detail", Button, 12),
            Self::ClickStyle => ("click/style", "Click effect style", ComboBox, 11),
            Self::CrossGuides => (
                "crosshair/virtual-desktop-guides",
                "Virtual desktop guide lines",
                Checkbox,
                11,
            ),
            Self::CrossOutline => (
                "crosshair/high-contrast-outline",
                "Crosshair high-contrast outline",
                Checkbox,
                12,
            ),
            Self::HaloOutline => ("halo/outline-enabled", "Halo outline", Checkbox, 11),
            Self::ZoomMode => (
                "magnifier/destination-mode",
                "Magnifier destination mode",
                ComboBox,
                11,
            ),
            Self::ZoomOutline => (
                "magnifier/outline-enabled",
                "Magnifier outline",
                Checkbox,
                12,
            ),
            Self::Reset(group) => match group {
                Group::Click => ("click/reset", "Reset click draft", Button, 13),
                Group::Halo => ("halo/reset", "Reset halo draft", Button, 13),
                Group::Magnifier => ("magnifier/reset", "Reset magnifier draft", Button, 13),
                _ => ("draft/reset", "Reset draft", Button, 13),
            },
            Self::Field(field) => {
                let (name, label) = match field {
                    Field::CursorX => ("hud/cursor-offset-x", "HUD cursor offset X"),
                    Field::CursorY => ("hud/cursor-offset-y", "HUD cursor offset Y"),
                    Field::ClickSize => ("click/size", "Click effect size"),
                    Field::ClickOpacity => ("click/opacity", "Click effect opacity"),
                    Field::ClickDuration => ("click/duration", "Click effect duration"),
                    Field::ClickR => ("click/color", "Click effect color red"),
                    Field::ClickG => ("click/color/green", "Click effect color green"),
                    Field::ClickB => ("click/color/blue", "Click effect color blue"),
                    Field::CrossR => ("crosshair/color", "Crosshair color red"),
                    Field::CrossG => ("crosshair/color/green", "Crosshair color green"),
                    Field::CrossB => ("crosshair/color/blue", "Crosshair color blue"),
                    Field::CrossThickness => ("crosshair/thickness", "Crosshair thickness"),
                    Field::CrossLength => ("crosshair/arm-length", "Crosshair arm length"),
                    Field::CrossGap => ("crosshair/center-gap", "Crosshair center gap"),
                    Field::CrossOpacity => ("crosshair/opacity", "Crosshair opacity"),
                    Field::HaloRadius => ("halo/radius", "Halo radius"),
                    Field::HaloStrength => ("halo/inversion-strength", "Halo inversion strength"),
                    Field::HaloR => ("halo/outline-color", "Halo outline color red"),
                    Field::HaloG => ("halo/outline-color/green", "Halo outline color green"),
                    Field::HaloB => ("halo/outline-color/blue", "Halo outline color blue"),
                    Field::HaloThickness => ("halo/outline-thickness", "Halo outline thickness"),
                    Field::ZoomFactor => ("magnifier/factor", "Magnifier factor"),
                    Field::ZoomDiameter => ("magnifier/diameter", "Magnifier lens diameter"),
                    Field::ZoomX => ("magnifier/destination-x", "Magnifier destination X offset"),
                    Field::ZoomY => ("magnifier/destination-y", "Magnifier destination Y offset"),
                    Field::ZoomR => ("magnifier/outline-color", "Magnifier outline color red"),
                    Field::ZoomG => (
                        "magnifier/outline-color/green",
                        "Magnifier outline color green",
                    ),
                    Field::ZoomB => (
                        "magnifier/outline-color/blue",
                        "Magnifier outline color blue",
                    ),
                    Field::ZoomThickness => {
                        ("magnifier/outline-thickness", "Magnifier outline thickness")
                    }
                };
                return (name.into(), label, Slider, 20 + field as u64);
            }
            Self::Dock => ("presentation/dock", "Dock to launcher", Button, 5),
            Self::Apply => ("form/apply", "Apply appearance changes", Button, 100),
            Self::Cancel => ("form/cancel", "Cancel appearance changes", Button, 101),
            Self::Close => ("form/close", "Close Mouse Settings", Button, 102),
        };
        (name.into(), label, kind, order)
    }
}

struct JumpPanel {
    scope: Scope,
    core: scoped_jump::ScopedJump,
    focus: HashMap<String, FocusHandle>,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    panel: Option<Rc<RefCell<JumpPanel>>>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
}

impl Paint {
    pub(super) fn button(
        &self,
        button: Button,
        control: Control,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        // Keep the ordinary control intact when Jump is disabled.
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return button.into_any_element();
        };
        let (name, label, kind, order) = control.spec();
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        let button = panel
            .core
            .reserve_button_hint(button.track_focus(&focus), 128, order, app);
        panel
            .core
            .wrap(button, name, label, kind, order, self.draft.clone(), app)
    }

    pub(super) fn checkbox(
        &self,
        checkbox: Checkbox,
        control: Control,
        enabled: bool,
        app: &App,
    ) -> AnyElement {
        let Some(panel) = self
            .panel
            .as_ref()
            .filter(|_| enabled && self.draft.is_some())
        else {
            return checkbox.into_any_element();
        };
        let (name, label, kind, order) = control.spec();
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        panel.core.wrap(
            checkbox.track_focus(&focus),
            name,
            label,
            kind,
            order,
            self.draft.clone(),
            app,
        )
    }

    pub(super) fn slider(&self, slider: Slider, field: Field, app: &App) -> AnyElement {
        let Some(panel) = self.panel.as_ref().filter(|_| self.draft.is_some()) else {
            return slider.into_any_element();
        };
        let (name, label, kind, order) = Control::Field(field).spec();
        let mut panel = panel.borrow_mut();
        let focus = panel
            .focus
            .entry(name.clone())
            .or_insert_with(|| app.focus_handle().tab_stop(true))
            .clone();
        panel.core.wrap(
            slider.track_focus(&focus),
            name,
            label,
            kind,
            order,
            self.draft.clone(),
            app,
        )
    }
}

impl Panel {
    fn jump_scope(&self) -> Option<Scope> {
        if !self.open || !self.ready || self.pending || self.rehosting || self.has_gesture_open() {
            return None;
        }
        Some(Scope {
            mount: self.mount()?,
            popout: self.popout,
            group: self.section,
            baseline: self.draft.baseline.clone(),
            draft: self.draft.draft.clone(),
            readout: self.readout.clone(),
            errors: [
                self.draft.error.clone(),
                self.session_error.clone(),
                self.host_error.clone(),
            ],
            scroll: self.body_scroll.offset(),
        })
    }

    pub(super) fn prepare_mouse_settings_jump(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let prior = self.jump.panel.take();
        let Some(scope) = self.jump_scope() else {
            self.jump = Paint::default();
            return None;
        };
        let Some(root) = self.root.upgrade() else {
            self.jump = Paint::default();
            return None;
        };
        let panel = match prior {
            Some(panel) if panel.borrow().scope == scope => panel,
            old => {
                let focus = old
                    .filter(|p| p.borrow().scope.mount == scope.mount)
                    .map(|p| std::mem::take(&mut p.borrow_mut().focus))
                    .unwrap_or_default();
                Rc::new(RefCell::new(JumpPanel {
                    scope,
                    core: scoped_jump::ScopedJump::new(
                        "mouse-settings",
                        root.read(cx).search_jump_mode.fresh(),
                    ),
                    focus,
                }))
            }
        };
        panel.borrow_mut().core.controller.sync_configuration();
        let Some(draft) = panel.borrow().core.begin() else {
            self.jump = Paint::default();
            return None;
        };
        let generation = panel.borrow().core.generation;
        let publisher = panel.borrow().core.publish(
            draft.clone(),
            cx,
            move |view, frame, window, cx, changed| {
                let Some(panel) = &view.jump.panel else {
                    return;
                };
                let mut panel = panel.borrow_mut();
                if panel.core.generation != generation
                    || view.jump_scope().as_ref() != Some(&panel.scope)
                {
                    return;
                }
                let repaint = if window.is_window_active() && view.owns_focus(window, cx) {
                    panel.core.controller.reconcile_frame(Some(frame))
                        || (changed
                            && panel.core.controller.is_active()
                            && frame.matches_active_session)
                } else {
                    panel.core.controller.retire()
                };
                if repaint {
                    cx.notify();
                }
            },
        );
        self.jump = Paint {
            panel: Some(panel),
            draft: Some(draft),
        };
        Some(publisher)
    }

    pub(in crate::gpui_frontend) fn handle_mouse_settings_jump(
        &mut self,
        receipt: PhysicalKeydown,
        allowed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let scope = self.jump_scope();
        let Some(shared) = self.jump.panel.clone() else {
            return false;
        };
        let mut panel = shared.borrow_mut();
        let held = receipt.held
            && matches!(receipt.virtual_key, 0x0d | 0x20)
            && receipt.modifiers == Modifiers::default()
            && panel.focus.values().any(|focus| focus.is_focused(window));
        if !held && !panel.core.controller.should_process_key_down(receipt) {
            return false;
        }
        let native_current = self.native.is_some_and(|native| {
            current_foreground_identity() == Some(native.identity)
                && checked_active_dialog_owner(window).ok().flatten() == Some(native)
        });
        if !allowed
            || !self.current(window)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.owns_focus(window, cx)
            || !native_current
            || scope.as_ref() != Some(&panel.scope)
        {
            panel.core.controller.retire();
            *panel.core.frame.borrow_mut() = None;
            let consumed = scoped_jump::consume_owned_held(&mut panel.core.controller, receipt);
            drop(panel);
            if let Some(root) = self.root.upgrade() {
                let _ = root.update(cx, |root, _| {
                    scoped_jump::transfer_held(
                        &mut shared.borrow_mut().core.controller,
                        &mut root.search_jump_mode,
                    )
                });
            }
            cx.notify();
            return consumed;
        }
        if held {
            return true;
        }
        let JumpPanel { core, focus, .. } = &mut *panel;
        let frame = core.frame.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        let outcome = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let target = if let Some(id) = outcome.selected_target
            && frame
                .as_ref()
                .is_some_and(|frame| frame.generation == core.generation && frame.has_target(&id))
            && let SemanticTargetId::Named(name) = id.semantic()
        {
            focus.get(name).cloned()
        } else {
            None
        };
        drop(frame);
        drop(panel);
        if let Some(root) = self.root.upgrade() {
            let _ = root.update(cx, |root, _| {
                scoped_jump::transfer_held(
                    &mut shared.borrow_mut().core.controller,
                    &mut root.search_jump_mode,
                )
            });
        }
        if let Some(target) = target {
            target.focus(window, cx);
        }
        if retired || outcome.repaint {
            cx.notify();
            window.refresh();
        }
        outcome.consumed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[::core::prelude::v1::test]
    fn mounted_controls_have_distinct_names_and_visual_order() {
        let mut names = HashSet::new();
        let mut controls = vec![
            Control::Group(Group::Coordinates),
            Control::Group(Group::Click),
            Control::Group(Group::Crosshair),
            Control::Group(Group::Halo),
            Control::Group(Group::Magnifier),
            Control::Session(Mode::Hud),
            Control::Session(Mode::Click),
            Control::Session(Mode::Crosshair),
            Control::Session(Mode::Halo),
            Control::Session(Mode::Magnifier),
            Control::Space,
            Control::HudDetail,
            Control::ClickStyle,
            Control::CrossGuides,
            Control::CrossOutline,
            Control::HaloOutline,
            Control::ZoomMode,
            Control::ZoomOutline,
            Control::Reset(Group::Click),
            Control::Reset(Group::Halo),
            Control::Reset(Group::Magnifier),
            Control::Dock,
            Control::Apply,
            Control::Cancel,
            Control::Close,
        ];
        controls.extend(Field::ALL.iter().copied().map(Control::Field));
        for control in controls {
            let (name, _, _, _) = control.spec();
            assert!(names.insert(name));
        }
        assert!(
            Control::Group(Group::Magnifier).spec().3 < Control::Session(Mode::Magnifier).spec().3
        );
        assert!(
            Control::Session(Mode::Magnifier).spec().3 < Control::Field(Field::ZoomFactor).spec().3
        );
        assert!(Control::Field(Field::ZoomThickness).spec().3 < Control::Apply.spec().3);
    }

    #[::core::prelude::v1::test]
    fn jump_focuses_only_visible_current_targets_without_modifying_the_draft() {
        let mut core = scoped_jump::ScopedJump::new(
            "mouse-settings",
            JumpModeController::new(true, Default::default(), Default::default()),
        );
        let mut draft = JumpGeometryDraft::new(core.generation);
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(180.)));
        for (index, control) in [Control::Session(Mode::Click), Control::Apply]
            .into_iter()
            .enumerate()
        {
            let (name, label, kind, order) = control.spec();
            let bounds = Bounds::new(
                point(px(0.), px(index as f32 * 40.)),
                size(px(240.), px(32.)),
            );
            let metadata = TargetMetadata::new(core.id(name), label, kind, order);
            if let Some(target) = clipped_jump_geometry(metadata, bounds, viewport) {
                draft.targets.push(target);
            }
        }
        let metrics = multi_launcher::gui::theme::resolve_theme(
            &Default::default(),
            multi_launcher::gui::theme::SystemAppearance::Dark,
        )
        .metrics;
        let frame = draft.finish(None, &[], &core.controller.alphabet(), metrics);
        assert!(core.controller.start(&frame));
        let target = core.id("form/apply");
        let hint = core
            .controller
            .hint_for(&target)
            .unwrap()
            .as_str()
            .as_bytes()[0];
        let receipt = PhysicalKeydown {
            hwnd: 42,
            virtual_key: hint.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let result = core
            .controller
            .process_key_down(receipt, Some(&frame), core.generation);
        assert_eq!(result.selected_target, Some(target));
        assert!(!core.controller.is_active());
        assert!(!frame.has_target(&scoped_jump::target_id(
            "mouse-settings",
            core.generation + 1,
            "form/apply"
        )));
    }

    #[::core::prelude::v1::test]
    fn scope_rejects_draft_group_mount_and_scroll_changes() {
        let scope = Scope {
            mount: floating_workspace::MountIdentity {
                generation: 1,
                session_epoch: 2,
            },
            popout: false,
            group: Group::Click,
            baseline: Default::default(),
            draft: Default::default(),
            readout: Default::default(),
            errors: [None, None, None],
            scroll: point(px(0.), px(0.)),
        };
        assert!(scope == scope.clone());
        assert!(
            scope
                != Scope {
                    group: Group::Halo,
                    ..scope.clone()
                }
        );
        assert!(
            scope
                != Scope {
                    popout: true,
                    ..scope.clone()
                }
        );
        assert!(
            scope
                != Scope {
                    mount: floating_workspace::MountIdentity {
                        generation: 2,
                        ..scope.mount
                    },
                    ..scope.clone()
                }
        );
        assert!(
            scope
                != Scope {
                    scroll: point(px(0.), px(1.)),
                    ..scope.clone()
                }
        );
        let mut changed = scope.clone();
        changed.draft.click.size_px += 1;
        assert!(scope != changed);
    }
}
