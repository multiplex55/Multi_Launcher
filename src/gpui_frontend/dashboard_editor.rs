//! Attached editor for the canonical checked Dashboard draft.
use super::*;
use gpui_kit::base::{Selectable, StyledExt};
use multi_launcher::dashboard::checked_editor::{DashboardDraft, DashboardPlacementProblem, SaveError, SlotToken};
use multi_launcher::dashboard::config::GridConfig;
use multi_launcher::dashboard::placement::{Placement, PlacementOutcome, SplitDirection};
use multi_launcher::dashboard::widgets::WidgetRegistry;
use multi_launcher::plugin::Plugin;
use jump::{Control, SlotControl};
mod chooser_rows;
pub(super) use chooser_rows::ChoiceRows;
pub(super) use jump::Status as DashboardJumpStatus;
mod mode_chooser;
mod refresh_selection;
mod refresh_fields;
mod jump;
mod calendar_properties;
mod layout_warnings;
mod recent_notes_properties;
mod scratchpad_properties;
mod quick_tools_properties;
mod recent_commands_properties;
mod pinned_commands_properties;
mod placement_fields;
mod presentation;
mod reset_confirmation;
mod slot_fields;
mod timers_properties;
mod stopwatch_properties;
mod browser_tabs_properties;
mod clipboard_snippets_properties;
mod monitor_properties;
mod notes_display_properties;
mod reference_properties;
mod system_status_properties;
mod layouts_properties;
mod now_playing_properties;
mod plugin_home_properties;
mod todo_properties;
mod weather_properties;
mod tempfiles_properties;
mod pinned_results_properties;
mod query_list_properties;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::DashboardEditor;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 510.0,
    height: 420.0,
};
const ATTACHED_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 340.0, height: 420.0 };
const ATTACHED_EMPTY_HEIGHT: f32 = 390.0;
const ATTACHED_UNNAMED_SLOT_WIDTH: f32 = 417.0;
const ATTACHED_POPULATED_WIDTH: f32 = 508.0;
const ATTACHED_DIRECT_SWAP_ALLOWANCE: f32 = 112.0;
const ATTACHED_LABEL_MIN_WIDTH: f32 = 88.0;
const ATTACHED_SLOT_ROW_IDENTITY_MIN_WIDTH: f32 = 300.0;
const EDITOR_CONTENT_MAX_WIDTH: f32 = 900.0;
const EDITOR_BODY_PADDING: f32 = 8.0;
const ATTACHED_TITLE_HEIGHT: f32 = 43.0;
const ATTACHED_COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 223.0,
    height: ATTACHED_TITLE_HEIGHT,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.0,
    height: 260.0,
};
pub(super) const NATIVE_INITIAL_SIZE: (f32, f32) = (980.0, 720.0);
pub(super) const NATIVE_MIN_SIZE: (f32, f32) = (640.0, 420.0);
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1200.0,
    height: 1000.0,
};

pub(super) const HOST_KEY: &str = "dashboard-editor";

pub(super) const WAIT: &str = "Save or discard the Dashboard draft before closing.";

#[derive(Clone)]
struct PaintedSlot {
    token: SlotToken,
    widget: String,
    label: Option<String>,
    row: i32,
    col: i32,
    row_span: u8,
    col_span: u8,
}

impl PaintedSlot {
    fn placement(&self) -> Placement {
        Placement {
            row: self.row,
            col: self.col,
            row_span: self.row_span,
            col_span: self.col_span,
        }
    }

    fn preview_label(&self) -> String {
        match self.label.as_deref().filter(|label| !label.trim().is_empty()) {
            Some(label) if label != self.widget => format!("{label} ({})", self.widget),
            Some(label) => label.to_owned(),
            None => self.widget.clone(),
        }
    }

