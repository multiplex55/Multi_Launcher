use super::*;
use multi_launcher::radial::{
    geometry::{PhysicalPoint, PhysicalRect, ScaleFactor},
    model::{CellId, MenuId, SkinId},
};
use gpui_kit::RenderImage;

#[derive(Clone, PartialEq, Eq)]
struct Key {
    generation: authoring::DraftGeneration,
    selection: Option<StableSelection>,
    page: usize,
}

#[derive(Default)]
pub(super) struct Preview {
    wanted: Option<Key>,
    token: u64,
    image: Option<(Key, Arc<RenderImage>, u32, u32)>,
    pages: usize,
    error: Option<String>,
    rasterizing: bool,
    native: Option<Key>,
    close_after_native: bool,
    stop_requested: bool,
}

use multi_launcher::hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners, set_exclusive_owner};

impl Drop for Preview {
    fn drop(&mut self) {
        if self.native.is_some() { set_exclusive_owner(ExclusiveOwner::RadialDesignerPreview, false); }
    }
}

fn target(session: &RadialAuthoringSession) -> (MenuId, Option<CellId>, Option<SkinId>) {
    match session.selection.as_ref() {
        Some(StableSelection::Menu(menu)) => (menu.clone(), None, None),
        Some(StableSelection::Ring { menu_id, .. }) => (menu_id.clone(), None, None),
        Some(StableSelection::Cell { menu_id, cell_id, .. }) => (menu_id.clone(), Some(cell_id.clone()), None),
        Some(StableSelection::CellSet(cells)) => (cells.primary.menu_id.clone(), Some(cells.primary.cell_id.clone()), None),
        Some(StableSelection::Skin(skin)) => (session.draft.default_menu_id.clone(), None, Some(skin.clone())),
        _ => (session.draft.default_menu_id.clone(), None, None),
    }
}

impl Designer {
    pub(super) fn native_preview_active(&self) -> bool { self.preview.native.is_some() }

    fn start_native_preview(&mut self, cx: &mut Context<Self>) {
        if !self.apply_name(cx) || self.native_preview_active() || self.session.pending_request.is_some() || self.style_picker.is_some() || self.admission.is_fenced() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        if exclusive_owners() != 0 || !root.read(cx).radial_runtime.idle() {
            self.status = Some("Close the current radial or exclusive tool before previewing.".into());
            cx.notify();
            return;
        }
        let (menu, _, skin) = target(&self.session);
        match self.session.request_start_native_preview(menu, false, skin) {
            Ok(request) => {
                set_exclusive_owner(ExclusiveOwner::RadialDesignerPreview, true);
                self.preview.native = Some(self.preview_key(0));
                self.preview.stop_requested = false;
                self.send(Ok(request));
            }
            Err(error) => self.status = Some(format!("{error:?}")),
        }
        cx.notify();
    }

    pub(super) fn stop_native_preview(&mut self, cx: &mut Context<Self>) {
        if !self.native_preview_active() { return; }
        if self.session.pending_native_preview.is_some_and(|pending| pending.kind == authoring::PendingRequestKind::StopNativePreview) { return; }
        let request = self.session.request_stop_native_preview();
        if request.is_ok() { self.preview.stop_requested = true; }
        self.send(request);
        cx.notify();
    }

    pub(super) fn close_after_native_preview(&mut self, cx: &mut Context<Self>) {
        self.preview.close_after_native = true;
        self.stop_native_preview(cx);
    }

    fn update_native_preview(&mut self, cx: &mut Context<Self>) {
        if self.preview.native.is_none() || self.preview.stop_requested || self.session.native_preview_lease.is_none()
            || self.session.pending_native_preview.is_some() || self.session.pending_request.is_some() { return; }
        let (menu, _, skin) = target(&self.session);
        let request = self.session.request_update_native_preview(menu, false, skin);
        self.send(request);
        cx.notify();
    }

    pub(super) fn poll_native_preview(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.preview.native.clone() else { return; };
        if !self.session.native_preview_may_be_open && self.session.pending_native_preview.is_none() {
            self.preview.native = None;
            self.preview.stop_requested = false;
            set_exclusive_owner(ExclusiveOwner::RadialDesignerPreview, false);
            if std::mem::take(&mut self.preview.close_after_native) {
                match self.session.close_decision() {
                    CloseDecision::AwaitingRequest => self.status = Some("Wait for the current operation to finish.".into()),
                    CloseDecision::PromptDirty => self.prompt_close = true,
                    CloseDecision::CloseClean => match self.session.request_commit(CommitDisposition::RevertAppliedAndClose) {
                        Err(authoring::AuthoringError::NothingToRevert) => self.retire(cx),
                        request => self.send(request),
                    },
                }
            }
            cx.notify();
        } else if !self.preview.stop_requested && (self.preview_key(0) != key || self.session.conflict.is_some() || self.admission.is_fenced()
            || exclusive_owners() & !(ExclusiveOwner::RadialDesignerPreview as u32) != 0) {
            self.stop_native_preview(cx);
        }
    }
    fn preview_key(&self, page: usize) -> Key {
        Key { generation: self.session.generation, selection: self.session.selection.clone(), page }
    }

