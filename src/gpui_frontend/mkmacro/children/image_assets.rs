use super::*;
use multi_launcher::mkmacro::{ImageImportChoice, ImageImportResult, MkImageRef};
use std::path::PathBuf;

mod preview;
pub(super) use preview::ImageAssetPreview;
mod crop;
pub(super) use crop::ImageCrop;

pub(super) struct PendingImageImport {
    offer: ImageCollisionOffer,
    basis: EditorDraftReceipt,
    preview: Option<CapturePreview>,
    collision: bool,
    target: Option<condition::VisualTarget>,
    name: Option<Entity<InputState>>,
}

#[derive(Clone)]
struct CapturePreview {
    name: Entity<InputState>,
    texture: Arc<gpui::RenderImage>,
}

#[derive(Clone)]
enum ImageSource {
    File(PathBuf),
    Capture(Arc<image::RgbaImage>),
    Crop {
        pixels: Arc<image::RgbaImage>,
        source: MkImageRef,
        expected: Arc<image::RgbaImage>,
    },
}

impl ImageSource {
    // Crops can replace only their original reference, through the crop
    // editor's confirmation. A Save As collision never grants that authority.
    fn can_replace_collision(&self, collision: bool) -> bool {
        collision && !matches!(self, Self::Crop { .. })
    }

    fn permits_publication(&self, choice: Option<&(MkImageRef, ImageImportChoice)>) -> bool {
        match (self, choice) {
            (Self::Crop { source, .. }, Some((target, ImageImportChoice::ReplaceExisting))) => source == target,
            (Self::Crop { .. }, Some((target, ImageImportChoice::SaveAs(name)))) => target == name,
            (Self::Crop { .. }, _) => false,
            _ => true,
        }
    }

    fn same_source(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::File(a), Self::File(b)) => a == b,
            (Self::Capture(a), Self::Capture(b)) => Arc::ptr_eq(a, b),
            (Self::Crop { pixels: a, source: sa, expected: ea }, Self::Crop { pixels: b, source: sb, expected: eb }) =>
                Arc::ptr_eq(a, b) && sa == sb && Arc::ptr_eq(ea, eb),
            _ => false,
        }
    }
}

#[derive(Clone)]
struct ImageCollisionOffer {
    token: Arc<()>,
    source: ImageSource,
    image: MkImageRef,
    mount: utility_mount::MountReceipt,
    native: Option<NativeWindow>,
    revision: u64,
}

impl ImageCollisionOffer {
    fn matches(&self, current: &Self) -> bool {
        Arc::ptr_eq(&self.token, &current.token)
            && self.source.same_source(&current.source)
            && self.image == current.image
            && self.mount.matches(&current.mount)
            && self.native == current.native
            && self.revision == current.revision
    }
}

#[cfg(test)]
mod tests {
    use super::{ImageCollisionOffer, MkImageRef, utility_mount};
    use std::{path::PathBuf, sync::Arc};

    #[::core::prelude::v1::test]
    fn crop_collisions_allow_renaming_but_never_replace_another_reference() {
        use super::{ImageImportChoice, ImageSource};
        let pixels = Arc::new(image::RgbaImage::new(1, 1));
        let source = MkImageRef::new("source.png").unwrap();
        let other = MkImageRef::new("existing.png").unwrap();
        let crop = ImageSource::Crop {
            source: source.clone(), pixels: pixels.clone(), expected: pixels.clone(),
        };
        let overwrite = (source, ImageImportChoice::ReplaceExisting);
        let replace_other = (other.clone(), ImageImportChoice::ReplaceExisting);
        let rename = (other.clone(), ImageImportChoice::SaveAs(other));
        assert!(!crop.can_replace_collision(true));
        assert!(!crop.can_replace_collision(false));
        assert!(!crop.permits_publication(Some(&replace_other)));
        assert!(crop.permits_publication(Some(&overwrite)));
        assert!(crop.permits_publication(Some(&rename)));
        assert!(!crop.permits_publication(None));
        for source in [ImageSource::File("file.png".into()), ImageSource::Capture(pixels)] {
            assert!(source.can_replace_collision(true));
            assert!(!source.can_replace_collision(false));
            assert!(source.permits_publication(Some(&replace_other)));
        }
    }