    fn tooltip(&self, ordinal: usize) -> String {
        format!(
            "S{ordinal} — {} (row {}, col {}, span {}x{})",
            self.preview_label(), self.row, self.col, self.row_span, self.col_span
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotHover {
    Header(SlotToken),
    Preview(SlotToken),
}

impl SlotHover {
    fn transition(self, current: Option<Self>, entered: bool) -> Option<Self> {
        // A leave event can arrive after another tile or header has taken hover.
        if entered { Some(self) } else { current.filter(|active| *active != self) }
    }
}

#[derive(Clone)]
struct PaintedDraft {
    grid: multi_launcher::dashboard::config::GridConfig,
    slots: Vec<PaintedSlot>,
    problems: Vec<DashboardPlacementProblem>,
    normalization_warnings: Vec<String>,
}

impl PaintedDraft {
    fn problem_tokens(&self) -> HashSet<SlotToken> {
        let mut tokens = HashSet::new();
        for problem in &self.problems {
            match *problem {
                DashboardPlacementProblem::EmptyGrid => {}
                DashboardPlacementProblem::OutsideGrid { token } => { tokens.insert(token); }
                DashboardPlacementProblem::Overlap { first, second, .. } => {
                    tokens.extend([first, second]);
                }
            }
        }
        tokens
    }

    fn problem_text(&self, problem: DashboardPlacementProblem) -> String {
        let slot = |token| self.slots.iter().find(|slot| slot.token == token);
        let label = |token| slot(token).map(|slot| slot.label.as_deref().unwrap_or(&slot.widget))
            .unwrap_or("another slot");
        match problem {
            DashboardPlacementProblem::EmptyGrid => "Dashboard grid must have rows and columns".into(),
            DashboardPlacementProblem::OutsideGrid { token } => {
                if let Some(slot) = slot(token) {
                    format!("Slot '{}' at row {}, col {} exceeds the {}x{} grid.",
                        label(token), slot.row, slot.col, self.grid.rows, self.grid.cols)
                } else {
                    "Dashboard slot exceeds the grid".into()
                }
            }
            DashboardPlacementProblem::Overlap { first, second, row, col } => {
                format!("Slot '{}' overlaps '{}' at row {row}, col {col}", label(first), label(second))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PreviewPlacement {
    row: i32,
    col: i32,
    row_span: u8,
    col_span: u8,
}

impl PreviewPlacement {
    fn between(start: (u8, u8), end: (u8, u8)) -> Self {
        Self {
            row: i32::from(start.0.min(end.0)),
            col: i32::from(start.1.min(end.1)),
            row_span: start.0.abs_diff(end.0) + 1,
            col_span: start.1.abs_diff(end.1) + 1,
        }
    }

    fn from_slot(slot: &PaintedSlot) -> Self {
        Self {
            row: slot.row,
            col: slot.col,
            row_span: slot.row_span.max(1),
            col_span: slot.col_span.max(1),
        }
    }

    fn overlaps(self, other: Self) -> bool {
        let end = |start: i32, span| start.saturating_add(i32::from(span));
        self.row < end(other.row, other.row_span)
            && other.row < end(self.row, self.row_span)
            && self.col < end(other.col, other.col_span)
            && other.col < end(self.col, self.col_span)
    }

    fn rejection(self, draft: &PaintedDraft, selected: SlotToken) -> Option<&'static str> {
        let rows = i32::from(draft.grid.rows);
        let cols = i32::from(draft.grid.cols);
        if self.row + i32::from(self.row_span) > rows || self.col + i32::from(self.col_span) > cols
        {
            return Some("Placement exceeds the Dashboard grid.");
        }
        draft
            .slots
            .iter()
            .filter(|slot| slot.token != selected && slot.row >= 0 && slot.col >= 0)
            .any(|slot| self.overlaps(Self::from_slot(slot)))
            .then_some("Placement overlaps another Dashboard slot.")
    }
}

fn preview_cell(bounds: Bounds<Pixels>, point: Point<Pixels>, rows: u8, cols: u8) -> (u8, u8) {
    let offset = point - bounds.origin;
    let index = |fraction: f32, cells: u8| {
        (fraction * f32::from(cells)).clamp(0.0, f32::from(cells.saturating_sub(1))) as u8
    };
    (
        index(offset.y / bounds.size.height, rows),
        index(offset.x / bounds.size.width, cols),
    )
}

impl PaintedDraft {
    fn slot_at(&self, cell: (u8, u8)) -> Option<SlotToken> {
        let cell = PreviewPlacement::between(cell, cell);
        self.slots
            .iter()
            .rev()
            .find(|slot| {
                slot.row >= 0 && slot.col >= 0 && cell.overlaps(PreviewPlacement::from_slot(slot))
            })
            .map(|slot| slot.token)
    }
}

struct PreviewPointer {
    authority: HostAuthority,
    revision: u64,
    selected: Option<SlotToken>,
    expected: Option<Placement>,
    snap_on_edit: bool,
    pressed_slot: Option<SlotToken>,
    bounds: Bounds<Pixels>,
    visible_bounds: Bounds<Pixels>,
    pressed: Point<Pixels>,
    dragging: bool,
    preview: Option<(PreviewPlacement, bool)>,
    _blur: Subscription,
    _activation: Subscription,
}

fn preview_selection_is_current(
    revision: u64,
    current_revision: u64,
    selected: Option<SlotToken>,
    current_selection: Option<SlotToken>,
) -> bool {
    revision == current_revision && selected == current_selection
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    action.action == "dashboard:settings"
        && action.args.is_none()
        && search_providers::search_routed(
            [&multi_launcher::plugins::settings::SettingsPlugin as &dyn Plugin],
            query,
            enabled,
            caps,
        )
        .iter()
        .any(|(name, candidate)| name == "settings" && candidate == action)
}

#[derive(Clone)]
pub(super) struct HostAuthority {
    window: WindowId,
    native: NativeWindow,
    popout: bool,
    visibility: RootVisibility,
    visibility_revision: u64,
    mount: utility_mount::MountReceipt,
}

impl HostAuthority {
    pub(super) fn is_foreground(&self) -> bool {
        self.mount.is_current()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                self.visibility_revision,
                Some(self.native),
                self.popout,
            )
    }

    pub(super) fn authorizes_popout(&self, root: &RootWindow, window: &Window) -> bool {
        !self.popout
            && self.window == window.window_handle().window_id()
            && root.native_window == Some(self.native)
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                self.visibility_revision,
                Some(self.native),
                false,
            )
    }

    fn owns(&self, editor: &Editor, window: &Window) -> bool {
        editor.open
            && self.window == window.window_handle().window_id()
            && self.window == editor.host.window_id()
            && self.mount.matches(&editor.mount)
            && self.is_foreground()
    }
}

pub(super) struct Editor {
    pub open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) host_native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    load_after_rehost: bool,
    pub(super) settings_origin: Option<settings_editor::SettingsShellReceipt>,
    pub(super) transfer_source: Option<HostAuthority>,
    focus: FocusHandle,
    jump: jump::ToolbarJump,
    slot_chooser: Option<slot_fields::SlotChooser>,
    pinned_chooser: Option<pinned_commands_properties::PinnedChooser>,
    todo_chooser: Option<todo_properties::TodoChooser>,
    mode_chooser: Option<mode_chooser::ModeChooser>,
    results_chooser: Option<pinned_results_properties::ResultsChooser>,
    review_jump: Option<reset_confirmation::ReviewJump>,
    collapse_focus: FocusHandle,
    title_close_focus: FocusHandle,
    collapsed: bool,
    resize_focus: FocusHandle,
    body_scroll: ScrollHandle,
    draft: Option<Arc<Mutex<DashboardDraft>>>,
    painted: Option<PaintedDraft>,
    selected: Option<SlotToken>,
    calendar_fields: Option<calendar_properties::Fields>,
    recent_notes_fields: Option<recent_notes_properties::Fields>,
    scratchpad_fields: Option<scratchpad_properties::Fields>,
    plugin_home_fields: Option<plugin_home_properties::Fields>,
    weather_fields: Option<weather_properties::Fields>,
    tempfiles_fields: Option<tempfiles_properties::Fields>,
    refresh_fields: Option<refresh_fields::Fields>,
    pinned_results_fields: Option<pinned_results_properties::Fields>,
    query_list_fields: Option<query_list_properties::Fields>,
    quick_tools_fields: Option<quick_tools_properties::Fields>,
    quick_tools_generation: u64,
    quick_tools_focused: Option<usize>,
    quick_tools_pointer_focus: Option<Option<usize>>,
    recent_commands_fields: Option<recent_commands_properties::Fields>,
    pinned_commands: pinned_commands_properties::State,
    recent_commands_count_focused: bool,
    recent_commands_pointer_focus: Option<bool>,
    timers_fields: Option<timers_properties::Fields>,
    timers_count_focused: bool,
    timers_pointer_focus: Option<bool>,
    clipboard_snippets_fields: Option<clipboard_snippets_properties::Fields>,
    clipboard_snippets_focused: Option<usize>,
    clipboard_snippets_pointer_focus: Option<Option<usize>>,
    recent_notes_transfer: Option<recent_notes_properties::Transfer>,
    recent_notes_transfer_id: u64,
    recent_notes_focused_field: Option<usize>,
    refresh_focused_field: Option<usize>,
    weather_focused_field: Option<usize>,
    scratchpad_focused_field: Option<usize>,
    tempfiles_focused_field: Option<usize>,
    pinned_results_focused_field: Option<usize>,
    query_list_focused_field: Option<usize>,
    calendar_focused_field: Option<usize>,
    recent_notes_pointer_focus: Option<Option<usize>>,
    refresh_pointer_focus: Option<Option<usize>>,
    weather_pointer_focus: Option<Option<usize>>,
    scratchpad_pointer_focus: Option<Option<usize>>,
    tempfiles_pointer_focus: Option<Option<usize>>,
    pinned_results_pointer_focus: Option<Option<usize>>,
    query_list_pointer_focus: Option<Option<usize>>,
    calendar_pointer_focus: Option<Option<usize>>,
    todo_fields: Option<todo_properties::Fields>,
    todo_focused_field: Option<usize>,
    todo_pointer_focus: Option<Option<usize>>,
    slot_labels: HashMap<SlotToken, slot_fields::LabelField>,
    slot_label_focused: Option<SlotToken>,
    slot_label_pointer_focus: Option<Option<SlotToken>>,
    placement_fields: HashMap<SlotToken, placement_fields::Fields>,
    grid_fields: Option<placement_fields::GridFields>,
    grid_field_focused: Option<usize>,
    grid_field_pointer_focus: Option<Option<usize>>,
    placement_field_focused: Option<(SlotToken, usize)>,
    placement_field_pointer_focus: Option<Option<(SlotToken, usize)>>,
    show_preview: bool,
    snap_on_edit: bool,
    show_swap: bool,
    show_remove: bool,
    collapsed_slots: HashSet<SlotToken>,
    preview_ordinals: HashMap<SlotToken, usize>,
    next_preview_ordinal: usize,
    presentation: Arc<presentation::Lane>,
    presentation_base: Option<presentation::Snapshot>,
    presentation_revision: Option<u64>,
    presentation_warning: Option<String>,
    blocked_warning: Option<(u64, String)>,
    preview_pointer: Option<PreviewPointer>,
    slot_hover: Option<SlotHover>,
    swap: Option<SlotToken>,
    dirty: bool,
    pub(super) busy: bool,
    unverified: bool,
    revision: u64,
    pub(super) status: Option<String>,
    lease: Option<Arc<AtomicBool>>,
    blur: Option<Subscription>,
    activation: Option<Subscription>,
    last_closed_mount: Option<utility_mount::MountReceipt>,
    last_close_owned_focus: bool,
}

impl Editor {
    fn new(
        root: WeakEntity<RootWindow>,
        host: AnyWindowHandle,
        host_native: Option<NativeWindow>,
        presentation: Arc<presentation::Lane>,
        jump_controller: JumpModeController,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let jump = jump::ToolbarJump::new(jump_controller, mount.clone(), cx);
        Self {
            open: true,
            root,
            owner,
            mount,
            host,
            host_native,
            popout: false,
            rehosting: false,
            load_after_rehost: false,
            settings_origin: None,
            transfer_source: None,
            focus: cx.focus_handle(),
            jump,
            slot_chooser: None,
            pinned_chooser: None,
            todo_chooser: None,
            mode_chooser: None,
            results_chooser: None,
            review_jump: None,
            collapse_focus: cx.focus_handle(),
            title_close_focus: cx.focus_handle(),
            collapsed: false,
            resize_focus: cx.focus_handle(),
            body_scroll: ScrollHandle::new(),
            draft: None,
            painted: None,
            selected: None,
            calendar_fields: None,
            recent_notes_fields: None,
            scratchpad_fields: None,
            plugin_home_fields: None,
            weather_fields: None,
            tempfiles_fields: None,
            refresh_fields: None,
            pinned_results_fields: None,
            query_list_fields: None,
            quick_tools_fields: None,
            quick_tools_generation: 0,
            quick_tools_focused: None,
            quick_tools_pointer_focus: None,
            recent_commands_fields: None,
            pinned_commands: pinned_commands_properties::State::default(),
            recent_commands_count_focused: false,
            recent_commands_pointer_focus: None,
            timers_fields: None,
            timers_count_focused: false,
            timers_pointer_focus: None,
            clipboard_snippets_fields: None,
            clipboard_snippets_focused: None,
            clipboard_snippets_pointer_focus: None,
            recent_notes_transfer: None,
            recent_notes_transfer_id: 0,
            recent_notes_focused_field: None,
            refresh_focused_field: None,
            weather_focused_field: None,
            scratchpad_focused_field: None,
            tempfiles_focused_field: None,
            pinned_results_focused_field: None,
            query_list_focused_field: None,
            calendar_focused_field: None,
            recent_notes_pointer_focus: None,
            refresh_pointer_focus: None,
            weather_pointer_focus: None,
            scratchpad_pointer_focus: None,
            tempfiles_pointer_focus: None,
            pinned_results_pointer_focus: None,
            query_list_pointer_focus: None,
            calendar_pointer_focus: None,
            todo_fields: None,
            todo_focused_field: None,
            todo_pointer_focus: None,
            slot_labels: HashMap::new(),
            slot_label_focused: None,
            slot_label_pointer_focus: None,
            placement_fields: HashMap::new(),
            grid_fields: None,
            grid_field_focused: None,
            grid_field_pointer_focus: None,
            placement_field_focused: None,
            placement_field_pointer_focus: None,
            show_preview: false,
            snap_on_edit: false,
            show_swap: true,
            show_remove: true,
            collapsed_slots: HashSet::new(),
            preview_ordinals: HashMap::new(),
            next_preview_ordinal: 1,
            presentation,
            presentation_base: None,
            presentation_revision: None,
            presentation_warning: None,
            blocked_warning: None,
            preview_pointer: None,
            slot_hover: None,
            swap: None,
            dirty: false,
            busy: false,
            unverified: false,
            revision: 0,
            status: None,
            lease: None,
            blur: None,
            activation: None,
            last_closed_mount: None,
            last_close_owned_focus: false,
        }
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }
    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open
            && !self.popout
            && self.mount.is_current()
            && self.floating_mount_identity() == mount
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
            || (!self.popout && (self.collapse_focus.is_focused(window)
                || self.title_close_focus.is_focused(window)))
    }
    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub(super) fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_focus(window, cx) {
            if !self.popout && self.collapsed {
                self.collapse_focus.focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        }
    }
    pub(super) fn focus_pointer(
        &self,
        kind: floating_workspace::PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            floating_workspace::PointerKind::Move => self.focus_host(window, cx),
            floating_workspace::PointerKind::Resize => self.resize_focus.focus(window, cx),
        }
    }
    fn pending_fields(&self, cx: &App) -> bool {
        self.calendar_pending(cx) || self.slot_label_pending(cx) || self.placement_fields_pending(cx) || self.todo_query_pending(cx)
            || self.recent_commands_count_pending(cx) || self.timers_count_pending(cx) || self.recent_notes_pending(cx) || self.weather_pending(cx) || self.scratchpad_pending(cx) || self.tempfiles_pending(cx) || self.refresh_fields_pending(cx) || self.pinned_results_pending(cx) || self.query_list_pending(cx)
            || self.clipboard_snippets_pending(cx) || self.quick_tools_pending(cx)
    }

    fn effective_dirty(&self, cx: &App) -> bool {
        self.dirty || self.pending_fields(cx)
    }

    fn fields_composing(&self, cx: &App) -> bool {
        self.plugin_home_composing(cx) || self.scratchpad_composing(cx) || self.calendar_composing(cx) || self.slot_label_composing(cx) || self.placement_fields_composing(cx) || self.todo_query_is_composing(cx)
                || self.recent_commands_count_composing(cx) || self.timers_count_composing(cx) || self.recent_notes_composing(cx) || self.weather_composing(cx) || self.tempfiles_composing(cx) || self.refresh_fields_composing(cx) || self.pinned_results_composing(cx) || self.query_list_composing(cx)
                || self.clipboard_snippets_composing(cx) || self.quick_tools_composing(cx)
    }

    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.rehosting || self.busy
            || (self.open && (self.effective_dirty(cx) || self.unverified || self.fields_composing(cx)))
    }
    pub(super) fn revoke(&mut self) {
        self.jump.retire();
        self.slot_chooser = None;
        self.pinned_chooser = None;
        self.todo_chooser = None;
        self.mode_chooser = None;
        self.results_chooser = None;
        self.review_jump = None;
        self.preview_pointer = None;
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(super) fn mount_is_current(&self, receipt: &utility_mount::MountReceipt) -> bool {
        self.open && self.mount.is_current() && self.mount.matches(receipt)
    }
    pub(super) fn closed_mount_owned_focus(&self, receipt: &utility_mount::MountReceipt) -> bool {
        !self.open
            && self.last_close_owned_focus
            && self
                .last_closed_mount
                .as_ref()
                .is_some_and(|closed| closed.matches(receipt))
    }
    fn current(&self, window: &Window, cx: &App) -> bool {
        !self.rehosting
            && window.is_window_active()
            && self
                .host_authority(cx)
                .is_some_and(|host| host.owns(self, window))
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    root.read(cx)
                        .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                }))
    }

    fn host_authority(&self, cx: &App) -> Option<HostAuthority> {
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let native = self.host_native?;
        if root.restart_admission.is_fenced() || !self.tracked_host(root, native) {
            return None;
        }
        Some(HostAuthority {
            window: self.host.window_id(),
            native,
            popout: self.popout,
            visibility: root.root_visibility.clone(),
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            mount: self.mount.clone(),
        })
    }

    fn tracked_host(&self, root: &RootWindow, native: NativeWindow) -> bool {
        if self.popout {
            root.dashboard_editor_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id() && popup.native == Some(native)
            })
        } else {
            root.root_window
                .is_some_and(|window| window.window_id() == self.host.window_id())
                && root.native_window == Some(native)
        }
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout
    }

    fn request_rehost(
        &mut self,
        previous_notes_focus: Option<Option<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.plugin_home_composing(cx) || self.scratchpad_composing(cx) { return false; }
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return false;
        }
        if self.calendar_composing(cx) || self.recent_notes_composing(cx) || self.weather_composing(cx) || self.tempfiles_composing(cx) || self.refresh_fields_composing(cx) || self.pinned_results_composing(cx) || self.query_list_composing(cx) {
            self.status =
                Some("Finish composing the Dashboard property before changing windows.".into());
            cx.notify();
            return false;
        }
        if self.todo_has_composition(cx) {
            self.status = Some("Finish composing the Todo field before changing windows.".into());
            cx.notify();
            return false;
        }
        if self.quick_tools_composing(cx) {
            self.status = Some("Finish composing the Quick Tools query before changing windows.".into());
            cx.notify();
            return false;
        }
        let Some(authority) = self.host_authority(cx) else {
            return false;
        };
        if !self.settle_slot_labels(window, cx)
            || !self.settle_placement_fields(window, cx)
            || !self.settle_todo_query(window, cx) || !self.settle_property_counts(window, cx)
        {
            return false;
        }
        let gesture = hash_dock::Gesture {
            source: authority.native,
            foreground_authorized: true,
            visibility_revision: authority.visibility_revision,
        };
        let source = self.mount.clone();
        let target = !self.popout;
        self.recent_notes_focused_field =
            previous_notes_focus.unwrap_or_else(|| self.focused_recent_notes_field(window, cx));
        self.refresh_focused_field = self.refresh_pointer_focus.take()
            .unwrap_or_else(|| self.focused_refresh_field(window, cx));
        self.weather_focused_field = self.weather_pointer_focus.take()
            .unwrap_or_else(|| self.focused_weather_field(window, cx));
        self.scratchpad_focused_field = self.scratchpad_pointer_focus.take()
            .unwrap_or_else(|| self.focused_scratchpad_field(window, cx));
        self.tempfiles_focused_field = self.tempfiles_pointer_focus.take()
            .unwrap_or_else(|| self.focused_tempfiles_field(window, cx));
        self.pinned_results_focused_field = self.pinned_results_pointer_focus.take()
            .unwrap_or_else(|| self.focused_pinned_results_field(window, cx));
        self.query_list_focused_field = self.query_list_pointer_focus.take()
            .unwrap_or_else(|| self.focused_query_list_field(window, cx));
        self.calendar_focused_field = self.calendar_pointer_focus.take()
            .unwrap_or_else(|| self.focused_calendar_field(window, cx));
        self.todo_focused_field = self.todo_pointer_focus.take()
            .unwrap_or_else(|| self.todo_focused_field(window, cx));
        self.slot_label_focused = self.slot_label_pointer_focus.take()
            .unwrap_or_else(|| self.focused_slot_label(window, cx));
        self.placement_field_focused = self.placement_field_pointer_focus.take()
            .unwrap_or_else(|| self.focused_placement_field(window, cx));
        self.grid_field_focused = self.grid_field_pointer_focus.take()
            .unwrap_or_else(|| self.focused_grid_field(window, cx));
        self.recent_commands_count_focused = self.recent_commands_pointer_focus.take()
            .unwrap_or_else(|| self.recent_commands_count_focus(window, cx));
        self.timers_count_focused = self.timers_pointer_focus.take()
            .unwrap_or_else(|| self.timers_count_focus(window, cx));
        self.clipboard_snippets_focused = self.clipboard_snippets_pointer_focus.take()
            .unwrap_or_else(|| self.focused_clipboard_snippets_field(window, cx));
        self.quick_tools_focused = self.quick_tools_pointer_focus.take()
            .unwrap_or_else(|| self.quick_tools_focused_field(window, cx));
        self.transfer_source = Some(authority);
        self.jump.retire();
        self.slot_chooser = None;
        self.pinned_chooser = None;
        self.todo_chooser = None;
        self.mode_chooser = None;
        self.results_chooser = None;
        self.review_jump = None;
        self.preview_pointer = None;
        self.slot_hover = None;
        self.rehosting = true;
        let root = self.root.clone();
        window.defer(cx, move |_, app| {
            let _ = root.update(app, |root, cx| {
                root.start_dashboard_editor_rehost(target, gesture, source, cx)
            });
        });
        cx.notify();
        true
    }

    pub(super) fn set_host_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.jump.retire();
        self.slot_chooser = None;
        self.pinned_chooser = None;
        self.todo_chooser = None;
        self.mode_chooser = None;
        self.results_chooser = None;
        self.review_jump = None;
        self.rehosting = value;
        if !value {
            self.recent_notes_transfer = None;
            self.transfer_source = None;
            self.settings_origin = None;
            if std::mem::take(&mut self.load_after_rehost) {
                let mount = self.mount.clone();
                cx.spawn(async move |weak, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.mount_is_current(&mount) && !view.rehosting && view.draft.is_none()
                        {
                            view.begin_load(cx);
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub(super) fn retire_host(&mut self) {
        self.revoke();
        self.scratchpad_fields = None;
        self.plugin_home_fields = None;
        self.open = false;
        self.pinned_commands.reset_rows();
        self.owner.retire();
        self.draft = None;
    }

    fn review_is_current(
        &self,
        authority: &HostAuthority,
        revision: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        !self.busy
            && self.revision == revision
            && authority.owns(self, window)
            && self
                .root
                .upgrade()
                .is_some_and(|root| !root.read(cx).restart_admission.is_fenced())
    }

    fn recover_after_settlement(&self, cx: &mut Context<Self>) {
        if self.popout {
            let root = self.root.clone();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.recover_dashboard_editor(cx));
            })
            .detach();
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        self.begin_load(cx);
    }

    fn begin_load(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.preview_pointer = None;
        self.slot_hover = None;
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let receiver = match root
            .settings_save_workers
            .begin_dashboard_editor_read(root.dashboard_source.path())
        {
            Ok(receiver) => receiver,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        let receipt = self.mount.clone();
        let presentation = self.presentation.clone();
        let task = cx.background_executor().spawn(async move {
            let draft = receiver
                .recv()
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))?;
            let base = presentation::Snapshot::new(&draft);
            let disclosure = presentation.load(&base);
            Ok::<_, String>((draft, base, disclosure))
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !receipt.is_current() || !receipt.matches(&view.mount) {
                    return;
                }
                view.busy = false;
                match result {
                    Ok((draft, base, (disclosure, pending_failure))) => {
                        view.revision = view.revision.wrapping_add(1);
                        view.painted = None;
                        view.blocked_warning = None;
                        view.draft = Some(Arc::new(Mutex::new(draft)));
                        view.selected = None;
                        view.collapsed_slots.clear();
                        view.preview_ordinals.clear();
                        view.next_preview_ordinal = 1;
                        view.presentation_revision = None;
                        view.presentation_base = None;
                        view.presentation_warning = pending_failure.map(|error| format!("Could not save previous slot disclosure: {error:#}"));
                        match disclosure {
                            Ok(collapsed) => {
                                view.collapsed_slots = collapsed;
                                view.presentation_base = Some(base);
                            }
                            Err(error) => {
                                let failure = format!("Could not load slot disclosure: {error:#}");
                                if let Some(previous) = &mut view.presentation_warning {
                                    previous.push_str("\n");
                                    previous.push_str(&failure);
                                } else {
                                    view.presentation_warning = Some(failure);
                                }
                            }
                        }
                        view.calendar_fields = None;
                        view.recent_notes_fields = None;
                        view.scratchpad_fields = None;
                        view.plugin_home_fields = None;
                        view.weather_fields = None;
                        view.tempfiles_fields = None;
                        view.refresh_fields = None;
                        view.pinned_results_fields = None;
                        view.query_list_fields = None;
                        view.todo_fields = None;
                        view.slot_labels.clear();
                        view.placement_fields.clear();
                        view.grid_fields = None;
                        view.recent_commands_fields = None;
                        view.timers_fields = None;
                        view.clipboard_snippets_fields = None;
                        view.quick_tools_fields = None;
                        view.quick_tools_focused = None;
                        view.quick_tools_pointer_focus = None;
                        view.pinned_commands.reset_rows();
                        view.swap = None;
                        view.dirty = false;
                        view.unverified = false;
                        view.status = None;
                        let _ = view.root.update(cx, |root, _| {
                            root.dashboard_source.request_reload();
                            if root.restart_status.as_deref() == Some(WAIT) {
                                root.restart_status = None;
                            }
                        });
                    }
                    Err(error) => view.status = Some(format!("Could not load Dashboard: {error}")),
                }
                view.recover_after_settlement(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        if self.fields_composing(cx) {
            self.status = Some("Finish composing the Dashboard property before reloading.".into());
            cx.notify();
            return;
        }
        if (!self.dirty || self.unverified) && !self.pending_fields(cx) {
            self.load(window, cx);
            return;
        }
        let weak = cx.entity().downgrade();
        let revision = self.revision;
        let query = self.todo_query_discard_receipt(cx);
        let count = self.recent_commands_count_receipt(cx);
        let timers = self.timers_count_receipt(cx);
        let notes = self.recent_notes_receipt(cx);
        let weather = self.weather_receipt(cx);
        let scratchpad = self.scratchpad_receipt(cx);
        let tempfiles = self.tempfiles_receipt(cx);
        let pinned_results = self.pinned_results_receipt(cx);
        let query_list = self.query_list_receipt(cx);
        let calendar = self.calendar_receipt(cx);
        let clipboard_snippets = self.clipboard_snippets_receipt(cx);
        let quick_tools = self.quick_tools_receipt(cx);
        let labels = self.slot_label_receipt(cx);
        let placement = self.placement_fields_receipt(cx);
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let authority = authority.clone();
            let query = query.clone();
            let count = count.clone();
            let timers = timers.clone();
            let notes = notes.clone();
            let weather = weather.clone();
            let scratchpad = scratchpad.clone();
            let tempfiles = tempfiles.clone();
            let pinned_results = pinned_results.clone();
            let query_list = query_list.clone();
            let calendar = calendar.clone();
            let clipboard_snippets = clipboard_snippets.clone();
            let quick_tools = quick_tools.clone();
            let labels = labels.clone();
            let placement = placement.clone();
            alert
                .title(Label::new("Discard Dashboard draft and reload?"))
                .description(Label::new(
                    "The current draft will be replaced only if loading succeeds.",
                ))
                .confirm()
                .close_button(true)
                .keyboard(true)
                .on_ok(move |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !view.review_is_current(&authority, revision, window, cx)
                            || view.fields_composing(cx)
                            || view.todo_query_discard_receipt(cx) != query
                            || view.recent_commands_count_receipt(cx) != count
                            || view.timers_count_receipt(cx) != timers
                            || view.calendar_receipt(cx) != calendar
                            || view.recent_notes_receipt(cx) != notes
                            || view.weather_receipt(cx) != weather
                            || view.scratchpad_receipt(cx) != scratchpad
                            || view.tempfiles_receipt(cx) != tempfiles
                            || view.pinned_results_receipt(cx) != pinned_results
                            || view.query_list_receipt(cx) != query_list
                            || view.clipboard_snippets_receipt(cx) != clipboard_snippets
                            || view.quick_tools_receipt(cx) != quick_tools
                            || view.slot_label_receipt(cx) != labels
                            || view.placement_fields_receipt(cx) != placement
                        {
                            return false;
                        }
                        view.begin_load(cx);
                        true
                    })
                    .unwrap_or(false)
                })
        });
    }

    fn persist_presentation(&mut self, cx: &mut Context<Self>) {
        let (Some(base), Some(root)) = (&self.presentation_base, self.root.upgrade()) else {
            return;
        };
        let admission = root.read(cx).restart_admission.clone();
        let Some(permit) = admission.admit() else {
            return;
        };
        let Some(revision) = self.presentation.offer(base, &self.collapsed_slots, admission, permit) else {
            return;
        };
        self.presentation_revision = Some(revision);
        let presentation = self.presentation.clone();
        let task = cx.background_executor().spawn(async move { presentation.flush(revision) });
        cx.spawn(async move |weak, cx| {
            let Some(result) = task.await else { return; };
            let _ = weak.update(cx, |view, cx| {
                if view.open && view.presentation_revision == Some(revision) {
                    view.presentation_revision = None;
                    view.presentation_warning = result.err().map(|error| {
                        format!("Could not save slot disclosure: {error:#}")
                    });
                    cx.notify();
                }
            });
        }).detach();
    }

    fn rebase_presentation(&mut self, persist: bool, cx: &mut Context<Self>) {
        if self.presentation_base.is_none() {
            return;
        }
        let Some(base) = self.draft.as_ref().and_then(|draft| {
            draft.lock().ok().map(|draft| presentation::Snapshot::new(&draft))
        }) else {
            self.presentation_base = None;
            return;
        };
        self.collapsed_slots.retain(|token| base.slots.iter().any(|(live, _)| token == live));
        self.presentation_base = Some(base);
        if persist {
            self.persist_presentation(cx);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.presentation.exit_draining()
            || self.unverified
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        if !self.settle_slot_labels(window, cx) || !self.settle_placement_fields(window, cx) || !self.settle_todo_query(window, cx)
            || !self.settle_property_counts(window, cx) {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let Some(origin) = window.focused(cx) else {
            return;
        };
        // Kit buttons suppress pointer focus. Take the lease on Save before busy
        // makes the edited input read-only and blurs it. Never reclaim other owners.
        let focus = if self.owns_focus(window, cx) {
            let save = self.jump.handle(Control::Save).clone();
            save.focus(window, cx);
            if !save.is_focused(window) {
                return;
            }
            save
        } else {
            origin
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let admission = root.restart_admission.clone();
        let mount = self.mount.clone();
        let lease = Arc::new(AtomicBool::new(true));
        let worker_lease = lease.clone();
        let current = Arc::new(move || {
            worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && authority.is_foreground()
        });
        let workers = root.settings_save_workers.clone();
        let blur = lease.clone();
        self.blur = Some(cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let inactive = lease.clone();
        self.activation = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        }));
        self.lease = Some(lease.clone());
        self.busy = true;
        self.status = None;
        let weak = cx.entity().downgrade();
        let draft_revision = self.revision;
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if !view.busy
                    || !mount.is_current()
                    || !mount.matches(&view.mount)
                    || view.revision != draft_revision
                    || !view
                        .draft
                        .as_ref()
                        .is_some_and(|live| Arc::ptr_eq(live, &draft))
                    || !lease.load(Ordering::Acquire)
                    || !focus.is_focused(window)
                    || !view.current(window, cx)
                    || window.has_active_dialog(cx)
                    || !current()
                {
                    view.busy = false;
                    view.lease = None;
                    view.blur = None;
                    view.activation = None;
                    view.status = Some("Dashboard save was superseded; try again.".into());
                    cx.notify();
                    return;
                }
                let (receiver, token) = match workers.begin_dashboard_editor_save(draft, current) {
                    Ok(value) => value,
                    Err(error) => {
                        view.busy = false;
                        view.lease = None;
                        view.blur = None;
                        view.activation = None;
                        view.status = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let task = cx
                    .background_executor()
                    .spawn(async move { receiver.recv() });
                cx.spawn(async move |weak, cx| {
                    let _permit = permit;
                    let result = task.await;
                    workers.acknowledge_boolean_preference_save(token.id());
                    // Settle the issued write against the retained draft even if the host is gone.
                    let _ = weak.update(cx, |view, cx| {
                        if !mount.is_current() || !mount.matches(&view.mount) {
                            return;
                        }
                        view.busy = false;
                        view.lease = None;
                        view.blur = None;
                        view.activation = None;
                        match result {
                            Ok(Ok(())) => {
                                let persist_disclosure = view.dirty || view.presentation_revision.is_some();
                                view.dirty = false;
                                view.status = Some("Dashboard saved.".into());
                                view.rebase_presentation(persist_disclosure, cx);
                                let _ = view.root.update(cx, |root, _| {
                                    root.dashboard_source.request_reload();
                                    if root.restart_status.as_deref() == Some(WAIT) {
                                        root.restart_status = None;
                                    }
                                });
                            }
                            Ok(Err(SaveError::CommittedUnverified)) => {
                                view.unverified = true;
                                view.status = Some(
                                    "Dashboard may have been saved; reload before editing.".into(),
                                );
                            }
                            Ok(Err(error)) => view.status = Some(error.to_string()),
                            Err(error) => {
                                view.unverified = true;
                                view.status = Some(format!(
                                    "Dashboard save ended without confirmation: {error}"
                                ));
                            }
                        }
                        view.recover_after_settlement(cx);
                        cx.notify();
                    });
                })
                .detach();
            });
        });
        cx.notify();
    }
    pub(super) fn defer_native_close(
        &self,
        id: WindowId,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(authority) = self.host_authority(cx).filter(|authority| {
            authority.popout && authority.window == id && Some(authority.native) == native
                && self.mounted(id, true) && window.window_handle().window_id() == id
        }) else {
            return;
        };
        let editor = cx.weak_entity();
        window.defer(cx, move |window, app| {
            if window.has_active_dialog(app)
                || checked_native_window(window).ok().flatten() != Some(authority.native)
            {
                return;
            }
            let _ = editor.update(app, |view, cx| {
                if view.rehosting || !view.mounted(id, true) || !view.mount_is_current(&authority.mount)
                    || view.host_native != Some(authority.native)
                {
                    return;
                }
                let editor_id = cx.entity().entity_id();
                if !view.root.upgrade().is_some_and(|root| {
                    let root = root.read(cx);
                    !root.restart_admission.is_fenced()
                        && root.dashboard_editor.as_ref().is_some_and(|current| current.entity_id() == editor_id)
                        && root.dashboard_editor_popup.as_ref().is_some_and(|popup| {
                            popup.window.window_id() == id && popup.native == Some(authority.native)
                        })
                }) {
                    return;
                }
                if view.plugin_home_composing(cx) || view.scratchpad_composing(cx) || view.calendar_composing(cx) || view.recent_notes_composing(cx) || view.weather_composing(cx) || view.tempfiles_composing(cx) || view.pinned_results_composing(cx) || view.query_list_composing(cx) || view.quick_tools_composing(cx) {
                    view.status = Some("Finish composing the Dashboard property before closing.".into());
                    cx.notify();
                } else if window.is_window_active() && authority.owns(view, window) {
                    view.close(window, cx);
                } else if !view.blocks_close(cx) {
                    // The native request can outlive activation. An exact
                    // clean window can close without taking foreground.
                    view.finish_close(window, cx);
                } else if !view.busy {
                    // A dirty inactive window cannot affirm a discard.
                    view.status = Some(WAIT.into());
                    cx.notify();
                }
            });
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        if self.fields_composing(cx) {
            self.status = Some("Finish composing the Dashboard property before closing.".into());
            cx.notify();
            return;
        }
        if !self.effective_dirty(cx) && !self.unverified {
            self.finish_close(window, cx);
            return;
        }
        let weak = cx.entity().downgrade();
        let revision = self.revision;
        let query = self.todo_query_discard_receipt(cx);
        let count = self.recent_commands_count_receipt(cx);
        let timers = self.timers_count_receipt(cx);
        let notes = self.recent_notes_receipt(cx);
        let weather = self.weather_receipt(cx);
        let scratchpad = self.scratchpad_receipt(cx);
        let tempfiles = self.tempfiles_receipt(cx);
        let pinned_results = self.pinned_results_receipt(cx);
        let query_list = self.query_list_receipt(cx);
        let calendar = self.calendar_receipt(cx);
        let clipboard_snippets = self.clipboard_snippets_receipt(cx);
        let quick_tools = self.quick_tools_receipt(cx);
        let labels = self.slot_label_receipt(cx);
        let placement = self.placement_fields_receipt(cx);
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let authority = authority.clone();
            let query = query.clone();
            let count = count.clone();
            let timers = timers.clone();
            let notes = notes.clone();
            let weather = weather.clone();
            let scratchpad = scratchpad.clone();
            let tempfiles = tempfiles.clone();
            let pinned_results = pinned_results.clone();
            let query_list = query_list.clone();
            let calendar = calendar.clone();
            let clipboard_snippets = clipboard_snippets.clone();
            let quick_tools = quick_tools.clone();
            let labels = labels.clone();
            let placement = placement.clone();
            alert
                .title(Label::new("Discard Dashboard draft?"))
                .description(Label::new("Unsaved Dashboard changes will be discarded."))
                .confirm()
                .close_button(true)
                .keyboard(true)
                .on_ok(move |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !view.review_is_current(&authority, revision, window, cx)
                            || view.fields_composing(cx)
                            || view.todo_query_discard_receipt(cx) != query
                            || view.recent_commands_count_receipt(cx) != count
                            || view.timers_count_receipt(cx) != timers
                            || view.calendar_receipt(cx) != calendar
                            || view.recent_notes_receipt(cx) != notes
                            || view.weather_receipt(cx) != weather
                            || view.scratchpad_receipt(cx) != scratchpad
                            || view.tempfiles_receipt(cx) != tempfiles
                            || view.pinned_results_receipt(cx) != pinned_results
                            || view.query_list_receipt(cx) != query_list
                            || view.clipboard_snippets_receipt(cx) != clipboard_snippets
                            || view.quick_tools_receipt(cx) != quick_tools
                            || view.slot_label_receipt(cx) != labels
                            || view.placement_fields_receipt(cx) != placement
                        {
                            return false;
                        }
                        window.close_dialog(cx);
                        view.finish_close(window, cx);
                        false
                    })
                    .unwrap_or(false)
                })
        });
    }
    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.owns_focus(window, cx);
        self.last_closed_mount = Some(self.mount.clone());
        self.last_close_owned_focus = focused;
        let native_host = self.popout.then_some((self.host.window_id(), self.host_native));
        let closing_mount = self.mount.clone();
        let _ = self.root.update(cx, |root, cx| {
            if let Some((id, Some(native))) = native_host
                && root.dashboard_editor_popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == id && popup.native == Some(native)
                        && popup.geometry.as_ref().is_some_and(|geometry| {
                            geometry.receipt.is_current() && geometry.receipt.matches(&closing_mount)
                        })
                })
            {
                // The geometry observer can only deliver while its mount is current.
                root.drain_dashboard_editor_geometry(cx, true);
            }
            root.floating_workspace.unmount(FLOATING_KEY);
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
        });
        self.open = false;
        self.preview_pointer = None;
        self.owner.retire();
        self.draft = None;
        self.scratchpad_fields = None;
        self.plugin_home_fields = None;
        self.dirty = false;
        self.unverified = false;
        if self.popout {
            window.defer(cx, |window, _| window.remove_window());
        } else if focused {
            let _ = self
                .root
                .update(cx, |root, cx| root.query.focus_handle(cx).focus(window, cx));
        }
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DashboardDraft) -> anyhow::Result<()>,
    ) {
        self.edit_checked(window, cx, |draft| update(draft).map(|()| true));
    }

    fn edit_checked(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DashboardDraft) -> anyhow::Result<bool>,
    ) {
        self.edit_checked_by(window, cx, |view, window, cx| view.current(window, cx), update);
    }

    fn edit_checked_by(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        owns: impl FnOnce(&Self, &mut Window, &mut App) -> bool,
        update: impl FnOnce(&mut DashboardDraft) -> anyhow::Result<bool>,
    ) {
        if self.busy || self.unverified || !owns(self, window, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        self.preview_pointer = None;
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| update(&mut draft).map_err(|error| error.to_string()));
        match result {
            Ok(changed) => {
                if changed {
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
                }
                self.status = None;
            }
            Err(error) => self.status = Some(error),
        }
        cx.notify();
    }

    fn settle_layout_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.scratchpad_composing(cx) { return false; }
        if self.calendar_composing(cx) || self.recent_notes_composing(cx) || self.weather_composing(cx) || self.tempfiles_composing(cx) || self.pinned_results_composing(cx) || self.query_list_composing(cx) || self.todo_has_composition(cx) || self.quick_tools_composing(cx) {
            self.status = Some("Finish composing the Properties field before changing the layout.".into());
            cx.notify();
            return false;
        }
        self.settle_slot_labels(window, cx)
            && self.settle_placement_fields(window, cx)
            && self.settle_todo_query(window, cx)
            && self.settle_property_counts(window, cx)
    }

    fn settle_property_counts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.settle_plugin_home_fields(window, cx) && self.settle_scratchpad_fields(window, cx) && self.settle_recent_commands_count(window, cx) && self.settle_timers_count(window, cx)
            && self.settle_recent_notes_fields(window, cx)
            && self.settle_calendar_fields(window, cx)
            && self.settle_weather_fields(window, cx)
            && self.settle_tempfiles_fields(window, cx)
            && self.settle_refresh_fields(window, cx)
            && self.settle_pinned_results_fields(window, cx)
            && self.settle_query_list_fields(window, cx)
            && self.settle_clipboard_snippets_fields(window, cx)
            && self.settle_quick_tools_fields(window, cx)
    }

    fn commit_placement(
        &mut self,
        token: SlotToken,
        expected: Placement,
        proposed: Placement,
        snap: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_placement(window, cx, |draft| {
            draft.place_checked(
                token, expected, proposed, snap, &WidgetRegistry::with_defaults(),
            )
        });
    }

    fn remove_review(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        if !self.settle_slot_labels(window, cx) || !self.settle_placement_fields(window, cx)
            || !self.settle_todo_query(window, cx) || !self.settle_property_counts(window, cx) {
            return;
        }
        let weak = cx.entity().downgrade();
        let revision = self.revision;
        let selection = self.selected;
        let Some((expected, _)) = self.slot_metadata(token) else { return; };
        let target = reset_confirmation::RemoveTarget { token, expected };
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        self.open_slot_confirmation(
            reset_confirmation::SlotReview::Remove(token),
            target.title(),
            window,
            cx,
            move |window, app| {
                weak.update(app, |view, cx| {
                    if !view.review_is_current(&authority, revision, window, cx)
                        || view.unverified
                        || view.selected != selection
                    {
                        return false;
                    }
                    let Some(draft) = view.draft.clone() else {
                        return false;
                    };
                    let outcome = draft
                        .lock()
                        .map_err(|_| "Dashboard draft unavailable".to_owned())
                        .and_then(|mut draft| {
                            target.remove(&mut draft).map_err(|error| error.to_string())
                        });
                    match outcome {
                        Ok(()) => {
                            if view.selected == Some(token) {
                                view.selected = None;
                                view.calendar_fields = None;
                                view.recent_notes_fields = None;
                                view.scratchpad_fields = None;
                                view.plugin_home_fields = None;
                                view.weather_fields = None;
                                view.tempfiles_fields = None;
                                view.refresh_fields = None;
                                view.pinned_results_fields = None;
                                view.query_list_fields = None;
                                view.todo_fields = None;
                                view.recent_commands_fields = None;
                                view.timers_fields = None;
                                view.clipboard_snippets_fields = None;
                                view.quick_tools_fields = None;
                                view.pinned_commands.selection_changed();
                            }
                            if view.swap == Some(token) { view.swap = None; }
                            view.dirty = true;
                            view.revision = view.revision.wrapping_add(1);
                            view.status = None;
                            cx.notify();
                            true
                        }
                        Err(error) => {
                            view.status = Some(error);
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false)
            },
        );
    }
}

impl Editor {
    fn begin_preview_pointer(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        bounds: Bounds<Pixels>,
        visible_bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_preview_pointer(cx);
        if !self.show_preview
            || !self.mount_is_current(receipt)
            || self.revision != revision
            || self.busy
            || self.unverified
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
            || bounds.size.width <= px(0.0)
            || bounds.size.height <= px(0.0)
            || visible_bounds.size.width <= px(0.0)
            || visible_bounds.size.height <= px(0.0)
            || !visible_bounds.contains(&position)
        {
            return;
        }
        let (Some(authority), Some(draft)) = (self.host_authority(cx), self.painted.as_ref())
        else {
            return;
        };
        let cell = preview_cell(bounds, position, draft.grid.rows, draft.grid.cols);
        let pressed_slot = draft.slot_at(cell);
        if self.selected.is_none() && pressed_slot.is_none() {
            return;
        }
        if !self.focus.contains_focused(window, cx) {
            self.focus.focus(window, cx);
        }
        let blur = cx.on_focus_out(&self.focus, window, |view, _, _, cx| {
            view.cancel_preview_pointer(cx)
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.cancel_preview_pointer(cx);
            }
        });
        self.preview_pointer = Some(PreviewPointer {
            authority,
            revision,
            selected: self.selected,
            expected: draft.slots.iter().find(|slot| Some(slot.token) == self.selected)
                .map(PaintedSlot::placement),
            snap_on_edit: self.snap_on_edit,
            pressed_slot,
            bounds,
            visible_bounds,
            pressed: position,
            dragging: false,
            preview: None,
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    fn cancel_preview_pointer(&mut self, cx: &mut Context<Self>) {
        if self.preview_pointer.take().is_some() {
            cx.notify();
        }
    }

    fn update_preview_pointer(
        &mut self,
        bounds: Bounds<Pixels>,
        visible_bounds: Bounds<Pixels>,
        position: Point<Pixels>,
        release: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut pointer) = self.preview_pointer.take() else {
            return;
        };
        let valid = self.show_preview
            && !self.busy
            && !self.unverified
            && pointer.snap_on_edit == self.snap_on_edit
            && preview_selection_is_current(
                pointer.revision,
                self.revision,
                pointer.selected,
                self.selected,
            )
            && pointer.bounds == bounds
            && pointer.visible_bounds == visible_bounds
            && self.current(window, cx)
            && pointer.authority.owns(self, window)
            && self.focus.contains_focused(window, cx)
            && !window.has_active_dialog(cx);
        let Some(draft) = self.painted.as_ref().filter(|_| valid) else {
            cx.notify();
            return;
        };
        if release && visible_bounds != bounds && !visible_bounds.contains(&position) {
            cx.notify();
            return;
        }
        let cell = preview_cell(bounds, position, draft.grid.rows, draft.grid.cols);
        pointer.dragging |= (position - pointer.pressed).magnitude() > 2.0;
        let selected = draft
            .slots
            .iter()
            .find(|slot| Some(slot.token) == pointer.selected);
        let placement = if pointer.dragging {
            let start = preview_cell(bounds, pointer.pressed, draft.grid.rows, draft.grid.cols);
            selected.map(|_| PreviewPlacement::between(start, cell))
        } else if release && bounds.contains(&position) {
            let released_slot = draft.slot_at(cell);
            if selected.is_none()
                && let Some(token) = pointer
                    .pressed_slot
                    .filter(|_| pointer.pressed_slot == released_slot)
            {
                self.select_slot(
                    token,
                    &pointer.authority.mount,
                    pointer.revision,
                    window,
                    cx,
                );
                return;
            }
            selected.map(|slot| PreviewPlacement {
                row: i32::from(cell.0),
                col: i32::from(cell.1),
                ..PreviewPlacement::from_slot(slot)
            })
        } else {
            None
        };
        let candidate = placement.zip(selected);
        let rejection =
            candidate.and_then(|(placement, slot)| placement.rejection(draft, slot.token));
        if !release {
            let next = placement.map(|placement| (placement, rejection.is_some()));
            let redraw = pointer.preview != next;
            pointer.preview = next;
            self.preview_pointer = Some(pointer);
            if redraw {
                cx.notify();
            }
            return;
        }
        let Some((placement, slot)) = candidate else {
            cx.notify();
            return;
        };
        let Some(expected) = pointer.expected.filter(|expected| *expected == slot.placement()) else {
            cx.notify();
            return;
        };
        self.commit_placement(
            slot.token,
            expected,
            Placement { row: placement.row, col: placement.col, row_span: placement.row_span, col_span: placement.col_span },
            pointer.snap_on_edit,
            window,
            cx,
        );
    }

    fn select_slot(
        &mut self,
        token: SlotToken,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mount_is_current(receipt)
            && self.revision == revision
            && !self.busy
            && !self.unverified
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
        {
            if !self.draft.as_ref().is_some_and(|draft| {
                draft.try_lock().is_ok_and(|draft| draft.slots().iter().any(|slot| slot.token == token))
            }) {
                return;
            }
            if self.selected != Some(token)
                && (!self.settle_todo_query(window, cx) || !self.settle_property_counts(window, cx)) {
                return;
            }
            self.preview_pointer = None;
            if self.selected != Some(token) {
                self.pinned_commands.selection_changed();
                self.scratchpad_fields = None;
                self.plugin_home_fields = None;
                self.recent_notes_focused_field = None;
                self.refresh_focused_field = None;
                self.weather_focused_field = None;
                self.scratchpad_focused_field = None;
                self.tempfiles_focused_field = None;
                self.pinned_results_focused_field = None;
                self.query_list_focused_field = None;
                self.calendar_focused_field = None;
                self.quick_tools_focused = None;
            }
            self.selected = Some(token);
            if self.quick_tools_fields.as_ref().is_some_and(|fields| fields.token != token) {
                self.quick_tools_fields = None;
                self.quick_tools_focused = None;
            }
            self.schedule_recent_notes_fields(window, cx);
            self.schedule_pinned_commands_activation(window, cx);
            cx.notify();
        }
    }

    fn update_slot_hover(
        &mut self,
        source: SlotHover,
        entered: bool,
        receipt: &utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) {
        if !self.show_preview || self.rehosting || !self.mount_is_current(receipt) {
            return;
        }
        let hover = source.transition(self.slot_hover, entered);
        if self.slot_hover != hover {
            self.slot_hover = hover;
            cx.notify();
        }
    }

    #[inline(never)]
    fn slot_list(
        &self,
        slots: &[PaintedSlot],
        conflicting: &HashSet<SlotToken>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut list = div()
            .id("dashboard-editor-slots")
            .flex()
            .flex_col()
            .gap(px(4.0));
        let palette = appearance::current(cx).palette;
        let outline = appearance::to_hsla(palette.selection_border);
        let divider = appearance::to_hsla(palette.control_border);
        for (index, slot) in slots.iter().enumerate() {
            let token = slot.token;
            let receipt = self.mount.clone();
            let epoch = self.revision;
            let selected = self.selected == Some(token);
            let expanded = !self.collapsed_slots.contains(&token);
            let conflict = conflicting.contains(&token);
            let disclosure = receipt.clone();
            let label = slot.label.as_deref().filter(|label| !label.is_empty()).unwrap_or(&slot.widget);
            let ordinal = self.preview_ordinals.get(&token).copied().unwrap_or(index + 1);
            let preview_hovered = self.slot_hover == Some(SlotHover::Preview(token));
            let tooltip = slot.tooltip(ordinal);
            let marker = format!("{}S{ordinal}{}", if selected { "* " } else { "" }, if conflict { " !" } else { "" });
            let identity = div().flex().items_center().flex_1()
                .min_w(px(if self.popout { 142.0 } else { ATTACHED_SLOT_ROW_IDENTITY_MIN_WIDTH })).gap(px(4.0))
                .child(self.slot_jump_button(Button::new(SharedString::from(format!("dashboard-editor-disclosure-{token:?}")))
                    .label(if expanded { "▼" } else { "▶" })
                    .accessibility_label(format!("{} slot {} {label}", if expanded { "Collapse" } else { "Expand" }, index + 1))
                    .small().ghost().w(px(20.0)).flex_shrink_0().px_0().disabled(disabled)
                    .when(self.jump.enabled(), |button| {
                        let metrics = appearance::current(cx).metrics;
                        button.w(px(jump_mode::jump_badge_width(2, metrics).ceil().max(20.)))
                            .min_h(px(jump_mode::jump_badge_height(metrics).ceil()))
                    })
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.presentation.exit_draining()
                            || !view.slot_control_current(token, &disclosure, epoch, window, cx)
                        {
                            return;
                        }
                        if view.collapsed_slots.contains(&token) {
                            view.collapsed_slots.remove(&token);
                        } else {
                            view.collapsed_slots.insert(token);
                        }
                        view.persist_presentation(cx);
                        cx.notify();
                    })), token, SlotControl::Section, cx))
                .child(div().id("dashboard-slot-marker-help").flex_shrink_0()
                    .tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())).into()
                    })
                    .child(Label::new(marker).id("dashboard-slot-marker").text_sm().font_semibold()
                        .when(conflict, |label| label.text_color(appearance::to_hsla(palette.error)))))
                .child(Label::new(slot.preview_label()).id("dashboard-slot-title").text_sm()
                    .w(px(120.0)).min_w_0().truncate()
                    .when(selected || preview_hovered, |label| label.font_semibold()))
                .children(self.slot_label_control(
                    token, disabled, if self.popout { 48.0 } else { ATTACHED_LABEL_MIN_WIDTH },
                    self.popout.then(|| appearance::to_hsla(palette.window_surface)),
                    cx,
                ));
            let mut actions = div().flex().items_center().flex_wrap().flex_shrink_0().max_w_full().gap(px(4.0));
            if self.show_swap {
                actions = actions
                    .child(self.slot_jump_button(self.swap_control(token, disabled, cx), token, SlotControl::Swap, cx))
                    .children(self.swap_with_selected_control(token, disabled, cx)
                        .map(|button| self.slot_jump_button(button, token, SlotControl::SwapSelected, cx)));
            }
            actions = actions.child(self.slot_jump_button(Button::new(SharedString::from(format!(
                    "dashboard-editor-slot-{token:?}"
                )))
                .label("Select").accessibility_label(format!("Select slot {} {label}", index + 1))
                .small().h(px(28.0)).px(px(5.0)).disabled(disabled).selected(selected)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.select_slot(token, &receipt, epoch, window, cx);
                })), token, SlotControl::Select, cx));
            if self.show_remove {
                let receipt = self.mount.clone();
                actions = actions.child(self.slot_jump_button(Button::new("dashboard-editor-remove")
                    .label("Remove").small().h(px(28.0)).px(px(5.0)).disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.slot_control_current(token, &receipt, epoch, window, cx) {
                            view.remove_review(token, window, cx);
                        }
                    })), token, SlotControl::Remove, cx));
            }
            let hover_receipt = self.mount.clone();
            let header = div().id("dashboard-slot-header").flex().items_center().flex_wrap().gap(px(4.0))
                .rounded(px(2.0)).border_1().border_color(gpui::transparent_black())
                .when(preview_hovered, |header| header.border_color(outline))
                .on_hover(cx.listener(move |view, entered, _, cx| {
                    view.update_slot_hover(SlotHover::Header(token), *entered, &hover_receipt, cx);
                }))
                .hover(move |style| style.border_color(outline))
                .child(identity).child(actions);
            let section = div().id(SharedString::from(format!("dashboard-slot-section-{token:?}")))
                .flex().flex_col().gap_1().child(header)
                .when(expanded, |section| {
                    section.child(self.slot_controls(slot, disabled, cx))
                        .pb(px(7.0)).border_b_1().border_color(divider)
                });
            list = list.child(section);
        }
        list
    }

    fn slot_control_current(
        &self,
        token: SlotToken,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.mount_is_current(receipt) && self.revision == revision && !self.busy && !self.unverified
            && self.current(window, cx) && !window.has_active_dialog(cx)
            && self.draft.as_ref().is_some_and(|draft| draft.try_lock().is_ok_and(|draft| {
                draft.slots().iter().any(|slot| slot.token == token)
            }))
    }

    fn swap_control(&self, token: SlotToken, disabled: bool, cx: &mut Context<Self>) -> Button {
        let receipt = self.mount.clone();
        let epoch = self.revision;
        let source = self.swap;
        Button::new("dashboard-editor-swap")
            .label(if source == Some(token) { "Swap source" } else if source.is_some() { "Swap with source" } else { "Swap" })
            .small().ghost().h(px(28.0)).px(px(5.0)).selected(source == Some(token)).disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.show_swap || view.swap != source
                    || !view.slot_control_current(token, &receipt, epoch, window, cx)
                {
                    return;
                }
                match source {
                    Some(first) if first == token => {
                        view.swap = None;
                        cx.notify();
                    }
                    Some(first) => {
                        if view.slot_control_current(first, &receipt, epoch, window, cx) {
                            view.swap_slots(first, token, window, cx);
                        }
                    }
                    None => {
                        view.swap = Some(token);
                        cx.notify();
                    }
                }
            }))
    }

    fn swap_with_selected_control(
        &self,
        token: SlotToken,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        let selected = self.selected.filter(|selected| *selected != token)?;
        let receipt = self.mount.clone();
        let revision = self.revision;
        Some(
            Button::new("dashboard-editor-swap-with-selected")
                .label("Swap with selected")
                .small()
                .h(px(28.0))
                .px(px(5.0))
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.show_swap
                        && view.selected == Some(selected)
                        && view.slot_control_current(selected, &receipt, revision, window, cx)
                        && view.slot_control_current(token, &receipt, revision, window, cx)
                    {
                        view.swap_slots(selected, token, window, cx);
                    }
                })),
        )
    }

    fn swap_slots(
        &mut self,
        first: SlotToken,
        second: SlotToken,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The draft moves tokens with their widgets, while selection stays at its cell.
        let selection_after_swap = match self.selected {
            Some(selected) if selected == first => Some(second),
            Some(selected) if selected == second => Some(first),
            _ => None,
        };
        if !self.settle_slot_labels(window, cx) || !self.settle_placement_fields(window, cx) {
            return;
        }
        if selection_after_swap.is_some() {
            if self.plugin_home_composing(cx) || self.scratchpad_composing(cx) || self.calendar_composing(cx) || self.recent_notes_composing(cx) || self.weather_composing(cx) || self.tempfiles_composing(cx) || self.pinned_results_composing(cx) || self.query_list_composing(cx) || self.todo_has_composition(cx) {
                self.status = Some("Finish composing the Properties field before swapping.".into());
                cx.notify();
                return;
            }
            if !self.settle_todo_query(window, cx) || !self.settle_property_counts(window, cx)
            {
                return;
            }
        }
        let mut swapped = false;
        self.edit(window, cx, |draft| {
            draft.swap(first, second)?;
            swapped = true;
            Ok(())
        });
        if !swapped {
            return;
        }

        self.swap = None;
        if let Some(selected) = selection_after_swap {
            self.selected = Some(selected);
            self.calendar_fields = None;
            self.recent_notes_fields = None;
            self.scratchpad_fields = None;
            self.plugin_home_fields = None;
            self.weather_fields = None;
            self.tempfiles_fields = None;
            self.refresh_fields = None;
            self.pinned_results_fields = None;
            self.query_list_fields = None;
            self.todo_fields = None;
            self.recent_commands_fields = None;
            self.timers_fields = None;
            self.clipboard_snippets_fields = None;
            self.quick_tools_fields = None;
            self.quick_tools_focused = None;
            self.pinned_commands.selection_changed();
            self.schedule_recent_notes_fields(window, cx);
            self.schedule_pinned_commands_activation(window, cx);
        }
    }

    fn selected_properties(&self, slot: &PaintedSlot, disabled: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let editor = cx.weak_entity();
        Some(match slot.widget.as_str() {
            "calendar" => calendar_properties::Properties { editor, disabled }.into_any_element(),
            "weather_site" => weather_properties::Properties { editor, disabled }.into_any_element(),
            "tempfiles" => tempfiles_properties::Properties { editor, disabled }.into_any_element(),
            "pinned_query_results" => pinned_results_properties::Properties { editor, disabled }.into_any_element(),
            "query_list" => query_list_properties::Properties { editor, disabled }.into_any_element(),
            "notes_tags" => recent_commands_properties::Properties { editor, disabled }.into_any_element(),
            "recent_notes" => recent_notes_properties::Properties { editor, disabled }.into_any_element(),
            "scratchpad" => scratchpad_properties::Properties { editor, disabled }.into_any_element(),
            "plugin_home" => plugin_home_properties::Properties { editor, disabled }.into_any_element(),
            "quick_tools" => quick_tools_properties::Properties { editor, disabled }.into_any_element(),
            "command_history" => recent_commands_properties::Properties { editor, disabled }.into_any_element(),
            "todo" => todo_properties::Properties { editor, disabled }.into_any_element(),
            "todo_focus" => todo_properties::FocusProperties { editor, disabled }.into_any_element(),
            "recent_commands" => recent_commands_properties::Properties { editor, disabled }.into_any_element(),
            "frequent_commands" => recent_commands_properties::Properties { editor, disabled }.into_any_element(),
            "timers" => timers_properties::Properties { editor, disabled }.into_any_element(),
            "browser_tabs" => browser_tabs_properties::Properties { editor, disabled }.into_any_element(),
            "stopwatch" => stopwatch_properties::Properties { editor, disabled }.into_any_element(),
            "clipboard_snippets" => clipboard_snippets_properties::Properties { editor, disabled }.into_any_element(),
            "windows" | "windows_overview" | "processes" | "recycle_bin" =>
                monitor_properties::Properties { editor, disabled }.into_any_element(),
            "notes_graph" | "notes_recent" =>
                notes_display_properties::Properties { editor, disabled }.into_any_element(),
            "gesture_recent" | "gesture_cheat_sheet" | "snippets_favorites" =>
                recent_commands_properties::Properties { editor, disabled }.into_any_element(),
            "system_status" | "volume" => system_status_properties::Properties { editor, disabled }.into_any_element(),
            "system_controls" => system_status_properties::SystemControlsProperties { editor, disabled }.into_any_element(),
            "system" => system_status_properties::SystemActionsProperties { editor, disabled }.into_any_element(),
            "layouts" => layouts_properties::Properties { editor, disabled }.into_any_element(),
            "now_playing" => now_playing_properties::Properties { editor, disabled }.into_any_element(),
            "clipboard_recent" => recent_commands_properties::Properties { editor, disabled }.into_any_element(),
            "pinned_commands" => pinned_commands_properties::Properties { editor, disabled }.into_any_element(),
            _ => return None,
        })
    }

    #[inline(never)]
    fn slot_controls(&self, item: &PaintedSlot, disabled: bool, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_1()
            .children(self.slot_widget_control(item.token, disabled, cx))
            .children(self.slot_placement_controls(item, disabled, cx))
            .children(self.slot_overflow_control(item.token, disabled, cx))
    }
    #[inline(never)]
    fn preview(&self, draft: &PaintedDraft, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = appearance::current(cx).palette;
        let first = draft.slots.first().map(|slot| slot.token);
        let revision = self.revision;
        let mut toggles = div().flex().items_center().flex_wrap().gap(px(6.0));
        for (control, id, label, checked) in [
            (Control::Preview, "dashboard-editor-preview-toggle", "Show preview", self.show_preview),
            (Control::Snap, "dashboard-editor-snap-toggle", "Snap to free space on edit", self.snap_on_edit),
            (Control::Swap, "dashboard-editor-swap-toggle", "Show swap", self.show_swap),
            (Control::Remove, "dashboard-editor-remove-toggle", "Show remove", self.show_remove),
        ] {
            let receipt = self.mount.clone();
            let weak = cx.weak_entity();
            let checkbox = Checkbox::new(id)
                .track_focus(self.jump.handle(control)).tab_stop(true)
                .accessibility_label(label).checked(checked).disabled(self.busy || self.rehosting)
                .when(!self.popout || self.jump.enabled(), |checkbox| checkbox.min_h(px(26.0)))
                .child(div().flex().items_center().gap(px(4.0))
                    .child(CheckboxIndicator::new().checked(checked)
                        .size(px(16.0)).rounded(px(3.0)).border_1()
                        .border_color(appearance::to_hsla(palette.control_border))
                        .text_xs().child(if checked { "✓" } else { "" }))
                    .child(Label::new(label).id(format!("{id}-label")).text_sm()))
                .on_change(move |value, _, window, app| {
                    let _ = weak.update(app, |view, cx| {
                        if !view.mount_is_current(&receipt) || view.busy
                            || !view.current(window, cx) || window.has_active_dialog(cx)
                        {
                            return;
                        }
                        let checked = value == CheckboxState::Checked;
                        match control {
                            Control::Preview => {
                                view.show_preview = checked;
                                view.preview_pointer = None;
                                view.slot_hover = None;
                                if checked && view.selected.is_none()
                                    && let Some(token) = first
                                {
                                    view.select_slot(token, &receipt, revision, window, cx);
                                }
                            }
                            Control::Snap => view.snap_on_edit = checked,
                            Control::Swap => view.show_swap = checked,
                            Control::Remove => view.show_remove = checked,
                            _ => return,
                        }
                        cx.notify();
                    });
                });
            toggles = toggles.child(self.jump.wrap(checkbox, control, cx));
        }
        let nearest = self.nearest_control(draft, layout_warnings::Nearest::Toolbar, cx);
        toggles = toggles
            .child(self.jump.button(nearest, Control::Nearest, cx))
            .child(self.jump.button(self.compact_layout_control(cx), Control::Compact, cx));
        let mut preview = div()
            .id("dashboard-editor-preview")
            .role(Role::Group)
            .aria_label("Dashboard layout preview")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Preview").id("dashboard-editor-preview-heading"))
            .child(toggles);
        preview = self.append_layout_warnings(preview, draft, cx);
        for (index, issue) in draft.problems.iter().enumerate() {
            let color = appearance::to_hsla(palette.error);
            preview = preview.child(
                div()
                    .id(("dashboard-editor-preview-issue", index))
                    .role(Role::Status)
                    .text_color(color)
                    .child(draft.problem_text(*issue)),
            );
        }
        if self.show_preview {
            preview = preview.child(div().id("dashboard-preview-viewport")
                .min_w_0().max_w_full().overflow_x_scroll().child(PreviewGrid {
                rows: draft.grid.rows,
                cols: draft.grid.cols,
                slots: draft.slots.clone(),
                conflicting: draft.problem_tokens(),
                ordinals: self.preview_ordinals.clone(),
                hover: self.slot_hover,
                selected: self.selected,
                editor: cx.weak_entity(),
                receipt: self.mount.clone(),
                revision: self.revision,
                disabled: self.busy || self.unverified,
                placement: self
                    .preview_pointer
                    .as_ref()
                    .and_then(|pointer| pointer.preview),
            }));
        }
        preview
    }

    fn add_slot_control(&self, disabled: bool, cx: &mut Context<Self>) -> Button {
        let receipt = self.mount.clone();
        let revision = self.revision;
        Button::new("dashboard-editor-add-slot")
            .label("Add slot")
            .small()
            .h(px(28.0))
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&receipt)
                    && view.revision == revision
                    && !view.busy
                    && !view.unverified
                    && view.current(window, cx)
                    && !window.has_active_dialog(cx)
                    && view.settle_layout_fields(window, cx)
                {
                    view.edit_checked(window, cx, |draft| draft.add_default_slot().map(|_| true));
                }
            }))
    }

    fn draft_toolbar(&self, disabled: bool, placement_conflict: bool, cx: &mut Context<Self>) -> Div {
        let save_disabled = disabled || self.save_conflict_blocks(placement_conflict, cx);
        let mut toolbar = div().flex().flex_wrap().items_center().gap(px(6.0))
            .child(self.jump.button(self.add_slot_control(disabled, cx), Control::Add, cx))
            .child(self.jump.button(Button::new("dashboard-editor-reload").small().h(px(28.0))
                .label("Reload from disk").disabled(self.busy)
                .on_click(cx.listener(|view, _, window, cx| view.request_reload(window, cx))), Control::Reload, cx))
            .child(self.jump.button(Button::new("dashboard-editor-save").small().h(px(28.0))
                .label("Save").disabled(save_disabled)
                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))), Control::Save, cx))
            .when(placement_conflict, |bar| {
                bar.child(Label::new("Resolve slot conflicts before saving.")
                    .id("dashboard-editor-save-conflict").text_sm()
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error)))
            });
        for (id, label, expand) in [
            ("dashboard-editor-expand-all", "Expand all", true),
            ("dashboard-editor-collapse-all", "Collapse all", false),
        ] {
            let receipt = self.mount.clone();
            let revision = self.revision;
            let button = Button::new(id).small().h(px(28.0)).label(label)
                .disabled(disabled).on_click(cx.listener(move |view, _, window, cx| {
                    if view.presentation.exit_draining()
                        || !view.mount_is_current(&receipt) || view.revision != revision
                        || view.busy || view.unverified || !view.current(window, cx)
                        || window.has_active_dialog(cx)
                    {
                        return;
                    }
                    let Some(slots) = view.painted.as_ref().map(|draft| &draft.slots) else { return; };
                    for slot in slots {
                        if expand {
                            view.collapsed_slots.remove(&slot.token);
                        } else {
                            view.collapsed_slots.insert(slot.token);
                        }
                    }
                    view.persist_presentation(cx);
                    cx.notify();
                }));
            toolbar = toolbar.child(self.jump.button(button, if expand { Control::Expand } else { Control::Collapse }, cx));
        }
        toolbar
            .child(self.jump.button(self.split_control(SplitDirection::Horizontal, disabled, cx), Control::SplitH, cx))
            .child(self.jump.button(self.split_control(SplitDirection::Vertical, disabled, cx), Control::SplitV, cx))
    }

    fn compact_layout_control(&self, cx: &mut Context<Self>) -> Button {
        let receipt = self.mount.clone();
        let revision = self.revision;
        Button::new("dashboard-editor-compact-layout").label("Compact layout").small().h(px(28.0))
            .disabled(self.busy || self.rehosting || self.unverified)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&receipt) && view.revision == revision
                    && !view.busy && !view.unverified && view.current(window, cx)
                    && !window.has_active_dialog(cx) && view.settle_layout_fields(window, cx)
                {
                    view.edit_placement(window, cx, |draft| {
                        draft.compact_layout(&WidgetRegistry::with_defaults())
                            .map(|changed| PlacementOutcome::Placed { changed })
                    });
                }
            }))
    }

    fn split_control(&self, direction: SplitDirection, disabled: bool, cx: &mut Context<Self>) -> Button {
        let (id, label, accessible) = match direction {
            SplitDirection::Horizontal => ("dashboard-editor-split-horizontal", "Split H", "Split slot horizontally"),
            SplitDirection::Vertical => ("dashboard-editor-split-vertical", "Split V", "Split slot vertically"),
        };
        let selected = self.selected;
        let metadata = selected.and_then(|token| self.slot_metadata(token));
        let receipt = self.mount.clone();
        let revision = self.revision;
        Button::new(id).label(label).accessibility_label(accessible).small().h(px(28.0))
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.mount_is_current(&receipt) || view.revision != revision
                    || view.selected != selected || view.busy || view.unverified
                    || !view.current(window, cx) || window.has_active_dialog(cx)
                {
                    return;
                }
                let Some(token) = selected else {
                    view.blocked_warning = Some((view.revision, "Select a slot to split.".into()));
                    cx.notify();
                    return;
                };
                if metadata.is_none() || view.slot_metadata(token) != metadata
                    || !view.settle_layout_fields(window, cx)
                {
                    return;
                }
                // Settling the current fields can update label or settings
                // leaves. Use the same token's resulting checked config.
                let Some((expected, _)) = view.slot_metadata(token) else { return; };
                view.edit_placement(window, cx, |draft| {
                    draft.split_slot(token, &expected, direction, &WidgetRegistry::with_defaults())
                        .map(|_| PlacementOutcome::Placed { changed: true })
                });
            }))
    }

    fn host_control(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        div().id("dashboard-editor-host-focus").flex().items_center()
            .capture_any_mouse_down(cx.listener(|view, event: &MouseDownEvent, window, cx| {
                if event.button == MouseButton::Left {
                    view.recent_notes_pointer_focus = Some(view.focused_recent_notes_field(window, cx));
                    view.refresh_pointer_focus = Some(view.focused_refresh_field(window, cx));
                    view.weather_pointer_focus = Some(view.focused_weather_field(window, cx));
                    view.scratchpad_pointer_focus = Some(view.focused_scratchpad_field(window, cx));
                    view.tempfiles_pointer_focus = Some(view.focused_tempfiles_field(window, cx));
                    view.pinned_results_pointer_focus = Some(view.focused_pinned_results_field(window, cx));
                    view.query_list_pointer_focus = Some(view.focused_query_list_field(window, cx));
                    view.calendar_pointer_focus = Some(view.focused_calendar_field(window, cx));
                    view.todo_pointer_focus = Some(view.todo_focused_field(window, cx));
                    view.slot_label_pointer_focus = Some(view.focused_slot_label(window, cx));
                    view.placement_field_pointer_focus = Some(view.focused_placement_field(window, cx));
                    view.grid_field_pointer_focus = Some(view.focused_grid_field(window, cx));
                    view.recent_commands_pointer_focus = Some(view.recent_commands_count_focus(window, cx));
                    view.timers_pointer_focus = Some(view.timers_count_focus(window, cx));
                    view.clipboard_snippets_pointer_focus = Some(view.focused_clipboard_snippets_field(window, cx));
                    view.quick_tools_pointer_focus = Some(view.quick_tools_focused_field(window, cx));
                }
            }))
            .child(self.jump.button(Button::new("dashboard-editor-host").small().h(px(28.0))
                .label(if self.popout { "Dock" } else { "Pop Out" })
                .disabled(self.busy || self.rehosting)
                .on_click(cx.listener(|view, event, window, cx| {
                    let previous_focus = view.recent_notes_pointer_focus.take()
                        .filter(|_| matches!(event, ClickEvent::Mouse(_)));
                    if !matches!(event, ClickEvent::Mouse(_)) {
                        view.refresh_pointer_focus = None;
                        view.weather_pointer_focus = None;
                        view.scratchpad_pointer_focus = None;
                        view.tempfiles_pointer_focus = None;
                        view.pinned_results_pointer_focus = None;
                        view.query_list_pointer_focus = None;
                        view.calendar_pointer_focus = None;
                        view.todo_pointer_focus = None;
                        view.slot_label_pointer_focus = None;
                        view.placement_field_pointer_focus = None;
                        view.grid_field_pointer_focus = None;
                        view.recent_commands_pointer_focus = None;
                        view.timers_pointer_focus = None;
                        view.clipboard_snippets_pointer_focus = None;
                        view.quick_tools_pointer_focus = None;
                    }
                    view.request_rehost(previous_focus, window, cx);
                })), Control::Host, cx))
    }

}

