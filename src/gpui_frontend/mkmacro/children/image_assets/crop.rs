//! Crop managed reference pixels without handing the editor a filesystem path.
use super::*;
use super::super::image_test::{managed_image_is_available, managed_image_reference as reference};
use multi_launcher::gui::image_crop_editor::{
    CropHandle, CropPoint, CropTransform, MAX_CROP_ZOOM, MIN_CROP_ZOOM, display_to_source,
    move_rect, resize_rect, selection_from_drag, source_to_display,
};
use multi_launcher::image_crop::{ImageCropRect, crop_rgba};

type Frame = Arc<image::RgbaImage>;

pub(in crate::gpui_frontend::mkmacro::children) struct ImageCrop {
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    basis: EditorDraftReceipt,
    target: Option<condition::VisualTarget>,
    source: MkImageRef,
    revision: u64,
    native: NativeWindow,
    name: Entity<InputState>,
    loaded: Option<Loaded>,
    error: Option<String>,
    confirming: bool,
    preparing: bool,
}

struct Loaded {
    pixels: Frame,
    texture: Arc<gpui::RenderImage>,
    selection: ImageCropRect,
    bounds: Option<Bounds<Pixels>>,
    zoom: Option<f32>,
    pan: CropPoint,
    drag: Option<Drag>,
}

#[derive(Clone, Copy)]
enum Drag {
    Pan(CropPoint, CropPoint),
    Create(CropPoint),
    Move(CropPoint, ImageCropRect),
    Resize(CropHandle, ImageCropRect),
}

fn filename(name: &str) -> Result<MkImageRef, String> {
    let text = name.trim();
    if text.is_empty() {
        return Err("Enter a PNG filename.".into());
    }
    MkImageRef::new(if text.to_ascii_lowercase().ends_with(".png") {
        text.to_owned()
    } else {
        format!("{text}.png")
    })
}

fn suggested(source: &MkImageRef) -> String {
    let stem = source
        .filename()
        .rsplit_once('.')
        .map_or("", |(stem, _)| stem);
    (!stem.is_empty())
        .then(|| filename(&format!("{stem}_cropped")).ok())
        .flatten()
        .map_or_else(|| "cropped.png".into(), |image| image.filename().to_owned())
}

fn full((width, height): (u32, u32)) -> ImageCropRect {
    ImageCropRect {
        x: 0,
        y: 0,
        width,
        height,
    }
}

fn position(p: Point<Pixels>) -> CropPoint {
    CropPoint {
        x: p.x.as_f32(),
        y: p.y.as_f32(),
    }
}

fn transform(
    bounds: Bounds<Pixels>,
    dimensions: (u32, u32),
    zoom: Option<f32>,
    pan: CropPoint,
) -> CropTransform {
    let (w, h) = (dimensions.0 as f32, dimensions.1 as f32);
    let (vw, vh) = (bounds.size.width.as_f32(), bounds.size.height.as_f32());
    let zoom = zoom
        .unwrap_or_else(|| (vw / w).min(vh / h))
        .clamp(MIN_CROP_ZOOM, MAX_CROP_ZOOM);
    let axis = |space: f32, offset: f32| {
        let limit = (-space / 2.).max(0.);
        space / 2. + offset.clamp(-limit, limit)
    };
    CropTransform {
        zoom,
        origin: CropPoint {
            x: bounds.left().as_f32() + axis(vw - w * zoom, pan.x),
            y: bounds.top().as_f32() + axis(vh - h * zoom, pan.y),
        },
    }
}

fn display(rect: ImageCropRect, view: CropTransform) -> Bounds<Pixels> {
    let p = source_to_display(
        CropPoint {
            x: rect.x as f32,
            y: rect.y as f32,
        },
        view,
    );
    Bounds::new(
        point(px(p.x), px(p.y)),
        size(
            px(rect.width as f32 * view.zoom),
            px(rect.height as f32 * view.zoom),
        ),
    )
}

