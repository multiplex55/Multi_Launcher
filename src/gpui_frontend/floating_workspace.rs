//! Geometry, stacking and pointer ownership for attached GPUI utility windows.
//!
//! Window content remains owned by its retained feature view. This module owns
//! only the window's presentation state and guards input against
//! stale mounts.

use super::{AppliedWindowSize, FloatingWorkspacePointerPayload, PreferredWindowSize, RootWindow};
use super::gpui::{
    Context, DispatchPhase, Div, Empty, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, Role, SharedString, Stateful,
    WeakEntity, canvas, div, px,
};
use gpui_kit::{AppContext, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled};

// Matches the pinned GPUI drag threshold for release before its next move event.
const POINTER_DRAG_THRESHOLD: f32 = 2.0;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum FloatingWindowKey {
    Help(super::help_frames::Kind),
    Calendar,
    CalendarChild,
    HashGenerator,
    QrGenerator,
    TableUtility,
    ConvertPanel,
    DateTimeStudio,
    PasswordGenerator,
    ScreenRecorderSetup,
    ImageCompare,
    Brightness,
    Volume,
    MouseSettings,
    CpuList,
    DataHealth,
    QuickNotes(QuickNotesWindowId),
    NoteEditor(NoteEditorWindowId),
    NoteGraph,
    NoteImageViewer(super::gpui::EntityId),
    NotePrint(super::gpui::EntityId),
    CalculationReference,
    CalculationDependencies,
    CalculationSensitivity,
    CalculationCharts,
    NoteForm(super::gpui::EntityId),
    CalculationPad,
    ClipboardModify(ClipboardModifyWindowId),
    Snippets(SnippetsWindowId),
    MultiManager,
    MultiManagerPaths,
    PluginEditor,
    Settings,
    AppEditor,
    AppEditorForm(AppEditorFormWindowId),
    FolderBookmarkForm(FolderBookmarkFormKind),
    TempfileCreate,
    TempfileAlias,
    Timer,
    TodoView,
    TodoQuickAdd,
    MouseGestures,
    MouseGestureSettings,
    DashboardEditor,
    Favorites,
    LegacyMacros,
    JsonUtility,
    XmlToolkit,
    RegexTester,
    MarkdownStudio,
    DiagramStudio,
    DiagramViewer,
    ScreenshotEditor(u64),
    PinboardList,
    NotificationInbox,
    ImageCrop,
    OcrResults,
    PasteSequences,
    HotkeyDirectory,
    MkMacro,
    MkMacroCatalog,
    MkMacroActionEditor,
    MkMacroRecordingReview,
    MkMacroWindowPicker,
    MkMacroRecordingAnnotation,
    MkMacroStepSearch,
    FileSearch,
    FolderSize,
    FileLock,
    Diff,
    BatchRename,
    SearchReplace,
    #[cfg(windows)]
    FileOperationsCenter,
    ExplorerTabs,
    TodoList,
    HotFolder,
    UnusedNoteAssets,
    NoteTemplates,
    DuplicateFinder,
    #[cfg(windows)]
    ZipExtractor,
    FilePreview,
    TimerFinished,
    SnippetFill,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum FolderBookmarkFormKind {
    FolderAlias,
    BookmarkAdd,
    BookmarkAlias,
}

pub(super) const CALCULATION_PAD_WINDOW: FloatingWindowKey = FloatingWindowKey::CalculationPad;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct NoteEditorWindowId(pub u64);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct QuickNotesWindowId(pub u64);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct ClipboardModifyWindowId(pub u64, pub u64);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct SnippetsWindowId(pub u64, pub u64);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct AppEditorFormWindowId(pub u64, pub u64);

pub(super) const HASH_GENERATOR_WINDOW: FloatingWindowKey = FloatingWindowKey::HashGenerator;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct MountIdentity {
    pub generation: u64,
    pub session_epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PointerKind {
    Move,
    Resize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct PointerCapturePayload {
    pub window: FloatingWindowKey,
    pub mount: MountIdentity,
    pub sequence: u64,
    pub kind: PointerKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FloatingRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FittedFloatingRect {
    pub requested: FloatingRect,
    pub fitted: FloatingRect,
}

impl FittedFloatingRect {
    /// A utility's size cap need not reduce its movement area. Keep the
    /// requested dimensions for persistence and future viewport expansion.
    pub(super) fn fit_capped(
        requested: FloatingRect,
        maximum: AppliedWindowSize,
        viewport: AppliedWindowSize,
    ) -> Self {
        let capped = FloatingRect {
            width: requested.width.min(maximum.width),
            height: requested.height.min(maximum.height),
            ..requested
        };
        Self { requested, fitted: fit_rect(capped, viewport) }
    }

    /// Painting is relative to the workspace element. Capture geometry stays
    /// in the window's placement coordinates.
    pub fn relative_to(mut self, origin: Point<Pixels>) -> Self {
        self.fitted.x -= origin.x.as_f32();
        self.fitted.y -= origin.y.as_f32();
        self
    }

    pub fn fit_title_only(mut self, title_height: f32, viewport: AppliedWindowSize) -> Self {
        self.fitted = fit_rect(FloatingRect { height: title_height, ..self.requested }, viewport);
        self
    }

    pub(super) fn fit_compact_title(mut self, title: PreferredWindowSize, viewport: AppliedWindowSize) -> Self {
        self.fitted = fit_rect(FloatingRect {
            width: title.width,
            height: title.height,
            ..self.requested
        }, viewport);
        self
    }

    pub fn drag_visible_size(mut self) -> Self {
        self.requested.width = self.fitted.width;
        self.requested.height = self.fitted.height;
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ActivePointerCapture {
    pub payload: PointerCapturePayload,
    pointer_x: f32,
    pointer_y: f32,
    start_x: f32,
    start_y: f32,
    width: f32,
    height: f32,
    moved: bool,
}

impl ActivePointerCapture {
    pub fn starting_size(&self) -> PreferredWindowSize {
        PreferredWindowSize { width: self.width, height: self.height }
    }
}

fn fills_client_on_oversize(key: FloatingWindowKey) -> bool {
    use FloatingWindowKey::*;
    matches!(key, TableUtility | ConvertPanel | DateTimeStudio | PasswordGenerator
        | ScreenRecorderSetup | ImageCompare | Brightness | Volume | CpuList | DataHealth | SnippetFill)
}

pub(super) fn has_client_size_cap(key: FloatingWindowKey) -> bool {
    use FloatingWindowKey::*;
    fills_client_on_oversize(key)
        || matches!(key, Help(_) | QrGenerator | NoteGraph | AppEditor | AppEditorForm(_) | FolderBookmarkForm(_))
}

/// Keep the full request for a click, an outward drag against the cap or a
/// drag back to the starting point. Commit only a visibly changed frame.
fn resize_from_visible(
    requested: PreferredWindowSize,
    delta: (f32, f32),
    minimum: PreferredWindowSize,
    maximum: PreferredWindowSize,
) -> PreferredWindowSize {
    use multi_launcher::settings::utility_dialog_sizes::MIN_DIMENSION;
    if maximum.width < MIN_DIMENSION || maximum.height < MIN_DIMENSION { return requested; }
    let width = requested.width.min(maximum.width);
    let height = requested.height.min(maximum.height);
    let next = PreferredWindowSize {
        width: (width + delta.0).clamp(minimum.width.min(maximum.width), maximum.width),
        height: (height + delta.1).clamp(minimum.height.min(maximum.height), maximum.height),
    };
    if (next.width - width).abs() <= 1. && (next.height - height).abs() <= 1. {
        requested
    } else {
        // A viewport narrower or shorter than the tool minimum can only
        // constrain that axis temporarily. Never persist the forced fit.
        PreferredWindowSize {
            width: if maximum.width < minimum.width { requested.width } else { next.width },
            height: if maximum.height < minimum.height { requested.height } else { next.height },
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct FloatingWindowState {
    key: FloatingWindowKey,
    mount: Option<MountIdentity>,
    x: f32,
    y: f32,
    preferred_size: Option<PreferredWindowSize>,
    automatic_size: Option<PreferredWindowSize>,
    client_rect: Option<FloatingRect>,
    initial_client_sibling: Option<(FloatingWindowKey, MountIdentity)>,
    stack_order: u64,
}

#[derive(Default)]
pub(super) struct FloatingWorkspace {
    windows: Vec<FloatingWindowState>,
    focused: Option<FloatingWindowKey>,
    pointer_capture: Option<ActivePointerCapture>,
    reserved_captures: Vec<PointerCapturePayload>,
    next_stack_order: u64,
    next_capture_sequence: u64,
    client_viewport: Option<AppliedWindowSize>,
}

impl FloatingWorkspace {
    pub(super) fn resize_maximum(
        &self, key: FloatingWindowKey, maximum: PreferredWindowSize, viewport: AppliedWindowSize,
    ) -> PreferredWindowSize {
        let client = self.client_viewport.unwrap_or(viewport);
        let cap = match key {
            FloatingWindowKey::QrGenerator => super::qr_generator::frame_maximum(client),
            FloatingWindowKey::NoteGraph => super::note_graph::frame_maximum(client, viewport),
            // The caller supplies the same client or body viewport used for painting.
            _ if has_client_size_cap(key) => viewport,
            _ => return maximum,
        };
        PreferredWindowSize { width: cap.width.min(maximum.width), height: cap.height.min(maximum.height) }
    }

    pub(super) fn keyboard_resize_size(
        key: FloatingWindowKey, before: PreferredWindowSize, delta: (f32, f32),
        minimum: PreferredWindowSize, maximum: PreferredWindowSize,
    ) -> PreferredWindowSize {
        if has_client_size_cap(key) {
            return resize_from_visible(before, delta, minimum, maximum);
        }
        PreferredWindowSize {
            width: (before.width + delta.0).clamp(minimum.width, maximum.width),
            height: (before.height + delta.1).clamp(minimum.height, maximum.height),
        }
    }

    pub fn set_client_viewport(&mut self, viewport: AppliedWindowSize) {
        self.client_viewport = Some(viewport);
    }

    fn uses_client_coordinates(key: FloatingWindowKey) -> bool {
        fills_client_on_oversize(key) || matches!(
            key,
            FloatingWindowKey::QrGenerator
                | FloatingWindowKey::NoteEditor(_)
                | FloatingWindowKey::QuickNotes(_)
                | FloatingWindowKey::MultiManager
                | FloatingWindowKey::MultiManagerPaths
                | FloatingWindowKey::FileSearch
                | FloatingWindowKey::MkMacroWindowPicker
                | FloatingWindowKey::MkMacroRecordingAnnotation
                | FloatingWindowKey::MkMacroStepSearch
                | FloatingWindowKey::MkMacroRecordingReview
                | FloatingWindowKey::CalculationPad
                | FloatingWindowKey::CalculationReference
                | FloatingWindowKey::CalculationDependencies
                | FloatingWindowKey::CalculationSensitivity
                | FloatingWindowKey::CalculationCharts
                | FloatingWindowKey::Settings
                | FloatingWindowKey::PluginEditor
                | FloatingWindowKey::MouseGestureSettings
                | FloatingWindowKey::TodoView
                | FloatingWindowKey::TodoQuickAdd
                | FloatingWindowKey::TempfileCreate
                | FloatingWindowKey::DashboardEditor
                | FloatingWindowKey::Timer
                | FloatingWindowKey::TimerFinished
        )
    }

    pub fn client_viewport_for(&self, key: FloatingWindowKey) -> Option<AppliedWindowSize> {
        Self::uses_client_coordinates(key).then_some(self.client_viewport).flatten()
    }

    pub fn fit_client_window(
        &mut self,
        key: FloatingWindowKey,
        preferred: PreferredWindowSize,
        collapsed_title_height: Option<f32>,
    ) -> Option<FittedFloatingRect> {
        self.fit_client_window_rect(key, preferred, collapsed_title_height, None)
    }

    pub fn fit_client_window_with_compact_title(
        &mut self,
        key: FloatingWindowKey,
        preferred: PreferredWindowSize,
        title: Option<PreferredWindowSize>,
    ) -> Option<FittedFloatingRect> {
        self.fit_client_window_rect(key, preferred, None, title)
    }

    pub fn fit_dashboard_editor_client_window(
        &mut self,
        automatic: Option<PreferredWindowSize>,
        fallback: PreferredWindowSize,
        compact_title: Option<PreferredWindowSize>,
    ) -> Option<FittedFloatingRect> {
        let key = FloatingWindowKey::DashboardEditor;
        let index = self.window_index(key)?;
        if let Some(automatic) = automatic {
            // Keep the un-clamped content request separate from explicit
            // pointer/keyboard/remembered size and compact title geometry.
            self.windows[index].automatic_size = Some(automatic);
            self.settle_dashboard_editor_initial_beside(index, automatic);
        }
        let preferred = self.preferred_size(key, fallback);
        self.fit_client_window_with_compact_title(key, preferred, compact_title)
    }

    fn fit_client_window_rect(
        &mut self,
        key: FloatingWindowKey,
        preferred: PreferredWindowSize,
        collapsed_title_height: Option<f32>,
        compact_title: Option<PreferredWindowSize>,
    ) -> Option<FittedFloatingRect> {
        let available = self.client_viewport_for(key)?;
        let index = self.window_index(key)?;
        self.windows[index].mount?;
        if self.windows[index].client_rect.is_none() {
            let visible = self.windows.iter().filter_map(|window| {
                window.mount?;
                window.client_rect
            });
            let (x, y) = match key {
                FloatingWindowKey::MkMacroWindowPicker => (
                    (available.width - preferred.width).max(0.0),
                    (available.height - preferred.height).max(0.0),
                ),
                FloatingWindowKey::MkMacroRecordingAnnotation | FloatingWindowKey::MkMacroStepSearch => {
                    let beside_manager = self.windows.iter().any(|window| {
                        window.key == FloatingWindowKey::MkMacro && window.mount.is_some()
                    });
                    let x = if beside_manager { (available.width - preferred.width - 17.0).max(0.0) } else { 17.0 };
                    (x, 16.0)
                },
                FloatingWindowKey::PluginEditor => (0.0, 16.0),
                FloatingWindowKey::MouseGestureSettings => (16.0, 16.0),
                FloatingWindowKey::SnippetFill => (
                    (available.width - preferred.width).max(0.0) / 2.0,
                    (available.height - preferred.height).max(0.0) / 2.0,
                ),
                FloatingWindowKey::TimerFinished => {
                    let initial = (16.0, 16.0);
                    let plugin = self.windows.iter().find(|window| {
                        window.key == FloatingWindowKey::PluginEditor && window.mount.is_some()
                    }).and_then(|window| window.client_rect);
                    if let Some(plugin) = plugin.filter(|plugin| {
                        plugin.x < initial.0 + preferred.width && plugin.x + plugin.width > initial.0
                            && plugin.y < initial.1 + preferred.height && plugin.y + plugin.height > initial.1
                    }) {
                        let below = plugin.y + plugin.height + 16.0;
                        if below + preferred.height <= available.height {
                            (initial.0, below)
                        } else {
                            automatic_client_position(available, visible)
                        }
                    } else {
                        initial
                    }
                }
                _ => automatic_client_position(available, visible),
            };
            self.windows[index].x = x;
            self.windows[index].y = y;
        }
        let mut geometry = self.fitted_rect(key, preferred, available)?;
        if let Some(height) = collapsed_title_height {
            geometry = geometry.fit_title_only(height, available);
        } else if let Some(title) = compact_title {
            geometry = geometry.fit_compact_title(title, available);
        } else if key == FloatingWindowKey::TempfileCreate {
            // The stock form grows past its stored minimum to fit the labels,
            // help and footer. The content editor uses the remaining height.
            let content_minimum = if geometry.fitted.width < 350.0 { 218.0 } else { 204.0 };
            geometry.fitted = fit_rect(
                FloatingRect {
                    height: geometry.requested.height.max(content_minimum),
                    ..geometry.requested
                },
                available,
            );
        }
        self.windows[index].client_rect = Some(geometry.fitted);
        Some(geometry)
    }

    /// A compact title should stay under the pointer even when the expanded
    /// frame had to be clamped away from its automatic client position.
    pub(super) fn prepare_title_toggle(
        &mut self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        collapsing: bool,
    ) -> bool {
        let Some(index) = self.window_index(key) else { return false; };
        let state = &mut self.windows[index];
        if state.mount != Some(mount) {
            return false;
        }
        if collapsing {
            let Some(visible) = state.client_rect else { return false; };
            state.x = visible.x;
            state.y = visible.y;
        }
        self.clear_capture_for(key);
        self.raise(key)
    }

    /// Keep the largest automatic content request until retirement or a host
    /// transition that explicitly resets the window's automatic size.
    /// Explicit resize dimensions still take precedence when the frame is fitted.
    pub fn fit_content_sized_client_window(
        &mut self,
        key: FloatingWindowKey,
        content_size: PreferredWindowSize,
        collapsed_title_height: Option<f32>,
    ) -> Option<FittedFloatingRect> {
        let index = self.window_index(key)?;
        let state = &mut self.windows[index];
        let previous = state.automatic_size.unwrap_or(content_size);
        let automatic_size = PreferredWindowSize {
            width: previous.width.max(content_size.width),
            height: previous.height.max(content_size.height),
        };
        state.automatic_size = Some(automatic_size);
        self.fit_client_window(key, automatic_size, collapsed_title_height)
    }

    fn is_passive_window(key: FloatingWindowKey) -> bool {
        matches!(key, FloatingWindowKey::TimerFinished)
    }

    fn top_interactive_mounted(&self) -> Option<FloatingWindowKey> {
        self.windows
            .iter()
            .filter(|window| window.mount.is_some() && !Self::is_passive_window(window.key))
            .max_by_key(|window| window.stack_order)
            .map(|window| window.key)
    }

    /// Mounting a new native/GPUI view keeps its internal position while
    /// invalidating input issued by the replaced view.
    pub fn mount(&mut self, key: FloatingWindowKey, mount: MountIdentity) {
        self.mount_at_initial_position(key, mount, None);
    }

    /// A compact Note returning from its native host starts a new automatic
    /// size request at the retained position. Manual dimensions always win.
    pub(super) fn mount_docked_note(
        &mut self,
        id: NoteEditorWindowId,
        mount: MountIdentity,
        details_visible: bool,
    ) {
        let key = FloatingWindowKey::NoteEditor(id);
        if !details_visible && let Some(index) = self.window_index(key) {
            let state = &mut self.windows[index];
            if state.mount.is_none() && state.preferred_size.is_none() {
                state.automatic_size = None;
            }
        }
        self.mount(key, mount);
    }

    pub fn mount_at_initial_position(
        &mut self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        initial_position: Option<(f32, f32)>,
    ) {
        if self.update_mount(key, mount, initial_position) {
            self.raise(key);
        }
    }

    /// Place a new client-area child near its painted sibling.
    /// Keep previously fitted geometry on reopen or host rebind.
    pub(super) fn mount_client_beside(
        &mut self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        sibling: FloatingWindowKey,
        preferred: PreferredWindowSize,
    ) {
        let initial = self.window_index(key).is_none();
        let sibling_state = initial.then(|| self.window_index(sibling)).flatten()
            .map(|index| self.windows[index]);
        let placement = (|| {
            let viewport = self.client_viewport_for(key)?;
            let state = sibling_state?;
            state.mount?;
            let sibling_rect = state.client_rect?;
            let (x, y) = if key == FloatingWindowKey::DashboardEditor {
                self.dashboard_editor_initial_position(viewport)
            } else {
                adjacent_right_position(sibling_rect, preferred, viewport, 16.0)?
            };
            Some(FloatingRect { x, y, width: preferred.width, height: preferred.height })
        })();
        self.mount_at_initial_position(key, mount, placement.map(|rect| (rect.x, rect.y)));
        if initial && let Some(index) = self.window_index(key) {
            self.windows[index].client_rect = placement;
            if key == FloatingWindowKey::DashboardEditor {
                self.windows[index].initial_client_sibling = sibling_state
                    .and_then(|state| state.mount.map(|mount| (sibling, mount)));
            }
        }
    }

    fn settle_dashboard_editor_initial_beside(&mut self, index: usize, automatic: PreferredWindowSize) {
        let key = FloatingWindowKey::DashboardEditor;
        if self.pointer_capture.is_some_and(|capture| capture.payload.window == key) {
            return;
        }
        let Some((sibling, mount)) = self.windows[index].initial_client_sibling.take() else {
            return;
        };
        if self.windows[index].preferred_size.is_some() || !self.is_mounted(sibling, mount) {
            return;
        }
        let Some(available) = self.client_viewport_for(key) else { return; };
        let (x, y) = self.dashboard_editor_initial_position(available);
        let state = &mut self.windows[index];
        state.x = x;
        state.y = y;
        state.client_rect = Some(FloatingRect { x, y, width: automatic.width, height: automatic.height });
    }

    fn dashboard_editor_initial_position(&self, available: AppliedWindowSize) -> (f32, f32) {
        let (x, y) = automatic_client_position(available, self.windows.iter().filter_map(|window| {
            (window.key != FloatingWindowKey::DashboardEditor && window.mount.is_some())
                .then_some(window.client_rect)
                .flatten()
        }));
        // egui constrains a new Area while it still has Spacing::default_area_size.
        // The Dashboard Editor then shrinks to its intrinsic size at that same origin.
        let initial = fit_rect(FloatingRect { x, y, width: 600.0, height: 400.0 }, available);
        (initial.x, initial.y)
    }

    fn update_mount(
        &mut self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        initial_position: Option<(f32, f32)>,
    ) -> bool {
        let index = self.window_index(key).unwrap_or_else(|| {
            let stagger = self.windows.len() as f32 * 24.0;
            let (x, y) = initial_position.unwrap_or_else(|| match key {
                FloatingWindowKey::PasteSequences | FloatingWindowKey::MkMacro | FloatingWindowKey::FileSearch => (16.0, 12.0),
                FloatingWindowKey::MkMacroRecordingReview => (48.0, 36.0),
                FloatingWindowKey::FilePreview => (36.0, 32.0),
                _ => (20.0 + stagger, 20.0 + stagger),
            });
            self.windows.push(FloatingWindowState {
                key,
                mount: None,
                x,
                y,
                preferred_size: None,
                automatic_size: None,
                client_rect: None,
                initial_client_sibling: None,
                stack_order: 0,
            });
            self.windows.len() - 1
        });

        if self.windows[index].mount == Some(mount) {
            return false;
        }
        self.clear_capture_for(key);
        self.windows[index].initial_client_sibling = None;
        self.windows[index].mount = Some(mount);
        true
    }

    /// Mount a recovered window at its previous stack order without taking focus.
    pub fn mount_preserving_focus(&mut self, key: FloatingWindowKey, mount: MountIdentity) {
        self.update_mount(key, mount, None);
    }

    /// Rebind a retained window after its toolkit mount changes while keeping
    /// its attached geometry and raising the current mount.
    pub fn rekey_mount(
        &mut self,
        previous: FloatingWindowKey,
        key: FloatingWindowKey,
        mount: MountIdentity,
    ) {
        if previous == key {
            self.mount(key, mount);
            return;
        }

        self.clear_capture_for(previous);
        let Some(previous_index) = self.window_index(previous) else {
            self.mount(key, mount);
            return;
        };

        let mut state = self.windows.remove(previous_index);
        if let Some(existing_index) = self.window_index(key) {
            self.windows.remove(existing_index);
        }
        state.key = key;
        state.mount = Some(mount);
        self.windows.insert(previous_index.min(self.windows.len()), state);
        if self.focused == Some(previous) {
            self.focused = Some(key);
        }
        self.raise(key);
    }

    /// Retire only the presentation mount. Keep the requested position for a
    /// later Dock or reopen, but revoke its focus and pointer authority.
    pub fn unmount(&mut self, key: FloatingWindowKey) {
        if let Some(index) = self.window_index(key) {
            self.windows[index].mount = None;
            self.clear_capture_for(key);
            if self.focused == Some(key) {
                self.focused = self.top_interactive_mounted();
            }
        }
    }

    /// Permanently forget a closed internal window and its geometry.
    pub fn retire(&mut self, key: FloatingWindowKey) {
        self.clear_capture_for(key);
        if let Some(index) = self.window_index(key) {
            self.windows.remove(index);
        }
        if self.focused == Some(key) {
            self.focused = self.top_interactive_mounted();
        }
    }

    pub fn is_mounted(&self, key: FloatingWindowKey, mount: MountIdentity) -> bool {
        self.mounted_identity(key) == Some(mount)
    }

    pub fn mounted_identity(&self, key: FloatingWindowKey) -> Option<MountIdentity> {
        self.window_index(key).and_then(|index| self.windows[index].mount)
    }

    pub fn raise(&mut self, key: FloatingWindowKey) -> bool {
        if Self::is_passive_window(key) {
            return self.raise_preserving_focus(key);
        }
        let Some(index) = self.window_index(key) else {
            return false;
        };
        if self.windows[index].mount.is_none() {
            return false;
        }
        self.next_stack_order = self.next_stack_order.wrapping_add(1).max(1);
        self.windows[index].stack_order = self.next_stack_order;
        self.focused = Some(key);
        true
    }

    /// Promote a mounted frame visually without changing which window owns
    /// keyboard navigation. Passive alerts use this when they appear above
    /// Search or an actively edited tool.
    pub fn raise_preserving_focus(&mut self, key: FloatingWindowKey) -> bool {
        let Some(index) = self.window_index(key) else {
            return false;
        };
        if self.windows[index].mount.is_none() {
            return false;
        }
        self.next_stack_order = self.next_stack_order.wrapping_add(1).max(1);
        self.windows[index].stack_order = self.next_stack_order;
        true
    }

    #[cfg(test)]
    pub fn is_focused(&self, key: FloatingWindowKey) -> bool {
        self.focused == Some(key)
    }

    /// Mounted windows are painted from back to front in this order. Child
    /// order then supplies matching hit-test order.
    pub fn mounted_order(&self) -> Vec<FloatingWindowKey> {
        let mut windows: Vec<_> = self
            .windows
            .iter()
            .filter(|window| window.mount.is_some())
            .collect();
        windows.sort_by_key(|window| window.stack_order);
        windows.iter().map(|window| window.key).collect()
    }

    pub fn focused_window(&self) -> Option<FloatingWindowKey> {
        self.focused.filter(|key| {
            !Self::is_passive_window(*key)
                && self
                    .window_index(*key)
                    .is_some_and(|index| self.windows[index].mount.is_some())
        })
    }

    pub fn has_explicit_size(&self, key: FloatingWindowKey) -> bool {
        self.window_index(key)
            .is_some_and(|index| self.windows[index].preferred_size.is_some())
    }

    pub fn window_keys(&self) -> impl Iterator<Item = FloatingWindowKey> + '_ {
        self.windows.iter().map(|window| window.key)
    }

    /// Drop only this window's size overrides and any resize belonging to its
    /// current mount. Keep placement, stacking, focus, and move gestures intact.
    pub fn reset_preferred_size(&mut self, key: FloatingWindowKey) -> bool {
        let Some(index) = self.window_index(key) else { return false; };
        let mount = self.windows[index].mount;
        let changed = self.windows[index].preferred_size.take().is_some();
        let automatic = self.windows[index].automatic_size.take().is_some();
        let matches_resize = |capture: PointerCapturePayload| {
            capture.window == key && capture.kind == PointerKind::Resize
                && mount.is_none_or(|mount| capture.mount == mount)
        };
        let active = self.pointer_capture.is_some_and(|capture| matches_resize(capture.payload));
        if active { self.pointer_capture = None; }
        let previous = self.reserved_captures.len();
        self.reserved_captures.retain(|capture| !matches_resize(*capture));
        changed || automatic || active || previous != self.reserved_captures.len()
    }

    pub fn preferred_size(
        &self,
        key: FloatingWindowKey,
        fallback: PreferredWindowSize,
    ) -> PreferredWindowSize {
        self.window_index(key)
            .and_then(|index| {
                let state = &self.windows[index];
                state.preferred_size.or_else(|| {
                    matches!(key, FloatingWindowKey::DashboardEditor | FloatingWindowKey::FileSearch)
                        .then_some(state.automatic_size).flatten()
                })
            })
            .unwrap_or(fallback)
    }

    pub fn set_preferred_size(
        &mut self,
        key: FloatingWindowKey,
        preferred: PreferredWindowSize,
    ) -> bool {
        let Some(index) = self.window_index(key) else {
            return false;
        };
        self.windows[index].preferred_size = Some(PreferredWindowSize {
            width: preferred.width.max(1.0),
            height: preferred.height.max(1.0),
        });
        true
    }

    pub fn seed_preferred_size(&mut self, key: FloatingWindowKey, size: PreferredWindowSize) {
        if let Some(index) = self.window_index(key) {
            self.windows[index].preferred_size.get_or_insert(size);
        }
    }

    pub fn fitted_rect(
        &self,
        key: FloatingWindowKey,
        preferred: PreferredWindowSize,
        available: AppliedWindowSize,
    ) -> Option<FittedFloatingRect> {
        let index = self.window_index(key)?;
        self.windows[index].mount?;
        let requested = FloatingRect {
            x: self.windows[index].x,
            y: self.windows[index].y,
            width: self.windows[index]
                .preferred_size
                .unwrap_or(preferred)
                .width,
            height: self.windows[index]
                .preferred_size
                .unwrap_or(preferred)
                .height,
        };
        Some(FittedFloatingRect {
            requested,
            fitted: fit_rect(requested, available),
        })
    }

    /// Share the frame's reservation with another hit region of the same mount.
    pub fn reserved_capture(
        &self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        kind: PointerKind,
    ) -> Option<PointerCapturePayload> {
        if !self.is_mounted(key, mount) { return None; }
        self.reserved_captures.iter().copied().find(|reservation| {
            reservation.window == key && reservation.mount == mount && reservation.kind == kind
        })
    }

    pub fn reserve_capture(
        &mut self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        kind: PointerKind,
    ) -> Option<PointerCapturePayload> {
        if !self.is_mounted(key, mount) {
            return None;
        }
        // GPUI may repaint after mouse-down but before it promotes the drag
        // payload, so keep the active gesture identity stable across renders.
        if let Some(active) = self.pointer_capture
            && active.payload.window == key
            && active.payload.mount == mount
            && active.payload.kind == kind
        {
            self.remember_reservation(active.payload);
            return Some(active.payload);
        }
        self.next_capture_sequence = self.next_capture_sequence.wrapping_add(1).max(1);
        let payload = PointerCapturePayload {
            window: key,
            mount,
            sequence: self.next_capture_sequence,
            kind,
        };
        self.remember_reservation(payload);
        Some(payload)
    }

    pub fn begin_capture(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        geometry: FittedFloatingRect,
    ) -> bool {
        if !self.begin_capture_inner(payload, pointer_x, pointer_y, geometry) {
            return false;
        }
        self.raise(payload.window)
    }

    pub fn begin_capture_preserving_focus(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        geometry: FittedFloatingRect,
    ) -> bool {
        if !self.begin_capture_inner(payload, pointer_x, pointer_y, geometry) {
            return false;
        }
        self.raise_preserving_focus(payload.window)
    }

    fn begin_capture_inner(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        geometry: FittedFloatingRect,
    ) -> bool {
        if !self.is_mounted(payload.window, payload.mount)
            || !self.reserved_captures.contains(&payload)
        {
            return false;
        }
        self.pointer_capture = Some(ActivePointerCapture {
            payload,
            pointer_x,
            pointer_y,
            start_x: geometry.fitted.x,
            start_y: geometry.fitted.y,
            width: geometry.requested.width,
            height: geometry.requested.height,
            moved: false,
        });
        true
    }

    pub fn capture_is_current(&self, payload: PointerCapturePayload) -> bool {
        self.is_mounted(payload.window, payload.mount)
            && self
                .pointer_capture
                .is_some_and(|capture| capture.payload == payload)
    }

    pub fn active_capture(&self) -> Option<ActivePointerCapture> {
        self.pointer_capture
    }

    pub fn capture_has_moved(&self, payload: PointerCapturePayload) -> bool {
        self.capture_is_current(payload)
            && self
                .pointer_capture
                .is_some_and(|capture| capture.payload == payload && capture.moved)
    }

    pub fn move_threshold_crossed(
        &self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
    ) -> bool {
        self.pointer_capture
            .filter(|capture| capture.payload == payload && self.capture_is_current(payload))
            .is_some_and(|capture| {
                let dx = pointer_x - capture.pointer_x;
                let dy = pointer_y - capture.pointer_y;
                dx.hypot(dy) > POINTER_DRAG_THRESHOLD
            })
    }

    pub fn update_move(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        available: AppliedWindowSize,
    ) -> bool {
        if payload.kind != PointerKind::Move || !self.capture_is_current(payload) {
            return false;
        }
        let Some(capture) = self.pointer_capture else {
            return false;
        };
        let Some(index) = self.window_index(payload.window) else {
            return false;
        };
        if pointer_x == capture.pointer_x && pointer_y == capture.pointer_y && !capture.moved {
            return false;
        }
        if let Some(capture) = self.pointer_capture.as_mut() {
            capture.moved = true;
        }
        let fitted = fit_rect(
            FloatingRect {
                x: capture.start_x + pointer_x - capture.pointer_x,
                y: capture.start_y + pointer_y - capture.pointer_y,
                width: capture.width,
                height: capture.height,
            },
            available,
        );
        self.windows[index].x = fitted.x;
        self.windows[index].y = fitted.y;
        self.windows[index].initial_client_sibling = None;
        true
    }

    pub fn update_resize(
        &mut self,
        payload: PointerCapturePayload,
        pointer_x: f32,
        pointer_y: f32,
        minimum: PreferredWindowSize,
        maximum: PreferredWindowSize,
    ) -> bool {
        if payload.kind != PointerKind::Resize || !self.capture_is_current(payload) {
            return false;
        }
        let Some(capture) = self.pointer_capture else {
            return false;
        };
        let Some(index) = self.window_index(payload.window) else {
            return false;
        };
        let PreferredWindowSize { width, height } = if has_client_size_cap(payload.window) {
            resize_from_visible(capture.starting_size(),
                (pointer_x - capture.pointer_x, pointer_y - capture.pointer_y), minimum, maximum)
        } else {
            PreferredWindowSize {
                width: (capture.width + pointer_x - capture.pointer_x)
                    .clamp(minimum.width.min(maximum.width), maximum.width.max(minimum.width)),
                height: (capture.height + pointer_y - capture.pointer_y)
                    .clamp(minimum.height.min(maximum.height), maximum.height.max(minimum.height)),
            }
        };
        let current_size = self.windows[index].preferred_size.unwrap_or(PreferredWindowSize {
            width: capture.width,
            height: capture.height,
        });
        if (width - current_size.width).abs() < f32::EPSILON
            && (height - current_size.height).abs() < f32::EPSILON
        {
            return false;
        }
        if let Some(capture) = self.pointer_capture.as_mut() {
            capture.moved = true;
        }
        self.windows[index].preferred_size = Some(PreferredWindowSize { width, height });
        true
    }

    pub fn finish_capture(&mut self, payload: PointerCapturePayload) -> bool {
        if !self
            .pointer_capture
            .is_some_and(|capture| capture.payload == payload)
        {
            return false;
        }
        self.pointer_capture = None;
        // Leave the painted reservation live until its next render replaces it;
        // this keeps a rapid follow-up click on the current hitbox responsive.
        true
    }

    fn window_index(&self, key: FloatingWindowKey) -> Option<usize> {
        self.windows.iter().position(|window| window.key == key)
    }

    fn clear_capture_for(&mut self, key: FloatingWindowKey) {
        if self
            .pointer_capture
            .is_some_and(|capture| capture.payload.window == key)
        {
            self.pointer_capture = None;
        }
        self.reserved_captures
            .retain(|capture| capture.window != key);
    }

    fn remember_reservation(&mut self, payload: PointerCapturePayload) {
        if let Some(reservation) = self.reserved_captures.iter_mut().find(|reservation| {
            reservation.window == payload.window
                && reservation.mount == payload.mount
                && reservation.kind == payload.kind
        }) {
            *reservation = payload;
        } else {
            self.reserved_captures.push(payload);
        }
    }
}

pub(super) fn pointer_region(
    region: Stateful<Div>,
    capture: PointerCapturePayload,
    geometry: FittedFloatingRect,
    cx: &mut Context<RootWindow>,
) -> Stateful<Div> {
    let mouse = FloatingWorkspacePointerPayload {
        capture,
        resize: None,
        geometry,
    };
    let drag = mouse.clone();
    region
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(&mouse, event.position, window, cx);
                cx.stop_propagation();
            }),
        )
        .on_drag(drag, |_, _, _, cx| cx.new(|_| Empty))
}

/// Shared visual and hit-test boundary for attached utility windows.
pub(super) fn floating_frame(
    id: SharedString,
    label: impl Into<SharedString>,
    rect: FittedFloatingRect,
    surface: Hsla,
    border: Hsla,
    corner_radius: f32,
    title: impl IntoElement,
    body: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .absolute()
        .left(px(rect.fitted.x))
        .top(px(rect.fitted.y))
        .occlude()
        .w(px(rect.fitted.width))
        .h(px(rect.fitted.height))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(surface)
        .border_1()
        .border_color(border)
        .rounded(px(corner_radius))
        .child(title)
        .child(body)
}

/// Install the GPUI capture-phase release listener shared by attached windows.
pub(super) fn pointer_release_capture(owner: WeakEntity<RootWindow>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let owner = owner.clone();
            window.on_mouse_event(move |event: &MouseUpEvent, phase, _, app| {
                if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                    return;
                }
                let _ = owner.update(app, |root, cx| {
                    root.finish_floating_pointer_capture(event, cx);
                });
            });
        },
    )
    .absolute()
    .size(px(0.0))
}

pub(super) fn adjacent_right_position(
    sibling: FloatingRect,
    window_size: PreferredWindowSize,
    available: AppliedWindowSize,
    gap: f32,
) -> Option<(f32, f32)> {
    let x = sibling.x + sibling.width + gap;
    (x + window_size.width <= available.width).then(|| {
        let max_y = (available.height - window_size.height).max(0.0);
        (x, sibling.y.clamp(0.0, max_y))
    })
}

// Match the egui area placement policy for attached frames. Rectangles
// are from the last painted attached frame, including a collapsed title.
fn automatic_client_position(
    available: AppliedWindowSize,
    visible: impl Iterator<Item = FloatingRect>,
) -> (f32, f32) {
    const SPACING: f32 = 16.0;
    let mut visible: Vec<_> = visible.collect();
    visible.sort_by(|a, b| a.x.round().total_cmp(&b.x.round()));
    let mut columns: Vec<(f32, f32, f32)> = Vec::new();
    for rect in visible {
        let right = rect.x + rect.width;
        let bottom = rect.y + rect.height;
        if let Some(column) = columns.last_mut().filter(|column| rect.x < column.1) {
            column.1 = column.1.max(right);
            column.2 = column.2.max(bottom);
        } else {
            columns.push((rect.x, right, bottom));
        }
    }
    if columns.is_empty() {
        return (SPACING, SPACING);
    }
    let mut x = SPACING;
    for &(left, right, _) in &columns {
        if left - x >= 300.0 {
            return (x, SPACING);
        }
        x = right + SPACING;
    }
    if let Some(&(left, _, bottom)) = columns.iter().find(|column| column.2 < available.height * 0.5) {
        return (left, bottom + SPACING);
    }
    if x - SPACING + 200.0 < available.width {
        return (x, SPACING);
    }
    columns.iter().fold((SPACING, columns[0].2 + SPACING), |best, column| {
        if column.2 + SPACING < best.1 {
            (column.0, column.2 + SPACING)
        } else {
            best
        }
    })
}

pub(super) fn fit_rect(requested: FloatingRect, available: AppliedWindowSize) -> FloatingRect {
    let width = requested.width.max(1.0).min(available.width.max(1.0));
    let height = requested.height.max(1.0).min(available.height.max(1.0));
    let max_x = (available.width.max(1.0) - width).max(0.0);
    let max_y = (available.height.max(1.0) - height).max(0.0);
    let x = if requested.x.is_finite() {
        requested.x.clamp(0.0, max_x)
    } else {
        0.0
    };
    let y = if requested.y.is_finite() {
        requested.y.clamp(0.0, max_y)
    } else {
        0.0
    };
    FloatingRect {
        x,
        y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CALCULATION_PAD_WINDOW, FloatingRect, FloatingWindowKey, FloatingWorkspace,
        HASH_GENERATOR_WINDOW, MountIdentity, ClipboardModifyWindowId, SnippetsWindowId,
        NoteEditorWindowId, PointerKind, QuickNotesWindowId, fit_rect,
    };
    use crate::gpui_frontend::{AppliedWindowSize, PreferredWindowSize};

    fn mount(generation: u64) -> MountIdentity {
        MountIdentity {
            generation,
            session_epoch: 12,
        }
    }

    #[test]
    fn note_templates_keep_independent_size_and_reject_stale_mounts_after_dock() {
        let mut workspace = FloatingWorkspace::default();
        let templates = FloatingWindowKey::NoteTemplates;
        let assets = FloatingWindowKey::UnusedNoteAssets;
        let initial = PreferredWindowSize { width: 520., height: 360. };
        let saved = PreferredWindowSize { width: 740., height: 490. };
        workspace.mount(assets, mount(1));
        workspace.mount(templates, mount(1));
        assert!(workspace.set_preferred_size(templates, saved));
        assert_eq!(workspace.preferred_size(assets, initial), initial);
        workspace.unmount(templates);
        assert!(workspace.is_mounted(assets, mount(1)));
        workspace.mount_preserving_focus(templates, mount(2));
        assert_eq!(workspace.preferred_size(templates, initial), saved);
        assert!(workspace.reserve_capture(templates, mount(1), PointerKind::Resize).is_none());
        assert!(workspace.reserve_capture(templates, mount(2), PointerKind::Resize).is_some());
    }

    #[test]
    fn client_utility_frames_keep_the_resize_grip_in_view_below_launcher_chrome() {
        use FloatingWindowKey::{
            Brightness, ConvertPanel, CpuList, DataHealth, DateTimeStudio, ImageCompare,
            PasswordGenerator, TableUtility, Volume,
        };
        let client = AppliedWindowSize { width: 960., height: 720. };
        let saved = PreferredWindowSize { width: 1100., height: 820. };
        let origin = gpui_kit::point(super::px(9.), super::px(137.));
        for key in [
            Brightness, Volume, DataHealth, CpuList, PasswordGenerator, ImageCompare,
            TableUtility, DateTimeStudio, ConvertPanel,
        ] {
            let mut workspace = FloatingWorkspace::default();
            workspace.set_client_viewport(client);
            workspace.mount(key, mount(1));
            workspace.seed_preferred_size(key, saved);
            let viewport = workspace.client_viewport_for(key).unwrap();
            let frame = workspace.fitted_rect(key, saved, viewport).unwrap();
            let paint = frame.relative_to(origin);
            let right = paint.fitted.x + f32::from(origin.x) + paint.fitted.width;
            let bottom = paint.fitted.y + f32::from(origin.y) + paint.fitted.height;
            assert_eq!((right, bottom), (client.width, client.height));
            assert_eq!(paint.requested, frame.requested);
            let grip = workspace.reserve_capture(key, mount(1), PointerKind::Resize).unwrap();
            assert!(workspace.begin_capture(grip, right - 8., bottom - 8., frame));
            assert_eq!(workspace.active_capture().unwrap().starting_size(), saved);
        }
    }

    #[::core::prelude::v1::test]
    fn attached_resize_uses_the_painted_client_or_body_and_preserves_other_windows() {
        use super::{AppEditorFormWindowId, FolderBookmarkFormKind};
        use FloatingWindowKey::*;
        let client = AppliedWindowSize { width: 960., height: 720. };
        let body = AppliedWindowSize { width: 942., height: 590. };
        let saved = PreferredWindowSize { width: 1100., height: 820. };
        let minimum = PreferredWindowSize { width: 320., height: 180. };
        let maximum = PreferredWindowSize { width: 1920., height: 1080. };
        let client_keys = [
            TableUtility, ConvertPanel, DateTimeStudio, PasswordGenerator, ScreenRecorderSetup,
            ImageCompare, Brightness, Volume, CpuList, DataHealth, SnippetFill,
        ];
        let body_keys = [
            AppEditor, AppEditorForm(AppEditorFormWindowId(2, 3)),
            FolderBookmarkForm(FolderBookmarkFormKind::BookmarkAdd),
            FolderBookmarkForm(FolderBookmarkFormKind::BookmarkAlias),
            FolderBookmarkForm(FolderBookmarkFormKind::FolderAlias),
        ];
        for (key, expected) in client_keys.into_iter().map(|key| (key, client))
            .chain(body_keys.into_iter().map(|key| (key, body)))
        {
            let mut workspace = FloatingWorkspace::default();
            workspace.set_client_viewport(client);
            workspace.mount(JsonUtility, mount(1));
            workspace.seed_preferred_size(JsonUtility, saved);
            workspace.mount(key, mount(2));
            workspace.seed_preferred_size(key, saved);
            let viewport = workspace.client_viewport_for(key).unwrap_or(body);
            let cap = workspace.resize_maximum(key, maximum, viewport);
            assert_eq!((cap.width, cap.height), (expected.width, expected.height));
            let frame = workspace.fitted_rect(key, minimum, viewport).unwrap();
            assert_eq!((frame.fitted.width, frame.fitted.height), (cap.width, cap.height));
            assert_eq!(workspace.preferred_size(key, minimum), saved);
            let step = |dx| FloatingWorkspace::keyboard_resize_size(key, saved, (dx, 0.), minimum, cap);
            assert_eq!(step(16.), saved);
            assert_eq!(step(-16.), PreferredWindowSize { width: cap.width - 16., height: cap.height });
            let grip = workspace.reserve_capture(key, mount(2), PointerKind::Resize).unwrap();
            assert!(workspace.begin_capture(grip, 100., 100., frame));
            assert!(!workspace.update_resize(grip, 120., 100., minimum, cap));
            assert_eq!(workspace.preferred_size(key, minimum), saved);
            assert!(workspace.update_resize(grip, 84., 100., minimum, cap));
            assert_eq!(workspace.preferred_size(key, minimum), step(-16.));
            assert!(workspace.update_resize(grip, 100., 100., minimum, cap));
            assert!(workspace.finish_capture(grip));
            assert_eq!(workspace.preferred_size(key, minimum), saved);
            assert_eq!(workspace.preferred_size(JsonUtility, minimum), saved);
            assert_eq!(workspace.resize_maximum(JsonUtility, maximum, body), maximum);
        }
    }

    #[::core::prelude::v1::test]
    fn capped_resize_uses_visible_dimensions_and_restores_the_original_request_on_return() {
        use crate::gpui_frontend::{qr_generator, note_graph};
        let client = AppliedWindowSize { width: 960., height: 720. };
        let body = AppliedWindowSize { width: 900., height: 680. };
        let saved = PreferredWindowSize { width: 1050., height: 850. };
        for (key, minimum, maximum, viewport, width, height) in [
            (qr_generator::FLOATING_KEY, qr_generator::MIN_SIZE, qr_generator::MAX_SIZE, client, 936., 672.),
            (note_graph::KEY, note_graph::MIN_SIZE, note_graph::MAX_SIZE, body, 900., 624.),
        ] {
            let mut workspace = FloatingWorkspace::default();
            workspace.set_client_viewport(client);
            workspace.mount(key, mount(1));
            workspace.seed_preferred_size(key, saved);
            let cap = workspace.resize_maximum(key, maximum, viewport);
            assert_eq!((cap.width, cap.height), (width, height));
            let frame = workspace.fitted_rect(key, saved, viewport).unwrap();
            let grip = workspace.reserve_capture(key, mount(1), PointerKind::Resize).unwrap();
            assert!(workspace.begin_capture(grip, 100., 100., frame));
            assert!(!workspace.update_resize(grip, 110., 110., minimum, cap));
            assert_eq!(workspace.preferred_size(key, saved), saved);
            assert!(workspace.update_resize(grip, 60., 60., minimum, cap));
            assert_eq!(workspace.preferred_size(key, saved), PreferredWindowSize { width: width - 40., height: height - 40. });
            assert!(workspace.update_resize(grip, 100., 100., minimum, cap));
            let capture = workspace.active_capture().unwrap();
            assert!(workspace.finish_capture(grip));
            assert_eq!(workspace.preferred_size(key, saved), capture.starting_size());
            assert_eq!(capture.starting_size(), saved);
            let step = |delta| FloatingWorkspace::keyboard_resize_size(key, saved, delta, minimum, cap);
            assert_eq!(step((16., 0.)), saved);
            assert_eq!(step((0., 16.)), saved);
            assert_eq!(step((-16., 0.)), PreferredWindowSize { width: width - 16., height });
            assert_eq!(step((0., -16.)), PreferredWindowSize { width, height: height - 16. });
            let narrow = PreferredWindowSize { width: minimum.width - 20., height };
            let shorter = FloatingWorkspace::keyboard_resize_size(key, saved, (0., -16.), minimum, narrow);
            assert_eq!(shorter, PreferredWindowSize { width: saved.width, height: height - 16. });
            let expanded = FloatingWorkspace::keyboard_resize_size(key, shorter, (-16., 0.), minimum, maximum);
            assert_eq!(expanded.width, saved.width - 16.);
            let short = PreferredWindowSize { width, height: minimum.height - 20. };
            let narrower = FloatingWorkspace::keyboard_resize_size(key, saved, (-16., 0.), minimum, short);
            assert_eq!(narrower, PreferredWindowSize { width: width - 16., height: saved.height });
            let tiny = AppliedWindowSize { width: 50., height: 60. };
            workspace.set_client_viewport(tiny);
            let tiny_cap = workspace.resize_maximum(key, maximum, tiny);
            assert_eq!(FloatingWorkspace::keyboard_resize_size(key, saved, (-16., 0.), minimum, tiny_cap), saved);
        }
    }

    #[::core::prelude::v1::test]
    fn reset_preferred_size_preserves_neighbors_placement_and_move_capture() {
        let target = FloatingWindowKey::FileSearch;
        let neighbor = FloatingWindowKey::JsonUtility;
        let fallback = PreferredWindowSize { width: 760.0, height: 560.0 };
        let saved = PreferredWindowSize { width: 900.0, height: 700.0 };
        let viewport = AppliedWindowSize { width: 1516.0, height: 906.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(target, mount(1));
        workspace.mount(neighbor, mount(2));
        workspace.set_preferred_size(target, saved);
        workspace.set_preferred_size(neighbor, saved);
        let target_index = workspace.window_index(target).unwrap();
        workspace.windows[target_index].automatic_size = Some(saved);
        let original = workspace.fitted_rect(target, fallback, viewport).unwrap().requested;
        let neighbor_frame = workspace.fitted_rect(neighbor, fallback, viewport).unwrap();
        let movement = workspace.reserve_capture(neighbor, mount(2), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(movement, 0.0, 0.0, neighbor_frame));
        let focus = workspace.focused_window();

        assert!(workspace.reset_preferred_size(target));
        assert_eq!(workspace.preferred_size(target, fallback), fallback);
        assert_eq!(workspace.preferred_size(neighbor, fallback), saved);
        assert!(workspace.windows[target_index].automatic_size.is_none());
        let reset = workspace.fitted_rect(target, fallback, viewport).unwrap().requested;
        assert_eq!((reset.x, reset.y), (original.x, original.y));
        assert_eq!(workspace.focused_window(), focus);
        assert!(workspace.capture_is_current(movement));
        assert!(workspace.finish_capture(movement));

        let target_frame = workspace.fitted_rect(target, fallback, viewport).unwrap();
        let resize = workspace.reserve_capture(target, mount(1), PointerKind::Resize).unwrap();
        assert!(workspace.begin_capture(resize, 0.0, 0.0, target_frame));
        assert!(workspace.reset_preferred_size(target));
        assert!(!workspace.capture_is_current(resize));
        assert!(!workspace.begin_capture(resize, 0.0, 0.0, target_frame));
        workspace.set_preferred_size(target, saved);
        workspace.unmount(target);
        assert!(workspace.reset_preferred_size(target));
        workspace.mount(target, mount(3));
        assert_eq!(workspace.preferred_size(target, fallback), fallback);
    }

    #[test]
    fn timer_finished_client_placement_is_compact_and_avoids_plugin_settings() {
        let viewport = AppliedWindowSize { width: 1516.0, height: 906.0 };
        let alert = FloatingWindowKey::TimerFinished;
        let plugin = FloatingWindowKey::PluginEditor;
        let alert_size = PreferredWindowSize { width: 340.0, height: 108.0 };
        let plugin_size = PreferredWindowSize { width: 1516.0, height: 440.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount_preserving_focus(alert, mount(1));
        let ordinary = workspace.fit_client_window(alert, alert_size, None).unwrap().fitted;
        assert_eq!((ordinary.x, ordinary.y, ordinary.width, ordinary.height), (16.0, 16.0, 340.0, 108.0));
        workspace.retire(alert);

        workspace.mount(plugin, mount(2));
        workspace.fit_client_window(plugin, plugin_size, None).unwrap();
        workspace.mount_preserving_focus(alert, mount(3));
        let below = workspace.fit_client_window(alert, alert_size, None).unwrap().fitted;
        assert_eq!((below.x, below.y), (16.0, 472.0));
        assert_eq!(workspace.focused_window(), Some(plugin));
        workspace.unmount(alert);
        assert!(!workspace.is_mounted(alert, mount(3)));
        assert_eq!(workspace.focused_window(), Some(plugin));
        workspace.retire(plugin);
        workspace.mount_preserving_focus(alert, mount(4));
        assert_eq!(workspace.fit_client_window(alert, alert_size, None).unwrap().fitted, below);
        workspace.set_client_viewport(AppliedWindowSize { width: 600.0, height: 320.0 });
        let smaller = workspace.fit_client_window(alert, alert_size, None).unwrap();
        assert!(smaller.fitted.y < below.y);
        assert_eq!(smaller.requested.y, below.y);
        workspace.set_client_viewport(viewport);
        assert_eq!(workspace.fit_client_window(alert, alert_size, None).unwrap().fitted, below);
    }

    #[test]
    fn dashboard_attached_auto_width_yields_to_explicit_resize_and_survives_fit() {
        let key = FloatingWindowKey::DashboardEditor;
        let wide = AppliedWindowSize { width: 1516.0, height: 906.0 };
        let narrow = AppliedWindowSize { width: 330.0, height: 530.0 };
        let empty = PreferredWindowSize { width: 340.0, height: 420.0 };
        let populated = PreferredWindowSize { width: 508.0, height: 420.0 };
        let title = PreferredWindowSize { width: 223.0, height: 43.0 };
        let explicit = PreferredWindowSize { width: 470.0, height: 400.0 };
        let mut space = FloatingWorkspace::default();
        space.set_client_viewport(wide);
        space.mount(key, mount(1));
        assert_eq!(space.fit_dashboard_editor_client_window(Some(empty), empty, None).unwrap().fitted.width, 340.0);
        assert_eq!(space.fit_dashboard_editor_client_window(Some(populated), empty, None).unwrap().fitted.width, 508.0);
        assert_eq!(space.preferred_size(key, empty), populated);
        assert!(!space.has_explicit_size(key));
        space.set_client_viewport(narrow);
        assert_eq!(space.fit_dashboard_editor_client_window(None, empty, None).unwrap().fitted.width, 330.0);
        assert_eq!(space.fit_dashboard_editor_client_window(None, empty, Some(title)).unwrap().fitted.width, 223.0);
        assert_eq!(space.preferred_size(key, empty), populated);
        space.set_preferred_size(key, explicit);
        space.unmount(key);
        space.mount(key, mount(2));
        space.set_client_viewport(wide);
        assert_eq!(space.fit_dashboard_editor_client_window(Some(empty), empty, None).unwrap().fitted.width, 470.0);
        assert_eq!(space.preferred_size(key, empty), explicit);
    }

    #[test]
    fn dashboard_attached_initial_position_uses_stock_sizing_before_intrinsic_width() {
        let editor = FloatingWindowKey::DashboardEditor;
        let settings = FloatingWindowKey::Settings;
        let medium = AppliedWindowSize { width: 1100.0, height: 906.0 };
        let settings_size = PreferredWindowSize { width: 640.0, height: 452.0 };
        let loading = PreferredWindowSize { width: 340.0, height: 420.0 };
        let loaded = PreferredWindowSize { width: 508.0, height: 420.0 };
        let mut space = FloatingWorkspace::default();
        space.set_client_viewport(medium);
        space.mount(settings, mount(1));
        let sibling = space.fit_client_window(settings, settings_size, None).unwrap().fitted;
        space.mount_client_beside(editor, mount(2), settings, loading);
        let initial = space.fit_dashboard_editor_client_window(None, loading, None).unwrap();
        assert_eq!((initial.fitted.x, initial.fitted.y), (500.0, sibling.y));
        let settled = space.fit_dashboard_editor_client_window(Some(loaded), loading, None).unwrap();
        assert_eq!((settled.fitted.x, settled.fitted.y, settled.fitted.width), (500.0, sibling.y, 508.0));
        space.unmount(editor);
        space.mount_client_beside(editor, mount(3), settings, loading);
        let reopened = space.fit_dashboard_editor_client_window(Some(loading), loading, None).unwrap();
        assert_eq!((reopened.fitted.x, reopened.fitted.y), (settled.fitted.x, settled.fitted.y));

        let mut moved = FloatingWorkspace::default();
        moved.set_client_viewport(medium);
        moved.mount(settings, mount(1));
        moved.fit_client_window(settings, settings_size, None).unwrap();
        moved.mount_client_beside(editor, mount(2), settings, loading);
        let start = moved.fit_dashboard_editor_client_window(None, loading, None).unwrap();
        let capture = moved.reserve_capture(editor, mount(2), PointerKind::Move).unwrap();
        assert!(moved.begin_capture(capture, start.fitted.x, start.fitted.y, start));
        assert!(moved.update_move(capture, 260.0, 100.0, medium));
        let retained = moved.fit_dashboard_editor_client_window(Some(loaded), loading, None).unwrap();
        assert_eq!((retained.fitted.x, retained.fitted.y), (260.0, 100.0));
    }

    #[test]
    fn snippet_fill_client_frame_centers_and_keeps_its_size_preference() {
        let key = FloatingWindowKey::SnippetFill;
        let full = AppliedWindowSize { width: 1516.0, height: 906.0 };
        let short = AppliedWindowSize { width: 450.0, height: 500.0 };
        let default = PreferredWindowSize { width: 620.0, height: 700.0 };
        let mut space = FloatingWorkspace::default();
        space.set_client_viewport(full);
        space.mount(key, mount(1));
        let frame = space.fit_client_window(key, default, None).unwrap();
        assert_eq!((frame.fitted.x, frame.fitted.y), (448.0, 103.0));
        space.set_client_viewport(short);
        let clamped = space.fit_client_window(key, default, None).unwrap();
        assert_eq!((clamped.fitted.width, clamped.fitted.height), (450.0, 500.0));
        assert_eq!(space.preferred_size(key, default), default);
    }

    #[test]
    fn note_client_placement_stacks_then_keeps_coordinates_across_dock() {
        let viewport = AppliedWindowSize { width: 1516.0, height: 937.0 };
        let preferred = PreferredWindowSize { width: 420.0, height: 320.0 };
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(1));
        let browse = FloatingWindowKey::QuickNotes(QuickNotesWindowId(1));
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount(note, mount(1));
        let first = workspace.fit_client_window(note, preferred, None).unwrap();
        assert_eq!((first.fitted.x, first.fitted.y), (16.0, 16.0));

        workspace.mount(browse, mount(2));
        let second = workspace.fit_client_window(browse, preferred, None).unwrap();
        assert_eq!((second.fitted.x, second.fitted.y), (16.0, 352.0));
        assert_eq!(workspace.mounted_order(), vec![note, browse]);
        assert_eq!(workspace.client_viewport_for(FloatingWindowKey::Settings), Some(viewport));
        assert!(workspace.client_viewport_for(HASH_GENERATOR_WINDOW).is_none());

        let drag = workspace.reserve_capture(note, mount(1), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, 20.0, 24.0, first));
        assert!(workspace.update_move(drag, 100.0, 144.0, viewport));
        workspace.unmount(note);
        workspace.mount(note, mount(3));
        let docked = workspace.fit_client_window(note, preferred, None).unwrap();
        assert_eq!((docked.requested.x, docked.requested.y), (96.0, 136.0));
        assert!(!workspace.capture_is_current(drag));

        let origin = gpui_kit::point(super::px(0.0), super::px(160.0));
        let paint = docked.relative_to(origin);
        assert_eq!(paint.fitted.y, -24.0);
        assert_eq!(paint.requested, docked.requested);
    }

    #[test]
    fn file_search_uses_client_origin_and_retains_expanded_geometry_after_collapse_and_dock() {
        let viewport = AppliedWindowSize { width: 1514.0, height: 906.0 };
        let expanded = PreferredWindowSize { width: 760.0, height: 560.0 };
        let title = PreferredWindowSize { width: 169.0, height: 43.0 };
        let key = FloatingWindowKey::FileSearch;
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount_preserving_focus(key, mount(1));
        let initial = workspace.fit_client_window(key, expanded, None).unwrap();
        assert_eq!((initial.fitted.x, initial.fitted.y), (16.0, 16.0));
        assert_eq!((initial.fitted.width, initial.fitted.height), (760.0, 560.0));
        let body_origin = gpui_kit::point(super::px(9.0), super::px(106.0));
        let paint = initial.relative_to(body_origin);
        assert_eq!((paint.fitted.x, paint.fitted.y), (7.0, -90.0));
        assert_eq!(paint.requested, initial.requested);

        let collapsed = workspace.fit_client_window_with_compact_title(key, expanded, Some(title)).unwrap();
        assert_eq!((collapsed.fitted.x, collapsed.fitted.y), (16.0, 16.0));
        assert_eq!((collapsed.fitted.width, collapsed.fitted.height), (169.0, 43.0));
        assert_eq!(collapsed.requested, initial.requested);

        workspace.unmount(key);
        workspace.mount_preserving_focus(key, mount(2));
        let docked = workspace.fit_client_window(key, expanded, None).unwrap();
        assert_eq!(docked, initial);
    }

    #[test]
    fn file_search_filter_expansion_retains_auto_height_but_defers_to_manual_resize() {
        let viewport = AppliedWindowSize { width: 1514.0, height: 906.0 };
        let default = PreferredWindowSize { width: 760.0, height: 560.0 };
        let expanded = PreferredWindowSize { height: 906.0, ..default };
        let manual = PreferredWindowSize { width: 680.0, height: 520.0 };
        let key = FloatingWindowKey::FileSearch;
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount_preserving_focus(key, mount(1));
        assert_eq!(workspace.fit_content_sized_client_window(key, default, None).unwrap().fitted.y, 16.0);
        let tall = workspace.fit_content_sized_client_window(key, expanded, None).unwrap().fitted;
        assert_eq!((tall.x, tall.y, tall.height), (16.0, 0.0, 906.0));
        assert_eq!(workspace.fit_content_sized_client_window(key, default, None).unwrap().fitted, tall);
        assert_eq!(workspace.preferred_size(key, default), expanded);
        workspace.set_preferred_size(key, manual);
        let resized = workspace.fit_content_sized_client_window(key, expanded, None).unwrap().fitted;
        assert_eq!((resized.width, resized.height), (680.0, 520.0));
        assert_eq!(workspace.preferred_size(key, default), manual);
    }

    #[test]
    fn pad_reference_automatic_client_fit_retains_drag_and_resize_across_collapse_and_remount() {
        let viewport = AppliedWindowSize { width: 1514.0, height: 906.0 };
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount(CALCULATION_PAD_WINDOW, mount(1));
        let pad = workspace.fit_client_window(
            CALCULATION_PAD_WINDOW, PreferredWindowSize { width: 900.0, height: 650.0 }, None,
        ).unwrap();
        let key = FloatingWindowKey::CalculationReference;
        let expanded = PreferredWindowSize { width: 620.0, height: 540.0 };
        let title = PreferredWindowSize { width: 390.0, height: 42.0 };
        workspace.mount(key, mount(2));
        let first = workspace.fit_client_window(key, expanded, None).unwrap();
        assert_eq!(first.fitted.x + first.fitted.width, viewport.width);
        assert_eq!(first.fitted.y, pad.fitted.y);
        assert_eq!(first.fitted.width, expanded.width);
        assert!(first.requested.x > first.fitted.x);
        assert!(!workspace.prepare_title_toggle(key, mount(1), true));
        assert!(workspace.prepare_title_toggle(key, mount(2), true));
        let initial_title = workspace.fit_client_window_with_compact_title(key, expanded, Some(title)).unwrap();
        assert_eq!((initial_title.fitted.x, initial_title.fitted.y), (first.fitted.x, first.fitted.y));
        assert!(workspace.prepare_title_toggle(key, mount(2), false));
        assert_eq!(workspace.fit_client_window(key, expanded, None).unwrap().fitted, first.fitted);
        let resized = PreferredWindowSize { width: 680.0, height: 580.0 };
        workspace.set_preferred_size(key, resized);
        let resized_frame = workspace.fit_client_window(key, expanded, None).unwrap();
        assert!(workspace.prepare_title_toggle(key, mount(2), true));
        let compact = workspace.fit_client_window_with_compact_title(key, expanded, Some(title)).unwrap();
        assert_eq!(compact.fitted.x, resized_frame.fitted.x);
        assert_eq!((compact.fitted.width, compact.fitted.height), (title.width, title.height));
        assert_eq!((compact.requested.width, compact.requested.height), (resized.width, resized.height));
        let drag = workspace.reserve_capture(key, mount(2), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, 950.0, 22.0, compact.drag_visible_size()));
        assert!(workspace.update_move(drag, 550.0, 122.0, viewport));
        let moved = workspace.fit_client_window_with_compact_title(key, expanded, Some(title)).unwrap();
        assert_eq!((moved.fitted.x, moved.fitted.y), (compact.fitted.x - 400.0, compact.fitted.y + 100.0));
        workspace.unmount(key);
        assert!(!workspace.capture_is_current(drag));
        workspace.mount(key, mount(3));
        let reopened = workspace.fit_client_window(key, expanded, None).unwrap();
        assert_eq!(reopened.fitted, moved.requested);
    }

    #[test]
    fn pad_dependencies_fit_after_pad_and_keep_compact_drag_origin_when_reopened() {
        let mut workspace = FloatingWorkspace::default();
        let viewport = AppliedWindowSize { width: 1514., height: 906. };
        workspace.set_client_viewport(viewport);
        workspace.mount(CALCULATION_PAD_WINDOW, mount(1));
        let pad = workspace.fit_client_window(
            CALCULATION_PAD_WINDOW, PreferredWindowSize { width: 900., height: 650. }, None,
        ).unwrap().fitted;
        let key = FloatingWindowKey::CalculationDependencies;
        let size = PreferredWindowSize { width: 560., height: 500. };
        workspace.mount(key, mount(2));
        let first = workspace.fit_client_window(key, size, None).unwrap();
        assert_eq!((first.fitted.x, first.fitted.y), (pad.x + pad.width + 16., pad.y));
        let title = PreferredWindowSize { width: 258., height: 42. };
        assert!(workspace.prepare_title_toggle(key, mount(2), true));
        let compact = workspace.fit_client_window_with_compact_title(key, size, Some(title)).unwrap();
        assert_eq!(compact.requested, first.requested);
        let drag = workspace.reserve_capture(key, mount(2), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, 950., 22., compact.drag_visible_size()));
        assert!(workspace.update_move(drag, 1170., 152., viewport));
        let moved = workspace.fit_client_window_with_compact_title(key, size, Some(title)).unwrap();
        assert_eq!(moved.fitted.x, first.fitted.x + 220.);
        assert!(workspace.prepare_title_toggle(key, mount(2), false));
        assert!(!workspace.capture_is_current(drag));
        workspace.unmount(CALCULATION_PAD_WINDOW);
        workspace.unmount(key);
        workspace.mount(key, mount(3));
        let reopened = workspace.fit_client_window(key, size, None).unwrap();
        assert_eq!(reopened.requested, moved.requested);
        assert_eq!(reopened.fitted.x + reopened.fitted.width, viewport.width);
        assert!(!workspace.capture_is_current(drag));
    }

    #[test]
    fn pad_sensitivity_fit_after_pad_and_keep_compact_drag_origin_when_reopened() {
        let mut workspace = FloatingWorkspace::default();
        let viewport = AppliedWindowSize { width: 1514., height: 906. };
        workspace.set_client_viewport(viewport);
        workspace.mount(CALCULATION_PAD_WINDOW, mount(1));
        let pad = workspace.fit_client_window(
            CALCULATION_PAD_WINDOW, PreferredWindowSize { width: 900., height: 650. }, None,
        ).unwrap().fitted;
        let key = FloatingWindowKey::CalculationSensitivity;
        let size = PreferredWindowSize { width: 560., height: 500. };
        workspace.mount(key, mount(2));
        let first = workspace.fit_client_window(key, size, None).unwrap();
        assert_eq!((first.fitted.x, first.fitted.y), (pad.x + pad.width + 16., pad.y));
        let title = PreferredWindowSize { width: 258., height: 42. };
        assert!(workspace.prepare_title_toggle(key, mount(2), true));
        let compact = workspace.fit_client_window_with_compact_title(key, size, Some(title)).unwrap();
        assert_eq!(compact.requested, first.requested);
        let drag = workspace.reserve_capture(key, mount(2), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, 950., 22., compact.drag_visible_size()));
        assert!(workspace.update_move(drag, 1170., 152., viewport));
        let moved = workspace.fit_client_window_with_compact_title(key, size, Some(title)).unwrap();
        assert_eq!(moved.fitted.x, first.fitted.x + 220.);
        assert!(workspace.prepare_title_toggle(key, mount(2), false));
        assert!(!workspace.capture_is_current(drag));
        workspace.unmount(CALCULATION_PAD_WINDOW);
        workspace.unmount(key);
        workspace.mount(key, mount(3));
        let reopened = workspace.fit_client_window(key, size, None).unwrap();
        assert_eq!(reopened.requested, moved.requested);
        assert_eq!(reopened.fitted.x + reopened.fitted.width, viewport.width);
        assert!(!workspace.capture_is_current(drag));
    }

    #[test]
    fn collapsed_pad_retains_requested_extent_when_dragged_and_expanded() {
        let viewport = AppliedWindowSize { width: 1516.0, height: 937.0 };
        let expanded = PreferredWindowSize { width: 900.0, height: 650.0 };
        let title = PreferredWindowSize { width: 207.0, height: 42.0 };
        let key = CALCULATION_PAD_WINDOW;
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(viewport);
        workspace.mount(key, mount(1));
        let first = workspace.fit_client_window(key, expanded, None).unwrap();
        let collapsed = workspace.fit_client_window_with_compact_title(key, expanded, Some(title)).unwrap();
        assert_eq!(collapsed.requested, first.requested);
        assert_eq!((collapsed.fitted.x, collapsed.fitted.y), (first.fitted.x, first.fitted.y));
        assert_eq!((collapsed.fitted.width, collapsed.fitted.height), (title.width, title.height));

        let drag = workspace.reserve_capture(key, mount(1), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, 20.0, 24.0, collapsed.drag_visible_size()));
        assert!(workspace.update_move(drag, 100.0, 144.0, viewport));
        assert!(workspace.finish_capture(drag));

        let reopened = workspace.fit_client_window(key, expanded, None).unwrap();
        assert_eq!((reopened.requested.x, reopened.requested.y), (96.0, 136.0));
        assert_eq!((reopened.requested.width, reopened.requested.height), (expanded.width, expanded.height));
    }

    #[test]
    fn note_client_content_size_grows_until_user_resizes() {
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(AppliedWindowSize { width: 1000.0, height: 700.0 });
        let key = FloatingWindowKey::NoteEditor(NoteEditorWindowId(1));
        let compact = PreferredWindowSize { width: 420.0, height: 320.0 };
        let details = PreferredWindowSize { width: 700.0, height: 450.0 };
        workspace.mount(key, mount(1));

        let initial = workspace.fit_content_sized_client_window(key, compact, None).unwrap();
        let expanded = workspace.fit_content_sized_client_window(key, details, None).unwrap();
        assert_eq!((expanded.fitted.x, expanded.fitted.y), (initial.fitted.x, initial.fitted.y));
        assert_eq!((expanded.fitted.width, expanded.fitted.height), (700.0, 450.0));

        let hidden = workspace.fit_content_sized_client_window(key, compact, None).unwrap();
        assert_eq!(hidden.fitted, expanded.fitted);
        workspace.set_preferred_size(key, compact);
        workspace.unmount(key);
        workspace.mount(key, mount(2));
        let docked = workspace.fit_content_sized_client_window(key, details, None).unwrap();
        assert_eq!((docked.fitted.width, docked.fitted.height), (420.0, 320.0));
    }

    #[test]
    fn note_dock_resets_only_hidden_details_auto_size_and_retains_position() {
        let mut workspace = FloatingWorkspace::default();
        let viewport = AppliedWindowSize { width: 1516.0, height: 937.0 };
        workspace.set_client_viewport(viewport);
        let id = NoteEditorWindowId(1);
        let key = FloatingWindowKey::NoteEditor(id);
        let compact = PreferredWindowSize { width: 420.0, height: 320.0 };
        let expanded = PreferredWindowSize { width: 1446.0, height: 558.0 };
        workspace.mount(key, mount(1));
        let initial = workspace.fit_content_sized_client_window(key, compact, None).unwrap();
        let drag = workspace.reserve_capture(key, mount(1), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, 20.0, 24.0, initial));
        assert!(workspace.update_move(drag, 48.0, 84.0, viewport));
        assert!(workspace.finish_capture(drag));
        let large = workspace.fit_content_sized_client_window(key, expanded, None).unwrap();
        assert_ne!(large.requested.x, initial.requested.x);

        workspace.unmount(key);
        workspace.mount_docked_note(id, mount(2), true);
        assert_eq!(workspace.fit_content_sized_client_window(key, compact, None).unwrap(), large);
        workspace.unmount(key);
        workspace.mount_docked_note(id, mount(3), false);
        let docked = workspace.fit_content_sized_client_window(key, compact, None).unwrap();
        assert_eq!((docked.requested.x, docked.requested.y), (large.requested.x, large.requested.y));
        assert_eq!((docked.requested.width, docked.requested.height), (420.0, 320.0));

        workspace.fit_content_sized_client_window(key, expanded, None).unwrap();
        let manual = PreferredWindowSize { width: 612.0, height: 478.0 };
        assert!(workspace.set_preferred_size(key, manual));
        workspace.unmount(key);
        workspace.mount_docked_note(id, mount(4), false);
        let restored = workspace.fit_content_sized_client_window(key, compact, None).unwrap();
        assert_eq!((restored.requested.width, restored.requested.height), (manual.width, manual.height));
        assert_eq!((restored.requested.x, restored.requested.y), (large.requested.x, large.requested.y));
    }

    #[test]
    fn todo_client_placement_uses_the_column_below_a_wide_note() {
        let mut workspace = FloatingWorkspace::default();
        workspace.set_client_viewport(AppliedWindowSize { width: 1516.0, height: 937.0 });
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(1));
        let todo = FloatingWindowKey::TodoView;
        let note_size = PreferredWindowSize { width: 1427.0, height: 558.0 };
        let todo_size = PreferredWindowSize { width: 360.0, height: 260.0 };
        workspace.mount(note, mount(1));
        workspace.fit_client_window(note, note_size, None).unwrap();
        workspace.mount(todo, mount(2));
        let opened = workspace.fit_client_window(todo, todo_size, None).unwrap();
        assert_eq!((opened.fitted.x, opened.fitted.y), (16.0, 590.0));
        workspace.unmount(todo);
        workspace.mount(todo, mount(3));
        assert_eq!(workspace.fit_client_window(todo, todo_size, None), Some(opened));
    }

    #[test]
    fn adjacent_initial_position_fits_and_preserves_existing_geometry() {
        let sibling = FloatingRect { x: 16.0, y: 12.0, width: 760.0, height: 640.0 };
        let preferred = PreferredWindowSize { width: 640.0, height: 450.0 };
        let available = AppliedWindowSize { width: 1500.0, height: 900.0 };
        let compact = AppliedWindowSize { width: 1200.0, height: 900.0 };
        let position = super::adjacent_right_position(sibling, preferred, available, 16.0);
        assert_eq!(position, Some((792.0, 12.0)));
        assert_eq!(super::adjacent_right_position(sibling, preferred, compact, 16.0), None);

        let key = FloatingWindowKey::Settings;
        let mut workspace = FloatingWorkspace::default();
        workspace.mount_at_initial_position(key, mount(1), position);
        let bounds = workspace.fitted_rect(key, preferred, available).unwrap().fitted;
        assert_eq!((bounds.x, bounds.y), (792.0, 12.0));
        workspace.unmount(key);
        workspace.mount_at_initial_position(key, mount(2), Some((32.0, 48.0)));
        assert_eq!(workspace.fitted_rect(key, preferred, available).unwrap().fitted, bounds);

        let mut ordinary_workspace = FloatingWorkspace::default();
        ordinary_workspace.mount(key, mount(1));
        let ordinary = ordinary_workspace.fitted_rect(key, preferred, available).unwrap().fitted;
        ordinary_workspace.unmount(key);
        ordinary_workspace.mount_at_initial_position(key, mount(2), position);
        assert_eq!(ordinary_workspace.fitted_rect(key, preferred, available).unwrap().fitted, ordinary);
    }

    #[test]
    fn dashboard_editor_client_mount_keeps_settings_beside_it_and_preserves_reopen_bounds() {
        let mut workspace = FloatingWorkspace::default();
        let settings = FloatingWindowKey::Settings;
        let editor = FloatingWindowKey::DashboardEditor;
        let settings_size = PreferredWindowSize { width: 640.0, height: 600.0 };
        let editor_size = PreferredWindowSize { width: 448.0, height: 420.0 };
        workspace.set_client_viewport(AppliedWindowSize { width: 1516.0, height: 906.0 });
        workspace.mount(settings, mount(1));
        let settings_frame = workspace.fit_client_window(settings, settings_size, None).unwrap();
        workspace.mount_client_beside(editor, mount(2), settings, editor_size);
        let editor_frame = workspace.fit_client_window(editor, editor_size, None).unwrap();
        assert_eq!(settings_frame.fitted.x, 16.0);
        assert_eq!((editor_frame.fitted.x, editor_frame.fitted.y), (672.0, 16.0));
        assert!(workspace.is_mounted(settings, mount(1)));

        workspace.unmount(editor);
        workspace.mount_client_beside(editor, mount(3), settings, editor_size);
        let collapsed = workspace.fit_client_window_with_compact_title(
            editor, editor_size, Some(PreferredWindowSize { width: 223.0, height: 43.0 }),
        ).unwrap();
        assert_eq!((collapsed.fitted.x, collapsed.fitted.y), (672.0, 16.0));
        assert_eq!((collapsed.requested.width, collapsed.requested.height), (448.0, 420.0));
        assert_eq!(workspace.fit_client_window(editor, editor_size, None).unwrap().fitted, editor_frame.fitted);
    }

    #[test]
    fn fitting_clamps_size_and_position_without_overwriting_requested_geometry() {
        let requested = FloatingRect {
            x: 640.0,
            y: 420.0,
            width: 620.0,
            height: 440.0,
        };
        let fitted = fit_rect(
            requested,
            AppliedWindowSize {
                width: 500.0,
                height: 320.0,
            },
        );

        assert_eq!(
            fitted,
            FloatingRect {
                x: 0.0,
                y: 0.0,
                width: 500.0,
                height: 320.0,
            }
        );
        assert_eq!(requested.width, 620.0);
        assert_eq!(requested.height, 440.0);
        assert_eq!((requested.x, requested.y), (640.0, 420.0));
    }

    #[test]
    fn charts_and_sensitivity_keep_independent_mounts_and_capture() {
        let mut workspace = FloatingWorkspace::default();
        let charts = FloatingWindowKey::CalculationCharts;
        let sensitivity = FloatingWindowKey::CalculationSensitivity;
        workspace.set_client_viewport(AppliedWindowSize { width: 1514., height: 906. });
        workspace.mount(sensitivity, mount(1));
        workspace.mount(charts, mount(2));
        let frame = workspace.fit_client_window(
            charts, PreferredWindowSize { width: 560., height: 500. }, None,
        ).unwrap();
        let capture = workspace.reserve_capture(charts, mount(2), PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(capture, 20., 24., frame.drag_visible_size()));
        assert!(workspace.capture_is_current(capture));
        workspace.unmount(charts);
        workspace.mount(charts, mount(3));
        assert!(workspace.is_mounted(sensitivity, mount(1)));
        assert!(workspace.is_mounted(charts, mount(3)));
        assert!(!workspace.capture_is_current(capture));
        workspace.retire(charts);
        assert!(workspace.is_mounted(sensitivity, mount(1)));
        assert_eq!(workspace.focused_window(), Some(sensitivity));
    }

    #[test]
    fn recovered_mount_preserves_an_unrelated_floating_focus_owner() {
        let mut workspace = FloatingWorkspace::default();
        let current = FloatingWindowKey::CalculationPad;
        let recovered = FloatingWindowKey::QuickNotes(QuickNotesWindowId(51));
        workspace.mount(current, mount(1));
        workspace.mount_preserving_focus(recovered, mount(2));
        assert!(workspace.is_mounted(recovered, mount(2)));
        assert_eq!(workspace.focused_window(), Some(current));
        assert_eq!(workspace.mounted_order(), vec![recovered, current]);
    }

    #[test]
    fn alert_promotion_and_drag_preserve_the_existing_focus_owner() {
        let mut workspace = FloatingWorkspace::default();
        let tool = FloatingWindowKey::CalculationPad;
        let alert = FloatingWindowKey::TimerFinished;
        workspace.mount(tool, mount(1));
        workspace.mount_preserving_focus(alert, mount(2));
        assert!(workspace.raise_preserving_focus(alert));
        assert_eq!(workspace.focused_window(), Some(tool));
        assert_eq!(workspace.mounted_order(), vec![tool, alert]);

        let payload = workspace
            .reserve_capture(alert, mount(2), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                alert,
                PreferredWindowSize {
                    width: 420.0,
                    height: 156.0,
                },
                AppliedWindowSize {
                    width: 900.0,
                    height: 700.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture_preserving_focus(payload, 10.0, 10.0, geometry));
        assert_eq!(workspace.focused_window(), Some(tool));
        assert!(workspace.capture_is_current(payload));
    }

    #[test]
    fn passive_alert_never_becomes_the_focus_fallback_when_an_owner_closes() {
        let mut workspace = FloatingWorkspace::default();
        let first = FloatingWindowKey::CalculationPad;
        let second = FloatingWindowKey::NoteEditor(NoteEditorWindowId(82));
        let alert = FloatingWindowKey::TimerFinished;
        workspace.mount(first, mount(1));
        workspace.mount(second, mount(2));
        workspace.mount_preserving_focus(alert, mount(3));
        workspace.raise_preserving_focus(alert);
        assert_eq!(workspace.focused_window(), Some(second));

        workspace.retire(second);
        assert_eq!(workspace.focused_window(), Some(first));
        workspace.retire(first);
        assert_eq!(workspace.focused_window(), None);

        // The alert stays visually mounted and can still be explicitly raised,
        // but it never becomes the keyboard fallback owner.
        assert_eq!(workspace.mounted_order(), vec![alert]);
        assert!(workspace.raise(alert));
        assert_eq!(workspace.focused_window(), None);
    }

    #[test]
    fn shared_reservation_is_scoped_to_the_current_mount_and_kind() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let movement = workspace.reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move).unwrap();
        let resize = workspace.reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Resize).unwrap();
        assert_eq!(workspace.reserved_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move), Some(movement));
        assert_eq!(workspace.reserved_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Resize), Some(resize));
        assert_eq!(workspace.reserved_capture(HASH_GENERATOR_WINDOW, mount(2), PointerKind::Move), None);
        workspace.mount(HASH_GENERATOR_WINDOW, mount(2));
        assert_eq!(workspace.reserved_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move), None);
        assert_eq!(workspace.reserved_capture(HASH_GENERATOR_WINDOW, mount(2), PointerKind::Move), None);
    }

    #[test]
    fn remount_revokes_old_pointer_capture_and_preserves_position() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 8.0, 9.0, geometry));
        assert!(workspace.update_move(
            payload,
            28.0,
            39.0,
            AppliedWindowSize {
                width: 1000.0,
                height: 800.0,
            }
        ));

        workspace.mount(HASH_GENERATOR_WINDOW, mount(2));

        assert!(!workspace.capture_is_current(payload));
        assert!(!workspace.begin_capture(payload, 80.0, 90.0, geometry));
        assert!(!workspace.update_move(
            payload,
            80.0,
            90.0,
            AppliedWindowSize {
                width: 1000.0,
                height: 800.0,
            }
        ));
        assert!(!workspace.finish_capture(payload));
        let rect = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();
        assert_eq!((rect.requested.x, rect.requested.y), (40.0, 50.0));
    }

    #[test]
    fn multi_manager_attached_mount_coexists_and_replacement_revokes_its_drag() {
        let mut workspace = FloatingWorkspace::default();
        let multi_manager = FloatingWindowKey::MultiManager;
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(71));
        workspace.mount(multi_manager, mount(1));
        workspace.mount(note, mount(2));
        assert_eq!(workspace.mounted_order(), [multi_manager, note]);

        let payload = workspace
            .reserve_capture(multi_manager, mount(1), PointerKind::Move)
            .unwrap();
        workspace.mount(multi_manager, mount(3));

        assert!(!workspace.capture_is_current(payload));
        let stale_geometry = workspace
            .fitted_rect(
                multi_manager,
                PreferredWindowSize {
                    width: 720.0,
                    height: 560.0,
                },
                AppliedWindowSize {
                    width: 1200.0,
                    height: 900.0,
                },
            )
            .unwrap();
        assert!(!workspace.begin_capture(payload, 12.0, 12.0, stale_geometry));
        assert_eq!(workspace.mounted_order(), [note, multi_manager]);

        let current = workspace
            .reserve_capture(multi_manager, mount(3), PointerKind::Move)
            .unwrap();
        let viewport = AppliedWindowSize {
            width: 1200.0,
            height: 900.0,
        };
        let geometry = workspace
            .fitted_rect(
                multi_manager,
                PreferredWindowSize {
                    width: 720.0,
                    height: 560.0,
                },
                viewport,
            )
            .unwrap();
        assert!(workspace.begin_capture(current, 20.0, 20.0, geometry));
        assert!(workspace.update_move(current, 80.0, 90.0, viewport));
        let moved = workspace
            .fitted_rect(
                multi_manager,
                PreferredWindowSize {
                    width: 720.0,
                    height: 560.0,
                },
                viewport,
            )
            .unwrap()
            .requested;

        workspace.unmount(multi_manager);
        assert!(!workspace.capture_is_current(current));
        assert!(!workspace.finish_capture(current));
        workspace.mount(multi_manager, mount(4));
        let reopened = workspace
            .fitted_rect(
                multi_manager,
                PreferredWindowSize {
                    width: 720.0,
                    height: 560.0,
                },
                viewport,
            )
            .unwrap();
        assert_eq!((reopened.requested.x, reopened.requested.y), (moved.x, moved.y));
        assert_eq!(workspace.focused_window(), Some(multi_manager));
    }

    #[test]
    fn multi_manager_paths_reopen_keeps_session_geometry_and_rejects_old_capture() {
        let mut workspace = FloatingWorkspace::default();
        let paths = FloatingWindowKey::MultiManagerPaths;
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(82));
        let viewport = AppliedWindowSize {
            width: 1200.0,
            height: 900.0,
        };
        let default = PreferredWindowSize {
            width: 560.0,
            height: 360.0,
        };
        workspace.mount(paths, mount(1));
        workspace.mount(note, mount(2));
        assert_eq!(workspace.mounted_order(), [paths, note]);

        let stale = workspace
            .reserve_capture(paths, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace.fitted_rect(paths, default, viewport).unwrap();
        assert!(workspace.begin_capture(stale, 10.0, 12.0, geometry));
        assert!(workspace.update_move(stale, 70.0, 82.0, viewport));
        let requested = workspace.fitted_rect(paths, default, viewport).unwrap().requested;

        workspace.unmount(paths);
        assert!(!workspace.capture_is_current(stale));
        assert!(!workspace.finish_capture(stale));
        workspace.mount(paths, mount(3));

        let reopened = workspace.fitted_rect(paths, default, viewport).unwrap();
        assert_eq!((reopened.requested.x, reopened.requested.y), (requested.x, requested.y));
        assert_eq!(workspace.focused_window(), Some(paths));
        assert_eq!(workspace.mounted_order(), [note, paths]);
        assert!(!workspace.begin_capture(stale, 70.0, 82.0, reopened));
    }

    #[test]
    fn tempfile_create_narrow_content_floor_preserves_requested_size() {
        let mut workspace = FloatingWorkspace::default();
        let key = FloatingWindowKey::TempfileCreate;
        let preferred = PreferredWindowSize { width: 215.0, height: 166.0 };
        workspace.set_client_viewport(AppliedWindowSize { width: 1516.0, height: 906.0 });
        workspace.mount(key, mount(1));
        workspace.set_preferred_size(key, preferred);

        let shown = workspace.fit_client_window(key, preferred, None).unwrap();
        assert_eq!((shown.fitted.x, shown.fitted.y), (16.0, 16.0));
        assert_eq!((shown.fitted.width, shown.fitted.height), (215.0, 218.0));
        assert_eq!(shown.requested.height, 166.0);

        let title = PreferredWindowSize { width: 204.0, height: 43.0 };
        let collapsed = workspace.fit_client_window_with_compact_title(key, preferred, Some(title)).unwrap();
        assert_eq!(collapsed.fitted.height, 43.0);
        assert_eq!(workspace.preferred_size(key, title).height, 166.0);
    }

    #[test]
    fn tempfile_forms_have_independent_mounts_and_reject_stale_capture() {
        let mut workspace = FloatingWorkspace::default();
        let create = FloatingWindowKey::TempfileCreate;
        let alias = FloatingWindowKey::TempfileAlias;
        let viewport = AppliedWindowSize { width: 1000.0, height: 800.0 };
        workspace.mount(create, mount(1));
        workspace.mount(alias, mount(1));
        assert_eq!(workspace.mounted_order(), [create, alias]);

        let stale = workspace.reserve_capture(create, mount(1), PointerKind::Move).unwrap();
        let geometry = workspace.fitted_rect(create, PreferredWindowSize { width: 360.0, height: 240.0 }, viewport).unwrap();
        assert!(workspace.begin_capture(stale, 10.0, 12.0, geometry));
        workspace.mount(create, mount(2));

        assert!(!workspace.capture_is_current(stale));
        assert!(!workspace.begin_capture(stale, 20.0, 22.0, geometry));
        assert!(workspace.is_mounted(alias, mount(1)));
        assert_eq!(workspace.mounted_order(), [alias, create]);
    }

    #[test]
    fn inbox_mount_retires_only_its_own_capture_and_restores_timer_focus() {
        let mut workspace = FloatingWorkspace::default();
        let timer = FloatingWindowKey::Timer;
        let inbox = FloatingWindowKey::NotificationInbox;
        workspace.mount(timer, mount(1));
        workspace.mount(inbox, mount(2));
        let resize = workspace.reserve_capture(inbox, mount(2), PointerKind::Resize).unwrap();
        let geometry = workspace.fitted_rect(
            inbox,
            super::super::notification_inbox::DEFAULT_SIZE,
            AppliedWindowSize { width: 1100., height: 800. },
        ).unwrap();
        assert!(workspace.begin_capture(resize, geometry.fitted.x, geometry.fitted.y, geometry));
        assert!(workspace.capture_is_current(resize));
        assert_eq!(workspace.mounted_order(), [timer, inbox]);
        workspace.unmount(inbox);
        assert_eq!(workspace.focused_window(), Some(timer));
        assert!(workspace.is_mounted(timer, mount(1)));
        workspace.mount(inbox, mount(3));
        assert!(!workspace.capture_is_current(resize));
        assert!(!workspace.is_mounted(inbox, mount(2)));
        assert!(workspace.is_mounted(inbox, mount(3)));
    }

    #[test]
    fn timer_mount_coexists_and_rejects_capture_after_reopen() {
        let mut workspace = FloatingWorkspace::default();
        let timer = FloatingWindowKey::Timer;
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(84));
        let viewport = AppliedWindowSize { width: 1100.0, height: 800.0 };
        let size = PreferredWindowSize { width: 480.0, height: 320.0 };
        workspace.mount(timer, mount(1));
        workspace.mount(note, mount(2));
        assert_eq!(workspace.mounted_order(), [timer, note]);

        let old = workspace.reserve_capture(timer, mount(1), PointerKind::Move).unwrap();
        let geometry = workspace.fitted_rect(timer, size, viewport).unwrap();
        assert!(workspace.begin_capture(old, geometry.fitted.x, geometry.fitted.y, geometry));
        assert!(workspace.update_move(old, geometry.fitted.x + 40.0, geometry.fitted.y + 30.0, viewport));
        workspace.unmount(timer);
        workspace.mount(timer, mount(3));

        assert!(!workspace.capture_is_current(old));
        assert!(!workspace.finish_capture(old));
        assert!(workspace.is_mounted(timer, mount(3)));
        assert_eq!(workspace.mounted_order(), [note, timer]);
        assert_eq!(workspace.focused_window(), Some(timer));
    }

    #[test]
    fn settings_reopen_keeps_geometry_coexists_and_rejects_old_frame_capture() {
        let mut workspace = FloatingWorkspace::default();
        let settings = FloatingWindowKey::Settings;
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(83));
        let viewport = AppliedWindowSize {
            width: 1200.0,
            height: 900.0,
        };
        let default = PreferredWindowSize {
            width: 640.0,
            height: 450.0,
        };
        workspace.mount(settings, mount(1));
        workspace.mount(note, mount(2));
        assert_eq!(workspace.mounted_order(), [settings, note]);

        let stale = workspace
            .reserve_capture(settings, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace.fitted_rect(settings, default, viewport).unwrap();
        assert!(workspace.begin_capture(stale, 10.0, 12.0, geometry));
        assert!(workspace.update_move(stale, 70.0, 82.0, viewport));
        let requested = workspace.fitted_rect(settings, default, viewport).unwrap().requested;

        workspace.unmount(settings);
        assert!(!workspace.capture_is_current(stale));
        assert!(!workspace.finish_capture(stale));
        workspace.mount(settings, mount(3));

        let reopened = workspace.fitted_rect(settings, default, viewport).unwrap();
        assert_eq!((reopened.requested.x, reopened.requested.y), (requested.x, requested.y));
        assert_eq!(workspace.mounted_order(), [note, settings]);
        assert_eq!(workspace.focused_window(), Some(settings));
        assert!(!workspace.begin_capture(stale, 70.0, 82.0, reopened));
    }

    #[test]
    fn active_capture_identity_survives_render_and_refreshes_for_next_painted_gesture() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();

        for kind in [PointerKind::Move, PointerKind::Resize] {
            let payload = workspace
                .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), kind)
                .unwrap();
            assert!(workspace.begin_capture(payload, 10.0, 12.0, geometry));
            assert_eq!(
                workspace.reserve_capture(HASH_GENERATOR_WINDOW, mount(1), kind),
                Some(payload)
            );
            assert!(workspace.capture_is_current(payload));
            assert!(workspace.finish_capture(payload));
            assert!(!workspace.capture_is_current(payload));
            assert!(workspace.begin_capture(payload, 10.0, 12.0, geometry));
            assert!(workspace.finish_capture(payload));

            let next = workspace
                .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), kind)
                .unwrap();
            assert_ne!(next.sequence, payload.sequence);
            assert!(!workspace.begin_capture(payload, 10.0, 12.0, geometry));
        }
    }

    #[test]
    fn finishing_a_focus_click_preserves_requested_position_after_viewport_clamp() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let wide = AppliedWindowSize {
            width: 800.0,
            height: 600.0,
        };
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                wide,
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 150.0, 150.0, geometry));
        assert!(workspace.update_move(payload, 310.0, 290.0, wide));
        assert!(workspace.finish_capture(payload));

        let narrow = AppliedWindowSize {
            width: 700.0,
            height: 500.0,
        };
        let fitted = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                narrow,
            )
            .unwrap();
        assert_eq!((fitted.requested.x, fitted.requested.y), (180.0, 160.0));
        assert_eq!((fitted.fitted.x, fitted.fitted.y), (80.0, 60.0));

        let click = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(click, 350.0, 250.0, fitted));
        assert!(!workspace.capture_has_moved(click));
        assert!(!workspace.move_threshold_crossed(click, 350.0, 250.0));
        assert!(workspace.finish_capture(click));
        let after_click = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                narrow,
            )
            .unwrap();
        assert_eq!(
            (after_click.requested.x, after_click.requested.y),
            (180.0, 160.0)
        );
    }

    #[test]
    fn move_release_only_commits_after_the_gpui_drag_threshold() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                HASH_GENERATOR_WINDOW,
                PreferredWindowSize {
                    width: 620.0,
                    height: 440.0,
                },
                AppliedWindowSize {
                    width: 1000.0,
                    height: 800.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 40.0, 50.0, geometry));

        assert!(!workspace.move_threshold_crossed(payload, 41.0, 50.0));
        assert!(workspace.move_threshold_crossed(payload, 42.1, 50.0));
        assert!(!workspace.capture_has_moved(payload));
    }

    #[test]
    fn dragging_from_a_clamped_position_uses_the_visible_origin_and_stays_in_bounds() {
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        let preferred = PreferredWindowSize {
            width: 620.0,
            height: 440.0,
        };
        let large_viewport = AppliedWindowSize {
            width: 800.0,
            height: 600.0,
        };
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        let initial = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, large_viewport)
            .unwrap();
        assert!(workspace.begin_capture(payload, 200.0, 200.0, initial));
        assert!(workspace.update_move(payload, 360.0, 340.0, large_viewport));
        assert!(workspace.finish_capture(payload));

        let smaller_viewport = AppliedWindowSize {
            width: 700.0,
            height: 500.0,
        };
        let fitted = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, smaller_viewport)
            .unwrap();
        assert_eq!((fitted.requested.x, fitted.requested.y), (180.0, 160.0));
        assert_eq!((fitted.fitted.x, fitted.fitted.y), (80.0, 60.0));
        let payload = workspace
            .reserve_capture(HASH_GENERATOR_WINDOW, mount(1), PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(payload, 300.0, 300.0, fitted));
        assert!(workspace.update_move(payload, 290.0, 290.0, smaller_viewport));
        let inward = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, smaller_viewport)
            .unwrap();
        assert_eq!((inward.requested.x, inward.requested.y), (70.0, 50.0));

        assert!(workspace.update_move(payload, 310.0, 310.0, smaller_viewport));
        assert!(workspace.finish_capture(payload));

        let rect = workspace
            .fitted_rect(HASH_GENERATOR_WINDOW, preferred, smaller_viewport)
            .unwrap();
        assert_eq!((rect.requested.x, rect.requested.y), (80.0, 60.0));
        assert_eq!((rect.fitted.x, rect.fitted.y), (80.0, 60.0));
    }

    #[test]
    fn raising_a_mounted_window_updates_focus_and_paint_order() {
        let mut workspace = FloatingWorkspace::default();
        let notes = super::FloatingWindowKey::NoteEditor(super::NoteEditorWindowId(1));
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        workspace.mount(notes, mount(2));
        assert_eq!(
            workspace.mounted_order(),
            vec![HASH_GENERATOR_WINDOW, notes]
        );
        assert!(workspace.is_focused(notes));

        assert!(workspace.raise(HASH_GENERATOR_WINDOW));

        assert_eq!(
            workspace.mounted_order(),
            vec![notes, HASH_GENERATOR_WINDOW]
        );
        assert!(workspace.is_focused(HASH_GENERATOR_WINDOW));
        assert!(!workspace.raise(super::FloatingWindowKey::NoteEditor(super::NoteEditorWindowId(2))));
    }

    #[test]
    fn clipboard_modify_rehost_rekeys_mount_without_losing_geometry_or_focus_order() {
        let mut workspace = FloatingWorkspace::default();
        let old_key = FloatingWindowKey::ClipboardModify(ClipboardModifyWindowId(7, 4));
        let new_key = FloatingWindowKey::ClipboardModify(ClipboardModifyWindowId(7, 5));
        let note_key = FloatingWindowKey::NoteEditor(NoteEditorWindowId(3));
        let available = AppliedWindowSize {
            width: 1200.0,
            height: 800.0,
        };
        let preferred = PreferredWindowSize {
            width: 900.0,
            height: 640.0,
        };
        workspace.mount(note_key, mount(3));
        workspace.mount(old_key, mount(4));
        let geometry = workspace.fitted_rect(old_key, preferred, available).unwrap();
        let capture = workspace
            .reserve_capture(old_key, mount(4), PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(capture, 100.0, 100.0, geometry));
        assert!(workspace.update_move(capture, 150.0, 160.0, available));
        assert!(workspace.finish_capture(capture));
        let resized = PreferredWindowSize {
            width: 880.0,
            height: 620.0,
        };
        workspace.set_preferred_size(old_key, resized);
        let requested = workspace.fitted_rect(old_key, preferred, available).unwrap().requested;

        let stale_capture = workspace
            .reserve_capture(old_key, mount(4), PointerKind::Resize)
            .unwrap();
        let resize_geometry = workspace.fitted_rect(old_key, preferred, available).unwrap();
        assert!(workspace.begin_capture(stale_capture, 200.0, 200.0, resize_geometry));
        workspace.unmount(old_key);
        workspace.rekey_mount(old_key, new_key, mount(5));

        assert!(!workspace.capture_is_current(stale_capture));
        assert!(workspace.is_mounted(new_key, mount(5)));
        assert_eq!(workspace.mounted_order(), vec![note_key, new_key]);
        assert!(workspace.is_focused(new_key));
        assert_eq!(workspace.preferred_size(new_key, preferred), resized);
        let rebound = workspace.fitted_rect(new_key, preferred, available).unwrap().requested;
        assert_eq!((rebound.x, rebound.y), (requested.x, requested.y));
        workspace.retire(new_key);
        assert_eq!(workspace.mounted_order(), vec![note_key]);
        assert!(workspace.fitted_rect(new_key, preferred, available).is_none());
    }

    #[test]
    fn snippets_rehost_rekeys_mount_and_keeps_other_floating_windows() {
        let mut workspace = FloatingWorkspace::default();
        let old_key = FloatingWindowKey::Snippets(SnippetsWindowId(8, 4));
        let new_key = FloatingWindowKey::Snippets(SnippetsWindowId(8, 5));
        let note_key = FloatingWindowKey::NoteEditor(NoteEditorWindowId(3));
        let available = AppliedWindowSize {
            width: 1200.0,
            height: 800.0,
        };
        workspace.mount(note_key, mount(3));
        workspace.mount(old_key, mount(4));
        let preferred = PreferredWindowSize {
            width: 600.0,
            height: 500.0,
        };
        let rect = workspace.fitted_rect(old_key, preferred, available).unwrap();
        let capture = workspace
            .reserve_capture(old_key, mount(4), PointerKind::Move)
            .unwrap();
        assert!(workspace.begin_capture(capture, 40.0, 40.0, rect));
        assert!(workspace.update_move(
            capture,
            45.0,
            52.0,
            available,
        ));
        assert!(workspace.finish_capture(capture));
        let geometry = workspace.fitted_rect(old_key, preferred, available).unwrap();
        assert_ne!((geometry.requested.x, geometry.requested.y), (rect.requested.x, rect.requested.y));
        workspace.set_preferred_size(
            old_key,
            PreferredWindowSize {
                width: 620.0,
                height: 510.0,
            },
        );

        workspace.rekey_mount(old_key, new_key, mount(5));

        assert!(workspace.is_mounted(new_key, mount(5)));
        assert_eq!(workspace.mounted_order(), vec![note_key, new_key]);
        assert!(workspace.is_focused(new_key));
        assert_eq!(workspace.preferred_size(new_key, preferred).width, 620.0);
        let rebound = workspace.fitted_rect(new_key, preferred, available).unwrap();
        assert_eq!((rebound.requested.x, rebound.requested.y), (geometry.requested.x, geometry.requested.y));
        assert!(workspace.fitted_rect(note_key, preferred, available).is_some());
    }

    #[test]
    fn note_windows_keep_independent_size_and_pointer_resize_state() {
        let mut workspace = FloatingWorkspace::default();
        let first = FloatingWindowKey::NoteEditor(NoteEditorWindowId(1));
        let second = FloatingWindowKey::NoteEditor(NoteEditorWindowId(2));
        workspace.mount(first, mount(1));
        workspace.mount(second, mount(2));
        let available = AppliedWindowSize {
            width: 1200.0,
            height: 900.0,
        };
        let default = PreferredWindowSize {
            width: 760.0,
            height: 620.0,
        };
        let geometry = workspace.fitted_rect(first, default, available).unwrap();
        let payload = workspace
            .reserve_capture(first, mount(1), PointerKind::Resize)
            .unwrap();
        assert!(workspace.begin_capture(payload, 0.0, 0.0, geometry));
        assert!(workspace.update_resize(
            payload,
            80.0,
            40.0,
            PreferredWindowSize {
                width: 460.0,
                height: 360.0,
            },
            PreferredWindowSize {
                width: 8192.0,
                height: 8192.0,
            },
        ));
        assert_eq!(
            workspace.preferred_size(first, default),
            PreferredWindowSize {
                width: 840.0,
                height: 660.0,
            }
        );
        assert!(workspace.update_resize(
            payload,
            0.0,
            0.0,
            PreferredWindowSize {
                width: 460.0,
                height: 360.0,
            },
            PreferredWindowSize {
                width: 8192.0,
                height: 8192.0,
            },
        ));
        assert!(workspace.finish_capture(payload));
        assert_eq!(
            workspace.preferred_size(first, default),
            default
        );
        assert_eq!(workspace.preferred_size(second, default), default);
    }

    #[test]
    fn retiring_a_note_clears_its_capture_geometry_and_stack_entry() {
        let mut workspace = FloatingWorkspace::default();
        let first = FloatingWindowKey::NoteEditor(NoteEditorWindowId(1));
        let second = FloatingWindowKey::NoteEditor(NoteEditorWindowId(2));
        workspace.mount(first, mount(1));
        workspace.mount(second, mount(2));
        let payload = workspace
            .reserve_capture(first, mount(1), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                first,
                PreferredWindowSize {
                    width: 760.0,
                    height: 620.0,
                },
                AppliedWindowSize {
                    width: 1200.0,
                    height: 900.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(payload, 12.0, 18.0, geometry));
        workspace.retire(first);
        assert!(!workspace.capture_is_current(payload));
        assert_eq!(workspace.mounted_order(), vec![second]);
        assert_eq!(workspace.focused_window(), Some(second));
        assert!(workspace.fitted_rect(first, PreferredWindowSize {
            width: 760.0,
            height: 620.0,
        }, AppliedWindowSize {
            width: 1200.0,
            height: 900.0,
        }).is_none());
    }

    #[test]
    fn calculation_pad_coexists_with_notes_and_hash_and_rejects_stale_capture() {
        let mut workspace = FloatingWorkspace::default();
        let note = FloatingWindowKey::NoteEditor(NoteEditorWindowId(41));
        workspace.mount(HASH_GENERATOR_WINDOW, mount(1));
        workspace.mount(note, mount(2));
        workspace.mount(CALCULATION_PAD_WINDOW, mount(3));

        assert_eq!(
            workspace.mounted_order(),
            vec![HASH_GENERATOR_WINDOW, note, CALCULATION_PAD_WINDOW]
        );
        assert!(workspace.is_focused(CALCULATION_PAD_WINDOW));
        assert!(workspace.raise(note));
        assert!(workspace.is_focused(note));
        assert_eq!(
            workspace.mounted_order(),
            vec![HASH_GENERATOR_WINDOW, CALCULATION_PAD_WINDOW, note]
        );

        let capture = workspace
            .reserve_capture(CALCULATION_PAD_WINDOW, mount(3), PointerKind::Move)
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                CALCULATION_PAD_WINDOW,
                PreferredWindowSize {
                    width: 900.0,
                    height: 650.0,
                },
                AppliedWindowSize {
                    width: 1200.0,
                    height: 900.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(capture, 100.0, 100.0, geometry));
        workspace.mount(CALCULATION_PAD_WINDOW, mount(4));

        assert!(!workspace.capture_is_current(capture));
        assert!(!workspace.finish_capture(capture));
        assert!(workspace.is_mounted(CALCULATION_PAD_WINDOW, mount(4)));
        assert_eq!(workspace.focused_window(), Some(CALCULATION_PAD_WINDOW));

        workspace.retire(CALCULATION_PAD_WINDOW);
        assert_eq!(workspace.mounted_order(), vec![HASH_GENERATOR_WINDOW, note]);
        assert_eq!(workspace.focused_window(), Some(note));
    }

    #[test]
    fn mouse_gestures_reopen_retains_geometry_and_rejects_old_capture() {
        let key = FloatingWindowKey::MouseGestures;
        let first_mount = mount(73);
        let second_mount = mount(74);
        let viewport = AppliedWindowSize {
            width: 1200.0,
            height: 900.0,
        };
        let size = PreferredWindowSize {
            width: 760.0,
            height: 460.0,
        };
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(key, first_mount);
        assert!(workspace.set_preferred_size(key, size));

        let initial = workspace.fitted_rect(key, size, viewport).unwrap();
        let drag = workspace.reserve_capture(key, first_mount, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(drag, initial.fitted.x, initial.fitted.y, initial));
        assert!(workspace.update_move(
            drag,
            initial.fitted.x + 45.0,
            initial.fitted.y + 35.0,
            viewport,
        ));
        assert!(workspace.finish_capture(drag));
        let stale = workspace.reserve_capture(key, first_mount, PointerKind::Resize).unwrap();
        let before_close = workspace.fitted_rect(key, size, viewport).unwrap();

        workspace.unmount(key);
        assert!(!workspace.is_mounted(key, first_mount));
        workspace.mount(key, second_mount);
        let reopened = workspace.fitted_rect(key, size, viewport).unwrap();

        assert_eq!(workspace.preferred_size(key, size), size);
        assert_eq!(reopened.requested.width, size.width);
        assert_eq!(reopened.requested.height, size.height);
        assert_eq!((reopened.requested.x, reopened.requested.y), (before_close.requested.x, before_close.requested.y));
        assert!(!workspace.begin_capture(
            stale,
            reopened.fitted.x,
            reopened.fitted.y,
            reopened,
        ));
        assert!(workspace.is_mounted(key, second_mount));
    }
}