    fn request_preview(&mut self, page: usize, cx: &mut Context<Self>) {
        if !self.apply_name(cx) || self.session.pending_request.is_some() || self.style_picker.is_some() || self.preview.rasterizing { return; }
        let key = self.preview_key(page);
        let (menu, cell, skin) = target(&self.session);
        self.preview.token = self.preview.token.wrapping_add(1);
        self.preview.wanted = Some(key);
        self.preview.error = None;
        self.preview.image = None;
        let token = self.preview.token.to_string();
        let request = self.session.request_embedded_preview(
            Arc::clone(&self.session.draft), menu, cell,
            PhysicalPoint { x: 400.0, y: 300.0 },
            PhysicalRect { min: PhysicalPoint { x: 0.0, y: 0.0 }, max: PhysicalPoint { x: 800.0, y: 600.0 } },
            ScaleFactor::new(1.0).expect("unit scale"), token, page, skin,
        );
        self.send(request);
        cx.notify();
    }

    pub(super) fn poll_preview(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.preview.wanted.clone() else { return; };
        if self.preview_key(key.page) != key {
            self.preview.wanted = None;
            self.preview.image = None;
            return;
        }
        let Some((token, frame)) = self.session.embedded_preview.take() else { return; };
        if token != self.preview.token.to_string() { return; }
        self.preview.pages = frame.page_count;
        self.preview.rasterizing = true;
        let task = cx.background_executor().spawn(async move {
            let raster = multi_launcher::radial::compositor::rasterize(&frame.scene, ScaleFactor::new(1.0).expect("unit scale"), 0)
                .map_err(|error| format!("{error:?}"))?;
            let width = raster.image.width();
            let height = raster.image.height();
            let pixels = super::super::screenshot_editor::bgra_for_render_image(&raster.image)
                .ok_or("Could not display the radial preview.")?;
            Ok::<_, String>((Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])), width, height))
        });
        cx.spawn(async move |owner, cx| {
            let result = task.await;
            let _ = owner.update(cx, |view, cx| {
                view.preview.rasterizing = false;
                if view.retired { return; }
                if view.preview.wanted.as_ref() != Some(&key) || view.preview_key(key.page) != key { cx.notify(); return; }
                match result {
                    Ok((image, width, height)) => view.preview.image = Some((key, image, width, height)),
                    Err(error) => view.preview.error = Some(error),
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn preview_panel(&mut self, ready: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let current = self.preview.wanted.as_ref().filter(|key| self.preview_key(key.page) == **key);
        let page = current.map_or(0, |key| key.page);
        let busy = self.preview.rasterizing || self.session.pending_request.is_some();
        let mut body = div().flex().flex_col().gap_2().child(div().flex().gap_2()
            .child(Button::new("radial-preview-refresh").label("Preview draft").disabled(!ready || busy)
                .on_click(cx.listener(move |view, _, _, cx| view.request_preview(page, cx))))
            .child(Button::new("radial-preview-back").label("Previous preview page").disabled(!ready || busy || page == 0)
                .on_click(cx.listener(move |view, _, _, cx| view.request_preview(page.saturating_sub(1), cx))))
            .child(Button::new("radial-preview-next").label("Next preview page").disabled(!ready || busy || current.is_none() || page + 1 >= self.preview.pages)
                .on_click(cx.listener(move |view, _, _, cx| view.request_preview(page + 1, cx)))));
        if let Some((key, image, width, height)) = &self.preview.image {
            if self.preview_key(key.page) == *key {
                let fit = (400.0 / *width as f32).min(320.0 / *height as f32).min(1.0);
                body = body.child(gpui::img(image.clone()).w(px(*width as f32 * fit)).h(px(*height as f32 * fit)));
            }
        }
        body = body.child(div().flex().gap_2()
            .child(Button::new("radial-preview-native").label("Native preview").disabled(!ready || self.native_preview_active() || busy)
                .on_click(cx.listener(|view, _, _, cx| view.start_native_preview(cx))))
            .child(Button::new("radial-preview-native-update").label("Update native preview").disabled(!self.native_preview_active() || self.preview.stop_requested || self.session.native_preview_lease.is_none() || self.session.pending_native_preview.is_some() || busy)
                .on_click(cx.listener(|view, _, _, cx| view.update_native_preview(cx))))
            .child(Button::new("radial-preview-native-stop").label("Stop native preview").disabled(!self.native_preview_active())
                .on_click(cx.listener(|view, _, _, cx| view.stop_native_preview(cx)))));
        if let Some(error) = &self.preview.error { body = body.child(error.clone()); }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn preview_key_carries_unreferenced_skin_override() {
        let mut session = RadialAuthoringSession::new(AuthoringSnapshot::new(Arc::new(RadialDocument::starter()), ""));
        let skin = authoring::skin::create_skin(&mut session, "Preview only").unwrap();
        let (menu, cell, override_skin) = target(&session);
        assert_eq!((menu.clone(), cell.clone(), override_skin.clone()), (session.draft.default_menu_id.clone(), None, Some(skin.clone())));
        let request = session.request_embedded_preview(Arc::clone(&session.draft), menu, cell,
            PhysicalPoint { x: 400.0, y: 300.0 }, PhysicalRect { min: PhysicalPoint { x: 0.0, y: 0.0 }, max: PhysicalPoint { x: 800.0, y: 600.0 } },
            ScaleFactor::new(1.0).unwrap(), "skin-test".into(), 0, override_skin).unwrap();
        let authoring::AuthoringRequest::PrepareEmbeddedPreview { candidate, projection, .. } = request else { panic!("wrong request") };
        assert_eq!(projection.selected_skin, Some(skin.clone()));
        assert!(candidate.skins.iter().any(|entry| entry.id == skin));
    }
}
