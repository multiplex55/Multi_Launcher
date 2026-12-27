//! Status is painted in the owning window, independently of the editor's
//! scroll mask. The parent and each child opening own distinct feedback.
use super::*;
use crate::gpui_frontend::jump_mode::{JumpFeedback, JumpKeyResult, jump_badge_placement};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::gui::theme::ThemeMetrics;

#[derive(Default)]
pub(in crate::gpui_frontend) struct Status {
    warning: Option<JumpFeedback>,
}

impl Status {
    pub(super) fn clear(&mut self) -> bool {
        self.warning.take().is_some()
    }

    pub(super) fn terminal(&self) -> bool {
        matches!(
            self.warning,
            Some(JumpFeedback::NoTarget | JumpFeedback::NoTargets)
        )
    }

    pub(super) fn dismisses(&self, key: PhysicalKeydown) -> bool {
        self.terminal()
            && !key.held
            && key.virtual_key == 0x1b
            && key.modifiers == Modifiers::default()
    }

    pub(super) fn record(&mut self, result: &JumpKeyResult, focused: bool) -> bool {
        if result.selected_target.is_some() && !focused {
            self.warning = Some(JumpFeedback::NoTarget);
        } else if let Some(feedback) = result.feedback {
            self.warning = (feedback != JumpFeedback::Progress).then_some(feedback);
        } else if result.session_transition {
            self.clear();
        } else {
            // Repeats and unrelated keys leave the previous outcome untouched.
            return false;
        }
        true
    }

    fn indicator(
        &self,
        core: &scoped_jump::ScopedJump,
        frame: &JumpGeometryFrame,
        metrics: ThemeMetrics,
    ) -> Option<Indicator> {
        if frame.generation != core.generation {
            return None;
        }
        self.controller_indicator(&core.controller, frame, metrics)
    }

    fn controller_indicator(
        &self,
        controller: &JumpModeController,
        frame: &JumpGeometryFrame,
        metrics: ThemeMetrics,
    ) -> Option<Indicator> {
        let Some(session) = &controller.session else {
            return match self.warning {
                Some(JumpFeedback::NoTargets) if frame.targets.is_empty() => {
                    Some(Indicator::warning("JUMP MODE | NO TARGETS"))
                }
                Some(JumpFeedback::NoTarget) => {
                    Some(Indicator::warning("JUMP MODE | TARGET UNAVAILABLE"))
                }
                _ => None,
            };
        };
        if controller.session_generation() != Some(frame.generation)
            || controller.target_ids() != frame.target_ids()
        {
            return None;
        }
        let progress = if session.prefix().is_empty() {
            "TYPE A-Z".to_owned()
        } else {
            format!("PREFIX {}", session.prefix())
        };
        if self.warning == Some(JumpFeedback::Invalid) {
            return Some(Indicator::warning(format!(
                "JUMP MODE | INVALID HINT | {progress} | BACKSPACE / ESC"
            )));
        }
        let visible = session.matching_assignments().any(|assignment| {
            frame
                .target_geometry(assignment.target().id())
                .is_some_and(|geometry| {
                    jump_badge_placement(geometry, assignment.hint(), metrics).is_some()
                })
        });
        if !visible {
            return Some(Indicator::warning(format!(
                "JUMP MODE | NO CURRENT TARGET | {progress} | ESC CANCEL"
            )));
        }
        Some(Indicator {
            label: format!("JUMP MODE | {progress} | TYPE HINT | BACKSPACE ERASES | ESC CANCEL"),
            warning: false,
        })
    }
}

#[derive(Debug, PartialEq)]
struct Indicator {
    label: String,
    warning: bool,
}

impl Indicator {
    fn warning(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            warning: true,
        }
    }
}

const MARGIN: f32 = 8.;
const PAD_X: f32 = 7.;
const PAD_Y: f32 = 4.;

