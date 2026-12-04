//! GPUI presentation of the shared Markdown Studio document.
use super::note_editor::note_print::{
    PreviewHost, PreviewParent, PrintAssets, PrintDraft, PrintParent, PrintParentContext,
    PrintParentRead,
};
use super::*;
use gpui_kit::base::{
    Selectable,
    text::{MarkdownExtensions, TextView, TextViewState},
};
use multi_launcher::markdown_studio::{
    MarkdownDocument, MarkdownDocumentError, MarkdownSaveOutcome, MarkdownTransitionDecision,
    MarkdownTransitionOutcome, StudioLocalAssets,
};

mod floating;
pub(super) use floating::{
    DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE, MIN_SIZE, render_current_frame,
};

const KEY: &str = "markdown-studio";
pub(super) const CLOSE_REQUIRED: &str =
    "Save or close Markdown Studio before quitting or restarting Multi Launcher.";

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Edit,
    Preview,
    Split,
}

#[derive(Clone, Copy)]
enum FileAction {
    Open,
    Save,
    SaveAs,
    Resolve(MarkdownTransitionDecision),
    ResolveSaveAs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileOutcome {
    Cancelled,
    Changed,
    Saved,
    SaveAsRequired,
}

pub(super) struct Studio {
    pub(super) root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    mount_owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    document: Option<MarkdownDocument>,
    source: Entity<TextareaState>,
    preview: Entity<TextViewState>,
    preview_images: Arc<std::collections::HashMap<String, Arc<gpui_kit::RenderImage>>>,
    preview_image_revision: Arc<AtomicU64>,
    preview_image_task: Option<gpui::Task<()>>,
    print_preview: Option<PreviewHost>,
    print_revision: Arc<AtomicU64>,
    source_subscription: Subscription,
    mode: ViewMode,
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    preview_focus: FocusHandle,
    attached_width: f32,
    pub(super) message: Option<String>,
    pub(super) geometry_error: Option<String>,
}

impl Studio {
    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let source = cx.new(|cx| TextareaState::new(window, cx));
        let source_subscription = Self::observe_source(&source, cx);
        Self {
            root,
            host: window.window_handle(),
            native,
            admission,
            mount_owner,
            mount,
            document: Some(MarkdownDocument::new()),
            source,
            source_subscription,
            preview: cx.new(|cx| TextViewState::markdown("", cx)),
            preview_images: Arc::default(),
            preview_image_revision: Arc::new(AtomicU64::new(0)),
            preview_image_task: None,
            print_preview: None,
            print_revision: Arc::new(AtomicU64::new(0)),
            mode: ViewMode::Split,
            open: true,
            popout: false,
            rehosting: false,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            attached_width: DEFAULT_SIZE.width,
            message: None,
            geometry_error: None,
        }
    }

