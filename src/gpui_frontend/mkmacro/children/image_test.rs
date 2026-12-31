use super::*;
use multi_launcher::mkmacro::{ImageSearchMatch, MkAction, MkImagePayload, MkImageRef};
use std::{sync::atomic::Ordering, time::Duration};

#[derive(Clone)]
pub(super) enum VisualTestBasis {
    Action(EditorDraftReceipt),
    Condition(super::condition::VisualTarget),
}

impl VisualTestBasis {
    pub(super) fn matches(&self, pane: &Pane, cx: &App) -> bool {
        match self {
            Self::Action(basis) => pane.editor.as_ref().is_some_and(|editor| {
                basis.matches(editor, &editor.fields, cx)
                    && editor.fields.iter().all(|field| !field.read(cx).has_active_composition())
            }),
            Self::Condition(target) => target.test_condition(pane, cx).is_some(),
        }
    }

    fn matches_image(&self, pane: &Pane, cx: &App, image: &MkImageRef) -> bool {
        let target = match self {
            Self::Action(_) => None,
            Self::Condition(target) => Some(target),
        };
        self.matches(pane, cx) && managed_image_reference(pane, target, cx).as_ref() == Some(image)
    }
}

fn visual_action_snapshot(editor: &Editor, cx: &App) -> Option<MkAction> {
    if editor.fields.iter().any(|field| field.read(cx).has_active_composition()) {
        return None;
    }
    let values: Vec<_> = editor.fields.iter().take(editor.payload_field_count)
        .map(|field| field.read(cx).value()).collect();
    editor.payload.compose(values.iter().map(|value| value.as_str()).collect::<Vec<_>>()).ok()
}

fn visual_action_matches(expected: &MkAction, current: Option<MkAction>) -> bool {
    current.as_ref() == Some(expected)
}

/// A result belongs to both the visible fields and the typed action or leaf.
/// Coordinate target kinds can change while their input strings stay equal.
#[derive(Clone)]
pub(super) struct VisualFeedbackReceipt {
    basis: VisualTestBasis,
    action: Option<MkAction>,
}

impl VisualFeedbackReceipt {
    pub(super) fn capture(editor: &Editor, target: Option<condition::VisualTarget>, cx: &App) -> Option<Self> {
        match target {
            Some(target) => Some(Self { basis: VisualTestBasis::Condition(target), action: None }),
            None => Some(Self {
                basis: VisualTestBasis::Action(EditorDraftReceipt::capture(editor, &editor.fields, cx)),
                action: Some(visual_action_snapshot(editor, cx)?),
            }),
        }
    }

    pub(super) fn matches(&self, pane: &Pane, cx: &App) -> bool {
        self.basis.matches(pane, cx) && self.action.as_ref().is_none_or(|expected| {
            visual_action_matches(expected, pane.editor.as_ref().and_then(|editor| visual_action_snapshot(editor, cx)))
        })
    }

    fn matches_image(&self, pane: &Pane, cx: &App, image: &MkImageRef) -> bool {
        self.matches(pane, cx) && self.basis.matches_image(pane, cx, image)
    }

    fn fields(&self, pane: &Pane, cx: &App) -> Option<Vec<Entity<InputState>>> {
        if !self.matches(pane, cx) { return None; }
        match &self.basis {
            VisualTestBasis::Action(_) => Some(pane.editor.as_ref()?.fields.clone()),
            VisualTestBasis::Condition(target) => Some(target.all_fields(pane, cx)?.to_vec()),
        }
    }

    fn matches_target(&self, target: Option<&condition::VisualTarget>) -> bool {
        match (&self.basis, target) {
            (VisualTestBasis::Action(_), None) => true,
            (VisualTestBasis::Condition(issued), Some(target)) => issued.same_target(target),
            _ => false,
        }
    }
}

pub(super) struct VisualTestFeedback {
    receipt: VisualFeedbackReceipt,
    message: String,
    identity: Rc<()>,
    _observers: Vec<Subscription>,
}