    #[::core::prelude::v1::test]
    fn search_outputs_guard_both_editors_without_touching_click_metadata() {
        use super::action_draft::{Kind, Payload};
        for (kind, expected) in [
            (Kind::ImageFind, Some(17..21)),
            (Kind::PixelFind, Some(16..20)),
            (Kind::ImageClick, None),
            (Kind::PixelCheck, None),
        ] {
            let draft = Payload::from_action(kind.default_action()).unwrap();
            assert_eq!(super::output_range(&draft), expected);
        }
        assert_eq!(super::output_error(["", "", "", ""]), None);
        assert_eq!(super::output_error([" ", " ", "\t", "y"]), None);
        assert_eq!(super::output_error(["found", "point", "x", "y"]), None);
        for i in 0..4 {
            for j in 0..i {
                let mut names = ["", "", "", ""];
                names[i] = "alias";
                names[j] = "alias";
                assert_eq!(super::output_error(names), Some("Output names must be unique."));
            }
        }
        assert!(super::output_error(["bad name", "", "", ""]).is_some());
        assert!(super::output_error(["", "", " x ", ""]).is_some());
    }

    #[::core::prelude::v1::test]
    fn image_auto_populate_matches_stock_names_and_rejects_blank_found() {
        assert!(super::image_auto_populate_outputs("").is_none());
        assert!(super::image_auto_populate_outputs("  ").is_none());
        let expected = ["button_found", "button_point", "button_x", "button_y"].map(str::to_owned);
        assert_eq!(super::image_auto_populate_outputs("button"), Some(expected.clone()));
        assert_eq!(super::image_auto_populate_outputs("  button_found  "), Some(expected));
        assert_eq!(
            super::image_auto_populate_outputs("button_found_found").unwrap()[0],
            "button_found_found"
        );
        assert_eq!(super::image_auto_populate_outputs("_found").unwrap()[1], "_point");
    }

    #[::core::prelude::v1::test]
    fn image_library_search_is_case_insensitive_and_retains_selection() {
        let image = MkImageRef::new("LoginButton.png").unwrap();
        assert!(super::image_library_matches(&image, "", "login"));
        assert!(super::image_library_matches(&image, "", "button.png"));
        assert!(super::image_library_matches(&image, "LoginButton.png", "other"));
        assert!(!super::image_library_matches(&image, "", "other"));
    }

    #[test]
    fn nested_image_offer_rejects_outer_filename_changes() {
        assert!(super::image_offer_allows_field_change(10, false, false));
        assert!(!super::image_offer_allows_field_change(10, false, true));
        assert!(!super::image_offer_allows_field_change(10, true, false));
        assert!(!super::image_offer_allows_field_change(9, false, false));
    }

    #[test]
    fn reference_capture_blocks_deferred_apply_until_save_or_cancel() {
        assert!(super::image_apply_allowed(false, false, false));
        assert!(!super::image_apply_allowed(true, false, false));
        assert!(!super::image_apply_allowed(false, true, false));
        assert!(!super::image_apply_allowed(false, false, true));
        assert!(!super::image_apply_allowed(false, true, true));
    }

    #[test]
    fn reference_capture_preview_preserves_pixels_and_rejects_replaced_frame() {
        let frame = Arc::new(image::RgbaImage::from_pixel(
            2,
            1,
            image::Rgba([10, 20, 30, 255]),
        ));
        let source = super::ImageSource::Capture(frame.clone());
        assert!(source.same_source(&source.clone()));
        assert!(!source.same_source(&super::ImageSource::Capture(Arc::new((*frame).clone()))));
        let preview = super::capture_thumbnail(&frame).unwrap();
        assert_eq!(preview.get_pixel(0, 0).0, [30, 20, 10, 255]);
        assert_eq!(frame.get_pixel(0, 0).0, [10, 20, 30, 255]);
        assert!(super::capture_thumbnail(&image::RgbaImage::new(0, 0)).is_none());
    }

    #[test]
    fn reference_capture_collision_keeps_original_until_explicit_replace() {
        use multi_launcher::mkmacro::{ImageImportChoice, ImageImportResult, MkMacroStore};
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        let image = MkImageRef::new("reference.png").unwrap();
        let path = store.image_path(&image).unwrap();
        let original = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]));
        let replacement = image::RgbaImage::from_pixel(1, 1, image::Rgba([4, 5, 6, 255]));
        assert!(super::capture_thumbnail(&original).is_some());
        assert!(!path.exists());
        let save = |pixels, choice| {
            store
                .write_captured_png(pixels, image.clone(), choice)
                .unwrap()
        };
        save(&original, ImageImportChoice::SaveAs(image.clone()));
        assert_eq!(
            save(&replacement, ImageImportChoice::SaveAs(image.clone())),
            ImageImportResult::Collision {
                image: image.clone()
            }
        );
        assert_eq!(
            save(&replacement, ImageImportChoice::Cancel),
            ImageImportResult::Cancelled
        );
        assert_eq!(store.validate_image_ref(&image).unwrap(), original);
        save(&replacement, ImageImportChoice::ReplaceExisting);
        assert_eq!(store.validate_image_ref(&image).unwrap(), replacement);
    }

    #[test]
    fn image_collision_offer_rejects_stale_target_source_and_mount() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let offer = ImageCollisionOffer {
            token: Arc::new(()),
            source: super::ImageSource::File(PathBuf::from("source.png")),
            image: MkImageRef::new("target.png").unwrap(),
            mount: mount.clone(),
            native: None,
            revision: 1,
        };
        assert!(offer.matches(&offer.clone()));
        let mut changed = offer.clone();
        changed.token = Arc::new(());
        assert!(!offer.matches(&changed));
        changed = offer.clone();
        changed.source = super::ImageSource::File(PathBuf::from("other.png"));
        assert!(!offer.matches(&changed));
        changed = offer.clone();
        changed.image = MkImageRef::new("other.png").unwrap();
        assert!(!offer.matches(&changed));
        changed = offer.clone();
        changed.revision += 1;
        assert!(!offer.matches(&changed));
        changed = offer.clone();
        changed.mount = owner.attach();
        assert!(!offer.matches(&changed));
        assert!(!super::image_mount_current(&offer.mount, &changed.mount));
    }
}