fn placement(viewport: gpui::Size<Pixels>, text: gpui::Size<Pixels>) -> Option<Bounds<Pixels>> {
    let extent = size(text.width + px(2. * PAD_X), text.height + px(2. * PAD_Y));
    if viewport.width < extent.width + px(2. * MARGIN)
        || viewport.height < extent.height + px(2. * MARGIN)
    {
        return None;
    }
    Some(Bounds::new(
        point(viewport.width - px(MARGIN) - extent.width, px(MARGIN)),
        extent,
    ))
}

impl Editor {
    pub(in crate::gpui_frontend::dashboard_editor) fn toolbar_jump_status(
        &self,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.jump.core.controller.is_active() && !self.jump.status.terminal() {
            return None;
        }
        let editor = cx.weak_entity();
        let generation = self.jump.core.generation;
        Some(status_canvas(move |window, app, metrics| {
            if window.has_active_dialog(app) {
                return None;
            }
            let editor = editor.upgrade()?;
            let view = editor.read(app);
            let jump = &view.jump;
            if jump.core.generation != generation || !view.toolbar_jump_owner(window, app) {
                return None;
            }
            let frame = jump.core.frame.borrow();
            jump.status.indicator(&jump.core, frame.as_ref()?, metrics)
        }))
    }
}

pub(in crate::gpui_frontend) struct ChildResult<T> {
    pub(in crate::gpui_frontend) consumed: bool,
    pub(in crate::gpui_frontend) repaint: bool,
    pub(in crate::gpui_frontend) selection: Option<T>,
}

impl Status {
    // Root Search and Dashboard always include a query target. Their banner
    // lives only for the active session and never acquires keyboard ownership.
    pub(in crate::gpui_frontend) fn record_root(&mut self, result: &JumpKeyResult) -> bool {
        self.record(result, true)
    }

    pub(in crate::gpui_frontend) fn search_overlay(
        cx: &Context<RootWindow>,
        generation: u64,
    ) -> AnyElement {
        let root = cx.weak_entity();
        status_canvas(move |window, app, metrics| {
            root.update(app, |root, cx| {
                if window.has_active_dialog(cx) || window.has_active_prompt()
                    || root.restart_admission.is_fenced() || root.dashboard_body_owned(cx)
                    || !root.search_input_is_live(window, cx)
                    || root.launcher_results.generation != generation
                    || root.launcher_results.query != root.query.read(cx).value().as_str()
                    || !root.search_jump_mode.is_active()
                {
                    return None;
                }
                let frame = root.search_jump_geometry_frame.borrow();
                root.search_jump_status.controller_indicator(
                    &root.search_jump_mode, frame.as_ref().filter(|frame| frame.generation == generation)?, metrics,
                )
            }).ok().flatten()
        })
    }

    pub(in crate::gpui_frontend) fn retire_child(
        &mut self,
        core: &mut scoped_jump::ScopedJump,
    ) -> bool {
        let retired = core.controller.retire();
        self.clear() || retired
    }

    pub(in crate::gpui_frontend) fn child_frame(
        &mut self,
        core: &mut scoped_jump::ScopedJump,
        frame: &JumpGeometryFrame,
        changed: bool,
        owned: bool,
    ) -> bool {
        if !owned {
            return self.retire_child(core);
        }
        // The publisher calls back for a new population or changed active geometry.
        // A terminal message describes only the population that produced it.
        if core.controller.reconcile_frame(Some(frame)) || self.terminal() {
            self.clear();
            return true;
        }
        changed && core.controller.is_active() && frame.matches_active_session
    }

