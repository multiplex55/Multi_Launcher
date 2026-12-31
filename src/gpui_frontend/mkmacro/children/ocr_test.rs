use super::*;
use gpui_kit::RenderImage;
use multi_launcher::hotkey::launcher_invocation::exclusive_owners;
use multi_launcher::mkmacro::{
    MkAction, MkOcrLanguage, MkOcrSearchSpec, OcrBackend, OcrRegionDocument, ScreenCaptureBackend,
    ScreenRect, SearchRegion, recognize_region, search_document,
};
use std::{sync::atomic::Ordering, time::Duration};
use super::image_test::VisualTestBasis;

pub(super) fn language_unavailable(tag: Option<&str>, languages: &[multi_launcher::mkmacro::OcrLanguageInfo]) -> bool {
    tag.is_some_and(|tag| !languages.iter().any(|language| language.tag.eq_ignore_ascii_case(tag)))
}

#[derive(Clone, Debug, PartialEq)]
struct TestSpec {
    region: SearchRegion,
    language: MkOcrLanguage,
    search: Option<MkOcrSearchSpec>,
}

impl TestSpec {
    fn matches_current(&self, current: Option<Self>) -> bool {
        current.as_ref() == Some(self)
    }
}

fn test_spec(action: &MkAction) -> Option<TestSpec> {
    match action {
        MkAction::OcrFindText(p) => Some(TestSpec {
            region: p.search.region.clone(),
            language: p.search.language.clone(),
            search: Some(p.search.clone()),
        }),
        MkAction::OcrClickText(p) => Some(TestSpec {
            region: p.search.region.clone(),
            language: p.search.language.clone(),
            search: Some(p.search.clone()),
        }),
        MkAction::OcrReadText(p) => Some(TestSpec {
            region: p.region.clone(),
            language: p.language.clone(),
            search: None,
        }),
        _ => None,
    }
}

fn editor_spec(editor: &Editor, cx: &App) -> Result<TestSpec, String> {
    if !matches!(editor.payload, action_draft::Payload::Ocr { .. })
        || editor
            .fields
            .iter()
            .any(|field| field.read(cx).has_active_composition())
    {
        return Err("The OCR action is no longer available.".into());
    }
    let values: Vec<_> = editor
        .fields
        .iter()
        .take(editor.payload_field_count)
        .map(|field| field.read(cx).value())
        .collect();
    let fields: Vec<_> = values.iter().map(|value| value.as_str()).collect();
    let action = editor.payload.compose(&fields).map_err(str::to_owned)?;
    test_spec(&action).ok_or_else(|| "The OCR action changed.".into())
}

fn condition_spec(target: &super::condition::VisualTarget, pane: &Pane, cx: &App) -> Result<TestSpec, String> {
    let Some(multi_launcher::mkmacro::MkCondition::OcrTextSearch { search, .. }) =
        target.test_condition(pane, cx) else { return Err("The OCR condition changed.".into()); };
    Ok(ocr_condition_spec(search))
}

fn ocr_condition_spec(search: multi_launcher::mkmacro::MkOcrSearchCondition) -> TestSpec {
    TestSpec { region: search.search.region.clone(), language: search.search.language.clone(),
        search: Some(search.search) }
}

fn test_basis_current(basis: &VisualTestBasis, spec: &TestSpec, pane: &Pane, cx: &App) -> bool {
    if !basis.matches(pane, cx) {
        return false;
    }
    let current = match basis {
        VisualTestBasis::Action(_) => pane.editor.as_ref().and_then(|editor| editor_spec(editor, cx).ok()),
        VisualTestBasis::Condition(target) => condition_spec(target, pane, cx).ok(),
    };
    spec.matches_current(current)
}

#[derive(Debug)]
struct TestResult {
    recognized: OcrRegionDocument,
    search: Option<multi_launcher::mkmacro::OcrSearchResult>,
    pixels: Option<image_025::RgbaImage>,
}

