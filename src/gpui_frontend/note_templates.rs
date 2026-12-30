use super::*;
mod jump;
use gpui_kit::base::Selectable as _;
use jump::Role;
pub(super) use jump::dispatch;
use multi_launcher::plugins::note;

#[derive(Clone)]
pub(super) struct Origin {
    pub(super) native: NativeWindow,
    pub(super) visibility: RootVisibility,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) notes_wake: Arc<HashWakeSignal>,
    pub(super) popout: bool,
}

impl Origin {
    fn current(&self, revision: u64) -> bool {
        self.mount.is_current()
            && !self.admission.is_fenced()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                revision,
                Some(self.native),
                self.popout,
            )
    }
}

struct DeleteReview {
    name: String,
    preimage: String,
    revision: u64,
    mount: utility_mount::MountReceipt,
}

impl DeleteReview {
    fn cancel(&self, active: &mut Option<Arc<Self>>, pending: bool) -> bool {
        if pending || !self.matches(active.as_ref()) {
            return false;
        }
        *active = None;
        true
    }

    fn matches(&self, active: Option<&Arc<Self>>) -> bool {
        active.is_some_and(|active| std::ptr::eq(self, active.as_ref()))
    }
}

enum TemplateAction {
    Refresh,
    Save { name: String, content: String },
    Open(String),
    Delete(Arc<DeleteReview>),
}

#[derive(Debug, PartialEq)]
enum DraftChange {
    Preserve,
    Clear,
    Replace(String, String),
}

struct Snapshot {
    names: Vec<String>,
    draft: DraftChange,
}

fn reload(selected: Option<&str>) -> anyhow::Result<Snapshot> {
    note::reload_templates()?;
    let names = note::list_templates()?;
    let draft = match selected {
        None => DraftChange::Preserve,
        Some(name) if !names.iter().any(|candidate| candidate == name) => DraftChange::Clear,
        Some(name) => DraftChange::Replace(
            name.to_owned(),
            note::get_template(name)
                .ok_or_else(|| anyhow::anyhow!("The selected template changed. Refresh again."))?,
        ),
    };
    Ok(Snapshot { names, draft })
}

enum TemplateResult {
    List(Snapshot),
    Saved {
        name: String,
        content: String,
        refreshed: anyhow::Result<Snapshot>,
    },
    Opened,
    ReviewExpired(anyhow::Result<Snapshot>),
    Deleted {
        name: String,
        refreshed: anyhow::Result<Snapshot>,
    },
}

fn execute(action: TemplateAction, selected: Option<&str>) -> anyhow::Result<TemplateResult> {
    Ok(match action {
        TemplateAction::Refresh => TemplateResult::List(reload(selected)?),
        TemplateAction::Save { name, content } => {
            let name = note::validate_template_name(&name)?.to_owned();
            note::save_template(&name, &content)?;
            TemplateResult::Saved {
                refreshed: reload(Some(&name)),
                name,
                content,
            }
        }
        TemplateAction::Open(name) => {
            let path = note::template_path(&name)?;
            open::that(path)?;
            TemplateResult::Opened
        }
        TemplateAction::Delete(review) => {
            // A successful removal ends this decision even if the subsequent list read fails.
            anyhow::ensure!(
                review.mount.is_current(),
                "The template editor is no longer active."
            );
            if !note::delete_template_if_unchanged(&review.name, &review.preimage)? {
                return Ok(TemplateResult::ReviewExpired(reload(None)));
            }
            TemplateResult::Deleted {
                name: review.name.clone(),
                refreshed: reload(None),
            }
        }
    })
}

fn execute_and_notify(
    action: TemplateAction,
    selected: Option<&str>,
    wake: &HashWakeSignal,
) -> anyhow::Result<TemplateResult> {
    let result = execute(action, selected);
    // A completed mutation must refresh other note consumers even if this dialog closed.
    if matches!(&result, Ok(TemplateResult::Saved { .. } | TemplateResult::Deleted { .. })) {
        wake.notify();
    }
    result
}

