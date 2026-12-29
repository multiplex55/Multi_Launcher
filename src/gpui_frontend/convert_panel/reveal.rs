//! Reveal newly focused controls without pinning the viewport during manual scrolling.
use super::super::settings_navigation::reveal_control_offset;
use super::*;

pub(super) struct State {
    pub(super) body: ScrollHandle,
    pub(super) results: ScrollHandle,
    pub(super) copy: [FocusHandle; MAX_TARGETS],
    pub(super) swap: [FocusHandle; MAX_TARGETS],
    pub(super) remove: [FocusHandle; MAX_TARGETS],
    pub(super) add: FocusHandle,
    pub(super) favorite: [FocusHandle; MAX_TARGETS + 1],
    pub(super) format: FocusHandle,
    pub(super) fewer: FocusHandle,
    pub(super) more: FocusHandle,
    pub(super) save: FocusHandle,
    last: Option<FocusHandle>,
    changed: bool,
}

impl State {
    pub(super) fn new(cx: &Context<ConvertPanel>) -> Self {
        Self {
            body: ScrollHandle::new(),
            results: ScrollHandle::new(),
            copy: std::array::from_fn(|_| cx.focus_handle()),
            swap: std::array::from_fn(|_| cx.focus_handle()),
            remove: std::array::from_fn(|_| cx.focus_handle()),
            add: cx.focus_handle(),
            favorite: std::array::from_fn(|_| cx.focus_handle()),
            format: cx.focus_handle(),
            fewer: cx.focus_handle(),
            more: cx.focus_handle(),
            save: cx.focus_handle(),
            last: None,
            changed: false,
        }
    }

    pub(super) fn reveal_add_after_layout(&mut self) {
        // Adding a row moves the focused button without changing its identity.
        self.last = None;
    }

    pub(super) fn begin_frame(&mut self, focus: Option<FocusHandle>) {
        self.changed = self.last != focus;
        self.last = focus;
    }
}

fn reveal(
    viewport: Bounds<Pixels>,
    control: &mut Bounds<Pixels>,
    offset: Pixels,
    max: Pixels,
) -> Pixels {
    let next = reveal_control_offset(viewport, *control, offset, max);
    // Both measurements are in window coordinates. Account for the inner move
    // before deciding whether Copy is visible inside the outer viewport.
    control.origin.y += next - offset;
    next
}

impl ConvertPanel {
    pub(super) fn reveal_wrapper(
        &self,
        focus: &FocusHandle,
        nested: bool,
        mount: MountIdentity,
        cx: &Context<Self>,
    ) -> Div {
        if !self.reveal.changed || self.reveal.last.as_ref() != Some(focus) {
            return div();
        }
        let owner = cx.weak_entity();
        let focus = focus.clone();
        div().on_children_prepainted(move |bounds, window, _| {
            let Some(mut control) = bounds.into_iter().next() else {
                return;
            };
            let owner = owner.clone();
            let focus = focus.clone();
            window.on_next_frame(move |window, app| {
                if !focus.is_focused(window) {
                    return;
                }
                let _ = owner.update(app, |view, cx| {
                    if !view.current(mount, window, cx) {
                        return;
                    }
                    for scroll in nested
                        .then_some(&view.reveal.results)
                        .into_iter()
                        .chain([&view.reveal.body])
                    {
                        let offset = scroll.offset();
                        let y = reveal(
                            scroll.bounds(),
                            &mut control,
                            offset.y,
                            scroll.max_offset().y,
                        );
                        if y != offset.y {
                            scroll.set_offset(point(offset.x, y));
                            window.refresh();
                        }
                    }
                });
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Bounds, point, px, reveal, size};

    #[test]
    fn copy_reveals_in_both_viewports_and_preferences_only_scroll_the_body() {
        let rect = |top, height| Bounds::new(point(px(0.), px(top)), size(px(80.), px(height)));
        let body = rect(0., 160.);
        let results = rect(300., 220.);
        let mut copy = rect(600., 24.);
        assert_eq!(reveal(results, &mut copy, px(0.), px(120.)), px(-120.));
        assert_eq!(copy.top(), px(480.));
        assert_eq!(reveal(body, &mut copy, px(0.), px(500.)), px(-412.));
        assert_eq!(copy.top(), px(68.));
        let mut save = rect(185., 24.);
        assert_eq!(reveal(body, &mut save, px(-412.), px(461.)), px(-461.));
        assert_eq!(save.bottom(), body.bottom());
        let mut format = rect(-461., 24.);
        assert_eq!(reveal(body, &mut format, px(-461.), px(461.)), px(0.));
        assert_eq!(format.top(), body.top());
    }
}
