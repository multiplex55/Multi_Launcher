//! Camera shortcuts shared by the focused editor and viewer canvases.
use super::*;
use multi_launcher::diagram::{ScenePoint, SceneRect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Navigation { Pan(f64, f64), Zoom(f64) }

pub(super) fn over_minimap(frame: Option<SceneRect>, position: gpui::Point<Pixels>) -> bool {
    frame.is_some_and(|frame| frame.contains_point(ScenePoint {
        x: f64::from(position.x.as_f32()), y: f64::from(position.y.as_f32()),
    }))
}

pub(super) fn navigation(key: &str, modifiers: gpui::Modifiers, macos: bool) -> Option<Navigation> {
    let primary = if macos { modifiers.platform && !modifiers.control } else { modifiers.control && !modifiers.platform };
    if !primary || modifiers.alt || modifiers.function { return None; }
    match key {
        "left" if !modifiers.shift => Some(Navigation::Pan(-64., 0.)),
        "right" if !modifiers.shift => Some(Navigation::Pan(64., 0.)),
        "up" if !modifiers.shift => Some(Navigation::Pan(0., -64.)),
        "down" if !modifiers.shift => Some(Navigation::Pan(0., 64.)),
        "+" | "=" | "plus" | "equals" => Some(Navigation::Zoom(1.2)),
        "-" | "minus" if !modifiers.shift => Some(Navigation::Zoom(1. / 1.2)),
        _ => None,
    }
}

impl Navigation {
    pub(super) fn apply(self, mut center: ScenePoint, mut zoom: f64) -> Option<(ScenePoint, f64)> {
        if !zoom.is_finite() || zoom <= 0. || !center.x.is_finite() || !center.y.is_finite() { return None; }
        match self {
            Self::Pan(x, y) => { center.x += x / zoom; center.y += y / zoom; }
            Self::Zoom(factor) => zoom = (zoom * factor).clamp(0.025, 8.),
        }
        (center.x.is_finite() && center.y.is_finite()).then_some((center, zoom))
    }
}

#[cfg(test)]
mod tests {
    use super::{navigation, Navigation, ScenePoint, gpui};
    use gpui_kit::*;
    use std::{cell::RefCell, rc::Rc};

    gpui::actions!(diagram_camera_test, [SearchUp]);

    struct RouteHarness {
        canvas: FocusHandle,
        search: FocusHandle,
        camera_calls: usize,
        search_calls: usize,
    }

    impl Render for RouteHarness {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if view.canvas.is_focused(window) && navigation(event.keystroke.key.as_str(), event.keystroke.modifiers, false).is_some() {
                    view.camera_calls += 1;
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(div().track_focus(&self.canvas))
            .child(div().key_context("LauncherSearch").track_focus(&self.search)
                .on_action(cx.listener(|view, _: &SearchUp, _, _| view.search_calls += 1)))
        }
    }

    #[::core::prelude::v1::test]
    fn raw_camera_keys_leave_scoped_search_actions_with_their_owner() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            gpui_kit::base::init(cx);
            cx.bind_keys([KeyBinding::new("ctrl-up", SearchUp, Some("LauncherSearch"))]);
        });
        let slot = Rc::new(RefCell::new(None));
        let saved = slot.clone();
        let (_, cx) = app.add_window_view(move |window, cx| {
            let view = cx.new(|cx| RouteHarness { canvas: cx.focus_handle(), search: cx.focus_handle(), camera_calls: 0, search_calls: 0 });
            *saved.borrow_mut() = Some(view.clone());
            gpui_kit::base::Root::new(view, window, cx)
        });
        let view = slot.borrow().as_ref().unwrap().clone();
        cx.update(|window, cx| {
            window.activate_window();
            let focus = view.read(cx).canvas.clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("ctrl-up");
        cx.update(|window, cx| {
            assert_eq!(view.read(cx).camera_calls, 1);
            assert_eq!(view.read(cx).search_calls, 0);
            let focus = view.read(cx).search.clone();
            focus.focus(window, cx);
            window.draw(cx).clear(cx);
        });
        cx.simulate_keystrokes("ctrl-up");
        cx.update(|_, cx| {
            assert_eq!(view.read(cx).camera_calls, 1);
            assert_eq!(view.read(cx).search_calls, 1);
        });
    }

    #[::core::prelude::v1::test]
    fn shortcuts_require_the_platform_modifier_and_preserve_plain_arrows() {
        let none = gpui::Modifiers::default();
        let ctrl = gpui::Modifiers { control: true, ..none };
        let cmd = gpui::Modifiers { platform: true, ..none };
        assert_eq!(navigation("left", none, false), None);
        assert_eq!(navigation("left", ctrl, false), Some(Navigation::Pan(-64., 0.)));
        assert_eq!(navigation("up", cmd, true), Some(Navigation::Pan(0., -64.)));
        assert_eq!(navigation("up", ctrl, true), None);
        assert_eq!(navigation("right", gpui::Modifiers { shift: true, ..ctrl }, false), None);
        assert_eq!(navigation("=", gpui::Modifiers { shift: true, ..ctrl }, false), Some(Navigation::Zoom(1.2)));
        assert_eq!(navigation("-", gpui::Modifiers { alt: true, ..ctrl }, false), None);
    }

    #[::core::prelude::v1::test]
    fn navigation_uses_screen_steps_and_clamps_zoom() {
        let center = ScenePoint { x: 10., y: 20. };
        assert_eq!(Navigation::Pan(64., -64.).apply(center, 2.), Some((ScenePoint { x: 42., y: -12. }, 2.)));
        assert_eq!(Navigation::Zoom(1.2).apply(center, 8.), Some((center, 8.)));
        assert_eq!(Navigation::Zoom(1. / 1.2).apply(center, 0.025), Some((center, 0.025)));
        assert!(Navigation::Pan(64., 0.).apply(center, 0.).is_none());
    }

    #[::core::prelude::v1::test]
    fn hover_uses_only_the_painted_minimap_frame() {
        let frame = multi_launcher::diagram::SceneRect {
            min: ScenePoint { x: 20., y: 30. }, max: ScenePoint { x: 80., y: 90. },
        };
        let point = |x, y| gpui::point(gpui::px(x), gpui::px(y));
        assert!(super::over_minimap(Some(frame), point(40., 50.)));
        assert!(!super::over_minimap(Some(frame), point(10., 50.)));
        assert!(!super::over_minimap(None, point(40., 50.)));
    }
}
