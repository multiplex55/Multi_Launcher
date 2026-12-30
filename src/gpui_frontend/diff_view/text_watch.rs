//! Per-side external-change arbitration for retained text comparisons.
use super::*;
use multi_launcher::diff::{
    model::{DiffSide, TextViewModel},
    text_file::SaveIdentity,
    watch::{ExternalDocument, ExternalState, WatchTag},
};
use std::path::PathBuf;

/// The existing file-pair watcher supplies invalidations. This controller
/// preserves each side's identity and arbitrates changes independently.
pub(super) struct TextWatch {
    sides: [Option<ExternalDocument>; 2],
    identities: [Option<SaveIdentity>; 2],
    reviewed: [Option<SaveIdentity>; 2],
}

fn index(side: DiffSide) -> usize {
    usize::from(side == DiffSide::Right)
}

impl TextWatch {
    pub(super) fn swap_sides(&mut self) {
        self.sides.swap(0, 1);
        self.identities.swap(0, 1);
        self.reviewed.swap(0, 1);
    }

    fn reload_files(&mut self, model: &mut TextViewModel) -> Result<bool, String> {
        let tag = self
            .sides
            .iter()
            .flatten()
            .next()
            .ok_or("No files to reload.")?
            .tag;
        let replacement = Self::new(tag, model.left_path.clone(), model.right_path.clone());
        model.reload_files()?;
        *self = replacement;
        Ok(true)
    }

    pub(super) fn new(tag: WatchTag, left: Option<PathBuf>, right: Option<PathBuf>) -> Self {
        let identities = [left.as_ref(), right.as_ref()]
            .map(|path| path.and_then(|path| SaveIdentity::read(path).ok()));
        let document = |path: Option<PathBuf>, i: usize| {
            path.map(|path| {
                let identity = identities[i].as_ref().map(|identity| identity.file.clone());
                ExternalDocument::new(path, identity, 0, tag)
            })
        };
        let sides = [document(left, 0), document(right, 1)];
        Self {
            identities,
            reviewed: [None, None],
            sides,
        }
    }

    pub(super) fn retag(&mut self, tag: WatchTag) {
        for document in self.sides.iter_mut().flatten() {
            document.tag = tag;
        }
    }

    /// Apply only clean-side reloads. Dirty documents retain their history.
    pub(super) fn poll(&mut self, model: &mut TextViewModel) -> Result<bool, String> {
        let dirty = [model.left.is_dirty(), model.right.is_dirty()];
        let mut changed = false;
        let mut errors = Vec::new();
        for side in [DiffSide::Left, DiffSide::Right] {
            let i = index(side);
            let Some(document) = &mut self.sides[i] else {
                continue;
            };
            let result = (|| -> Result<bool, String> {
                let actual =
                    SaveIdentity::read(&document.path).map_err(|error| error.to_string())?;
                if self.identities[i].as_ref() == Some(&actual) {
                    return Ok(false);
                }
                if dirty[i] || model.external_conflict[i] {
                    if self.reviewed[i].is_none() {
                        self.reviewed[i] = Some(actual);
                    }
                    document.state = ExternalState::Conflict;
                    let changed = !model.external_conflict[i];
                    model.external_conflict[i] = true;
                    Ok(changed)
                } else {
                    let loaded = ExternalDocument::load(&document.ticket())
                        .map_err(|error| error.to_string())?;
                    if loaded.identity != actual.file
                        || SaveIdentity::read(&document.path).map_err(|error| error.to_string())?
                            != actual
                    {
                        return Err(
                            "The file changed while reloading. The current buffer was preserved."
                                .into(),
                        );
                    }
                    model.annotation_notice = None;
                    model.reload_external(side, &loaded)?;
                    document.record_save(actual.file.clone());
                    self.identities[i] = Some(actual);
                    self.reviewed[i] = None;
                    Ok(true)
                }
            })();
            match result {
                Ok(side_changed) => changed |= side_changed,
                Err(error) => errors.push(format!("{}: {error}", document.path.display())),
            }
        }
        if errors.is_empty() {
            Ok(changed)
        } else {
            Err(errors.join("\n"))
        }
    }

