//! ZIP Create presentation and retained per-member editor authority.
use super::*;
use gpui_kit::base::input::ValidatedInputTransfer;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::archive::{
    create::{CreateSnapshot, CreationIssue, CreationIssueKind, CreationMember, CreationMemberId, CreationPhase},
    extract::format_bytes,
};

// Index in validation order, then format only the rows requested by the virtual list.
fn first_issues(issues: &[CreationIssue]) -> HashMap<CreationMemberId, usize> {
    let mut first = HashMap::new();
    for (index, issue) in issues.iter().enumerate() {
        first.entry(issue.member).or_insert(index);
        if let Some(related) = issue.related {
            first.entry(related).or_insert(index);
        }
    }
    first
}

fn issue_detail(issue: &CreationIssue, id: CreationMemberId) -> String {
    let label = match issue.kind {
        CreationIssueKind::UnsafePath => "Unsafe path",
        CreationIssueKind::Duplicate => "Duplicate path",
        CreationIssueKind::FileDirectory => "File/folder conflict",
        CreationIssueKind::FileAncestor => "File blocks a folder",
        CreationIssueKind::Limit => "Validation limit",
    };
    match issue.related {
        Some(related) => {
            let other = if issue.member == id { related } else { issue.member };
            format!("{label} (row {})", other.0)
        }
        None => label.to_owned(),
    }
}

fn source_caption(kind: EntryKind, source: &std::path::Path, size: u64) -> String {
    let kind = if kind == EntryKind::Directory { "Folder" } else { "File" };
    format!("{kind} {} · {}", source.display(), format_bytes(size))
}

fn inspectable(id: impl Into<ElementId>, text: String, error: Option<Hsla>) -> impl IntoElement {
    let id = id.into();
    let label = Label::new(text.clone()).id(id.clone()).truncate().min_w_0().max_w_full()
        .when_some(error, |label, color| label.text_color(color));
    div().id(id).min_w_0().max_w_full()
        .tooltip(move |window, cx| {
            let full = text.clone();
            let width = (window.viewport_size().width - px(48.)).clamp(px(1.), px(640.));
            gpui_kit::component::tooltip::Tooltip::element(move |_, _| {
                Label::new(full.clone()).whitespace_normal().max_w(width)
            }).build(window, cx)
        })
        .child(label)
}

pub(super) struct Draft {
    pub(super) edits: u64,
    editors: HashMap<CreationMemberId, MemberEditor>,
    dirty: HashSet<CreationMemberId>,
    scroll: gpui_kit::UniformListScrollHandle,
    body_scroll: ScrollHandle,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            edits: 0,
            editors: HashMap::new(),
            dirty: HashSet::new(),
            scroll: Default::default(),
            body_scroll: ScrollHandle::new(),
        }
    }
}

struct MemberEditor {
    input: Entity<InputState>,
    applied: SharedString,
    _subscription: Subscription,
}

pub(super) struct PreparedMemberInput {
    id: CreationMemberId,
    input: Entity<InputState>,
    receipt: InputTransferReceipt,
}

fn make_member_input(value: SharedString, window: &mut Window, cx: &mut Context<ZipExtractorView>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).placeholder("Archive member path").default_value(value))
}

fn subscribe_member(
    id: CreationMemberId,
    input: &Entity<InputState>,
    cx: &mut Context<ZipExtractorView>,
) -> Subscription {
    cx.subscribe(input, move |view, source, event: &InputEvent, cx| {
        if !matches!(event, InputEvent::Change) || !view.open { return; }
        let Some(editor) = view.create_draft.editors.get(&id).filter(|editor| editor.input == source) else { return; };
        view.create_draft.edits = view.create_draft.edits.wrapping_add(1);
        if editor.input.read(cx).value() == editor.applied {
            view.create_draft.dirty.remove(&id);
        } else {
            view.create_draft.dirty.insert(id);
        }
        cx.notify();
    })
}

impl Draft {
    pub(super) fn scroll_offsets(&self) -> (Pixels, Pixels) {
        (self.body_scroll.offset().y, self.scroll.0.borrow().base_handle.offset().y)
    }

    pub(super) fn composing(&self, cx: &App) -> bool {
        self.editors.values().any(|editor| editor.input.read(cx).has_active_composition())
    }

    fn editor(
        &mut self,
        member: &CreationMember,
        window: &mut Window,
        cx: &mut Context<ZipExtractorView>,
    ) -> &MemberEditor {
        self.editors.entry(member.id).or_insert_with(|| {
            let applied = SharedString::from(member.destination.clone());
            let input = make_member_input(applied.clone(), window, cx);
            let subscription = subscribe_member(member.id, &input, cx);
            MemberEditor { input, applied, _subscription: subscription }
        })
    }

