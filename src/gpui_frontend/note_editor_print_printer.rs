//! Native printer selection, layout review and explicit GPUI submission.
use super::*;
use gpui_kit::component::notification::{Notification, NotificationDelivery};
use multi_launcher::notes_markdown::print_layout::printer::{
    PreparedPrint, PrintScale, PrinterError, dialog::choose_printer, prepare_print,
};
use std::sync::atomic::AtomicBool;

pub(super) struct Output {
    phase: Phase,
    scale: PrintScale,
    status: Option<String>,
}

impl Default for Output {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            scale: PrintScale::Fit,
            status: None,
        }
    }
}

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Preparing,
    Review(Box<PendingPrint>),
    Submitting(Arc<AtomicBool>),
}

struct PendingPrint {
    ticket: OutputTicket,
    printer: PreparedPrint,
    label: Option<String>,
}

impl Output {
    pub(super) fn reviewing(&self) -> bool {
        matches!(self.phase, Phase::Review(_))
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
        match &self.phase {
            Phase::Review(_) => self.phase = Phase::Idle,
            Phase::Submitting(cancel) => cancel.store(true, Ordering::Release),
            _ => {}
        }
        self.status = None;
    }

    pub(super) fn retire_stale_review(&mut self) {
        if matches!(&self.phase, Phase::Review(job) if !job.ticket.current()) {
            self.invalidate();
            self.status = Some("The print preview changed. Choose a printer again.".into());
        }
    }
}

