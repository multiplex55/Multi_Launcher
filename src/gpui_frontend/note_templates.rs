use super::*;
use gpui_kit::base::Selectable as _;
use multi_launcher::plugins::note;

#[derive(Clone)]
pub(super) struct Origin {
    pub(super) native: NativeWindow,
    pub(super) visibility: RootVisibility,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) admission: Arc<RestartAdmission>,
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

enum TemplateAction {
    Refresh,
    Save { name: String, content: String },
    Open(String),
    Delete(String),
}

enum TemplateResult {
    List(Vec<String>),
    Saved { names: Vec<String>, name: String },
    Opened,
    Deleted { names: Vec<String>, name: String },
}

struct Templates {
    name: Entity<InputState>,
    content: Entity<TextareaState>,
    names: Vec<String>,
    selected: Option<String>,
    pending: bool,
    error: Option<String>,
    origin: Origin,
}

pub(super) fn open<T: 'static>(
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
    let view = cx.new(|_| Templates {
        name,
        content,
        names: Vec::new(),
        selected: None,
        pending: false,
        error: None,
        origin,
    });
    view.update(cx, |view, cx| view.refresh(window, cx));
    focus.focus(window, cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let pending = view.read(cx).pending;
        dialog
            .title("Note Templates")
            .overlay_closable(false)
            .close_button(!pending)
            .keyboard(!pending)
            .child(view.clone())
    });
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
        if self.pending || !window.is_window_active() || !window.has_active_dialog(cx) {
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
        let target = cx.weak_entity();
        window.open_dialog(cx, move |dialog, _, _| {
            let target = target.clone();
            let reviewed = name.clone();
            dialog
                .title("Delete Template?")
                .overlay_closable(false)
                .child(Label::new(format!("Delete template '{name}'?")))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            Button::new("note-template-delete-confirm")
                                .label("Delete")
                                .danger()
                                .on_click(move |_, window, app| {
                                    let _ = target.update(app, |view, cx| {
                                        if view.names.contains(&reviewed) {
                                            view.run(
                                                TemplateAction::Delete(reviewed.clone()),
                                                window,
                                                cx,
                                            );
                                        }
                                    });
                                    window.close_dialog(app);
                                }),
                        )
                        .child(
                            Button::new("note-template-delete-cancel")
                                .label("Cancel")
                                .on_click(|_, window, app| window.close_dialog(app)),
                        ),
                )
        });
    }

    fn run(&mut self, action: TemplateAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let revision = self
            .origin
            .visibility
            .request_revision
            .load(Ordering::Acquire);
        let needs_authority = !matches!(action, TemplateAction::Refresh);
        let permit = if needs_authority {
            if !window.is_window_active()
                || !window.has_active_dialog(cx)
                || !self.origin.current(revision)
            {
                return;
            }
            let Some(permit) = self.origin.admission.admit() else {
                return;
            };
            Some(permit)
        } else {
            None
        };
        self.pending = true;
        self.error = None;
        let origin = self.origin.clone();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            anyhow::ensure!(
                !needs_authority || origin.current(revision),
                "The template editor is no longer active."
            );
            let result = match action {
                TemplateAction::Refresh => {
                    note::reload_templates()?;
                    TemplateResult::List(note::list_templates()?)
                }
                TemplateAction::Save { name, content } => {
                    note::save_template(&name, &content)?;
                    TemplateResult::Saved {
                        names: note::list_templates()?,
                        name,
                    }
                }
                TemplateAction::Open(name) => {
                    let path = note::template_path(&name)?;
                    open::that(path)?;
                    TemplateResult::Opened
                }
                TemplateAction::Delete(name) => {
                    note::delete_template(&name)?;
                    TemplateResult::Deleted {
                        names: note::list_templates()?,
                        name,
                    }
                }
            };
            anyhow::Ok(result)
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = weak.update(app, |view, cx| {
                    view.pending = false;
                    match result {
                        Ok(TemplateResult::List(names)) => view.names = names,
                        Ok(TemplateResult::Saved { names, name }) => {
                            view.names = names;
                            view.selected = Some(name);
                        }
                        Ok(TemplateResult::Opened) => {}
                        Ok(TemplateResult::Deleted { names, name }) => {
                            view.names = names;
                            if view.selected.as_ref() == Some(&name) {
                                view.clear(window, cx);
                            }
                        }
                        Err(error) => view.error = Some(format!("{error:#}")),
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
            .overflow_y_scroll();
        for name in &self.names {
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
                        Button::new(SharedString::from(format!("note-template-select-{name}")))
                            .label(name.clone())
                            .small()
                            .selected(self.selected.as_ref() == Some(name))
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.select(target.clone(), window, cx)
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("note-template-open-{name}")))
                            .label("Open")
                            .small()
                            .accessibility_label(format!("Open {name}"))
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.names.contains(&open_name) {
                                    view.run(TemplateAction::Open(open_name.clone()), window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new(SharedString::from(format!("note-template-delete-{name}")))
                            .label("Delete")
                            .small()
                            .accessibility_label(format!("Delete {name}"))
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.review_delete(delete_name.clone(), window, cx)
                            })),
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
                Input::new(&self.name)
                    .aria_label("Template name")
                    .disabled(self.pending),
            )
            .child(Label::new("Content"))
            .child(
                Textarea::new(&self.content)
                    .aria_label("Template content")
                    .disabled(self.pending),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(
                        Button::new("note-template-save")
                            .label("Save Template")
                            .small()
                            .primary()
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    )
                    .child(
                        Button::new("note-template-clear")
                            .label("Clear")
                            .small()
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, window, cx| view.clear(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Templates {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                        Button::new("note-template-new")
                            .label("New Template")
                            .small()
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, window, cx| view.clear(window, cx))),
                    )
                    .child(
                        Button::new("note-template-refresh")
                            .label("Refresh")
                            .small()
                            .disabled(self.pending)
                            .on_click(cx.listener(|view, _, window, cx| view.refresh(window, cx))),
                    ),
            )
            .child(div().flex().gap_3().child(list).child(editor))
            .children(self.error.as_ref().map(|error| Label::new(error.clone())))
    }
}
