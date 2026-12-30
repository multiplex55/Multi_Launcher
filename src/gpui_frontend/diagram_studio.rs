//! Retained GPUI presentation of the shared Diagram Studio Mermaid document.
use super::*;
use super::markdown_studio::fence::{Links, Origin};
use gpui_kit::base::Selectable as _;
use multi_launcher::diagram::{
    DiagramAuthoringKind, DiagramDocumentController, DiagramDocumentError, RasterSize,
    DiagramSourceCopyOrigin, MermaidFile, PreparedMermaidImport, PublishedDrawioFile, RenderDocumentIdentity, RenderKey, RenderOptions, TransitionDecision, TransitionOutcome,
};
use preview::{Preview, PreviewKey, Request};
use std::path::Path;

mod floating;
mod jump;
mod camera_keyboard;
mod document_templates;
mod drawio;
mod markdown_link;
mod mermaid_graph;
mod preview;
mod preview_camera;
mod preview_recovery;
mod recents;
mod source_assistance;
mod source_colors;
mod source_indentation;
mod source_split;
mod source_split_view;
mod viewer;
pub(super) use viewer::Viewer;
mod visual_canvas;
mod visual_export;
mod visual_height;
pub(super) use floating::{
    DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE, MIN_SIZE, VIEWER_KEY, VIEWER_SIZE, render_current_frame,
};

const KEY: &str = "diagram-studio";
fn gesture_diagram_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    if !effective.trim().eq_ignore_ascii_case("diagram studio") { return false; }
    let plugin = multi_launcher::plugins::diagram_studio::DiagramStudioPlugin;
    results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "diagram_studio")
        && row.action.action == "diagram:studio" && row.action.args.is_none()
        && search_providers::search_routed([&plugin as &dyn multi_launcher::plugin::Plugin], &effective, enabled, caps)
            .iter().any(|(name, action)| name == "diagram_studio" && action == &row.action)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

struct GestureDiagramOpen {
    receipt: gesture_query::GestureDiagramOpenReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

struct ProvisionalDiagramOpen {
    owner: EntityId,
    previous: Option<Entity<DiagramStudio>>,
    mount: utility_mount::MountReceipt,
}

fn diagram_gesture_restore_current<T: PartialEq>(owner: T, current: Option<T>, popup: bool, retired: bool) -> bool {
    current == Some(owner) && !popup && retired
}

fn diagram_gesture_popup_current(view: &DiagramStudio, mount: &utility_mount::MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<DiagramStudio>) -> bool {
    let contexts = window.context_stack();
    mount.is_current() && mount.matches(&view.mount) && !view.rehosting && view.gesture_idle(cx)
        && view.mounted(window.window_handle().window_id(), true) && view.native == Some(native)
        && checked_native_window(window).ok().flatten() == Some(native) && checked_hash_popup_visible(native)
        && !window.has_active_dialog(cx) && !window.has_active_prompt()
        && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
        && !context_stack_has_primary(&contexts, "AlertDialog")
}
pub(super) const CLOSE_REQUIRED: &str =
    "Save or close Diagram Studio before quitting or restarting Multi Launcher.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ViewMode {
    Source { restore: PreviewMode },
    Visual,
    #[default]
    Split,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreviewMode {
    Visual,
    Split,
}

#[derive(Clone, Copy)]
enum ViewAction {
    Source,
    Split,
    Visual,
    ShowPreview,
}

fn history_available(locked: bool, dirty_properties: bool, available: bool) -> bool {
    available && !locked && !dirty_properties
}

fn source_return_current(
    document: &DiagramDocumentController,
    origin: &DiagramSourceCopyOrigin,
    revision: u64,
    draft: &str,
) -> bool {
    document.source_copy_origin() == Some(origin)
        && document.session().is_some_and(|session| session.revision() == revision && session.draft() == draft)
}

fn diagram_notices(message: Option<String>, geometry_error: Option<String>) -> impl Iterator<Item = (&'static str, String)> {
    [
        ("diagram-status-message", message),
        ("diagram-geometry-error", geometry_error),
    ]
    .into_iter()
    .filter_map(|(id, text)| text.map(|text| (id, text)))
}

fn menu_owns_escape(key: &str, popup: bool) -> bool {
    key == "escape" && popup
}

impl ViewMode {
    fn is_source(self) -> bool { matches!(self, Self::Source { .. }) }

    fn apply(self, action: ViewAction) -> Self {
        match action {
            ViewAction::Source => match self {
                Self::Source { .. } => self,
                Self::Visual => Self::Source { restore: PreviewMode::Visual },
                Self::Split => Self::Source { restore: PreviewMode::Split },
            },
            ViewAction::Split => Self::Split,
            ViewAction::Visual => Self::Visual,
            ViewAction::ShowPreview => match self {
                Self::Source { restore: PreviewMode::Visual } => Self::Visual,
                Self::Source { restore: PreviewMode::Split } => Self::Split,
                mode => mode,
            },
        }
    }
}

#[derive(Clone)]
struct ViewModeReceipt {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    identity: RenderDocumentIdentity,
    mode: ViewMode,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileAction {
    NewVisual,
    Open,
    ImportMermaid,
    ConvertMermaidCopy,
    Save,
    SaveAs,
    Resolve(TransitionDecision),
    ResolveSaveAs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NewKind {
    Mermaid,
    Visual,
}

pub(super) struct DiagramStudio {
    jump: jump::Jump,
    pub(super) root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    mount_owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    document: Option<DiagramDocumentController>,
    links: Links,
    pub(super) opening_origin: Option<Origin>,
    gesture_open: Option<GestureDiagramOpen>,
    provisional_open: Option<ProvisionalDiagramOpen>,
    identity: RenderDocumentIdentity,
    source: Entity<TextareaState>,
    source_subscription: Subscription,
    preview: Preview,
    editor_camera: preview_camera::EditorCamera,
    visual: visual_canvas::CanvasState,
    visual_export: visual_export::VisualExport,
    drawio_export: drawio::ExportWorkflow,
    mermaid_import: Option<Rc<()>>,
    suggestion_dispatch: Rc<RefCell<source_assistance::SuggestionDispatch>>,
    mermaid_colors: source_colors::ColorPanel,
    mermaid_graph: mermaid_graph::GraphPanel,
    structure_lists: mermaid_graph::StructureLists,
    viewer: Option<Entity<viewer::Viewer>>,
    mode: ViewMode,
    template_preset: Option<multi_launcher::diagram::MermaidTheme>,
    help: document_templates::HelpState,
    source_split: source_split_view::SplitView,
    inspector_split: source_split_view::SplitView,
    visual_split: source_split_view::SplitView,
    visual_inspector: source_split::VisualInspectorVisibility,
    visual_height: visual_height::VisualHeight,
    recents: recents::RecentDiagrams,
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) message: Option<String>,
    pub(super) geometry_error: Option<String>,
    focus: FocusHandle,
    preview_focus: FocusHandle,
    resize_focus: FocusHandle,
    attached_width: f32,
}

impl DiagramStudio {
    fn request_markdown_copy(
        &mut self,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.settle_visual_properties(cx) {
            return Err("Apply or cancel object properties first.".into());
        }
        if !self.mounted(window.window_handle().window_id(), self.popout)
            || self.busy() || self.pending() || self.admission.is_fenced()
            || checked_native_window(window).ok().flatten() != self.native
            || window.has_active_dialog(cx)
            || self.source.read(cx).has_active_composition()
            || !self.sync_source(cx)
        {
            return Err("Diagram Studio is busy. Finish its current operation first.".into());
        }
        let copy = origin.copy().map_err(|error| error.to_string())?;
        let document = self.document.as_mut().ok_or("Diagram Studio is busy.")?;
        let outcome = document.request_source_copy(copy).map_err(|error| error.to_string())?;
        self.links.track(origin, document);
        self.message = None;
        if outcome == TransitionOutcome::Applied {
            self.install_document(true, window, cx);
        }
        self.publish_viewer(cx);
        cx.notify();
        Ok(())
    }

