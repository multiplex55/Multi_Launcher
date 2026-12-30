//! Render bounded Mermaid previews off the UI thread. Fence offsets always
//! refer to the untouched note, never its link/task/section projection.
use super::*;
use crate::gpui_frontend::markdown_studio::fence::{Fence, Origin};
use multi_launcher::{
    diagram::{DiagramImageSnapshot, DiagramSession, SceneMetrics},
    notes_markdown::{
        MarkdownPreview, MarkdownPreviewStatus, MermaidFencePreview, MermaidFenceStatus,
    },
};

const MAX_PIXELS: u64 = 8 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Cards {
    running: bool,
    ready: Option<(SharedString, Result<Rendered, String>)>,
}

struct Rendered {
    preview: Arc<MarkdownPreview>,
    images: Vec<Result<Arc<RenderImage>, String>>,
}

fn render_card(
    fence: &MermaidFencePreview,
    remaining: &mut u64,
) -> Result<Arc<RenderImage>, String> {
    match fence.status() {
        MermaidFenceStatus::Current => {}
        MermaidFenceStatus::Invalid(error) | MermaidFenceStatus::Unsupported(error) => {
            return Err(error.to_string());
        }
        MermaidFenceStatus::Unclosed => return Err("The Mermaid fence is not closed.".into()),
        MermaidFenceStatus::PreviewEncodingFailed(message) => return Err(message.clone()),
        status => return Err(format!("Mermaid preview limit reached ({status:?}).")),
    }
    const LIMIT: &str = "Mermaid previews exceed the 8-megapixel cache limit.";
    if *remaining == 0 {
        return Err(LIMIT.into());
    }
    let mut session = DiagramSession::new();
    session
        .replace_source(fence.raw_source())
        .map_err(|error| error.to_string())?;
    let snapshot = DiagramImageSnapshot::capture(&session, SceneMetrics::default())
        .map_err(|error| error.to_string())?;
    let png = snapshot.encode_png(1.).map_err(|error| error.to_string())?;
    let (width, height) = png
        .dimensions()
        .ok_or("Diagram preview has no dimensions.")?;
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > *remaining {
        return Err(LIMIT.into());
    }
    let rgba = image::load_from_memory(png.bytes())
        .map_err(|error| error.to_string())?
        .to_rgba8();
    let bgra = crate::gpui_frontend::screenshot_editor::bgra_for_render_image(&rgba)
        .ok_or("Could not display this Mermaid preview.")?;
    *remaining -= pixels;
    Ok(Arc::new(RenderImage::new(vec![image_025::Frame::new(
        bgra,
    )])))
}

fn analyze(source: &str) -> Result<Rendered, String> {
    let preview = Arc::new(MarkdownPreview::analyze(source).map_err(|error| error.to_string())?);
    let mut remaining = MAX_PIXELS;
    let images = preview
        .mermaid_fences()
        .iter()
        .map(|fence| render_card(fence, &mut remaining))
        .collect();
    Ok(Rendered { preview, images })
}

fn visible(fence: &MermaidFencePreview, hidden: &[std::ops::Range<usize>]) -> bool {
    let range = fence.full_range();
    !hidden
        .iter()
        .any(|body| body.start < range.end && range.start < body.end)
}

fn current_source(open: bool, revision: u64, source: &str, fence: &Fence) -> bool {
    open && revision == fence.revision && source == fence.preview.source()
}

impl NoteEditor {
    fn hidden_diagram_sections(&self) -> Vec<std::ops::Range<usize>> {
        if !self.settings.collapsible_sections_enabled {
            return Vec::new();
        }
        self.sections
            .entries()
            .iter()
            .filter(|section| self.sections.is_collapsed(&self.note.slug, section))
            .map(|section| section.body_byte_range.clone())
            .collect()
    }