    /// Check disk identity immediately before saving, even if the watcher
    /// notification has not arrived yet.
    pub(super) fn preflight(
        &mut self,
        model: &mut TextViewModel,
        side: DiffSide,
    ) -> Result<SaveIdentity, String> {
        let i = index(side);
        let document = self.sides[i]
            .as_mut()
            .ok_or("Choose a path before saving")?;
        if model.external_conflict[i] {
            return Err("Resolve the external-change conflict before saving.".into());
        }
        let actual = SaveIdentity::read(&document.path)
            .map_err(|error| format!("Could not inspect {}: {error}", document.path.display()))?;
        if self.identities[i].as_ref() != Some(&actual) {
            document.state = ExternalState::Conflict;
            self.reviewed[i] = Some(actual);
            model.external_conflict[i] = true;
            return Err("The file changed on disk. Resolve the conflict before saving.".into());
        }
        Ok(actual)
    }

    /// Record the identity captured from the staged file before publication.
    pub(super) fn record_save(
        &mut self,
        side: DiffSide,
        identity: SaveIdentity,
    ) -> Result<(), String> {
        let i = index(side);
        let document = self.sides[index(side)]
            .as_mut()
            .ok_or("No watched file for this side")?;
        document.record_save(identity.file.clone());
        self.identities[i] = Some(identity);
        self.reviewed[i] = None;
        Ok(())
    }

