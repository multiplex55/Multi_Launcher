//! Inbox navigation selects an editor row. It never prepares or runs a macro.
use super::*;

pub(super) struct Request {
    id: u64,
    origin: notification_inbox::related::Origin,
    publication: Arc<MkMacroDocument>,
}

fn unique_macro(document: &MkMacroDocument, id: u64) -> bool {
    id != 0 && document.macros.iter().filter(|item| item.id == id).count() == 1
}

fn current_target(
    id: u64,
    publication: &Arc<MkMacroDocument>,
    current: &Arc<MkMacroDocument>,
    baseline: &MkMacroDocument,
    draft: &MkMacroDocument,
) -> bool {
    Arc::ptr_eq(publication, current)
        && publication.as_ref() == baseline
        && unique_macro(baseline, id)
        && unique_macro(draft, id)
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn open_inbox_macro(
        &mut self,
        id: u64,
        origin: notification_inbox::related::Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.mkmacro_open_allowed()
            || !origin.current(self, cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || self
                .native_window
                .is_none_or(|host| current_foreground_identity() != Some(host.identity))
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let Some(publication) = self.mkmacro_playback.lifetime.source.snapshot() else {
            return false;
        };
        if !unique_macro(&publication, id) {
            return false;
        }
        let request = Request {
            id,
            origin,
            publication,
        };
        if let Some(view) = &self.mkmacro {
            let manager = view.read(cx);
            if manager.open && !manager.inbox_target_current(&request, cx) {
                return false;
            }
        }
        self.open_mkmacro_destination(Some(request), window, cx)
    }
}

impl Manager {
    fn inbox_target_current(&self, request: &Request, cx: &App) -> bool {
        let (Some(store), Some(baseline)) = (&self.store, &self.baseline) else {
            return false;
        };
        self.authoring_unblocked(cx)
            && self.playback_hotkey.is_none()
            && self.package_panel.is_none()
            && !self.has_recording_review()
            && !self.preserves_numeric_text(cx)
            && !self.description.read(cx).has_active_composition()
            && !self.fields[NAME].read(cx).has_active_composition()
            && current_target(
                request.id,
                &request.publication,
                &store.snapshot(),
                baseline.document(),
                &self.draft,
            )
    }

    // After load or native activation, the original dispatch no longer owns the root.
    pub(super) fn finish_inbox_open(
        &mut self,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        if !root.mkmacro_open_allowed()
            || !request.origin.current(root, cx)
            || root
                .mkmacro
                .as_ref()
                .is_none_or(|view| view.entity_id() != cx.entity_id())
            || (!self.popout && root.floating_workspace.focused_window() != Some(FLOATING_KEY))
        {
            return false;
        }
        self.select_inbox_macro(request, window, cx)
    }

    pub(super) fn select_inbox_macro(
        &mut self,
        request: &Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.live(&self.mount, window)
            || self
                .native
                .is_none_or(|host| current_foreground_identity() != Some(host.identity))
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.inbox_target_current(request, cx)
        {
            return false;
        }
        if self.selected != Some(request.id) {
            if !self.settle_playback_values(window, cx) {
                return false;
            }
            self.sync_description_draft(cx);
            self.select(Some(request.id), window, cx);
        }
        self.selected == Some(request.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn inbox_macro_accepts_dirty_draft_without_replacing_it() {
        let mut draft = MkMacroDocument::default();
        let id = add_macro(&mut draft).unwrap();
        let publication = Arc::new(draft.clone());
        draft.macros[0].description = "Unpublished".into();
        assert!(current_target(
            id,
            &publication,
            &publication,
            &publication,
            &draft
        ));
        assert_eq!(draft.macros[0].description, "Unpublished");
        assert!(publication.macros[0].description.is_empty());
    }

    #[::core::prelude::v1::test]
    fn inbox_macro_rejects_republication_changed_baseline_and_removed_or_ambiguous_rows() {
        let mut draft = MkMacroDocument::default();
        let id = add_macro(&mut draft).unwrap();
        let publication = Arc::new(draft.clone());
        let replacement = Arc::new(draft.clone());
        assert!(!current_target(
            id,
            &publication,
            &replacement,
            &publication,
            &draft
        ));
        assert!(!current_target(
            id,
            &publication,
            &publication,
            &Default::default(),
            &draft
        ));
        draft.macros.push(draft.macros[0].clone());
        assert!(!current_target(
            id,
            &publication,
            &publication,
            &publication,
            &draft
        ));
        draft.macros.clear();
        assert!(!current_target(
            id,
            &publication,
            &publication,
            &publication,
            &draft
        ));
        assert!(!unique_macro(&draft, id));
    }
}
