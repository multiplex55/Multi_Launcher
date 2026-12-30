//! A review authorizes one canonical staging request. Only the current utility
//! may authorize publication. Hold its restart permit until the worker settles.
use super::*;
use multi_launcher::persistence::{
    PendingRecoveryDescriptor, PendingRecoveryIntent, PersistentStoreId, PreparedRecovery,
    RecoveryReviewSource, StagedRecoveryAction, StoreOwnership,
};
use std::cell::Cell;

#[derive(Default)]
pub(super) struct ReviewState {
    // Button focus must survive the re-render caused by the dialog itself.
    controls: RefCell<HashMap<PersistentStoreId, [FocusHandle; 2]>>,
    pending: Option<Rc<Review>>,
    pub(super) stage: Option<Stage>,
    notice: Option<Notice>,
}

pub(super) struct Stage {
    review: Rc<Review>,
    pub(super) id: DataRequestId,
    action: StagedRecoveryAction,
    authorized: Option<PendingRecoveryDescriptor>,
    native: Option<NativeWindow>,
    revision: u64,
    _permit: EffectPermit,
}

impl Stage {
    pub(super) fn owner_current(&self, root: &RootWindow, view: &PanelView) -> bool {
        self.native == root.native_window
            && root
                .root_window
                .is_some_and(|host| host.window_id() == view.host)
            && view
                .mount()
                .is_some_and(|mount| root.floating_workspace.is_mounted(KEY, mount))
            && json_utility::native_host_current(
                &root.root_visibility,
                self.revision,
                self.native,
                false,
            )
            && self
                .review
                .current_label(&view.mount, &view.report)
                .is_some()
    }

    fn authorize(
        &mut self,
        mount: &MountReceipt,
        report: &Report,
        prepared: PreparedRecovery,
        acknowledge: impl FnOnce(&PreparedRecovery) -> bool,
    ) -> bool {
        if self.authorized.is_some()
            || self.review.current_label(mount, report).is_none()
            || prepared.request_id != self.id
            || prepared.descriptor.action != self.action
            || prepared.descriptor.candidate_fingerprint.is_empty()
            || !acknowledge(&prepared)
        {
            return false;
        }
        self.authorized = Some(prepared.descriptor);
        true
    }

    fn outcome(
        &self,
        mount: &MountReceipt,
        report: &Report,
        completion: DataServiceCompletion,
    ) -> Result<Notice, &'static str> {
        let label = self
            .review
            .current_label(mount, report)
            .ok_or("Recovery selection changed before staging completed.")?;
        if completion.request_id != self.id
            || !matches!(completion.request, DataServiceRequest::StageRecovery(ref request) if request == &self.action)
        {
            return Err("Recovery response did not match this request.");
        }
        match completion.result {
            Ok(DataServiceResult::RecoveryStaged(descriptor))
                if self.authorized.as_ref() == Some(&descriptor) => {}
            Err(DataServiceFailure::Operation(_)) => {
                return Ok(Notice::Failed(
                    "Recovery could not be staged. Any earlier pending action still applies. Check the store and backup, then try again.",
                ));
            }
            Err(DataServiceFailure::Panicked) if self.authorized.is_some() => {
                return Err("Recovery publication could not be verified.");
            }
            Err(DataServiceFailure::Panicked) => {
                return Ok(Notice::Failed(
                    "The recovery worker stopped before staging was confirmed.",
                ));
            }
            _ => return Err("Recovery returned an unexpected descriptor."),
        }
        let summary = match &self.action {
            StagedRecoveryAction::Restore { snapshot_id, .. } => {
                format!("Restore {label} from backup {snapshot_id}")
            }
            StagedRecoveryAction::Reset { .. } => format!("Reset {label}"),
        };
        Ok(Notice::Staged(format!(
            "{summary} is staged. Restart Multi Launcher to apply it. Current data will be preserved first."
        )))
    }
}

enum Notice {
    Staged(String),
    Failed(&'static str),
}

impl ReviewState {
    pub(super) fn diagnostic_status(&self) -> Option<&'static str> {
        match self.notice.as_ref()? {
            Notice::Staged(_) => Some("Recovery staged for the next launch."),
            Notice::Failed(_) => Some("Recovery staging failed."),
        }
    }