    fn observe_source(source: &Entity<TextareaState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(source, |studio, source, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && source.entity_id() == studio.source.entity_id()
            {
                studio.sync_source(cx);
            }
        })
    }

    fn sync_source(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(document) = &mut self.document else {
            return false;
        };
        if document.pending_transition().is_some() || !self.open {
            return self.open;
        }
        let source = self.source.read(cx).value();
        match document.replace_source(source.as_str()) {
            Ok(true) => {
                self.message = None;
                self.refresh_preview(cx);
                self.refresh_print_draft(cx);
                cx.notify();
                true
            }
            Ok(false) => true,
            Err(error) => {
                self.invalidate_print_parent(cx);
                self.message = Some(error.to_string());
                cx.notify();
                false
            }
        }
    }

    fn install_source(
        &mut self,
        keep_selection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.document.as_ref().and_then(MarkdownDocument::source) else {
            return;
        };
        if self.source.read(cx).value().as_str() != source {
            self.source.update(cx, |input, cx| {
                let selection = input.selected_range();
                input.set_value(source.to_owned(), window, cx);
                if keep_selection {
                    input.set_selected_range(selection, cx);
                }
            });
        }
        self.refresh_preview(cx);
        self.refresh_print_draft(cx);
        cx.notify();
    }

    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        let Some(document) = &self.document else {
            return;
        };
        let Some(source) = document.source() else {
            return;
        };
        self.preview
            .update(cx, |preview, cx| preview.set_text(source, cx));

        let revision = self.preview_image_revision.clone();
        let expected = revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.preview_images = Arc::default();
        self.preview_image_task = None;
        let Some(base) = document.path().and_then(std::path::Path::parent) else {
            return;
        };
        let base = base.to_owned();
        let source = source.to_owned();
        let background = cx.background_executor().clone();
        self.preview_image_task = Some(cx.spawn(async move |studio, cx| {
            background
                .timer(std::time::Duration::from_millis(100))
                .await;
            let images = background
                .spawn(async move {
                    let cancelled = || revision.load(Ordering::Acquire) != expected;
                    StudioLocalAssets::decode_preview(Some(&base), &source, cancelled)
                        .into_iter()
                        .take_while(|_| !cancelled())
                        .filter_map(|(destination, raster)| {
                            let mut pixels = raster.rgba.to_vec();
                            for pixel in pixels.chunks_exact_mut(4) {
                                pixel.swap(0, 2);
                            }
                            let pixels = image_025::RgbaImage::from_raw(
                                raster.width,
                                raster.height,
                                pixels,
                            )?;
                            let image =
                                gpui_kit::RenderImage::new(vec![image_025::Frame::new(pixels)]);
                            Some((destination, Arc::new(image)))
                        })
                        .collect()
                })
                .await;
            let _ = studio.update(cx, |studio, cx| {
                if studio.open && studio.preview_image_revision.load(Ordering::Acquire) == expected
                {
                    studio.preview_images = Arc::new(images);
                    cx.notify();
                }
            });
        }));
    }

    fn refresh_print_draft(&mut self, cx: &mut Context<Self>) {
        self.print_revision.fetch_add(1, Ordering::AcqRel);
        if let Some(host) = self.print_host()
            && let Some(draft) = self.print_draft(cx)
        {
            host.view
                .update(cx, |preview, cx| preview.replace_draft(draft, cx));
        }
    }

    fn invalidate_print_parent(&self, cx: &mut Context<Self>) {
        self.print_revision.fetch_add(1, Ordering::AcqRel);
        if let Some(host) = self.print_host() {
            host.view.update(cx, |preview, cx| {
                preview.invalidate_output();
                cx.notify();
            });
        }
    }

    fn open_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_owner_current(window, cx)
            && !self.busy()
            && !self.pending()
            && self.sync_source(cx)
        {
            self.open_shared_print_preview(window, cx);
        }
    }
    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_source(cx);
        let previous = self.source.read(cx);
        let value = previous.value();
        let selection = previous.selected_range();
        let reversed = previous.is_selection_reversed();
        self.source = cx.new(|cx| TextareaState::new(window, cx));
        self.source.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.set_selected_range_with_direction(selection, reversed, cx);
        });
        self.source_subscription = Self::observe_source(&self.source, cx);
        self.host = host;
        self.native = native;
        self.mount = self.mount_owner.attach();
        self.invalidate_print_parent(cx);
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.host.window_id() == id && self.mount.is_current()
    }

    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted(window.window_handle().window_id(), self.popout) {
            if self.mode == ViewMode::Preview {
                self.preview_focus.focus(window, cx);
            } else {
                self.source.focus_handle(cx).focus(window, cx);
            }
        }
    }

    fn input_owner_current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && !self.rehosting
            && !self.admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && checked_native_window(window).ok().flatten() == self.native
            && self
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    root.read(cx).floating_workspace.focused_window() == Some(FLOATING_KEY)
                }))
    }

    pub(super) fn accepts_dock(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> bool {
        self.rehosting && self.mount.matches(receipt) && self.mounted(window, false)
    }

    pub(super) fn busy(&self) -> bool {
        self.document.is_none() || self.rehosting
    }

    fn request_rehost(&mut self, target: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.rehost(target, self.input_owner_current(window, cx), cx);
    }

    fn rehost(&mut self, target: bool, authorized: bool, cx: &mut Context<Self>) {
        if !authorized || self.busy() || self.popout == target || self.pending() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let source = self.source.read(cx);
        if source.preflight_transfer_to(source).is_err() {
            self.message = Some("Finish editing the source before moving Markdown Studio.".into());
            cx.notify();
            return;
        }
        let visibility_revision = root
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision,
        });
        if !self.sync_source(cx) {
            return;
        }
        self.rehosting = true;
        self.invalidate_print_parent(cx);
        let mount = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_markdown_studio_rehost(target, gesture, mount, cx)
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn pending(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.pending_transition().is_some())
    }

    fn blocks_root_close(&self, cx: &App) -> bool {
        self.open
            && (self.busy()
                || self.document.as_ref().is_some_and(|document| {
                    document.is_dirty()
                        || document
                            .source()
                            .is_some_and(|source| source != self.source.read(cx).value().as_str())
                }))
    }

    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.close_print_preview(cx);
        self.mount_owner.retire();
        self.preview_image_revision.fetch_add(1, Ordering::AcqRel);
        self.preview_image_task = None;
        self.preview_images = Arc::default();
        self.open = false;
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_owner_current(window, cx) && self.request_close(cx) {
            self.finish_close(window, cx);
        }
    }

    pub(super) fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy() || self.pending() {
            return false;
        }
        if !self.sync_source(cx) {
            return false;
        }
        let Some(document) = &mut self.document else {
            return false;
        };
        match document.request_close() {
            Ok(MarkdownTransitionOutcome::Applied) => {
                self.close_print_preview(cx);
                true
            }
            Ok(_) => {
                cx.notify();
                false
            }
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
                false
            }
        }
    }

    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore_focus = self.owns_focus(window, cx);
        self.shutdown(cx);
        let root = self.root.clone();
        if self.popout {
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    if root.markdown_studio_popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == window.window_handle().window_id()
                    }) {
                        root.drain_markdown_studio_geometry(cx, true);
                    }
                });
                window.remove_window();
            });
            return;
        }
        let owner = cx.entity_id();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .markdown_studio
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == owner && !view.read(cx).open)
                {
                    root.floating_workspace.unmount(FLOATING_KEY);
                    if restore_focus && window.is_window_active() && !window.has_active_dialog(cx) {
                        root.query.focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }
            });
        });
    }

    fn edit_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx) || self.busy() || self.pending() {
            return;
        }
        if !self.sync_source(cx) {
            return;
        }
        let Some(document) = &mut self.document else {
            return;
        };
        let result = if redo {
            document.redo()
        } else {
            document.undo()
        };
        match result {
            Ok(true) => self.install_source(true, window, cx),
            Ok(false) => {}
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx) || self.busy() || self.pending() {
            return;
        }
        if !self.sync_source(cx) {
            return;
        }
        let Some(document) = &mut self.document else {
            return;
        };
        match document.request_new() {
            Ok(MarkdownTransitionOutcome::Applied) => {
                self.close_print_preview(cx);
                self.install_source(false, window, cx);
            }
            Ok(_) => cx.notify(),
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn document_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = event.keystroke.modifiers;
        let command = if cfg!(target_os = "macos") {
            modifiers.platform && !modifiers.control
        } else {
            modifiers.control && !modifiers.platform
        };
        if !command || modifiers.alt || modifiers.function {
            return;
        }
        match (event.keystroke.key.as_str(), modifiers.shift) {
            ("n", false) => self.new_document(window, cx),
            ("o", false) if !self.pending() => self.file_action(FileAction::Open, window, cx),
            ("s", false) if !self.pending() => self.file_action(FileAction::Save, window, cx),
            ("s", true) if !self.pending() => self.file_action(FileAction::SaveAs, window, cx),
            ("w", false) => self.close(window, cx),
            ("z", false) => self.edit_history(false, window, cx),
            ("z", true) | ("y", false) => self.edit_history(true, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn file_action(&mut self, action: FileAction, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx) || self.busy() {
            return;
        }
        if !self.sync_source(cx) {
            return;
        }
        let Some(native) = self.native else { return };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.invalidate_print_parent(cx);
        let Some(mut document) = self.document.take() else {
            return;
        };
        let host = self.host;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let choose = matches!(
            action,
            FileAction::Open | FileAction::SaveAs | FileAction::ResolveSaveAs
        ) || matches!(action, FileAction::Save) && document.path().is_none();
        let mut picker = choose.then(|| {
            rfd::FileDialog::new()
                .set_parent(&*window)
                .add_filter("Markdown (*.md)", &["md"])
        });
        if let Some(path) = document.path()
            && let Some(dialog) = picker.take()
        {
            let dialog = if let Some(parent) = path.parent() {
                dialog.set_directory(parent)
            } else {
                dialog
            };
            picker = Some(
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    dialog.set_file_name(name)
                } else {
                    dialog
                },
            );
        }
        self.message = None;
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let result = if !worker_mount.is_current() || !native_window_is_valid(native) {
                Ok(FileOutcome::Cancelled)
            } else {
                run_file_action(
                    &mut document,
                    action,
                    picker,
                    || worker_mount.is_current() && native_window_is_valid(native),
                    native,
                )
            };
            (document, result)
        });
        cx.spawn(async move |view, cx| {
            let (document, result) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if !studio.mount.matches(&mount) || !studio.open {
                        return;
                    }
                    studio.document = Some(document);
                    match result {
                        Ok(FileOutcome::Changed) => {
                            studio.close_print_preview(cx);
                            if studio
                                .document
                                .as_ref()
                                .is_some_and(|doc| doc.source().is_none())
                            {
                                studio.finish_close(window, cx);
                            } else {
                                studio.install_source(false, window, cx);
                            }
                        }
                        Ok(FileOutcome::SaveAsRequired) => {
                            studio.file_action(FileAction::ResolveSaveAs, window, cx)
                        }
                        Ok(FileOutcome::Saved) => {
                            studio.refresh_preview(cx);
                            studio.refresh_print_draft(cx);
                            studio.message = Some("Saved.".into());
                        }
                        Ok(FileOutcome::Cancelled) => {}
                        Err(error) => studio.message = Some(error.to_string()),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}

impl PrintParentRead for Studio {
    fn print_host(&self) -> Option<&PreviewHost> {
        self.print_preview.as_ref()
    }

    fn print_context(&self) -> PrintParentContext<'_> {
        PrintParentContext {
            root: &self.root,
            mount: &self.mount,
            revision: &self.print_revision,
            admission: &self.admission,
            popout: self.popout,
            ready: self.open && !self.busy() && !self.pending(),
        }
    }

    fn print_draft(&self, app: &App) -> Option<PrintDraft> {
        let document = self.document.as_ref()?;
        let source = self.source.read(app).value();
        if document.source()? != source.as_str() {
            return None;
        }
        let path = document.path().map(std::path::Path::to_owned);
        let base = path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_owned);
        Some(PrintDraft {
            source,
            path,
            assets: PrintAssets::Studio(base),
        })
    }
}

