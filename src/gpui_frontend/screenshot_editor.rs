use super::*;
use eframe::egui::{Color32, Pos2, Rect};
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use multi_launcher::annotation::redaction::{
    DEFAULT_BLUR_RADIUS, DEFAULT_PIXEL_BLOCK_SIZE, MAX_BLUR_RADIUS, MAX_PIXEL_BLOCK_SIZE,
    MIN_BLUR_RADIUS, MIN_PIXEL_BLOCK_SIZE, RedactionBounds, RedactionEffect, RedactionMode,
    RedactionOperation,
};
use multi_launcher::gui::{
    MarkupArrow, MarkupHistory, MarkupLayer, MarkupMarker, MarkupRect, MarkupStroke, MarkupText,
    render_markup_layers,
};
use multi_launcher::image_crop::ImageCropRect;
use multi_launcher::image_crop::crop_rgba;

mod numbers;

const KEY_PREFIX: &str = "screenshot-editor";
const MAX_RETAINED_IMAGE_PIXELS: u64 = 16_777_216;
const INK: [[u8; 3]; 5] = [
    [231, 76, 60],
    [241, 196, 15],
    [46, 204, 113],
    [52, 152, 219],
    [155, 89, 182],
];
const FILLS: [[u8; 3]; 6] = [[0, 0, 0], INK[0], INK[1], INK[2], INK[3], INK[4]];
const COLOR_NAMES: [&str; 6] = ["Black", "Red", "Yellow", "Green", "Blue", "Purple"];

fn swatch([r, g, b]: [u8; 3], selected: bool) -> impl IntoElement {
    // Kit's custom button fill is translucent. Keep the sample opaque and
    // the accompanying label on the theme surface for readable contrast.
    div()
        .size(px(16.))
        .flex_shrink_0()
        .bg(gpui_color(Color32::from_rgb(r, g, b)))
        .border_color(gpui_color(if selected { Color32::WHITE } else { Color32::BLACK }))
        .when(selected, |sample| sample.border_2())
        .when(!selected, |sample| sample.border_1())
}