struct Templates {
    jump: jump::Jump,
    _draft_changes: [Subscription; 2],
    name: Entity<InputState>,
    content: Entity<TextareaState>,
    names: Vec<String>,
    selected: Option<String>,
    pending: bool,
    review: Option<Arc<DeleteReview>>,
    error: Option<String>,
    origin: Origin,
}

pub(super) fn open<T: 'static>(
    controller: JumpModeController,
    origin: Origin,
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let name = cx.new(|cx| InputState::new(window, cx));
    let content = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 6));
    let view = cx.new(|cx| Templates {
        jump: jump::Jump::new(controller, window, cx),
        _draft_changes: [
            cx.subscribe(&name, |view: &mut Templates, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.jump.invalidate();
                    cx.notify();
                }
            }),
            cx.subscribe(
                &content,
                |view: &mut Templates, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.jump.invalidate();
                        cx.notify();
                    }
                },
            ),
        ],
        name,
        content,
        names: Vec::new(),
        selected: None,
        pending: false,
        review: None,
        error: None,
        origin,
    });
    view.update(cx, |view, cx| view.refresh(window, cx));
    focus.focus(window, cx);
    jump::register(&view, window, cx);
    let scope = view.read(cx).jump.focus.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let pending = view.read(cx).pending || view.read(cx).review.is_some();
        dialog
            .title("Note Templates")
            .overlay_closable(false)
            .close_button(!pending)
            .keyboard(!pending)
            .child(view.clone())
    });
    scope.focus(window, cx);
}

impl Templates {
    fn set_draft(
        &mut self,
        name: String,
        content: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.content
            .update(cx, |input, cx| input.set_value(content, window, cx));
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = None;
        self.error = None;
        self.set_draft(String::new(), String::new(), window, cx);
    }