    /// Called only after the child's normal input and opening checks. Resolve a
    /// completed target against the same measured frame before recording success.
    pub(in crate::gpui_frontend) fn child_key<T>(
        &mut self,
        core: &mut scoped_jump::ScopedJump,
        receipt: PhysicalKeydown,
        resolve: impl FnOnce(&scoped_jump::ScopedJump, &JumpGeometryFrame, &TargetId) -> Option<T>,
    ) -> ChildResult<T> {
        if self.dismisses(receipt) {
            self.retire_child(core);
            core.controller.held_owned_vkeys.insert(receipt.virtual_key);
            return ChildResult {
                consumed: true,
                repaint: true,
                selection: None,
            };
        }
        if !core.controller.should_process_key_down(receipt) {
            return ChildResult {
                consumed: false,
                repaint: false,
                selection: None,
            };
        }
        let slot = core.frame.clone();
        let frame = slot.borrow();
        let retired = core.controller.reconcile_frame(frame.as_ref());
        if retired {
            self.clear();
        }
        let result = core
            .controller
            .process_key_down(receipt, frame.as_ref(), core.generation);
        let selection = result
            .selected_target
            .as_ref()
            .and_then(|id| resolve(core, frame.as_ref()?, id));
        let changed = self.record(&result, selection.is_some());
        ChildResult {
            consumed: result.consumed,
            repaint: retired || result.repaint || changed,
            selection,
        }
    }

    /// Popovers and dialogs paint independently. Re-check the same live owner
    /// that admits input, including the frame lease after a checked rebind.
    pub(in crate::gpui_frontend) fn child_overlay<T: 'static>(
        &self,
        core: &scoped_jump::ScopedJump,
        cx: &Context<T>,
        current: impl for<'a> FnOnce(
            &'a T,
            &mut Window,
            &mut App,
        ) -> Option<(&'a Status, &'a scoped_jump::ScopedJump)>
        + 'static,
    ) -> Option<AnyElement> {
        if !core.controller.is_active() && !self.terminal() {
            return None;
        }
        let editor = cx.weak_entity();
        let generation = core.generation;
        let slot = core.frame.clone();
        Some(status_canvas(move |window, app, metrics| {
            editor
                .update(app, |view, cx| {
                    let (status, live) = current(view, window, cx)?;
                    if live.generation != generation || !Rc::ptr_eq(&live.frame, &slot) {
                        return None;
                    }
                    let frame = slot.borrow();
                    status.indicator(live, frame.as_ref()?, metrics)
                })
                .ok()
                .flatten()
        }))
    }
}