    /// Resolve the same side the user reviewed. A failed reload preserves the
    /// conflict and current buffer.
    pub(super) fn resolve(
        &mut self,
        model: &mut TextViewModel,
        side: DiffSide,
        reload: bool,
    ) -> Result<(), String> {
        let i = index(side);
        if !model.external_conflict[i] {
            return Err("This side has no pending external-change conflict.".into());
        }
        let document = self.sides[i]
            .as_mut()
            .ok_or("No watched file for this side")?;
        let reviewed = self.reviewed[i]
            .as_ref()
            .ok_or("The conflicting file version is unavailable.")?;
        let current = SaveIdentity::read(&document.path).map_err(|error| error.to_string())?;
        if &current != reviewed {
            self.reviewed[i] = Some(current);
            return Err("The file changed again. Review the conflict and try again.".into());
        }
        if reload {
            let ticket = document.ticket();
            let loaded = ExternalDocument::load(&ticket).map_err(|error| error.to_string())?;
            if loaded.identity != current.file
                || SaveIdentity::read(&document.path).map_err(|error| error.to_string())? != current
            {
                return Err(
                    "The file changed while reloading. The current buffer was preserved.".into(),
                );
            }
            model.annotation_notice = None;
            model.reload_external(side, &loaded)?;
            document.record_save(current.file.clone());
        } else {
            // Accept the reviewed disk version as the baseline for a later
            // save, while retaining the in-memory edits.
            document.record_save(current.file.clone());
            model.external_conflict[i] = false;
        }
        self.identities[i] = Some(current);
        self.reviewed[i] = None;
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) enum WatchAction {
    Poll,
    Reload,
    Resolve(DiffSide, bool),
}

impl DiffView {
    /// Run filesystem inspection and any reload off the UI thread. The shared
    /// running lock prevents replacement, close and rehosting until restoration.
    pub(super) fn start_text_watch(
        &mut self,
        id: u64,
        action: WatchAction,
        cx: &mut Context<Self>,
    ) {
        if !self.open
            || self.rehosting
            || self.running.get()
            || self.picker_pending()
            || self.save.pending()
            || self.workspace.current_view.id != id
        {
            return;
        }
        let Some(comparison) = self.comparisons.get(&id) else {
            return;
        };
        if comparison.watch.is_none() {
            return;
        }
        if let WatchAction::Resolve(side, _) = action
            && !comparison.model.external_conflict[index(side)]
        {
            return;
        }
        let Some(mut comparison) = self.comparisons.remove(&id).map(Box::new) else {
            return;
        };
        let Some(mut watch) = comparison.watch.take() else {
            self.comparisons.insert(id, *comparison);
            return;
        };
        self.running.set(true);
        let running = self.running.clone();
        let owner = cx.weak_entity();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let mut model = comparison.model;
            let (mut model, watch, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = match action {
                        WatchAction::Resolve(side, reload) => {
                            watch.resolve(&mut model, side, reload).map(|()| true)
                        }
                        WatchAction::Poll => watch.poll(&mut model),
                        WatchAction::Reload => watch.reload_files(&mut model),
                    };
                    (model, watch, result)
                })
                .await;
            while model.recalculating {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(32))
                    .await;
                model.poll();
            }
            let (model, lines) = cx
                .background_executor()
                .spawn(async move {
                    let lines = Comparison::index_sources(&model);
                    (model, lines)
                })
                .await;
            comparison.model = model;
            comparison.watch = Some(watch);
            comparison.lines = lines;
            comparison.viewport.invalidate();
            *comparison.projection.borrow_mut() = None;
            let _ = owner.update(cx, |view, cx| {
                if !view.comparisons.contains_key(&id) {
                    if comparison.model.find_open
                        && view.find.target.is_some_and(|target| target.id == id)
                    {
                        view.find.target = comparison.control_target(id);
                    }
                    if !matches!(action, WatchAction::Poll) {
                        view.error = None;
                        view.discard = None;
                    }
                    view.comparisons.insert(id, *comparison);
                    if let Err(error) = result {
                        view.error = Some(error);
                    }
                }
                running.set(false);
                cx.notify();
            });
            running.set(false);
            let _ = root.update(cx, |root, cx| {
                if let Some(view) = &root.diff_view {
                    view.update(cx, |_, cx| cx.notify());
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_text_conflicts(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.running.get() || self.rehosting {
            return None;
        }
        let id = self.workspace.current_view.id;
        let comparison = self.comparisons.get(&id)?;
        let model = &comparison.model;
        let watch = comparison.watch.as_ref()?;
        let mount = self.mount;
        let mut body = div().flex().flex_col().gap_1();
        let mut any = false;
        for (side, label, document) in [
            (DiffSide::Left, "Left", &model.left),
            (DiffSide::Right, "Right", &model.right),
        ] {
            if !model.external_conflict[index(side)] {
                continue;
            }
            let Some(reviewed) = watch.reviewed[index(side)].clone() else {
                continue;
            };
            any = true;
            let source = document.source_id();
            let revision = document.revision;
            let buttons = [(true, "Reload / discard edits"), (false, "Keep current")]
                .into_iter()
                .map(|(reload, text)| {
                    let reviewed = reviewed.clone();
                    Button::new(("diff-text-conflict", index(side) * 2 + usize::from(reload)))
                        .label(text)
                        .small()
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.callback_current(mount, window, cx)
                                || view.workspace.current_view.id != id
                                || view.composing(cx)
                            {
                                return;
                            }
                            let current = view.comparisons.get(&id).is_some_and(|comparison| {
                                let model = &comparison.model;
                                let doc = if side == DiffSide::Left {
                                    &model.left
                                } else {
                                    &model.right
                                };
                                model.external_conflict[index(side)]
                                    && doc.source_id() == source
                                    && doc.revision == revision
                                    && comparison
                                        .watch
                                        .as_ref()
                                        .and_then(|watch| watch.reviewed[index(side)].as_ref())
                                        == Some(&reviewed)
                            });
                            if current {
                                view.start_text_watch(id, WatchAction::Resolve(side, reload), cx);
                            }
                        }))
                });
            body = body
                .child(
                    Label::new(format!(
                        "{label} changed on disk; in-memory edits were preserved."
                    ))
                    .id(("diff-text-conflict-label", index(side))),
                )
                .child(div().flex().gap_1().children(buttons));
        }
        any.then(|| body.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diff::text_file::LineEdit;
    use std::fs;

    fn tag() -> WatchTag {
        WatchTag {
            workspace: 1,
            view: 2,
            generation: 3,
        }
    }

    fn model(left: &str, right: &str) -> TextViewModel {
        TextViewModel::new_memory(left.into(), right.into(), &DiffConfigV1::default()).unwrap()
    }

    #[::core::prelude::v1::test]
    fn external_changes_reload_clean_side_and_preserve_dirty_side() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left.txt");
        let right = dir.path().join("right.txt");
        fs::write(&left, "left\n").unwrap();
        fs::write(&right, "right\n").unwrap();
        let mut watch = TextWatch::new(tag(), Some(left.clone()), Some(right.clone()));
        let mut model = model("left\n", "right\n");
        model
            .left
            .apply_edits(&[LineEdit {
                start: 0,
                delete_count: 1,
                replacement: vec!["edited".into()],
            }])
            .unwrap();
        fs::write(&left, "changed left on disk\n").unwrap();
        fs::write(&right, "changed right on disk\n").unwrap();
        assert!(watch.poll(&mut model).unwrap());
        assert!(model.left.is_dirty() && model.left.source().contains("edited"));
        assert_eq!(model.right.source(), "changed right on disk\n");
        assert_eq!(model.external_conflict, [true, false]);
        watch.resolve(&mut model, DiffSide::Left, false).unwrap();
        assert!(model.left.is_dirty());
        assert!(watch.preflight(&mut model, DiffSide::Left).is_ok());
    }

    #[::core::prelude::v1::test]
    fn preflight_detects_changes_and_failed_reload_preserves_buffer() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left.txt");
        fs::write(&left, "original\n").unwrap();
        let mut watch = TextWatch::new(tag(), Some(left.clone()), None);
        let mut model = model("original\n", "");
        model
            .left
            .apply_edits(&[LineEdit {
                start: 0,
                delete_count: 1,
                replacement: vec!["edited".into()],
            }])
            .unwrap();
        fs::write(&left, "external change\n").unwrap();
        assert!(watch.preflight(&mut model, DiffSide::Left).is_err());
        fs::remove_file(&left).unwrap();
        assert!(watch.resolve(&mut model, DiffSide::Left, true).is_err());
        assert!(model.external_conflict[0] && model.left.is_dirty());
        fs::write(&left, "restored external\n").unwrap();
        assert!(watch.resolve(&mut model, DiffSide::Left, true).is_err());
        assert!(model.external_conflict[0] && model.left.is_dirty());
        watch.resolve(&mut model, DiffSide::Left, true).unwrap();
        assert_eq!(model.left.source(), "restored external\n");
        assert!(!model.left.is_dirty() && !model.external_conflict[0]);
    }

