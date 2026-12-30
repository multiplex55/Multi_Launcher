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

/// Display-only reconnect results retained across geometry-only edits. These
/// overlays never enter `MultiManagerView::overlays` or authorize placement.
pub(super) struct DisplayBindings {
    snapshot: CheckedWorkspaceSnapshot,
    revision: u64,
    rows: Vec<PlacementOverlay>,
}

#[derive(Default)]
pub(super) struct DisplayProjection {
    pub(super) members: std::collections::HashMap<(usize, usize), MmBindingStatus>,
    pub(super) summaries: std::collections::HashMap<usize, (usize, &'static str)>,
}

impl DisplayBindings {
    pub(super) fn at_revision(&self, revision: u64) -> bool {
        self.revision == revision
    }

    fn matches_source(&self, snapshot: &CheckedWorkspaceSnapshot, revision: u64) -> bool {
        self.at_revision(revision)
            && self.snapshot.path() == snapshot.path()
            && self.snapshot.source() == snapshot.source()
            && self.snapshot.workspaces() == snapshot.workspaces()
    }

    fn row(
        &self,
        snapshot: &CheckedWorkspaceSnapshot,
        bindings: Option<&checked::CheckedBindingSource>,
        index: usize,
        row: &MmWorkspace,
        revision: u64,
    ) -> Option<&PlacementOverlay> {
        if !self.matches_source(snapshot, revision) { return None; }
        self.rows.iter().find(|overlay| {
            overlay_current(overlay, index, row, revision)
                && display_source_matches(overlay, snapshot, bindings)
        })
    }
}

fn display_source_matches(
    overlay: &PlacementOverlay,
    snapshot: &CheckedWorkspaceSnapshot,
    bindings: Option<&checked::CheckedBindingSource>,
) -> bool {
    match &overlay.source {
        OverlaySource::Reconnect(_) => true,
        OverlaySource::Catalog(plan) => plan.matches_snapshot(snapshot),
        OverlaySource::Startup(plan, owner) => owner.is_current() && plan.matches_snapshot(snapshot),
        OverlaySource::Restore(plan) => plan.matches_snapshot(snapshot)
            && bindings.is_some_and(|source| plan.matches_binding_source(source)),
    }
}

fn geometry_only(previous: &MmWindow, updated: &MmWindow) -> bool {
    MmWindow { home_rect: updated.home_rect, target_rect: updated.target_rect, ..previous.clone() } == *updated
}

fn advance_display_bindings(
    snapshot: &CheckedWorkspaceSnapshot,
    bindings: Option<&checked::CheckedBindingSource>,
    rows: &[MmWorkspace],
    overlays: &[PlacementOverlay],
    previous: Option<&DisplayBindings>,
    revision: u64,
    index: usize,
    member: usize,
    updated: &MmWindow,
) -> Option<DisplayBindings> {
    if !geometry_only(rows.get(index)?.windows.get(member)?, updated) { return None; }
    let next_revision = revision.wrapping_add(1);
    let mut retained = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        let overlay = overlays.iter().rev().find(|overlay| {
            overlay_current(overlay, row_index, row, revision)
                && display_source_matches(overlay, snapshot, bindings)
        }).or_else(|| previous?.row(snapshot, bindings, row_index, row, revision));
        let Some(mut overlay) = overlay.cloned() else { continue; };
        if row_index == index { overlay.expected.windows[member] = updated.clone(); }
        overlay.revision = next_revision;
        retained.push(overlay);
    }
    (!retained.is_empty()).then(|| DisplayBindings { snapshot: snapshot.clone(), revision: next_revision, rows: retained })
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
    pub(super) fn retained_display_statuses(&self) -> DisplayProjection {
        let mut projection = DisplayProjection::default();
        if self.pending { return projection; }
        let Some(display) = self.display_bindings.as_ref() else { return projection; };
        let Some(snapshot) = self.workspace_draft.snapshot() else { return projection; };
        let revision = self.workspace_draft.revision();
        if !display.matches_source(&snapshot, revision) { return projection; }
        let rows = self.workspace_draft.rows();
        for overlay in &display.rows {
            let Some(row) = rows.get(overlay.index) else { continue; };
            if !overlay_current(overlay, overlay.index, row, revision)
                || !display_source_matches(overlay, &snapshot, self.binding_source.as_ref()) { continue; }
            let label = if matches!(&overlay.source, OverlaySource::Restore(_)) { "restored" } else { "reconnected" };
            projection.summaries.insert(overlay.index, (overlay.bound_count(), label));
            for member in 0..row.windows.len() {
                if let Some(status) = overlay.member_binding_status(member) {
                    projection.members.insert((overlay.index, member), status);
                }
            }
        }
        projection
    }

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
        let geometry_only = geometry_only(previous, &updated);
        let display = self.workspace_draft.snapshot().and_then(|snapshot| advance_display_bindings(
            &snapshot, self.binding_source.as_ref(), &self.workspace_draft.rows(), &self.overlays,
            self.display_bindings.as_ref(), self.workspace_draft.revision(), index, member, &updated,
        ));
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
        self.display_bindings = display;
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
    use super::{GeometryBinding, MmBindingStatus, MmWindow, MmWorkspace, OverlaySource, PlacementOverlay,
        WindowNativeIdentity, advance_display_bindings, checked, store};
    use multi_launcher::multi_manager::model::MmRect;
    use multi_launcher::window_catalog::{WindowSwitchIdentity, WindowTargetIdentity};

