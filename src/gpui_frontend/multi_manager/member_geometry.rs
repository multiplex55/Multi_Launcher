//! Capture the current native rectangle into a workspace member's draft.
use super::*;
use multi_launcher::multi_manager::model::MmWindow;
use multi_launcher::window_catalog::{WindowNativeIdentity, native_window_identity};

pub(super) struct GeometryBinding {
    index: usize,
    member: usize,
    revision: u64,
    native: WindowNativeIdentity,
    // Capture alone proves an HWND, never placement authority. Preserve only
    // a checked overlay from before this member's first geometry edit.
    placement: Option<PlacementOverlay>,
}

impl GeometryBinding {
    fn matches(&self, index: usize, member: usize, revision: u64) -> bool {
        self.index == index && self.member == member && self.revision == revision
    }

    fn placement(&self, index: usize, member: usize, revision: u64, committed: &MmWorkspace) -> Option<&PlacementOverlay> {
        let overlay = self.placement.as_ref()?;
        (self.matches(index, member, revision)
            && overlay_current(overlay, index, committed, revision)
            && overlay.member_native(member) == Some(self.native)).then_some(overlay)
    }
}

impl MultiManagerView {
    fn member_placement_overlay(&self, index: usize, row: &MmWorkspace, member: usize) -> Option<&PlacementOverlay> {
        if let Some(overlay) = select_overlay(&self.overlays, index, row, self.workspace_draft.revision()) {
            return overlay.member_native(member).map(|_| overlay);
        }
        self.retained_geometry_overlay(index, member)
    }

    pub(super) fn retained_geometry_overlay(&self, index: usize, member: usize) -> Option<&PlacementOverlay> {
        let snapshot = self.workspace_draft.snapshot()?;
        let committed = snapshot.workspaces().get(index)?;
        self.geometry_binding.as_ref()?.placement(index, member, self.workspace_draft.revision(), committed)
    }

    // Callers advance the draft revision immediately after staging. Other
    // authoring commands invalidate the binding rather than rebasing it.
    pub(super) fn stage_member_update(&mut self, index: usize, member: usize, updated: MmWindow) {
        let row = &self.workspace_draft.rows()[index];
        let previous = &row.windows[member];
        let geometry_only = MmWindow {
            home_rect: updated.home_rect, target_rect: updated.target_rect, ..previous.clone()
        } == updated;
        let next = self.geometry_binding(index, row, member).filter(|_| geometry_only).map(|native| {
            let revision = self.workspace_draft.revision().wrapping_add(1);
            let placement = self.member_placement_overlay(index, row, member).map(|overlay| {
                PlacementOverlay { revision, ..overlay.clone() }
            });
            GeometryBinding {
                index, member, revision, native, placement,
            }
        });
        if let Some(OverlaySource::Startup(plan, owner)) = next.as_ref()
            .and_then(|binding| binding.placement.as_ref()).map(|overlay| &overlay.source)
        {
            owner.withdraw_catalog(plan);
            self.overlay_revision = self.overlay_revision.wrapping_add(1);
        } else {
            self.retire_auto_reconnect();
        }
        self.overlays.clear();
        self.geometry_binding = next;
        self.workspace_draft.rows_mut()[index].windows[member] = updated;
    }

    fn geometry_binding(
        &self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
    ) -> Option<WindowNativeIdentity> {
        // Reconnect can replace the HWND from an earlier immediate capture.
        // Keep using that exact proof across subsequent edits and captures.
        if let Some(binding) = self.geometry_binding.as_ref()
            .filter(|binding| binding.matches(index, member, self.workspace_draft.revision()))
        {
            if binding.placement.is_some() {
                return self.retained_geometry_overlay(index, member)?.member_native(member);
            }
            return Some(binding.native);
        }
        self.member_native(index, row, member)
    }

