//! Native destination selection and checked PDF publication for the current print scene.
use super::*;
use multi_launcher::notes_markdown::{
    print_layout::{
        PdfDestinationReview, PdfTargetKind, pdf::encode_pdf, publish_pdf, review_pdf_destination,
    },
    publication::ensure_extension,
};

#[derive(Default)]
pub(super) struct Output {
    phase: Phase,
    status: Option<String>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Choosing,
    Replace(Box<ReviewedOutput>),
    Publishing,
}

struct ReviewedOutput {
    ticket: OutputTicket,
    review: PdfDestinationReview,
}

impl Output {
    pub(super) fn reviewing(&self) -> bool {
        matches!(self.phase, Phase::Replace(_))
    }

    pub(super) fn cancel_review(&mut self) -> bool {
        if !self.reviewing() {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }

    pub(super) fn idle(&self) -> bool {
        matches!(self.phase, Phase::Idle)
    }

    pub(super) fn invalidate(&mut self) {
        if matches!(self.phase, Phase::Replace(_)) {
            self.phase = Phase::Idle;
        }
        self.status = None;
    }

    pub(super) fn retire_stale_review(&mut self) {
        if matches!(&self.phase, Phase::Replace(reviewed) if !reviewed.ticket.current()) {
            self.invalidate();
            self.status = Some("The print preview changed. Choose Save PDF again.".into());
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use multi_launcher::notes_markdown::print_layout::{
        PdfPublishError, PdfTargetKind, PrintSettings, paginate, pdf::encode_pdf, publish_pdf,
        review_pdf_destination,
    };

    #[test]
    fn save_pdf_publishes_new_output_and_refuses_a_changed_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("document.pdf");
        let scene = paginate(
            "# Unsaved draft",
            &PrintSettings::default(),
            "2026-12-04",
            || false,
        )
        .unwrap();
        let bytes = encode_pdf(&scene, || false).unwrap();
        let review = review_pdf_destination(&destination, None).unwrap();
        assert_eq!(review.kind(), PdfTargetKind::New);
        publish_pdf(review.authorize(), &bytes, || false, || true).unwrap();
        assert!(std::fs::read(&destination).unwrap().starts_with(b"%PDF-"));

        let review = review_pdf_destination(&destination, None).unwrap();
        assert_eq!(review.kind(), PdfTargetKind::Replace);
        std::fs::write(&destination, b"changed after review").unwrap();
        assert!(matches!(
            publish_pdf(review.authorize(), &bytes, || false, || true),
            Err(PdfPublishError::Stale)
        ));
        assert_eq!(std::fs::read(destination).unwrap(), b"changed after review");
    }
}

impl PrintPreview {
    fn choose_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ticket) = self.output_ticket(window, cx) else {
            return;
        };
        let Some(permit) = ticket.admission.admit() else {
            return;
        };
        let name = ticket
            .source_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("document");
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter("PDF (*.pdf)", &["pdf"])
            .set_file_name(format!("{name}.pdf"));
        self.pdf.phase = Phase::Choosing;
        self.pdf.status = None;
        let review = cx.background_executor().spawn(async move {
            let _permit = permit;
            let result = (|| {
                if !ticket.current()
                    || current_foreground_identity() != Some(ticket.native.identity)
                {
                    return Ok(None);
                }
                let Some(path) = picker.save_file() else {
                    return Ok(None);
                };
                if !ticket.current() {
                    return Err("The print preview changed. Choose Save PDF again.".into());
                }
                review_pdf_destination(&ensure_extension(path, "pdf"), ticket.active_path())
                    .map(Some)
                    .map_err(|error| error.to_string())
            })();
            (ticket, result)
        });
        cx.spawn(async move |preview, cx| {
            let (ticket, result) = review.await;
            let _ = preview.update(cx, |view, cx| {
                view.pdf.phase = Phase::Idle;
                match result {
                    Ok(Some(review)) if ticket.current() => {
                        let target = ReviewedOutput { ticket, review };
                        if target.review.kind() == PdfTargetKind::Replace {
                            view.pdf.phase = Phase::Replace(Box::new(target));
                            view.review_focus_pending = true;
                        } else {
                            view.publish_pdf(target, cx);
                        }
                    }
                    Ok(Some(_)) => {
                        view.pdf.status =
                            Some("The print preview changed. Choose Save PDF again.".into())
                    }
                    Ok(None) => {}
                    Err(error) => view.pdf.status = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_pdf_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !window.is_window_active() || window.has_active_dialog(cx) {
            return;
        }
        let Phase::Replace(reviewed) = &self.pdf.phase else {
            return;
        };
        if checked_native_window(window).ok().flatten() != Some(reviewed.ticket.native)
            || current_foreground_identity() != Some(reviewed.ticket.native.identity)
        {
            return;
        }
        let Phase::Replace(reviewed) = std::mem::take(&mut self.pdf.phase) else {
            return;
        };
        self.focus.focus(window, cx);
        self.publish_pdf(*reviewed, cx);
        cx.notify();
    }

    fn publish_pdf(&mut self, reviewed: ReviewedOutput, cx: &mut Context<Self>) {
        let ReviewedOutput { ticket, review } = reviewed;
        if !ticket.current() {
            self.pdf.status = Some("The print preview changed. Choose Save PDF again.".into());
            return;
        }
        let Some(permit) = ticket.admission.admit() else {
            return;
        };
        self.pdf.phase = Phase::Publishing;
        let path = review.path();
        let job = cx.background_executor().spawn(async move {
            let _permit = permit;
            let bytes = encode_pdf(&ticket.scene, || !ticket.current())
                .map_err(|error| error.to_string())?;
            let outcome = publish_pdf(
                review.authorize(),
                &bytes,
                || !ticket.current(),
                || ticket.current(),
            )
            .map_err(|error| error.to_string())?;
            Ok::<_, String>(if let Some(backup) = outcome.backup_retained {
                format!(
                    "Saved PDF to {}. The previous PDF remains at {}.",
                    path.display(),
                    backup.display()
                )
            } else {
                format!("Saved PDF to {}.", path.display())
            })
        });
        cx.spawn(async move |preview, cx| {
            let result = job.await;
            let _ = preview.update(cx, |view, cx| {
                view.pdf.phase = Phase::Idle;
                view.pdf.status = Some(match result {
                    Ok(message) | Err(message) => message,
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_pdf_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let review = match &self.pdf.phase {
            Phase::Replace(reviewed) if reviewed.ticket.current() => Some(reviewed.review.path()),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Button::new("note-print-save-pdf")
                    .label(match &self.pdf.phase {
                        Phase::Choosing => "Choosing PDF…",
                        Phase::Publishing => "Saving PDF…",
                        _ => "Save PDF…",
                    })
                    .disabled(
                        !cfg!(windows)
                            || self.waiting
                            || self.page.is_none()
                            || !self.output_idle(),
                    )
                    .on_click(cx.listener(|view, _, window, cx| view.choose_pdf(window, cx))),
            )
            .children(review.map(|path| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new(format!("Replace {}?", path.display())))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("note-print-replace-pdf")
                                    .label("Replace PDF")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.confirm_pdf_replace(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("note-print-cancel-pdf-replace")
                                    .label("Cancel")
                                    .track_focus(&self.review_cancel_focus)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        if view.pdf.cancel_review() {
                                            view.focus.focus(window, cx);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            }))
            .children(self.pdf.status.clone().map(Label::new))
    }
}
