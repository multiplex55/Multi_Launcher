//! Integer inspection retains local edits until an explicit refresh or insertion.
use super::*;
use multi_launcher::calculation_pad::InspectorFormatOptions;
use multi_launcher::settings::ProgrammerInspectorPreferences as Preferences;
use multi_launcher::calculation_pad::{DocumentIncarnation, IntegerMode, IntegerWidth, InspectorAnnotation, ProgrammerInspector};
use multi_launcher::common::numeric_base::NumericBase;
use multi_launcher::calculation_pad::{ComparisonContext, ComparisonRequest, ComparisonResult, ComparisonResultRef, ComparisonSlot, CalculationValue, MAX_EXPRESSION_BYTES};

const BASE_ROWS: [(&str, NumericBase); 4] = [
    ("Binary", NumericBase::Binary),
    ("Octal", NumericBase::Octal),
    ("Decimal", NumericBase::Decimal),
    ("Hexadecimal", NumericBase::Hexadecimal),
];

// Label's default ID is the caller location, shared by every iteration of a loop.
enum InspectorLabel {
    BaseTitle(usize),
    BaseValue(usize),
    Group(u32),
    Draft(usize),
    Annotation(u32, u32),
    Side(usize),
    Selected(usize),
    Result(bool),
    Radices(bool),
}

impl InspectorLabel {
    fn id(self) -> ElementId {
        match self {
            Self::BaseTitle(i) => ("inspector-base-title", i).into(),
            Self::BaseValue(i) => ("inspector-base-value", i).into(),
            Self::Group(start) => ("inspector-group-title", start as usize).into(),
            Self::Draft(i) => ("inspector-draft-label", i).into(),
            Self::Annotation(start, end) => format!("inspector-annotation-{start}-{end}").into(),
            Self::Side(i) => ("inspector-side", i).into(),
            Self::Selected(i) => ("inspector-selected-result", i).into(),
            Self::Result(right) => ("inspector-result", usize::from(right)).into(),
            Self::Radices(right) => ("inspector-radices", usize::from(right)).into(),
        }
    }
}

fn parse_grouping(text: &str) -> Option<u8> {
    text.trim().parse::<u8>().ok().filter(|value| *value <= 128)
}

fn bit_groups(width: u32) -> impl Iterator<Item = u32> {
    [1, 2, 4, 8, 16, 32, 64, 128].into_iter().filter(move |group| *group <= width)
}

fn preferences(options: InspectorFormatOptions) -> Preferences {
    Preferences { prefix: options.prefix, pad_to_width: options.pad_to_width, grouping: options.grouping }
}

fn format_options(value: Preferences) -> InspectorFormatOptions {
    InspectorFormatOptions { prefix: value.prefix, pad_to_width: value.pad_to_width, grouping: value.grouping }
}

#[derive(Default)]
struct ComparisonPanel {
    open: bool,
    inputs: Option<[Entity<InputState>; 2]>,
    subscriptions: Vec<Subscription>,
    selected: [Option<ComparisonResultRef>; 2],
    result: Option<ComparisonResult>,
    selection: Option<(Option<LineId>, Option<SourceCaret>)>,
    opening_caret: Option<SourceCaret>,
}

fn comparison_selected_line(live_result: Option<LineId>, live_caret: Option<LineId>,
    caret_changed: bool, inspector_line: Option<LineId>) -> Option<LineId> {
    live_result.or_else(|| if caret_changed { live_caret.or(inspector_line) }
        else { inspector_line.or(live_caret) })
}

fn bounded_expression(mut text: String) -> String {
    let mut end = text.len().min(MAX_EXPRESSION_BYTES);
    while !text.is_char_boundary(end) { end -= 1; }
    text.truncate(end);
    text
}

fn comparison_current(open: bool, result: &ComparisonResult, context: &ComparisonContext,
    request: &ComparisonRequest, selection: &(Option<LineId>, Option<SourceCaret>),
    frozen_selection: Option<&(Option<LineId>, Option<SourceCaret>)>) -> bool {
    open && result.context == *context && result.request == *request && frozen_selection == Some(selection)
}

fn comparison_copy(side: &multi_launcher::calculation_pad::ComparisonSide) -> String {
    side.value.as_ref().ok().and_then(CalculationValue::canonical_result)
        .unwrap_or_else(|| side.formatted())
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) open: bool,
    model: ProgrammerInspector,
    line: Option<LineId>,
    pub(super) epoch: u64,
    error: Option<String>,
    inputs: Option<[Entity<InputState>; 4]>,
    target_mode: Option<IntegerMode>,
    bit_grouping: Option<u32>,
    preference_lease: Option<Arc<AtomicBool>>,
    grouping_input: Option<Entity<InputState>>,
    preference_error: Option<String>,
    baseline: Option<Preferences>,
    file_busy: bool,
    file_choosing: bool,
    file_feedback: Option<String>,
    pending_labels: Option<(Vec<InspectorAnnotation>, (DocumentIncarnation, u64))>,
    file_lease: Option<Arc<AtomicBool>>,
    comparison: ComparisonPanel,
}

#[derive(Clone, Copy)]
enum Operation {
    Toggle(u32),
    Mode(IntegerMode),
    Reinterpret,
    ShiftLeft(i128),
    ShiftRight(i128),
    RotateLeftBy(i128),
    RotateRightBy(i128),
    Mask(u32, u32),
    Extract(u32, u32),
    Not,
    Refresh,
    Format(InspectorFormatOptions),
}

#[derive(Clone, Copy)]
enum DraftAction { Left, Right, RotateLeft, RotateRight, Mask, Extract, Annotate }

#[derive(Clone, Copy, PartialEq, Eq)]
enum LabelFileAction { Import, Export }

fn label_file_current(open: bool, epoch: u64, expected_epoch: u64, lease: bool,
    stamp: Option<(DocumentIncarnation, u64)>, expected: (DocumentIncarnation, u64)) -> bool {
    open && epoch == expected_epoch && lease && stamp == Some(expected)
}

fn draft_operation(action: DraftAction, fields: &[String; 4]) -> Result<Option<Operation>, String> {
    let count = || fields[0].trim().parse::<i128>().map_err(|_| "Enter a valid shift or rotate count.".to_owned());
    let range = || -> Result<(u32, u32), String> {
        let start = fields[1].trim().parse::<u32>().map_err(|_| "Enter a valid bit range.".to_owned())?;
        let end = fields[2].trim().parse::<u32>().map_err(|_| "Enter a valid bit range.".to_owned())?;
        if start >= end || end > 128 { return Err("Enter a valid bit range.".into()); }
        Ok((start, end - start))
    };
    Ok(Some(match action {
        DraftAction::Left => Operation::ShiftLeft(count()?),
        DraftAction::Right => Operation::ShiftRight(count()?),
        DraftAction::RotateLeft => Operation::RotateLeftBy(count()?),
        DraftAction::RotateRight => Operation::RotateRightBy(count()?),
        DraftAction::Mask => { let (start, count) = range()?; Operation::Mask(start, count) }
        DraftAction::Extract => { let (start, count) = range()?; Operation::Extract(start, count) }
        DraftAction::Annotate => { range()?; return Ok(None); }
    }))
}