fn slider_slot(width: f32, font_size: f32) -> f32 {
    let available = (width - 24.).max(1.);
    let half = (available - 8.) / 2.;
    if half >= font_size * 9. + 56. { half.floor() } else { available }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ScreenshotPaletteShortcut {
    Thickness(f32),
    Color(usize),
}

fn screenshot_palette_shortcut(key: &str) -> Option<ScreenshotPaletteShortcut> {
    match key {
        "[" => Some(ScreenshotPaletteShortcut::Thickness(-1.0)),
        "]" => Some(ScreenshotPaletteShortcut::Thickness(1.0)),
        "1" => Some(ScreenshotPaletteShortcut::Color(0)),
        "2" => Some(ScreenshotPaletteShortcut::Color(1)),
        "3" => Some(ScreenshotPaletteShortcut::Color(2)),
        "4" => Some(ScreenshotPaletteShortcut::Color(3)),
        "5" => Some(ScreenshotPaletteShortcut::Color(4)),
        _ => None,
    }
}

pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 960.0,
    height: 680.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.0,
    height: 320.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1920.0,
    height: 1600.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveTool {
    Pen,
    Arrow,
    Rectangle,
    Highlight,
    Marker,
    Text,
    Redact,
}

fn initial_tool(markup: multi_launcher::commands::ScreenshotMarkup) -> ActiveTool {
    match markup {
        multi_launcher::commands::ScreenshotMarkup::Rectangle => ActiveTool::Rectangle,
        multi_launcher::commands::ScreenshotMarkup::Pen => ActiveTool::Pen,
    }
}

#[derive(Clone)]
struct ActiveMarkup {
    tool: ActiveTool,
    transform: ImageTransform,
    start: Pos2,
    current: Pos2,
    points: Vec<Pos2>,
    color: Color32,
    thickness: f32,
    marker_number: Option<u64>,
    text_size: f32,
    redaction_effect: Option<RedactionEffect>,
}

#[derive(Clone, Copy)]
struct ActiveCrop {
    transform: ImageTransform,
    start: Pos2,
    current: Pos2,
}

#[derive(Clone)]
struct CanvasPaintState {
    transform: Option<ImageTransform>,
    markup: Option<ActiveMarkup>,
    crop: Option<ActiveCrop>,
    crop_selection: Option<Rect>,
}

struct TextDraft {
    input: Entity<InputState>,
    position: Pos2,
    color: Color32,
    size: f32,
    _subscription: Subscription,
}

#[derive(Clone)]
struct ScreenshotEffectReceipt {
    mount: MountIdentity,
    generation: u64,
    authority: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

struct ScreenshotSaveRequest {
    receipt: ScreenshotEffectReceipt,
    content: ScreenshotFileContent,
    default_path: std::path::PathBuf,
    auto_save: bool,
    copied_to_clipboard: bool,
}

enum ScreenshotFileContent {
    Compose {
        source: std::sync::Arc<image::RgbaImage>,
        layers: Vec<MarkupLayer>,
        crop_selection: Option<Rect>,
    },
    Accepted(std::sync::Arc<image::RgbaImage>),
}

struct ScreenshotCopyRequest {
    receipt: ScreenshotEffectReceipt,
    source: std::sync::Arc<image::RgbaImage>,
    layers: Vec<MarkupLayer>,
    crop_selection: Option<Rect>,
    default_path: std::path::PathBuf,
    auto_save: bool,
    save_file: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScreenshotOutputKind {
    Save,
    Copy,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TextDraftLayout {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    font_size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ImageRect {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

/// Maps source pixels to the current screen-space image bounds.
///
/// Zoom 1.0 is anchored to one source image pixel per GPUI pixel. The image
/// origin remains at the scroll area's content origin, matching stock egui's
/// source-pixel zoom and keeping crop, markup, and text on one transform.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ImageTransform {
    image_rect: ImageRect,
    image_width: u32,
    image_height: u32,
}

impl ImageTransform {
    fn from_bounds(bounds: Bounds<Pixels>, image_width: u32, image_height: u32) -> Option<Self> {
        let width = bounds.size.width.as_f32();
        let height = bounds.size.height.as_f32();
        if image_width == 0
            || image_height == 0
            || !width.is_finite()
            || !height.is_finite()
            || width <= 0.0
            || height <= 0.0
        {
            return None;
        }
        Some(Self {
            image_rect: ImageRect {
                left: bounds.origin.x.as_f32(),
                top: bounds.origin.y.as_f32(),
                width,
                height,
            },
            image_width,
            image_height,
        })
    }

    fn source_to_screen(self, point: Pos2) -> (f32, f32) {
        (
            self.image_rect.left + point.x * self.image_rect.width / self.image_width as f32,
            self.image_rect.top + point.y * self.image_rect.height / self.image_height as f32,
        )
    }

    fn screen_to_source(self, pointer: Point<Pixels>, clamp: bool) -> Option<Pos2> {
        let mut x = (pointer.x.as_f32() - self.image_rect.left) * self.image_width as f32
            / self.image_rect.width;
        let mut y = (pointer.y.as_f32() - self.image_rect.top) * self.image_height as f32
            / self.image_rect.height;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if clamp {
            x = x.clamp(0.0, self.image_width as f32);
            y = y.clamp(0.0, self.image_height as f32);
        } else if !(0.0..=self.image_width as f32).contains(&x)
            || !(0.0..=self.image_height as f32).contains(&y)
        {
            return None;
        }
        Some(Pos2::new(x, y))
    }

    fn scale(self) -> f32 {
        self.image_rect.width / self.image_width as f32
    }
}

pub(super) struct ScreenshotEditor {
    open: bool,
    mount: MountIdentity,
    source: std::sync::Arc<image::RgbaImage>,
    image: Arc<RenderImage>,
    image_width: u32,
    image_height: u32,
    default_output_path: std::path::PathBuf,
    auto_save: bool,
    save_file_on_copy: bool,
    output_generation: u64,
    output_pending: Option<ScreenshotOutputKind>,
    output_authority: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    history: MarkupHistory,
    active_markup: Option<ActiveMarkup>,
    active_crop: Option<ActiveCrop>,
    crop_selection: Option<Rect>,
    text_draft: Option<TextDraft>,
    numbers: Option<numbers::Fields>,
    canvas_bounds: Option<Bounds<Pixels>>,
    viewport_scroll: ScrollHandle,
    tool: ActiveTool,
    color_index: usize,
    thickness: f32,
    zoom: f32,
    text_size: f32,
    redaction_mode: RedactionMode,
    redaction_color_index: usize,
    blur_radius: u8,
    pixel_block_size: u8,
    blur_slider: Entity<SliderState>,
    pixel_block_slider: Entity<SliderState>,
    zoom_slider: Entity<SliderState>,
    text_size_slider: Entity<SliderState>,
    _blur_subscription: Subscription,
    _pixel_block_subscription: Subscription,
    _zoom_subscription: Subscription,
    _text_size_subscription: Subscription,
    focus: FocusHandle,
    resize: FocusHandle,
}

impl ScreenshotEditor {
    pub(super) fn activity_mount(&self) -> Option<MountIdentity> {
        self.open.then_some(self.mount)
    }

    pub(super) fn focus_activity_editor(&self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && self.mount == mount && !self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    fn new(
        mount: MountIdentity,
        source: image::RgbaImage,
        image: Arc<RenderImage>,
        image_width: u32,
        image_height: u32,
        default_output_path: std::path::PathBuf,
        auto_save: bool,
        save_file_on_copy: bool,
        markup: multi_launcher::commands::ScreenshotMarkup,
        cx: &mut Context<Self>,
    ) -> Self {
        let zoom_slider = cx.new(|_| {
            SliderState::new()
                .min(0.1)
                .max(4.0)
                .step(0.01)
                .default_value(1.0)
        });
        let blur_slider = cx.new(|_| {
            SliderState::new()
                .min(f32::from(MIN_BLUR_RADIUS))
                .max(f32::from(MAX_BLUR_RADIUS))
                .step(1.0)
                .default_value(f32::from(DEFAULT_BLUR_RADIUS))
        });
        let pixel_block_slider = cx.new(|_| {
            SliderState::new()
                .min(f32::from(MIN_PIXEL_BLOCK_SIZE))
                .max(f32::from(MAX_PIXEL_BLOCK_SIZE))
                .step(1.0)
                .default_value(f32::from(DEFAULT_PIXEL_BLOCK_SIZE))
        });
        let text_size_slider = cx.new(|_| {
            SliderState::new()
                .min(6.0)
                .max(48.0)
                .step(0.01)
                .default_value(18.0)
        });
        let zoom_subscription = cx.subscribe(
            &zoom_slider,
            |editor: &mut Self, _, event: &SliderEvent, cx| {
                if let Some(value) = slider_event_value(event) {
                    editor.set_zoom(value, cx);
                }
            },
        );
        let blur_subscription = cx.subscribe(
            &blur_slider,
            |editor: &mut Self, _, event: &SliderEvent, cx| {
                if let Some(value) = slider_event_value(event) {
                    editor.blur_radius = value.round() as u8;
                    cx.notify();
                }
            },
        );
        let pixel_block_subscription = cx.subscribe(
            &pixel_block_slider,
            |editor: &mut Self, _, event: &SliderEvent, cx| {
                if let Some(value) = slider_event_value(event) {
                    editor.pixel_block_size = value.round() as u8;
                    cx.notify();
                }
            },
        );
        let text_size_subscription = cx.subscribe(
            &text_size_slider,
            |editor: &mut Self, _, event: &SliderEvent, cx| {
                if let Some(value) = slider_event_value(event) {
                    editor.text_size = value;
                    cx.notify();
                }
            },
        );
        Self {
            open: true,
            mount,
            source: std::sync::Arc::new(source),
            image,
            image_width,
            image_height,
            default_output_path,
            auto_save,
            save_file_on_copy,
            output_generation: 0,
            output_pending: None,
            output_authority: None,
            history: MarkupHistory::default(),
            active_markup: None,
            active_crop: None,
            crop_selection: None,
            text_draft: None,
            numbers: None,
            canvas_bounds: None,
            viewport_scroll: ScrollHandle::new(),
            tool: initial_tool(markup),
            color_index: 0,
            thickness: 4.0,
            zoom: 1.0,
            text_size: 18.0,
            redaction_mode: RedactionMode::Solid,
            redaction_color_index: 0,
            blur_radius: DEFAULT_BLUR_RADIUS,
            pixel_block_size: DEFAULT_PIXEL_BLOCK_SIZE,
            blur_slider,
            pixel_block_slider,
            zoom_slider,
            text_size_slider,
            _blur_subscription: blur_subscription,
            _pixel_block_subscription: pixel_block_subscription,
            _zoom_subscription: zoom_subscription,
            _text_size_subscription: text_size_subscription,
            focus: cx.focus_handle(),
            resize: cx.focus_handle(),
        }
    }

    pub(super) fn floating_mount_is_current(&self, mount: MountIdentity) -> bool {
        self.mount == mount
    }

    pub(super) fn resize_is_focused(&self, window: &Window) -> bool {
        self.resize.is_focused(window)
    }

    pub(super) fn focus_resize_handle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize.focus(window, cx);
    }

    fn begin_output(
        &mut self,
        kind: ScreenshotOutputKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ScreenshotEffectReceipt> {
        if !self.open || self.output_pending.is_some() || !self.commit_text_draft(window, cx) {
            return None;
        }
        let generation = self.output_generation.checked_add(1)?;
        let authority = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        self.output_generation = generation;
        self.output_pending = Some(kind);
        self.output_authority = Some(std::sync::Arc::clone(&authority));
        cx.notify();
        Some(ScreenshotEffectReceipt {
            mount: self.mount,
            generation,
            authority,
        })
    }

    fn begin_save(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ScreenshotSaveRequest> {
        let receipt = self.begin_output(ScreenshotOutputKind::Save, window, cx)?;
        Some(ScreenshotSaveRequest {
            receipt,
            content: ScreenshotFileContent::Compose {
                source: std::sync::Arc::clone(&self.source),
                layers: self.history.layers().to_vec(),
                crop_selection: self.crop_selection,
            },
            default_path: self.default_output_path.clone(),
            auto_save: self.auto_save,
            copied_to_clipboard: false,
        })
    }

    fn begin_copy(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ScreenshotCopyRequest> {
        let receipt = self.begin_output(ScreenshotOutputKind::Copy, window, cx)?;
        Some(ScreenshotCopyRequest {
            receipt,
            source: std::sync::Arc::clone(&self.source),
            layers: self.history.layers().to_vec(),
            crop_selection: self.crop_selection,
            default_path: self.default_output_path.clone(),
            auto_save: self.auto_save,
            save_file: self.save_file_on_copy,
        })
    }

    fn finish_output(&mut self, generation: u64) -> bool {
        if !self.open || self.output_pending.is_none() || self.output_generation != generation {
            return false;
        }
        if let Some(authority) = self.output_authority.take() {
            authority.store(false, std::sync::atomic::Ordering::Release);
        }
        self.output_pending = None;
        true
    }

    fn retire(&mut self) {
        self.open = false;
        self.numbers = None;
        self.active_markup = None;
        self.text_draft = None;
        self.active_crop = None;
        if let Some(authority) = self.output_authority.take() {
            authority.store(false, std::sync::atomic::Ordering::Release);
        }
        self.output_pending = None;
    }

    fn selected_color(&self) -> Color32 {
        let [red, green, blue] = INK[self.color_index];
        if self.tool == ActiveTool::Highlight {
            Color32::from_rgba_unmultiplied(red, green, blue, 96)
        } else {
            Color32::from_rgb(red, green, blue)
        }
    }

    fn selected_redaction_effect(&self) -> Option<RedactionEffect> {
        match self.redaction_mode {
            RedactionMode::Solid => Some(RedactionEffect::solid(
                FILLS[self.redaction_color_index],
            )),
            RedactionMode::Blur => RedactionEffect::blur(self.blur_radius).ok(),
            RedactionMode::Pixelate => RedactionEffect::pixelate(self.pixel_block_size).ok(),
        }
    }

    fn update_drag(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let current_transform = self.image_transform();
        if self
            .active_markup
            .as_ref()
            .is_some_and(|drag| current_transform != Some(drag.transform))
        {
            self.active_markup = None;
            cx.notify();
            return;
        }
        let Some(drag) = &mut self.active_markup else {
            return;
        };
        let Some(current) = drag.transform.screen_to_source(pointer, true) else {
            return;
        };
        drag.current = current;
        if drag.tool == ActiveTool::Pen {
            drag.points.push(current);
        }
        cx.notify();
    }

    fn begin_drag(&mut self, pointer: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let Some(transform) = self.image_transform() else {
            return;
        };
        let Some(start) = transform.screen_to_source(pointer, false) else {
            return;
        };
        if self.tool == ActiveTool::Text {
            self.begin_text_draft(start, window, cx);
            return;
        }
        self.active_crop = None;
        self.focus.focus(window, cx);
        let marker_number = if self.tool == ActiveTool::Marker {
            self.history.next_marker_number()
        } else {
            None
        };
        let redaction_effect = if self.tool == ActiveTool::Redact {
            self.selected_redaction_effect()
        } else {
            None
        };
        if (self.tool == ActiveTool::Marker && marker_number.is_none())
            || (self.tool == ActiveTool::Redact && redaction_effect.is_none())
        {
            return;
        }
        self.active_markup = Some(ActiveMarkup {
            tool: self.tool,
            transform,
            start,
            current: start,
            points: vec![start],
            color: self.selected_color(),
            thickness: self.thickness,
            marker_number,
            text_size: self.text_size,
            redaction_effect,
        });
        cx.notify();
    }

    fn begin_crop(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        let Some(transform) = self.image_transform() else {
            return;
        };
        let Some(start) = transform.screen_to_source(pointer, false) else {
            return;
        };
        self.active_markup = None;
        self.crop_selection = None;
        self.active_crop = Some(ActiveCrop {
            transform,
            start,
            current: start,
        });
        cx.notify();
    }

    fn update_crop(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let current_transform = self.image_transform();
        if self
            .active_crop
            .is_some_and(|crop| current_transform != Some(crop.transform))
        {
            self.active_crop = None;
            cx.notify();
            return;
        }
        let Some(crop) = &mut self.active_crop else {
            return;
        };
        let Some(current) = crop.transform.screen_to_source(pointer, true) else {
            return;
        };
        crop.current = current;
        cx.notify();
    }

    fn finish_crop(&mut self, cx: &mut Context<Self>) {
        let Some(crop) = self.active_crop.take() else {
            return;
        };
        if self.image_transform() != Some(crop.transform) {
            cx.notify();
            return;
        }
        self.crop_selection = crop_selection_from_drag(
            crop.start,
            crop.current,
            self.image_width,
            self.image_height,
        );
        cx.notify();
    }

    fn image_transform(&self) -> Option<ImageTransform> {
        ImageTransform::from_bounds(self.canvas_bounds?, self.image_width, self.image_height)
    }

    fn begin_text_draft(&mut self, position: Pos2, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit_text_draft(window, cx) {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |editor: &mut Self, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let value = input.read(cx).value().to_string();
                    let filtered = stock_text_value(&value);
                    if filtered != value {
                        let selection = input.read(cx).selected_range();
                        let filtered_selection = stock_text_selection(&value, selection);
                        input.update(cx, |input, cx| {
                            input.set_value(filtered, window, cx);
                            input.set_selected_range(filtered_selection, cx);
                        });
                    }
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => {
                    editor.commit_text_draft(window, cx);
                }
                _ => {}
            },
        );
        self.text_draft = Some(TextDraft {
            input: input.clone(),
            position,
            color: self.selected_color(),
            size: self.text_size,
            _subscription: subscription,
        });
        input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn commit_text_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = self.text_draft.take() else {
            return true;
        };
        let text = draft.input.read(cx).value().to_string();
        if !text.is_empty() {
            let committed = self.push_markup(
                MarkupLayer::Text(MarkupText {
                    position: draft.position,
                    text,
                    color: draft.color,
                    size: draft.size,
                }),
                window,
                cx,
            );
            if !committed {
                draft.input.read(cx).focus_handle(cx).focus(window, cx);
                self.text_draft = Some(draft);
                cx.notify();
                return false;
            }
        } else {
            cx.notify();
        }
        self.focus.focus(window, cx);
        true
    }

    fn cancel_text_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.text_draft.take().is_none() {
            return false;
        }
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    fn text_draft_contains(&self, pointer: Point<Pixels>, cx: &App) -> bool {
        let (Some(draft), Some(transform)) = (&self.text_draft, self.image_transform()) else {
            return false;
        };
        let text_len = draft.input.read(cx).value().chars().count();
        let Some(layout) = text_draft_layout(transform, draft.position, draft.size, text_len)
        else {
            return false;
        };
        let local_x = pointer.x.as_f32() - transform.image_rect.left;
        let local_y = pointer.y.as_f32() - transform.image_rect.top;
        (layout.left..=layout.left + layout.width).contains(&local_x)
            && (layout.top..=layout.top + layout.height).contains(&local_y)
    }

    fn set_canvas_bounds(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        if self.canvas_bounds != Some(bounds) {
            self.canvas_bounds = Some(bounds);
            let transform = self.image_transform();
            if self
                .active_markup
                .as_ref()
                .is_some_and(|drag| Some(drag.transform) != transform)
            {
                self.active_markup = None;
            }
            if self
                .active_crop
                .is_some_and(|crop| Some(crop.transform) != transform)
            {
                self.active_crop = None;
            }
            cx.notify();
        }
    }

    fn set_zoom(&mut self, zoom: f32, cx: &mut Context<Self>) {
        if !zoom.is_finite() {
            return;
        }
        let zoom = zoom.clamp(0.1, 4.0);
        if zoom != self.zoom {
            self.zoom = zoom;
            self.active_markup = None;
            self.active_crop = None;
            cx.notify();
        }
    }

    fn finish_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.active_markup = None;
            return;
        }
        let Some(drag) = self.active_markup.take() else {
            return;
        };
        let layer = match drag.tool {
            ActiveTool::Rectangle => Some(MarkupLayer::Rectangle(MarkupRect {
                rect: Rect::from_two_pos(drag.start, drag.current),
                color: drag.color,
                thickness: drag.thickness,
            })),
            ActiveTool::Arrow => Some(MarkupLayer::Arrow(MarkupArrow {
                start: drag.start,
                end: drag.current,
                color: drag.color,
                thickness: drag.thickness,
            })),
            ActiveTool::Pen if drag.points.len() > 1 => Some(MarkupLayer::Stroke(MarkupStroke {
                points: drag.points,
                color: drag.color,
                thickness: drag.thickness,
            })),
            ActiveTool::Pen => None,
            ActiveTool::Highlight => Some(MarkupLayer::Highlight(MarkupRect {
                rect: Rect::from_two_pos(drag.start, drag.current),
                color: drag.color,
                thickness: drag.thickness,
            })),
            ActiveTool::Marker => drag.marker_number.map(|number| {
                MarkupLayer::Marker(MarkupMarker {
                    center: drag.start,
                    number,
                    color: drag.color,
                    size: drag.text_size,
                })
            }),
            ActiveTool::Text => None,
            ActiveTool::Redact => drag.redaction_effect.and_then(|effect| {
                redaction_operation_from_drag(
                    drag.start,
                    drag.current,
                    self.image_width,
                    self.image_height,
                    effect,
                )
                .map(MarkupLayer::Redaction)
            }),
        };
        let Some(layer) = layer else {
            cx.notify();
            return;
        };
        self.push_markup(layer, window, cx);
    }

    fn push_markup(
        &mut self,
        layer: MarkupLayer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut history = self.history.clone();
        history.push(layer);
        let committed = match render_shared_preview(&self.source, history.layers()) {
            Ok(image) => {
                cx.drop_image(Arc::clone(&self.image), Some(window));
                self.image = image;
                self.history = history;
                true
            }
            Err(error) => {
                tracing::error!(%error, "could not render Screenshot Editor markup");
                false
            }
        };
        cx.notify();
        committed
    }

    fn apply_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut history = self.history.clone();
        let changed = if redo { history.redo() } else { history.undo() };
        if !changed {
            return;
        }
        match render_shared_preview(&self.source, history.layers()) {
            Ok(image) => {
                cx.drop_image(Arc::clone(&self.image), Some(window));
                self.image = image;
                self.history = history;
            }
            Err(error) => {
                tracing::error!(%error, "could not render Screenshot Editor history");
            }
        }
        cx.notify();
    }

    fn adjust_thickness(&mut self, amount: f32, cx: &mut Context<Self>) {
        let thickness = (self.thickness + amount).clamp(1.0, 20.0);
        if thickness != self.thickness {
            self.thickness = thickness;
            cx.notify();
        }
    }

    fn set_tool(&mut self, tool: ActiveTool, window: &mut Window, cx: &mut Context<Self>) {
        if self.tool == tool {
            if tool == ActiveTool::Text
                && let Some(draft) = &self.text_draft
            {
                draft.input.read(cx).focus_handle(cx).focus(window, cx);
            }
            return;
        }
        if !self.commit_text_draft(window, cx) {
            return;
        }
        self.tool = tool;
        self.active_markup = None;
        self.active_crop = None;
        cx.notify();
    }

    fn set_color(&mut self, color_index: usize, cx: &mut Context<Self>) {
        if self.color_index != color_index {
            self.color_index = color_index;
            cx.notify();
        }
    }

    fn set_redaction_mode(&mut self, mode: RedactionMode, cx: &mut Context<Self>) {
        if self.redaction_mode != mode {
            self.redaction_mode = mode;
            self.active_markup = None;
            cx.notify();
        }
    }

    fn set_redaction_color(&mut self, color_index: usize, cx: &mut Context<Self>) {
        if self.redaction_color_index != color_index {
            self.redaction_color_index = color_index;
            cx.notify();
        }
    }
}

fn render_shared_preview(
    source: &image::RgbaImage,
    layers: &[MarkupLayer],
) -> Result<Arc<RenderImage>, String> {
    let rgba = render_markup_layers(source, layers).map_err(|error| error.to_string())?;
    let bgra = bgra_for_render_image(&rgba)
        .ok_or_else(|| "the edited screenshot pixels could not be converted for GPUI".to_owned())?;
    Ok(Arc::new(RenderImage::new(vec![image_025::Frame::new(
        bgra,
    )])))
}

fn slider_event_value(event: &SliderEvent) -> Option<f32> {
    match event {
        SliderEvent::Change(SliderValue::Single(value))
        | SliderEvent::Release(SliderValue::Single(value)) => Some(*value),
        SliderEvent::Change(SliderValue::Range(_, _))
        | SliderEvent::Release(SliderValue::Range(_, _)) => None,
    }
}

fn redaction_operation_from_drag(
    first: Pos2,
    second: Pos2,
    image_width: u32,
    image_height: u32,
    effect: RedactionEffect,
) -> Option<RedactionOperation> {
    if image_width == 0 || image_height == 0 {
        return None;
    }
    let clip = |value: f32, extent: u32| {
        if value.is_finite() {
            value.clamp(0.0, extent as f32)
        } else {
            f32::NAN
        }
    };
    let bounds = RedactionBounds::from_corners(
        clip(first.x, image_width),
        clip(first.y, image_height),
        clip(second.x, image_width),
        clip(second.y, image_height),
    )
    .ok()?;
    Some(RedactionOperation::new(bounds, effect))
}

fn stock_text_character(character: char) -> bool {
    character.is_alphanumeric() || character.is_whitespace()
}

fn stock_text_value(value: &str) -> String {
    value
        .chars()
        .filter(|character| stock_text_character(*character))
        .collect()
}

fn stock_text_selection(value: &str, selection: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let filtered_prefix_len = |end: usize| {
        value
            .get(..end)
            .unwrap_or(value)
            .chars()
            .filter(|character| stock_text_character(*character))
            .map(char::len_utf8)
            .sum()
    };
    filtered_prefix_len(selection.start)..filtered_prefix_len(selection.end)
}

fn text_draft_layout(
    transform: ImageTransform,
    position: Pos2,
    text_size: f32,
    text_len: usize,
) -> Option<TextDraftLayout> {
    let (screen_x, screen_y) = transform.source_to_screen(position);
    let left = screen_x - transform.image_rect.left;
    let top = screen_y - transform.image_rect.top;
    let available_width = (transform.image_rect.width - left).max(0.0);
    let available_height = (transform.image_rect.height - top).max(0.0);
    if available_width <= 0.0 || available_height <= 0.0 {
        return None;
    }
    let font_size = (text_size * transform.scale()).max(1.0);
    let width = (font_size * (text_len as f32 * 0.65 + 2.0))
        .max(font_size * 3.0)
        .min(available_width);
    let height = (font_size * 1.5).max(8.0).min(available_height);
    Some(TextDraftLayout {
        left,
        top,
        width,
        height,
        font_size,
    })
}

fn gpui_color(color: Color32) -> Hsla {
    let [red, green, blue, alpha] = color.to_array();
    gpui_kit::rgba(u32::from_be_bytes([red, green, blue, alpha])).into()
}

fn crop_selection_from_drag(
    first: Pos2,
    second: Pos2,
    image_width: u32,
    image_height: u32,
) -> Option<Rect> {
    if image_width == 0 || image_height == 0 {
        return None;
    }
    let clip = |value: f32, extent: u32| value.is_finite().then(|| value.clamp(0.0, extent as f32));
    let rect = Rect::from_two_pos(
        Pos2::new(clip(first.x, image_width)?, clip(first.y, image_height)?),
        Pos2::new(clip(second.x, image_width)?, clip(second.y, image_height)?),
    );
    (rect.min.x < rect.max.x && rect.min.y < rect.max.y).then_some(rect)
}

/// Converts the stock floating selection to its source-pixel, half-open crop.
/// Positive subpixel selections retain stock's minimum 1×1 output rule.
fn image_crop_rect(selection: Rect, image_width: u32, image_height: u32) -> Option<ImageCropRect> {
    if image_width == 0 || image_height == 0 {
        return None;
    }
    let edge = |value: f32, extent: u32| {
        value
            .is_finite()
            .then(|| value.clamp(0.0, extent as f32) as u32)
    };
    let x = edge(selection.min.x, image_width)?;
    let y = edge(selection.min.y, image_height)?;
    let right = edge(selection.max.x, image_width)?;
    let bottom = edge(selection.max.y, image_height)?;
    if x >= image_width || y >= image_height {
        return None;
    }
    let width = right.saturating_sub(x).max(1).min(image_width - x);
    let height = bottom.saturating_sub(y).max(1).min(image_height - y);
    if width == 0 || height == 0 {
        return None;
    }
    Some(ImageCropRect {
        x,
        y,
        width,
        height,
    })
}

fn compose_and_crop(
    source: &image::RgbaImage,
    layers: &[MarkupLayer],
    selection: Option<Rect>,
) -> Result<image::RgbaImage, String> {
    let composed = render_markup_layers(source, layers).map_err(|error| error.to_string())?;
    let Some(selection) = selection else {
        return Ok(composed);
    };
    let rect = image_crop_rect(selection, composed.width(), composed.height())
        .ok_or_else(|| "the selected screenshot crop is empty".to_owned())?;
    crop_rgba(&composed, rect).map_err(|error| error.to_string())
}

fn default_screenshot_output_path(
    directory: &std::path::Path,
    timestamp: &str,
) -> std::path::PathBuf {
    directory.join(format!("multi_launcher_{timestamp}.png"))
}

fn normalize_screenshot_png_path(
    mut path: std::path::PathBuf,
) -> Result<std::path::PathBuf, String> {
    if path.file_name().is_none() {
        return Err("Choose a file name for the PNG screenshot.".to_owned());
    }
    match path.extension().and_then(|extension| extension.to_str()) {
        None => {
            path.set_extension("png");
        }
        Some(extension) if extension.eq_ignore_ascii_case("png") => {}
        Some(_) => return Err("Screenshot Editor saves PNG files only.".to_owned()),
    }
    Ok(path)
}

fn screenshot_save_destination(
    auto_save: bool,
    default_path: std::path::PathBuf,
    selected_path: Option<std::path::PathBuf>,
) -> Result<Option<std::path::PathBuf>, String> {
    let Some(path) = (if auto_save {
        Some(default_path)
    } else {
        selected_path
    }) else {
        return Ok(None);
    };
    normalize_screenshot_png_path(path).map(Some)
}

fn screenshot_effect_receipt_is_current(
    editor_open: bool,
    editor_mount: MountIdentity,
    receipt_mount: MountIdentity,
    host_mount_current: bool,
    output_pending: bool,
    output_generation: u64,
    receipt_generation: u64,
    admission_open: bool,
    authority_current: bool,
) -> bool {
    editor_open
        && editor_mount == receipt_mount
        && host_mount_current
        && output_pending
        && output_generation == receipt_generation
        && admission_open
        && authority_current
}

trait ScreenshotImageClipboardSink {
    fn publish_rgba(
        &self,
        image: &image::RgbaImage,
        is_current: &dyn Fn() -> bool,
    ) -> Result<(), String>;
}

struct SystemScreenshotImageClipboard;

impl ScreenshotImageClipboardSink for SystemScreenshotImageClipboard {
    fn publish_rgba(
        &self,
        image: &image::RgbaImage,
        is_current: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        use std::borrow::Cow;

        if !is_current() {
            return Err("Screenshot copy was superseded.".to_owned());
        }
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| format!("Could not access clipboard: {error}"))?;
        if !is_current() {
            return Err("Screenshot copy was superseded.".to_owned());
        }
        clipboard
            .set_image(arboard::ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: Cow::Borrowed(image.as_raw()),
            })
            .map_err(|error| format!("Could not publish screenshot image: {error}"))
    }
}

fn publish_screenshot_image_if(
    sink: &dyn ScreenshotImageClipboardSink,
    image: &image::RgbaImage,
    is_current: impl Fn() -> bool,
) -> Result<(), String> {
    if !is_current() {
        return Err("Screenshot copy was superseded.".to_owned());
    }
    sink.publish_rgba(image, &is_current)
}

fn publish_composed_screenshot_then<T>(
    composition: Result<image::RgbaImage, String>,
    sink: &dyn ScreenshotImageClipboardSink,
    is_current: impl Fn() -> bool,
    after_copy: impl FnOnce(std::sync::Arc<image::RgbaImage>) -> T,
) -> Result<T, String> {
    let image = std::sync::Arc::new(composition?);
    publish_screenshot_image_if(sink, &image, is_current)?;
    Ok(after_copy(image))
}

fn publish_screenshot_png(
    image: image::RgbaImage,
    path: &std::path::Path,
    is_current: impl Fn() -> bool,
) -> Result<(), String> {
    if !is_current() {
        return Err("Screenshot save was superseded.".to_owned());
    }
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image)
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|error| format!("Could not encode PNG screenshot: {error}"))?;
    multi_launcher::common::atomic_file::save_atomic_if(path, encoded.get_ref(), is_current)
        .map_err(|error| format!("Could not publish PNG screenshot: {error}"))
}

