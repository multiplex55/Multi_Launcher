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
#[cfg(test)]
use multi_launcher::image_crop::crop_rgba;

const KEY_PREFIX: &str = "screenshot-editor";
const MAX_RETAINED_IMAGE_PIXELS: u64 = 16_777_216;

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
    source: image::RgbaImage,
    image: Arc<RenderImage>,
    image_width: u32,
    image_height: u32,
    history: MarkupHistory,
    active_markup: Option<ActiveMarkup>,
    active_crop: Option<ActiveCrop>,
    crop_selection: Option<Rect>,
    text_draft: Option<TextDraft>,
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
    fn new(
        mount: MountIdentity,
        source: image::RgbaImage,
        image: Arc<RenderImage>,
        image_width: u32,
        image_height: u32,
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
                .step(1.0)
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
                    editor.text_size = value.round();
                    cx.notify();
                }
            },
        );
        Self {
            open: true,
            mount,
            source,
            image,
            image_width,
            image_height,
            history: MarkupHistory::default(),
            active_markup: None,
            active_crop: None,
            crop_selection: None,
            text_draft: None,
            canvas_bounds: None,
            viewport_scroll: ScrollHandle::new(),
            tool: ActiveTool::Rectangle,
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

    fn selected_color(&self) -> Color32 {
        const PALETTE: [[u8; 3]; 5] = [
            [231, 76, 60],
            [241, 196, 15],
            [46, 204, 113],
            [52, 152, 219],
            [155, 89, 182],
        ];
        let [red, green, blue] = PALETTE[self.color_index];
        if self.tool == ActiveTool::Highlight {
            Color32::from_rgba_unmultiplied(red, green, blue, 96)
        } else {
            Color32::from_rgb(red, green, blue)
        }
    }

    fn selected_redaction_effect(&self) -> Option<RedactionEffect> {
        const REDACTION_PALETTE: [[u8; 3]; 6] = [
            [0, 0, 0],
            [231, 76, 60],
            [241, 196, 15],
            [46, 204, 113],
            [52, 152, 219],
            [155, 89, 182],
        ];
        match self.redaction_mode {
            RedactionMode::Solid => Some(RedactionEffect::solid(
                REDACTION_PALETTE[self.redaction_color_index],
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
        if (zoom - self.zoom).abs() > f32::EPSILON {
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

#[cfg(test)]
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

fn bgra_for_render_image(rgba: &image::RgbaImage) -> Option<image_025::RgbaImage> {
    let mut bgra = rgba.clone().into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    image_025::RgbaImage::from_raw(rgba.width(), rgba.height(), bgra)
}

impl RootWindow {
    pub(super) fn capture_screenshot_window_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.screenshot_editor_enabled {
            return Err(
                "Screenshot Editor is disabled in settings; GPUI does not support this screenshot destination yet".to_owned(),
            );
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
            return Err("activate the owned launcher window before capturing it".to_owned());
        }

        #[cfg(not(windows))]
        {
            return Err("active-window screenshots are available only on Windows".to_owned());
        }

        #[cfg(windows)]
        {
            // The service repeats this identity check at the
            // GetForegroundWindow boundary and rejects any foreign window
            // that covers the target.
            let captured =
                multi_launcher::actions::screenshot::capture_active_window_for_owned_target(
                    native.identity.process_id,
                    native.identity.hwnd,
                )
                .map_err(|error| error.to_string())?;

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
            let image = render_shared_preview(&captured, &[])
                .map_err(|_| "the captured screenshot pixels could not be converted for GPUI")?;
            let editor = cx.new(|cx| {
                ScreenshotEditor::new(mount, captured, image, image_width, image_height, cx)
            });

            self.screenshot_editor_sequence = id;
            self.screenshot_editors.insert(id, editor);
            self.floating_workspace
                .mount(FloatingWindowKey::ScreenshotEditor(id), mount);
            panel_stack::ensure(&mut self.panel_stack, Panel::ScreenshotEditor);
            cx.notify();
            Ok(())
        }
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
        editor.update(cx, |editor, _| {
            editor.open = false;
            editor.active_markup = None;
            editor.text_draft = None;
        });
        cx.drop_image(image, Some(window));
        self.screenshot_editors.remove(&id);
        self.floating_workspace.retire(key);
        if self.screenshot_editors.is_empty() {
            panel_stack::retire(&mut self.panel_stack, Panel::ScreenshotEditor);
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
                text_size,
                redaction_mode,
                redaction_color_index,
                blur_radius,
                pixel_block_size,
                crop_output_dimensions,
                blur_slider,
                pixel_block_slider,
                zoom_slider,
                text_size_slider,
                viewport_scroll,
                gesture_active,
                can_undo,
                can_redo,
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
                    editor.text_size,
                    editor.redaction_mode,
                    editor.redaction_color_index,
                    editor.blur_radius,
                    editor.pixel_block_size,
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
                    text_size,
                    redaction_mode,
                    redaction_color_index,
                    blur_radius,
                    pixel_block_size,
                    crop_output_dimensions,
                    blur_slider,
                    pixel_block_slider,
                    zoom_slider,
                    text_size_slider,
                    viewport_scroll,
                    gesture_active,
                    can_undo,
                    can_redo,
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
    text_size: f32,
    redaction_mode: RedactionMode,
    redaction_color_index: usize,
    blur_radius: u8,
    pixel_block_size: u8,
    crop_output_dimensions: Option<(u32, u32)>,
    blur_slider: Entity<SliderState>,
    pixel_block_slider: Entity<SliderState>,
    zoom_slider: Entity<SliderState>,
    text_size_slider: Entity<SliderState>,
    viewport_scroll: ScrollHandle,
    gesture_active: bool,
    can_undo: bool,
    can_redo: bool,
    fitted: floating_workspace::FittedFloatingRect,
    movement: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(
                    FloatingWindowKey::ScreenshotEditor(self.id),
                    self.mount,
                    cx,
                )
                .then(|| self.frame(cx))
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

    fn text_size_control(&self) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new(format!("Text Size {}", self.text_size as u8)))
            .child(Slider::new(&self.text_size_slider).w(px(160.0)))
            .into_any_element()
    }

    fn zoom_control(&self) -> AnyElement {
        div()
            .id(format!("{KEY_PREFIX}-{}-zoom-control", self.id))
            .flex()
            .items_center()
            .gap_2()
            .role(Role::Group)
            .aria_label("Zoom from 0.1× to 4×; 1× displays one source pixel per GPUI pixel")
            .child(Label::new(format!("Zoom {:.3}×", self.zoom)))
            .child(Slider::new(&self.zoom_slider).w(px(150.0)))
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
        let editor = self.editor.clone();
        let undo_editor = editor.clone();
        let redo_editor = editor.clone();
        let colors: Vec<_> = (0..5)
            .map(|index| {
                let editor = editor.clone();
                Button::new(format!("{KEY_PREFIX}-{id}-color-{index}"))
                    .label(if index == self.color_index {
                        format!("● {}", index + 1)
                    } else {
                        (index + 1).to_string()
                    })
                    .accessibility_label(format!("Select color {}", index + 1))
                    .tab_stop(true)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let _ = editor.update(cx, |editor, cx| editor.set_color(index, cx));
                    }))
            })
            .collect();
        let decrease_editor = editor.clone();
        let increase_editor = editor;
        let redaction_controls = if self.tool == ActiveTool::Redact {
            let mut controls = div().flex().flex_wrap().items_center().gap_2();
            controls = controls
                .child(Label::new("Redaction"))
                .child(self.redaction_mode_button(RedactionMode::Solid, "Solid", cx))
                .child(self.redaction_mode_button(RedactionMode::Blur, "Blur", cx))
                .child(self.redaction_mode_button(RedactionMode::Pixelate, "Pixelate", cx));
            match self.redaction_mode {
                RedactionMode::Solid => {
                    let names = [
                        "Black fill",
                        "Red fill",
                        "Yellow fill",
                        "Green fill",
                        "Blue fill",
                        "Purple fill",
                    ];
                    let colors: Vec<_> = names
                        .into_iter()
                        .enumerate()
                        .map(|(index, name)| {
                            let editor = self.editor.clone();
                            Button::new(format!("{KEY_PREFIX}-{id}-solid-{index}"))
                                .label(if index == self.redaction_color_index {
                                    format!("● {name} ✓")
                                } else {
                                    format!("● {name}")
                                })
                                .accessibility_label(name)
                                .tab_stop(true)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    let _ = editor.update(cx, |editor, cx| {
                                        editor.set_redaction_color(index, cx);
                                    });
                                }))
                        })
                        .collect();
                    controls = controls.children(colors);
                }
                RedactionMode::Blur => {
                    controls = controls
                        .child(Label::new(format!(
                            "Blur radius (image px): {}",
                            self.blur_radius
                        )))
                        .child(Slider::new(&self.blur_slider).w(px(160.0)));
                }
                RedactionMode::Pixelate => {
                    controls = controls
                        .child(Label::new(format!(
                            "Pixel block size (image px): {}",
                            self.pixel_block_size
                        )))
                        .child(Slider::new(&self.pixel_block_slider).w(px(160.0)));
                }
            }
            controls.into_any_element()
        } else {
            Empty.into_any_element()
        };
        div()
            .id(format!("{KEY_PREFIX}-{id}-toolbar"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .p_2()
            .child(self.tool_button(ActiveTool::Pen, "Pen", cx))
            .child(self.tool_button(ActiveTool::Arrow, "Arrow", cx))
            .child(self.tool_button(ActiveTool::Rectangle, "Rect", cx))
            .child(self.tool_button(ActiveTool::Highlight, "Highlight", cx))
            .child(self.tool_button(ActiveTool::Marker, "Marker", cx))
            .child(self.tool_button(ActiveTool::Text, "Text", cx))
            .child(self.tool_button(ActiveTool::Redact, "Redact", cx))
            .child(self.zoom_control())
            .child(self.text_size_control())
            .child(Label::new(match self.crop_output_dimensions {
                Some((width, height)) => format!("Crop output: {width} × {height} px"),
                None => "Right-drag to select crop".to_owned(),
            }))
            .child(Label::new("Color"))
            .children(colors)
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
            )
            .child(redaction_controls)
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
                            if editor.mount == mount {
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
            move |_, _: &gpui_kit::base::input::Escape, window, cx| {
                if editor.update(cx, |editor, cx| editor.cancel_text_draft(window, cx)) {
                    cx.stop_propagation();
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
            let redo =
                command && ((key == "y" && !modifiers.shift) || (key == "z" && modifiers.shift));
            let undo = command && key == "z" && !modifiers.shift;
            if !redo && !undo {
                return;
            }
            let handled =
                editor.update(cx, |editor, cx| {
                    if !editor.open || !editor.focus.contains_focused(window, cx) {
                        return false;
                    }
                    if editor.text_draft.as_ref().is_some_and(|draft| {
                        draft.input.read(cx).focus_handle(cx).is_focused(window)
                    }) {
                        return false;
                    }
                    editor.apply_history(redo, window, cx);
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
    use super::{
        Bounds, ImageCropRect, ImageTransform, MAX_RETAINED_IMAGE_PIXELS, Pos2, Rect,
        bgra_for_render_image, compose_and_crop, crop_selection_from_drag,
        dimensions_are_admissible, image_crop_rect, point, px, redaction_operation_from_drag,
        retained_dimensions_are_admissible, size, stock_text_selection, stock_text_value,
        text_draft_layout,
    };
    use eframe::egui::Color32;
    use gpui_kit::RenderImage;
    use multi_launcher::annotation::redaction::RedactionEffect;
    use multi_launcher::gui::{MarkupHistory, MarkupLayer, MarkupMarker};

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
}
