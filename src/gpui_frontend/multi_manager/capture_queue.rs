//! Ordered recapture of enabled workspace members without current native bindings.
use super::*;
use multi_launcher::window_catalog::native_window_identity;

use std::collections::VecDeque;

pub(super) struct RecaptureQueue {
    remaining: VecDeque<(usize, usize)>,
    total: usize,
}

impl RecaptureQueue {
    pub(super) fn progress_label(&self, workspace: &str, member: &str) -> String {
        let position = self.total - self.remaining.len();
        format!(
            "Recapture {position} of {} · {workspace} · {member}",
            self.total
        )
    }
}

impl MultiManagerView {
    #[inline(never)]
    pub(super) fn render_recapture_all(&self, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let revision = self.workspace_draft.revision();
        Button::new("mm-recapture-all")
            .label("Recapture All")
            .small()
            .h(px(28.0))
            .disabled(self.pending || self.workspace_draft.snapshot().is_none() || !self.capture_available(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) && revision == view.workspace_draft.revision() {
                    view.start_recapture_queue(window, cx);
                }
            }))
    }

    pub(super) fn start_recapture_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.recapture_queue.is_some() || !self.current(window, cx) {
            return;
        }
        let mut queue = VecDeque::new();
        for (index, row) in self.workspace_draft.rows().iter().enumerate() {
            if row.disabled
                || !row.valid
                || row.id.is_empty()
                || self.workspace_draft.rows().iter().filter(|other| other.id == row.id).count() != 1
            {
                continue;
            }
            for (member, entry) in row.windows.iter().enumerate() {
                if !entry.disabled
                    && !self
                        .member_native(index, row, member)
                        .is_some_and(|native| native_window_identity(native.hwnd) == Some(native))
                {
                    queue.push_back((index, member));
                }
            }
        }
        if queue.is_empty() {
            self.message = Some("No invalid or missing window bindings to recapture.".into());
            cx.notify();
            return;
        }
        self.focus.focus(window, cx);
        self.recapture_queue = Some(RecaptureQueue {
            total: queue.len(),
            remaining: queue,
        });
        self.advance_recapture_queue(window, cx);
    }

    pub(super) fn advance_recapture_queue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self
            .recapture_queue
            .as_mut()
            .and_then(|queue| queue.remaining.pop_front());
        if let Some((index, member)) = next
            && let Some(row) = self.workspace_draft.rows().get(index).cloned()
        {
            self.capture_window(
                index,
                &row,
                self.workspace_draft.revision(),
                CaptureTarget::Member(member),
                true,
                window,
                cx,
            );
            if self.pending {
                return;
            }
            self.message = Some("Recapture queue stopped before its next member.".into());
        }
        self.recapture_queue = None;
        self.settle_wait(cx);
        cx.notify();
    }
}
