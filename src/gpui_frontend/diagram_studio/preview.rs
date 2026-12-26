//! Retained Mermaid previews. The engine owns parsing, rendering, and limits.
use std::sync::Arc;

use gpui_kit::RenderImage;
use multi_launcher::diagram::{
    CanvasMapping, DiagramDocument, DiagramFamily, DiagramRenderOutput, DiagramScene, DiagramSession, PreviewState, RasterImage,
    RasterSize, RenderKey, ScenePoint, SceneRect, generic_preview_family, render_mermaid_preview_with_options,
    render_structural_mermaid_preview,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PreviewKey {
    pub render: RenderKey,
    pub size: RasterSize,
}

pub(super) struct Request {
    pub key: PreviewKey,
    input: PreviewInput,
}

enum PreviewInput {
    Source(String),
    Structural { graph: DiagramDocument, stale: Option<String> },
}

pub(super) struct Frame {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

pub(super) struct RenderedFrame {
    display: Frame,
    rendered: Option<Arc<DiagramRenderOutput>>,
    stale: Option<String>,
    structural: Option<(Arc<DiagramScene>, CanvasMapping)>,
    generic: Option<GenericRaster>,
    // The list must describe the same graph that produced the displayed frame.
    structural_graph: Option<DiagramDocument>,
}

/// Natural diagram dimensions and the nontransparent part of the retained raster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GenericRaster {
    pub width: f64,
    pub height: f64,
    pub content: SceneRect,
}

fn raster_content(raster: &RasterImage) -> SceneRect {
    let full = SceneRect { min: ScenePoint::default(), max: ScenePoint { x: 1., y: 1. } };
    if raster.width == 0 || raster.height == 0 { return full; }
    let (mut left, mut top, mut right, mut bottom) = (raster.width, raster.height, 0, 0);
    for (index, pixel) in raster.rgba.chunks_exact(4).enumerate() {
        if pixel[3] == 0 { continue; }
        let x = (index % raster.width as usize) as u32;
        let y = (index / raster.width as usize) as u32;
        left = left.min(x);
        top = top.min(y);
        right = right.max(x.saturating_add(1));
        bottom = bottom.max(y.saturating_add(1));
    }
    if left >= right || top >= bottom { return full; }
    SceneRect {
        min: ScenePoint { x: f64::from(left) / f64::from(raster.width), y: f64::from(top) / f64::from(raster.height) },
        max: ScenePoint { x: f64::from(right) / f64::from(raster.width), y: f64::from(bottom) / f64::from(raster.height) },
    }
}

impl Request {
    pub(super) fn from_session(key: PreviewKey, session: &DiagramSession) -> Option<Self> {
        let source = session.draft();
        let input = if generic_preview_family(source).is_some() {
            PreviewInput::Source(source.to_owned())
        } else if let Some(graph) = session.preview_graph() {
            let status = session.status();
            let stale = (status.preview != PreviewState::Current).then(|| {
                status.diagnostic.map_or_else(
                    || "The graph does not match the current Mermaid source.".into(),
                    |error| error.to_string(),
                )
            });
            PreviewInput::Structural { graph: graph.clone(), stale }
        } else if source.trim().is_empty() {
            return None;
        } else {
            PreviewInput::Source(source.to_owned())
        };
        Some(Self { key, input })
    }

    pub(super) fn render(&self) -> Result<RenderedFrame, String> {
        match &self.input {
            PreviewInput::Structural { graph, stale } => {
                let frame = render_structural_mermaid_preview(graph, self.key.size).map_err(|error| error.to_string())?;
                Ok(RenderedFrame {
                    display: display_raster(&frame.raster)?, rendered: None, stale: stale.clone(),
                    structural: Some((frame.scene, frame.mapping)),
                    generic: None,
                    structural_graph: Some(graph.clone()),
                })
            }
            PreviewInput::Source(source) => {
                let output = render_mermaid_preview_with_options(source, self.key.size, self.key.render.options)
                    .map_err(|error| error.to_string())?;
                let display = display_raster(&output.raster)?;
                let generic = GenericRaster { width: f64::from(output.natural_width), height: f64::from(output.natural_height),
                    content: raster_content(&output.raster) };
                let rendered = (output.family != DiagramFamily::Flowchart).then(|| Arc::new(output));
                Ok(RenderedFrame { display, rendered, stale: None, structural: None, generic: Some(generic), structural_graph: None })
            }
        }
    }
}

pub(super) fn display_raster(raster: &RasterImage) -> Result<Frame, String> {
    let rgba = image::RgbaImage::from_raw(raster.width, raster.height, raster.rgba.to_vec())
        .ok_or("The diagram renderer returned an invalid raster.")?;
    let pixels = super::super::screenshot_editor::bgra_for_render_image(&rgba)
        .ok_or("Could not display the Mermaid raster.")?;
    Ok(Frame {
        image: Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])),
        width: raster.width,
        height: raster.height,
    })
}