impl Panel {
    pub(super) fn retire_preferences(&mut self) {
        if let Some(lease) = self.preference_lease.take() {
            lease.store(false, Ordering::Release);
        }
    }

    pub(super) fn file_choosing(&self) -> bool { self.file_choosing }
    pub(super) fn revoke_file_effect(&self) {
        if let Some(lease) = &self.file_lease { lease.store(false, Ordering::Release); }
    }
    pub(super) fn retire_file(&mut self) {
        if let Some(lease) = self.file_lease.take() { lease.store(false, Ordering::Release); }
        self.file_busy = false;
        self.file_choosing = false;
        self.pending_labels = None;
    }
    fn apply_draft(&mut self, action: DraftAction, fields: [String; 4]) {
        self.retire_file();
        match draft_operation(action, &fields) {
            Err(error) => self.error = Some(error),
            Ok(Some(operation)) => self.operate(operation),
            Ok(None) => {
                let start = fields[1].trim().parse::<u32>().unwrap();
                let end = fields[2].trim().parse::<u32>().unwrap();
                self.error = self.model.set_annotation(start..end, fields[3].clone()).err().map(|error| format!("{error:?}"));
            }
        }
    }
    fn observe(&mut self, session: Option<&CalculationPadSession>) {
        let candidate = self.line.and_then(|line| session?.inspector_source(line));
        self.model.observe(candidate);
        self.clamp_bits();
    }

    fn clamp_bits(&mut self) {
        self.bit_grouping = Some(self.bit_grouping.unwrap_or(4).min(self.model.value().mode().width().bits()));
    }

    fn source_current(&self, session: Option<&CalculationPadSession>) -> bool {
        self.model.adopted().is_some_and(|source| {
            self.line == Some(source.line_id)
                && session
                    .and_then(|session| session.inspector_source(source.line_id))
                    .as_ref()
                    == Some(source)
        })
    }

    pub(super) fn payload(&self, session: Option<&CalculationPadSession>, basis: EvaluationBasis, target: CopyTarget) -> Option<String> {
        if !self.open || !copy_basis_is_current(session, basis)
            || (self.model.adopted().is_some() && !self.source_current(session)) {
            return None;
        }
        match target {
            CopyTarget::Inspector => Some(self.model.canonical_expression()),
            CopyTarget::InspectorBase(base) if self.preference_lease.is_none() => Some(self.model.format(base)),
            _ => None,
        }
    }

    fn operate(&mut self, operation: Operation) {
        self.retire_file();
        let result = match operation {
            Operation::Toggle(bit) => self.model.toggle_bit(bit),
            Operation::Mode(mode) => {
                let result = self.model.checked_cast(mode);
                self.target_mode = result.is_err().then_some(mode);
                result
            }
            Operation::Reinterpret => {
                if let Some(mode) = self.target_mode.take() { self.model.reinterpret_bits(mode); }
                Ok(())
            }
            Operation::ShiftLeft(count) => self.model.shift_left(count),
            Operation::ShiftRight(count) => self.model.shift_right(count),
            Operation::RotateLeftBy(count) => self.model.rotate_left(count),
            Operation::RotateRightBy(count) => self.model.rotate_right(count),
            Operation::Mask(start, count) => self.model.field_mask(start, count),
            Operation::Extract(start, count) => self.model.extract_bits(start, count),
            Operation::Not => {
                self.model.bit_not();
                Ok(())
            }
            Operation::Refresh => {
                let result = self.model.refresh();
                if result.is_ok() { self.target_mode = None; }
                result
            }
            Operation::Format(options) => self.model.set_format_options(options),
        };
        self.clamp_bits();
        self.error = result.err().map(|error| format!("{error:?}"));
    }
}

impl CalculationPadView {
    pub(super) fn inspector_composition_active(&self, cx: &App) -> bool {
        let panel = &self.inspector;
        panel.open && (panel.grouping_input.as_ref().is_some_and(|input| input.read(cx).has_active_composition())
            || panel.inputs.as_ref().is_some_and(|inputs| inputs.iter().any(|input| input.read(cx).has_active_composition()))
            || panel.comparison.open && panel.comparison.inputs.as_ref()
                .is_some_and(|inputs| inputs.iter().any(|input| input.read(cx).has_active_composition())))
    }

    fn inspector_comparison_selection(&self) -> (Option<LineId>, Option<SourceCaret>) {
        (self.inspector_comparison_candidate().map(|reference| reference.line_id), self.source_caret.placed.clone())
    }

    fn inspector_comparison_candidate(&self) -> Option<ComparisonResultRef> {
        let context = self.session.as_ref()?.comparison_context()?;
        let caret_line = (|| {
            let caret = self.source_caret.placed.as_ref()?;
            if caret.basis != context.basis { return None; }
            let session = self.session.as_ref()?;
            let source = session.source()?;
            let prefix = source.get(..caret.selection.start)?;
            session.line_id(prefix.bytes().filter(|b| *b == b'\n').count())
        })();
        let result_line = self.result_context.and_then(|(basis, line, revision, _)| {
            (basis == context.basis && revision == self.visibility.request_revision.load(Ordering::Acquire)).then_some(line)
        });
        let line = comparison_selected_line(result_line, caret_line,
            self.source_caret.placed != self.inspector.comparison.opening_caret, self.inspector.line)?;
        context.rows.iter().any(|row| row.id == line && matches!(row.outcome, LineOutcome::Value(_)))
            .then_some(ComparisonResultRef { incarnation: context.incarnation, document_id: context.document_id, line_id: line })
    }

    fn inspector_comparison_request(&self, cx: &App) -> Option<ComparisonRequest> {
        let panel = &self.inspector.comparison;
        let inputs = panel.inputs.as_ref()?;
        let slot = |index: usize| match panel.selected[index] {
            Some(reference) => ComparisonSlot::Result(reference),
            None => ComparisonSlot::Expression(bounded_expression(inputs[index].read(cx).value().to_string())),
        };
        Some(ComparisonRequest { left: slot(0), right: slot(1) })
    }

