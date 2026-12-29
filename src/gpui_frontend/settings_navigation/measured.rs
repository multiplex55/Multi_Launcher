//! The outer Settings scroll needs the exact control bounds from this paint.
use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
pub(in crate::gpui_frontend) struct SearchRows {
    rows: Rc<RefCell<Vec<(WindowId, FocusHandle, Bounds<Pixels>)>>>,
}

impl SearchRows {
    pub(in crate::gpui_frontend) fn track(
        &self,
        focus: FocusHandle,
        element: impl IntoElement,
    ) -> AnyElement {
        let rows = self.rows.clone();
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .child(element)
            .on_children_prepainted(move |bounds, window, _| {
                let mut rows = rows.borrow_mut();
                rows.retain(|(_, previous, _)| previous != &focus);
                if let Some(bounds) = bounds.first() {
                    rows.push((window.window_handle().window_id(), focus.clone(), *bounds));
                }
            })
            .into_any_element()
    }

    pub(in crate::gpui_frontend) fn focused(
        &self,
        focus: &FocusHandle,
        window: &Window,
    ) -> Option<Bounds<Pixels>> {
        if !focus.is_focused(window) {
            return None;
        }
        self.rows
            .borrow()
            .iter()
            .find_map(|(host, handle, bounds)| {
                (*host == window.window_handle().window_id() && handle == focus).then_some(*bounds)
            })
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn settings_navigation_compact_rows_follow_exact_focus_and_forget_unmounted_controls() {
        use super::*;

        struct Panel {
            rows: SearchRows,
            upper: FocusHandle,
            lower: FocusHandle,
            show_lower: bool,
        }
        impl Render for Panel {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                self.rows = SearchRows::default();
                div()
                    .flex()
                    .flex_col()
                    .size_full()
                    .child(self.rows.track(
                        self.upper.clone(),
                        div().h(px(32.)).track_focus(&self.upper),
                    ))
                    .child(div().h(px(50.)))
                    .children(self.show_lower.then(|| {
                        self.rows.track(
                            self.lower.clone(),
                            div().h(px(24.)).track_focus(&self.lower),
                        )
                    }))
            }
        }

        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, panel) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Panel {
                    rows: SearchRows::default(),
                    upper: cx.focus_handle(),
                    lower: cx.focus_handle(),
                    show_lower: true,
                })
            })
            .unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let upper = panel.read(cx).upper.clone();
            let lower = panel.read(cx).lower.clone();
            upper.focus(window, cx);
            let first = panel.read(cx).rows.focused(&upper, window).unwrap();
            assert!(panel.read(cx).rows.focused(&lower, window).is_none());
            lower.focus(window, cx);
            let last = panel.read(cx).rows.focused(&lower, window).unwrap();
            assert!(last.top() > first.bottom());
            assert!(panel.read(cx).rows.focused(&upper, window).is_none());
            panel.update(cx, |panel, cx| {
                panel.show_lower = false;
                cx.notify();
            });
            window.draw(cx).clear(cx);
            assert!(panel.read(cx).rows.focused(&lower, window).is_none());
        });
    }
}
