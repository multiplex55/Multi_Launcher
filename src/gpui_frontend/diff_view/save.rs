//! Saving is bound to the retained document, independently of path and text drafts.
use super::text_watch::TextWatch;
use super::*;
use multi_launcher::diff::text_file::{SaveIdentity, TextSourceRevision};
use std::path::PathBuf;

struct Destination {
    path: PathBuf,
    expected: Option<SaveIdentity>,
}

impl Destination {
    fn inspect(path: PathBuf) -> Result<Self, String> {
        let expected = SaveIdentity::destination(&path)
            .map_err(|error| format!("Could not verify {}: {error}", path.display()))?;
        Ok(Self { path, expected })
    }
}

#[derive(Default)]
pub(super) struct State {
    active: Option<Arc<AtomicBool>>,
}

impl State {
    pub(super) fn pending(&self) -> bool {
        self.active.is_some()
    }

    fn owns(&self, token: &Arc<AtomicBool>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, token))
    }

    pub(super) fn retire(&mut self) {
        if let Some(active) = self.active.take() {
            active.store(false, Ordering::Release);
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.retire();
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Request {
    side: DiffSide,
    origin: TextCompareOrigin,
    source: TextSourceRevision,
    path: Option<PathBuf>,
}

impl Request {
    fn capture(model: &TextViewModel, side: DiffSide) -> Option<Self> {
        let (document, path) = match side {
            DiffSide::Left => (&model.left, &model.left_path),
            DiffSide::Right => (&model.right, &model.right_path),
        };
        if document.read_only
            || model.external_conflict[diff_side_index(side)]
            || (model.origin == TextCompareOrigin::FileBacked && path.is_none())
        {
            return None;
        }
        Some(Self {
            side,
            origin: model.origin,
            source: TextSourceRevision::capture(document),
            path: path.clone(),
        })
    }

    fn matches(&self, model: &TextViewModel) -> bool {
        Self::capture(model, self.side).as_ref() == Some(self)
    }

    fn save(
        &self,
        model: &mut TextViewModel,
        watch: Option<&mut TextWatch>,
        destination: Option<&Destination>,
        current: impl Fn() -> bool,
    ) -> Result<(), String> {
        if !self.matches(model) {
            return Err("The comparison changed before saving.".into());
        }
        match (self.origin, destination) {
            (TextCompareOrigin::Memory, Some(destination)) => {
                model.save_checked(
                    self.side,
                    Some(&destination.path),
                    destination.expected.as_ref(),
                    current,
                )?;
            }
            (TextCompareOrigin::FileBacked, None) => {
                let watch =
                    watch.ok_or("Compare the files again to verify the save destination.")?;
                let expected = watch.preflight(model, self.side)?;
                let produced = model.save_checked(self.side, None, Some(&expected), current)?;
                watch.record_save(self.side, produced)?;
            }
            _ => return Err("The save destination does not match this document.".into()),
        }
        Ok(())
    }
}

fn requests(model: &TextViewModel, side: Option<DiffSide>) -> Option<Vec<Request>> {
    [DiffSide::Left, DiffSide::Right]
        .into_iter()
        .filter(|&candidate| match side {
            Some(side) => side == candidate,
            None => match candidate {
                DiffSide::Left => model.left.is_dirty(),
                DiffSide::Right => model.right.is_dirty(),
            },
        })
        .map(|side| Request::capture(model, side))
        .collect::<Option<Vec<_>>>()
        .filter(|requests| !requests.is_empty())
}

#[derive(Clone)]
struct Authority {
    mount: MountIdentity,
    receipt: MountReceipt,
    token: Arc<AtomicBool>,
    admission: Arc<RestartAdmission>,
    host: WindowId,
    native: NativeWindow,
    popout: bool,
    visibility: RootVisibility,
    revision: u64,
    id: u64,
}

impl Authority {
    fn current(&self) -> bool {
        self.token.load(Ordering::Acquire)
            && self.receipt.is_current()
            && !self.admission.is_fenced()
            && json_utility::native_host_current(
                &self.visibility,
                self.revision,
                Some(self.native),
                self.popout,
            )
            && current_foreground_identity() == Some(self.native.identity)
    }

    fn accepts(
        &self,
        view: &DiffView,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<DiffView>,
    ) -> bool {
        if !self.current()
            || !view.save.owns(&self.token)
            || view.mount != self.mount
            || !view.receipt.matches(&self.receipt)
            || view.current_view_id() != self.id
            || view.rehosting
            || view.running.get()
            || view.pending.is_some()
            || view.path_request.is_some()
            || view.folder_rules.is_some()
            || !view.is_mounted_in(self.host, self.popout)
            || window.window_handle().window_id() != self.host
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || checked_active_dialog_owner(window).ok().flatten() != Some(self.native)
            || view.native != Some(self.native)
            || !matches!(view.workspace.current_view.view, DomainView::TextCompare(_))
            || !view
                .comparisons
                .get(&self.id)
                .is_some_and(|c| request.matches(&c.model))
        {
            return false;
        }
        view.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            Arc::ptr_eq(&self.admission, &root.restart_admission)
                && root
                    .diff_view
                    .as_ref()
                    .is_some_and(|v| v.entity_id() == cx.entity_id())
                && if self.popout {
                    root.diff_host.popup.as_ref().is_some_and(|p| {
                        p.window.window_id() == self.host && p.native == Some(self.native)
                    })
                } else {
                    root.floating_workspace.is_mounted(KEY, self.mount)
                        && root.floating_workspace_host_is_current()
                        && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                }
        })
    }
}

