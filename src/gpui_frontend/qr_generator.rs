//! Retained GPUI QR Generator workflow.
//!
//! The shared QR engine owns encoding and rasterization. This module owns the
//! retained editor, per-invocation preview cache, and checked effect requests.

use super::*;
use floating_workspace::{
    FittedFloatingRect, FloatingWindowKey, MountIdentity, PointerCapturePayload,
};
use gpui_kit::base::Selectable as _;
use gpui_kit::base::input;
use gpui_kit::{RenderImage, component::ActiveTheme as _, img};
use multi_launcher::qr::{self, QrErrorCorrection, QrGenerationError, QrPayloadMetadata};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[path = "qr_generator/clipboard.rs"]
mod clipboard;
mod host;
mod jump;

pub(super) const TITLE: &str = "QR Generator";
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.0,
    height: 700.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.0,
    height: 420.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: multi_launcher::settings::utility_dialog_sizes::MAX_DIMENSION,
    height: multi_launcher::settings::utility_dialog_sizes::MAX_DIMENSION,
};
pub(super) const FLOATING_KEY: FloatingWindowKey = FloatingWindowKey::QrGenerator;
pub(super) const INITIAL_POSITION: (f32, f32) = (16., 16.);

pub(super) fn fit_frame(requested: floating_workspace::FloatingRect, client: AppliedWindowSize) -> FittedFloatingRect {
    FittedFloatingRect::fit_capped(requested, frame_maximum(client), client)
}

pub(super) fn frame_maximum(client: AppliedWindowSize) -> AppliedWindowSize {
    AppliedWindowSize {
        width: (client.width - 24.).max(1.),
        height: (client.height - 48.).max(1.),
    }
}