    #[::core::prelude::v1::test]
    fn geometry_edits_preserve_only_current_sibling_display_statuses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspaces.json");
        let seed: Vec<_> = ["Alpha", "Beta"].into_iter().map(|name| MmWorkspace {
            id: name.into(), name: name.into(), windows: vec![MmWindow {
                captured_title: name.into(), ..Default::default()
            }], ..Default::default()
        }).collect();
        let bytes = serde_json::to_vec(&seed).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let snapshot = store::load_checked_workspaces(&path, || true).unwrap();
        let mut rows = snapshot.workspaces().to_vec();
        let overlays: Vec<_> = rows.iter().enumerate().map(|(index, row)| {
            let mut reconnected = row.clone();
            reconnected.windows[0].binding_status = MmBindingStatus::Reconnected;
            let native = WindowNativeIdentity { hwnd: index + 1, pid: 7, tid: 8 };
            let identity = WindowSwitchIdentity { native, descriptor: WindowTargetIdentity {
                hwnd: native.hwnd, pid: native.pid, executable: None, process_path: None, class_name: None,
            }};
            PlacementOverlay { index, revision: 4, expected: row.clone(),
                source: OverlaySource::Reconnect(checked::ReconnectedWorkspace {
                    workspace: reconnected, identities: [(0, identity)].into_iter().collect(), summary: Default::default(),
                }) }
        }).collect();
        let rect = MmRect { x: 0, y: 0, w: 460, h: 240 };
        let mut updated = rows[0].windows[0].clone();
        updated.home_rect = Some(rect);
        let display = advance_display_bindings(&snapshot, None, &rows, &overlays, None, 4, 0, 0, &updated).unwrap();
        rows[0].windows[0] = updated;
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(display.row(&snapshot, None, index, row, 5).unwrap().member_binding_status(0), Some(MmBindingStatus::Reconnected));
            assert!(display.row(&snapshot, None, index, row, 6).is_none());
        }
        let mut updated = rows[0].windows[0].clone();
        updated.target_rect = Some(rect);
        let next = advance_display_bindings(&snapshot, None, &rows, &[], Some(&display), 5, 0, 0, &updated).unwrap();
        rows[0].windows[0] = updated.clone();
        assert!(next.row(&snapshot, None, 1, &rows[1], 6).is_some());
        let mut renamed = updated.clone();
        renamed.alias = "Different".into();
        assert!(advance_display_bindings(&snapshot, None, &rows, &[], Some(&next), 6, 0, 0, &renamed).is_none());
        let mut changed = rows[1].clone();
        changed.windows.push(MmWindow::default());
        assert!(next.row(&snapshot, None, 1, &changed, 6).is_none());
        assert!(next.row(&snapshot, None, 0, &rows[1], 6).is_none());
        std::fs::write(&path, [bytes.as_slice(), b" "].concat()).unwrap();
        let changed_source = store::load_checked_workspaces(&path, || true).unwrap();
        assert!(next.row(&changed_source, None, 1, &rows[1], 6).is_none());
    }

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
