//! Coalesce bounded Markdown analysis across edits to a retained Studio.
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui_kit::RenderImage;
use multi_launcher::{markdown_studio::StudioLocalAssets, notes_markdown::MarkdownPreview};

const DEBOUNCE: Duration = Duration::from_millis(100);

pub(super) type Images = HashMap<String, Arc<RenderImage>>;

pub(super) struct Request {
    pub revision: u64,
    pub source: String,
    pub base: Option<PathBuf>,
    ready_at: Instant,
    wanted: Arc<AtomicU64>,
}

impl Request {
    pub(super) fn delay(&self) -> Duration {
        self.ready_at.saturating_duration_since(Instant::now())
    }

    pub(super) fn cancelled(&self) -> bool {
        self.wanted.load(Ordering::Acquire) != self.revision
    }

    pub(super) fn analyze(&self) -> (Images, Option<Arc<MarkdownPreview>>) {
        let cancelled = || self.cancelled();
        let images =
            StudioLocalAssets::decode_preview(self.base.as_deref(), &self.source, cancelled)
                .into_iter()
                .take_while(|_| !cancelled())
                .filter_map(|(destination, raster)| {
                    let mut pixels = raster.rgba.to_vec();
                    for pixel in pixels.chunks_exact_mut(4) {
                        pixel.swap(0, 2);
                    }
                    let pixels =
                        image_025::RgbaImage::from_raw(raster.width, raster.height, pixels)?;
                    let image = RenderImage::new(vec![image_025::Frame::new(pixels)]);
                    Some((destination, Arc::new(image)))
                })
                .collect();
        let fences = if cancelled() {
            None
        } else {
            MarkdownPreview::analyze(&self.source).ok().map(Arc::new)
        };
        (images, fences)
    }
}

#[derive(Default)]
pub(super) struct Queue {
    wanted: Arc<AtomicU64>,
    active: Option<u64>,
    pending: Option<Request>,
    closed: bool,
}

impl Queue {
    pub(super) fn request(&mut self, source: String, base: Option<PathBuf>) {
        if self.closed {
            return;
        }
        let revision = self.wanted.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.pending = Some(Request {
            revision,
            source,
            base,
            ready_at: Instant::now() + DEBOUNCE,
            wanted: self.wanted.clone(),
        });
    }

    pub(super) fn start(&mut self) -> Option<Request> {
        if self.active.is_some() {
            return None;
        }
        let request = self.pending.take()?;
        self.active = Some(request.revision);
        Some(request)
    }

    /// Release the worker slot even when a more recent request superseded it.
    pub(super) fn finish(&mut self, revision: u64) -> bool {
        if self.active != Some(revision) {
            return false;
        }
        self.active = None;
        !self.closed && self.wanted.load(Ordering::Acquire) == revision
    }

    pub(super) fn close(&mut self) {
        self.closed = true;
        self.wanted.fetch_add(1, Ordering::AcqRel);
        self.pending = None;
    }

    pub(super) fn reopen(&mut self) {
        self.closed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::Queue;
    use std::path::PathBuf;

    #[test]
    fn markdown_preview_coalesces_to_one_worker_and_latest_draft() {
        let mut queue = Queue::default();
        queue.request("first".into(), None);
        let first = queue.start().unwrap();
        assert!(!first.cancelled());
        queue.request("obsolete".into(), None);
        queue.request("latest".into(), Some(PathBuf::from("assets")));
        assert!(first.cancelled());
        assert!(queue.start().is_none());
        assert!(!queue.finish(first.revision));

        let latest = queue.start().unwrap();
        assert_eq!(latest.source, "latest");
        assert_eq!(latest.base, Some(PathBuf::from("assets")));
        assert!(!latest.cancelled());
        assert!(!queue.finish(first.revision));
        assert!(queue.start().is_none());
        assert!(queue.finish(latest.revision));
        assert!(queue.start().is_none());
    }

    #[test]
    fn markdown_preview_close_revokes_active_and_drops_pending_work() {
        let mut queue = Queue::default();
        queue.request("running".into(), None);
        let running = queue.start().unwrap();
        queue.request("pending".into(), None);
        queue.close();
        assert!(running.cancelled());
        assert!(!queue.finish(running.revision));
        queue.request("late refresh".into(), None);
        assert!(queue.start().is_none());
    }

    #[test]
    fn markdown_preview_reopen_keeps_old_worker_revoked() {
        let mut queue = Queue::default();
        queue.request("old draft".into(), None);
        let old = queue.start().unwrap();
        queue.close();
        queue.reopen();
        queue.request("retained draft".into(), None);
        assert!(old.cancelled());
        assert!(queue.start().is_none());
        assert!(!queue.finish(old.revision));
        let retained = queue.start().unwrap();
        assert_eq!(retained.source, "retained draft");
        assert!(queue.finish(retained.revision));
    }
}