impl PrintPreview {
    fn choose_printer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ticket) = self.output_ticket(window, cx) else {
            return;
        };
        let Some(permit) = ticket.admission.admit() else {
            return;
        };
        let Some(page) = self.page.as_ref().map(|visible| visible.page + 1) else {
            return;
        };
        let mode = self.printer.scale;
        self.printer.phase = Phase::Preparing;
        self.printer.status = None;
        // PrintDlgExW pumps native messages on the HWND's STA. Enter it from a
        // foreground task before borrowing the app or any entity.
        cx.spawn(async move |view, cx| {
            let result = if ticket.current()
                && current_foreground_identity() == Some(ticket.native.identity)
            {
                choose_printer(
                    Some(ticket.native.identity.hwnd),
                    ticket.scene.pages.len(),
                    page,
                )
            } else {
                Ok(None)
            };
            let _ = view.update(cx, |preview, cx| {
                preview.printer.phase = Phase::Idle;
                match result {
                    Ok(Some(choice)) if ticket.current() => {
                        preview.printer.phase = Phase::Preparing;
                        let job = cx.background_executor().spawn(async move {
                            let _permit = permit;
                            let printer =
                                prepare_print(choice.dc, ticket.scene.clone(), choice.pages, mode)
                                    .map_err(|error| error.to_string())?;
                            Ok::<_, String>(PendingPrint {
                                ticket,
                                printer,
                                label: choice.device_label,
                            })
                        });
                        cx.spawn(async move |view, cx| {
                            let result = job.await;
                            let _ =
                                view.update(cx, |preview, cx| {
                                    preview.printer.phase = Phase::Idle;
                                    match result {
                                        Ok(job) if job.ticket.current() => {
                                            preview.printer.phase = Phase::Review(Box::new(job));
                                            preview.review_focus_pending = true;
                                        }
                                        Ok(_) => preview.printer.status = Some(
                                            "The print preview changed. Choose a printer again."
                                                .into(),
                                        ),
                                        Err(error) => preview.printer.status = Some(error),
                                    }
                                    cx.notify();
                                });
                        })
                        .detach();
                    }
                    Ok(_) => {}
                    Err(error) => preview.printer.status = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn submit_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Phase::Review(job) = &self.printer.phase else {
            return;
        };
        if !job.ticket.current()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || checked_native_window(window).ok().flatten() != Some(job.ticket.native)
            || current_foreground_identity() != Some(job.ticket.native.identity)
        {
            return;
        }
        let Some(permit) = job.ticket.admission.admit() else {
            return;
        };
        let Phase::Review(job) = std::mem::take(&mut self.printer.phase) else {
            return;
        };
        let PendingPrint {
            ticket, printer, ..
        } = *job;
        let launcher = self
            .owner
            .upgrade()
            .and_then(|note| note.read(cx).root.upgrade()?.read(cx).root_window);
        let cancel = Arc::new(AtomicBool::new(false));
        self.printer.phase = Phase::Submitting(cancel.clone());
        self.focus.focus(window, cx);
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let mut admitted = false;
            let result = printer.submit(
                "Multi Launcher Markdown",
                cancel,
                || ticket.current(),
                || {
                    admitted = ticket.current();
                    admitted
                },
            );
            (result, admitted)
        });
        cx.spawn(async move |view, cx| {
            let (result, admitted) = task.await;
            let message = match &result {
                Ok(job) => format!("Submitted print job {} to Windows.", job.job_id),
                Err(error) => error.to_string(),
            };
            let shown = view.update(cx, |preview, cx| {
                let registered = preview.owner.upgrade().is_some_and(|note| {
                    note.read(cx)
                        .print_preview
                        .as_ref()
                        .is_some_and(|host| host.view.entity_id() == cx.entity_id())
                });
                if !registered {
                    return false;
                }
                preview.printer.phase = Phase::Idle;
                preview.printer.status = Some(message.clone());
                cx.notify();
                true
            });
            if !matches!(shown, Ok(true))
                && let Some(launcher) = launcher
            {
                let notification = match result {
                    Ok(_) => Notification::success(message),
                    Err(PrinterError::Cancelled | PrinterError::Stale) => return,
                    Err(PrinterError::AbortFailed { .. }) => Notification::error(message),
                    Err(_) if admitted => Notification::error(message),
                    Err(_) => return,
                };
                let _ = launcher.update(cx, |_, window, app| {
                    window
                        .push_notification(notification.delivery(NotificationDelivery::InApp), app);
                });
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_printer_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let busy = !self.printer.idle();
        let review = match &self.printer.phase {
            Phase::Review(job) if job.ticket.current() => Some(job),
            _ => None,
        };
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(Label::new("Printer scaling"))
                    .children(
                        [
                            (
                                "note-print-fit-printer",
                                "Fit to printable area",
                                PrintScale::Fit,
                            ),
                            (
                                "note-print-actual-printer",
                                "Actual size",
                                PrintScale::ActualSize,
                            ),
                        ]
                        .into_iter()
                        .map(|(id, label, mode)| {
                            Button::new(id)
                                .label(label)
                                .selected(self.printer.scale == mode)
                                .disabled(busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.printer.scale = mode;
                                    cx.notify();
                                }))
                        }),
                    )
                    .child(
                        Button::new("note-print-choose-printer")
                            .label(match self.printer.phase {
                                Phase::Preparing => "Preparing printer…",
                                Phase::Submitting(_) => "Submitting print job…",
                                _ => "Choose Printer…",
                            })
                            .disabled(
                                busy || !self.pdf.idle() || self.waiting || self.page.is_none(),
                            )
                            .on_click(
                                cx.listener(|view, _, window, cx| view.choose_printer(window, cx)),
                            ),
                    ),
            )
            .children(review.map(|job| {
                let layout = job.printer.review();
                let pages = layout
                    .pages
                    .iter()
                    .map(|page| page.page.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let mismatched = layout
                    .pages
                    .iter()
                    .filter(|page| page.paper_mismatch)
                    .map(|page| page.page.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let clipped = layout
                    .pages
                    .iter()
                    .filter(|page| page.painted_clipped)
                    .map(|page| page.page.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let device = layout.device;
                let x_inches = |px| f64::from(px) / f64::from(device.dpi_x);
                let y_inches = |px| f64::from(px) / f64::from(device.dpi_y);
                let right = device
                    .physical_width_px
                    .saturating_sub(device.offset_x_px + device.printable_width_px);
                let bottom = device
                    .physical_height_px
                    .saturating_sub(device.offset_y_px + device.printable_height_px);
                let scale = layout
                    .pages
                    .iter()
                    .map(|page| page.fit_percent)
                    .fold((f64::INFINITY, 0.0_f64), |(min, max), scale| {
                        (min.min(scale), max.max(scale))
                    });
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new("Review print job"))
                    .child(Label::new(
                        job.label
                            .clone()
                            .unwrap_or_else(|| "Selected Windows printer".into()),
                    ))
                    .child(Label::new(format!("Pages {pages}")))
                    .child(Label::new(format!(
                        "Device paper {:.2} × {:.2} in, printable area {:.2} × {:.2} in",
                        x_inches(device.physical_width_px),
                        y_inches(device.physical_height_px),
                        x_inches(device.printable_width_px),
                        y_inches(device.printable_height_px)
                    )))
                    .child(Label::new(format!(
                        "Hard margins {:.2} in left, {:.2} in right, {:.2} in top, {:.2} in bottom",
                        x_inches(device.offset_x_px),
                        x_inches(right),
                        y_inches(device.offset_y_px),
                        y_inches(bottom)
                    )))
                    .children((self.printer.scale == PrintScale::Fit).then(|| {
                        Label::new(if (scale.0 - scale.1).abs() < 0.05 {
                            format!("Fit to printable area ({:.1}%)", scale.0)
                        } else {
                            format!("Fit to printable area ({:.1}%–{:.1}%)", scale.0, scale.1)
                        })
                    }))
                    .children((!mismatched.is_empty()).then(|| {
                        Label::new(format!(
                            "Preview paper differs from printer paper on pages {mismatched}."
                        ))
                    }))
                    .children(
                        (!clipped.is_empty()).then(|| {
                            Label::new(format!("Content may be clipped on pages {clipped}."))
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("note-print-submit")
                                    .label("Submit print job")
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.submit_print(window, cx)
                                    })),
                            )
                            .child(
                                Button::new("note-print-cancel-review")
                                    .label("Cancel")
                                    .track_focus(&self.review_cancel_focus)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        if view.printer.cancel_review() {
                                            view.focus.focus(window, cx);
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
            }))
            .children(matches!(self.printer.phase, Phase::Submitting(_)).then(|| {
                Button::new("note-print-cancel-job")
                    .label("Cancel output")
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.printer.invalidate();
                        cx.notify();
                    }))
            }))
            .children(self.printer.status.clone().map(Label::new))
    }
}
