//! Review is intentionally non-executable. Only buttons backed by the shared
//! eligibility projection may open the modal. Dismissal discards its receipt.
use super::*;
use multi_launcher::persistence::{
    PendingRecoveryIntent, PersistentStoreId, RecoveryReviewSource, StoreOwnership,
};
use std::cell::Cell;

#[derive(Default)]
pub(super) struct ReviewState {
    // Button focus must survive the re-render caused by the dialog itself.
    controls: RefCell<HashMap<PersistentStoreId, [FocusHandle; 2]>>,
    pending: Option<Rc<Review>>,
}

#[derive(Clone)]
struct Review {
    mount: MountReceipt,
    health_id: DataRequestId,
    list_id: Option<DataRequestId>,
    health: Rc<[StoreHealthReport]>,
    snapshots: Rc<[SnapshotRecord]>,
    selected: Option<String>,
    store: PersistentStoreId,
    intent: PendingRecoveryIntent,
}

impl Report {
    fn source(&self) -> RecoveryReviewSource<'_> {
        RecoveryReviewSource {
            health: &self.rows,
            snapshots: &self.snapshots.rows,
            selected: self.snapshots.selected.as_deref(),
        }
    }
}

impl Review {
    fn issue(
        mount: &MountReceipt,
        report: &Report,
        store: PersistentStoreId,
        intent: PendingRecoveryIntent,
    ) -> Option<Self> {
        if !mount.is_current()
            || report.busy()
            || report.section != Section::Recovery
            || report.error.is_some()
            || (matches!(intent, PendingRecoveryIntent::Restore { .. })
                && (report.snapshots.error.is_some() || report.snapshots.published.is_none()))
        {
            return None;
        }
        Some(Self {
            mount: mount.clone(),
            health_id: report.health_published?,
            list_id: report.snapshots.published,
            health: report.rows.clone(),
            snapshots: report.snapshots.rows.clone(),
            selected: report.snapshots.selected.clone(),
            store,
            intent,
        })
    }

    // The worker can restart its request numbering. Compare the accepted
    // records themselves as well as the operation IDs and exact selection.
    fn current_label(&self, mount: &MountReceipt, report: &Report) -> Option<&'static str> {
        if !self.mount.is_current()
            || !self.mount.matches(mount)
            || report.section != Section::Recovery
            || report.busy()
            || report.health_published != Some(self.health_id)
            || report.snapshots.published != self.list_id
            || !Rc::ptr_eq(&self.health, &report.rows)
            || !Rc::ptr_eq(&self.snapshots, &report.snapshots.rows)
            || report.snapshots.selected != self.selected
            || report.error.is_some()
            || (matches!(self.intent, PendingRecoveryIntent::Restore { .. })
                && report.snapshots.error.is_some())
        {
            return None;
        }
        let source = report.source();
        if !source.confirmation_is_current(&self.intent) {
            return None;
        }
        let row = source.rows().find(|row| row.store.id == self.store)?;
        if row.restore.as_ref() == Some(&self.intent) {
            Some(row.label)
        } else if row.reset.as_ref() == Some(&self.intent) {
            Some(row.store.label)
        } else {
            None
        }
    }
}

impl ReviewState {
    fn cancel(&mut self, current: &Rc<Review>) -> bool {
        if !self
            .pending
            .as_ref()
            .is_some_and(|pending| Rc::ptr_eq(pending, current))
        {
            return false;
        }
        self.pending = None;
        true
    }
}