fn handles(rect: Bounds<Pixels>) -> [(CropHandle, Point<Pixels>); 8] {
    let (l, r, t, b, c) = (
        rect.left(),
        rect.right(),
        rect.top(),
        rect.bottom(),
        rect.center(),
    );
    [
        (CropHandle::TopLeft, point(l, t)),
        (CropHandle::TopRight, point(r, t)),
        (CropHandle::BottomLeft, point(l, b)),
        (CropHandle::BottomRight, point(r, b)),
        (CropHandle::Top, point(c.x, t)),
        (CropHandle::Bottom, point(c.x, b)),
        (CropHandle::Left, point(l, c.y)),
        (CropHandle::Right, point(r, c.y)),
    ]
}

fn begin(
    selection: ImageCropRect,
    dimensions: (u32, u32),
    view: CropTransform,
    p: Point<Pixels>,
) -> Option<Drag> {
    let rect = display(selection, view);
    let nearest = handles(rect)
        .into_iter()
        .filter_map(|(handle, center)| {
            let distance = (p.x - center.x).as_f32().hypot((p.y - center.y).as_f32());
            (distance <= 8.).then_some((handle, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((handle, _)) = nearest {
        return Some(Drag::Resize(handle, selection));
    }
    let source = display_to_source(position(p), view);
    if selection != full(dimensions) && rect.contains(&p) {
        Some(Drag::Move(source, selection))
    } else {
        display(full(dimensions), view)
            .contains(&p)
            .then_some(Drag::Create(source))
    }
}

impl Loaded {
    fn view(&self, bounds: Bounds<Pixels>) -> CropTransform {
        transform(bounds, self.pixels.dimensions(), self.zoom, self.pan)
    }

    fn center_on(&mut self, bounds: Bounds<Pixels>, origin: CropPoint) {
        let center = transform(
            bounds,
            self.pixels.dimensions(),
            self.zoom,
            CropPoint::default(),
        )
        .origin;
        self.pan = CropPoint {
            x: origin.x - center.x,
            y: origin.y - center.y,
        };
        let actual = self.view(bounds).origin;
        self.pan = CropPoint {
            x: actual.x - center.x,
            y: actual.y - center.y,
        };
    }

    fn zoom_at(&mut self, bounds: Bounds<Pixels>, p: CropPoint, delta: f32) {
        if !delta.is_finite() || self.drag.is_some() {
            return;
        }
        let old = self.view(bounds);
        let src = display_to_source(p, old);
        let zoom = (old.zoom * (delta * 0.003).exp()).clamp(MIN_CROP_ZOOM, MAX_CROP_ZOOM);
        self.zoom = Some(zoom);
        self.center_on(
            bounds,
            CropPoint {
                x: p.x - src.x * zoom,
                y: p.y - src.y * zoom,
            },
        );
    }

    fn pointer(&mut self, p: Point<Pixels>, button: MouseButton, end: bool) -> bool {
        let (Some(bounds), Some(drag)) = (self.bounds, self.drag) else {
            return false;
        };
        let expected = if matches!(drag, Drag::Pan(..)) {
            MouseButton::Middle
        } else {
            MouseButton::Left
        };
        if button != expected {
            return false;
        }
        let (w, h) = self.pixels.dimensions();
        let p = position(p);
        let source = display_to_source(p, self.view(bounds));
        match drag {
            Drag::Pan(start, origin) => self.center_on(
                bounds,
                CropPoint {
                    x: origin.x + p.x - start.x,
                    y: origin.y + p.y - start.y,
                },
            ),
            Drag::Create(start) if source != start => {
                self.selection = selection_from_drag(start, source, w, h)
            }
            Drag::Create(_) => {}
            Drag::Move(start, rect) => {
                self.selection = move_rect(
                    rect,
                    (source.x - start.x).round() as i64,
                    (source.y - start.y).round() as i64,
                    w,
                    h,
                )
            }
            Drag::Resize(handle, rect) => self.selection = resize_rect(rect, handle, source, w, h),
        }
        if end {
            self.drag = None;
        }
        true
    }
}

fn draw_selection(window: &mut Window, rect: Bounds<Pixels>) {
    let line = px(2.);
    let color = rgb(0x56ceff);
    for y in [rect.top(), rect.bottom() - line] {
        window.paint_quad(fill(
            Bounds::new(point(rect.left(), y), size(rect.size.width, line)),
            color,
        ));
    }
    for x in [rect.left(), rect.right() - line] {
        window.paint_quad(fill(
            Bounds::new(point(x, rect.top()), size(line, rect.size.height)),
            color,
        ));
    }
    for (_, p) in handles(rect) {
        window.paint_quad(fill(
            Bounds::new(point(p.x - px(4.), p.y - px(4.)), size(px(8.), px(8.))),
            color,
        ));
    }
}

struct Save {
    pixels: Frame,
    selection: ImageCropRect,
    name: MkImageRef,
    replace: bool,
}

fn prepare(
    save: &Save,
    current: &image::RgbaImage,
) -> Result<(Frame, image_025::RgbaImage), String> {
    if save.pixels.as_ref() != current {
        return Err("The reference image changed. Cancel and reopen Crop.".into());
    }
    let pixels = crop_rgba(&save.pixels, save.selection).map_err(|error| error.to_string())?;
    let preview = capture_thumbnail(&pixels).ok_or("Cannot display the cropped reference.")?;
    Ok((Arc::new(pixels), preview))
}

fn preview_texture(pixels: &image::RgbaImage) -> Option<image_025::RgbaImage> {
    // Managed references may be much wider than a GPU texture. Only reduce
    // the display copy. Selection and publication always use source pixels.
    let extent = pixels.width().max(pixels.height());
    let display;
    let pixels = if extent > 4096 {
        let scaled = |side: u32| ((u64::from(side) * 4096 / u64::from(extent)) as u32).max(1);
        display =
            image::imageops::thumbnail(pixels, scaled(pixels.width()), scaled(pixels.height()));
        &display
    } else {
        pixels
    };
    crate::gpui_frontend::screenshot_editor::bgra_for_render_image(pixels)
}

impl Pane {
    fn crop_canvas(&self, id: EntityId, cx: &Context<Self>) -> AnyElement {
        let owner = cx.weak_entity();
        let events = owner.clone();
        let paint = canvas(
            move |bounds, window, app| {
                owner
                    .update(app, |pane, cx| {
                        let loaded = pane
                            .image_crop
                            .as_mut()
                            .filter(|crop| crop.name.entity_id() == id)?
                            .loaded
                            .as_mut()?;
                        if loaded.bounds != Some(bounds) {
                            // The fit percentage is known only after layout.
                            if loaded.zoom.is_none() && loaded.bounds.map(|old| old.size) != Some(bounds.size) {
                                let owner = cx.weak_entity();
                                window.defer(cx, move |_, app| {
                                    let _ = owner.update(app, |pane, cx| {
                                        if pane.image_crop.as_ref().is_some_and(|crop| crop.name.entity_id() == id) {
                                            cx.notify();
                                        }
                                    });
                                });
                            }
                            loaded.drag = None;
                            loaded.bounds = Some(bounds);
                        }
                        let view = loaded.view(bounds);
                        Some((
                            display(full(loaded.pixels.dimensions()), view),
                            display(loaded.selection, view),
                            loaded.texture.clone(),
                        ))
                    })
                    .ok()
                    .flatten()
            },
            move |bounds, draw, window, _| {
                let moving = events.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture
                        && let Some(button) = event.pressed_button
                    {
                        let _ = moving.update(app, |pane, cx| {
                            pane.crop_pointer(id, event.position, button, false, window, cx);
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture {
                        let _ = events.update(app, |pane, cx| {
                            pane.crop_pointer(id, event.position, event.button, true, window, cx);
                        });
                    }
                });
                if let Some((image, selection, texture)) = draw {
                    if let Err(error) =
                        window.paint_image(bounds, image, Corners::default(), texture, 0, false)
                    {
                        tracing::warn!(%error, "Could not paint the managed crop preview");
                    }
                    draw_selection(window, selection);
                }
            },
        )
        .absolute()
        .inset_0();
        let mut area = div()
            .id("mkmacro-crop-canvas")
            .relative()
            .flex_1()
            .min_h(px(100.))
            .overflow_hidden()
            .cursor(CursorStyle::Crosshair)
            .bg(rgb(0x191b20))
            .child(paint)
            .on_scroll(cx.listener(move |pane, event: &ScrollEvent, window, cx| {
                if !pane.crop_current(id, window, cx) {
                    return;
                }
                let Some(loaded) = pane
                    .image_crop
                    .as_mut()
                    .filter(|crop| !crop.preparing && !crop.confirming)
                    .and_then(|crop| crop.loaded.as_mut())
                else {
                    return;
                };
                let Some(bounds) = loaded.bounds else { return };
                let delta = match event.delta {
                    ScrollDelta::Pixels(p) => p.y.as_f32(),
                    ScrollDelta::Lines(p) => p.y.clamp(-12., 12.) * 14.,
                };
                loaded.zoom_at(bounds, position(event.position), delta);
                cx.stop_propagation();
                cx.notify();
            }));
        for button in [MouseButton::Left, MouseButton::Middle] {
            area = area.on_mouse_down(
                button,
                cx.listener(move |pane, event: &MouseDownEvent, window, cx| {
                    if !pane.crop_current(id, window, cx) {
                        return;
                    }
                    let Some(loaded) = pane
                        .image_crop
                        .as_mut()
                        .filter(|crop| !crop.preparing && !crop.confirming)
                        .and_then(|crop| crop.loaded.as_mut())
                    else {
                        return;
                    };
                    let Some(bounds) = loaded.bounds else { return };
                    let view = loaded.view(bounds);
                    loaded.drag = if button == MouseButton::Middle {
                        Some(Drag::Pan(position(event.position), view.origin))
                    } else {
                        begin(
                            loaded.selection,
                            loaded.pixels.dimensions(),
                            view,
                            event.position,
                        )
                    };
                    pane.focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        }
        area.into_any_element()
    }

    fn crop_pointer(
        &mut self,
        id: EntityId,
        p: Point<Pixels>,
        button: MouseButton,
        end: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.image_crop.as_ref().is_some_and(|crop| {
            crop.name.entity_id() == id
                && crop
                    .loaded
                    .as_ref()
                    .is_some_and(|loaded| loaded.drag.is_some())
        }) {
            return;
        }
        let current = self.crop_current(id, window, cx);
        if let Some(loaded) = self
            .image_crop
            .as_mut()
            .and_then(|crop| crop.loaded.as_mut())
        {
            if !current {
                loaded.drag = None;
            } else if loaded.pointer(p, button, end) {
                cx.notify();
            }
        }
    }

    fn crop_command(
        &mut self,
        id: EntityId,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.in_host(window)
            || window.has_active_dialog(cx)
            || !self
                .image_crop
                .as_ref()
                .is_some_and(|c| c.name.entity_id() == id)
        {
            return;
        }
        if matches!(command, Command::Cancel) {
            self.cancel_image_crop(window, cx);
            return;
        }
        if !self.crop_current(id, window, cx) {
            return;
        }
        let Some(crop) = self.image_crop.as_mut() else {
            return;
        };
        let Some(loaded) = &mut crop.loaded else {
            return;
        };
        if crop.preparing
            || crop.name.read(cx).has_active_composition()
            || loaded.drag.is_some()
            || crop.confirming != matches!(command, Command::Replace)
        {
            return;
        }
        crop.error = None;
        cx.notify();
        match command {
            Command::Reset | Command::Full => {
                loaded.selection = full(loaded.pixels.dimensions());
                if matches!(command, Command::Reset) {
                    loaded.zoom = None;
                    loaded.pan = CropPoint::default();
                }
            }
            Command::Ask => {
                crop.confirming = true;
                self.focus.focus(window, cx);
            }
            Command::Save | Command::Replace => {
                let replace = matches!(command, Command::Replace);
                let name = if replace {
                    crop.source.clone()
                } else {
                    match filename(crop.name.read(cx).value().as_str()) {
                        Ok(name) => name,
                        Err(error) => {
                            crop.error = Some(error);
                            return;
                        }
                    }
                };
                if !replace {
                    crop.name.update(cx, |input, cx| {
                        input.set_value(name.filename().to_owned(), window, cx)
                    });
                }
                let save = Save {
                    pixels: loaded.pixels.clone(),
                    selection: loaded.selection,
                    name,
                    replace,
                };
                self.crop_work(Some(save), cx);
            }
            Command::Cancel => {}
        }
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn image_crop_editor(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(crop) = &self.image_crop else {
            return Empty.into_any_element();
        };
        let id = crop.name.entity_id();
        let button = |key: &'static str, label: &'static str, command: Command| {
            Button::new(key)
                .label(label)
                .small()
                .disabled(crop.preparing && !matches!(command, Command::Cancel))
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.crop_command(id, command, window, cx)
                }))
        };
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .flex_shrink_0();
        let mut panel = div()
            .id("mkmacro-image-crop")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap_2()
            .p_2()
            .overflow_y_scrollbar()
            .child(
                Label::new(format!("Crop reference image · {}", crop.source.filename()))
                    .id("mkmacro-crop-heading"),
            );
        if crop.confirming {
            panel = panel.child(Label::new(format!("Overwrite {} with this crop? Every macro using this reference will see the change.",
                crop.source.filename())).id("mkmacro-crop-question").whitespace_normal());
            actions = actions.child(button(
                "mkmacro-crop-confirm",
                "Confirm Replacement",
                Command::Replace,
            ));
        } else if let Some(loaded) = &crop.loaded {
            let rect = loaded.selection;
            let zoom = loaded.bounds.map_or_else(
                || "Fit".to_owned(),
                |bounds| format!("Zoom {:.0}%", loaded.view(bounds).zoom * 100.),
            );
            panel = panel
                .child(
                    Label::new(format!(
                        "{} × {} px · Selection {}, {} · {} × {} px · {zoom}",
                        loaded.pixels.width(),
                        loaded.pixels.height(),
                        rect.x,
                        rect.y,
                        rect.width,
                        rect.height
                    ))
                    .id("mkmacro-crop-dimensions"),
                )
                .child(
                    Label::new(
                        "Drag to select, move or resize · Middle drag to pan · Wheel to zoom",
                    )
                    .id("mkmacro-crop-instructions")
                    .whitespace_normal(),
                )
                .child(self.crop_canvas(id, cx))
                .child(
                    Input::new(&crop.name)
                        .aria_label("Save crop as PNG")
                        .disabled(crop.preparing),
                );
            actions = actions
                .child(button("mkmacro-crop-reset", "Reset", Command::Reset))
                .child(button(
                    "mkmacro-crop-full",
                    "Select Full Image",
                    Command::Full,
                ))
                .child(button("mkmacro-crop-save", "Save As", Command::Save))
                .child(button(
                    "mkmacro-crop-overwrite",
                    "Overwrite Current",
                    Command::Ask,
                ));
        }
        if crop.preparing {
            panel = panel.child(
                Label::new(if crop.loaded.is_some() {
                    "Preparing crop…"
                } else {
                    "Loading image…"
                })
                .id("mkmacro-crop-progress"),
            );
        }
        if let Some(error) = &crop.error {
            panel = panel.child(
                Label::new(error.clone())
                    .id("mkmacro-crop-error")
                    .whitespace_normal(),
            );
        }
        panel
            .child(actions.child(button("mkmacro-crop-cancel", "Cancel", Command::Cancel)))
            .into_any_element()
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn image_crop_button(
        &self,
        target: Option<condition::VisualTarget>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mount = self.mount.clone();
        let draft = self
            .editor
            .as_ref()
            .map(|editor| editor.comment.entity_id());
        let id = target.as_ref().map_or_else(
            || "mkmacro-crop-asset".to_owned(),
            |target| format!("mkmacro-crop-condition-{}", target.node_id()),
        );
        let enabled = self.interactive(cx)
            && self.image_picker.is_none()
            && self.pending_image_import.is_none()
            && !self.selecting_region()
            && reference(self, target.as_ref(), cx).is_some();
        Button::new(id)
            .small()
            .label("Crop…")
            .disabled(!enabled)
            .on_click(cx.listener(move |pane, _, window, cx| {
                if !image_mount_current(&mount, &pane.mount)
                    || !pane.in_host(window)
                    || !pane.interactive(cx)
                    || pane.image_picker.is_some()
                    || pane.pending_image_import.is_some()
                    || pane.selecting_region()
                    || pane.image_crop.is_some()
                {
                    return;
                }
                let Some(editor) = pane
                    .editor
                    .as_ref()
                    .filter(|e| Some(e.comment.entity_id()) == draft)
                else {
                    return;
                };
                let Some(source) = reference(pane, target.as_ref(), cx) else {
                    return;
                };
                let Some(native) = checked_active_dialog_owner(window)
                    .ok()
                    .flatten()
                    .filter(|native| pane.native_host == Some(*native))
                else {
                    return;
                };
                let Some(root) = pane.root.upgrade() else {
                    return;
                };
                let revision = root
                    .read(cx)
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire);
                let name =
                    cx.new(|cx| InputState::new(window, cx).default_value(suggested(&source)));
                pane.image_crop = Some(ImageCrop {
                    mount: mount.clone(),
                    receipt: pane.receipt,
                    native,
                    revision,
                    source,
                    basis: EditorDraftReceipt::capture(editor, &editor.fields, cx),
                    target: target.clone(),
                    name,
                    loaded: None,
                    error: None,
                    confirming: false,
                    preparing: false,
                });
                pane.focus.focus(window, cx);
                pane.crop_work(None, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    fn crop_current(&self, id: EntityId, window: &Window, cx: &App) -> bool {
        let Some(crop) = &self.image_crop else {
            return false;
        };
        crop.name.entity_id() == id
            && image_mount_current(&crop.mount, &self.mount)
            && crop.receipt == self.receipt
            && self.in_host(window)
            && self.dialog_interactive(cx)
            && self.native_host == Some(crop.native)
            && window.is_window_active()
            && current_foreground_identity() == Some(crop.native.identity)
            && !window.has_active_prompt()
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && json_utility::native_host_current(
                        &root.root_visibility,
                        crop.revision,
                        Some(crop.native),
                        self.popout,
                    )
            })
            && self
                .editor
                .as_ref()
                .is_some_and(|editor| crop.basis.matches(editor, &editor.fields, cx))
            && reference(self, crop.target.as_ref(), cx).as_ref() == Some(&crop.source)
    }

    pub(in crate::gpui_frontend::mkmacro::children) fn cancel_image_crop(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(crop) = &mut self.image_crop {
            if crop.name.read(cx).has_active_composition() {
                return;
            }
            if crop.confirming {
                crop.confirming = false;
            } else {
                self.finish_crop_editor(window, cx);
            }
            cx.notify();
        }
    }

    fn finish_crop_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(loaded) = self.image_crop.take().and_then(|crop| crop.loaded) {
            cx.drop_image(loaded.texture, Some(window));
        }
        self.focus.focus(window, cx);
    }

    fn crop_work(&mut self, save: Option<Save>, cx: &mut Context<Self>) {
        let Some(crop) = &mut self.image_crop else {
            return;
        };
        let Some(store) = self
            .manager
            .upgrade()
            .and_then(|manager| manager.read(cx).store.clone())
        else {
            crop.error = Some("The macro store is unavailable.".into());
            return;
        };
        let id = crop.name.entity_id();
        let source = crop.source.clone();
        crop.error = None;
        crop.preparing = true;
        crop.confirming = false;
        let host = self.host;
        let task = cx.background_executor().spawn(async move {
            let assets = store.image_refs().map_err(|error| error.to_string())?;
            if !managed_image_is_available(&source, &assets) {
                return Err("The reference image is no longer in the managed library.".into());
            }
            let pixels = preview::decode_reference_pixels(&store, &source)?;
            let (frame, texture) = if let Some(save) = &save {
                prepare(save, &pixels)?
            } else {
                let texture =
                    preview_texture(&pixels).ok_or("Cannot display the reference image.")?;
                (Arc::new(pixels), texture)
            };
            Ok::<_, String>((frame, texture, save.map(|s| (s.name, s.replace))))
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let Some(view) = weak.upgrade() else { return };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !pane
                    .image_crop
                    .as_ref()
                    .is_some_and(|crop| crop.name.entity_id() == id && crop.preparing)
                {
                    return;
                }
                let current = pane.crop_current(id, window, cx);
                let Some(crop) = &mut pane.image_crop else {
                    return;
                };
                crop.preparing = false;
                cx.notify();
                if !current {
                    crop.error = Some(
                        "The image editor is no longer current. Cancel and reopen Crop.".into(),
                    );
                    return;
                }
                let (pixels, texture, save) = match result {
                    Ok(value) => value,
                    Err(error) => {
                        crop.error = Some(error);
                        return;
                    }
                };
                let texture =
                    Arc::new(gpui::RenderImage::new(vec![image_025::Frame::new(texture)]));
                if let Some((image, replace)) = save {
                    if !replace
                        && filename(crop.name.read(cx).value().as_str()).as_ref().ok()
                            != Some(&image)
                    {
                        crop.error = Some(
                            "The output filename changed. Review the crop and save again.".into(),
                        );
                        return;
                    }
                    let choice = if replace {
                        ImageImportChoice::ReplaceExisting
                    } else {
                        ImageImportChoice::SaveAs(image.clone())
                    };
                    let preview = CapturePreview {
                        name: crop.name.clone(),
                        texture,
                    };
                    let basis = crop.basis.clone();
                    let target = crop.target.clone();
                    let Some(loaded) = crop.loaded.as_ref() else { return };
                    let source = ImageSource::Crop {
                        pixels,
                        source: crop.source.clone(),
                        expected: loaded.pixels.clone(),
                    };
                    pane.start_image_import(
                        source,
                        Some((image, choice)),
                        basis,
                        Some(preview),
                        target,
                        cx,
                    );
                    if pane.image_picker.is_some() {
                        pane.finish_crop_editor(window, cx);
                    } else if let Some(crop) = &mut pane.image_crop {
                        crop.error = Some("Unable to start saving this crop. Try again.".into());
                    }
                } else {
                    crop.loaded = Some(Loaded {
                        selection: full(pixels.dimensions()),
                        pixels,
                        texture,
                        drag: None,
                        bounds: None,
                        zoom: None,
                        pan: CropPoint::default(),
                    });
                }
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy)]
enum Command {
    Reset,
    Full,
    Save,
    Ask,
    Replace,
    Cancel,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn managed_crop_names_keep_png_suffix_and_reject_directory_components() {
        assert_eq!(
            suggested(&MkImageRef::new("ref.PNG").unwrap()),
            "ref_cropped.png"
        );
        assert_eq!(filename(" name ").unwrap().filename(), "name.png");
        assert_eq!(filename("edited.png").unwrap().filename(), "edited.png");
        for invalid in ["", "  ", "../else", "folder/file.png"] {
            assert!(filename(invalid).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn managed_crop_preserves_source_pixels_and_refuses_changed_reference() {
        let pixels = Arc::new(image::RgbaImage::from_fn(8, 6, |x, y| {
            image::Rgba([x as u8, y as u8, 45, 127])
        }));
        let mut save = Save {
            pixels: pixels.clone(),
            selection: ImageCropRect {
                x: 3,
                y: 2,
                width: 4,
                height: 2,
            },
            name: MkImageRef::new("test.png").unwrap(),
            replace: true,
        };
        let (crop, _) = prepare(&save, &pixels).unwrap();
        assert_eq!(crop.dimensions(), (4, 2));
        assert_eq!(crop.get_pixel(3, 1), pixels.get_pixel(6, 3));
        let mut changed = (*pixels).clone();
        changed.put_pixel(0, 0, image::Rgba([0; 4]));
        assert!(prepare(&save, &changed).is_err());
        save.selection.width = u32::MAX;
        assert!(prepare(&save, &pixels).is_err());
    }

    #[::core::prelude::v1::test]
    fn managed_crop_drag_modes_use_source_coordinates_and_keep_zoom_anchor() {
        let bounds = Bounds::new(point(px(20.), px(40.)), size(px(400.), px(300.)));
        let dimensions = (200, 150);
        let view = transform(bounds, dimensions, None, CropPoint::default());
        let selection = ImageCropRect {
            x: 20,
            y: 20,
            width: 100,
            height: 80,
        };
        let pixel = |x: f32, y: f32| point(px(20. + x * 2.), px(40. + y * 2.));
        assert_eq!(view.zoom, 2.);
        assert!(matches!(
            begin(full(dimensions), dimensions, view, pixel(32., 37.)),
            Some(Drag::Create(_))
        ));
        assert!(matches!(
            begin(selection, dimensions, view, pixel(32., 37.)),
            Some(Drag::Move(..))
        ));
        assert!(matches!(
            begin(selection, dimensions, view, pixel(120., 100.)),
            Some(Drag::Resize(CropHandle::BottomRight, _))
        ));
        assert!(begin(selection, dimensions, view, pixel(-12., 45.)).is_none());
        let pixels = Arc::new(image::RgbaImage::new(200, 150));
        let texture = Arc::new(gpui::RenderImage::new(vec![image_025::Frame::new(
            preview_texture(&pixels).unwrap(),
        )]));
        let mut loaded = Loaded {
            pixels,
            texture,
            selection,
            bounds: Some(bounds),
            zoom: None,
            pan: CropPoint::default(),
            drag: begin(selection, dimensions, view, pixel(32., 37.)),
        };
        assert!(loaded.pointer(pixel(42., 57.), MouseButton::Left, true));
        assert_eq!((loaded.selection.x, loaded.selection.y), (30, 40));
        assert!(loaded.drag.is_none());
        let anchor = position(pixel(70., 50.));
        loaded.zoom_at(bounds, anchor, 100.);
        let src = display_to_source(anchor, loaded.view(bounds));
        assert!((src.x - 70.).abs() < 0.001 && (src.y - 50.).abs() < 0.001);
        assert_eq!(loaded.selection.width, 100);
    }

    #[::core::prelude::v1::test]
    fn managed_crop_caps_only_the_texture_for_wide_references() {
        let pixels = image::RgbaImage::new(8192, 1);
        assert_eq!(preview_texture(&pixels).unwrap().dimensions(), (4096, 1));
        assert_eq!(pixels.dimensions(), (8192, 1));
    }
}