    fn has_unapplied_edits(&self, cx: &App) -> bool {
        self.editors.values().any(|editor| editor.input.read(cx).value() != editor.applied)
    }

    pub(super) fn is_composing(&self, window: &mut Window, cx: &mut Context<ZipExtractorView>) -> bool {
        self.editors.values().any(|editor| {
            editor.input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        })
    }

    pub(super) fn prepare_transfer(
        &self, window: &mut Window, cx: &mut Context<ZipExtractorView>,
    ) -> Result<Vec<PreparedMemberInput>, String> {
        self.editors.iter().map(|(&id, editor)| {
            let input = make_member_input(editor.input.read(cx).value(), window, cx);
            let receipt = editor.input.read(cx).preflight_transfer_to(input.read(cx)).map_err(transfer_error)?;
            Ok(PreparedMemberInput { id, input, receipt })
        }).collect()
    }

    pub(super) fn validate_transfer(
        &self, prepared: Vec<PreparedMemberInput>, cx: &App,
    ) -> Result<Vec<(CreationMemberId, Entity<InputState>, ValidatedInputTransfer)>, String> {
        prepared.into_iter().map(|PreparedMemberInput { id, input, receipt }| {
            let editor = self.editors.get(&id).ok_or("The ZIP member editor was retired.")?;
            let verified = editor.input.read(cx).validate_transfer_to(input.read(cx), receipt).map_err(transfer_error)?;
            Ok((id, input, verified))
        }).collect()
    }

    pub(super) fn commit_transfer(
        &mut self,
        validated: Vec<(CreationMemberId, Entity<InputState>, ValidatedInputTransfer)>,
        cx: &mut Context<ZipExtractorView>,
    ) -> Result<(), String> {
        for (id, input, verified) in validated {
            let editor = self.editors.get_mut(&id).ok_or("The ZIP member editor was retired.")?;
            editor.input.update(cx, |source, cx| {
                input.update(cx, |target, cx| target.apply_prevalidated_transfer_from(source, verified, cx))
            }).map_err(transfer_error)?;
            let subscription = subscribe_member(id, &input, cx);
            editor.input = input;
            editor._subscription = subscription;
        }
        Ok(())
    }
}

#[derive(Clone)]
struct CreateMount {
    view: WeakEntity<ZipExtractorView>,
    mount: utility_mount::MountReceipt,
    epoch: u64,
    revision: CreateRevision,
}

enum CreateOperation { Validate, Publish }

impl CreateMount {
    fn matches(&self, view: &ZipExtractorView) -> bool {
        self.mount.is_current() && self.mount.matches(&view.mount)
            && view.mode == Mode::Create && self.epoch == view.mode_epoch
    }

    fn member_button(
        &self, member: CreationMemberId, label: &'static str, disabled: bool,
        apply_text: Option<SharedString>,
    ) -> Button {
        let basis = self.clone();
        Button::new(SharedString::from(format!("zip-create-member-{}-{label}", member.0))).label(label).small().disabled(disabled)
            .on_click(move |_, window, app| {
                let _ = basis.view.update(app, |view, cx| {
                    if !basis.matches(view) || view.busy() || !view.current(window, cx) { return; }
                    let result = if let Some(text) = &apply_text {
                        let Some(editor) = view.create_draft.editors.get_mut(&member) else { return; };
                        if editor.input.read(cx).value() != *text || editor.applied == *text { return; }
                        view.creation.edit(basis.revision, member, text.to_string()).map(|()| {
                            editor.applied = text.clone();
                            view.create_draft.dirty.remove(&member);
                        })
                    } else {
                        view.creation.remove(basis.revision, member).map(|()| {
                            view.create_draft.editors.remove(&member);
                            view.create_draft.dirty.remove(&member);
                        })
                    };
                    view.message = result.err();
                    cx.notify();
                });
            })
    }
}

impl ZipExtractorView {
    pub(super) fn add_create_sources(&mut self, revision: CreateRevision, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.busy() || paths.is_empty() { return; }
        let Some(permit) = self.admission.admit() else { return; };
        match self.creation.add_sources(revision, paths) {
            Ok(()) => { self.message = None; self.start_poll(permit, cx); }
            Err(error) => self.message = Some(error),
        }
        cx.notify();
    }