fn status_canvas(
    project: impl FnOnce(&mut Window, &mut App, ThemeMetrics) -> Option<Indicator> + 'static,
) -> AnyElement {
    // Deferred paint uses viewport coordinates even inside a clipped popup.
    // This zero-size canvas installs no hitbox, focus node or keyboard context.
    let paint = canvas(
        move |_, window, app| {
            if !window.is_window_active() {
                return None;
            }
            let theme = appearance::current(app);
            let indicator = project(window, app, theme.metrics)?;
            let color = appearance::to_hsla(if indicator.warning {
                theme.palette.warning
            } else {
                theme.palette.primary_text
            });
            let stroke = if indicator.warning {
                color
            } else {
                appearance::to_hsla(theme.palette.control_border)
            };
            let run = gpui::TextRun {
                len: indicator.label.len(),
                font: gpui::font(app.theme().mono_font_family.clone()),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line =
                window
                    .text_system()
                    .shape_line(indicator.label.into(), px(10.5), &[run], None);
            let bounds = placement(
                window.viewport_size(),
                size(line.width(), line.ascent + line.descent),
            )?;
            Some((
                bounds,
                line,
                stroke,
                appearance::to_hsla(theme.palette.panel_surface),
            ))
        },
        |_, data, window, app| {
            let Some((bounds, line, stroke, fill)) = data else {
                return;
            };
            window.paint_quad(gpui::quad(
                bounds,
                px(4.),
                fill,
                px(1.),
                stroke,
                gpui::BorderStyle::Solid,
            ));
            let origin = bounds.origin + point(px(PAD_X), px(PAD_Y));
            let _ = line.paint(
                origin,
                bounds.size.height - px(2. * PAD_Y),
                gpui::TextAlign::Left,
                None,
                window,
                app,
            );
        },
    )
    .absolute()
    .size(px(0.));
    deferred(paint).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::super::{
        slots::tests::collapsed_pair,
        tests::{measured, mounted, ready},
    };
    use super::{Indicator, Status, placement};
    use crate::gpui_frontend::{JumpGeometryFrame, PhysicalKeydown, scoped_jump::ScopedJump};
    use gpui_kit::{Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};

    fn key(vk: u16) -> PhysicalKeydown {
        PhysicalKeydown {
            hwnd: 42,
            virtual_key: vk,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        }
    }

    fn leader() -> PhysicalKeydown {
        PhysicalKeydown {
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
            ..key(0x20)
        }
    }

    fn text(status: &Status, core: &ScopedJump, frame: &JumpGeometryFrame) -> Option<Indicator> {
        status.indicator(
            core,
            frame,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    fn send(
        status: &mut Status,
        core: &mut ScopedJump,
        frame: &JumpGeometryFrame,
        event: PhysicalKeydown,
    ) -> bool {
        let result = core
            .controller
            .process_key_down(event, Some(frame), core.generation);
        assert!(result.consumed);
        status.record(&result, result.selected_target.is_some())
    }

    #[test]
    fn root_jump_invalid_feedback_repaints_without_prefix_change_and_retires_with_owner() {
        let mut core = mounted();
        let frame = measured(&core, ready(), 96.);
        let mut status = Status::default();
        let metrics = resolve_theme(&Default::default(), SystemAppearance::Dark).metrics;
        let press = |core: &mut ScopedJump, key| {
            core.controller.process_key_down(key, Some(&frame), core.generation)
        };
        assert!(status.record_root(&press(&mut core, leader())));
        let invalid = press(&mut core, key(b'Z' as u16));
        assert!(!invalid.repaint);
        assert!(status.record_root(&invalid));
        assert!(status.controller_indicator(&core.controller, &frame, metrics).unwrap().warning);
        assert!(status.record_root(&press(&mut core, key(0x08))));
        assert!(!status.controller_indicator(&core.controller, &frame, metrics).unwrap().warning);
        assert!(core.controller.retire());
        assert_eq!(status.controller_indicator(&core.controller, &frame, metrics), None);
    }

    #[test]
    fn dashboard_status_updates_rejected_prefix_and_backspace_without_repeat_or_activation() {
        let mut core = mounted();
        let (_, _, frame) = collapsed_pair(&core, 0);
        let mut status = Status::default();
        let prompt = Indicator {
            label: "JUMP MODE | TYPE A-Z | TYPE HINT | BACKSPACE ERASES | ESC CANCEL".into(),
            warning: false,
        };
        assert!(send(&mut status, &mut core, &frame, leader()));
        assert_eq!(text(&status, &core, &frame).unwrap(), prompt);
        let z = key(b'Z' as u16);
        assert!(send(&mut status, &mut core, &frame, z));
        assert_eq!(
            text(&status, &core, &frame).unwrap().label,
            "JUMP MODE | PREFIX Z | TYPE HINT | BACKSPACE ERASES | ESC CANCEL"
        );
        assert!(send(&mut status, &mut core, &frame, z));
        let invalid = Indicator::warning("JUMP MODE | INVALID HINT | PREFIX Z | BACKSPACE / ESC");
        assert_eq!(text(&status, &core, &frame).unwrap(), invalid);
        assert!(!send(
            &mut status,
            &mut core,
            &frame,
            PhysicalKeydown { held: true, ..z }
        ));
        assert_eq!(text(&status, &core, &frame).unwrap(), invalid);
        assert!(send(&mut status, &mut core, &frame, key(0x08)));
        assert_eq!(text(&status, &core, &frame).unwrap(), prompt);
        assert!(send(&mut status, &mut core, &frame, key(b'A' as u16)));
        assert_eq!(text(&status, &core, &frame), None);

        let small = measured(&core, ready(), 96.);
        send(&mut status, &mut core, &small, leader());
        assert!(send(&mut status, &mut core, &small, z));
        assert_eq!(
            text(&status, &core, &small),
            Some(Indicator::warning(
                "JUMP MODE | INVALID HINT | TYPE A-Z | BACKSPACE / ESC"
            ))
        );
        assert!(send(&mut status, &mut core, &small, key(0x08)));
        assert_eq!(text(&status, &core, &small).unwrap(), prompt);
        for cancel in [leader(), key(0x1b)] {
            send(&mut status, &mut core, &small, cancel);
            assert_eq!(text(&status, &core, &small), None);
            send(&mut status, &mut core, &small, leader());
        }
    }

    #[test]
    fn dashboard_empty_status_requires_current_measurement_without_starting_capture() {
        let mut core = mounted();
        let mut status = Status::default();
        let empty = measured(&core, ready(), 0.);
        let mut stale = empty.clone();
        stale.generation += 1;
        for frame in [None, Some(&stale)] {
            let result = core
                .controller
                .process_key_down(leader(), frame, core.generation);
            assert!(result.consumed && !result.session_transition);
            assert!(!status.record(&result, false));
            assert_eq!(text(&status, &core, &empty), None);
        }
        assert!(send(&mut status, &mut core, &empty, leader()));
        assert_eq!(
            text(&status, &core, &empty),
            Some(Indicator::warning("JUMP MODE | NO TARGETS"))
        );
        assert_eq!(text(&status, &core, &stale), None);
        assert!(!core.controller.is_active());
        assert!(!core.controller.should_process_key_down(key(b'A' as u16)));
        assert!(status.dismisses(key(0x1b)));
        assert!(!status.dismisses(PhysicalKeydown {
            held: true,
            ..key(0x1b)
        }));
        assert!(status.clear());
        assert_eq!(text(&status, &core, &empty), None);
    }

    #[test]
    fn dashboard_status_distinguishes_unavailable_resolution_and_no_current_badges() {
        let mut core = mounted();
        let frame = measured(&core, ready(), 96.);
        let mut status = Status::default();
        send(&mut status, &mut core, &frame, leader());
        core.controller
            .session
            .as_mut()
            .unwrap()
            .reconcile_targets([])
            .unwrap();
        assert_eq!(
            text(&status, &core, &frame),
            Some(Indicator::warning(
                "JUMP MODE | NO CURRENT TARGET | TYPE A-Z | ESC CANCEL"
            ))
        );
        assert!(send(&mut status, &mut core, &frame, key(b'A' as u16)));
        assert_eq!(
            text(&status, &core, &frame),
            Some(Indicator::warning("JUMP MODE | TARGET UNAVAILABLE"))
        );
        send(&mut status, &mut core, &frame, leader());
        let result =
            core.controller
                .process_key_down(key(b'A' as u16), Some(&frame), core.generation);
        assert!(result.selected_target.is_some());
        assert!(status.record(&result, false));
        assert!(status.terminal());
        assert!(status.clear());
        assert_eq!(text(&status, &core, &frame), None);
    }

    #[test]
    fn dashboard_status_fits_the_owner_viewport_or_skips_it_entirely() {
        let text = size(px(350.), px(13.));
        let bounds = placement(size(px(982.), px(752.)), text).unwrap();
        assert_eq!(bounds.origin, point(px(610.), px(8.)));
        assert_eq!(bounds.size, size(px(364.), px(21.)));
        assert!(placement(size(px(380.), px(37.)), text).is_some());
        assert!(placement(size(px(379.), px(37.)), text).is_none());
        assert!(placement(size(px(380.), px(36.)), text).is_none());
    }

    #[test]
    fn dashboard_child_feedback_stays_with_its_opening_and_escape_returns_to_ordinary_input() {
        for owner in [
            "dashboard-slot-chooser",
            "dashboard-pinned-chooser",
            "dashboard-todo-chooser",
            "dashboard-mode-chooser",
            "dashboard-widget-reset",
            "dashboard-slot-remove",
        ] {
            let mut core = ScopedJump::new(owner, mounted().controller.fresh());
            let frame = measured(&core, ready(), 64.);
            *core.frame.borrow_mut() = Some(frame.clone());
            let mut status = Status::default();
            let resolve = |core: &ScopedJump, frame: &JumpGeometryFrame, id: &super::TargetId| {
                (core.generation == frame.generation && frame.has_target(id)).then_some(())
            };
            let start = status.child_key(&mut core, leader(), resolve);
            assert!(start.consumed && start.repaint && start.selection.is_none());
            assert!(!text(&status, &core, &frame).unwrap().warning);
            let invalid = key(b'Z'.into());
            let result = status.child_key(&mut core, invalid, resolve);
            assert!(result.consumed && result.repaint && result.selection.is_none());
            assert_eq!(
                text(&status, &core, &frame),
                Some(Indicator::warning(
                    "JUMP MODE | INVALID HINT | TYPE A-Z | BACKSPACE / ESC"
                ))
            );
            let repeated = status.child_key(
                &mut core,
                PhysicalKeydown {
                    held: true,
                    ..invalid
                },
                resolve,
            );
            assert!(repeated.consumed && !repeated.repaint && repeated.selection.is_none());
            let other = ScopedJump::new(owner, core.controller.fresh());
            assert!(text(&status, &other, &frame).is_none());
            assert!(text(&Status::default(), &other, &measured(&other, ready(), 64.)).is_none());
            let erased = status.child_key(&mut core, key(8), resolve);
            assert!(erased.repaint && !text(&status, &core, &frame).unwrap().warning);
            let focused = status.child_key(&mut core, key(b'B'.into()), resolve);
            assert!(focused.consumed && focused.repaint && focused.selection == Some(()));
            assert!(text(&status, &core, &frame).is_none());
            assert!(!status.child_key(&mut core, key(0x0d), resolve).consumed);
            status.child_key(&mut core, leader(), resolve);
            for (held, consumed) in [(false, true), (true, true), (false, false)] {
                let result =
                    status.child_key(&mut core, PhysicalKeydown { held, ..key(0x1b) }, resolve);
                assert_eq!(result.consumed, consumed);
                assert!(result.selection.is_none() && text(&status, &core, &frame).is_none());
            }
        }
    }

    #[test]
    fn dashboard_child_empty_unavailable_and_rebound_owners_fail_closed() {
        let mut core = mounted();
        let mut status = Status::default();
        let rejected = |_: &ScopedJump, _: &JumpGeometryFrame, _: &super::TargetId| None::<()>;
        let missing = status.child_key(&mut core, leader(), rejected);
        assert!(missing.consumed && !missing.repaint && !status.terminal());
        let mut stale = measured(&core, ready(), 0.);
        stale.generation += 1;
        *core.frame.borrow_mut() = Some(stale);
        assert!(!status.child_key(&mut core, leader(), rejected).repaint);
        let empty = measured(&core, ready(), 0.);
        *core.frame.borrow_mut() = Some(empty.clone());
        assert!(status.child_key(&mut core, leader(), rejected).repaint);
        assert_eq!(
            text(&status, &core, &empty),
            Some(Indicator::warning("JUMP MODE | NO TARGETS"))
        );
        assert!(!core.controller.is_active());
        assert!(status.child_key(&mut core, key(0x1b), rejected).consumed);
        assert!(!status.child_key(&mut core, key(0x1b), rejected).consumed);
        let frame = measured(&core, ready(), 64.);
        *core.frame.borrow_mut() = Some(frame.clone());
        status.child_key(&mut core, leader(), rejected);
        let denied = status.child_key(&mut core, key(b'A'.into()), rejected);
        assert!(denied.consumed && denied.selection.is_none() && denied.repaint);
        assert_eq!(
            text(&status, &core, &frame),
            Some(Indicator::warning("JUMP MODE | TARGET UNAVAILABLE"))
        );
        assert!(status.child_frame(&mut core, &empty, false, true));
        assert!(!status.terminal());
        status.child_key(&mut core, leader(), rejected);
        status.child_key(&mut core, key(b'Z'.into()), rejected);
        assert!(status.child_frame(&mut core, &frame, false, false));
        assert!(!core.controller.is_active() && text(&status, &core, &frame).is_none());
    }
}
