use super::*;
use std::ops::Range;

struct LinkForm {
    editor: WeakEntity<NoteEditor>,
    mount: utility_mount::MountReceipt,
    revision: u64,
    source: SharedString,
    range: Range<usize>,
    text: Entity<InputState>,
    url: Option<Entity<InputState>>,
    error: Option<String>,
    _text_subscription: Subscription,
}

impl NoteEditor {
    pub(super) fn open_link_form(
        &mut self,
        source: SharedString,
        range: Range<usize>,
        new_note: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.markdown_menu_available() || !self.current(window, cx) {
            return;
        }
        let input = self.body.read(cx);
        if input.value() != source || input.selected_range() != range {
            return;
        }
        let Some(selected) = source.get(range.clone()) else {
            return;
        };
        let text = cx.new(|cx| {
            InputState::new(window, cx).default_value(if new_note { "" } else { selected })
        });
        let url = (!new_note).then(|| cx.new(|cx| InputState::new(window, cx)));
        let editor = cx.weak_entity();
        let form = cx.new(|cx| {
            let text_subscription =
                cx.subscribe(&text, |form: &mut LinkForm, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        form.error = None;
                        cx.notify();
                    }
                });
            LinkForm {
                editor,
                mount: self.mount.clone(),
                revision: self.link_revision.load(Ordering::Acquire),
                source,
                range,
                text,
                url,
                error: None,
                _text_subscription: text_subscription,
            }
        });
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(if new_note {
                    "Link new note"
                } else {
                    "Insert Link"
                })
                .overlay_closable(false)
                .child(form.clone())
        });
    }
}

impl LinkForm {
    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || !window.has_active_dialog(cx) {
            return;
        }
        let Some(editor) = self.editor.upgrade() else {
            return;
        };
        let view = editor.read(cx);
        let body = view.body.clone();
        let input = body.read(cx);
        if !view.markdown_menu_available()
            || !self.mount.matches(&view.mount)
            || !self.mount.is_current()
            || view.host.window_id() != window.window_handle().window_id()
            || view.link_revision.load(Ordering::Acquire) != self.revision
            || input.value() != self.source
            || input.selected_range() != self.range
        {
            self.error =
                Some("The note, editor, or selection changed. Close and reopen this form.".into());
            cx.notify();
            return;
        }
        let source_slug = view.note.slug.clone();
        let admission = view.admission.clone();
        let Some(_permit) = admission.admit() else {
            return;
        };
        if body.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        }) {
            return;
        }
        let label = self.text.read(cx).value();
        let prepared = if let Some(url) = &self.url {
            let url = url.read(cx).value();
            let label = if label.is_empty() {
                &self.source[self.range.clone()]
            } else {
                label.as_str()
            };
            PreparedMarkdownEdit::prepare(
                &self.source,
                self.range.clone(),
                format!("[{label}]({url})"),
            )
            .map(Some)
            .map_err(|error| error.to_string())
        } else {
            prepare_new_note_link(
                &self.source,
                self.range.clone(),
                &source_slug,
                label.trim(),
                || !admission.is_fenced(),
            )
        };
        let edit = match prepared {
            Ok(None) => {
                window.close_dialog(cx);
                return;
            }
            Ok(Some(edit)) => edit,
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        window.close_dialog(cx);
        editor.update(cx, |view, cx| {
            if !view.current(window, cx) {
                return;
            }
            body.update(cx, |input, cx| {
                if input.value().as_str() == edit.expected_source()
                    && input.marked_text_range(window, cx).is_none()
                {
                    input.set_selected_range_with_direction(edit.range(), false, cx);
                    input.replace(edit.replacement().to_owned(), window, cx);
                }
            });
        });
    }
}

impl Render for LinkForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_note = self.url.is_none();
        let empty = self.text.read(cx).value().trim().is_empty();
        let text_label = if new_note {
            "New note name"
        } else {
            "Link text"
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new(if new_note { text_label } else { "Text:" }))
            .child(Input::new(&self.text).aria_label(text_label))
            .when_some(self.url.as_ref(), |form, url| {
                form.child(Label::new("URL:"))
                    .child(Input::new(url).aria_label("Link URL"))
            })
            .when(new_note && empty, |form| {
                form.child(Label::new("Name is required"))
            })
            .children(self.error.as_ref().map(|error| Label::new(error.clone())))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("note-insert-link-submit")
                            .label(if new_note { "Link" } else { "Insert" })
                            .disabled(new_note && empty)
                            .on_click(cx.listener(|form, _, window, cx| form.submit(window, cx))),
                    )
                    .child(
                        Button::new("note-insert-link-cancel")
                            .label("Cancel")
                            .on_click(|_, window, app| window.close_dialog(app)),
                    ),
            )
    }
}

fn prepare_new_note_link(
    source: &str,
    range: Range<usize>,
    source_slug: &str,
    name: &str,
    is_current: impl Fn() -> bool,
) -> Result<Option<PreparedMarkdownEdit>, String> {
    use multi_launcher::common::slug::slugify;
    use note::{NoteTarget, QuickNoteWrite};

    if name.is_empty() {
        return Err("Name is required.".into());
    }
    let (slug, target, create) = match note::resolve_note_query(name) {
        NoteTarget::Resolved(slug) => {
            let title = note::load_notes()
                .ok()
                .and_then(|notes| notes.into_iter().find(|note| note.slug == slug))
                .map(|note| note.title)
                .unwrap_or_else(|| slug.clone());
            (slug, title, false)
        }
        NoteTarget::Ambiguous(slugs) => {
            let slug = slugs.into_iter().next().ok_or("No matching note.")?;
            (slug.clone(), slug, false)
        }
        NoteTarget::Broken => {
            let slug = slugify(name);
            (slug.clone(), slug, true)
        }
    };
    if slug == source_slug {
        return Ok(None);
    }
    let prepare = |target: &str| {
        PreparedMarkdownEdit::prepare(source, range.clone(), format!("[[{target}]]"))
            .map_err(|error| error.to_string())
    };
    let mut edit = prepare(&target)?;
    if !create {
        return Ok(Some(edit));
    }
    let mut draft = note::prepare_new_note(&slug, None, chrono::Local::now()).into_draft();
    draft.title = name.to_owned();
    let result = note::write_plain_new_note_if_with_reservation(
        &draft,
        "",
        is_current,
        |reserved_slug, _| {
            edit = prepare(reserved_slug).map_err(anyhow::Error::msg)?;
            Ok(())
        },
    )
    .map_err(|error| format!("Failed to create note while linking: {error}"))?;
    if let QuickNoteWrite::Committed { cache_error, .. } = result {
        tracing::warn!(%cache_error, "linked note committed before cache publication");
    }
    Ok(Some(edit))
}