    fn select(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.review.is_some() || !self.names.contains(&name) {
            return;
        }
        let Some(content) = note::get_template(&name) else {
            self.error = Some("The template is no longer available. Refresh the list.".into());
            cx.notify();
            return;
        };
        self.selected = Some(name.clone());
        self.error = None;
        self.set_draft(name, content, window, cx);
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.run(TemplateAction::Refresh, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending
            || self.review.is_some()
            || !window.is_window_active()
            || !window.has_active_dialog(cx)
        {
            return;
        }
        let name = self.name.read(cx).value().to_string();
        let content = self.content.read(cx).value().to_string();
        match note::validate_template_name(&name) {
            Ok(name) => self.run(
                TemplateAction::Save {
                    name: name.to_owned(),
                    content,
                },
                window,
                cx,
            ),
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn review_delete(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending
            || !self.names.contains(&name)
            || !window.is_window_active()
            || !window.has_active_dialog(cx)
        {
            return;
        }
        let revision = self
            .origin
            .visibility
            .request_revision
            .load(Ordering::Acquire);
        if self.review.is_some() || !self.origin.current(revision) {
            return;
        }
        if note::validate_template_name(&name).ok() != Some(name.as_str()) {
            self.error =
                Some("This filename cannot be deleted safely from the template editor.".into());
        } else if let Some(preimage) = note::get_template(&name) {
            self.error = None;
            self.review = Some(Arc::new(DeleteReview {
                name,
                preimage,
                revision,
                mount: self.origin.mount.clone(),
            }));
            self.jump.invalidate();
            self.jump.cancel.focus(window, cx);
        } else {
            self.error = Some("The template is no longer available. Refresh the list.".into());
        }
        cx.notify();
    }

    fn decision(&self, review: Arc<DeleteReview>, cx: &mut Context<Self>) -> AnyElement {
        let confirm = review.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new(format!("Delete template '{}'?", review.name)))
            .children(self.error.clone().map(Label::new))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        self.jump.button(
                            Role::Confirm,
                            Button::new("note-template-delete-confirm")
                                .label(if self.error.is_some() {
                                    "Retry Delete"
                                } else {
                                    "Delete"
                                })
                                .danger()
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.run(TemplateAction::Delete(confirm.clone()), window, cx);
                                })),
                            cx,
                        ),
                    )
                    .child(
                        self.jump.button(
                            Role::Cancel,
                            Button::new("note-template-delete-cancel")
                                .label("Cancel")
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if review.cancel(&mut view.review, view.pending) {
                                        view.error = None;
                                        view.jump.invalidate();
                                        view.jump.focus.focus(window, cx);
                                        cx.notify();
                                    }
                                })),
                            cx,
                        ),
                    ),
            )
            .into_any_element()
    }

    fn apply_snapshot(
        &mut self,
        result: anyhow::Result<Snapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(snapshot) => {
                self.names = snapshot.names;
                match snapshot.draft {
                    DraftChange::Preserve => {}
                    DraftChange::Clear => self.clear(window, cx),
                    DraftChange::Replace(name, content) => {
                        self.selected = Some(name.clone());
                        self.set_draft(name, content, window, cx);
                    }
                }
            }
            Err(error) => self.error = Some(format!("Refresh failed: {error:#}")),
        }
    }

    fn run(&mut self, action: TemplateAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let revision = match &action {
            TemplateAction::Delete(review) => {
                if !review.matches(self.review.as_ref())
                    || !review.mount.matches(&self.origin.mount)
                    || !self.names.contains(&review.name)
                {
                    return;
                }
                review.revision
            }
            _ if self.review.is_some() => return,
            _ => self
                .origin
                .visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let needs_authority = !matches!(action, TemplateAction::Refresh);
        let permit = if needs_authority {
            if !window.is_window_active()
                || !window.has_active_dialog(cx)
                || !self.origin.current(revision)
            {
                if self.review.is_some() {
                    self.error = Some(
                        "The template editor is no longer active. Cancel and reopen the review."
                            .into(),
                    );
                    cx.notify();
                }
                return;
            }
            let Some(permit) = self.origin.admission.admit() else {
                return;
            };
            Some(permit)
        } else {
            None
        };
        self.jump.invalidate();
        self.pending = true;
        self.error = None;
        let origin = self.origin.clone();
        let selected = self.selected.clone();
        let decision = self.review.clone();
        let issued_mount = origin.mount.clone();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            anyhow::ensure!(
                !needs_authority || origin.current(revision),
                "The template editor is no longer active."
            );
            execute_and_notify(action, selected.as_deref(), &origin.notes_wake)
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = weak.update(app, |view, cx| {
                    view.pending = false;
                    if !issued_mount.is_current()
                        || !issued_mount.matches(&view.origin.mount)
                        || decision
                            .as_ref()
                            .is_some_and(|review| !review.matches(view.review.as_ref()))
                    {
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(TemplateResult::List(snapshot)) => {
                            view.apply_snapshot(Ok(snapshot), window, cx)
                        }
                        Ok(TemplateResult::Saved {
                            name,
                            content,
                            refreshed,
                        }) => {
                            if refreshed.is_err() {
                                view.selected = Some(name.clone());
                                view.set_draft(name, content, window, cx);
                            }
                            view.apply_snapshot(refreshed, window, cx);
                        }
                        Ok(TemplateResult::Opened) => {}
                        Ok(TemplateResult::ReviewExpired(refreshed)) => {
                            view.review = None;
                            view.apply_snapshot(refreshed, window, cx);
                            if view.error.is_none() {
                                view.error = Some("The template changed or disappeared. Review it again before deleting.".into());
                            }
                        }
                        Ok(TemplateResult::Deleted { name, refreshed }) => {
                            view.review = None;
                            view.names.retain(|candidate| candidate != &name);
                            if view.selected.as_ref() == Some(&name) {
                                view.clear(window, cx);
                            }
                            view.apply_snapshot(refreshed, window, cx);
                        }
                        Err(error) => view.error = Some(format!("{error:#}")),
                    }
                    if decision.is_some() && view.review.is_none()
                        && window.has_active_dialog(cx) && window.is_window_active()
                        && view.jump.focus.contains_focused(window, cx)
                        && view.origin.current(revision)
                    {
                        view.jump.focus.focus(window, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    #[inline(never)]
    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = div()
            .id("note-template-list")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(240.0))
            .track_scroll(&self.jump.scroll)
            .overflow_y_scroll();
        for (index, name) in self.names.iter().enumerate() {
            let target = name.clone();
            let open_name = name.clone();
            let delete_name = name.clone();
            rows = rows.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        self.jump.button(
                            Role::Select(index),
                            Button::new(SharedString::from(format!("note-template-select-{name}")))
                                .label(name.clone())
                                .small()
                                .selected(self.selected.as_ref() == Some(name))
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.select(target.clone(), window, cx)
                                })),
                            cx,
                        ),
                    )
                    .child(
                        self.jump.button(
                            Role::Open(index),
                            Button::new(SharedString::from(format!("note-template-open-{name}")))
                                .label("Open")
                                .small()
                                .accessibility_label(format!("Open {name}"))
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.names.contains(&open_name) {
                                        view.run(
                                            TemplateAction::Open(open_name.clone()),
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                            cx,
                        ),
                    )
                    .child(
                        self.jump.button(
                            Role::Delete(index),
                            Button::new(SharedString::from(format!("note-template-delete-{name}")))
                                .label("Delete")
                                .small()
                                .accessibility_label(format!("Delete {name}"))
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.review_delete(delete_name.clone(), window, cx)
                                })),
                            cx,
                        ),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_w(px(0.0))
            .child(Label::new("Saved templates"))
            .child(rows)
            .into_any_element()
    }

    #[inline(never)]
    fn editor(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_w(px(0.0))
            .child(Label::new(if self.selected.is_some() {
                "Edit template"
            } else {
                "Create template"
            }))
            .child(Label::new("Name"))
            .child(
                self.jump.wrap(
                    Role::Name,
                    Input::new(&self.name)
                        .aria_label("Template name")
                        .disabled(self.pending),
                    cx,
                ),
            )
            .child(Label::new("Content"))
            .child(
                self.jump.wrap(
                    Role::Content,
                    Textarea::new(&self.content)
                        .aria_label("Template content")
                        .disabled(self.pending),
                    cx,
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        self.jump.button(
                            Role::Save,
                            Button::new("note-template-save")
                                .label("Save Template")
                                .small()
                                .primary()
                                .disabled(self.pending)
                                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                            cx,
                        ),
                    )
                    .child(
                        self.jump.button(
                            Role::Clear,
                            Button::new("note-template-clear")
                                .label("Clear")
                                .small()
                                .disabled(self.pending)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    if !view.pending && view.review.is_none() {
                                        view.clear(window, cx)
                                    }
                                })),
                            cx,
                        ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Templates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let publisher = self.begin_jump(cx);
        div()
            .key_context("NoteTemplates")
            .track_focus(&self.jump.focus)
            .child(self.render_body(cx))
            .children(publisher)
    }
}