    // Only a checked Confirm callback can consume an interactive review. The
    // same receipt can never be submitted twice, even after submission fails.
    fn confirm(
        &mut self,
        review: &Rc<Review>,
        mount: &MountReceipt,
        report: &Report,
        native: Option<NativeWindow>,
        revision: u64,
        permit: EffectPermit,
        submit: impl FnOnce(DataServiceRequest) -> Result<DataRequestId, &'static str>,
    ) -> bool {
        if self.stage.is_some()
            || review.current_label(mount, report).is_none()
            || !self.consume(review)
        {
            return false;
        }
        let action = match &review.intent {
            PendingRecoveryIntent::Restore {
                target,
                snapshot_id,
            } => StagedRecoveryAction::Restore {
                target: *target,
                snapshot_id: snapshot_id.clone(),
            },
            PendingRecoveryIntent::Reset { store_id } => StagedRecoveryAction::Reset {
                store_id: *store_id,
            },
        };
        self.notice = None;
        match submit(DataServiceRequest::StageRecovery(action.clone())) {
            Ok(id) => {
                self.stage = Some(Stage {
                    review: review.clone(),
                    id,
                    action,
                    authorized: None,
                    native,
                    revision,
                    _permit: permit,
                })
            }
            Err(message) => self.notice = Some(Notice::Failed(message)),
        }
        true
    }

    pub(super) fn revoke(&mut self, cancel: impl FnOnce(DataRequestId)) -> Option<Stage> {
        let stage = self.stage.take()?;
        if stage.authorized.is_none() {
            cancel(stage.id);
        }
        Some(stage)
    }

    pub(super) fn authorize(
        &mut self,
        mount: &MountReceipt,
        report: &Report,
        prepared: PreparedRecovery,
        acknowledge: impl FnOnce(&PreparedRecovery) -> bool,
    ) -> bool {
        let accepted = self
            .stage
            .as_mut()
            .is_some_and(|stage| stage.authorize(mount, report, prepared, acknowledge));
        self.notice = (!accepted).then_some(Notice::Failed(
            "Recovery authorization expired. Refresh and try again.",
        ));
        accepted
    }

    pub(super) fn settle(
        &mut self,
        mount: &MountReceipt,
        report: &Report,
        completion: DataServiceCompletion,
    ) -> bool {
        let Some(stage) = self.stage.as_ref() else {
            return false;
        };
        match stage.outcome(mount, report, completion) {
            Ok(notice) => {
                self.notice = Some(notice);
                self.stage = None;
                true
            }
            Err(message) => {
                self.notice = Some(Notice::Failed(message));
                false
            }
        }
    }
}