    #[::core::prelude::v1::test]
    fn recorded_save_does_not_reload_or_clear_history() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left.txt");
        fs::write(&left, "original\n").unwrap();
        let mut watch = TextWatch::new(tag(), Some(left.clone()), None);
        let mut model = model("original\n", "");
        model
            .left
            .apply_edits(&[LineEdit {
                start: 0,
                delete_count: 1,
                replacement: vec!["edited".into()],
            }])
            .unwrap();
        model.left.save(&left).unwrap();
        watch
            .record_save(DiffSide::Left, SaveIdentity::read(&left).unwrap())
            .unwrap();
        assert!(!watch.poll(&mut model).unwrap());
        assert!(model.left.can_undo());
    }

    #[::core::prelude::v1::test]
    fn binary_reload_does_not_advance_the_accepted_identity() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left.txt");
        fs::write(&left, "original\n").unwrap();
        let mut watch = TextWatch::new(tag(), Some(left.clone()), None);
        let mut model = model("original\n", "");
        let original = watch.identities[0].clone();
        fs::write(&left, [0, 255, 0, 255]).unwrap();
        assert!(watch.poll(&mut model).is_err());
        assert_eq!(watch.identities[0], original);
        assert_eq!(model.left.source(), "original\n");
        assert!(watch.preflight(&mut model, DiffSide::Left).is_err());
    }

    #[::core::prelude::v1::test]
    fn keep_current_rejects_a_new_disk_version_until_reviewed_again() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left.txt");
        fs::write(&left, "original\n").unwrap();
        let mut watch = TextWatch::new(tag(), Some(left.clone()), None);
        let mut model = model("original\n", "");
        model.left.replace_source("edited\n".into()).unwrap();
        fs::write(&left, "first external version\n").unwrap();
        watch.poll(&mut model).unwrap();
        fs::write(&left, "second external version\n").unwrap();
        assert!(watch.resolve(&mut model, DiffSide::Left, false).is_err());
        assert!(model.external_conflict[0] && model.left.is_dirty());
        watch.resolve(&mut model, DiffSide::Left, false).unwrap();
        assert!(watch.preflight(&mut model, DiffSide::Left).is_ok());
    }

    #[::core::prelude::v1::test]
    fn missing_left_does_not_prevent_right_reload() {
        let dir = tempfile::tempdir().unwrap();
        let left = dir.path().join("left.txt");
        let right = dir.path().join("right.txt");
        fs::write(&left, "left\n").unwrap();
        fs::write(&right, "right\n").unwrap();
        let mut watch = TextWatch::new(tag(), Some(left.clone()), Some(right.clone()));
        let mut model = model("left\n", "right\n");
        fs::remove_file(&left).unwrap();
        fs::write(&right, "changed right on disk\n").unwrap();
        let error = watch.poll(&mut model).unwrap_err();
        assert!(error.contains("left.txt"));
        assert_eq!(model.left.source(), "left\n");
        assert_eq!(model.right.source(), "changed right on disk\n");
        assert_eq!(
            watch.identities[1],
            Some(SaveIdentity::read(&right).unwrap())
        );
    }
}
