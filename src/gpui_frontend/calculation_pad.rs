//! Retained Calculation Pad editor, backed by the shared session.
use super::*;
use gpui_kit::EntityInputHandler;
use gpui_kit::base::input::{EditHistoryTag, TypedCharacterEdit};
use gpui_kit::base::Selectable as _;
use gpui_kit::base::{
    LogicalStyledExt as _, Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack,
};
use gpui_kit::base::input::TextDecoration;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::component::button::{ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::slider::SliderValue;
#[path = "calculation_pad_dependencies.rs"]
pub(super) mod dependencies;
#[path = "calculation_pad_charts.rs"]
pub(super) mod charts;
#[path = "calculation_pad_sensitivity.rs"]
pub(super) mod sensitivity;
#[path = "calculation_pad_find.rs"]
mod find;
#[path = "calculation_pad_jump.rs"]
mod jump;
use jump::Role as JumpRole;
#[path = "calculation_pad_folds.rs"]
mod folds;
#[path = "calculation_pad_editor.rs"]
mod source_editor;
#[path = "calculation_pad_format.rs"]
mod format;
#[path = "calculation_pad_inputs.rs"]
mod inputs;
#[path = "calculation_pad_layout.rs"]
mod layout;
#[path = "calculation_pad_rename.rs"]
mod rename;
#[path = "calculation_pad_recovery.rs"]
pub(super) mod recovery;
#[path = "calculation_pad_reference.rs"]
pub(super) mod reference;
#[path = "calculation_pad_programmer.rs"]
mod programmer;
#[path = "calculation_pad_inspector.rs"]
mod inspector;
#[path = "calculation_pad_watches.rs"]
mod watches;
use multi_launcher::calculation_pad::{
    self, CalculationPadSession, CalculationPolicy, DocumentOptions, DocumentProfile,
    EvaluationBasis, LineId, LineOutcome, SyntaxKind, syntax_spans,
};
use multi_launcher::plugin::Plugin;

const SOURCE_PLACEHOLDER: &str = "total = 2 + 3\nr1 * 4";

fn transfer_error_feedback(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => {
            "Finish text composition before changing the Calculation Pad window.".into()
        }
        TextareaTransferError::NonPlainTextContent => {
            "The Calculation Pad contains protected text that cannot move between windows.".into()
        }
        TextareaTransferError::TextMismatch => {
            "Calculation Pad text changed while preparing its new window. Try again.".into()
        }
        TextareaTransferError::StaleReceipt => {
            "Calculation Pad editing state changed while preparing its new window. Try again.".into()
        }
    }
}

struct PreparedPresentation {
    receipt: calculation_pad_host::TransitionReceipt,
    target_window: AnyWindowHandle,
    editor: Entity<TextareaState>,
    auto_close_delimiter_gate: Rc<Cell<bool>>,
    source_colors: SourceSyntaxColors,
    editor_receipt: Option<TextareaTransferReceipt>,
    editor_subscription: Subscription,
    find: find::PreparedInputs,
    save_name: Entity<InputState>,
    save_name_receipt: Option<InputTransferReceipt>,
    watches_name: watches::PreparedNameInput,
    editable_inputs: inputs::PreparedInputs,
    comparison: programmer::Prepared,
    transfer_state: bool,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    document_decision_focus: [FocusHandle; 5],
    result_context_focus: FocusHandle,
    result_focus: HashMap<LineId, FocusHandle>,
    format_focus: [FocusHandle; 11],
}

#[derive(Clone)]
struct HostAuthorityReceipt {
    presentation: calculation_pad_host::Presentation,
    host: WindowId,
    native: NativeWindow,
    mount: utility_mount::MountReceipt,
    visibility_revision: u64,
    host_receipt: Option<calculation_pad_host::HostReceipt>,
    liveness: Option<Arc<AtomicBool>>,
    host_epoch: u64,
    host_epoch_guard: Arc<AtomicU64>,
}

struct GesturePadOpen {
    receipt: gesture_query::GestureCalculationPadReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
    owner: EntityId,
    mount: utility_mount::MountReceipt,
}

#[derive(Clone)]
struct RetainedPadDraft {
    revision: u64,
    panel_revision: u64,
    panel: DocumentPanel,
    conflict: Option<calculation_pad::DocumentId>,
    basis: Option<EvaluationBasis>,
    pending: Option<calculation_pad::PendingTransition>,
    source: Option<String>,
    editor: String,
}

impl RetainedPadDraft {
    fn capture(view: &CalculationPadView, cx: &App) -> Option<Self> {
        let session = view.session.as_ref()?;
        let editor = view.editor.read(cx);
        if editor.has_active_composition() { return None; }
        Some(Self {
            revision: view.document_revision,
            panel_revision: view.document_panel_revision,
            panel: view.document_panel,
            conflict: view.document_conflict,
            basis: session.evaluation_basis(),
            pending: session.pending_transition(),
            source: session.source().map(str::to_owned),
            editor: editor.value().to_string(),
        })
    }

    fn matches(&self, session: Option<&CalculationPadSession>, revision: u64,
        panel_revision: u64, panel: DocumentPanel, conflict: Option<calculation_pad::DocumentId>,
        editor: &str, composing: bool) -> bool {
        !composing && revision == self.revision && panel_revision == self.panel_revision
            && panel == self.panel && conflict == self.conflict && editor == self.editor
            && session.is_some_and(|session| session.evaluation_basis() == self.basis
                && session.pending_transition() == self.pending && session.source() == self.source.as_deref())
    }

    fn current(&self, view: &CalculationPadView, cx: &App) -> bool {
        let editor = view.editor.read(cx);
        self.matches(view.session.as_ref(), view.document_revision, view.document_panel_revision,
            view.document_panel, view.document_conflict, editor.value().as_str(), editor.has_active_composition())
    }
}

impl HostAuthorityReceipt {
    fn worker_current(&self, visibility: &RootVisibility, admission: &RestartAdmission) -> bool {
        if !self.mount.is_current()
            || admission.is_fenced()
            || self.host_epoch_guard.load(Ordering::Acquire) != self.host_epoch
            || !native_window_is_valid(self.native)
            || current_foreground_identity() != Some(self.native.identity)
        {
            return false;
        }
        match self.presentation {
            calculation_pad_host::Presentation::Attached => {
                json_utility::native_host_current(
                    visibility,
                    self.visibility_revision,
                    Some(self.native),
                    false,
                )
            }
            calculation_pad_host::Presentation::Popout => {
                self.host_receipt.is_some()
                    && self.liveness.as_ref().is_some_and(|live| live.load(Ordering::Acquire))
                    && native_window_is_visible(self.native).unwrap_or(false)
            }
        }
    }

    fn matches_view(&self, view: &CalculationPadView) -> bool {
        self.mount.matches(&view.mount)
            && self.mount.is_current()
            && self.presentation == view.presentation
            && self.host == view.host.window_id()
            && view.native == Some(self.native)
            && view.host_epoch_guard.load(Ordering::Acquire) == self.host_epoch
            && match (&self.host_receipt, &view.native_host_receipt) {
                (None, None) => self.presentation == calculation_pad_host::Presentation::Attached,
                (Some(issued), Some(current)) => {
                    calculation_pad_host::host_receipt_current(issued, current, self.host)
                        && self.liveness.as_ref().is_some_and(|live| {
                            view.native_host_liveness.as_ref().is_some_and(|(receipt, current_live)| {
                                calculation_pad_host::host_receipt_current(issued, receipt, self.host)
                                    && Arc::ptr_eq(live, current_live)
                            })
                        })
                }
                _ => false,
            }
    }
}