    pub(super) fn note_diagram_cards(
        &mut self,
        ready: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !ready || self.preview_source != self.body.read(cx).value() {
            return None;
        }
        let source = self.preview_source.clone();
        if self
            .diagram_cards
            .ready
            .as_ref()
            .is_none_or(|(previous, _)| *previous != source)
        {
            self.diagram_cards.ready = None;
            if !self.diagram_cards.running {
                self.diagram_cards.running = true;
                let background = cx.background_executor().clone();
                cx.spawn(async move |editor, cx| {
                    let (source, result) = background
                        .spawn(async move {
                            let result = analyze(source.as_str());
                            (source, result)
                        })
                        .await;
                    let _ = editor.update(cx, |editor, cx| {
                        editor.diagram_cards.running = false;
                        if editor.open && editor.preview_source == source {
                            editor.diagram_cards.ready = Some((source, result));
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            return None;
        }
        let (_, result) = self.diagram_cards.ready.as_ref()?;
        let rendered = match result {
            Ok(rendered) => rendered,
            Err(error) => {
                return Some(
                    Label::new(format!("Mermaid cards are unavailable: {error}"))
                        .into_any_element(),
                );
            }
        };
        let hidden = self.hidden_diagram_sections();
        let mut cards = div()
            .id("note-mermaid-cards")
            .flex()
            .flex_col()
            .w_full()
            .gap_2();
        let mut any = false;
        if let MarkdownPreviewStatus::LimitExceeded(limit) = rendered.preview.status() {
            cards = cards.child(
                Label::new(format!(
                    "Mermaid cards are limited ({limit:?}). Note source is unchanged."
                ))
                .id("note-mermaid-limit"),
            );
            any = true;
        }
        let mut heading = false;
        for (index, fence) in rendered.preview.mermaid_fences().iter().enumerate() {
            if !visible(fence, &hidden) {
                continue;
            }
            if !heading {
                cards = cards.child(Label::new("Mermaid diagrams").id("note-mermaid-heading"));
                heading = true;
                any = true;
            }
            let image = match &rendered.images[index] {
                Ok(image) => gpui::img(image.clone())
                    .w_full()
                    .h(px(220.))
                    .into_any_element(),
                Err(error) => Label::new(error.clone())
                    .id("note-mermaid-error")
                    .into_any_element(),
            };
            let receipt = Fence {
                revision: self.find.model.content_revision(),
                path: Some(self.note.path.clone()),
                preview: rendered.preview.clone(),
                index,
            };
            let mount = self.mount.clone();
            let epoch = self.presentation_epoch;
            let slug = self.note.slug.clone();
            cards = cards.child(
                div()
                    .id(("note-mermaid-card", index))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .border_1()
                    .border_color(cx.theme().border)
                    .p_2()
                    .child(
                        Label::new(format!("Mermaid block {}", index + 1)).id("note-mermaid-title"),
                    )
                    .child(
                        Button::new(("note-open-diagram", index))
                            .label("Open in Diagram")
                            .disabled(
                                self.pending || self.transition_pending || self.decision.is_some(),
                            )
                            .on_click(cx.listener(move |note, _, window, cx| {
                                if !note.current(window, cx)
                                    || !matches!(
                                        note.mode,
                                        NoteViewMode::Preview | NoteViewMode::Split
                                    )
                                {
                                    return;
                                }
                                let Some(native) = note.native else {
                                    return;
                                };
                                let origin = Origin::from_note(
                                    cx.weak_entity(),
                                    slug.clone(),
                                    note.host,
                                    native,
                                    note.presentation == note_editor_host::Presentation::Popout,
                                    mount.clone(),
                                    epoch,
                                    receipt.clone(),
                                );
                                if !note.note_fence_current(&origin, &slug, cx) {
                                    return;
                                }
                                let root = note.root.clone();
                                window.defer(cx, move |window, app| {
                                    let _ = root.update(app, |root, cx| {
                                        root.open_markdown_diagram(origin, window, cx)
                                    });
                                });
                            })),
                    )
                    .child(image)
                    .child(
                        Label::new(format!("{} bytes of source", fence.raw_source().len()))
                            .id("note-mermaid-size"),
                    ),
            );
        }
        any.then(|| cards.into_any_element())
    }

    pub(in crate::gpui_frontend) fn report_diagram_error(
        &mut self,
        error: String,
        cx: &mut Context<Self>,
    ) {
        self.message = Some(error);
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn note_fence_current(
        &self,
        origin: &Origin,
        slug: &str,
        cx: &App,
    ) -> bool {
        let body = self.body.read(cx);
        current_source(
            self.open,
            self.find.model.content_revision(),
            body.value().as_str(),
            &origin.fence,
        ) && self.mount.is_current()
            && self.mount.matches(&origin.mount)
            && self.host == origin.host
            && self.native == Some(origin.native)
            && self.presentation_epoch == origin.epoch
            && self.note.slug == slug
            && origin.fence.path.as_ref() == Some(&self.note.path)
            && !self.admission.is_fenced()
            && !self.transition_pending
            && !self.pending
            && self.decision.is_none()
            && !body.has_active_composition()
            && origin
                .fence
                .preview
                .mermaid_fences()
                .get(origin.fence.index)
                .is_some_and(|fence| visible(fence, &self.hidden_diagram_sections()))
    }

    pub(in crate::gpui_frontend) fn apply_note_diagram(
        &mut self,
        origin: &Origin,
        slug: &str,
        source: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        if !self.note_fence_current(origin, slug, cx)
            || window.window_handle() != origin.host
            || checked_native_window(window).ok().flatten() != Some(origin.native)
            || window.has_active_dialog(cx)
        {
            return Err("The original Note or Mermaid block changed or is unavailable.".into());
        }
        let edit = origin
            .fence
            .prepare(source)
            .map_err(|error| error.to_string())?;
        let applied = edit
            .apply(self.body.read(cx).value().as_str())
            .map_err(|error| error.to_string())?;
        if applied.source == origin.fence.preview.source() {
            return Ok(false);
        }
        // Preview mode routes Undo/Redo through the same tagged source history as Find.
        let changed = self.body.update(cx, |body, cx| {
            body.replace_tagged_range_at_caret(
                edit.range(),
                edit.replacement(),
                applied.selection.end,
                &self.find.replacement_history,
                window,
                cx,
            )
        });
        if !changed {
            return Err("The original Note cannot accept this edit.".into());
        }
        self.message = Some("Diagram source applied to its Mermaid block.".into());
        cx.notify();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::base::input::EditHistoryTag;

    const SOURCE: &str = "# Hidden\n\n```mermaid\nflowchart TD\nA --> B\n```\n\n# Visible 文\n\n```mermaid\nflowchart TD\nA --> B\n```\n";

    fn second() -> Fence {
        Fence {
            revision: 4,
            path: None,
            preview: Arc::new(MarkdownPreview::analyze(SOURCE).unwrap()),
            index: 1,
        }
    }

    #[::core::prelude::v1::test]
    fn folded_note_fences_keep_exact_source_indices_and_reject_closed_or_stale_origins() {
        let receipt = second();
        let fences = receipt.preview.mermaid_fences();
        assert_eq!(fences[0].raw_source(), fences[1].raw_source());
        let hidden = [SOURCE.find("\n").unwrap()..SOURCE.find("# Visible").unwrap()];
        assert!(!visible(&fences[0], &hidden));
        assert!(visible(&fences[1], &hidden));
        assert!(current_source(true, 4, SOURCE, &receipt));
        assert!(!current_source(false, 4, SOURCE, &receipt));
        assert!(!current_source(true, 5, SOURCE, &receipt));
        assert!(!current_source(true, 4, "changed", &receipt));
    }

    struct Editor(Entity<TextareaState>);
    impl Render for Editor {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().child(Textarea::new(&self.0))
        }
    }

    #[::core::prelude::v1::test]
    fn note_diagram_return_changes_second_identical_fence_in_one_preview_undo() {
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let handle = app.open_window(gpui::size(px(600.), px(400.)), |window, cx| {
            Editor(cx.new(|cx| TextareaState::new(window, cx).default_value(SOURCE)))
        });
        handle
            .update(&mut app, |editor, window, cx| {
                let edit = second().prepare("flowchart TD\nC --> D").unwrap();
                let expected = format!(
                    "{}C --> D\n```\n",
                    &SOURCE[..SOURCE.rfind("A --> B").unwrap()]
                );
                let tag = EditHistoryTag::default();
                editor.0.update(cx, |body, cx| {
                    let caret = edit.apply(SOURCE).unwrap().selection.end;
                    assert!(body.replace_tagged_range_at_caret(
                        edit.range(),
                        edit.replacement(),
                        caret,
                        &tag,
                        window,
                        cx
                    ));
                    assert_eq!(body.value().as_str(), expected);
                    assert!(body.replay_tagged_edit(true, &tag, window, cx));
                    assert_eq!(body.value().as_str(), SOURCE);
                    assert!(!body.replay_tagged_edit(true, &tag, window, cx));
                    assert!(body.replay_tagged_edit(false, &tag, window, cx));
                    assert_eq!(body.value().as_str(), expected);
                });
            })
            .unwrap();
    }

    #[::core::prelude::v1::test]
    fn failed_note_card_does_not_suppress_valid_siblings_or_bypass_pixel_limit() {
        let source = format!("{SOURCE}\n```mermaid\nflowchart TD\nA --> B\n");
        let rendered = analyze(&source).unwrap();
        assert!(
            rendered.images[0].is_ok(),
            "{:?}",
            rendered.images[0].as_ref().err()
        );
        assert!(rendered.images[2].is_err());
        let mut budget = 0;
        assert!(render_card(&rendered.preview.mermaid_fences()[0], &mut budget).is_err());
    }
}