impl PreviewParent for Studio {
    fn weak_print_parent(view: WeakEntity<Self>) -> PrintParent {
        PrintParent::Studio(view)
    }

    fn print_slot(&mut self) -> &mut Option<PreviewHost> {
        &mut self.print_preview
    }

    fn set_print_error(&mut self, message: String) {
        self.message = Some(message);
    }
}
fn run_file_action(
    document: &mut MarkdownDocument,
    action: FileAction,
    picker: Option<rfd::FileDialog>,
    current: impl Fn() -> bool,
    native: NativeWindow,
) -> Result<FileOutcome, MarkdownDocumentError> {
    if let Some(picker) = picker {
        if current_foreground_identity() != Some(native.identity) {
            return Ok(FileOutcome::Cancelled);
        }
        let path = if matches!(action, FileAction::Open) {
            picker.pick_file()
        } else {
            picker.save_file()
        };
        let Some(path) = path.filter(|_| current()) else {
            return Ok(FileOutcome::Cancelled);
        };
        return apply_chosen_path(document, action, path);
    }
    match action {
        FileAction::Save => document.save().map(|outcome| match outcome {
            MarkdownSaveOutcome::Saved => FileOutcome::Saved,
            MarkdownSaveOutcome::SaveAsRequired => FileOutcome::Cancelled,
        }),
        FileAction::Resolve(decision) => document.resolve_pending(decision).map(transition_outcome),
        _ => Ok(FileOutcome::Cancelled),
    }
}

