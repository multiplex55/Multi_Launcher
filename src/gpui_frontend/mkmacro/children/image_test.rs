use super::*;
use multi_launcher::mkmacro::{ImageSearchMatch, MkAction, MkImagePayload};
use std::{sync::atomic::Ordering, time::Duration};

fn image_test_payload(editor: &Editor, cx: &App) -> Result<MkImagePayload, String> {
    if !matches!(editor.payload, action_draft::Payload::Image { .. })
        || editor
            .fields
            .iter()
            .any(|field| field.read(cx).has_active_composition())
    {
        return Err("The image action is no longer open.".into());
    }
    let values: Vec<_> = editor
        .fields
        .iter()
        .take(editor.payload_field_count)
        .map(|field| field.read(cx).value())
        .collect();
    match editor
        .payload
        .compose(
            &values
                .iter()
                .map(|value| value.as_str())
                .collect::<Vec<_>>(),
        )
        .map_err(str::to_owned)?
    {
        MkAction::ImageFind(payload) | MkAction::ImageClick(payload) => Ok(payload),
        _ => Err("The image action changed.".into()),
    }
}

enum ImageTestResult {
    Matched(ImageSearchMatch),
    NotFound,
    Error(String),
}

fn image_test_token_current(active: Option<&Arc<()>>, token: &Arc<()>) -> bool {
    active.is_some_and(|active| Arc::ptr_eq(active, token))
}

fn image_test_receipt_current(
    active: Option<&Arc<()>>,
    token: &Arc<()>,
    mount: &utility_mount::MountReceipt,
    current_mount: &utility_mount::MountReceipt,
) -> bool {
    image_test_token_current(active, token) && mount.is_current() && mount.matches(current_mount)
}

fn dispatch_image_test_preview(
    ocr_active: bool,
    matched: ImageSearchMatch,
    preview: impl FnOnce(multi_launcher::mkmacro::ScreenRect),
) -> bool {
    if ocr_active {
        return false;
    }
    preview(matched.bounds);
    true
}

fn classify_image_test(result: Result<Option<ImageSearchMatch>, String>) -> ImageTestResult {
    match result {
        Ok(Some(matched)) => ImageTestResult::Matched(matched),
        Ok(None) => ImageTestResult::NotFound,
        Err(error) => ImageTestResult::Error(error),
    }
}

