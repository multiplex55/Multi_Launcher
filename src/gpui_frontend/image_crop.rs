use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use multi_launcher::gui::crop_dialog::{
    CropSourceContext, CropWriteError, decode_rgba, write_crop,
};
use multi_launcher::gui::image_crop_editor::{
    CropHandle, CropPoint, CropTransform, MAX_CROP_ZOOM, MIN_CROP_ZOOM, display_to_source,
    move_rect, resize_rect, selection_from_drag, source_to_display,
};
use multi_launcher::image_crop::{ImageCropRect, crop_rgba};
use std::path::{Path, PathBuf};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::ImageCrop;
pub(super) const WAIT: &str =
    "Finish the Image Crop selection, picker or save before closing Multi Launcher.";
pub(super) const SCREENSHOT_BUSY: &str = "A screenshot crop is already active.";
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 860.0,
    height: 680.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 560.0,
    height: 480.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1920.0,
    height: 1600.0,
};
const EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp"];
const HANDLE_SIZE: f32 = 10.0;
// Reserve room for the bounded 1600% readout before the first canvas measurement.
const ZOOM_READOUT_WIDTH_EM: f32 = 8.0;

#[derive(Clone, Copy)]
enum SelectionDrag {
    New {
        start: CropPoint,
    },
    Move {
        start: CropPoint,
        original: ImageCropRect,
    },
    Resize {
        handle: CropHandle,
        original: ImageCropRect,
    },
}