impl Templates {
    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(review) = self.review.clone() {
            return self.decision(review, cx);
        }
        let list = self.list(cx);
        let editor = self.editor(cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        self.jump.button(
                            Role::New,
                            Button::new("note-template-new")
                                .label("New Template")
                                .small()
                                .disabled(self.pending)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    if !view.pending && view.review.is_none() {
                                        view.clear(window, cx)
                                    }
                                })),
                            cx,
                        ),
                    )
                    .child(
                        self.jump.button(
                            Role::Refresh,
                            Button::new("note-template-refresh")
                                .label("Refresh")
                                .small()
                                .disabled(self.pending)
                                .on_click(
                                    cx.listener(|view, _, window, cx| view.refresh(window, cx)),
                                ),
                            cx,
                        ),
                    ),
            )
            .child(div().flex().gap_3().child(list).child(editor))
            .children(self.error.as_ref().map(|error| Label::new(error.clone())))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poll_wake(wake: &Arc<HashWakeSignal>) -> std::task::Poll<bool> {
        let mut future = wake.wait();
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        std::future::Future::poll(std::pin::Pin::new(&mut future), &mut cx)
    }

    #[::core::prelude::v1::test]
    fn note_templates_refresh_retry_cancel_and_trimmed_save_use_scratch_storage() {
        const CHILD: &str = "ML_TEMPLATE_DECISION_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let scratch = tempfile::tempdir().unwrap();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "gpui_frontend::note_templates::tests::note_templates_refresh_retry_cancel_and_trimmed_save_use_scratch_storage", "--nocapture"])
                .current_dir(scratch.path())
                .env(CHILD, "1")
                .env("ML_NOTE_TEMPLATES_DIR", scratch.path().join("templates"))
                .output().unwrap();
            let stdout = String::from_utf8_lossy(&child.stdout);
            assert!(
                child.status.success() && stdout.contains("1 passed"),
                "{stdout}\n{}",
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }

        let dir = std::env::current_dir().unwrap().join("templates");
        assert_eq!(note::template_dir(), dir);
        let wake = Arc::new(HashWakeSignal::default());
        assert!(poll_wake(&wake).is_pending());
        let TemplateResult::Saved {
            name, refreshed, ..
        } = execute_and_notify(
            TemplateAction::Save {
                name: "  Alpha  ".into(),
                content: "first".into(),
            },
            None,
            &wake,
        )
        .unwrap()
        else {
            panic!("expected a saved template")
        };
        assert_eq!(poll_wake(&wake), std::task::Poll::Ready(true));
        assert!(matches!(execute_and_notify(TemplateAction::Refresh, Some("Alpha"), &wake), Ok(TemplateResult::List(_))));
        assert!(poll_wake(&wake).is_pending());
        assert_eq!(name, "Alpha");
        assert_eq!(
            refreshed.unwrap().draft,
            DraftChange::Replace("Alpha".into(), "first".into())
        );
        let path = dir.join("Alpha.md");
        std::fs::write(&path, "external change").unwrap();
        assert_eq!(
            reload(Some("Alpha")).unwrap().draft,
            DraftChange::Replace("Alpha".into(), "external change".into())
        );
        assert_eq!(reload(None).unwrap().draft, DraftChange::Preserve);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reload(Some("Alpha")).unwrap().draft, DraftChange::Clear);

        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let issue = |preimage: &str| {
            Arc::new(DeleteReview {
                name: "Alpha".into(),
                preimage: preimage.into(),
                revision: 7,
                mount: mount.clone(),
            })
        };
        let first = issue("external change");
        let mut active = Some(first.clone());
        std::fs::create_dir(&path).unwrap();
        assert!(execute(TemplateAction::Delete(first.clone()), None).is_err());
        assert!(first.matches(active.as_ref()));
        assert!(!first.cancel(&mut active, true));
        assert!(first.cancel(&mut active, false));
        assert!(active.is_none() && path.is_dir());
        let retry = issue("external change");
        active = Some(retry.clone());
        assert!(!first.cancel(&mut active, false));
        assert!(execute(TemplateAction::Delete(retry.clone()), None).is_err());
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, "restored").unwrap();
        note::save_template("Beta", "other").unwrap();
        assert!(retry.matches(active.as_ref()));
        let TemplateResult::ReviewExpired(refreshed) =
            execute_and_notify(TemplateAction::Delete(retry), Some("Beta"), &wake).unwrap()
        else {
            panic!("replacement must require another review")
        };
        assert!(poll_wake(&wake).is_pending());
        assert_eq!(refreshed.unwrap().draft, DraftChange::Preserve);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "restored");
        let retry = issue(&note::get_template("Alpha").unwrap());
        let TemplateResult::Deleted { name, refreshed } =
            execute_and_notify(TemplateAction::Delete(retry.clone()), Some("Beta"), &wake).unwrap()
        else {
            panic!("expected deletion")
        };
        assert_eq!(poll_wake(&wake), std::task::Poll::Ready(true));
        assert_eq!(name, "Alpha");
        assert!(!path.exists());
        assert_eq!(refreshed.unwrap().draft, DraftChange::Preserve);
        std::fs::write(&path, "new").unwrap();
        let retry = issue("new");
        owner.retire();
        assert!(execute(TemplateAction::Delete(retry), None).is_err());
        assert!(path.exists());
    }
}