fn paint_line(window: &mut Window, from: (f32, f32), to: (f32, f32), thickness: f32, color: Hsla) {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let length = dx.hypot(dy);
    let diameter = thickness.max(1.0);
    let steps = (length / (diameter * 0.5).max(1.0))
        .ceil()
        .clamp(1.0, 4096.0) as usize;
    for step in 0..=steps {
        let fraction = step as f32 / steps as f32;
        let center_x = from.0 + dx * fraction;
        let center_y = from.1 + dy * fraction;
        let bounds = Bounds::new(
            point(px(center_x - diameter * 0.5), px(center_y - diameter * 0.5)),
            size(px(diameter), px(diameter)),
        );
        window.paint_quad(gpui_kit::fill(bounds, color));
    }
}

fn paint_crop_selection(transform: ImageTransform, selection: Rect, window: &mut Window) {
    let top_left = transform.source_to_screen(selection.min);
    let bottom_right = transform.source_to_screen(selection.max);
    let green = gpui_color(Color32::GREEN);
    paint_line(window, top_left, (bottom_right.0, top_left.1), 1.0, green);
    paint_line(
        window,
        (bottom_right.0, top_left.1),
        bottom_right,
        1.0,
        green,
    );
    paint_line(
        window,
        bottom_right,
        (top_left.0, bottom_right.1),
        1.0,
        green,
    );
    paint_line(window, (top_left.0, bottom_right.1), top_left, 1.0, green);
}

fn paint_active_markup(drag: &ActiveMarkup, window: &mut Window) {
    let transform = drag.transform;
    let thickness = drag.thickness * transform.scale();
    let color = gpui_color(drag.color);
    let from = transform.source_to_screen(drag.start);
    let to = transform.source_to_screen(drag.current);
    match drag.tool {
        ActiveTool::Rectangle | ActiveTool::Highlight | ActiveTool::Redact => {
            let top_left = transform.source_to_screen(Pos2::new(
                drag.start.x.min(drag.current.x),
                drag.start.y.min(drag.current.y),
            ));
            let bottom_right = transform.source_to_screen(Pos2::new(
                drag.start.x.max(drag.current.x),
                drag.start.y.max(drag.current.y),
            ));
            if drag.tool == ActiveTool::Highlight {
                let fill_bounds = Bounds::new(
                    point(px(top_left.0), px(top_left.1)),
                    size(
                        px((bottom_right.0 - top_left.0).max(0.0)),
                        px((bottom_right.1 - top_left.1).max(0.0)),
                    ),
                );
                window.paint_quad(gpui_kit::fill(fill_bounds, color));
            }
            paint_line(
                window,
                top_left,
                (bottom_right.0, top_left.1),
                thickness,
                color,
            );
            paint_line(
                window,
                (bottom_right.0, top_left.1),
                bottom_right,
                thickness,
                color,
            );
            paint_line(
                window,
                bottom_right,
                (top_left.0, bottom_right.1),
                thickness,
                color,
            );
            paint_line(
                window,
                (top_left.0, bottom_right.1),
                top_left,
                thickness,
                color,
            );
        }
        ActiveTool::Arrow => {
            paint_line(window, from, to, thickness, color);
            let delta = drag.current - drag.start;
            let length = delta.length();
            if length > 0.5 {
                let unit = delta / length;
                let head_length = (10.0 + drag.thickness * 2.0).min(length * 0.5);
                let angle = 30.0_f32.to_radians();
                for sign in [-1.0, 1.0] {
                    let angle = angle * sign;
                    let rotated = Pos2::new(
                        unit.x * angle.cos() - unit.y * angle.sin(),
                        unit.x * angle.sin() + unit.y * angle.cos(),
                    );
                    let head = Pos2::new(
                        drag.current.x - rotated.x * head_length,
                        drag.current.y - rotated.y * head_length,
                    );
                    let head = transform.source_to_screen(head);
                    paint_line(window, to, head, thickness, color);
                }
            }
        }
        ActiveTool::Pen => {
            for pair in drag.points.windows(2) {
                let from = transform.source_to_screen(pair[0]);
                let to = transform.source_to_screen(pair[1]);
                paint_line(window, from, to, thickness, color);
            }
        }
        ActiveTool::Marker | ActiveTool::Text => {}
    }
}