const TEXT_ROWS: usize = 5;
const PREVIEW_MAX_SIDE: f32 = 400.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct QrRenderKey {
    invocation: u64,
    revision: u64,
    correction: QrErrorCorrection,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QrPreviewStatus {
    Empty,
    Ready,
    GenerationFailed(QrGenerationError),
    DisplayFailed,
}

enum QrPreviewOutput {
    Empty,
    Ready {
        raster: Arc<image::RgbaImage>,
        image: Arc<RenderImage>,
    },
    GenerationFailed(QrGenerationError),
    DisplayFailed,
}

struct QrPreviewSnapshot {
    key: QrRenderKey,
    source: String,
    metadata: QrPayloadMetadata,
    output: QrPreviewOutput,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct QrRenderReceipt {
    pub mount: MountIdentity,
    pub invocation: u64,
    pub revision: u64,
    pub status: QrPreviewStatus,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct Invocation {
    mount: MountIdentity,
    serial: u64,
}

impl Invocation {
    fn matches(self, current: MountIdentity, serial: u64) -> bool {
        self.mount == current && self.serial == serial
    }
}

impl QrPreviewSnapshot {
    fn status(&self) -> QrPreviewStatus {
        match &self.output {
            QrPreviewOutput::Empty => QrPreviewStatus::Empty,
            QrPreviewOutput::Ready { .. } => QrPreviewStatus::Ready,
            QrPreviewOutput::GenerationFailed(error) => QrPreviewStatus::GenerationFailed(*error),
            QrPreviewOutput::DisplayFailed => QrPreviewStatus::DisplayFailed,
        }
    }

    fn raster(&self) -> Option<Arc<image::RgbaImage>> {
        match &self.output {
            QrPreviewOutput::Ready { raster, .. } => Some(Arc::clone(raster)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QrPreviewRefresh {
    Current(QrPreviewStatus),
    Rendered(QrPreviewStatus),
}

#[derive(Default)]
struct QrPreviewCache {
    snapshot: Option<QrPreviewSnapshot>,
    dirty: bool,
    #[cfg(test)]
    render_count: u64,
}

pub(super) fn current_provider_payload(query: &str, action: &Action) -> Option<Option<String>> {
    let expected =
        multi_launcher::plugin::Plugin::search(&multi_launcher::plugins::qr::QrPlugin, query);
    (expected.len() == 1 && expected.first() == Some(action) && action.action == "qr:open")
        .then(|| action.args.clone())
}

pub(super) fn save_scope_is_current(
    expected_mount: MountIdentity,
    active_mount: Option<MountIdentity>,
    focused_window: Option<FloatingWindowKey>,
    qr_view_owns_focus: bool,
    modal_is_clear: bool,
    external_owner_is_current: bool,
) -> bool {
    active_mount == Some(expected_mount)
        && focused_window == Some(FLOATING_KEY)
        && qr_view_owns_focus
        && modal_is_clear
        && external_owner_is_current
}

impl QrPreviewCache {
    fn invalidate(&mut self) {
        self.dirty = true;
        self.snapshot = None;
    }

    fn current_for(&self, key: QrRenderKey) -> Option<&QrPreviewSnapshot> {
        self.snapshot
            .as_ref()
            .filter(|snapshot| snapshot.key == key)
    }

    fn render(&mut self, key: QrRenderKey, source: &str) -> QrPreviewRefresh {
        if !self.dirty
            && let Some(snapshot) = self.current_for(key)
        {
            return QrPreviewRefresh::Current(snapshot.status());
        }

        let metadata = QrPayloadMetadata::from_source(source);
        let output = if source.is_empty() {
            QrPreviewOutput::Empty
        } else {
            match qr::generate(source, key.correction) {
                Ok(generated) => {
                    let raster = Arc::new(generated.to_rgba_image());
                    match screenshot_editor::bgra_for_render_image(&raster) {
                        Some(pixels) => QrPreviewOutput::Ready {
                            raster,
                            image: Arc::new(RenderImage::new(vec![image_025::Frame::new(pixels)])),
                        },
                        None => QrPreviewOutput::DisplayFailed,
                    }
                }
                Err(error) => QrPreviewOutput::GenerationFailed(error),
            }
        };
        #[cfg(test)]
        {
            self.render_count = self.render_count.wrapping_add(1);
        }
        self.dirty = false;
        let status = match &output {
            QrPreviewOutput::Empty => QrPreviewStatus::Empty,
            QrPreviewOutput::Ready { .. } => QrPreviewStatus::Ready,
            QrPreviewOutput::GenerationFailed(error) => QrPreviewStatus::GenerationFailed(*error),
            QrPreviewOutput::DisplayFailed => QrPreviewStatus::DisplayFailed,
        };
        self.snapshot = Some(QrPreviewSnapshot {
            key,
            source: source.to_owned(),
            metadata,
            output,
        });
        QrPreviewRefresh::Rendered(status)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct QrEffectIdentity {
    mount: MountIdentity,
    invocation: u64,
    revision: u64,
}

#[derive(Clone)]
pub(super) struct QrPngSaveReceipt {
    identity: QrEffectIdentity,
    sequence: u64,
    authority: Arc<AtomicBool>,
    picker_claimed: Arc<AtomicBool>,
    settled: Arc<AtomicBool>,
}

impl QrPngSaveReceipt {
    fn new(identity: QrEffectIdentity, sequence: u64) -> Self {
        Self {
            identity,
            sequence,
            authority: Arc::new(AtomicBool::new(true)),
            picker_claimed: Arc::new(AtomicBool::new(false)),
            settled: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(super) fn mount(&self) -> MountIdentity {
        self.identity.mount
    }

    fn same_operation(&self, other: &Self) -> bool {
        self.identity == other.identity
            && self.sequence == other.sequence
            && Arc::ptr_eq(&self.authority, &other.authority)
            && Arc::ptr_eq(&self.picker_claimed, &other.picker_claimed)
            && Arc::ptr_eq(&self.settled, &other.settled)
    }

    pub(super) fn is_authorized(&self) -> bool {
        self.authority.load(Ordering::Acquire)
    }

    pub(super) fn claim_picker(&self) -> bool {
        self.picker_claimed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn claim_settlement(&self) -> bool {
        self.settled
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn revoke(&self) {
        self.authority.store(false, Ordering::Release);
    }
}

#[derive(Clone)]
pub(super) struct QrPngSaveRequest {
    receipt: QrPngSaveReceipt,
    raster: Arc<image::RgbaImage>,
}

impl QrPngSaveRequest {
    pub(super) fn receipt(&self) -> &QrPngSaveReceipt {
        &self.receipt
    }

    pub(super) fn publish(
        &self,
        selected_path: Option<&Path>,
        owner_is_current: impl FnOnce(&QrPngSaveReceipt) -> bool,
    ) -> Result<QrPngPublishOutcome, QrPngPublishError> {
        if !self.receipt.claim_settlement() {
            return Err(QrPngPublishError::Stale);
        }
        let Some(path) = selected_path else {
            return Ok(QrPngPublishOutcome::Cancelled);
        };
        if !self.receipt.is_authorized() || !owner_is_current(&self.receipt) {
            return Err(QrPngPublishError::Stale);
        }
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        {
            return Err(QrPngPublishError::InvalidPath);
        }
        self.raster
            .save_with_format(path, image::ImageFormat::Png)
            .map_err(|_| QrPngPublishError::WriteFailed)?;
        Ok(QrPngPublishOutcome::Saved)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QrPngPublishOutcome {
    Saved,
    Cancelled,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum QrPngPublishError {
    Stale,
    InvalidPath,
    WriteFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum QrFeedback {
    Saved,
    SavePath,
    SaveFailed,
    Pasted,
    CopiedText,
    CopiedQr,
    ClipboardFailed,
}

impl QrFeedback {
    fn is_error(self) -> bool {
        matches!(self, Self::SavePath | Self::SaveFailed | Self::ClipboardFailed)
    }

    fn message(self) -> &'static str {
        match self {
            Self::Saved => "Saved QR PNG",
            Self::SavePath => "Choose a filename ending in .png.",
            Self::SaveFailed => "Could not save QR PNG. Check the destination and try again.",
            Self::Pasted => "Pasted clipboard text",
            Self::CopiedText => "Copied text to clipboard",
            Self::CopiedQr => "Copied QR image to clipboard",
            Self::ClipboardFailed => "Clipboard operation failed. Try again.",
        }
    }
}

pub(super) struct QrGeneratorView {
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    pub(super) host: WindowId,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    editor_transfer: Option<host::EditorTransfer>,
    host_error: Option<String>,
    open: bool,
    mount_owner: utility_mount::MountOwner,
    mount_receipt: utility_mount::MountReceipt,
    pub(super) mount: MountIdentity,
    invocation: u64,
    revision: u64,
    next_save_sequence: u64,
    pending_save: Option<QrPngSaveReceipt>,
    clipboard_operation: Option<Arc<AtomicBool>>,
    clipboard_focus_guard: Option<Subscription>,
    clipboard_editor_guard: Option<Subscription>,
    clipboard_activation_guard: Option<Subscription>,
    clipboard_workspace_guard: Option<Subscription>,
    editor: Entity<TextareaState>,
    _editor_subscription: Subscription,
    preview: QrPreviewCache,
    correction: QrErrorCorrection,
    advanced_open: bool,
    jump: Option<jump::Panel>,
    feedback: Option<QrFeedback>,
    focus: FocusHandle,
    pub(super) resize_focus: FocusHandle,
}

impl QrGeneratorView {
    pub(super) fn new(
        initial_text: Option<&str>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount_receipt = mount_owner.attach();
        let mount = mount_identity(&mount_receipt);
        let editor = new_editor(initial_text.unwrap_or_default(), window, cx);
        let editor_subscription = cx.subscribe(&editor, |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && view.open
                && view.mount_receipt.is_current()
                && input == view.editor
            {
                view.changed(cx);
            }
        });
        Self {
            root,
            admission,
            host: window.window_handle().window_id(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            transfer_source: None,
            editor_transfer: None,
            host_error: None,
            open: true,
            mount_owner,
            mount_receipt,
            mount,
            invocation: 1,
            revision: 1,
            next_save_sequence: 0,
            pending_save: None,
            clipboard_operation: None,
            clipboard_focus_guard: None,
            clipboard_editor_guard: None,
            clipboard_activation_guard: None,
            clipboard_workspace_guard: None,
            editor,
            _editor_subscription: editor_subscription,
            preview: QrPreviewCache {
                dirty: true,
                ..QrPreviewCache::default()
            },
            correction: QrErrorCorrection::default(),
            advanced_open: false,
            jump: None,
            feedback: None,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
        }
    }

    pub(super) fn reset_fresh(
        &mut self,
        initial_text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MountIdentity {
        self.revoke_save();
        self.jump = None;
        // An existing native shell owns a geometry subscription to this mount.
        // Reset its invocation without orphaning that subscription.
        if !self.popout {
            self.mount_receipt = self.mount_owner.attach();
        }
        self.host_error = None;
        self.host = window.window_handle().window_id();
        self.native = checked_native_window(window).ok().flatten();
        self.invocation = self.invocation.wrapping_add(1).max(1);
        self.mount = mount_identity(&self.mount_receipt);
        self.revision = 1;
        self.open = true;
        self.correction = QrErrorCorrection::default();
        self.advanced_open = false;
        self.feedback = None;
        self.preview.invalidate();
        self.replace_editor(initial_text.unwrap_or_default(), window, cx);
        self.focus_editor(window, cx);
        cx.notify();
        self.mount
    }

    fn replace_editor(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let editor = new_editor(text, window, cx);
        self._editor_subscription = cx.subscribe(&editor, |view, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && view.open
                && view.mount_receipt.is_current()
                && input == view.editor
            {
                view.changed(cx);
            }
        });
        self.editor = editor;
    }

    pub(super) fn is_current(&self, mount: MountIdentity) -> bool {
        self.open && self.mount == mount && self.mount_receipt.is_current()
    }

    fn accepts_action(&self, issued: Invocation, window: &Window) -> bool {
        !self.rehosting && self.is_current(issued.mount)
            && issued.matches(self.mount, self.invocation)
            && self.host == window.window_handle().window_id()
    }

    pub(super) fn save_is_current(&self, receipt: &QrPngSaveReceipt) -> bool {
        self.is_current(receipt.identity.mount)
            && self.invocation == receipt.identity.invocation
            && self.revision == receipt.identity.revision
            && receipt.is_authorized()
            && self
                .pending_save
                .as_ref()
                .is_some_and(|pending| pending.same_operation(receipt))
    }

    pub(super) fn render_is_current(&self, receipt: &QrRenderReceipt) -> bool {
        self.is_current(receipt.mount)
            && self.invocation == receipt.invocation
            && self.revision == receipt.revision
            && self
                .preview
                .current_for(self.current_key())
                .is_some_and(|preview| preview.status() == receipt.status)
    }

    pub(super) fn render_result(
        &mut self,
        mount: MountIdentity,
        cx: &App,
    ) -> Option<(QrPreviewRefresh, QrRenderReceipt)> {
        if !self.is_current(mount) {
            return None;
        }
        let refresh = self.ensure_preview(cx);
        let status = self.preview.current_for(self.current_key())?.status();
        Some((
            refresh,
            QrRenderReceipt {
                mount,
                invocation: self.invocation,
                revision: self.revision,
                status,
            },
        ))
    }

    pub(super) fn focus(&self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_current(mount) {
            self.focus_editor(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx)
                || self.editor.read(cx).focus_handle(cx).is_focused(window)
                || self.resize_focus.is_focused(window))
    }

    pub(super) fn finish_save(
        &mut self,
        request: &QrPngSaveRequest,
        result: Result<QrPngPublishOutcome, QrPngPublishError>,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.save_is_current(&request.receipt) {
            return false;
        }
        self.revoke_save();
        match result {
            Ok(QrPngPublishOutcome::Saved) => self.feedback = Some(QrFeedback::Saved),
            Ok(QrPngPublishOutcome::Cancelled) | Err(QrPngPublishError::Stale) => {}
            Err(QrPngPublishError::InvalidPath) => self.feedback = Some(QrFeedback::SavePath),
            Err(QrPngPublishError::WriteFailed) => self.feedback = Some(QrFeedback::SaveFailed),
        }
        cx.notify();
        true
    }

    pub(super) fn close(&mut self, mount: MountIdentity) -> bool {
        if !self.is_current(mount) {
            return false;
        }
        self.revoke_save();
        self.jump = None;
        self.mount_owner.retire();
        self.open = false;
        self.popout = false;
        self.rehosting = false;
        self.transfer_source = None;
        self.editor_transfer = None;
        self.preview.invalidate();
        self.feedback = None;
        true
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.advance_revision();
        self.preview.invalidate();
        self.feedback = None;
        cx.notify();
    }

    fn advance_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
        self.revoke_save();
    }

    fn revoke_save(&mut self) {
        if let Some(operation) = self.clipboard_operation.take() {
            operation.store(false, Ordering::Release);
        }
        self.clipboard_focus_guard = None;
        self.clipboard_editor_guard = None;
        self.clipboard_activation_guard = None;
        self.clipboard_workspace_guard = None;
        if let Some(receipt) = self.pending_save.take() {
            receipt.revoke();
        }
    }

    fn current_key(&self) -> QrRenderKey {
        QrRenderKey {
            invocation: self.invocation,
            revision: self.revision,
            correction: self.correction,
        }
    }

    fn ensure_preview(&mut self, cx: &App) -> QrPreviewRefresh {
        let source = self.editor.read(cx).value().to_string();
        self.preview.render(self.current_key(), &source)
    }

    fn begin_save(&mut self) -> Option<QrPngSaveRequest> {
        if !self.open || self.pending_save.is_some() {
            return None;
        }
        let key = self.current_key();
        let raster = self.preview.current_for(key)?.raster()?;
        self.next_save_sequence = self.next_save_sequence.wrapping_add(1).max(1);
        let receipt = QrPngSaveReceipt::new(
            QrEffectIdentity {
                mount: self.mount,
                invocation: self.invocation,
                revision: self.revision,
            },
            self.next_save_sequence,
        );
        self.pending_save = Some(receipt.clone());
        Some(QrPngSaveRequest { receipt, raster })
    }

    fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.read(cx).focus_handle(cx).focus(window, cx);
    }
}

impl Render for QrGeneratorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open || self.host != window.window_handle().window_id() {
            return Empty.into_any_element();
        }
        let mount = self.mount;
        let Some((_, render_receipt)) = self.render_result(mount, cx) else {
            return Empty.into_any_element();
        };
        let preview = self.preview.current_for(QrRenderKey {
            invocation: render_receipt.invocation,
            revision: render_receipt.revision,
            correction: self.correction,
        });
        if !self.render_is_current(&render_receipt) {
            return Empty.into_any_element();
        }
        let Some(preview) = preview else {
            return Empty.into_any_element();
        };
        let metadata = preview.metadata;
        let status = preview.status();
        let save_pending = self.pending_save.is_some();
        let correction = self.correction;
        let advanced = self.advanced_open;
        let feedback = self.feedback;
        let root = self.root.clone();
        let view_id = cx.entity_id();
        let editor = self.editor.clone();
        let editor_id = editor.entity_id();
        let preview_image = match &preview.output {
            QrPreviewOutput::Ready { image, .. } => Some(Arc::clone(image)),
            _ => None,
        };
        let preview_message = match status {
            QrPreviewStatus::Empty | QrPreviewStatus::GenerationFailed(QrGenerationError::EmptyPayload) =>
                Some("Enter or paste text to generate a QR code."),
            QrPreviewStatus::GenerationFailed(QrGenerationError::CapacityExceeded) => {
                Some("Text exceeds QR capacity. Shorten text or choose lower error correction.")
            }
            QrPreviewStatus::GenerationFailed(QrGenerationError::EncodingFailed)
            | QrPreviewStatus::DisplayFailed => {
                Some("Unable to generate QR. Edit the text and try again.")
            }
            QrPreviewStatus::Ready => None,
        };
        let issued = Invocation { mount, serial: self.invocation };
        let publisher = self.prepare_jump(window, cx);
        let panel = self.jump.as_ref();
        let save_png = cx.listener(move |view, _, window, cx| {
            if view.accepts_action(issued, window)
                && let Some(request) = view.begin_save()
            {
                let root = view.root.clone();
                let view_id = cx.entity_id();
                window.defer(cx, move |window, cx| {
                    let root_window = window.window_handle();
                    let _ = root.update(cx, |root, cx| {
                        root.begin_qr_png_picker(view_id, mount, request, root_window, window, cx)
                    });
                });
                cx.notify();
            }
        });
        let body = div()
            .id("qr-generator-body")
            .key_context("QrGeneratorPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .gap_2()
            .p_3()
            .overflow_y_scroll()
            .when(self.popout, |body| body.capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.accepts_action(issued, window) && !view.editor.read(cx).has_active_composition() {
                        let root = view.root.clone();
                        window.defer(cx, move |window, app| {
                            let _ = root.update(app, |root, cx| root.close_issued_qr(view_id, issued, window, cx));
                        });
                        cx.stop_propagation();
                    }
                },
            )))
            .child(jump::button(panel, Button::new("qr-generator-presentation").small()
                .label(if self.popout { "Dock" } else { "Pop Out" })
                .disabled(!self.ready_to_move(cx))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.accepts_action(issued, window) { view.request_rehost(window, cx); }
                })), "presentation", if self.popout { "Dock" } else { "Pop Out" }, cx))
            .children(self.host_error.clone().map(|error| Label::new(error).text_color(cx.theme().danger)))
            .child(Label::new("Text or URL"))
            .child(
                jump::source(panel, div().id("qr-generator-source-editor")
                    .capture_action(cx.listener(move |view, _: &input::Copy, window, cx| {
                        cx.stop_propagation();
                        if view.accepts_action(issued, window) && view.editor.entity_id() == editor_id {
                            view.start_clipboard(mount, clipboard::Action::CopySelection, window, cx);
                        }
                    }))
                    .capture_action(cx.listener(move |view, _: &input::Cut, window, cx| {
                        cx.stop_propagation();
                        if view.accepts_action(issued, window) && view.editor.entity_id() == editor_id {
                            view.start_clipboard(mount, clipboard::Action::CutSelection, window, cx);
                        }
                    }))
                    .capture_action(cx.listener(move |view, _: &input::Paste, window, cx| {
                        cx.stop_propagation();
                        if view.accepts_action(issued, window) && view.editor.entity_id() == editor_id {
                            view.start_clipboard(mount, clipboard::Action::PasteSelection, window, cx);
                        }
                    }))
                    .child(Textarea::new(&editor)
                        .readonly(self.rehosting)
                        .h(px(132.0))
                        .flex_shrink_0()
                        .w_full()
                        .min_w(px(0.0))
                        .aria_label("Text or URL")), cx),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        jump::button(panel, Button::new("qr-generator-paste")
                            .small()
                            .label("Paste")
                            .disabled(self.clipboard_operation.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.accepts_action(issued, window) {
                                    view.start_clipboard(mount, clipboard::Action::Paste, window, cx);
                                }
                            })), "paste", "Paste text", cx),
                    )
                    .child(
                        jump::button(panel, Button::new("qr-generator-copy-text")
                            .small()
                            .label("Copy Text")
                            .disabled(self.clipboard_operation.is_some() || metadata.character_count == 0)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.accepts_action(issued, window) {
                                    view.start_clipboard(mount, clipboard::Action::CopyText, window, cx);
                                }
                            })), "copy-text", "Copy text", cx),
                    ),
            )
            .child(Label::new(format!(
                "{} characters · {} UTF-8 bytes",
                metadata.character_count, metadata.utf8_byte_count
            )))
            .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(cx.theme().border))
            .child(
                jump::button(panel, Button::new("qr-generator-advanced")
                    .small()
                    .ghost()
                    .self_start()
                    .label(if advanced { "Advanced ▾" } else { "Advanced ▸" })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.accepts_action(issued, window) {
                            view.advanced_open = !view.advanced_open;
                            cx.notify();
                        }
                    })), "advanced", "Advanced", cx),
            )
            .when(advanced, |body| {
                body.child(
                    Label::new(
                        "Higher error correction improves recovery from damage, but reduces payload capacity.",
                    )
                    .w_full()
                    .min_w(px(0.0))
                    .whitespace_normal(),
                )
                .child(correction_selector(correction, issued, panel, cx))
            })
            .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(cx.theme().border))
            .child(
                div()
                    .id("qr-generator-preview")
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .w_full()
                    .min_w(px(0.0))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .when_some(preview_message, |preview, message| {
                        preview.child(
                            Label::new(message)
                                .id("qr-generator-preview-message")
                                .when(status != QrPreviewStatus::Empty, |label| label.text_color(cx.theme().danger))
                                .w_full()
                                .min_w(px(0.0))
                                .whitespace_normal(),
                        )
                    })
                    .when_some(preview_image, |preview, image| {
                        preview.child(
                            // Size the square before laying out the image. An explicit
                            // image width otherwise fixes its intrinsic height before
                            // the narrow host's width constraint is applied.
                            div()
                                .w_full()
                                .max_w(px(PREVIEW_MAX_SIDE))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .relative()
                                        .w_full()
                                        .aspect_square()
                                        .child(img(image).absolute().inset_0().size_full()),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        jump::button(panel, Button::new("qr-generator-copy-qr")
                            .label("Copy QR")
                            .disabled(status != QrPreviewStatus::Ready || self.clipboard_operation.is_some())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.accepts_action(issued, window) {
                                    view.start_clipboard(mount, clipboard::Action::CopyQr, window, cx);
                                }
                            })), "copy-qr", "Copy QR", cx),
                    )
                    .child(
                        jump::button(panel, Button::new("qr-generator-save-png")
                            .label(if save_pending { "Choosing…" } else { "Save PNG" })
                            .disabled(status != QrPreviewStatus::Ready || save_pending)
                            .on_click(save_png), "save-png", "Save PNG", cx),
                    ),
            )
            .child(div().w_full().h(px(1.0)).flex_shrink_0().bg(cx.theme().border))
            .children(feedback.map(|feedback| {
                Label::new(feedback.message())
                    .id("qr-generator-feedback")
                    .when(feedback.is_error(), |label| label.text_color(cx.theme().danger))
                    .w_full()
                    .min_w(px(0.0))
                    .whitespace_normal()
            }))
            .child(
                jump::button(panel, Button::new("qr-generator-close")
                    .label("Close")
                    .self_start()
                    .flex_shrink_0()
                    .on_click(move |_, window, app| {
                        let _ = root.update(app, |root, cx| {
                            root.close_issued_qr(view_id, issued, window, cx);
                        });
                    }), "close", "Close", cx),
            )
            .children(publisher);
        body.into_any_element()
    }
}