    fn return_markdown_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx) || self.busy() || self.pending()
            || self.source.read(cx).has_active_composition() || !self.sync_source(cx)
        {
            return;
        }
        let Some((origin, document)) = self.links.active().cloned().zip(self.document.as_ref()) else { return };
        let Some(session) = document.session() else { return };
        if document.source_copy_origin() != Some(&origin.token) { return; }
        let draft = session.draft().to_owned();
        let revision = session.revision();
        let mount = self.mount.clone();
        let root = self.root.clone();
        let source_native = self.native;
        let owner = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let current = owner.update(app, |view, cx| {
                view.mount.matches(&mount) && view.input_owner_current(window, cx)
                    && !view.busy() && !view.pending()
                    && view.links.active().is_some_and(|active| active.token == origin.token)
                    && view.document.as_ref()
                        .is_some_and(|document| source_return_current(document, &origin.token, revision, &draft))
                    && !view.source.read(cx).has_active_composition()
                    && view.source.read(cx).value().as_str() == draft
            }).unwrap_or(false);
            if !current { return; }
            let apply = |target: &mut Window, app: &mut App| {
                origin.apply(&draft, target, app)
            };
            let outcome = if window.window_handle() == origin.host {
                apply(window, app)
            } else {
                origin.host.update(app, |_, target, app| apply(target, app))
                    .unwrap_or_else(|_| Err("The original Mermaid block host is unavailable.".into()))
            };
            if matches!(outcome, Ok(true)) && let Some(source_native) = source_native {
                origin.reveal_after_apply(&root, source_native, app);
            }
            let _ = owner.update(app, |studio, cx| {
                studio.message = match outcome {
                    Ok(true) => {
                        studio.links.consume(&origin.token);
                        Some("Diagram source applied to its Mermaid block.".into())
                    }
                    Ok(false) => Some("The Mermaid source is already up to date.".into()),
                    Err(error) => Some(error),
                };
                cx.notify();
            });
        });
    }

    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        native: Option<NativeWindow>,
        recent_index_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let document = DiagramDocumentController::new();
        let source = cx.new(|cx| TextareaState::new(window, cx));
        if let Some(session) = document.session() {
            source.update(cx, |input, cx| input.set_value(session.draft(), window, cx));
        }
        let source_subscription = Self::observe_source(&source, cx);
        let recents = recents::RecentDiagrams::new(recent_index_path, window, cx);
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let mut studio = Self {
            root,
            host: window.window_handle(),
            native,
            admission,
            mount_owner,
            mount,
            document: Some(document),
            links: Links::default(),
            opening_origin: None,
            gesture_open: None,
            provisional_open: None,
            identity: RenderDocumentIdentity::fresh(),
            source,
            source_subscription,
            jump: jump::Jump::default(),
            preview: Preview::default(),
            editor_camera: preview_camera::EditorCamera::default(),
            visual: visual_canvas::CanvasState::default(),
            visual_export: visual_export::VisualExport::new(window, cx),
            drawio_export: drawio::ExportWorkflow::default(),
            mermaid_import: None,
            suggestion_dispatch: Rc::default(),
            mermaid_colors: source_colors::ColorPanel::default(),
            mermaid_graph: mermaid_graph::GraphPanel::default(),
            structure_lists: mermaid_graph::StructureLists::default(),
            viewer: None,
            mode: ViewMode::Split,
            template_preset: None,
            help: document_templates::HelpState::default(),
            source_split: source_split_view::SplitView::default(),
            inspector_split: source_split_view::SplitView::inspector(),
            visual_split: source_split_view::SplitView::visual(),
            visual_inspector: source_split::VisualInspectorVisibility::default(),
            visual_height: visual_height::VisualHeight::default(),
            recents,
            open: true,
            popout: false,
            rehosting: false,
            message: None,
            geometry_error: None,
            focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            attached_width: DEFAULT_SIZE.width,
        };
        studio.refresh_preview(cx);
        studio
    }

    fn observe_source(source: &Entity<TextareaState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(source, |studio, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) && input == studio.source {
                studio.sync_source(cx);
            }
        })
    }

    fn sync_source(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(document) = self.document.as_mut() else {
            return false;
        };
        if document.authoring_kind() == Some(DiagramAuthoringKind::Visual) {
            return true;
        }
        let source = self.source.read(cx).value();
        if document
            .session()
            .is_some_and(|session| session.draft() == source.as_str())
        {
            return true;
        }
        match document.replace_source(source.as_str()) {
            Ok(_) => {
                self.message = None;
                self.refresh_preview(cx);
                self.publish_viewer(cx);
                cx.notify();
                true
            }
            Err(error) => {
                self.preview.clear(false);
                self.message = Some(error.to_string());
                self.publish_viewer(cx);
                cx.notify();
                false
            }
        }
    }

    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self
            .document
            .as_ref()
            .and_then(DiagramDocumentController::session)
        else {
            self.preview.clear(true);
            return;
        };
        let Some(key) = self.mermaid_preview_key(session.revision()) else {
            return;
        };
        let Some(request) = Request::from_session(key, session) else {
            self.preview.clear(true);
            return;
        };
        self.preview.request(request);
        self.refresh_editor_camera(cx);
        self.start_preview(cx);
    }

    fn mermaid_preview_key(&self, revision: u64) -> Option<PreviewKey> {
        Some(PreviewKey {
            render: RenderKey::new(self.identity.clone(), revision, RenderOptions::default()),
            size: RasterSize::new(960, 720).ok()?,
        })
    }

    fn start_preview(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.preview.start() else {
            return;
        };
        let job = cx.background_executor().spawn(async move {
            let result = request.render();
            (request.key, result)
        });
        cx.spawn(async move |owner, cx| {
            let (key, result) = job.await;
            let _ = owner.update(cx, |studio, cx| {
                let had_generic = studio.preview.generic_view().is_some();
                studio.preview.complete(key, result);
                if !had_generic && studio.preview.generic_view().is_some() {
                    studio.editor_camera.fit_new_generic();
                }
                if studio.open {
                    studio.start_preview(cx);
                    studio.refresh_editor_camera(cx);
                    studio.publish_viewer(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reset_source_split(window, cx);
        self.retire_visual_height();
        let owns_provisional = self.rehosting && self.provisional_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.mount));
        let input = self.source.read(cx);
        let value = input.value();
        let selection = input.selected_range();
        let reversed = input.is_selection_reversed();
        let replacement = cx.new(|cx| TextareaState::new(window, cx));
        replacement.update(cx, |input, cx| {
            input.set_value(value, window, cx);
            input.set_selected_range_with_direction(selection, reversed, cx);
        });
        self.source_subscription = Self::observe_source(&replacement, cx);
        self.source = replacement;
        self.host = host;
        self.help = document_templates::HelpState::default();
        self.editor_camera.retire_viewport();
        self.visual.cancel_drag();
        self.visual.retire_keyboard_frame();
        self.rebind_visual_properties(window, cx);
        self.rebind_visual_export(window, cx);
        self.rebind_mermaid_colors(window, cx);
        self.rebind_mermaid_graph(window, cx);
        self.rebind_recent_search(window, cx);
        self.drawio_export.retire();
        self.native = native;
        self.mount = self.mount_owner.attach();
        if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.mount = self.mount.clone(); }
    }

    fn gesture_editor_ready(&self, cx: &App) -> bool {
        self.document.is_some() && !self.recents.duplicating() && !self.visual_asset_importing()
            && !self.visual_export.running() && !self.drawio_export.running() && self.mermaid_import.is_none()
            && !self.pending() && self.opening_origin.is_none()
            && !self.viewer.as_ref().is_some_and(|viewer| viewer.read(cx).transfer_pending())
            && !self.inline_label_active() && !self.visual.connector_tool_active() && !self.visual.template_interaction_blocked()
            && !self.editor_camera.structural_capture_active() && self.diagram_editor_rehost_ready(cx)
            && self.source.read(cx).preflight_transfer_to(self.source.read(cx)).is_ok()
    }

    fn gesture_idle(&self, cx: &App) -> bool { !self.rehosting && self.gesture_editor_ready(cx) }

    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.receipt.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.mount)
                && root.diagram_studio.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }

    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }

    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_some_and(|open| {
            let staged_host_current = if self.popout {
                self.mounted(self.host.window_id(), true) && root.diagram_studio_popup.as_ref().is_some_and(|popup|
                    popup.window.window_id() == self.host.window_id() && popup.native == self.native)
            } else {
                self.mounted(open.source.host.window_id(), false) && self.native == Some(open.source.native)
            };
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && self.rehosting && staged_host_current && self.gesture_editor_ready(cx) && !self.visual_properties_dirty(cx)
                && open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && open.source.host.window_id() == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    pub(super) fn gesture_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && self.rehosting && self.popout && self.mount.is_current()
            && self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
                && root.diagram_studio_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id() && popup.native == Some(native)))
    }

    pub(super) fn settle_gesture_open(&mut self, cx: &mut Context<Self>) {
        if self.gesture_open.is_none() { return; }
        if self.popout { self.gesture_open = None; self.provisional_open = None; }
        else { self.rollback_gesture_open(cx); }
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) { return; }
        let host = self.host.window_id();
        let native = self.native;
        self.shutdown(cx);
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.diagram_studio.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.mount)
                });
                let popup_conflict = root.diagram_studio_popup.as_ref().is_some_and(|popup|
                    popup.window.window_id() != host || popup.native != native);
                if !diagram_gesture_restore_current(open.owner, root.diagram_studio.as_ref().map(|view| view.entity_id()),
                    popup_conflict, owns) { return; }
                root.diagram_studio = open.previous;
                root.floating_workspace.unmount(FLOATING_KEY);
                if root.diagram_studio_popup.as_ref().is_some_and(|popup| popup.window.window_id() == host && popup.native == native)
                    && let Some(popup) = root.diagram_studio_popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.diagram_studio_retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.diagram_studio_retiring.retain(|item| item.window.window_id() != host));
                        }
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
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
            if self.document.as_ref().is_some_and(|document| {
                document.authoring_kind() == Some(DiagramAuthoringKind::Visual)
            }) {
                self.focus.focus(window, cx);
            } else if self.mode == ViewMode::Visual {
                self.preview_focus.focus(window, cx);
            } else {
                self.source.focus_handle(cx).focus(window, cx);
            }
        }
    }

    fn toolbar_current(&self, receipt: &ViewModeReceipt, document: &Option<viewer::ViewerDocument>,
        window: &mut Window, cx: &mut App) -> bool {
        receipt.mount.is_current() && self.mount.matches(&receipt.mount)
            && self.host.window_id() == receipt.host && self.native == receipt.native
            && self.identity == receipt.identity && self.mode == receipt.mode
            && document.is_some() && viewer::document_key(self).as_ref() == document.as_ref()
            && !self.busy() && !self.pending() && !self.inline_label_active()
            && !self.visual.minimap_active() && !self.visual.connector_tool_active()
            && !self.editor_camera.structural_capture_active() && !self.source_split_active()
            && !self.source.read(cx).has_active_composition() && !window.has_active_prompt()
            && self.input_owner_current(window, cx)
    }

    fn change_view_mode(&mut self, action: ViewAction, receipt: &ViewModeReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.mount.is_current() || !self.mount.matches(&receipt.mount) || self.host.window_id() != receipt.host
            || window.window_handle().window_id() != receipt.host || self.native != receipt.native
            || self.identity != receipt.identity || self.mode != receipt.mode || self.busy() || self.pending()
            || self.inline_label_active() || self.visual.connector_tool_active() || self.visual.template_interaction_blocked()
            || self.editor_camera.structural_capture_active() || window.has_active_prompt() || !self.input_owner_current(window, cx)
            || self.source.read(cx).has_active_composition() || !self.mermaid_graph_rehost_ready(cx)
            || !self.mermaid_colors_rehost_ready(cx) || !self.recent_search_rehost_ready(cx)
            || self.document.as_ref().and_then(DiagramDocumentController::session).is_none()
        { return; }
        let mode = self.mode.apply(action);
        if self.mode != mode {
            self.reset_source_split(window, cx);
            self.editor_camera.retire_generic_viewport();
        }
        self.mode = mode;
        self.focus_host(window, cx);
        cx.notify();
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
        self.recents.duplicating() || self.busy_without_recent_duplicate()
    }

    fn busy_without_recent_duplicate(&self) -> bool {
        self.document.is_none() || self.rehosting || self.visual_asset_importing() || self.visual_export.running()
            || self.drawio_export.running() || self.mermaid_import.is_some()
    }

    pub(super) fn diagram_editor_rehost_ready(&self, cx: &App) -> bool {
        self.mermaid_colors_rehost_ready(cx) && self.mermaid_graph_rehost_ready(cx) && self.recent_search_rehost_ready(cx)
    }

    fn request_rehost(&mut self, target: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.rehost(target, self.input_owner_current(window, cx), cx);
    }

    fn rehost(&mut self, target: bool, authorized: bool, cx: &mut Context<Self>) {
        if !authorized || self.busy() || self.popout == target || self.pending() || self.viewer.is_some() || self.inline_label_active() || self.visual.connector_tool_active() {
            return;
        }
        if self.visual_properties_dirty(cx) {
            self.message = Some("Apply or cancel object properties before moving Diagram Studio.".into());
            cx.notify();
            return;
        }
        if !self.diagram_editor_rehost_ready(cx) {
            self.message = Some("Finish editing the Mermaid properties before moving Diagram Studio.".into());
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let source = self.source.read(cx);
        if source.preflight_transfer_to(source).is_err() {
            self.message = Some("Finish editing the source before moving Diagram Studio.".into());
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
        self.set_visual_properties_readonly(true, cx);
        self.rehosting = true;

        let mount = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_diagram_studio_rehost(target, gesture, mount, cx)
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore_focus = self.owns_focus(window, cx);
        self.shutdown(cx);
        let root = self.root.clone();
        if self.popout {
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    if root.diagram_studio_popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == window.window_handle().window_id()
                    }) {
                        root.drain_diagram_studio_geometry(cx, true);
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
                    .diagram_studio
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == owner && !view.read(cx).open)
                {
                    root.floating_workspace.unmount(FLOATING_KEY);
                    root.floating_workspace.unmount(VIEWER_KEY);
                    if restore_focus && window.is_window_active() && !window.has_active_dialog(cx) {
                        root.query.focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }
            });
        });
    }

    pub(super) fn pending(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.pending_transition().is_some())
    }

    fn blocks_root_close(&self, cx: &App) -> bool {
        self.open
            && (self.busy()
                || self.pending()
                || self.viewer.as_ref().is_some_and(|view| view.read(cx).transfer_pending())
                || self.visual_properties_dirty(cx) || self.inline_label_active()
                || self.document.as_ref().is_some_and(|document| {
                    document.is_dirty()
                        || document.session().is_some_and(|session| {
                            session.draft() != self.source.read(cx).value().as_str()
                        })
                }))
    }

    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.retire_source_split(cx);
        self.editor_camera.retire_viewport();
        self.visual.retire_keyboard_frame();
        self.gesture_open = None;
        self.provisional_open = None;
        self.help = document_templates::HelpState::default();
        self.mermaid_import = None;
        self.recents.retire_duplicate();
        self.visual_export.cancel();
        self.drawio_export.retire();
        self.retire_visual_assets(cx);
        self.retire_viewer(cx);
        self.mount_owner.retire();
        self.preview.clear(true);
        self.links = Links::default();
        self.opening_origin = None;
        self.open = false;
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_owner_current(window, cx) && self.request_close(cx) {
            self.finish_close(window, cx);
        }
    }

    pub(super) fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy() || self.pending() || self.viewer.as_ref().is_some_and(|view| view.read(cx).transfer_pending())
            || !self.settle_visual_properties(cx) || !self.sync_source(cx) {
            return false;
        }
        let Some(document) = &mut self.document else {
            return false;
        };
        match document.request_close() {
            Ok(TransitionOutcome::Applied) => true,
            Ok(_) => {
                self.publish_viewer(cx);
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

    fn install_document(&mut self, replaced: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(document) = self.document.as_ref() {
            self.links.reconcile(document);
        }
        if replaced {
            self.reset_source_split(window, cx);
            self.help = document_templates::HelpState::default();
            self.mermaid_colors.clear_document();
            self.mermaid_graph = mermaid_graph::GraphPanel::default();
            self.editor_camera.replace_document();
            self.drawio_export.retire();
            self.retire_visual_assets(cx);
            self.visual.reset_for_document();
            self.identity = RenderDocumentIdentity::fresh();
            self.initialize_visual_document(window, cx);
            self.preview.clear(true);
        }
        let Some(session) = self
            .document
            .as_ref()
            .and_then(DiagramDocumentController::session)
        else {
            self.preview.clear(true);
            self.publish_viewer(cx);
            cx.notify();
            return;
        };
        if self.source.read(cx).value().as_str() != session.draft() {
            self.source
                .update(cx, |input, cx| input.set_value(session.draft(), window, cx));
        }
        self.refresh_preview(cx);
        self.publish_viewer(cx);
        cx.notify();
    }

    fn edit_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx)
            || self.busy()
            || self.pending()
            || !self.settle_visual_properties(cx)
            || !self.sync_source(cx)
        {
            return;
        }
        let Some(document) = &mut self.document else {
            return;
        };
        self.visual.cancel_edit();
        match if redo {
            document.redo()
        } else {
            document.undo()
        } {
            Ok(true) => self.install_document(false, window, cx),
            Ok(false) => {}
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn new_document(&mut self, kind: NewKind, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx)
            || self.busy()
            || self.pending()
            || !self.settle_visual_properties(cx)
            || !self.sync_source(cx)
        {
            return;
        }
        let Some(document) = &mut self.document else {
            return;
        };
        let result = match kind {
            NewKind::Mermaid => document.request_new(),
            NewKind::Visual => document.request_new_visual(),
        };
        match result {
            Ok(TransitionOutcome::Applied) => self.install_document(true, window, cx),
            Ok(_) => {
                self.publish_viewer(cx);
                cx.notify();
            }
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
        if menu_owns_escape(&event.keystroke.key, context_stack_has_primary(&window.context_stack(), "PopupMenu")) {
            return;
        }
        if self.source_split_active() {
            if event.keystroke.key == "escape" { self.cancel_source_split(window, cx); }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if self.inline_label_key(event, window, cx) { return; }
        if self.visual_camera_key(event, window, cx) { return; }
        if self.editor_camera_key(event, window, cx) { return; }
        if self.visual_property_focused(window, cx) || self.visual_export_color_focused(window, cx)
            || self.mermaid_color_focused(window, cx) || self.mermaid_graph_focused(window, cx)
        {
            return;
        }
        let source = self.source.read(cx);
        if source.has_active_composition() && source.focus_handle(cx).is_focused(window) {
            return;
        }
        if !self.owns_focus(window, cx) {
            return;
        }
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if (self.visual.minimap_active() || self.visual.connector_tool_active()) && key != "escape" {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let primary = if cfg!(target_os = "macos") {
            modifiers.platform && !modifiers.control
        } else {
            modifiers.control && !modifiers.platform
        };
        if matches!(key, "delete" | "backspace") && !modifiers.control && !modifiers.platform
            && !modifiers.alt && !modifiers.shift && !modifiers.function
            && self.document.as_ref().and_then(DiagramDocumentController::visual_revision).is_some()
        {
            self.visual_clipboard_shortcut(visual_canvas::VisualClipboardAction::Delete, window, cx);
        } else if key == "escape" {
            if self.visual.cancel_connector_tool() || self.visual.cancel_minimap() || self.visual.cancel_canvas_drag() {
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            } else if self.pending() {
                self.file_action(FileAction::Resolve(TransitionDecision::Cancel), window, cx);
            } else {
                self.close(window, cx);
            }
        } else if primary && !modifiers.alt && !modifiers.function {
            if !modifiers.shift && self.document.as_ref().and_then(DiagramDocumentController::visual_revision).is_some() {
                let action = match key {
                    "a" => Some(visual_canvas::VisualClipboardAction::SelectAll),
                    "c" => Some(visual_canvas::VisualClipboardAction::Copy),
                    "x" => Some(visual_canvas::VisualClipboardAction::Cut),
                    "v" => Some(visual_canvas::VisualClipboardAction::Paste),
                    _ => None,
                };
                if let Some(action) = action {
                    self.visual_clipboard_shortcut(action, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
            }
            match (key, modifiers.shift) {
                ("n", false) => self.new_document(NewKind::Mermaid, window, cx),
                ("o", false) if !self.pending() => self.file_action(FileAction::Open, window, cx),
                ("s", false) if !self.pending() => self.file_action(FileAction::Save, window, cx),
                ("s", true) if !self.pending() => self.file_action(FileAction::SaveAs, window, cx),
                ("w", false) => self.close(window, cx),
                ("z", false) => self.edit_history(false, window, cx),
                ("z", true) | ("y", false) => self.edit_history(true, window, cx),
                _ => return,
            }
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn file_action(&mut self, action: FileAction, window: &mut Window, cx: &mut Context<Self>) {
        self.file_action_with_reviewed_copy(action, None, window, cx);
    }

    fn start_mermaid_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(native), Some(document)) = (self.native, self.document.as_ref()) else { return; };
        let Some(expected) = mermaid_import_target(document) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let mut picker = rfd::FileDialog::new().set_parent(&*window).add_filter("Mermaid source", &["mmd"]);
        if let Some(directory) = document.path().and_then(std::path::Path::parent) {
            picker = picker.set_directory(directory);
        }
        let token = Rc::new(());
        self.mermaid_import = Some(token.clone());
        let host = self.host;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let identity = self.identity.clone();
        let admission = self.admission.clone();
        let worker = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && native_window_is_valid(native) && !admission.is_fenced();
            let result = (|| {
                if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                let Some(path) = picker.pick_file().filter(|_| current()) else { return Ok(None); };
                let prepared = PreparedMermaidImport::read(MermaidFile::new(path)?)?;
                Ok::<_, DiagramDocumentError>(current().then_some(prepared))
            })();
            (result, permit)
        });
        cx.spawn(async move |view, cx| {
            let (prepared, _permit) = worker.await;
            let updated = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if studio.mermaid_import.as_ref().is_none_or(|active| !Rc::ptr_eq(active, &token)) { return; }
                    studio.mermaid_import = None;
                    let source = studio.source.read(cx);
                    let draft_current = !source.has_active_composition()
                        && studio.document.as_ref().and_then(DiagramDocumentController::session)
                            .is_none_or(|session| session.draft() == source.value().as_str());
                    let owner_current = studio.open && mount.is_current() && studio.mount.matches(&mount)
                        && studio.host.window_id() == host.window_id() && studio.native == Some(native)
                        && studio.identity == identity && !studio.busy() && !studio.pending()
                        && !studio.visual.template_interaction_blocked() && !window.has_active_prompt()
                        && draft_current && studio.input_owner_current(window, cx);
                    let outcome = match prepared {
                        Ok(Some(prepared)) => studio.document.as_mut().map_or(Ok(TransitionOutcome::Cancelled), |document| {
                            accept_prepared_mermaid_import(document, prepared, expected, owner_current)
                        }),
                        Err(error) if owner_current => Err(error),
                        _ => Ok(TransitionOutcome::Cancelled),
                    };
                    match outcome {
                        Ok(TransitionOutcome::Applied) => {
                            studio.message = None;
                            studio.install_document(true, window, cx);
                        }
                        Err(error) => studio.message = Some(error.to_string()),
                        _ => {}
                    }
                    cx.notify();
                });
            });
            if updated.is_err() {
                let _ = view.update(cx, |studio, cx| {
                    if studio.mermaid_import.as_ref().is_some_and(|active| Rc::ptr_eq(active, &token)) {
                        studio.mermaid_import = None;
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }

    fn file_action_with_reviewed_copy(&mut self, action: FileAction, selected: Option<PublishedDrawioFile>, window: &mut Window, cx: &mut Context<Self>) {
        self.file_action_with_target(action, selected, None, window, cx);
    }

    fn file_action_with_target(&mut self, action: FileAction, selected: Option<PublishedDrawioFile>, indexed: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !self.input_owner_current(window, cx) || !self.settle_visual_properties(cx)
            || indexed.is_some() && (action != FileAction::Open || self.pending() || window.has_active_prompt()
                || self.source.read(cx).has_active_composition() || self.visual.template_interaction_blocked())
            || matches!(action, FileAction::ImportMermaid | FileAction::ConvertMermaidCopy) && (self.pending() || window.has_active_prompt()
                || self.source.read(cx).has_active_composition() || self.visual.template_interaction_blocked())
            || !self.sync_source(cx)
        {
            return;
        }
        if action == FileAction::ConvertMermaidCopy {
            self.start_mermaid_visual_copy(window, cx);
            return;
        }
        if action == FileAction::ImportMermaid {
            self.start_mermaid_import(window, cx);
            return;
        }
        let Some(native) = self.native else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(mut document) = self.document.take() else {
            return;
        };
        self.publish_viewer(cx);
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let admission = self.admission.clone();
        let host = self.host;
        let recents = self.recent_service();
        let choose = selected.is_none() && indexed.is_none() && (matches!(
            action,
            FileAction::Open | FileAction::SaveAs | FileAction::ResolveSaveAs
        ) || action == FileAction::Save && document.path().is_none());
        let picker = choose.then(|| {
            let mut picker = rfd::FileDialog::new().set_parent(&*window)
                .add_filter("Diagram Studio document", &[NATIVE_EXTENSION]);
            if let Some(path) = document.path() {
                if let Some(directory) = path.parent() {
                    picker = picker.set_directory(directory);
                }
                if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                    picker = picker.set_file_name(name);
                }
            } else if action != FileAction::Open {
                picker = picker.set_file_name(format!("Untitled.{NATIVE_EXTENSION}"));
            }
            picker
        });
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let valid = || worker_mount.is_current() && native_window_is_valid(native) && !admission.is_fenced();
            let previous_path = document.path().map(Path::to_path_buf);
            let was_dirty = document.is_dirty();
            let pending = document.pending_transition().cloned();
            let mut selected_save_path = None;
            let outcome = if valid() {
                if let Some(copy) = selected {
                    document.request_open_reviewed_copy(copy)
                } else if let Some(path) = indexed {
                    document.request_open(path)
                } else {
                    run_file_action(&mut document, action, picker, native, valid, &mut selected_save_path)
                }
            } else {
                Ok(TransitionOutcome::Cancelled)
            };
            let mut effects = recents::accepted_effects(action, pending.as_ref(), previous_path.as_deref(), was_dirty,
                selected_save_path.as_deref(), &document, &outcome);
            let recent_error = if let Some(saved) = effects.saved.take() {
                recents.record_paths(vec![saved]);
                recents.error()
            } else { None };
            (document, outcome, effects, recent_error)
        });
        cx.spawn(async move |view, cx| {
            let (document, outcome, effects, recent_error) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    let accepted = studio.open && mount.is_current() && studio.mount.matches(&mount)
                        && studio.host.window_id() == window.window_handle().window_id()
                        && studio.native == Some(native) && studio.document.is_none();
                    let opened = effects.accepted_open(accepted);
                    if !accepted {
                        return;
                    }
                    let empty = !document.has_active_document();
                    studio.links.reconcile(&document);
                    studio.document = Some(document);
                    if let Some(path) = opened {
                        studio.record_accepted_recent_open(path, cx);
                    }
                    match outcome {
                        Ok(TransitionOutcome::Applied) if empty => studio.finish_close(window, cx),
                        Ok(TransitionOutcome::Applied) => {
                            studio.message = None;
                            let replaced = !matches!(action, FileAction::Save | FileAction::SaveAs);
                            studio.install_document(replaced, window, cx);
                        }
                        Err(DiagramDocumentError::SaveAsRequired)
                            if action == FileAction::Resolve(TransitionDecision::Save) =>
                        {
                            studio.file_action(FileAction::ResolveSaveAs, window, cx);
                        }
                        Err(error) => studio.message = Some(error.to_string()),
                        Ok(_) => {}
                    }
                    if let Some(error) = recent_error {
                        let notice = format!("The document action succeeded in part, but recents could not be saved: {error}");
                        studio.message = Some(studio.message.take().map_or_else(|| notice.clone(), |message| format!("{message}\n{notice}")));
                    }
                    studio.publish_viewer(cx);
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}

const NATIVE_EXTENSION: &str = "mld";

fn run_file_action(
    document: &mut DiagramDocumentController,
    action: FileAction,
    picker: Option<rfd::FileDialog>,
    native: NativeWindow,
    current: impl Fn() -> bool,
    selected_save_path: &mut Option<PathBuf>,
) -> Result<TransitionOutcome, DiagramDocumentError> {
    if let Some(picker) = picker {
        if current_foreground_identity() != Some(native.identity) {
            return Ok(TransitionOutcome::Cancelled);
        }
        let selected = if action == FileAction::Open {
            picker.pick_file()
        } else {
            picker.save_file()
        };
        let Some(path) = selected.filter(|_| current()) else {
            return Ok(TransitionOutcome::Cancelled);
        };
        if action == FileAction::Open {
            return document.request_open(path);
        }
        let path =
            multi_launcher::notes_markdown::publication::ensure_extension(path, NATIVE_EXTENSION);
        *selected_save_path = Some(path.clone());
        if action == FileAction::ResolveSaveAs {
            return document.resolve_pending_save_as(path);
        }
        document.save_as(path)?;
        return Ok(TransitionOutcome::Applied);
    }
    match action {
        FileAction::Save => document.save().map(|()| TransitionOutcome::Applied),
        FileAction::Resolve(decision) => document.resolve_pending(decision),
        _ => Ok(TransitionOutcome::Cancelled),
    }
}

fn mermaid_import_target(document: &DiagramDocumentController) -> Option<(DiagramAuthoringKind, u64)> {
    let kind = document.authoring_kind()?;
    let revision = document.visual_revision().or_else(|| document.session().map(|session| session.revision()))?;
    Some((kind, revision))
}

fn accept_prepared_mermaid_import(
    document: &mut DiagramDocumentController,
    prepared: PreparedMermaidImport,
    expected: (DiagramAuthoringKind, u64),
    owner_current: bool,
) -> Result<TransitionOutcome, DiagramDocumentError> {
    if !owner_current || mermaid_import_target(document) != Some(expected) {
        return Ok(TransitionOutcome::Cancelled);
    }
    document.apply_prepared_mermaid_import(prepared)
}

impl Render for DiagramStudio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_stale_drawio_export(cx);
        self.refresh_mermaid_colors(window, cx);
        self.reconcile_mermaid_graph();
        self.refresh_editor_camera(cx);
        let locked = self.busy() || self.pending() || self.inline_label_active() || self.visual.connector_tool_active();
        let publisher = self.prepare_jump(cx);
        self.set_visual_properties_readonly(locked, cx);
        let is_mermaid = self
            .document
            .as_ref()
            .and_then(DiagramDocumentController::session)
            .is_some();
        let visual_document = self
            .document
            .as_ref()
            .filter(|document| document.authoring_kind() == Some(DiagramAuthoringKind::Visual))
            .map(|document| {
                document
                    .path()
                    .map_or_else(|| "Untitled".into(), |path| path.display().to_string())
            });
        if visual_document.is_none() { self.visual.retire_keyboard_frame(); }
        let owner = cx.weak_entity();
        let menu_mount = self.mount.clone();
        let menu_identity = self.identity.clone();
        let file = self.jump.bind(Button::new("diagram-studio-file"), "file", !locked, cx)
            .label("File")
            .disabled(locked)
            .dropdown_menu(move |mut menu, _, _| {
                for (label, action) in [
                    ("New Mermaid", None),
                    ("New Visual", Some(FileAction::NewVisual)),
                    ("Open…", Some(FileAction::Open)),
                    ("Import Mermaid source…", Some(FileAction::ImportMermaid)),
                    ("Convert to Visual Copy…", Some(FileAction::ConvertMermaidCopy)),
                    ("Save", Some(FileAction::Save)),
                    ("Save As…", Some(FileAction::SaveAs)),
                ] {
                    if action == Some(FileAction::ConvertMermaidCopy) && !is_mermaid { continue; }
                    let owner = owner.clone();
                    let menu_mount = menu_mount.clone();
                    let menu_identity = menu_identity.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, app| {
                        let owner = owner.clone();
                        let mount = menu_mount.clone();
                        let identity = menu_identity.clone();
                        window.defer(app, move |window, app| {
                            let _ = owner.update(app, |studio, cx| {
                                if !studio.mount.matches(&mount) || studio.identity != identity {
                                    return;
                                }
                                match action {
                                    Some(FileAction::NewVisual) => studio.new_document(NewKind::Visual, window, cx),
                                    Some(action) => studio.file_action(action, window, cx),
                                    None => studio.new_document(NewKind::Mermaid, window, cx),
                                }
                            });
                        });
                    }));
                }
                menu
            });
        let receipt = ViewModeReceipt { mount: self.mount.clone(), host: self.host.window_id(), native: self.native,
            identity: self.identity.clone(), mode: self.mode };
        let editor = cx.weak_entity();
        let current = self.viewer.as_ref().map(Entity::entity_id);
        let document = viewer::document_key(self);
        let edit_document = document.clone();
        let edit_receipt = receipt.clone();
        let dirty = self.visual_properties_dirty(cx);
        let history = [
            ("Undo", false, self.document.as_ref().is_some_and(DiagramDocumentController::can_undo)),
            ("Redo", true, self.document.as_ref().is_some_and(DiagramDocumentController::can_redo)),
        ];
        let edit_owner = editor.clone();
        let edit = self.jump.bind(Button::new("diagram-studio-edit"), "edit", !locked, cx).label("Edit").disabled(locked)
            .dropdown_menu(move |mut menu, _, _| {
                for (label, redo, available) in history {
                    let owner = edit_owner.clone();
                    let receipt = edit_receipt.clone();
                    let document = edit_document.clone();
                    menu = menu.item(PopupMenuItem::new(label)
                        .disabled(!history_available(locked, dirty, available))
                        .on_click(move |_, window, app| {
                            let owner = owner.clone();
                            let receipt = receipt.clone();
                            let document = document.clone();
                            window.defer(app, move |window, app| {
                                let _ = owner.update(app, |studio, cx| {
                                    if !studio.toolbar_current(&receipt, &document, window, cx) { return; }
                                    let available = studio.document.as_ref().is_some_and(|doc|
                                        if redo { doc.can_redo() } else { doc.can_undo() });
                                    if history_available(locked, studio.visual_properties_dirty(cx), available) {
                                        studio.edit_history(redo, window, cx);
                                    }
                                });
                            });
                        }));
                }
                menu
            });
        let viewer_label = if current.is_some() { "Focus viewer" } else { "Open viewer" };
        let viewer_receipt = receipt.clone();
        let viewer_document = document.clone();
        let viewer_button = Button::new("diagram-open-viewer").label(viewer_label).disabled(locked)
            .on_click(cx.listener(move |studio, _, window, cx| {
                if studio.toolbar_current(&viewer_receipt, &viewer_document, window, cx) {
                    studio.open_or_focus_viewer(current, window, cx);
                }
            }));
        let view = self.jump.bind(Button::new("diagram-studio-view"), "view", !locked, cx).label("View").disabled(locked)
            .dropdown_menu(move |mut menu, _, _| {
                for (label, action, checked) in [
                    ("Source", Some(ViewAction::Source), receipt.mode.is_source()),
                    ("Visual", Some(ViewAction::Visual), receipt.mode == ViewMode::Visual),
                    ("Split", Some(ViewAction::Split), receipt.mode == ViewMode::Split),
                    ("Show preview", Some(ViewAction::ShowPreview), false),
                    (viewer_label, None, false),
                ] {
                    if action.is_some() != is_mermaid { continue; }
                    if matches!(action, Some(ViewAction::ShowPreview)) && !receipt.mode.is_source() { continue; }
                    let owner = editor.clone();
                    let receipt = receipt.clone();
                    let document = document.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(move |_, window, app| {
                        let owner = owner.clone();
                        let receipt = receipt.clone();
                        let document = document.clone();
                        window.defer(app, move |window, app| {
                            let _ = owner.update(app, |studio, cx| {
                                if !studio.toolbar_current(&receipt, &document, window, cx) { return; }
                                match action {
                                    Some(action) => studio.change_view_mode(action, &receipt, window, cx),
                                    None => studio.open_or_focus_viewer(current, window, cx),
                                }
                            });
                        });
                    }));
                }
                menu
            });
        let toolbar = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(self.jump.wrap(file, "file", "File", 0, !locked, cx))
            .child(self.jump.wrap(view, "view", "View", 1, !locked, cx))
            .child(self.jump.wrap(edit, "edit", "Edit", 2, !locked, cx))
            .when(is_mermaid || visual_document.is_some(), |row| row.child(self.jump.button(viewer_button, "viewer", viewer_label, 3, !locked, cx)))
            .child(self.recent_diagrams_toggle(locked, cx))
            .when(is_mermaid, |row| row.child(self.mermaid_graph_controls(locked, cx)))
            .when_some(self.mermaid_preview_recovery_control(locked, cx), |row, control| row.child(control))
            .when(is_mermaid || visual_document.is_some(), |row| row.child(self.export_controls(is_mermaid, locked, cx)))
            .when(is_mermaid || visual_document.is_some(), |row| row.child(self.drawio_controls(is_mermaid, locked, cx)))
            .when(is_mermaid || visual_document.is_some(), |row| row.child(self.template_menu(locked, cx)))
            .when(is_mermaid || visual_document.is_some(), |row| row.child(self.help_examples_menu(locked, cx)))
            .when_some(self.links.active().map(Origin::return_label), |row, label| {
                row.child(
                    self.jump.button(Button::new("diagram-use-in-markdown")
                        .label(label)
                        .disabled(locked)
                        .on_click(cx.listener(|studio, _, window, cx| {
                            studio.return_markdown_source(window, cx);
                        })), "markdown", label, 30, !locked, cx),
                )
            })
            .child(
                self.jump.button(Button::new("diagram-studio-presentation")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .disabled(locked || self.viewer.is_some())
                    .when(self.viewer.is_some(), |button| button.tooltip("Close the viewer before moving Diagram Studio."))
                    .on_click(cx.listener(|studio, _, window, cx| {
                        studio.request_rehost(!studio.popout, window, cx)
                    })), "presentation", if self.popout { "Dock" } else { "Pop Out" }, 31, !locked && self.viewer.is_none(), cx),
            )
            .child(
                self.jump.button(Button::new("diagram-studio-close")
                    .label("Close")
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| studio.close(window, cx))), "close", "Close", 32, !locked, cx),
            );
        let split_enabled = is_mermaid && self.mode == ViewMode::Split;
        let split_panes = match self.split_layout(source_split::SplitSpec::SourcePreview, split_enabled, window, cx) {
            source_split::Layout::Wide(panes) => Some(panes),
            source_split::Layout::Stacked => None,
        };
        let split_frame = source_split_view::Frame::default();
        let inspector_enabled = is_mermaid && !self.mode.is_source() && !self.showing_generic_canvas()
            && self.preview.structural_view().is_some();
        let inspector_layout = self.split_layout(source_split::SplitSpec::InspectorCanvas, inspector_enabled, window, cx);
        let inspector_frame = source_split_view::Frame::default();
        self.bind_visual_height(window, cx);
        let visual_layout = self.split_layout(source_split::SplitSpec::VisualProperties,
            visual_document.is_some() && self.visual_inspector.is_open(), window, cx);
        let visual_frame = source_split_view::Frame::default();
        let mut panes = div().relative().flex().flex_1().min_h_0().min_w_0()
            .when(split_panes.is_none(), |panes| panes.gap_2());
        if let Some(name) = visual_document {
            panes = panes.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .gap_1()
                    .child(Label::new(name).id("diagram-visual-document-name"))
                    .child(self.visual_canvas_view(locked, visual_layout, visual_frame, cx)),
            );
        }
        let width = if self.popout {
            window.viewport_size().width
        } else {
            px(self.attached_width)
        };
        if split_enabled && split_panes.is_none() || split_panes.is_none() && width < px(700.) {
            panes = panes.flex_col();
        }
        if is_mermaid && self.mode != ViewMode::Visual {
            let source_pane = div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .when_some(split_panes, |pane, split| pane.w(px(split.source)).flex_shrink_0())
                    .when(split_panes.is_none(), |pane| pane.flex_1())
                    .child(Label::new("Source").id("diagram-source-heading"))
                    .child(self.source_suggestions(locked, cx))
                    .child(self.mermaid_colors_panel(locked, cx))
                    .child(source_indentation::source_scope(div().flex_1().min_h_0(), cx, Self::source_indentation_action)
                        .child(self.jump.source(Textarea::new(&self.source).disabled(locked).h_full(), &self.source, !locked, cx)));
            panes = panes.child(source_pane);
            if let Some(split) = split_panes {
                panes = panes.child(self.split_grip(source_split::SplitSpec::SourcePreview, split, split_frame.clone(), cx));
            }
        }
        if is_mermaid && !self.mode.is_source() {
            let frame = self.preview.frame();
            panes = panes.child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .when_some(split_panes, |pane, split| pane.w(px(split.preview)).flex_shrink_0())
                    .when(split_panes.is_none(), |pane| pane.flex_1())
                    .track_focus(&self.preview_focus)
                    .child(Label::new("Visual").id("diagram-preview-heading"))
                    .when(self.mode == ViewMode::Visual, |pane| pane.child(self.mermaid_colors_panel(locked, cx)))
                    .when(self.preview.pending(), |pane| {
                        pane.child(Label::new("Rendering preview…").id("diagram-preview-pending"))
                    })
                    .when_some(self.preview.error().map(str::to_owned), |pane, error| {
                        pane.child(Label::new(error).id("diagram-preview-error"))
                    })
                    .when_some(frame, |pane, (_, stale)| {
                        pane.when(stale && (!self.showing_generic_canvas() || self.preview.generic_view().is_some()), |pane| {
                            pane.child(Label::new("Showing last good preview").id("diagram-preview-stale"))
                        })
                    })
                    .when_some(self.structural_editor_preview(locked, matches!(inspector_layout, source_split::Layout::Stacked), cx), |pane, editor| {
                        pane.child(self.structural_workspace(editor, inspector_layout, inspector_frame.clone(), locked, cx))
                    })
                    .when_some(self.generic_editor_preview(locked, cx), |pane, editor| {
                        pane.child(editor)
                    }),
            );
        }
        if split_enabled {
            panes = panes.child(self.split_measurement(source_split::SplitSpec::SourcePreview, split_panes, split_frame, cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .track_focus(&self.focus)
            .key_context("DiagramStudioPane")
            .capture_key_down(cx.listener(Self::document_shortcut))
            .child(toolbar)
            .when_some(self.recent_diagrams_panel(locked, cx), |panel, recents| panel.child(recents))
            .when_some(self.drawio_export_panel(locked, cx), |panel, review| panel.child(review))
            .when(self.pending(), |panel| {
                panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Label::new("Save changes to the current diagram?").id("diagram-close-decision"))
                        .child(
                            div().flex().gap_1().children(
                                [
                                    ("diagram-dirty-save", "Save", TransitionDecision::Save),
                                    (
                                        "diagram-dirty-discard",
                                        "Discard",
                                        TransitionDecision::Discard,
                                    ),
                                    ("diagram-dirty-cancel", "Cancel", TransitionDecision::Cancel),
                                ]
                                .into_iter().enumerate().map(|(order, (id, label, decision))| {
                                    self.jump.button(Button::new(id).label(label).on_click(cx.listener(
                                        move |studio, _, window, cx| {
                                            studio.file_action(
                                                FileAction::Resolve(decision),
                                                window,
                                                cx,
                                            )
                                        },
                                    )), id, label, order as u64, true, cx)
                                }),
                            ),
                        ),
                )
            })
            .children(diagram_notices(self.message.clone(), self.geometry_error.clone())
                .map(|(id, text)| Label::new(text).id(id)))
            .child(panes)
            .children(publisher)
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn diagram_notices_keep_distinct_ids_for_equal_text() {
        let notices: Vec<_> = super::diagram_notices(Some("Same text".into()), Some("Same text".into())).collect();
        assert_eq!(notices.len(), 2);
        assert_ne!(notices[0].0, notices[1].0);
        let geometry_only: Vec<_> = super::diagram_notices(None, Some("Same text".into())).collect();
        assert_eq!(geometry_only[0].0, notices[1].0);
    }

    #[::core::prelude::v1::test]
    fn gesture_diagram_requires_exact_published_rank_and_provider() {
        use super::{gesture_diagram_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::{plugin::Plugin, plugins::diagram_studio::DiagramStudioPlugin};
        use std::collections::{HashMap, HashSet};
        for query in ["diagram studio", "  Diagram Studio\t", "kind:diagram diagram studio"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: DiagramStudioPlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("diagram_studio".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 3;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_diagram_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_diagram_row_current(&results, query, &row, 2, None, None));
            assert!(!gesture_diagram_row_current(&results, "diagram studio help", &row, 3, None, None));
            assert!(!gesture_diagram_row_current(&results, query, &row, 3, Some(&HashSet::new()), None));
            let caps = HashMap::from([("diagram_studio".into(), Vec::new())]);
            assert!(!gesture_diagram_row_current(&results, query, &row, 3, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_diagram_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_diagram_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.action.args = Some("unexpected".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_diagram_row_current(&results, query, &forged, 3, None, None));
        }
        let query = "!kind:diagram diagram studio";
        let (effective, _) = multi_launcher::common::query::split_action_filters(query);
        let row = LauncherSearchResult { action: DiagramStudioPlugin.search(&effective).remove(0),
            origin: LauncherResultOrigin::Provider("diagram_studio".into()), display_label: None, hide_description: false };
        let mut results = LauncherSearchResults::default();
        results.query = query.into();
        results.generation = 3;
        results.actions.push(row.clone());
        assert!(!gesture_diagram_row_current(&results, query, &row, 3, None, None));
    }

    #[::core::prelude::v1::test]
    fn gesture_diagram_rollback_preserves_superseding_owner_or_popup() {
        use super::diagram_gesture_restore_current;
        assert!(diagram_gesture_restore_current(1, Some(1), false, true));
        assert!(!diagram_gesture_restore_current(1, Some(2), false, true));
        assert!(!diagram_gesture_restore_current(1, Some(1), true, true));
        assert!(!diagram_gesture_restore_current(1, Some(1), false, false));
        assert!(!diagram_gesture_restore_current(1, None, false, true));
    }

    use super::{DiagramDocumentController, MermaidFile, PreparedMermaidImport, TransitionDecision, TransitionOutcome, accept_prepared_mermaid_import, mermaid_import_target};
    use super::{PreviewMode, ViewAction, ViewMode};
    use crate::gpui_frontend::{InstalledSearchRoute, classify_installed_search_command};
    use multi_launcher::actions::Action;
    use multi_launcher::commands::{ActivationSource, Command, DialogCommand, parse_command};

    #[::core::prelude::v1::test]
    fn diagram_menus_reserve_popup_escape_and_block_dirty_or_unavailable_history() {
        assert!(super::menu_owns_escape("escape", true));
        assert!(!super::menu_owns_escape("escape", false));
        assert!(!super::menu_owns_escape("enter", true));
        assert!(super::history_available(false, false, true));
        assert!(!super::history_available(true, false, true));
        assert!(!super::history_available(false, true, true));
        assert!(!super::history_available(false, false, false));
    }

    #[::core::prelude::v1::test]
    fn mermaid_view_mode_transition_matrix_restores_the_last_preview() {
        use ViewMode::{Source, Split, Visual};
        let source_split = Source { restore: PreviewMode::Split };
        let source_visual = Source { restore: PreviewMode::Visual };
        assert_eq!(ViewMode::default(), Split);
        let actions = [ViewAction::Source, ViewAction::Split, ViewAction::Visual, ViewAction::ShowPreview];
        for (before, expected) in [
            (Split, [source_split, Split, Visual, Split]),
            (Visual, [source_visual, Split, Visual, Visual]),
            (source_split, [source_split, Split, Visual, Split]),
            (source_visual, [source_visual, Split, Visual, Visual]),
        ] {
            for (action, after) in actions.into_iter().zip(expected) {
                assert_eq!(before.apply(action), after);
            }
        }
        assert_eq!(Visual.apply(ViewAction::Source).apply(ViewAction::Source).apply(ViewAction::ShowPreview), Visual);
        assert_eq!(Visual.apply(ViewAction::Source).apply(ViewAction::Split).apply(ViewAction::Source)
            .apply(ViewAction::ShowPreview), Split);
    }

    #[::core::prelude::v1::test]
    fn diagram_source_return_rejects_changed_drafts_and_other_origins() {
        use multi_launcher::diagram::DiagramSourceCopy;
        let origin = super::DiagramSourceCopyOrigin::fresh();
        let other = super::DiagramSourceCopyOrigin::fresh();
        let mut document = DiagramDocumentController::new();
        let source = "flowchart TD\nA --> B";
        let copy = DiagramSourceCopy::new(source).unwrap().with_origin(origin.clone());
        assert_eq!(document.request_source_copy(copy).unwrap(), TransitionOutcome::Applied);
        let revision = document.session().unwrap().revision();
        assert!(super::source_return_current(&document, &origin, revision, source));
        assert!(!super::source_return_current(&document, &other, revision, source));
        assert!(!super::source_return_current(&document, &origin, revision, "different"));
        document.replace_source("flowchart TD\nA --> C").unwrap();
        assert!(!super::source_return_current(&document, &origin, revision, source));
        document.replace_source(source).unwrap();
        assert!(!super::source_return_current(&document, &origin, revision, source));
    }

    #[test]
    fn diagram_studio_typed_action_uses_the_installed_dialog_route() {
        let action = Action {
            label: "Diagram Studio".into(),
            desc: String::new(),
            action: "diagram:studio".into(),
            args: None,
        };
        let invocation = parse_command(action, None, ActivationSource::Click).unwrap();
        assert!(matches!(
            invocation.command,
            Command::Dialog(DialogCommand::DiagramStudio)
        ));
        assert!(matches!(
            classify_installed_search_command(&invocation.command, ActivationSource::Click),
            Ok(InstalledSearchRoute::DiagramStudio)
        ));
    }

    #[test]
    fn diagram_mermaid_import_selected_path_preserves_malformed_source_and_dirty_transition() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("source.mmd");
        let source = "\u{feff}%% 図\r\nflowchart TD\r\nA --> [\r\n";
        std::fs::write(&path, source).unwrap();
        let mut document = DiagramDocumentController::new();
        let live = "flowchart TD\n  A --> B\n";
        document.replace_source(live).unwrap();
        let prepare = || PreparedMermaidImport::read(MermaidFile::new(&path).unwrap()).unwrap();
        let expected = mermaid_import_target(&document).unwrap();
        assert_eq!(accept_prepared_mermaid_import(&mut document, prepare(), expected, false).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.pending_transition(), None);
        assert_eq!(document.session().unwrap().draft(), live);
        assert_eq!(accept_prepared_mermaid_import(&mut document, prepare(), expected, true).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.session().unwrap().draft(), live);
        assert_eq!(document.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.session().unwrap().draft(), live);
        document.replace_source("flowchart TD\n  C --> D\n").unwrap();
        assert_eq!(accept_prepared_mermaid_import(&mut document, prepare(), expected, true).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.session().unwrap().draft(), "flowchart TD\n  C --> D\n");
        let current = mermaid_import_target(&document).unwrap();
        assert_eq!(accept_prepared_mermaid_import(&mut document, prepare(), current, true).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Discard).unwrap(), TransitionOutcome::Applied);
        assert_eq!(document.session().unwrap().draft(), source);
        assert!(document.path().is_none());
    }
}
impl RootWindow {
    pub(super) fn gesture_diagram_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "diagram_studio")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_diagram_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_diagram(&mut self, receipt: gesture_query::GestureDiagramOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.current(self, cx) || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility,
                self.root_visibility.request_revision.load(Ordering::Acquire), Some(native), false) { return; }
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        let existing = self.diagram_studio.clone();
        if let Some(popup) = &self.diagram_studio_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || !state.gesture_idle(cx) || !state.mounted(popup.window.window_id(), true) { return; }
            let mount = state.mount.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx|
                diagram_gesture_popup_current(view, &mount, target, window, cx)).unwrap_or(false);
            if !target_current || !receipt.current(self, cx)
                || !self.diagram_studio.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.diagram_studio_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
                || !focus.is_focused(window) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let guard = Arc::new(AtomicU64::new(1));
            let source_dialog_clear = !window.has_active_dialog(cx);
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !source_dialog_clear || !activate_for_secondary_window_if(&guard, 1, target, Some(native.identity), &||
                mount.is_current() && receipt.current(self, app) && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack()) && focus.is_focused(source_window)
                    && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx) && root.diagram_studio_source_retained(&source, cx)
                    && root.diagram_studio.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                    && root.diagram_studio_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if diagram_gesture_popup_current(view, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) { view.focus_host(window, cx); }
                });
            }).detach();
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.gesture_open.is_some() || !view.gesture_idle(cx)
                || (view.open && !view.mounted(window.window_handle().window_id(), false))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        if let Some(view) = existing.as_ref().filter(|view| view.read(cx).open) {
            self.raise_diagram_studio_workspace(window, cx);
            view.update(cx, |view, cx| view.focus_host(window, cx));
            cx.notify();
            return;
        }
        let popout = multi_launcher::settings::UtilityToolKey::parse(KEY).ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let recent_index_path = self.app_data_root.path().join("diagram-recents.json");
        let view = cx.new(|cx| DiagramStudio::new(root, admission, Some(native), recent_index_path, window, cx));
        self.diagram_studio = Some(view.clone());
        if !popout {
            self.raise_diagram_studio_workspace(window, cx);
            view.update(cx, |view, cx| view.focus_host(window, cx));
            cx.notify();
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let mount = view.update(cx, |view, cx| {
            view.rehosting = true;
            view.provisional_open = Some(ProvisionalDiagramOpen { owner: cx.entity().entity_id(), previous: existing, mount: view.mount.clone() });
            view.gesture_open = Some(GestureDiagramOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard });
            view.mount.clone()
        });
        // The caller still leases the root Window. Start after its lease ends.
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && root.diagram_studio_popup.is_none()
                    && root.diagram_studio.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        let studio = view.read(app);
                        studio.rehosting && studio.mounted(source.host.window_id(), false) && studio.native == Some(source.native)
                            && mount.matches(&studio.mount)
                            && studio.provisional_open.as_ref().is_some_and(|open| open.owner == view.entity_id() && open.mount.matches(&mount))
                            && studio.gesture_open.is_some() && studio.gesture_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    root.start_hosted_rehost::<DiagramStudio>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |studio, cx| {
                    if mount.is_current() && mount.matches(&studio.mount) && !studio.popout
                        && studio.provisional_open.as_ref().is_some_and(|open| open.owner == cx.entity().entity_id() && open.mount.matches(&mount))
                        && (!current || !studio.rehosting) {
                        studio.rehosting = false;
                        studio.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_diagram_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() {
            return;
        }
        if let Some(view) = self
            .diagram_studio
            .clone()
            .filter(|view| view.read(cx).open)
        {
            if let Some(popup) = self.diagram_studio_popup.as_ref() {
                let host = popup.window;
                let _ = host.update(cx, |_, window, cx| {
                    window.activate_window();
                    view.update(cx, |studio, cx| studio.focus_host(window, cx));
                });
            } else {
                self.raise_diagram_studio_workspace(window, cx);
            }
            return;
        }
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let native = self.native_window;
        let recent_index_path = self.app_data_root.path().join("diagram-recents.json");
        let view = cx.new(|cx| DiagramStudio::new(root, admission, native, recent_index_path, window, cx));
        self.diagram_studio = Some(view.clone());
        self.raise_diagram_studio_workspace(window, cx);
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

    pub(super) fn focus_diagram_studio_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.diagram_studio.clone() else {
            return false;
        };
        if !view
            .read(cx)
            .accepts_dock(receipt, window.window_handle().window_id())
        {
            return false;
        }
        self.raise_diagram_studio_workspace(window, cx);
        view.update(cx, |view, cx| view.focus_host(window, cx));
        true
    }

    pub(super) fn diagram_studio_blocks_close(&self, cx: &App) -> bool {
        self.diagram_studio
            .as_ref()
            .is_some_and(|view| view.read(cx).blocks_root_close(cx))
            || self.diagram_viewer_retiring.iter().any(|window| window.native_window.is_none_or(native_window_is_valid))
    }

    pub(super) fn diagram_studio_focus_is_active(&self, window: &Window, cx: &App) -> bool {
        self.diagram_studio
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx))
    }

    pub(super) fn shutdown_diagram_studio(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.diagram_studio.take() {
            view.update(cx, |studio, cx| studio.shutdown(cx));
        }
        self.floating_workspace.unmount(FLOATING_KEY);
        self.floating_workspace.unmount(VIEWER_KEY);
    }
}