// Authoring only captures and recognizes once. Click settings, wait policies,
// and output variables are never executed or written by this path.
fn run_test(
    capture: &dyn ScreenCaptureBackend,
    ocr: &dyn OcrBackend,
    spec: &TestSpec,
    cancelled: &dyn Fn() -> bool,
) -> Result<TestResult, String> {
    let recognized = recognize_region(capture, ocr, &spec.region, &spec.language, cancelled)
        .map_err(|error| error.to_string())?;
    let search = spec
        .search
        .as_ref()
        .map(|search| {
            search_document(
                &recognized.document,
                &search.text,
                search.match_mode,
                search.case_sensitive,
                search.occurrence,
            )
            .map_err(|error| error.to_string())
        })
        .transpose()?;
    let pixels = preview_pixels(&recognized, search.as_ref());
    Ok(TestResult {
        recognized,
        search,
        pixels,
    })
}

pub(super) struct OcrTestPreview {
    identity: Rc<()>,
    macro_id: u64,
    basis: VisualTestBasis,
    spec: TestSpec,
    result: Result<TestResult, String>,
    image: Option<Arc<RenderImage>>,
    text: Option<Entity<TextareaState>>,
    geometry_message: Option<String>,
}

impl OcrTestPreview {
    fn current(&self, pane: &Pane, cx: &App) -> bool {
        pane.manager.upgrade().is_some_and(|manager| manager.read(cx).selected == Some(self.macro_id))
            && test_basis_current(&self.basis, &self.spec, pane, cx)
    }
}

// Bounds are in virtual-desktop coordinates. Draw only the portions of each
// outline that intersect the captured frame, including on negative monitors.
fn outline(
    image: &mut image::RgbaImage,
    origin: (i32, i32),
    rect: ScreenRect,
    color: [u8; 4],
    stroke: i64,
) {
    let x0 = i64::from(rect.x) - i64::from(origin.0);
    let y0 = i64::from(rect.y) - i64::from(origin.1);
    let x1 = x0 + i64::from(rect.width);
    let y1 = y0 + i64::from(rect.height);
    let left = x0.max(0);
    let top = y0.max(0);
    let right = x1.min(i64::from(image.width()));
    let bottom = y1.min(i64::from(image.height()));
    for y in top..bottom {
        if y - y0 < stroke || y1 - y <= stroke {
            for x in left..right {
                image.put_pixel(x as u32, y as u32, image::Rgba(color));
            }
        } else {
            for x in left..right.min(x0 + stroke) {
                image.put_pixel(x as u32, y as u32, image::Rgba(color));
            }
            for x in left.max(x1 - stroke)..right {
                image.put_pixel(x as u32, y as u32, image::Rgba(color));
            }
        }
    }
}

fn preview_pixels(
    recognized: &OcrRegionDocument,
    search: Option<&multi_launcher::mkmacro::OcrSearchResult>,
) -> Option<image_025::RgbaImage> {
    let capture = &recognized.capture;
    let mut image = capture.image.clone();
    for line in &recognized.document.lines {
        if let Some(bounds) = line.bounds() {
            outline(&mut image, capture.origin, bounds, [255, 255, 0, 255], 1);
        }
        for word in &line.words {
            outline(
                &mut image,
                capture.origin,
                word.bounds,
                [80, 190, 255, 255],
                1,
            );
        }
    }
    if let Some(selected) = search.and_then(|search| search.selected.as_ref()) {
        outline(
            &mut image,
            capture.origin,
            selected.bounds,
            [0, 255, 0, 255],
            3,
        );
    }
    crate::gpui_frontend::screenshot_editor::bgra_for_render_image(&image)
}

fn token_current(active: Option<&Arc<()>>, token: &Arc<()>) -> bool {
    active.is_some_and(|active| Arc::ptr_eq(active, token))
}