impl DiffView {
    pub(super) fn render_save(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.save.pending() {
            return Some(Label::new("Saving comparison…").into_any_element());
        }
        if !matches!(self.workspace.current_view.view, DomainView::TextCompare(_)) {
            return None;
        }
        let id = self.current_view_id();
        let mount = self.mount;
        let model = &self.comparisons.get(&id)?.model;
        let memory = model.origin == TextCompareOrigin::Memory;
        let blocked = self.action_blocked(cx)
            || self.pending.is_some()
            || self.folder_rules.is_some()
            || self.path_request.is_some();
        let buttons = [
            (
                if memory {
                    "Save Left As…"
                } else {
                    "Save Left"
                },
                Some(DiffSide::Left),
            ),
            (
                if memory {
                    "Save Right As…"
                } else {
                    "Save Right"
                },
                Some(DiffSide::Right),
            ),
            ("Save All Modified", None),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (label, side))| {
            let plan = requests(model, side);
            Button::new(("diff-save", index))
                .label(label)
                .small()
                .tab_stop(true)
                .disabled(blocked || plan.is_none())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if let Some(plan) = &plan
                        && view.callback_current(mount, window, cx)
                        && view.current_view_id() == id
                        && view
                            .comparisons
                            .get(&id)
                            .is_some_and(|c| requests(&c.model, side).as_ref() == Some(plan))
                    {
                        view.save_text(plan.clone(), window, cx);
                    }
                }))
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .children(buttons)
                .into_any_element(),
        )
    }

    pub(super) fn save_active_text(
        &mut self,
        side: Option<DiffSide>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.save.pending()
            || !matches!(self.workspace.current_view.view, DomainView::TextCompare(_))
            || !self.callback_current(self.mount, window, cx)
        {
            return;
        }
        if let Some(comparison) = self.comparisons.get(&self.current_view_id())
            && let Some(plan) = requests(&comparison.model, side)
        {
            self.save_text(plan, window, cx);
        }
    }

    fn save_text(&mut self, plan: Vec<Request>, window: &mut Window, cx: &mut Context<Self>) {
        if self.action_blocked(cx)
            || self.pending.is_some()
            || self.folder_rules.is_some()
            || self.path_request.is_some()
            || !self.current(window, cx)
        {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten() else {
            self.error = Some("Activate Diff before saving.".into());
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let host = window.window_handle();
        let authority = Authority {
            mount: self.mount,
            receipt: self.receipt.clone(),
            token: Arc::new(AtomicBool::new(true)),
            admission: root.restart_admission.clone(),
            host: self.host,
            native,
            popout: self.popout,
            visibility: root.root_visibility.clone(),
            revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            id: self.current_view_id(),
        };
        self.save.active = Some(authority.token.clone());
        self.discard = None;
        self.error = None;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let mut errors = Vec::new();
            for request in plan {
                let Some(view) = weak.upgrade() else { return };
                let destination = if request.origin == TextCompareOrigin::Memory {
                    let picker = update_kit_window_content(host, &view, cx, |view, window, cx| {
                        authority.accepts(view, &request, window, cx).then(|| {
                            let name = match request.side {
                                DiffSide::Left => "left.txt",
                                DiffSide::Right => "right.txt",
                            };
                            let picker = rfd::FileDialog::new()
                                .set_parent(&*window)
                                .add_filter("Text files", &["txt"])
                                .set_file_name(name);
                            let review = rfd::MessageDialog::new()
                                .set_parent(&*window)
                                .set_title("Replace file?")
                                .set_buttons(rfd::MessageButtons::YesNo);
                            (picker, review)
                        })
                    })
                    .ok()
                    .flatten();
                    let Some((picker, review)) = picker else {
                        break;
                    };
                    let worker = authority.clone();
                    let path = cx
                        .background_executor()
                        .spawn(async move {
                            if !worker.current() {
                                return Ok::<_, String>(None);
                            }
                            let Some(path) = picker.save_file() else {
                                return Ok(None);
                            };
                            let destination = Destination::inspect(path)?;
                            // The system dialog returns a name, not the identity the
                            // user saw. Confirm an existing file against our snapshot.
                            if let Some(expected) = &destination.expected {
                                if !worker.current()
                                    || review
                                        .set_description(format!(
                                            "Replace {} ({} bytes) with this text?",
                                            destination.path.display(),
                                            expected.file.size,
                                        ))
                                        .show()
                                        != rfd::MessageDialogResult::Yes
                                {
                                    return Ok(None);
                                }
                            }
                            Ok(Some(destination))
                        })
                        .await;
                    match path {
                        Ok(Some(destination)) => Some(destination),
                        Ok(None) => continue,
                        Err(error) => {
                            errors.push(error);
                            continue;
                        }
                    }
                } else {
                    None
                };
                // The model owns encoding, undo history and saved-revision accounting.
                // Lend it to the writer only after the picker has returned to this host.
                let comparison = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !authority.accepts(view, &request, window, cx) {
                        return None;
                    }
                    view.comparisons.remove(&authority.id).map(Box::new)
                })
                .ok()
                .flatten();
                let Some(mut comparison) = comparison else {
                    errors
                        .push("The active comparison or window changed before saving.".to_owned());
                    break;
                };
                let mut watch = comparison.watch.take();
                let mut model = comparison.model;
                let worker = authority.clone();
                let (model, watch, result) = cx
                    .background_executor()
                    .spawn(async move {
                        let result =
                            request.save(&mut model, watch.as_mut(), destination.as_ref(), || {
                                worker.current()
                            });
                        (model, watch, result)
                    })
                    .await;
                comparison.model = model;
                comparison.watch = watch;
                if let Err(error) = result {
                    errors.push(error);
                }
                let restored = weak.update(cx, |view, cx| {
                    if !view.save.owns(&authority.token)
                        || view.mount != authority.mount
                        || view.current_view_id() != authority.id
                        || view.comparisons.contains_key(&authority.id)
                    {
                        return false;
                    }
                    view.comparisons.insert(authority.id, *comparison);
                    cx.notify();
                    true
                });
                if !matches!(restored, Ok(true)) {
                    break;
                }
            }
            let _ = weak.update(cx, |view, cx| {
                if view.save.owns(&authority.token) {
                    view.save.retire();
                    if !errors.is_empty()
                        && view.mount == authority.mount
                        && view.receipt.is_current()
                        && view.current_view_id() == authority.id
                    {
                        view.error = Some(errors.join("\n"));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diff::{model::TextCompareState, watch::WatchTag};
    use std::fs;

    fn memory() -> TextViewModel {
        TextViewModel::new_memory("left".into(), "right".into(), &DiffConfigV1::default()).unwrap()
    }

    #[::core::prelude::v1::test]
    fn memory_save_all_targets_modified_sides_and_keeps_explicit_destinations_pathless() {
        let dir = tempfile::tempdir().unwrap();
        let mut model = memory();
        assert!(requests(&model, None).is_none());
        let contents = "edited\r\nα\nend";
        model.right.replace_source(contents.into()).unwrap();
        let plan = requests(&model, None).unwrap();
        assert_eq!(plan.len(), 1);
        assert_eq!(plan[0].side, DiffSide::Right);
        model.left.replace_source("new left".into()).unwrap();
        let both = requests(&model, None).unwrap();
        assert_eq!(
            both.iter().map(|item| item.side).collect::<Vec<_>>(),
            [DiffSide::Left, DiffSide::Right]
        );
        let path = dir.path().join("chosen.txt");
        plan[0]
            .save(
                &mut model,
                None,
                Some(&Destination::inspect(path.clone()).unwrap()),
                || true,
            )
            .unwrap();
        assert_eq!(fs::read(path).unwrap(), contents.as_bytes());
        assert!(model.left.is_dirty() && !model.right.is_dirty());
        assert_eq!(model.origin, TextCompareOrigin::Memory);
        assert!(model.right_path.is_none() && !model.saved_filesystem_mutation);
    }

    #[::core::prelude::v1::test]
    fn cancelled_or_stale_memory_request_preserves_both_disk_and_dirty_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("original.txt");
        fs::write(&path, "original").unwrap();
        let mut model = memory();
        model.left.replace_source("version 1".into()).unwrap();
        let request = Request::capture(&model, DiffSide::Left).unwrap();
        let chosen = Destination::inspect(path.clone()).unwrap();
        assert!(request.save(&mut model, None, None, || true).is_err());
        assert!(
            request
                .save(&mut model, None, Some(&chosen), || false)
                .is_err()
        );
        model.left.replace_source("version 2".into()).unwrap();
        assert!(
            request
                .save(&mut model, None, Some(&chosen), || true)
                .is_err()
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "original");
        assert!(model.left.is_dirty());
        model.left.read_only = true;
        assert!(Request::capture(&model, DiffSide::Left).is_none());
    }

    #[::core::prelude::v1::test]
    fn memory_save_never_replaces_a_destination_that_was_not_reviewed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("target.txt");
        let mut model = memory();
        model.left.replace_source("mine".into()).unwrap();
        let request = Request::capture(&model, DiffSide::Left).unwrap();
        let absent = Destination::inspect(path.clone()).unwrap();
        fs::write(&path, "appeared").unwrap();
        assert!(
            request
                .save(&mut model, None, Some(&absent), || true)
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "appeared");
        let reviewed = Destination::inspect(path.clone()).unwrap();
        fs::write(&path, "replaced externally").unwrap();
        assert!(
            request
                .save(&mut model, None, Some(&reviewed), || true)
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "replaced externally");
        assert!(model.left.is_dirty() && model.left_path.is_none());
    }

    #[::core::prelude::v1::test]
    fn file_save_preserves_encoding_and_rejects_unobserved_external_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("left.txt");
        fs::write(&path, "\u{feff}original\r\n").unwrap();
        let state = TextCompareState {
            origin: TextCompareOrigin::FileBacked,
            left: Some(path.clone()),
            right: None,
            relative_path: None,
        };
        let mut model = TextViewModel::load(&state, &DiffConfigV1::default()).unwrap();
        let mut watch = TextWatch::new(
            WatchTag {
                workspace: 3,
                view: 7,
                generation: 1,
            },
            Some(path.clone()),
            None,
        );
        assert!(Request::capture(&model, DiffSide::Right).is_none());
        model.left.replace_source("updated\n".into()).unwrap();
        let request = Request::capture(&model, DiffSide::Left).unwrap();
        request
            .save(&mut model, Some(&mut watch), None, || true)
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), "\u{feff}updated\r\n".as_bytes());
        assert!(!model.left.is_dirty() && model.saved_filesystem_mutation);
        assert!(!watch.poll(&mut model).unwrap());
        model.left.replace_source("unsaved".into()).unwrap();
        let request = Request::capture(&model, DiffSide::Left).unwrap();
        fs::write(&path, "some external content").unwrap();
        assert!(
            request
                .save(&mut model, Some(&mut watch), None, || true)
                .is_err()
        );
        assert!(model.external_conflict[0] && model.left.is_dirty());
        assert!(requests(&model, None).is_none());
        assert_eq!(fs::read_to_string(&path).unwrap(), "some external content");
    }

    #[::core::prelude::v1::test]
    fn retired_attempt_does_not_own_a_new_session() {
        let token = Arc::new(AtomicBool::new(true));
        let mut state = State {
            active: Some(token.clone()),
        };
        assert!(state.pending() && state.owns(&token));
        state.retire();
        assert!(!state.pending() && !token.load(Ordering::Acquire));
        state.active = Some(Arc::new(AtomicBool::new(true)));
        assert!(!state.owns(&token));
    }
}