fn image_mount_current(
    receipt: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
) -> bool {
    receipt.is_current() && receipt.matches(current)
}

fn image_offer_allows_field_change(index: usize, has_preview: bool, is_nested: bool) -> bool {
    index == 10 && !has_preview && !is_nested
}

impl PendingImageImport {
    fn current(&self, pane: &Pane, cx: &App) -> bool {
        image_mount_current(&self.offer.mount, &pane.mount)
            && self.target.as_ref().is_none_or(|target| target.image_field(pane, cx).is_some())
            && pane.editor.as_ref().is_some_and(|editor| {
                editor.comment.entity_id() == self.basis.draft
                    && editor.fields.len() == self.basis.fields.len()
                    && editor
                        .fields
                        .iter()
                        .zip(&self.basis.fields)
                        .enumerate()
                        .all(|(index, (field, (id, value)))| {
                            field.entity_id() == *id
                                && (image_offer_allows_field_change(index, self.preview.is_some(), self.target.is_some())
                                    || field.read(cx).value() == *value)
                                && !field.read(cx).has_active_composition()
                        })
            })
    }
}

fn capture_thumbnail(frame: &image::RgbaImage) -> Option<image_025::RgbaImage> {
    if frame.width() == 0 || frame.height() == 0 {
        return None;
    }
    let scale = (480.0 / f64::from(frame.width()))
        .min(240.0 / f64::from(frame.height()))
        .min(1.0);
    let thumbnail = image::imageops::thumbnail(
        frame,
        (f64::from(frame.width()) * scale).round().max(1.) as u32,
        (f64::from(frame.height()) * scale).round().max(1.) as u32,
    );
    crate::gpui_frontend::screenshot_editor::bgra_for_render_image(&thumbnail)
}

fn image_apply_allowed(selecting: bool, publishing: bool, preview: bool) -> bool {
    !selecting && !publishing && !preview
}

fn image_library_matches(image: &MkImageRef, selected: &str, query: &str) -> bool {
    image.filename() == selected || image.filename().to_lowercase().contains(query)
}

fn image_auto_populate_outputs(found: &str) -> Option<[String; 4]> {
    let found = found.trim();
    if found.is_empty() { return None; }
    let base = found.strip_suffix("_found").unwrap_or(found);
    Some([
        format!("{base}_found"),
        format!("{base}_point"),
        format!("{base}_x"),
        format!("{base}_y"),
    ])
}

fn output_range(payload: &action_draft::Payload) -> Option<std::ops::Range<usize>> {
    match payload {
        action_draft::Payload::Image { kind: action_draft::Kind::ImageFind, .. } => Some(17..21),
        action_draft::Payload::PixelFind(_) => Some(16..20),
        _ => None,
    }
}

fn output_error(names: [&str; 4]) -> Option<&'static str> {
    for (i, name) in names.iter().enumerate() {
        if name.trim().is_empty() { continue; }
        if let Err(reason) = multi_launcher::mkmacro::variables::validate_variable_name(name) {
            return Some(reason);
        }
        if names[..i].contains(name) {
            return Some("Output names must be unique.");
        }
    }
    None
}

impl Editor {
    pub(super) fn search_output_fields(&self) -> Option<&[Entity<InputState>]> {
        self.fields.get(..self.payload_field_count)?.get(output_range(&self.payload)?)
    }

    // Keep legacy payloads readable. Only a newly applied edit needs admission.
    pub(super) fn search_output_error(&self, cx: &App) -> Option<&'static str> {
        let [found, point, x, y] = self.search_output_fields()? else { return None; };
        let names = [found, point, x, y].map(|field| field.read(cx).value());
        output_error(names.each_ref().map(|name| name.as_str()))
    }
}