#[derive(IntoElement)]
struct PreviewGrid {
    rows: u8,
    cols: u8,
    slots: Vec<PaintedSlot>,
    conflicting: HashSet<SlotToken>,
    ordinals: HashMap<SlotToken, usize>,
    hover: Option<SlotHover>,
    selected: Option<SlotToken>,
    editor: WeakEntity<Editor>,
    receipt: utility_mount::MountReceipt,
    revision: u64,
    disabled: bool,
    placement: Option<(PreviewPlacement, bool)>,
}

impl RenderOnce for PreviewGrid {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let rows = f32::from(self.rows.max(1));
        let cols = f32::from(self.cols.max(1));
        let palette = appearance::current(cx).palette;
        let border = appearance::to_hsla(palette.primary_text).opacity(0.5);
        let bounds = Rc::new(RefCell::new(None));
        let measured = bounds.clone();
        let editor = self.editor.clone();
        let capture_editor = self.editor.clone();
        let receipt = self.receipt.clone();
        let revision = self.revision;
        let mut preview = div()
            .id("dashboard-preview-grid")
            .relative()
            .w(px(cols * 60.0))
            .h(px(rows * 60.0))
            .flex_shrink_0()
            .overflow_hidden()
            .child(div().absolute().size_full().border_1().border_color(border))
            .child(
                canvas(
                    move |bounds, window, _| {
                        *measured.borrow_mut() = Some((bounds, bounds.intersect(&window.content_mask().bounds)));
                    },
                    move |bounds, _, window, _| {
                        let visible = bounds.intersect(&window.content_mask().bounds);
                        let movement_editor = capture_editor.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                            if phase == DispatchPhase::Capture {
                                let _ = movement_editor.update(app, |view, cx| {
                                    if event.pressed_button == Some(MouseButton::Left) {
                                        view.update_preview_pointer(
                                            bounds,
                                            visible,
                                            event.position,
                                            false,
                                            window,
                                            cx,
                                        );
                                    } else {
                                        view.cancel_preview_pointer(cx);
                                    }
                                });
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                            if phase == DispatchPhase::Capture && event.button == MouseButton::Left
                            {
                                let _ = capture_editor.update(app, |view, cx| {
                                    view.update_preview_pointer(
                                        bounds,
                                        visible,
                                        event.position,
                                        true,
                                        window,
                                        cx,
                                    );
                                });
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .capture_any_mouse_down(move |event, window, app| {
                if event.button != MouseButton::Left {
                    return;
                }
                if let Some((bounds, visible)) = *bounds.borrow() {
                    let _ = editor.update(app, |view, cx| {
                        view.begin_preview_pointer(
                            &receipt,
                            revision,
                            bounds,
                            visible,
                            event.position,
                            window,
                            cx,
                        );
                    });
                }
            });
        for row in 1..self.rows {
            preview = preview.child(
                div()
                    .absolute()
                    .top(gpui::relative(f32::from(row) / rows))
                    .w_full()
                    .h(px(1.0))
                    .bg(border),
            );
        }
        for col in 1..self.cols {
            preview = preview.child(
                div()
                    .absolute()
                    .left(gpui::relative(f32::from(col) / cols))
                    .h_full()
                    .w(px(1.0))
                    .bg(border),
            );
        }
        for slot in &self.slots {
            let Some(&ordinal) = self.ordinals.get(&slot.token) else { continue; };
            preview = preview.child(self.tile(slot, ordinal, rows, cols, palette));
        }
        if let Some((placement, conflict)) = self.placement {
            let color = appearance::to_hsla(if conflict {
                palette.error
            } else {
                palette.success
            });
            preview = preview.child(
                div()
                    .absolute()
                    .left(gpui::relative(placement.col as f32 / cols))
                    .top(gpui::relative(placement.row as f32 / rows))
                    .w(gpui::relative(f32::from(placement.col_span) / cols))
                    .h(gpui::relative(f32::from(placement.row_span) / rows))
                    .bg(color.opacity(0.3))
                    .border_2()
                    .border_color(if conflict { color } else { appearance::to_hsla(palette.selection_border) })
                    .rounded(px(2.0)),
            );
        }
        preview
    }
}

impl PreviewGrid {
    #[inline(never)]
    fn tile(
        &self,
        slot: &PaintedSlot,
        ordinal: usize,
        rows: f32,
        cols: f32,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Stateful<Div> {
        let editor = self.editor.clone();
        let receipt = self.receipt.clone();
        let revision = self.revision;
        let token = slot.token;
        let selected = self.selected == Some(token);
        let conflict = self.conflicting.contains(&token);
        let linked = self.hover == Some(SlotHover::Header(token));
        let (border, fill) = if conflict {
            let error = appearance::to_hsla(palette.error);
            (error, error.opacity(0.27))
        } else if selected || linked {
            (appearance::to_hsla(palette.selection_border), appearance::to_hsla(palette.selection_fill).opacity(0.35))
        } else {
            (appearance::to_hsla(palette.control_border), appearance::to_hsla(palette.primary_text).opacity(0.035))
        };
        let marker = format!("{}S{ordinal}{}", if selected { "* " } else { "" }, if conflict { " !" } else { "" });
        let caption = slot.preview_label();
        let hover_editor = editor.clone();
        let hover_receipt = receipt.clone();
        let tooltip = slot.tooltip(ordinal);
        let tile = div()
            .id(SharedString::from(format!(
                "dashboard-preview-tile-{token:?}"
            )))
            .absolute()
            .left(gpui::relative(slot.col as f32 / cols))
            .top(gpui::relative(slot.row as f32 / rows))
            .w(gpui::relative(f32::from(slot.col_span.max(1)) / cols))
            .h(gpui::relative(f32::from(slot.row_span.max(1)) / rows))
            .overflow_hidden()
            .border_2()
            .border_color(border)
            .bg(fill)
            .on_hover(move |entered, _, app| {
                let _ = hover_editor.update(app, |view, cx| {
                    view.update_slot_hover(SlotHover::Preview(token), *entered, &hover_receipt, cx);
                });
            })
            .tooltip(move |_, cx| {
                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())).into()
            })
            .rounded(px(2.0))
            .flex().flex_col()
            .px(px(2.0)).pt(px(1.0))
            .text_size(px(11.0)).line_height(px(13.0))
            .child(Label::new(marker).id("dashboard-preview-slot-marker").whitespace_nowrap()
                .when(linked, |label| label.font_semibold().underline()))
            .child(Label::new(caption.clone()).id("dashboard-preview-slot-caption").whitespace_nowrap());
        if self.disabled {
            return tile;
        }
        tile.role(Role::Button)
            .aria_label(format!(
                "Select {} at row {}, column {}",
                caption, slot.row, slot.col
            ))
            .tab_index(0)
            .focus(|style| style.border_color(appearance::to_hsla(palette.focus)))
            .cursor(CursorStyle::PointingHand)
            .on_click(move |event, window, app| {
                if !matches!(event, ClickEvent::Mouse(_)) {
                    let _ = editor.update(app, |view, cx| {
                        view.select_slot(token, &receipt, revision, window, cx)
                    });
                }
            })
    }
}

fn settings_available(cx: &App) -> Div {
    let success = appearance::to_hsla(appearance::current(cx).palette.success);
    div().flex().items_center().gap(px(6.0))
        .child(div().size(px(7.0)).rounded_full().bg(success))
        .child(Label::new("Settings available").id("dashboard-settings-available").text_sm().text_color(success))
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_slot_labels(window, cx);
        let mut panel = div()
            .id("dashboard-editor-controls")
            .w_full().max_w(px(EDITOR_CONTENT_MAX_WIDTH + 2.0 * EDITOR_BODY_PADDING)).self_start()
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_1()
            .flex_col()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .gap(px(6.0))
            .px(px(EDITOR_BODY_PADDING)).pt(px(4.0))
            .when(self.popout, |panel| panel.pb(px(4.0)))
            .when(!self.popout, |panel| panel.pb_2());
        if let Some(snapshot) = self.draft.as_ref().and_then(|draft| {
            draft.try_lock().ok().map(|draft| PaintedDraft {
                grid: draft.grid().clone(),
                slots: draft
                    .slots()
                    .iter()
                    .map(|item| PaintedSlot {
                        token: item.token,
                        widget: item.slot.widget.clone(),
                        label: item.slot.id.clone(),
                        row: item.slot.row,
                        col: item.slot.col,
                        row_span: item.slot.row_span,
                        col_span: item.slot.col_span,
                    })
                    .collect(),
                problems: draft.placement_problems(32),
                normalization_warnings: draft.normalization_warnings(&WidgetRegistry::with_defaults()),
            })
        }) {
            self.preview_ordinals.retain(|token, _| snapshot.slots.iter().any(|slot| slot.token == *token));
            for slot in &snapshot.slots {
                self.preview_ordinals.entry(slot.token).or_insert_with(|| {
                    let ordinal = self.next_preview_ordinal;
                    self.next_preview_ordinal += 1;
                    ordinal
                });
            }
            self.painted = Some(snapshot);
        }
        let snapshot = self.painted.clone();
        let disabled = self.busy || self.unverified;
        if let Some(draft) = &snapshot {
            self.sync_grid_fields(&draft.grid, window, cx);
            self.sync_placement_fields(&draft.slots, window, cx);
            if let Some(slot) = draft.slots.iter().find(|slot| Some(slot.token) == self.selected)
                && slot.widget == "quick_tools"
            {
                self.sync_quick_tools_fields(slot.token, window, cx);
            }
        }
        self.begin_toolbar_jump(window, cx);
        self.prune_slot_chooser();
        self.prune_pinned_chooser(cx);
        self.prune_todo_chooser(cx);
        self.prune_mode_chooser(cx);
        self.prune_results_chooser(window, cx);
        if let Some(draft) = snapshot {
            let slots = &draft.slots;
            let attached = !self.popout;
            let rule = appearance::to_hsla(appearance::current(cx).palette.control_border);
            let divider = || div().w_full().h(px(1.0)).bg(rule)
                .when(attached, |line| line.flex_shrink_0());
            panel = panel.child(self.grid_controls(&draft.grid, disabled, cx))
                .child(divider())
                .child(self.preview(&draft, cx).when(attached, |preview| preview.flex_shrink_0()))
                .child(divider())
                .child(self.draft_toolbar(disabled, !draft.problems.is_empty(), cx)
                    .when(attached, |toolbar| toolbar.flex_shrink_0()));
            panel = panel.child(divider())
                .child(self.slot_list(slots, &draft.problem_tokens(), disabled, cx)
                    .when(attached, |list| list.flex_shrink_0()));
            if let Some(slot) = slots.iter().find(|slot| Some(slot.token) == self.selected)
                && let Some(properties) = self.selected_properties(slot, disabled, cx)
            {
                panel = panel.child(divider()).child(properties);
            } else if slots.is_empty() {
                panel = panel.child(divider())
                    .child(Label::new("Settings").id("dashboard-editor-settings-empty-heading"))
                    .child(Label::new("Add a slot to edit its settings.").id("dashboard-editor-settings-empty"));
            } else if self.selected.is_none() {
                panel = panel.child(divider())
                    .child(Label::new("Settings").id("dashboard-editor-settings-unselected-heading"))
                    .child(Label::new("Select a slot to edit settings.").id("dashboard-editor-settings-unselected"));
            }
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()).id("dashboard-editor-status"));
        }
        if self.painted.is_none() && let Some(warning) = &self.presentation_warning {
            panel = panel.child(Label::new(warning.clone()).id("dashboard-editor-disclosure-warning"));
        }
        div()
            .id("dashboard-editor")
            .key_context("DashboardEditorWindow")
            .capture_any_mouse_down(cx.listener(|view, _, _, cx| {
                if view.jump.retire() { cx.notify(); }
            }))
            .role(Role::Group)
            .aria_label("Dashboard Editor")
            .when(self.popout, |surface| {
                surface.bg(appearance::to_hsla(appearance::current(cx).palette.panel_surface))
            })
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .child(self.host_control(cx).flex_shrink_0().px_2().pt_2())
            .child(panel.vertical_scrollbar(&self.body_scroll))
            .children(self.jump.publish(cx))
            .children(self.toolbar_jump_status(cx))
    }
}

