//! One-shot Settings Search delivery to the measured, current gesture host.
use super::*;
use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend) enum GestureTarget {
    Enabled,
    DebugLogging,
    ShowTrail,
    TrailColor,
    TrailWidth,
    TrailInterval,
    RecognitionInterval,
    ShowHint,
    HintOffsetX,
    HintOffsetY,
    WheelCycleGate,
    CancelBehavior,
    NoMatchBehavior,
    IgnoreWindowTitles,
}

pub(super) struct Pending {
    request: Rc<GestureRequest>,
    mount: utility_mount::MountReceipt,
    retries: u8,
}

impl Pending {
    pub(super) fn new(request: GestureRequest, mount: utility_mount::MountReceipt) -> Self {
        Self {
            request: Rc::new(request),
            mount,
            retries: 2,
        }
    }
}

#[derive(Clone)]
pub(super) struct Measure {
    target: GestureTarget,
    rect: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Measure {
    pub(super) fn observe(&self, target: GestureTarget, row: Div) -> Div {
        if !self.matches_row(target) {
            return row;
        }
        let rect = self.rect.clone();
        row.on_children_prepainted(move |bounds, _, _| {
            rect.set(bounds.into_iter().reduce(|a, b| a.union(&b)));
        })
    }

    fn matches_row(&self, target: GestureTarget) -> bool {
        self.target == target
            || (self.target == GestureTarget::HintOffsetY && target == GestureTarget::HintOffsetX)
    }

    pub(super) fn record_ignore(&self, bounds: &[Bounds<Pixels>]) {
        if self.target == GestureTarget::IgnoreWindowTitles {
            self.rect.set(bounds.first().copied());
        }
    }
}

fn reveal_offset(
    viewport: Bounds<Pixels>,
    row: Bounds<Pixels>,
    offset: Pixels,
    max: Pixels,
) -> Pixels {
    let delta = if row.top() < viewport.top() {
        viewport.top() - row.top()
    } else if row.bottom() > viewport.bottom() {
        viewport.bottom() - row.bottom()
    } else {
        px(0.)
    };
    (offset + delta).clamp(-max.max(px(0.)), px(0.))
}

impl GestureSettingsEditor {
    pub(super) fn accept_navigation(
        &mut self,
        request: Option<GestureRequest>,
        borrowed_root: Option<&RootWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = request else {
            self.navigation = None;
            return;
        };
        if !self.current_window(window) || self.picker.is_some() || window.has_active_dialog(cx) {
            return;
        }
        // The attached opener already holds a mutable lease on the root.
        // Deferred and native deliveries can instead read it through the weak owner.
        let Some(owner) = self.root.upgrade() else {
            return;
        };
        let root = borrowed_root.unwrap_or_else(|| owner.read(cx));
        let Some(native) = self.native else {
            return;
        };
        if !request.current(root, cx)
            || root
                .gesture_settings
                .as_ref()
                .is_none_or(|editor| editor.entity_id() != cx.entity_id())
            || !self.tracked_host(root, self.host.window_id(), native, self.popout)
            || current_foreground_identity() != Some(native.identity)
            || if self.popout {
                !checked_hash_popup_visible(native)
            } else {
                root.floating_workspace.focused_window() != Some(FLOATING_KEY)
                    || !root
                        .floating_workspace
                        .is_mounted(FLOATING_KEY, self.floating_mount())
            }
        {
            return;
        }
        self.close_color_popup(cx);
        if !self.popout {
            self.collapsed = false;
        }
        self.focus.focus(window, cx);
        self.navigation = Some(Pending::new(request, self.mount()));
        cx.notify();
    }

    fn navigation_current(
        &self,
        pending: &Pending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if window.has_active_dialog(cx) {
            return false;
        }
        let (Some(root), Some(native)) = (self.root.upgrade(), self.native) else {
            return false;
        };
        let root = root.read(cx);
        self.current_window(window)
            && pending.mount.matches(&self.mount)
            && pending.request.current(root, cx)
            && root
                .gesture_settings
                .as_ref()
                .is_some_and(|view| view.entity_id() == cx.entity_id())
            && self.tracked_host(root, self.host.window_id(), native, self.popout)
            && current_foreground_identity() == Some(native.identity)
            && window.is_window_active()
            && self.focus.is_focused(window)
            && self.picker.is_none()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && if self.popout {
                checked_hash_popup_visible(native)
            } else {
                !self.collapsed
                    && root.floating_workspace.focused_window() == Some(FLOATING_KEY)
                    && root
                        .floating_workspace
                        .is_mounted(FLOATING_KEY, self.floating_mount())
            }
    }

    pub(super) fn prepare_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Measure> {
        let pending = self.navigation.as_ref()?;
        if self.rehosting || self.busy {
            return None;
        }
        if self.session.is_none() || !self.navigation_current(pending, window, cx) {
            self.navigation = None;
            return None;
        }
        let request = pending.request.clone();
        let measure = Measure {
            target: request.target,
            rect: Rc::new(Cell::new(None)),
        };
        let rect = measure.rect.clone();
        let editor = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = editor.update(app, |editor, cx| {
                if editor
                    .navigation
                    .as_ref()
                    .is_none_or(|pending| !Rc::ptr_eq(&pending.request, &request))
                {
                    return;
                }
                let Some(mut pending) = editor.navigation.take() else {
                    return;
                };
                if !editor.navigation_current(&pending, window, cx) || editor.busy {
                    return;
                }
                let viewport = editor.scroll.bounds();
                if let Some(row) = rect
                    .get()
                    .filter(|row| row.size.height > px(0.) && viewport.size.height > px(0.))
                {
                    let mut offset = editor.scroll.offset();
                    let y = reveal_offset(viewport, row, offset.y, editor.scroll.max_offset().y);
                    if y == offset.y {
                        editor
                            .fields
                            .target_focus(request.target, &editor.trail_picker.focus, cx)
                            .focus(window, cx);
                        cx.notify();
                        return;
                    }
                    offset.y = y;
                    editor.scroll.set_offset(offset);
                }
                if pending.retries > 0 {
                    pending.retries -= 1;
                    editor.navigation = Some(pending);
                    cx.notify();
                }
            });
        });
        Some(measure)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, Cell, GestureTarget, Measure, Pixels, Rc, point, px, reveal_offset, size};

    fn rect(y: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.), px(y)), size(px(200.), px(h)))
    }

    #[test]
    fn measured_gesture_reveal_preserves_visible_rows_and_clamps_to_content() {
        let view = rect(100., 180.);
        for (row, expected) in [
            (rect(110., 20.), -60.),
            (rect(80., 28.), -40.),
            (rect(275., 28.), -83.),
            (rect(900., 20.), -300.),
            (rect(0., 20.), 0.),
        ] {
            assert_eq!(reveal_offset(view, row, px(-60.), px(300.)), px(expected));
        }
    }

    #[test]
    fn ignore_navigation_uses_the_measured_input_after_arbitrary_title_rows() {
        let measure = Measure {
            target: GestureTarget::IgnoreWindowTitles,
            rect: Rc::new(Cell::new(None)),
        };
        let input = rect(930., 28.);
        measure.record_ignore(&[input]);
        assert!(!measure.matches_row(GestureTarget::NoMatchBehavior));
        assert_eq!(measure.rect.get(), Some(input));
    }
}