    fn inspector_comparison_current<'a>(&'a self, cx: &App) -> Option<&'a ComparisonResult> {
        let panel = &self.inspector.comparison;
        if !self.inspector.open || !panel.open { return None; }
        let result = panel.result.as_ref()?;
        let context = self.session.as_ref()?.comparison_context()?;
        let request = self.inspector_comparison_request(cx)?;
        comparison_current(self.inspector.open && panel.open, result, &context, &request, &self.inspector_comparison_selection(), panel.selection.as_ref())
            .then_some(result)
    }

    pub(super) fn inspector_comparison_text(&self, basis: EvaluationBasis, right: bool, cx: &App) -> Option<String> {
        let result = self.inspector_comparison_current(cx)?;
        if result.context.basis != basis { return None; }
        let side = if right { &result.right } else { &result.left };
        Some(comparison_copy(side))
    }

    fn init_inspector_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspector.comparison.inputs.is_none() {
            let inputs = std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx)));
            for (index, input) in inputs.iter().enumerate() {
                let sub = cx.subscribe_in(input, window, move |view, source, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change) || !view.inspector.comparison.inputs.as_ref()
                        .is_some_and(|inputs| inputs[index].entity_id() == source.entity_id()) { return; }
                    let text = source.read(cx).value().to_string();
                    let bounded = bounded_expression(text.clone());
                    if bounded != text { source.update(cx, |input, cx| input.set_value(bounded, window, cx)); }
                    view.inspector.comparison.selected[index] = None;
                    view.revoke_copy();
                    cx.notify();
                });
                self.inspector.comparison.subscriptions.push(sub);
            }
            self.inspector.comparison.inputs = Some(inputs);
        }
    }

    fn inspector_label_file(&mut self, action: LabelFileAction, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.inspector.epoch != epoch || self.inspector.file_busy || !self.parent_actions_available(window, cx) { return; }
        let Some(stamp) = self.session.as_ref().and_then(|s| s.document_incarnation().zip(s.revision())) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let Some(authority) = self.host_authority_receipt() else { return; };
        if !self.host_authority_is_current(&authority, window, cx) || window.has_active_prompt() { return; }
        self.revoke_copy();
        self.inspector.retire_file();
        let lease = Arc::new(AtomicBool::new(true));
        self.inspector.file_lease = Some(lease.clone());
        self.inspector.file_busy = true;
        self.inspector.file_choosing = true;
        self.inspector.file_feedback = None;
        let picker = rfd::FileDialog::new().set_parent(&*window).add_filter("Bit labels", &["json"]);
        let worker_lease = lease.clone();
        let worker_authority = authority.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !worker_lease.load(Ordering::Acquire) || !worker_authority.worker_current(&visibility, &admission) { return Ok(None); }
            let path = match action {
                LabelFileAction::Import => picker.pick_file(),
                LabelFileAction::Export => picker.set_file_name("bit-labels.json").save_file(),
            };
            let Some(path) = path.filter(|_| worker_lease.load(Ordering::Acquire) && worker_authority.worker_current(&visibility, &admission)) else { return Ok(None); };
            let labels = if action == LabelFileAction::Import {
                Some(multi_launcher::calculation_pad::read_bit_labels(&path).map_err(|e| e.to_string())?)
            } else { None };
            Ok::<_, String>(Some((path, labels)))
        });
        let owner = cx.entity().downgrade();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = host.update(cx, |_, window, app| { let _ = owner.update(app, |view, cx| {
                let current = label_file_current(view.inspector.open, view.inspector.epoch, epoch,
                    lease.load(Ordering::Acquire) && view.current(window, cx) && view.host_authority_is_current(&authority, window, cx)
                        && !window.has_active_prompt(), view.session.as_ref().and_then(|s| s.document_incarnation().zip(s.revision())), stamp);
                if !current {
                    if view.inspector.file_lease.as_ref().is_some_and(|live| Arc::ptr_eq(live, &lease)) {
                        view.inspector.retire_file();
                        cx.notify();
                    }
                    return;
                }
                view.inspector.file_busy = false;
                view.inspector.file_choosing = false;
                match result {
                    Err(error) => view.inspector.file_feedback = Some(format!("Could not import labels: {error}")),
                    Ok(None) => {},
                    Ok(Some((_, Some(labels)))) => {
                        if !view.inspector.model.annotations().is_empty() && view.inspector.model.annotations() != labels.as_slice() {
                            view.inspector.pending_labels = Some((labels, stamp));
                        } else {
                            let count = labels.len();
                            match view.inspector.model.replace_annotations(labels) {
                                Ok(()) => view.inspector.file_feedback = Some(format!("Imported {count} labels.")),
                                Err(error) => view.inspector.file_feedback = Some(format!("Could not import labels: {error:?}")),
                            }
                        }
                    }
                    Ok(Some((path, None))) => {
                        let labels = view.inspector.model.annotations().to_vec();
                        let width = view.inspector.model.value().mode().width().bits();
                        view.inspector.file_busy = true;
                        let write_lease = lease.clone();
                        let write_authority = authority.clone();
                        let visibility = view.visibility.clone();
                        let admission = view.admission.clone();
                        let task = cx.background_executor().spawn(async move {
                            if !write_lease.load(Ordering::Acquire) || !write_authority.worker_current(&visibility, &admission) { return None; }
                            Some(multi_launcher::calculation_pad::write_bit_labels(&path, &labels, width).map(|()| labels.len()).map_err(|e| e.to_string()))
                        });
                        let owner = cx.entity().downgrade();
                        cx.spawn(async move |_, cx| {
                            let _write_permit = _permit;
                            let result = task.await;
                            let _ = owner.update(cx, |view, cx| {
                                if !view.inspector.file_lease.as_ref().is_some_and(|live| Arc::ptr_eq(live, &lease)) { return; }
                                if view.inspector.epoch != epoch || !lease.load(Ordering::Acquire)
                                    || view.session.as_ref().and_then(|s| s.document_incarnation().zip(s.revision())) != Some(stamp) {
                                    view.inspector.retire_file();
                                    cx.notify();
                                    return;
                                }
                                view.inspector.file_busy = false;
                                view.inspector.file_feedback = result.map(|r| match r {
                                    Ok(count) => format!("Exported {count} labels."),
                                    Err(error) => format!("Could not export labels: {error}"),
                                });
                                view.inspector.retire_file();
                                cx.notify();
                            });
                        }).detach();
                    }
                }
                cx.notify();
            }); });
        }).detach();
        cx.notify();
    }
    pub(super) fn open_inspector(
        &mut self,
        line: Option<LineId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.parent_actions_available(window, cx) {
            return;
        }
        if let Some(line) = line
            && self
                .session
                .as_ref()
                .and_then(|session| session.inspector_source(line))
                .is_none()
        {
            return;
        }
        self.inspector.line = line;
        self.inspector.retire_file();
        self.inspector.file_feedback = None;
        self.inspector.observe(self.session.as_ref());
        self.inspector.open = true;
        if self.inspector.inputs.is_none() {
            self.inspector.inputs = Some(std::array::from_fn(|index| cx.new(|cx| {
                InputState::new(window, cx).default_value(["1", "0", "1", ""][index].to_owned())
            })));
        }
        self.init_inspector_comparison(window, cx);
        self.inspector.comparison.open = false;
        self.inspector.comparison.result = None;
        self.inspector.comparison.selection = None;
        self.inspector.comparison.opening_caret = self.source_caret.placed.clone();
        self.inspector.comparison.selected = [None; 2];
        self.inspector.epoch = self.inspector.epoch.wrapping_add(1);
        self.inspector.error = None;
        self.revoke_copy();
        self.inspector.retire_preferences();
        if self.inspector.grouping_input.is_none() {
            self.inspector.grouping_input = Some(cx.new(|cx| InputState::new(window, cx).placeholder("0–128")));
        }
        self.request_body_reveal(BodySection::Inspector, window, cx);
        self.inspector_preferences(None, cx);
        cx.notify();
    }

    fn inspector_insert(&mut self, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        if epoch != self.inspector.epoch
            || !self.parent_actions_available(window, cx)
            || !self.inspector.source_current(self.session.as_ref())
        {
            return;
        }
        let Some(_permit) = self.admission.admit() else {
            return;
        };
        if self.host.window_id() != window.window_handle().window_id()
            || checked_native_window(window).ok().flatten() != self.native
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(caret) = self.confirmed_source_caret(cx) else {
            self.inspector.error = Some("Select an insertion point in the source editor.".into());
            cx.notify();
            return;
        };
        let Ok(request) = self.inspector.model.insert_request(caret.selection.clone()) else {
            return;
        };
        let insertion_end = request.target().start + request.expression().len();
        match self
            .session
            .as_mut()
            .unwrap()
            .apply_inspector_insert(request)
        {
            Ok(true) => {
                self.revoke_copy();
                self.completion_suppressed_revision = self
                    .session
                    .as_ref()
                    .and_then(|session| session.document_incarnation().zip(session.revision()));
                self.completion_receipt = None;
                self.last_source_result_reveal = None;
                self.result_menu = None;
                self.result_context = None;
                self.source_caret = SourceCaretState::default();
                self.set_editor_from_session(window, cx);
                self.set_source_selection(insertion_end..insertion_end, cx);
                self.editor.focus_handle(cx).focus(window, cx);
                self.editor.update(cx, |editor, cx| {
                    editor.reveal_range_centered(insertion_end..insertion_end, cx)
                });
                self.inspector.error = None;
            }
            Ok(false) => {}
            Err(error) => self.inspector.error = Some(format!("{error:?}")),
        }
        cx.notify();
    }

    fn inspector_preferences(&mut self, desired: Option<Preferences>, cx: &mut Context<Self>) {
        if self.inspector.preference_lease.is_some() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(host) = self.host_authority_receipt() else { return; };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else { return; };
        let workers = root.settings_save_workers.clone();
        let path = root.settings_path.clone();
        let lease = Arc::new(AtomicBool::new(true));
        let task = if let Some(desired) = desired {
            let Some(baseline) = self.inspector.baseline else { return; };
            if desired == baseline { return; }
            let worker_lease = lease.clone();
            let visibility = self.visibility.clone();
            let admission = self.admission.clone();
            let authority = host.clone();
            let current = Arc::new(move || worker_lease.load(Ordering::Acquire)
                && authority.worker_current(&visibility, &admission));
            let (receiver, token) = match workers.begin_programmer_inspector_save(path, baseline, desired, current) {
                Ok(pair) => pair,
                Err(error) => {
                    self.inspector.preference_error = Some(error);
                    cx.notify();
                    return;
                }
            };
            self.revoke_copy();
            cx.background_executor().spawn(async move {
                let result = receiver.recv().map_err(|error| error.to_string()).and_then(|result| result);
                workers.acknowledge_boolean_preference_save(token.id());
                result.map(|()| desired)
            })
        } else {
            self.inspector.baseline = None;
            let receiver = match workers.begin_scoped_preferences_read(path) {
                Ok(receiver) => receiver,
                Err(error) => {
                    self.inspector.preference_error = Some(error);
                    cx.notify();
                    return;
                }
            };
            cx.background_executor().spawn(async move {
                receiver.recv().map_err(|error| error.to_string())
                    .and_then(|result| result).map(|settings| settings.programmer_inspector)
            })
        };
        self.inspector.preference_error = None;
        self.inspector.preference_lease = Some(lease.clone());
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !view.inspector.preference_lease.as_ref().is_some_and(|active| Arc::ptr_eq(active, &lease)) {
                    return;
                }
                view.inspector.retire_preferences();
                view.inspector.baseline = None;
                if !view.inspector.open || !view.open || view.transition_pending || !host.matches_view(view) {
                    view.inspector.preference_error = Some("Inspector presentation changed. Reload preferences.".into());
                } else {
                    match result {
                        Ok(value) => {
                            view.inspector.baseline = Some(value);
                            if view.inspector.model.format_options() != format_options(value) {
                                view.inspector.operate(Operation::Format(format_options(value)));
                                view.revoke_copy();
                            }
                        }
                        Err(error) => view.inspector.preference_error = Some(error),
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn inspector_display_controls(&self, draft: &jump::Draft, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = &self.inspector;
        let epoch = panel.epoch;
        let options = panel.model.format_options();
        let busy = panel.preference_lease.is_some();
        let disabled = busy || panel.baseline.is_none();
        let mut controls = div().flex().flex_wrap().gap_1().items_center();
        for (index, (name, active, next)) in [
            ("Prefix", options.prefix, InspectorFormatOptions { prefix: !options.prefix, ..options }),
            ("Pad to width", options.pad_to_width, InspectorFormatOptions { pad_to_width: !options.pad_to_width, ..options }),
            ("Plain digits", options == InspectorFormatOptions::default(), InspectorFormatOptions::default()),
        ].into_iter().enumerate() {
            controls = controls.child(self.jump.inspector_button(Button::new(("inspector-format", index)).small().label(name)
                .selected(active).disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.inspector.epoch == epoch && view.inspector.model.format_options() == options
                        && view.parent_actions_available(window, cx) {
                        view.inspector_preferences(Some(preferences(next)), cx);
                    }
                })), format!("inspector/{:?}", ("inspector-format", index)), !(disabled), draft, cx));
        }
        controls = controls.child(Label::new(format!("Group digits: {}", options.grouping)));
        if let Some(input) = &panel.grouping_input {
            controls = controls.child(div().w(px(92.)).child(self.jump.inspector_input(
                Input::new(input).small().aria_label("Group digits"), input.focus_handle(cx),
                "inspector/group-digits".into(), "Group digits", draft, cx)))
                .child(self.jump.inspector_button(Button::new("inspector-apply-grouping").small().label("Set grouping").disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch || view.inspector.model.format_options() != options
                            || !view.parent_actions_available(window, cx) { return; }
                        let Some(input) = &view.inspector.grouping_input else { return; };
                        if input.read(cx).has_active_composition() { return; }
                        let Some(grouping) = parse_grouping(input.read(cx).value().as_str()) else {
                            view.inspector.preference_error = Some("Group digits must be between 0 and 128.".into());
                            cx.notify();
                            return;
                        };
                        view.inspector.preference_error = None;
                        let next = InspectorFormatOptions { grouping, ..options };
                        view.inspector_preferences(Some(preferences(next)), cx);
                        cx.notify();
                    })), format!("inspector/{:?}", "inspector-apply-grouping"), !(disabled), draft, cx));
        }
        if busy { controls = controls.child(Label::new("Updating preferences…")); }
        if let Some(error) = &panel.preference_error {
            controls = controls.child(Label::new(error.clone()))
                .child(self.jump.inspector_button(Button::new("inspector-retry").small().label("Reload preferences")
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch == epoch && view.parent_actions_available(window, cx) {
                            view.inspector_preferences(None, cx);
                        }
                    })), format!("inspector/{:?}", "inspector-retry"), true, draft, cx));
        }
        controls
    }

    pub(super) fn render_inspector(&self, draft: &jump::Draft, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = &self.inspector;
        let epoch = panel.epoch;
        let value = panel.model.value();
        let mut body = div()
            .id("pad-inspector")
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new("Programmer Inspector"))
            .child(Label::new(format!(
                "{} · {} bits · {} set",
                value.mode().type_name(),
                value.mode().width().bits(),
                panel.model.popcount()
            )));
        let basis = self.session.as_ref().and_then(|session| session.evaluation_basis());
        let options = panel.model.format_options();
        for (index, (title, base)) in BASE_ROWS.into_iter().enumerate() {
            let enabled = basis.and_then(|basis| panel.payload(self.session.as_ref(), basis, CopyTarget::InspectorBase(base))).is_some();
            body = body.child(div().flex().flex_wrap().items_center().gap_2()
                .child(Label::new(title).id(InspectorLabel::BaseTitle(index).id()))
                .child(self.jump.inspector_button(Button::new(("inspector-copy-base", index)).label("Copy").small().disabled(!enabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(basis) = basis
                            && enabled && view.inspector.epoch == epoch
                            && view.inspector.model.value() == value
                            && view.inspector.model.format_options() == options
                            && view.parent_actions_available(window, cx)
                        {
                            view.copy(CopyTarget::InspectorBase(base), basis, window, cx);
                        }
                    })), format!("inspector/{:?}", ("inspector-copy-base", index)), !(!enabled), draft, cx))
                .child(Label::new(panel.model.format(base)).id(InspectorLabel::BaseValue(index).id())));
        }
        body = body.child(self.inspector_display_controls(draft, cx));
        let mut operations = vec![
            ("NOT".to_owned(), Operation::Not),
            ("Reinterpret bits".into(), Operation::Reinterpret),
        ];
        if panel.model.candidate().is_some() {
            operations.push(("Refresh source".into(), Operation::Refresh));
        }
        for width in [
            IntegerWidth::Bits8,
            IntegerWidth::Bits16,
            IntegerWidth::Bits32,
            IntegerWidth::Bits64,
            IntegerWidth::Bits128,
        ] {
            for mode in [IntegerMode::unsigned(width), IntegerMode::signed(width)] {
                operations.push((mode.type_name().into(), Operation::Mode(mode)));
            }
        }
        let mut controls = div().flex().flex_wrap().gap_1();
        for (index, (label, operation)) in operations.into_iter().enumerate() {
            controls = controls.child(
                self.jump.inspector_button(Button::new(("inspector-operation", index))
                    .label(label)
                    .small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch
                            || !view.parent_actions_available(window, cx)
                        {
                            return;
                        }
                        view.inspector.observe(view.session.as_ref());
                        view.inspector.operate(operation);
                        view.revoke_copy();
                        cx.notify();
                    })), format!("inspector/{:?}", ("inspector-operation", index)), true, draft, cx),
            );
        }
        body = body.child(controls);
        let width = value.mode().width().bits();
        let group = panel.bit_grouping.unwrap_or(4).min(width);
        let mut selector = div().flex().flex_wrap().items_center().gap_1().child(Label::new("Bit grouping"));
        for size in bit_groups(width) {
            selector = selector.child(self.jump.inspector_button(Button::new(("inspector-bit-group", size as usize)).small()
                .label(size.to_string()).selected(size == group)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.inspector.epoch == epoch && view.inspector.model.value() == value
                        && view.parent_actions_available(window, cx) {
                        view.inspector.bit_grouping = Some(size);
                        cx.notify();
                    }
                })), format!("inspector/{:?}", ("inspector-bit-group", size as usize)), true, draft, cx));
        }
        body = body.child(selector);
        let mut groups = div().flex().flex_wrap().gap_2();
        for start in (0..width).step_by(group as usize).rev() {
            let end = start + group - 1;
            let title = if start == end { start.to_string() } else { format!("{end}–{start}") };
            let mut bits = div().flex().flex_wrap().gap_1();
            for bit in (start..=end).rev() {
                let set = panel.model.bit(bit) == Ok(true);
                bits = bits.child(self.jump.inspector_button(Button::new(("inspector-bit", bit as usize)).small()
                    .label(format!("{bit}:{}", u8::from(set))).selected(set)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                        view.inspector.observe(view.session.as_ref());
                        if view.inspector.model.value() != value { view.revoke_copy(); cx.notify(); return; }
                        view.inspector.operate(Operation::Toggle(bit));
                        view.revoke_copy();
                        cx.notify();
                    })), format!("inspector/{:?}", ("inspector-bit", bit as usize)), true, draft, cx));
            }
            groups = groups.child(div().max_w_full().flex().flex_col()
                .child(Label::new(title).id(InspectorLabel::Group(start).id())).child(bits));
        }
        body = body.child(groups);
        body = body.child(div().flex().gap_2()
            .child(self.jump.inspector_button(Button::new("inspector-import-labels").label("Import labels…").disabled(panel.file_busy || panel.pending_labels.is_some())
                .on_click(cx.listener(move |view, _, window, cx| view.inspector_label_file(LabelFileAction::Import, epoch, window, cx))), format!("inspector/{:?}", "inspector-import-labels"), !(panel.file_busy || panel.pending_labels.is_some()), draft, cx))
            .child(self.jump.inspector_button(Button::new("inspector-export-labels").label("Export labels…").disabled(panel.file_busy || panel.pending_labels.is_some())
                .on_click(cx.listener(move |view, _, window, cx| view.inspector_label_file(LabelFileAction::Export, epoch, window, cx))), format!("inspector/{:?}", "inspector-export-labels"), !(panel.file_busy || panel.pending_labels.is_some()), draft, cx)));
        if let Some((labels, _)) = &panel.pending_labels {
            body = body.child(Label::new(format!("Replace current labels with {} imported labels?", labels.len())));
            body = body.child(self.jump.inspector_button(Button::new("inspector-confirm-labels").label("Replace labels")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                    let Some((labels, stamp)) = view.inspector.pending_labels.take() else { return; };
                    if !view.inspector.file_lease.as_ref().is_some_and(|lease| lease.load(Ordering::Acquire))
                        || view.session.as_ref().and_then(|s| s.document_incarnation().zip(s.revision())) != Some(stamp) {
                        view.inspector.retire_file();
                        cx.notify();
                        return;
                    }
                    let count = labels.len();
                    view.inspector.file_feedback = Some(match view.inspector.model.replace_annotations(labels) {
                        Ok(()) => format!("Imported {count} labels."),
                        Err(error) => format!("Could not import labels: {error:?}"),
                    });
                    view.inspector.retire_file();
                    view.revoke_copy();
                    cx.notify();
                })), format!("inspector/{:?}", "inspector-confirm-labels"), true, draft, cx));
            body = body.child(self.jump.inspector_button(Button::new("inspector-cancel-labels").label("Cancel")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.inspector.epoch == epoch && view.parent_actions_available(window, cx) {
                        view.inspector.retire_file();
                        cx.notify();
                    }
                })), format!("inspector/{:?}", "inspector-cancel-labels"), true, draft, cx));
        }
        if let Some(feedback) = &panel.file_feedback { body = body.child(Label::new(feedback.clone())); }
        if let Some(mode) = panel.target_mode {
            body = body.child(Label::new(format!("Pending target: {}. Use Reinterpret bits to apply the bit pattern.", mode.type_name())));
        }
        if let Some(inputs) = &panel.inputs {
            for (index, label) in ["Shift or rotate count", "Range start", "Range end (exclusive)", "Label"].into_iter().enumerate() {
                body = body.child(div().flex().items_center().gap_2()
                    .child(Label::new(label).id(InspectorLabel::Draft(index).id()))
                    .child(self.jump.inspector_input(Input::new(&inputs[index]).small().aria_label(label),
                        inputs[index].focus_handle(cx), format!("inspector/draft/{index}"), label, draft, cx)));
            }
            let mut actions = div().flex().flex_wrap().gap_1();
            for (index, (label, action)) in [
                ("Shift left", DraftAction::Left), ("Shift right", DraftAction::Right),
                ("Rotate left", DraftAction::RotateLeft), ("Rotate right", DraftAction::RotateRight),
                ("Field mask", DraftAction::Mask), ("Extract bits", DraftAction::Extract),
                ("Add or update label", DraftAction::Annotate),
            ].into_iter().enumerate() {
                actions = actions.child(self.jump.inspector_button(Button::new(("inspector-draft-action", index)).label(label).small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                        let Some(inputs) = &view.inspector.inputs else { return; };
                        let fields = std::array::from_fn(|i| inputs[i].read(cx).value().to_string());
                        view.inspector.observe(view.session.as_ref());
                        view.inspector.apply_draft(action, fields);
                        view.revoke_copy();
                        cx.notify();
                    })), format!("inspector/{:?}", ("inspector-draft-action", index)), true, draft, cx));
            }
            body = body.child(actions);
        }
        for annotation in panel.model.annotations() {
            let range = annotation.range.clone();
            let label = format!("[{}, {}) {}{}", range.start, range.end, annotation.label,
                if panel.model.annotation_is_valid(annotation) { "" } else { " (outside width)" });
            body = body.child(div().flex().items_center().gap_2()
                .child(Label::new(label).id(InspectorLabel::Annotation(range.start, range.end).id()))
                .child(self.jump.inspector_button(Button::new(format!("inspector-remove-label-{}-{}", range.start, range.end)).label("Remove").small()
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                        view.inspector.retire_file();
                        view.inspector.model.remove_annotation(range.clone());
                        view.revoke_copy();
                        cx.notify();
                    })), format!("inspector/remove-label/{}/{}", annotation.range.start, annotation.range.end), true, draft, cx)));
        }
        if let Some(error) = &panel.error {
            body = body.child(Label::new(error.clone()));
        }
        body = body.child(self.jump.inspector_button(Button::new("inspector-comparison-toggle").label("Compare two values")
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.inspector.epoch == epoch && view.parent_actions_available(window, cx) {
                    view.inspector.comparison.open = !view.inspector.comparison.open;
                    view.revoke_copy();
                    cx.notify();
                }
            })), format!("inspector/{:?}", "inspector-comparison-toggle"), true, draft, cx));
        if panel.comparison.open {
            body = body.child(self.render_inspector_comparison(draft, cx));
        }
        if let Some(basis) = self
            .session
            .as_ref()
            .and_then(|session| session.evaluation_basis())
        {
            body = body.child(
                self.jump.inspector_button(Button::new("inspector-copy")
                    .label("Copy expression")
                    .disabled(panel.payload(self.session.as_ref(), basis, CopyTarget::Inspector).is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch == epoch
                            && view.parent_actions_available(window, cx)
                        {
                            view.copy(CopyTarget::Inspector, basis, window, cx);
                        }
                    })), format!("inspector/{:?}", "inspector-copy"), !(panel.payload(self.session.as_ref(), basis, CopyTarget::Inspector).is_none()), draft, cx),
            );
        }
        body.child(
            self.jump.inspector_button(Button::new("inspector-insert")
                .label("Insert at source selection")
                .disabled(!panel.source_current(self.session.as_ref()))
                .on_click(
                    cx.listener(move |view, _, window, cx| {
                        view.inspector_insert(epoch, window, cx)
                    }),
                ), format!("inspector/{:?}", "inspector-insert"), !(!panel.source_current(self.session.as_ref())), draft, cx),
        )
        .child(
            self.jump.inspector_button(Button::new("inspector-close")
                .label("Close")
                .on_click(cx.listener(move |view, _, window, cx| {
                    if view.inspector.epoch == epoch && view.parent_actions_available(window, cx) {
                        view.inspector.open = false;
                        view.inspector.retire_preferences();
                        view.inspector.retire_file();
                        view.inspector.epoch = epoch.wrapping_add(1);
                        view.revoke_copy();
                        view.request_body_reveal(BodySection::Source, window, cx);
                        cx.notify();
                    }
                })), format!("inspector/{:?}", "inspector-close"), true, draft, cx),
        )
    }

    fn render_inspector_comparison(&self, draft: &jump::Draft, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = &self.inspector.comparison;
        let epoch = self.inspector.epoch;
        let candidate = self.inspector_comparison_candidate();
        let mut body = div().id("inspector-comparison").flex().flex_col().gap_2();
        if let Some(inputs) = &panel.inputs {
            for (index, input) in inputs.iter().enumerate() {
                let mut row = div().flex().flex_wrap().items_center().gap_2()
                    .child(Label::new(if index == 0 { "Left" } else { "Right" })
                        .id(InspectorLabel::Side(index).id()));
                if panel.selected[index].is_some() {
                    row = row.child(Label::new("Selected result").id(InspectorLabel::Selected(index).id()))
                        .child(self.jump.inspector_button(Button::new(("inspector-comparison-expression", index)).label("Use expression").small()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.inspector.epoch == epoch && view.parent_actions_available(window, cx) {
                                    view.inspector.comparison.selected[index] = None;
                                    view.revoke_copy();
                                    cx.notify();
                                }
                            })), format!("inspector/{:?}", ("inspector-comparison-expression", index)), true, draft, cx));
                } else {
                    row = row.child(self.jump.inspector_input(Input::new(input).small(), input.focus_handle(cx),
                        format!("inspector/comparison/{index}/input"), "Comparison input", draft, cx));
                }
                row = row.child(self.jump.inspector_button(Button::new(("inspector-comparison-selected", index)).label("Use selected result").small()
                    .disabled(candidate.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch == epoch && view.parent_actions_available(window, cx)
                            && candidate.is_some() && view.inspector_comparison_candidate() == candidate {
                            view.inspector.comparison.selected[index] = candidate;
                            view.revoke_copy();
                            cx.notify();
                        }
                    })), format!("inspector/{:?}", ("inspector-comparison-selected", index)), !(candidate.is_none()), draft, cx));
                body = body.child(row);
            }
        }
        body = body.child(self.jump.inspector_button(Button::new("inspector-comparison-run").label("Compare / Refresh")
            .disabled(self.session.as_ref().and_then(|s| s.comparison_context()).is_none())
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.inspector.epoch != epoch || !view.parent_actions_available(window, cx) { return; }
                let Some(context) = view.session.as_ref().and_then(|s| s.comparison_context()) else { return; };
                let Some(request) = view.inspector_comparison_request(cx) else { return; };
                let selection = view.inspector_comparison_selection();
                view.revoke_copy();
                view.inspector.comparison.result = Some(context.compare(request));
                view.inspector.comparison.selection = Some(selection);
                cx.notify();
            })), format!("inspector/{:?}", "inspector-comparison-run"), !(self.session.as_ref().and_then(|s| s.comparison_context()).is_none()), draft, cx));
        if let Some(result) = &panel.result {
            let current = self.inspector_comparison_current(cx).is_some();
            if !current { body = body.child(Label::new("Comparison is stale; refresh to use the current Pad and inputs.")); }
            for (right, side) in [(false, &result.left), (true, &result.right)] {
                body = body.child(Label::new(format!("{} ({}) {}", if right { "Right" } else { "Left" }, side.type_label(), side.formatted()))
                    .id(InspectorLabel::Result(right).id()));
                let bits = match &side.value {
                    Ok(CalculationValue::Integer(value)) => Some((value.bit_pattern(), value.formatted_decimal())),
                    Ok(CalculationValue::ExactBase { value, .. }) => Some((*value, value.to_string())),
                    _ => None,
                };
                if let Some((bits, decimal)) = bits {
                    use multi_launcher::common::numeric_base::format_unsigned;
                    body = body.child(Label::new(format!("dec {decimal}  bin {}  oct {}  hex {}",
                        format_unsigned(bits, NumericBase::Binary), format_unsigned(bits, NumericBase::Octal),
                        format_unsigned(bits, NumericBase::Hexadecimal))).id(InspectorLabel::Radices(right).id()));
                }
                let basis = result.context.basis;
                body = body.child(self.jump.inspector_button(Button::new(("inspector-comparison-copy", usize::from(right)))
                    .label(if right { "Copy right result" } else { "Copy left result" }).small()
                    .disabled(self.inspector_comparison_text(basis, right, cx).is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.inspector.epoch == epoch && view.parent_actions_available(window, cx)
                            && view.inspector_comparison_text(basis, right, cx).is_some() {
                            view.copy(CopyTarget::InspectorComparison { right }, basis, window, cx);
                        }
                    })), format!("inspector/{:?}", ("inspector-comparison-copy", usize::from(right))), !(self.inspector_comparison_text(basis, right, cx).is_none()), draft, cx));
            }
            body = body.child(Label::new(result.relation.description()));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn inspector_repeated_labels_have_distinct_accessibility_ids() {
        use InspectorLabel::*;
        let mut ids = std::collections::HashSet::new();
        for i in 0..BASE_ROWS.len() {
            assert!(ids.insert(BaseTitle(i).id()));
            assert!(ids.insert(BaseValue(i).id()));
        }
        for i in 0..4 {
            assert!(ids.insert(Draft(i).id()));
        }
        for bit in 0..128 {
            assert!(ids.insert(Group(bit).id()));
            assert!(ids.insert(Annotation(bit, bit + 1).id()));
        }
        assert!(ids.insert(Annotation(0, 128).id()));
        for i in 0..2 {
            for key in [Side(i), Selected(i), Result(i == 1), Radices(i == 1)] {
                assert!(ids.insert(key.id()));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn comparison_freezes_inputs_context_and_selection_for_copy() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("a = 1\nb = 2").unwrap();
        session.evaluation();
        let context = session.comparison_context().unwrap();
        let line = context.rows[0].id;
        let request = ComparisonRequest {
            left: ComparisonSlot::Result(ComparisonResultRef { incarnation: context.incarnation, document_id: context.document_id, line_id: line }),
            right: ComparisonSlot::Expression("fraction(3,2)".into()),
        };
        let result = context.compare(request.clone());
        let selection = (Some(line), None);
        assert!(comparison_current(true, &result, &context, &request, &selection, Some(&selection)));
        assert!(!comparison_current(false, &result, &context, &request, &selection, Some(&selection)));
        assert!(!comparison_current(true, &result, &context, &request, &(Some(context.rows[1].id), None), Some(&selection)));
        let changed = ComparisonRequest { right: ComparisonSlot::Expression("3".into()), ..request.clone() };
        assert!(!comparison_current(true, &result, &context, &changed, &selection, Some(&selection)));
        assert_eq!(comparison_copy(&result.right), "fraction(3,2)");
        session.replace_source("a = 4\nb = 2").unwrap();
        session.evaluation();
        assert!(!comparison_current(true, &result, &session.comparison_context().unwrap(), &request, &selection, Some(&selection)));
    }

    #[::core::prelude::v1::test]
    fn comparison_expression_limit_preserves_utf8() {
        let text = format!("{}é", "a".repeat(MAX_EXPRESSION_BYTES - 1));
        let bounded = bounded_expression(text);
        assert_eq!(bounded.len(), MAX_EXPRESSION_BYTES - 1);
        assert_eq!(bounded_expression("é".into()), "é");
    }

    #[::core::prelude::v1::test]
    fn comparison_selects_distinct_live_results_after_inspector_open() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u8(1)\nu8(2)").unwrap();
        session.evaluation();
        let context = session.comparison_context().unwrap();
        let first = context.rows[0].id;
        let second = context.rows[1].id;
        assert_eq!(comparison_selected_line(None, Some(first), false, Some(first)), Some(first));
        assert_eq!(comparison_selected_line(None, Some(second), true, Some(first)), Some(second));
        assert_eq!(comparison_selected_line(Some(second), Some(first), false, Some(first)), Some(second));
        let reference = |line_id| ComparisonSlot::Result(ComparisonResultRef {
            incarnation: context.incarnation, document_id: context.document_id, line_id,
        });
        let result = context.compare(ComparisonRequest { left: reference(first), right: reference(second) });
        assert_ne!(comparison_copy(&result.left), comparison_copy(&result.right));
    }

    #[::core::prelude::v1::test]
    fn label_files_reject_stale_owners_and_preserve_labels_on_failure() {
        use multi_launcher::calculation_pad::{read_bit_labels, write_bit_labels};
        let temp = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u8(3)").unwrap();
        session.evaluation();
        let stamp = session.document_incarnation().zip(session.revision()).unwrap();
        assert!(label_file_current(true, 1, 1, true, Some(stamp), stamp));
        assert!(!label_file_current(true, 2, 1, true, Some(stamp), stamp));
        assert!(!label_file_current(true, 1, 1, false, Some(stamp), stamp));
        session.replace_source("u8(4)").unwrap();
        assert!(!label_file_current(true, 1, 1, true, session.document_incarnation().zip(session.revision()), stamp));
        let mut panel = Panel::default();
        panel.model.set_annotation(0..3, "first".into()).unwrap();
        panel.model.set_annotation(1..4, "overlap".into()).unwrap();
        let labels = panel.model.annotations().to_vec();
        let path = temp.path().join("labels.json");
        write_bit_labels(&path, &labels, 8).unwrap();
        assert_eq!(read_bit_labels(&path).unwrap(), labels);
        std::fs::write(&path, b"invalid json").unwrap();
        assert!(read_bit_labels(&path).is_err());
        assert!(write_bit_labels(temp.path(), &labels, 8).is_err());
        panel.retire_file(); // Cancel leaves the working labels untouched.
        assert_eq!(panel.model.annotations(), labels.as_slice());
    }

    #[::core::prelude::v1::test]
    fn advanced_drafts_validate_before_changing_working_value() {
        let mut panel = Panel::default();
        let before = panel.model.value();
        let fields = |count: &str, start: &str, end: &str, label: &str|
            [count.into(), start.into(), end.into(), label.into()];
        panel.apply_draft(DraftAction::Left, fields("invalid", "0", "1", ""));
        assert_eq!(panel.model.value(), before);
        assert!(panel.error.is_some());
        panel.apply_draft(DraftAction::Mask, fields("1", "4", "2", ""));
        assert_eq!(panel.model.value(), before);
        panel.apply_draft(DraftAction::Annotate, fields("1", "0", "1", "first"));
        assert_eq!(panel.model.annotations().len(), 1);
        panel.apply_draft(DraftAction::Annotate, fields("1", "0", "1", "updated"));
        assert_eq!(panel.model.annotations().len(), 1);
        assert_eq!(panel.model.annotations()[0].label, "updated");
        panel.apply_draft(DraftAction::Annotate, fields("1", "0", "2", "overlap"));
        assert_eq!(panel.model.annotations().len(), 2);
        panel.apply_draft(DraftAction::Annotate, fields("1", "1", "129", "bad"));
        assert_eq!(panel.model.annotations().len(), 2);
        assert!(panel.error.is_some());
    }

    #[::core::prelude::v1::test]
    fn checked_cast_failure_preserves_value_until_explicit_reinterpretation() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u16(511)").unwrap();
        session.evaluation();
        let mut panel = Panel::default();
        panel.line = session.line_id(0);
        panel.observe(Some(&session));
        let before = panel.model.value();
        panel.operate(Operation::Mode(IntegerMode::unsigned(IntegerWidth::Bits8)));
        assert_eq!(panel.model.value(), before);
        assert!(panel.error.is_some());
        panel.operate(Operation::Reinterpret);
        assert_eq!(panel.model.value().bit_pattern(), 255);
        assert_eq!(panel.model.value().mode(), IntegerMode::unsigned(IntegerWidth::Bits8));
    }

    #[::core::prelude::v1::test]
    fn inspector_base_payloads_preserve_signed_width_and_reject_stale_sources() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u8(1)").unwrap();
        session.evaluation();
        let basis = session.evaluation_basis().unwrap();
        let mut panel = Panel::default();
        panel.open = true;
        panel.line = session.line_id(0);
        panel.observe(Some(&session));
        panel.operate(Operation::Mode(IntegerMode::signed(IntegerWidth::Bits8)));
        panel.operate(Operation::Format(InspectorFormatOptions { prefix: true, pad_to_width: true, grouping: 4 }));
        let payloads = |panel: &Panel| BASE_ROWS.map(|(_, base)|
            panel.payload(Some(&session), basis, CopyTarget::InspectorBase(base)).unwrap());
        assert_eq!(payloads(&panel), ["0b0000_0001", "0o001", "001", "0x01"]);
        panel.operate(Operation::Toggle(7));
        assert_eq!(payloads(&panel), ["0b1000_0001", "0o201", "-127", "0x81"]);
        assert_eq!(panel.payload(Some(&session), basis, CopyTarget::Inspector).unwrap(), panel.model.canonical_expression());
        panel.open = false;
        let target = CopyTarget::InspectorBase(NumericBase::Binary);
        assert!(panel.payload(Some(&session), basis, target).is_none());
        panel.open = true;
        session.replace_source("u8(2)").unwrap();
        session.evaluation();
        assert!(panel.payload(Some(&session), basis, target).is_none());
        assert!(panel.payload(Some(&session), session.evaluation_basis().unwrap(), target).is_none());
    }

    #[::core::prelude::v1::test]
    fn inspector_digit_and_bit_grouping_have_independent_bounds() {
        assert_eq!(parse_grouping(" 0 "), Some(0));
        assert_eq!(parse_grouping("128"), Some(128));
        for bad in ["-1", "129", "256", "", "4.5"] { assert_eq!(parse_grouping(bad), None); }
        assert_eq!(bit_groups(8).collect::<Vec<_>>(), [1, 2, 4, 8]);
        assert_eq!(bit_groups(128).last(), Some(128));
        let mut panel = Panel::default();
        panel.bit_grouping = Some(64);
        let options = InspectorFormatOptions { prefix: true, pad_to_width: true, grouping: 128 };
        panel.operate(Operation::Format(format_options(preferences(options))));
        panel.operate(Operation::Mode(IntegerMode::unsigned(IntegerWidth::Bits8)));
        assert_eq!(panel.bit_grouping, Some(8));
        assert_eq!(panel.model.format_options(), options);
        panel.operate(Operation::Format(Default::default()));
        assert_eq!(panel.model.format_options(), InspectorFormatOptions::default());
        assert_eq!(panel.bit_grouping, Some(8));
    }

    #[::core::prelude::v1::test]
    fn inspector_keeps_local_bits_until_explicit_refresh() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            directory.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("u8(3)\nu8(7)").unwrap();
        session.evaluation();
        let lines = session.line_ids().unwrap().to_vec();
        let mut panel = Panel::default();
        panel.line = Some(lines[0]);
        panel.observe(Some(&session));
        assert!(panel.source_current(Some(&session)));
        panel.operate(Operation::Toggle(0));
        let edited = panel.model.value();
        panel.line = Some(lines[1]);
        panel.observe(Some(&session));
        assert_eq!(panel.model.value(), edited);
        assert!(!panel.source_current(Some(&session)));
        panel.operate(Operation::Refresh);
        assert_eq!(panel.model.value().bit_pattern(), 7);
        assert!(panel.source_current(Some(&session)));
        session.replace_source("u8(9)").unwrap();
        assert!(!panel.source_current(Some(&session)));
    }

    #[::core::prelude::v1::test]
    fn inspector_insertion_targets_selection_and_undoes_as_one_edit() {
        let directory = tempfile::tempdir().unwrap();
        let root = multi_launcher::platform::app_data::AppDataRoot::from_settings_path(
            directory.path().join("settings.json"),
        )
        .unwrap();
        let mut session = CalculationPadSession::new(&root);
        session.replace_source("i8(-1)\nα").unwrap();
        session.evaluation();
        let mut panel = Panel::default();
        panel.line = session.line_id(0);
        panel.observe(Some(&session));
        panel.operate(Operation::Toggle(0));
        assert!(panel.source_current(Some(&session)));
        let request = panel.model.insert_request(0..6).unwrap();
        let end = request.target().start + request.expression().len();
        assert_eq!(end, 6);
        assert!(session.apply_inspector_insert(request).unwrap());
        assert_eq!(session.source(), Some("i8(-2)\nα"));
        assert!(!panel.source_current(Some(&session)));
        assert!(session.undo());
        assert_eq!(session.source(), Some("i8(-1)\nα"));
    }
}