    #[inline(never)]
    pub(super) fn append_member_geometry(
        &self,
        mut actions: Div,
        index: usize,
        row: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let available = !self.pending && self.geometry_binding(index, &row, member).is_some();
        for (label, home) in [("Capture Home", true), ("Capture Target", false)] {
            let expected = row.clone();
            let mount = self.mount.clone();
            let revision = self.workspace_draft.revision();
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
                        && row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
                    {
                        view.capture_member_geometry(index, expected.clone(), member, home, cx);
                    }
                })),
            );
        }
        actions
    }

    #[inline(never)]
    pub(super) fn append_member_placement(
        &self,
        mut actions: Div,
        index: usize,
        row: Arc<MmWorkspace>,
        member: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let overlay = self.member_placement_overlay(index, &row, member);
        let entry = &row.windows[member];
        let available = !self.pending
            && self.workspace_ready && self.capture_slot.is_none()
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
            let revision = self.workspace_draft.revision();
            let attempt = self.attempt;
            let overlay_revision = self.overlay_revision;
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
                    if ready && mount.is_current()
                        && mount.matches(&view.mount)
                        && !view.pending
                        && view.workspace_ready && view.capture_slot.is_none()
                        && view.attempt == attempt && view.overlay_revision == overlay_revision
                        && !view.editing()
                        && view.review.is_none()
                        && view.current(window, cx)
                        && row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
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
        let Some(snapshot) = self.workspace_draft.snapshot() else {
            return;
        };
        let Some(overlay) = self.member_placement_overlay(index, row, member) else {
            return;
        };
        if overlay.member_native(member).is_none() {
            return;
        }
        let mut startup_owner = None;
        let mut restored_row = None;
        let receipt = match &overlay.source {
            OverlaySource::Reconnect(overlay) => {
                checked::BindingRowReceipt::from_reconnected(&snapshot, index, overlay)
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
        if let Some(placement) = receipt.and_then(|receipt|
            checked::MemberPlacement::from_draft(receipt, &snapshot, index, row, member, destination))
        {
            self.place_windows(
                PlacementRequest::Member {
                    placement,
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
        let revision = self.workspace_draft.revision();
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
                    || !row_current(&view.workspace_draft.rows(), index, &expected, revision, view.workspace_draft.revision())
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
                    let mut entry = saved.clone();
                    if home {
                        entry.home_rect = Some(rect);
                    } else {
                        entry.target_rect = Some(rect);
                    }
                    view.stage_member_update(index, member, entry);
                    view.workspace_draft.bump();
                }
                let destination = if home { "Home" } else { "Target" };
                view.message = Some(format!("Captured {destination} rectangle."));
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{GeometryBinding, MmWindow, MmWorkspace, OverlaySource, PlacementOverlay, WindowNativeIdentity, checked};
    use multi_launcher::window_catalog::{WindowSwitchIdentity, WindowTargetIdentity};

    #[test]
    fn member_placement_requires_exact_draft_revision_member_and_native_binding() {
        let committed = MmWorkspace { windows: vec![MmWindow::default()], ..Default::default() };
        let native = WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 };
        let mut binding = GeometryBinding { index: 1, member: 0, revision: 4, native, placement: None };
        assert!(binding.placement(1, 0, 4, &committed).is_none());
        let identity = WindowSwitchIdentity { native, descriptor: WindowTargetIdentity {
            hwnd: 42, pid: 7, executable: Some("editor.exe".into()), process_path: None, class_name: None,
        }};
        binding.placement = Some(PlacementOverlay {
            index: 1, revision: 4, expected: committed.clone(),
            source: OverlaySource::Reconnect(checked::ReconnectedWorkspace {
                workspace: committed.clone(), identities: [(0, identity)].into_iter().collect(), summary: Default::default(),
            }),
        });
        assert!(binding.placement(1, 0, 4, &committed).is_some());
        assert!(binding.placement(1, 0, 5, &committed).is_none());
        assert!(binding.placement(1, 1, 4, &committed).is_none());
        assert!(binding.placement(0, 0, 4, &committed).is_none());
        binding.native.tid += 1;
        assert!(binding.placement(1, 0, 4, &committed).is_none());
    }
}