pub(super) const WAIT: &str = "Finish the Calculation Pad operation, or save or discard its changes before closing.";
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 900.0,
    height: 650.0,
};
const ATTACHED_TITLE_HEIGHT: f32 = 42.0;
const ATTACHED_COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize {
    width: 207.0,
    height: ATTACHED_TITLE_HEIGHT,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 420.0,
    height: 300.0,
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct SourceSyntaxColors {
    foreground: Hsla,
    muted_foreground: Hsla,
    link: Hsla,
    warning: Hsla,
}

impl SourceSyntaxColors {
    fn current(cx: &App) -> Self {
        let theme = cx.theme();
        Self {
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            link: theme.link,
            warning: theme.warning,
        }
    }

    fn color(self, kind: SyntaxKind) -> Hsla {
        match kind {
            SyntaxKind::Comment | SyntaxKind::Operator => self.muted_foreground,
            SyntaxKind::Number => self.link,
            SyntaxKind::Keyword | SyntaxKind::Constant => self.warning,
            SyntaxKind::Text | SyntaxKind::Name | SyntaxKind::Call => self.foreground,
        }
    }
}

fn source_syntax_decorations(source: &str, colors: SourceSyntaxColors) -> Vec<TextDecoration> {
    syntax_spans(source)
        .into_iter()
        .map(|span| {
            TextDecoration::new(
                span.range,
                HighlightStyle {
                    color: Some(colors.color(span.kind)),
                    ..Default::default()
                },
            )
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CopyTarget {
    CanonicalAll,
    Comparison { right: bool },
    Inspector,
    InspectorBase(multi_launcher::common::numeric_base::NumericBase),
    InspectorComparison { right: bool },
    CanonicalLine(LineId),
    FormattedLine { line: LineId, revision: u64 },
    OutputWatch { id: calculation_pad::OutputWatchId, expected_basis: EvaluationBasis, formatted: bool, format_revision: u64 },
}

#[derive(Clone, Copy)]
enum ResultMenuAction {
    Navigate,
    Inspect,
    Compare,
    Copy(CopyTarget),
}

struct ResultMenu {
    position: Point<Pixels>,
    scroll_offset: Point<Pixels>,
    format_revision: u64,
    menu: Entity<PopupMenu>,
    _dismiss: Subscription,
}

#[derive(Clone, Copy)]
enum ConfigMenuAction {
    Inspector,
    New,
    Open,
    Save,
    SaveAs,
    Automatic,
    Manual,
    Standard,
    Extended,
    Format(format::Change),
    CommitFormat,
    LineNumbers(bool),
    WordWrap(bool),
    DocumentUsage(bool),
    ParameterHints(bool),
    Completion(bool),
    AutoCloseDelimiters(bool),
    Fold(folds::FoldRequest),
    EditableInputs(bool),
    OutputWatches(bool),
    Examples,
    Compare,
    Dependencies,
    Sensitivity,
    Charts,
    CopyAll,
    ChangePresentation,
    RememberSource(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocumentPanel {
    Closed,
    Chooser,
    SaveAs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocumentSurface {
    Source,
    Decision,
    SaveAs,
    Chooser,
    Conflict,
}

const DOCUMENT_SAVE_AS_FOCUS_INDEX: usize = 3;
const DOCUMENT_HOST_FOCUS_INDEX: usize = 4;

fn document_surface(panel: DocumentPanel, pending: Option<calculation_pad::PendingTransition>) -> DocumentSurface {
    match panel {
        DocumentPanel::SaveAs => DocumentSurface::SaveAs,
        DocumentPanel::Chooser => DocumentSurface::Chooser,
        DocumentPanel::Closed if pending.is_some() => DocumentSurface::Decision,
        DocumentPanel::Closed => DocumentSurface::Source,
    }
}

fn document_surface_with_conflict(
    panel: DocumentPanel,
    pending: Option<calculation_pad::PendingTransition>,
    conflict: Option<calculation_pad::DocumentId>,
) -> DocumentSurface {
    let surface = document_surface(panel, pending);
    if surface == DocumentSurface::Source && conflict.is_some() {
        DocumentSurface::Conflict
    } else {
        surface
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodySection { Source, Compare, Inspector }

struct BodyReveal {
    section: BodySection,
    host: HostAuthorityReceipt,
    focus: FocusHandle,
    revision: u64,
    panel_revision: u64,
}

#[derive(Clone)]
struct ConfigMenuReceipt {
    mount: utility_mount::MountReceipt,
    host: HostAuthorityReceipt,
    presentation_epoch: u64,
    document_revision: u64,
    basis: Option<EvaluationBasis>,
    options: Option<DocumentOptions>,
    pending: Option<calculation_pad::PendingTransition>,
    format_revision_guard: Rc<Cell<u64>>,
    source_display_revision: u64,
    source_display: Option<multi_launcher::settings::CalculationPadSourceDisplay>,
    document_usage_revision: u64,
    document_usage: Option<multi_launcher::settings::CalculationPadDocumentUsage>,
    parameter_hints_revision: u64,
    parameter_hints: Option<multi_launcher::settings::CalculationPadParameterHints>,
    completion_revision: u64,
    completion: Option<multi_launcher::settings::CalculationPadCompletion>,
    auto_close_delimiters_revision: u64,
    auto_close_delimiters: Option<multi_launcher::settings::CalculationPadAutoCloseDelimiters>,
    serial: u64,
}

struct ConfigMenu {
    bounds: Bounds<Pixels>,
    receipt: ConfigMenuReceipt,
    rows: Vec<PopupMenuItem>,
    focus: FocusHandle,
    submenu: Option<usize>,
    hovered: Option<usize>,
    row_bounds: Vec<Rc<Cell<Option<Bounds<Pixels>>>>>,
    popup_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    submenu_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    number_format_focus: Rc<RefCell<Option<FocusHandle>>>,
    precision_enabled: bool,
    selection: Rc<Cell<Option<ConfigMenuAction>>>,
    precision_gesture: Rc<RefCell<PrecisionSliderGesture>>,
    _dismiss: Vec<Subscription>,
    _precision_keys: Subscription,
}

#[derive(Clone)]
struct CompletionListReceipt {
    mount: utility_mount::MountReceipt,
    host: HostAuthorityReceipt,
    presentation_epoch: u64,
    document_revision: u64,
    incarnation: calculation_pad::DocumentIncarnation,
    source_revision: u64,
    source: String,
    caret: usize,
    selection: std::ops::Range<usize>,
    reversed: bool,
    preference_revision: u64,
    candidates: Vec<calculation_pad::CalculationPadSuggestion>,
}

impl CompletionListReceipt {
    fn same_editor_context(&self, other: &Self) -> bool {
        self.presentation_epoch == other.presentation_epoch
            && self.document_revision == other.document_revision
            && self.incarnation == other.incarnation
            && self.source_revision == other.source_revision
            && self.source == other.source
            && self.caret == other.caret
            && self.selection == other.selection
            && self.reversed == other.reversed
            && self.preference_revision == other.preference_revision
            && self.candidates == other.candidates
    }
}

#[derive(Clone)]
struct CompletionDismissal {
    incarnation: calculation_pad::DocumentIncarnation,
    source_revision: u64,
    source: String,
    caret: usize,
    selection: std::ops::Range<usize>,
    reversed: bool,
}

impl CompletionDismissal {
    fn matches_editor_context(
        &self,
        incarnation: calculation_pad::DocumentIncarnation,
        source_revision: u64,
        source: &str,
        caret: usize,
        selection: &std::ops::Range<usize>,
        reversed: bool,
    ) -> bool {
        self.incarnation == incarnation
            && self.source_revision == source_revision
            && self.source == source
            && self.caret == caret
            && self.selection == *selection
            && self.reversed == reversed
    }

    fn matches(&self, receipt: &CompletionListReceipt) -> bool {
        self.matches_editor_context(
            receipt.incarnation,
            receipt.source_revision,
            &receipt.source,
            receipt.caret,
            &receipt.selection,
            receipt.reversed,
        )
    }
}

fn completion_edit_target(
    candidate: &calculation_pad::CalculationPadSuggestion,
    selection: &std::ops::Range<usize>,
) -> Option<(std::ops::Range<usize>, usize)> {
    if selection.is_empty() {
        Some((candidate.replacement.clone(), candidate.cursor))
    } else {
        let cursor_offset = candidate.cursor.checked_sub(candidate.replacement.start)?;
        Some((
            selection.clone(),
            selection.start.checked_add(cursor_offset)?,
        ))
    }
}

fn typed_delimiter_edit(
    source: &str,
    selection: std::ops::Range<usize>,
    typed: char,
) -> Option<TypedCharacterEdit> {
    match calculation_pad::smart_delimiter_edit(source, selection, typed)? {
        calculation_pad::DelimiterEdit::Replace {
            range,
            replacement,
            caret,
        } => Some(TypedCharacterEdit::Replace {
            range,
            replacement,
            caret,
        }),
        calculation_pad::DelimiterEdit::MoveCaret { caret } => {
            Some(TypedCharacterEdit::MoveCaret { caret })
        }
    }
}

#[cfg(target_os = "windows")]
fn typed_character_commit(typed: char) -> bool {
    gpui_windows::take_dispatching_typed_character(typed)
}

#[cfg(not(target_os = "windows"))]
fn typed_character_commit(_: char) -> bool {
    false
}

#[derive(Default)]
struct PrecisionSliderGesture {
    pressed_at: Option<Point<Pixels>>,
    moved: bool,
    changed: bool,
    release: Option<PrecisionSliderRelease>,
}

#[derive(Clone, Copy)]
struct PrecisionSliderRelease {
    dragged: bool,
}

fn precision_slider_menu_item(
    view: WeakEntity<CalculationPadView>,
    slider: Entity<gpui_kit::component::slider::SliderState>,
    focus: FocusHandle,
    gesture: Rc<RefCell<PrecisionSliderGesture>>,
    enabled: bool,
    serial: u64,
) -> PopupMenuItem {
    PopupMenuItem::element(move |window, app| {
        let render_view = view.clone();
        let current_enabled = enabled
            && render_view.upgrade().is_some_and(|view| {
                let view = view.read(app);
                !view.format.busy
                    && !view.format.uncertain
                    && !view.format.conflicted
                    && !view.pending_copy
                    && !view.transition_pending
                    && !view.admission.is_fenced()
            });
        let slider_state = slider.read(app);
        let displayed = slider_state.value().end().round() as u8;
        let percentage = slider_state.percentage();
        let progress = gpui::relative(percentage.end);
        let bar_color = app.theme().tokens.slider_bar;
        let thumb_color = app.theme().tokens.slider_thumb;
        let focus_ring = focus.is_focused(window);
        let event_gesture = gesture.clone();
        let event_view = view.clone();
        let event_slider = canvas(
            |bounds, _, _| bounds,
            move |bounds, _, window, _| {
                let down_gesture = event_gesture.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, _| {
                    if current_enabled
                        && phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && bounds.contains(&event.position)
                        && let Ok(mut gesture) = down_gesture.try_borrow_mut()
                    {
                        gesture.pressed_at = Some(event.position);
                        gesture.moved = false;
                        gesture.changed = false;
                        gesture.release = None;
                    }
                });

                let move_gesture = event_gesture.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, _| {
                    if phase != DispatchPhase::Capture
                        || event.pressed_button != Some(MouseButton::Left)
                    {
                        return;
                    }
                    if let Ok(mut gesture) = move_gesture.try_borrow_mut()
                        && let Some(origin) = gesture.pressed_at
                    {
                        let dx = f32::from(event.position.x - origin.x);
                        let dy = f32::from(event.position.y - origin.y);
                        gesture.moved |= dx.hypot(dy) >= 2.0;
                    }
                });

                let up_gesture = event_gesture.clone();
                let view = event_view.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                    if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
                        return;
                    }
                    let close_without_slider_event = if let Ok(mut gesture) = up_gesture.try_borrow_mut() {
                        if gesture.pressed_at.take().is_none() {
                            false
                        } else {
                            let changed = gesture.changed;
                            let dragged = gesture.moved;
                            gesture.release = changed.then_some(PrecisionSliderRelease { dragged });
                            !changed && !dragged
                        }
                    } else {
                        false
                    };
                    if close_without_slider_event {
                        let _ = view.update(app, |view, cx| {
                            view.close_format_menu_after_slider_click(serial, window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        div()
            .flex()
            .items_center()
            .gap_x_2()
            .text_color(app.theme().foreground)
            .child(
                div()
                    .relative()
                    .child(
                        BaseSlider::new(&slider)
                            .track_focus(&focus)
                            .accessibility_label("Decimal places")
                            .disabled(!current_enabled)
                            .w(px(104.0))
                            .h(px(24.0))
                            .flex()
                            .items_center()
                            .child(
                                SliderTrack::new(&slider)
                                    .disabled(!current_enabled)
                                    .flex()
                                    .items_center()
                                    .h_6()
                                    .w_full()
                                    .flex_shrink_0()
                                    .child(
                                        SliderIndicator::new(&slider)
                                            .relative()
                                            .w_full()
                                            .h_1p5()
                                            .rounded_full()
                                            .bg(bar_color.opacity(0.2))
                                            .active(|this| this.bg(bar_color.opacity(0.4)))
                                            .child(
                                                div()
                                                    .absolute()
                                                    .inset_s(
                                                        gpui::relative(percentage.start),
                                                        app,
                                                    )
                                                    .inset_e(
                                                        gpui::relative(1.0 - percentage.end),
                                                        app,
                                                    )
                                                    .h_full()
                                                    .bg(bar_color)
                                                    .rounded_full(),
                                            )
                                            .child(
                                                SliderThumb::new(&slider)
                                                    .absolute()
                                                    .inset_s(progress, app)
                                                    .top(px(-5.0))
                                                    .ms(px(-8.0), app)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .flex_shrink_0()
                                                    .rounded_full()
                                                    .bg(bar_color.opacity(0.5))
                                                    .size_4()
                                                    .p(px(1.0))
                                                    .when(focus_ring, |thumb| {
                                                        thumb.child(
                                                            div()
                                                                .absolute()
                                                                .top(px(-3.0))
                                                                .left(px(-3.0))
                                                                .right(px(-3.0))
                                                                .bottom(px(-3.0))
                                                                .rounded_full()
                                                                .border(px(3.0))
                                                                .border_color(
                                                                    app.theme().ring.opacity(0.5),
                                                                ),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .size_full()
                                                            .rounded_full()
                                                            .bg(thumb_color),
                                                    ),
                                            ),
                                    ),
                            ),
                    )
                    .child(event_slider),
            )
            .child(Label::new(displayed.to_string()))
            .child(Label::new("Decimal places"))
    })
    .disabled(true)
}

fn copy_payload(
    evaluation: &calculation_pad::SessionEvaluation,
    target: CopyTarget,
    format_revision: u64,
    uncertain: bool,
    display: multi_launcher::settings::CalculationPadDisplayPreferences,
) -> Option<String> {
    match target {
        CopyTarget::CanonicalAll => Some(calculation_pad::copy_all_results(
            &evaluation.source,
            evaluation,
        )),
        CopyTarget::CanonicalLine(id) | CopyTarget::FormattedLine { line: id, .. } => {
            if matches!(target, CopyTarget::FormattedLine { revision, .. } if uncertain || revision != format_revision)
            {
                return None;
            }
            let row = evaluation.lines.iter().find(|row| row.id == id)?;
            let LineOutcome::Value(value) = &row.outcome else {
                return None;
            };
            match target {
                CopyTarget::FormattedLine { .. } => {
                    calculation_pad::result_format::display(value, display)
                }
                _ => value.canonical_result(),
            }
        }
        CopyTarget::OutputWatch { .. } | CopyTarget::Comparison { .. } | CopyTarget::Inspector | CopyTarget::InspectorBase(_) | CopyTarget::InspectorComparison { .. } => None,
    }
}

fn settle_copy_effect(
    root: &mut RootWindow,
    lease: &Arc<AtomicBool>,
    cx: &mut Context<RootWindow>,
) {
    root.external_launch.finish_auxiliary_effect(lease);
    if let Some(view) = &root.clipboard_modify_view {
        view.update(cx, |view, cx| view.launcher_effect_settled(cx));
    }
    if root.launcher_search_error.as_deref() == Some(clipboard_modify_view::LAUNCHER_EFFECT_WAIT) {
        root.launcher_search_error = None;
    }
    cx.notify();
}

#[derive(Clone)]
enum DocumentCommand {
    List,
    New,
    Open(calculation_pad::DocumentId),
    Save,
    SaveAs(String),
    Close,
    Resolve(calculation_pad::TransitionDecision),
}

#[derive(Clone)]
struct DocumentLoanReceipt {
    mount: utility_mount::MountReceipt,
    attempt: u64,
    host: HostAuthorityReceipt,
}

impl DocumentLoanReceipt {
    // Successful Close retires this mount before its UI effects run. Only the
    // exact retired attempt may hand focus back, never a replacement Pad.
    fn permits_attached_close_return(
        &self,
        mount: &utility_mount::MountReceipt,
        attempt: u64,
        session_present: bool,
        open: bool,
    ) -> bool {
        !open && self.matches_settled_view(mount, attempt, session_present, false)
            && self.host.presentation == calculation_pad_host::Presentation::Attached
            && self.host.host_receipt.is_none()
            && self.host.mount.matches(mount)
            && self.host.host_epoch_guard.load(Ordering::Acquire) == self.host.host_epoch
    }

    fn accepts_returned_session(
        &self,
        current_mount: &utility_mount::MountReceipt,
        current_attempt: u64,
        session_is_loaned: bool,
    ) -> bool {
        self.mount.is_current()
            && self.mount.matches(current_mount)
            && self.host.mount.matches(current_mount)
            && self.attempt == current_attempt
            && session_is_loaned
    }

    fn matches_settled_view(
        &self,
        current_mount: &utility_mount::MountReceipt,
        current_attempt: u64,
        session_is_present: bool,
        expected_open: bool,
    ) -> bool {
        self.mount.matches(current_mount)
            && self.mount.is_current() == expected_open
            && self.attempt == current_attempt
            && session_is_present
    }
}

struct DocumentLoanResult {
    receipt: DocumentLoanReceipt,
    session: CalculationPadSession,
    documents: Option<Vec<calculation_pad::PadDocumentSummary>>,
    result: Result<(), calculation_pad::SessionError>,
    lease: Arc<AtomicBool>,
    was_dirty: bool,
    save_transition: bool,
    close_command: bool,
    save_as_accepted: bool,
    open_accepted: bool,
    recovery: Option<recovery::DocumentRecovery>,
    recovery_warning: Option<String>,
}

fn document_conflict_for_current(
    result: &Result<(), calculation_pad::SessionError>,
    current: Option<calculation_pad::DocumentId>,
) -> Option<calculation_pad::DocumentId> {
    match result {
        Err(calculation_pad::SessionError::Store(calculation_pad::PadStoreError::DiskConflict(id)))
            if Some(*id) == current => Some(*id),
        _ => None,
    }
}

fn retained_document_conflict(
    result: &Result<(), calculation_pad::SessionError>,
    current: Option<calculation_pad::DocumentId>,
    previous: Option<calculation_pad::DocumentId>,
) -> Option<calculation_pad::DocumentId> {
    document_conflict_for_current(result, current).or_else(|| {
        (result.is_err() && previous == current).then_some(previous).flatten()
    })
}

struct DocumentPresentationReceipt {
    receipt: DocumentLoanReceipt,
    host: AnyWindowHandle,
    lease: Arc<AtomicBool>,
    needs_name: bool,
    close_settled: bool,
    document_revision: u64,
    document_panel_revision: u64,
    host_authority: HostAuthorityReceipt,
}

#[derive(Clone)]
struct DocumentPanelReceipt {
    mount: utility_mount::MountReceipt,
    host: HostAuthorityReceipt,
    presentation_epoch: u64,
    panel: DocumentPanel,
    serial: u64,
    document_revision: u64,
    basis: Option<EvaluationBasis>,
    options: Option<DocumentOptions>,
    pending: Option<calculation_pad::PendingTransition>,
    conflict: Option<calculation_pad::DocumentId>,
}

fn document_root_focus_is_current(
    root: &RootWindow,
    host: AnyWindowHandle,
    native: NativeWindow,
    visibility_revision: u64,
) -> bool {
    root.root_window
        .is_some_and(|root_window| root_window.window_id() == host.window_id())
        && root.native_window == Some(native)
        && root.root_visibility.request_revision.load(Ordering::Acquire) == visibility_revision
        && current_foreground_identity() == Some(native.identity)
        && json_utility::native_host_current(
            &root.root_visibility,
            visibility_revision,
            Some(native),
            false,
        )
}

fn restore_document_loan(
    receipt: &DocumentLoanReceipt,
    current_mount: &utility_mount::MountReceipt,
    current_attempt: u64,
    session_slot: &mut Option<CalculationPadSession>,
    returned_session: CalculationPadSession,
) -> Result<(), CalculationPadSession> {
    if !receipt.accepts_returned_session(
        current_mount,
        current_attempt,
        session_slot.is_none(),
    ) {
        return Err(returned_session);
    }
    *session_slot = Some(returned_session);
    Ok(())
}

#[derive(Clone)]
enum SourceRevealReceipt {
    GoTo {
        basis: EvaluationBasis,
        mount: utility_mount::MountReceipt,
        visibility_revision: u64,
        epoch: u64,
        require_painted: bool,
    },
    Result {
        basis: EvaluationBasis,
        line: LineId,
        mount: utility_mount::MountReceipt,
        visibility_revision: u64,
        serial: u64,
    },
}

#[derive(Clone)]
struct SourceAlignment {
    basis: EvaluationBasis,
    mount: utility_mount::MountReceipt,
    visibility_revision: u64,
    presentation_epoch: u64,
    editor: EntityId,
    selection: std::ops::Range<usize>,
    focus: SourceAlignmentFocus,
}

#[derive(Clone, Copy)]
enum SourceAlignmentFocus {
    Editor,
    Result(LineId),
}

fn source_alignment_current(view: &CalculationPadView, request: &SourceAlignment, window: &mut Window, cx: &mut Context<CalculationPadView>) -> bool {
    request.mount.is_current() && request.mount.matches(&view.mount)
        && view.visibility.request_revision.load(Ordering::Acquire) == request.visibility_revision
        && view.presentation_epoch == request.presentation_epoch
        && view.editor.entity_id() == request.editor
        && match request.focus {
            SourceAlignmentFocus::Editor => view.editor.focus_handle(cx).is_focused(window),
            SourceAlignmentFocus::Result(line) => view.document_panel == DocumentPanel::Closed
                && !view.rename.is_open() && view.config_menu.is_none() && view.result_menu.is_none()
                && !window.has_active_prompt()
                && view.displayed_evaluation_has_line(request.basis, line)
                && view.result_focus.get(&line).is_some_and(|focus| focus.is_focused(window)),
        }
        && view.navigation_current(request.basis, window, cx)
        && view.editor.read(cx).selected_range() == request.selection
}

fn schedule_source_alignment(pad: WeakEntity<CalculationPadView>, request: SourceAlignment, window: &mut Window) {
    window.on_next_frame(move |window, cx| {
        let redraw = pad.update(cx, |view, cx| {
            if !source_alignment_current(view, &request, window, cx) { return false; }
            // Next-frame callbacks run before draw. Request a draw, then measure on a later frame.
            cx.notify();
            true
        }).unwrap_or(false);
        if redraw { align_source_after_layout(pad, request, 3, window); }
    });
}

fn source_alignment_offset(
    offset: Point<Pixels>,
    viewport: Bounds<Pixels>,
    caret: Bounds<Pixels>,
) -> Point<Pixels> {
    gpui::point(
        // Navigation always targets the physical line start. The input's
        // unscrolled origin already includes its current gutter and padding.
        px(0.0),
        (offset.y + viewport.center().y - caret.center().y).min(px(0.0)),
    )
}

fn align_source_after_layout(
    pad: WeakEntity<CalculationPadView>,
    request: SourceAlignment,
    retries: u8,
    window: &mut Window,
) {
    window.on_next_frame(move |window, cx| {
        let retry = pad.update(cx, |view, cx| {
            if !source_alignment_current(view, &request, window, cx) { return false; }
            let start = request.selection.start;
            let editor = view.editor.read(cx);
            let geometry = editor.range_to_bounds(&(start..start))
                .map(|caret| source_alignment_offset(editor.scroll_offset(), editor.input_bounds(), caret));
            if let Some(offset) = geometry {
                view.editor.update(cx, |editor, cx| editor.set_scroll_offset(offset, cx));
                false
            } else { true }
        }).unwrap_or(false);
        if retry && retries > 0 { align_source_after_layout(pad, request, retries - 1, window); }
    });
}

fn document_receipt_current(session: Option<&CalculationPadSession>, basis: Option<EvaluationBasis>, pending: Option<calculation_pad::PendingTransition>, revision: u64, expected_revision: u64) -> bool {
    session.is_some_and(|session| session.evaluation_basis() == basis && session.pending_transition() == pending)
        && revision == expected_revision
}

fn saved_document_button(document: &calculation_pad::PadDocumentSummary) -> Button {
    let text = format!("{} · {} lines · {} bytes", document.name, document.line_count, document.source_bytes);
    let accessible = format!("{}, {} lines, {} bytes", document.name, document.line_count, document.source_bytes);
    Button::new(SharedString::from(format!("pad-open-{}", document.id)))
        .small()
        .ghost()
        .w_full()
        .min_w_0()
        .h_auto()
        .min_h(px(24.))
        .py_1()
        .accessibility_label(accessible)
        .tooltip(text.clone())
        .child(div().w_full().min_w_0().whitespace_normal().child(text))
}

fn document_usage_limit_status(
    used: usize,
    limit: usize,
    near: &'static str,
    over: &'static str,
) -> &'static str {
    if used > limit {
        over
    } else if used.saturating_mul(10) >= limit.saturating_mul(9) {
        near
    } else {
        ""
    }
}

fn close_settlement_is_terminal(
    close_command: bool,
    succeeded: bool,
    session: Option<&CalculationPadSession>,
) -> bool {
    close_command && succeeded && session.is_some_and(|session| session.source().is_none())
}

fn pad_close_shortcut(key: &str, modifiers: Modifiers) -> bool {
    key == "w" && modifiers == (Modifiers { control: true, ..Modifiers::default() })
}

fn close_command_may_retire(command: &DocumentCommand) -> bool {
    matches!(
        command,
        DocumentCommand::Close | DocumentCommand::Resolve(_) | DocumentCommand::SaveAs(_)
    )
}

fn document_loan_uses_host_focus(command: &DocumentCommand, surface: DocumentSurface) -> bool {
    matches!(command, DocumentCommand::Close | DocumentCommand::Resolve(_))
        || surface != DocumentSurface::Source
}

fn transition_work_is_clear(
    transition_pending: bool,
    pending_copy: bool,
    copy_lease: bool,
    document_lease: bool,
    session_present: bool,
    format_busy: bool,
    format_uncertain: bool,
) -> bool {
    !transition_pending
        && !pending_copy
        && !copy_lease
        && !document_lease
        && session_present
        && !format_busy
        && !format_uncertain
}

fn host_work_pending(
    open: bool,
    pending_copy: bool,
    copy_lease: bool,
    document_lease: bool,
    session_present: bool,
    format_busy: bool,
) -> bool {
    open
        && (pending_copy
            || copy_lease
            || document_lease
            || !session_present
            || format_busy)
}

fn transition_format_allowed(
    format_busy: bool,
    format_uncertain: bool,
    transfers_editors: bool,
) -> bool {
    !format_busy && (!format_uncertain || !transfers_editors)
}

fn attached_pad_reveal_receipt_current(
    open: bool,
    issued_mount: floating_workspace::MountIdentity,
    current_mount: floating_workspace::MountIdentity,
    workspace_mounted: bool,
) -> bool {
    open && issued_mount == current_mount && workspace_mounted
}

fn source_reveal_receipt_current(
    session: Option<&CalculationPadSession>,
    basis: EvaluationBasis,
    line: LineId,
    editor: &str,
    composing: bool,
    current_serial: u64,
    issued_serial: u64,
) -> bool {
    current_serial == issued_serial
        && !composing
        && session.is_some_and(|session| {
            session.pending_transition().is_none()
                && session.evaluation_basis() == Some(basis)
                && session.source() == Some(editor)
                && session.line_ids().is_some_and(|lines| lines.contains(&line))
        })
}

fn copy_basis_is_current(session: Option<&CalculationPadSession>, basis: EvaluationBasis) -> bool {
    session.is_some_and(|session| session.pending_transition().is_none() && session.evaluation_basis() == Some(basis))
}

fn copy_target_is_current(session: Option<&CalculationPadSession>, target: CopyTarget, basis: EvaluationBasis) -> bool {
    match target {
        CopyTarget::OutputWatch { id, expected_basis, .. } => expected_basis == basis
            && session.is_some_and(|session| session.output_watch_value_for_copy(id, expected_basis).is_ok()),
        _ => copy_basis_is_current(session, basis),
    }
}

fn copy_target_format_revision(target: CopyTarget) -> Option<u64> {
    match target {
        CopyTarget::FormattedLine { revision, .. } => Some(revision),
        CopyTarget::OutputWatch { formatted: true, format_revision, .. } => Some(format_revision),
        CopyTarget::CanonicalAll | CopyTarget::CanonicalLine(_) | CopyTarget::Comparison { .. } | CopyTarget::Inspector | CopyTarget::InspectorBase(_) | CopyTarget::InspectorComparison { .. } | CopyTarget::OutputWatch { formatted: false, .. } => None,
    }
}

fn copy_target_format_is_current(view: &CalculationPadView, target: CopyTarget) -> bool {
    copy_target_format_revision(target).is_none_or(|revision| {
        !view.format.busy && !view.format.uncertain && !view.format.dirty()
            && view.format.baseline.is_some() && revision == view.format.revision
    })
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct SourceCaret {
    basis: EvaluationBasis,
    selection: std::ops::Range<usize>,
    reversed: bool,
    host_epoch: u64,
    mount: u64,
    transition: u64,
    document_revision: u64,
}

// Kit retains a selection even before any source interaction and after a
// programmatic value replacement. Neither is an insertion destination.
#[derive(Default)]
struct SourceCaretState {
    placed: Option<SourceCaret>,
    dragging: bool,
}

impl SourceCaretState {
    fn confirmed(&self, live: Option<SourceCaret>) -> Option<SourceCaret> {
        live.filter(|current| self.placed.as_ref() == Some(current))
    }
}

fn source_caret_action(key: &str, action: Option<&dyn std::any::Any>) -> bool {
    use gpui_kit::base::{actions, input};
    let Some(action) = action else { return false; };
    match key {
        "left" => action.is::<input::MoveLeft>() || action.is::<actions::SelectLeft>()
            || action.is::<input::MoveToPreviousWord>() || action.is::<input::SelectToPreviousWordStart>(),
        "right" => action.is::<input::MoveRight>() || action.is::<actions::SelectRight>()
            || action.is::<input::MoveToNextWord>() || action.is::<input::SelectToNextWordEnd>(),
        "up" => action.is::<input::MoveUp>() || action.is::<actions::SelectUp>(),
        "down" => action.is::<input::MoveDown>() || action.is::<actions::SelectDown>(),
        "home" => action.is::<input::MoveHome>() || action.is::<input::MoveToStart>()
            || action.is::<input::SelectToStartOfLine>() || action.is::<input::SelectToStart>(),
        "end" => action.is::<input::MoveEnd>() || action.is::<input::MoveToEnd>()
            || action.is::<input::SelectToEndOfLine>() || action.is::<input::SelectToEnd>(),
        "pageup" => action.is::<input::MovePageUp>(),
        "pagedown" => action.is::<input::MovePageDown>(),
        "a" => action.is::<input::SelectAll>(),
        _ => false,
    }
}

fn navigation_source_is_current(session: Option<&CalculationPadSession>, basis: EvaluationBasis, editor: &str, composing: bool) -> bool {
    !composing && session.is_some_and(|session| session.pending_transition().is_none()
        && session.evaluation_basis() == Some(basis) && session.source() == Some(editor))
}

fn result_click_source_offset(
    session: Option<&CalculationPadSession>, basis: EvaluationBasis, line: LineId,
    editor: &str, composing: bool,
) -> Option<usize> {
    if !navigation_source_is_current(session, basis, editor, composing) { return None; }
    let session = session?;
    if session.displayed_evaluation()?.basis != basis { return None; }
    let location = session.resolve_dependency_line(basis.document, basis.incarnation, line)?;
    editor.get(location.source_range.start..location.source_range.start)?;
    Some(location.source_range.start)
}

fn result_context_current(context: Option<(EvaluationBasis, LineId, u64, u64)>, basis: EvaluationBasis, line: LineId, revision: u64, serial: u64) -> bool {
    context == Some((basis, line, revision, serial))
}

fn result_supports_inspector(outcome: &LineOutcome) -> bool {
    matches!(
        outcome,
        LineOutcome::Value(
            calculation_pad::CalculationValue::Integer(_)
                | calculation_pad::CalculationValue::ExactBase { .. }
        )
    )
}

fn result_text(
    outcome: &LineOutcome,
    preferences: multi_launcher::settings::CalculationPadDisplayPreferences,
) -> Option<String> {
    Some(match outcome {
        LineOutcome::Value(value) => {
            let mut text = calculation_pad::result_format::display(value, preferences)
                .unwrap_or_else(|| "unavailable".into());
            if value.is_approximate() && !text.starts_with("≈ ") {
                text.push_str(" approx.");
            }
            text
        }
        LineOutcome::Error(error) => error.to_string(),
        LineOutcome::Continuation { owner_line } => format!("Continuation of r{}", owner_line + 1),
        LineOutcome::Definition => "Function definition".into(),
        LineOutcome::Control => "Control statement".into(),
        LineOutcome::Blank | LineOutcome::Comment => return None,
    })
}

fn compact_result_text(row: &calculation_pad::SessionLineResult, value: &str) -> String {
    let name = row.assignment_name.as_deref().map_or(String::new(), |name| format!(" {name}"));
    let references = if row.dependency_indices.is_empty() {
        String::new()
    } else {
        format!(
            " uses {}",
            row.dependency_indices.iter().map(|index| format!("r{}", index + 1))
                .collect::<Vec<_>>().join(", ")
        )
    };
    format!("r{}{name}{references}  {value}", row.line_index + 1)
}

fn result_menu_keyboard_anchor(
    row: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
    scroll_offset: Point<Pixels>,
) -> Option<Point<Pixels>> {
    // ScrollHandle reports child bounds before this tracker's own scroll offset.
    let row = row + scroll_offset;
    if !row.intersects(&viewport) {
        return None;
    }
    let visible = row.intersect(&viewport);
    Some(point(visible.left(), visible.bottom()))
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("calculator"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "calculator")
        && action.args.is_none()
        && action.action == "calc:pad"
        && super::search_providers::search_routed(
            [&super::search_providers::CalculatorMetadata::default() as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "calculator" && row == *action)
}

fn gesture_calculation_pad_row_current(
    results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let (_, filters) = multi_launcher::common::query::split_action_filters(query);
    results.resolve_result(generation, 0, query).is_some_and(|first| first == *row
        && matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "calculator")
        && current_provider(query, &first.action, enabled, caps)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&first.action), &filters))
}

fn gesture_pad_mount_current(issued: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt) -> bool {
    issued.is_current() && issued.matches(current)
}

fn observe_gesture_pad_dock(
    receipt: gesture_query::GestureCalculationPadReceipt, root: WeakEntity<RootWindow>,
    view: Entity<CalculationPadView>, mount: floating_workspace::MountIdentity, native: NativeWindow,
    window: &mut Window,
) {
    window.on_next_frame(move |window, app| {
        let modal = window.has_active_dialog(app);
        let Some(root) = root.upgrade() else { return; };
        let root = root.read(app);
        if !receipt.current(root, app) || !window.is_window_active() || modal
            || window.has_active_prompt() || checked_native_window(window).ok().flatten() != Some(native)
            || current_foreground_identity() != Some(native.identity)
            || !root.calculation_pad_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
            || !root.floating_workspace.is_mounted(floating_workspace::CALCULATION_PAD_WINDOW, mount)
            || !view.read(app).floating_mount_is_current(mount) { return; }
        if root.floating_workspace.focused_window() != Some(floating_workspace::CALCULATION_PAD_WINDOW)
            || !view.read(app).owns_floating_focus(window, app) {
            tracing::debug!("Gesture Calculation Pad dock focus did not settle");
        }
    });
}

pub(super) struct CalculationPadView {
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    presentation: calculation_pad_host::Presentation,
    presentation_epoch: u64,
    transition: u64,
    transition_pending: bool,
    transition_guard: Arc<AtomicU64>,
    pending_presentation: Option<PreparedPresentation>,
    native_host_receipt: Option<calculation_pad_host::HostReceipt>,
    native_host_liveness: Option<(calculation_pad_host::HostReceipt, Arc<AtomicBool>)>,
    host_epoch_guard: Arc<AtomicU64>,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    gesture_open: Option<GesturePadOpen>,
    editor: Entity<TextareaState>,
    matching_paint: Option<(calculation_pad::DocumentIncarnation, u64, Vec<usize>, Hsla, SourceSyntaxColors)>,
    matching_cache: Option<(calculation_pad::DocumentIncarnation, u64, usize, Option<(usize, usize)>)>,
    source_colors: SourceSyntaxColors,
    floating_body_scroll: ScrollHandle,
    body_reveal: Option<Rc<BodyReveal>>,
    split: layout::State,
    folds: folds::PadFolds,
    rename: rename::State,
    recovery: recovery::Owner,
    reference: Option<Entity<reference::Companion>>,
    comparison: programmer::Panel,
    inspector: inspector::Panel,
    attached_collapsed: bool,
    attached_title_focus: FocusHandle,
    results_scroll: ScrollHandle,
    last_source_result_reveal: Option<(EvaluationBasis, LineId)>,
    documents_scroll: ScrollHandle,
    find: find::FindOwner,
    jump: jump::PadJump,
    watches: watches::OutputWatches,
    editable_inputs: inputs::EditableInputs,
    format: format::FormatOwner,
    document_usage_expanded: bool,
    document_panel: DocumentPanel,
    document_panel_revision: u64,
    document_conflict: Option<calculation_pad::DocumentId>,
    escape_handled_frame: bool,
    document_decision_focus: [FocusHandle; 5],
    document_hide_focus: FocusHandle,
    config_focus: FocusHandle,
    config_menu_serial: u64,
    config_menu: Option<ConfigMenu>,
    completion_receipt: Option<CompletionListReceipt>,
    completion_selected: usize,
    completion_dismissed: Option<CompletionDismissal>,
    completion_suppressed_revision: Option<(calculation_pad::DocumentIncarnation, u64)>,
    completion_edit_history: EditHistoryTag,
    smart_enter_history: EditHistoryTag,
    completion_scroll: ScrollHandle,
    completion_keys_host: Option<WindowId>,
    completion_keys: Option<Subscription>,
    auto_close_delimiter_gate: Rc<Cell<bool>>,
    auto_close_source_guard: Rc<RefCell<String>>,
    _editor_subscription: Subscription,
    _source_caret_keys: Subscription,
    source_caret: SourceCaretState,
    session: Option<CalculationPadSession>,
    documents: Vec<calculation_pad::PadDocumentSummary>,
    document_revision: u64,
    save_name: Entity<InputState>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    document_lease: Option<Arc<AtomicBool>>,
    document_focus_guard: Option<Subscription>,
    document_active_guard: Option<Subscription>,
    wake: Arc<HashWakeSignal>,
    updating: bool,
    pending_copy: bool,
    copy_lease: Option<Arc<AtomicBool>>,
    focus_guard: Option<Subscription>,
    active_guard: Option<Subscription>,
    message: Option<String>,
    result_context: Option<(EvaluationBasis, LineId, u64, u64)>,
    result_menu: Option<ResultMenu>,
    result_context_serial: u64,
    result_focus: HashMap<LineId, FocusHandle>,
    result_context_focus: FocusHandle,
}

impl CalculationPadView {
    fn install_auto_close_delimiter_handler(
        editor: &Entity<TextareaState>,
        gate: Rc<Cell<bool>>,
        source_guard: Rc<RefCell<String>>,
        cx: &mut Context<Self>,
    ) {
        editor.update(cx, move |editor, _| {
            editor.set_typed_character_handler(
                typed_character_commit,
                move |source, selection, typed| {
                    if !gate.get() || !matches!(typed, '(' | ')' | '[' | ']') {
                        return None;
                    }
                    let source = source.to_string();
                    if source_guard.borrow().as_str() != source.as_str() {
                        return None;
                    }
                    typed_delimiter_edit(&source, selection, typed)
                },
            );
        });
    }

    fn live_source_caret(&self, cx: &App) -> Option<SourceCaret> {
        let session = self.session.as_ref()?;
        let basis = session.evaluation_basis()?;
        let editor = self.editor.read(cx);
        let selection = editor.selected_range();
        if !self.open
            || self.transition_pending
            || self.updating
            || self.recovery.busy()
            || self.rename.is_open()
            || self.document_panel != DocumentPanel::Closed
            || self.pending_copy
            || self.split.saving()
            || self.config_menu.is_some()
            || self.admission.is_fenced()
            || !self.mount.is_current()
            || !navigation_source_is_current(
                Some(session),
                basis,
                editor.value().as_str(),
                editor.has_active_composition(),
            )
            || self.folds.hides_selection(&selection)
        {
            return None;
        }
        session.source()?.get(selection.clone())?;
        Some(SourceCaret {
            basis,
            selection,
            reversed: editor.is_selection_reversed(),
            host_epoch: self.host_epoch_guard.load(Ordering::Acquire),
            mount: self.mount.generation(),
            transition: self.transition,
            document_revision: self.document_revision,
        })
    }

    fn confirmed_source_caret(&self, cx: &App) -> Option<SourceCaret> {
        self.source_caret.placed.as_ref()?;
        self.source_caret.confirmed(self.live_source_caret(cx))
    }

    fn publish_source_caret(&mut self, cx: &mut Context<Self>) {
        let live = self.live_source_caret(cx);
        if self.source_caret.placed != live {
            self.source_caret.placed = live;
            if let Some(lease) = &self.copy_lease {
                lease.store(false, Ordering::Release);
            }
            cx.notify();
        }
    }

    fn finish_source_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.source_caret.dragging)
            && self.editor.focus_handle(cx).is_focused(window)
            && self.current(window, cx)
        {
            self.publish_source_caret(cx);
        }
    }

    fn subscribe_editor_changes(
        editor: &Entity<TextareaState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            editor,
            window,
            |view: &mut Self, editor, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Focus | InputEvent::Blur) && editor == &view.editor {
                    cx.notify();
                }
                if !matches!(event, InputEvent::Change)
                    || !view.open || !view.mount.is_current()
                    || editor != &view.editor
                    || view.updating || view.transition_pending
                {
                    return;
                }
                // An edit accepted by this Textarea before the next readonly
                // paint still belongs to the retained source.
                view.revoke_copy();
                view.source_caret.placed = None;
                let text = editor.read(cx).value().to_string();
                let Some(session) = view.session.as_mut() else { return; };
                match session.replace_source(text) {
                    Ok(changed) => {
                        let source = session.source().unwrap_or("").to_owned();
                        *view.auto_close_source_guard.borrow_mut() = source.clone();
                        let source_colors = SourceSyntaxColors::current(cx);
                        view.source_colors = source_colors;
                        let decorations = source_syntax_decorations(&source, source_colors);
                        editor.update(cx, |editor, cx| editor.set_decorations(decorations, cx));
                        view.message = None;
                        session.advance_automatic();
                        if changed && editor.focus_handle(cx).is_focused(window) && view.current(window, cx) {
                            view.publish_source_caret(cx);
                        }
                    }
                    Err(error) => {
                        view.message = Some(format!("Could not edit document: {error}"));
                        view.updating = true;
                        let source = session.source().unwrap_or("").to_owned();
                        *view.auto_close_source_guard.borrow_mut() = source.clone();
                        let source_colors = SourceSyntaxColors::current(cx);
                        view.source_colors = source_colors;
                        let decorations = source_syntax_decorations(&source, source_colors);
                        editor.update(cx, |editor, cx| {
                            editor.set_value(source, window, cx);
                            editor.set_decorations(decorations, cx);
                        });
                        view.updating = false;
                        view.project_source_folds(cx);
                    }
                }
                view.refresh_source_folds(cx);
                cx.notify();
            },
        )
    }

    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        data: multi_launcher::platform::app_data::AppDataRoot,
        jump_controller: JumpModeController,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let format = format::FormatOwner::new(cx);
        let display = format.display();
        let mut session = CalculationPadSession::new(&data);
        let source = session.source().unwrap_or("").to_owned();
        let source_colors = SourceSyntaxColors::current(cx);
        let decorations = source_syntax_decorations(&source, source_colors);
        let auto_close_delimiter_gate = Rc::new(Cell::new(false));
        let auto_close_source_guard = Rc::new(RefCell::new(source.clone()));
        let editor = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(source)
                .line_numbers(display.line_numbers)
                .soft_wrap(display.word_wrap)
                .preserve_selection_on_context_menu(true)
                .placeholder(SOURCE_PLACEHOLDER)
        });
        Self::install_auto_close_delimiter_handler(
            &editor,
            auto_close_delimiter_gate.clone(),
            auto_close_source_guard.clone(),
            cx,
        );
        editor.update(cx, |editor, cx| editor.set_decorations(decorations, cx));
        let save_name = cx.new(|cx| InputState::new(window, cx).placeholder("Saved Pad name"));
        let subscription = Self::subscribe_editor_changes(&editor, window, cx);
        // GPUI dispatches bound Kit actions before notifying keystroke observers.
        // Capture the resulting selection, including movement clamped at zero.
        let source_caret_keys = cx.observe_keystrokes(|view, event, window, cx| {
            let key = event.keystroke.key.as_str();
            if !source_caret_action(key, event.action.as_deref().map(|action| action.as_any()))
                || !view.editor.focus_handle(cx).is_focused(window)
                || !view.current(window, cx)
            {
                return;
            }
            if matches!(key, "up" | "down")
                && view.completion_receipt.as_ref().is_some_and(|receipt| {
                    view.completion_receipt_is_current(receipt, true, window, cx)
                })
            {
                return;
            }
            view.publish_source_caret(cx);
        });
        let find = find::FindOwner::new(window, cx);
        let watches = watches::OutputWatches::new(window, cx);
        let wake = Arc::new(HashWakeSignal::default());
        let notify = wake.clone();
        session.enable_background_evaluation(move || notify.notify());
        session.advance_automatic();
        let receiver = wake.clone();
        cx.spawn(async move |weak, cx| {
            while receiver.wait().await {
                if weak
                    .update(cx, |view, cx| {
                        if let Some(session) = view.session.as_mut() {
                            session.advance_automatic();
                            session.poll_sensitivity();
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            open: true,
            reference: None,
            comparison: programmer::Panel::default(),
            inspector: inspector::Panel::default(),
            root,
            host: window.window_handle(),
            native,
            presentation: calculation_pad_host::Presentation::Attached,
            presentation_epoch: 0,
            transition: 0,
            transition_pending: false,
            transition_guard: Arc::new(AtomicU64::new(0)),
            pending_presentation: None,
            native_host_receipt: None,
            native_host_liveness: None,
            host_epoch_guard: Arc::new(AtomicU64::new(0)),
            visibility,
            admission,
            owner,
            mount,
            gesture_open: None,
            editor,
            matching_paint: None,
            matching_cache: None,
            source_colors,
            floating_body_scroll: ScrollHandle::new(),
            body_reveal: None,
            split: layout::State::default(),
            folds: folds::PadFolds::default(),
            rename: rename::State::default(),
            recovery: recovery::Owner::new(&data),
            attached_collapsed: false,
            attached_title_focus: cx.focus_handle(),
            results_scroll: ScrollHandle::new(),
            last_source_result_reveal: None,
            documents_scroll: ScrollHandle::new(),
            find,
            watches,
            editable_inputs: inputs::EditableInputs::default(),
            format,
            document_usage_expanded: false,
            document_panel: DocumentPanel::Closed,
            document_panel_revision: 0,
            document_conflict: None,
            escape_handled_frame: false,
            document_decision_focus: std::array::from_fn(|_| cx.focus_handle()),
            document_hide_focus: cx.focus_handle(),
            config_focus: cx.focus_handle(),
            jump: jump::PadJump::new(jump_controller, cx),
            config_menu_serial: 0,
            config_menu: None,
            completion_receipt: None,
            completion_selected: 0,
            completion_dismissed: None,
            completion_suppressed_revision: None,
            completion_edit_history: EditHistoryTag::default(),
            smart_enter_history: EditHistoryTag::default(),
            completion_scroll: ScrollHandle::new(),
            completion_keys_host: None,
            completion_keys: None,
            auto_close_delimiter_gate,
            auto_close_source_guard,
            _editor_subscription: subscription,
            _source_caret_keys: source_caret_keys,
            source_caret: SourceCaretState::default(),
            session: Some(session),
            documents: Vec::new(),
            document_revision: 0,
            save_name,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            document_lease: None,
            document_focus_guard: None,
            document_active_guard: None,
            wake,
            updating: false,
            pending_copy: false,
            copy_lease: None,
            focus_guard: None,
            active_guard: None,
            message: None,
            result_context: None,
            result_menu: None,
            result_context_serial: 0,
            result_focus: HashMap::new(),
            result_context_focus: cx.focus_handle(),
        }
    }
    pub(super) fn blocks_close(&self) -> bool {
        self.open && (self.transition_pending || self.split.saving() || self.recovery.busy()
            || self.session.as_ref().is_none_or(|session| {
                (session.is_dirty() && !self.recovery_covers_dirty_scratch(session))
                    || session.pending_transition().is_some()
            }) || self.pending_copy || self.format.busy || self.format.source_display.loading || self.format.source_display.busy || self.format.document_usage.loading || self.format.document_usage.busy || self.format.parameter_hints.loading || self.format.parameter_hints.busy || self.format.completion.loading || self.format.completion.busy || self.format.auto_close_delimiters.loading || self.format.auto_close_delimiters.busy || (self.format.dirty() && !self.format.uncertain))
    }
    pub(super) fn format_requires_relaunch(&self) -> bool { self.format.uncertain }

    pub(super) fn presentation(&self) -> calculation_pad_host::Presentation {
        self.presentation
    }

    pub(super) fn transition_pending(&self) -> bool {
        self.transition_pending
    }

    pub(super) fn host_window(&self) -> AnyWindowHandle {
        self.host
    }

    pub(super) fn native_window(&self) -> Option<NativeWindow> {
        self.native
    }

    pub(super) fn native_host_receipt(&self) -> Option<calculation_pad_host::HostReceipt> {
        self.native_host_receipt.clone()
    }

    pub(super) fn attached_host_receipt_is_current(
        &self,
        receipt: &calculation_pad_host::HostReceipt,
        window: WindowId,
        native: NativeWindow,
    ) -> bool {
        self.open
            && !self.transition_pending
            && self.presentation == calculation_pad_host::Presentation::Attached
            && self.transition == receipt.transition
            && self.presentation_epoch == receipt.presentation
            && receipt.window == window
            && receipt.mount.matches(&self.mount)
            && receipt.mount.is_current()
            && self.host.window_id() == window
            && self.native == Some(native)
            && self.native_host_receipt.is_none()
            && self.native_host_liveness.is_none()
    }

    pub(super) fn report_host_message(
        &mut self,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.message = Some(message.into());
        cx.notify();
    }

    pub(super) fn report_unexpected_host_recovery(&mut self, cx: &mut Context<Self>) {
        if self.message.as_deref().is_none_or(|message| {
            !message.starts_with("Some Calculation Pad editor history")
        }) {
            self.message = Some("Calculation Pad's native window closed unexpectedly. Its retained document was recovered in the launcher.".into());
        }
        cx.notify();
    }

    pub(super) fn load_format_if_missing(&mut self, cx: &mut Context<Self>) {
        if self.format.baseline.is_none() {
            self.load_format(cx);
        }
        self.load_source_display_if_missing(cx);
        self.load_document_usage_if_missing(cx);
        self.load_parameter_hints_if_missing(cx);
        self.load_completion_if_missing(cx);
        self.load_auto_close_delimiters_if_missing(cx);
    }

    pub(super) fn format_retry_after_cancel_is_current(
        &self,
        receipt: &calculation_pad_host::TransitionReceipt,
    ) -> bool {
        self.open
            && !self.transition_pending
            && self.transition == receipt.transition
            && self.presentation == receipt.source_mode
            && receipt.mount.matches(&self.mount)
            && receipt.mount.is_current()
    }

    pub(super) fn load_format_after_cancelled_transition(
        &mut self,
        receipt: &calculation_pad_host::TransitionReceipt,
        cx: &mut Context<Self>,
    ) {
        if self.format_retry_after_cancel_is_current(receipt) {
            self.load_format_if_missing(cx);
        }
    }

    pub(super) fn finish_popout_mount(
        &mut self,
        receipt: &calculation_pad_host::HostReceipt,
        focus: calculation_pad_host::FocusTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.native_host_receipt.as_ref().is_some_and(|current| {
            calculation_pad_host::host_receipt_current(
                receipt,
                current,
                window.window_handle().window_id(),
            )
        }) {
            self.focus_transition_target(focus, window, cx);
            if self.format.baseline.is_none() {
                self.load_format(cx);
            }
            self.load_source_display_if_missing(cx);
            self.load_document_usage_if_missing(cx);
            self.load_parameter_hints_if_missing(cx);
            self.load_completion_if_missing(cx);
            self.load_auto_close_delimiters_if_missing(cx);
        }
    }

    pub(super) fn transition_guard(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.transition_guard)
    }

    fn host_authority_receipt(&self) -> Option<HostAuthorityReceipt> {
        let native = self.native?;
        let (host_receipt, liveness) = match (&self.native_host_receipt, &self.native_host_liveness) {
            (None, None) if self.presentation == calculation_pad_host::Presentation::Attached => (None, None),
            (Some(receipt), Some((live_receipt, live)))
                if calculation_pad_host::host_receipt_current(receipt, live_receipt, self.host.window_id()) =>
            {
                (Some(receipt.clone()), Some(Arc::clone(live)))
            }
            _ => return None,
        };
        Some(HostAuthorityReceipt {
            presentation: self.presentation,
            host: self.host.window_id(),
            native,
            mount: self.mount.clone(),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            host_receipt,
            liveness,
            host_epoch: self.host_epoch_guard.load(Ordering::Acquire),
            host_epoch_guard: Arc::clone(&self.host_epoch_guard),
        })
    }

    fn host_authority_is_current(
        &self,
        authority: &HostAuthorityReceipt,
        window: &Window,
        cx: &App,
    ) -> bool {
        if !authority.matches_view(self) {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        match authority.presentation {
            calculation_pad_host::Presentation::Attached => {
                authority.worker_current(&self.visibility, &self.admission)
                    && root.read(cx).external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            }
            calculation_pad_host::Presentation::Popout => {
                authority.worker_current(&self.visibility, &self.admission)
                    && authority.host_receipt.as_ref().is_some_and(|receipt| {
                        root.read(cx).calculation_pad_native_host_is_current(
                            receipt,
                            authority.host,
                            authority.native,
                        )
                    })
            }
        }
    }

    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: 0,
        }
    }

    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open && self.mount.is_current() && self.floating_mount_identity() == mount
    }

    pub(super) fn reopen_attached(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reopen_attached_with_focus(host, native, true, window, cx);
    }

    fn reopen_attached_with_focus(
        &mut self, host: AnyWindowHandle, native: Option<NativeWindow>, focus: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.open {
            return;
        }
        self.reset_find(window, cx);
        self.split.reset_geometry();
        self.rename.clear_menu();
        self.mount = self.owner.attach();
        self.open = true;
        self.host = host;
        self.native = native;
        self.presentation = calculation_pad_host::Presentation::Attached;
        self.attached_collapsed = false;
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1).max(1);
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.transition_pending = false;
        self.pending_presentation = None;
        self.native_host_receipt = None;
        self.native_host_liveness = None;
        self.host_epoch_guard.fetch_add(1, Ordering::AcqRel);
        self.result_context = None;
        self.result_menu = None;
        self.result_focus.clear();
        if self.session.as_ref().is_some_and(|session| session.source().is_none()) {
            if let Some(session) = self.session.as_mut() {
                let _ = session.request_new();
            }
            self.set_editor_from_session(window, cx);
        }
        if focus { self.editor.focus_handle(cx).focus(window, cx); }
        cx.notify();
    }

    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| {
            gesture_pad_mount_current(&open.mount, &self.mount)
                && root.calculation_pad_view.as_ref().is_some_and(|view| view.entity_id() == open.owner)
                && open.receipt.current(root, cx)
        })
    }

    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|open| {
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && open.focus_lease.load(Ordering::Acquire) && root.root_window.is_some_and(|host| host.window_id() == open.source.host.window_id())
                && window.window_handle().window_id() == open.source.host.window_id()
                && root.native_window == Some(open.source.native)
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && json_utility::native_host_current(&root.root_visibility, open.source.revision, Some(open.source.native), false)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    pub(super) fn gesture_worker_guard(&self) -> Option<(gesture_query::GestureCalculationPadReceipt, Arc<AtomicBool>)> {
        self.gesture_open.as_ref().map(|open| (open.receipt.clone(), Arc::clone(&open.focus_lease)))
    }

    pub(super) fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.gesture_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) || self.transition_pending
            || self.presentation != calculation_pad_host::Presentation::Attached { return; }
        let mount = self.floating_mount_identity();
        self.open = false;
        self.owner.retire();
        self.host_epoch_guard.fetch_add(1, Ordering::AcqRel);
        let root = self.root.clone();
        let owner = open.owner;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.calculation_pad_view.as_ref().is_some_and(|view| view.entity_id() == owner && !view.read(cx).open)
                    && root.floating_workspace.is_mounted(floating_workspace::CALCULATION_PAD_WINDOW, mount) {
                    root.floating_workspace.unmount(floating_workspace::CALCULATION_PAD_WINDOW);
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn finish_gesture_attached(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.gesture_open.take() {
            self.focus_content(window, cx);
            observe_gesture_pad_dock(open.receipt, self.root.clone(), cx.entity().clone(),
                self.floating_mount_identity(), open.source.native, window);
            cx.notify();
        }
    }

    pub(super) fn preferred_size(&self) -> PreferredWindowSize {
        FLOATING_DEFAULT_SIZE
    }

    pub(super) fn floating_body_scroll_handle(&self) -> ScrollHandle {
        self.floating_body_scroll.clone()
    }

    fn reveal_source_in_host_body(&self) {
        // Both the attached frame and native host track this same scroll handle.
        self.floating_body_scroll.scroll_to_top_of_item(0);
    }

    fn request_body_reveal(&mut self, section: BodySection, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.host_authority_receipt() else { return; };
        if section == BodySection::Source {
            self.editor.focus_handle(cx).focus(window, cx);
        }
        let Some(focus) = window.focused(cx) else { return; };
        self.body_reveal = Some(Rc::new(BodyReveal {
            section, host, focus, revision: self.document_revision, panel_revision: self.document_panel_revision,
        }));
    }

    // Measure the section in the restored layout. A tool can be much taller than
    // the viewport, and the host scroll handle has just one direct child.
    fn body_section(&self, section: BodySection, cx: &Context<Self>) -> Div {
        let Some(request) = self.body_reveal.as_ref().filter(|r| r.section == section).cloned() else {
            return div();
        };
        let owner = cx.weak_entity();
        div().on_children_prepainted(move |bounds, window, _| {
            let Some(target) = bounds.first().copied() else { return; };
            let owner = owner.clone();
            let request = request.clone();
            window.on_next_frame(move |window, app| {
                let _ = owner.update(app, |view, cx| {
                    if !view.body_reveal.as_ref().is_some_and(|active| Rc::ptr_eq(active, &request)) {
                        return;
                    }
                    view.body_reveal = None;
                    if view.document_revision != request.revision
                        || view.document_panel_revision != request.panel_revision
                        || !request.focus.is_focused(window)
                        || !view.parent_actions_available(window, cx)
                        || window.has_active_prompt()
                        || !view.host_authority_is_current(&request.host, window, cx)
                    {
                        return;
                    }
                    let scroll = &view.floating_body_scroll;
                    let offset = scroll.offset();
                    let y = super::settings_navigation::reveal_control_offset(
                        scroll.bounds(), target, offset.y, scroll.max_offset().y,
                    );
                    if y != offset.y {
                        scroll.set_offset(gpui::point(offset.x, y));
                        window.refresh();
                    }
                });
            });
        })
    }

    pub(super) fn resize_focus_handle(&self) -> FocusHandle {
        self.resize_focus.clone()
    }

    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.resize_focus.is_focused(window)
            || self.attached_title_focus.is_focused(window)
    }

    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attached_collapsed {
            self.attached_title_focus.focus(window, cx);
        } else {
            let pending = self.session.as_ref().and_then(|session| session.pending_transition());
            let surface = if self.session.is_some() {
                document_surface_with_conflict(self.document_panel, pending, self.document_conflict)
            } else {
                DocumentSurface::Source
            };
            if surface != DocumentSurface::Source {
                self.reveal_source_in_host_body();
            }
            match surface {
                DocumentSurface::Decision => self.document_decision_focus[2].focus(window, cx),
                DocumentSurface::Conflict => self.document_decision_focus[2].focus(window, cx),
                DocumentSurface::Chooser => self.document_hide_focus.focus(window, cx),
                DocumentSurface::SaveAs => self.save_name.focus_handle(cx).focus(window, cx),
                DocumentSurface::Source => self.editor.focus_handle(cx).focus(window, cx),
            }
        }
    }

    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.attached_collapsed {
            self.attached_title_focus.focus(window, cx);
        } else {
            self.resize_focus.focus(window, cx);
        }
    }

    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_floating_focus(window, cx) {
            self.focus_content(window, cx);
        }
    }

    fn capture_transition_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> calculation_pad_host::FocusTarget {
        if self.document_panel == DocumentPanel::Closed
            && (self.session.as_ref().is_some_and(|session| session.pending_transition().is_some())
                || self.document_conflict.is_some())
        {
            calculation_pad_host::FocusTarget::DocumentDecision(
                self.document_decision_focus.iter().position(|focus| focus.is_focused(window)).unwrap_or(2),
            )
        } else if self.editor.focus_handle(cx).is_focused(window) {
            calculation_pad_host::FocusTarget::Source
        } else if self.find.query.focus_handle(cx).is_focused(window) {
            calculation_pad_host::FocusTarget::FindQuery
        } else if self.find.replacement.focus_handle(cx).is_focused(window) {
            calculation_pad_host::FocusTarget::FindReplacement
        } else if self.find.goto_input.focus_handle(cx).is_focused(window) {
            calculation_pad_host::FocusTarget::GoTo
        } else if self.save_name.focus_handle(cx).is_focused(window) {
            calculation_pad_host::FocusTarget::SaveAs
        } else if let Some(index) = self.comparison_focus_index(window, cx) {
            calculation_pad_host::FocusTarget::ComparisonInput(index)
        } else if let Some(target) = self.editable_inputs.capture_focus(window, cx) {
            target
        } else if let Some(index) = self.format.focus.iter().position(|focus| focus.is_focused(window)) {
            calculation_pad_host::FocusTarget::Format(index)
        } else if self.resize_focus.is_focused(window) {
            calculation_pad_host::FocusTarget::Resize
        } else if self.result_context_focus.is_focused(window) {
            calculation_pad_host::FocusTarget::ResultContext
        } else if let Some((line, _)) = self.result_focus.iter().find(|(_, focus)| focus.is_focused(window)) {
            calculation_pad_host::FocusTarget::Result(*line)
        } else {
            calculation_pad_host::FocusTarget::Pad
        }
    }

    pub(super) fn focus_transition_target(
        &self,
        target: calculation_pad_host::FocusTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(handle) = self.transition_focus_handle(target, cx) {
            handle.focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn focus_transition_target_exact(
        &self,
        target: calculation_pad_host::FocusTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(handle) = self.transition_focus_handle(target, cx) else {
            return false;
        };
        handle.focus(window, cx);
        handle.is_focused(window)
    }

    pub(super) fn transition_target_is_focused(
        &self,
        target: calculation_pad_host::FocusTarget,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.transition_focus_handle(target, cx)
            .is_some_and(|handle| handle.is_focused(window))
    }

    fn transition_focus_handle(
        &self,
        target: calculation_pad_host::FocusTarget,
        cx: &App,
    ) -> Option<FocusHandle> {
        match target {
            calculation_pad_host::FocusTarget::Source => Some(self.editor.focus_handle(cx)),
            calculation_pad_host::FocusTarget::FindQuery if self.find.open && !self.find.goto => {
                Some(self.find.query.focus_handle(cx))
            }
            calculation_pad_host::FocusTarget::FindReplacement
                if self.find.open && self.find.replace =>
            {
                Some(self.find.replacement.focus_handle(cx))
            }
            calculation_pad_host::FocusTarget::GoTo if self.find.open && self.find.goto => {
                Some(self.find.goto_input.focus_handle(cx))
            }
            calculation_pad_host::FocusTarget::SaveAs => Some(self.save_name.focus_handle(cx)),
            calculation_pad_host::FocusTarget::DocumentDecision(index)
                if self.document_panel == DocumentPanel::Closed
                    && (self.session.as_ref().is_some_and(|session| session.pending_transition().is_some())
                        || self.document_conflict.is_some()) =>
            {
                self.document_decision_focus.get(index).cloned()
            }
            calculation_pad_host::FocusTarget::ComparisonInput(index) => self.comparison_focus_handle(index, cx),
            calculation_pad_host::FocusTarget::EditableInputValue(_)
            | calculation_pad_host::FocusTarget::EditableInputConfiguration(_, _) => {
                self.editable_inputs.focus_handle(target, cx)
            }
            calculation_pad_host::FocusTarget::Format(index) => {
                self.format.focus.get(index).cloned()
            }
            calculation_pad_host::FocusTarget::Result(line) => {
                self.result_focus.get(&line).cloned()
            }
            calculation_pad_host::FocusTarget::ResultContext => {
                Some(self.result_context_focus.clone())
            }
            calculation_pad_host::FocusTarget::Resize => Some(self.resize_focus.clone()),
            calculation_pad_host::FocusTarget::Pad => Some(self.focus.clone()),
            _ => None,
        }
    }

    pub(super) fn transition_destination_prepared(
        &self,
        receipt: &calculation_pad_host::TransitionReceipt,
        destination: WindowId,
    ) -> bool {
        self.transition_pending
            && self.transition == receipt.transition
            && receipt.mount.matches(&self.mount)
            && receipt.mount.is_current()
            && self.pending_presentation.as_ref().is_some_and(|prepared| {
                prepared.receipt.transition == receipt.transition
                    && prepared.target_window.window_id() == destination
            })
    }

    pub(super) fn transition_matches(&self, receipt: &calculation_pad_host::TransitionReceipt) -> bool {
        self.open
            && self.transition_pending
            && self.transition == receipt.transition
            && self.presentation == receipt.source_mode
            && self.presentation_epoch == receipt.source_presentation
            && self.mount.matches(&receipt.mount)
            && self.mount.is_current()
            && self.host.window_id() == receipt.source_window
            && self.native == Some(receipt.source_native)
    }

    fn text_composition_active(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.editor.update(cx, |editor, cx| editor.marked_text_range(window, cx).is_some())
            || self.find.query.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.find.replacement.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.find.goto_input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
            || self.save_name.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
    }

    fn transition_work_ready(&self) -> bool {
        !self.recovery.busy() && !self.split.saving() && transition_work_is_clear(
            self.transition_pending,
            self.pending_copy,
            self.copy_lease.is_some(),
            self.document_lease.is_some(),
            self.session.is_some(),
            self.format.busy || self.format.source_display.loading || self.format.source_display.busy || self.format.document_usage.loading || self.format.document_usage.busy || self.format.parameter_hints.loading || self.format.parameter_hints.busy || self.format.completion.loading || self.format.completion.busy || self.format.auto_close_delimiters.loading || self.format.auto_close_delimiters.busy,
            self.format.uncertain,
        )
    }

    fn begin_transition(
        &mut self,
        target: calculation_pad_host::Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(calculation_pad_host::TransitionReceipt, calculation_pad_host::FocusTarget), String> {
        if self.presentation == target {
            return Err("Calculation Pad already uses that presentation.".into());
        }
        if self.rename.is_open() || self.document_panel != DocumentPanel::Closed {
            self.message = Some("Finish the open document panel before changing windows.".into());
            cx.notify();
            return Err("Calculation Pad has an open document panel or transition.".into());
        }
        if !self.transition_work_ready() {
            self.message = Some("Finish the active Calculation Pad operation before changing windows.".into());
            cx.notify();
            return Err("Calculation Pad still owns an active document, copy, or format operation.".into());
        }
        if !self.current(window, cx) {
            return Err("Calculation Pad's current native host could not be verified.".into());
        }
        if self.text_composition_active(window, cx) {
            self.message = Some("Finish text composition before changing the Calculation Pad window.".into());
            cx.notify();
            return Err("Calculation Pad has active text composition.".into());
        }
        self.split.cancel_drag();
        self.rename.clear_menu();
        let focus = self.capture_transition_focus(window, cx);
        let native = self.native.ok_or_else(|| "Calculation Pad has no checked native source window.".to_owned())?;
        self.transition = self.transition.wrapping_add(1).max(1);
        self.transition_guard.store(self.transition, Ordering::Release);
        self.auto_close_delimiter_gate.set(false);
        self.jump.invalidate();
        self.transition_pending = true;
        self.pending_presentation = None;
        self.message = Some(match target {
            calculation_pad_host::Presentation::Attached => "Preparing to dock Calculation Pad…".into(),
            calculation_pad_host::Presentation::Popout => "Preparing a separate Calculation Pad window…".into(),
        });
        let receipt = calculation_pad_host::TransitionReceipt {
            mount: self.mount.clone(),
            transition: self.transition,
            source_mode: self.presentation,
            source_presentation: self.presentation_epoch,
            source_window: self.host.window_id(),
            source_native: native,
            source_visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            destination_window: WindowId::from(0),
        };
        cx.notify();
        Ok((receipt, focus))
    }

    pub(super) fn request_transition(
        &mut self,
        target: calculation_pad_host::Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (receipt, focus) = match self.begin_transition(target, window, cx) {
            Ok(transition) => transition,
            Err(error) => {
                if self.message.is_none() {
                    self.message = Some(error);
                    cx.notify();
                }
                return;
            }
        };
        let Some(root) = self.root.upgrade() else {
            self.cancel_transition(receipt.transition, "Calculation Pad's launcher is unavailable.", cx);
            return;
        };
        let editor = cx.entity().clone();
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_calculation_pad_rehost(editor, receipt, target, focus, window, cx);
            });
        });
    }

    pub(super) fn prepare_transition_destination(
        &mut self,
        receipt: calculation_pad_host::TransitionReceipt,
        target_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.prepare_destination(receipt, target_window, cx, true)
    }

    pub(super) fn prepare_recovery_destination(
        &mut self,
        receipt: calculation_pad_host::TransitionReceipt,
        target_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.prepare_destination(receipt, target_window, cx, false)
    }

    fn prepare_destination(
        &mut self,
        receipt: calculation_pad_host::TransitionReceipt,
        target_window: &mut Window,
        cx: &mut Context<Self>,
        transfer_state: bool,
    ) -> Result<(), String> {
        let destination = target_window.window_handle().window_id();
        if !calculation_pad_host::transition_receipt_current(
            &receipt,
            self.transition,
            self.presentation,
            self.presentation_epoch,
            &self.mount,
            self.host.window_id(),
            destination,
        ) || !self.transition_pending
            || self.pending_copy
            || self.document_lease.is_some()
            || !transition_format_allowed(
                self.format.busy || self.format.source_display.loading || self.format.source_display.busy || self.format.document_usage.loading || self.format.document_usage.busy || self.format.parameter_hints.loading || self.format.parameter_hints.busy || self.format.completion.loading || self.format.completion.busy || self.format.auto_close_delimiters.loading || self.format.auto_close_delimiters.busy,
                self.format.uncertain,
                transfer_state,
            )
            || self.session.is_none()
        {
            return Err("Calculation Pad changed before the destination could be prepared.".into());
        }
        if self.pending_presentation.is_some() {
            return Err("Calculation Pad already has a prepared destination.".into());
        }
        let source_text = self
            .session
            .as_ref()
            .and_then(|session| session.source())
            .ok_or_else(|| "Calculation Pad has no retained source for its destination.".to_owned())?
            .to_owned();
        let display = self.format.display();
        let source_colors = SourceSyntaxColors::current(cx);
        let decorations = source_syntax_decorations(&source_text, source_colors);
        self.auto_close_delimiter_gate.set(false);
        if transfer_state && self.editor.read(cx).value().as_str() != source_text {
            return Err("Calculation Pad source changed before its destination was prepared.".into());
        }
        let editor = cx.new(|cx| {
            TextareaState::new(target_window, cx)
                .default_value(source_text)
                .line_numbers(display.line_numbers)
                .soft_wrap(display.word_wrap)
                .preserve_selection_on_context_menu(true)
                .placeholder(SOURCE_PLACEHOLDER)
        });
        let auto_close_delimiter_gate = Rc::new(Cell::new(false));
        Self::install_auto_close_delimiter_handler(
            &editor,
            auto_close_delimiter_gate.clone(),
            self.auto_close_source_guard.clone(),
            cx,
        );
        let (fold_candidates, collapsed_starts) = self.folds.projection();
        let projection_applied = editor.update(cx, |editor, cx| {
            editor.set_decorations(decorations, cx);
            editor.set_fold_projection(fold_candidates, &collapsed_starts, cx)
        });
        if !projection_applied {
            return Err("Calculation Pad folds changed before preparing its destination.".into());
        }
        let editor_receipt = if transfer_state {
            Some(self.editor.read(cx)
                .preflight_transfer_to(&editor.read(cx))
                .map_err(transfer_error_feedback)?)
        } else { None };
        let find = self.find.prepare_inputs(target_window, cx, transfer_state)?;
        let save_name = cx.new(|cx| {
            InputState::new(target_window, cx)
                .default_value(self.save_name.read(cx).value().to_string())
                .placeholder("Saved Pad name")
        });
        let save_name_receipt = if transfer_state {
            Some(self.save_name.read(cx)
                .preflight_transfer_to(&save_name.read(cx))
                .map_err(transfer_error_feedback)?)
        } else { None };
        let watches_name = self.watches.prepare_name_input(target_window, transfer_state, cx)?;
        let editable_inputs = self.editable_inputs.prepare_for_host(target_window, transfer_state, cx)?;
        let comparison = self.prepare_comparison(target_window, cx, transfer_state)?;
        let editor_subscription = Self::subscribe_editor_changes(&editor, target_window, cx);
        self.pending_presentation = Some(PreparedPresentation {
            receipt,
            target_window: target_window.window_handle(),
            editor,
            auto_close_delimiter_gate,
            source_colors,
            editor_receipt,
            editor_subscription,
            find,
            save_name,
            save_name_receipt,
            watches_name,
            editable_inputs,
            comparison,
            transfer_state,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            document_decision_focus: std::array::from_fn(|_| cx.focus_handle()),
            result_context_focus: cx.focus_handle(),
            result_focus: self.session.as_ref()
                .and_then(|session| session.displayed_evaluation())
                .map(|evaluation| evaluation.lines.iter().map(|row| (row.id, cx.focus_handle())).collect())
                .unwrap_or_default(),
            format_focus: std::array::from_fn(|_| cx.focus_handle()),
        });
        Ok(())
    }

    pub(super) fn cancel_transition(
        &mut self,
        transition: u64,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.transition_pending || self.transition != transition {
            return;
        }
        self.transition_pending = false;
        self.pending_presentation = None;
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.message = Some(message.into());
        self.rollback_gesture_open(cx);
        cx.notify();
    }

    pub(super) fn has_issued_host_work(&self) -> bool {
        self.recovery.busy() || self.split.saving() || host_work_pending(
            self.open,
            self.pending_copy,
            self.copy_lease.is_some(),
            self.document_lease.is_some(),
            self.session.is_some(),
            self.format.busy || self.format.document_usage.busy || self.format.parameter_hints.busy || self.format.completion.loading || self.format.completion.busy || self.format.auto_close_delimiters.loading || self.format.auto_close_delimiters.busy,
        )
    }

    pub(super) fn begin_lost_host_recovery(
        &mut self,
        lost: &calculation_pad_host::HostReceipt,
        destination: WindowId,
        cx: &mut Context<Self>,
    ) -> Result<calculation_pad_host::TransitionReceipt, String> {
        let exact_lost_host = self.native_host_receipt.as_ref().is_some_and(|current| {
            calculation_pad_host::host_receipt_current(lost, current, lost.window)
        }) && self.native_host_liveness.as_ref().is_some_and(|(current, live)| {
            calculation_pad_host::host_receipt_current(lost, current, lost.window)
                && !live.load(Ordering::Acquire)
        });
        if !self.open
            || self.presentation != calculation_pad_host::Presentation::Popout
            || self.transition_pending
            || self.has_issued_host_work()
            || !exact_lost_host
        {
            return Err("Calculation Pad's lost native host was superseded or still owns work.".into());
        }
        self.transition = self.transition.wrapping_add(1).max(1);
        self.transition_guard.store(self.transition, Ordering::Release);
        self.auto_close_delimiter_gate.set(false);
        self.transition_pending = true;
        self.pending_presentation = None;
        self.message = Some("Recovering Calculation Pad in the launcher window…".into());
        cx.notify();
        Ok(calculation_pad_host::TransitionReceipt {
            mount: self.mount.clone(),
            transition: self.transition,
            source_mode: self.presentation,
            source_presentation: self.presentation_epoch,
            source_window: self.host.window_id(),
            source_native: self.native.ok_or_else(|| "Calculation Pad's lost host receipt has no HWND.".to_owned())?,
            source_visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            destination_window: destination,
        })
    }

    pub(super) fn request_native_close(
        &mut self,
        receipt: &calculation_pad_host::HostReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.rename.is_open() || self.split.saving() || self.recovery.busy()
            || !self.open
            || self.transition_pending
            || !self.native_host_receipt.as_ref().is_some_and(|current| {
                calculation_pad_host::host_receipt_current(receipt, current, window.window_handle().window_id())
            })
            || self.host.window_id() != window.window_handle().window_id()
            || !self.current(window, cx)
        {
            return;
        }
        let Some(session) = self.session.as_ref() else { return; };
        self.document_command(
            DocumentCommand::Close,
            session.evaluation_basis(),
            session.pending_transition(),
            self.document_revision,
            window,
            cx,
        );
    }

    pub(super) fn commit_transition(
        &mut self,
        receipt: &calculation_pad_host::TransitionReceipt,
        target: calculation_pad_host::Presentation,
        host: AnyWindowHandle,
        native: NativeWindow,
        host_liveness: Option<Arc<AtomicBool>>,
        source_host_current: bool,
        cx: &mut Context<Self>,
    ) -> Result<calculation_pad_host::HostReceipt, String> {
        if !self.transition_pending || !source_host_current || self.pending_copy || self.split.saving()
            || self.document_lease.is_some()
            || self.format.busy
            || self.format.source_display.loading
            || self.format.source_display.busy
            || self.format.document_usage.loading
            || self.format.document_usage.busy
            || self.format.parameter_hints.loading
            || self.format.parameter_hints.busy
            || self.format.completion.loading
            || self.format.completion.busy
            || self.format.auto_close_delimiters.loading
            || self.format.auto_close_delimiters.busy
            || self.session.is_none()
            || !native_window_is_valid(native)
        {
            return Err("Calculation Pad is no longer ready to switch hosts.".into());
        }
        let Some(mut prepared) = self.pending_presentation.take() else {
            return Err("Calculation Pad destination was not prepared.".into());
        };
        if !transition_format_allowed(
            self.format.busy || self.format.source_display.loading || self.format.source_display.busy || self.format.document_usage.loading || self.format.document_usage.busy || self.format.parameter_hints.loading || self.format.parameter_hints.busy || self.format.completion.loading || self.format.completion.busy || self.format.auto_close_delimiters.loading || self.format.auto_close_delimiters.busy,
            self.format.uncertain,
            prepared.transfer_state,
        ) {
            return Err("Calculation Pad format state cannot be transferred while its save is uncertain.".into());
        }
        if !calculation_pad_host::transition_receipt_current(
            receipt,
            self.transition,
            self.presentation,
            self.presentation_epoch,
            &self.mount,
            self.host.window_id(),
            host.window_id(),
        ) || !receipt.mount.matches(&prepared.receipt.mount)
            || receipt.transition != prepared.receipt.transition
            || prepared.target_window.window_id() != host.window_id()
            || !receipt.mount.is_current()
        {
            return Err("Calculation Pad transition was superseded before its checked host switch.".into());
        }
        let watches_name_transfer = self.watches.validate_name_input_transfer(
            &mut prepared.watches_name,
            prepared.transfer_state,
            cx,
        )?;
        let editable_inputs_transfer = self.editable_inputs.validate_for_host(
            &mut prepared.editable_inputs,
            prepared.transfer_state,
            cx,
        )?;
        if prepared.transfer_state {
            let Some((query_receipt, replacement_receipt, goto_receipt)) = prepared.find.transfer_receipts.take() else {
                return Err("Calculation Pad destination contains incomplete Find editor receipts.".into());
            };
            // Validate every editor pair before moving any native history.
            let Some(editor_receipt) = prepared.editor_receipt.take() else {
                return Err("Calculation Pad destination contains an incomplete source editor receipt.".into());
            };
            let Some(save_name_receipt) = prepared.save_name_receipt.take() else {
                return Err("Calculation Pad destination contains an incomplete Save As editor receipt.".into());
            };
            let editor_transfer = self.editor.read(cx)
                .validate_transfer_to(&prepared.editor.read(cx), editor_receipt)
                .map_err(transfer_error_feedback)?;
            let query_transfer = self.find.query.read(cx)
                .validate_transfer_to(&prepared.find.query.read(cx), query_receipt)
                .map_err(transfer_error_feedback)?;
            let replacement_transfer = self.find.replacement.read(cx)
                .validate_transfer_to(&prepared.find.replacement.read(cx), replacement_receipt)
                .map_err(transfer_error_feedback)?;
            let goto_transfer = self.find.goto_input.read(cx)
                .validate_transfer_to(&prepared.find.goto_input.read(cx), goto_receipt)
                .map_err(transfer_error_feedback)?;
            let save_name_transfer = self.save_name.read(cx)
                .validate_transfer_to(&prepared.save_name.read(cx), save_name_receipt)
                .map_err(transfer_error_feedback)?;
            let Some(watches_name_transfer) = watches_name_transfer else {
                return Err("Calculation Pad destination contains an incomplete Output Watch input receipt.".into());
            };

            self.transfer_comparison(&mut prepared.comparison, true, cx)?;
            let source = self.editor.clone();
            let destination = prepared.editor.clone();
            source.update(cx, |source, cx| destination.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, editor_transfer, cx)
            })).map_err(transfer_error_feedback)?;
            let source = self.find.query.clone();
            let destination = prepared.find.query.clone();
            source.update(cx, |source, cx| destination.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, query_transfer, cx)
            })).map_err(transfer_error_feedback)?;
            let source = self.find.replacement.clone();
            let destination = prepared.find.replacement.clone();
            source.update(cx, |source, cx| destination.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, replacement_transfer, cx)
            })).map_err(transfer_error_feedback)?;
            let source = self.find.goto_input.clone();
            let destination = prepared.find.goto_input.clone();
            source.update(cx, |source, cx| destination.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, goto_transfer, cx)
            })).map_err(transfer_error_feedback)?;
            let source = self.save_name.clone();
            let destination = prepared.save_name.clone();
            source.update(cx, |source, cx| destination.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, save_name_transfer, cx)
            })).map_err(transfer_error_feedback)?;
            self.watches.apply_name_input_transfer(
                &prepared.watches_name,
                watches_name_transfer,
                cx,
            )?;
            inputs::EditableInputs::apply_host_transfer(editable_inputs_transfer, cx)?;
        } else if prepared.editor_receipt.is_some()
            || prepared.find.transfer_receipts.is_some()
            || prepared.save_name_receipt.is_some()
        {
            return Err("Calculation Pad recovery contains mismatched editor transfer receipts.".into());
        }

        if !prepared.transfer_state {
            self.transfer_comparison(&mut prepared.comparison, false, cx)?;
        }
        let transferred_source = prepared.editor.read(cx).value().to_string();
        *self.auto_close_source_guard.borrow_mut() = transferred_source;
        self.auto_close_delimiter_gate.set(false);
        self.editor = prepared.editor;
        self.matching_paint = None;
        self.matching_cache = None;
        self.auto_close_delimiter_gate = prepared.auto_close_delimiter_gate;
        self.source_colors = prepared.source_colors;
        self._editor_subscription = prepared.editor_subscription;
        self.source_caret = SourceCaretState::default();
        self.find.install_inputs(prepared.find);
        self.save_name = prepared.save_name;
        self.watches.install_name_input(prepared.watches_name);
        self.editable_inputs.install_host(prepared.editable_inputs);
        self.install_comparison(prepared.comparison);
        self.focus = prepared.focus;
        self.resize_focus = prepared.resize_focus;
        self.document_decision_focus = prepared.document_decision_focus;
        self.result_context_focus = prepared.result_context_focus;
        self.result_focus = prepared.result_focus;
        self.format.focus = prepared.format_focus;
        self.result_context = None;
        self.result_menu = None;
        self.host = host;
        self.native = Some(native);
        self.presentation = target;
        self.split.reset_geometry();
        self.transition_pending = false;
        self.transition_guard.fetch_add(1, Ordering::AcqRel);
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1).max(1);
        let host_receipt = calculation_pad_host::HostReceipt {
            mount: self.mount.clone(),
            transition: receipt.transition,
            presentation: self.presentation_epoch,
            window: host.window_id(),
        };
        self.native_host_receipt = (target == calculation_pad_host::Presentation::Popout)
            .then_some(host_receipt.clone());
        self.native_host_liveness = host_liveness.map(|live| (host_receipt.clone(), live));
        self.host_epoch_guard.fetch_add(1, Ordering::AcqRel);
        self.gesture_open = None;
        self.message = (!prepared.transfer_state).then(|| {
            "Calculation Pad recovered its document, but transient text history, selection, or input scroll could not be transferred.".to_owned()
        });
        cx.notify();
        Ok(host_receipt)
    }

    pub(super) fn close_button_disabled(&self) -> bool {
        !self.open
            || self.session.is_none()
            || self.split.saving()
            || self.rename.is_open()
            || self.pending_copy
            || self.recovery.busy()
            || self.format.busy
            || self.format.document_usage.loading
            || self.format.document_usage.busy
            || self.format.source_display.loading
            || self.format.source_display.busy
            || self.format.parameter_hints.loading
            || self.format.parameter_hints.busy
            || self.format.completion.loading
            || self.format.completion.busy
            || self.format.auto_close_delimiters.loading
            || self.format.auto_close_delimiters.busy
            || self.format.dirty() && !self.format.uncertain
            || self.document_panel != DocumentPanel::Closed
            || self.session.as_ref().is_some_and(|session| session.pending_transition().is_some())
    }

    fn attached_collapse_disabled(&self) -> bool {
        self.document_panel != DocumentPanel::Closed
            || self.document_conflict.is_some()
            || self.format.document_usage.loading
            || self.format.document_usage.busy
            || self.format.source_display.loading
            || self.format.source_display.busy
            || self.format.parameter_hints.loading
            || self.format.parameter_hints.busy
            || self.format.completion.loading
            || self.format.completion.busy
            || self.format.auto_close_delimiters.loading
            || self.format.auto_close_delimiters.busy
            || self.transition_pending
            || self.session.as_ref().is_none_or(|session| session.pending_transition().is_some())
    }

    fn toggle_attached_collapse(
        &mut self,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.attached_collapse_disabled()
            || !self.floating_mount_is_current(mount)
            || !self.current(window, cx)
            || self.editor.update(cx, |editor, cx| editor.marked_text_range(window, cx).is_some())
        {
            return;
        }
        self.attached_collapsed = !self.attached_collapsed;
        self.attached_title_focus.focus(window, cx);
        if !self.attached_collapsed {
            let pad = cx.entity().downgrade();
            window.on_next_frame(move |window, app| {
                let _ = pad.update(app, |view, cx| {
                    if !view.attached_collapsed
                        && view.floating_mount_is_current(mount)
                        && view.attached_title_focus.is_focused(window)
                        && view.current(window, cx)
                    {
                        view.focus_content(window, cx);
                    }
                });
            });
        }
        cx.notify();
    }

    pub(super) fn close_from_floating_frame(
        &mut self,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.close_button_disabled()
            || !self.floating_mount_is_current(mount)
            || !self.root.upgrade().is_some_and(|root| {
                root.read(cx).floating_workspace.is_mounted(
                    floating_workspace::CALCULATION_PAD_WINDOW,
                    mount,
                )
            })
        {
            return;
        }
        if self.attached_collapsed {
            self.attached_collapsed = false;
            self.attached_title_focus.focus(window, cx);
            let pad = cx.entity().downgrade();
            window.on_next_frame(move |window, app| {
                let _ = pad.update(app, |view, cx| {
                    if !view.attached_collapsed && view.attached_title_focus.is_focused(window) {
                        view.close_from_floating_frame(mount, window, cx);
                    }
                });
            });
            cx.notify();
            return;
        }
        let Some(session) = self.session.as_ref() else { return; };
        self.document_command(
            DocumentCommand::Close,
            session.evaluation_basis(),
            session.pending_transition(),
            self.document_revision,
            window,
            cx,
        );
    }

    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if held {
            return false;
        }
        if self.config_menu.is_some() {
            return false;
        }
        if self.escape_handled_frame {
            return true;
        }
        if self.rename.has_active_composition(cx) {
            return false;
        }
        let handled = if self.rename.is_open() {
            self.close_rename(window, cx)
        } else if self.split.cancel_drag().is_some() {
            cx.notify();
            true
        } else if self.document_panel != DocumentPanel::Closed {
            self.document_panel_or_transition_escape(window, cx)
        } else {
            self.document_panel_or_transition_escape(window, cx)
                || self.dismiss_result_context(window, cx)
                || self.close_find(window, cx)
        };
        if handled {
            self.escape_handled_frame = true;
            let weak = cx.entity().downgrade();
            window.on_next_frame(move |_, app| {
                let _ = weak.update(app, |view, _| view.escape_handled_frame = false);
            });
        }
        handled
    }

    pub(super) fn has_escape_state(&self, mount: floating_workspace::MountIdentity) -> bool {
        self.floating_mount_is_current(mount)
            && self.config_menu.is_none()
            && (self.rename.is_open() || self.split.drag.is_some() || self.document_panel != DocumentPanel::Closed
                || self.document_conflict.is_some()
                || self.session.as_ref().is_some_and(|session| session.pending_transition().is_some())
                || self.result_context.is_some()
                || self.find.is_open())
    }
    fn revoke_copy(&mut self) {
        self.inspector.revoke_file_effect();
        if let Some(lease) = &self.copy_lease {
            lease.store(false, Ordering::Release);
        }
    }
    pub(super) fn revoke_inspector_file(&mut self) {
        self.inspector.retire_file();
    }
    pub(super) fn revoke_document(&mut self) {
        if let Some(lease) = &self.document_lease { lease.store(false, Ordering::Release); }
        self.revoke_copy();
        self.format.revoke();
    }

    fn restore_document_loan(
        &mut self,
        loan: DocumentLoanResult,
    ) -> Option<DocumentPresentationReceipt> {
        let DocumentLoanResult {
            receipt,
            session,
            documents,
            result,
            lease,
            was_dirty,
            save_transition,
            close_command,
            save_as_accepted,
            open_accepted,
            recovery,
            recovery_warning,
        } = loan;
        let save_as_completed = save_as_accepted;
        let conflict = retained_document_conflict(&result, session.current_id(), self.document_conflict)
            .or_else(|| {
                (result.is_ok()
                    && session.pending_transition() == Some(calculation_pad::PendingTransition::Close)
                    && self.document_conflict == session.current_id())
                    .then_some(self.document_conflict).flatten()
            });
        let needs_name = matches!(&result, Err(calculation_pad::SessionError::SaveAsRequired));
        let partial_save = save_transition
            && was_dirty
            && result.is_err()
            && !session.is_dirty()
            && session.pending_transition().is_some();
        let close_settled = close_settlement_is_terminal(
            close_command,
            result.is_ok(),
            Some(&session),
        );
        let message = match result {
            Err(error) if partial_save => Some(format!(
                "Saved the current Pad, but could not complete the requested action: {error}"
            )),
            Err(_) if needs_name => Some(
                "Enter a name in Save As, then choose Save Copy to continue.".into(),
            ),
            Err(error) => Some(error.to_string()),
            Ok(()) => None,
        };
        if restore_document_loan(
            &receipt,
            &self.mount,
            self.document_revision,
            &mut self.session,
            session,
        )
        .is_err()
        {
            return None;
        }
        if let Some(recovery) = recovery {
            self.recovery.settle_document_loan(recovery, recovery_warning);
        }
        if let Some(session) = self.session.as_mut() {
            session.advance_automatic();
        }
        self.document_lease = None;
        self.document_conflict = conflict;
        self.document_focus_guard = None;
        self.document_active_guard = None;
        if let Some(documents) = documents {
            self.documents = documents;
        }
        if needs_name {
            self.set_document_panel(DocumentPanel::SaveAs);
        }
        if open_accepted {
            self.set_document_panel(DocumentPanel::Closed);
        }
        if save_as_completed {
            self.set_document_panel(DocumentPanel::Closed);
        }
        self.message = message;
        if close_settled {
            self.split.reset_geometry();
            self.rename.clear_menu();
            self.recovery.note_closed();
            self.open = false;
            self.auto_close_delimiter_gate.set(false);
            self.set_document_panel(DocumentPanel::Closed);
            self.config_menu = None;
            self.result_context = None;
            self.result_menu = None;
            self.result_focus.clear();
            self.owner.retire();
        }
        let host_authority = receipt.host.clone();
        Some(DocumentPresentationReceipt {
            receipt,
            host: self.host,
            lease,
            needs_name,
            close_settled,
            document_revision: self.document_revision,
            document_panel_revision: self.document_panel_revision,
            host_authority,
        })
    }

    fn document_focus_effect_is_current(
        &self,
        presentation: &DocumentPresentationReceipt,
        window: &Window,
        cx: &App,
    ) -> bool {
        if self.host.window_id() != presentation.host.window_id()
            || window.window_handle().window_id() != presentation.host.window_id()
            || !window.is_window_active()
            || self.document_revision != presentation.document_revision
            || presentation.receipt.attempt != presentation.document_revision
            || self.document_panel_revision != presentation.document_panel_revision
            || presentation.needs_name && self.document_panel != DocumentPanel::SaveAs
        {
            return false;
        }
        let authority = &presentation.host_authority;
        if !authority.matches_view(self)
            || !authority.worker_current(&self.visibility, &self.admission)
        {
            return false;
        }
        self.root.upgrade().is_some_and(|root| match (
            authority.presentation,
            authority.host_receipt.as_ref(),
        ) {
            (calculation_pad_host::Presentation::Attached, None) => {
                document_root_focus_is_current(
                    &root.read(cx),
                    presentation.host,
                    authority.native,
                    authority.visibility_revision,
                )
            }
            (calculation_pad_host::Presentation::Popout, Some(receipt)) => root
                .read(cx)
                .calculation_pad_native_host_is_current(receipt, authority.host, authority.native),
            _ => false,
        })
    }

    fn document_command(&mut self, command: DocumentCommand, expected: Option<EvaluationBasis>, expected_pending: Option<calculation_pad::PendingTransition>, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if document_surface_with_conflict(self.document_panel, expected_pending, self.document_conflict) == DocumentSurface::Conflict
            && !matches!(&command, DocumentCommand::Close)
            && !matches!(&command, DocumentCommand::Open(id) if Some(*id) == self.document_conflict)
        {
            return;
        }
        if self.document_commands_busy() || (matches!(command, DocumentCommand::Close) && self.format.dirty() && !self.format.uncertain) || !self.current(window, cx)
            || self.document_panel != DocumentPanel::Closed
                && matches!(command, DocumentCommand::New | DocumentCommand::Save | DocumentCommand::Close)
            || !document_receipt_current(self.session.as_ref(), expected, expected_pending, self.document_revision, revision) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let Some(host_authority) = self.host_authority_receipt() else { return; };
        self.body_reveal = None;
        let returning_from_document = expected_pending.is_some() || self.document_panel != DocumentPanel::Closed;
        if matches!(command, DocumentCommand::New | DocumentCommand::Open(_) | DocumentCommand::Close | DocumentCommand::Resolve(_)) {
            self.auto_close_delimiter_gate.set(false);
            self.reset_find(window, cx);
            self.result_context = None;
            self.result_menu = None;
            self.result_focus.clear();
        }
        // The decision and document panels replace the source editor. Keep a
        // rendered focus owner throughout the loan, including a pending Close.
        let use_host_focus = document_loan_uses_host_focus(
            &command, document_surface_with_conflict(self.document_panel, expected_pending, self.document_conflict),
        );
        let loan_focus = if use_host_focus { self.focus.clone() } else { self.editor.focus_handle(cx) };
        loan_focus.focus(window, cx);
        let Some(mut session) = self.session.take() else { return; };
        self.source_caret = SourceCaretState::default();
        let mut recovery = self.recovery.document_loan(&session, &command);
        let was_dirty = session.is_dirty();
        self.document_revision = self.document_revision.wrapping_add(1);
        let attempt = self.document_revision;
        self.revoke_copy();
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.document_focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| blur.store(false, Ordering::Release)));
        let active = lease.clone();
        self.document_active_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { active.store(false, Ordering::Release); }
        }));
        self.document_lease = Some(lease.clone());
        let worker_lease = lease.clone();
        let close_command = close_command_may_retire(&command);
        let save_transition = expected_pending.is_some() && matches!(command, DocumentCommand::SaveAs(_) | DocumentCommand::Resolve(calculation_pad::TransitionDecision::Save));
        let mount = self.mount.clone();
        let receipt = DocumentLoanReceipt {
            mount: mount.clone(),
            attempt,
            host: host_authority.clone(),
        };
        let worker_mount = mount.clone();
        let admission = self.admission.clone();
        let visibility = self.visibility.clone();
        let worker_host_authority = host_authority.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && !admission.is_fenced()
                && worker_lease.load(Ordering::Acquire)
                && worker_host_authority.worker_current(&visibility, &admission);
            let mut documents = None;
            let mut open_accepted = false;
            let mut save_as_accepted = false;
            let result = (|| {
                if !current() {
                    return Err(calculation_pad::SessionError::Store(calculation_pad::PadStoreError::Revoked));
                }
                if let Some(work) = recovery.as_mut() && work.before(&mut session, &current)? {
                    return Ok(());
                }
                match command {
                    DocumentCommand::List => session.list_saved_documents().and_then(|list| {
                        if !current() { return Err(calculation_pad::SessionError::Store(calculation_pad::PadStoreError::Revoked)); }
                        documents = Some(list); Ok(())
                    }),
                    DocumentCommand::New => session.request_new_if(&current).map(|_| ()),
                    DocumentCommand::Open(id) => session.request_open_if(id, &current).map(|outcome| {
                        open_accepted = matches!(
                            outcome,
                            calculation_pad::TransitionOutcome::Applied
                                | calculation_pad::TransitionOutcome::DecisionRequired
                        );
                    }),
                    DocumentCommand::Save => session.save_if(&current),
                    DocumentCommand::SaveAs(name) => session.save_as_if(&name, &current).and_then(|_| {
                        save_as_accepted = true;
                        if current() {
                            let refreshed = session.list_saved_documents();
                            if current() {
                                documents = refreshed.ok();
                            }
                        }
                        if session.pending_transition().is_some() {
                            session.resolve_pending_if(calculation_pad::TransitionDecision::Save, &current).map(|_| ())
                        } else { Ok(()) }
                    }),
                    DocumentCommand::Close => session.request_close_if(&current).map(|_| ()),
                    DocumentCommand::Resolve(decision) => session.resolve_pending_if(decision, &current).map(|_| ()),
                }
            })();
            let recovery_warning = recovery.as_mut().and_then(|work| {
                if result.is_ok() {
                    work.after(&session).err().map(|error| error.to_string())
                } else {
                    work.rollback_discard().err().map(|error| error.to_string())
                }
            });
            (session, documents, result, open_accepted, save_as_accepted, permit, recovery, recovery_warning)
        });
        let root = self.root.clone();
        let entity_id = cx.entity_id();
        cx.spawn(async move |weak, cx| {
            let (session, documents, result, open_accepted, save_as_accepted, _permit, recovery, recovery_warning) = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let loan = DocumentLoanResult {
                receipt: receipt.clone(),
                session,
                documents,
                result,
                lease: lease.clone(),
                was_dirty,
                save_transition,
                close_command,
                save_as_accepted,
                open_accepted,
                recovery,
                recovery_warning,
            };
            let Some(presentation) = view.update(cx, |view, cx| {
                let presentation = view.restore_document_loan(loan)?;
                view.reconcile_reference(cx);
                Some(presentation)
            }) else {
                return;
            };
            let pad_was_focused = root
                .update(cx, |root, cx| {
                    let exact_pad = root.calculation_pad_view.as_ref().is_some_and(|current| {
                        current.entity_id() == entity_id && {
                            let current = current.read(cx);
                            presentation.receipt.matches_settled_view(
                                &current.mount,
                                current.document_revision,
                                current.session.is_some(),
                                !presentation.close_settled,
                            ) && current.open == !presentation.close_settled
                        }
                    });
                    if !exact_pad {
                        return false;
                    }
                    let pad_was_focused = root.floating_workspace.focused_window()
                        == Some(floating_workspace::CALCULATION_PAD_WINDOW);
                    if presentation.close_settled {
                        root.floating_workspace.retire(
                            floating_workspace::CALCULATION_PAD_WINDOW,
                        );
                    }
                    let blocks_close = root.calculation_pad_view.as_ref()
                        .is_some_and(|view| view.read(cx).blocks_close());
                    if !blocks_close && root.restart_status.as_deref() == Some(WAIT) {
                        root.restart_status = None;
                    }
                    cx.notify();
                    pad_was_focused
                })
                .unwrap_or(false);
            let _ = update_kit_window_content(
                presentation.host,
                &view,
                cx,
                |view, window, cx| {
                    let expected_open = !presentation.close_settled;
                    if !presentation
                        .receipt
                        .matches_settled_view(
                            &view.mount,
                            view.document_revision,
                            view.session.is_some(),
                            expected_open,
                        )
                        || view.open != expected_open
                        || view.host.window_id() != presentation.host.window_id()
                        || window.window_handle().window_id() != presentation.host.window_id()
                    {
                        return;
                    }
                    if presentation.close_settled {
                        view.reset_find(window, cx);
                        if presentation.host_authority.presentation
                            == calculation_pad_host::Presentation::Popout
                            && let Some(host_receipt) = presentation.host_authority.host_receipt.clone()
                        {
                            let root = view.root.clone();
                            let editor_id = cx.entity_id();
                            let native = presentation.host_authority.native;
                            window.defer(cx, move |window, app| {
                                let exact = root
                                    .update(app, |root, cx| {
                                        root.calculation_pad_native_host_is_exact(
                                            &host_receipt,
                                            window.window_handle().window_id(),
                                            native,
                                        ) && root.calculation_pad_view.as_ref().is_some_and(|current| {
                                            current.entity_id() == editor_id
                                                && !current.read(cx).open
                                                && current.read(cx).native_host_receipt().as_ref().is_some_and(|receipt| {
                                                    calculation_pad_host::host_receipt_matches_exact(
                                                        &host_receipt,
                                                        receipt,
                                                    )
                                                })
                                        })
                                    })
                                    .unwrap_or(false);
                                if exact {
                                    window.remove_window();
                                }
                            });
                        }
                    } else {
                        view.set_editor_from_session(window, cx);
                        if presentation.lease.load(Ordering::Acquire)
                            && view.document_focus_effect_is_current(&presentation, window, cx)
                            && view.current(window, cx)
                            && !window.has_active_prompt()
                            && loan_focus.is_focused(window)
                        {
                            let pending = view.session.as_ref().and_then(|s| s.pending_transition());
                            if document_surface_with_conflict(view.document_panel, pending, view.document_conflict) != DocumentSurface::Source {
                                view.focus_content(window, cx);
                            } else if returning_from_document || use_host_focus {
                                view.editor.focus_handle(cx).focus(window, cx);
                                view.request_body_reveal(BodySection::Source, window, cx);
                            }
                        }
                    }
                    cx.notify();
                },
            );
            if presentation.close_settled && pad_was_focused
                && presentation.host_authority.presentation == calculation_pad_host::Presentation::Attached
                && let Some(root) = root.upgrade()
            {
                // Focusing the next floating utility may itself inspect the Pad.
                // Release the Pad update before asking the root to restore focus.
                let _ = update_kit_window_content(presentation.host, &root, cx, |root, window, cx| {
                    let authority = &presentation.host_authority;
                    if !presentation.lease.load(Ordering::Acquire)
                        || root.restart_admission.is_fenced()
                        || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
                        || !root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                        || window.window_handle().window_id() != authority.host
                        || checked_native_window(window).ok().flatten() != Some(authority.native)
                        || !document_root_focus_is_current(root, presentation.host, authority.native, authority.visibility_revision)
                        || !root.calculation_pad_view.as_ref().is_some_and(|current| {
                            if current.entity_id() != entity_id { return false; }
                            let pad = current.read(cx);
                            pad.presentation == authority.presentation && pad.host.window_id() == authority.host
                                && pad.native == Some(authority.native) && !pad.transition_pending
                                && presentation.receipt.permits_attached_close_return(
                                    &pad.mount, pad.document_revision, pad.session.is_some(), pad.open)
                                && pad.owns_floating_focus(window, cx)
                        })
                    {
                        return;
                    }
                    root.focus_focused_floating_window(window, cx);
                });
            }
        }).detach();
        cx.notify();
    }

    fn document_commands_busy(&self) -> bool {
        self.recovery.busy() || self.rename.is_open() || self.pending_copy || self.split.saving()
            || self.format.busy || self.format.document_usage.busy || self.format.parameter_hints.busy
            || self.format.completion.loading || self.format.completion.busy
            || self.format.auto_close_delimiters.loading || self.format.auto_close_delimiters.busy
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && !self.transition_pending
            && !self.admission.is_fenced()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.host_authority_receipt().is_some_and(|authority| {
                self.host_authority_is_current(&authority, window, cx)
            })
    }

    fn prepare_completion_receipt(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<CompletionListReceipt> {
        if self.rename.is_open() || !self.format.completion.baseline.as_ref().is_some_and(|snapshot| snapshot.display.enabled)
            || self.format.completion.loading
            || self.format.completion.busy
            || self.format.completion.uncertain
            || self.format.completion.conflicted
            || self.pending_copy
            || self.document_lease.is_some()
            || self.transition_pending
            || self.document_panel != DocumentPanel::Closed
            || self.find.is_open()
            || self.config_menu.is_some()
            || self.result_menu.is_some()
            || self.result_context.is_some()
            || self.presentation == calculation_pad_host::Presentation::Attached
                && self.attached_collapsed
            || !self.current(window, cx)
            || !self.editor.focus_handle(cx).is_focused(window)
            || self.editor.read(cx).has_active_composition()
        {
            return None;
        }

        let session = self.session.as_ref()?;
        if session.pending_transition().is_some() {
            return None;
        }
        let incarnation = session.document_incarnation()?;
        let source_revision = session.revision()?;
        if self.completion_suppressed_revision == Some((incarnation, source_revision)) {
            return None;
        }
        self.completion_suppressed_revision = None;
        let source = session.source()?.to_owned();
        let editor = self.editor.read(cx);
        if editor.value().as_str() != source {
            return None;
        }
        let selection = editor.selected_range();
        let reversed = editor.is_selection_reversed();
        let caret = if reversed { selection.start } else { selection.end };
        if self.completion_dismissed.as_ref().is_some_and(|dismissed| {
            !dismissed.matches_editor_context(
                incarnation,
                source_revision,
                &source,
                caret,
                &selection,
                reversed,
            )
        }) {
            self.completion_dismissed = None;
        }
        let candidates = calculation_pad::completion_suggestions(&source, caret);
        if candidates.is_empty() {
            return None;
        }
        let host = self.host_authority_receipt()?;
        if !host.matches_view(self) || !self.host_authority_is_current(&host, window, cx) {
            return None;
        }
        let receipt = CompletionListReceipt {
            mount: self.mount.clone(),
            host,
            presentation_epoch: self.presentation_epoch,
            document_revision: self.document_revision,
            incarnation,
            source_revision,
            source,
            caret,
            selection,
            reversed,
            preference_revision: self.format.completion.revision,
            candidates,
        };
        if self.completion_dismissed.as_ref().is_some_and(|dismissed| dismissed.matches(&receipt)) {
            return None;
        }
        let same_context = self.completion_receipt.as_ref()
            .is_some_and(|current| current.same_editor_context(&receipt));
        if !same_context {
            self.completion_selected = 0;
            self.completion_scroll.scroll_to_top_of_item(0);
        } else {
            self.completion_selected = self.completion_selected.min(receipt.candidates.len() - 1);
        }
        Some(receipt)
    }

    fn set_completion_receipt(
        &mut self,
        receipt: Option<CompletionListReceipt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.completion_receipt = receipt;
        if self.completion_receipt.is_none() {
            self.completion_keys = None;
            self.completion_keys_host = None;
            return;
        }
        let host = window.window_handle().window_id();
        if self.completion_keys.is_some() && self.completion_keys_host == Some(host) {
            return;
        }
        self.completion_keys = None;
        self.completion_keys_host = Some(host);
        let weak = cx.entity().downgrade();
        self.completion_keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.modifiers != Modifiers::default() {
                return;
            }
            let handled = weak
                .update(cx, |view, cx| {
                    view.handle_completion_keystroke(event.keystroke.key.as_str(), window, cx)
                })
                .unwrap_or(false);
            if handled {
                window.prevent_default();
                cx.stop_propagation();
            }
        }));
    }

    fn completion_receipt_is_current(
        &self,
        receipt: &CompletionListReceipt,
        require_editor_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let displayed_receipt_is_current = self.completion_receipt.as_ref()
            .is_some_and(|current| current.same_editor_context(receipt));
        if !displayed_receipt_is_current
            || !receipt.mount.is_current()
            || !receipt.mount.matches(&self.mount)
            || !receipt.host.matches_view(self)
            || self.presentation_epoch != receipt.presentation_epoch
            || self.document_revision != receipt.document_revision
            || self.format.completion.revision != receipt.preference_revision
            || !self.format.completion.baseline.as_ref().is_some_and(|snapshot| snapshot.display.enabled)
            || self.format.completion.loading
            || self.format.completion.busy
            || self.format.completion.uncertain
            || self.format.completion.conflicted
            || self.pending_copy
            || self.document_lease.is_some()
            || self.transition_pending
            || self.document_panel != DocumentPanel::Closed
            || self.find.is_open()
            || self.config_menu.is_some()
            || self.result_menu.is_some()
            || self.result_context.is_some()
            || self.session.as_ref().is_none_or(|session| {
                session.pending_transition().is_some()
                    || session.document_incarnation() != Some(receipt.incarnation)
                    || session.revision() != Some(receipt.source_revision)
                    || session.source() != Some(receipt.source.as_str())
            })
            || !self.current(window, cx)
            || !receipt.host.matches_view(self)
            || !self.host_authority_is_current(&receipt.host, window, cx)
            || self.editor.read(cx).value().as_str() != receipt.source
            || self.editor.read(cx).selected_range() != receipt.selection
            || self.editor.read(cx).is_selection_reversed() != receipt.reversed
            || self.editor.read(cx).has_active_composition()
            || require_editor_focus && !self.editor.focus_handle(cx).is_focused(window)
        {
            return false;
        }
        calculation_pad::completion_suggestions(&receipt.source, receipt.caret) == receipt.candidates
    }

    fn handle_completion_keystroke(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key, "up" | "down" | "tab" | "enter" | "escape") {
            return false;
        }
        let Some(receipt) = self.completion_receipt.clone() else {
            return false;
        };
        if !self.completion_receipt_is_current(&receipt, true, window, cx) {
            return false;
        }
        match key {
            "escape" => {
                self.completion_dismissed = Some(CompletionDismissal {
                    incarnation: receipt.incarnation,
                    source_revision: receipt.source_revision,
                    source: receipt.source,
                    caret: receipt.caret,
                    selection: receipt.selection,
                    reversed: receipt.reversed,
                });
                self.completion_receipt = None;
                cx.notify();
                true
            }
            "up" | "down" => {
                let length = receipt.candidates.len();
                if length == 0 {
                    return false;
                }
                self.completion_selected = if key == "up" {
                    if self.completion_selected == 0 { length - 1 } else { self.completion_selected - 1 }
                } else {
                    (self.completion_selected + 1) % length
                };
                self.completion_scroll.scroll_to_item(
                    self.completion_selected,
                );
                cx.notify();
                true
            }
            "tab" | "enter" => {
                let selected = self.completion_selected.min(receipt.candidates.len().saturating_sub(1));
                self.apply_completion(&receipt, selected, window, cx)
            }
            _ => false,
        }
    }

    fn apply_completion(
        &mut self,
        receipt: &CompletionListReceipt,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.completion_receipt_is_current(receipt, false, window, cx) {
            return false;
        }
        let Some(candidate) = receipt.candidates.get(index) else {
            return false;
        };
        let Some((range, caret)) = completion_edit_target(candidate, &receipt.selection) else {
            return false;
        };
        let mut next_source = receipt.source.clone();
        if range.start > range.end || range.end > next_source.len()
            || !next_source.is_char_boundary(range.start)
            || !next_source.is_char_boundary(range.end)
            || !candidate.insertion.is_char_boundary(caret.saturating_sub(range.start))
        {
            return false;
        }
        next_source.replace_range(range.clone(), &candidate.insertion);
        if !next_source.is_char_boundary(caret) {
            return false;
        }
        if next_source == receipt.source {
            self.editor.update(cx, |editor, cx| {
                editor.set_selected_range(caret..caret, cx);
            });
            self.completion_dismissed = Some(CompletionDismissal {
                incarnation: receipt.incarnation,
                source_revision: receipt.source_revision,
                source: next_source,
                caret,
                selection: caret..caret,
                reversed: false,
            });
            self.completion_receipt = None;
            self.editor.focus_handle(cx).focus(window, cx);
            self.publish_source_caret(cx);
            cx.notify();
            return true;
        }
        let edit_history = self.completion_edit_history.clone();
        let applied = self.editor.update(cx, |editor, cx| {
            editor.replace_tagged_range_at_caret(
                range,
                &candidate.insertion,
                caret,
                &edit_history,
                window,
                cx,
            )
        });
        if !applied {
            return false;
        }
        let source_revision = self.session.as_ref()
            .filter(|session| session.source() == Some(next_source.as_str()))
            .and_then(|session| session.revision())
            .unwrap_or_else(|| receipt.source_revision.saturating_add(1));
        self.completion_dismissed = Some(CompletionDismissal {
            incarnation: receipt.incarnation,
            source_revision,
            source: next_source,
            caret,
            selection: caret..caret,
            reversed: false,
        });
        self.completion_receipt = None;
        self.editor.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn set_document_panel(&mut self, panel: DocumentPanel) {
        if self.document_panel != panel {
            if panel != DocumentPanel::Closed {
                self.auto_close_delimiter_gate.set(false);
            }
            self.document_panel = panel;
            self.document_panel_revision = self.document_panel_revision.wrapping_add(1).max(1);
        }
    }

    fn document_panel_receipt(&self) -> Option<DocumentPanelReceipt> {
        if self.document_panel == DocumentPanel::Closed
            && (self.document_conflict.is_none()
                || self.session.as_ref()?.pending_transition().is_some())
        {
            return None;
        }
        Some(DocumentPanelReceipt {
            mount: self.mount.clone(),
            host: self.host_authority_receipt()?,
            presentation_epoch: self.presentation_epoch,
            panel: self.document_panel,
            serial: self.document_panel_revision,
            document_revision: self.document_revision,
            basis: self.session.as_ref().and_then(|session| session.evaluation_basis()),
            options: self.session.as_ref().and_then(|session| session.document_options()),
            pending: self.session.as_ref().and_then(|session| session.pending_transition()),
            conflict: self.document_conflict,
        })
    }

    fn document_transition_receipt(&self) -> Option<DocumentPanelReceipt> {
        let pending = self.session.as_ref()?.pending_transition()?;
        Some(DocumentPanelReceipt {
            mount: self.mount.clone(),
            host: self.host_authority_receipt()?,
            presentation_epoch: self.presentation_epoch,
            panel: DocumentPanel::Closed,
            serial: self.document_panel_revision,
            document_revision: self.document_revision,
            basis: self.session.as_ref().and_then(|session| session.evaluation_basis()),
            options: self.session.as_ref().and_then(|session| session.document_options()),
            pending: Some(pending),
            conflict: self.document_conflict,
        })
    }

    fn document_panel_receipt_is_current(
        &self,
        receipt: &DocumentPanelReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.document_panel == receipt.panel
            && self.document_panel_revision == receipt.serial
            && self.document_revision == receipt.document_revision
            && self.presentation_epoch == receipt.presentation_epoch
            && self.session.as_ref().and_then(|session| session.evaluation_basis())
                == receipt.basis
            && self.session.as_ref().and_then(|session| session.document_options())
                == receipt.options
            && self.session.as_ref().and_then(|session| session.pending_transition())
                == receipt.pending
            && self.document_conflict == receipt.conflict
            && self.mount.is_current()
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && receipt.host.matches_view(self)
            && self.current(window, cx)
            && self.host_authority_is_current(&receipt.host, window, cx)
    }

    fn dismiss_document_panel(
        &mut self,
        receipt: &DocumentPanelReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.document_lease.is_some()
            || !self.document_panel_receipt_is_current(receipt, window, cx)
        {
            return false;
        }

        let transition_is_revealed = receipt.panel == DocumentPanel::SaveAs
            && receipt.pending.is_some();
        let original_focus = window.focused(cx);
        let save_name_focus = self.save_name.focus_handle(cx);
        if transition_is_revealed
            && !original_focus.as_ref().is_some_and(|focus| {
                focus == &save_name_focus || self.focus.contains(focus, window)
            })
        {
            return false;
        }

        if transition_is_revealed
            && self.message.as_deref()
                == Some("Enter a name in Save As, then choose Save Copy to continue.")
        {
            self.message = None;
        }

        self.set_document_panel(DocumentPanel::Closed);
        self.result_context = None;
        self.result_menu = None;
        if transition_is_revealed {
            let mount = receipt.mount.clone();
            let host = receipt.host.clone();
            let presentation_epoch = receipt.presentation_epoch;
            let document_revision = receipt.document_revision;
            let panel_revision = self.document_panel_revision;
            let pending = receipt.pending;
            let weak = cx.entity().downgrade();
            window.on_next_frame(move |window, app| {
                let _ = weak.update(app, |view, cx| {
                    if !mount.is_current()
                        || !mount.matches(&view.mount)
                        || !view.open
                        || view.presentation_epoch != presentation_epoch
                        || view.document_revision != document_revision
                        || view.document_panel != DocumentPanel::Closed
                        || view.document_panel_revision != panel_revision
                        || view.session.as_ref().and_then(|session| session.pending_transition()) != pending
                        || !host.matches_view(view)
                        || view.host.window_id() != host.host
                        || !view.current(window, cx)
                        || window.has_active_prompt()
                        || !view.host_authority_is_current(&host, window, cx)
                        || !window.focused(cx).is_none_or(|focus| {
                            original_focus.as_ref().is_some_and(|original| *original == focus)
                                || focus == save_name_focus
                        })
                    {
                        return;
                    }
                    view.focus_content(window, cx);
                });
            });
        } else if document_surface_with_conflict(
            self.document_panel,
            self.session.as_ref().and_then(|session| session.pending_transition()),
            self.document_conflict,
        ) == DocumentSurface::Conflict {
            self.focus_content(window, cx);
        } else {
            self.request_body_reveal(BodySection::Source, window, cx);
        }
        cx.notify();
        true
    }

    fn dismiss_document_conflict(
        &mut self,
        receipt: &DocumentPanelReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if receipt.panel != DocumentPanel::Closed || receipt.pending.is_some()
            || receipt.conflict.is_none() || self.document_lease.is_some()
            || !self.document_panel_receipt_is_current(receipt, window, cx)
        {
            return false;
        }
        self.document_conflict = None;
        self.message = None;
        self.document_panel_revision = self.document_panel_revision.wrapping_add(1).max(1);
        self.focus_content(window, cx);
        cx.notify();
        true
    }

    fn document_panel_or_transition_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.config_menu.is_some() || !self.pad_child_focus_is_current(window, cx) {
            return false;
        }
        if self.document_panel != DocumentPanel::Closed {
            let Some(receipt) = self.document_panel_receipt() else {
                return false;
            };
            return self.dismiss_document_panel(&receipt, window, cx);
        }
        if self.document_conflict.is_some()
            && self.session.as_ref().is_some_and(|session| session.pending_transition().is_none())
        {
            let Some(receipt) = self.document_panel_receipt() else { return false; };
            return self.dismiss_document_conflict(&receipt, window, cx);
        }
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let Some(pending) = session.pending_transition() else {
            return false;
        };
        let basis = session.evaluation_basis();
        self.document_command(
            DocumentCommand::Resolve(calculation_pad::TransitionDecision::Cancel),
            basis,
            Some(pending),
            self.document_revision,
            window,
            cx,
        );
        true
    }

    fn pad_child_focus_is_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus.contains_focused(window, cx)
            || self.save_name.focus_handle(cx).is_focused(window)
            || self.document_decision_focus.iter().any(|focus| focus.is_focused(window))
    }

    fn parent_actions_available(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.recovery.busy() && !self.rename.is_open() && self.document_panel == DocumentPanel::Closed
            && self.document_conflict.is_none()
            && self.session.as_ref().is_some_and(|session| session.pending_transition().is_none())
            && self.config_menu.is_none()
            && self.result_menu.is_none()
            && self.current(window, cx)
    }

    fn navigation_current(&self, basis: EvaluationBasis, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.current(window, cx) { return false; }
        let editor = self.editor.read(cx);
        navigation_source_is_current(self.session.as_ref(), basis, editor.value().as_str(), editor.has_active_composition())
    }
    fn displayed_evaluation_has_line(&self, basis: EvaluationBasis, line: LineId) -> bool {
        self.session
            .as_ref()
            .and_then(|session| session.displayed_evaluation())
            .is_some_and(|evaluation| {
                evaluation.basis == basis && evaluation.lines.iter().any(|row| row.id == line)
            })
    }
    pub(super) fn reveal_goto_source(
        &self,
        basis: EvaluationBasis,
        mount: utility_mount::MountReceipt,
        visibility_revision: u64,
        epoch: u64,
        require_painted: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal_source(
            SourceRevealReceipt::GoTo {
                basis,
                mount,
                visibility_revision,
                epoch,
                require_painted,
            },
            window,
            cx,
        );
    }
    fn reveal_source(
        &self,
        receipt: SourceRevealReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mount, revision) = match &receipt {
            SourceRevealReceipt::GoTo {
                mount,
                visibility_revision,
                ..
            }
            | SourceRevealReceipt::Result {
                mount,
                visibility_revision,
                ..
            } => (mount.clone(), *visibility_revision),
        };
        let Some(authority) = self.host_authority_receipt() else { return; };
        let root = self.root.clone();
        let entity = cx.entity_id();
        let view = cx.entity().downgrade();
        let floating_mount = self.floating_mount_identity();
        let host = window.window_handle().window_id();
        let Some(focused) = window.focused(cx) else { return; };
        window.defer(cx, move |window, cx| {
            let Some(root_entity) = root.upgrade() else { return; };
            let root_is_current = {
                let root = root_entity.read(cx);
                root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                    && authority.host == host
                    && root.calculation_pad_view.as_ref().is_some_and(|view| {
                        view.entity_id() == entity
                    })
                    && match authority.presentation {
                        calculation_pad_host::Presentation::Attached =>
                            root.root_window.is_some_and(|root| root.window_id() == host)
                                && root.floating_workspace_host_is_current()
                                && root.floating_workspace.is_mounted(floating_workspace::CALCULATION_PAD_WINDOW, floating_mount),
                        calculation_pad_host::Presentation::Popout => authority.host_receipt.as_ref().is_some_and(|receipt| {
                            root.calculation_pad_native_host.current(receipt, host).is_some_and(|native| native.native == authority.native)
                        }),
                    }
            };
            if !root_is_current || !mount.is_current() || !window.is_window_active()
                || !focused.is_focused(window)
            {
                return;
            }
            let source_revealed = view.update(cx, |view, cx| {
                let composing = view.editor.update(cx, |editor, cx| {
                    editor.marked_text_range(window, cx).is_some()
                });
                let editor_value = view.editor.read(cx).value();
                let editor = editor_value.as_str();
                let source_receipt_current = match &receipt {
                    SourceRevealReceipt::GoTo {
                        basis,
                        mount,
                        visibility_revision,
                        epoch,
                        require_painted,
                    } => {
                        navigation_source_is_current(
                            view.session.as_ref(),
                            *basis,
                            editor,
                            composing,
                        ) && view.find.goto_reveal_receipt_current(
                            *basis,
                            mount,
                            *visibility_revision,
                            *epoch,
                            *require_painted,
                        )
                    }
                    SourceRevealReceipt::Result {
                        basis,
                        line,
                        serial,
                        ..
                    } => {
                        source_reveal_receipt_current(
                            view.session.as_ref(),
                            *basis,
                            *line,
                            editor,
                            composing,
                            view.result_context_serial,
                            *serial,
                        ) && view.displayed_evaluation_has_line(*basis, *line)
                    }
                };
                view.open
                    && view.mount.matches(&mount)
                    && view.floating_mount_identity() == floating_mount
                    && view.visibility.request_revision.load(Ordering::Acquire) == revision
                    && view.current(window, cx)
                    && view.host_authority_is_current(&authority, window, cx)
                    && source_receipt_current
                    && focused.is_focused(window)
                    && window.is_window_active()
                    && {
                        view.reveal_source_in_host_body();
                        true
                    }
            }).unwrap_or(false);
            if !source_revealed {
                return;
            }
            if authority.presentation != calculation_pad_host::Presentation::Attached { return; }
            let _ = root_entity.update(cx, |root, cx| {
                if root.root_visibility.request_revision.load(Ordering::Acquire) == revision
                    && root.root_window.is_some_and(|root| root.window_id() == host)
                    && root.floating_workspace.is_mounted(
                        floating_workspace::CALCULATION_PAD_WINDOW,
                        floating_mount,
                    )
                {
                    root.raise_calculation_pad_window(host, floating_mount, window, cx);
                }
            });
        });
    }

    fn config_menu_host_is_current(
        &self,
        receipt: &ConfigMenuReceipt,
        window: &Window,
    ) -> bool {
        self.open
            && !self.transition_pending
            && !self.attached_collapsed
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && self.mount.is_current()
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && receipt.host.matches_view(self)
            && receipt.presentation_epoch == self.presentation_epoch
    }

    fn config_menu_receipt_matches(
        &self,
        receipt: &ConfigMenuReceipt,
        window: &Window,
    ) -> bool {
        self.config_menu_host_is_current(receipt, window)
            && !self.admission.is_fenced()
            && !self.pending_copy
            && receipt.document_revision == self.document_revision
            && self.session.as_ref().and_then(|session| session.evaluation_basis()) == receipt.basis
            && self.session.as_ref().and_then(|session| session.pending_transition()) == receipt.pending
            && self.session.as_ref().and_then(|session| session.document_options()) == receipt.options
            && receipt.format_revision_guard.get() == self.format.revision
            && self.format.completion.revision == receipt.completion_revision
            && self.format.completion.display() == receipt.completion
            && self.format.auto_close_delimiters.revision
                == receipt.auto_close_delimiters_revision
            && self.format.auto_close_delimiters.display() == receipt.auto_close_delimiters
            && self.document_panel == DocumentPanel::Closed
    }

    fn config_menu_action_is_current(
        &self,
        receipt: &ConfigMenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.config_menu_serial == receipt.serial
            && self.config_focus.is_focused(window)
            && self.config_menu_receipt_matches(receipt, window)
            && self.current(window, cx)
            && !self.format.busy
            && !self.format.document_usage.busy
            && !self.format.parameter_hints.busy
            && !self.format.completion.busy
            && !self.format.auto_close_delimiters.busy
            && self.host_authority_is_current(&receipt.host, window, cx)
    }

    fn set_config_document_options(
        &mut self,
        receipt: &ConfigMenuReceipt,
        options: DocumentOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.config_menu_action_is_current(receipt, window, cx) {
            return;
        }
        let Some(_permit) = self.admission.admit() else {
            return;
        };
        if !self.config_menu_action_is_current(receipt, window, cx) {
            return;
        }
        self.revoke_copy();
        let Some(session) = self.session.as_mut() else {
            return;
        };
        match session.set_document_options(options) {
            Ok(_) => {
                session.advance_automatic();
                self.message = None;
            }
            Err(error) => self.message = Some(error.to_string()),
        }
        cx.notify();
    }

    fn dispatch_config_action(
        &mut self,
        action: ConfigMenuAction,
        receipt: &ConfigMenuReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.split.saving() || !self.config_menu_action_is_current(receipt, window, cx) {
            return;
        }
        match action {
            ConfigMenuAction::RememberSource(desired) => self.save_recovery_preference(receipt, desired, window, cx),
            ConfigMenuAction::Examples => self.open_reference(window, cx),
            ConfigMenuAction::Compare => self.open_comparison(window, cx),
            ConfigMenuAction::Inspector => self.open_inspector(None, window, cx),
            ConfigMenuAction::Dependencies => self.open_dependencies(window, cx),
            ConfigMenuAction::Sensitivity => self.open_sensitivity(window, cx),
            ConfigMenuAction::Charts => self.open_charts(window, cx),
            ConfigMenuAction::CopyAll => {
                if let Some(basis) = receipt.basis {
                    self.copy(CopyTarget::CanonicalAll, basis, window, cx);
                }
            }
            ConfigMenuAction::ChangePresentation => {
                let target = match self.presentation {
                    calculation_pad_host::Presentation::Attached => calculation_pad_host::Presentation::Popout,
                    calculation_pad_host::Presentation::Popout => calculation_pad_host::Presentation::Attached,
                };
                self.editor.focus_handle(cx).focus(window, cx);
                self.request_transition(target, window, cx);
            }
            ConfigMenuAction::New => self.document_command(
                DocumentCommand::New,
                receipt.basis,
                receipt.pending,
                receipt.document_revision,
                window,
                cx,
            ),
            ConfigMenuAction::Open => {
                self.set_document_panel(DocumentPanel::Chooser);
                self.result_context = None;
                self.result_menu = None;
                self.document_command(
                    DocumentCommand::List,
                    receipt.basis,
                    receipt.pending,
                    receipt.document_revision,
                    window,
                    cx,
                );
            }
            ConfigMenuAction::Save => self.document_command(
                DocumentCommand::Save,
                receipt.basis,
                receipt.pending,
                receipt.document_revision,
                window,
                cx,
            ),
            ConfigMenuAction::SaveAs => {
                self.set_document_panel(DocumentPanel::SaveAs);
                self.result_context = None;
                self.result_menu = None;
                self.focus_content(window, cx);
                cx.notify();
            }
            ConfigMenuAction::Automatic
            | ConfigMenuAction::Manual
            | ConfigMenuAction::Standard
            | ConfigMenuAction::Extended => {
                let Some(mut options) = receipt.options else {
                    return;
                };
                match action {
                    ConfigMenuAction::Automatic => {
                        options.calculation = CalculationPolicy::Automatic;
                    }
                    ConfigMenuAction::Manual => {
                        options.calculation = CalculationPolicy::Manual;
                    }
                    ConfigMenuAction::Standard => {
                        options.profile = DocumentProfile::Standard;
                    }
                    ConfigMenuAction::Extended => {
                        options.profile = DocumentProfile::Extended;
                    }
                    _ => return,
                }
                self.set_config_document_options(receipt, options, window, cx);
            }
            ConfigMenuAction::Format(change) => {
                self.apply_format_menu_change(change, receipt, window, cx);
            }
            ConfigMenuAction::CommitFormat => {
                self.commit_pending_format(receipt, window, cx);
            }
            ConfigMenuAction::LineNumbers(enabled) => {
                let Some(display) = receipt.source_display.as_ref() else {
                    return;
                };
                self.save_source_display(
                    receipt,
                    multi_launcher::settings::CalculationPadSourceDisplay {
                        line_numbers: enabled,
                        word_wrap: display.word_wrap,
                    },
                    window,
                    cx,
                );
            }
            ConfigMenuAction::WordWrap(enabled) => {
                let Some(display) = receipt.source_display.as_ref() else {
                    return;
                };
                self.save_source_display(
                    receipt,
                    multi_launcher::settings::CalculationPadSourceDisplay {
                        line_numbers: display.line_numbers,
                        word_wrap: enabled,
                    },
                    window,
                    cx,
                );
            }
            ConfigMenuAction::DocumentUsage(enabled) => {
                self.save_document_usage(
                    receipt,
                    multi_launcher::settings::CalculationPadDocumentUsage {
                        show_document_usage: enabled,
                    },
                    window,
                    cx,
                );
            }
            ConfigMenuAction::ParameterHints(enabled) => {
                self.save_parameter_hints(
                    receipt,
                    multi_launcher::settings::CalculationPadParameterHints { enabled },
                    window,
                    cx,
                );
            }
            ConfigMenuAction::Completion(enabled) => {
                self.save_completion(
                    receipt,
                    multi_launcher::settings::CalculationPadCompletion { enabled },
                    window,
                    cx,
                );
            }
            ConfigMenuAction::AutoCloseDelimiters(enabled) => {
                self.save_auto_close_delimiters(
                    receipt,
                    multi_launcher::settings::CalculationPadAutoCloseDelimiters { enabled },
                    window,
                    cx,
                );
            }
            ConfigMenuAction::Fold(request) => {
                if receipt.pending.is_none()
                    && self.navigation_current(request.basis, window, cx)
                {
                    let selection = self.editor.read(cx).selected_range();
                    if self
                        .session
                        .as_ref()
                        .is_some_and(|session| self.folds.apply(session, request, selection))
                    {
                        self.project_source_folds(cx);
                        cx.notify();
                    }
                }
            }
            ConfigMenuAction::EditableInputs(visible) => {
                self.editable_inputs.set_visible(visible);
                cx.notify();
            }
            ConfigMenuAction::OutputWatches(visible) => {
                self.watches.set_visible(visible);
                cx.notify();
            }
        }
    }

    fn open_config_menu(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.recovery.busy() || self.rename.is_open() || self.split.saving()
            || self.config_menu.is_some()
            || self.document_panel != DocumentPanel::Closed
            || !self.current(window, cx)
        {
            return false;
        }
        self.rename.clear_menu();
        self.load_source_display_if_missing(cx);
        self.load_document_usage_if_missing(cx);
        self.load_parameter_hints_if_missing(cx);
        self.load_auto_close_delimiters_if_missing(cx);
        let Some(host) = self.host_authority_receipt() else {
            return false;
        };
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        let options = session.document_options();
        let pending = session.pending_transition();
        let basis = session.evaluation_basis();
        let evaluation = session.shared_evaluation();
        let source_display = self.format.source_display();
        let document_usage = self.format.document_usage_display();
        let parameter_hints = self.format.parameter_hints_display();
        let completion = self.format.completion_display();
        let auto_close_delimiters = self.format.auto_close_delimiters.display();
        let number_format_precision = evaluation
            .iter()
            .flat_map(|evaluation| evaluation.lines.iter())
            .filter_map(|row| match &row.outcome {
                LineOutcome::Value(value) => Some(value),
                _ => None,
            })
            .any(calculation_pad::result_format::supports_precision);
        let number_format_percent = evaluation
            .iter()
            .flat_map(|evaluation| evaluation.lines.iter())
            .filter_map(|row| match &row.outcome {
                LineOutcome::Value(value) => Some(value),
                _ => None,
            })
            .any(calculation_pad::result_format::supports_percent);
        let format_draft = self.format.draft;
        if let Some(draft) = format_draft {
            self.format.precision_slider.update(cx, |slider, cx| {
                let value = SliderValue::Single(f32::from(draft.decimal_places));
                if slider.value() != value {
                    slider.set_value(f32::from(draft.decimal_places), window, cx);
                }
            });
        }
        self.config_menu_serial = self.config_menu_serial.wrapping_add(1).max(1);
        let format_revision_guard = Rc::new(Cell::new(self.format.revision));
        let receipt = ConfigMenuReceipt {
            mount: self.mount.clone(),
            host,
            presentation_epoch: self.presentation_epoch,
            document_revision: self.document_revision,
            basis,
            pending,
            options,
            format_revision_guard,
            source_display_revision: self.format.source_display.revision,
            source_display: source_display.clone(),
            document_usage_revision: self.format.document_usage.revision,
            document_usage,
            parameter_hints_revision: self.format.parameter_hints.revision,
            parameter_hints,
            completion_revision: self.format.completion.revision,
            completion,
            auto_close_delimiters_revision: self.format.auto_close_delimiters.revision,
            auto_close_delimiters,
            serial: self.config_menu_serial,
        };
        let enabled = !self.transition_pending
            && pending.is_none()
            && !self.format.busy
            && !self.format.document_usage.busy
            && !self.format.parameter_hints.busy
            && !self.format.completion.busy
            && !self.format.auto_close_delimiters.loading
            && !self.format.auto_close_delimiters.busy
            && !self.pending_copy
            && !self.admission.is_fenced();
        let calculation_enabled = enabled && options.is_some();
        let source_display_enabled = source_display.is_some()
            && !self.format.source_display.loading
            && !self.format.source_display.busy
            && !self.format.parameter_hints.busy
            && !self.format.completion.busy
            && !self.format.auto_close_delimiters.busy
            && !self.format.source_display.uncertain
            && !self.format.source_display.conflicted
            && pending.is_none()
            && !self.transition_pending
            && !self.pending_copy
            && !self.admission.is_fenced();
        let source_display_unavailable = if self.format.source_display.loading {
            "Loading Source display…"
        } else {
            "Source display unavailable"
        };
        let document_usage_enabled = self.format.document_usage.baseline.is_some()
            && !self.format.document_usage.loading
            && !self.format.document_usage.busy
            && !self.format.parameter_hints.busy
            && !self.format.completion.busy
            && !self.format.auto_close_delimiters.busy
            && !self.format.document_usage.uncertain
            && !self.format.document_usage.conflicted;
        let document_usage_status = self.format.document_usage.status.clone();
        let parameter_hints_enabled = self.format.parameter_hints.baseline.is_some()
            && !self.format.parameter_hints.loading
            && !self.format.parameter_hints.busy
            && !self.format.parameter_hints.uncertain
            && !self.format.parameter_hints.conflicted
            && !self.format.auto_close_delimiters.busy
            && pending.is_none()
            && !self.transition_pending
            && !self.pending_copy
            && !self.admission.is_fenced();
        let parameter_hints_status = self.format.parameter_hints.status.clone();
        let parameter_hints_unavailable = parameter_hints_status.clone().unwrap_or_else(|| {
            if self.format.parameter_hints.loading {
                "Loading Parameter hints…".into()
            } else {
                "Parameter hints unavailable".into()
            }
        });
        let completion_enabled = self.format.completion.baseline.is_some()
            && !self.format.completion.loading
            && !self.format.completion.busy
            && !self.format.completion.uncertain
            && !self.format.completion.conflicted
            && !self.format.auto_close_delimiters.busy
            && pending.is_none()
            && !self.transition_pending
            && !self.pending_copy
            && !self.admission.is_fenced();
        let completion_status = self.format.completion.status.clone();
        let completion_unavailable = completion_status.clone().unwrap_or_else(|| {
            if self.format.completion.loading {
                "Loading Completions…".into()
            } else {
                "Completions unavailable".into()
            }
        });
        let auto_close_delimiters_enabled = self.format.auto_close_delimiters.baseline.is_some()
            && !self.format.auto_close_delimiters.loading
            && !self.format.auto_close_delimiters.busy
            && !self.format.auto_close_delimiters.uncertain
            && !self.format.auto_close_delimiters.conflicted
            && pending.is_none()
            && !self.transition_pending
            && !self.pending_copy
            && !self.admission.is_fenced();
        let auto_close_delimiters_status = self.format.auto_close_delimiters.status.clone();
        let auto_close_delimiters_unavailable = auto_close_delimiters_status.clone().unwrap_or_else(|| {
            if self.format.auto_close_delimiters.loading {
                "Loading Auto-close delimiters…".into()
            } else {
                "Auto-close delimiters unavailable".into()
            }
        });
        let fold_items = basis
            .map(|basis| {
                self.folds
                    .rows()
                    .iter()
                    .map(|row| {
                        let collapsed = self.folds.is_collapsed(row.id);
                        (
                            row.label.clone(),
                            folds::FoldRequest { basis, id: row.id, collapsed: !collapsed },
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let output_watches_visible = self.watches.visible();
        let editable_inputs_visible = self.editable_inputs.visible();
        let document_usage_unavailable = document_usage_status.clone().unwrap_or_else(|| {
            if self.format.document_usage.loading {
                "Loading Document usage…".into()
            } else {
                "Document usage unavailable".into()
            }
        });
        let selected = Rc::new(Cell::new(None));
        let precision_gesture = Rc::new(RefCell::new(PrecisionSliderGesture::default()));
        let number_format_focus = Rc::new(RefCell::new(None));
        let config_focus = self.config_focus.clone();
        let selected_in_root = selected.clone();
        let calculation = options;
        let number_format_enabled = enabled
            && format_draft.is_some()
            && !self.format.uncertain
            && !self.format.conflicted;
        let number_format_slider = self.format.precision_slider.clone();
        let precision_focus = self.format.focus[10].clone();
        let number_format_gesture = precision_gesture.clone();
        let number_format_view = cx.entity().downgrade();
        let number_format_serial = receipt.serial;
        let number_format_focus_for_build = number_format_focus.clone();
        let precision_focus_for_build = precision_focus.clone();
        let copy_all_enabled = enabled && !self.pending_copy
            && evaluation.is_some();
        let remember_source = self.recovery.preference();
        let host_action_label = if self.presentation == calculation_pad_host::Presentation::Attached {
            "Pop Out"
        } else {
            "Dock"
        };
        let menu = {
            let menu = jump::ConfigPopup::new(cx, config_focus.clone());
            let document_selected = selected_in_root.clone();
            let calculation_selected = selected_in_root.clone();
            let source_selected = selected_in_root.clone();
            let document = move |label: &'static str, action: ConfigMenuAction| {
                let selected = document_selected.clone();
                PopupMenuItem::new(label).disabled(!enabled).on_click(move |_, _, _| {
                    selected.set(Some(action));
                })
            };
            let calculation_item = move |label: &'static str, action: ConfigMenuAction, checked: bool| {
                let selected = calculation_selected.clone();
                PopupMenuItem::new(label)
                    .checked(checked)
                    .disabled(!calculation_enabled)
                    .on_click(move |_, _, _| selected.set(Some(action)))
            };
            let source_display_item = move |label: &'static str, action: ConfigMenuAction, checked: bool| {
                let selected = source_selected.clone();
                PopupMenuItem::new(label)
                    .checked(checked)
                    .disabled(!source_display_enabled)
                    .on_click(move |_, _, _| selected.set(Some(action)))
            };
            let number_selected = selected_in_root.clone();
            let number_item = move |label: &'static str, action: format::Change, checked: bool, available: bool| {
                let selected = number_selected.clone();
                PopupMenuItem::new(label)
                    .checked(checked)
                    .disabled(!number_format_enabled || !available)
                    .on_click(move |_, _, _| selected.set(Some(ConfigMenuAction::Format(action))))
            };
            let mut menu = menu
                .submenu("Document", window, cx, move |menu, _, _| {
                    menu.item(document("New", ConfigMenuAction::New))
                        .item(document("Open", ConfigMenuAction::Open))
                        .item(document("Save", ConfigMenuAction::Save))
                        .item(document("Save As…", ConfigMenuAction::SaveAs))
                })
                .submenu("Calculation", window, cx, move |menu, _, _| {
                    let mut menu = menu
                        .item(calculation_item(
                            "Automatic",
                            ConfigMenuAction::Automatic,
                            calculation.is_some_and(|options| {
                                options.calculation == CalculationPolicy::Automatic
                            }),
                        ))
                        .item(calculation_item(
                            "Manual",
                            ConfigMenuAction::Manual,
                            calculation.is_some_and(|options| {
                                options.calculation == CalculationPolicy::Manual
                            }),
                        ))
                        .separator();
                    menu = menu
                        .item(calculation_item(
                            "Standard document",
                            ConfigMenuAction::Standard,
                            calculation.is_some_and(|options| {
                                options.profile == DocumentProfile::Standard
                            }),
                        ))
                        .item(calculation_item(
                            "Extended document",
                            ConfigMenuAction::Extended,
                            calculation.is_some_and(|options| {
                                options.profile == DocumentProfile::Extended
                            }),
                        ));
                    menu
                });
            let document_usage_selected = selected_in_root.clone();
            let editable_inputs_selected = selected_in_root.clone();
            let output_watches_selected = selected_in_root.clone();
            menu = menu.submenu("View", window, cx, move |menu, _, _| {
                let selected = output_watches_selected.clone();
                let editable_inputs_selected = editable_inputs_selected.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new("Editable inputs")
                        .checked(editable_inputs_visible)
                        .disabled(!enabled)
                        .on_click(move |_, _, _| {
                            editable_inputs_selected.set(Some(ConfigMenuAction::EditableInputs(
                                !editable_inputs_visible,
                            )));
                        }),
                ).item(
                    PopupMenuItem::new("Output watches")
                        .checked(output_watches_visible)
                        .disabled(!enabled)
                        .on_click(move |_, _, _| {
                            selected.set(Some(ConfigMenuAction::OutputWatches(
                                !output_watches_visible,
                            )));
                        }),
                );
                if let Some(usage) = document_usage {
                    let selected = document_usage_selected.clone();
                    menu = menu.item(
                        PopupMenuItem::new("Document usage")
                            .checked(usage.show_document_usage)
                            .disabled(!document_usage_enabled)
                            .on_click(move |_, _, _| {
                                selected.set(Some(ConfigMenuAction::DocumentUsage(
                                    !usage.show_document_usage,
                                )));
                            }),
                    );
                    if let Some(status) = document_usage_status.clone() {
                        menu = menu.item(PopupMenuItem::new(status).disabled(true));
                    }
                    menu
                } else {
                    menu.item(
                        PopupMenuItem::new(document_usage_unavailable.clone()).disabled(true),
                    )
                }
            });
            let mut menu = menu.submenu("Number format", window, cx, move |menu, _window, cx| {
                let submenu_focus = menu.focus_handle(cx);
                if let Ok(mut current) = number_format_focus_for_build.try_borrow_mut() {
                    *current = Some(submenu_focus);
                }
                use multi_launcher::settings::{
                    CalculationPadExactMode as Exact,
                    CalculationPadNumberMode as Number,
                };
                let Some(draft) = format_draft else {
                    return menu.item(PopupMenuItem::new("Result format unavailable").disabled(true));
                };
                menu.item(PopupMenuItem::label("Exact values"))
                    .item(number_item("Exact", format::Change::Exact(Exact::Exact), draft.exact_mode == Exact::Exact, true))
                    .item(number_item("Decimal", format::Change::Exact(Exact::Decimal), draft.exact_mode == Exact::Decimal, true))
                    .item(number_item("Mixed number", format::Change::Exact(Exact::MixedNumber), draft.exact_mode == Exact::MixedNumber, true))
                    .separator()
                    .item(number_item("Auto", format::Change::Number(Number::Auto), draft.number_mode == Number::Auto, true))
                    .item(number_item("Fixed decimal", format::Change::Number(Number::Fixed), draft.number_mode == Number::Fixed, number_format_precision))
                    .item(number_item("Scientific", format::Change::Number(Number::Scientific), draft.number_mode == Number::Scientific, number_format_precision))
                    .item(precision_slider_menu_item(
                        number_format_view.clone(),
                        number_format_slider.clone(),
                        precision_focus_for_build.clone(),
                        number_format_gesture.clone(),
                        number_format_enabled && number_format_precision,
                        number_format_serial,
                    ))
                    .item(number_item("Group digits", format::Change::Group(!draft.group_digits), draft.group_digits, true))
                    .item(number_item("Percent for scalars", format::Change::Percent(!draft.percent), draft.percent, number_format_percent))
            });
            menu = menu.submenu("Source display", window, cx, move |menu, _, _| {
                if let Some(display) = source_display {
                    menu.item(source_display_item(
                        "Line numbers",
                        ConfigMenuAction::LineNumbers(!display.line_numbers),
                        display.line_numbers,
                    ))
                    .item(source_display_item(
                        "Word wrap",
                        ConfigMenuAction::WordWrap(!display.word_wrap),
                        display.word_wrap,
                    ))
                } else {
                    menu.item(PopupMenuItem::new(source_display_unavailable).disabled(true))
                }
            });
            let completion_selected = selected_in_root.clone();
            let parameter_hints_selected = selected_in_root.clone();
            let auto_close_delimiters_selected = selected_in_root.clone();
            menu = menu.submenu("Editor options", window, cx, move |menu, _, _| {
                let mut menu = if let Some(completion) = completion {
                    let selected = completion_selected.clone();
                    menu.item(
                        PopupMenuItem::new("Completions")
                            .checked(completion.enabled)
                            .disabled(!completion_enabled)
                            .on_click(move |_, _, _| {
                                selected.set(Some(ConfigMenuAction::Completion(!completion.enabled)));
                            }),
                    )
                } else {
                    menu.item(PopupMenuItem::new(completion_unavailable.clone()).disabled(true))
                };
                if completion.is_some()
                    && (completion_status.is_some() || !completion_enabled)
                {
                    menu = menu.item(
                        PopupMenuItem::new(completion_unavailable.clone()).disabled(true),
                    );
                }
                menu = if let Some(hints) = parameter_hints {
                    let selected = parameter_hints_selected.clone();
                    menu.item(
                        PopupMenuItem::new("Parameter hints")
                            .checked(hints.enabled)
                            .disabled(!parameter_hints_enabled)
                            .on_click(move |_, _, _| {
                                selected.set(Some(ConfigMenuAction::ParameterHints(!hints.enabled)));
                            }),
                    )
                } else {
                    menu.item(
                        PopupMenuItem::new(parameter_hints_unavailable.clone()).disabled(true),
                    )
                };
                if parameter_hints.is_some()
                    && (parameter_hints_status.is_some() || !parameter_hints_enabled)
                {
                    menu = menu.item(
                        PopupMenuItem::new(parameter_hints_unavailable.clone()).disabled(true),
                    );
                }
                menu = if let Some(auto_close_delimiters) = auto_close_delimiters {
                    let selected = auto_close_delimiters_selected.clone();
                    menu.item(
                        PopupMenuItem::new("Auto-close delimiters")
                            .checked(auto_close_delimiters.enabled)
                            .disabled(!auto_close_delimiters_enabled)
                            .on_click(move |_, _, _| {
                                selected.set(Some(ConfigMenuAction::AutoCloseDelimiters(
                                    !auto_close_delimiters.enabled,
                                )));
                            }),
                    )
                } else {
                    menu.item(
                        PopupMenuItem::new(auto_close_delimiters_unavailable.clone())
                            .disabled(true),
                    )
                };
                if auto_close_delimiters.is_some()
                    && (auto_close_delimiters_status.is_some()
                        || !auto_close_delimiters_enabled)
                {
                    menu = menu.item(
                        PopupMenuItem::new(auto_close_delimiters_unavailable.clone())
                            .disabled(true),
                    );
                }
                if !fold_items.is_empty() {
                    menu = menu.separator();
                    if fold_items.len() > 6 {
                        menu = menu.max_h(px(264.0)).scrollable(true);
                    }
                    for (label, request) in &fold_items {
                        let request = *request;
                        let selected = auto_close_delimiters_selected.clone();
                        menu = menu.item(
                            PopupMenuItem::new(label.clone())
                                .checked(!request.collapsed)
                                .disabled(!enabled)
                                .icon(if request.collapsed {
                                    gpui_kit::assets::IconName::Square
                                } else {
                                    gpui_kit::assets::IconName::SquareCheck
                                })
                                .on_click(move |_, _, _| {
                                    selected.set(Some(ConfigMenuAction::Fold(request)));
                                }),
                        );
                    }
                }
                menu
            });
            let examples_selected = selected_in_root.clone();
            menu = menu.submenu("Tools", window, cx, move |menu, _, _| {
                let selected = examples_selected.clone();
                let dependencies = examples_selected.clone();
                let sensitivity = examples_selected.clone();
                let charts = examples_selected.clone();
                let compare = examples_selected.clone();
                let inspector = examples_selected.clone();
                menu.item(PopupMenuItem::new("Examples & reference")
                    .disabled(!enabled)
                    .on_click(move |_, _, _| selected.set(Some(ConfigMenuAction::Examples))))
                    .item(PopupMenuItem::new("Dependencies…")
                        .disabled(!enabled)
                        .on_click(move |_, _, _| dependencies.set(Some(ConfigMenuAction::Dependencies))))
                    .item(PopupMenuItem::new("Sensitivity Tables…")
                        .disabled(!enabled)
                        .on_click(move |_, _, _| sensitivity.set(Some(ConfigMenuAction::Sensitivity))))
                    .item(PopupMenuItem::new("Compare results…")
                        .disabled(!enabled)
                        .on_click(move |_, _, _| compare.set(Some(ConfigMenuAction::Compare))))
                    .item(PopupMenuItem::new("Programmer Inspector…")
                        .disabled(!enabled)
                        .on_click(move |_, _, _| inspector.set(Some(ConfigMenuAction::Inspector))))
                    .item(PopupMenuItem::new("Charts…")
                        .disabled(!enabled)
                        .on_click(move |_, _, _| charts.set(Some(ConfigMenuAction::Charts))))
            });
            let copy_selected = selected_in_root.clone();
            let host_selected = selected_in_root.clone();
            let remember_selected = selected_in_root.clone();
            menu.separator()
                .item(PopupMenuItem::new("Remember last source")
                    .disabled(!enabled || remember_source.is_none())
                    .checked(remember_source.unwrap_or(false))
                    .icon(if remember_source == Some(true) {
                        gpui_kit::assets::IconName::SquareCheck
                    } else {
                        gpui_kit::assets::IconName::Square
                    })
                    .on_click(move |_, _, _| {
                        if let Some(remember_source) = remember_source {
                            remember_selected.set(Some(ConfigMenuAction::RememberSource(!remember_source)));
                        }
                    }))
                .item(PopupMenuItem::new("Copy all").disabled(!copy_all_enabled)
                    .on_click(move |_, _, _| copy_selected.set(Some(ConfigMenuAction::CopyAll))))
                .item(PopupMenuItem::new(host_action_label).disabled(!enabled)
                    .on_click(move |_, _, _| host_selected.set(Some(ConfigMenuAction::ChangePresentation))))
                .order_submenus()
        };
        let menu_focus = menu.focus.clone();
        let weak = cx.entity().downgrade();
        let precision_key_weak = weak.clone();
        let precision_key_serial = receipt.serial;
        let precision_keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.keystroke.modifiers != Modifiers::default() {
                return;
            }
            let handled = precision_key_weak
                .update(cx, |view, cx| {
                    view.config_menu.as_ref().is_some_and(|menu| {
                        menu.receipt.serial == precision_key_serial
                    }) && view.handle_precision_menu_keystroke(
                        event.keystroke.key.as_str(),
                        event.keystroke.modifiers,
                        false,
                        window,
                        cx,
                    )
                })
                .unwrap_or(false);
            if handled {
                window.prevent_default();
                cx.stop_propagation();
            }
        });
        let serial = receipt.serial;
        let dismiss = menu.rows.iter().enumerate().filter_map(|(index, row)| {
            let PopupMenuItem::Submenu { menu, .. } = row else { return None; };
            let owner = weak.clone();
            Some(window.subscribe(menu, cx, move |_, _: &DismissEvent, window, app| {
                let _ = owner.update(app, |view, cx| {
                    let Some(open) = view.config_menu.as_mut().filter(|open| {
                        open.receipt.serial == serial && open.submenu == Some(index)
                    }) else { return; };
                    if open.selection.get().is_none() && !window.last_input_was_keyboard()
                        && open.popup_bounds.get().is_some_and(|bounds| bounds.contains(&window.mouse_position()))
                    {
                        // Clicking another root row closes only the child menu.
                        open.submenu = None;
                        open.submenu_bounds.set(None);
                        open.focus.focus(window, cx);
                        cx.notify();
                    } else {
                        view.dismiss_config_popup(serial, window, cx);
                    }
                });
            }))
        }).collect();
        let row_bounds = (0..menu.rows.len()).map(|_| Rc::new(Cell::new(None))).collect();
        self.config_menu = Some(ConfigMenu {
            bounds,
            receipt,
            rows: menu.rows,
            focus: menu_focus.clone(),
            submenu: None,
            hovered: None,
            row_bounds,
            popup_bounds: Rc::new(Cell::new(None)),
            submenu_bounds: Rc::new(Cell::new(None)),
            number_format_focus,
            precision_enabled: number_format_enabled && number_format_precision,
            selection: selected,
            precision_gesture,
            _dismiss: dismiss,
            _precision_keys: precision_keys,
        });
        menu_focus.focus(window, cx);
        cx.notify();
        true
    }

    fn dismiss_config_popup(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.config_menu.as_ref().is_none_or(|menu| menu.receipt.serial != serial) {
            return;
        }
        let Some(menu) = self.config_menu.take() else { return; };
        let action = menu.selection.take();
        let receipt = menu.receipt;
        let return_focus = self.config_focus.clone();
        let menu_focus = menu.focus;
        let row_focuses: Vec<_> = menu.rows.iter().filter_map(|row| {
            jump::ConfigPopup::label(row).and_then(JumpRole::menu_label)
                .map(|role| self.jump.button(role).clone())
        }).collect();
        let weak = cx.entity().downgrade();
        // Restore focus after the popup has retired, then recheck the action.
        window.defer(cx, move |window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if view.config_menu_serial != receipt.serial
                    || !view.config_menu_host_is_current(&receipt, window)
                    || !window.focused(cx).is_none_or(|focus| {
                        focus == return_focus || focus == menu_focus || row_focuses.contains(&focus)
                            || menu_focus.contains(&focus, window)
                    })
                {
                    return;
                }
                return_focus.focus(window, cx);
                if !return_focus.is_focused(window) || !view.config_menu_receipt_matches(&receipt, window) {
                    return;
                }
                let Some(action) = action else { return; };
                let receipt = receipt.clone();
                let return_focus = return_focus.clone();
                let weak = cx.entity().downgrade();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if return_focus.is_focused(window)
                            && view.config_menu_action_is_current(&receipt, window, cx)
                        {
                            view.dispatch_config_action(action, &receipt, window, cx);
                            cx.notify();
                        }
                    });
                });
                cx.notify();
            });
        });
        cx.notify();
    }

    fn config_popup_focus_index(&self, window: &Window) -> Option<usize> {
        let menu = self.config_menu.as_ref()?;
        menu.rows.iter().position(|row| {
            jump::ConfigPopup::label(row).and_then(JumpRole::menu_label)
                .is_some_and(|role| self.jump.button(role).is_focused(window))
        })
    }

    fn config_popup_selected_index(&self, window: &Window) -> Option<usize> {
        self.config_popup_focus_index(window).or_else(|| self.config_menu.as_ref()?.hovered)
    }

    fn config_popup_owns_key(&self, serial: u64, window: &Window) -> bool {
        self.config_menu.as_ref().is_some_and(|menu| {
            menu.receipt.serial == serial
                && self.config_menu_receipt_matches(&menu.receipt, window)
                && (menu.focus.is_focused(window) || self.config_popup_focus_index(window).is_some())
        })
    }

    fn move_config_popup(&mut self, serial: u64, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.config_popup_owns_key(serial, window) { return; }
        let Some(menu) = self.config_menu.as_ref() else { return; };
        let enabled: Vec<_> = menu.rows.iter().enumerate().filter_map(|(index, row)| {
            jump::ConfigPopup::enabled(row).then_some(index)
        }).collect();
        if enabled.is_empty() { return; }
        let current = self.config_popup_selected_index(window).and_then(|index| enabled.iter().position(|i| *i == index));
        let next = match (current, forward) {
            (Some(index), true) => (index + 1) % enabled.len(),
            (Some(index), false) => (index + enabled.len() - 1) % enabled.len(),
            (None, true) => 0,
            (None, false) => enabled.len() - 1,
        };
        let Some(role) = jump::ConfigPopup::label(&menu.rows[enabled[next]]).and_then(JumpRole::menu_label) else { return; };
        let focus = self.jump.button(role).clone();
        let Some(menu) = self.config_menu.as_mut() else { return; };
        menu.submenu = None;
        menu.hovered = None;
        focus.focus(window, cx);
        cx.notify();
    }

    fn activate_config_popup(&mut self, serial: u64, index: usize, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.config_menu.as_ref().filter(|menu| {
            menu.receipt.serial == serial && self.config_menu_receipt_matches(&menu.receipt, window)
        }) else { return; };
        enum Activation {
            Submenu(Entity<PopupMenu>),
            Item(Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>),
        }
        let activation = match menu.rows.get(index) {
            Some(PopupMenuItem::Submenu { menu, disabled: false, .. }) => Activation::Submenu(menu.clone()),
            Some(PopupMenuItem::Item { handler, disabled: false, .. }) => Activation::Item(handler.clone()),
            _ => return,
        };
        match activation {
            Activation::Submenu(submenu) => {
                let focus = submenu.focus_handle(cx);
                let Some(menu) = self.config_menu.as_mut() else { return; };
                menu.submenu = Some(index);
                menu.submenu_bounds.set(None);
                focus.focus(window, cx);
                cx.notify();
            }
            Activation::Item(handler) => {
                if let Some(handler) = handler { handler(event, window, cx); }
                self.dismiss_config_popup(serial, window, cx);
            }
        }
    }

    fn hover_config_popup(&mut self, serial: u64, index: usize, hovered: bool, window: &mut Window, cx: &mut Context<Self>) {
        if window.last_input_was_keyboard() { return; }
        if !self.config_menu.as_ref().is_some_and(|menu| {
            menu.receipt.serial == serial && self.config_menu_receipt_matches(&menu.receipt, window)
        }) { return; }
        let Some(menu) = self.config_menu.as_mut().filter(|menu| menu.receipt.serial == serial) else { return; };
        let Some(row) = menu.rows.get(index).filter(|row| jump::ConfigPopup::enabled(row)) else { return; };
        let submenu = matches!(row, PopupMenuItem::Submenu { .. }).then_some(index);
        if !hovered {
            if menu.hovered == Some(index) && submenu.is_none() {
                menu.hovered = None;
                cx.notify();
            }
            return;
        }
        if menu.submenu != submenu || menu.hovered != Some(index) {
            menu.hovered = Some(index);
            menu.submenu = submenu;
            menu.submenu_bounds.set(None);
            // Hover changes the visible submenu without invoking its command.
            menu.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn return_from_config_submenu(&mut self, serial: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.config_menu.as_ref().filter(|menu| {
            menu.receipt.serial == serial && self.config_menu_receipt_matches(&menu.receipt, window)
        }) else { return false; };
        let Some(index) = menu.submenu else { return false; };
        let Some(PopupMenuItem::Submenu { menu: child, .. }) = menu.rows.get(index) else { return false; };
        if !child.focus_handle(cx).contains_focused(window, cx) && !menu.focus.is_focused(window) {
            return false;
        }
        let Some(role) = jump::ConfigPopup::label(&menu.rows[index]).and_then(JumpRole::menu_label) else { return false; };
        let focus = self.jump.button(role).clone();
        let Some(menu) = self.config_menu.as_mut() else { return false; };
        menu.submenu = None;
        menu.hovered = None;
        menu.submenu_bounds.set(None);
        focus.focus(window, cx);
        cx.notify();
        true
    }

    #[inline(never)]
    fn config_popup_body(&self, menu: &ConfigMenu, jump_draft: &jump::Draft, cx: &mut Context<Self>) -> AnyElement {
        use gpui_kit::base::actions::{Cancel, Confirm, SelectDown, SelectLeft, SelectRight, SelectUp};
        let serial = menu.receipt.serial;
        let theme = appearance::current(cx);
        let palette = theme.palette;
        let mut rows = div().flex().flex_col().gap_y(px(2.)).p(px(4.));
        for (index, item) in menu.rows.iter().enumerate() {
            if matches!(item, PopupMenuItem::Separator) {
                rows = rows.child(div().h(px(1.)).my(px(3.)).bg(appearance::to_hsla(palette.control_border)));
                continue;
            }
            let Some(label) = jump::ConfigPopup::label(item) else { continue; };
            let Some(role) = JumpRole::menu_label(label) else { continue; };
            let enabled = jump::ConfigPopup::enabled(item);
            let submenu = matches!(item, PopupMenuItem::Submenu { .. });
            let checked = matches!(item, PopupMenuItem::Item { checked: true, .. });
            let icon = match item {
                PopupMenuItem::Item { icon, .. } | PopupMenuItem::Submenu { icon, .. } => icon.clone(),
                _ => None,
            };
            let bounds = menu.row_bounds[index].clone();
            let row = div().id(("calculation-pad-config-row", index)).relative()
                .flex().items_center().gap_x(px(6.)).h(px(27.)).min_w(px(178.))
                .px(px(7.)).rounded(px(3.)).border_1().border_color(gpui::transparent_black())
                .role(gpui_kit::accesskit::Role::MenuItem).aria_label(label.to_owned())
                .when(submenu, |row| row.aria_expanded(menu.submenu == Some(index)))
                .when(role == JumpRole::MenuRemember, |row| row.aria_toggled(if checked {
                    gpui_kit::accesskit::Toggled::True
                } else {
                    gpui_kit::accesskit::Toggled::False
                }))
                .when(enabled, |row| row.track_focus(self.jump.button(role)))
                .when(enabled, |row| row.focus(|row| row.border_color(appearance::to_hsla(palette.focus))))
                .when(enabled, |row| row.hover(|row| row.bg(appearance::to_hsla(palette.control_hover_fill))))
                .when(!enabled, |row| row.opacity(0.5))
                .when(menu.submenu == Some(index) || menu.hovered == Some(index), |row| row.bg(appearance::to_hsla(palette.selection_fill)))
                .child(canvas(move |rect, _, _| bounds.set(Some(rect)), |_, _, _, _| {}).absolute().inset_0())
                .when_some(icon, |row, icon| row.child(icon.xsmall()))
                .when(checked && !matches!(item, PopupMenuItem::Item { icon: Some(_), .. }), |row| {
                    row.child(Icon::new(IconName::Check).xsmall())
                })
                .child(div().flex_1().child(label.to_owned()))
                .when(submenu, |row| row.child(Icon::new(IconName::ChevronRight).xsmall()))
                .when(enabled, |row| row
                    .on_hover(cx.listener(move |view, hovered: &bool, window, cx| {
                        view.hover_config_popup(serial, index, *hovered, window, cx);
                    }))
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        view.activate_config_popup(serial, index, event, window, cx);
                    })));
            rows = rows.child(if enabled { self.jump.wrap(role, row, jump_draft, cx) } else { row.into_any_element() });
        }
        let submenu = menu.submenu.and_then(|index| {
            let PopupMenuItem::Submenu { menu: child, .. } = menu.rows.get(index)? else { return None; };
            let bounds = menu.row_bounds.get(index)?.get()?;
            let child_bounds = menu.submenu_bounds.clone();
            Some(deferred(anchored().anchor(Anchor::TopLeft).attach(bounds, Anchor::TopRight)
                .snap_to_window_with_margin(px(8.))
                .child(div().relative()
                    .child(canvas(move |rect, _, _| child_bounds.set(Some(rect)), |_, _, _, _| {}).absolute().inset_0())
                    .child(child.clone())))
                .with_priority(gpui_kit::base::POPUP_PRIORITY + 1))
        });
        let outside_bounds = menu.submenu_bounds.clone();
        let popup_bounds = menu.popup_bounds.clone();
        // The popup is deferred. Its rows must be measured before their
        // publisher finishes the draft in this same deferred subtree.
        let publisher = self.jump.publish(jump_draft.clone(), jump::PublisherSurface::ConfigPopup, cx);
        div().id("calculation-pad-config-popup").relative()
            .key_context("PopupMenu").role(gpui_kit::accesskit::Role::Menu)
            .bg(appearance::to_hsla(palette.panel_surface)).border_1()
            .border_color(appearance::to_hsla(palette.control_border)).rounded(px(5.))
            .child(canvas(move |rect, _, _| popup_bounds.set(Some(rect)), |_, _, _, _| {}).absolute().inset_0())
            .on_action(cx.listener(move |view, _: &SelectUp, window, cx| {
                if view.config_popup_owns_key(serial, window) { cx.stop_propagation(); view.move_config_popup(serial, false, window, cx); }
            }))
            .on_action(cx.listener(move |view, _: &SelectDown, window, cx| {
                if view.config_popup_owns_key(serial, window) { cx.stop_propagation(); view.move_config_popup(serial, true, window, cx); }
            }))
            .on_action(cx.listener(move |view, _: &Confirm, window, cx| {
                if view.config_popup_owns_key(serial, window) {
                    cx.stop_propagation();
                    if let Some(index) = view.config_popup_selected_index(window) {
                        view.activate_config_popup(serial, index, &ClickEvent::default(), window, cx);
                    }
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectRight, window, cx| {
                if view.config_popup_owns_key(serial, window)
                    && let Some(index) = view.config_popup_selected_index(window)
                    && view.config_menu.as_ref().is_some_and(|menu| matches!(menu.rows.get(index), Some(PopupMenuItem::Submenu { .. })))
                {
                    cx.stop_propagation();
                    view.activate_config_popup(serial, index, &ClickEvent::default(), window, cx);
                }
            }))
            .on_action(cx.listener(move |view, _: &SelectLeft, window, cx| {
                if view.return_from_config_submenu(serial, window, cx) { cx.stop_propagation(); }
            }))
            .on_action(cx.listener(move |view, _: &Cancel, window, cx| {
                if view.config_popup_owns_key(serial, window) { cx.stop_propagation(); view.dismiss_config_popup(serial, window, cx); }
            }))
            .on_mouse_down_out(cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                if !outside_bounds.get().is_some_and(|bounds| bounds.contains(&event.position)) {
                    view.dismiss_config_popup(serial, window, cx);
                }
            }))
            .child(div().key_context("CalculationPadConfig").track_focus(&menu.focus)
                .child(rows).children(submenu))
            .children(publisher).into_any_element()
    }

    fn render_config_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        jump_draft: &jump::Draft,
    ) -> Option<AnyElement> {
        let receipt = self.config_menu.as_ref()?.receipt.clone();
        if !self.config_menu_receipt_matches(&receipt, window) {
            let can_restore = self.config_menu_host_is_current(&receipt, window);
            let stale = self.config_menu.take()?;
            if can_restore {
                let weak = cx.entity().downgrade();
                let return_focus = self.config_focus.clone();
                let menu_focus = stale.focus;
                let row_focuses: Vec<_> = stale.rows.iter().filter_map(|row| {
                    jump::ConfigPopup::label(row).and_then(JumpRole::menu_label)
                        .map(|role| self.jump.button(role).clone())
                }).collect();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.config_menu_serial != receipt.serial
                            || !view.config_menu_host_is_current(&receipt, window)
                            || !window.focused(cx).is_none_or(|focus| {
                                focus == return_focus || focus == menu_focus || row_focuses.contains(&focus)
                                    || menu_focus.contains(&focus, window)
                            })
                        {
                            return;
                        }
                        return_focus.focus(window, cx);
                    });
                });
            }
            return None;
        }
        let menu = self.config_menu.as_ref()?;
        let keyboard_receipt = receipt.clone();
        let menu_keys = cx.listener(move |view, event: &KeyDownEvent, window, cx| {
            if view
                .config_menu
                .as_ref()
                .is_some_and(|menu| menu.receipt.serial == keyboard_receipt.serial)
                && view.handle_precision_menu_key(event, window, cx)
            {
                window.prevent_default();
                cx.stop_propagation();
            }
        });
        let body = self.config_popup_body(menu, jump_draft, cx);
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::TopLeft)
                    .attach(menu.bounds, Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.0))
                    .child(div().capture_key_down(menu_keys).child(body)),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    fn open_result_menu(
        &mut self,
        basis: EvaluationBasis,
        line: LineId,
        mount: &utility_mount::MountReceipt,
        revision: u64,
        position: Point<Pixels>,
        require_current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.rename.is_open() || !mount.is_current()
            || !mount.matches(&self.mount)
            || self.visibility.request_revision.load(Ordering::Acquire) != revision
            || self.document_panel != DocumentPanel::Closed
            || !self.current(window, cx)
        {
            return false;
        }
        let Some(row_focus) = self.result_focus.get(&line).cloned() else {
            return false;
        };
        let Some((value, inspectable)) = self.session.as_ref()
            .and_then(|session| session.displayed_evaluation())
            .filter(|evaluation| evaluation.basis == basis)
            .and_then(|evaluation| evaluation.lines.iter().find(|row| row.id == line)
                .map(|row| (
                    matches!(row.outcome, LineOutcome::Value(_)),
                    result_supports_inspector(&row.outcome),
                )))
        else {
            return false;
        };
        let current = self.navigation_current(basis, window, cx);
        if require_current && !current {
            return false;
        }
        let copy = current && value && !self.pending_copy;
        let format_revision = self.format.revision;
        let choices = [
            ("Go to source", ResultMenuAction::Navigate, current),
            ("Select for comparison", ResultMenuAction::Compare, current && value),
            ("Copy", ResultMenuAction::Copy(CopyTarget::CanonicalLine(line)), copy),
            (
                "Copy formatted",
                ResultMenuAction::Copy(CopyTarget::FormattedLine { line, revision: format_revision }),
                copy
                    && !self.format.busy
                    && !self.format.uncertain
                    && !self.format.dirty()
                    && self.format.baseline.is_some(),
            ),
        ];
        let inspect = inspectable.then(|| (
            "Inspect bits…",
            ResultMenuAction::Inspect,
            current && self.session.as_ref().and_then(|session| session.inspector_source(line)).is_some(),
        ));
        let chosen = Rc::new(Cell::new(None));
        let clicked = chosen.clone();
        let action_context = row_focus.clone();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let [go, compare, copy, formatted] = choices;
            let item = |(label, action, enabled): (&str, ResultMenuAction, bool)| {
                let clicked = clicked.clone();
                PopupMenuItem::new(label.to_owned()).disabled(!enabled).on_click(move |_, _, _| {
                    clicked.set(Some(action));
                })
            };
            let menu = menu.action_context(action_context).item(item(go))
                .item(item(compare))
                .item(item(copy))
                .item(item(formatted));
            if let Some(inspect) = inspect { menu.item(item(inspect)) } else { menu }
        });
        let focus = menu.focus_handle(cx);
        let menu_focus = focus.clone();
        self.result_context_serial = self.result_context_serial.wrapping_add(1);
        let serial = self.result_context_serial;
        let scroll_offset = self.results_scroll.offset();
        let mount = mount.clone();
        let weak = cx.entity().downgrade();
        let dismiss = window.subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if !result_context_current(view.result_context, basis, line, revision, serial) {
                    return;
                }
                view.result_menu = None;
                let choice = chosen.take();
                let weak = cx.entity().downgrade();
                let mount = mount.clone();
                let row_focus = row_focus.clone();
                let menu_focus = menu_focus.clone();
                // Let the popup retire before returning focus or dispatching the action.
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if !result_context_current(view.result_context, basis, line, revision, serial) {
                            return;
                        }
                        if !mount.is_current() || !mount.matches(&view.mount)
                            || !view.can_restore_result_focus(revision, window, cx)
                            || view.results_scroll.offset() != scroll_offset
                            || view.format.revision != format_revision
                            || !view.displayed_evaluation_has_line(basis, line)
                            || !window.focused(cx).is_none_or(|focus| {
                                focus == row_focus || menu_focus.contains(&focus, window)
                            })
                        {
                            view.result_context = None;
                            cx.notify();
                            return;
                        }
                        row_focus.focus(window, cx);
                        let Some(choice) = choice else {
                            view.result_context = None;
                            cx.notify();
                            return;
                        };
                        // The checked host disallows actions owned by PopupMenu.
                        // Resolve its authority only after focus returns to the result row.
                        let weak = cx.entity().downgrade();
                        window.defer(cx, move |window, cx| {
                            let _ = weak.update(cx, |view, cx| {
                                if !result_context_current(view.result_context, basis, line, revision, serial) {
                                    return;
                                }
                                if mount.is_current() && mount.matches(&view.mount)
                                    && view.visibility.request_revision.load(Ordering::Acquire) == revision
                                    && view.results_scroll.offset() == scroll_offset
                                    && view.format.revision == format_revision
                                    && view.displayed_evaluation_has_line(basis, line)
                                    && row_focus.is_focused(window)
                                {
                                    match choice {
                                        ResultMenuAction::Compare if view.navigation_current(basis, window, cx) => {
                                            view.select_comparison_result(line, window, cx);
                                        }
                                        ResultMenuAction::Inspect if view.navigation_current(basis, window, cx) => {
                                            view.open_inspector(Some(line), window, cx);
                                        }
                                        ResultMenuAction::Navigate => {
                                            view.navigate_result(basis, line, &mount, revision, serial, window, cx);
                                        }
                                        ResultMenuAction::Copy(target) if view.navigation_current(basis, window, cx) => {
                                            view.copy(target, basis, window, cx);
                                        }
                                        _ => {}
                                    }
                                }
                                view.result_context = None;
                                cx.notify();
                            });
                        });
                    });
                });
                cx.notify();
            });
        });
        self.result_context = Some((basis, line, revision, serial));
        self.result_context_focus = focus.clone();
        self.result_menu = Some(ResultMenu {
            position, scroll_offset, format_revision, menu, _dismiss: dismiss,
        });
        focus.focus(window, cx);
        cx.notify();
        true
    }

    fn can_restore_result_focus(&self, revision: u64, window: &mut Window, cx: &mut App) -> bool {
        self.open && !self.transition_pending && !self.admission.is_fenced()
            && self.host.window_id() == window.window_handle().window_id()
            && self.visibility.request_revision.load(Ordering::Acquire) == revision
            && window.is_window_active() && !window.has_active_dialog(cx)
    }

    fn render_result_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.result_menu.as_ref()?;
        let valid = self.result_context.is_some_and(|(basis, line, revision, _)| {
            self.open && self.mount.is_current() && !self.transition_pending
                && self.document_panel == DocumentPanel::Closed
                && window.is_window_active()
                && self.host.window_id() == window.window_handle().window_id()
                && self.visibility.request_revision.load(Ordering::Acquire) == revision
                && self.results_scroll.offset() == menu.scroll_offset
                && self.format.revision == menu.format_revision
                && self.displayed_evaluation_has_line(basis, line)
        });
        if !valid {
            let same_scroll = self.results_scroll.offset() == menu.scroll_offset;
            drop(self.result_menu.take());
            let context = self.result_context.take();
            let menu_focus = self.result_context_focus.clone();
            if let Some((basis, line, revision, serial)) = context
                && window.is_window_active()
                && menu_focus.contains_focused(window, cx)
            {
                let weak = cx.entity().downgrade();
                let mount = self.mount.clone();
                window.defer(cx, move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.result_context_serial != serial || view.result_context.is_some()
                            || !mount.is_current() || !mount.matches(&view.mount)
                            || !view.can_restore_result_focus(revision, window, cx)
                            || !window.focused(cx).is_none_or(|focus| menu_focus.contains(&focus, window))
                        {
                            return;
                        }
                        let row_focus = (same_scroll && view.displayed_evaluation_has_line(basis, line))
                            .then(|| view.result_focus.get(&line).cloned()).flatten();
                        row_focus.unwrap_or_else(|| view.editor.focus_handle(cx)).focus(window, cx);
                    });
                });
            }
            return None;
        }
        Some(
            deferred(
                anchored().position(menu.position).anchor(Anchor::TopLeft)
                    .snap_to_window_with_margin(px(8.0)).child(menu.menu.clone()),
            ).with_priority(gpui_kit::base::POPUP_PRIORITY).into_any_element(),
        )
    }

    fn navigate_result(&mut self, basis: EvaluationBasis, line: LineId, mount: &utility_mount::MountReceipt, revision: u64, serial: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !mount.is_current() || !mount.matches(&self.mount)
            || self.document_panel != DocumentPanel::Closed
            || self.visibility.request_revision.load(Ordering::Acquire) != revision
            || !result_context_current(self.result_context, basis, line, revision, serial)
            || !self.navigation_current(basis, window, cx) { return; }
        let Some(session) = self.session.as_ref() else { return; };
        if session.displayed_evaluation().is_none_or(|evaluation| evaluation.basis != basis) { return; }
        let Some(location) = session.resolve_dependency_line(basis.document, basis.incarnation, line) else { return; };
        let offset = location.source_range.start;
        self.select_navigation_source(basis, offset..offset, window, cx);
        self.reveal_source(
            SourceRevealReceipt::Result {
                basis,
                line,
                mount: mount.clone(),
                visibility_revision: revision,
                serial,
            },
            window,
            cx,
        );
        self.result_context = None;
        cx.notify();
    }
    fn dismiss_result_context(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.result_menu = None;
        let Some((basis, line, revision, _)) = self.result_context.take() else { return false; };
        if let Some(row_focus) = self.result_focus.get(&line)
            && (row_focus.is_focused(window) || self.result_context_focus.contains_focused(window, cx))
            && self.visibility.request_revision.load(Ordering::Acquire) == revision
            && self.displayed_evaluation_has_line(basis, line)
        {
            row_focus.focus(window, cx);
        }
        cx.notify();
        true
    }
    fn copy_output_watch(
        &mut self,
        id: calculation_pad::OutputWatchId,
        expected_basis: EvaluationBasis,
        formatted: bool,
        format_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.copy(
            CopyTarget::OutputWatch { id, expected_basis, formatted, format_revision },
            expected_basis,
            window,
            cx,
        );
    }

    fn copy(
        &mut self,
        target: CopyTarget,
        basis: EvaluationBasis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_watch_copy = matches!(target, CopyTarget::OutputWatch { .. });
        if is_watch_copy {
            self.watches.clear_copy_feedback();
        }
        let rejection = if self.pending_copy {
            Some("Another clipboard action is active.")
        } else if self.document_panel != DocumentPanel::Closed {
            Some("Finish the open document panel before copying.")
        } else if !copy_target_format_is_current(self, target) {
            Some("Result format is not current.")
        } else if !self.current(window, cx) {
            Some("Calculation Pad is no longer active.")
        } else if !copy_target_is_current(self.session.as_ref(), target, basis) {
            Some("Watch value is no longer current.")
        } else {
            None
        };
        if let Some(rejection) = rejection {
            if is_watch_copy {
                self.watches.set_copy_feedback(rejection, true);
                cx.notify();
            }
            return;
        }
        let Some(host_authority) = self.host_authority_receipt() else {
            if is_watch_copy {
                self.watches.set_copy_feedback(
                    "Calculation Pad's native window could not be verified for Copy.",
                    true,
                );
            } else {
                self.message = Some("Calculation Pad's native window could not be verified for Copy.".into());
            }
            cx.notify();
            return;
        };
        let text = match target {
            CopyTarget::Comparison { right } => self.comparison_text(basis, right, cx),
            CopyTarget::Inspector | CopyTarget::InspectorBase(_) =>
                self.inspector.payload(self.session.as_ref(), basis, target),
            CopyTarget::InspectorComparison { right } => self.inspector_comparison_text(basis, right, cx),
            CopyTarget::OutputWatch { id, expected_basis, formatted, .. } => {
                let Some(value) = self.session.as_ref().and_then(|session| {
                    session.output_watch_value_for_copy(id, expected_basis).ok()
                }) else { return; };
                if formatted {
                    calculation_pad::result_format::display(value, self.format.display())
                } else {
                    value.canonical_result()
                }
            }
            _ => {
                let Some(evaluation) = self.session.as_mut().and_then(|session| session.shared_evaluation()) else { return; };
                copy_payload(&evaluation, target, self.format.revision, self.format.uncertain, self.format.display())
            }
        };
        let Some(text) = text else {
            if is_watch_copy {
                self.watches
                    .set_copy_feedback("Formatted watch value is unavailable.", true);
                cx.notify();
            }
            return;
        };
        let Some(root) = self.root.upgrade() else {
            if is_watch_copy {
                self.watches
                    .set_copy_feedback("Calculation Pad is no longer active.", true);
                cx.notify();
            }
            return;
        };
        let Some(permit) = self.admission.admit() else {
            if is_watch_copy {
                self.watches
                    .set_copy_feedback("Another Calculation Pad operation is active.", true);
                cx.notify();
            }
            return;
        };
        let focus = self.editor.focus_handle(cx);
        focus.focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let allowed = root.update(cx, |root, cx| {
            let host_is_current = match host_authority.presentation {
                calculation_pad_host::Presentation::Attached => {
                    root.external_owner_is_current(Some(&focus), window, cx)
                }
                calculation_pad_host::Presentation::Popout => host_authority
                    .host_receipt
                    .as_ref()
                    .is_some_and(|receipt| {
                        root.calculation_pad_native_host_is_current(
                            receipt,
                            host_authority.host,
                            host_authority.native,
                        )
                    }),
            };
            if !host_is_current
                || window.has_active_dialog(cx)
                || root.clipboard_modify_startup.pending
                || root
                    .clipboard_modify_view
                    .as_ref()
                    .is_some_and(|view| view.read(cx).blocks_close())
            {
                return false;
            }
            if !root
                .external_launch
                .begin_auxiliary_effect(lease.clone(), true)
            {
                return false;
            }
            if let Some(view) = &root.clipboard_modify_view {
                view.update(cx, |view, cx| {
                    view.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !allowed {
            if is_watch_copy {
                self.watches
                    .set_copy_feedback("Another clipboard action is active.", true);
            } else {
                self.message = Some("Another clipboard action is active.".into());
            }
            cx.notify();
            return;
        }
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let active = lease.clone();
        self.active_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        self.pending_copy = true;
        self.copy_lease = Some(lease.clone());
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let worker_host_authority = host_authority.clone();
        let worker_lease = lease.clone();
        let weak_root = self.root.clone();
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, app| {
          let fallback_root = weak_root.clone(); let fallback_lease = lease.clone();
          let launched = weak.update(app, |view, cx| {
            if !mount.is_current() || !mount.matches(&view.mount) || !view.pending_copy
                || !lease.load(Ordering::Acquire) || !focus.is_focused(window) || !view.current(window, cx)
                || !host_authority.matches_view(view)
                || !view.host_authority_is_current(&host_authority, window, cx)
                || !copy_target_is_current(view.session.as_ref(), target, basis)
                || !copy_target_format_is_current(view, target) {
                view.pending_copy = false; view.copy_lease = None; view.focus_guard = None; view.active_guard = None;
                let _ = weak_root.update(cx, |root, cx| settle_copy_effect(root, &lease, cx));
                if matches!(target, CopyTarget::OutputWatch { .. }) {
                    view.watches
                        .set_copy_feedback("Copy was superseded; try again.", true);
                } else {
                    view.message = Some("Copy was superseded; try again.".into());
                }
                view.settle_format_wait(cx); cx.notify(); return;
            }
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_mount.is_current()
                    && !admission.is_fenced()
                    && worker_lease.load(Ordering::Acquire)
                    && worker_host_authority.worker_current(&visibility, &admission)
            };
            super::external_launch::copy_if_current(
                &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                &text,
                &current,
            )
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak_root.update(cx, |root, cx| settle_copy_effect(root, &lease, cx));
            let _ = weak.update(cx, |view, cx| {
                view.pending_copy = false;
                view.copy_lease = None;
                view.focus_guard = None;
                view.active_guard = None;
                if !view.blocks_close() {
                    let _ = view.root.update(cx, |root, cx| {
                        if root.restart_status.as_deref() == Some(WAIT) {
                            root.restart_status = None;
                            cx.notify();
                        }
                    });
                }
                if mount.is_current()
                    && mount.matches(&view.mount)
                    && copy_target_is_current(view.session.as_ref(), target, basis)
                    && lease.load(Ordering::Acquire)
                    && copy_target_format_is_current(view, target)
                {
                    match (target, result) {
                        (CopyTarget::OutputWatch { .. }, Ok(())) => {
                            view.watches
                                .set_copy_feedback("Copied to the clipboard.", false);
                        }
                        (CopyTarget::OutputWatch { .. }, Err(error)) => {
                            view.watches.set_copy_feedback(error, true);
                        }
                        (_, Ok(())) => view.message = Some("Copied to clipboard.".into()),
                        (_, Err(error)) => view.message = Some(error),
                    }
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
          });
          if launched.is_err() { let _ = fallback_root.update(app, |root, cx| settle_copy_effect(root, &fallback_lease, cx)); }
        });
    }
    fn project_source_folds(&self, cx: &mut Context<Self>) {
        let (candidates, collapsed_starts) = self.folds.projection();
        self.editor.update(cx, |editor, cx| {
            editor.set_fold_projection(candidates, &collapsed_starts, cx);
        });
    }

    fn prepare_source_fold_edit(
        &mut self,
        edit: folds::BoundaryEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.folds.has_collapsed()
            || self.recovery.busy()
            || self.rename.is_open()
            || self.document_panel != DocumentPanel::Closed
            || !self.editor.focus_handle(cx).is_focused(window)
        {
            return false;
        }
        let Some(basis) = self.session.as_ref().and_then(CalculationPadSession::evaluation_basis)
        else {
            return false;
        };
        if !self.navigation_current(basis, window, cx) {
            return false;
        }
        let Some(source) = self.session.as_ref().and_then(CalculationPadSession::source) else {
            return false;
        };
        let selection = self.editor.read(cx).selected_range();
        let preparation = self.folds.prepare_boundary_edit(source, selection, edit);
        if preparation == folds::EditPreparation::Expanded {
            self.project_source_folds(cx);
            cx.notify();
        }
        preparation == folds::EditPreparation::ProtectedSelection
    }

    fn apply_source_smart_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editor.focus_handle(cx).is_focused(window)
            || self.recovery.busy() || self.rename.is_open()
            || self.document_panel != DocumentPanel::Closed || self.pending_copy
            || self.split.saving() || self.config_menu.is_some() || self.result_menu.is_some()
            || self.result_context.is_some() || self.completion_receipt.is_some()
            || self.source_caret.dragging || window.has_active_prompt()
        {
            return false;
        }
        let Some(session) = self.session.as_ref() else { return false; };
        let Some(basis) = session.evaluation_basis() else { return false; };
        if !self.navigation_current(basis, window, cx)
            || session.pending_transition().is_some()
        {
            return false;
        }
        let Some(source) = session.source() else { return false; };
        let selection = self.editor.read(cx).selected_range();
        if self.folds.hides_selection(&selection) { return false; }
        // Reject an invalid caret before the native Enter can split a CRLF pair.
        if !source_editor::valid_selection(source, &selection) { return true; }
        let Some((insertion, caret)) = source_editor::smart_enter(source, selection.clone()) else {
            return false;
        };
        let mut updated = source.to_owned();
        updated.replace_range(selection.clone(), &insertion);
        if !calculation_pad::source_admitted(&updated) {
            self.message = Some("The Calculation Pad source limit would be exceeded.".into());
            cx.notify();
            return true;
        }
        // A single tagged transaction retains the original directional selection for Undo.
        let tag = self.smart_enter_history.clone();
        self.editor.update(cx, |editor, cx| {
            if source.get(selection.clone()) == Some(insertion.as_str()) {
                editor.set_selected_range(caret..caret, cx);
            } else {
                editor.replace_tagged_range_at_caret(selection, &insertion, caret, &tag, window, cx);
            }
        });
        cx.notify();
        true
    }

    fn replay_source_history(&mut self, undo: bool, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.session.as_mut().is_some_and(|session| {
            if undo { session.undo() } else { session.redo() }
        });
        if !changed { return; }
        let tag = self.smart_enter_history.clone();
        let replayed = self.editor.update(cx, |editor, cx| {
            !editor.has_active_composition() && editor.replay_tagged_edit(undo, &tag, window, cx)
        });
        // The session remains the authority. Preserve the editor's selection and
        // history only when the tagged transaction produces the same source.
        self.sync_editor_from_session(replayed, window, cx);
    }

    fn refresh_source_folds(&mut self, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|session| self.folds.refresh(session)) {
            self.project_source_folds(cx);
        }
    }

    fn set_source_selection(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        if self.session.as_ref().is_some_and(|session| self.folds.reveal(session, range.clone())) {
            self.project_source_folds(cx);
        }
        self.editor.update(cx, |editor, cx| editor.set_selected_range(range, cx));
        self.publish_source_caret(cx);
    }

    fn select_navigation_source(&mut self, basis: EvaluationBasis, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.position_source(basis, range, SourceAlignmentFocus::Editor, window, cx);
    }

    fn select_result_source(
        &mut self, basis: EvaluationBasis, line: LineId, mount: &utility_mount::MountReceipt,
        revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !mount.is_current() || !mount.matches(&self.mount)
            || self.visibility.request_revision.load(Ordering::Acquire) != revision
            || self.document_panel != DocumentPanel::Closed || self.rename.is_open()
            || self.config_menu.is_some() || self.result_menu.is_some()
            || !self.current(window, cx) || window.has_active_prompt()
            || !self.result_focus.get(&line).is_some_and(|focus| focus.is_focused(window))
        { return false; }
        let editor = self.editor.read(cx);
        let Some(offset) = result_click_source_offset(
            self.session.as_ref(), basis, line, editor.value().as_str(), editor.has_active_composition(),
        ) else { return false; };
        self.position_source(basis, offset..offset, SourceAlignmentFocus::Result(line), window, cx);
        cx.notify();
        true
    }

    fn position_source(
        &mut self, basis: EvaluationBasis, range: std::ops::Range<usize>, focus: SourceAlignmentFocus,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.set_source_selection(range.clone(), cx);
        if matches!(focus, SourceAlignmentFocus::Editor) {
            self.editor.focus_handle(cx).focus(window, cx);
        }
        let start = range.start;
        self.editor.update(cx, |editor, cx| editor.reveal_range_centered(start..start, cx));
        let request = SourceAlignment {
            basis,
            mount: self.mount.clone(),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            presentation_epoch: self.presentation_epoch,
            editor: self.editor.entity_id(),
            selection: range,
            focus,
        };
        // The input publishes caret geometry during layout, including the fold projection.
        schedule_source_alignment(cx.entity().downgrade(), request, window);
    }

    fn set_editor_from_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_editor_from_session(false, window, cx);
    }

    fn sync_editor_from_session(
        &mut self,
        preserve_matching_editor: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.source_caret = SourceCaretState::default();
        self.rename.clear_menu();
        self.auto_close_delimiter_gate.set(false);
        self.reset_find_if_document_changed(window, cx);
        let Some(session) = self.session.as_mut() else { return; };
        let source = session.source().unwrap_or("").to_owned();
        *self.auto_close_source_guard.borrow_mut() = source.clone();
        let source_colors = SourceSyntaxColors::current(cx);
        self.source_colors = source_colors;
        let decorations = source_syntax_decorations(&source, source_colors);
        let selection = self.editor.read(cx).selected_range();
        let reversed = self.editor.read(cx).is_selection_reversed();
        self.updating = true;
        self.editor
            .update(cx, |editor, cx| {
                if !preserve_matching_editor || editor.value().as_str() != source {
                    editor.set_value(source, window, cx);
                    editor.set_selected_range_with_direction(selection, reversed, cx);
                }
                editor.set_decorations(decorations, cx);
            });
        self.updating = false;
        session.advance_automatic();
        self.folds.refresh(session);
        self.project_source_folds(cx);
    }

    fn apply_source_display_change(
        &mut self,
        previous: multi_launcher::settings::CalculationPadDisplayPreferences,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let display = self.format.display();
        if previous.line_numbers == display.line_numbers
            && previous.word_wrap == display.word_wrap
        {
            return;
        }
        self.editor.update(cx, |editor, cx| {
            if previous.line_numbers != display.line_numbers {
                editor.set_line_numbers(display.line_numbers, cx);
            }
            if previous.word_wrap != display.word_wrap {
                editor.set_soft_wrap(display.word_wrap, window, cx);
            }
        });
    }
}
impl Drop for CalculationPadView {
    fn drop(&mut self) {
        self.inspector.retire_preferences();
        self.inspector.retire_file();
        self.auto_close_delimiter_gate.set(false);
        self.revoke_copy();
        self.revoke_document();
        self.wake.close();
        self.owner.retire();
    }
}

pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<CalculationPadView>,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    AttachedFrame { root, view, mount, palette, metrics }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<CalculationPadView>,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone()
            .update(app, |root, cx| self.frame(root, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self { ref view, mount, palette, metrics, .. } = self;
        if !view.read(cx).floating_mount_is_current(mount)
            || !root.floating_workspace.is_mounted(
                floating_workspace::CALCULATION_PAD_WINDOW,
                mount,
            )
        {
            return None;
        }
        let collapsed = view.read(cx).attached_collapsed;
        let fitted = root.floating_workspace.fit_client_window_with_compact_title(
            floating_workspace::CALCULATION_PAD_WINDOW,
            FLOATING_DEFAULT_SIZE,
            collapsed.then_some(ATTACHED_COMPACT_TITLE),
        )?;
        let workspace_origin = root.root_scroll.bounds().origin;
        let resize_focus = view.read(cx).resize_focus_handle();
        let close_disabled = view.read(cx).close_button_disabled();
        let body_scroll = view.read(cx).floating_body_scroll_handle();
        let Some(title_capture) = root.floating_workspace.reserve_capture(
            floating_workspace::CALCULATION_PAD_WINDOW,
            mount,
            floating_workspace::PointerKind::Move,
        ) else {
            return None;
        };
        let title_payload = FloatingWorkspacePointerPayload {
            capture: title_capture,
            resize: None,
            geometry: if collapsed { fitted.drag_visible_size() } else { fitted },
        };
        let title_mouse_down = title_payload.clone();
        let title_drag = title_payload;
        let Some(resize_capture) = root.floating_workspace.reserve_capture(
            floating_workspace::CALCULATION_PAD_WINDOW,
            mount,
            floating_workspace::PointerKind::Resize,
        ) else {
            return None;
        };
        let resize_payload = FloatingWorkspacePointerPayload {
            capture: resize_capture,
            resize: None,
            geometry: fitted,
        };
        let resize_mouse_down = resize_payload.clone();
        let resize_drag = resize_payload;
        let title_drag_region = div()
            .id("calculation-pad-floating-drag-region")
            .role(Role::Group)
            .aria_label("Calculation Pad title bar")
            .flex()
            .flex_1()
            .min_w(px(0.0))
            .items_center()
            .justify_center()
            .h_full()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &title_mouse_down,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
            .child(Label::new("Calculation Pad").text_size(px(metrics.heading_text_size)));
        let pad_to_toggle = view.clone();
        let collapse_button = Button::new("calculation-pad-floating-collapse")
            .label(if collapsed { "▶" } else { "▼" })
            .accessibility_label(if collapsed { "Expand Calculation Pad" } else { "Collapse Calculation Pad" })
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .track_focus(&view.read(cx).attached_title_focus)
            .tab_stop(true)
            .disabled(view.read(cx).attached_collapse_disabled())
            .on_click(cx.listener(move |_, _, window, cx| {
                let pad = pad_to_toggle.clone();
                window.defer(cx, move |window, app| {
                    let _ = pad.update(app, |view, cx| view.toggle_attached_collapse(mount, window, cx));
                });
            }));
        let pad_to_close = view.clone();
        let close_button = Button::new("calculation-pad-floating-close")
            .label("×")
            .accessibility_label("Close Calculation Pad")
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .disabled(close_disabled)
            .on_click(cx.listener(move |_, _, window, cx| {
                let pad = pad_to_close.clone();
                window.defer(cx, move |window, cx| {
                    let _ = pad.update(cx, |view, cx| {
                        view.close_from_floating_frame(mount, window, cx)
                    });
                });
            }));
        let focused = view.read(cx).owns_floating_focus(window, cx);
        let title_bar = div()
            .id("calculation-pad-floating-titlebar")
            .role(Role::Group)
            .aria_label("Calculation Pad title bar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .w_full()
            .h(px(ATTACHED_TITLE_HEIGHT))
            .px(px(metrics.panel_padding))
            .bg(appearance::to_hsla(if focused { palette.control_active_fill } else { palette.panel_surface }))
            .text_color(appearance::to_hsla(palette.primary_text))
            .child(collapse_button)
            .child(title_drag_region)
            .child(close_button);
        let key = floating_workspace::CALCULATION_PAD_WINDOW;
        let escape_action_pad = view.clone();
        let escape_key_pad = view.clone();
        let resize_handle = div()
            .id("calculation-pad-floating-resize-handle")
            .absolute()
            .right_0()
            .bottom_0()
            .size(px(26.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Calculation Pad window")
            .key_context("CalculationPad")
            .track_focus(&resize_focus)
            .tab_index(0)
            .bg(appearance::to_hsla(palette.panel_surface))
            .text_color(appearance::to_hsla(palette.accent))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                    root.begin_floating_workspace_pointer_capture(
                        &resize_mouse_down,
                        event.position,
                        window,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
            .capture_action(cx.listener(move |_, _: &gpui_kit::base::input::Escape, window, cx| {
                if escape_action_pad.read(cx).has_escape_state(mount) {
                    let pad = escape_action_pad.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = pad.update(cx, |view, cx| {
                            if view.floating_mount_is_current(mount) {
                                view.handle_escape(window, cx, false);
                            }
                        });
                    });
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(move |_, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held
                    && escape_key_pad.read(cx).has_escape_state(mount)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    let pad = escape_key_pad.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = pad.update(cx, |view, cx| {
                            if view.floating_mount_is_current(mount) {
                                view.handle_escape(window, cx, false);
                            }
                        });
                    });
                }
            }))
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
            }))
            .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
        let frame = floating_workspace::floating_frame(
            SharedString::from("calculation-pad-floating-frame"),
            SharedString::from("Calculation Pad floating window"),
            fitted.relative_to(workspace_origin),
            appearance::to_hsla(palette.window_surface),
            appearance::to_hsla(if focused {
                palette.focus
            } else {
                palette.control_border
            }),
            metrics.corner_radius,
            title_bar,
            div()
                .id("calculation-pad-floating-content")
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_hidden()
                .when(!collapsed, |body| body.child(
                    div()
                        .id("calculation-pad-floating-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h(px(0.0))
                        .min_w(px(0.0))
                        .overflow_y_scroll()
                        .track_scroll(&body_scroll)
                        .child(view.clone()),
                ).child(resize_handle)),
        )
        .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
            root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
        }))
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
            root.capture_root_pointer_down(cx);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_workspace_window(key, mount, window, cx);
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
        .into_any_element();
        Some(frame)
    }
}