#[inline(never)]
fn automatic_attached_size(
    draft: &DashboardDraft,
    show_preview: bool,
    has_direct_swap: bool,
) -> PreferredWindowSize {
    let slots = draft.slots();
    // A short fallback label fits the compact slot row. Authored labels or
    // multiple rows need enough room for the normal stock controls.
    let content_width = if slots.is_empty() {
        ATTACHED_DEFAULT_SIZE.width
    } else if slots.len() == 1 && slots[0].slot.id.is_none() {
        ATTACHED_UNNAMED_SLOT_WIDTH
    } else {
        ATTACHED_POPULATED_WIDTH
    };
    let controls = content_width + if has_direct_swap { ATTACHED_DIRECT_SWAP_ALLOWANCE } else { 0.0 };
    let preview = if show_preview {
        f32::from(draft.grid().cols.max(1)) * 60.0 + 2.0 * EDITOR_BODY_PADDING
    } else { 0.0 };
    PreferredWindowSize {
        width: controls.max(preview).min(EDITOR_CONTENT_MAX_WIDTH + 2.0 * EDITOR_BODY_PADDING),
        height: if slots.is_empty() && !show_preview {
            ATTACHED_EMPTY_HEIGHT
        } else {
            ATTACHED_DEFAULT_SIZE.height
        },
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.dashboard_editor.clone()?;
    let editor = view.read(cx);
    let mount = editor.floating_mount_identity();
    if editor.host.window_id() != window.window_handle().window_id()
        || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
    {
        return None;
    }
    let collapsed = editor.collapsed;
    let focused = editor.owns_focus(window, cx);
    let unavailable = editor.busy || editor.rehosting;
    let workspace_origin = root.root_scroll.bounds().origin;
    let workspace = &mut root.floating_workspace;
    let size = editor.draft.as_ref().and_then(|draft| {
        draft.try_lock().ok().map(|draft| {
            automatic_attached_size(&draft, editor.show_preview,
                editor.show_swap && editor.selected.is_some() && draft.slots().len() > 1)
        })
    });
    let fitted = workspace.fit_dashboard_editor_client_window(
        size, ATTACHED_DEFAULT_SIZE, collapsed.then_some(ATTACHED_COMPACT_TITLE),
    )?;
    let movement =
        workspace.reserve_capture(FLOATING_KEY, mount, floating_workspace::PointerKind::Move)?;
    let resize =
        workspace.reserve_capture(FLOATING_KEY, mount, floating_workspace::PointerKind::Resize)?;
    Some(
        FloatingEditor {
            root: cx.weak_entity(),
            view,
            mount,
            fitted,
            workspace_origin,
            collapsed,
            focused,
            unavailable,
            movement,
            resize,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct FloatingEditor {
    root: WeakEntity<RootWindow>,
    view: Entity<Editor>,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: Point<Pixels>,
    collapsed: bool,
    focused: bool,
    unavailable: bool,
    movement: floating_workspace::PointerCapturePayload,
    resize: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for FloatingEditor {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx)
                    .then(|| self.frame(cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl FloatingEditor {
    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let Self {
            view,
            mount,
            fitted,
            workspace_origin,
            collapsed,
            focused,
            unavailable,
            movement,
            resize,
            metrics,
            palette,
            ..
        } = self;
        let title_drag = div().id("dashboard-editor-title-drag")
            .role(Role::Group).aria_label("Dashboard Editor title bar drag region")
            .flex().flex_1().min_w_0().h_full().items_center().justify_center()
            .child(Label::new("Dashboard Editor").id("dashboard-editor-caption")
                .min_w_0().text_size(px(17.0)).truncate());
        let title_drag = floating_workspace::pointer_region(
            title_drag, movement, if collapsed { fitted.drag_visible_size() } else { fitted }, cx,
        );
        let collapse = view.downgrade();
        let close = view.downgrade();
        let collapse_focus = view.read(cx).collapse_focus.clone();
        let title_close_focus = view.read(cx).title_close_focus.clone();
        let title = div().id("dashboard-editor-title").role(Role::Group)
            .flex().flex_shrink_0().items_center().w_full().h(px(ATTACHED_TITLE_HEIGHT)).px(px(4.0))
            .bg(appearance::to_hsla(if focused { palette.control_active_fill } else { palette.panel_surface }))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(Button::new("dashboard-editor-collapse")
                .child(Label::new(if collapsed { "▶" } else { "▼" }).id("dashboard-editor-collapse-glyph").text_size(px(14.0)))
                .accessibility_label(if collapsed { "Expand Dashboard Editor" } else { "Collapse Dashboard Editor" })
                .small().ghost().w(px(28.0)).px_0().track_focus(&collapse_focus).tab_stop(true)
                .disabled(unavailable)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
                        return;
                    }
                    let collapse = collapse.clone();
                    window.defer(cx, move |window, app| {
                        let _ = collapse.update(app, |editor, cx| {
                            if !editor.popout && !editor.busy && editor.floating_mount_is_current(mount)
                                && editor.current(window, cx) && !window.has_active_dialog(cx)
                            {
                                editor.collapsed = !editor.collapsed;
                                editor.jump.retire();
                                editor.slot_chooser = None;
                                editor.pinned_chooser = None;
                                editor.todo_chooser = None;
                                editor.mode_chooser = None;
                                editor.results_chooser = None;
                                editor.review_jump = None;
                                editor.collapse_focus.focus(window, cx);
                                cx.notify();
                            }
                        });
                    });
                })))
            .child(title_drag)
            .child(Button::new("dashboard-editor-title-close")
                .child(Label::new("×").id("dashboard-editor-close-glyph").text_size(px(20.0)))
                .accessibility_label("Close Dashboard Editor")
                .small().ghost().w(px(28.0)).px_0()
                .track_focus(&title_close_focus).tab_stop(true).disabled(unavailable)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
                        return;
                    }
                    let close = close.clone();
                    window.defer(cx, move |window, app| {
                        let _ = close.update(app, |editor, cx| {
                            if !editor.popout && editor.floating_mount_is_current(mount) {
                                editor.close(window, cx);
                            }
                        });
                    });
                })));
        let resize_focus = view.read(cx).resize_focus.clone();
        let grip_color = appearance::to_hsla(palette.control_border);
        let grip = div()
            .id("dashboard-editor-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Dashboard Editor")
            .track_focus(&resize_focus)
            .tab_index(0)
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        FLOATING_KEY,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                let edge = bounds.bottom_right() - point(px(2.0), px(2.0));
                for length in [4.0, 8.0, 12.0] {
                    let mut mark = gpui::PathBuilder::stroke(px(1.0));
                    mark.move_to(edge - point(px(length), px(0.0)));
                    mark.line_to(edge - point(px(0.0), px(length)));
                    if let Ok(mark) = mark.build() {
                        window.paint_path(mark, grip_color);
                    }
                }
            }).absolute().inset_0());
        let grip = floating_workspace::pointer_region(grip, resize, fitted, cx);
        let close_view = view.downgrade();
        floating_workspace::floating_frame(
            "dashboard-editor-frame".into(),
            "Dashboard Editor",
            fitted.relative_to(workspace_origin),
            appearance::to_hsla(palette.window_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_hidden()
                .when(!collapsed, |body| body.child(view).child(grip)),
        )
        .key_context("DashboardEditorWindow")
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(FLOATING_KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    FLOATING_KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if window.default_prevented()
                || event.keystroke.modifiers != Modifiers::default()
                || event.keystroke.key != "escape"
                || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
                || window.has_active_dialog(cx)
                || !close_view.upgrade().is_some_and(|view| view.read(cx).owns_focus(window, cx))
            {
                return;
            }
            let contexts = window.context_stack();
            if ["PopupMenu", "List", "Dialog", "AlertDialog"]
                .iter().any(|context| context_stack_has_primary(&contexts, context))
            {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            if event.is_held || root.pane_escape_latched {
                return;
            }
            root.pane_escape_latched = true;
            let close_view = close_view.clone();
            window.defer(cx, move |window, app| {
                let _ = close_view.update(app, |view, cx| {
                    if view.floating_mount_is_current(mount) && view.owns_focus(window, cx) {
                        view.close(window, cx);
                    }
                });
            });
        }))
        .into_any_element()
    }
}