fn dimensions_are_admissible(width: u32, height: u32) -> bool {
    retained_dimensions_are_admissible(0, width, height)
}

fn retained_dimensions_are_admissible(existing_pixels: u64, width: u32, height: u32) -> bool {
    u64::from(width)
        .checked_mul(u64::from(height))
        .is_some_and(|pixels| {
            pixels > 0
                && existing_pixels
                    .checked_add(pixels)
                    .is_some_and(|total| total <= MAX_RETAINED_IMAGE_PIXELS)
        })
}

pub(super) fn bgra_for_render_image(rgba: &image::RgbaImage) -> Option<image_025::RgbaImage> {
    let mut bgra = rgba.clone().into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image_025::RgbaImage::from_raw(rgba.width(), rgba.height(), bgra)
}

impl RootWindow {
    pub(super) fn capture_immediate_screenshot(
        &mut self,
        mode: multi_launcher::commands::ScreenshotMode,
        destination: multi_launcher::commands::ScreenshotDestination,
        markup: multi_launcher::commands::ScreenshotMarkup,
        invocation: multi_launcher::commands::CommandInvocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.screenshot_membership_enabled() {
            return Err(super::screenshot_countdown::MEMBERSHIP_UNAVAILABLE.into());
        }
        self.ensure_screenshot_settings_reconciled()?;
        if self.coordinate_commands.is_busy() { return Err(super::coordinate_commands::WAIT.into()); }
        if self.ocr_session.is_some() {
            return Err(super::ocr_selection::WAIT.into());
        }
        if self.color_pick.is_busy() {
            return Err(super::color_pick::WAIT.into());
        }
        if self.image_crop_screenshot.is_some() {
            return Err(super::image_crop::SCREENSHOT_BUSY.into());
        }
        if self.screenshot_countdown.is_busy() {
            return Err(super::screenshot_countdown::WAIT.to_owned());
        }
        let Some(native) = self.native_window else {
            return Err("the launcher has no checked native window target".to_owned());
        };
        if self.restart_admission.is_fenced()
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(native.identity)
        {
            return Err("activate the owned launcher window before capturing a screenshot".to_owned());
        }

        #[cfg(not(windows))]
        {
            return Err("screenshots are available only on Windows".to_owned());
        }

        #[cfg(windows)]
        {
            let history_query = self.screenshot_history_query(&invocation, cx);
            let captured = match mode {
                multi_launcher::commands::ScreenshotMode::Window => {
                    // The service repeats this identity check at the
                    // GetForegroundWindow boundary and rejects any foreign
                    // window that covers the target.
                    multi_launcher::actions::screenshot::capture_active_window_for_owned_target(
                        native.identity.process_id,
                        native.identity.hwnd,
                    )
                }
                multi_launcher::commands::ScreenshotMode::Desktop => {
                    // Preserve stock immediate Desktop semantics: capture the
                    // currently composed screen while the launcher is present.
                    multi_launcher::actions::screenshot::capture_raw(
                        multi_launcher::actions::screenshot::Mode::Desktop,
                    )
                }
                multi_launcher::commands::ScreenshotMode::Region => {
                    return Err(
                        "Region capture is admitted through the asynchronous screenshot owner"
                            .to_owned(),
                    );
                }
            }
            .map_err(|error| error.to_string())?;

            self.deliver_screenshot_capture(
                captured, destination, markup, invocation, history_query, cx,
            )
        }
    }

    pub(super) fn ensure_screenshot_settings_reconciled(&self) -> Result<(), String> {
        self.recording.admit_capture()?;
        if self.pinboard_host.is_busy() {
            return Err(super::pinboard_host::WAIT.into());
        }
        if self.screen_draw_host.is_busy() {
            return Err(super::screen_draw_capture::WAIT.into());
        }
        if self.screenshot_reconciliation {
            return Err("Screenshot Settings need reconciliation; close Multi Launcher and manually relaunch from the canonical Settings file before capturing a screenshot.".to_owned());
        }
        Ok(())
    }

    pub(super) fn screenshot_history_query(
        &self,
        invocation: &multi_launcher::commands::CommandInvocation,
        cx: &Context<Self>,
    ) -> String {
        invocation
            .query_override
            .clone()
            .unwrap_or_else(|| self.query.read(cx).value().to_string())
    }

    pub(super) fn deliver_screenshot_capture(
        &mut self,
        captured: image::RgbaImage,
        destination: multi_launcher::commands::ScreenshotDestination,
        markup: multi_launcher::commands::ScreenshotMarkup,
        invocation: multi_launcher::commands::CommandInvocation,
        history_query: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.ensure_screenshot_settings_reconciled()?;
        if self.screenshot_editor_enabled {
            self.open_captured_screenshot_editor(captured, markup, cx)?;
        } else {
            multi_launcher::plugins::screenshot::deliver_without_editor(
                captured,
                destination,
                self.screenshot_save_file,
                || self.screenshot_output_dir.clone(),
            )
            .map_err(|error| error.to_string())?;
        }
        multi_launcher::history::append_history(
            multi_launcher::history::HistoryEntry {
                query_lc: String::new(),
                query: history_query,
                action: invocation.original_action,
                source: Some(invocation.source.label().to_owned()),
                timestamp: 0,
            },
            self.screenshot_history_limit,
        )
        .map_err(|error| format!("Screenshot delivered, but its history could not be saved: {error}"))
    }

    pub(super) fn open_captured_screenshot_editor(
        &mut self,
        captured: image::RgbaImage,
        markup: multi_launcher::commands::ScreenshotMarkup,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (image_width, image_height) = captured.dimensions();
        if !dimensions_are_admissible(image_width, image_height) {
            return Err(format!(
                "the captured image must be nonempty and no larger than {MAX_RETAINED_IMAGE_PIXELS} pixels"
            ));
        }
        let retained_pixels = self
            .screenshot_editors
            .values()
            .try_fold(0_u64, |total, editor| {
                let editor = editor.read(cx);
                let pixels = u64::from(editor.image_width)
                    .checked_mul(u64::from(editor.image_height))?;
                total.checked_add(pixels)
            })
            .ok_or_else(|| {
                "the retained Screenshot Editor image budget is inconsistent".to_owned()
            })?;
        if !retained_dimensions_are_admissible(retained_pixels, image_width, image_height) {
            return Err(format!(
                "the retained Screenshot Editor image budget is {MAX_RETAINED_IMAGE_PIXELS} pixels"
            ));
        }

        let id = self
            .screenshot_editor_sequence
            .checked_add(1)
            .ok_or_else(|| "Screenshot Editor session IDs are exhausted".to_owned())?;
        let mount = MountIdentity {
            generation: id,
            session_epoch: id,
        };
        let timestamp = chrono::Local::now().format("%Y%m%d_%H%M%S").to_string();
        let default_output_path =
            default_screenshot_output_path(&self.screenshot_output_dir, &timestamp);
        let image = render_shared_preview(&captured, &[])
            .map_err(|_| "the captured screenshot pixels could not be converted for GPUI")?;
        let editor = cx.new(|cx| {
            ScreenshotEditor::new(
                mount,
                captured,
                image,
                image_width,
                image_height,
                default_output_path,
                self.screenshot_auto_save,
                self.screenshot_save_file,
                markup,
                cx,
            )
        });

        self.screenshot_editor_sequence = id;
        self.screenshot_editors.insert(id, editor);
        let key = FloatingWindowKey::ScreenshotEditor(id);
        self.floating_workspace.mount(key, mount);
        self.seed_attached_utility_size(key, cx);
        panel_stack::ensure(&mut self.panel_stack, Panel::ScreenshotEditor);
        cx.notify();
        Ok(())
    }

    fn close_screenshot_editor(
        &mut self,
        id: u64,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = FloatingWindowKey::ScreenshotEditor(id);
        let Some(editor) = self.screenshot_editors.get(&id) else {
            return;
        };
        if !editor.read(cx).floating_mount_is_current(mount)
            || !self.floating_workspace_mount_is_current(key, mount, cx)
        {
            return;
        }

        let image = Arc::clone(&editor.read(cx).image);
        editor.update(cx, |editor, _| editor.retire());
        cx.drop_image(image, Some(window));
        self.screenshot_editors.remove(&id);
        self.floating_workspace.retire(key);
        if self.screenshot_editors.is_empty() {
            panel_stack::retire(&mut self.panel_stack, Panel::ScreenshotEditor);
        }
        cx.notify();
    }

    fn screenshot_effect_receipt_is_current(
        &self,
        id: u64,
        receipt: &ScreenshotEffectReceipt,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        self.screenshot_effect_receipt_matches(id, receipt, window, cx)
            && !self.restart_admission.is_fenced()
    }

    fn screenshot_effect_receipt_matches(
        &self,
        id: u64,
        receipt: &ScreenshotEffectReceipt,
        window: &Window,
        cx: &Context<Self>,
    ) -> bool {
        let Some(editor) = self.screenshot_editors.get(&id) else {
            return false;
        };
        let editor = editor.read(cx);
        screenshot_effect_receipt_is_current(
            editor.open,
            editor.mount,
            receipt.mount,
            self.floating_workspace_mount_is_current(
                FloatingWindowKey::ScreenshotEditor(id),
                receipt.mount,
                cx,
            ),
            editor.output_pending.is_some(),
            editor.output_generation,
            receipt.generation,
            true,
            receipt.authority.load(std::sync::atomic::Ordering::Acquire),
        ) && self
            .root_window
            .is_some_and(|root| root.window_id() == window.window_handle().window_id())
    }

    fn begin_screenshot_save(
        &mut self,
        id: u64,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = FloatingWindowKey::ScreenshotEditor(id);
        let Some(editor) = self.screenshot_editors.get(&id).cloned() else {
            return;
        };
        if self.screenshot_reconciliation {
            let generation = editor.read(cx).output_generation;
            self.notify_screenshot_output(
                id,
                generation,
                "Screenshot Settings need reconciliation; close Multi Launcher and manually relaunch from the canonical Settings file before saving.".to_owned(),
                true,
                window,
                cx,
            );
            return;
        }
        let Some(native) = self.native_window else {
            return;
        };
        if self.restart_admission.is_fenced()
            || !editor.read(cx).floating_mount_is_current(mount)
            || !self.floating_workspace_mount_is_current(key, mount, cx)
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(native.identity)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let Some(request) = editor.update(cx, |editor, cx| editor.begin_save(window, cx)) else {
            drop(permit);
            return;
        };

        if request.auto_save {
            let path = request.default_path.clone();
            self.start_screenshot_png_write(id, request, path, permit, window, cx);
            return;
        }

        self.begin_screenshot_picker(id, request, permit, window, cx);
    }