fn new_editor<T: 'static>(
    source: &str,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<TextareaState> {
    let editor = cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(TEXT_ROWS, TEXT_ROWS)
            .placeholder("Enter or paste text to generate a QR code.")
    });
    editor.update(cx, |editor, cx| {
        editor.set_value(source.to_owned(), window, cx)
    });
    editor
}

fn mount_identity(receipt: &utility_mount::MountReceipt) -> MountIdentity {
    MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

fn correction_selector(
    selected: QrErrorCorrection,
    issued: Invocation,
    panel: Option<&jump::Panel>,
    cx: &mut Context<QrGeneratorView>,
) -> impl IntoElement {
    let mut row = div().flex().flex_wrap().gap_1();
    for level in [
        QrErrorCorrection::Low,
        QrErrorCorrection::Medium,
        QrErrorCorrection::Quartile,
        QrErrorCorrection::High,
    ] {
        row = row.child(
            jump::button(panel, Button::new(format!("qr-generator-correction-{level:?}"))
                .small()
                .label(level.label())
                .selected(selected == level)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.accepts_action(issued, window) && view.correction != level {
                        view.correction = level;
                        view.advance_revision();
                        view.preview.invalidate();
                        view.feedback = None;
                        cx.notify();
                    }
                })), &format!("correction/{level:?}"), &format!("Error correction {}", level.label()), cx),
        );
    }
    row
}