// Keep the layout editor fenced through acknowledgement even if the Settings
// window disappears while the writer or directory resolution is in flight.
#[derive(Default)]
pub(super) struct PathChangeGate(std::rc::Rc<std::cell::Cell<bool>>);

pub(super) struct PathChange(std::rc::Rc<std::cell::Cell<bool>>);

impl PathChangeGate {
    fn reserve(&self, editor_busy: bool) -> Option<PathChange> {
        if editor_busy || self.0.replace(true) {
            return None;
        }
        Some(PathChange(self.0.clone()))
    }
}

impl Drop for PathChange {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl RootWindow {
    pub(super) fn reserve_dashboard_path_change(&self, cx: &App) -> Option<PathChange> {
        let busy = self.dashboard_editor_popup.is_some()
            || !self.dashboard_editor_retiring.is_empty()
            || self.settings_dashboard_handoff.is_some()
            || self.dashboard_layouts_blocks_close(cx)
            || self.dashboard_scratchpad_blocks_close()
            || self.dashboard_disclosure_exit_needed(cx)
            || self.dashboard_editor.as_ref().is_some_and(|view| {
                let editor = view.read(cx);
                editor.open || editor.blocks_close(cx)
            });
        self.dashboard_path_change.reserve(busy)
    }

    pub(super) fn dashboard_disclosure_exit_needed(&self, cx: &App) -> bool {
        self.dashboard_editor.as_ref().is_some_and(|view| {
            let lane = &view.read(cx).presentation;
            lane.exit_draining() || lane.has_work()
        })
    }