impl Pane {
    pub(super) fn retire_image_test_feedback(&mut self, image: &MkImageRef, cx: &mut Context<Self>) {
        if self.visual_test_feedback.as_ref().is_some_and(|feedback| {
            feedback.receipt.basis.matches_image(self, cx, image)
        }) {
            self.visual_test_feedback = None;
        }
    }

    pub(super) fn set_visual_test_feedback(&mut self, receipt: VisualFeedbackReceipt, message: String, cx: &mut Context<Self>) {
        let Some(fields) = receipt.fields(self, cx) else { return; };
        let identity = Rc::new(());
        let observers = fields.iter().map(|field| {
            let identity = identity.clone();
            cx.observe(field, move |_, _, cx| {
                let pane = cx.weak_entity();
                let identity = identity.clone();
                // Input notifications can arrive while the input is updating.
                cx.defer(move |app| {
                    let _ = pane.update(app, |pane, cx| {
                        let stale = pane.visual_test_feedback.as_ref().is_some_and(|feedback| {
                            Rc::ptr_eq(&feedback.identity, &identity) && !feedback.receipt.matches(pane, cx)
                        });
                        if stale {
                            pane.visual_test_feedback = None;
                            cx.notify();
                        }
                    });
                });
            })
        }).collect();
        self.visual_test_feedback = Some(VisualTestFeedback { receipt, message, identity, _observers: observers });
        cx.notify();
    }

    pub(super) fn visual_test_feedback_message(&self, target: Option<&condition::VisualTarget>, cx: &App) -> Option<&str> {
        let feedback = self.visual_test_feedback.as_ref()?;
        (feedback.receipt.matches_target(target) && feedback.receipt.matches(self, cx))
            .then_some(feedback.message.as_str())
    }
}

/// Match the managed library exactly, as in the stock image editor. A valid
/// filename alone does not establish that an asset is available.
pub(super) fn managed_image_is_available(image: &MkImageRef, assets: &[MkImageRef]) -> bool {
    !image.is_empty() && assets.contains(image)
}

pub(super) fn managed_image_reference(
    pane: &Pane,
    target: Option<&super::condition::VisualTarget>,
    cx: &App,
) -> Option<MkImageRef> {
    let field = match target {
        Some(target) => target.image_field(pane, cx)?,
        None => {
            let editor = pane.editor.as_ref()?;
            if !matches!(editor.payload, action_draft::Payload::Image { .. }) { return None; }
            editor.fields.get(..editor.payload_field_count)?.get(10)?
        }
    };
    let input = field.read(cx);
    if input.has_active_composition() { return None; }
    let image = MkImageRef::new(input.value().to_string()).ok()?;
    managed_image_is_available(&image, &pane.image_assets).then_some(image)
}

fn condition_image_payload(target: &super::condition::VisualTarget, pane: &Pane, cx: &App)
    -> Result<MkImagePayload, String>
{
    let Some(multi_launcher::mkmacro::MkCondition::ImageSearch { search, .. }) =
        target.test_condition(pane, cx) else { return Err("The image condition changed.".into()); };
    image_condition_payload(search)
}

fn image_condition_payload(search: multi_launcher::mkmacro::MkImageSearchCondition)
    -> Result<MkImagePayload, String>
{
    let MkAction::ImageFind(mut payload) = action_draft::Kind::ImageFind.default_action()
        else { return Err("The image search is unavailable.".into()); };
    payload.image = search.image;
    payload.region = search.region;
    payload.tolerance = search.tolerance;
    payload.alpha = search.alpha;
    payload.return_point = search.return_point;
    Ok(payload)
}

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