impl CalculationPadView {
    #[inline(never)]
    fn render_calculation_controls(
        &self,
        basis: Option<EvaluationBasis>,
        policy: Option<CalculationPolicy>,
        calculating: bool,
        blocked: bool,
        draft: &jump::Draft,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut controls = div().flex().items_center()
            .gap(px(appearance::current(cx).metrics.item_spacing_x));
        if policy == Some(CalculationPolicy::Manual) {
            controls = controls.child(self.jump.wrap(JumpRole::Calculate,
                Button::new("calculation-pad-calculate").label("Calculate").small().compact()
                    .track_focus(self.jump.button(JumpRole::Calculate))
                    .disabled(blocked || calculating || basis.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.parent_actions_available(window, cx) {
                            return;
                        }
                        if let Some(session) = view.session.as_mut()
                            && session.evaluation_basis() == basis
                            && session.document_options().is_some_and(|o| o.calculation == CalculationPolicy::Manual)
                        {
                            session.request_calculate();
                            view.revoke_copy();
                            cx.notify();
                        }
                    })),
                draft, cx,
            ));
        }
        if calculating {
            controls = controls.child(self.jump.wrap(JumpRole::Cancel,
                Button::new("calculation-pad-cancel").label("Cancel").small().compact()
                    .track_focus(self.jump.button(JumpRole::Cancel))
                    .disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.parent_actions_available(window, cx) {
                            return;
                        }
                        if let Some(basis) = basis
                            && let Some(session) = view.session.as_mut()
                            && session.evaluation_basis() == Some(basis)
                            && session.evaluation_status() == calculation_pad::EvaluationStatus::Pending
                        {
                            session.cancel_calculation(basis);
                            view.revoke_copy();
                            cx.notify();
                        }
                    })),
                draft, cx,
            ));
        }
        controls
    }

    #[inline(never)]
    fn render_documents(
        &self,
        receipt: DocumentPanelReceipt,
        controls_pending: bool,
        jump_draft: &jump::Draft,
        cx: &mut Context<Self>,
    ) -> Div {
        let width = match receipt.panel {
            DocumentPanel::Chooser => 380.0,
            DocumentPanel::SaveAs => 560.0,
            DocumentPanel::Closed => 0.0,
        };
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .max_w(px(width))
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .p_2();

        match receipt.panel {
            DocumentPanel::Chooser => {
                let refresh_receipt = receipt.clone();
                let hide_receipt = receipt.clone();
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(Label::new("Saved Calculation Pads")),
                        )
                        .child(
                            self.jump.wrap(JumpRole::DocumentsRefresh, Button::new("pad-doc-refresh")
                                .label("Refresh")
                                .small()
                                .track_focus(self.jump.button(JumpRole::DocumentsRefresh))
                                .tab_stop(true)
                                .disabled(controls_pending || self.format.busy)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.document_panel_receipt_is_current(
                                        &refresh_receipt,
                                        window,
                                        cx,
                                    )
                                    {
                                        view.document_command(
                                            DocumentCommand::List,
                                            refresh_receipt.basis,
                                            refresh_receipt.pending,
                                            refresh_receipt.document_revision,
                                            window,
                                            cx,
                                        );
                                    }
                                })), jump_draft, cx),
                        )
                        .child(
                            self.jump.wrap(JumpRole::DocumentsHide, Button::new("pad-doc-hide")
                                .label("Hide")
                                .track_focus(&self.document_hide_focus)
                                .tab_stop(true)
                                .small()
                                .disabled(self.transition_pending || self.document_lease.is_some())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.dismiss_document_panel(&hide_receipt, window, cx);
                                })), jump_draft, cx),
                        ),
                );
                if self.documents.is_empty() {
                    panel = panel.child(Label::new("No saved pads yet."));
                } else {
                    let mut rows = div()
                        .id("calculation-pad-saved-documents")
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w(px(0.0))
                        .gap_1()
                        .max_h(px(160.0))
                        .overflow_y_scroll()
                        .track_scroll(&self.documents_scroll);
                    for (index, document) in self.documents.iter().enumerate() {
                        let id = document.id;
                        let open_receipt = receipt.clone();
                        rows = rows.child(
                            self.jump.document_item(saved_document_button(document)
                                .disabled(controls_pending || self.format.busy)
                                .tab_stop(true)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.document_panel_receipt_is_current(
                                        &open_receipt,
                                        window,
                                        cx,
                                    )
                                    {
                                        view.document_command(
                                            DocumentCommand::Open(id),
                                            open_receipt.basis,
                                            open_receipt.pending,
                                            open_receipt.document_revision,
                                            window,
                                            cx,
                                        );
                                    }
                                })), document, index, !controls_pending && !self.format.busy, jump_draft, cx),
                        );
                    }
                    panel = panel.child(rows);
                }
            }
            DocumentPanel::SaveAs => {
                panel = panel.child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Label::new("Save Calculation Pad As")),
                );
                let save_receipt = receipt.clone();
                let cancel_receipt = receipt.clone();
                panel = panel.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(Label::new("Document name"))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(120.0))
                                .child(
                                    self.jump.wrap(JumpRole::SaveName, Input::new(&self.save_name)
                                        .aria_label("Document name")
                                        .readonly(
                                            self.format.busy
                                                || self.transition_pending
                                                || self.document_lease.is_some(),
                                        ), jump_draft, cx),
                                ),
                        )
                        .child(
                            self.jump.wrap(JumpRole::SaveCopy, Button::new("pad-save-copy")
                                .label("Save Copy")
                                .track_focus(self.jump.button(JumpRole::SaveCopy))
                                .tab_stop(true)
                                .disabled(
                                    self.format.busy
                                        || self.transition_pending
                                        || self.document_lease.is_some(),
                                )
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.document_panel_receipt_is_current(
                                        &save_receipt,
                                        window,
                                        cx,
                                    )
                                    {
                                        let name = view.save_name.read(cx).value().to_string();
                                        view.document_command(
                                            DocumentCommand::SaveAs(name),
                                            save_receipt.basis,
                                            save_receipt.pending,
                                            save_receipt.document_revision,
                                            window,
                                            cx,
                                        );
                                    }
                                })), jump_draft, cx),
                        )
                        .child(
                            self.jump.wrap(JumpRole::SaveCancel, Button::new("pad-save-copy-cancel")
                                .label("Cancel")
                                .track_focus(self.jump.button(JumpRole::SaveCancel))
                                .tab_stop(true)
                                .disabled(self.transition_pending || self.document_lease.is_some())
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.dismiss_document_panel(&cancel_receipt, window, cx);
                                })), jump_draft, cx),
                        ),
                );
            }
            DocumentPanel::Closed => {}
        }
        panel
    }

    #[inline(never)]
    fn render_document_decision(
        &self,
        receipt: DocumentPanelReceipt,
        jump_draft: &jump::Draft,
        cx: &mut Context<Self>,
    ) -> Div {
        let description = match receipt.pending {
            Some(calculation_pad::PendingTransition::New) => "Save changes before creating a new pad?",
            Some(calculation_pad::PendingTransition::Open(_)) => "Save changes before opening the selected pad?",
            Some(calculation_pad::PendingTransition::Close) => "Save changes before closing the Calculation Pad?",
            None => return div(),
        };
        let metrics = appearance::current(cx).metrics;
        let mut actions = div().flex().flex_wrap().gap(px(metrics.item_spacing_x));
        for (index, key, label, choice, role) in [
            (0, "pad-decision-save", "Save", calculation_pad::TransitionDecision::Save, JumpRole::DecisionSave),
            (1, "pad-decision-discard", "Discard", calculation_pad::TransitionDecision::Discard, JumpRole::DecisionDiscard),
            (2, "pad-decision-cancel", "Keep Editing", calculation_pad::TransitionDecision::Cancel, JumpRole::DecisionKeep),
        ] {
            let action_receipt = receipt.clone();
            actions = actions.child(self.jump.wrap(role, Button::new(key).label(label).small().h(px(28.0))
                .debug_selector(|| key.to_owned())
                .track_focus(&self.document_decision_focus[index])
                .tab_stop(true)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.document_panel_receipt_is_current(&action_receipt, window, cx)
                        && action_receipt.panel == DocumentPanel::Closed
                    {
                        view.document_command(
                            DocumentCommand::Resolve(choice),
                            action_receipt.basis,
                            action_receipt.pending,
                            action_receipt.document_revision,
                            window,
                            cx,
                        );
                    }
                })), jump_draft, cx));
            if index == 0 && receipt.conflict.is_some() {
                let conflict_receipt = receipt.clone();
                actions = actions.child(self.jump.wrap(JumpRole::DecisionSaveAs,
                    Button::new("pad-decision-save-as").label("Save As…").small().h(px(28.0))
                        .track_focus(&self.document_decision_focus[DOCUMENT_SAVE_AS_FOCUS_INDEX])
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if conflict_receipt.conflict.is_some()
                                && conflict_receipt.pending.is_some()
                                && view.document_panel_receipt_is_current(&conflict_receipt, window, cx)
                            {
                                view.set_document_panel(DocumentPanel::SaveAs);
                                view.focus_content(window, cx);
                                cx.notify();
                            }
                        })), jump_draft, cx));
            }
        }
        let target = match self.presentation {
            calculation_pad_host::Presentation::Attached => calculation_pad_host::Presentation::Popout,
            calculation_pad_host::Presentation::Popout => calculation_pad_host::Presentation::Attached,
        };
        let host_label = if target == calculation_pad_host::Presentation::Popout { "Pop Out" } else { "Dock" };
        let host_receipt = receipt.clone();
        let host_button = self.jump.wrap(JumpRole::DecisionHost, Button::new("pad-decision-change-window").label(host_label).small().h(px(28.0))
            .debug_selector(|| "pad-decision-change-window".to_owned())
            .track_focus(&self.document_decision_focus[DOCUMENT_HOST_FOCUS_INDEX])
            .tab_stop(true)
            .disabled(!self.transition_work_ready() || self.rename.is_open())
            .on_click(cx.listener(move |view, _, window, cx| {
                if host_receipt.panel == DocumentPanel::Closed && host_receipt.pending.is_some()
                    && view.document_panel_receipt_is_current(&host_receipt, window, cx)
                {
                    view.request_transition(target, window, cx);
                }
            })), jump_draft, cx);
        layout::inline_card(cx)
            .self_start().max_w_full().flex_shrink_0()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(Label::new("Unsaved changes").id("pad-decision-title")
                .text_size(px(metrics.body_text_size))))
            .child(Label::new(description).id("pad-decision-description")
                .text_size(px(metrics.body_text_size)))
            .child(actions)
            .child(host_button)
    }

    fn render_document_conflict(
        &self,
        receipt: DocumentPanelReceipt,
        jump_draft: &jump::Draft,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(id) = receipt.conflict else { return div(); };
        let metrics = appearance::current(cx).metrics;
        let mut actions = div().flex().flex_wrap().gap(px(metrics.item_spacing_x));
        for (index, key, label, role) in [
            (0, "pad-conflict-reload", "Reload saved version…", JumpRole::ConflictReload),
            (DOCUMENT_SAVE_AS_FOCUS_INDEX, "pad-conflict-save-as", "Save As…", JumpRole::ConflictSaveAs),
            (2, "pad-conflict-keep", "Keep Editing", JumpRole::ConflictKeep),
        ] {
            let action = receipt.clone();
            actions = actions.child(self.jump.wrap(role,
                Button::new(key).label(label).small().h(px(28.0))
                    .debug_selector(|| key.to_owned())
                    .track_focus(&self.document_decision_focus[index])
                    .tab_stop(true)
                    .disabled(self.document_lease.is_some() || self.document_commands_busy() || self.transition_pending)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if action.conflict != Some(id) || action.pending.is_some()
                            || !view.document_panel_receipt_is_current(&action, window, cx)
                            || view.document_lease.is_some()
                        {
                            return;
                        }
                        match index {
                            0 => view.document_command(DocumentCommand::Open(id), action.basis, None, action.document_revision, window, cx),
                            DOCUMENT_SAVE_AS_FOCUS_INDEX => {
                                let name = view.session.as_ref().and_then(|session| session.current_name()).unwrap_or_default().to_owned();
                                view.save_name.update(cx, |input, cx| input.set_value(name, window, cx));
                                view.set_document_panel(DocumentPanel::SaveAs);
                                view.focus_content(window, cx);
                                cx.notify();
                            }
                            _ => { view.dismiss_document_conflict(&action, window, cx); }
                        }
                    })), jump_draft, cx));
        }
        layout::inline_card(cx).self_start().max_w_full().flex_shrink_0()
            .child(Label::new("The saved version changed on disk.").text_size(px(metrics.body_text_size)))
            .child(Label::new("Save As keeps this draft.").text_size(px(metrics.body_text_size)))
            .child(actions)
    }

    fn render_document_usage(
        &mut self,
        usage: calculation_pad::CalculationPadUsageSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let limits = usage.profile_limits;
        let bytes_status = document_usage_limit_status(
            usage.source_bytes,
            limits.bytes,
            " near limit",
            " over limit",
        );
        let rows_status = document_usage_limit_status(
            usage.physical_rows,
            limits.lines,
            " near limit",
            " over limit",
        );
        let title = format!(
            "Document Usage ({:?}) · {} / {} bytes{} · {} / {} rows{}",
            usage.profile,
            usage.source_bytes,
            limits.bytes,
            bytes_status,
            usage.physical_rows,
            limits.lines,
            rows_status,
        );
        let expanded = self.document_usage_expanded;
        let disclosure = Button::new("calculation-pad-document-usage-disclosure")
            .small()
            .text()
            .w_full()
            .h(px(20.0))
            .accessibility_label(if expanded {
                "Collapse Document Usage details"
            } else {
                "Expand Document Usage details"
            })
            .on_click(cx.listener(|view, _, window, cx| {
                if view.open
                    && !view.transition_pending
                    && view.document_panel == DocumentPanel::Closed
                    && view.mount.is_current()
                    && view.current(window, cx)
                {
                    view.document_usage_expanded = !view.document_usage_expanded;
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_start()
                    .gap(px(1.0))
                    .child(
                        Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size_2(),
                    )
                    .child(Label::new(title)),
            );
        let mut panel = div()
            .id("calculation-pad-document-usage")
            .flex()
            .flex_col()
            .min_w_0()
            .child(disclosure);
        if expanded {
            let details = usage.limit_details;
            let line = |id: &'static str, label: &str, used: usize, limit: usize| {
                let status = document_usage_limit_status(
                    used,
                    limit,
                    " · approaching limit",
                    " · over limit",
                );
                Label::new(format!("{label}: {used} / {limit}{status}"))
                    .id(id)
                    .text_size(px(12.0))
                    .text_color(if status.is_empty() {
                        cx.theme().foreground
                    } else {
                        cx.theme().warning
                    })
            };
            let mut counts = div().flex().flex_col().gap(px(0.0)).pl_4();
            counts = counts
                .child(line(
                    "calculation-pad-document-usage-source-bytes",
                    "Source bytes",
                    usage.source_bytes,
                    limits.bytes,
                ))
                .child(line(
                    "calculation-pad-document-usage-physical-rows",
                    "Physical rows",
                    usage.physical_rows,
                    limits.lines,
                ));
            if usage.source_bytes > limits.bytes || usage.physical_rows > limits.lines {
                let guidance = match usage.profile {
                    DocumentProfile::Standard => "Reduce the source, or choose Extended document under Config Menu → Calculation. Source remains editable and saveable.",
                    DocumentProfile::Extended => "Reduce the source to evaluate it. Source remains editable and saveable within the absolute admission limit.",
                };
                counts = counts.child(
                    Label::new(guidance)
                        .text_size(px(12.0))
                        .text_color(cx.theme().warning),
                );
            }
            counts = match usage.counter_availability {
                calculation_pad::EvaluationCounterAvailability::Available(counters) => counts
                    .child(line(
                        "calculation-pad-document-usage-work-units",
                        "Work units",
                        counters.work_units,
                        details.max_work_units,
                    ))
                    .child(line(
                        "calculation-pad-document-usage-vector-component-work",
                        "Vector component work",
                        counters.vector_component_work,
                        details.max_vector_component_work,
                    ))
                    .child(line(
                        "calculation-pad-document-usage-loop-iterations",
                        "Loop iterations",
                        counters.loop_iterations,
                        details.max_loop_iterations,
                    )),
                calculation_pad::EvaluationCounterAvailability::CurrentEvaluationWithoutUsage => {
                    counts.child(Label::new(format!(
                        "Evaluation counters unavailable for this source (limits: {} work units, {} loop iterations).",
                        details.max_work_units, details.max_loop_iterations
                    )).text_size(px(12.0)))
                }
                calculation_pad::EvaluationCounterAvailability::AwaitingCurrentEvaluation => {
                    counts.child(Label::new(format!(
                        "Evaluation counters unavailable until current calculation completes (limits: {} work units, {} loop iterations).",
                        details.max_work_units, details.max_loop_iterations
                    )).text_size(px(12.0)))
                }
            };
            let limit_line = |id: &'static str, text: String| {
                Label::new(text)
                    .id(id)
                    .text_size(px(12.0))
                    .line_height(px(14.0))
                    .text_color(cx.theme().muted_foreground)
            };
            let mut limits = div().flex().flex_col().gap(px(4.0)).pl_4();
            limits = limits
                .child(limit_line("calculation-pad-document-usage-source-admission", format!(
                    "Absolute source admission: {} bytes / {} rows",
                    details.absolute_source_bytes, details.absolute_source_rows
                )))
                .child(limit_line("calculation-pad-document-usage-storage-envelopes", format!(
                    "Saved document / recovery envelopes: {} / {} bytes",
                    details.saved_document_envelope_bytes, details.saved_recovery_envelope_bytes
                )))
                .child(limit_line("calculation-pad-document-usage-undo-history", format!(
                    "Undo history: {} bytes / {} entries",
                    details.undo_history_bytes, details.undo_history_entries
                )))
                .child(limit_line("calculation-pad-document-usage-expression-limits", format!(
                    "Ordinary expression: {} bytes; vector literal expression: {} bytes; nesting: {}",
                    details.ordinary_expression_bytes,
                    details.vector_literal_expression_bytes,
                    details.expression_nesting
                )))
                .child(limit_line("calculation-pad-document-usage-identifier-limits", format!(
                    "Identifiers: {} per document / {} per expression; name: {} bytes",
                    details.identifiers_per_document,
                    details.identifiers_per_expression,
                    details.identifier_name_bytes
                )))
                .child(limit_line("calculation-pad-document-usage-range-vector-limits", format!(
                    "Range / sequence elements: {}; vector components: {}; vector parse work: {}",
                    details.range_sequence_elements,
                    details.vector_components,
                    details.vector_parse_work
                )))
                .child(limit_line("calculation-pad-document-usage-nesting-limits", format!(
                    "Loop nesting: {}; control block nesting: {}",
                    details.loop_nesting, details.control_block_nesting
                )))
                .child(limit_line("calculation-pad-document-usage-exact-limits", format!(
                    "Exact number: {} bits / {} decimal places",
                    details.exact_number_bits, details.exact_number_decimal_places
                )))
                .child(limit_line("calculation-pad-document-usage-function-limits", format!(
                    "Functions: {} definitions / {} parameters / {} call depth",
                    details.function_definitions,
                    details.function_parameters_per_definition,
                    details.function_call_depth
                )));
            panel = panel
                .child(counts)
                .child(limits)
                .child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .mt(px(12.0))
                        .mb(px(9.0))
                        .bg(cx.theme().border),
                );
        }
        if let Some(status) = self.format.document_usage.status.as_ref() {
            panel = panel.child(
                Label::new(status.clone())
                    .text_size(px(12.0))
                    .text_color(cx.theme().warning),
            );
        }
        panel.into_any_element()
    }

    #[inline(never)]
    fn render_results(
        &mut self,
        mut panel: Stateful<Div>,
        displayed: Option<Arc<calculation_pad::SessionEvaluation>>,
        max_height: f32,
        source_line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some(evaluation) = displayed else {
            self.last_source_result_reveal = None;
            self.result_focus.clear();
            if self.result_menu.is_none() {
                self.result_context = None;
            }
            return panel;
        };
        let eligible_rows = evaluation.lines.iter()
            .filter(|row| !matches!(row.outcome, LineOutcome::Blank | LineOutcome::Comment));
        let current_lines = eligible_rows.clone().map(|row| row.id).collect::<HashSet<_>>();
        self.result_focus.retain(|id, _| current_lines.contains(id));
        if let Some(diagnostic) = &evaluation.diagnostic {
            panel = panel.child(Label::new(format!("Document error: {diagnostic}")));
        }
        let mut rows = div()
            .id("calculation-pad-results")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(max_height))
            .overflow_y_scroll()
            .track_scroll(&self.results_scroll);
        let basis = evaluation.basis;
        let metrics = appearance::current(cx).metrics;
        let reveal = source_line.and_then(|index| {
            eligible_rows.clone().enumerate()
                .find(|(_, row)| row.line_index == index)
                .map(|(position, row)| (position, (basis, row.id)))
        });
        let reveal_target = reveal.map(|(_, target)| target);
        if source_line.is_some() && self.last_source_result_reveal != reveal_target {
            self.last_source_result_reveal = reveal_target;
            if let Some((position, _)) = reveal {
                // Scroll once for a new caret row. A repaint must preserve manual scrolling.
                self.results_scroll.scroll_to_item(position);
            }
        }
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        let compact = evaluation.lines.len() > calculation_pad::MAX_SOURCE_LINES;
        for (position, row) in eligible_rows.enumerate() {
            let id = row.id;
            let mouse_mount = self.mount.clone();
            let key_mount = mouse_mount.clone();
            let click_mount = mouse_mount.clone();
            let row_focus = self.result_focus.entry(id).or_insert_with(|| cx.focus_handle()).clone();
            let highlighted = row_focus.is_focused(window)
                || source_line == Some(row.line_index);
            let selection_fill = appearance::to_hsla(appearance::current(cx).palette.selection_fill);
            let click_focus = row_focus.clone();
            let key_focus = row_focus.clone();
            let Some(value) = result_text(&row.outcome, self.format.display()) else { continue; };
            let compact_text = compact.then(|| compact_result_text(row, &value));
            let color = match row.outcome {
                LineOutcome::Error(_) => cx.theme().danger,
                LineOutcome::Value(_) => cx.theme().foreground,
                _ => cx.theme().muted_foreground,
            };
            let references = (!row.dependency_indices.is_empty()).then(|| {
                let refs = row.dependency_indices.iter().map(|index| format!("r{}", index + 1))
                    .collect::<Vec<_>>().join(", ");
                Label::new(format!("uses {refs}")).text_color(cx.theme().muted_foreground)
            });
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("calculation-pad-result-{basis:?}-{}", id.get())))
                    .track_focus(&row_focus)
                    .tab_stop(true)
                    .role(Role::Button)
                    .aria_label(compact_text.clone().unwrap_or_else(|| format!("Result {}: {value}", row.line_index + 1)))
                    .flex()
                    .flex_shrink_0()
                    .when(!compact, |row| row.flex_wrap())
                    .items_center()
                    .gap_1()
                    .w_full()
                    .min_h(px(if compact { 36. } else { 42. }))
                    .px_2()
                    .py_1()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .when(highlighted, |row| row.bg(selection_fill.opacity(0.4)))
                    .focus_visible({ let ring = cx.theme().ring; move |style| style.border_color(ring) })
                    .when_some(compact_text, |row, text| {
                        let tooltip = text.clone();
                        row.tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone())).into()
                        })
                        .child(Label::new(text).text_color(color).text_size(px(metrics.body_text_size))
                            .line_height(px(metrics.line_height)).min_w_0().flex_1().truncate())
                    })
                    .when(!compact, |container| {
                        container.child(Label::new(format!("r{}", row.line_index + 1)))
                            .children(row.assignment_name.as_ref().map(|name| Label::new(name.clone())))
                            .children(references)
                            .child(Label::new(value).text_color(color).text_size(px(metrics.body_text_size))
                                .line_height(px(metrics.line_height)).min_w_0().flex_1().whitespace_normal())
                    })
                    .on_mouse_down(MouseButton::Left, cx.listener(move |_, _, window, cx| {
                        click_focus.focus(window, cx);
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.select_result_source(basis, id, &click_mount, revision, window, cx);
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        if view.open_result_menu(basis, id, &mouse_mount, revision, event.position, false, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    }))
                    .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        if !event.is_held && modifiers == Modifiers::default()
                            && matches!(event.keystroke.key.as_str(), "enter" | "space")
                            && key_focus.is_focused(window)
                            && view.select_result_source(basis, id, &key_mount, revision, window, cx)
                        {
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        if event.is_held || event.keystroke.key != "f10" || !modifiers.shift
                            || modifiers.control || modifiers.alt || modifiers.platform
                            || !key_focus.is_focused(window)
                        {
                            return;
                        }
                        let Some(anchor) = view.results_scroll.bounds_for_item(position)
                            .and_then(|bounds| result_menu_keyboard_anchor(
                                bounds, view.results_scroll.bounds(), view.results_scroll.offset(),
                            ))
                        else {
                            return;
                        };
                        if view.open_result_menu(basis, id, &key_mount, revision, anchor, true, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    })),
            );
        }
        panel.child(rows)
    }
}
impl Render for CalculationPadView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || (!window.is_window_active() && !self.inspector.file_choosing()) {
            self.revoke_inspector_file();
        }
        self.auto_close_delimiter_gate.set(false);
        let watch_host_authority = self.host_authority_receipt();
        let watch_pad_focus = self.editor.focus_handle(cx);
        let editor_background = appearance::to_hsla(appearance::current(cx).palette.window_surface);
        self.editor.update(cx, |editor, cx| {
            editor.set_line_number_gutter_background(Some(editor_background), cx);
        });
        let current_source_colors = SourceSyntaxColors::current(cx);
        if self.source_colors != current_source_colors {
            // Decorations store concrete theme colors; only rebuild spans after a palette change.
            self.source_colors = current_source_colors;
            let source = self.editor.read(cx).value().to_string();
            let decorations = source_syntax_decorations(&source, current_source_colors);
            self.editor.update(cx, |editor, cx| editor.set_decorations(decorations, cx));
        }
        let mono_font_family = cx.theme().mono_font_family.clone();
        let pad_metrics = appearance::current(cx).metrics;
        let mono_font_size = px(pad_metrics.body_text_size);
        let source_line_height = px(pad_metrics.line_height * (20.0 / 18.0));
        let Some(session) = self.session.as_mut() else {
            self.jump.invalidate();
            return div().id("calculation-pad-busy").key_context("CalculationPad").track_focus(&self.focus)
                .capture_action(cx.listener(|_, _: &CalculationPadGoToLine, _, cx| cx.stop_propagation()))
                .flex().flex_col().gap_2()
                .child(Label::new("Calculation Pad"))
                .child(Textarea::new(&self.editor)
                    .small()
                    .bg(editor_background)
                    .font_family(mono_font_family.clone())
                    .text_size(mono_font_size)
                    .line_height(source_line_height)
                    .readonly(true)
                    .aria_label("Calculation Pad source"))
                .child(Label::new("Working with the saved Pad…")).into_any_element();
        };
        session.advance_automatic();
        let scheduled_recovery = self.open && self.recovery.schedule(session);
        if scheduled_recovery {
            let view = cx.entity().downgrade();
            let timer = cx.background_executor().timer(Duration::from_millis(420));
            cx.spawn(async move |_, cx| {
                timer.await;
                let _ = view.update(cx, |_, cx| cx.notify());
            }).detach();
        }
        let canonical_source = session.source().map(str::to_owned);
        let document_incarnation = session.document_incarnation();
        let source_revision = session.revision();
        let basis = session.evaluation_basis();
        let displayed = session.displayed_evaluation();
        let document_usage_snapshot = session.document_usage();
        let source_lines = canonical_source.as_deref().map_or(0, |source| source.lines().count());
        let status = session.evaluation_status();
        let calculating = status == calculation_pad::EvaluationStatus::Pending;
        let policy = session.document_options().map(|options| options.calculation);
        let pending = session.pending_transition();
        let host_transition_pending = self.transition_pending;
        let split_saving = self.split.saving();
        let controls_pending = pending.is_some() || host_transition_pending || self.recovery.busy();
        let document_panel_open = self.document_panel != DocumentPanel::Closed;
        let rename_open = self.rename.is_open();
        let parent_controls_pending = controls_pending || document_panel_open || rename_open;
        let document_revision = self.document_revision;
        let name = session.current_name().unwrap_or("Untitled").to_owned();
        let dirty = session.is_dirty();
        let stale = displayed
            .as_ref()
            .is_some_and(|result| Some(result.basis) != basis);
        self.editable_inputs.reset_for_document(document_incarnation);
        let editable_inputs_panel = if self.editable_inputs.visible() {
            match (self.editable_inputs.snapshot(session), watch_host_authority.clone()) {
                (Ok(snapshot), Some(host)) => Some(self.editable_inputs.render(
                    snapshot,
                    session,
                    self.open && !parent_controls_pending && !self.pending_copy && !self.admission.is_fenced(),
                    inputs::Receipt::new(host, self.presentation_epoch, document_revision),
                    window,
                    cx,
                )),
                (Err(message), _) => Some(Label::new(message).text_color(cx.theme().warning).into_any_element()),
                (_, None) => None,
            }
        } else {
            None
        };
        self.watches.reset_for_document(document_incarnation, window, cx);
        let output_watches_panel = if self.watches.visible() {
            if let (Some(snapshot), Some(host)) = (session.output_watches(), watch_host_authority) {
                let watches_enabled = self.open && !parent_controls_pending && !self.pending_copy
                    && !self.admission.is_fenced();
                let formatted_copy_enabled = !self.format.busy && !self.format.uncertain
                    && !self.format.dirty() && self.format.baseline.is_some();
                Some(self.watches.render(
                    snapshot,
                    self.format.display(),
                    self.format.revision,
                    watches_enabled,
                    formatted_copy_enabled,
                    watches::Receipt::new(host, watch_pad_focus.clone(), self.presentation_epoch, document_revision),
                    window,
                    cx,
                ))
            } else { None }
        } else { None };
        let mut separator_inset: f32 = if rename_open || document_panel_open || pending.is_some() {
            0.0
        } else if editable_inputs_panel.is_some() || output_watches_panel.is_some() {
            7.0
        } else {
            14.0
        };
        let close_mount = self.mount.clone();
        let mut panel = div()
            .id("calculation-pad")
            .key_context("CalculationPad")
            .track_focus(&self.focus)
            .capture_action(cx.listener(|view, action: &rename::RenameClickedVariable, window, cx| {
                view.open_clicked_rename(action, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|view, _: &CalculationPadGoToLine, window, cx| {
                if view.pad_child_focus_is_current(window, cx) {
                    if view.parent_actions_available(window, cx) {
                        view.open_goto(window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Search, window, cx| {
                if view.pad_child_focus_is_current(window, cx) {
                    if view.parent_actions_available(window, cx) {
                        view.open_find(false, window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Replace, window, cx| {
                if view.pad_child_focus_is_current(window, cx) {
                    if view.parent_actions_available(window, cx) {
                        view.open_find(true, window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                if view.handle_escape(window, cx, false) { cx.stop_propagation(); }
            }))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if pad_close_shortcut(&event.keystroke.key, event.keystroke.modifiers)
                    && close_mount.is_current() && close_mount.matches(&view.mount)
                    && view.owns_floating_focus(window, cx) && view.current(window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.is_held || view.close_button_disabled() || view.document_lease.is_some()
                        || view.split.drag.is_some() || view.config_menu.is_some() || view.result_menu.is_some()
                        || view.completion_receipt.is_some() || view.text_composition_active(window, cx)
                        || view.reference.as_ref().is_some_and(|child| child.read(cx).blocks_pad_shortcut(false, cx))
                    {
                        return;
                    }
                    if let Some(session) = &view.session
                        && session.source() == Some(view.editor.read(cx).value().as_str())
                    {
                        view.document_command(DocumentCommand::Close, session.evaluation_basis(),
                            None, view.document_revision, window, cx);
                    }
                    return;
                }
                if view.handle_precision_menu_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                let handled_rename = !event.is_held && match event.keystroke.key.as_str() {
                    "f2" if modifiers == Modifiers::default() => view.open_rename_at_caret(window, cx),
                    "f10" if modifiers == (Modifiers { shift: true, ..Modifiers::default() }) => {
                        view.open_rename_keyboard_menu(window, cx)
                    }
                    _ => false,
                };
                if handled_rename {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held {
                    if view.handle_escape(window, cx, false) {
                        window.prevent_default(); cx.stop_propagation();
                    }
                }
            }))
            .capture_action(cx.listener(|view, action: &gpui_kit::base::input::Enter, window, cx| {
                // Action dispatch supplies the actual host window. A retained
                // view's subscribe_in window can still be its previous host.
                if view.handle_goto_enter(action, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if !action.secondary && (
                    view.prepare_source_fold_edit(folds::BoundaryEdit::Enter, window, cx)
                    || (!action.shift && view.apply_source_smart_enter(window, cx))
                ) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Backspace, window, cx| {
                if view.prepare_source_fold_edit(folds::BoundaryEdit::Backspace, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Delete, window, cx| {
                if view.prepare_source_fold_edit(folds::BoundaryEdit::Delete, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Undo, window, cx| {
                if !view.recovery.busy() && !view.rename.is_open() && view.document_panel == DocumentPanel::Closed
                    && view.editor.focus_handle(cx).is_focused(window)
                    && view.current(window, cx)
                    && view.session.as_ref().is_some_and(|session| session.pending_transition().is_none()) {
                    view.revoke_copy();
                    if view.folds.clear_collapsed() {
                        view.project_source_folds(cx);
                    }
                    view.replay_source_history(true, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::SelectAll, window, cx| {
                if !view.recovery.busy()
                    && !view.rename.is_open()
                    && view.document_panel == DocumentPanel::Closed
                    && view.editor.focus_handle(cx).is_focused(window)
                    && view.current(window, cx)
                    && view.session.as_ref().is_some_and(|session| session.pending_transition().is_none())
                    && !view.editor.read(cx).has_active_composition()
                    && view.folds.clear_collapsed()
                {
                    view.project_source_folds(cx);
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Redo, window, cx| {
                if !view.recovery.busy() && !view.rename.is_open() && view.document_panel == DocumentPanel::Closed
                    && view.editor.focus_handle(cx).is_focused(window)
                    && view.current(window, cx)
                    && view.session.as_ref().is_some_and(|session| session.pending_transition().is_none()) {
                    view.revoke_copy();
                    if view.folds.clear_collapsed() {
                        view.project_source_folds(cx);
                    }
                    view.replay_source_history(false, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .gap_2()
            .p(px(9.0))
            .w_full()
            .min_w(px(0.0))
            ;
        // A document decision owns the body. Keep the tools' retained inputs,
        // but remove their controls from hit testing, tab order and accessibility.
        let surface = document_surface_with_conflict(self.document_panel, pending, self.document_conflict);
        if surface != DocumentSurface::Source {
            self.set_completion_receipt(None, window, cx);
            self.body_reveal = None;
            let jump_draft = self.begin_pad_jump(window, cx);
            let content = match surface {
                DocumentSurface::Decision => self.document_transition_receipt()
                    .map(|receipt| self.render_document_decision(receipt, &jump_draft, cx)),
                DocumentSurface::SaveAs | DocumentSurface::Chooser => self.document_panel_receipt()
                    .map(|receipt| self.render_documents(receipt, controls_pending || self.document_lease.is_some(), &jump_draft, cx)),
                DocumentSurface::Conflict => self.document_panel_receipt()
                    .map(|receipt| self.render_document_conflict(receipt, &jump_draft, cx)),
                DocumentSurface::Source => None,
            };
            return panel.flex_shrink_0()
                .child(content.unwrap_or_else(|| div().child("Waiting for the Calculation Pad window…")))
                .children(self.message.clone().map(|message| Label::new(message).id("pad-document-message")))
                .children(self.jump.publish(jump_draft, jump::PublisherSurface::Pad, cx))
                .into_any_element();
        }
        let completion_receipt = self.prepare_completion_receipt(window, cx);
        self.set_completion_receipt(completion_receipt.clone(), window, cx);
        let jump_draft = self.begin_pad_jump(window, cx);
        let config_mount = self.mount.clone();
        let config_bounds = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let measure_config_bounds = config_bounds.clone();
        let metrics = appearance::current(cx).metrics;
        let toolbar = div().flex().flex_wrap().items_center().gap(px(metrics.item_spacing_x))
            .child(
                div()
                    .relative()
                    .child(
                        canvas(
                            move |bounds, _, _| measure_config_bounds.set(Some(bounds)),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(self.jump.wrap(JumpRole::Config,
                        Button::new("calculation-pad-config")
                            .label("Config Menu")
                            .small()
                            .compact()
                            .track_focus(&self.config_focus)
                            .tab_stop(true)
                            .disabled(host_transition_pending || pending.is_some() || document_panel_open || split_saving || rename_open || self.recovery.busy())
                            .on_click(cx.listener(move |view, _: &gpui::ClickEvent, window, cx| {
                                if config_mount.is_current()
                                    && config_mount.matches(&view.mount)
                                    && view.current(window, cx)
                                    && !view.transition_pending
                                    && let Some(bounds) = config_bounds.get()
                                {
                                    view.open_config_menu(bounds, window, cx);
                                }
                            })),
                        &jump_draft, cx,
                    )),
            )
            .child(Label::new(name).text_size(px(metrics.body_text_size)))
            .child(self.render_calculation_controls(basis, policy, calculating, parent_controls_pending, &jump_draft, cx))
            .children(split_saving.then(|| Label::new("Saving pane layout…").text_color(cx.theme().muted_foreground)))
            .children(dirty.then(|| Label::new("Unsaved changes").text_color(cx.theme().warning)));
        panel = panel.child(toolbar);
        if let Some(status) = self.recovery.status() {
            panel = panel.child(Label::new(status.to_owned()).id("pad-recovery-status").text_size(px(metrics.small_text_size)).text_color(cx.theme().danger));
        }
        if let Some(message) = &self.message {
            panel = panel.child(Label::new(message.clone()));
        }
        if self.comparison.open {
            panel = panel.child(self.body_section(BodySection::Compare, cx).w_full().flex_shrink_0()
                .child(self.render_comparison(cx)));
        }
        if self.inspector.open {
            panel = panel.child(self.body_section(BodySection::Inspector, cx).w_full().flex_shrink_0()
                .child(self.render_inspector(&jump_draft, cx)));
        }
        if let Some(editable_inputs_panel) = editable_inputs_panel {
            panel = panel.child(editable_inputs_panel);
        }
        if self
            .format
            .document_usage_display()
            .is_some_and(|display| display.show_document_usage)
            && let Some(usage) = document_usage_snapshot
        {
            panel = panel.child(self.render_document_usage(usage, cx));
        }
        if let Some(output_watches_panel) = output_watches_panel {
            panel = panel.child(output_watches_panel);
        }
        if !document_panel_open && !rename_open && let Some(find) = self.find_panel(&jump_draft, cx) {
            if self.find.is_find_or_replace() {
                separator_inset = (separator_inset - 11.0).max(0.0);
            }
            panel = panel.child(find);
        }
        panel = panel.children(self.render_rename(cx));
        let auto_close_enabled = self.format.auto_close_delimiters.baseline
            .as_ref()
            .is_some_and(|snapshot| snapshot.display.enabled)
            && !self.format.auto_close_delimiters.loading
            && !self.format.auto_close_delimiters.busy
            && !self.format.auto_close_delimiters.uncertain
            && !self.format.auto_close_delimiters.conflicted;
        let source_has_focus = watch_pad_focus.is_focused(window);
        let source_is_composing = self.editor.read(cx).has_active_composition();
        if source_is_composing {
            self.source_caret = SourceCaretState::default();
        }
        let source_is_current = canonical_source.as_deref().is_some_and(|source| {
            self.editor.read(cx).value().as_str() == source
                && self.auto_close_source_guard.borrow().as_str() == source
        });
        let auto_close_is_current = auto_close_enabled
            && completion_receipt.is_none()
            && self.open
            && !parent_controls_pending
            && !self.pending_copy
            && self.document_transition_receipt().is_none()
            && !self.find.is_open()
            && self.config_menu.is_none()
            && self.result_menu.is_none()
            && self.result_context.is_none()
            && source_has_focus
            && !source_is_composing
            && source_is_current
            && self.current(window, cx);
        self.auto_close_delimiter_gate.set(auto_close_is_current);
        let matching_caret = if source_has_focus && !source_is_composing && source_is_current
            && self.open && !parent_controls_pending && !self.pending_copy
            && !self.split.saving() && self.config_menu.is_none() && self.result_menu.is_none()
            && self.result_context.is_none() && completion_receipt.is_none()
            && !window.has_active_prompt() && !window.has_active_dialog(cx) && self.current(window, cx)
        {
            let editor = self.editor.read(cx);
            let selection = editor.selected_range();
            if self.folds.hides_selection(&selection) {
                None
            } else if editor.is_selection_reversed() {
                Some(selection.start)
            } else {
                Some(selection.end)
            }
        } else {
            None
        };
        let pair = match (document_incarnation, source_revision, matching_caret, canonical_source.as_deref()) {
            (Some(document), Some(revision), Some(caret), Some(source)) => {
                let cached = self.matching_cache.filter(|(old_document, old_revision, old_caret, _)| {
                    *old_document == document && *old_revision == revision && *old_caret == caret
                });
                let pair = cached.map_or_else(|| calculation_pad::matching_delimiters(source, caret), |entry| entry.3);
                self.matching_cache = Some((document, revision, caret, pair));
                pair
            }
            _ => None,
        };
        let border = appearance::to_hsla(appearance::current(cx).palette.selection_border);
        let visible = pair.into_iter().flat_map(|(left, right)| [left, right])
            .filter(|byte| !self.folds.hides_selection(&(*byte..*byte + 1)))
            .collect::<Vec<_>>();
        let paint = match (document_incarnation, source_revision) {
            (Some(document), Some(revision)) if !visible.is_empty() => {
                Some((document, revision, visible, border, self.source_colors))
            }
            _ => None,
        };
        if self.matching_paint != paint {
            let source = self.editor.read(cx).value().to_string();
            let mut decorations = source_syntax_decorations(&source, self.source_colors);
            if let Some((_, _, bytes, color, _)) = &paint {
                // Textarea supports styled text decorations. Keep syntax colors while
                // marking both delimiters with a background and underline.
                for &byte in bytes {
                    decorations.push(TextDecoration::new(byte..byte + 1, HighlightStyle {
                        background_color: Some(color.opacity(0.30)),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.0), color: Some(*color), wavy: false,
                        }),
                        ..Default::default()
                    }));
                }
            }
            self.editor.update(cx, |editor, cx| editor.set_decorations(decorations, cx));
            self.matching_paint = paint;
        }
        let completion_list = completion_receipt.as_ref().map(|receipt| {
            let palette = appearance::current(cx).palette;
            let row_style = ButtonCustomVariant::new(cx)
                .foreground(appearance::to_hsla(palette.primary_text))
                .hover(appearance::to_hsla(palette.control_hover_fill))
                .active(appearance::to_hsla(palette.selection_fill));
            let mut rows = div()
                .id("calculation-pad-completion-rows")
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.0))
                .max_h(px(64.0))
                .overflow_y_scroll()
                .track_scroll(&self.completion_scroll);
            for (index, candidate) in receipt.candidates.iter().enumerate() {
                let click_receipt = receipt.clone();
                let label = candidate.label.clone();
                rows = rows.child(
                    Button::new(("calculation-pad-completion", index))
                        .small()
                        .label(label.clone())
                        .accessibility_label(label)
                        .custom(row_style)
                        .selected(index == self.completion_selected)
                        .h(px(27.0))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.apply_completion(&click_receipt, index, window, cx);
                        })),
                );
            }
            rows
        });
        let parameter_hint = if self
            .format
            .parameter_hints_display()
            .is_some_and(|preferences| preferences.enabled)
            && completion_receipt.is_none()
            && !self.format.parameter_hints.uncertain
            && !self.format.parameter_hints.conflicted
            && self.open
            && !parent_controls_pending
            && self.document_transition_receipt().is_none()
            && self.config_menu.is_none()
            && self.result_menu.is_none()
            && watch_pad_focus.is_focused(window)
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.current(window, cx)
        {
            let caret = {
                let editor = self.editor.read(cx);
                let selection = editor.selected_range();
                if editor.is_selection_reversed() {
                    selection.start
                } else {
                    selection.end
                }
            };
            let composing = self.editor.read(cx).has_active_composition();
            if !composing {
                let source = self.editor.read(cx).value().to_string();
                calculation_pad::parameter_hint_at(&source, caret).map(|hint| {
                    match hint.parameter {
                        Some(parameter) => format!("{}  ·  {parameter}", hint.signature),
                        None => format!(
                            "{}  ·  argument {}",
                            hint.signature,
                            hint.argument.saturating_add(1),
                        ),
                    }
                })
            } else {
                None
            }
        } else {
            None
        };
        let measurement = self.split.measurement.unwrap_or_else(|| self.split_fallback(window));
        let axis = measurement.axis();
        self.load_split_if_missing(axis, cx);
        let ratio = self.split.ratio(axis);
        if let Some(problem) = self.split.problem(axis) {
            panel = panel.child(Label::new(problem.to_owned()).text_color(cx.theme().warning));
        }
        let panes = measurement.measure_panes(
            ratio, source_lines, completion_list.is_some(), parameter_hint.is_some(),
        );
        let selection = self.editor.read(cx).selected_range();
        let caret = if self.editor.read(cx).is_selection_reversed() {
            selection.start
        } else {
            selection.end
        };
        let source_line = (!stale && source_is_current && !source_is_composing).then(|| {
            canonical_source.as_deref()?.get(..caret)
                .map(|prefix| prefix.bytes().filter(|&byte| byte == b'\n').count())
        }).flatten();
        let rename_editor = self.editor.clone();
        let rename_view = cx.entity().downgrade();
        let source = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(panes.source))
            .min_w_0()
            .gap_1()
            .child(Label::new("Source").text_size(px(17.0)))
            .child(self.jump.wrap(JumpRole::Editor, self.body_section(BodySection::Source, cx).relative().w_full()
                .capture_any_mouse_down(cx.listener(|view, event: &MouseDownEvent, window, cx| {
                    let inside = view.editor.read(cx).input_bounds().contains(&event.position);
                    view.source_caret.dragging = event.button == MouseButton::Left
                        && inside && view.current(window, cx);
                }))
                .capture_any_mouse_up(cx.listener(|view, event: &MouseUpEvent, window, cx| {
                    if event.button == MouseButton::Left {
                        view.finish_source_drag(window, cx);
                    }
                }))
                .on_mouse_up_out(MouseButton::Left, cx.listener(|view, _, window, cx| {
                    view.finish_source_drag(window, cx);
                }))
                .child(
                Textarea::new(&self.editor)
                    .small()
                    .h(px(panes.source_height))
                    .overflow_hidden()
                    .bordered(false)
                    .bg(editor_background)
                    .font_family(mono_font_family)
                    .text_size(mono_font_size)
                    .line_height(source_line_height)
                    .readonly(parent_controls_pending)
                    .tab_index(if rename_open { -1 } else { 0 })
                    .aria_label("Calculation Pad source")
                    .context_menu(move |menu, window, cx| {
                        rename_view.update(cx, |view, cx| {
                            view.source_rename_menu(menu, &rename_editor, basis, window, cx)
                        }).unwrap_or_default()
                    }),
            ).child(self.render_source_frame(cx)), &jump_draft, cx))
            .children(completion_list)
            .children(parameter_hint.map(|text| {
                Label::new(text)
                    .id("calculation-pad-parameter-hint")
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .w_full()
                    .min_w_0()
            }));
        use calculation_pad::EvaluationStatus;
        let status_label: Option<String> = match (&status, stale) {
            (EvaluationStatus::Ready, false) => None,
            (EvaluationStatus::Pending, true) => Some("Calculating… showing outdated results".into()),
            (EvaluationStatus::Pending, false) => Some("Calculating…".into()),
            (EvaluationStatus::NotCalculated, _) => Some("Not calculated.".into()),
            (EvaluationStatus::Canceled, true) => Some("Calculation canceled · showing outdated results".into()),
            (EvaluationStatus::Canceled, false) => Some("Calculation canceled.".into()),
            (EvaluationStatus::Failed(_), true) => Some("Calculation failed · showing outdated results".into()),
            (EvaluationStatus::Failed(message), false) => Some(message.clone()),
            (EvaluationStatus::Inactive, _) => Some("Open the pad to start a calculation.".into()),
            (_, true) => Some("Outdated results".into()),
            (_, false) => Some("Results are outdated.".into()),
        };
        let results = div()
            .id("calculation-pad-results-pane")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(panes.results))
            .min_w_0()
            .gap_1()
            .child(Label::new("Results").text_size(px(17.0)))
            .children(status_label.map(|label| {
                let label = Label::new(label);
                if stale {
                    label.text_color(cx.theme().warning)
                } else if matches!(status, EvaluationStatus::Failed(_)) {
                    label.text_color(cx.theme().danger)
                } else {
                    label
                }
            }));
        let results = self.render_results(results, displayed, panes.results_height, source_line, window, cx);
        let grip = self.render_split_grip(&panes, measurement, parent_controls_pending, cx);
        let measure = self.render_split_measurement(cx);
        let panes = div().id("calculation-pad-panes").relative().flex().items_start().w_full().min_w_0()
            .when(axis == layout::Axis::Stacked, |pane| pane.flex_col())
            .when(rename_open || document_panel_open || pending.is_some(), |pane| pane.opacity(0.52))
            .when(rename_open, |pane| pane.capture_any_mouse_down(|_, _, cx| cx.stop_propagation()))
            .child(measure)
            .child(source)
            .child(grip)
            .when(axis == layout::Axis::Stacked, |pane| pane.child(div().h(px(5.0)).flex_shrink_0()))
            .child(results);
        panel = panel
            .child(div().w_full().mt(px(separator_inset)).h(px(1.0)).bg(cx.theme().border))
            .child(panes);
        if self.config_menu.is_none()
            && !self.format.busy
            && (self.format.dirty()
                || self.format.uncertain
                || self.format.conflicted
                || self.format.status.is_some())
        {
            panel = panel.child(self.format_panel(basis, parent_controls_pending, cx));
        }
        panel = panel.children(self.render_result_menu(window, cx));
        panel = panel.children(self.render_config_menu(window, cx, &jump_draft));
        panel = panel.children(self.jump.publish(jump_draft, jump::PublisherSurface::Pad, cx));
        panel.into_any_element()
    }
}

fn retained_pad_target_current(view: &CalculationPadView, receipt: &calculation_pad_host::HostReceipt,
    host: AnyWindowHandle, native: NativeWindow, draft: &RetainedPadDraft, cx: &App) -> bool {
    view.open && !view.transition_pending && view.gesture_open.is_none()
        && view.presentation == calculation_pad_host::Presentation::Popout
        && view.host.window_id() == host.window_id() && view.native == Some(native)
        && gesture_pad_mount_current(&receipt.mount, &view.mount)
        && view.native_host_receipt.as_ref().is_some_and(|live|
            calculation_pad_host::host_receipt_matches_exact(receipt, live))
        && draft.current(view, cx)
}

impl RootWindow {
    fn reveal_retained_calculation_pad(&mut self, source: utility_host::ColdUtilityOrigin,
        gesture: Option<gesture_query::GestureCalculationPadReceipt>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.calculation_pad_view.clone() else { return; };
        let state = view.read(cx);
        let Some(receipt) = state.native_host_receipt() else { return; };
        let Some(draft) = RetainedPadDraft::capture(state, cx) else { return; };
        let Some(target) = self.calculation_pad_native_host.current(&receipt, receipt.window) else { return; };
        let (host, native, liveness) = (target.window, target.native, Arc::clone(&target.liveness));
        if !retained_pad_target_current(state, &receipt, host, native, &draft, cx)
            || self.root_window.is_none_or(|root| root.window_id() != source.host.window_id())
            || window.window_handle().window_id() != source.host.window_id()
        { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if let Some(intent) = &gesture
            && (!intent.current(self, cx) || self.restart_admission.claim_if_unfenced(||
                self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                    && intent.claim_admitted(&self.root_visibility))).flatten() != Some(true))
        { return; }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = Arc::clone(&lease);
        let focus_guard = cx.on_blur(&source.focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let serial = self.calculation_pad_native_host.begin_reveal();
        let owner = view.entity_id();
        let checked_receipt = receipt.clone();
        let checked_draft = draft.clone();
        let checked_source = source.clone();
        let visibility = self.root_visibility.clone();
        let revision = source.revision;
        let source_native = source.native;
        let live_mount = receipt.mount.clone();
        let delivered_draft = draft.clone();
        let delivered_receipt = receipt.clone();
        let worker_gesture = gesture.clone();
        let worker_lease = Arc::clone(&lease);
        let report = gesture.is_none();
        let pending = utility_host::ForegroundDelivery::start_unbound(
            cx, permit, (source.host, source.native), (host, native),
            move |root, expected, cx| {
                let _focus_guard = &focus_guard;
                let departing = expected == checked_source.native.identity;
                (departing || expected == native.identity)
                    && (!departing || lease.load(Ordering::Acquire))
                    && root.calculation_pad_native_host.reveal_current(serial)
                    && root.root_window.is_some_and(|window| window.window_id() == checked_source.host.window_id())
                    && root.native_window == Some(checked_source.native)
                    && json_utility::native_host_current(&root.root_visibility, checked_source.revision, Some(checked_source.native), false)
                    && gesture.as_ref().is_none_or(|intent| intent.current(root, cx))
                    && root.calculation_pad_native_host_is_current(&checked_receipt, host.window_id(), native)
                    && root.calculation_pad_view.as_ref().is_some_and(|view| view.entity_id() == owner
                        && retained_pad_target_current(view.read(cx), &checked_receipt, host, native, &checked_draft, cx))
                    && checked_source.host.update(cx, |_, window, app| {
                        (!departing || window.is_window_active()) && !window.has_active_dialog(app) && !window.has_active_prompt()
                            && !root.root_menu_or_dialog_open(&window.context_stack())
                            && checked_native_window(window).ok().flatten() == Some(checked_source.native)
                            && window.focused(app).as_ref() == Some(&checked_source.focus)
                            && root.external_owner_is_current(Some(&checked_source.focus), window, app)
                    }).unwrap_or(false)
            },
            move || {
                let foreground = current_foreground_identity();
                let focus_current = if foreground == Some(source_native.identity) {
                    worker_lease.load(Ordering::Acquire)
                } else {
                    foreground == Some(native.identity)
                };
                focus_current && live_mount.is_current() && liveness.load(Ordering::Acquire)
                    && worker_gesture.as_ref().is_none_or(|intent| intent.worker_current(&visibility))
                    && json_utility::native_host_current(&visibility, revision, Some(source_native), false)
            },
            move || native_window_is_valid(native) && set_native_window_visible(native, true).is_ok(),
            move |window, app| {
                view.update(app, |pad, cx| {
                    if window.window_handle().window_id() != host.window_id()
                        || checked_native_window(window).ok().flatten() != Some(native)
                        || !retained_pad_target_current(pad, &delivered_receipt, host, native, &delivered_draft, cx)
                    { return false; }
                    if !pad.owns_floating_focus(window, cx) { pad.focus_content(window, cx); }
                    cx.notify();
                    true
                })
            },
            move |root, delivered, cx| {
                if !root.calculation_pad_native_host.finish_reveal(serial) { return; }
                if report && !delivered && current_foreground_identity() == Some(source_native.identity)
                    && root.calculation_pad_native_host_is_current(&receipt, host.window_id(), native)
                    && let Some(view) = root.calculation_pad_view.as_ref().filter(|view| view.entity_id() == owner)
                    && retained_pad_target_current(view.read(cx), &receipt, host, native, &draft, cx)
                {
                    view.update(cx, |pad, cx| pad.report_host_message("The Calculation Pad window could not be raised.", cx));
                }
            },
        );
        self.calculation_pad_native_host.install_reveal(serial, pending);
    }

    pub(super) fn gesture_calculation_pad_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "calculator")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_calculation_pad_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_calculation_pad(&mut self, receipt: gesture_query::GestureCalculationPadReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        if self.calculation_pad_settings_pending { return; }
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let host = window.window_handle();
        let source = utility_host::ColdUtilityOrigin { host, native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        if !receipt.current(self, cx) || self.root_window.is_none_or(|root| root.window_id() != host.window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility, source.revision, Some(native), false) { return; }
        let existing = self.calculation_pad_view.clone();
        if let Some(view) = &existing {
            let pad = view.read(cx);
            if pad.transition_pending || pad.gesture_open.is_some() { return; }
            if pad.open && pad.presentation == calculation_pad_host::Presentation::Popout {
                self.reveal_retained_calculation_pad(source, Some(receipt), window, cx);
                return;
            }
            if pad.open && (pad.presentation != calculation_pad_host::Presentation::Attached || pad.host.window_id() != host.window_id()
                || pad.native != Some(native) || !pad.mount.is_current()
                || !self.floating_workspace.is_mounted(floating_workspace::CALCULATION_PAD_WINDOW, pad.floating_mount_identity())) { return; }
        }
        let was_open = existing.as_ref().is_some_and(|view| view.read(cx).open);
        if !was_open && (self.calculation_pad_native_host.get().is_some() || !self.calculation_pad_retiring_windows.is_empty()
            || self.floating_workspace.mounted_identity(floating_workspace::CALCULATION_PAD_WINDOW).is_some()) { return; }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        if self.restart_admission.claim_if_unfenced(|| self.root_visibility.claim_without_visibility_request(||
            receipt.claim_admitted(&self.root_visibility))).flatten() != Some(true) { return; }
        if was_open {
            self.open_calculation_pad(window, cx);
            if let Some(view) = existing {
                let mount = view.read(cx).floating_mount_identity();
                observe_gesture_pad_dock(receipt, cx.entity().downgrade(), view, mount, native, window);
            }
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = Arc::clone(&lease);
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let view = existing.unwrap_or_else(|| {
            let root = cx.entity().downgrade();
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let data = self.app_data_root.clone();
            let jump = self.search_jump_mode.fresh();
            let view = cx.new(|cx| CalculationPadView::new(window, cx, root, Some(native), visibility, admission, data, jump));
            self.calculation_pad_view = Some(view.clone());
            view
        });
        let owner = view.entity_id();
        let mount = view.update(cx, |pad, cx| {
            if !pad.open { pad.reopen_attached_with_focus(host, Some(native), false, window, cx); }
            pad.gesture_open = Some(GesturePadOpen { receipt, source: source.clone(), focus_lease: lease,
                _focus_guard: focus_guard, owner, mount: pad.mount.clone() });
            pad.floating_mount_identity()
        });
        self.floating_workspace.mount(floating_workspace::CALCULATION_PAD_WINDOW, mount);
        let restore_popout = self.utility_presentations.preference(self.calculation_pad_tool_key)
            == Some(multi_launcher::settings::RememberedPresentation::Popout);
        window.defer(cx, move |window, app| {
            let _ = view.update(app, |pad, cx| {
                let modal = window.has_active_dialog(cx);
                if pad.root.upgrade().is_some_and(|root| pad.gesture_source_current(root.read(cx), window, cx, modal)) {
                    pad.begin_recovery_explicit_open(restore_popout, window, cx);
                } else { pad.rollback_gesture_open(cx); }
            });
        });
        cx.notify();
    }

    pub(super) fn open_calculation_pad(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.calculation_pad_settings_pending {
            self.restart_status = Some(WAIT.to_owned());
            cx.notify();
            return;
        }
        let created = self.calculation_pad_view.is_none();
        let view = if let Some(view) = &self.calculation_pad_view {
            view.clone()
        } else {
            let root = cx.entity().downgrade();
            let native = self.native_window;
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let data = self.app_data_root.clone();
            let jump = self.search_jump_mode.fresh();
            let view = cx.new(|cx| {
                CalculationPadView::new(window, cx, root, native, visibility, admission, data, jump)
            });
            self.calculation_pad_view = Some(view.clone());
            view
        };
        if view.read(cx).open
            && view.read(cx).presentation() == calculation_pad_host::Presentation::Popout
        {
            if let Some(source) = self.raised_file_origin(window, cx) {
                self.reveal_retained_calculation_pad(source, None, window, cx);
            }
            return;
        }
        let was_closed = !view.read(cx).open;
        if was_closed
            && (self.calculation_pad_native_host.get().is_some()
                || !self.calculation_pad_retiring_windows.is_empty())
        {
            view.update(cx, |view, cx| {
                view.report_host_message(
                    "Calculation Pad's previous native window is still closing. Try again after it retires.",
                    cx,
                );
            });
            return;
        }
        let Some(root_window) = self.root_window else { return; };
        let root_native = self.native_window;
        view.update(cx, |view, cx| {
            if was_closed {
                view.reopen_attached(root_window, root_native, window, cx);
            } else {
                view.focus_content(window, cx);
            }
            cx.notify();
        });
        let mount = view.read(cx).floating_mount_identity();
        self.floating_workspace
            .mount(floating_workspace::CALCULATION_PAD_WINDOW, mount);
        let format_view = view.clone();
        let restore_popout = (created || was_closed)
            && self.utility_presentations.preference(self.calculation_pad_tool_key)
                == Some(multi_launcher::settings::RememberedPresentation::Popout);
        if created || was_closed {
            window.defer(cx, move |window, app| {
                let _ = format_view.update(app, |view, cx| {
                    view.begin_recovery_explicit_open(restore_popout, window, cx);
                });
            });
        } else {
            window.defer(cx, move |_, cx| {
                format_view.update(cx, |view, cx| {
                    if view.open && view.format.baseline.is_none() {
                        view.load_format(cx);
                    }
                    if view.open {
                        view.load_source_display_if_missing(cx);
                        view.load_document_usage_if_missing(cx);
                        view.load_parameter_hints_if_missing(cx);
                        view.load_completion_if_missing(cx);
                    }
                });
            });
            self.raise_calculation_pad_window(window.window_handle().window_id(), mount, window, cx);
        }
    }

    fn raise_calculation_pad_window(
        &mut self,
        host: WindowId,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.root_window.is_some_and(|root| root.window_id() == host)
            || window.window_handle().window_id() != host
            || !self.floating_workspace_host_is_current()
            || !self.calculation_pad_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                attached_pad_reveal_receipt_current(
                    view.open && view.mount.is_current(),
                    mount,
                    view.floating_mount_identity(),
                    self.floating_workspace.is_mounted(floating_workspace::CALCULATION_PAD_WINDOW, mount),
                )
            })
        {
            return;
        }
        if self
            .floating_workspace
            .raise(floating_workspace::CALCULATION_PAD_WINDOW)
        {
            if let Some(view) = &self.calculation_pad_view {
                view.update(cx, |view, cx| view.ensure_floating_focus(window, cx));
            }
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CopyTarget, attached_pad_reveal_receipt_current, close_command_may_retire,
        close_settlement_is_terminal, completion_edit_target, restore_document_loan, source_reveal_receipt_current,
        DocumentLoanReceipt, HostAuthorityReceipt, host_work_pending,
        copy_basis_is_current, copy_payload, current_provider, document_receipt_current,
        transition_format_allowed, transition_work_is_clear, typed_delimiter_edit,
        TypedCharacterEdit,
    };

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn saved_document_rows_fill_the_chooser_and_wrap_long_names() {
        use super::*;

        struct SavedRows(calculation_pad::PadDocumentSummary);
        impl Render for SavedRows {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().flex().flex_col().w(px(180.))
                    .child(saved_document_button(&self.0).debug_selector(|| "saved-document-row".into()))
            }
        }

        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| appearance::apply_saved_theme(
            &Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx,
        ));
        let document = calculation_pad::PadDocumentSummary {
            id: serde_json::from_str("1").unwrap(),
            name: "A saved calculation with a long descriptive name for the chooser".into(),
            line_count: 12,
            source_bytes: 300,
        };
        let handle = app.open_window(size(px(300.), px(200.)), |_, _| SavedRows(document));
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let bounds = visual.debug_bounds("saved-document-row").expect("saved document row");
        assert_eq!(bounds.size.width, px(180.));
        assert!(bounds.size.height > px(24.), "long names should wrap");
    }

    #[test]
    fn pad_result_text_and_inspector_match_supported_value_kinds() {
        use super::{LineOutcome, result_supports_inspector, result_text};
        use multi_launcher::calculation_pad::CalculationValue;
        use multi_launcher::common::numeric_base::NumericBase;

        let preferences = Default::default();
        let scalar = LineOutcome::Value(CalculationValue::Scalar(1.5));
        let approximate = LineOutcome::Value(CalculationValue::ApproximateScalar(1.5));
        let integer = LineOutcome::Value(CalculationValue::ExactBase {
            value: 15,
            base: NumericBase::Hexadecimal,
            digits: "f".into(),
        });
        assert!(!result_supports_inspector(&scalar));
        assert!(!result_supports_inspector(&approximate));
        assert!(result_supports_inspector(&integer));
        assert!(!result_supports_inspector(&LineOutcome::Comment));
        assert!(result_text(&LineOutcome::Blank, preferences).is_none());
        let text = result_text(&approximate, preferences).unwrap();
        assert!(text.starts_with("≈ "));
        assert!(!text.ends_with(" approx."));
        assert_eq!(
            result_text(&LineOutcome::Continuation { owner_line: 4 }, preferences).as_deref(),
            Some("Continuation of r5"),
        );
    }

    #[test]
    fn pad_compact_result_keeps_physical_rows_names_and_dependencies() {
        use super::{calculation_pad, compact_result_text, CalculationPadSession, LineOutcome};
        use multi_launcher::platform::app_data::AppDataRoot;

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("a = 2\nb = a + 1").unwrap();
        let row = calculation_pad::SessionLineResult {
            id: session.line_id(1).unwrap(),
            line_index: 1,
            source_range: 0..0,
            assignment_name: Some("b".into()),
            dependency_indices: vec![0, 3],
            loop_iteration: None,
            outcome: LineOutcome::Control,
        };
        assert_eq!(compact_result_text(&row, "3"), "r2 b uses r1, r4  3");
        let row = calculation_pad::SessionLineResult {
            assignment_name: None,
            dependency_indices: Vec::new(),
            ..row
        };
        assert_eq!(compact_result_text(&row, "3"), "r2  3");
    }

    #[test]
    fn source_navigation_resets_horizontal_scroll_and_centers_vertical_scroll() {
        use gpui_kit::{Bounds, point, px};
        let viewport = Bounds::from_corners(point(px(40.), px(100.)), point(px(440.), px(400.)));
        let caret = Bounds::from_corners(point(px(150.), px(330.)), point(px(150.), px(350.)));
        assert_eq!(super::source_alignment_offset(point(px(-200.), px(-400.)), viewport, caret),
            point(px(0.), px(-490.)));
        let at_start = Bounds::from_corners(point(px(50.), px(100.)), point(px(50.), px(120.)));
        assert_eq!(super::source_alignment_offset(point(px(0.), px(0.)), viewport, at_start),
            point(px(0.), px(0.)));
    }

    #[test]
    fn typed_delimiter_adapter_preserves_replacement_and_caret_proposals() {
        match typed_delimiter_edit("雪", 0..3, '(') {
            Some(TypedCharacterEdit::Replace { range, replacement, caret }) => {
                assert_eq!(range, 0..3);
                assert_eq!(replacement, "(雪)");
                assert_eq!(caret, 4);
            }
            _ => panic!("opening delimiter should wrap the selected UTF-8 source"),
        }

        match typed_delimiter_edit("value)", 5..5, ')') {
            Some(TypedCharacterEdit::MoveCaret { caret }) => assert_eq!(caret, 6),
            _ => panic!("matching closer should advance the caret without replacing text"),
        }
    }

    #[test]
    fn completion_edit_uses_candidate_range_when_selection_is_empty() {
        let candidate = calculation_pad::CalculationPadSuggestion {
            label: "round()".into(),
            insertion: "round()".into(),
            replacement: 4..7,
            cursor: 10,
        };
        assert_eq!(completion_edit_target(&candidate, &(7..7)), Some((4..7, 10)));
    }

    #[test]
    fn completion_edit_replaces_active_selection_and_preserves_candidate_cursor_offset() {
        let candidate = calculation_pad::CalculationPadSuggestion {
            label: "round()".into(),
            insertion: "round()".into(),
            replacement: 4..7,
            cursor: 10,
        };
        assert_eq!(completion_edit_target(&candidate, &(1..3)), Some((1..3, 7)));
    }

    #[test]
    fn result_menu_keyboard_anchor_uses_visible_scrolled_row() {
        use super::{Bounds, point, px, result_menu_keyboard_anchor};

        let viewport = Bounds::from_corners(point(px(40.), px(100.)), point(px(440.), px(400.)));
        let row = Bounds::from_corners(point(px(34.), px(1000.)), point(px(460.), px(1042.)));

        assert_eq!(
            result_menu_keyboard_anchor(row, viewport, point(px(0.), px(-800.))),
            Some(point(px(40.), px(242.))),
        );
        assert_eq!(
            result_menu_keyboard_anchor(row, viewport, point(px(0.), px(-600.))),
            None,
        );
        assert_eq!(
            result_menu_keyboard_anchor(row, viewport, point(px(0.), px(-620.))),
            Some(point(px(40.), px(400.))),
        );
    }

    #[test]
    fn pad_source_caret_only_accepts_dispatched_editor_navigation() {
        use super::source_caret_action;
        use gpui_kit::base::{actions, input};
        // An unbound Ctrl+Alt+Left still reaches the keystroke observer.
        assert!(!source_caret_action("left", None));
        assert!(!source_caret_action("left", Some(&input::Copy)));
        assert!(!source_caret_action("up", Some(&input::AddCursorAbove)));
        assert!(!source_caret_action("a", Some(&input::MoveLeft)));
        assert!(source_caret_action("a", Some(&input::SelectAll)));
        assert!(source_caret_action("left", Some(&input::MoveToPreviousWord)));
        assert!(source_caret_action("right", Some(&actions::SelectRight)));
        assert!(source_caret_action("pageup", Some(&input::MovePageUp)));
        assert!(source_caret_action("pagedown", Some(&input::MovePageDown)));
    }

    #[test]
    fn pad_source_caret_requires_placement_even_at_zero_and_rejects_stale_receipts() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        ).unwrap();
        let mut session = super::CalculationPadSession::new(&root);
        session.replace_source("雪\r\nnext").unwrap();
        let zero = super::SourceCaret {
            basis: session.evaluation_basis().unwrap(),
            selection: 0..0,
            reversed: false,
            host_epoch: 1,
            mount: 1,
            transition: 0,
            document_revision: 1,
        };
        let mut state = super::SourceCaretState::default();
        assert!(state.confirmed(Some(zero.clone())).is_none());
        state.placed = Some(zero.clone());
        assert_eq!(state.confirmed(Some(zero.clone())), Some(zero.clone()));
        assert!(state.confirmed(None).is_none());
        for stale in [
            super::SourceCaret { selection: 0..3, ..zero.clone() },
            super::SourceCaret { mount: 2, ..zero.clone() },
            super::SourceCaret { transition: 1, ..zero.clone() },
            super::SourceCaret { document_revision: 2, ..zero.clone() },
        ] {
            assert!(state.confirmed(Some(stale)).is_none());
        }
        session.replace_source("new").unwrap();
        assert!(state.confirmed(Some(super::SourceCaret {
            basis: session.evaluation_basis().unwrap(),
            ..zero
        })).is_none());
    }

    #[test]
    fn source_navigation_rejects_stale_basis_queued_edit_and_composition() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = multi_launcher::calculation_pad::CalculationPadSession::new(&root);
        session.replace_source("雪\r\nnext\n").unwrap();
        let basis = session.evaluation_basis().unwrap();
        assert!(super::navigation_source_is_current(Some(&session), basis, "雪\r\nnext\n", false));
        assert!(!super::navigation_source_is_current(Some(&session), basis, "雪\r\nchanged\n", false));
        assert!(!super::navigation_source_is_current(Some(&session), basis, "雪\r\nnext\n", true));
        session.replace_source("new").unwrap();
        assert!(!super::navigation_source_is_current(Some(&session), basis, "new", false));
    }

    #[::core::prelude::v1::test]
    fn result_click_resolves_only_current_evaluated_source_without_composition() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = multi_launcher::calculation_pad::CalculationPadSession::new(&root);
        let source = "a = 1\r\nb = 2";
        session.replace_source(source).unwrap();
        session.evaluation().unwrap();
        let basis = session.evaluation_basis().unwrap();
        let line = session.line_id(1).unwrap();
        assert_eq!(super::result_click_source_offset(Some(&session), basis, line, source, false), Some(7));
        assert_eq!(super::result_click_source_offset(Some(&session), basis, line, source, true), None);
        assert_eq!(super::result_click_source_offset(Some(&session), basis, line, "a = 1\r\nc = 3", false), None);
        session.replace_source("a = 3").unwrap();
        assert_eq!(super::result_click_source_offset(Some(&session), basis, line, "a = 3", false), None);
    }

    #[test]
    fn result_navigation_context_rejects_superseded_and_reopened_rows() {
        let dir = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = multi_launcher::calculation_pad::CalculationPadSession::new(&root);
        session.replace_source("1\n2").unwrap();
        let basis = session.evaluation_basis().unwrap();
        let lines = session.line_ids().unwrap();
        let first = lines[0]; let second = lines[1];
        assert!(source_reveal_receipt_current(
            Some(&session), basis, first, "1\n2", false, 7, 7
        ));
        assert!(!source_reveal_receipt_current(
            Some(&session), basis, first, "1\n2", false, 8, 7
        ));
        assert!(!source_reveal_receipt_current(
            Some(&session), basis, first, "1\nchanged", false, 7, 7
        ));
        assert!(!source_reveal_receipt_current(
            Some(&session), basis, first, "1\n2", true, 7, 7
        ));
        let context = Some((basis, first, 5, 7));
        assert!(super::result_context_current(context, basis, first, 5, 7));
        assert!(!super::result_context_current(context, basis, second, 5, 7));
        assert!(!super::result_context_current(context, basis, first, 5, 8));
        assert!(!super::result_context_current(context, basis, first, 6, 7));
        session.replace_source("1").unwrap();
        let updated_basis = session.evaluation_basis().unwrap();
        assert!(!source_reveal_receipt_current(
            Some(&session), updated_basis, second, "1", false, 7, 7
        ));
    }
    use multi_launcher::calculation_pad::{self, CalculationPadSession};
    use multi_launcher::plugin::Plugin;
    use std::collections::HashSet;
    use std::sync::{Arc, atomic::AtomicU64};

    #[::core::prelude::v1::test]
    fn gesture_pad_requires_exact_published_opener_and_effective_filters() {
        use super::{gesture_calculation_pad_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use std::collections::HashMap;
        let action = multi_launcher::plugins_builtin::CalculatorPlugin::default().search("calc pad").remove(0);
        let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("calculator".into()),
            display_label: None, hide_description: false };
        for query in ["calc pad", "  CaLc PaD  ", "kind:calc calc pad"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 4;
            results.actions.push(row.clone());
            assert!(gesture_calculation_pad_row_current(&results, query, &row, 4, None, None));
            assert!(!gesture_calculation_pad_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_calculation_pad_row_current(&results, query, &row, 4, Some(&HashSet::new()), None));
            let caps = HashMap::from([("calculator".into(), Vec::new())]);
            assert!(!gesture_calculation_pad_row_current(&results, query, &row, 4, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_calculation_pad_row_current(&results, query, &forged, 4, None, None));
            forged = row.clone();
            forged.action.args = Some("unexpected".into());
            results.actions = vec![forged.clone(), row.clone()];
            assert!(!gesture_calculation_pad_row_current(&results, query, &forged, 4, None, None));
            assert!(!gesture_calculation_pad_row_current(&results, query, &row, 4, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Provider("unit_convert".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_calculation_pad_row_current(&results, query, &forged, 4, None, None));
        }
        for query in ["calc list", "calc pad extra", "= 1 + 2", "calc pad !id:calc:pad"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 4;
            results.actions.push(row.clone());
            assert!(!gesture_calculation_pad_row_current(&results, query, &row, 4, None, None));
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_pad_rollback_cannot_own_a_replaced_mount() {
        let owner = super::utility_mount::MountOwner::default();
        let issued = owner.attach();
        assert!(super::gesture_pad_mount_current(&issued, &issued));
        let replacement = owner.attach();
        assert!(!super::gesture_pad_mount_current(&issued, &replacement));
        assert!(super::gesture_pad_mount_current(&replacement, &replacement));
        owner.retire();
        assert!(!super::gesture_pad_mount_current(&replacement, &replacement));
    }

    #[::core::prelude::v1::test]
    fn pad_attached_close_focus_requires_exact_retired_attempt_and_original_host() {
        let owner = super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let mut receipt = DocumentLoanReceipt { mount: mount.clone(), attempt: 7, host: attached_host_authority(&mount) };
        assert!(!receipt.permits_attached_close_return(&mount, 7, true, true));
        assert!(!receipt.permits_attached_close_return(&mount, 7, true, false));
        owner.retire();
        assert!(receipt.permits_attached_close_return(&mount, 7, true, false));
        assert!(!receipt.permits_attached_close_return(&mount, 7, true, true));
        assert!(!receipt.permits_attached_close_return(&mount, 8, true, false));
        assert!(!receipt.permits_attached_close_return(&mount, 7, false, false));
        receipt.host.presentation = super::calculation_pad_host::Presentation::Popout;
        assert!(!receipt.permits_attached_close_return(&mount, 7, true, false));
        receipt.host.presentation = super::calculation_pad_host::Presentation::Attached;
        assert!(!receipt.permits_attached_close_return(&owner.attach(), 7, true, false));
        receipt.host.host_epoch_guard.store(1, std::sync::atomic::Ordering::Release);
        assert!(!receipt.permits_attached_close_return(&mount, 7, true, false));
    }

    #[::core::prelude::v1::test]
    fn document_loans_keep_focus_on_the_rendered_surface() {
        use super::{document_loan_uses_host_focus, DocumentCommand as Command, DocumentSurface as Surface};
        use calculation_pad::TransitionDecision as Decision;

        assert!(!document_loan_uses_host_focus(&Command::Save, Surface::Source));
        assert!(document_loan_uses_host_focus(&Command::Close, Surface::Source));
        for decision in [Decision::Save, Decision::Discard, Decision::Cancel] {
            assert!(document_loan_uses_host_focus(&Command::Resolve(decision), Surface::Decision));
        }
        assert!(document_loan_uses_host_focus(&Command::SaveAs("name".into()), Surface::SaveAs));
        assert!(document_loan_uses_host_focus(&Command::List, Surface::Chooser));
    }

    fn attached_host_authority(mount: &super::utility_mount::MountReceipt) -> HostAuthorityReceipt {
        HostAuthorityReceipt {
            presentation: super::calculation_pad_host::Presentation::Attached,
            host: gpui_kit::WindowId::from(1),
            native: super::NativeWindow {
                identity: super::ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 },
            },
            mount: mount.clone(),
            visibility_revision: 0,
            host_receipt: None,
            liveness: None,
            host_epoch: 0,
            host_epoch_guard: Arc::new(AtomicU64::new(0)),
        }
    }
    #[test]
    fn stock_pad_opener_obeys_query_capability_and_exact_action() {
        let action = multi_launcher::plugins_builtin::CalculatorPlugin::default()
            .search("calc pad")
            .remove(0);
        assert!(current_provider(" CALC PAD ", &action, None, None));
        assert!(!current_provider("calc list", &action, None, None));
        assert!(!current_provider(
            "calc pad",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let mut forged = action.clone();
        forged.args = Some("unexpected".into());
        assert!(!current_provider("calc pad", &forged, None, None));
    }

    #[test]
    fn document_receipt_rejects_stale_edit_decision_and_loan() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let basis = session.evaluation_basis();
        assert!(document_receipt_current(Some(&session), basis, None, 4, 4));
        assert!(!document_receipt_current(None, basis, None, 4, 4));
        assert!(!document_receipt_current(Some(&session), basis, None, 5, 4));
        session.replace_source("a = 1").unwrap();
        assert!(!document_receipt_current(Some(&session), basis, None, 4, 4));
        let basis = session.evaluation_basis();
        session.request_new().unwrap();
        assert!(!document_receipt_current(Some(&session), basis, None, 4, 4));
    }

    #[test]
    fn retained_pad_raise_rejects_changed_draft_focus_surface_and_composition() {
        use super::{DocumentPanel, RetainedPadDraft};
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("a = 1").unwrap();
        let draft = RetainedPadDraft {
            revision: 4, panel_revision: 2, panel: DocumentPanel::Closed, conflict: None,
            basis: session.evaluation_basis(), pending: session.pending_transition(),
            source: session.source().map(str::to_owned), editor: "a = 1".into(),
        };
        assert!(draft.matches(Some(&session), 4, 2, DocumentPanel::Closed, None, "a = 1", false));
        assert!(!draft.matches(None, 4, 2, DocumentPanel::Closed, None, "a = 1", false));
        assert!(!draft.matches(Some(&session), 5, 2, DocumentPanel::Closed, None, "a = 1", false));
        assert!(!draft.matches(Some(&session), 4, 3, DocumentPanel::Closed, None, "a = 1", false));
        assert!(!draft.matches(Some(&session), 4, 2, DocumentPanel::Chooser, None, "a = 1", false));
        assert!(!draft.matches(Some(&session), 4, 2, DocumentPanel::Closed, None, "a = 2", false));
        assert!(!draft.matches(Some(&session), 4, 2, DocumentPanel::Closed, None, "a = 1", true));
        session.replace_source("a = 2").unwrap();
        assert!(!draft.matches(Some(&session), 4, 2, DocumentPanel::Closed, None, "a = 1", false));
    }

    #[test]
    fn conflict_reload_requires_a_current_basis_and_explicit_discard() {
        use super::{document_surface_with_conflict, retained_document_conflict, DocumentPanel as Panel, DocumentSurface as Surface};
        use calculation_pad::{PadStoreError, SessionError, TransitionDecision, TransitionOutcome};
        let dir = tempfile::tempdir().unwrap();
        let data = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("1").unwrap();
        session.save_as("Original").unwrap();
        let id = session.current_id().unwrap();
        let mut writer = CalculationPadSession::new(&data);
        writer.request_open(id).unwrap();
        writer.replace_source("3").unwrap();
        writer.save().unwrap();
        session.replace_source("2").unwrap();
        let failed_save = session.save();
        let conflict = retained_document_conflict(&failed_save, session.current_id(), None);
        assert_eq!(conflict, Some(id));
        assert_eq!(document_surface_with_conflict(Panel::Closed, None, conflict), Surface::Conflict);
        assert_eq!(document_surface_with_conflict(Panel::SaveAs, None, conflict), Surface::SaveAs);
        let failed_copy = Err(SessionError::Store(PadStoreError::NameAlreadyExists("Original".into())));
        assert_eq!(retained_document_conflict(&failed_copy, Some(id), conflict), conflict);
        assert_eq!(retained_document_conflict(&failed_copy, None, conflict), None);
        assert_eq!(retained_document_conflict(&Ok(()), Some(id), conflict), None);
        let basis = session.evaluation_basis();
        assert!(document_receipt_current(Some(&session), basis, None, 7, 7));
        assert!(!document_receipt_current(Some(&session), basis, None, 8, 7));
        session.replace_source("22").unwrap();
        assert!(!document_receipt_current(Some(&session), basis, None, 7, 7));
        session.replace_source("2").unwrap();
        let basis = session.evaluation_basis();
        assert_eq!(session.request_open(id).unwrap(), TransitionOutcome::DecisionRequired);
        let pending = session.pending_transition();
        assert_eq!(document_surface_with_conflict(Panel::Closed, pending, conflict), Surface::Decision);
        assert!(!document_receipt_current(Some(&session), basis, None, 7, 7));
        session.resolve_pending(TransitionDecision::Cancel).unwrap();
        assert_eq!(session.source(), Some("2"));
        session.request_open(id).unwrap();
        session.resolve_pending(TransitionDecision::Discard).unwrap();
        assert_eq!(session.source(), Some("3"));
        assert_eq!(session.current_id(), Some(id));
    }

    #[test]
    fn pad_document_decision_keep_editing_retires_receipts_even_if_close_repeats() {
        use super::{DocumentPanel as Panel, DocumentSurface as Surface, document_surface};
        use calculation_pad::TransitionDecision;
        let dir = tempfile::tempdir().unwrap();
        let data = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        ).unwrap();
        let mut session = CalculationPadSession::new(&data);
        session.replace_source("255").unwrap();
        let basis = session.evaluation_basis();
        session.request_close().unwrap();
        let pending = session.pending_transition();
        assert_eq!(document_surface(Panel::Closed, pending), Surface::Decision);
        assert_eq!(document_surface(Panel::SaveAs, pending), Surface::SaveAs);
        assert!(document_receipt_current(Some(&session), basis, pending, 7, 7));
        session.resolve_pending(TransitionDecision::Cancel).unwrap();
        assert_eq!(document_surface(Panel::Closed, session.pending_transition()), Surface::Source);
        assert_eq!(session.source(), Some("255"));
        assert!(session.is_dirty());
        assert!(!document_receipt_current(Some(&session), basis, pending, 8, 7));
        session.request_close().unwrap();
        assert_eq!(pending, session.pending_transition());
        assert!(!document_receipt_current(Some(&session), basis, pending, 9, 7));
        assert!(document_receipt_current(Some(&session), basis, pending, 9, 9));
    }

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn pad_smart_enter_undo_redo_restores_directional_selection() {
        use super::*;

        let dir = tempfile::tempdir().unwrap();
        let data = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        ).unwrap();
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, pad) = app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| CalculationPadView::new(
                    window, cx, WeakEntity::new_invalid(), None, RootVisibility::new(),
                    Arc::new(RestartAdmission::default()), data,
                    JumpModeController::new(true, Default::default(), Default::default()),
                ))
            }).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            pad.update(cx, |view, cx| {
                let source = "    if x: trailing";
                view.session.as_mut().unwrap().replace_source(source).unwrap();
                view.set_editor_from_session(window, cx);
                let selection = 9..source.len();
                let (insertion, caret) = source_editor::smart_enter(source, selection.clone()).unwrap();
                let tag = view.smart_enter_history.clone();
                view.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(selection.clone(), true, cx);
                    assert!(editor.replace_tagged_range_at_caret(selection.clone(), &insertion, caret, &tag, window, cx));
                });
                let mut updated = source.to_owned();
                updated.replace_range(selection.clone(), &insertion);
                view.session.as_mut().unwrap().replace_source(updated.clone()).unwrap();
                view.replay_source_history(true, window, cx);
                assert_eq!(view.editor.read(cx).value().as_str(), source);
                assert_eq!(view.editor.read(cx).selected_range(), selection);
                assert!(view.editor.read(cx).is_selection_reversed());
                view.replay_source_history(false, window, cx);
                assert_eq!(view.editor.read(cx).value().as_str(), updated);
                assert_eq!(view.editor.read(cx).selected_range(), caret..caret);
            });
        });
    }

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn pad_dirty_decision_fits_compact_body_above_retained_inspector_and_compare() {
        use super::*;
        struct Host(Entity<CalculationPadView>);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div().id("test-pad-body").flex().flex_col()
                    .w(px(FLOATING_MIN_SIZE.width)).h(px(FLOATING_MIN_SIZE.height - ATTACHED_TITLE_HEIGHT))
                    .overflow_y_scroll().track_scroll(&self.0.read(cx).floating_body_scroll)
                    .child(self.0.clone())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let data = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        ).unwrap();
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, host) = app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let pad = cx.new(|cx| {
                    let mut view = CalculationPadView::new(
                        window, cx, WeakEntity::new_invalid(), None, RootVisibility::new(),
                        Arc::new(RestartAdmission::default()), data,
                        JumpModeController::new(true, Default::default(), Default::default()),
                    );
                    view.native = Some(attached_host_authority(&view.mount).native);
                    view.inspector.open = true;
                    view.comparison.open = true;
                    let session = view.session.as_mut().unwrap();
                    session.replace_source("255").unwrap();
                    session.request_close().unwrap();
                    assert!(view.document_jump_available_for_test(cx));
                    view
                });
                cx.new(|_| Host(pad))
            }).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            let pad = host.read(cx).0.clone();
            pad.update(cx, |view, cx| view.focus_content(window, cx));
            window.draw(cx).clear(cx);
            let pad = host.read(cx).0.read(cx);
            assert!(pad.document_decision_focus[2].is_focused(window));
            assert!(pad.inspector.open && pad.comparison.open);
            assert_eq!(pad.floating_body_scroll.max_offset().y, px(0.));
            let pad = host.read(cx).0.clone();
            pad.update(cx, |pad, cx| pad.focus.focus(window, cx));
            window.draw(cx).clear(cx);
            let pad = host.read(cx).0.read(cx);
            assert!(pad.focus.is_focused(window));
            assert!(super::context_stack_has_primary(&window.context_stack(), "CalculationPad"));
            assert!(!pad.focus.contains(&pad.editor.focus_handle(cx), window));
        });
        for button in ["pad-decision-save", "pad-decision-discard", "pad-decision-cancel", "pad-decision-change-window"] {
            let bounds = visual.debug_bounds(button).unwrap();
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(FLOATING_MIN_SIZE.height - ATTACHED_TITLE_HEIGHT));
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(FLOATING_MIN_SIZE.width));
        }
    }

    #[cfg(debug_assertions)]
    #[::core::prelude::v1::test]
    fn pad_host_preparation_preserves_pending_decision_and_its_focus() {
        use super::*;
        struct Host(Entity<CalculationPadView>);
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().child(self.0.clone())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let data = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            dir.path().join("settings.json"),
        ).unwrap();
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, host) = app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let pad = cx.new(|cx| {
                    let mut view = CalculationPadView::new(
                        window, cx, WeakEntity::new_invalid(), None, RootVisibility::new(),
                        Arc::new(RestartAdmission::default()), data,
                        JumpModeController::new(true, Default::default(), Default::default()),
                    );
                    view.native = Some(attached_host_authority(&view.mount).native);
                    let session = view.session.as_mut().unwrap();
                    session.replace_source("255").unwrap();
                    assert!(matches!(session.request_new().unwrap(), calculation_pad::TransitionOutcome::DecisionRequired));
                    view
                });
                cx.new(|_| Host(pad))
            }).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            let pad = host.read(cx).0.clone();
            pad.update(cx, |view, cx| {
                view.editor.update(cx, |editor, cx| editor.set_value("255".to_owned(), window, cx));
                view.document_decision_focus[1].focus(window, cx);
            });
            window.draw(cx).clear(cx);
            pad.update(cx, |view, cx| {
                assert_eq!(view.capture_transition_focus(window, cx), calculation_pad_host::FocusTarget::DocumentDecision(1));
                let session = view.session.as_ref().unwrap();
                let before = (session.source().map(str::to_owned), session.revision(), session.evaluation_basis(),
                    session.pending_transition(), session.is_dirty(), session.can_undo());
                view.transition = 1;
                view.transition_pending = true;
                view.transition_guard.store(1, Ordering::Release);
                let receipt = calculation_pad_host::TransitionReceipt {
                    mount: view.mount.clone(), transition: 1, source_mode: view.presentation,
                    source_presentation: view.presentation_epoch, source_window: view.host.window_id(),
                    source_native: view.native.unwrap(), source_visibility_revision: 0,
                    destination_window: window.window_handle().window_id(),
                };
                view.prepare_transition_destination(receipt, window, cx).unwrap();
                let session = view.session.as_ref().unwrap();
                let after = (session.source().map(str::to_owned), session.revision(), session.evaluation_basis(),
                    session.pending_transition(), session.is_dirty(), session.can_undo());
                assert_eq!(before, after);
                assert!(view.pending_presentation.as_ref().is_some_and(|prepared| prepared.transfer_state));
                view.cancel_transition(1, "Test cancelled the window switch.", cx);
                assert_eq!(view.capture_transition_focus(window, cx), calculation_pad_host::FocusTarget::DocumentDecision(1));
                view.document_decision_focus[DOCUMENT_HOST_FOCUS_INDEX].focus(window, cx);
                let host_focus = calculation_pad_host::FocusTarget::DocumentDecision(DOCUMENT_HOST_FOCUS_INDEX);
                assert_eq!(view.capture_transition_focus(window, cx), host_focus);
                assert!(view.transition_focus_handle(host_focus, cx).is_some_and(|focus| focus.is_focused(window)));
                assert!(view.session.as_ref().unwrap().pending_transition().is_some());
            });
        });
    }

    #[test]
    fn document_loan_restores_failed_transition_without_window_delivery() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("unsaved = 4").unwrap();
        let evaluation_before_close = session.evaluation_basis();
        assert!(matches!(
            session.request_close().unwrap(),
            calculation_pad::TransitionOutcome::DecisionRequired
        ));
        let failed_save = session.resolve_pending_if(
            calculation_pad::TransitionDecision::Save,
            || false,
        );
        assert!(matches!(
            failed_save,
            Err(calculation_pad::SessionError::Store(
                calculation_pad::PadStoreError::Revoked
            ))
        ));

        // The owner receipt deliberately has no WindowHandle. The session and its
        // dirty resolution baseline must settle even when presentation delivery
        // cannot reach the issuing window.
        let owner = super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let receipt = DocumentLoanReceipt {
            mount: mount.clone(),
            attempt: 12,
            host: attached_host_authority(&mount),
        };
        let mut retained_session = None;
        assert!(restore_document_loan(
            &receipt,
            &mount,
            12,
            &mut retained_session,
            session,
        )
        .is_ok());
        let restored = retained_session.unwrap();
        assert_eq!(restored.source(), Some("unsaved = 4"));
        assert_eq!(restored.evaluation_basis(), evaluation_before_close);
        assert!(restored.is_dirty());
        assert_eq!(
            restored.pending_transition(),
            Some(calculation_pad::PendingTransition::Close)
        );
        assert!(!close_settlement_is_terminal(true, false, Some(&restored)));
    }

    #[test]
    fn document_loan_receipt_rejects_stale_duplicate_and_retired_returns() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        )
        .unwrap();
        let mut first = CalculationPadSession::new(&root);
        first.replace_source("first = 1").unwrap();
        let mut duplicate = CalculationPadSession::new(&root);
        duplicate.replace_source("duplicate = 2").unwrap();

        let owner = super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let receipt = DocumentLoanReceipt {
            mount: mount.clone(),
            attempt: 7,
            host: attached_host_authority(&mount),
        };
        let mut retained_session = None;
        assert!(restore_document_loan(
            &receipt,
            &mount,
            6,
            &mut retained_session,
            first,
        )
        .is_err());
        assert!(retained_session.is_none());
        assert!(restore_document_loan(
            &receipt,
            &mount,
            7,
            &mut retained_session,
            duplicate,
        )
        .is_ok());
        assert_eq!(retained_session.as_ref().and_then(|session| session.source()), Some("duplicate = 2"));

        let mut double_delivery = CalculationPadSession::new(&root);
        double_delivery.replace_source("stale = 3").unwrap();
        assert!(restore_document_loan(
            &receipt,
            &mount,
            7,
            &mut retained_session,
            double_delivery,
        )
        .is_err());
        assert_eq!(retained_session.as_ref().and_then(|session| session.source()), Some("duplicate = 2"));

        let remounted = owner.attach();
        let mut remount_session = CalculationPadSession::new(&root);
        remount_session.replace_source("remount = 5").unwrap();
        let mut remount_slot = None;
        assert!(restore_document_loan(
            &receipt,
            &remounted,
            7,
            &mut remount_slot,
            remount_session,
        )
        .is_err());
        assert!(remount_slot.is_none());

        owner.retire();
        let mut retired_return = CalculationPadSession::new(&root);
        retired_return.replace_source("retired = 4").unwrap();
        let mut empty_slot = None;
        assert!(restore_document_loan(
            &receipt,
            &mount,
            7,
            &mut empty_slot,
            retired_return,
        )
        .is_err());
        assert!(empty_slot.is_none());
    }

    #[test]
    fn presentation_transition_waits_for_issued_work_and_format_writes() {
        assert!(transition_work_is_clear(false, false, false, false, true, false, false));
        assert!(!transition_work_is_clear(true, false, false, false, true, false, false));
        assert!(!transition_work_is_clear(false, true, true, false, true, false, false));
        assert!(!transition_work_is_clear(false, false, true, false, true, false, false));
        assert!(!transition_work_is_clear(false, false, false, true, true, false, false));
        assert!(!transition_work_is_clear(false, false, false, false, false, false, false));
        assert!(!transition_work_is_clear(false, false, false, false, true, true, false));
        assert!(!transition_work_is_clear(false, false, false, false, true, false, true));
    }

    #[test]
    fn closed_native_pad_does_not_wait_for_a_settled_session_loan() {
        assert!(!host_work_pending(false, false, false, false, false, false));
        assert!(host_work_pending(true, false, false, false, false, false));
        assert!(host_work_pending(true, false, false, true, true, false));
        assert!(host_work_pending(true, true, true, false, true, false));
        assert!(host_work_pending(true, false, false, false, true, true));
    }

    #[test]
    fn uncertain_format_only_defers_transitions_that_move_editor_state() {
        assert!(transition_format_allowed(false, false, true));
        assert!(!transition_format_allowed(true, false, false));
        assert!(!transition_format_allowed(false, true, true));
        assert!(transition_format_allowed(false, true, false));
    }

    #[test]
    fn attached_pad_reveal_requires_exact_open_workspace_mount() {
        let owner = super::utility_mount::MountOwner::default();
        let first_receipt = owner.attach();
        let mount = super::floating_workspace::MountIdentity {
            generation: first_receipt.generation(),
            session_epoch: 0,
        };
        owner.retire();
        let reopened_receipt = owner.attach();
        let reopened = super::floating_workspace::MountIdentity {
            generation: reopened_receipt.generation(),
            session_epoch: 0,
        };
        assert!(!first_receipt.is_current());
        assert!(reopened_receipt.is_current());
        assert!(attached_pad_reveal_receipt_current(true, mount, mount, true));
        assert!(!attached_pad_reveal_receipt_current(true, mount, reopened, true));
        assert!(!attached_pad_reveal_receipt_current(false, mount, mount, true));
        assert!(!attached_pad_reveal_receipt_current(true, mount, mount, false));
    }

    #[test]
    fn pad_close_shortcut_requires_exact_control_w() {
        let ctrl = super::Modifiers { control: true, ..Default::default() };
        assert!(super::pad_close_shortcut("w", ctrl));
        assert!(!super::pad_close_shortcut("s", ctrl));
        assert!(!super::pad_close_shortcut("w", Default::default()));
        assert!(!super::pad_close_shortcut("w", super::Modifiers { shift: true, ..ctrl }));
        assert!(!super::pad_close_shortcut("w", super::Modifiers { alt: true, ..ctrl }));
    }

    #[test]
    fn close_decision_cancel_keeps_pad_open_and_reopen_reuses_the_session() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            temp.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("unsaved = 4").unwrap();
        let evaluation_before_close = session.evaluation_basis();
        assert!(close_command_may_retire(&super::DocumentCommand::Close));
        assert!(close_command_may_retire(&super::DocumentCommand::Resolve(
            calculation_pad::TransitionDecision::Save,
        )));
        assert!(close_command_may_retire(&super::DocumentCommand::SaveAs(
            "owned name".to_owned(),
        )));
        assert!(!close_command_may_retire(&super::DocumentCommand::Save));
        assert!(!close_command_may_retire(&super::DocumentCommand::New));

        assert!(matches!(
            session.request_close().unwrap(),
            calculation_pad::TransitionOutcome::DecisionRequired
        ));
        assert!(!close_settlement_is_terminal(true, true, Some(&session)));
        assert!(matches!(
            session
                .resolve_pending(calculation_pad::TransitionDecision::Cancel)
                .unwrap(),
            calculation_pad::TransitionOutcome::Cancelled
        ));
        assert_eq!(session.source(), Some("unsaved = 4"));
        assert_eq!(session.evaluation_basis(), evaluation_before_close);
        assert!(!close_settlement_is_terminal(true, true, Some(&session)));
        assert!(!close_settlement_is_terminal(true, false, Some(&session)));

        assert!(matches!(
            session.request_close().unwrap(),
            calculation_pad::TransitionOutcome::DecisionRequired
        ));
        session
            .resolve_pending(calculation_pad::TransitionDecision::Discard)
            .unwrap();
        assert!(session.source().is_none());
        assert!(close_settlement_is_terminal(true, true, Some(&session)));
        assert!(!close_settlement_is_terminal(false, true, Some(&session)));
        assert!(!close_settlement_is_terminal(true, false, Some(&session)));

        session.request_new().unwrap();
        assert!(session.source().is_some());
        let old_mount = super::floating_workspace::MountIdentity {
            generation: 13,
            session_epoch: 0,
        };
        let new_mount = super::floating_workspace::MountIdentity {
            generation: 14,
            session_epoch: 0,
        };
        assert!(!attached_pad_reveal_receipt_current(
            true, old_mount, new_mount, true
        ));
        assert!(attached_pad_reveal_receipt_current(
            true, new_mount, new_mount, true
        ));
    }

    #[test]
    fn copy_receipt_rejects_changed_basis_and_pending_decision() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        let initial = session.evaluation_basis().unwrap();
        assert!(copy_basis_is_current(Some(&session), initial));
        session.replace_source("x = 1").unwrap();
        assert!(!copy_basis_is_current(Some(&session), initial));
        let edited = session.evaluation_basis().unwrap();
        session.request_new().unwrap();
        assert!(!copy_basis_is_current(Some(&session), edited));
    }

    #[test]
    fn copy_target_uses_current_line_and_keeps_canonical_payload() {
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("1234.567\n2").unwrap();
        let stale = session.line_id(1).unwrap();
        session.replace_source("1234.567").unwrap();
        session.request_calculate();
        let evaluation = session.shared_evaluation().unwrap();
        let line = evaluation.lines[0].id;
        let prefs = multi_launcher::settings::CalculationPadDisplayPreferences { number_mode: multi_launcher::settings::CalculationPadNumberMode::Fixed, decimal_places: 2, group_digits: true, ..Default::default() };
        let canonical = copy_payload(&evaluation, CopyTarget::CanonicalLine(line), 7, false, prefs).unwrap();
        assert_eq!(copy_payload(&evaluation, CopyTarget::FormattedLine { line, revision: 7 }, 7, false, prefs).as_deref(), Some("1,234.57"));
        assert_ne!(canonical, "1,234.57");
        assert_eq!(copy_payload(&evaluation, CopyTarget::CanonicalLine(line), 8, true, prefs), Some(canonical));
        assert!(copy_payload(&evaluation, CopyTarget::FormattedLine { line, revision: 7 }, 8, false, prefs).is_none());
        assert!(copy_payload(&evaluation, CopyTarget::FormattedLine { line, revision: 7 }, 7, true, prefs).is_none());
        assert!(copy_payload(&evaluation, CopyTarget::CanonicalLine(stale), 7, false, prefs).is_none());
    }
}