    pub(super) fn begin_dashboard_disclosure_exit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(lane) = self.dashboard_editor.as_ref().map(|view| view.read(cx).presentation.clone()) else {
            return false;
        };
        if lane.exit_draining() {
            return true;
        }
        if !lane.has_work() {
            return false;
        }
        lane.set_exit_draining(true);
        let worker_lane = lane.clone();
        let task = cx.background_executor().spawn(async move { worker_lane.drain() });
        cx.spawn(async move |root, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                lane.set_exit_draining(false);
                if let Err(error) = result {
                    tracing::warn!(%error, "Could not save Dashboard slot disclosure before Quit");
                }
                root.request_quit(cx);
            });
        }).detach();
        true
    }

    fn dashboard_editor_presentation(&self, cx: &App) -> Arc<presentation::Lane> {
        let path = self.dashboard_source.path();
        if let Some(view) = &self.dashboard_editor {
            let lane = &view.read(cx).presentation;
            if lane.belongs_to(&path) {
                return lane.clone();
            }
        }
        Arc::new(presentation::Lane::new(
            path,
            multi_launcher::dashboard::DashboardEditorPresentationStore::for_profile(self.app_data_root.path()),
        ))
    }

    pub(super) fn recover_dashboard_editor(&mut self, cx: &mut Context<Self>) {
        if self.dashboard_editor_popup.is_some()
            || !self.dashboard_editor_retiring.is_empty()
            || self.restart_admission.is_fenced()
        {
            return;
        }
        let (Some(view), Some(host)) = (self.dashboard_editor.clone(), self.root_window) else {
            return;
        };
        let native = self.native_window;
        let mount = view.update(cx, |view, cx| {
            if !view.open || !view.popout || view.busy || view.rehosting {
                return None;
            }
            view.host = host;
            view.host_native = native;
            view.popout = false;
            view.mount = view.owner.attach();
            view.scratchpad_fields = None;
            view.plugin_home_fields = None;
            view.status = Some("Dashboard Editor returned to the launcher.".into());
            cx.notify();
            Some(view.floating_mount_identity())
        });
        if let Some(mount) = mount {
            self.floating_workspace
                .mount_preserving_focus(FLOATING_KEY, mount);
            cx.notify();
        }
    }

    pub(super) fn open_dashboard_editor_from_native_settings(
        &mut self,
        receipt: settings_editor::SettingsShellReceipt,
        cx: &mut Context<Self>,
    ) {
        if self.dashboard_path_change.0.get() {
            return;
        }
        let (Some(host), Some(native)) = (self.root_window, self.native_window) else {
            return;
        };
        if let Some(view) = &self.dashboard_editor
            && view.read(cx).open
            && view.read(cx).popout
        {
            if let Some(popup) = &self.dashboard_editor_popup
                && view.read(cx).mounted(popup.window.window_id(), true)
                && let Some(native) = popup.native
                && checked_hash_popup_visible(native)
            {
                let _ = activate_native_window(native);
            }
            return;
        }
        let view = if let Some(view) = self
            .dashboard_editor
            .clone()
            .filter(|view| view.read(cx).open)
        {
            view
        } else {
            let root = cx.weak_entity();
            let collapsed = self.dashboard_editor.as_ref().is_some_and(|view| view.read(cx).collapsed);
            let presentation = self.dashboard_editor_presentation(cx);
            let view = cx.new(|cx| {
                let mut editor = Editor::new(root, host, Some(native), presentation, self.search_jump_mode.fresh(), cx);
                editor.collapsed = collapsed;
                editor
            });
            self.floating_workspace
                .mount(FLOATING_KEY, view.read(cx).floating_mount_identity());
            self.dashboard_editor = Some(view.clone());
            view
        };
        let gesture = hash_dock::Gesture {
            source: receipt.native,
            foreground_authorized: true,
            visibility_revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let source = view.update(cx, |view, cx| {
            if view.busy || view.rehosting || !view.mounted(host.window_id(), false) {
                return None;
            }
            view.load_after_rehost = view.draft.is_none();
            view.settings_origin = Some(receipt);
            view.rehosting = true;
            cx.notify();
            Some(view.mount_receipt())
        });
        if let Some(source) = source {
            self.start_dashboard_editor_rehost(true, gesture, source, cx);
        }
    }

    pub(super) fn open_dashboard_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_dashboard_editor_attached(None, window, cx);
    }

    pub(super) fn open_dashboard_editor_from_attached_settings(
        &mut self,
        settings_mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.floating_workspace.is_mounted(settings_editor::FLOATING_KEY, settings_mount) {
            self.open_dashboard_editor_attached(Some(settings_mount), window, cx);
        }
    }

    fn open_dashboard_editor_attached(
        &mut self,
        settings_mount: Option<floating_workspace::MountIdentity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dashboard_path_change.0.get()
            || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
        {
            return;
        }
        if let Some(view) = self
            .dashboard_editor
            .clone()
            .filter(|view| view.read(cx).open)
        {
            if view.read(cx).popout {
                if let Some(native) = self
                    .dashboard_editor_popup
                    .as_ref()
                    .and_then(|popup| popup.native)
                    && checked_hash_popup_visible(native)
                {
                    let _ = activate_native_window(native);
                }
                return;
            }
            let mount = view.read(cx).floating_mount_identity();
                    self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
            return;
        }
        let root = cx.entity().downgrade();
        let collapsed = self.dashboard_editor.as_ref().is_some_and(|view| view.read(cx).collapsed);
        let presentation = self.dashboard_editor_presentation(cx);
        let view = cx.new(|cx| {
            let mut editor = Editor::new(root, window.window_handle(), self.native_window, presentation, self.search_jump_mode.fresh(), cx);
            editor.collapsed = collapsed;
            editor
        });
        self.dashboard_editor = Some(view.clone());
        let mount = view.read(cx).floating_mount_identity();
        let key = UtilityToolKey::parse(HOST_KEY).ok();
        let prefers_popup = key.is_some_and(|key| {
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
        });
        let stored_size = key.and_then(|key| {
            match self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .preference(key)
            {
                multi_launcher::settings::UtilitySizePreference::Preferred(size) => Some(size),
                _ => None,
            }
        });
        let preferred = stored_size.unwrap_or_else(|| {
            self.floating_workspace.preferred_size(FLOATING_KEY, ATTACHED_DEFAULT_SIZE)
        });
        if settings_mount.is_some() {
            self.floating_workspace.mount_client_beside(
                FLOATING_KEY, mount, settings_editor::FLOATING_KEY, preferred,
            );
        } else {
            self.floating_workspace.mount(FLOATING_KEY, mount);
        }
        if let Some(stored_size) = stored_size {
            self.floating_workspace.seed_preferred_size(FLOATING_KEY, stored_size);
        }
        self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        let weak = view.downgrade();
        window.defer(cx, move |window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if prefers_popup && view.request_rehost(None, window, cx) {
                    view.load_after_rehost = true;
                } else {
                    view.load(window, cx);
                }
            });
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dashboard_path_change_excludes_editor_and_releases_on_abandoned_save() {
        let gate = super::PathChangeGate::default();
        assert!(gate.reserve(true).is_none());
        assert!(!gate.0.get());
        let guard = gate.reserve(false).unwrap();
        assert!(gate.0.get());
        assert!(gate.reserve(false).is_none());
        drop(guard);
        assert!(!gate.0.get());
        assert!(gate.reserve(false).is_some());
    }

    use super::{
        Bounds, DashboardDraft, GridConfig, PaintedDraft, PaintedSlot, Placement, PreviewPlacement,
        current_provider, point, preview_cell, preview_selection_is_current, px, size,
    };
    use multi_launcher::plugin::Plugin;
    use multi_launcher::dashboard::placement::{PlacementField, propose_numeric_placement};
    use multi_launcher::plugins::settings::SettingsPlugin;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn dashboard_numeric_placement_clamps_extreme_values_to_the_grid() {
        let grid = GridConfig { rows: 3, cols: 4 };
        let slot = Placement { row: 0, col: 0, row_span: 2, col_span: 3 };
        assert_eq!(propose_numeric_placement(&grid, slot, PlacementField::Row, i64::MAX),
            Placement { row: 2, row_span: 1, ..slot });
        assert_eq!(propose_numeric_placement(&grid, slot, PlacementField::ColSpan, i64::MIN),
            Placement { col_span: 1, ..slot });
    }

    #[test]
    fn dashboard_preview_rectangles_are_inclusive_and_clamp_at_edges() {
        let bounds = Bounds::new(point(px(10.0), px(20.0)), size(px(90.0), px(120.0)));
        let first = preview_cell(bounds, point(px(45.0), px(56.0)), 4, 3);
        let last = preview_cell(bounds, point(px(200.0), px(110.0)), 4, 3);
        assert_eq!(first, (1, 1));
        assert_eq!(last, (3, 2));
        assert_eq!(preview_cell(bounds, point(px(0.0), px(0.0)), 4, 3), (0, 0));
        let expected = PreviewPlacement {
            row: 1,
            col: 1,
            row_span: 3,
            col_span: 2,
        };
        assert_eq!(PreviewPlacement::between(first, last), expected);
        assert_eq!(PreviewPlacement::between(last, first), expected);
    }

    #[test]
    fn dashboard_preview_hover_tracks_tokens_without_changing_the_draft() {
        use super::SlotHover::{Header, Preview};

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"grid":{"rows":3,"cols":3},"slots":[{"id":"Today","widget":"calendar","row":0,"col":0},{"id":"Today","widget":"calendar","row":1,"col":0,"col_span":2}]}"#,
        )
        .unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let first = draft.slots()[0].token;
        let second = &draft.slots()[1];
        let hover = Preview(first).transition(None, true);
        let hover = Header(second.token).transition(hover, true);
        assert_eq!(Preview(first).transition(hover, false), Some(Header(second.token)));
        let hover = Preview(second.token).transition(hover, true);
        assert_eq!(Header(second.token).transition(hover, false), Some(Preview(second.token)));
        assert_eq!(Preview(second.token).transition(hover, false), None);

        let slot = PaintedSlot {
            token: second.token,
            widget: second.slot.widget.clone(),
            label: second.slot.id.clone(),
            row: second.slot.row,
            col: second.slot.col,
            row_span: second.slot.row_span,
            col_span: second.slot.col_span,
        };
        assert_eq!(slot.tooltip(2), "S2 — Today (calendar) (row 1, col 0, span 1x2)");
    }

    #[test]
    fn dashboard_preview_rejects_conflicts_and_stale_selection() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"grid":{"rows":4,"cols":3},"slots":[{"widget":"active_timers","row":0,"col":0},{"widget":"quick_tools","row":0,"col":2}]}"#,
        )
        .unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let preview = PaintedDraft {
            grid: draft.grid().clone(),
            slots: draft
                .slots()
                .iter()
                .map(|item| PaintedSlot {
                    token: item.token,
                    widget: item.slot.widget.clone(),
                    label: item.slot.id.clone(),
                    row: item.slot.row,
                    col: item.slot.col,
                    row_span: item.slot.row_span,
                    col_span: item.slot.col_span,
                })
                .collect(),
            problems: Vec::new(),
            normalization_warnings: Vec::new(),
        };
        let selected = preview.slots[0].token;
        let other = preview.slots[1].token;
        assert_eq!(preview.slot_at((0, 2)), Some(other));
        assert_eq!(preview.slot_at((1, 1)), None);
        assert_eq!(
            PreviewPlacement::between((0, 0), (1, 1)).rejection(&preview, selected),
            None
        );
        assert!(
            PreviewPlacement::between((0, 0), (1, 2))
                .rejection(&preview, selected)
                .is_some()
        );
        assert!(
            PreviewPlacement {
                row: 3,
                col: 0,
                row_span: 2,
                col_span: 1,
            }
            .rejection(&preview, selected)
            .is_some()
        );
        assert!(preview_selection_is_current(
            7,
            7,
            Some(selected),
            Some(selected)
        ));
        assert!(!preview_selection_is_current(
            7,
            8,
            Some(selected),
            Some(selected)
        ));
        assert!(!preview_selection_is_current(
            7,
            7,
            Some(selected),
            Some(other)
        ));
        assert_eq!(draft.slots()[0].slot.row_span, 1);
    }

    #[test]
    fn dashboard_editor_route_requires_exact_stock_provider_and_capability() {
        let row = SettingsPlugin.search("dashboard").pop().unwrap();
        let enabled = HashSet::from(["settings".to_owned()]);
        assert!(current_provider("dashboard", &row, Some(&enabled), None));
        assert!(!current_provider("settings", &row, Some(&enabled), None));
        assert!(!current_provider(
            "dashboard",
            &row,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_provider(
            "dashboard",
            &row,
            Some(&enabled),
            Some(&HashMap::from([("settings".into(), vec![])]))
        ));
        let mut forged = row.clone();
        forged.label.push('!');
        assert!(!current_provider(
            "dashboard",
            &forged,
            Some(&enabled),
            None
        ));
    }
}