fn image_test_generation_current(issued: &Rc<()>, current: &Rc<()>) -> bool {
    Rc::ptr_eq(issued, current)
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
    pub(super) fn nested_region_preview_control(&self, target: super::condition::VisualTarget,
        cx: &mut Context<Self>) -> AnyElement
    {
        let click_target = target.clone();
        Button::new(("nested-preview-region", target.node_id())).label("Preview Region").small()
            .disabled(!self.interactive(cx) || target.test_region(self, cx).is_none())
            .on_click(cx.listener(move |pane, _, window, cx| {
                pane.start_nested_region_preview(click_target.clone(), window, cx);
            })).into_any_element()
    }

    fn start_nested_region_preview(&mut self, target: super::condition::VisualTarget,
        window: &mut Window, cx: &mut Context<Self>)
    {
        if !self.interactive(cx) || !self.in_host(window) { return; }
        let Some(region) = target.test_region(self, cx) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        if root.ocr_session.is_some() || root.mkmacro_region_overlay.get().is_some_and(|overlay| overlay.has_pending_selector()) {
            self.region_capture_error = Some(crate::gpui_frontend::ocr_selection::WAIT.into());
            cx.notify();
            return;
        }
        #[cfg(windows)]
        let bounds = {
            use multi_launcher::mkmacro::ScreenCaptureBackend;
            multi_launcher::mkmacro::WindowsScreenCaptureBackend::system().region_bounds(&region)
                .map_err(|error| error.to_string())
        };
        #[cfg(not(windows))]
        let bounds: Result<multi_launcher::mkmacro::ScreenRect, String> =
            Err("Screen preview is available only on Windows.".into());
        let bounds = match bounds {
            Ok(bounds) => bounds,
            Err(error) => { self.region_capture_error = Some(error); cx.notify(); return; }
        };
        let Some(permit) = root.restart_admission.admit() else { return; };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let native = self.native_host;
        let popout = self.popout;
        let mount = self.mount.clone();
        let overlay = root.mkmacro_region_overlay.get_or_init(Default::default);
        let operation = match region {
            multi_launcher::mkmacro::SearchRegion::Window { .. } => overlay.preview_window(bounds, false),
            multi_launcher::mkmacro::SearchRegion::ClientArea { .. } => overlay.preview_window(bounds, true),
            _ => overlay.preview(bounds),
        };
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        self.region_capture_error = None;
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            loop {
                let Some(view) = weak.upgrade() else { break };
                let current = view.update(cx, |pane, cx| {
                    mount.is_current() && mount.matches(&pane.mount) && pane.native_host == native
                        && image_test_token_current(pane.image_picker.as_ref(), &token)
                        && !admission.is_fenced()
                        && json_utility::native_host_current(&visibility, revision, native, popout)
                        && target.test_region(pane, cx).is_some()
                });
                if !current || operation.poll_selection().is_some() { break; }
                cx.background_executor().timer(Duration::from_millis(20)).await;
            }
            if let Some(view) = weak.upgrade() {
                let _ = view.update(cx, |pane, cx| {
                    if image_test_token_current(pane.image_picker.as_ref(), &token) {
                        pane.image_picker = None;
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }

    pub(super) fn nested_visual_test_control(&self, target: super::condition::VisualTarget,
        image: bool, cx: &mut Context<Self>) -> AnyElement
    {
        let action = target.clone();
        if !image { return self.nested_ocr_test_control(target, cx); }
        if managed_image_reference(self, Some(&target), cx).is_none() {
            return div().into_any_element();
        }
        Button::new(("condition-test-image", target.node_id()))
            .label("Test Image Search").small()
            .disabled(!self.interactive(cx) || self.image_picker.is_some()
                || self.pending_image_import.is_some() || self.selecting_region()
                || condition_image_payload(&target, self, cx).is_err())
            .on_click(cx.listener(move |pane, _, window, cx| {
                pane.start_image_test(Some(action.clone()), window, cx);
            })).into_any_element()
    }

    pub(super) fn image_test_control(&self, cx: &mut Context<Self>) -> AnyElement {
        if managed_image_reference(self, None, cx).is_none() {
            return div().into_any_element();
        }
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
                    || self.image_picker.is_some() || self.pending_image_import.is_some() || self.selecting_region()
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
                    pane.start_image_test(None, window, cx);
                }
            }))
            .into_any_element()
    }

    fn start_image_test(&mut self, target: Option<super::condition::VisualTarget>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) || self.image_picker.is_some()
            || self.pending_image_import.is_some() || self.selecting_region()
        {
            return;
        }
        self.visual_test_feedback = None;
        self.region_capture_error = None;
        cx.notify();
        let Some(image) = managed_image_reference(self, target.as_ref(), cx) else { return; };
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let payload = match target.as_ref().map_or_else(|| image_test_payload(editor, cx),
            |target| condition_image_payload(target, self, cx)) {
            Ok(payload) => payload,
            Err(error) => {
                self.region_capture_error = Some(error);
                cx.notify();
                return;
            }
        };
        if payload.image != image { return; }
        let Some(basis) = VisualFeedbackReceipt::capture(editor, target, cx) else { return; };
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
        let image_generation = self.image_preview_request.clone();
        let native = self.native_host;
        let popout = self.popout;
        let host = self.host;
        let token = Arc::new(());
        let reference_revision = self.begin_image_test_reference(&image, cx);
        self.image_picker = Some(token.clone());
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            // The matcher polls this predicate while scanning. Keep it to
            // in-memory ownership checks so each pixel remains inexpensive.
            let cancelled = || !worker_mount.is_current() || worker_admission.is_fenced()
                || worker_visibility.request_revision.load(Ordering::Acquire) != revision;
            if cancelled() { return None; }
            let assets = store.image_refs();
            if cancelled() { return None; }
            match assets {
                Ok(assets) if managed_image_is_available(&payload.image, &assets) => {}
                Ok(_) => return Some(Err("The reference image is no longer in the managed library.".into())),
                Err(error) => return Some(Err(error.to_string())),
            }
            #[cfg(windows)]
            {
                use multi_launcher::mkmacro::{
                    ProductionVisualSearch, WindowsScreenCaptureBackend,
                };
                let search = ProductionVisualSearch::new(
                    store,
                    Arc::new(WindowsScreenCaptureBackend::bounded()),
                );
                Some(
                    search
                        .search_cancellable(macro_id, &payload, &cancelled)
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
                    || !image_test_generation_current(&image_generation, &pane.image_preview_request)
                    || !pane.image_test_reference_current(&image, &reference_revision)
                    || !pane.in_host(window)
                    || pane.native_host != native
                    || admission.is_fenced()
                    || visibility.request_revision.load(Ordering::Acquire) != revision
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
                    || !basis.matches_image(pane, cx, &image)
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
                                        let overlay = root
                                            .mkmacro_region_overlay
                                            .get_or_init(Default::default);
                                        preview = Some(overlay.preview(bounds));
                                    },
                                );
                            }
                            if preview.is_some() {
                                pane.set_visual_test_feedback(basis.clone(), "Image found".into(), cx);
                            }
                        }
                        ImageTestResult::NotFound => {
                            pane.set_visual_test_feedback(basis.clone(), "Image not found".into(), cx)
                        }
                        ImageTestResult::Error(error) => pane.set_visual_test_feedback(basis.clone(), error, cx),
                    }
                }
                if preview.is_some() {
                    pane.image_picker = Some(token.clone());
                    cx.notify();
                }
            });
            if let Some(operation) = preview {
                loop {
                    let current = view.update(cx, |pane, cx| {
                        image_test_token_current(pane.image_picker.as_ref(), &token)
                            && image_test_generation_current(&image_generation, &pane.image_preview_request)
                            && basis.matches_image(pane, cx, &image)
                    });
                    if operation.poll_selection().is_some()
                        || !current
                        || !mount.is_current()
                        || admission.is_fenced()
                        || visibility.request_revision.load(Ordering::Acquire) != revision
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                }
            }
            let _ = view.update(cx, |pane, cx| {
                if image_test_token_current(pane.image_picker.as_ref(), &token) {
                    pane.image_picker = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ImageTestResult, classify_image_test, dispatch_image_test_preview,
        image_condition_payload, image_test_generation_current, image_test_receipt_current,
        image_test_token_current, managed_image_is_available, utility_mount, visual_action_matches,
    };
    use multi_launcher::mkmacro::{ImageSearchMatch, MkImageRef, MkPoint, ScreenRect};
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn visual_feedback_rejects_changed_image_and_equal_text_with_a_different_target_kind() {
        use super::super::super::action_draft::{self, ClickTarget, Payload};
        use multi_launcher::mkmacro::{MkAction, MkCoordinateTarget, MkImageRef};

        let MkAction::ImageFind(mut image) = action_draft::Kind::ImageFind.default_action() else { panic!() };
        image.image = MkImageRef::new("hit.png").unwrap();
        let draft = Payload::from_action(MkAction::ImageFind(image)).unwrap();
        let mut fields = draft.values();
        let compose = |fields: &[String]| draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).ok();
        let expected = compose(&fields).unwrap();
        assert!(visual_action_matches(&expected, compose(&fields)));
        fields[10] = "miss.png".into();
        assert!(!visual_action_matches(&expected, compose(&fields)));

        let mut draft = Payload::from_action(MkAction::PixelCheck {
            target: MkCoordinateTarget::Screen { point: MkPoint::default() },
            color: "#123456".into(), tolerance: 0,
        }).unwrap();
        let mut fields = draft.values();
        fields[action_draft::CLICK_PROCESS] = "hit.png".into();
        let compose = |draft: &Payload| draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()).ok();
        let expected = compose(&draft).unwrap();
        let Payload::PixelCheck(pixel) = &mut draft else { panic!() };
        pixel.select_target(ClickTarget::Image);
        assert!(!visual_action_matches(&expected, compose(&draft)));
    }

    #[::core::prelude::v1::test]
    fn image_test_rejects_replaced_library_generation() {
        let issued = std::rc::Rc::new(());
        assert!(image_test_generation_current(&issued, &issued.clone()));
        assert!(!image_test_generation_current(&issued, &std::rc::Rc::new(())));
    }

    #[::core::prelude::v1::test]
    fn condition_test_preserves_visual_settings_without_action_outputs() {
        use multi_launcher::mkmacro::{AlphaPolicy, MkImageRef, MkImageSearchCondition, ReturnPoint, SearchRegion};
        let search = MkImageSearchCondition {
            image: MkImageRef::new("reference.png").unwrap(),
            region: SearchRegion::Monitor { index: 2 },
            tolerance: 37,
            alpha: AlphaPolicy::Ignore,
            return_point: ReturnPoint::TopLeft,
        };
        let payload = image_condition_payload(search.clone()).unwrap();
        assert_eq!(payload.image, search.image);
        assert_eq!(payload.region, search.region);
        assert_eq!(payload.tolerance, search.tolerance);
        assert_eq!(payload.alpha, search.alpha);
        assert_eq!(payload.return_point, search.return_point);
    }

    #[::core::prelude::v1::test]
    fn image_test_and_crop_require_a_current_managed_reference() {
        let selected = MkImageRef::new("selected.png").unwrap();
        let unrelated = MkImageRef::new("other.png").unwrap();
        let case_variant = MkImageRef::new("SELECTED.png").unwrap();
        assert!(!managed_image_is_available(&selected, &[]));
        assert!(!managed_image_is_available(&selected, &[unrelated.clone(), case_variant]));
        assert!(!managed_image_is_available(&MkImageRef::default(), &[MkImageRef::default()]));
        assert!(managed_image_is_available(&selected, &[unrelated.clone(), selected.clone()]));
        // A reference that disappears after rendering must fail the same dispatch gate.
        assert!(!managed_image_is_available(&selected, &[unrelated]));
    }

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