fn apply_chosen_path(
    document: &mut MarkdownDocument,
    action: FileAction,
    path: PathBuf,
) -> Result<FileOutcome, MarkdownDocumentError> {
    if matches!(action, FileAction::Open) {
        return document.request_open(path).map(transition_outcome);
    }
    let path = multi_launcher::notes_markdown::publication::ensure_extension(path, "md");
    if matches!(action, FileAction::ResolveSaveAs) {
        document
            .resolve_pending_save_as(path)
            .map(transition_outcome)
    } else {
        document.save_as(path).map(|_| FileOutcome::Saved)
    }
}

fn transition_outcome(outcome: MarkdownTransitionOutcome) -> FileOutcome {
    match outcome {
        MarkdownTransitionOutcome::Applied => FileOutcome::Changed,
        MarkdownTransitionOutcome::SaveAsRequired => FileOutcome::SaveAsRequired,
        MarkdownTransitionOutcome::Cancelled | MarkdownTransitionOutcome::DecisionRequired => {
            FileOutcome::Cancelled
        }
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.pending();
        let busy = self.busy();
        let locked = pending || busy;
        let document = self.document.as_ref();
        let path = document
            .and_then(MarkdownDocument::path)
            .map(|path| path.display().to_string());
        let dirty = document.is_some_and(MarkdownDocument::is_dirty);
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                Button::new("studio-new")
                    .label("New")
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| studio.new_document(window, cx))),
            )
            .children(
                [
                    ("studio-open", "Open…", FileAction::Open),
                    ("studio-save", "Save", FileAction::Save),
                    ("studio-save-as", "Save As…", FileAction::SaveAs),
                ]
                .into_iter()
                .map(|(id, label, action)| {
                    Button::new(id)
                        .label(label)
                        .disabled(locked)
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            studio.file_action(action, window, cx)
                        }))
                }),
            )
            .child(
                Button::new("studio-print")
                    .label("Export / Print")
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| studio.open_print(window, cx))),
            )
            .child(
                Button::new("studio-close")
                    .label("Close")
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| studio.close(window, cx))),
            )
            .child(
                Button::new("studio-presentation")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| {
                        studio.request_rehost(!studio.popout, window, cx)
                    })),
            );
        let modes = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(
                [
                    ("studio-edit", "Edit", ViewMode::Edit),
                    ("studio-preview", "Preview", ViewMode::Preview),
                    ("studio-split", "Split", ViewMode::Split),
                ]
                .into_iter()
                .map(|(id, label, mode)| {
                    Button::new(id)
                        .label(label)
                        .selected(self.mode == mode)
                        .disabled(locked)
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            if studio.input_owner_current(window, cx) {
                                studio.sync_source(cx);
                                studio.mode = mode;
                                studio.focus_host(window, cx);
                                cx.notify();
                            }
                        }))
                }),
            )
            .child(
                Button::new("studio-undo")
                    .label("Undo")
                    .disabled(locked || !document.is_some_and(MarkdownDocument::can_undo))
                    .on_click(
                        cx.listener(|studio, _, window, cx| studio.edit_history(false, window, cx)),
                    ),
            )
            .child(
                Button::new("studio-redo")
                    .label("Redo")
                    .disabled(locked || !document.is_some_and(MarkdownDocument::can_redo))
                    .on_click(
                        cx.listener(|studio, _, window, cx| studio.edit_history(true, window, cx)),
                    ),
            );
        let available = if self.popout {
            f32::from(window.viewport_size().width)
        } else {
            self.attached_width
        };
        let panes = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap_2()
            .overflow_hidden()
            .when(available < 760., |panes| panes.flex_col())
            .when(self.mode != ViewMode::Preview, |panes| {
                panes.child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .child(Label::new("Source"))
                        .child(
                            Textarea::new(&self.source)
                                .h(relative(1.0))
                                .min_h_0()
                                .disabled(locked),
                        ),
                )
            })
            .when(self.mode != ViewMode::Edit, |panes| {
                panes.child(
                    div()
                        .id("studio-preview-pane")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .track_focus(&self.preview_focus)
                        .tab_index(0)
                        .child(Label::new("Preview"))
                        .child(
                            div()
                                .id("studio-preview-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .child(
                                    TextView::new(&self.preview)
                                        .selectable(true)
                                        .image_source({
                                            let images = self.preview_images.clone();
                                            move |destination| {
                                                images
                                                    .get(destination.as_str())
                                                    .cloned()
                                                    .map(gpui_kit::ImageSource::Render)
                                                    .unwrap_or_else(|| {
                                                        gpui_kit::ImageSource::Custom(Arc::new(
                                                            |_, _| None,
                                                        ))
                                                    })
                                            }
                                        })
                                        .markdown_extensions(
                                            MarkdownExtensions::default().raw_html(false),
                                        ),
                                ),
                        ),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|studio, event: &KeyDownEvent, window, cx| {
                studio.document_shortcut(event, window, cx);
            }))
            .capture_action(
                cx.listener(|studio, _: &gpui_kit::base::input::Undo, window, cx| {
                    studio.edit_history(false, window, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|studio, _: &gpui_kit::base::input::Redo, window, cx| {
                    studio.edit_history(true, window, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|studio, _: &gpui_kit::base::input::Escape, window, cx| {
                    if studio.pending() {
                        studio.file_action(
                            FileAction::Resolve(MarkdownTransitionDecision::Cancel),
                            window,
                            cx,
                        );
                    } else {
                        studio.close(window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(toolbar)
            .child(Label::new(path.unwrap_or_else(|| "Untitled.md".into())))
            .when(dirty, |body| body.child(Label::new("Unsaved changes")))
            .child(modes)
            .children(
                self.message
                    .iter()
                    .chain(self.geometry_error.iter())
                    .cloned()
                    .map(Label::new),
            )
            .when(pending, |body| {
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Label::new("Save changes to the current document?"))
                        .child(
                            div().flex().gap_1().children(
                                [
                                    (
                                        "studio-decision-save",
                                        "Save",
                                        MarkdownTransitionDecision::Save,
                                    ),
                                    (
                                        "studio-decision-discard",
                                        "Discard",
                                        MarkdownTransitionDecision::Discard,
                                    ),
                                    (
                                        "studio-decision-cancel",
                                        "Cancel",
                                        MarkdownTransitionDecision::Cancel,
                                    ),
                                ]
                                .into_iter()
                                .map(|(id, label, decision)| {
                                    Button::new(id).label(label).disabled(busy).on_click(
                                        cx.listener(move |studio, _, window, cx| {
                                            studio.file_action(
                                                FileAction::Resolve(decision),
                                                window,
                                                cx,
                                            )
                                        }),
                                    )
                                }),
                            ),
                        ),
                )
            })
            .child(panes)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        FileAction, FileOutcome, InstalledSearchRoute, apply_chosen_path,
        classify_installed_search_command, transition_outcome,
    };
    use multi_launcher::commands::{ActivationSource, Command, DialogCommand, parse_command};
    use multi_launcher::markdown_studio::{MarkdownDocument, MarkdownTransitionDecision};

    #[test]
    fn markdown_studio_preview_decodes_only_bounded_document_relative_assets() {
        use multi_launcher::markdown_studio::StudioLocalAssets;

        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("document");
        std::fs::create_dir(&base).unwrap();
        let pixels = image_025::RgbaImage::from_pixel(2, 1, image_025::Rgba([10, 20, 30, 255]));
        pixels.save(base.join("figure.png")).unwrap();
        pixels.save(dir.path().join("outside.png")).unwrap();
        let source = "![Local](figure.png) ![Escape](../outside.png) ![Remote](https://example.test/external.png)";
        let images = StudioLocalAssets::decode_preview(Some(&base), source, || false);
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].0, "figure.png");
        assert_eq!((images[0].1.width, images[0].1.height), (2, 1));
        assert_eq!(&*images[0].1.rgba, pixels.as_raw());
        assert!(StudioLocalAssets::decode_preview(None, source, || false).is_empty());
        assert!(StudioLocalAssets::decode_preview(Some(&base), source, || true).is_empty());
    }

    #[test]
    fn markdown_studio_typed_action_uses_the_installed_dialog_route() {
        let action = multi_launcher::actions::Action {
            label: "Markdown Studio".into(),
            desc: String::new(),
            action: "markdown:studio".into(),
            args: None,
        };
        let invocation = parse_command(action, None, ActivationSource::Click).unwrap();
        assert!(matches!(
            invocation.command,
            Command::Dialog(DialogCommand::MarkdownStudio)
        ));
        assert!(matches!(
            classify_installed_search_command(&invocation.command, ActivationSource::Click),
            Ok(InstalledSearchRoute::MarkdownStudio)
        ));
    }

    #[test]
    fn markdown_studio_save_as_continues_a_pending_open_after_writing_the_draft() {
        let temp = tempfile::tempdir().unwrap();
        let candidate = temp.path().join("candidate.md");
        let save_path = temp.path().join("current");
        std::fs::write(&candidate, "# Opened").unwrap();
        let mut document = MarkdownDocument::new();
        document.replace_source("# Draft\nλ").unwrap();
        assert_eq!(
            apply_chosen_path(&mut document, FileAction::Open, candidate.clone()).unwrap(),
            FileOutcome::Cancelled
        );
        assert!(document.pending_transition().is_some());
        assert_eq!(document.source(), Some("# Draft\nλ"));
        assert_eq!(
            transition_outcome(
                document
                    .resolve_pending(MarkdownTransitionDecision::Save)
                    .unwrap()
            ),
            FileOutcome::SaveAsRequired
        );
        assert_eq!(
            apply_chosen_path(&mut document, FileAction::ResolveSaveAs, save_path.clone()).unwrap(),
            FileOutcome::Changed
        );
        assert_eq!(
            std::fs::read_to_string(save_path.with_extension("md")).unwrap(),
            "# Draft\nλ"
        );
        assert_eq!(document.path(), Some(candidate.as_path()));
        assert_eq!(document.source(), Some("# Opened"));
        assert!(!document.is_dirty());
    }
}

impl RootWindow {
    pub(super) fn open_markdown_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() {
            return;
        }
        if let Some(view) = self
            .markdown_studio
            .clone()
            .filter(|view| view.read(cx).open)
        {
            if let Some(popup) = self.markdown_studio_popup.as_ref() {
                let host = popup.window;
                let _ = host.update(cx, |_, window, cx| {
                    window.activate_window();
                    view.update(cx, |studio, cx| studio.focus_host(window, cx));
                });
            } else {
                self.raise_markdown_studio_workspace(window, cx);
            }
            return;
        }
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let native = self.native_window;
        let view = cx.new(|cx| Studio::new(root, admission, native, window, cx));
        self.markdown_studio = Some(view.clone());
        self.raise_markdown_studio_workspace(window, cx);
        let remembered = multi_launcher::settings::UtilityToolKey::parse(KEY)
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key)
                    == Some(multi_launcher::settings::RememberedPresentation::Popout)
            });
        if remembered {
            window.defer(cx, move |window, app| {
                view.update(app, |studio, cx| studio.request_rehost(true, window, cx));
            });
        }
        cx.notify();
    }

    pub(super) fn focus_markdown_studio_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.markdown_studio.clone() else {
            return false;
        };
        if !view
            .read(cx)
            .accepts_dock(receipt, window.window_handle().window_id())
        {
            return false;
        }
        self.raise_markdown_studio_workspace(window, cx);
        view.update(cx, |view, cx| view.focus_host(window, cx));
        true
    }

    pub(super) fn markdown_studio_blocks_close(&self, cx: &App) -> bool {
        self.markdown_studio
            .as_ref()
            .is_some_and(|view| view.read(cx).blocks_root_close(cx))
    }

    pub(super) fn studio_focus_is_active(&self, window: &Window, cx: &App) -> bool {
        self.markdown_studio
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx))
    }

    pub(super) fn shutdown_markdown_studio(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.markdown_studio.take() {
            view.update(cx, |studio, cx| studio.shutdown(cx));
        }
        self.floating_workspace.unmount(FLOATING_KEY);
    }
}