impl Pane {
    pub(super) fn image_test_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount.clone();
        let draft = self
            .editor
            .as_ref()
            .map(|editor| editor.comment.entity_id());
        Button::new("mkmacro-test-image")
            .label("Test Image Search")
            .small()
            .disabled(
                !self.interactive(cx)
                    || self
                        .editor
                        .as_ref()
                        .is_none_or(|editor| image_test_payload(editor, cx).is_err()),
            )
            .on_click(cx.listener(move |pane, _, window, cx| {
                if mount.is_current()
                    && mount.matches(&pane.mount)
                    && pane
                        .editor
                        .as_ref()
                        .map(|editor| editor.comment.entity_id())
                        == draft
                {
                    pane.start_image_test(window, cx);
                }
            }))
            .into_any_element()
    }

    fn start_image_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let payload = match image_test_payload(editor, cx) {
            Ok(payload) => payload,
            Err(error) => {
                self.region_capture_error = Some(error);
                cx.notify();
                return;
            }
        };
        let basis = EditorDraftReceipt::capture(editor, &editor.fields, cx);
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        let manager = manager.read(cx);
        let (Some(store), Some(macro_id)) = (manager.store.clone(), manager.selected) else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if root.ocr_session.is_some() {
            self.region_capture_error = Some(crate::gpui_frontend::ocr_selection::WAIT.into());
            cx.notify();
            return;
        }
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let mount = self.mount.clone();
        let native = self.native_host;
        let popout = self.popout;
        let host = self.host;
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        self.region_capture_error = None;
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current() || worker_admission.is_fenced() {
                return None;
            }
            #[cfg(windows)]
            {
                use multi_launcher::mkmacro::{
                    ProductionVisualSearch, WindowsScreenCaptureBackend,
                };
                let search = ProductionVisualSearch::new(
                    store,
                    Arc::new(WindowsScreenCaptureBackend::system()),
                );
                Some(
                    search
                        .search(macro_id, &payload)
                        .map_err(|error| error.to_string()),
                )
            }
            #[cfg(not(windows))]
            {
                let _ = (store, macro_id, payload);
                Some(Err("Image search is available only on Windows.".into()))
            }
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return };
            let mut preview = None;
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                let receipt_current = image_test_receipt_current(
                    pane.image_picker.as_ref(),
                    &token,
                    &mount,
                    &pane.mount,
                );
                if !image_test_token_current(pane.image_picker.as_ref(), &token) {
                    return;
                }
                pane.image_picker = None;
                cx.notify();
                if !receipt_current
                    || !pane.in_host(window)
                    || pane.native_host != native
                    || admission.is_fenced()
                    || !json_utility::native_host_current(&visibility, revision, native, popout)
                    || !pane.interactive(cx)
                    || pane
                        .root
                        .upgrade()
                        .is_none_or(|root| root.read(cx).ocr_session.is_some())
                    || !pane
                        .manager
                        .upgrade()
                        .is_some_and(|manager| manager.read(cx).selected == Some(macro_id))
                    || !pane.editor.as_ref().is_some_and(|editor| {
                        basis.matches(editor, &editor.fields, cx)
                            && editor
                                .fields
                                .iter()
                                .all(|field| !field.read(cx).has_active_composition())
                    })
                {
                    return;
                }
                if let Some(result) = result {
                    match classify_image_test(result) {
                        ImageTestResult::Matched(matched) => {
                            if let Some(root) = pane.root.upgrade() {
                                let root = root.read(cx);
                                dispatch_image_test_preview(
                                    root.ocr_session.is_some(),
                                    matched,
                                    |bounds| {
                                        pane.region_capture_error = Some("Image found".into());
                                        let overlay = root
                                            .mkmacro_region_overlay
                                            .get_or_init(Default::default);
                                        preview = Some(overlay.preview(bounds));
                                    },
                                );
                            }
                        }
                        ImageTestResult::NotFound => {
                            pane.region_capture_error = Some("Image not found".into())
                        }
                        ImageTestResult::Error(error) => pane.region_capture_error = Some(error),
                    }
                }
            });
            let _ = view.update(cx, |pane, cx| {
                if image_test_token_current(pane.image_picker.as_ref(), &token) {
                    pane.image_picker = None;
                    cx.notify();
                }
            });
            if let Some(operation) = preview {
                loop {
                    if operation.poll_selection().is_some()
                        || !mount.is_current()
                        || admission.is_fenced()
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                }
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ImageTestResult, classify_image_test, dispatch_image_test_preview,
        image_test_receipt_current, image_test_token_current, utility_mount,
    };
    use multi_launcher::mkmacro::{ImageSearchMatch, MkPoint, ScreenRect};
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn retired_image_test_cannot_complete_a_new_request() {
        let old = Arc::new(());
        let current = Arc::new(());
        assert!(image_test_token_current(Some(&current), &current));
        assert!(!image_test_token_current(Some(&current), &old));
        assert!(!image_test_token_current(None, &old));
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        assert!(image_test_receipt_current(
            Some(&current),
            &current,
            &mount,
            &mount
        ));
        assert!(!image_test_receipt_current(
            Some(&current),
            &old,
            &mount,
            &mount
        ));
        let replacement = owner.attach();
        assert!(!image_test_receipt_current(
            Some(&current),
            &current,
            &mount,
            &replacement
        ));
    }

    #[::core::prelude::v1::test]
    fn matched_preview_never_displaces_ocr() {
        let matched = ImageSearchMatch {
            point: MkPoint { x: 1, y: 2 },
            bounds: ScreenRect::new(-50, 20, 10, 12),
        };
        let mut previews = Vec::new();
        assert!(!dispatch_image_test_preview(true, matched, |bounds| {
            previews.push(bounds)
        }));
        assert!(previews.is_empty());
        assert!(dispatch_image_test_preview(false, matched, |bounds| {
            previews.push(bounds)
        }));
        assert_eq!(previews, [matched.bounds]);
    }

    #[::core::prelude::v1::test]
    fn image_test_classifies_results_without_playback() {
        let matched = ImageSearchMatch {
            point: MkPoint { x: -3, y: 4 },
            bounds: ScreenRect::new(-3, 4, 2, 2),
        };
        assert!(
            matches!(classify_image_test(Ok(Some(matched))), ImageTestResult::Matched(result) if result.bounds == matched.bounds)
        );
        assert!(matches!(
            classify_image_test(Ok(None)),
            ImageTestResult::NotFound
        ));
        assert!(
            matches!(classify_image_test(Err("capture failed".into())), ImageTestResult::Error(error) if error == "capture failed")
        );
    }
}