    fn begin_screenshot_picker(
        &mut self,
        id: u64,
        request: ScreenshotSaveRequest,
        permit: crate::gpui_restart::EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(native) = self.native_window else {
            let saved_path = request.default_path.clone();
            self.complete_screenshot_save(
                id,
                request.receipt,
                request.copied_to_clipboard,
                saved_path,
                Err("The Screenshot Editor file picker has no owning native window.".to_owned()),
                permit,
                window,
                cx,
            );
            return;
        };
        let suggested_name = request
            .default_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("screenshot.png")
            .to_owned();
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter("PNG", &["png"])
            .set_file_name(&suggested_name);
        let authority = std::sync::Arc::clone(&request.receipt.authority);
        let admission = std::sync::Arc::clone(&self.restart_admission);
        let picker_task = cx.background_executor().spawn(async move {
            (authority.load(std::sync::atomic::Ordering::Acquire)
                && !admission.is_fenced()
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity))
            .then(|| picker.save_file())
            .flatten()
        });
        let root = cx.entity().downgrade();
        let root_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let selected = picker_task.await;
            let Some(root) = root.upgrade() else {
                drop(permit);
                return;
            };
            let _ = root_window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    root.finish_screenshot_picker(
                        id,
                        request,
                        selected,
                        permit,
                        root_window,
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn begin_screenshot_copy(
        &mut self,
        id: u64,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = FloatingWindowKey::ScreenshotEditor(id);
        let Some(editor) = self.screenshot_editors.get(&id).cloned() else {
            return;
        };
        if self.screenshot_reconciliation {
            let generation = editor.read(cx).output_generation;
            self.notify_screenshot_output(
                id,
                generation,
                "Screenshot Settings need reconciliation; close Multi Launcher and manually relaunch from the canonical Settings file before copying.".to_owned(),
                true,
                window,
                cx,
            );
            return;
        }
        let Some(native) = self.native_window else {
            return;
        };
        if self.restart_admission.is_fenced()
            || !editor.read(cx).floating_mount_is_current(mount)
            || !self.floating_workspace_mount_is_current(key, mount, cx)
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(native.identity)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let Some(request) =
            editor.update(cx, |editor, cx| editor.begin_copy(window, cx))
        else {
            drop(permit);
            return;
        };

        let ScreenshotCopyRequest {
            receipt,
            source,
            layers,
            crop_selection,
            default_path,
            auto_save,
            save_file,
        } = request;
        let authority = std::sync::Arc::clone(&receipt.authority);
        let admission = std::sync::Arc::clone(&self.restart_admission);
        let compose_task = cx.background_executor().spawn(async move {
            if !authority.load(std::sync::atomic::Ordering::Acquire) || admission.is_fenced() {
                return Err("Screenshot copy was superseded.".to_owned());
            }
            compose_and_crop(&source, &layers, crop_selection)
        });
        let root = cx.entity().downgrade();
        let root_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let composition = compose_task.await;
            let Some(root) = root.upgrade() else {
                drop(permit);
                return;
            };
            let _ = root_window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    root.finish_screenshot_copy(
                        id,
                        receipt,
                        default_path,
                        auto_save,
                        save_file,
                        composition,
                        permit,
                        root_window,
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_screenshot_picker(
        &mut self,
        id: u64,
        request: ScreenshotSaveRequest,
        selected: Option<std::path::PathBuf>,
        permit: crate::gpui_restart::EffectPermit,
        root_window: AnyWindowHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if root_window.window_id() != window.window_handle().window_id()
            || !self.screenshot_effect_receipt_is_current(id, &request.receipt, window, cx)
        {
            return;
        }
        let path = match screenshot_save_destination(
            request.auto_save,
            request.default_path.clone(),
            selected,
        ) {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.finish_screenshot_effect_state(id, &request.receipt, window, cx);
                drop(permit);
                return;
            }
            Err(error) => {
                let default_path = request.default_path.clone();
                let copied_to_clipboard = request.copied_to_clipboard;
                self.complete_screenshot_save(
                    id,
                    request.receipt,
                    copied_to_clipboard,
                    default_path,
                    Err(error),
                    permit,
                    window,
                    cx,
                );
                return;
            }
        };
        self.start_screenshot_png_write(id, request, path, permit, window, cx);
    }

    fn start_screenshot_png_write(
        &mut self,
        id: u64,
        request: ScreenshotSaveRequest,
        path: std::path::PathBuf,
        permit: crate::gpui_restart::EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.screenshot_effect_receipt_is_current(id, &request.receipt, window, cx) {
            return;
        }
        let ScreenshotSaveRequest {
            receipt,
            content,
            copied_to_clipboard,
            ..
        } = request;
        let authority = std::sync::Arc::clone(&receipt.authority);
        let admission = std::sync::Arc::clone(&self.restart_admission);
        let saved_path = path.clone();
        let write_task = cx.background_executor().spawn(async move {
            let is_current =
                || authority.load(std::sync::atomic::Ordering::Acquire) && !admission.is_fenced();
            if !is_current() {
                return Err("Screenshot save was superseded.".to_owned());
            }
            let output = match content {
                ScreenshotFileContent::Compose {
                    source,
                    layers,
                    crop_selection,
                } => compose_and_crop(&source, &layers, crop_selection),
                ScreenshotFileContent::Accepted(image) => Ok((*image).clone()),
            }?;
            publish_screenshot_png(output, &path, is_current)
        });
        let root = cx.entity().downgrade();
        let root_window = window.window_handle();
        cx.spawn(async move |_, cx| {
            let result = write_task.await;
            let Some(root) = root.upgrade() else {
                drop(permit);
                return;
            };
            let _ = root_window.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    root.complete_screenshot_save(
                        id,
                        receipt,
                        copied_to_clipboard,
                        saved_path,
                        result,
                        permit,
                        window,
                        cx,
                    );
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_screenshot_effect_state(
        &mut self,
        id: u64,
        receipt: &ScreenshotEffectReceipt,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.screenshot_effect_receipt_is_current(id, receipt, window, cx) {
            return;
        }
        if let Some(editor) = self.screenshot_editors.get(&id) {
            editor.update(cx, |editor, _| {
                editor.finish_output(receipt.generation);
            });
        }
        cx.notify();
    }

    fn complete_screenshot_save(
        &mut self,
        id: u64,
        receipt: ScreenshotEffectReceipt,
        copied_to_clipboard: bool,
        saved_path: std::path::PathBuf,
        result: Result<(), String>,
        permit: crate::gpui_restart::EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.screenshot_effect_receipt_is_current(id, &receipt, window, cx) {
            drop(permit);
            return;
        }
        let notification = match (copied_to_clipboard, result) {
            (false, Ok(())) => Some((format!("Saved screenshot {}", saved_path.display()), false)),
            (false, Err(error)) => Some((format!("Failed to save screenshot: {error}"), true)),
            (true, Ok(())) => None,
            (true, Err(error)) => Some((
                format!(
                    "Screenshot was copied, but saving {} failed: {error}",
                    saved_path.display()
                ),
                true,
            )),
        };
        self.finish_screenshot_effect_state(id, &receipt, window, cx);
        if let Some((message, is_error)) = notification {
            self.notify_screenshot_output(id, receipt.generation, message, is_error, window, cx);
        }
        drop(permit);
    }

    fn finish_screenshot_copy(
        &mut self,
        id: u64,
        receipt: ScreenshotEffectReceipt,
        default_path: std::path::PathBuf,
        auto_save: bool,
        save_file: bool,
        composition: Result<image::RgbaImage, String>,
        permit: crate::gpui_restart::EffectPermit,
        root_window: AnyWindowHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if root_window.window_id() != window.window_handle().window_id()
            || !self.screenshot_effect_receipt_is_current(id, &receipt, window, cx)
        {
            drop(permit);
            return;
        }

        let Some(native) = self.native_window else {
            self.finish_screenshot_effect_state(id, &receipt, window, cx);
            self.notify_screenshot_output(
                id,
                receipt.generation,
                "Failed to copy screenshot: its owning native window is unavailable.".to_owned(),
                true,
                window,
                cx,
            );
            drop(permit);
            return;
        };
        if !window.is_window_active()
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(native.identity)
            || window.has_active_dialog(cx)
        {
            self.finish_screenshot_effect_state(id, &receipt, window, cx);
            self.notify_screenshot_output(
                id,
                receipt.generation,
                "Failed to copy screenshot: its owning window no longer has foreground authority."
                    .to_owned(),
                true,
                window,
                cx,
            );
            drop(permit);
            return;
        }

        let admission = std::sync::Arc::clone(&self.restart_admission);
        let copy_result = admission
            .claim_if_unfenced(|| {
                publish_composed_screenshot_then(
                    composition,
                    &SystemScreenshotImageClipboard,
                    || {
                        self.screenshot_effect_receipt_matches(id, &receipt, window, cx)
                            && window.is_window_active()
                            && native_window_is_valid(native)
                            && current_foreground_identity() == Some(native.identity)
                    },
                    |image| image,
                )
            })
            .unwrap_or_else(|| Err("Screenshot copy was superseded.".to_owned()));
        let image = match copy_result {
            Ok(image) => image,
            Err(error) => {
                self.finish_screenshot_effect_state(id, &receipt, window, cx);
                self.notify_screenshot_output(
                    id,
                    receipt.generation,
                    format!("Failed to copy screenshot: {error}"),
                    true,
                    window,
                    cx,
                );
                drop(permit);
                return;
            }
        };

        self.notify_screenshot_output(
            id,
            receipt.generation,
            "Copied current markup to clipboard".to_owned(),
            false,
            window,
            cx,
        );

        if !save_file {
            self.finish_screenshot_effect_state(id, &receipt, window, cx);
            drop(permit);
            return;
        }

        let request = ScreenshotSaveRequest {
            receipt,
            content: ScreenshotFileContent::Accepted(image),
            default_path,
            auto_save,
            copied_to_clipboard: true,
        };
        if request.auto_save {
            let path = request.default_path.clone();
            self.start_screenshot_png_write(id, request, path, permit, window, cx);
        } else {
            self.begin_screenshot_picker(id, request, permit, window, cx);
        }
    }

    fn notify_screenshot_output(
        &mut self,
        id: u64,
        generation: u64,
        message: String,
        is_error: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preferences = &self.external_launch_preferences;
        if preferences.enable_toasts && (!is_error || preferences.show_error_toasts) {
            self.external_notification(
                id,
                generation as usize,
                message,
                is_error,
                preferences.toast_duration,
                window,
                cx,
            );
        } else {
            multi_launcher::toast_log::append_toast_log(&message);
        }
        cx.notify();
    }
}

pub(super) fn render_frames(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Vec<(u64, AnyElement)> {
    let ids: Vec<_> = root.screenshot_editors.keys().copied().collect();
    ids.into_iter()
        .filter_map(|id| {
            let editor = root.screenshot_editors.get(&id)?.clone();
            let (
                mount,
                image,
                image_width,
                image_height,
                resize,
                focus,
                tool,
                color_index,
                thickness,
                zoom,
                redaction_mode,
                redaction_color_index,
                crop_output_dimensions,
                blur_slider,
                pixel_block_slider,
                zoom_slider,
                text_size_slider,
                viewport_scroll,
                gesture_active,
                can_undo,
                can_redo,
                output_pending,
                pending_output,
                open,
            ) = {
                let editor = editor.read(cx);
                (
                    editor.mount,
                    Arc::clone(&editor.image),
                    editor.image_width,
                    editor.image_height,
                    editor.resize.clone(),
                    editor.focus.clone(),
                    editor.tool,
                    editor.color_index,
                    editor.thickness,
                    editor.zoom,
                    editor.redaction_mode,
                    editor.redaction_color_index,
                    editor.crop_selection.and_then(|selection| {
                        image_crop_rect(selection, editor.image_width, editor.image_height)
                            .map(|rect| (rect.width, rect.height))
                    }),
                    editor.blur_slider.clone(),
                    editor.pixel_block_slider.clone(),
                    editor.zoom_slider.clone(),
                    editor.text_size_slider.clone(),
                    editor.viewport_scroll.clone(),
                    editor.active_markup.is_some() || editor.active_crop.is_some(),
                    !editor.history.layers().is_empty(),
                    editor.history.can_redo(),
                    editor.output_pending.is_some(),
                    editor.output_pending,
                    editor.open,
                )
            };
            if !open {
                return None;
            }
            let key = FloatingWindowKey::ScreenshotEditor(id);
            let available = root
                .root_body_viewport
                .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
            let fitted = root
                .floating_workspace
                .fitted_rect(key, DEFAULT_SIZE, available)?;
            let movement =
                root.floating_workspace
                    .reserve_capture(key, mount, PointerKind::Move)?;
            let resize_capture =
                root.floating_workspace
                    .reserve_capture(key, mount, PointerKind::Resize)?;
            Some((
                id,
                AttachedFrame {
                    root: cx.weak_entity(),
                    editor,
                    id,
                    mount,
                    image,
                    image_width,
                    image_height,
                    focus,
                    resize,
                    tool,
                    color_index,
                    thickness,
                    zoom,
                    redaction_mode,
                    redaction_color_index,
                    crop_output_dimensions,
                    blur_slider,
                    pixel_block_slider,
                    zoom_slider,
                    text_size_slider,
                    viewport_scroll,
                    gesture_active,
                    can_undo,
                    can_redo,
                    output_pending,
                    pending_output,
                    fitted,
                    movement,
                    resize_capture,
                    metrics,
                    palette,
                }
                .into_any_element(),
            ))
        })
        .collect()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    editor: Entity<ScreenshotEditor>,
    id: u64,
    mount: MountIdentity,
    image: Arc<RenderImage>,
    image_width: u32,
    image_height: u32,
    focus: FocusHandle,
    resize: FocusHandle,
    tool: ActiveTool,
    color_index: usize,
    thickness: f32,
    zoom: f32,
    redaction_mode: RedactionMode,
    redaction_color_index: usize,
    crop_output_dimensions: Option<(u32, u32)>,
    blur_slider: Entity<SliderState>,
    pixel_block_slider: Entity<SliderState>,
    zoom_slider: Entity<SliderState>,
    text_size_slider: Entity<SliderState>,
    viewport_scroll: ScrollHandle,
    gesture_active: bool,
    can_undo: bool,
    can_redo: bool,
    output_pending: bool,
    pending_output: Option<ScreenshotOutputKind>,
    fitted: floating_workspace::FittedFloatingRect,
    movement: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(
                    FloatingWindowKey::ScreenshotEditor(self.id),
                    self.mount,
                    cx,
                )
                .then(|| {
                    self.editor.update(cx, |editor, cx| editor.prepare_numbers(window, cx));
                    self.frame(cx)
                })
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    fn tool_button(
        &self,
        tool: ActiveTool,
        label: &'static str,
        cx: &mut Context<RootWindow>,
    ) -> AnyElement {
        let editor = self.editor.clone();
        let selected = self.tool == tool;
        Button::new(format!("{KEY_PREFIX}-{}-{label}", self.id))
            .label(if selected {
                format!("{label} ✓")
            } else {
                label.to_owned()
            })
            .tab_stop(true)
            .on_click(cx.listener(move |_, _, window, cx| {
                let _ = editor.update(cx, |editor, cx| editor.set_tool(tool, window, cx));
            }))
            .into_any_element()
    }

    fn redaction_mode_button(
        &self,
        mode: RedactionMode,
        label: &'static str,
        cx: &mut Context<RootWindow>,
    ) -> AnyElement {
        let editor = self.editor.clone();
        let selected = self.redaction_mode == mode;
        let button =
            Button::new(format!("{KEY_PREFIX}-{}-redaction-{label}", self.id)).label(if selected {
                format!("{label} ✓")
            } else {
                label.to_owned()
            });
        let button = match mode {
            RedactionMode::Blur => button.tooltip(
                "Blur is a visual obscuring effect, not guaranteed removal of sensitive information.",
            ),
            RedactionMode::Pixelate => button.tooltip(
                "Pixelation is a visual obscuring effect, not guaranteed removal of sensitive information.",
            ),
            RedactionMode::Solid => button,
        };
        button
            .tab_stop(true)
            .on_click(cx.listener(move |_, _, _, cx| {
                let _ = editor.update(cx, |editor, cx| editor.set_redaction_mode(mode, cx));
            }))
            .into_any_element()
    }

    fn text_size_control(&self, cx: &App) -> AnyElement {
        div()
            .w(px(slider_slot(self.fitted.fitted.width, self.metrics.body_text_size)))
            .max_w_full()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(Label::new("Text Size"))
            .child(numbers::Field::Size.control(self.editor.read(cx)))
            .child(div().flex_1().min_w(px(40.)).child(Slider::new(&self.text_size_slider).w_full()))
            .into_any_element()
    }

    fn zoom_control(&self, cx: &App) -> AnyElement {
        div()
            .id(format!("{KEY_PREFIX}-{}-zoom-control", self.id))
            .w(px(slider_slot(self.fitted.fitted.width, self.metrics.body_text_size)))
            .max_w_full()
            .flex()
            .items_center()
            .gap_2()
            .role(Role::Group)
            .aria_label("Zoom from 0.1× to 4×; 1× displays one source pixel per GPUI pixel")
            .flex_wrap()
            .child(Label::new("Zoom ×"))
            .child(numbers::Field::Zoom.control(self.editor.read(cx)))
            .child(div().flex_1().min_w(px(40.)).child(Slider::new(&self.zoom_slider).w_full()))
            .into_any_element()
    }

    fn text_draft_overlay(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let (input, color, layout) = {
            let editor = self.editor.read(cx);
            let Some(draft) = &editor.text_draft else {
                return Empty.into_any_element();
            };
            let Some(transform) = editor.image_transform() else {
                return Empty.into_any_element();
            };
            let text_len = draft.input.read(cx).value().chars().count();
            let Some(layout) = text_draft_layout(transform, draft.position, draft.size, text_len)
            else {
                return Empty.into_any_element();
            };
            (draft.input.clone(), gpui_color(draft.color), layout)
        };
        let transparent: Hsla = gpui_kit::rgba(0x00000000).into();
        Input::new(&input)
            .id(format!("{KEY_PREFIX}-{}-text-draft", self.id))
            .aria_label("Screenshot annotation text")
            .absolute()
            .left(px(layout.left))
            .top(px(layout.top))
            .w(px(layout.width))
            .h(px(layout.height))
            .px_0()
            .py_0()
            .border_0()
            .bg(transparent)
            .text_color(color)
            .text_size(px(layout.font_size))
            .into_any_element()
    }

    #[inline(never)]
    fn toolbar(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let id = self.id;
        let mount = self.mount;
        let editor = self.editor.clone();
        let undo_editor = editor.clone();
        let redo_editor = editor.clone();
        let row = || div().flex().flex_wrap().flex_shrink_0().items_center().gap(px(8.));
        let colors: Vec<_> = (0..INK.len())
            .map(|index| {
                let editor = editor.clone();
                let name = COLOR_NAMES[index + 1];
                let selected = index == self.color_index;
                Button::new(format!("{KEY_PREFIX}-{id}-color-{index}"))
                    .child(swatch(INK[index], selected))
                    .label(if selected {
                        format!("{} ✓", index + 1)
                    } else {
                        (index + 1).to_string()
                    })
                    .tooltip(format!("{name} ({})", index + 1))
                    .accessibility_label(format!("Select color {}: {name}{}", index + 1, if selected { ", selected" } else { "" }))
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = editor.update(cx, |editor, cx| editor.set_color(index, cx));
                    }))
            })
            .collect();
        let decrease_editor = editor.clone();
        let increase_editor = editor;
        let redaction_controls = if self.tool == ActiveTool::Redact {
            let modes = row()
                .child(Label::new("Redaction"))
                .child(self.redaction_mode_button(RedactionMode::Solid, "Solid", cx))
                .child(self.redaction_mode_button(RedactionMode::Blur, "Blur", cx))
                .child(self.redaction_mode_button(RedactionMode::Pixelate, "Pixelate", cx));
            let mut controls = row();
            match self.redaction_mode {
                RedactionMode::Solid => {
                    let colors: Vec<_> = COLOR_NAMES
                        .into_iter()
                        .enumerate()
                        .map(|(index, name)| {
                            let editor = self.editor.clone();
                            let selected = index == self.redaction_color_index;
                            let label = format!("{name} fill");
                            Button::new(format!("{KEY_PREFIX}-{id}-solid-{index}"))
                                .child(swatch(FILLS[index], selected))
                                .label(if selected { format!("{label} ✓") } else { label.clone() })
                                .accessibility_label(if selected { format!("{label}, selected") } else { label })
                                .tab_stop(true)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let _ = editor.update(cx, |editor, cx| {
                                        editor.set_redaction_color(index, cx);
                                    });
                                }))
                        })
                        .collect();
                    controls = controls.child(Label::new("Opaque fill")).children(colors);
                }
                RedactionMode::Blur => {
                    controls = controls
                        .child(Label::new("Blur radius (image px)"))
                        .child(numbers::Field::Blur.control(self.editor.read(cx)))
                        .child(div().flex_1().min_w(px(80.)).child(Slider::new(&self.blur_slider).w_full()));
                }
                RedactionMode::Pixelate => {
                    controls = controls
                        .child(Label::new("Pixel block size (image px)"))
                        .child(numbers::Field::Block.control(self.editor.read(cx)))
                        .child(div().flex_1().min_w(px(80.)).child(Slider::new(&self.pixel_block_slider).w_full()));
                }
            }
            div().flex().flex_col().flex_shrink_0().gap_1().child(modes).child(controls).into_any_element()
        } else {
            Empty.into_any_element()
        };
        let exports = row()
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-save"))
                    .label(if self.pending_output == Some(ScreenshotOutputKind::Save) {
                        "Saving…"
                    } else {
                        "Save"
                    })
                    .accessibility_label("Save Screenshot as PNG")
                    .disabled(self.output_pending)
                    .tab_stop(!self.output_pending)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.begin_screenshot_save(id, mount, window, cx);
                    })),
            )
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-copy"))
                    .label(if self.pending_output == Some(ScreenshotOutputKind::Copy) {
                        "Copying…"
                    } else {
                        "Copy"
                    })
                    .accessibility_label("Copy Screenshot to Clipboard")
                    .disabled(self.output_pending)
                    .tab_stop(!self.output_pending)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.begin_screenshot_copy(id, mount, window, cx);
                    })),
            )
            .child(Label::new(match self.crop_output_dimensions {
                Some((width, height)) => format!("Crop output: {width} × {height} px"),
                None => "Right-drag to select crop".to_owned(),
            }));
        let tools = row()
            .child(Label::new("Tool"))
            .child(self.tool_button(ActiveTool::Pen, "Pen", cx))
            .child(self.tool_button(ActiveTool::Arrow, "Arrow", cx))
            .child(self.tool_button(ActiveTool::Rectangle, "Rect", cx))
            .child(self.tool_button(ActiveTool::Highlight, "Highlight", cx))
            .child(self.tool_button(ActiveTool::Marker, "Marker", cx))
            .child(self.tool_button(ActiveTool::Text, "Text", cx))
            .child(self.tool_button(ActiveTool::Redact, "Redact", cx));
        let history = row()
            .child(Label::new(format!("Thickness {}", self.thickness as i32)))
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-thickness-down"))
                    .label("−")
                    .accessibility_label("Decrease stroke thickness")
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = decrease_editor
                            .update(cx, |editor, cx| editor.adjust_thickness(-1.0, cx));
                    })),
            )
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-thickness-up"))
                    .label("+")
                    .accessibility_label("Increase stroke thickness")
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = increase_editor
                            .update(cx, |editor, cx| editor.adjust_thickness(1.0, cx));
                    })),
            )
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-undo"))
                    .label("Undo")
                    .disabled(!self.can_undo)
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let _ = undo_editor
                            .update(cx, |editor, cx| editor.apply_history(false, window, cx));
                    })),
            )
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-redo"))
                    .label("Redo")
                    .disabled(!self.can_redo)
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let _ = redo_editor
                            .update(cx, |editor, cx| editor.apply_history(true, window, cx));
                    })),
            );
        div()
            .id(format!("{KEY_PREFIX}-{id}-toolbar"))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .min_h(px(0.))
            .max_h(gpui::relative(0.55))
            .overflow_y_scroll()
            .gap_1()
            .p(px(8.))
            .child(exports)
            .child(row().child(self.zoom_control(cx)).child(self.text_size_control(cx)))
            .child(tools)
            .when(self.tool == ActiveTool::Redact, |bar| bar.child(redaction_controls))
            .child(row().child(Label::new("Color")).children(colors))
            .child(history)
            .into_any_element()
    }

    fn image_canvas(&self) -> AnyElement {
        let editor = self.editor.downgrade();
        let mount = self.mount;
        let image_width = self.image_width;
        let image_height = self.image_height;
        let paint_editor = editor.clone();
        let paint = canvas(
            move |bounds, _, app| {
                editor
                    .update(app, |editor, cx| {
                        if editor.open && editor.mount == mount {
                            editor.set_canvas_bounds(bounds, cx);
                            Some(CanvasPaintState {
                                transform: editor.image_transform(),
                                markup: editor.active_markup.clone(),
                                crop: editor.active_crop,
                                crop_selection: editor.crop_selection,
                            })
                        } else {
                            None
                        }
                    })
                    .ok()
                    .flatten()
            },
            move |_bounds, active, window, _| {
                let move_editor = paint_editor.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, app| {
                    if phase != DispatchPhase::Capture || event.pressed_button.is_none() {
                        return;
                    }
                    let _ = move_editor.update(app, |editor, cx| {
                        if editor.open && editor.mount == mount {
                            match event.pressed_button {
                                Some(MouseButton::Left) => editor.update_drag(event.position, cx),
                                Some(MouseButton::Right) => editor.update_crop(event.position, cx),
                                _ => {}
                            }
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                    if phase != DispatchPhase::Capture
                        || !matches!(event.button, MouseButton::Left | MouseButton::Right)
                    {
                        return;
                    }
                    let _ = paint_editor.update(app, |editor, cx| {
                        if editor.open && editor.mount == mount {
                            match event.button {
                                MouseButton::Left => {
                                    editor.update_drag(event.position, cx);
                                    editor.finish_drag(window, cx);
                                }
                                MouseButton::Right => {
                                    editor.update_crop(event.position, cx);
                                    editor.finish_crop(cx);
                                }
                                _ => {}
                            }
                        }
                    });
                });
                if let Some(state) = active {
                    if let Some(markup) = state.markup {
                        paint_active_markup(&markup, window);
                    }
                    if let Some(transform) = state.transform {
                        let selection = state
                            .crop
                            .and_then(|crop| {
                                crop_selection_from_drag(
                                    crop.start,
                                    crop.current,
                                    image_width,
                                    image_height,
                                )
                            })
                            .or(state.crop_selection);
                        if let Some(selection) = selection {
                            paint_crop_selection(transform, selection, window);
                        }
                    }
                }
            },
        );
        paint.absolute().inset_0().into_any_element()
    }

    #[inline(never)]
    fn title(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let id = self.id;
        let mount = self.mount;
        let drag = div()
            .id(format!("{KEY_PREFIX}-{id}-title-drag"))
            .flex()
            .flex_1()
            .h_full()
            .justify_center()
            .items_center()
            .child(
                Label::new("Screenshot Editor")
                    .id(format!("{KEY_PREFIX}-{id}-title"))
                    .text_size(px(self.metrics.heading_text_size)),
            );
        div()
            .flex()
            .items_center()
            .h(px(36.0))
            .px_2()
            .child(floating_workspace::pointer_region(
                drag,
                self.movement,
                self.fitted,
                cx,
            ))
            .child(
                Button::new(format!("{KEY_PREFIX}-{id}-close"))
                    .label("×")
                    .accessibility_label("Close Screenshot Editor")
                    .tab_stop(true)
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.close_screenshot_editor(id, mount, window, cx);
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn body(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let id = self.id;
        let mount = self.mount;
        let painted_zoom = self.zoom;
        let image_size = size(
            px(self.image_width as f32 * self.zoom),
            px(self.image_height as f32 * self.zoom),
        );
        let image = img(Arc::clone(&self.image))
            .w(image_size.width)
            .h(image_size.height)
            .flex_shrink_0();
        let resize_grip = div()
            .id(format!("{KEY_PREFIX}-{id}-resize"))
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Screenshot Editor")
            .track_focus(&self.resize)
            .tab_index(0)
            .child(Label::new("↘").id(format!("{KEY_PREFIX}-{id}-resize-glyph")))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        FloatingWindowKey::ScreenshotEditor(id),
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }));
        let canvas_input = div()
            .id(format!("{KEY_PREFIX}-{id}-canvas-input"))
            .absolute()
            .inset_0()
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.raise_floating_utility_preserving_child_focus(
                        FloatingWindowKey::ScreenshotEditor(id),
                        mount,
                        window,
                        cx,
                    );
                    if let Some(editor) = root.screenshot_editors.get(&id).cloned() {
                        editor.update(cx, |editor, cx| {
                            if editor.mount == mount
                                && !editor.text_draft_contains(event.position, cx)
                                && editor.prepare_canvas_press(painted_zoom, window, cx)
                            {
                                editor.begin_drag(event.position, window, cx);
                            }
                        });
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.raise_floating_utility_preserving_child_focus(
                        FloatingWindowKey::ScreenshotEditor(id),
                        mount,
                        window,
                        cx,
                    );
                    if let Some(editor) = root.screenshot_editors.get(&id).cloned() {
                        editor.update(cx, |editor, cx| {
                            if editor.mount == mount
                                && editor.prepare_canvas_press(painted_zoom, window, cx)
                            {
                                editor.begin_crop(event.position, cx);
                            }
                        });
                    }
                    cx.stop_propagation();
                }),
            )
            .child(self.image_canvas())
            .child(self.text_draft_overlay(cx));
        let image_content = div()
            .id(format!("{KEY_PREFIX}-{id}-image-content"))
            .relative()
            .w(image_size.width)
            .h(image_size.height)
            .flex_shrink_0()
            .child(image)
            .child(canvas_input);
        let image_viewport = div()
            .id(format!("{KEY_PREFIX}-{id}-image-viewport"))
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_x_scroll()
            .overflow_y_scroll()
            .track_scroll(&self.viewport_scroll)
            .horizontal_scrollbar(&self.viewport_scroll)
            .vertical_scrollbar(&self.viewport_scroll)
            .when(self.gesture_active, |viewport| viewport.overflow_hidden())
            .role(Role::Group)
            .aria_label(format!(
                "Captured image, {} by {} pixels at {:.3}× zoom; scroll horizontally and vertically",
                self.image_width, self.image_height, self.zoom
            ))
            .child(image_content);
        div()
            .id(format!("{KEY_PREFIX}-{id}-body"))
            .relative()
            .flex()
            .flex_1()
            .flex_col()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .child(self.toolbar(cx))
            .child(
                div()
                    .id(format!("{KEY_PREFIX}-{id}-image-padding"))
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .p(px(12.0))
                    .child(image_viewport),
            )
            .child(floating_workspace::pointer_region(
                resize_grip,
                self.resize_capture,
                self.fitted,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let id = self.id;
        let mount = self.mount;
        let title = self.title(cx);
        let body = self.body(cx);
        let editor = self.editor.clone();
        // Kit unmarks IME text and then propagates Escape. Remember whether it
        // belonged to composition before the input handles it.
        let composing = std::rc::Rc::new(std::cell::Cell::new(false));
        floating_workspace::floating_frame(
            format!("{KEY_PREFIX}-{id}-floating-frame").into(),
            "Screenshot Editor",
            self.fitted,
            appearance::to_hsla(self.palette.panel_surface),
            appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius,
            title,
            body,
        )
        .key_context("ScreenshotEditor")
        .track_focus(&self.focus)
        .capture_action(cx.listener({
            let editor = self.editor.clone();
            let composing = composing.clone();
            move |_, _: &gpui_kit::base::input::Escape, window, cx| {
                composing.set(editor.read(cx).number_composing(window, cx));
                if editor.update(cx, |editor, cx| {
                    editor.focused_number(window, cx).is_none()
                        && editor.cancel_text_draft(window, cx)
                }) {
                    cx.stop_propagation();
                }
            }
        }))
        .on_action(cx.listener({
            let editor = self.editor.clone();
            move |_, _: &gpui_kit::base::input::Escape, window, cx| {
                // Menus consume Escape before this bubble handler.
                if composing.get() {
                    cx.stop_propagation();
                } else if let Some(i) = editor.read(cx).focused_number(window, cx) {
                    editor.update(cx, |editor, cx| editor.cancel_number(i, window, cx));
                    cx.stop_propagation();
                } else {
                    cx.propagate();
                }
            }
        }))
        .capture_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
            if window.default_prevented() || window.has_active_dialog(cx) {
                return;
            }
            let modifiers = event.keystroke.modifiers;
            if modifiers.alt {
                return;
            }
            let key = event.keystroke.key.as_str();
            let command = modifiers.control || modifiers.platform;
            let shortcut = if modifiers == Modifiers::default() {
                screenshot_palette_shortcut(key)
            } else {
                None
            };
            let redo =
                command && ((key == "y" && !modifiers.shift) || (key == "z" && modifiers.shift));
            let undo = command && key == "z" && !modifiers.shift;
            if !redo && !undo && shortcut.is_none() {
                return;
            }
            let handled =
                editor.update(cx, |editor, cx| {
                    if !editor.open || !editor.focus.contains_focused(window, cx) {
                        return false;
                    }
                    if editor.focused_number(window, cx).is_some() || editor.text_draft.as_ref().is_some_and(|draft| {
                        draft.input.read(cx).focus_handle(cx).is_focused(window)
                    }) {
                        return false;
                    }
                    match shortcut {
                        Some(ScreenshotPaletteShortcut::Thickness(amount)) => {
                            editor.adjust_thickness(amount, cx);
                        }
                        Some(ScreenshotPaletteShortcut::Color(index)) => {
                            editor.set_color(index, cx);
                        }
                        None => editor.apply_history(redo, window, cx),
                    }
                    true
                });
            if handled {
                cx.stop_propagation();
            }
        }))
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(
                    FloatingWindowKey::ScreenshotEditor(id),
                    mount,
                    window,
                    cx,
                );
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    FloatingWindowKey::ScreenshotEditor(id),
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn screenshot_size_seed_keeps_existing_edits_and_resize_capture_independent() {
        use super::{AppliedWindowSize, DEFAULT_SIZE, FloatingWindowKey, PointerKind, PreferredWindowSize, floating_workspace::FloatingWorkspace};
        let mut workspace = FloatingWorkspace::default();
        let first = FloatingWindowKey::ScreenshotEditor(1);
        let next = FloatingWindowKey::ScreenshotEditor(2);
        let mount = MountIdentity { generation: 1, session_epoch: 1 };
        let saved = PreferredWindowSize { width: 800., height: 540. };
        let manual = PreferredWindowSize { width: 912., height: 645. };
        workspace.mount(first, mount);
        workspace.seed_preferred_size(first, saved);
        workspace.set_preferred_size(first, manual);
        let grip = workspace.reserve_capture(first, mount, PointerKind::Resize).unwrap();
        let viewport = AppliedWindowSize { width: 1516., height: 937. };
        let frame = workspace.fitted_rect(first, DEFAULT_SIZE, viewport).unwrap();
        assert_eq!((frame.requested.width, frame.requested.height), (manual.width, manual.height));
        assert!(workspace.begin_capture(grip, 0., 0., frame));
        workspace.mount(next, MountIdentity { generation: 2, session_epoch: 2 });
        workspace.seed_preferred_size(next, saved);
        assert_eq!(workspace.preferred_size(first, DEFAULT_SIZE), manual);
        assert_eq!(workspace.preferred_size(next, DEFAULT_SIZE), saved);
        assert!(workspace.capture_is_current(grip));
        workspace.retire(first);
        assert!(!workspace.capture_is_current(grip));
        assert_eq!(workspace.preferred_size(next, DEFAULT_SIZE), saved);
    }

    #[test]
    fn screenshot_toolbar_pairs_sliders_only_when_both_tracks_fit() {
        use super::slider_slot;
        assert_eq!(slider_slot(960., 14.), 464.);
        assert_eq!(slider_slot(480., 14.), 224.);
        assert_eq!(slider_slot(480., 28.), 456.);
        assert_eq!(slider_slot(396., 14.), 182.);
        assert_eq!(slider_slot(395., 14.), 371.);
        assert_eq!(slider_slot(12., 14.), 1.);
    }

    #[test]
    fn screenshot_swatches_follow_stock_ink_and_opaque_fill_order() {
        use super::{COLOR_NAMES, FILLS, INK};
        assert_eq!(COLOR_NAMES, ["Black", "Red", "Yellow", "Green", "Blue", "Purple"]);
        assert_eq!(FILLS[0], [0, 0, 0]);
        assert_eq!(&FILLS[1..], &INK);
        assert_eq!(INK, [
            [231, 76, 60], [241, 196, 15], [46, 204, 113],
            [52, 152, 219], [155, 89, 182],
        ]);
    }

    #[test]
    fn screenshot_palette_shortcuts_match_stock_colors_and_thickness() {
        use super::{screenshot_palette_shortcut, ScreenshotPaletteShortcut};

        assert_eq!(screenshot_palette_shortcut("["), Some(ScreenshotPaletteShortcut::Thickness(-1.0)));
        assert_eq!(screenshot_palette_shortcut("]"), Some(ScreenshotPaletteShortcut::Thickness(1.0)));
        for (index, key) in ["1", "2", "3", "4", "5"].iter().enumerate() {
            assert_eq!(screenshot_palette_shortcut(key), Some(ScreenshotPaletteShortcut::Color(index)));
        }
        assert_eq!(screenshot_palette_shortcut("6"), None);
    }
    use super::{
        ActiveTool, Bounds, ImageCropRect, ImageTransform, MAX_RETAINED_IMAGE_PIXELS,
        MountIdentity, Pos2, Rect, ScreenshotImageClipboardSink, bgra_for_render_image,
        compose_and_crop,
        crop_selection_from_drag, default_screenshot_output_path, dimensions_are_admissible,
        image_crop_rect, initial_tool, point, publish_composed_screenshot_then,
        publish_screenshot_png, px,
        redaction_operation_from_drag, retained_dimensions_are_admissible,
        screenshot_effect_receipt_is_current, screenshot_save_destination, size,
        stock_text_selection, stock_text_value, text_draft_layout,
    };
    use eframe::egui::Color32;
    use gpui_kit::RenderImage;
    use multi_launcher::annotation::redaction::RedactionEffect;
    use multi_launcher::gui::{MarkupHistory, MarkupLayer, MarkupMarker};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct FakeScreenshotClipboard {
        events: std::sync::Mutex<Vec<&'static str>>,
        writes: std::sync::Mutex<Vec<(u32, u32, Vec<u8>)>>,
        fail: bool,
        revoke_after_open: Option<std::sync::Arc<AtomicBool>>,
    }

    impl ScreenshotImageClipboardSink for FakeScreenshotClipboard {
        fn publish_rgba(
            &self,
            image: &image::RgbaImage,
            is_current: &dyn Fn() -> bool,
        ) -> Result<(), String> {
            if !is_current() {
                return Err("Screenshot copy was superseded.".to_owned());
            }
            self.events.lock().unwrap().push("clipboard-open");
            if let Some(authority) = &self.revoke_after_open {
                authority.store(false, Ordering::Release);
            }
            if !is_current() {
                return Err("Screenshot copy was superseded.".to_owned());
            }
            if self.fail {
                return Err("fixture clipboard write failed".to_owned());
            }
            self.writes.lock().unwrap().push((
                image.width(),
                image.height(),
                image.as_raw().clone(),
            ));
            self.events.lock().unwrap().push("clipboard-write");
            Ok(())
        }
    }

    #[test]
    fn retained_screenshot_image_dimensions_are_nonempty_and_bounded() {
        assert!(dimensions_are_admissible(1, 1));
        assert!(dimensions_are_admissible(4096, 4096));
        assert!(!dimensions_are_admissible(0, 1));
        assert!(!dimensions_are_admissible(1, 0));
        assert!(!dimensions_are_admissible(4097, 4096));
        assert!(MAX_RETAINED_IMAGE_PIXELS < u32::MAX as u64);
        assert!(retained_dimensions_are_admissible(
            MAX_RETAINED_IMAGE_PIXELS - 1,
            1,
            1
        ));
        assert!(!retained_dimensions_are_admissible(
            MAX_RETAINED_IMAGE_PIXELS,
            1,
            1
        ));
    }

    #[test]
    fn render_image_conversion_swaps_red_and_blue_without_mutating_rgba_source() {
        let source = image::RgbaImage::from_raw(1, 1, vec![10, 20, 30, 40]).unwrap();
        let converted =
            bgra_for_render_image(&source).expect("the fixture pixels are a valid RGBA image");
        let rendered = RenderImage::new(vec![image_025::Frame::new(converted)]);

        assert_eq!(source.as_raw(), &[10, 20, 30, 40]);
        assert_eq!(rendered.as_bytes(0), Some([30, 20, 10, 40].as_slice()));
    }

    #[test]
    fn screenshot_transform_round_trips_source_pixels_at_zoom_and_after_scroll() {
        let one_to_one = Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(50.0)));
        assert_eq!(
            ImageTransform::from_bounds(one_to_one, 100, 50)
                .unwrap()
                .scale(),
            1.0
        );
        let zoomed = Bounds::new(point(px(10.0), px(20.0)), size(px(200.0), px(100.0)));
        let transform = ImageTransform::from_bounds(zoomed, 100, 50).unwrap();
        assert_eq!(transform.scale(), 2.0);
        assert_eq!(
            transform.source_to_screen(Pos2::new(0.0, 0.0)),
            (10.0, 20.0)
        );
        assert_eq!(
            transform.screen_to_source(point(px(110.0), px(70.0)), false),
            Some(Pos2::new(50.0, 25.0))
        );

        let scrolled = Bounds::new(point(px(-90.0), px(-30.0)), size(px(200.0), px(100.0)));
        let scrolled_transform = ImageTransform::from_bounds(scrolled, 100, 50).unwrap();
        assert_ne!(transform, scrolled_transform);
        assert_eq!(
            scrolled_transform.screen_to_source(point(px(10.0), px(20.0)), false),
            Some(Pos2::new(50.0, 25.0))
        );
        assert_eq!(
            transform.screen_to_source(point(px(210.0), px(120.0)), true),
            Some(Pos2::new(100.0, 50.0))
        );
        assert_eq!(
            transform.screen_to_source(point(px(211.0), px(120.0)), false),
            None
        );
    }

    #[test]
    fn screenshot_text_input_keeps_stock_character_filter_and_caret_position() {
        let text = "a!é z";
        assert_eq!(stock_text_value(text), "aé z");
        assert_eq!(stock_text_selection(text, 2..5), 1..4);
    }

    #[test]
    fn screenshot_text_draft_layout_maps_source_position_and_text_size_to_canvas() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(200.0), px(200.0)));
        let transform = ImageTransform::from_bounds(bounds, 100, 100).unwrap();
        let layout = text_draft_layout(transform, Pos2::new(25.0, 75.0), 18.0, 3)
            .expect("a visible source position has a canvas text input");

        assert_eq!(layout.left, 50.0);
        assert_eq!(layout.top, 150.0);
        assert_eq!(layout.font_size, 36.0);
    }

    #[test]
    fn screenshot_crop_selection_clips_and_uses_stock_truncated_source_bounds() {
        let selection = crop_selection_from_drag(Pos2::new(-4.0, 1.5), Pos2::new(8.0, 5.0), 6, 4)
            .expect("a dragged selection clips to the image bounds");
        assert_eq!(selection.min, Pos2::new(0.0, 1.5));
        assert_eq!(selection.max, Pos2::new(6.0, 4.0));
        assert_eq!(
            image_crop_rect(selection, 6, 4),
            Some(ImageCropRect {
                x: 0,
                y: 1,
                width: 6,
                height: 3,
            })
        );
        let one_pixel = Rect::from_two_pos(Pos2::new(4.2, 2.1), Pos2::new(4.9, 2.8));
        assert_eq!(
            image_crop_rect(one_pixel, 6, 4),
            Some(ImageCropRect {
                x: 4,
                y: 2,
                width: 1,
                height: 1,
            })
        );
        assert!(crop_selection_from_drag(Pos2::new(3.0, 1.0), Pos2::new(3.0, 2.0), 6, 4).is_none());
    }

    #[test]
    fn screenshot_crop_composes_markup_before_returning_a_sized_image() {
        let source =
            image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 17, 255]));
        let operation = redaction_operation_from_drag(
            Pos2::new(1.0, 0.0),
            Pos2::new(2.0, 1.0),
            3,
            2,
            RedactionEffect::solid([255, 0, 0]),
        )
        .unwrap();
        let selection = Rect::from_two_pos(Pos2::new(1.0, 0.0), Pos2::new(3.0, 2.0));
        let output = compose_and_crop(
            &source,
            &[MarkupLayer::Redaction(operation)],
            Some(selection),
        )
        .unwrap();

        assert_eq!(output.dimensions(), (2, 2));
        assert_eq!(output.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(output.get_pixel(1, 1).0, [2, 1, 17, 255]);
        assert_eq!(source.dimensions(), (3, 2));
        assert_eq!(source.get_pixel(1, 0).0, [1, 0, 17, 255]);
    }

    #[test]
    fn screenshot_save_uses_stock_filename_policy_and_cancel_has_no_destination() {
        let directory = tempfile::tempdir().unwrap();
        let screenshot_directory = directory.path().join("Screenshots");
        let default = default_screenshot_output_path(&screenshot_directory, "20261203_123456");
        assert_eq!(
            default,
            screenshot_directory.join("multi_launcher_20261203_123456.png")
        );
        assert_eq!(
            screenshot_save_destination(false, default.clone(), None).unwrap(),
            None,
            "canceling the PNG picker must not choose a file destination"
        );
        assert!(!default.exists());
        assert_eq!(
            screenshot_save_destination(true, default.clone(), None).unwrap(),
            Some(default)
        );
        assert_eq!(
            screenshot_save_destination(
                false,
                std::path::PathBuf::from("unused.png"),
                Some(std::path::PathBuf::from("chosen")),
            )
            .unwrap(),
            Some(std::path::PathBuf::from("chosen.png"))
        );
    }

    #[test]
    fn screenshot_effect_receipt_rejects_closed_replaced_or_fenced_operations() {
        let mount = MountIdentity {
            generation: 4,
            session_epoch: 9,
        };
        let other_mount = MountIdentity {
            generation: 5,
            session_epoch: 10,
        };
        let current = || {
            screenshot_effect_receipt_is_current(true, mount, mount, true, true, 7, 7, true, true)
        };
        assert!(current());
        assert!(!screenshot_effect_receipt_is_current(
            false, mount, mount, true, true, 7, 7, true, true
        ));
        assert!(!screenshot_effect_receipt_is_current(
            true,
            other_mount,
            mount,
            true,
            true,
            7,
            7,
            true,
            true
        ));
        assert!(!screenshot_effect_receipt_is_current(
            true, mount, mount, false, true, 7, 7, true, true
        ));
        assert!(!screenshot_effect_receipt_is_current(
            true, mount, mount, true, false, 7, 7, true, true
        ));
        assert!(!screenshot_effect_receipt_is_current(
            true, mount, mount, true, true, 8, 7, true, true
        ));
        assert!(!screenshot_effect_receipt_is_current(
            true, mount, mount, true, true, 7, 7, false, true
        ));
        assert!(!screenshot_effect_receipt_is_current(
            true, mount, mount, true, true, 7, 7, true, false
        ));
    }

    #[test]
    fn screenshot_copy_publishes_exact_composed_cropped_rgba_once_before_optional_save() {
        let source =
            image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 17, 255]));
        let operation = redaction_operation_from_drag(
            Pos2::new(1.0, 0.0),
            Pos2::new(2.0, 1.0),
            3,
            2,
            RedactionEffect::solid([255, 0, 0]),
        )
        .unwrap();
        let selection = Rect::from_two_pos(Pos2::new(1.0, 0.0), Pos2::new(3.0, 2.0));
        let composition = compose_and_crop(
            &source,
            &[MarkupLayer::Redaction(operation)],
            Some(selection),
        );
        let clipboard = FakeScreenshotClipboard::default();

        let accepted = publish_composed_screenshot_then(
            composition,
            &clipboard,
            || true,
            |image| {
                clipboard.events.lock().unwrap().push("png-save");
                image
            },
        )
        .unwrap();

        assert_eq!(
            clipboard.events.lock().unwrap().as_slice(),
            ["clipboard-open", "clipboard-write", "png-save"]
        );
        assert_eq!(
            clipboard.writes.lock().unwrap().as_slice(),
            [(
                2,
                2,
                vec![255, 0, 0, 255, 2, 0, 17, 255, 1, 1, 17, 255, 2, 1, 17, 255,]
            )]
        );
        assert_eq!(
            accepted.as_raw(),
            &clipboard.writes.lock().unwrap()[0].2,
            "the optional PNG uses the same accepted RGBA snapshot as Copy"
        );
    }

    #[test]
    fn screenshot_copy_denial_composition_failure_and_clipboard_failure_skip_file_followup() {
        let clipboard = FakeScreenshotClipboard::default();
        let follow_ups = std::cell::Cell::new(0);
        let pixels = image::RgbaImage::from_pixel(1, 1, image::Rgba([4, 5, 6, 255]));

        assert!(
            publish_composed_screenshot_then(
                Err("fixture composition failed".to_owned()),
                &clipboard,
                || true,
                |_| follow_ups.set(follow_ups.get() + 1),
            )
            .is_err()
        );
        assert!(
            publish_composed_screenshot_then(
                Ok(pixels.clone()),
                &clipboard,
                || false,
                |_| follow_ups.set(follow_ups.get() + 1),
            )
            .is_err()
        );
        assert!(clipboard.events.lock().unwrap().is_empty());
        assert!(clipboard.writes.lock().unwrap().is_empty());
        assert_eq!(follow_ups.get(), 0);

        let authority = std::sync::Arc::new(AtomicBool::new(true));
        let revoked_during_open = FakeScreenshotClipboard {
            revoke_after_open: Some(std::sync::Arc::clone(&authority)),
            ..FakeScreenshotClipboard::default()
        };
        assert!(
            publish_composed_screenshot_then(
                Ok(pixels.clone()),
                &revoked_during_open,
                || authority.load(Ordering::Acquire),
                |_| follow_ups.set(follow_ups.get() + 1),
            )
            .is_err()
        );
        assert_eq!(
            revoked_during_open.events.lock().unwrap().as_slice(),
            ["clipboard-open"]
        );
        assert!(revoked_during_open.writes.lock().unwrap().is_empty());
        assert_eq!(follow_ups.get(), 0);

        let failed_clipboard = FakeScreenshotClipboard {
            fail: true,
            ..FakeScreenshotClipboard::default()
        };
        assert!(
            publish_composed_screenshot_then(
                Ok(pixels),
                &failed_clipboard,
                || true,
                |_| follow_ups.set(follow_ups.get() + 1),
            )
            .is_err()
        );
        assert!(failed_clipboard.writes.lock().unwrap().is_empty());
        assert_eq!(follow_ups.get(), 0);
    }

    #[test]
    fn screenshot_save_publishes_composed_then_cropped_rgba_pixels_as_png() {
        let source =
            image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 17, 255]));
        let operation = redaction_operation_from_drag(
            Pos2::new(1.0, 0.0),
            Pos2::new(2.0, 1.0),
            3,
            2,
            RedactionEffect::solid([255, 0, 0]),
        )
        .unwrap();
        let selection = Rect::from_two_pos(Pos2::new(1.0, 0.0), Pos2::new(3.0, 2.0));
        let output = compose_and_crop(
            &source,
            &[MarkupLayer::Redaction(operation)],
            Some(selection),
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("edited.png");

        publish_screenshot_png(output, &path, || true).unwrap();
        let reopened = image::open(&path).unwrap().to_rgba8();
        assert_eq!(reopened.dimensions(), (2, 2));
        assert_eq!(reopened.get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert_eq!(reopened.get_pixel(1, 1).0, [2, 1, 17, 255]);
        assert_eq!(source.get_pixel(1, 0).0, [1, 0, 17, 255]);
    }

    #[test]
    fn stale_screenshot_png_publication_creates_no_output() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("stale.png");
        let image = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]));

        assert!(publish_screenshot_png(image, &path, || false).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn redaction_drag_bounds_are_clipped_in_source_image_pixels() {
        let operation = redaction_operation_from_drag(
            Pos2::new(-4.0, 3.0),
            Pos2::new(12.0, 10.0),
            8,
            8,
            RedactionEffect::solid_black(),
        )
        .expect("a clipped drag with positive area produces a redaction operation");

        assert_eq!(operation.bounds().min(), [0.0, 3.0]);
        assert_eq!(operation.bounds().max(), [8.0, 8.0]);
        assert_eq!(operation.effect(), RedactionEffect::solid_black());
        assert!(
            redaction_operation_from_drag(
                Pos2::new(2.0, 2.0),
                Pos2::new(2.0, 5.0),
                8,
                8,
                RedactionEffect::solid_black(),
            )
            .is_none()
        );
    }

    #[test]
    fn marker_numbers_follow_retained_history_after_undo_and_redo() {
        let mut history = MarkupHistory::default();
        assert_eq!(history.next_marker_number(), Some(1));
        history.push(MarkupLayer::Marker(MarkupMarker {
            center: Pos2::new(4.0, 7.0),
            number: 1,
            color: Color32::WHITE,
            size: 18.0,
        }));
        assert_eq!(history.next_marker_number(), Some(2));

        assert!(history.undo());
        assert_eq!(history.next_marker_number(), Some(1));
        assert!(history.redo());
        assert_eq!(history.next_marker_number(), Some(2));
    }

    #[test]
    fn screenshot_markup_selects_the_requested_initial_editor_tool() {
        assert_eq!(
            initial_tool(multi_launcher::commands::ScreenshotMarkup::Rectangle),
            ActiveTool::Rectangle,
        );
        assert_eq!(
            initial_tool(multi_launcher::commands::ScreenshotMarkup::Pen),
            ActiveTool::Pen,
        );
    }
}