pub(super) fn render_frame(
    view: &Entity<QrGeneratorView>,
    key: FloatingWindowKey,
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    workspace_origin: Point<Pixels>,
    movement: PointerCapturePayload,
    resize: PointerCapturePayload,
    focused: bool,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
    cx: &mut Context<RootWindow>,
) -> Option<AnyElement> {
    let state = view.read(cx);
    if !state.is_attached(mount) {
        return None;
    }
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let view_id = view.entity_id();
    let title_drag = div()
        .id("qr-generator-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(TITLE)
                .id("qr-generator-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted.drag_visible_size(), cx,
        ))
        .child(
            Button::new("qr-generator-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label("Close QR Generator")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_qr_generator(view_id, mount, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("qr-generator-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize QR Generator")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("QrGeneratorWindow")
        .child(Label::new("↘"))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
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
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "qr-generator-frame".into(),
            TITLE,
            fitted.relative_to(workspace_origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("QrGeneratorPane")
        .capture_action(cx.listener({
            let view = view.clone();
            move |root, _: &gpui_kit::base::input::Escape, window, cx| {
                if focus.contains_focused(window, cx)
                    && root.floating_workspace_mount_is_current(key, mount, cx)
                {
                    root.close_qr_generator(view.entity_id(), mount, window, cx);
                    cx.stop_propagation();
                }
            }
        }))
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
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
    fn qr_feedback_distinguishes_failed_operations_from_success() {
        use super::QrFeedback::*;
        for feedback in [SavePath, SaveFailed, ClipboardFailed] {
            assert!(feedback.is_error());
        }
        for feedback in [Saved, Pasted, CopiedText, CopiedQr] {
            assert!(!feedback.is_error());
        }
    }

    use super::{
        QrEffectIdentity, QrPngPublishError, QrPngPublishOutcome, QrPngSaveReceipt,
        QrPngSaveRequest, QrPreviewCache, QrPreviewRefresh, QrPreviewStatus, QrRenderKey,
        save_receipt_is_current,
    };
    use crate::gpui_frontend::floating_workspace::MountIdentity;
    use multi_launcher::qr::QrErrorCorrection;
    use std::{fs, sync::Arc};

    fn key(invocation: u64, revision: u64, correction: QrErrorCorrection) -> QrRenderKey {
        QrRenderKey {
            invocation,
            revision,
            correction,
        }
    }

    fn mount(generation: u64, session_epoch: u64) -> MountIdentity {
        MountIdentity {
            generation,
            session_epoch,
        }
    }

    fn save_request(identity: QrEffectIdentity) -> QrPngSaveRequest {
        let generated = multi_launcher::qr::generate("β", QrErrorCorrection::Medium)
            .expect("short fixture payload fits");
        QrPngSaveRequest {
            receipt: QrPngSaveReceipt::new(identity, 1),
            raster: Arc::new(generated.to_rgba_image()),
        }
    }

    #[test]
    fn preview_is_cached_per_invocation_and_stale_rasters_are_not_current() {
        let mut cache = QrPreviewCache {
            dirty: true,
            ..QrPreviewCache::default()
        };
        let first = key(1, 1, QrErrorCorrection::Medium);
        assert_eq!(
            cache.render(first, "  β\n"),
            QrPreviewRefresh::Rendered(QrPreviewStatus::Ready)
        );
        let first_raster = cache
            .current_for(first)
            .and_then(|snapshot| snapshot.raster())
            .expect("successful generation retains its raster");
        assert_eq!(
            cache.current_for(first).unwrap().metadata,
            multi_launcher::qr::QrPayloadMetadata::from_source("  β\n")
        );
        assert_eq!(
            cache.current_for(first).unwrap().metadata.character_count,
            4
        );
        assert_eq!(
            cache.current_for(first).unwrap().metadata.utf8_byte_count,
            5
        );
        assert_eq!(
            cache.render(first, "  β\n"),
            QrPreviewRefresh::Current(QrPreviewStatus::Ready)
        );
        assert!(Arc::ptr_eq(
            &first_raster,
            &cache
                .current_for(first)
                .and_then(|snapshot| snapshot.raster())
                .expect("cached raster remains available")
        ));
        assert!(
            cache
                .current_for(key(2, 1, QrErrorCorrection::Medium))
                .is_none()
        );

        let failed = key(1, 2, QrErrorCorrection::High);
        cache.invalidate();
        assert_eq!(
            cache.render(failed, &"x".repeat(10_000)),
            QrPreviewRefresh::Rendered(QrPreviewStatus::GenerationFailed(
                multi_launcher::qr::QrGenerationError::CapacityExceeded
            ))
        );
        assert!(cache.current_for(failed).unwrap().raster().is_none());
        assert!(cache.current_for(first).is_none());

        let recovered = key(1, 3, QrErrorCorrection::Medium);
        cache.invalidate();
        assert_eq!(
            cache.render(recovered, "recovered"),
            QrPreviewRefresh::Rendered(QrPreviewStatus::Ready)
        );
        assert!(cache.current_for(recovered).unwrap().raster().is_some());
        assert_eq!(cache.render_count, 3);
    }

    #[test]
    fn png_save_receipt_is_bound_to_the_pending_invocation_and_revision() {
        let identity = QrEffectIdentity {
            mount: mount(3, 9),
            invocation: 4,
            revision: 12,
        };
        let request = save_request(identity);
        assert!(save_receipt_is_current(
            identity,
            Some(request.receipt()),
            request.receipt()
        ));
        assert!(!save_receipt_is_current(
            QrEffectIdentity {
                revision: 13,
                ..identity
            },
            Some(request.receipt()),
            request.receipt()
        ));
        assert!(!save_receipt_is_current(
            QrEffectIdentity {
                invocation: 5,
                ..identity
            },
            Some(request.receipt()),
            request.receipt()
        ));
        assert!(!save_receipt_is_current(
            QrEffectIdentity {
                mount: mount(4, 9),
                ..identity
            },
            Some(request.receipt()),
            request.receipt()
        ));
        request.receipt.revoke();
        assert!(!save_receipt_is_current(
            identity,
            Some(request.receipt()),
            request.receipt()
        ));
    }

    #[test]
    fn canceled_stale_and_invalid_png_requests_do_not_write() {
        let identity = QrEffectIdentity {
            mount: mount(5, 11),
            invocation: 2,
            revision: 7,
        };
        let request = save_request(identity);
        let temp = tempfile::tempdir().expect("temporary output directory");
        let canceled = temp.path().join("cancelled.png");
        assert_eq!(
            request.publish(None, |_| panic!("canceling the picker has no owner check")),
            Ok(QrPngPublishOutcome::Cancelled)
        );
        assert!(!canceled.exists());

        let stale = temp.path().join("stale.png");
        let stale_request = save_request(identity);
        assert_eq!(
            stale_request.publish(Some(&stale), |_| false),
            Err(QrPngPublishError::Stale)
        );
        assert!(!stale.exists());

        let invalid = temp.path().join("selected.jpg");
        let invalid_request = save_request(identity);
        assert_eq!(
            invalid_request.publish(Some(&invalid), |_| true),
            Err(QrPngPublishError::InvalidPath)
        );
        assert!(!invalid.exists());
    }

    #[test]
    fn qr_transfer_retires_png_picker_and_preserves_cached_high_correction_raster() {
        let owner = super::utility_mount::MountOwner::default();
        let attached = owner.attach();
        let key = key(3, 7, QrErrorCorrection::High);
        let mut preview = QrPreviewCache::default();
        let text = "β\n  retained";
        preview.render(key, text);
        let raster = preview.current_for(key).unwrap().raster().unwrap();
        let original = QrEffectIdentity {
            mount: super::mount_identity(&attached),
            invocation: key.invocation,
            revision: key.revision,
        };
        let request = QrPngSaveRequest {
            receipt: QrPngSaveReceipt::new(original, 1),
            raster: raster.clone(),
        };
        assert!(request.receipt().claim_picker());
        let popup = owner.attach();
        let current = QrEffectIdentity { mount: super::mount_identity(&popup), ..original };
        assert!(!attached.is_current());
        assert!(!save_receipt_is_current(current, Some(request.receipt()), request.receipt()));
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("obsolete.png");
        assert_eq!(request.publish(Some(&output), |receipt|
            save_receipt_is_current(current, Some(receipt), receipt)), Err(QrPngPublishError::Stale));
        assert!(!output.exists());
        preview.render(key, text);
        assert!(Arc::ptr_eq(&raster, &preview.current_for(key).unwrap().raster().unwrap()));
        let docked = owner.attach();
        assert!(!popup.is_current() && docked.is_current());
        assert_ne!(super::mount_identity(&docked), original.mount);
    }

    #[test]
    fn picker_and_settled_publish_are_one_shot_across_cloned_receipts() {
        let identity = QrEffectIdentity {
            mount: mount(8, 14),
            invocation: 7,
            revision: 16,
        };
        let request = save_request(identity);
        let duplicate = request.clone();
        assert!(request.receipt().claim_picker());
        assert!(!duplicate.receipt().claim_picker());

        let temp = tempfile::tempdir().expect("temporary output directory");
        let selected = temp.path().join("selected.png");
        let duplicate_selection = temp.path().join("duplicate.png");
        assert_eq!(
            request.publish(Some(&selected), |_| true),
            Ok(QrPngPublishOutcome::Saved)
        );
        assert_eq!(
            duplicate.publish(Some(&duplicate_selection), |_| true),
            Err(QrPngPublishError::Stale)
        );
        assert_eq!(
            duplicate.publish(None, |_| panic!("settled cancellation has no owner check")),
            Err(QrPngPublishError::Stale)
        );
        assert!(selected.exists());
        assert!(!duplicate_selection.exists());
    }

    #[test]
    fn accepted_png_uses_the_exact_uppercase_png_path_and_raster() {
        let identity = QrEffectIdentity {
            mount: mount(6, 12),
            invocation: 3,
            revision: 8,
        };
        let request = save_request(identity);
        let temp = tempfile::tempdir().expect("temporary output directory");
        let path = temp.path().join("exact-output.PNG");
        assert_eq!(
            request.publish(Some(&path), |receipt| {
                save_receipt_is_current(identity, Some(receipt), receipt)
            }),
            Ok(QrPngPublishOutcome::Saved)
        );
        let bytes = fs::read(&path).expect("PNG saved at the selected path");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        let decoded = image::load_from_memory(&bytes)
            .expect("saved bytes decode as an image")
            .to_rgba8();
        assert_eq!(decoded, *request.raster);
    }

    #[test]
    fn replacing_the_pending_save_revokes_the_previous_receipt() {
        let identity = QrEffectIdentity {
            mount: mount(7, 13),
            invocation: 6,
            revision: 15,
        };
        let first = QrPngSaveReceipt::new(identity, 1);
        let replacement = QrPngSaveReceipt::new(identity, 2);
        assert!(save_receipt_is_current(
            identity,
            Some(&replacement),
            &replacement
        ));
        assert!(!save_receipt_is_current(
            identity,
            Some(&replacement),
            &first
        ));
        first.revoke();
        replacement.revoke();
    }

    #[test]
    fn parented_picker_return_requires_the_same_mounted_qr_focus_and_clear_modal_lease() {
        let expected = mount(12, 21);
        let returned_to_qr = || {
            super::save_scope_is_current(
                expected,
                Some(expected),
                Some(super::FLOATING_KEY),
                true,
                true,
                true,
            )
        };
        assert!(returned_to_qr());

        assert!(!super::save_scope_is_current(
            expected,
            None,
            Some(super::FLOATING_KEY),
            true,
            true,
            true,
        ));
        assert!(!super::save_scope_is_current(
            expected,
            Some(mount(13, 21)),
            Some(super::FLOATING_KEY),
            true,
            true,
            true,
        ));
        assert!(!super::save_scope_is_current(
            expected,
            Some(expected),
            Some(super::FloatingWindowKey::CalculationPad),
            false,
            true,
            true,
        ));
        assert!(!super::save_scope_is_current(
            expected,
            Some(expected),
            Some(super::FLOATING_KEY),
            false,
            true,
            true,
        ));
        assert!(!super::save_scope_is_current(
            expected,
            Some(expected),
            Some(super::FLOATING_KEY),
            true,
            false,
            true,
        ));
        assert!(!super::save_scope_is_current(
            expected,
            Some(expected),
            Some(super::FLOATING_KEY),
            true,
            true,
            false,
        ));
    }

    #[test]
    fn qr_paint_offsets_only_the_frame_and_keeps_the_resize_grip_reachable() {
        use super::{AppliedWindowSize, DEFAULT_SIZE, FLOATING_KEY, INITIAL_POSITION, PreferredWindowSize, fit_frame};
        use super::floating_workspace::{FloatingWorkspace, PointerKind};
        let mut workspace = FloatingWorkspace::default();
        let current = mount(8, 10);
        let client = AppliedWindowSize { width: 1516., height: 937. };
        let saved = PreferredWindowSize { width: 1600., height: 1000. };
        workspace.mount_at_initial_position(FLOATING_KEY, current, Some(INITIAL_POSITION));
        workspace.seed_preferred_size(FLOATING_KEY, saved);
        let requested = workspace.fitted_rect(FLOATING_KEY, DEFAULT_SIZE, client).unwrap().requested;
        let frame = fit_frame(requested, client);
        let origin = gpui_kit::point(super::px(9.), super::px(137.));
        let paint = frame.relative_to(origin);
        assert_eq!(paint.requested, requested);
        assert_eq!((paint.fitted.x, paint.fitted.y), (7., -121.));
        assert_eq!((frame.fitted.x, frame.fitted.y), (16., 16.));
        let right = paint.fitted.x + f32::from(origin.x) + paint.fitted.width;
        let bottom = paint.fitted.y + f32::from(origin.y) + paint.fitted.height;
        assert!(right <= client.width && bottom <= client.height);
        let grip = workspace.reserve_capture(FLOATING_KEY, current, PointerKind::Resize).unwrap();
        assert!(workspace.begin_capture(grip, right, bottom, frame));
        assert_eq!(workspace.active_capture().unwrap().starting_size(), saved);
    }

    #[test]
    fn qr_fit_caps_the_client_once_and_preserves_size_across_viewports_and_reopen() {
        use super::{AppliedWindowSize, DEFAULT_SIZE, FLOATING_KEY, PreferredWindowSize, fit_frame};
        use super::floating_workspace::{FloatingWorkspace, PointerKind};
        let mut workspace = FloatingWorkspace::default();
        let saved = PreferredWindowSize { width: 1050., height: 850. };
        let first = mount(5, 6);
        workspace.mount(FLOATING_KEY, first);
        workspace.seed_preferred_size(FLOATING_KEY, saved);
        let grip = workspace.reserve_capture(FLOATING_KEY, first, PointerKind::Resize).unwrap();
        for (width, height, expected) in [
            (960., 720., (936., 672.)),
            (300., 360., (276., 312.)),
            (20., 44., (1., 1.)),
            (1516., 937., (1050., 850.)),
        ] {
            let client = AppliedWindowSize { width, height };
            let frame = workspace.fitted_rect(FLOATING_KEY, DEFAULT_SIZE, client).unwrap();
            let rect = fit_frame(frame.requested, client);
            assert_eq!((rect.fitted.width, rect.fitted.height), expected);
            assert_eq!((rect.requested.width, rect.requested.height), (saved.width, saved.height));
            let drag = rect.drag_visible_size().requested;
            assert_eq!((drag.width, drag.height), expected);
        }
        workspace.retire(FLOATING_KEY);
        workspace.mount(FLOATING_KEY, mount(6, 7));
        workspace.seed_preferred_size(FLOATING_KEY, saved);
        let client = AppliedWindowSize { width: 1516., height: 937. };
        let frame = workspace.fitted_rect(FLOATING_KEY, DEFAULT_SIZE, client).unwrap();
        assert!(!workspace.begin_capture(grip, 0., 0., frame));
        assert_eq!(workspace.preferred_size(FLOATING_KEY, DEFAULT_SIZE), saved);
        assert!(workspace.reset_preferred_size(FLOATING_KEY));
        assert_eq!(workspace.preferred_size(FLOATING_KEY, DEFAULT_SIZE), DEFAULT_SIZE);
    }

    #[test]
    fn closing_qr_restores_neighbor_focus_or_leaves_search_as_the_fallback() {
        let mut workspace = super::super::floating_workspace::FloatingWorkspace::default();
        let qr_mount = mount(14, 22);
        let neighbor_mount = mount(15, 23);
        let neighbor = super::FloatingWindowKey::CalculationPad;

        workspace.mount(super::FLOATING_KEY, qr_mount);
        workspace.mount(neighbor, neighbor_mount);
        workspace.raise(super::FLOATING_KEY);
        workspace.retire(super::FLOATING_KEY);
        assert_eq!(workspace.focused_window(), Some(neighbor));

        workspace.retire(neighbor);
        assert_eq!(workspace.focused_window(), None);
    }
}

#[cfg(test)]
fn save_receipt_is_current(
    current: QrEffectIdentity,
    pending: Option<&QrPngSaveReceipt>,
    requested: &QrPngSaveReceipt,
) -> bool {
    current == requested.identity
        && requested.is_authorized()
        && pending.is_some_and(|pending| pending.same_operation(requested))
}
