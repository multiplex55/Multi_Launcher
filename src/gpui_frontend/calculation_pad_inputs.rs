//! Retained editor controls for the Pad's selected, source-backed inputs.
use super::*;
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};
use gpui_kit::base::{Slider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::button::ButtonCustomVariant;
use gpui_kit::component::slider::{SliderEvent, SliderState, SliderValue};
use multi_launcher::calculation_pad::editable_inputs::{
    self, EditableInputChoice, EditableInputControl, EditableInputReceipt, EditableInputSettings,
    EditableInputSliderProjection, StepDirection,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Control {
    #[default]
    Field,
    Stepper,
    Slider,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Settings {
    label: String,
    description: String,
    suffix: String,
    minimum: String,
    maximum: String,
    step: String,
    control: Control,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Origin {
    basis: EvaluationBasis,
    receipt: EditableInputReceipt,
    settings: Settings,
}

#[derive(Clone)]
struct Row {
    id: LineId,
    receipt: EditableInputReceipt,
    name: String,
    line: Option<usize>,
    settings: Settings,
    literal: Option<Literal>,
}

#[derive(Clone)]
struct Literal {
    value: String,
    origin: Origin,
    diagnostic: Option<String>,
}

pub(super) struct Snapshot {
    candidates: Vec<EditableInputChoice>,
    rows: Vec<Row>,
}

#[derive(Clone)]
pub(super) struct Receipt {
    host: HostAuthorityReceipt,
    presentation_epoch: u64,
    document_revision: u64,
    visibility_epoch: u64,
    basis: Option<EvaluationBasis>,
}

impl Receipt {
    pub(super) fn new(
        host: HostAuthorityReceipt,
        presentation_epoch: u64,
        document_revision: u64,
    ) -> Self {
        Self {
            host,
            presentation_epoch,
            document_revision,
            visibility_epoch: 0,
            basis: None,
        }
    }

    pub(super) fn is_current(
        &self,
        view: &CalculationPadView,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) -> bool {
        view.editable_inputs.visible
            && view.editable_inputs.visibility_epoch == self.visibility_epoch
            && view.open
            && !view.transition_pending
            && view.document_panel == DocumentPanel::Closed
            && view.config_menu.is_none()
            && view.result_menu.is_none()
            && !view.pending_copy
            && !view.admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.presentation_epoch == view.presentation_epoch
            && self.document_revision == view.document_revision
            && view.session.as_ref().is_some_and(|session| {
                session.pending_transition().is_none() && session.evaluation_basis() == self.basis
            })
            && view.host_authority_is_current(&self.host, window, cx)
            && view.current(window, cx)
    }
}

enum Action {
    Select {
        choice: EditableInputChoice,
        selected: bool,
    },
    Remove(EditableInputReceipt),
    Configure {
        original: Origin,
        settings: Settings,
    },
    Apply {
        original: Origin,
        value: String,
    },
    Step {
        original: Origin,
        value: String,
        increase: bool,
    },
    Slide {
        original: Origin,
        value: String,
        fraction: f32,
    },
}

enum Outcome {
    Done,
    Draft(String),
}

struct ChooserSelection {
    receipt: Receipt,
    choice: EditableInputChoice,
    selected: bool,
}

fn project(session: &CalculationPadSession) -> Result<Snapshot, String> {
    let projection = editable_inputs::project(session).map_err(|error| error.to_string())?;
    Ok(Snapshot {
        candidates: projection.choices,
        rows: projection
            .rows
            .into_iter()
            .map(|row| {
                let settings = from_domain_settings(row.settings);
                let literal = row.literal.map(|literal| Literal {
                    value: literal.value,
                    origin: Origin {
                        basis: literal.origin,
                        receipt: row.receipt.clone(),
                        settings: settings.clone(),
                    },
                    diagnostic: literal.diagnostic,
                });
                Row {
                    id: row.id,
                    receipt: row.receipt,
                    name: row.name,
                    line: row.line,
                    settings,
                    literal,
                }
            })
            .collect(),
    })
}

fn from_domain_settings(settings: EditableInputSettings) -> Settings {
    Settings {
        label: settings.label,
        description: settings.description,
        suffix: settings.suffix,
        minimum: settings.minimum.unwrap_or_default(),
        maximum: settings.maximum.unwrap_or_default(),
        step: settings.step.unwrap_or_default(),
        control: match settings.control {
            EditableInputControl::Field => Control::Field,
            EditableInputControl::Stepper => Control::Stepper,
            EditableInputControl::Slider => Control::Slider,
        },
    }
}

fn into_domain_settings(settings: Settings) -> EditableInputSettings {
    EditableInputSettings {
        label: settings.label,
        description: settings.description,
        suffix: settings.suffix,
        minimum: (!settings.minimum.is_empty()).then_some(settings.minimum),
        maximum: (!settings.maximum.is_empty()).then_some(settings.maximum),
        step: (!settings.step.is_empty()).then_some(settings.step),
        control: match settings.control {
            Control::Field => EditableInputControl::Field,
            Control::Stepper => EditableInputControl::Stepper,
            Control::Slider => EditableInputControl::Slider,
        },
    }
}

fn project_slider(
    session: &CalculationPadSession,
    origin: &Origin,
    value: &str,
) -> Option<SliderPresentation> {
    slider_presentation(editable_inputs::slider_projection(session, &origin.receipt, value).ok()??)
}

fn slider_presentation(projection: EditableInputSliderProjection) -> Option<SliderPresentation> {
    let (fraction, step) = match projection {
        EditableInputSliderProjection::Grid {
            fraction, count, ..
        } => (
            fraction,
            if count > 0 {
                1.0 / f64::from(count)
            } else {
                0.0
            },
        ),
        EditableInputSliderProjection::Continuous {
            minimum,
            maximum,
            value,
            step,
        } => {
            let span = maximum - minimum;
            if !span.is_finite() || span <= 0.0 {
                return None;
            }
            (
                (value - minimum) / span,
                step.map_or(0.0, |step| step / span),
            )
        }
    };
    Some(SliderPresentation {
        fraction: fraction.clamp(0.0, 1.0) as f32,
        step: step as f32,
    })
}

fn dispatch(
    view: &mut CalculationPadView,
    receipt: &Receipt,
    action: Action,
    window: &mut Window,
    cx: &mut Context<CalculationPadView>,
) -> Result<Outcome, String> {
    let stale = || "Editable inputs changed; retry from the active Calculation Pad.".to_owned();
    if !receipt.is_current(view, window, cx) {
        return Err(stale());
    }
    let _permit = view.admission.admit().ok_or_else(stale)?;
    if !receipt.is_current(view, window, cx) {
        return Err(stale());
    }
    let source_edit = matches!(&action, Action::Apply { .. });
    if source_edit {
        view.revoke_copy();
    }
    let session = view.session.as_mut().ok_or_else(stale)?;
    let mut changed = false;
    let changes_projection = matches!(
        &action,
        Action::Select { .. } | Action::Remove(_) | Action::Configure { .. } | Action::Apply { .. }
    );
    let result = match action {
        Action::Select { choice, selected } => {
            editable_inputs::select(session, &choice.receipt, selected).map(|_| Outcome::Done)
        }
        Action::Remove(receipt) => {
            editable_inputs::remove(session, &receipt).map(|_| Outcome::Done)
        }
        Action::Configure {
            original, settings, ..
        } => editable_inputs::configure(session, &original.receipt, into_domain_settings(settings))
            .map(|_| Outcome::Done),
        Action::Apply {
            original, value, ..
        } => editable_inputs::apply(session, &original.receipt, &value).map(|applied| {
            changed = applied;
            Outcome::Done
        }),
        Action::Step {
            original,
            value,
            increase,
            ..
        } => {
            let direction = if increase {
                StepDirection::Increase
            } else {
                StepDirection::Decrease
            };
            editable_inputs::step_draft(session, &original.receipt, &value, direction)
                .map(Outcome::Draft)
        }
        Action::Slide {
            original,
            value,
            fraction,
            ..
        } => editable_inputs::slider_draft(session, &original.receipt, &value, f64::from(fraction))
            .map(Outcome::Draft),
    }
    .map_err(|error| error.to_string())?;
    if changes_projection {
        view.editable_inputs.projection = None;
    }
    if changed {
        view.set_editor_from_session(window, cx);
        view.message = None;
    }
    Ok(result)
}

#[derive(Clone, Copy)]
struct SliderPresentation {
    fraction: f32,
    step: f32,
}

const VALUE_LIMIT: usize = calculation_pad::MAX_EXPRESSION_BYTES + 1;
const FIELDS: [(&str, usize, fn(&Settings) -> &str); 6] = [
    ("Label", 257, |s| &s.label),
    ("Description", 1025, |s| &s.description),
    ("Suffix (decorative)", 129, |s| &s.suffix),
    ("Minimum", 257, |s| &s.minimum),
    ("Maximum", 257, |s| &s.maximum),
    ("Step", 257, |s| &s.step),
];

fn limited_input(
    value: impl Into<SharedString>,
    limit: usize,
    window: &mut Window,
    cx: &mut Context<InputState>,
) -> InputState {
    InputState::new(window, cx)
        .default_value(value)
        .character_limit(limit)
        .paste_line_breaks_as_spaces(true)
}

struct Draft {
    input: Entity<InputState>,
    initial: String,
    origin: Origin,
    error: Option<String>,
    slider: Option<SliderDraft>,
    _input_subscription: Subscription,
}

#[derive(Clone)]
struct SliderInteraction {
    receipt: Receipt,
    origin: Origin,
}

struct SliderDraft {
    state: Entity<SliderState>,
    focus: FocusHandle,
    interaction: Rc<RefCell<Option<SliderInteraction>>>,
    _subscription: Subscription,
}

struct Configuration {
    id: LineId,
    origin: Origin,
    fields: [Entity<InputState>; 6],
    control: Control,
    error: Option<String>,
}

pub(super) struct PreparedInputs {
    drafts: Vec<(LineId, PreparedInput, Subscription)>,
    configuration: Option<(LineId, [PreparedInput; 6])>,
}

struct PreparedInput {
    source: Entity<InputState>,
    target: Entity<InputState>,
    receipt: Option<InputTransferReceipt>,
}

pub(super) struct ValidatedInputs(
    Vec<(
        Entity<InputState>,
        Entity<InputState>,
        ValidatedInputTransfer,
    )>,
);

impl PreparedInput {
    fn new(
        source: &Entity<InputState>,
        limit: usize,
        window: &mut Window,
        transfer: bool,
        cx: &mut App,
    ) -> Result<Self, String> {
        let value = source.read(cx).value();
        let target = cx.new(|cx| limited_input(value, limit, window, cx));
        let receipt = transfer
            .then(|| source.read(cx).preflight_transfer_to(target.read(cx)))
            .transpose()
            .map_err(super::transfer_error_feedback)?;
        Ok(Self {
            source: source.clone(),
            target,
            receipt,
        })
    }
}

impl Configuration {
    fn identity(&self) -> EntityId {
        self.fields[0].entity_id()
    }

    fn settings(&self, cx: &App) -> Settings {
        let [label, description, suffix, minimum, maximum, step] = self
            .fields
            .each_ref()
            .map(|field| field.read(cx).value().to_string());
        Settings {
            label,
            description,
            suffix,
            minimum,
            maximum,
            step,
            control: self.control,
        }
    }
}

#[derive(Default)]
pub(super) struct EditableInputs {
    visible: bool,
    visibility_epoch: u64,
    document: Option<calculation_pad::DocumentIncarnation>,
    drafts: HashMap<LineId, Draft>,
    configuration: Option<Configuration>,
    status: Option<String>,
    projection: Option<(EvaluationBasis, Rc<Snapshot>)>,
    chooser_selection: Rc<RefCell<Option<ChooserSelection>>>,
}

impl EditableInputs {
    pub(super) fn visible(&self) -> bool {
        self.visible
    }

    fn draft_is_current(&self, id: LineId, input: EntityId) -> bool {
        self.drafts
            .get(&id)
            .is_some_and(|draft| draft.input.entity_id() == input)
    }

    pub(super) fn capture_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<calculation_pad_host::FocusTarget> {
        use calculation_pad_host::FocusTarget;
        if !self.visible {
            return None;
        }
        if let Some(config) = &self.configuration
            && let Some(index) = config
                .fields
                .iter()
                .position(|input| input.focus_handle(cx).is_focused(window))
        {
            return Some(FocusTarget::EditableInputConfiguration(config.id, index));
        }
        self.drafts.iter().find_map(|(&id, draft)| {
            draft
                .input
                .focus_handle(cx)
                .is_focused(window)
                .then_some(FocusTarget::EditableInputValue(id))
        })
    }

    pub(super) fn focus_handle(
        &self,
        target: calculation_pad_host::FocusTarget,
        cx: &App,
    ) -> Option<FocusHandle> {
        use calculation_pad_host::FocusTarget;
        if !self.visible {
            return None;
        }
        match target {
            FocusTarget::EditableInputValue(id) => self
                .drafts
                .get(&id)
                .map(|draft| draft.input.focus_handle(cx)),
            FocusTarget::EditableInputConfiguration(id, index) => self
                .configuration
                .as_ref()
                .filter(|config| config.id == id)
                .and_then(|config| config.fields.get(index))
                .map(|input| input.focus_handle(cx)),
            _ => None,
        }
    }

    pub(super) fn set_visible(&mut self, visible: bool) {
        if self.visible != visible {
            self.visibility_epoch = self.visibility_epoch.wrapping_add(1);
            self.visible = visible;
            self.projection = None;
        }
    }

    pub(super) fn snapshot(
        &mut self,
        session: &CalculationPadSession,
    ) -> Result<Rc<Snapshot>, String> {
        let basis = session.evaluation_basis().ok_or("No document is open.")?;
        if let Some((current, snapshot)) = &self.projection
            && *current == basis
        {
            return Ok(snapshot.clone());
        }
        let snapshot = Rc::new(project(session)?);
        self.projection = Some((basis, snapshot.clone()));
        Ok(snapshot)
    }

    pub(super) fn reset_for_document(
        &mut self,
        document: Option<calculation_pad::DocumentIncarnation>,
    ) {
        if self.document != document {
            *self = Self {
                document,
                visibility_epoch: self.visibility_epoch.wrapping_add(1),
                ..Self::default()
            };
        }
    }

    fn begin_configuration(
        &mut self,
        id: LineId,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) {
        let fields = FIELDS.map(|(_, limit, value)| {
            cx.new(|cx| limited_input(value(&origin.settings).to_owned(), limit, window, cx))
        });
        let control = origin.settings.control;
        self.configuration = Some(Configuration {
            id,
            origin,
            fields,
            control,
            error: None,
        });
    }

    fn add_draft(
        &mut self,
        id: LineId,
        literal: &Literal,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) {
        let input = cx.new(|cx| limited_input(literal.value.clone(), VALUE_LIMIT, window, cx));
        let subscription = Self::subscribe_draft(id, &input, window, cx);
        self.drafts.insert(
            id,
            Draft {
                input,
                initial: literal.value.clone(),
                origin: literal.origin.clone(),
                error: None,
                slider: None,
                _input_subscription: subscription,
            },
        );
    }

    fn subscribe_draft(
        id: LineId,
        input: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) -> Subscription {
        cx.subscribe_in(input, window, move |view, input, event, _, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(draft) = view.editable_inputs.drafts.get_mut(&id)
                && draft.input.entity_id() == input.entity_id()
            {
                draft.error = None;
                cx.notify();
            }
        })
    }

    pub(super) fn prepare_for_host(
        &self,
        window: &mut Window,
        transfer: bool,
        cx: &mut Context<CalculationPadView>,
    ) -> Result<PreparedInputs, String> {
        let mut drafts = Vec::with_capacity(self.drafts.len());
        for (&id, draft) in &self.drafts {
            let input = PreparedInput::new(&draft.input, VALUE_LIMIT, window, transfer, cx)?;
            let subscription = Self::subscribe_draft(id, &input.target, window, cx);
            drafts.push((id, input, subscription));
        }
        let configuration = self
            .configuration
            .as_ref()
            .map(|config| {
                let fields = config
                    .fields
                    .iter()
                    .zip(FIELDS)
                    .map(|(input, (_, limit, _))| PreparedInput::new(input, limit, window, transfer, cx))
                    .collect::<Result<Vec<_>, _>>()?;
                let fields = fields
                    .try_into()
                    .map_err(|_| "Incomplete input configuration transfer.")?;
                Ok::<_, String>((config.id, fields))
            })
            .transpose()?;
        Ok(PreparedInputs {
            drafts,
            configuration,
        })
    }

    pub(super) fn validate_for_host(
        &self,
        prepared: &mut PreparedInputs,
        transfer: bool,
        cx: &App,
    ) -> Result<ValidatedInputs, String> {
        let stale = || "Editable inputs changed while preparing the destination window.".to_owned();
        if self.drafts.len() != prepared.drafts.len()
            || self.configuration.is_some() != prepared.configuration.is_some()
        {
            return Err(stale());
        }
        let mut transfers = Vec::new();
        let mut validate = |input: &mut PreparedInput, source: &Entity<InputState>| {
            if source.entity_id() != input.source.entity_id() {
                return Err(stale());
            }
            match (transfer, input.receipt.take()) {
                (true, Some(receipt)) => transfers.push((
                    source.clone(),
                    input.target.clone(),
                    source
                        .read(cx)
                        .validate_transfer_to(input.target.read(cx), receipt)
                        .map_err(super::transfer_error_feedback)?,
                )),
                (false, None) => {}
                _ => return Err(stale()),
            }
            Ok(())
        };
        for (id, input, _) in &mut prepared.drafts {
            validate(input, &self.drafts.get(id).ok_or_else(stale)?.input)?;
        }
        if let Some((id, inputs)) = &mut prepared.configuration {
            let configuration = self
                .configuration
                .as_ref()
                .filter(|config| config.id == *id)
                .ok_or_else(stale)?;
            for (input, source) in inputs.iter_mut().zip(&configuration.fields) {
                validate(input, source)?;
            }
        }
        Ok(ValidatedInputs(transfers))
    }

    pub(super) fn apply_host_transfer(
        transfer: ValidatedInputs,
        cx: &mut App,
    ) -> Result<(), String> {
        for (source, target, transfer) in transfer.0 {
            source
                .update(cx, |source, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(source, transfer, cx)
                    })
                })
                .map_err(super::transfer_error_feedback)?;
        }
        Ok(())
    }

    pub(super) fn install_host(&mut self, prepared: PreparedInputs) {
        self.visibility_epoch = self.visibility_epoch.wrapping_add(1);
        for (id, input, subscription) in prepared.drafts {
            if let Some(draft) = self.drafts.get_mut(&id) {
                draft._input_subscription = subscription;
                draft.input = input.target;
                draft.slider = None;
            }
        }
        if let Some((_, fields)) = prepared.configuration
            && let Some(configuration) = &mut self.configuration
        {
            configuration.fields = fields.map(|field| field.target);
        }
    }

    pub(super) fn render(
        &mut self,
        snapshot: Rc<Snapshot>,
        session: &CalculationPadSession,
        enabled: bool,
        mut receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) -> AnyElement {
        receipt.visibility_epoch = self.visibility_epoch;
        receipt.basis = session.evaluation_basis();
        let selected_ids = snapshot.rows.iter().map(|row| row.id).collect::<Vec<_>>();
        self.drafts
            .retain(|id, _| snapshot.rows.iter().any(|row| row.id == *id));
        if self
            .configuration
            .as_ref()
            .is_some_and(|config| !snapshot.rows.iter().any(|row| row.id == config.id))
        {
            self.configuration = None;
        }
        let owner = cx.weak_entity();
        let choose_receipt = receipt.clone();
        let choices = snapshot.clone();
        let selection = self.chooser_selection.clone();
        let chosen = selection.clone();
        let chooser = Button::new("calculation-pad-choose-inputs")
            .small()
            .label("Choose inputs")
            .disabled(!enabled)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.max_h(px(180.0)).scrollable(true);
                for candidate in &choices.candidates {
                    let selection = selection.clone();
                    let receipt = choose_receipt.clone();
                    let choice = candidate.clone();
                    let selected = !candidate.selected;
                    let at_limit =
                        selected_ids.len() >= 64 && !selected_ids.contains(&candidate.id);
                    menu = menu.item(
                        PopupMenuItem::new(line_label(&candidate.name, Some(candidate.line)))
                            .checked(candidate.selected)
                            .disabled(!enabled || (selected && at_limit))
                            .on_click(move |_, _, _| {
                                *selection.borrow_mut() = Some(ChooserSelection {
                                    receipt: receipt.clone(),
                                    choice: choice.clone(),
                                    selected,
                                });
                            }),
                    );
                }
                menu
            })
            .on_open_change(move |open, window, app| {
                let selection = chosen.borrow_mut().take();
                let Some(ChooserSelection {
                    receipt,
                    choice,
                    selected,
                }) = selection.filter(|_| !*open)
                else {
                    return;
                };
                // Activation runs before PopupMenu delivers DismissEvent.
                // Dispatch only after the popover has closed and restored focus.
                let owner = owner.clone();
                let id = choice.id;
                window.defer(app, move |window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if !receipt.is_current(view, window, cx) {
                            return;
                        }
                        let result = dispatch(
                            view,
                            &receipt,
                            Action::Select { choice, selected },
                            window,
                            cx,
                        );
                        if result.is_ok() {
                            view.editable_inputs.forget_row(id);
                        }
                        view.editable_inputs.status = result.err();
                        cx.notify();
                    });
                });
            });
        let mut rows = div()
            .id("calculation-pad-editable-input-rows")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(100.0))
            .overflow_y_scrollbar();
        for row in snapshot.rows.iter().cloned() {
            rows = rows.child(self.render_row(row, enabled, &receipt, session, window, cx));
        }
        let mut panel = div()
            .id("calculation-pad-editable-inputs")
            .flex()
            .flex_col()
            .gap_1()
            .p(px(6.0))
            .self_start()
            .max_w_full()
            .when(self.configuration.is_some(), |panel| panel.w_full())
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(4.0))
            .child(Label::new("Editable inputs"))
            .child(div().flex().self_start().child(chooser))
            .child(rows);
        if let Some(status) = &self.status {
            panel = panel.child(error(status.clone(), cx));
        }
        if let Some(config) = &self.configuration {
            panel = panel.child(render_configuration(
                config,
                session.evaluation_basis(),
                enabled,
                &receipt,
                cx,
            ));
        }
        panel.into_any_element()
    }

    fn render_row(
        &mut self,
        row: Row,
        enabled: bool,
        receipt: &Receipt,
        session: &CalculationPadSession,
        window: &mut Window,
        cx: &mut Context<CalculationPadView>,
    ) -> AnyElement {
        let id = row.id;
        let label = if row.settings.label.is_empty() {
            &row.name
        } else {
            &row.settings.label
        };
        let mut item = div()
            .id(SharedString::from(format!(
                "calculation-pad-editable-input-row-{}",
                id.get()
            )))
            .flex()
            .flex_wrap()
            .min_w_0()
            .items_center()
            .gap_1()
            .child(Label::new(line_label(label, row.line)));
        if let Some(literal) = row.literal {
            let refresh = self.drafts.get(&id).is_none_or(|draft| {
                draft.origin != literal.origin
                    && draft.input.read(cx).value().as_str() == draft.initial
            });
            if refresh {
                self.add_draft(id, &literal, window, cx);
            }
            if let Some(draft) = self.drafts.get_mut(&id) {
                let stale = draft.origin != literal.origin;
                let config_origin = literal.origin.clone();
                let config_receipt = receipt.clone();
                let draft_identity = draft.input.entity_id();
                if !row.settings.description.is_empty() {
                    item = item.child(Label::new(row.settings.description));
                }
                item = item
                    .child(
                        button(
                            id,
                            "configure",
                            "Configure…",
                            format!("Configure {}", row.name),
                            enabled,
                        )
                        .on_click(cx.listener(
                            move |view, _, window, cx| {
                                if config_receipt.is_current(view, window, cx)
                                    && view.editable_inputs.draft_is_current(id, draft_identity)
                                {
                                    view.editable_inputs.begin_configuration(
                                        id,
                                        config_origin.clone(),
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .child(
                        Input::new(&draft.input)
                            .small()
                            .w(px(90.0))
                            .aria_label(format!("{} value", row.name))
                            .disabled(!enabled),
                    );
                if !row.settings.suffix.is_empty() {
                    item = item.child(Label::new(row.settings.suffix));
                }
                if row.settings.control != Control::Field {
                    for (label, action, increase) in
                        [("−", "decrease", false), ("+", "increase", true)]
                    {
                        let receipt = receipt.clone();
                        let origin = draft.origin.clone();
                        let input = draft.input.clone();
                        item = item.child(
                            button(
                                id,
                                action,
                                label,
                                format!("{action} {}", row.name),
                                enabled && !stale,
                            )
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    if !receipt.is_current(view, window, cx)
                                        || !view
                                            .editable_inputs
                                            .draft_is_current(id, draft_identity)
                                    {
                                        return;
                                    }
                                    let value = input.read(cx).value().to_string();
                                    let result = dispatch(
                                        view,
                                        &receipt,
                                        Action::Step {
                                            original: origin.clone(),
                                            value,
                                            increase,
                                        },
                                        window,
                                        cx,
                                    );
                                    finish_draft(view, id, result, window, cx);
                                },
                            )),
                        );
                    }
                }
                if row.settings.control == Control::Slider {
                    let value = draft.input.read(cx).value().to_string();
                    if let Some(slider) = project_slider(session, &literal.origin, &value) {
                        item = item.child(render_slider(
                            draft,
                            id,
                            &row.name,
                            slider,
                            enabled && !stale,
                            receipt,
                            window,
                            cx,
                        ));
                    } else {
                        if let Some(slider) = &draft.slider {
                            slider.interaction.borrow_mut().take();
                        }
                        item = item.child(error(
                            "Slider unavailable for this range or value; use the field.",
                            cx,
                        ));
                    }
                }
                if let Some(diagnostic) = &literal.diagnostic {
                    item = item.child(error(diagnostic.clone(), cx));
                }
                let apply_receipt = receipt.clone();
                let origin = draft.origin.clone();
                let input = draft.input.clone();
                item = item.child(
                    button(id, "apply", "Apply", format!("Apply {}", row.name), enabled).on_click(
                        cx.listener(move |view, _, window, cx| {
                            if !apply_receipt.is_current(view, window, cx)
                                || !view.editable_inputs.draft_is_current(id, draft_identity)
                            {
                                return;
                            }
                            let value = input.read(cx).value().to_string();
                            let result = dispatch(
                                view,
                                &apply_receipt,
                                Action::Apply {
                                    original: origin.clone(),
                                    value,
                                },
                                window,
                                cx,
                            );
                            if result.is_ok() {
                                view.editable_inputs.drafts.remove(&id);
                            } else {
                                finish_draft(view, id, result, window, cx);
                            }
                            cx.notify();
                        }),
                    ),
                );
                let reset_receipt = receipt.clone();
                item =
                    item.child(
                        button(id, "reset", "Reset", format!("Reset {}", row.name), enabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if reset_receipt.is_current(view, window, cx) {
                                    if let Some(draft) =
                                        view.editable_inputs.drafts.get_mut(&id).filter(|draft| {
                                            draft.input.entity_id() == draft_identity
                                        })
                                    {
                                        draft.input.update(cx, |input, cx| {
                                            input.set_value(literal.value.clone(), window, cx)
                                        });
                                        draft.initial = literal.value.clone();
                                        draft.origin = literal.origin.clone();
                                        draft.error = None;
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                if stale {
                    item = item.child(error("Source or settings changed; reset this draft.", cx));
                } else if let Some(message) = &draft.error {
                    item = item.child(error(message.clone(), cx));
                }
            }
        } else {
            item = item.child(
                Label::new("Unavailable; reselect this input")
                    .text_color(cx.theme().muted_foreground),
            );
        }
        let receipt = receipt.clone();
        let row_receipt = row.receipt;
        item.child(
            button(id, "remove", "×", format!("Remove {}", row.name), enabled).on_click(
                cx.listener(move |view, _, window, cx| {
                    if receipt.is_current(view, window, cx) {
                        let result = dispatch(
                            view,
                            &receipt,
                            Action::Remove(row_receipt.clone()),
                            window,
                            cx,
                        );
                        if result.is_ok() {
                            view.editable_inputs.forget_row(id);
                        }
                        view.editable_inputs.status = result.err();
                    }
                    cx.notify();
                }),
            ),
        )
        .into_any_element()
    }

    fn forget_row(&mut self, id: LineId) {
        self.drafts.remove(&id);
        if self
            .configuration
            .as_ref()
            .is_some_and(|config| config.id == id)
        {
            self.configuration = None;
        }
    }
}

fn line_label(name: &str, line: Option<usize>) -> String {
    format!("{name} · line {}", line.map_or(0, |line| line + 1))
}

fn button(
    id: LineId,
    action: &'static str,
    label: &'static str,
    accessibility: String,
    enabled: bool,
) -> Button {
    Button::new(SharedString::from(format!(
        "calculation-pad-input-{}-{action}",
        id.get()
    )))
    .small()
    .label(label)
    .accessibility_label(accessibility)
    .disabled(!enabled)
}

#[track_caller]
fn error(message: impl Into<SharedString>, cx: &App) -> Label {
    Label::new(message)
        .text_size(px(12.0))
        .text_color(cx.theme().warning)
}

fn finish_draft(
    view: &mut CalculationPadView,
    id: LineId,
    result: Result<Outcome, String>,
    window: &mut Window,
    cx: &mut Context<CalculationPadView>,
) {
    if let Some(draft) = view.editable_inputs.drafts.get_mut(&id) {
        match result {
            Ok(Outcome::Draft(value)) => {
                draft
                    .input
                    .update(cx, |input, cx| input.set_value(value, window, cx));
                draft.error = None;
            }
            Ok(Outcome::Done) => draft.error = None,
            Err(message) => draft.error = Some(message),
        }
    }
    cx.notify();
}

fn render_slider(
    draft: &mut Draft,
    id: LineId,
    name: &str,
    presentation: SliderPresentation,
    enabled: bool,
    receipt: &Receipt,
    window: &mut Window,
    cx: &mut Context<CalculationPadView>,
) -> AnyElement {
    let SliderPresentation { fraction, step } = presentation;
    if draft
        .slider
        .as_ref()
        .is_some_and(|slider| slider.state.read(cx).step_value() != step)
    {
        draft.slider = None;
    }
    let slider = draft.slider.get_or_insert_with(|| {
        let state = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(step)
                .default_value(fraction)
        });
        let interaction = Rc::new(RefCell::new(None::<SliderInteraction>));
        let edits = interaction.clone();
        let subscription =
            cx.subscribe_in(&state, window, move |view, state, event, window, cx| {
                let SliderEvent::Change(SliderValue::Single(fraction)) = event else {
                    return;
                };
                let Some(edit) = edits.borrow().clone() else {
                    return;
                };
                if !edit.receipt.is_current(view, window, cx) {
                    return;
                }
                let Some(value) = view
                    .editable_inputs
                    .drafts
                    .get(&id)
                    .filter(|draft| {
                        draft
                            .slider
                            .as_ref()
                            .is_some_and(|slider| slider.state.entity_id() == state.entity_id())
                    })
                    .map(|draft| draft.input.read(cx).value().to_string())
                else {
                    return;
                };
                let result = dispatch(
                    view,
                    &edit.receipt,
                    Action::Slide {
                        original: edit.origin,
                        value,
                        fraction: *fraction,
                    },
                    window,
                    cx,
                );
                finish_draft(view, id, result, window, cx);
            });
        SliderDraft {
            state,
            focus: cx.focus_handle(),
            interaction,
            _subscription: subscription,
        }
    });
    *slider.interaction.borrow_mut() = enabled.then(|| SliderInteraction {
        receipt: receipt.clone(),
        origin: draft.origin.clone(),
    });
    if slider.state.read(cx).value().end() != fraction {
        slider
            .state
            .update(cx, |state, cx| state.set_value(fraction, window, cx));
    }
    let progress = gpui::relative(slider.state.read(cx).percentage().end);
    let palette = appearance::current(cx).palette;
    let fill = appearance::to_hsla(palette.control_fill);
    let hover_fill = appearance::to_hsla(palette.control_hover_fill);
    let outline = appearance::to_hsla(palette.primary_text);
    Slider::new(&slider.state)
        .track_focus(&slider.focus)
        .accessibility_label(format!("{name} slider"))
        .disabled(!enabled)
        .w(px(100.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .child(
            SliderTrack::new(&slider.state)
                .disabled(!enabled)
                .w_full()
                .h(px(24.0))
                .flex()
                .items_center()
                .child(
                    SliderIndicator::new(&slider.state)
                        .relative()
                        .w_full()
                        .h(px(8.0))
                        .bg(fill)
                        .rounded(px(4.0))
                        .child(
                            SliderThumb::new(&slider.state)
                                .absolute()
                                .left(progress)
                                .top(px(-7.0))
                                .ml(px(-8.0))
                                .w(px(16.0))
                                .h(px(22.0))
                                .rounded(px(4.0))
                                .border_1()
                                .border_color(outline)
                                .bg(fill)
                                .hover(move |style| style.bg(hover_fill)),
                        ),
                ),
        )
        .into_any_element()
}

fn render_configuration(
    config: &Configuration,
    current_basis: Option<EvaluationBasis>,
    enabled: bool,
    receipt: &Receipt,
    cx: &mut Context<CalculationPadView>,
) -> AnyElement {
    let id = config.id;
    let identity = config.identity();
    let stale = Some(config.origin.basis) != current_basis;
    let palette = appearance::current(cx).palette;
    let option_style = ButtonCustomVariant::new(cx)
        .foreground(appearance::to_hsla(palette.primary_text))
        .hover(appearance::to_hsla(palette.control_hover_fill))
        .active(appearance::to_hsla(palette.selection_fill));
    let mut form = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .border_t_1()
        .border_color(cx.theme().border)
        .pt_1()
        .child(Label::new("Input settings"));
    for (field, ((label, _, _), input)) in FIELDS.iter().zip(&config.fields).enumerate() {
        form = form.child(
            div()
                .id(SharedString::from(format!(
                    "calculation-pad-input-{}-settings-field-{field}",
                    id.get()
                )))
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1()
                .child(div().w(px(116.0)).flex_shrink_0().child(Label::new(*label).text_size(px(13.0)).whitespace_nowrap()))
                .child(
                    Input::new(input)
                        .small()
                        .w(px(280.0))
                        .max_w_full()
                        .aria_label(*label)
                        .disabled(!enabled),
                ),
        );
    }
    let mut choices = div().flex().flex_wrap().gap_1();
    for (key, label, control) in [
        ("field", "Field", Control::Field),
        ("stepper", "Step buttons", Control::Stepper),
        ("slider", "Slider", Control::Slider),
    ] {
        let receipt = receipt.clone();
        choices = choices.child(
            button(id, key, label, label.into(), enabled)
                .custom(option_style)
                .selected(config.control == control)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if receipt.is_current(view, window, cx)
                        && let Some(config) = view
                            .editable_inputs
                            .configuration
                            .as_mut()
                            .filter(|config| config.identity() == identity)
                    {
                        config.control = control;
                        config.error = None;
                        cx.notify();
                    }
                })),
        );
    }
    form = form.child(choices);
    if stale {
        form = form.child(error("Source changed; reopen settings.", cx));
    } else if let Some(message) = &config.error {
        form = form.child(error(message.clone(), cx));
    }
    let save_receipt = receipt.clone();
    let cancel_receipt = receipt.clone();
    form.child(
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(
                button(
                    id,
                    "save-config",
                    "Save settings",
                    "Save input settings".into(),
                    enabled && !stale,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !save_receipt.is_current(view, window, cx) {
                        return;
                    }
                    let Some(config) = view
                        .editable_inputs
                        .configuration
                        .as_ref()
                        .filter(|config| config.identity() == identity)
                    else {
                        return;
                    };
                    let action = Action::Configure {
                        original: config.origin.clone(),
                        settings: config.settings(cx),
                    };
                    match dispatch(view, &save_receipt, action, window, cx) {
                        Ok(_) => view.editable_inputs.configuration = None,
                        Err(message) => {
                            if let Some(config) = &mut view.editable_inputs.configuration {
                                config.error = Some(message);
                            }
                        }
                    }
                    cx.notify();
                })),
            )
            .child(
                button(
                    id,
                    "cancel-config",
                    "Cancel settings",
                    "Cancel input settings".into(),
                    enabled,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if cancel_receipt.is_current(view, window, cx)
                        && view
                            .editable_inputs
                            .configuration
                            .as_ref()
                            .is_some_and(|config| config.identity() == identity)
                    {
                        view.editable_inputs.configuration = None;
                        cx.notify();
                    }
                })),
            ),
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        Control, EditableInputSliderProjection, Settings, from_domain_settings,
        into_domain_settings, slider_presentation,
    };

    #[test]
    fn input_settings_keep_empty_constraints_absent_and_authored_values_exact() {
        let settings = Settings {
            label: "Amount".into(),
            suffix: "units".into(),
            minimum: "-0.25".into(),
            step: "0.125".into(),
            control: Control::Stepper,
            ..Settings::default()
        };
        let checked = into_domain_settings(settings.clone());
        assert_eq!(checked.maximum, None);
        assert_eq!(checked.step.as_deref(), Some("0.125"));
        assert_eq!(from_domain_settings(checked), settings);
    }

    #[test]
    fn input_slider_maps_continuous_range_to_track_and_keyboard_step() {
        let slider = slider_presentation(EditableInputSliderProjection::Continuous {
            minimum: -5.0,
            maximum: 15.0,
            value: 10.0,
            step: Some(2.5),
        })
        .unwrap();
        assert_eq!(slider.fraction, 0.75);
        assert_eq!(slider.step, 0.125);
    }
}
