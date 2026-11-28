//! Geometry, stacking and pointer ownership for attached GPUI utility windows.
//!
//! Window content remains owned by its retained feature view. This module owns
//! only the window's body-relative presentation state and guards input against
//! stale mounts.

use super::{AppliedWindowSize, PreferredWindowSize};

// Matches the pinned GPUI drag threshold for release before its next move event.
const POINTER_DRAG_THRESHOLD: f32 = 2.0;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct FloatingWindowKey(&'static str);

pub(super) const HASH_GENERATOR_WINDOW: FloatingWindowKey = FloatingWindowKey("hash-generator");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MountIdentity {
    pub generation: u64,
    pub session_epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PointerKind {
    Move,
    Resize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PointerCapturePayload {
    pub window: FloatingWindowKey,
    pub mount: MountIdentity,
    pub sequence: u64,
    pub kind: PointerKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FloatingRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FittedFloatingRect {
    pub requested: FloatingRect,
    pub fitted: FloatingRect,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ActivePointerCapture {
    pub payload: PointerCapturePayload,
    pointer_x: f32,
    pointer_y: f32,
    start_x: f32,
    start_y: f32,
    width: f32,
    height: f32,
    moved: bool,
}

#[derive(Clone, Copy, Debug)]
struct FloatingWindowState {
    key: FloatingWindowKey,
    mount: Option<MountIdentity>,
    x: f32,
    y: f32,
    stack_order: u64,
}

#[derive(Default)]
pub(super) struct FloatingWorkspace {
    windows: Vec<FloatingWindowState>,
    focused: Option<FloatingWindowKey>,
    pointer_capture: Option<ActivePointerCapture>,
    reserved_captures: Vec<PointerCapturePayload>,
    next_stack_order: u64,
    next_capture_sequence: u64,
}

impl FloatingWorkspace {
    /// Mounting a new native/GPUI view keeps its internal position while
    /// invalidating input issued by the replaced view.
    pub fn mount(&mut self, key: FloatingWindowKey, mount: MountIdentity) {
        let index = self.window_index(key).unwrap_or_else(|| {
            let stagger = self.windows.len() as f32 * 24.0;
            self.windows.push(FloatingWindowState {
                key,
                mount: None,
                x: 20.0 + stagger,
                y: 20.0 + stagger,
                stack_order: 0,
            });
            self.windows.len() - 1
        });

        if self.windows[index].mount != Some(mount) {
            self.clear_capture_for(key);
            self.windows[index].mount = Some(mount);
            self.raise(key);
        }
    }

    /// Retire only the presentation mount. Keep the requested position for a
    /// later Dock or reopen, but revoke its focus and pointer authority.
    pub fn unmount(&mut self, key: FloatingWindowKey) {
        if let Some(index) = self.window_index(key) {
            self.windows[index].mount = None;
            self.clear_capture_for(key);
            if self.focused == Some(key) {
                self.focused = None;
            }
        }
    }

    pub fn is_mounted(&self, key: FloatingWindowKey, mount: MountIdentity) -> bool {
        self.window_index(key)
            .is_some_and(|index| self.windows[index].mount == Some(mount))
    }

    pub fn raise(&mut self, key: FloatingWindowKey) -> bool {
        let Some(index) = self.window_index(key) else {
            return false;
        };
        if self.windows[index].mount.is_none() {
            return false;
        }
        self.next_stack_order = self.next_stack_order.wrapping_add(1).max(1);
        self.windows[index].stack_order = self.next_stack_order;
        self.focused = Some(key);
        true
    }

    #[cfg(test)]
    pub fn is_focused(&self, key: FloatingWindowKey) -> bool {
        self.focused == Some(key)
    }

    /// Mounted windows are painted from back to front in this order. Child
    /// order then supplies matching hit-test order.
    pub fn mounted_order(&self) -> Vec<FloatingWindowKey> {
        let mut windows: Vec<_> = self
            .windows
            .iter()
            .filter(|window| window.mount.is_some())
            .collect();
        windows.sort_by_key(|window| window.stack_order);
        windows.iter().map(|window| window.key).collect()
    }

    pub fn fitted_rect(
        &self,
        key: FloatingWindowKey,
        preferred: PreferredWindowSize,
        available: AppliedWindowSize,
    ) -> Option<FittedFloatingRect> {
        let index = self.window_index(key)?;
        self.windows[index].mount?;
        let requested = FloatingRect {
            x: self.windows[index].x,
            y: self.windows[index].y,
            width: preferred.width,
            height: preferred.height,
        };
        Some(FittedFloatingRect {
            requested,
            fitted: fit_rect(requested, available),
        })
    }

    pub fn reserve_capture(
        &mut self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        kind: PointerKind,
    ) -> Option<PointerCapturePayload> {
        if !self.is_mounted(key, mount) {
            return None;
        }
        // GPUI may repaint after mouse-down but before it promotes the drag
        // payload, so keep the active gesture identity stable across renders.
        if let Some(active) = self.pointer_capture
            && active.payload.window == key
            && active.payload.mount == mount
            && active.payload.kind == kind
        {
            self.remember_reservation(active.payload);
            return Some(active.payload);
        }
        self.next_capture_sequence = self.next_capture_sequence.wrapping_add(1).max(1);
        let payload = PointerCapturePayload {
            window: key,
            mount,
            sequence: self.next_capture_sequence,
            kind,
        };
        self.remember_reservation(payload);
        Some(payload)
    }

    pub fn begin_capture(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        geometry: FittedFloatingRect,
    ) -> bool {
        if !self.is_mounted(payload.window, payload.mount)
            || !self.reserved_captures.contains(&payload)
        {
            return false;
        }
        self.pointer_capture = Some(ActivePointerCapture {
            payload,
            pointer_x,
            pointer_y,
            start_x: geometry.fitted.x,
            start_y: geometry.fitted.y,
            width: geometry.requested.width,
            height: geometry.requested.height,
            moved: false,
        });
        self.raise(payload.window)
    }

    pub fn capture_is_current(&self, payload: PointerCapturePayload) -> bool {
        self.is_mounted(payload.window, payload.mount)
            && self
                .pointer_capture
                .is_some_and(|capture| capture.payload == payload)
    }

    pub fn active_capture(&self) -> Option<ActivePointerCapture> {
        self.pointer_capture
    }

    pub fn capture_has_moved(&self, payload: PointerCapturePayload) -> bool {
        self.capture_is_current(payload)
            && self
                .pointer_capture
                .is_some_and(|capture| capture.payload == payload && capture.moved)
    }

    pub fn move_threshold_crossed(
        &self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
    ) -> bool {
        self.pointer_capture
            .filter(|capture| capture.payload == payload && self.capture_is_current(payload))
            .is_some_and(|capture| {
                let dx = pointer_x - capture.pointer_x;
                let dy = pointer_y - capture.pointer_y;
                dx.hypot(dy) > POINTER_DRAG_THRESHOLD
            })
    }

    pub fn update_move(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        available: AppliedWindowSize,
    ) -> bool {
        if payload.kind != PointerKind::Move || !self.capture_is_current(payload) {
            return false;
        }
        let Some(capture) = self.pointer_capture else {
            return false;
        };
        let Some(index) = self.window_index(payload.window) else {
            return false;
        };
        if pointer_x == capture.pointer_x && pointer_y == capture.pointer_y && !capture.moved {
            return false;
        }
        if let Some(capture) = self.pointer_capture.as_mut() {
            capture.moved = true;
        }
        let fitted = fit_rect(
            FloatingRect {
                x: capture.start_x + pointer_x - capture.pointer_x,
                y: capture.start_y + pointer_y - capture.pointer_y,
                width: capture.width,
                height: capture.height,
            },
            available,
        );
        self.windows[index].x = fitted.x;
        self.windows[index].y = fitted.y;
        true
    }

    pub fn finish_capture(&mut self, payload: PointerCapturePayload) -> bool {
        if !self
            .pointer_capture
            .is_some_and(|capture| capture.payload == payload)
        {
            return false;
        }
        self.pointer_capture = None;
        // Leave the painted reservation live until its next render replaces it;
        // this keeps a rapid follow-up click on the current hitbox responsive.
        true
    }

    fn window_index(&self, key: FloatingWindowKey) -> Option<usize> {
        self.windows.iter().position(|window| window.key == key)
    }

    fn clear_capture_for(&mut self, key: FloatingWindowKey) {
        if self
            .pointer_capture
            .is_some_and(|capture| capture.payload.window == key)
        {
            self.pointer_capture = None;
        }
        self.reserved_captures
            .retain(|capture| capture.window != key);
    }

    fn remember_reservation(&mut self, payload: PointerCapturePayload) {
        if let Some(reservation) = self.reserved_captures.iter_mut().find(|reservation| {
            reservation.window == payload.window
                && reservation.mount == payload.mount
                && reservation.kind == payload.kind
        }) {
            *reservation = payload;
        } else {
            self.reserved_captures.push(payload);
        }
    }
}

pub(super) fn fit_rect(requested: FloatingRect, available: AppliedWindowSize) -> FloatingRect {
    let width = requested.width.max(1.0).min(available.width.max(1.0));
    let height = requested.height.max(1.0).min(available.height.max(1.0));
    let max_x = (available.width.max(1.0) - width).max(0.0);
    let max_y = (available.height.max(1.0) - height).max(0.0);
    let x = if requested.x.is_finite() {
        requested.x.clamp(0.0, max_x)
    } else {
        0.0
    };
    let y = if requested.y.is_finite() {
        requested.y.clamp(0.0, max_y)
    } else {
        0.0
    };
    FloatingRect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FloatingRect, FloatingWorkspace, HASH_GENERATOR_WINDOW, MountIdentity, PointerKind,
        fit_rect,
    };
    use crate::gpui_frontend::{AppliedWindowSize, PreferredWindowSize};

    fn mount(generation: u64) -> MountIdentity {
        MountIdentity {
            generation,
            session_epoch: 12,
        }
    }

    #[test]
    fn fitting_clamps_size_and_position_without_overwriting_requested_geometry() {
        let requested = FloatingRect {
            x: 640.0,
            y: 420.0,
            width: 620.0,
            height: 440.0,
        };
        let fitted = fit_rect(
            requested,
            AppliedWindowSize {
                width: 500.0,
                height: 320.0,
            },
        );

        assert_eq!(
            fitted,
            FloatingRect {
                x: 0.0,
                y: 0.0,
                width: 500.0,
                height: 320.0,
            }
        );
        assert_eq!(requested.width, 620.0);
        assert_eq!(requested.height, 440.0);
        assert_eq!((requested.x, requested.y), (640.0, 420.0));
    }

    #[test]
    fn remount_revokes_old_pointer_capture_and_preserves_position() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 8.0, 9.0, geometry));
        assert!(workspace.update_move(
            payload,
            28.0,
            39.0,
            AppliedWindowSize {
                width: 1000.0,
                height: 800.0,
            }
        ));

        workspace.mount(HASH_GENERATOR_WINDOW, mount(2));

        assert!(!workspace.capture_is_current(payload));
        assert!(!workspace.begin_capture(payload, 80.0, 90.0, geometry));
        assert!(!workspace.update_move(
            payload,
            80.0,
            90.0,
            AppliedWindowSize {
                width: 1000.0,
                height: 800.0,
            }
        ));
        assert!(!workspace.finish_capture(payload));
        let rect = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();
        assert_eq!((rect.requested.x, rect.requested.y), (40.0, 50.0));
    }

    #[test]
    fn active_capture_identity_survives_render_and_refreshes_for_next_painted_gesture() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();

        for kind in [PointerKind::Move, PointerKind::Resize] {
            let payload = workspace
                .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), kind)
                .unwrap();
            assert!(workspace.begin_capture(payload, 10.0, 12.0, geometry));
            assert_eq!(
                workspace.reserve_capture(HASH_GENERATOR_WINDOW, mount(1), kind),
                Some(payload)
            );
            assert!(workspace.capture_is_current(payload));
            assert!(workspace.finish_capture(payload));
            assert!(!workspace.capture_is_current(payload));
            assert!(workspace.begin_capture(payload, 10.0, 12.0, geometry));
            assert!(workspace.finish_capture(payload));

            let next = workspace
                .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), kind)
                .unwrap();
            assert_ne!(next.sequence, payload.sequence);
            assert!(!workspace.begin_capture(payload, 10.0, 12.0, geometry));
        }
    }

    #[test]
    fn finishing_a_focus_click_preserves_requested_position_after_viewport_clamp() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let wide = AppliedWindowSize {
            width: 800.0,
            height: 600.0,
        };
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                wide,
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 150.0, 150.0, geometry));
        assert!(workspace.update_move(payload, 310.0, 290.0, wide));
        assert!(workspace.finish_capture(payload));

        let narrow = AppliedWindowSize {
            width: 700.0,
            height: 500.0,
        };
        let fitted = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                narrow,
            )
            .unwrap();
        assert_eq!((fitted.requested.x, fitted.requested.y), (180.0, 160.0));
        assert_eq!((fitted.fitted.x, fitted.fitted.y), (80.0, 60.0));

        let click = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(click, 350.0, 250.0, fitted));
        assert!(!workspace.capture_has_moved(click));
        assert!(!workspace.move_threshold_crossed(click, 350.0, 250.0));
        assert!(workspace.finish_capture(click));
        let after_click = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                narrow,
            )
            .unwrap();
        assert_eq!(
            (after_click.requested.x, after_click.requested.y),
            (180.0, 160.0)
        );
    }

    #[test]
    fn move_release_only_commits_after_the_gpui_drag_threshold() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 40.0, 50.0, geometry));

        assert!(!workspace.move_threshold_crossed(payload, 41.0, 50.0));
        assert!(workspace.move_threshold_crossed(payload, 42.1, 50.0));
        assert!(!workspace.capture_has_moved(payload));
    }

    #[test]
    fn dragging_from_a_clamped_position_uses_the_visible_origin_and_stays_in_bounds() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let preferred = PreferredWindowSize {
            width: 620.0,
            height: 440.0,
        };
        let large_viewport = AppliedWindowSize {
            width: 800.0,
            height: 600.0,
        };
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let initial = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, large_viewport)
            .unwrap();
        assert!(workspace.begin_capture(payload, 200.0, 200.0, initial));
        assert!(workspace.update_move(payload, 360.0, 340.0, large_viewport));
        assert!(workspace.finish_capture(payload));

        let smaller_viewport = AppliedWindowSize {
            width: 700.0,
            height: 500.0,
        };
        let fitted = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, smaller_viewport)
            .unwrap();
        assert_eq!((fitted.requested.x, fitted.requested.y), (180.0, 160.0));
        assert_eq!((fitted.fitted.x, fitted.fitted.y), (80.0, 60.0));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(payload, 300.0, 300.0, fitted));
        assert!(workspace.update_move(payload, 310.0, 310.0, smaller_viewport));
        assert!(workspace.finish_capture(payload));

        let rect = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, smaller_viewport)
            .unwrap();
        assert_eq!((rect.requested.x, rect.requested.y), (90.0, 70.0));
        assert_eq!((rect.fitted.x, rect.fitted.y), (90.0, 70.0));
    }

    #[test]
    fn raising_a_mounted_window_updates_focus_and_paint_order() {
        let mut workspace = FloatingWorkspace::default();
        let notes = super::FloatingWindowKey("notes");
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        workspace.mount(notes, mount(2));
        assert_eq!(
            workspace.mounted_order(),
            vec![HASH_GENERATOR_WINDOW, notes]
        );
        assert!(workspace.is_focused(notes));

        assert!(workspace.raise(HASH_GENERATOR_WINDOW));

        assert_eq!(
            workspace.mounted_order(),
            vec![notes, HASH_GENERATOR_WINDOW]
        );
        assert!(workspace.is_focused(HASH_GENERATOR_WINDOW));
        assert!(!workspace.raise(super::FloatingWindowKey("closed")));
    }
}