impl Pane {
    pub(super) fn image_auto_populate_control(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = self.editor.as_ref() else { return Empty.into_any_element(); };
        let Some(fields) = editor.search_output_fields() else { return Empty.into_any_element(); };
        let fields = fields.to_vec();
        let available = image_auto_populate_outputs(fields[0].read(cx).value().as_str()).is_some();
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        div().id("mkmacro-image-outputs").flex().flex_col().gap_1()
            .child(Label::new("Outputs").id("image-outputs-title"))
            .child(Button::new("mkmacro-image-auto-populate").label("Auto Populate").small()
                .disabled(!self.interactive(cx) || !available)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if !pane.interactive(cx) || !pane.in_host(window) || !image_mount_current(&mount, &pane.mount) { return; }
                    let Some(editor) = pane.editor.as_ref().filter(|editor| {
                        editor.comment.entity_id() == draft
                    }) else { return; };
                    if !editor.search_output_fields().is_some_and(|current| {
                        current == fields.as_slice() && current.iter().all(|field| !field.read(cx).has_active_composition())
                    }) { return; }
                    let Some(outputs) = image_auto_populate_outputs(fields[0].read(cx).value().as_str()) else { return; };
                    for (field, value) in fields.iter().zip(outputs) {
                        field.update(cx, |input, cx| input.set_value(value, window, cx));
                    }
                    cx.notify();
                })))
            .when_some(editor.search_output_error(cx), |form, error| {
                form.child(Label::new(error).id("search-output-error").whitespace_normal())
            })
            .child(Label::new("Optional named outputs. Compatibility variables remain available.")
                .id("image-outputs-description"))
            .into_any_element()
    }

    pub(super) fn condition_image_pending(&self, node: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.pending_image_import.as_ref().filter(|pending| {
            pending.target.as_ref().is_some_and(|target| target.node_id() == node)
                && pending.current(self, cx)
        })?;
        let enabled = self.dialog_interactive(cx);
        let mut form = div().id(("condition-image-pending", node)).flex().flex_col().gap_2();
        if let Some(preview) = &pending.preview {
            form = form.child(gpui::img(preview.texture.clone()).w_full().h(px(140.)))
                .child(Input::new(&preview.name).aria_label("Reference PNG filename").disabled(!enabled));
        }
        if let Some(name) = &pending.name {
            form = form.child(Input::new(name).aria_label("Reference PNG filename").disabled(!enabled));
        }
        if pending.collision {
            form = form.child(Label::new(format!("{} already exists.", pending.offer.image.filename())).id("condition-image-collision-message"));
        }
        for (index, (choice, label)) in [("replace", "Replace Existing"), ("save-as", "Save As"), ("cancel", "Cancel")]
            .into_iter().filter(|(choice, _)| *choice != "replace" || pending.offer.source.can_replace_collision(pending.collision)).enumerate()
        {
            let offer = pending.offer.clone();
            form = form.child(Button::new(("condition-image-choice", index as u64))
                .label(if !pending.collision && choice == "save-as" { "Save Reference" } else { label })
                .small().disabled(!enabled).on_click(cx.listener(move |pane, _, window, cx| {
                    pane.resolve_image_collision(&offer, choice, window, cx);
                })));
        }
        Some(form.into_any_element())
    }

    pub(super) fn reference_pending(&self) -> bool {
        self.image_crop.is_some() || self.pending_image_import
            .as_ref()
            .is_some_and(|pending| pending.preview.is_some())
    }

    pub(super) fn image_apply_allowed(&self) -> bool {
        image_apply_allowed(
            self.selecting_region(),
            self.image_picker.is_some(),
            self.reference_pending(),
        )
    }

    pub(super) fn retire_stale_image_offer(&mut self, cx: &App) {
        if self.pending_image_import.as_ref().is_some_and(|pending| {
            self.rehosting
                || !pending.current(self, cx)
                || self.native_host != pending.offer.native
                || !self.root.upgrade().is_some_and(|root| {
                    root.read(cx)
                        .root_visibility
                        .request_revision
                        .load(Ordering::Acquire)
                        == pending.offer.revision
                })
        }) {
            self.pending_image_import = None;
        }
    }

    pub(super) fn capture_image_reference(
        &mut self,
        rect: multi_launcher::mkmacro::ScreenRect,
        basis: EditorDraftReceipt,
        revision: u64,
        permit: crate::gpui_restart::EffectPermit,
        target: Option<condition::VisualTarget>,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let mount = self.mount.clone();
        let host = self.host;
        let native = self.native_host;
        let popout = self.popout;
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            let cancelled = || {
                !worker_mount.is_current()
                    || worker_admission.is_fenced()
                    || !json_utility::native_host_current(
                        &worker_visibility,
                        revision,
                        native,
                        popout,
                    )
            };
            if cancelled() {
                return None;
            }
            #[cfg(windows)]
            let result = {
                use multi_launcher::mkmacro::{ScreenCaptureBackend, WindowsScreenCaptureBackend};
                WindowsScreenCaptureBackend::bounded()
                    .capture_rect(rect, &cancelled)
                    .map_err(|error| error.to_string())
            };
            #[cfg(not(windows))]
            let result: Result<image::RgbaImage, String> =
                Err("Reference capture is available only on Windows.".into());
            Some(result.and_then(|frame| {
                let preview = capture_thumbnail(&frame)
                    .ok_or_else(|| "The captured image could not be displayed.".to_owned())?;
                Ok((Arc::new(frame), preview))
            }))
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !pane
                    .image_picker
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                pane.image_picker = None;
                cx.notify();
                if !image_mount_current(&mount, &pane.mount)
                    || !pane.in_host(window)
                    || pane.native_host != native
                    || !pane.interactive(cx)
                    || admission.is_fenced()
                    || !json_utility::native_host_current(&visibility, revision, native, popout)
                    || !pane
                        .editor
                        .as_ref()
                        .is_some_and(|editor| basis.matches(editor, &editor.fields, cx))
                    || target.as_ref().is_some_and(|target| target.image_field(pane, cx).is_none())
                {
                    return;
                }
                let (pixels, thumbnail) = match result {
                    Some(Ok(capture)) => capture,
                    failure => {
                        if let Some(editor) = pane.editor.as_mut() {
                            editor.error = Some(match failure {
                                Some(Err(error)) => format!("Reference capture failed: {error}"),
                                _ => "Reference capture was cancelled.".into(),
                            });
                        }
                        return;
                    }
                };
                let Ok(image) = MkImageRef::new("reference.png") else {
                    return;
                };
                let name = cx.new(|cx| {
                    InputState::new(window, cx).default_value(image.filename().to_owned())
                });
                pane.pending_image_import = Some(PendingImageImport {
                    offer: ImageCollisionOffer {
                        token: token.clone(),
                        source: ImageSource::Capture(pixels),
                        image,
                        mount: mount.clone(),
                        native,
                        revision,
                    },
                    basis,
                    preview: Some(CapturePreview {
                        name,
                        texture: Arc::new(gpui::RenderImage::new(vec![image_025::Frame::new(
                            thumbnail,
                        )])),
                    }),
                    collision: false,
                    target: target.clone(),
                    name: None,
                });
            });
            let _ = view.update(cx, |pane, cx| {
                if pane
                    .image_picker
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    pane.image_picker = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn image_asset_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.interactive(cx);
        let authoring = self.image_picker.is_some() || self.pending_image_import.is_some() || self.selecting_region();
        let selected = self.editor.as_ref().and_then(|editor| editor.fields.get(10))
            .map(|field| field.read(cx).value().to_string()).unwrap_or_default();
        let query = self.image_browser_query.as_ref()
            .map(|field| field.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let draft = self
            .editor
            .as_ref()
            .map(|editor| editor.comment.entity_id());
        let capture_mount = self.mount.clone();
        let mut form = div()
            .id("mkmacro-image-assets")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("mkmacro-image-capture")
                            .label("Capture Reference Image")
                            .small()
                            .disabled(!enabled || authoring)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if image_mount_current(&capture_mount, &pane.mount)
                                    && pane
                                        .editor
                                        .as_ref()
                                        .map(|editor| editor.comment.entity_id())
                                        == draft
                                    && pane.pending_image_import.is_none() && pane.image_picker.is_none()
                                {
                                    pane.begin_region_operation(true, true, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("mkmacro-image-refresh")
                            .label("Refresh Images")
                            .small()
                            .disabled(!enabled || authoring)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                if pane.interactive(cx) {
                                    pane.refresh_image_assets(cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("mkmacro-image-import")
                            .label("Import PNG")
                            .small()
                            .disabled(!enabled || authoring)
                            .on_click(cx.listener(|pane, _, window, cx| {
                                pane.import_image_asset(window, cx)
                            })),
                    )
                    .child(self.image_crop_button(None, cx)),
            );
        if let Some(query_field) = &self.image_browser_query {
            form = form.child(Label::new("Image Library").id("image-library-title")).child(
                Input::new(query_field).aria_label("Search image assets").disabled(!enabled || authoring)
            );
        }
        let mut rows = div().id("mkmacro-image-library-rows").flex().flex_col()
            .max_h(px(230.)).overflow_y_scroll();
        if let Some(cache) = &self.image_preview {
            rows = rows.track_scroll(cache.library_scroll());
        }
        self.queue_library_thumbnails(&selected, &query, cx);
        if self.image_assets.is_empty() {
            rows = rows.child(Label::new("No managed PNG images are available. Import or capture an image.").id("image-library-empty"));
        } else if !self.image_assets.iter().any(|image| image_library_matches(image, &selected, &query)) {
            rows = rows.child(Label::new("No image assets match this search.").id("image-library-no-matches"));
        }
        for (index, image) in self.image_assets.iter().enumerate()
            .filter(|(_, image)| image_library_matches(image, &selected, &query)) {
            let label = if image.filename() == selected {
                format!("Selected · {}", image.filename())
            } else {
                image.filename().to_owned()
            };
            let selected = image.clone();
            let mount = self.mount.clone();
            let generation = self.image_refresh.clone();
            rows = rows.child(div().flex().items_center().gap_1().h(px(36.)).flex_shrink_0()
                .child(self.library_thumbnail(image)).child(
                Button::new(("mkmacro-image-asset", index as u64))
                    .label(label)
                    .small()
                    .disabled(!enabled || authoring)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if !pane.interactive(cx)
                            || !image_mount_current(&mount, &pane.mount)
                            || !Rc::ptr_eq(&generation, &pane.image_refresh)
                            || !pane.image_assets.contains(&selected)
                        {
                            return;
                        }
                        let Some(editor) = pane.editor.as_ref().filter(|editor| {
                            Some(editor.comment.entity_id()) == draft
                                && matches!(editor.payload, action_draft::Payload::Image { .. })
                        }) else {
                            return;
                        };
                        if editor.fields[10].read(cx).has_active_composition() { return; }
                        editor.fields[10].update(cx, |input, cx| {
                            input.set_value(selected.filename(), window, cx)
                        });
                        pane.refresh_image_preview(cx);
                        cx.notify();
                    })),
            ));
        }
        form = form.child(rows);
        if !selected.is_empty() {
            let reference = MkImageRef::from_filename(selected.clone());
            if !self.image_assets.iter().any(|image| image == &reference) {
                form = form.child(Label::new("Missing reference image. Select, import, or capture a PNG.").id("image-library-missing"));
            }
            form = form.child(self.image_reference_preview(&reference, cx));
            let mount = self.mount.clone();
            let expected = selected;
            form = form.child(Button::new("mkmacro-remove-image-reference").label("Remove Reference").small()
                .disabled(!enabled || authoring)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if !pane.interactive(cx) || !image_mount_current(&mount, &pane.mount)
                        || pane.image_picker.is_some() || pane.pending_image_import.is_some() { return; }
                    let Some(editor) = pane.editor.as_ref().filter(|editor| {
                        Some(editor.comment.entity_id()) == draft
                            && matches!(editor.payload, action_draft::Payload::Image { .. })
                    }) else { return; };
                    let Some(field) = editor.fields.get(10).cloned() else { return; };
                    if field.read(cx).value().as_str() != expected || field.read(cx).has_active_composition() { return; }
                    field.update(cx, |input, cx| input.set_value("", window, cx));
                    cx.notify();
                })));
        }
        if let Some(pending) = self
            .pending_image_import
            .as_ref()
            .filter(|pending| pending.current(self, cx))
        {
            let enabled = self.dialog_interactive(cx);
            if let Some(preview) = &pending.preview {
                form = form
                    .child(gpui::img(preview.texture.clone()).w_full().h(px(140.)))
                    .child(
                        Input::new(&preview.name)
                            .aria_label("Reference PNG filename")
                            .disabled(!enabled),
                    );
            }
            if pending.collision {
                form = form.child(Label::new(format!(
                    "{} already exists. Edit the PNG filename for Save As.",
                    pending.offer.image.filename()
                )).id("image-collision-message"));
            }
            form = form.child(
                div().flex().gap_2().children(
                    [
                        ("replace", "Replace Existing"),
                        ("save-as", "Save As"),
                        ("cancel", "Cancel"),
                    ]
                    .into_iter()
                    .filter(|(choice, _)| *choice != "replace" || pending.offer.source.can_replace_collision(pending.collision))
                    .enumerate()
                    .map(|(index, (choice, label))| {
                        let offer = pending.offer.clone();
                        Button::new(("mkmacro-image-collision", index as u64))
                            .label(if !pending.collision && choice == "save-as" {
                                "Save Reference"
                            } else {
                                label
                            })
                            .small()
                            .disabled(!enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                pane.resolve_image_collision(&offer, choice, window, cx)
                            }))
                    }),
                ),
            );
        }
        form.into_any_element()
    }

    pub(super) fn refresh_image_assets(&mut self, cx: &mut Context<Self>) {
        let Some(store) = self
            .manager
            .upgrade()
            .and_then(|manager| manager.read(cx).store.clone())
        else {
            return;
        };
        let generation = Rc::new(());
        self.image_refresh = generation.clone();
        self.invalidate_image_previews();
        self.refresh_image_preview(cx);
        self.image_assets.clear();
        let mount = self.mount.clone();
        let host = self.host;
        let task = cx
            .background_executor()
            .spawn(async move { store.image_refs() });
        cx.spawn(async move |pane, cx| {
            let result = task.await;
            if let Some(view) = pane.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |pane, _, cx| {
                    if !image_mount_current(&mount, &pane.mount)
                        || !Rc::ptr_eq(&generation, &pane.image_refresh)
                    {
                        return;
                    }
                    match result {
                        Ok(images) => pane.image_assets = images,
                        Err(error) => {
                            if let Some(editor) = pane.editor.as_mut() {
                                editor.error = Some(error.to_string());
                            }
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn import_image_asset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.import_image_asset_for(None, window, cx);
    }

    pub(super) fn import_image_asset_for(
        &mut self, target: Option<condition::VisualTarget>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.in_host(window) || !self.interactive(cx) {
            return;
        }
        if target.as_ref().is_some_and(|target| target.image_field(self, cx).is_none())
            || self.pending_image_import.is_some() || self.image_picker.is_some() || self.selecting_region()
        { return; }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if target.is_none() && !matches!(editor.payload, action_draft::Payload::Image { .. }) {
            return;
        }
        let basis = EditorDraftReceipt::capture(editor, &editor.fields, cx);
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|native| Some(*native) == self.native_host && native_window_is_valid(*native))
        else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let host = self.host;
        let popout = self.popout;
        let mount = self.mount.clone();
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        self.pending_image_import = None;
        let picker = rfd::FileDialog::new()
            .add_filter("PNG images", &["png"])
            .set_parent(&*window);
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current()
                || worker_admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    popout,
                )
            {
                return None;
            }
            picker.pick_file()
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let selected = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !pane
                    .image_picker
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                let current = image_mount_current(&mount, &pane.mount)
                    && pane.in_host(window)
                    && pane.native_host == Some(native)
                    && !admission.is_fenced()
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    )
                    && pane
                        .editor
                        .as_ref()
                        .is_some_and(|editor| basis.matches(editor, &editor.fields, cx))
                    && target.as_ref().is_none_or(|target| target.image_field(pane, cx).is_some());
                pane.image_picker = None;
                if current {
                    if let Some(source) = selected {
                        pane.start_image_import(
                            ImageSource::File(source),
                            None,
                            basis.clone(),
                            None,
                            target.clone(),
                            cx,
                        );
                    }
                }
                cx.notify();
            });
            let _ = view.update(cx, |pane, cx| {
                if pane
                    .image_picker
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    pane.image_picker = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn resolve_image_collision(
        &mut self,
        offer: &ImageCollisionOffer,
        choice: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.dialog_interactive(cx) || !self.in_host(window) || self.native_host != offer.native
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if root.restart_admission.is_fenced()
            || !json_utility::native_host_current(
                &root.root_visibility,
                offer.revision,
                offer.native,
                self.popout,
            )
        {
            return;
        }
        let Some(pending) = self
            .pending_image_import
            .as_ref()
            .filter(|pending| offer.matches(&pending.offer) && pending.current(self, cx))
        else {
            return;
        };
        if choice == "cancel" {
            self.pending_image_import = None;
            cx.notify();
            return;
        }
        let choice = match choice {
            "replace" if pending.offer.source.can_replace_collision(pending.collision) => (
                pending.offer.image.clone(),
                ImageImportChoice::ReplaceExisting,
            ),
            "save-as" => {
                let Some(editor) = self.editor.as_ref() else {
                    return;
                };
                let field = pending
                    .preview
                    .as_ref()
                    .map(|preview| &preview.name)
                    .or(pending.name.as_ref())
                    .or_else(|| match &pending.target {
                        Some(target) => target.image_field(self, cx),
                        None => editor.fields.get(10),
                    });
                let Some(field) = field else { return; };
                if field.read(cx).has_active_composition() {
                    return;
                }
                let name = field.read(cx).value().to_string();
                let Ok(image) = MkImageRef::new(name) else {
                    if let Some(editor) = self.editor.as_mut() {
                        editor.error = Some("Enter a valid PNG filename for Save As.".into());
                    }
                    cx.notify();
                    return;
                };
                (image.clone(), ImageImportChoice::SaveAs(image))
            }
            _ => return,
        };
        let source = pending.offer.source.clone();
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let basis = EditorDraftReceipt::capture(editor, &editor.fields, cx);
        let preview = pending.preview.clone();
        let target = pending.target.clone();
        self.start_image_import(source, Some(choice), basis, preview, target, cx);
    }

    fn start_image_import(
        &mut self,
        source: ImageSource,
        choice: Option<(MkImageRef, ImageImportChoice)>,
        basis: EditorDraftReceipt,
        preview: Option<CapturePreview>,
        target: Option<condition::VisualTarget>,
        cx: &mut Context<Self>,
    ) {
        if !source.permits_publication(choice.as_ref()) {
            return;
        }
        if !self
            .editor
            .as_ref()
            .is_some_and(|editor| basis.matches(editor, &editor.fields, cx))
            || target.as_ref().is_some_and(|target| target.image_field(self, cx).is_none())
        {
            return;
        }
        let Some(store) = self
            .manager
            .upgrade()
            .and_then(|manager| manager.read(cx).store.clone())
        else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let host = self.host;
        let popout = self.popout;
        let native = self.native_host;
        let mount = self.mount.clone();
        let token = Arc::new(());
        self.image_picker = Some(token.clone());
        let worker_mount = mount.clone();
        let worker_admission = admission.clone();
        let worker_visibility = visibility.clone();
        let worker_source = source.clone();
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current()
                || worker_admission.is_fenced()
                || !json_utility::native_host_current(&worker_visibility, revision, native, popout)
            {
                return None;
            }
            let result = match (&worker_source, choice) {
                (ImageSource::File(path), Some((target, choice))) => {
                    store.import_png_to(path, target, choice)
                }
                (ImageSource::File(path), None) => store.import_png(path),
                (ImageSource::Capture(pixels), Some((target, choice))) => {
                    store.write_captured_png(pixels, target, choice)
                }
                (ImageSource::Crop { pixels, source, expected }, Some((target, choice))) => {
                    store.write_cropped_png_checked(pixels, target, choice, source, expected, || {
                        worker_mount.is_current() && !worker_admission.is_fenced()
                            && json_utility::native_host_current(&worker_visibility, revision, native, popout)
                    })
                }
                (ImageSource::Capture(_) | ImageSource::Crop { .. }, None) => return None,
            };
            Some(result.map(|result| (result, store.image_refs())))
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !pane
                    .image_picker
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    return;
                }
                let current = image_mount_current(&mount, &pane.mount)
                    && pane.in_host(window)
                    && pane.native_host == native
                    && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, native, popout)
                    && pane
                        .editor
                        .as_ref()
                        .is_some_and(|editor| basis.matches(editor, &editor.fields, cx))
                    && target.as_ref().is_none_or(|target| target.image_field(pane, cx).is_some());
                pane.image_picker = None;
                if current {
                    match result {
                        Some(Ok((ImageImportResult::Imported(image), images))) => {
                            pane.pending_image_import = None;
                            pane.image_refresh = Rc::new(());
                            pane.invalidate_image_previews();
                            if let Ok(images) = images {
                                pane.image_assets = images;
                            }
                            if let Some(target) = &target {
                                target.apply_image(pane, image.filename().to_owned(), window, cx);
                            } else if let Some(field) = pane.editor.as_ref()
                                .and_then(|editor| editor.fields.get(10)).cloned() {
                                field.update(cx, |input, cx| {
                                    input.set_value(image.filename(), window, cx)
                                });
                            }
                            pane.refresh_image_preview(cx);
                        }
                        Some(Ok((ImageImportResult::Collision { image }, _))) => {
                            pane.pending_image_import = Some(PendingImageImport {
                                offer: ImageCollisionOffer {
                                    token: token.clone(),
                                    source: source.clone(),
                                    image: image.clone(),
                                    mount: mount.clone(),
                                    native,
                                    revision,
                                },
                                basis: basis.clone(),
                                preview: preview.clone(),
                                collision: true,
                                target: target.clone(),
                                name: target.as_ref().filter(|_| preview.is_none()).map(|_| cx.new(|cx| {
                                    InputState::new(window, cx).default_value(image.filename().to_owned())
                                })),
                            });
                        }
                        Some(Ok((ImageImportResult::Cancelled, _))) | None => {}
                        Some(Err(error)) => {
                            if let Some(editor) = pane.editor.as_mut() {
                                editor.error = Some(error.to_string());
                            }
                        }
                    }
                }
                cx.notify();
            });
            let _ = view.update(cx, |pane, cx| {
                if pane
                    .image_picker
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &token))
                {
                    pane.image_picker = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