impl Pane {
    pub(super) fn ensure_ocr_languages(&mut self, cx: &mut Context<Self>) {
        let needed = self.editor.as_ref().is_some_and(|editor| {
            matches!(editor.payload, action_draft::Payload::Ocr { .. })
                || editor.condition.as_ref().is_some_and(|tree| tree.contains_ocr())
        });
        if needed && self.ocr_languages.is_none() && self.ocr_language_request.is_none() {
            self.refresh_ocr_languages(cx);
        }
    }

    pub(super) fn nested_ocr_language_controls(&self, target: super::condition::VisualTarget,
        cx: &mut Context<Self>) -> AnyElement
    {
        let refresh_target = target.clone();
        let mut form = div().id(("nested-ocr-languages", target.node_id())).flex().flex_col().gap_1()
            .child(Button::new(("nested-ocr-refresh", target.node_id())).label("Refresh installed languages").small()
                .disabled(!self.interactive(cx) || self.ocr_language_request.is_some())
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if pane.in_host(window) && pane.interactive(cx)
                        && pane.ocr_language_request.is_none() && refresh_target.current_ocr(pane, cx)
                    {
                        pane.refresh_ocr_languages(cx);
                    }
                })));
        if self.ocr_language_request.is_some() {
            form = form.child(Label::new("Loading installed OCR languages…").id("nested-ocr-loading"));
        }
        match &self.ocr_languages {
            Some(Err(error)) => form = form.child(Label::new(error.clone()).id("nested-ocr-language-error")),
            Some(Ok(languages)) => {
                let selected = target.all_fields(self, cx).and_then(|fields| {
                    (fields.get(11)?.read(cx).value().as_str() == "Language tag")
                        .then(|| fields.get(12).map(|field| field.read(cx).value().to_string())).flatten()
                });
                if language_unavailable(selected.as_deref(), languages) {
                    form = form.child(Label::new(format!("OCR language '{}' is not currently installed.",
                        selected.as_deref().unwrap_or_default())).id("nested-ocr-language-unavailable"));
                }
                let generation = self.ocr_language_generation.clone();
                for (index, language) in languages.iter().enumerate() {
                    let tag = language.tag.clone();
                    let generation = generation.clone();
                    let target = target.clone();
                    form = form.child(Button::new(("nested-ocr-language", index as u64))
                        .label(format!("{} ({})", language.display_name, language.tag)).small()
                        .disabled(!self.interactive(cx)).on_click(cx.listener(move |pane, _, window, cx| {
                            if !pane.interactive(cx) || !Rc::ptr_eq(&generation, &pane.ocr_language_generation)
                                || pane.ocr_language_request.is_some()
                                || !pane.ocr_languages.as_ref().and_then(|r| r.as_ref().ok())
                                    .is_some_and(|items| items.iter().any(|item| item.tag.eq_ignore_ascii_case(&tag)))
                            { return; }
                            // The target validates the exact leaf and its field revision before either input changes.
                            if target.set_ocr_language(pane, &tag, window, cx) { cx.notify(); }
                        })));
                }
            }
            None => {}
        }
        form.into_any_element()
    }

    pub(super) fn nested_ocr_test_control(&self, target: super::condition::VisualTarget,
        cx: &mut Context<Self>) -> AnyElement
    {
        let click_target = target.clone();
        let mut form = div().id(("nested-ocr-test", target.node_id())).flex().flex_col().gap_1()
            .child(Button::new(("nested-test-ocr", target.node_id())).label("Test OCR").small()
                .disabled(!self.interactive(cx) || condition_spec(&target, self, cx).is_err())
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.start_ocr_test(Some(click_target.clone()), window, cx);
                })));
        if let Some(preview) = self.ocr_test_preview.as_ref().filter(|preview| {
            matches!(&preview.basis, VisualTestBasis::Condition(issued) if issued.same_target(&target))
                && test_basis_current(&preview.basis, &preview.spec, self, cx)
        }) {
            match &preview.result {
                Err(error) => form = form.child(Label::new(error.clone()).whitespace_normal()),
                Ok(result) => {
                    form = form.child(Label::new(format!("Recognized language: {}",
                        result.recognized.document.recognized_language.as_deref().unwrap_or("unknown"))));
                    if let Some(search) = &result.search {
                        form = form.child(Label::new(format!("Matches: {}", search.match_count)));
                    }
                    let identity = preview.identity.clone();
                    let mount = self.mount.clone();
                    form = form.child(Button::new(("nested-ocr-geometry", target.node_id()))
                        .label("Show OCR Geometry on Desktop").small().disabled(!self.interactive(cx))
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if mount.is_current() && mount.matches(&pane.mount) {
                                pane.show_ocr_geometry(&identity, window, cx);
                            }
                        })));
                    if let Some(message) = &preview.geometry_message {
                        form = form.child(Label::new(message.clone()).whitespace_normal());
                    }
                    if let Some(image) = &preview.image {
                        let capture = &result.recognized.capture.image;
                        let scale = (480.0 / capture.width().max(1) as f32).min(1.0);
                        form = form.child(gpui::img(image.clone()).w(px(capture.width() as f32 * scale))
                            .h(px(capture.height() as f32 * scale)));
                    }
                    if let Some(text) = &preview.text { form = form.child(Textarea::new(text).aria_label("Recognized text")); }
                }
            }
        }
        form.into_any_element()
    }

    fn show_ocr_geometry(
        &mut self,
        identity: &Rc<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.interactive(cx) || !self.in_host(window) || exclusive_owners() != 0 {
            return;
        }
        let Some(preview) = self.ocr_test_preview.as_ref().filter(|preview| {
            Rc::ptr_eq(&preview.identity, identity)
                && preview.current(self, cx)
        }) else {
            return;
        };
        let Ok(result) = &preview.result else { return };
        let plan = multi_launcher::gui::mkmacro_dialog::visual_overlay::plan_ocr_debug_overlay(
            result.recognized.capture.rect(),
            &result.recognized.document,
            result
                .search
                .as_ref()
                .and_then(|search| search.selected.as_ref()),
        );
        let truncated = plan.truncated_rects;
        let identity = identity.clone();
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if root.ocr_session.is_some()
            || root
                .mkmacro_region_overlay
                .get()
                .is_some_and(|overlay| overlay.has_pending_selector())
        {
            return;
        }
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let native = self.native_host;
        let popout = self.popout;
        let mount = self.mount.clone();
        let operation = root
            .mkmacro_region_overlay
            .get_or_init(Default::default)
            .preview_ocr_debug(plan);
        if let Some(preview) = self.ocr_test_preview.as_mut() {
            preview.geometry_message = Some(if truncated == 0 {
                "Showing OCR geometry on the desktop".into()
            } else {
                format!(
                    "Showing OCR geometry; {truncated} rectangles were omitted by the debug cap"
                )
            });
        }
        cx.notify();
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            loop {
                let Some(view) = weak.upgrade() else { break };
                let current = view
                    .update(cx, |pane, cx| {
                        mount.is_current()
                            && mount.matches(&pane.mount)
                            && pane.native_host == native
                            && !admission.is_fenced()
                            && json_utility::native_host_current(
                                &visibility,
                                revision,
                                native,
                                popout,
                            )
                            && pane
                                .root
                                .upgrade()
                                .is_some_and(|root| root.read(cx).ocr_session.is_none())
                            && pane
                                .ocr_test_preview
                                .as_ref()
                                .is_some_and(|preview| Rc::ptr_eq(&preview.identity, &identity) && preview.current(pane, cx))
                    });
                if !current {
                    break;
                }
                if let Some(outcome) = operation.poll_selection() {
                    if let Err(error) = outcome {
                        let _ = view.update(cx, |pane, cx| {
                            if let Some(preview) = pane
                                .ocr_test_preview
                                .as_mut()
                                .filter(|preview| Rc::ptr_eq(&preview.identity, &identity))
                            {
                                preview.geometry_message = Some(error);
                                cx.notify();
                            }
                        });
                    }
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
        })
        .detach();
    }

    pub(super) fn ocr_test_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = self.editor.as_ref() else {
            return Empty.into_any_element();
        };
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let enabled = self.interactive(cx) && editor_spec(editor, cx).is_ok();
        let mut form = div()
            .id("mkmacro-ocr-test")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                Button::new("mkmacro-test-ocr")
                    .label("Test OCR")
                    .small()
                    .disabled(!enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if mount.is_current()
                            && mount.matches(&pane.mount)
                            && pane
                                .editor
                                .as_ref()
                                .is_some_and(|editor| editor.comment.entity_id() == draft)
                        {
                            pane.start_ocr_test(None, window, cx);
                        }
                    })),
            );
        if let Some(preview) = self
            .ocr_test_preview
            .as_ref()
            .filter(|preview| matches!(preview.basis, VisualTestBasis::Action(_))
                && test_basis_current(&preview.basis, &preview.spec, self, cx))
        {
            match &preview.result {
                Err(error) => form = form.child(Label::new(error.clone()).whitespace_normal()),
                Ok(result) => {
                    form = form.child(Label::new(format!(
                        "Recognized language: {}",
                        result
                            .recognized
                            .document
                            .recognized_language
                            .as_deref()
                            .unwrap_or("unknown")
                    )));
                    if let Some(search) = &result.search {
                        form = form.child(Label::new(format!("Matches: {}", search.match_count)));
                        form = form.child(
                            Label::new(match &search.selected {
                                Some(selected) => format!(
                                    "Selected #{} at ({}, {}): {}",
                                    selected.occurrence,
                                    selected.center.x,
                                    selected.center.y,
                                    selected.text
                                ),
                                None => "No selected match".into(),
                            })
                            .whitespace_normal(),
                        );
                    }
                    let identity = preview.identity.clone();
                    let mount = self.mount.clone();
                    form = form.child(
                        Button::new("mkmacro-ocr-geometry")
                            .label("Show OCR Geometry on Desktop")
                            .small()
                            .disabled(!self.interactive(cx))
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if mount.is_current() && mount.matches(&pane.mount) {
                                    pane.show_ocr_geometry(&identity, window, cx);
                                }
                            })),
                    );
                    if let Some(message) = &preview.geometry_message {
                        form = form.child(Label::new(message.clone()).whitespace_normal());
                    }
                    if let Some(image) = &preview.image {
                        let capture = &result.recognized.capture.image;
                        let scale = (480.0 / capture.width().max(1) as f32).min(1.0);
                        form = form.child(
                            gpui::img(image.clone())
                                .w(px(capture.width() as f32 * scale))
                                .h(px(capture.height() as f32 * scale)),
                        );
                    }
                    form = form.child(Label::new("Recognized text"));
                    if let Some(text) = &preview.text {
                        form = form.child(Textarea::new(text).aria_label("Recognized text"));
                    }
                }
            }
        }
        form.into_any_element()
    }

    fn start_ocr_test(&mut self, target: Option<super::condition::VisualTarget>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) || self.image_picker.is_some() {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let Ok(spec) = target.as_ref().map_or_else(|| editor_spec(editor, cx), |target| condition_spec(target, self, cx)) else {
            return;
        };
        let basis = target.map_or_else(
            || VisualTestBasis::Action(EditorDraftReceipt::capture(editor, &editor.fields, cx)),
            VisualTestBasis::Condition);
        let Some(manager) = self.manager.upgrade() else {
            return;
        };
        let Some(macro_id) = manager.read(cx).selected else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if exclusive_owners() != 0
            || root.ocr_session.is_some()
            || root
                .mkmacro_region_overlay
                .get()
                .is_some_and(|overlay| overlay.has_pending_selector())
        {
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
        self.ocr_test_preview = None;
        self.region_capture_error = None;
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let worker_spec = spec.clone();
        let task = cx.background_executor().spawn(async move {
            let cancelled = || {
                !worker_mount.is_current()
                    || worker_admission.is_fenced()
                    || exclusive_owners() != 0
            };
            if cancelled() {
                return None;
            }
            #[cfg(windows)]
            {
                use multi_launcher::mkmacro::{WindowsOcrBackend, WindowsScreenCaptureBackend};
                Some(run_test(
                    &WindowsScreenCaptureBackend::bounded(),
                    &WindowsOcrBackend::new(),
                    &worker_spec,
                    &cancelled,
                ))
            }
            #[cfg(not(windows))]
            {
                let _ = worker_spec;
                Some(Err("OCR is available only on Windows.".into()))
            }
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !token_current(pane.image_picker.as_ref(), &token) {
                    return;
                }
                pane.image_picker = None;
                cx.notify();
                if !mount.is_current()
                    || !mount.matches(&pane.mount)
                    || !pane.in_host(window)
                    || pane.native_host != native
                    || admission.is_fenced()
                    || exclusive_owners() != 0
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
                    || !test_basis_current(&basis, &spec, pane, cx)
                {
                    return;
                }
                if let Some(mut result) = result {
                    let image = result
                        .as_mut()
                        .ok()
                        .and_then(|result| result.pixels.take())
                        .map(|pixels| {
                            Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)]))
                        });
                    let text = result.as_ref().ok().map(|result| {
                        let value = result.recognized.document.recognized_text();
                        cx.new(|cx| {
                            let mut text = TextareaState::new(window, cx)
                                .auto_grow(6, 12)
                                .default_value(value);
                            text.set_readonly(true, cx);
                            text
                        })
                    });
                    pane.ocr_test_preview = Some(OcrTestPreview {
                        identity: Rc::new(()),
                        macro_id,
                        basis,
                        spec,
                        result,
                        image,
                        text,
                        geometry_message: None,
                    });
                }
            });
            let _ = view.update(cx, |pane, cx| {
                if token_current(pane.image_picker.as_ref(), &token) {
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
    use super::*;

    #[::core::prelude::v1::test]
    fn unavailable_language_preserves_auto_and_matches_tags_case_insensitively() {
        let languages = [multi_launcher::mkmacro::OcrLanguageInfo {
            tag: "en-US".into(), display_name: "English".into(),
        }];
        assert!(!language_unavailable(None, &languages));
        assert!(!language_unavailable(Some("EN-us"), &languages));
        assert!(language_unavailable(Some("fr-CA"), &languages));
        assert!(language_unavailable(Some(""), &languages));
        assert!(language_unavailable(Some("en-US"), &[]));
    }
    use image::RgbaImage;
    use multi_launcher::mkmacro::{
        ExecResult, MkOcrClickPayload, MkOcrFindPayload, MkOcrMatchMode, MkOcrOccurrence,
        MkOcrReadPayload, OcrDocument, OcrLanguageInfo, OcrLine, OcrWord,
    };
    use std::sync::Mutex;

    #[::core::prelude::v1::test]
    fn nested_ocr_test_uses_exact_condition_search_without_action_outputs() {
        use multi_launcher::mkmacro::{MkOcrSearchCondition, MkOcrMatchMode, MkOcrOccurrence};
        let search = MkOcrSearchSpec {
            text: "hello".into(),
            region: SearchRegion::Monitor { index: 3 },
            language: MkOcrLanguage::LanguageTag("en-US".into()),
            match_mode: MkOcrMatchMode::WholeWordPhrase,
            case_sensitive: true,
            occurrence: MkOcrOccurrence::Nth(2),
        };
        let spec = ocr_condition_spec(MkOcrSearchCondition { search: search.clone() });
        assert_eq!(spec.region, search.region);
        assert_eq!(spec.language, search.language);
        assert_eq!(spec.search, Some(search));
    }

    #[derive(Default)]
    struct Capture {
        regions: Mutex<Vec<SearchRegion>>,
    }

    impl ScreenCaptureBackend for Capture {
        fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
            Ok(ScreenRect::new(-20, 0, 40, 10))
        }
        fn region_bounds(&self, region: &SearchRegion) -> ExecResult<ScreenRect> {
            self.regions.lock().unwrap().push(region.clone());
            Ok(ScreenRect::new(-20, 0, 20, 10))
        }
        fn capture_rect(&self, _: ScreenRect, _: &dyn Fn() -> bool) -> ExecResult<RgbaImage> {
            Ok(RgbaImage::new(20, 10))
        }
    }

    #[derive(Default)]
    struct Ocr {
        languages: Mutex<Vec<MkOcrLanguage>>,
    }

    impl OcrBackend for Ocr {
        fn available_languages(&self) -> ExecResult<Vec<OcrLanguageInfo>> {
            Ok(Vec::new())
        }
        fn max_image_dimension(&self) -> ExecResult<u32> {
            Ok(100)
        }
        fn recognize(
            &self,
            image: &RgbaImage,
            language: &MkOcrLanguage,
            _: &dyn Fn() -> bool,
        ) -> ExecResult<OcrDocument> {
            self.languages.lock().unwrap().push(language.clone());
            Ok(OcrDocument {
                recognized_language: Some("en-US".into()),
                image_width: image.width(),
                image_height: image.height(),
                lines: vec![OcrLine {
                    text: "Ready ready".into(),
                    words: vec![
                        OcrWord {
                            text: "Ready".into(),
                            bounds: ScreenRect::new(1, 1, 5, 5),
                        },
                        OcrWord {
                            text: "ready".into(),
                            bounds: ScreenRect::new(8, 1, 5, 5),
                        },
                    ],
                }],
            })
        }
    }

    #[::core::prelude::v1::test]
    fn authoring_uses_exact_region_language_and_search_without_executing_action() {
        let capture = Capture::default();
        let ocr = Ocr::default();
        let search = MkOcrSearchSpec {
            text: "ready".into(),
            region: SearchRegion::Monitor { index: 2 },
            language: MkOcrLanguage::LanguageTag("en-US".into()),
            match_mode: MkOcrMatchMode::WholeWordPhrase,
            case_sensitive: true,
            occurrence: MkOcrOccurrence::Nth(1),
        };
        for action in [
            MkAction::OcrFindText(MkOcrFindPayload {
                search: search.clone(),
                ..Default::default()
            }),
            MkAction::OcrClickText(MkOcrClickPayload {
                search: search.clone(),
                ..Default::default()
            }),
        ] {
            let spec = test_spec(&action).unwrap();
            let result = run_test(&capture, &ocr, &spec, &|| false).unwrap();
            assert_eq!(result.recognized.document.recognized_text(), "Ready ready");
            assert_eq!(result.recognized.capture.origin, (-20, 0));
            assert!(result.pixels.is_some());
            let search = result.search.unwrap();
            assert_eq!(search.match_count, 1);
            assert_eq!(search.selected.unwrap().bounds.x, -12);
        }
        assert_eq!(
            *capture.regions.lock().unwrap(),
            vec![search.region.clone(); 2]
        );
        assert_eq!(
            *ocr.languages.lock().unwrap(),
            vec![search.language.clone(); 2]
        );
    }

    #[::core::prelude::v1::test]
    fn typed_search_changes_invalidate_action_and_condition_previews() {
        use multi_launcher::mkmacro::MkOcrSearchCondition;
        let search = MkOcrSearchSpec {
            text: "ready".into(),
            region: SearchRegion::Monitor { index: 2 },
            language: MkOcrLanguage::LanguageTag("en-US".into()),
            match_mode: MkOcrMatchMode::Contains,
            case_sensitive: false,
            occurrence: MkOcrOccurrence::First,
        };
        let action_spec = |search: &MkOcrSearchSpec| {
            test_spec(&MkAction::OcrFindText(MkOcrFindPayload {
                search: search.clone(),
                ..Default::default()
            }))
            .unwrap()
        };
        let condition_spec = |search: &MkOcrSearchSpec| {
            ocr_condition_spec(MkOcrSearchCondition { search: search.clone() })
        };
        let action = action_spec(&search);
        let condition = condition_spec(&search);
        assert!(action.matches_current(Some(action_spec(&search))));
        assert!(condition.matches_current(Some(condition_spec(&search))));
        assert!(!action.matches_current(None));

        let changes = [
            MkOcrSearchSpec { match_mode: MkOcrMatchMode::WholeWordPhrase, ..search.clone() },
            MkOcrSearchSpec { case_sensitive: true, ..search.clone() },
            MkOcrSearchSpec { occurrence: MkOcrOccurrence::Nth(2), ..search.clone() },
            MkOcrSearchSpec { region: SearchRegion::Monitor { index: 3 }, ..search.clone() },
            MkOcrSearchSpec { language: MkOcrLanguage::LanguageTag("fr-CA".into()), ..search.clone() },
        ];
        for changed in &changes {
            assert_eq!(changed.text, search.text);
            assert!(!action.matches_current(Some(action_spec(changed))));
            assert!(!condition.matches_current(Some(condition_spec(changed))));
        }

        // A case change selects a different match and draws different geometry.
        let capture = Capture::default();
        let ocr = Ocr::default();
        let insensitive = run_test(&capture, &ocr, &action, &|| false).unwrap();
        let sensitive = run_test(&capture, &ocr, &action_spec(&changes[1]), &|| false).unwrap();
        assert_eq!(insensitive.search.as_ref().unwrap().selected.as_ref().unwrap().bounds.x, -19);
        assert_eq!(sensitive.search.as_ref().unwrap().selected.as_ref().unwrap().bounds.x, -12);
        assert_ne!(insensitive.pixels, sensitive.pixels);
    }

    #[::core::prelude::v1::test]
    fn read_returns_text_without_search_and_cancelled_jobs_do_not_capture() {
        let capture = Capture::default();
        let ocr = Ocr::default();
        let spec = test_spec(&MkAction::OcrReadText(MkOcrReadPayload::default())).unwrap();
        assert!(run_test(&capture, &ocr, &spec, &|| true).is_err());
        assert!(capture.regions.lock().unwrap().is_empty());
        let result = run_test(&capture, &ocr, &spec, &|| false).unwrap();
        assert_eq!(result.recognized.document.recognized_text(), "Ready ready");
        assert!(result.search.is_none());
        assert!(test_spec(&MkAction::Hotkey(Vec::new())).is_none());
    }

    #[::core::prelude::v1::test]
    fn retired_token_cannot_replace_current_result() {
        let old = Arc::new(());
        let current = Arc::new(());
        assert!(!token_current(Some(&current), &old));
        assert!(token_current(Some(&current), &current));
        assert!(!token_current(None, &current));
    }

    #[::core::prelude::v1::test]
    fn preview_outlines_clip_to_the_signed_capture_origin() {
        let mut image = RgbaImage::new(4, 4);
        outline(
            &mut image,
            (-10, -5),
            ScreenRect::new(-12, -4, 5, 2),
            [1, 2, 3, 255],
            1,
        );
        assert_eq!(image.get_pixel(0, 1).0, [1, 2, 3, 255]);
        assert_eq!(image.get_pixel(2, 2).0, [1, 2, 3, 255]);
        assert_eq!(image.get_pixel(3, 1).0, [0, 0, 0, 0]);
        outline(
            &mut image,
            (-10, -5),
            ScreenRect::new(100, 100, 5, 5),
            [9, 9, 9, 255],
            1,
        );
    }
}