#[derive(Clone, Copy)]
enum ReviewDecision {
    Cancel,
    Escape,
    Confirm,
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
    fn consume(&mut self, current: &Rc<Review>) -> bool {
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

pub(super) fn render(
    view: &PanelView,
    jump: &jump::Paint,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let report = &view.report;
    let palette = appearance::current(cx).palette;
    let mut panel = div().id("data-recovery-body").size_full().min_h_0().min_w_0().flex().flex_col().gap_2().p_2()
        .child(Label::new("Next launch").id("data-recovery-heading").font_weight(FontWeight::SEMIBOLD))
        .child(Label::new("Restore or reset is validated now, staged without changing live data, and applied on the next launch. Multi Launcher preserves current data before replacement.")
            .id("data-recovery-description").whitespace_normal());
    if let Some(notice) = &view.recovery.notice {
        let (message, color) = match notice {
            Notice::Staged(text) => (text.as_str(), palette.warning),
            Notice::Failed(text) => (*text, palette.error),
        };
        panel = panel.child(
            Label::new(message.to_owned())
                .id("data-recovery-outcome")
                .whitespace_normal()
                .text_color(appearance::to_hsla(color)),
        );
    }
    if report.busy() || view.recovery.stage.is_some() {
        let status = if view
            .recovery
            .stage
            .as_ref()
            .is_some_and(|stage| stage.authorized.is_some())
        {
            "Staging recovery for the next launch…"
        } else {
            "Recovery validation is active…"
        };
        panel = panel.child(Label::new(status).id("data-recovery-busy"));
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
        .overflow_y_scroll()
        .track_scroll(&jump.scroll);
    for (index, row) in report.source().rows().enumerate() {
        let store = row.store.id;
        let controls = view
            .recovery
            .controls
            .borrow_mut()
            .entry(store)
            .or_insert_with(|| std::array::from_fn(|_| cx.focus_handle().tab_stop(true)))
            .clone();
        let path = row.store.path.display().to_string();
        let mut line = div()
            .id(("data-recovery-row", store as usize))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .py_1()
            .child(
                div()
                    .id(("data-recovery-path", store as usize))
                    .tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(path.clone()))
                            .into()
                    })
                    .child(Label::new(row.label).id(("data-recovery-name", store as usize))),
            );
        for (control_index, (focus, (id, label, intent, accessible))) in controls
            .into_iter()
            .zip([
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
            ])
            .enumerate()
        {
            let issued = intent
                .filter(|_| view.recovery.stage.is_none())
                .and_then(|intent| Review::issue(&view.mount, report, store, intent));
            let mut button = Button::new((id, store as usize))
                .small()
                .compact()
                .label(label)
                .accessibility_label(accessible.clone())
                .track_focus(&focus)
                .disabled(issued.is_none());
            let enabled = issued.is_some();
            let jump_focus = focus.clone();
            if let Some(review) = issued {
                button = button.on_click(cx.listener(move |root, _, window, cx| {
                    root.open_data_recovery_review(review.clone(), &focus, window, cx);
                }));
            }
            let control = if control_index == 0 {
                jump::Control::Restore(store)
            } else {
                jump::Control::Reset(store)
            };
            line = line.child(jump.button_with_focus(
                button,
                control,
                &accessible,
                4 + index as u64 * 2 + control_index as u64,
                enabled,
                Some(jump_focus),
                cx,
            ));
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
    fn finish_data_recovery_review(
        &mut self,
        review: &Rc<Review>,
        decision: ReviewDecision,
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
        {
            return;
        }
        let accepted = match decision {
            ReviewDecision::Confirm => {
                if !self.restart_admission.is_ready() {
                    return;
                }
                let Some(permit) = self.restart_admission.admit() else {
                    return;
                };
                let slot = self.data_health.service.borrow();
                view.recovery.confirm(
                    review,
                    &view.mount,
                    &view.report,
                    self.native_window,
                    self.root_visibility
                        .request_revision
                        .load(Ordering::Acquire),
                    permit,
                    |request| {
                        let service = slot.as_ref().ok_or(
                            "Recovery service is unavailable. Close and reopen Data & Recovery.",
                        )?;
                        self.restart_admission
                            .claim_if_unfenced(|| service.submit(request))
                            .ok_or("Recovery was canceled because Multi Launcher is closing.")?
                            .map(|submission| submission.request_id)
                            .map_err(|_| "Recovery could not start. Refresh and try again.")
                    },
                )
            }
            ReviewDecision::Cancel | ReviewDecision::Escape => view.recovery.consume(review),
        };
        if !accepted {
            return;
        }
        if matches!(decision, ReviewDecision::Escape) {
            self.pane_escape_latched = true;
        }
        window.close_dialog(cx);
        if view.recovery.stage.is_some() {
            // The issuing action is now disabled. Anchor Escape to the panel.
            view.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn open_data_recovery_review(
        &mut self,
        review: Review,
        opener: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.data_health.staging()
            || !self.data_health_allowed()
            || !self.data_health_host_current(window, cx)
            || self.floating_workspace.focused_window() != Some(KEY)
        {
            return;
        }
        let Some(view) = self.data_health.view.as_mut() else {
            return;
        };
        if view.recovery.pending.is_some()
            || view.recovery.stage.is_some()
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
        let confirm = cx.focus_handle().tab_stop(true);
        let initial = Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if initial.replace(false) {
                cancel.focus(window, cx);
            }
            if !review.mount.is_current() {
                // A retired utility must not leave an orphan modal, or pop a
                // different dialog that was subsequently pushed above it.
                let focus = cancel.clone();
                let other = confirm.clone();
                window.defer(cx, move |window, cx| {
                    if (focus.is_focused(window) || other.is_focused(window))
                        && window.has_active_dialog(cx)
                    {
                        window.close_dialog(cx);
                    }
                });
            }
            let dismiss = {
                let review = review.clone();
                let root = root.clone();
                let cancel = cancel.clone();
                let confirm = confirm.clone();
                move |decision: ReviewDecision, window: &mut Window, cx: &mut App| {
                    if !(cancel.is_focused(window) || confirm.is_focused(window))
                        || !window.has_active_dialog(cx)
                        || window.has_active_prompt()
                        || !window.is_window_active()
                    {
                        return;
                    }
                    let _ = root.update(cx, |root, cx| {
                        root.finish_data_recovery_review(&review, decision, window, cx);
                    });
                }
            };
            let accept = dismiss.clone();
            let next = confirm.clone();
            let previous = cancel.clone();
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
                            if key == "tab" {
                                window.prevent_default();
                                cx.stop_propagation();
                                if next.is_focused(window) {
                                    previous.focus(window, cx);
                                } else {
                                    next.focus(window, cx);
                                }
                            } else if event.is_held && matches!(key, "enter" | "space") {
                                window.prevent_default();
                                cx.stop_propagation();
                            } else if key == "escape"
                                && event.keystroke.modifiers == Modifiers::default()
                            {
                                window.prevent_default();
                                cx.stop_propagation();
                                if review_escape(key, event.keystroke.modifiers, event.is_held) {
                                    escape(ReviewDecision::Escape, window, cx);
                                }
                            }
                        })
                        .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                            cx.stop_propagation();
                            action(ReviewDecision::Escape, window, cx);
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
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new("data-recovery-confirm")
                                        .label("Confirm")
                                        .track_focus(&confirm)
                                        .on_click(move |_, window, cx| {
                                            accept(ReviewDecision::Confirm, window, cx)
                                        }),
                                )
                                .child(
                                    Button::new("data-recovery-cancel")
                                        .label("Cancel")
                                        .track_focus(&cancel)
                                        .on_click(move |_, window, cx| {
                                            dismiss(ReviewDecision::Cancel, window, cx)
                                        }),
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
        DataRequestId, DataServiceCompletion, DataServiceRequest, DataServiceResult, Modifiers,
        MountOwner, Notice, PendingRecoveryDescriptor, PendingRecoveryIntent, PersistentStoreId,
        PreparedRecovery, Report, RestartAdmission, Review, ReviewState, Section, SnapshotRecord,
        StagedRecoveryAction, StoreHealthReport, StoreOwnership, review_escape,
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
        assert!(!state.consume(&Rc::new((*review).clone())));
        assert!(state.consume(&review));
        assert!(!state.consume(&review));
        assert!(state.pending.is_none());
        assert_eq!(report.section, Section::Recovery);
        assert_eq!(report.snapshots.selected.as_deref(), Some("one"));
        report.submit_next(|_| panic!("Cancel must not submit a request"));
    }

    fn prepared(id: u64, action: StagedRecoveryAction) -> PreparedRecovery {
        PreparedRecovery {
            request_id: DataRequestId(id),
            descriptor: PendingRecoveryDescriptor {
                action,
                format_version: 3,
                candidate_fingerprint: "fixture fingerprint".into(),
            },
        }
    }

    fn staged(
        id: u64,
        request: StagedRecoveryAction,
        descriptor: StagedRecoveryAction,
    ) -> DataServiceCompletion {
        DataServiceCompletion {
            request_id: DataRequestId(id),
            request: DataServiceRequest::StageRecovery(request),
            result: Ok(DataServiceResult::RecoveryStaged(
                prepared(id, descriptor).descriptor,
            )),
        }
    }

    #[test]
    fn data_health_recovery_confirm_is_one_shot_and_acknowledges_only_the_exact_group() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let mut report = fixture();
        let review = Rc::new(Review::issue(&mount, &report, MkMacroDocument, restore()).unwrap());
        let mut state = ReviewState::default();
        state.pending = Some(review.clone());
        let admission = std::sync::Arc::new(RestartAdmission::default());
        let action = StagedRecoveryAction::Restore {
            target: RecoveryTarget::Group(RecoveryGroupId::MkMacro),
            snapshot_id: "one".into(),
        };
        report.snapshots.selected = None;
        assert!(!state.confirm(
            &review,
            &mount,
            &report,
            None,
            4,
            admission.admit().unwrap(),
            |_| panic!("stale review")
        ));
        report.snapshots.selected = Some("one".into());
        assert!(state.confirm(
            &review,
            &mount,
            &report,
            None,
            4,
            admission.admit().unwrap(),
            |request| {
                assert_eq!(request, DataServiceRequest::StageRecovery(action.clone()));
                Ok(DataRequestId(3))
            }
        ));
        assert!(!state.confirm(
            &review,
            &mount,
            &report,
            None,
            4,
            admission.admit().unwrap(),
            |_| panic!("duplicate confirm")
        ));
        assert_eq!(admission.pending_effects(), 1);
        let other = StagedRecoveryAction::Reset {
            store_id: Bookmarks,
        };
        for rejected in [prepared(4, action.clone()), prepared(3, other.clone())] {
            assert!(!state.authorize(&mount, &report, rejected, |_| panic!("wrong receipt")));
        }
        let completion = staged(3, action.clone(), action.clone());
        assert!(!state.settle(&mount, &report, completion.clone()));
        assert!(
            state.authorize(&mount, &report, prepared(3, action.clone()), |receipt| {
                assert_eq!(receipt.request_id, DataRequestId(3));
                assert_eq!(receipt.descriptor.action, action);
                true
            })
        );
        assert!(state.notice.is_none());
        assert_eq!(admission.pending_effects(), 1);
        assert!(
            !state.authorize(&mount, &report, prepared(3, action.clone()), |_| panic!(
                "duplicate acknowledgment"
            ))
        );
        let mut wrong_fingerprint = completion.clone();
        if let Ok(DataServiceResult::RecoveryStaged(descriptor)) = &mut wrong_fingerprint.result {
            descriptor.candidate_fingerprint.push('x');
        }
        let mut panicked = completion.clone();
        panicked.result = Err(super::DataServiceFailure::Panicked);
        for rejected in [
            staged(4, action.clone(), action.clone()),
            staged(3, other.clone(), action.clone()),
            staged(3, action.clone(), other),
            wrong_fingerprint,
            panicked,
        ] {
            assert!(!state.settle(&mount, &report, rejected));
        }
        assert_eq!(admission.pending_effects(), 1);
        assert!(state.settle(&mount, &report, completion.clone()));
        assert!(!state.settle(&mount, &report, completion));
        assert!(matches!(state.notice, Some(Notice::Staged(_))));
        assert_eq!(admission.pending_effects(), 0);
        assert!(
            state
                .revoke(|_| panic!("cannot cancel accepted recovery"))
                .is_none()
        );
    }

    fn retire_reset(authorized: bool) -> (super::Stage, std::sync::Arc<RestartAdmission>) {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let report = fixture();
        let review = Rc::new(
            Review::issue(
                &mount,
                &report,
                Bookmarks,
                PendingRecoveryIntent::Reset {
                    store_id: Bookmarks,
                },
            )
            .unwrap(),
        );
        let mut state = ReviewState::default();
        state.pending = Some(review.clone());
        let admission = std::sync::Arc::new(RestartAdmission::default());
        let action = StagedRecoveryAction::Reset {
            store_id: Bookmarks,
        };
        assert!(state.confirm(
            &review,
            &mount,
            &report,
            None,
            5,
            admission.admit().unwrap(),
            |request| {
                assert_eq!(request, DataServiceRequest::StageRecovery(action.clone()));
                Ok(DataRequestId(7))
            }
        ));
        if authorized {
            assert!(state.authorize(&mount, &report, prepared(7, action.clone()), |_| true));
        }
        owner.retire();
        assert!(
            !state.authorize(&mount, &report, prepared(7, action), |_| panic!(
                "retired owner"
            ))
        );
        let pending = state
            .revoke(|id| {
                assert!(!authorized, "an authorized publication must finish");
                assert_eq!(id, DataRequestId(7));
            })
            .unwrap();
        assert!(!state.consume(&review));
        assert!(state.stage.is_none());
        assert_eq!(admission.pending_effects(), 1);
        (pending, admission)
    }

    #[test]
    fn data_health_recovery_close_revokes_exact_reset_and_holds_restart_until_drain() {
        let (pending, admission) = retire_reset(false);
        let mut retirement = super::StageRetirement {
            stage: Some(pending),
            ..Default::default()
        };
        retirement.finish(Ok(())).unwrap();
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn data_health_recovery_failed_cleanup_refuses_second_quit_and_restart() {
        let (pending, admission) = retire_reset(false);
        let mut host = super::Host::new(Default::default(), Box::default(), vec![]);
        host.retiring_stage.borrow_mut().stage = Some(pending);
        assert_eq!(host.defer_quit(), Ok(true));
        let error = host
            .retiring_stage
            .borrow_mut()
            .finish(Err(super::RecoveryCleanupError::WorkerStopped))
            .unwrap_err();
        host.exit_requested = false;
        assert!(error.contains("Recovery completion could not be verified"));
        assert_eq!(host.defer_quit(), Err(error.clone()));
        assert!(!host.exit_requested);
        assert_eq!(
            host.retiring_stage.borrow_mut().finish(Ok(())),
            Err(error.clone())
        );
        assert_eq!(host.cleanup_failure(), Some(error));
        assert!(host.staging());
        assert_eq!(admission.pending_effects(), 1);
    }

    #[test]
    fn data_health_recovery_authorized_quit_waits_and_surfaces_failed_publication() {
        let (pending, admission) = retire_reset(true);
        let mut host = super::Host::new(Default::default(), Box::default(), vec![]);
        host.retiring_stage.borrow_mut().stage = Some(pending);
        assert_eq!(host.defer_quit(), Ok(true));
        assert!(host.exit_requested);
        assert_eq!(admission.pending_effects(), 1);
        let message = host
            .retiring_stage
            .borrow_mut()
            .finish(Err(super::RecoveryCleanupError::PublicationFailed))
            .unwrap_err();
        assert!(message.contains("earlier pending action"));
        assert!(host.cleanup_failure().is_none());
        assert!(!host.staging());
        assert_eq!(admission.pending_effects(), 0);
    }
}
