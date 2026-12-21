//! Read-only title refresh for members with a current native binding.
use super::*;
use multi_launcher::multi_manager::model::MmWindow;
use multi_launcher::window_catalog::{WindowNativeIdentity, native_window_identity};

#[derive(Default)]
pub(super) struct LiveTitles {
    refreshing: bool,
    observed: HashMap<usize, (WindowNativeIdentity, String)>,
}

impl MultiManagerView {
    pub(super) fn member_native(
        &self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
    ) -> Option<WindowNativeIdentity> {
        if let Some(overlay) = select_overlay(&self.overlays, index, row, self.workspace_draft.revision()) {
            let native = overlay.member_native(member);
            if native.is_some() {
                return native;
            }
        }
        let entry = row.windows.get(member)?;
        self.capture_identities
            .iter()
            .copied()
            .find(|id| id.hwnd == entry.hwnd)
    }

    // A draft binding can supply display metadata without joining the bulk
    // overlay inventory or granting capture and authoring authority.
    pub(super) fn member_display_native(
        &self,
        index: usize,
        row: &MmWorkspace,
        member: usize,
    ) -> Option<WindowNativeIdentity> {
        self.retained_geometry_overlay(index, member)
            .and_then(|overlay| overlay.member_native(member))
            .or_else(|| self.member_native(index, row, member))
    }

    pub(super) fn member_title(
        &self,
        native: Option<WindowNativeIdentity>,
        entry: &MmWindow,
    ) -> String {
        native
            .and_then(|native| {
                self.titles
                    .observed
                    .get(&native.hwnd)
                    .filter(|(seen, _)| *seen == native)
            })
            .map(|(_, title)| title.clone())
            .unwrap_or_else(|| entry.current_display_title().to_owned())
    }

    #[inline(never)]
    pub(super) fn render_refresh_titles(&self, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        Button::new("mm-refresh-titles")
            .label("Refresh Titles")
            .small()
            .h(px(28.0))
            .disabled(self.pending || self.titles.refreshing)
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) {
                    view.refresh_titles(window, cx);
                }
            }))
    }

    fn refresh_titles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.titles.refreshing || !self.current(window, cx) {
            return;
        }
        let mut targets = HashMap::new();
        for (index, row) in self.workspace_draft.rows().iter().enumerate() {
            for member in 0..row.windows.len() {
                if let Some(native) = self.member_display_native(index, row, member) {
                    targets.insert(native.hwnd, native);
                }
            }
        }
        if targets.is_empty() {
            self.titles.observed.clear();
            self.message = Some("No live window bindings to refresh.".into());
            cx.notify();
            return;
        }
        self.titles.refreshing = true;
        let mount = self.mount.clone();
        let revision = self.workspace_draft.revision();
        let overlay_revision = self.overlay_revision;
        let task = cx.background_executor().spawn(async move {
            targets
                .into_values()
                .filter_map(observe_title)
                .collect::<HashMap<_, _>>()
        });
        cx.spawn(async move |view, cx| {
            let observed = task.await;
            let _ = view.update(cx, |view, cx| {
                view.titles.refreshing = false;
                if mount.is_current()
                    && mount.matches(&view.mount)
                    && revision == view.workspace_draft.revision()
                    && overlay_revision == view.overlay_revision
                {
                    view.message = Some(format!(
                        "Refreshed {} live window title(s).",
                        observed.len()
                    ));
                    view.titles.observed = observed;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn observe_title(native: WindowNativeIdentity) -> Option<(usize, (WindowNativeIdentity, String))> {
    if native_window_identity(native.hwnd) != Some(native) {
        return None;
    }
    let title = multi_launcher::multi_manager::win::window_title(native.hwnd)?;
    (native_window_identity(native.hwnd) == Some(native) && !title.trim().is_empty())
        .then_some((native.hwnd, (native, title)))
}