    fn start_create_operation(&mut self, revision: CreateRevision, operation: CreateOperation, cx: &mut Context<Self>) {
        if self.busy() || self.mode != Mode::Create { return; }
        if self.create_draft.has_unapplied_edits(cx) {
            self.message = Some("Apply the edited member paths first.".to_owned());
            cx.notify();
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        let result = match operation {
            CreateOperation::Validate => self.creation.validate(revision),
            CreateOperation::Publish => self.creation.start(revision),
        };
        match result {
            Ok(()) => { self.message = None; self.start_poll(permit, cx); }
            Err(error) => self.message = Some(error),
        }
        cx.notify();
    }

    fn render_members(&self, snapshot: &CreateSnapshot, disabled: bool, cx: &Context<Self>) -> AnyElement {
        let members = snapshot.members.clone();
        let issues = snapshot.issues.clone();
        let first = first_issues(&issues);
        let danger = cx.theme().danger;
        let basis = CreateMount { view: cx.weak_entity(), mount: self.mount.clone(), epoch: self.mode_epoch, revision: snapshot.revision };
        let paint = self.jump.clone();
        gpui_kit::uniform_list("zip-create-members", members.len(), move |range, window, app| {
            let count = range.len();
            let vacant_rows = || (0..count).map(|_| div().w_full().h(px(62.0)).into_any_element()).collect::<Vec<_>>();
            basis.view.update(app, |view, cx| {
                if !basis.matches(view) || view.input_host != window.window_handle().window_id()
                    || view.rehosting || view.creation.snapshot().revision != basis.revision
                {
                    return vacant_rows();
                }
                range.filter_map(|index| {
                    let member = members.get(index)?;
                    let id = member.id;
                    let editor = view.create_draft.editor(member, window, cx);
                    let text = editor.input.read(cx).value();
                    let dirty = text != editor.applied;
                    let order = 20 + index as u64 * 3;
                    let source = source_caption(member.kind, &member.source_path, member.size);
                    let issue = first.get(&id).and_then(|&index| issues.get(index));
                    Some(div().id(("zip-create-row", id.0)).w_full().h(px(62.0)).flex().flex_col().gap_1()
                        .child(inspectable(("zip-create-source", id.0), source, None))
                        .child(div().flex().items_center().gap_1()
                            .child(div().w(px(260.0)).max_w_full().child(paint.field(Input::new(&editor.input)
                                .aria_label(SharedString::from(format!("Archive path for member {}", id.0))).disabled(disabled),
                                format!("input/member/{}", id.0), "Archive member path", order, editor.input.focus_handle(cx), disabled, cx)))
                            .child(paint.button(basis.member_button(id, "Apply", disabled || !dirty, Some(text)),
                                &format!("apply/{}", id.0), "Apply", order + 1, !disabled && dirty, cx))
                            .child(paint.button(basis.member_button(id, "Remove", disabled, None),
                                &format!("remove/{}", id.0), "Remove", order + 2, !disabled, cx))
                            .when_some(issue, |row, issue| row.child(inspectable(
                                ("zip-create-issue", id.0), issue_detail(issue, id), Some(danger),
                            ))))
                        .into_any_element())
                }).collect()
            }).unwrap_or_else(|_| vacant_rows())
        }).track_scroll(&self.create_draft.scroll).w_full().h(px(376.0)).into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_create(&self, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.creation.snapshot();
        let revision = snapshot.revision;
        let busy = self.busy() || self.rehosting;
        let dirty = !self.create_draft.dirty.is_empty();
        let can_validate = !busy && !dirty && !snapshot.members.is_empty();
        let can_create = can_validate && snapshot.validated && snapshot.issues.is_empty() && snapshot.output.is_some();
        let validation = if snapshot.progress.phase == CreationPhase::Validating {
            "Validating…"
        } else if !snapshot.validated {
            "Layout unchecked"
        } else if snapshot.issues.is_empty() {
            "Layout valid"
        } else {
            "Layout has conflicts"
        };
        let mut body = div().id("zip-create-body").flex().flex_col().flex_1().min_h(px(0.0)).gap_2()
            .overflow_y_scroll().track_scroll(&self.create_draft.body_scroll)
            .child(Label::new("Add files and folders, choose their paths in the archive, then create a new ZIP."))
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(self.control("zip-create-files", "Add files…", busy, cx, |view, window, cx| view.choose(Picker::CreateFiles, window, cx)))
                .child(self.control("zip-create-folder", "Add folder…", busy, cx, |view, window, cx| view.choose(Picker::CreateFolder, window, cx)))
                .child(self.control("zip-create-output", "Choose output ZIP…", busy, cx, |view, window, cx| view.choose(Picker::CreateOutput, window, cx)))
                .when_some(snapshot.output.as_ref(), |row, path| row.child(div().max_w(px(410.0)).min_w_0()
                    .child(inspectable("zip-create-output-path", path.display().to_string(), None)))))
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(Label::new(validation).id("zip-create-layout-status"))
                .child(self.control("zip-create-validate", "Validate layout", !can_validate, cx, move |view, _, cx| view.start_create_operation(revision, CreateOperation::Validate, cx)))
                .child(self.control("zip-create-start", "Create ZIP", !can_create, cx, move |view, _, cx| view.start_create_operation(revision, CreateOperation::Publish, cx)))
                .child(self.control("zip-create-cancel", "Cancel creation", !self.creation.busy() || self.rehosting, cx, |view, _, cx| {
                    view.creation.cancel();
                    cx.notify();
                })));
        if dirty { body = body.child(Label::new("Apply the edited member paths before validating or creating the ZIP.")); }
        for message in [&self.message, &self.presentation_error, &self.geometry_error].into_iter().flatten() {
            body = body.child(Label::new(message.clone()));
        }
        let progress_message = match snapshot.progress.phase {
            phase @ (CreationPhase::Scanning | CreationPhase::Validating | CreationPhase::Writing) => Some(format!(
                "{phase:?}: {} entries · {} read · {} written",
                snapshot.progress.completed, format_bytes(snapshot.progress.input_bytes), format_bytes(snapshot.progress.output_bytes),
            )),
            CreationPhase::Finished => Some(match snapshot.run_output.as_ref() {
                Some(path) => format!("Created {}", path.display()),
                None => "Created ZIP".to_owned(),
            }),
            CreationPhase::Cancelled => Some("Creation cancelled; the draft is retained.".to_owned()),
            CreationPhase::Failed => {
                let message = snapshot.progress.message.as_deref().unwrap_or("Creation could not be completed. Review the layout.");
                Some(if message.contains("output already exists") || message.contains("3221225525") {
                    "That output already exists. Choose another ZIP name.".to_owned()
                } else {
                    message.to_owned()
                })
            }
            CreationPhase::Idle => None,
        };
        if let Some(message) = progress_message {
            body = body.child(Label::new(message).id("zip-create-progress"));
        }
        if !snapshot.members.is_empty() {
            body = body.child(div().flex_shrink_0().child(self.render_members(&snapshot, busy, cx)));
        }
        body.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn create_conflicts_show_the_other_member_and_keep_first_issue_order() {
        let (a, b, c) = (CreationMemberId(42), CreationMemberId(8), CreationMemberId(115));
        for (kind, label) in [
            (CreationIssueKind::Duplicate, "Duplicate path"),
            (CreationIssueKind::FileDirectory, "File/folder conflict"),
            (CreationIssueKind::FileAncestor, "File blocks a folder"),
        ] {
            let issues = [
                CreationIssue { member: a, related: Some(b), kind },
                CreationIssue { member: b, related: Some(c), kind: CreationIssueKind::Duplicate },
            ];
            let first = first_issues(&issues);
            assert_eq!(issue_detail(&issues[first[&a]], a), format!("{label} (row 8)"));
            assert_eq!(issue_detail(&issues[first[&b]], b), format!("{label} (row 42)"));
            assert_eq!(issue_detail(&issues[first[&c]], c), "Duplicate path (row 8)");
        }
    }

    #[::core::prelude::v1::test]
    fn create_single_member_errors_have_no_related_row() {
        let member = CreationMemberId(9);
        for (kind, expected) in [
            (CreationIssueKind::UnsafePath, "Unsafe path"),
            (CreationIssueKind::Limit, "Validation limit"),
        ] {
            let issue = CreationIssue { member, related: None, kind };
            assert_eq!(issue_detail(&issue, member), expected);
        }
    }

    #[::core::prelude::v1::test]
    fn create_full_unicode_paths_survive_display_and_stale_output_actions() {
        let long_path = format!("資料/{}/東京🗂.zip", "a long path/".repeat(12));
        let path = PathBuf::from(&long_path);
        assert_eq!(source_caption(EntryKind::File, &path, 1024), format!("File {long_path} · 1.0 KiB"));
        assert_eq!(source_caption(EntryKind::Directory, &path, 0), format!("Folder {long_path} · 0 B"));
        let mut session = ArchiveCreateSession::default();
        let stale = session.snapshot().revision;
        session.set_output(stale, path.clone()).unwrap();
        assert!(session.set_output(stale, PathBuf::from("old.zip")).is_err());
        assert!(session.edit(stale, CreationMemberId(1), "old".into()).is_err());
        assert!(session.remove(stale, CreationMemberId(1)).is_err());
        let current = session.snapshot();
        assert_ne!(current.revision, stale);
        assert_eq!(current.output, Some(path));
    }
}