/// Own one active render and a single replaceable pending request.
#[derive(Default)]
pub(super) struct Preview {
    lifecycle: u64,
    wanted: Option<PreviewKey>,
    running: Option<PreviewKey>,
    pending: Option<Request>,
    shown: Option<(PreviewKey, RenderedFrame)>,
    error: Option<String>,
}

impl Preview {
    pub(super) fn clear(&mut self, replacing_document: bool) {
        self.lifecycle = self.lifecycle.wrapping_add(1);
        self.wanted = None;
        self.pending = None;
        self.error = None;
        if replacing_document {
            self.shown = None;
        }
    }

    pub(super) fn request(&mut self, request: Request) {
        if self.wanted.as_ref() == Some(&request.key) {
            return;
        }
        self.lifecycle = self.lifecycle.wrapping_add(1);
        self.wanted = Some(request.key.clone());
        self.pending = Some(request);
        self.error = None;
    }

    pub(super) fn start(&mut self) -> Option<Request> {
        if self.running.is_some() {
            return None;
        }
        let request = self.pending.take()?;
        self.running = Some(request.key.clone());
        Some(request)
    }

    pub(super) fn complete(&mut self, key: PreviewKey, result: Result<RenderedFrame, String>) {
        if self.running.as_ref() != Some(&key) {
            return;
        }
        self.running = None;
        if self.wanted.as_ref() != Some(&key) {
            return;
        }
        match result {
            Ok(frame) => {
                self.error = frame.stale.clone();
                self.shown = Some((key, frame));
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn frame(&self) -> Option<(&Frame, bool)> {
        self.shown
            .as_ref()
            .map(|(key, frame)| (&frame.display, frame.stale.is_some() || self.wanted.as_ref() != Some(key)))
    }

    pub(super) fn accepted_image(&self, expected: &PreviewKey) -> Option<Option<Arc<DiagramRenderOutput>>> {
        let (key, frame) = self.shown.as_ref()?;
        (key == expected && self.wanted.as_ref() == Some(expected) && self.error.is_none())
            .then(|| frame.rendered.clone())
    }

    pub(super) fn structural_center(&self, expected: &PreviewKey) -> Option<ScenePoint> {
        let (key, frame) = self.shown.as_ref()?;
        if key != expected || self.wanted.as_ref() != Some(expected) || frame.stale.is_some() { return None; }
        frame.structural.as_ref().map(|(_, mapping)| mapping.center)
    }

    pub(super) fn structural_view(&self) -> Option<(&PreviewKey, &Frame, &Arc<DiagramScene>, CanvasMapping)> {
        let (key, frame) = self.shown.as_ref()?;
        let (scene, mapping) = frame.structural.as_ref()?;
        Some((key, &frame.display, scene, *mapping))
    }

    /// The exact retained raster shown by the generic canvas, including last-good output.
    pub(super) fn generic_view(&self) -> Option<(&PreviewKey, &Frame, GenericRaster)> {
        let (key, frame) = self.shown.as_ref()?;
        Some((key, &frame.display, frame.generic?))
    }

    pub(super) fn structural_graph(&self) -> Option<&DiagramDocument> {
        self.shown.as_ref()?.1.structural_graph.as_ref()
    }

    pub(super) fn lifecycle(&self) -> u64 { self.lifecycle }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
            || self.running.as_ref() == self.wanted.as_ref() && self.running.is_some()
    }

    pub(super) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use multi_launcher::diagram::{
        DiagramSession, GraphOperation, NodePosition, Position, RasterSize, RenderDocumentIdentity,
        RenderKey, RenderOptions, format_mermaid,
    };

    use super::{Preview, PreviewInput, PreviewKey, Request};

    #[::core::prelude::v1::test]
    fn generic_raster_content_excludes_transparent_padding() {
        use multi_launcher::diagram::{RasterImage, ScenePoint, SceneRect};

        let mut pixels = vec![0; 4 * 4 * 4];
        pixels[(1 * 4 + 1) * 4 + 3] = 255;
        pixels[(2 * 4 + 2) * 4 + 3] = 128;
        let raster = RasterImage { width: 4, height: 4, rgba: pixels.into() };
        assert_eq!(super::raster_content(&raster), SceneRect {
            min: ScenePoint { x: 0.25, y: 0.25 }, max: ScenePoint { x: 0.75, y: 0.75 },
        });
        let transparent = RasterImage { width: 4, height: 4, rgba: vec![0; 64].into() };
        assert_eq!(super::raster_content(&transparent), SceneRect {
            min: ScenePoint::default(), max: ScenePoint { x: 1., y: 1. },
        });
    }

    fn request(document: &RenderDocumentIdentity, revision: u64) -> Request {
        Request {
            key: PreviewKey {
                render: RenderKey::new(document.clone(), revision, RenderOptions::default()),
                size: RasterSize::new(640, 480).unwrap(),
            },
            input: PreviewInput::Source("flowchart TD\n    A --> B".into()),
        }
    }

    #[test]
    fn diagram_preview_renders_a_flowchart_into_a_gpui_frame() {
        let request = request(&RenderDocumentIdentity::fresh(), 1);
        let rendered = request.render().expect("render the tiny flowchart");
        let frame = rendered.display;
        assert!(rendered.rendered.is_none());
        let bytes = frame.image.as_bytes(0).expect("one GPUI raster frame");
        assert_eq!((frame.width, frame.height), (640, 480));
        assert_eq!(bytes.len(), 640 * 480 * 4);
        assert!(bytes.chunks_exact(4).any(|pixel| pixel[3] != 0));
    }

    #[test]
    fn diagram_preview_keeps_only_the_latest_waiting_revision() {
        let document = RenderDocumentIdentity::fresh();
        let mut preview = Preview::default();
        preview.request(request(&document, 1));
        let running = preview.start().unwrap();
        preview.request(request(&document, 2));
        preview.request(request(&document, 3));
        assert!(preview.start().is_none());
        preview.complete(running.key, Err("stale failure".into()));
        assert!(preview.error().is_none());
        assert_eq!(preview.start().unwrap().key.render.accepted_revision, 3);
    }

    #[test]
    fn diagram_preview_drops_results_from_replaced_documents() {
        let mut preview = Preview::default();
        preview.request(request(&RenderDocumentIdentity::fresh(), 0));
        let running = preview.start().unwrap();
        preview.clear(true);
        let replacement = request(&RenderDocumentIdentity::fresh(), 0);
        let key = replacement.key.clone();
        preview.request(replacement);
        preview.complete(running.key, Err("retired failure".into()));
        assert!(preview.error().is_none());
        let next = preview.start().unwrap();
        assert_eq!(next.key, key);
        preview.complete(next.key, Err("current failure".into()));
        assert_eq!(preview.error(), Some("current failure"));
    }

    #[test]
    fn diagram_preview_exports_only_the_exact_accepted_generic_render() {
        let document = RenderDocumentIdentity::fresh();
        let mut initial = request(&document, 1);
        initial.input = PreviewInput::Source("timeline\n    title ExactAccepted\n    2025 : Planning\n".into());
        let initial_key = initial.key.clone();
        let mut preview = Preview::default();
        preview.request(initial);
        assert!(preview.accepted_image(&initial_key).is_none());
        let running = preview.start().unwrap();
        let output = running.render();
        preview.complete(running.key, output);
        let rendered = preview.accepted_image(&initial_key).unwrap().unwrap();
        assert!(rendered.svg.contains("ExactAccepted"));
        let wrong_document = request(&RenderDocumentIdentity::fresh(), 1).key;
        assert!(preview.accepted_image(&wrong_document).is_none());
        let mut wrong_size = initial_key.clone();
        wrong_size.size = RasterSize::new(320, 240).unwrap();
        assert!(preview.accepted_image(&wrong_size).is_none());
        let replacement = request(&document, 2);
        let replacement_key = replacement.key.clone();
        preview.request(replacement);
        assert!(preview.accepted_image(&initial_key).is_none());
        assert!(preview.accepted_image(&replacement_key).is_none());
        let running = preview.start().unwrap();
        preview.complete(running.key, Err("Current export render failed".into()));
        assert!(preview.accepted_image(&replacement_key).is_none());
        assert!(rendered.svg.contains("ExactAccepted"));
    }

    #[test]
    fn diagram_preview_uses_retained_graph_positions_and_marks_reopened_last_good_stale() {
        let identity = RenderDocumentIdentity::fresh();
        let mut session = DiagramSession::new();
        session.replace_source("flowchart TD\nA[\"Alpha\"] --> B[\"Beta\"]\n").unwrap();
        let source = format_mermaid(session.current_graph().unwrap()).unwrap();
        session.replace_source(&source).unwrap();
        let request_session = |session: &DiagramSession| {
            Request::from_session(request(&identity, session.revision()).key, session).unwrap()
        };
        let initial = request_session(&session);
        assert!(matches!(&initial.input, PreviewInput::Structural { stale: None, .. }));
        let previous = initial.render().unwrap().display.image;
        let id = session.current_graph().unwrap().nodes[0].id.clone();
        assert!(session.apply_transaction(&[GraphOperation::MoveNodes {
            positions: vec![NodePosition { id, position: Position::new(240., -110.).unwrap() }],
        }]).unwrap());
        assert_eq!(session.draft(), source);
        let moved = request_session(&session).render().unwrap().display.image;
        assert_ne!(moved.as_bytes(0).unwrap(), previous.as_bytes(0).unwrap());

        let mut still_visible = Preview::default();
        let accepted = request_session(&session);
        let accepted_key = accepted.key.clone();
        still_visible.request(accepted);
        let render = still_visible.start().unwrap();
        let image = render.render();
        still_visible.complete(render.key, image);
        let lifecycle = still_visible.lifecycle();
        session.replace_source("flowchart TD\nA --> [\n").unwrap();
        let stale = request_session(&session);
        still_visible.request(request_session(&session));
        assert_ne!(still_visible.lifecycle(), lifecycle);
        assert_eq!(still_visible.structural_view().unwrap().0, &accepted_key);
        assert!(still_visible.frame().unwrap().1);
        let stale_key = stale.key.clone();
        let mut reopened = Preview::default();
        reopened.request(stale);
        let pending = reopened.start().unwrap();
        let result = pending.render();
        reopened.complete(pending.key, result);
        let (frame, stale) = reopened.frame().unwrap();
        assert!(stale);
        assert!(reopened.error().is_some());
        assert!(reopened.accepted_image(&stale_key).is_none());
        assert_eq!(frame.image.as_bytes(0).unwrap(), moved.as_bytes(0).unwrap());
    }

    #[::core::prelude::v1::test]
    fn structure_list_graph_tracks_the_displayed_frame_while_a_new_render_is_pending() {
        let identity = RenderDocumentIdentity::fresh();
        let mut session = DiagramSession::new();
        session.replace_source("flowchart TD\nA[\"First\"] --> B\n").unwrap();
        let first = session.current_graph().unwrap().clone();
        let mut preview = Preview::default();
        preview.request(Request::from_session(request(&identity, session.revision()).key, &session).unwrap());
        let running = preview.start().unwrap();
        let result = running.render();
        preview.complete(running.key, result);
        assert_eq!(preview.structural_graph(), Some(&first));

        session.replace_source("flowchart TD\nC[\"Second\"] --> D\n").unwrap();
        let second = session.current_graph().unwrap().clone();
        assert_ne!(first, second);
        preview.request(Request::from_session(request(&identity, session.revision()).key, &session).unwrap());
        assert_eq!(preview.structural_graph(), Some(&first));
        let running = preview.start().unwrap();
        let result = running.render();
        preview.complete(running.key, result);
        assert_eq!(preview.structural_graph(), Some(&second));
    }
}