pub(super) fn render(view: &PanelView, cx: &mut Context<RootWindow>) -> AnyElement {
    let report = &view.report;
    let palette = appearance::current(cx).palette;
    let mut panel = div().id("data-recovery-body").size_full().min_h_0().min_w_0().flex().flex_col().gap_2().p_2()
        .child(Label::new("Next launch").id("data-recovery-heading").font_weight(FontWeight::SEMIBOLD))
        .child(Label::new("Review a restore or reset for the next launch. Multi Launcher preserves current data before replacement. Staging is unavailable.")
            .id("data-recovery-description").whitespace_normal());
    if report.busy() {
        panel = panel.child(Label::new("Recovery validation is active…").id("data-recovery-busy"));
    } else if report.error.is_some() || report.snapshots.error.is_some() {
        panel = panel.child(
            Label::new("Refresh Storage Health and Backups to check recovery eligibility.")
                .id("data-recovery-read-failure")
                .text_color(appearance::to_hsla(palette.warning))
                .whitespace_normal(),
        );
    }
    let mut list = div()
        .id("data-recovery-list")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll();
    for row in report.source().rows() {
        let store = row.store.id;
        let controls = view
            .recovery
            .controls
            .borrow_mut()
            .entry(store)
            .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true)))
            .clone();
        let mut line = div()
            .id(("data-recovery-row", store as usize))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .py_1()
            .child(Label::new(row.label).id(("data-recovery-name", store as usize)));
        for (focus, (id, label, intent, accessible)) in controls.into_iter().zip([
            (
                "data-recovery-restore",
                "Restore selected backup",
                row.restore,
                format!("Restore {}", row.label),
            ),
            (
                "data-recovery-reset",
                "Reset",
                row.reset,
                format!("Reset {}", row.store.label),
            ),
        ]) {
            let issued =
                intent.and_then(|intent| Review::issue(&view.mount, report, store, intent));
            let mut button = Button::new((id, store as usize))
                .small()
                .compact()
                .label(label)
                .accessibility_label(accessible)
                .track_focus(&focus)
                .disabled(issued.is_none());
            if let Some(review) = issued {
                button = button.on_click(cx.listener(move |root, _, window, cx| {
                    root.open_data_recovery_review(review.clone(), &focus, window, cx);
                }));
            }
            line = line.child(button);
        }
        if row.store.ownership == StoreOwnership::External {
            line = line.child(
                Label::new("External path — automatic backup/restore disabled")
                    .id(("data-recovery-external", store as usize))
                    .whitespace_normal(),
            );
        }
        list = list.child(line);
    }
    panel.child(list).into_any_element()
}

fn review_escape(key: &str, modifiers: Modifiers, held: bool) -> bool {
    key == "escape" && modifiers == Modifiers::default() && !held
}

impl RootWindow {
    fn cancel_data_recovery_review(
        &mut self,
        review: &Rc<Review>,
        escape: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.data_health_allowed()
            || !self.floating_workspace_host_is_current()
            || self.floating_workspace.focused_window() != Some(KEY)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if view.host != window.window_handle().window_id()
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || review.current_label(&view.mount, &view.report).is_none()
            || !view.recovery.cancel(review)
        {
            return;
        }
        if escape {
            self.pane_escape_latched = true;
        }
        window.close_dialog(cx);
        cx.notify();
    }

