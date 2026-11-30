//! Capture the current native rectangle into a workspace member's draft.
use super::*;
use multi_launcher::window_catalog::{WindowNativeIdentity, native_window_identity};

pub(super) struct GeometryBinding {
    index: usize,
    member: usize,
    revision: u64,
    native: WindowNativeIdentity,
}

impl MultiManagerView {
    fn geometry_binding(
        &self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
    ) -> Option<WindowNativeIdentity> {
        self.member_native(index, row, member).or_else(|| {
            self.geometry_binding
                .as_ref()
                .filter(|binding| {
                    binding.index == index
                        && binding.member == member
                        && binding.revision == self.revision
                })
                .map(|binding| binding.native)
        })
    }

    #[inline(never)]
    pub(super) fn render_member_geometry(
        &self,
        index: usize,
        row: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut actions = div().flex().flex_wrap().gap_1();
        let available = !self.pending && self.geometry_binding(index, &row, member).is_some();
        for (label, home) in [("Capture Home", true), ("Capture Target", false)] {
            let expected = row.clone();
            let mount = self.mount.clone();
            let revision = self.revision;
            actions = actions.child(
                Button::new(SharedString::from(format!(
                    "mm-geometry-{index}-{member}-{home}"
                )))
                .label(label)
                .small()
                .disabled(!available)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if mount.is_current()
                        && mount.matches(&view.mount)
                        && !view.pending
                        && !view.editing()
                        && view.review.is_none()
                        && view.current(window, cx)
                        && row_current(&view.rows, index, &expected, revision, view.revision)
                    {
                        view.capture_member_geometry(index, expected.clone(), member, home, cx);
                    }
                })),
            );
        }
        actions
    }

    fn capture_member_geometry(
        &mut self,
        index: usize,
        expected: Arc<MmWorkspace>,
        member: usize,
        home: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(native) = self.geometry_binding(index, &expected, member) else {
            return;
        };
        let mount = self.mount.clone();
        let revision = self.revision;
        let attempt = self.attempt;
        let task = cx.background_executor().spawn(async move {
            if native_window_identity(native.hwnd) != Some(native) {
                return None;
            }
            let rect = multi_launcher::multi_manager::win::window_rect(native.hwnd)?;
            (native_window_identity(native.hwnd) == Some(native)).then_some(rect)
        });
        cx.spawn(async move |view, cx| {
            let rect = task.await;
            let _ = view.update(cx, |view, cx| {
                if view.pending
                    || view.editing()
                    || view.review.is_some()
                    || view.attempt != attempt
                    || !mount.is_current()
                    || !mount.matches(&view.mount)
                    || view.admission.is_fenced()
                    || !row_current(&view.rows, index, &expected, revision, view.revision)
                    || view.geometry_binding(index, &expected, member) != Some(native)
                {
                    return;
                }
                let Some(rect) = rect else {
                    view.message = Some(
                        "Could not read the bound window rectangle. Reconnect and try again."
                            .into(),
                    );
                    cx.notify();
                    return;
                };
                let saved = &expected.windows[member];
                let old = if home {
                    saved.home_rect
                } else {
                    saved.target_rect
                };
                if old != Some(rect) {
                    view.retire_auto_reconnect();
                    view.overlays.clear();
                    let entry = &mut view.rows[index].windows[member];
                    if home {
                        entry.home_rect = Some(rect);
                    } else {
                        entry.target_rect = Some(rect);
                    }
                    view.revision = view.revision.wrapping_add(1);
                    view.geometry_binding = Some(GeometryBinding {
                        index,
                        member,
                        revision: view.revision,
                        native,
                    });
                }
                let destination = if home { "Home" } else { "Target" };
                view.message = Some(format!("Captured {destination} rectangle."));
                cx.notify();
            });
        })
        .detach();
    }
}
