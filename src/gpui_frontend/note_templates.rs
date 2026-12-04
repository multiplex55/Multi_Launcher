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
    view.update(cx, |view, cx| view.refresh(cx));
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

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.run(None, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !window.is_window_active() || !window.has_active_dialog(cx) {
            return;
        }
        let name = self.name.read(cx).value().to_string();
        let content = self.content.read(cx).value().to_string();
        match note::validate_template_name(&name) {
            Ok(name) => self.run(Some((name.to_owned(), content)), cx),
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn run(&mut self, save: Option<(String, String)>, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let revision = self
            .origin
            .visibility
            .request_revision
            .load(Ordering::Acquire);
        let permit = if save.is_some() {
            if !self.origin.current(revision) {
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
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let saved = if let Some((name, content)) = save {
                anyhow::ensure!(
                    origin.current(revision),
                    "The template editor is no longer active."
                );
                note::save_template(&name, &content)?;
                Some(name)
            } else {
                note::reload_templates()?;
                None
            };
            anyhow::Ok((note::list_templates()?, saved))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.pending = false;
                match result {
                    Ok((names, saved)) => {
                        view.names = names;
                        if saved.is_some() {
                            view.selected = saved;
                        }
                    }
                    Err(error) => view.error = Some(format!("{error:#}")),
                }
                cx.notify();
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
            rows = rows.child(
                Button::new(SharedString::from(format!("note-template-{name}")))
                    .label(name.clone())
                    .small()
                    .selected(self.selected.as_ref() == Some(name))
                    .disabled(self.pending)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select(target.clone(), window, cx)
                    })),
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
                            .on_click(cx.listener(|view, _, _, cx| view.refresh(cx))),
                    ),
            )
            .child(div().flex().gap_3().child(list).child(editor))
            .children(self.error.as_ref().map(|error| Label::new(error.clone())))
    }
}