    fn open_data_recovery_review(
        &mut self,
        review: Review,
        opener: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.data_health_allowed()
            || !self.data_health_host_current(window, cx)
            || self.floating_workspace.focused_window() != Some(KEY)
        {
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if view.recovery.pending.is_some()
            || !view.owns_focus(window, cx)
            || !view
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
        {
            return;
        }
        let Some(label) = review.current_label(&view.mount, &view.report) else {
            return;
        };
        let (description, warning) = review.intent.confirmation_copy(label);
        let review = Rc::new(review);
        view.recovery.pending = Some(review.clone());
        // WindowState captures the current focus before opening a dialog and
        // restores it on close. A pointer click need not have focused the row.
        opener.focus(window, cx);
        let root = cx.weak_entity();
        let cancel = cx.focus_handle().tab_stop(true);
        let initial = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial.replace(false) {
                cancel.focus(window, cx);
            }
            if !review.mount.is_current() {
                // A retired utility must not leave an orphan modal, or pop a
                // different dialog that was subsequently pushed above it.
                let focus = cancel.clone();
                window.defer(cx, move |window, cx| {
                    if focus.is_focused(window) && window.has_active_dialog(cx) {
                        window.close_dialog(cx);
                    }
                });
            }
            let dismiss = {
                let review = review.clone();
                let root = root.clone();
                let cancel = cancel.clone();
                move |escape: bool, window: &mut Window, cx: &mut App| {
                    if !cancel.is_focused(window)
                        || !window.has_active_dialog(cx)
                        || window.has_active_prompt()
                        || !window.is_window_active()
                    {
                        return;
                    }
                    let _ = root.update(cx, |root, cx| {
                        root.cancel_data_recovery_review(&review, escape, window, cx);
                    });
                }
            };
            let escape = dismiss.clone();
            let action = dismiss.clone();
            let palette = appearance::current(cx).palette;
            dialog
                .title("Confirm destructive action")
                .centered()
                .width(px(440.))
                .keyboard(false)
                .close_button(false)
                .overlay_closable(false)
                .child(
                    div()
                        .id("data-recovery-review")
                        .flex()
                        .flex_col()
                        .gap_2()
                        .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                            let key = event.keystroke.key.as_str();
                            if key == "tab" || (event.is_held && matches!(key, "enter" | "space")) {
                                window.prevent_default();
                                cx.stop_propagation();
                            } else if key == "escape"
                                && event.keystroke.modifiers == Modifiers::default()
                            {
                                window.prevent_default();
                                cx.stop_propagation();
                                if review_escape(key, event.keystroke.modifiers, event.is_held) {
                                    escape(true, window, cx);
                                }
                            }
                        })
                        .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                            cx.stop_propagation();
                            action(true, window, cx);
                        })
                        .child(
                            Label::new(description.clone())
                                .id("data-recovery-question")
                                .whitespace_normal(),
                        )
                        .child(
                            Label::new(warning.clone())
                                .id("data-recovery-warning")
                                .whitespace_normal()
                                .text_color(appearance::to_hsla(palette.warning)),
                        )
                        .child(
                            Label::new("Review only. Confirmation and staging are unavailable.")
                                .id("data-recovery-unavailable")
                                .whitespace_normal(),
                        )
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("data-recovery-confirm")
                                        .label("Confirm")
                                        .disabled(true)
                                        .tab_stop(false),
                                )
                                .child(
                                    Button::new("data-recovery-cancel")
                                        .label("Cancel")
                                        .track_focus(&cancel)
                                        .on_click(move |_, window, cx| dismiss(false, window, cx)),
                                ),
                        ),
                )
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DataRequestId, Modifiers, MountOwner, PendingRecoveryIntent, PersistentStoreId, Report,
        Review, ReviewState, Section, SnapshotRecord, StoreHealthReport, StoreOwnership,
        review_escape,
    };
    use PersistentStoreId::{Bookmarks, MkMacroAssets, MkMacroDocument};
    use multi_launcher::persistence::{
        BackupPolicy, RecoveryGroupId, RecoveryTarget, SnapshotEntry, SnapshotManifest,
        SnapshotStatus, StoreCriticality, StoreHealth, StoreKind, StorePrivacy,
    };
    use std::rc::Rc;
    fn report(id: PersistentStoreId) -> StoreHealthReport {
        StoreHealthReport {
            id,
            label: "Test store",
            path: format!("profile/{id:?}").into(),
            kind: StoreKind::File,
            parent_exists: true,
            restore_eligible: true,
            reset_eligible: true,
            criticality: StoreCriticality::Critical,
            ownership: StoreOwnership::ApplicationOwned,
            backup_policy: BackupPolicy::Include,
            privacy: StorePrivacy::UserContent,
            externally_configured: false,
            health: StoreHealth::Healthy,
        }
    }

    fn entry(id: PersistentStoreId) -> SnapshotEntry {
        SnapshotEntry {
            store_id: format!("{id:?}"),
            source_path: format!("profile/{id:?}").into(),
            snapshot_path: Some(format!("stores/{id:?}").into()),
            detail: None,
        }
    }

    fn record(ids: &[PersistentStoreId]) -> SnapshotRecord {
        SnapshotRecord {
            path: "backups/one".into(),
            manifest: SnapshotManifest {
                product: "Multi Launcher".into(),
                format_version: 1,
                app_version: "test".into(),
                snapshot_id: "one".into(),
                created_unix_millis: 1,
                source_root: "profile".into(),
                consistency: "per-file".into(),
                status: SnapshotStatus::Complete,
                included: ids.iter().copied().map(entry).collect(),
                missing: vec![],
                skipped: vec![],
                failed: vec![],
                external: vec![],
            },
        }
    }

    fn fixture() -> Report {
        let mut report = Report {
            section: Section::Recovery,
            health_published: Some(DataRequestId(1)),
            rows: vec![
                report(MkMacroDocument),
                report(MkMacroAssets),
                report(Bookmarks),
            ]
            .into(),
            ..Report::default()
        };
        report.snapshots.install(
            DataRequestId(2),
            vec![record(&[MkMacroDocument, MkMacroAssets])],
        );
        report
    }
    fn restore() -> PendingRecoveryIntent {
        PendingRecoveryIntent::Restore {
            target: RecoveryTarget::Group(RecoveryGroupId::MkMacro),
            snapshot_id: "one".into(),
        }
    }

    #[test]
    fn data_health_recovery_review_binds_group_members_selected_snapshot_and_mount() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = fixture();
        let review = Review::issue(&mount, &report, MkMacroDocument, restore()).unwrap();
        assert_eq!(
            review.current_label(&mount, &report),
            Some("MkMacro document + assets")
        );
        let wrong = Review::issue(&mount, &report, Bookmarks, restore()).unwrap();
        assert_eq!(wrong.current_label(&mount, &report), None);
        report.snapshots.selected = Some("other".into());
        assert_eq!(review.current_label(&mount, &report), None);
        report.snapshots.selected = Some("one".into());
        report.health_published = Some(DataRequestId(3));
        assert_eq!(review.current_label(&mount, &report), None);
        report.health_published = Some(DataRequestId(1));
        report.section = Section::Backups;
        assert_eq!(review.current_label(&mount, &report), None);
        report.section = Section::Recovery;
        report
            .snapshots
            .install(DataRequestId(2), vec![record(&[MkMacroDocument])]);
        assert!(review.current_label(&mount, &report).is_none());
        let missing = Review::issue(&mount, &report, MkMacroDocument, restore()).unwrap();
        assert!(missing.current_label(&mount, &report).is_none());
        let reset = Review::issue(
            &mount,
            &report,
            Bookmarks,
            PendingRecoveryIntent::Reset {
                store_id: Bookmarks,
            },
        )
        .unwrap();
        assert_eq!(reset.current_label(&mount, &report), Some("Test store"));
        owner.retire();
        assert!(reset.current_label(&owner.attach(), &report).is_none());
    }

    #[test]
    fn data_health_recovery_cancel_only_consumes_the_current_review_and_submits_nothing() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = fixture();
        let review = Rc::new(Review::issue(&mount, &report, MkMacroDocument, restore()).unwrap());
        assert!(review_escape("escape", Modifiers::default(), false));
        assert!(!review_escape("escape", Modifiers::default(), true));
        assert!(!review_escape(
            "escape",
            Modifiers {
                shift: true,
                ..Default::default()
            },
            false
        ));
        assert!(!review_escape("enter", Modifiers::default(), false));
        let mut state = ReviewState::default();
        state.pending = Some(review.clone());
        assert!(!state.cancel(&Rc::new((*review).clone())));
        assert!(state.cancel(&review));
        assert!(!state.cancel(&review));
        assert!(state.pending.is_none());
        assert_eq!(report.section, Section::Recovery);
        assert_eq!(report.snapshots.selected.as_deref(), Some("one"));
        report.submit_next(|_| panic!("Cancel must not submit a request"));
    }
}
