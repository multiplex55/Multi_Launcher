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

    #[inline(never)]
    pub(super) fn render_member_placement(
        &self,
        index: usize,
        row: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut actions = div().flex().flex_wrap().gap_1();
        let overlay = select_overlay(&self.overlays, index, &row, self.revision);
        let entry = &row.windows[member];
        let available = !self.pending
            && !self.dirty()
            && !row.disabled
            && row.valid
            && !entry.disabled
            && overlay
                .and_then(|overlay| overlay.member_native(member))
                .is_some();
        for (label, destination) in [
            ("Move Home", checked::Destination::Home),
            ("Move Target", checked::Destination::Target),
        ] {
            let rect = match destination {
                checked::Destination::Home => entry.home_rect,
                checked::Destination::Target => entry.target_rect,
            };
            let ready = available && rect.is_some_and(|rect| rect.w > 0 && rect.h > 0);
            let expected = row.clone();
            let mount = self.mount.clone();
            let revision = self.revision;
            actions = actions.child(
                Button::new(SharedString::from(format!(
                    "mm-place-member-{index}-{member}-{label}"
                )))
                .label(label)
                .accessibility_label(format!(
                    "{label} for window {}: {}",
                    member + 1,
                    entry.display_label()
                ))
                .small()
                .disabled(!ready)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if mount.is_current()
                        && mount.matches(&view.mount)
                        && !view.pending
                        && !view.dirty()
                        && !view.editing()
                        && view.review.is_none()
                        && view.current(window, cx)
                        && row_current(&view.rows, index, &expected, revision, view.revision)
                    {
                        view.move_member(index, &expected, member, destination, window, cx);
                    }
                })),
            );
        }
        actions
    }

    fn move_member(
        &mut self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
        destination: checked::Destination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let Some(overlay) = select_overlay(&self.overlays, index, row, self.revision) else {
            return;
        };
        if overlay.member_native(member).is_none() {
            return;
        }
        let mut startup_owner = None;
        let mut restored_row = None;
        let receipt = match &overlay.source {
            OverlaySource::Reconnect(overlay) => {
                checked::BindingRowReceipt::from_reconnected(snapshot, index, overlay)
            }
            OverlaySource::Catalog(plan) => checked::BindingRowReceipt::from_catalog(plan, index),
            OverlaySource::Startup(plan, owner) => {
                startup_owner = Some(owner.clone());
                checked::BindingRowReceipt::from_catalog(plan, index)
            }
            OverlaySource::Restore(plan) => {
                restored_row = Some(index);
                self.binding_source.as_ref().and_then(|source| {
                    checked::BindingRowReceipt::from_restore(plan, source, index)
                })
            }
        };
        if let Some(receipt) = receipt {
            self.place_windows(
                PlacementRequest::Member {
                    receipt,
                    member,
                    destination,
                    startup_owner,
                    restored_row,
                },
                window,
                cx,
            );
        }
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