impl SelectionDrag {
    fn selection(self, pointer: CropPoint, dimensions: (u32, u32)) -> ImageCropRect {
        let (width, height) = dimensions;
        match self {
            Self::New { start } => selection_from_drag(start, pointer, width, height),
            Self::Move { start, original } => move_rect(
                original,
                (pointer.x - start.x).round() as i64,
                (pointer.y - start.y).round() as i64,
                width,
                height,
            ),
            Self::Resize { handle, original } => {
                resize_rect(original, handle, pointer, width, height)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Select {
        start: Point<Pixels>,
        action: SelectionDrag,
        transform: CropTransform,
        moved: bool,
    },
    Pan {
        start: Point<Pixels>,
        original: CropPoint,
    },
}

impl Drag {
    fn button(self) -> MouseButton {
        match self {
            Self::Select { .. } => MouseButton::Left,
            Self::Pan { .. } => MouseButton::Middle,
        }
    }
}

struct CropSource {
    pixels: Arc<image::RgbaImage>,
    preview: Arc<RenderImage>,
    context: CropSourceContext,
    suggested_name: String,
}

impl CropSource {
    fn new(context: CropSourceContext, pixels: image::RgbaImage) -> Result<Self, String> {
        if pixels.width() == 0 || pixels.height() == 0 {
            return Err("Cannot crop an empty image".into());
        }
        let suggested_name = context.suggested_name()?;
        let preview = screenshot_editor::bgra_for_render_image(&pixels)
            .ok_or_else(|| "The crop source could not be displayed".to_owned())?;
        Ok(Self {
            pixels: Arc::new(pixels),
            preview: Arc::new(RenderImage::new(vec![image_025::Frame::new(preview)])),
            context,
            suggested_name,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CropConfirmation {
    SaveAs(PathBuf),
    OverwriteSource(PathBuf),
}

impl CropConfirmation {
    fn destination(&self) -> &Path {
        match self {
            Self::SaveAs(path) | Self::OverwriteSource(path) => path,
        }
    }

    fn question(&self) -> String {
        match self {
            Self::SaveAs(path) => format!("Replace {}?", path.display()),
            Self::OverwriteSource(path) => format!("Overwrite {}?", path.display()),
        }
    }
}

pub(super) struct ImageCrop {
    pub(super) mount: MountIdentity,
    pub(super) focus: FocusHandle,
    pub(super) resize: FocusHandle,
    source: CropSource,
    selection: ImageCropRect,
    viewport: Option<Bounds<Pixels>>,
    zoom: Option<f32>,
    pan: CropPoint,
    drag: Option<Drag>,
    confirmation: Option<CropConfirmation>,
    error: Option<String>,
}

impl ImageCrop {
    fn new(mount: MountIdentity, source: CropSource, cx: &mut Context<RootWindow>) -> Self {
        let selection = full_selection(source.pixels.dimensions());
        Self {
            mount,
            source,
            selection,
            focus: cx.focus_handle(),
            resize: cx.focus_handle(),
            viewport: None,
            zoom: None,
            pan: CropPoint::default(),
            drag: None,
            confirmation: None,
            error: None,
        }
    }

    fn reset(&mut self) {
        self.selection = full_selection(self.source.pixels.dimensions());
        self.zoom = fit_zoom_for_viewport(self.viewport, self.source.pixels.dimensions());
        self.pan = CropPoint::default();
        self.drag = None;
    }

    fn transform(&self, bounds: Bounds<Pixels>) -> CropTransform {
        crop_transform(bounds, self.source.pixels.dimensions(), self.zoom, self.pan)
    }

    fn zoom_for_viewport(&self, bounds: Bounds<Pixels>) -> f32 {
        self.zoom
            .or_else(|| fit_zoom(bounds, self.source.pixels.dimensions()))
            .unwrap_or(MIN_CROP_ZOOM)
    }
}

fn crop_transform(
    bounds: Bounds<Pixels>,
    dimensions: (u32, u32),
    zoom: Option<f32>,
    pan: CropPoint,
) -> CropTransform {
    crop_layout(bounds, dimensions, zoom, pan).0
}

fn crop_layout(
    bounds: Bounds<Pixels>,
    (width, height): (u32, u32),
    zoom: Option<f32>,
    pan: CropPoint,
) -> (CropTransform, CropPoint) {
    let zoom = zoom
        .or_else(|| fit_zoom(bounds, (width, height)))
        .unwrap_or(MIN_CROP_ZOOM);
    let horizontal_space = (bounds.size.width.as_f32() - width as f32 * zoom) / 2.0;
    let vertical_space = (bounds.size.height.as_f32() - height as f32 * zoom) / 2.0;
    let max_x = (-horizontal_space).max(0.0);
    let max_y = (-vertical_space).max(0.0);
    let pan = CropPoint {
        x: pan.x.clamp(-max_x, max_x),
        y: pan.y.clamp(-max_y, max_y),
    };
    let transform = CropTransform {
        zoom,
        origin: CropPoint {
            x: bounds.origin.x.as_f32() + horizontal_space + pan.x,
            y: bounds.origin.y.as_f32() + vertical_space + pan.y,
        },
    };
    (transform, pan)
}

#[cfg(windows)]
fn crop_wheel_lines() -> Option<u32> {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLLINES, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut lines = 0u32;
    // SAFETY: SPI_GETWHEELSCROLLLINES writes one UINT to this live, aligned output.
    unsafe {
        SystemParametersInfoW(
            SPI_GETWHEELSCROLLLINES,
            0,
            Some(std::ptr::addr_of_mut!(lines).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS::default(),
        )
    }
    .ok()?;
    Some(lines)
}

#[cfg(not(windows))]
fn crop_wheel_lines() -> Option<u32> {
    Some(1)
}

fn crop_zoom_factor(delta: &ScrollDelta, wheel_lines: impl FnOnce() -> Option<u32>) -> Option<f32> {
    let scroll = match delta {
        ScrollDelta::Pixels(delta) => delta.y.as_f32(),
        ScrollDelta::Lines(delta) => {
            // GPUI Windows multiplies detents by the raw system setting, even
            // for WHEEL_PAGESCROLL (u32::MAX). Undo that before egui's 40pt step.
            let lines = wheel_lines().filter(|lines| *lines != 0)?;
            delta.y / lines as f32 * 40.
        }
    };
    (scroll.is_finite() && scroll != 0.).then(|| (scroll / 240.).exp().clamp(0.5, 2.))
}

fn anchored_zoom(
    bounds: Bounds<Pixels>,
    dimensions: (u32, u32),
    previous: CropTransform,
    pointer: CropPoint,
    factor: f32,
) -> (f32, CropPoint) {
    let anchor = display_to_source(pointer, previous);
    let zoom = (previous.zoom * factor).clamp(MIN_CROP_ZOOM, MAX_CROP_ZOOM);
    let centered = crop_transform(bounds, dimensions, Some(zoom), CropPoint::default());
    let shifted = source_to_display(anchor, centered);
    let desired = CropPoint {
        x: pointer.x - shifted.x,
        y: pointer.y - shifted.y,
    };
    (zoom, crop_layout(bounds, dimensions, Some(zoom), desired).1)
}

impl ImageCrop {
    fn zoom_at(&mut self, bounds: Bounds<Pixels>, pointer: Point<Pixels>, factor: f32) {
        let (zoom, pan) = anchored_zoom(
            bounds,
            self.source.pixels.dimensions(),
            self.transform(bounds),
            crop_point(pointer),
            factor,
        );
        self.zoom = Some(zoom);
        self.pan = pan;
    }

    fn begin_drag(&mut self, pointer: Point<Pixels>, button: MouseButton) -> bool {
        let Some(bounds) = self.viewport.filter(|bounds| bounds.contains(&pointer)) else {
            return false;
        };
        if self.drag.is_some() {
            return false;
        }
        let transform = self.transform(bounds);
        self.drag = match button {
            MouseButton::Middle => Some(Drag::Pan {
                start: pointer,
                original: self.pan,
            }),
            MouseButton::Left => selection_action(
                crop_point(pointer),
                self.selection,
                self.source.pixels.dimensions(),
                transform,
            )
            .map(|action| Drag::Select {
                start: pointer,
                action,
                transform,
                moved: false,
            }),
            _ => None,
        };
        self.drag.is_some()
    }

    fn update_drag(&mut self, pointer: Point<Pixels>, button: MouseButton, finished: bool) -> bool {
        let Some(drag) = self.drag.filter(|drag| drag.button() == button) else {
            return false;
        };
        if finished {
            self.drag = None;
        }
        match drag {
            Drag::Select {
                start,
                action,
                transform,
                moved,
            } if moved || start != pointer => {
                self.selection = action.selection(
                    display_to_source(crop_point(pointer), transform),
                    self.source.pixels.dimensions(),
                );
                if !finished {
                    self.drag = Some(Drag::Select {
                        start,
                        action,
                        transform,
                        moved: true,
                    });
                }
            }
            Drag::Pan { start, original } => {
                self.pan = CropPoint {
                    x: original.x + (pointer.x - start.x).as_f32(),
                    y: original.y + (pointer.y - start.y).as_f32(),
                };
                if let Some(bounds) = self.viewport {
                    self.pan =
                        crop_layout(bounds, self.source.pixels.dimensions(), self.zoom, self.pan).1;
                }
            }
            _ => {}
        }
        true
    }
}

fn fit_zoom(bounds: Bounds<Pixels>, (width, height): (u32, u32)) -> Option<f32> {
    let viewport_width = bounds.size.width.as_f32();
    let viewport_height = bounds.size.height.as_f32();
    if viewport_width <= 0.0 || viewport_height <= 0.0 || width == 0 || height == 0 {
        return None;
    }
    Some(
        (viewport_width / width as f32)
            .min(viewport_height / height as f32)
            .clamp(MIN_CROP_ZOOM, MAX_CROP_ZOOM),
    )
}

fn fit_zoom_for_viewport(viewport: Option<Bounds<Pixels>>, dimensions: (u32, u32)) -> Option<f32> {
    viewport.and_then(|bounds| fit_zoom(bounds, dimensions))
}

fn fit_zoom_if_uninitialized(
    zoom: &mut Option<f32>,
    bounds: Bounds<Pixels>,
    dimensions: (u32, u32),
) -> bool {
    if zoom.is_some() {
        return false;
    }
    *zoom = fit_zoom(bounds, dimensions);
    zoom.is_some()
}

fn full_selection((width, height): (u32, u32)) -> ImageCropRect {
    ImageCropRect {
        x: 0,
        y: 0,
        width,
        height,
    }
}

fn crop_point(point: Point<Pixels>) -> CropPoint {
    CropPoint {
        x: point.x.as_f32(),
        y: point.y.as_f32(),
    }
}

fn display_bounds(rect: ImageCropRect, transform: CropTransform) -> Bounds<Pixels> {
    let origin = source_to_display(
        CropPoint {
            x: rect.x as f32,
            y: rect.y as f32,
        },
        transform,
    );
    Bounds::new(
        point(px(origin.x), px(origin.y)),
        size(
            px(rect.width as f32 * transform.zoom),
            px(rect.height as f32 * transform.zoom),
        ),
    )
}

fn handles(bounds: Bounds<Pixels>) -> [(CropHandle, Point<Pixels>); 8] {
    let center = bounds.center();
    let left = bounds.origin.x;
    let right = bounds.origin.x + bounds.size.width;
    let top = bounds.origin.y;
    let bottom = bounds.origin.y + bounds.size.height;
    [
        (CropHandle::TopLeft, point(left, top)),
        (CropHandle::TopRight, point(right, top)),
        (CropHandle::BottomLeft, point(left, bottom)),
        (CropHandle::BottomRight, point(right, bottom)),
        (CropHandle::Top, point(center.x, top)),
        (CropHandle::Bottom, point(center.x, bottom)),
        (CropHandle::Left, point(left, center.y)),
        (CropHandle::Right, point(right, center.y)),
    ]
}

fn selection_action(
    pointer: CropPoint,
    selection: ImageCropRect,
    dimensions: (u32, u32),
    transform: CropTransform,
) -> Option<SelectionDrag> {
    let screen = display_bounds(selection, transform);
    let pointer_px = point(px(pointer.x), px(pointer.y));
    let nearest_handle = handles(screen)
        .into_iter()
        .filter_map(|(handle, center)| {
            let dx = (center.x - pointer_px.x).as_f32();
            let dy = (center.y - pointer_px.y).as_f32();
            (dx.abs() <= HANDLE_SIZE && dy.abs() <= HANDLE_SIZE)
                .then_some((handle, dx * dx + dy * dy))
        })
        .min_by(|(_, a), (_, b)| a.total_cmp(b));
    if let Some((handle, _)) = nearest_handle {
        return Some(SelectionDrag::Resize {
            handle,
            original: selection,
        });
    }
    let start = display_to_source(pointer, transform);
    if screen.contains(&pointer_px) {
        return Some(SelectionDrag::Move {
            start,
            original: selection,
        });
    }
    display_bounds(full_selection(dimensions), transform)
        .contains(&pointer_px)
        .then_some(SelectionDrag::New { start })
}

#[derive(Clone, Copy)]
struct PickerOwner {
    host: AnyWindowHandle,
    native: NativeWindow,
    visibility_revision: u64,
}

impl PickerOwner {
    fn current(self, root: &RootWindow, window: &Window) -> bool {
        root.root_window.map(|handle| handle.window_id()) == Some(self.host.window_id())
            && window.window_handle().window_id() == self.host.window_id()
            && root.native_window == Some(self.native)
            && !root.restart_admission.is_fenced()
            && json_utility::native_host_current(
                &root.root_visibility,
                self.visibility_revision,
                Some(self.native),
                false,
            )
    }
}

impl RootWindow {
    fn finish_crop_operation(&mut self) {
        self.image_crop_busy = false;
        if self.restart_status.as_deref() == Some(WAIT) {
            self.restart_status = None;
        }
    }

    fn crop_picker_owner(&self, window: &mut Window, cx: &mut App) -> Option<PickerOwner> {
        if window.has_active_dialog(cx) || !self.floating_workspace_host_is_current() {
            return None;
        }
        let native = checked_active_dialog_owner(window).ok().flatten()?;
        let owner = PickerOwner {
            host: window.window_handle(),
            native,
            visibility_revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        owner.current(self, window).then_some(owner)
    }

    pub(super) fn cancel_screenshot_crop(&self) {
        if let Some(cancelled) = &self.image_crop_screenshot {
            cancelled.store(true, Ordering::Release);
        }
    }

    pub(super) fn pick_screenshot_to_crop(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.coordinate_commands.is_busy() { return Err(super::coordinate_commands::WAIT.into()); }
        if self.image_crop_busy
            || self
                .image_crop
                .as_ref()
                .is_some_and(|crop| crop.confirmation.is_some())
        {
            return Err("Finish the current Image Crop operation first.".into());
        }
        self.recording.admit_capture()?;
        if self.screenshot_countdown.is_busy() {
            return Err(screenshot_countdown::WAIT.into());
        }
        if self.ocr_session.is_some() {
            return Err(ocr_selection::WAIT.into());
        }
        if self.color_pick.is_busy() {
            return Err(color_pick::WAIT.into());
        }
        if multi_launcher::hotkey::launcher_invocation::exclusive_owners() != 0 {
            return Err("Finish the current screen selection or macro operation first.".into());
        }
        let owner = self.crop_picker_owner(window, cx).ok_or_else(|| {
            "Activate the launcher before selecting a screenshot to crop.".to_owned()
        })?;
        let mut selection = self.image_crop_screenshot_picker.begin()?;
        let cancelled = Arc::new(AtomicBool::new(false));
        self.image_crop_screenshot = Some(cancelled.clone());
        self.image_crop_busy = true;
        if let Some(crop) = &mut self.image_crop {
            crop.drag = None;
        }

        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            // The overlay owns foreground input while active. Use the checked
            // launcher visibility revision for the entire selection and capture.
            let cancelled_now = || {
                cancelled.load(Ordering::Acquire)
                    || admission.is_fenced()
                    || !json_utility::native_host_current(
                        &visibility,
                        owner.visibility_revision,
                        Some(owner.native),
                        false,
                    )
            };
            let selected = loop {
                if cancelled_now() {
                    selection.cancel();
                }
                if let Some(terminal) = selection.poll() {
                    break terminal;
                }
                cx.background_executor()
                    .timer(multi_launcher::gui::screenshot_countdown::NATIVE_POLL_INTERVAL)
                    .await;
            };
            let result = match selected {
                Ok(Some(region)) if !cancelled_now() => {
                    let cancelled = cancelled.clone();
                    let visibility = visibility.clone();
                    let admission = admission.clone();
                    cx.background_executor()
                        .spawn(async move {
                            let pixels = region.capture(&|| {
                                cancelled.load(Ordering::Acquire)
                                    || admission.is_fenced()
                                    || !json_utility::native_host_current(
                                        &visibility,
                                        owner.visibility_revision,
                                        Some(owner.native),
                                        false,
                                    )
                            })?;
                            CropSource::new(
                                CropSourceContext::Screenshot {
                                    default_directory:
                                        multi_launcher::plugins::screenshot::screenshot_dir(),
                                },
                                pixels,
                            )
                        })
                        .await
                        .map(Some)
                }
                Ok(_) => Ok(None),
                Err(error) => Err(error),
            };
            let _ = weak.update_in(cx, |root, window, cx| {
                if !root
                    .image_crop_screenshot
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &cancelled))
                {
                    return;
                }
                root.image_crop_screenshot = None;
                root.finish_crop_operation();
                if !cancelled_now() && owner.current(root, window) {
                    match result {
                        Ok(Some(source)) => root.mount_image_crop(source, window, cx),
                        Ok(None) => {}
                        Err(error) => root.report_crop_source_error(error),
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    fn report_crop_source_error(&mut self, error: String) {
        if let Some(crop) = self.image_crop.as_mut() {
            crop.error = Some(error);
        } else {
            self.launcher_search_error = Some(error);
        }
    }

    pub(super) fn pick_file_to_crop(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.image_crop_busy
            || self
                .image_crop
                .as_ref()
                .is_some_and(|crop| crop.confirmation.is_some())
        {
            return Err("Finish the current Image Crop operation first.".into());
        }
        let owner = self
            .crop_picker_owner(window, cx)
            .ok_or_else(|| "Activate the launcher before choosing an image to crop.".to_owned())?;
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .set_title("Choose an image to crop")
            .add_filter("PNG, JPEG, or BMP image", EXTENSIONS);
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        self.image_crop_busy = true;
        if let Some(crop) = self.image_crop.as_mut() {
            crop.drag = None;
        }
        let task = cx.background_executor().spawn(async move {
            if admission.is_fenced()
                || current_foreground_identity() != Some(owner.native.identity)
                || !json_utility::native_host_current(
                    &visibility,
                    owner.visibility_revision,
                    Some(owner.native),
                    false,
                )
            {
                return None;
            }
            let source_path = picker.pick_file()?;
            Some(decode_rgba(&source_path).and_then(|pixels| {
                CropSource::new(CropSourceContext::ExistingFile { source_path }, pixels)
            }))
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = owner.host.update(cx, |_, window, app| {
                let _ = weak.update(app, |root, cx| {
                    root.finish_crop_operation();
                    if owner.current(root, window) {
                        match result {
                            Some(Ok(source)) => root.mount_image_crop(source, window, cx),
                            Some(Err(error)) => root.report_crop_source_error(error),
                            None => {}
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
        Ok(())
    }

    fn mount_image_crop(
        &mut self,
        source: CropSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(previous) = self.image_crop.take() {
            cx.drop_image(previous.source.preview, Some(window));
        }
        self.image_crop_sequence = self.image_crop_sequence.wrapping_add(1).max(1);
        let mount = MountIdentity {
            generation: self.image_crop_sequence,
            session_epoch: self.image_crop_sequence,
        };
        let crop = ImageCrop::new(mount, source, cx);
        crop.focus.focus(window, cx);
        self.image_crop = Some(crop);
        self.floating_workspace.mount(KEY, mount);
        self.seed_attached_utility_size(KEY, cx);
        panel_stack::ensure(&mut self.panel_stack, Panel::CropDialog);
    }

    fn retire_image_crop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(crop) = self.image_crop.take() {
            cx.drop_image(crop.source.preview, Some(window));
            self.floating_workspace.retire(KEY);
            panel_stack::retire(&mut self.panel_stack, Panel::CropDialog);
            self.focus_focused_floating_window(window, cx);
            cx.notify();
        }
    }

    fn crop_gesture_current(
        &self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        !self.image_crop_busy
            && !window.has_active_dialog(cx)
            && self.floating_workspace_host_is_current()
            && self.floating_workspace_mount_is_current(KEY, mount, cx)
    }

    fn dismiss_crop(&mut self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        if !self.crop_gesture_current(mount, window, cx) {
            return;
        }
        if let Some(crop) = self.image_crop.as_mut() {
            if crop.confirmation.take().is_some() {
                cx.notify();
                return;
            }
        }
        self.retire_image_crop(window, cx);
    }

    fn choose_crop_destination(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.crop_gesture_current(mount, window, cx) {
            return;
        }
        let Some(crop) = self
            .image_crop
            .as_ref()
            .filter(|crop| crop.confirmation.is_none())
        else {
            return;
        };
        let Some(owner) = self.crop_picker_owner(window, cx) else {
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .set_title("Save Crop As")
            .set_directory(crop.source.context.default_directory())
            .set_file_name(&crop.source.suggested_name)
            .add_filter("PNG, JPEG, or BMP image", EXTENSIONS);
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        self.image_crop_busy = true;
        if let Some(crop) = self.image_crop.as_mut() {
            crop.drag = None;
        }
        let task = cx.background_executor().spawn(async move {
            if admission.is_fenced()
                || current_foreground_identity() != Some(owner.native.identity)
                || !json_utility::native_host_current(
                    &visibility,
                    owner.visibility_revision,
                    Some(owner.native),
                    false,
                )
            {
                return None;
            }
            picker.save_file()
        });
        cx.spawn(async move |weak, cx| {
            let selected = task.await;
            let _ = owner.host.update(cx, |_, window, app| {
                let _ = weak.update(app, |root, cx| {
                    root.finish_crop_operation();
                    if owner.current(root, window)
                        && root.floating_workspace_mount_is_current(KEY, mount, cx)
                        && let Some(path) = selected
                    {
                        root.save_crop(mount, path, false, permit, window, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn save_crop(
        &mut self,
        mount: MountIdentity,
        path: PathBuf,
        overwrite: bool,
        permit: EffectPermit,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(crop) = self.image_crop.as_mut().filter(|crop| crop.mount == mount) else {
            return;
        };
        let source = crop.source.pixels.clone();
        let selection = crop.selection;
        crop.drag = None;
        crop.error = None;
        crop.confirmation = None;
        self.image_crop_busy = true;
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            let output = crop_rgba(&source, selection)
                .map_err(|error| CropWriteError::Failed(error.to_string()))?;
            if admission.is_fenced() {
                return Err(CropWriteError::Failed("Image Crop is closing.".into()));
            }
            write_crop(&path, &output, overwrite)
        });
        let host = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = weak.update(app, |root, cx| {
                    root.finish_crop_operation();
                    if let Some(crop) = root.image_crop.as_mut().filter(|crop| crop.mount == mount)
                    {
                        match result {
                            Ok(()) => root.retire_image_crop(window, cx),
                            Err(CropWriteError::Collision(path)) => {
                                crop.confirmation = Some(CropConfirmation::SaveAs(path));
                            }
                            Err(CropWriteError::Failed(error)) => crop.error = Some(error),
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_crop(
        &mut self,
        mount: MountIdentity,
        pending: &CropConfirmation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.crop_gesture_current(mount, window, cx)
            || self
                .image_crop
                .as_ref()
                .and_then(|crop| crop.confirmation.as_ref())
                != Some(pending)
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        self.save_crop(mount, pending.destination().to_path_buf(), true, permit, window, cx);
    }
}

fn paint_selection(window: &mut Window, image: Bounds<Pixels>, selection: Bounds<Pixels>) {
    let left = selection.origin.x;
    let right = left + selection.size.width;
    let top = selection.origin.y;
    let bottom = top + selection.size.height;
    let image_right = image.origin.x + image.size.width;
    let image_bottom = image.origin.y + image.size.height;
    let dim = rgba(0x00000088);
    for (origin, size) in [
        (image.origin, size(image.size.width, top - image.origin.y)),
        (
            point(image.origin.x, bottom),
            size(image.size.width, image_bottom - bottom),
        ),
        (
            point(image.origin.x, top),
            size(left - image.origin.x, selection.size.height),
        ),
        (
            point(right, top),
            size(image_right - right, selection.size.height),
        ),
    ] {
        if size.width > px(0.0) && size.height > px(0.0) {
            window.paint_quad(fill(Bounds::new(origin, size), dim));
        }
    }
    let line = px(1.0);
    let stroke = rgb(0xf6f8fa);
    for (origin, size) in [
        (point(left, top), size(selection.size.width, line)),
        (point(left, bottom - line), size(selection.size.width, line)),
        (point(left, top), size(line, selection.size.height)),
        (point(right - line, top), size(line, selection.size.height)),
    ] {
        window.paint_quad(fill(Bounds::new(origin, size), stroke));
    }
    for (_, center) in handles(selection) {
        let half = px(HANDLE_SIZE / 2.0);
        let outline = point(center.x - half, center.y - half);
        window.paint_quad(fill(
            Bounds::new(outline, size(px(HANDLE_SIZE), px(HANDLE_SIZE))),
            rgb(0x24282d),
        ));
        window.paint_quad(fill(
            Bounds::new(
                outline + point(line, line),
                size(px(HANDLE_SIZE) - line * 2.0, px(HANDLE_SIZE) - line * 2.0),
            ),
            stroke,
        ));
    }
}

fn render_viewport(mount: MountIdentity, cx: &mut Context<RootWindow>) -> impl IntoElement {
    let root = cx.weak_entity();
    let draw_root = root.clone();
    let paint = canvas(
        move |bounds, window, app| {
            let draw = root
                .update(app, |root, _cx| {
                    let crop = root
                        .image_crop
                        .as_mut()
                        .filter(|crop| crop.mount == mount)?;
                    if crop.viewport.is_some_and(|previous| previous != bounds) {
                        crop.drag = None;
                    }
                    crop.viewport = Some(bounds);
                    let fit_initialized = fit_zoom_if_uninitialized(
                        &mut crop.zoom,
                        bounds,
                        crop.source.pixels.dimensions(),
                    );
                    let (transform, pan) =
                        crop_layout(bounds, crop.source.pixels.dimensions(), crop.zoom, crop.pan);
                    crop.pan = pan;
                    Some((
                        display_bounds(full_selection(crop.source.pixels.dimensions()), transform),
                        display_bounds(crop.selection, transform),
                        crop.source.preview.clone(),
                        fit_initialized,
                    ))
                })
                .ok()
                .flatten();
            if let Some((image_bounds, selection, preview, fit_initialized)) = draw {
                if fit_initialized {
                    // Prepaint has already built metadata, so publish the measured zoom after this frame.
                    let notify_root = root.clone();
                    window.defer(app, move |_, app| {
                        let _ = notify_root.update(app, |root, cx| {
                            if root
                                .image_crop
                                .as_ref()
                                .is_some_and(|crop| crop.mount == mount && crop.zoom.is_some())
                            {
                                cx.notify();
                            }
                        });
                    });
                }
                Some((image_bounds, selection, preview))
            } else {
                None
            }
        },
        move |bounds, draw, window, _| {
            let move_root = draw_root.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                if phase == DispatchPhase::Capture
                    && let Some(button) = event.pressed_button
                {
                    let _ = move_root.update(app, |root, cx| {
                        update_pointer(root, mount, event.position, button, false, window, cx);
                    });
                }
            });
            let up_root = draw_root.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                if phase == DispatchPhase::Capture {
                    let _ = up_root.update(app, |root, cx| {
                        update_pointer(root, mount, event.position, event.button, true, window, cx);
                    });
                }
            });
            if let Some((image_bounds, selection, preview)) = draw {
                if let Err(error) =
                    window.paint_image(bounds, image_bounds, Corners::default(), preview, 0, false)
                {
                    tracing::warn!(%error, "could not paint Image Crop source");
                }
                paint_selection(window, image_bounds, selection);
            }
        },
    )
    .absolute()
    .inset_0();
    let mut viewport = div()
        .id("image-crop-canvas")
        .role(Role::Group)
        .aria_label("Crop selection canvas")
        .relative()
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden()
        .cursor(CursorStyle::Crosshair)
        .bg(rgb(0x191b20))
        .child(paint)
        .on_scroll(cx.listener(move |root, event: &ScrollEvent, window, cx| {
            if !root.crop_gesture_current(mount, window, cx) {
                return;
            }
            let Some(crop) = root
                .image_crop
                .as_mut()
                .filter(|crop| crop.confirmation.is_none() && crop.drag.is_none())
            else {
                return;
            };
            let Some(bounds) = crop.viewport else {
                return;
            };
            if let Some(factor) = crop_zoom_factor(&event.delta, crop_wheel_lines) {
                crop.zoom_at(bounds, event.position, factor);
                cx.notify();
            }
            cx.stop_propagation();
        }));
    for button in [MouseButton::Left, MouseButton::Middle] {
        viewport = viewport.on_mouse_down(
            button,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                if !root.crop_gesture_current(mount, window, cx) {
                    return;
                }
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
                if let Some(crop) = root
                    .image_crop
                    .as_mut()
                    .filter(|crop| crop.confirmation.is_none())
                    && crop.begin_drag(event.position, button)
                {
                    crop.focus.focus(window, cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }),
        );
    }
    viewport
}

fn update_pointer(
    root: &mut RootWindow,
    mount: MountIdentity,
    pointer: Point<Pixels>,
    button: MouseButton,
    finished: bool,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    let current = root.crop_gesture_current(mount, window, cx)
        && root.floating_workspace.focused_window() == Some(KEY);
    let Some(crop) = root
        .image_crop
        .as_mut()
        .filter(|crop| crop.mount == mount && crop.drag.is_some())
    else {
        return;
    };
    if !current || crop.confirmation.is_some() {
        crop.drag = None;
    } else if crop.update_drag(pointer, button, finished) {
        cx.notify();
    }
}

pub(super) fn render_frame(
    root: &RootWindow,
    cx: &Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let crop = root.image_crop.as_ref()?;
    Some(
        AttachedCropFrame {
            root: cx.weak_entity(),
            mount: crop.mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedCropFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedCropFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let crop = root.image_crop.as_ref()?;
    let mount = crop.mount;
    let busy = root.image_crop_busy;
    let focus = crop.focus.clone();
    let resize_focus = crop.resize.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let fitted = root
        .floating_workspace
        .fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = root
        .floating_workspace
        .reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title = div()
        .flex()
        .items_center()
        .h(px(36.0))
        .flex_shrink_0()
        .px_2()
        .child(floating_workspace::pointer_region(
            div()
                .id("image-crop-title-drag")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .child(Label::new("Image Crop").text_size(px(metrics.heading_text_size))),
            movement,
            fitted,
            cx,
        ))
        .child(
            Button::new("image-crop-close")
                .label("×")
                .accessibility_label("Close Image Crop")
                .tab_stop(true)
                .disabled(busy)
                .on_click(
                    cx.listener(move |root, _, window, cx| root.dismiss_crop(mount, window, cx)),
                ),
        );
    let (width, height) = crop.source.pixels.dimensions();
    let selection = crop.selection;
    let zoom = crop.viewport.map(|bounds| crop.zoom_for_viewport(bounds));
    let zoom_label = zoom
        .map(|zoom| format!(" · Zoom {:.0}%", zoom * 100.0))
        .unwrap_or_default();
    let zoom_readout_width = px(metrics.body_text_size * ZOOM_READOUT_WIDTH_EM);
    let source = crop
        .source
        .context
        .source_path()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|| "Screenshot".to_owned());
    let metadata = div()
        .id("image-crop-details")
        .flex_shrink_0()
        .max_h(px(74.0))
        .overflow_y_scroll()
        .text_size(px(metrics.body_text_size))
        .child(div().child(format!("Source: {source}")))
        .child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .child(
                    div().flex_1().min_w(px(0.0)).child(
                        Label::new(format!(
                            "Image: {width} × {height} px · Selection: {}, {} · {} × {} px",
                            selection.x, selection.y, selection.width, selection.height,
                        ))
                        .whitespace_normal(),
                    ),
                )
                .child(
                    div()
                        .w(zoom_readout_width)
                        .flex_shrink_0()
                        .child(Label::new(zoom_label).whitespace_nowrap()),
                ),
        )
        .child(div().child("Left drag creates, moves or resizes · Middle drag pans · Wheel zooms"));
    let footer =
        if let Some(pending) = crop.confirmation.clone() {
            div()
                .id("image-crop-confirmation")
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new("Confirm crop overwrite"))
                .child(
                    div()
                        .id("image-crop-overwrite-destination")
                        .flex()
                        .flex_col()
                        .max_h(px(84.0))
                        .overflow_scroll()
                        .child(div().flex_shrink_0().child(pending.question()))
                        .child(div().flex_shrink_0().child("The existing file will not be changed until you confirm.")),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("image-crop-confirm-overwrite")
                                .label("Confirm Replacement")
                                .danger()
                                .tab_stop(true)
                                .on_click(cx.listener(move |root, _, window, cx| {
                                    root.confirm_crop(mount, &pending, window, cx)
                                })),
                        )
                        .child(
                            Button::new("image-crop-cancel-overwrite")
                                .label("Cancel")
                                .tab_stop(true)
                                .on_click(cx.listener(move |root, _, window, cx| {
                                    root.dismiss_crop(mount, window, cx)
                                })),
                        ),
                )
                .into_any_element()
        } else {
            let overwrite = crop.source.context.source_path().map(Path::to_path_buf);
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .pr(px(16.0))
                .child(
                    Button::new("image-crop-reset")
                        .label("Reset")
                        .tab_stop(true)
                        .disabled(busy)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            if root.crop_gesture_current(mount, window, cx)
                                && let Some(crop) = root
                                    .image_crop
                                    .as_mut()
                                    .filter(|crop| crop.confirmation.is_none())
                            {
                                crop.reset();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new("image-crop-select-all")
                        .label("Select Full Image")
                        .tab_stop(true)
                        .disabled(busy)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            if root.crop_gesture_current(mount, window, cx)
                                && let Some(crop) = root
                                    .image_crop
                                    .as_mut()
                                    .filter(|crop| crop.confirmation.is_none())
                            {
                                crop.reset();
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new("image-crop-save-as")
                        .label("Save As")
                        .tab_stop(true)
                        .disabled(busy)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.choose_crop_destination(mount, window, cx)
                        })),
                )
                .when_some(overwrite, |footer, path| {
                    footer.child(
                        Button::new("image-crop-overwrite-current")
                            .label("Overwrite Current")
                            .tab_stop(true)
                            .disabled(busy)
                            .on_click(cx.listener(move |root, _, window, cx| {
                                if root.crop_gesture_current(mount, window, cx)
                                    && let Some(crop) = root
                                        .image_crop
                                        .as_mut()
                                        .filter(|crop| crop.confirmation.is_none())
                                    && crop.source.context.source_path() == Some(path.as_path())
                                {
                                    crop.drag = None;
                                    crop.confirmation = Some(CropConfirmation::OverwriteSource(path.clone()));
                                    cx.notify();
                                }
                            })),
                    )
                })
                .child(
                    Button::new("image-crop-cancel")
                        .label("Cancel")
                        .tab_stop(true)
                        .disabled(busy)
                        .on_click(cx.listener(move |root, _, window, cx| {
                            root.dismiss_crop(mount, window, cx)
                        })),
                )
                .into_any_element()
        };
    let error = crop.error.clone();
    let resize_grip = div()
        .id("image-crop-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Image Crop")
        .track_focus(&resize_focus)
        .tab_index(0)
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }));
    let body = div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .px_3()
        .pb_3()
        .gap_2()
        .child(metadata)
        .child(render_viewport(mount, cx))
        .when_some(error, |body, error| {
            body.child(
                div()
                    .id("image-crop-error")
                    .max_h(px(54.0))
                    .overflow_y_scroll()
                    .child(error),
            )
        })
        .child(footer)
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "image-crop-frame".into(),
            "Image Crop",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .capture_action(
            cx.listener(move |root, _: &gpui_kit::base::input::Escape, window, cx| {
                if focus.contains_focused(window, cx)
                    && root.crop_gesture_current(mount, window, cx)
                {
                    root.dismiss_crop(mount, window, cx);
                    cx.stop_propagation();
                }
            }),
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn crop_confirmation_distinguishes_source_from_save_as_at_the_same_destination() {
        use super::{CropConfirmation, PathBuf};
        let path = PathBuf::from("photo 旅行.png");
        let save_as = CropConfirmation::SaveAs(path.clone());
        let overwrite = CropConfirmation::OverwriteSource(path.clone());
        assert_ne!(save_as, overwrite);
        assert_eq!(save_as.destination(), path.as_path());
        assert_eq!(overwrite.destination(), path.as_path());
        assert_eq!(save_as.question(), "Replace photo 旅行.png?");
        assert_eq!(overwrite.question(), "Overwrite photo 旅行.png?");
    }

    use super::{
        ActivationSource, Bounds, CropPoint, CropTransform, ImageCropRect, InstalledSearchRoute,
        Pixels, crop_transform, display_bounds, display_to_source, fit_zoom, fit_zoom_for_viewport,
        fit_zoom_if_uninitialized, full_selection, parse_installed_search_invocation, point, px,
        selection_action, size, source_to_display,
    };

    fn viewport(width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)))
    }

    fn assert_selection_at_source_bounds(selection: ImageCropRect, transform: CropTransform) {
        let display = display_bounds(selection, transform);
        let start = display_to_source(
            CropPoint {
                x: display.origin.x.as_f32(),
                y: display.origin.y.as_f32(),
            },
            transform,
        );
        let end = display_to_source(
            CropPoint {
                x: (display.origin.x + display.size.width).as_f32(),
                y: (display.origin.y + display.size.height).as_f32(),
            },
            transform,
        );
        assert!((start.x - selection.x as f32).abs() < 0.001);
        assert!((start.y - selection.y as f32).abs() < 0.001);
        assert!((end.x - (selection.x + selection.width) as f32).abs() < 0.001);
        assert!((end.y - (selection.y + selection.height) as f32).abs() < 0.001);
    }

    #[test]
    fn crop_wheel_normalizes_detents_fractional_lines_and_page_mode() {
        use super::{ScrollDelta, crop_zoom_factor};
        let factor = |y, lines| crop_zoom_factor(&ScrollDelta::Lines(point(0., y)), || lines);
        for lines in [1, 3, 6, u32::MAX] {
            for detents in [-1., 0.25, 1.] {
                let zoom = factor(lines as f32 * detents, Some(lines)).unwrap();
                assert_eq!(zoom, (detents * 40. / 240.).exp());
            }
        }
        assert_eq!(factor(0., Some(3)), None);
        assert_eq!(factor(3., Some(0)), None);
        assert_eq!(factor(3., None), None);
        assert_eq!(factor(f32::NAN, Some(3)), None);
    }

    #[test]
    fn crop_wheel_preserves_pixel_deltas_and_limits_zoom() {
        use super::{MAX_CROP_ZOOM, MIN_CROP_ZOOM, ScrollDelta, anchored_zoom, crop_zoom_factor};
        let factor = |y| {
            crop_zoom_factor(&ScrollDelta::Pixels(point(px(0.), px(y))), || panic!("pixel event"))
                .unwrap()
        };
        assert_eq!(factor(10.), (10_f32 / 240.).exp());
        assert_eq!(factor(-1000.), 0.5);
        assert_eq!(factor(1000.), 2.);
        let bounds = viewport(100., 100.);
        for (zoom, delta) in [(MIN_CROP_ZOOM, -1000.), (MAX_CROP_ZOOM, 1000.)] {
            let previous = crop_transform(bounds, (100, 100), Some(zoom), CropPoint::default());
            let (limited, _) = anchored_zoom(bounds, (100, 100), previous, CropPoint::default(), factor(delta));
            assert_eq!(limited, zoom);
        }
    }

    #[test]
    fn crop_pan_centers_fitted_axes_and_stops_at_overflow_edges() {
        let bounds = Bounds::new(point(px(10.), px(20.)), size(px(100.), px(80.)));
        for sign in [-1., 1.] {
            let drag = CropPoint { x: sign * 900., y: sign * 900. };
            let (wide, pan) = super::crop_layout(bounds, (160, 76), Some(1.), drag);
            assert_eq!(pan, CropPoint { x: sign * 30., y: 0. });
            assert_eq!(wide.origin.x, 10. - 30. + sign * 30.);
            assert_eq!(wide.origin.y, 22.);
            let (tall, pan) = super::crop_layout(bounds, (100, 120), Some(1.), drag);
            assert_eq!(pan, CropPoint { x: 0., y: sign * 20. });
            assert_eq!(tall.origin.x, 10.);
            assert_eq!(tall.origin.y, 20. - 20. + sign * 20.);
        }
    }

    #[test]
    fn crop_pan_zoom_uses_displayed_origin_and_resize_retires_hidden_pan() {
        let bounds = viewport(100., 100.);
        let dimensions = (100, 100);
        let previous = crop_transform(bounds, dimensions, Some(3.), CropPoint { x: 70., y: -70. });
        let pointer = CropPoint { x: 6., y: 94. };
        let anchor = display_to_source(pointer, previous);
        let (zoom, pan) = super::anchored_zoom(bounds, dimensions, previous, pointer, 2. / 3.);
        assert_eq!(pan, CropPoint { x: 32., y: -32. });
        let next = crop_transform(bounds, dimensions, Some(zoom), pan);
        assert_eq!(source_to_display(anchor, next), pointer);
        let selection = ImageCropRect { x: 12, y: 16, width: 55, height: 47 };
        assert_selection_at_source_bounds(selection, previous);
        assert_selection_at_source_bounds(selection, next);
        let (_, resized_pan) = super::crop_layout(viewport(210., 200.), dimensions, Some(zoom), pan);
        assert_eq!(resized_pan, CropPoint::default());
        let restored = crop_transform(bounds, dimensions, Some(zoom), resized_pan);
        assert_eq!(restored.origin, CropPoint { x: -50., y: -50. });
        let reset = crop_transform(bounds, dimensions, fit_zoom(bounds, dimensions), resized_pan);
        assert_eq!(reset.origin, CropPoint::default());
        assert_eq!(reset.zoom, 1.);
    }

    #[test]
    fn initial_fit_uses_first_usable_viewport_and_resize_retains_it_until_reset() {
        let dimensions = (96, 72);
        let first_viewport = viewport(648.0, 486.0);
        let resized_viewport = viewport(400.0, 300.0);
        let mut zoom = None;

        assert!(!fit_zoom_if_uninitialized(
            &mut zoom,
            viewport(0.0, 0.0),
            dimensions,
        ));
        assert!(zoom.is_none());
        assert!(fit_zoom_if_uninitialized(
            &mut zoom,
            first_viewport,
            dimensions,
        ));
        let initial_fit = zoom.unwrap();
        assert_eq!(initial_fit, 6.75);

        assert!(!fit_zoom_if_uninitialized(
            &mut zoom,
            resized_viewport,
            dimensions,
        ));
        assert_eq!(zoom, Some(initial_fit));

        let reset_zoom = fit_zoom_for_viewport(Some(resized_viewport), dimensions).unwrap();
        assert_eq!(reset_zoom, 400.0 / 96.0);
        assert!(reset_zoom < initial_fit);
        assert_eq!(fit_zoom(viewport(0.0, 300.0), dimensions), None);
    }

    #[test]
    fn fit_and_resize_keep_source_selection_coordinates_unchanged() {
        let dimensions = (96, 72);
        let selection = ImageCropRect {
            x: 13,
            y: 9,
            width: 48,
            height: 37,
        };
        let first_viewport = viewport(648.0, 486.0);
        let resized_viewport = viewport(400.0, 300.0);
        let zoom = fit_zoom_for_viewport(Some(first_viewport), dimensions);
        let first = crop_transform(first_viewport, dimensions, zoom, CropPoint::default());
        let resized = crop_transform(resized_viewport, dimensions, zoom, CropPoint::default());
        let reset_zoom = fit_zoom_for_viewport(Some(resized_viewport), dimensions);
        let reset = crop_transform(
            resized_viewport,
            dimensions,
            reset_zoom,
            CropPoint::default(),
        );

        assert_eq!(first.zoom, 6.75);
        assert_eq!(resized.zoom, first.zoom);
        assert_eq!(reset.zoom, 400.0 / 96.0);
        assert_selection_at_source_bounds(selection, first);
        assert_selection_at_source_bounds(selection, resized);
        assert_selection_at_source_bounds(selection, reset);
    }

    #[test]
    fn stock_file_queries_route_to_the_installed_crop_picker() {
        use crate::gpui_frontend::search_providers::{InstalledLauncherProviders, search_routed};
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = std::collections::HashSet::from(["crop".to_owned()]);
        for query in ["crop image", "crop file"] {
            let actions = search_routed(providers.plugins(), query, Some(&enabled), None);
            let [(provider, action)] = actions.as_slice() else {
                panic!("unexpected crop results for {query}");
            };
            assert_eq!(provider, "crop");
            let installed =
                parse_installed_search_invocation(action.clone(), ActivationSource::Enter)
                    .expect("stock Crop Image dispatches to the picker");
            assert_eq!(installed.route, InstalledSearchRoute::CropImage);
        }
    }

    #[test]
    fn stock_screenshot_crop_aliases_route_to_the_native_selection() {
        use crate::gpui_frontend::search_providers::{InstalledLauncherProviders, search_routed};
        let providers = InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = std::collections::HashSet::from(["crop".to_owned()]);
        for query in ["crop screenshot", "crop screen", "crop clip"] {
            let actions = search_routed(providers.plugins(), query, Some(&enabled), None);
            let [(provider, action)] = actions.as_slice() else {
                panic!("unexpected crop results for {query}");
            };
            assert_eq!(provider, "crop");
            let installed =
                parse_installed_search_invocation(action.clone(), ActivationSource::Enter)
                    .expect("stock Screenshot Crop dispatches to the native selection");
            assert_eq!(installed.route, InstalledSearchRoute::CropScreenshot);
        }
        let actions = search_routed(providers.plugins(), "crop", Some(&enabled), None);
        assert_eq!(actions.len(), 2);
        for expected in ["crop:screenshot", "crop:image"] {
            assert!(actions.iter().any(|(_, action)| action.action == expected));
        }
    }

    #[test]
    fn handles_and_new_selection_use_source_pixels_at_non_default_zoom() {
        let dimensions = (96, 72);
        let full = full_selection(dimensions);
        let transform = CropTransform {
            origin: CropPoint { x: 18.0, y: 32.0 },
            zoom: 3.0,
        };
        let action = selection_action(
            source_to_display(CropPoint { x: 96.0, y: 72.0 }, transform),
            full,
            dimensions,
            transform,
        )
        .unwrap();
        let result = action.selection(CropPoint { x: 30.0, y: 20.0 }, dimensions);
        assert_eq!(result, full_selection((30, 20)));

        let action = selection_action(
            source_to_display(CropPoint { x: 46.0, y: 30.0 }, transform),
            result,
            dimensions,
            transform,
        )
        .unwrap();
        assert_eq!(
            action.selection(CropPoint { x: 41.0, y: 27.0 }, dimensions),
            ImageCropRect {
                x: 41,
                y: 27,
                width: 5,
                height: 3
            },
        );
    }

    #[test]
    fn moving_a_selection_clamps_without_changing_its_width_or_height() {
        let selection = ImageCropRect {
            x: 10,
            y: 20,
            width: 20,
            height: 15,
        };
        let transform = CropTransform {
            origin: CropPoint::default(),
            zoom: 2.0,
        };
        let action = selection_action(
            source_to_display(CropPoint { x: 20.0, y: 27.0 }, transform),
            selection,
            (96, 72),
            transform,
        )
        .unwrap();
        assert_eq!(
            action.selection(CropPoint { x: 120.0, y: -8.0 }, (96, 72)),
            ImageCropRect {
                x: 76,
                y: 0,
                ..selection
            },
        );
    }
}
