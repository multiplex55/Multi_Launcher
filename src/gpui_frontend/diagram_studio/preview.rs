//! Retained Mermaid previews. The engine owns parsing, rendering, and limits.
use std::sync::Arc;

use gpui_kit::RenderImage;
use multi_launcher::diagram::{RasterSize, RenderKey, render_mermaid_preview_with_options};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PreviewKey {
    pub render: RenderKey,
    pub size: RasterSize,
}

pub(super) struct Request {
    pub key: PreviewKey,
    pub source: String,
}

pub(super) struct Frame {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
}

impl Request {
    pub(super) fn render(&self) -> Result<Frame, String> {
        let output = render_mermaid_preview_with_options(
            &self.source,
            self.key.size,
            self.key.render.options,
        )
        .map_err(|error| error.to_string())?;
        let raster = output.raster;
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
}

/// Own one active render and a single replaceable pending request.
#[derive(Default)]
pub(super) struct Preview {
    wanted: Option<PreviewKey>,
    running: Option<PreviewKey>,
    pending: Option<Request>,
    shown: Option<(PreviewKey, Frame)>,
    error: Option<String>,
}

impl Preview {
    pub(super) fn clear(&mut self, replacing_document: bool) {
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

    pub(super) fn complete(&mut self, key: PreviewKey, result: Result<Frame, String>) {
        if self.running.as_ref() != Some(&key) {
            return;
        }
        self.running = None;
        if self.wanted.as_ref() != Some(&key) {
            return;
        }
        match result {
            Ok(frame) => self.shown = Some((key, frame)),
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn frame(&self) -> Option<(&Frame, bool)> {
        self.shown
            .as_ref()
            .map(|(key, frame)| (frame, self.wanted.as_ref() != Some(key)))
    }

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
    use multi_launcher::diagram::{RasterSize, RenderDocumentIdentity, RenderKey, RenderOptions};

    use super::{Preview, PreviewKey, Request};

    fn request(document: &RenderDocumentIdentity, revision: u64) -> Request {
        Request {
            key: PreviewKey {
                render: RenderKey::new(document.clone(), revision, RenderOptions::default()),
                size: RasterSize::new(640, 480).unwrap(),
            },
            source: "flowchart TD\n    A --> B".into(),
        }
    }

    #[test]
    fn diagram_preview_renders_a_flowchart_into_a_gpui_frame() {
        let request = request(&RenderDocumentIdentity::fresh(), 1);
        let frame = request.render().expect("render the tiny flowchart");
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
}
