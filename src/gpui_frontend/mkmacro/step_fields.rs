use super::*;
use gpui_kit::component::menu::ContextMenuExt;
pub(super) use multi_launcher::gui::mkmacro_dialog::Selection;
use multi_launcher::mkmacro::editor_mutation::{
    MutationError, delete_selection, duplicate_selection, move_selection, normalize_selection,
};
use multi_launcher::mkmacro::runtime::RuntimeState;
use multi_launcher::mkmacro::editor_mutation::{delete_block, unwrap_block};
use multi_launcher::mkmacro::{MkBlockKind, MkInvocationSubset, StructuralBlock, analyze_structure};
use std::collections::BTreeSet;

pub(super) mod marker_menu;
pub(super) mod reorder;
#[cfg(test)]
mod legacy_uia_tests;
#[cfg(test)]
mod action_matrix_tests;

pub(super) const STEP_EDIT_WIDTH: f32 = 48.;
pub(super) const STEP_EDIT_GAP: f32 = 8.;
pub(super) const MACRO_LIST_SHARE: f32 = 0.206;
pub(super) const PANE_GAP: f32 = 8.;

// A tooltip can already be painted when the row menu opens underneath it.
// Check at render, not just when GPUI starts the hover timer.
struct StepTooltip(Entity<gpui_kit::component::tooltip::Tooltip>);

impl Render for StepTooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        if context_stack_has_primary(&window.context_stack(), "PopupMenu") {
            Empty.into_any_element()
        } else {
            self.0.clone().into_any_element()
        }
    }
}

fn step_tooltip(text: SharedString, cx: &mut App) -> AnyView {
    let tooltip = cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(text));
    cx.new(|_| StepTooltip(tooltip)).into()
}

fn caption_tooltip(column: StepColumn, value: &str, comment: &str) -> Option<SharedString> {
    match column {
        StepColumn::Detail if !comment.is_empty() => Some(format!("{value}\n{comment}").into()),
        StepColumn::Action | StepColumn::Detail if !value.is_empty() => Some(value.to_owned().into()),
        _ => None,
    }
}

fn edits_caption(column: StepColumn, clicks: usize, locked: bool) -> bool {
    !locked && clicks == 2 && matches!(column, StepColumn::Action | StepColumn::Detail)
}

pub(super) fn breakpoint_outline(color: impl Into<gpui::Hsla>) -> Div {
    let color: gpui::Hsla = color.into();
    div()
        .size(px(9.))
        .flex_shrink_0()
        .border_1()
        .border_color(color)
}

#[derive(Clone, Copy)]
pub(super) enum StepColumn {
    Breakpoint,
    Number,
    Enabled,
    Action,
    Detail,
    Repeat,
    Delay,
    Status,
}

impl StepColumn {
    pub(super) const ALL: [Self; 8] = [
        Self::Breakpoint,
        Self::Number,
        Self::Enabled,
        Self::Action,
        Self::Detail,
        Self::Repeat,
        Self::Delay,
        Self::Status,
    ];

    pub(super) const GAP: f32 = 4.;
    const ACTION_GROW: f32 = 3.;
    const ACTION_CAP: f32 = 106.;
    const DETAIL_GROW: f32 = 8.;
    const STATUS_GROW: f32 = 0.5;

    fn minimum(self) -> f32 {
        match self {
            Self::Breakpoint => 26.,
            Self::Number => 39., // Includes the drag grip.
            Self::Enabled => 55.,
            Self::Action => 40.,
            Self::Detail => 32.,
            Self::Repeat => 50.,
            Self::Delay => 57.,
            Self::Status => 41.,
        }
    }

    pub(super) fn table_minimum() -> f32 {
        Self::ALL.into_iter().map(Self::minimum).sum::<f32>()
            + (Self::ALL.len() - 1) as f32 * Self::GAP
            + STEP_EDIT_WIDTH
            + STEP_EDIT_GAP
    }

    pub(super) fn size_cell<T: Styled>(self, cell: T) -> T {
        let width = px(self.minimum());
        // Headers and rows use identical bases independent of their contents.
        // Details takes all remaining space once Action and Status reach their caps.
        let cell = cell.flex_basis(width).min_w(width);
        match self {
            Self::Action => cell.flex_grow(Self::ACTION_GROW).max_w(px(Self::ACTION_CAP)),
            Self::Detail => cell.flex_grow(Self::DETAIL_GROW),
            Self::Status => cell.flex_grow(Self::STATUS_GROW).max_w(px(74.)),
            _ => cell.w(width).flex_shrink_0(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Common {
    pub repeat: u32,
    pub delay: u64,
}

impl Common {
    pub(super) fn read(step: &MkStep) -> Self {
        Self {
            repeat: step.repeat,
            delay: step.delay_after_ms,
        }
    }

    pub(super) fn parse(repeat: &str, delay: &str) -> Result<Self, &'static str> {
        Ok(Self {
            repeat: Self::value(0, repeat)? as u32,
            delay: Self::value(1, delay)?,
        })
    }

    // Persisted values may predate the editor limits. Preserve only the exact
    // original field text. Edits to either field still use the current limits.
    fn authoring_value(self, index: usize, text: &str) -> Result<u64, &'static str> {
        Self::value(index, text).or_else(|error| {
            let stored = [u64::from(self.repeat), self.delay][index];
            (text == stored.to_string()).then_some(stored).ok_or(error)
        })
    }

    pub(super) fn parse_for_authoring(
        stored: Option<Self>,
        repeat: &str,
        delay: &str,
    ) -> Result<Self, &'static str> {
        let Some(stored) = stored else {
            return Self::parse(repeat, delay);
        };
        Ok(Self {
            repeat: stored.authoring_value(0, repeat)? as u32,
            delay: stored.authoring_value(1, delay)?,
        })
    }

    fn value(index: usize, text: &str) -> Result<u64, &'static str> {
        let value = text.trim().parse::<u64>().ok();
        if index == 0 {
            value
                .filter(|number| (1..=1_000_000).contains(number))
                .ok_or("Repeat must be from 1 to 1000000.")
        } else {
            value
                .filter(|number| *number <= MAX_DELAY_MS)
                .ok_or("Delay after must be from 0 to 86400000 milliseconds.")
        }
    }

    pub(super) fn apply(self, step: &mut MkStep) {
        step.repeat = self.repeat;
        step.delay_after_ms = self.delay;
    }
}

pub(super) struct Row {
    pub fields: [Entity<InputState>; 2],
    canonical: Common,
    invalid_edits: [bool; 2],
    _subscriptions: [Subscription; 2],
}

pub(super) type RowId = (u64, u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowCommand {
    InsertAbove,
    InsertBelow,
    Duplicate,
    ToggleEnabled,
    ToggleBreakpoint,
    MoveUp,
    MoveDown,
    Delete,
    Clipboard(step_clipboard::Command),
    Edit,
    EditAnnotations,
}

fn consume_drag_shortcut(key: &str, mods: Modifiers, dragging: bool) -> bool {
    dragging && row_key(key, mods).is_some()
}

fn row_key(key: &str, mods: Modifiers) -> Option<RowCommand> {
    let plain = mods == Modifiers::default();
    let alt = mods
        == Modifiers {
            alt: true,
            ..Default::default()
        };
    let control = mods
        == Modifiers {
            control: true,
            ..Default::default()
        };
    match key {
        "d" if control => Some(RowCommand::Duplicate),
        "c" if control => Some(RowCommand::Clipboard(step_clipboard::Command::Copy)),
        "x" if control => Some(RowCommand::Clipboard(step_clipboard::Command::Cut)),
        "v" if control => Some(RowCommand::Clipboard(step_clipboard::Command::Paste)),
        "up" if plain || alt => Some(RowCommand::MoveUp),
        "down" if plain || alt => Some(RowCommand::MoveDown),
        "delete" if plain => Some(RowCommand::Delete),
        "enter" if plain => Some(RowCommand::Edit),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum BlockMarkerCommand {
    Delete,
    Unwrap,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MarkerMenuCommand {
    EditBlock,
    RunFrom,
    DebugFrom,
    ToggleBreakpoint,
    InsertAbove,
    InsertBelow,
    Delete,
    Unwrap,
    Copy,
    Cut,
    Paste,
    EditAnnotations,
    Duplicate,
    Fold,
}

#[derive(Clone, Copy)]
struct MarkerMenuEntry {
    label: &'static str,
    command: MarkerMenuCommand,
    enabled: bool,
    separator_before: bool,
}

fn marker_menu_entries(
    kind: MkBlockKind,
    breakpoint_locked: bool,
    selection_safe: bool,
) -> Vec<MarkerMenuEntry> {
    let edit = match kind {
        MkBlockKind::If => "Edit Condition",
        MkBlockKind::Repeat => "Edit Repeat",
        MkBlockKind::While => "Edit While",
    };
    vec![
        MarkerMenuEntry { label: edit, command: MarkerMenuCommand::EditBlock, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Run From Here", command: MarkerMenuCommand::RunFrom, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Debug From Here", command: MarkerMenuCommand::DebugFrom, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Toggle Breakpoint", command: MarkerMenuCommand::ToggleBreakpoint, enabled: !breakpoint_locked, separator_before: true },
        MarkerMenuEntry { label: "Insert Above", command: MarkerMenuCommand::InsertAbove, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Insert Below", command: MarkerMenuCommand::InsertBelow, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Delete Block", command: MarkerMenuCommand::Delete, enabled: true, separator_before: true },
        MarkerMenuEntry { label: "Unwrap Block", command: MarkerMenuCommand::Unwrap, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Copy", command: MarkerMenuCommand::Copy, enabled: selection_safe, separator_before: true },
        MarkerMenuEntry { label: "Cut", command: MarkerMenuCommand::Cut, enabled: selection_safe, separator_before: false },
        MarkerMenuEntry { label: "Paste", command: MarkerMenuCommand::Paste, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Edit annotations", command: MarkerMenuCommand::EditAnnotations, enabled: true, separator_before: false },
        MarkerMenuEntry { label: "Duplicate", command: MarkerMenuCommand::Duplicate, enabled: selection_safe, separator_before: false },
        MarkerMenuEntry { label: "Expand / collapse block", command: MarkerMenuCommand::Fold, enabled: true, separator_before: false },
    ]
}

// An unfinished opener has an editable payload but no structural range. Never
// synthesize a closer or use an unfinished opener as a block mutation receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MarkerTarget {
    Complete(StructuralBlock),
    Unclosed { opener_id: u64, kind: MkBlockKind },
}

impl MarkerTarget {
    fn resolve(steps: &[MkStep], marker: u64) -> Option<Self> {
        block_for_exact_marker(steps, marker)
            .map(Self::Complete)
            .or_else(|| unclosed_opener(steps, marker)
                .map(|kind| Self::Unclosed { opener_id: marker, kind }))
    }

    fn edit(&self) -> (u64, action_draft::Kind) {
        let (id, kind) = match self {
            Self::Complete(block) => (block.opener_id, block.kind),
            Self::Unclosed { opener_id, kind } => (*opener_id, *kind),
        };
        (id, match kind {
            MkBlockKind::Repeat => action_draft::Kind::Repeat,
            MkBlockKind::While => action_draft::Kind::While,
            MkBlockKind::If => action_draft::Kind::If,
        })
    }
}

pub(super) fn unclosed_opener(steps: &[MkStep], marker: u64) -> Option<MkBlockKind> {
    use multi_launcher::mkmacro::{MkBlockMarker, StructureDiagnosticKind};
    let mut ids = BTreeSet::new();
    if !steps.iter().all(|step| step.id != 0 && ids.insert(step.id)) {
        return None;
    }
    let index = steps.iter().position(|step| step.id == marker)?;
    let MkBlockMarker::Open(kind) = steps[index].action.block_marker()? else {
        return None;
    };
    let analysis = analyze_structure(steps);
    (analysis.block_for_marker(marker).is_none()
        && analysis.diagnostics.iter().any(|issue| {
            issue.step_id == marker && issue.index == index
                && issue.kind == StructureDiagnosticKind::UnclosedOpener
        })).then_some(kind)
}

fn block_for_exact_marker(steps: &[MkStep], marker: u64) -> Option<StructuralBlock> {
    let mut ids = BTreeSet::new();
    if !steps.iter().all(|step| step.id != 0 && ids.insert(step.id)) {
        return None;
    }
    let analysis = analyze_structure(steps);
    let block = analysis.block_for_marker(marker)?;
    ((block.opener_id == marker || block.closer_id == marker
        || block.else_marker.is_some_and(|(id, _)| id == marker))
        && !analysis.diagnostics.iter().any(|issue| block.range.contains(&issue.index)))
        .then(|| block.clone())
}

fn mutate_exact_marker_block(
    steps: &[MkStep],
    marker: u64,
    expected: &StructuralBlock,
    command: BlockMarkerCommand,
) -> Result<(Vec<MkStep>, Option<u64>), MutationError> {
    if block_for_exact_marker(steps, marker).as_ref() != Some(expected) {
        return Err(MutationError::MalformedMarker(marker));
    }
    let mut candidate = steps.to_vec();
    let result = match command {
        BlockMarkerCommand::Delete => delete_block(&mut candidate, marker)?,
        BlockMarkerCommand::Unwrap => unwrap_block(&mut candidate, marker)?,
    };
    Ok((
        candidate,
        result.first_preserved_body_id.or(result.following_id).or(result.preceding_id),
    ))
}

fn delete_selected_marker_block(
    steps: &[MkStep],
    marker: u64,
    expected: &StructuralBlock,
    selection: &Selection,
) -> Result<(Vec<MkStep>, Option<u64>), MutationError> {
    if !selection.ids.contains(&marker) || block_for_exact_marker(steps, marker).as_ref() != Some(expected) {
        return Err(MutationError::MalformedMarker(marker));
    }
    let mut candidate = steps.to_vec();
    let fallback = delete_selection(&mut candidate, &selection.ids)?;
    Ok((candidate, fallback.into_iter().next()))
}

#[derive(Clone)]
struct RowReceipt {
    key: RowId,
    epoch: Arc<()>,
    mount: utility_mount::MountReceipt,
}

impl RowReceipt {
    fn matches(
        &self,
        selection: Option<u64>,
        epoch: &Arc<()>,
        mount: &utility_mount::MountReceipt,
    ) -> bool {
        selection == Some(self.key.0)
            && Arc::ptr_eq(&self.epoch, epoch)
            && self.mount.matches(mount)
            && self.mount.is_current()
    }
}

pub(super) struct IfUnwrap {
    row: RowReceipt,
    block: StructuralBlock,
    revision: Arc<()>,
    selection: Arc<()>,
}

impl IfUnwrap {
    fn current(&self, revision: &Arc<()>, selection: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.revision, revision) && Arc::ptr_eq(&self.selection, selection)
    }
}

pub(super) struct RowReveal {
    row: RowReceipt,
    selection_epoch: Arc<()>,
    search: Option<Arc<()>>,
}

fn expand_inserted_primary(folds: &mut step_folding::Folds, steps: &[MkStep], key: RowId) -> Option<RowId> {
    let index = steps.iter().position(|step| step.id == key.1)?;
    folds.expand_ancestors(key.0, steps, index);
    Some(key)
}

fn reveal_vertical(
    row: gpui::Bounds<Pixels>,
    viewport: gpui::Bounds<Pixels>,
    offset: Pixels,
    max_offset: Pixels,
) -> Pixels {
    if viewport.size.height <= px(0.) {
        return offset;
    }
    let center_delta =
        (viewport.origin.y - row.origin.y) + (viewport.size.height - row.size.height) / 2.;
    (offset + center_delta).clamp(-max_offset, px(0.))
}

pub(super) fn flat_step_rows(steps: &[MkStep]) -> bool {
    let mut ids = BTreeSet::new();
    steps
        .iter()
        .all(|step| step.id != 0 && ids.insert(step.id) && step.action.block_marker().is_none())
}

fn ordinary_row_index(steps: &[MkStep], folds: &step_folding::Folds, key: RowId) -> Option<usize> {
    let index = steps.iter().position(|step| step.id == key.1 && !step.action.is_block_marker())?;
    if flat_step_rows(steps) { return Some(index); }
    let mut ids = BTreeSet::new();
    if !steps.iter().all(|step| step.id != 0 && ids.insert(step.id))
        || !analyze_structure(steps).diagnostics.is_empty()
    {
        return None;
    }
    folds.project(key.0, steps, false).iter().any(|row| row.source_index == index).then_some(index)
}

// Ordinary action editing can repair a draft even when an unrelated block is
// malformed. Keep identity and visibility checks, and leave mutations on the
// stricter structural path.
fn editable_ordinary_row_index(steps: &[MkStep], folds: &step_folding::Folds, key: RowId) -> Option<usize> {
    let index = steps.iter().position(|step| step.id == key.1 && !step.action.is_block_marker())?;
    let mut ids = BTreeSet::new();
    if !steps.iter().all(|step| step.id != 0 && ids.insert(step.id)) {
        return None;
    }
    if steps.iter().all(|step| !step.action.is_block_marker()) {
        return Some(index);
    }
    folds.project(key.0, steps, false).iter().any(|row| row.source_index == index).then_some(index)
}

// Selection includes structural markers. Mutation still goes through the
// checked structural operations, which reject incomplete blocks.
fn selection_row_index(steps: &[MkStep], folds: &step_folding::Folds, key: RowId) -> Option<usize> {
    let index = steps.iter().position(|step| step.id == key.1)?;
    if !steps[index].action.is_block_marker() {
        return editable_ordinary_row_index(steps, folds, key);
    }
    let mut ids = BTreeSet::new();
    if !steps.iter().all(|step| step.id != 0 && ids.insert(step.id)) {
        return None;
    }
    folds.project(key.0, steps, false).iter().any(|row| row.source_index == index).then_some(index)
}

// Folding may display an opener as primary while the selected IDs remain in
// its body. A command operates on those IDs, never on the displayed opener.
fn selection_receipt_matches(steps: &[MkStep], selection: &Selection, id: u64) -> bool {
    if selection.ids.contains(&id) {
        return true;
    }
    if selection.primary != Some(id) {
        return false;
    }
    let analysis = analyze_structure(steps);
    analysis.block_for_marker(id).is_some_and(|block| {
        block.opener_id == id
            && steps.get(block.range.clone()).is_some_and(|body| {
                body.iter().any(|step| selection.ids.contains(&step.id))
            })
    })
}

fn is_selection_mutation(command: RowCommand) -> bool {
    matches!(command, RowCommand::Duplicate | RowCommand::MoveUp | RowCommand::MoveDown | RowCommand::Delete)
}

#[derive(Clone, Copy)]
enum RowDebug {
    ThisStep,
    FromHere,
}

impl RowDebug {
    const MENU: [(Self, &'static str); 2] = [
        (Self::ThisStep, "Debug This Step"),
        (Self::FromHere, "Debug From Here"),
    ];

    fn subset(self, steps: &[MkStep], selection: &Selection, clicked: u64) -> Option<MkInvocationSubset> {
        if !selection.ids.contains(&clicked) || !flat_step_rows(steps)
            || !steps.iter().any(|step| step.id == clicked)
        {
            return None;
        }
        // Scope the invocation directly, without replacing the table selection.
        Some(match self {
            Self::ThisStep => MkInvocationSubset::Selected(vec![clicked]),
            Self::FromHere => MkInvocationSubset::From(clicked),
        })
    }
}

#[derive(Clone)]
struct RowMenuEpoch {
    revision: Arc<()>,
    selection: Arc<()>,
}

impl RowMenuEpoch {
    fn current(&self, revision: &Arc<()>, selection: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.revision, revision) && Arc::ptr_eq(&self.selection, selection)
    }
}

pub(super) fn breakpoint_edit_locked(state: Option<RuntimeState>) -> bool {
    matches!(state, Some(RuntimeState::Running | RuntimeState::Paused | RuntimeState::Stopping))
}

fn selected_step_row(selection: &Selection, step_id: u64) -> bool {
    selection.ids.contains(&step_id) || selection.primary == Some(step_id)
}

fn toggle_breakpoint_by_id(steps: &mut [MkStep], step_id: u64) -> bool {
    if step_id == 0 {
        return false;
    }
    let mut matches = steps.iter_mut().filter(|step| step.id == step_id);
    let Some(step) = matches.next() else { return false; };
    if matches.next().is_some() {
        return false;
    }
    step.breakpoint = !step.breakpoint;
    true
}

fn command_availability(
    command: RowCommand,
    steps: &[MkStep],
    index: usize,
    selected: &BTreeSet<u64>,
) -> bool {
    match command {
        RowCommand::MoveUp | RowCommand::MoveDown => {
            let mut candidate = steps.to_vec();
            move_selection(&mut candidate, selected, command == RowCommand::MoveDown)
                .is_ok_and(|_| candidate != steps)
        }
        RowCommand::Edit => action_draft::Kind::of(&steps[index].action).is_some(),
        RowCommand::EditAnnotations => true,
        RowCommand::ToggleEnabled => steps[index].action.can_be_disabled(),
        RowCommand::InsertAbove | RowCommand::InsertBelow | RowCommand::ToggleBreakpoint => true,
        RowCommand::Duplicate | RowCommand::Delete => !selected.is_empty(),
        RowCommand::Clipboard(step_clipboard::Command::Paste) => true,
        RowCommand::Clipboard(_) => !selected.is_empty() && normalize_selection(steps, selected).is_ok(),
    }
}

fn mutate_context_row(
    document: &mut MkMacroDocument,
    selection: &mut Selection,
    (macro_id, clicked): RowId,
    command: RowCommand,
) -> Result<(), MutationError> {
    let macro_index = document
        .macros
        .iter()
        .position(|item| item.id == macro_id)
        .ok_or(MutationError::MissingStep(clicked))?;
    if matches!(command, RowCommand::InsertAbove | RowCommand::InsertBelow) {
        let steps = &document.macros[macro_index].steps;
        let index = steps
            .iter()
            .position(|step| step.id == clicked)
            .ok_or(MutationError::MissingStep(clicked))?
            + usize::from(command == RowCommand::InsertBelow);
        // Stock repairs a zero ID using the entire document's allocation range.
        // Publish only the new row so the checked insertion owns no other repairs.
        let mut candidate = document.clone();
        candidate.macros[macro_index].steps.insert(
            index,
            MkStep {
                id: 0,
                enabled: true,
                breakpoint: false,
                repeat: 1,
                delay_after_ms: 0,
                on_error: Default::default(),
                metadata: Default::default(),
                action: MkAction::Delay(MkDelayPayload {
                    fixed_ms: 1000,
                    ..Default::default()
                }),
            },
        );
        repair_ids(&mut candidate);
        let inserted = candidate.macros[macro_index].steps.remove(index);
        if inserted.id == 0 || steps.iter().any(|step| step.id == inserted.id) {
            return Err(MutationError::IdExhausted);
        }
        document.macros[macro_index].steps.insert(index, inserted);
        return Ok(());
    }
    let steps = &mut document.macros[macro_index].steps;
    if command == RowCommand::ToggleEnabled {
        return toggle_selected_steps(steps, &selection.ids, clicked);
    }
    mutate_rows(steps, selection, command)
}

fn toggle_selected_steps(
    steps: &mut [MkStep],
    selected: &BTreeSet<u64>,
    clicked: u64,
) -> Result<(), MutationError> {
    let Some(clicked_step) = steps.iter().find(|step| step.id == clicked) else {
        return Err(MutationError::MissingStep(clicked));
    };
    if !selected.contains(&clicked) || !clicked_step.action.can_be_disabled() {
        return Ok(());
    }
    let mut current = BTreeSet::new();
    for step in steps.iter() {
        if !current.insert(step.id) {
            return Err(MutationError::DuplicateId(step.id));
        }
    }
    if let Some(id) = selected.difference(&current).next() {
        return Err(MutationError::MissingStep(*id));
    }
    for step in steps {
        if selected.contains(&step.id) && step.action.can_be_disabled() {
            step.enabled = !step.enabled;
        }
    }
    Ok(())
}

fn mutate_rows(
    steps: &mut Vec<MkStep>,
    selection: &mut Selection,
    command: RowCommand,
) -> Result<(), MutationError> {
    match command {
        RowCommand::Duplicate => {
            let copies = duplicate_selection(steps, &selection.ids)?;
            selection.replace(
                steps
                    .iter()
                    .filter_map(|step| copies.contains(&step.id).then_some(step.id)),
            );
        }
        RowCommand::MoveUp | RowCommand::MoveDown => {
            selection.ids = move_selection(steps, &selection.ids, command == RowCommand::MoveDown)?;
            selection.reconcile(&steps.iter().map(|step| step.id).collect::<Vec<_>>());
        }
        RowCommand::Delete => selection.replace(delete_selection(steps, &selection.ids)?),
        RowCommand::Edit
        | RowCommand::EditAnnotations
        | RowCommand::InsertAbove
        | RowCommand::InsertBelow
        | RowCommand::ToggleEnabled
        | RowCommand::ToggleBreakpoint
        | RowCommand::Clipboard(_) => {}
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum CellSelection {
    Disabled,
    Ordinary,
}

#[derive(Clone, Copy)]
enum RowSelectionInput {
    Click(Modifiers),
    Context,
}

fn select_row(
    selection: &mut Selection,
    rows: &[u64],
    index: usize,
    input: RowSelectionInput,
) -> bool {
    let Some(clicked) = rows.get(index) else {
        return false;
    };
    match input {
        RowSelectionInput::Click(modifiers) => {
            selection.click(rows, index, modifiers.control, modifiers.shift);
        }
        RowSelectionInput::Context if !selection.ids.contains(clicked) => {
            selection.click(rows, index, false, false);
        }
        RowSelectionInput::Context => return false,
    }
    true
}

fn invalid_edit(index: usize, text: &str, canonical: Common) -> bool {
    canonical.authoring_value(index, text).is_err()
}

fn exact_step(
    document: &mut MkMacroDocument,
    selected: Option<u64>,
    key: RowId,
) -> Option<&mut MkStep> {
    if selected != Some(key.0) {
        return None;
    }
    document
        .macros
        .iter_mut()
        .find(|item| item.id == key.0)?
        .steps
        .iter_mut()
        .find(|step| step.id == key.1)
}

impl Manager {
    pub(super) fn reveal_diagnostic_row(&mut self, key: RowId, window: &mut Window, cx: &mut Context<Self>) {
        self.step_selection.replace([key.1]);
        self.step_selection_epoch = Arc::new(());
        self.step_reveal = Some(RowReveal {
            row: self.step_row_receipt(key),
            selection_epoch: self.step_selection_epoch.clone(),
            search: None,
        });
        self.prior_focus = Some(ManagerFocus::StepTable);
        self.step_table_focus.focus(window, cx);
    }

    pub(super) fn reveal_find_row(&mut self, key: RowId, search: Arc<()>) {
        self.step_selection.replace([key.1]);
        self.step_selection_epoch = Arc::new(());
        self.step_reveal = Some(RowReveal {
            row: self.step_row_receipt(key),
            selection_epoch: self.step_selection_epoch.clone(),
            search: Some(search),
        });
    }

    fn step_row_receipt(&self, key: RowId) -> RowReceipt {
        RowReceipt {
            key,
            epoch: self.step_table_epoch.clone(),
            mount: self.mount.clone(),
        }
    }

    fn row_host_current(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        receipt.matches(self.selected, &self.step_table_epoch, &self.mount)
            && self.live(&receipt.mount, window)
            && self.authoring_unblocked(cx)
            && !window.has_active_dialog(cx)
    }

    fn admitted_row(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if !self.row_host_current(receipt, window, cx)
            || self.field_host != window.window_handle().window_id()
            || !window.is_window_active() || window.has_active_prompt()
            || cx.has_active_drag()
            || self.preserves_numeric_text(cx)
        {
            return None;
        }
        let item = self.selected()?;
        ordinary_row_index(&item.steps, &self.step_folds, receipt.key)
    }

    fn admitted_selection_row(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        if !self.row_host_current(receipt, window, cx)
            || self.field_host != window.window_handle().window_id()
            || !window.is_window_active() || window.has_active_prompt()
            || cx.has_active_drag() || self.preserves_numeric_text(cx)
            || self.draft.macros.iter().filter(|item| item.id != 0 && item.id == receipt.key.0).take(2).count() != 1
        {
            return None;
        }
        selection_row_index(&self.selected()?.steps, &self.step_folds, receipt.key)
    }

    pub(super) fn jump_to_step(&mut self, key: (u64, u64), window: &mut Window, cx: &mut Context<Self>) {
        let receipt = self.step_row_receipt(key);
        self.select_step_row(&receipt, RowSelectionInput::Click(Modifiers::default()), window, cx);
    }

    fn select_step_row(
        &mut self,
        receipt: &RowReceipt,
        input: RowSelectionInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(index) = self.admitted_selection_row(receipt, window, cx) else {
            return false;
        };
        let Some(item) = self.selected() else {
            return false;
        };
        let rows: Vec<_> = item.steps.iter().map(|step| step.id).collect();
        if select_row(&mut self.step_selection, &rows, index, input) {
            self.step_selection_epoch = Arc::new(());
            self.step_reveal = None;
            cx.notify();
        }
        self.step_table_focus.focus(window, cx);
        true
    }

    fn breakpoints_runtime_locked(&self, cx: &App) -> bool {
        breakpoint_edit_locked(self.root.upgrade().and_then(|root| {
            root.read(cx).mkmacro_playback.snapshot().map(|snapshot| snapshot.state)
        }))
    }

    fn toggle_row_breakpoint(
        &mut self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.row_host_current(receipt, window, cx)
            || self.field_host != window.window_handle().window_id()
            || !window.is_window_active()
            || window.has_active_prompt()
            || self.breakpoints_runtime_locked(cx)
        {
            return false;
        }
        let changed = self.selected_mut().is_some_and(|item| {
            toggle_breakpoint_by_id(&mut item.steps, receipt.key.1)
        });
        if changed {
            cx.notify();
        }
        changed
    }

    fn breakpoint_cell(
        &self,
        receipt: &RowReceipt,
        set: bool,
        locked: bool,
        runtime_locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = receipt.clone();
        let tooltip = if runtime_locked {
            "Stop the current playback before changing breakpoints."
        } else {
            "Breakpoint
Pauses before this step during Debug runs.
Normal Run and macro hotkeys ignore breakpoints."
        };
        let caption = if set { "Remove Breakpoint" } else { "Set Breakpoint" };
        let color = if set { gpui::rgb(0xef5350) } else { gpui::rgb(0xa0a0a0) };
        let glyph = if cfg!(windows) && set {
            breakpoint_outline(color)
                .id("mkmacro-step-breakpoint-glyph")
                .into_any_element()
        } else {
            Label::new(if set { "●" } else { "○" })
                .id("mkmacro-step-breakpoint-glyph")
                .text_size(px(13.))
                .text_color(color)
                .into_any_element()
        };
        StepColumn::Breakpoint
            .size_cell(div().id("mkmacro-breakpoint-cell"))
            .tooltip(move |_, cx| {
                cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip)).into()
            })
            .child(
                Button::new("mkmacro-step-breakpoint")
                    .ghost()
                    .small()
                    .w(px(26.))
                    .h(px(26.))
                    .px(px(0.))
                    .accessibility_label(caption)
                    .tab_stop(!locked && !runtime_locked)
                    .disabled(locked || runtime_locked)
                    .child(glyph)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.toggle_row_breakpoint(&receipt, window, cx);
                    })),
            )
            .into_any_element()
    }

    fn run_row_command(
        &mut self,
        receipt: &RowReceipt,
        command: RowCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(item) = self.selected() else {
            return false;
        };
        let selection_command = is_selection_mutation(command) || command == RowCommand::Edit;
        let matches_selection = if selection_command {
            selection_receipt_matches(&item.steps, &self.step_selection, receipt.key.1)
        } else {
            self.step_selection.ids.contains(&receipt.key.1)
        };
        if !matches_selection || self.preserves_numeric_text(cx) {
            return false;
        }
        let index = if selection_command || command == RowCommand::EditAnnotations {
            self.admitted_selection_row(receipt, window, cx)
        } else {
            self.admitted_row(receipt, window, cx)
        };
        let Some(index) = index else {
            return false;
        };
        if !item.steps[index].action.is_block_marker()
            && !matches!(command, RowCommand::Edit | RowCommand::EditAnnotations)
            && ordinary_row_index(&item.steps, &self.step_folds, receipt.key).is_none()
        {
            return false;
        }
        if command == RowCommand::ToggleBreakpoint {
            let changed = self.toggle_row_breakpoint(receipt, window, cx);
            if changed { self.step_table_focus.focus(window, cx); }
            return changed;
        }
        if command == RowCommand::Edit && item.steps[index].action.is_block_marker() {
            let Some(target) = self.marker_target_current(receipt, window, cx) else { return false; };
            let (id, kind) = target.edit();
            self.prior_focus = Some(ManagerFocus::StepTable);
            self.begin_action(Some(id), kind, window, cx);
            return true;
        }
        if !command_availability(command, &item.steps, index, &self.step_selection.ids) {
            return matches!(command, RowCommand::MoveUp | RowCommand::MoveDown);
        }
        if let RowCommand::Clipboard(command) = command {
            let handled = self.run_step_clipboard(command, receipt.key.0, window, cx);
            if handled { self.step_table_focus.focus(window, cx); }
            return handled;
        }
        if command == RowCommand::Edit {
            let Some(kind) = action_draft::Kind::of(&item.steps[index].action) else {
                return false;
            };
            self.prior_focus = Some(ManagerFocus::StepTable);
            self.begin_action(Some(receipt.key.1), kind, window, cx);
            return true;
        }
        if command == RowCommand::EditAnnotations {
            self.prior_focus = Some(ManagerFocus::StepTable);
            self.begin_action_annotations(receipt.key.1, window, cx);
            return true;
        }

        let mut selection = self.step_selection.clone();
        match mutate_context_row(&mut self.draft, &mut selection, receipt.key, command) {
            Ok(()) => {
                self.draft.reconcile_step_instances();
                self.step_selection = selection;
                self.step_selection_epoch = Arc::new(());
                self.step_table_epoch = Arc::new(());
                self.step_reveal = if command == RowCommand::Duplicate {
                    self.inserted_step_reveal(receipt.key.0)
                } else {
                    None
                };
                self.status = None;
                self.step_table_focus.focus(window, cx);
                self.sync_step_rows(window, cx);
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
        true
    }

    pub(super) fn handle_step_table_key(
        &mut self,
        mount: &utility_mount::MountReceipt,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.live(mount, window)
            || !self.step_table_focus.is_focused(window)
            || super::super::context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        // Reordering focuses the table. Consume even repeats before clipboard
        // or parent handlers can mutate the drag source. Escape stays separate.
        if consume_drag_shortcut(&event.keystroke.key, event.keystroke.modifiers, cx.has_active_drag()) {
            return true;
        }
        if event.is_held { return false; }
        let Some(command) = row_key(&event.keystroke.key, event.keystroke.modifiers) else {
            return false;
        };
        if let RowCommand::Clipboard(command) = command {
            return self.selected.is_some_and(|macro_id| {
                self.run_step_clipboard(command, macro_id, window, cx)
            });
        }
        let (Some(macro_id), Some(step_id)) = (self.selected, self.step_selection.primary) else {
            return false;
        };
        let receipt = self.step_row_receipt((macro_id, step_id));
        self.run_row_command(&receipt, command, window, cx)
    }

    fn marker_block_current(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<StructuralBlock> {
        match self.marker_target_current(receipt, window, cx)? {
            MarkerTarget::Complete(block) => Some(block),
            MarkerTarget::Unclosed { .. } => None,
        }
    }

    fn marker_target_current(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<MarkerTarget> {
        if !self.row_host_current(receipt, window, cx)
            || !window.is_window_active()
            || self.preserves_numeric_text(cx)
            || self.pending_playback_value(cx)
            || window.has_active_prompt()
        {
            return None;
        }
        let item = self.selected()?;
        if self.draft.macros.iter().filter(|candidate| candidate.id == item.id).take(2).count() != 1 {
            return None;
        }
        let target = MarkerTarget::resolve(&item.steps, receipt.key.1)?;
        self.step_folds.project(item.id, &item.steps, false)
            .iter()
            .any(|row| item.steps[row.source_index].id == receipt.key.1)
            .then_some(target)
    }

    pub(super) fn confirm_if_unwrap(
        &mut self, intent: &IfUnwrap, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if intent.current(self.draft.revision(), &self.step_selection_epoch)
            && self.marker_block_current(&intent.row, window, cx).as_ref() == Some(&intent.block)
        {
            self.apply_marker_mutation(intent.row.key, &intent.block, BlockMarkerCommand::Unwrap, window, cx);
        }
    }

    fn apply_marker_mutation(
        &mut self, key: RowId, block: &StructuralBlock, command: BlockMarkerCommand,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.selected != Some(key.0) {
            return;
        }
        let Some(owner) = self.draft.macros.iter().position(|item| item.id == key.0) else {
            return;
        };
        let item = &self.draft.macros[owner];
        let result = match command {
            BlockMarkerCommand::Delete => delete_selected_marker_block(
                &item.steps, key.1, block, &self.step_selection,
            ),
            BlockMarkerCommand::Unwrap => mutate_exact_marker_block(&item.steps, key.1, block, command),
        };
        match result {
            Ok((steps, selected)) => {
                if let Some(index) = steps.iter().position(|step| Some(step.id) == selected) {
                    self.step_folds.expand_ancestors(item.id, &steps, index);
                }
                self.draft.macros[owner].steps = steps;
                self.draft.reconcile_step_instances();
                self.step_table_epoch = Arc::new(());
                self.step_folds.reconcile(&self.draft, &self.step_table_epoch);
                if let Some(step) = selected {
                    self.reveal_diagnostic_row((key.0, step), window, cx);
                } else {
                    self.step_selection.clear();
                    self.step_selection_epoch = Arc::new(());
                    self.step_reveal = None;
                    self.step_table_focus.focus(window, cx);
                }
                self.status = None;
                self.sync_step_rows(window, cx);
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
    }

    fn apply_marker_row_mutation(
        &mut self,
        key: RowId,
        command: RowCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut selection = self.step_selection.clone();
        match mutate_context_row(&mut self.draft, &mut selection, key, command) {
            Ok(()) => {
                self.draft.reconcile_step_instances();
                self.step_selection = selection;
                self.step_selection_epoch = Arc::new(());
                self.step_table_epoch = Arc::new(());
                self.step_folds.reconcile(&self.draft, &self.step_table_epoch);
                self.step_reveal = if command == RowCommand::Duplicate {
                    self.step_selection.primary.map(|step| RowReveal {
                        row: self.step_row_receipt((key.0, step)),
                        selection_epoch: self.step_selection_epoch.clone(),
                        search: None,
                    })
                } else {
                    None
                };
                self.status = None;
                self.step_table_focus.focus(window, cx);
                self.sync_step_rows(window, cx);
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
    }

    fn toggle_marker_fold(
        &mut self,
        block: &StructuralBlock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(macro_id) = self.selected else { return; };
        let Some(steps) = self
            .draft
            .macros
            .iter()
            .find(|item| item.id == macro_id)
            .map(|item| &item.steps)
        else {
            return;
        };
        let Some(disclosure) = self
            .step_folds
            .project(macro_id, steps, false)
            .into_iter()
            .filter_map(|row| row.block)
            .find(|disclosure| disclosure.block.opener_id == block.opener_id)
        else {
            return;
        };
        if !self.step_folds.toggle(macro_id, steps, &disclosure) {
            return;
        }
        self.finish_step_fold(window, cx);
    }

    fn finish_step_fold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(macro_id) = self.selected else { return; };
        let Some(steps) = self.draft.macros.iter().find(|item| item.id == macro_id).map(|item| &item.steps) else {
            return;
        };
        self.step_table_epoch = Arc::new(());
        if let Some(primary) = self.step_selection.primary {
            let visible = self.step_folds.visible_primary(macro_id, primary, steps);
            if visible != primary {
                self.step_selection.primary = Some(visible);
                self.step_selection_epoch = Arc::new(());
            }
        }
        self.step_reveal = None;
        self.step_table_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn duplicate_step_menu_selection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(macro_id), Some(step)) = (self.selected, self.step_selection.primary) {
            let receipt = self.step_row_receipt((macro_id, step));
            self.run_row_command(&receipt, RowCommand::Duplicate, window, cx);
        }
    }

    fn inserted_step_reveal(&mut self, macro_id: u64) -> Option<RowReveal> {
        // Only projected rows publish reveal geometry. Resolve the freshly
        // allocated primary in the committed order before issuing its receipt.
        let key = (macro_id, self.step_selection.primary?);
        let item = self.draft.macros.iter().find(|item| item.id == macro_id)?;
        expand_inserted_primary(&mut self.step_folds, &item.steps, key)?;
        Some(RowReveal {
            row: self.step_row_receipt(key),
            selection_epoch: self.step_selection_epoch.clone(),
            search: None,
        })
    }

    pub(super) fn finish_step_clipboard_edit(
        &mut self,
        macro_id: u64,
        selected: Vec<u64>,
        reveal: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.step_selection.replace(selected);
        self.step_selection_epoch = Arc::new(());
        self.step_table_epoch = Arc::new(());
        self.step_reveal = if reveal {
            self.inserted_step_reveal(macro_id)
        } else {
            None
        };
        self.step_table_focus.focus(window, cx);
        self.sync_step_rows(window, cx);
    }

    fn debug_row_subset(&self, command: RowDebug, key: RowId, cx: &App) -> Option<MkInvocationSubset> {
        let item = self.selected()?;
        if item.id != key.0 || !item.enabled || self.baseline.is_none() || self.active_run(cx).is_some() {
            return None;
        }
        let subset = command.subset(&item.steps, &self.step_selection, key.1)?;
        if !super::playback::editor_debug_subset_supported(&self.draft, key.0, &subset, self.dirty(cx)) {
            return None;
        }
        Some(subset)
    }

    #[inline(never)]
    fn step_row_context_menu(
        &self,
        row: Stateful<Div>,
        receipt: RowReceipt,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let rendered_revision = self.draft.revision().clone();
        row.context_menu(move |mut menu, window, app| {
            let popup_focus = menu.focus_handle(app);
            let admitted = owner
                .update(app, |view, cx| {
                    if !Arc::ptr_eq(&rendered_revision, view.draft.revision())
                        || view.preserves_numeric_text(cx)
                        || !view.select_step_row(&receipt, RowSelectionInput::Context, window, cx)
                    {
                        return None;
                    }
                    let index = view.admitted_selection_row(&receipt, window, cx)?;
                    view.step_selection_epoch = Arc::new(());
                    let steps = &view.selected()?.steps;
                    let selected = &view.step_selection.ids;
                    let flat = flat_step_rows(steps);
                    let recovering = ordinary_row_index(steps, &view.step_folds, receipt.key).is_none();
                    let normal = view.normal_subsets(cx);
                    let debug_items = RowDebug::MENU.map(|(command, label)| {
                        let enabled = flat && view.debug_row_subset(command, receipt.key, cx).is_some();
                        let run = match command {
                            RowDebug::ThisStep => ("Run This Step", normal.selected.clone()),
                            RowDebug::FromHere => ("Run From Here", normal.from.clone()),
                        };
                        (command, label, enabled, run)
                    });
                    Some((
                        flat, recovering,
                        RowMenuEpoch {
                            revision: view.draft.revision().clone(),
                            selection: view.step_selection_epoch.clone(),
                        },
                        command_availability(RowCommand::Edit, steps, index, selected),
                        !view.breakpoints_runtime_locked(cx),
                        if steps[index].enabled {
                            "Disable"
                        } else {
                            "Enable"
                        },
                        command_availability(RowCommand::ToggleEnabled, steps, index, selected),
                        command_availability(RowCommand::MoveUp, steps, index, selected),
                        command_availability(RowCommand::MoveDown, steps, index, selected),
                        command_availability(RowCommand::Clipboard(step_clipboard::Command::Copy), steps, index, selected),
                        view.step_clipboard.epoch.clone(),
                        debug_items,
                    ))
                })
                .ok()
                .flatten();
            let Some((flat, recovering, epoch, edit, breakpoint, toggle_label, toggle, move_up, move_down, copy_cut, clipboard_epoch, debug_items)) = admitted else {
                return menu;
            };
            for (label, command, enabled, separator_before) in [
                ("Edit", RowCommand::Edit, edit, false),
                (
                    "Toggle Breakpoint",
                    RowCommand::ToggleBreakpoint,
                    breakpoint,
                    true,
                ),
                ("Insert Above", RowCommand::InsertAbove, true, false),
                ("Insert Below", RowCommand::InsertBelow, true, false),
                ("Duplicate", RowCommand::Duplicate, true, false),
                (toggle_label, RowCommand::ToggleEnabled, toggle, false),
                ("Move Up", RowCommand::MoveUp, move_up, false),
                ("Move Down", RowCommand::MoveDown, move_down, false),
                ("Delete", RowCommand::Delete, true, false),
                ("Copy", RowCommand::Clipboard(step_clipboard::Command::Copy), copy_cut, true),
                ("Cut", RowCommand::Clipboard(step_clipboard::Command::Cut), copy_cut, false),
                ("Paste", RowCommand::Clipboard(step_clipboard::Command::Paste), true, false),
                ("Edit annotations", RowCommand::EditAnnotations, true, false),
            ] {
                if separator_before {
                    menu = menu.separator();
                }
                let epoch = epoch.clone();
                let owner = owner.clone();
                let receipt = receipt.clone();
                let clipboard_epoch = clipboard_epoch.clone();
                let popup_focus = popup_focus.clone();
                let debug_epoch = epoch.clone();
                let debug_owner = owner.clone();
                let debug_receipt = receipt.clone();
                let debug_popup_focus = popup_focus.clone();
                let enabled = enabled && (!recovering || matches!(command, RowCommand::Edit | RowCommand::EditAnnotations));
                menu = menu.item(PopupMenuItem::new(label).disabled(!enabled).on_click(
                    move |_, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            window.is_window_active()
                                && epoch.current(view.draft.revision(), &view.step_selection_epoch)
                                && (view.step_table_focus.is_focused(window)
                                    || popup_focus.contains_focused(window, cx))
                                && (!matches!(command, RowCommand::Clipboard(_))
                                    || Arc::ptr_eq(&clipboard_epoch, &view.step_clipboard.epoch))
                                && view.run_row_command(&receipt, command, window, cx)
                        });
                    },
                ));
                if flat && label == "Edit" {
                    for (debug_command, title, debug_enabled, (run_title, run)) in &debug_items {
                        for debug in [false, true] {
                            let owner = debug_owner.clone();
                            let receipt = debug_receipt.clone();
                            let popup_focus = debug_popup_focus.clone();
                            let epoch = debug_epoch.clone();
                            let debug_command = *debug_command;
                            let run = run.clone();
                            let (title, enabled) = if debug { (*title, *debug_enabled) } else { (*run_title, run.is_some()) };
                            menu = menu.item(PopupMenuItem::new(title).disabled(!enabled).on_click(
                                move |_, window, app| {
                                    let _ = owner.update(app, |view, cx| {
                                        if !enabled || !window.is_window_active()
                                            || !(view.step_table_focus.is_focused(window)
                                                || popup_focus.contains_focused(window, cx))
                                            || !epoch.current(view.draft.revision(), &view.step_selection_epoch)
                                            || view.admitted_row(&receipt, window, cx).is_none()
                                        {
                                            return;
                                        }
                                        if debug {
                                            if let Some(subset) = view.debug_row_subset(debug_command, receipt.key, cx) {
                                                view.start_debug_run_subset(subset, window, cx);
                                            }
                                        } else if let Some(subset) = &run {
                                            view.start_normal_subset(subset.clone(), window, cx);
                                        }
                                    });
                                },
                            ));
                        }
                    }
                }
            }
            menu
        })
        .into_any_element()
    }

    #[inline(never)]
    fn step_cell(
        &self,
        id: &'static str,
        column: StepColumn,
        value: String,
        step: &MkStep,
        locked: bool,
        receipt: &RowReceipt,
        selection: CellSelection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let single_line = matches!(id, "step-action" | "step-detail");
        let tooltip = caption_tooltip(column, &value, &step.metadata.comment);
        let cell = column
            .size_cell(div().id(id))
            .overflow_hidden()
            .when_some(tooltip, |cell, text| {
                cell.tooltip(move |_, cx| step_tooltip(text.clone(), cx))
            })
            .child(
                Label::new(value)
                    .id("value")
                    .when(single_line, |label| label.w_full().min_w_0().truncate()),
            );
        let cell = self.editable_caption(cell, column, step, locked, receipt, cx);
        Self::finish_step_cell(cell, receipt, selection, cx)
    }

    fn step_status_cell(
        status: Option<playback::StepStatusPresentation>,
        receipt: &RowReceipt,
        selection: CellSelection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut cell = StepColumn::Status.size_cell(div().id("step-status")).overflow_hidden();
        if let Some(status) = status {
            use super::playback::StepStatusTone;
            let palette = appearance::current(cx).palette;
            let color = match status.tone {
                StepStatusTone::Pending | StepStatusTone::Skipped | StepStatusTone::Stopped => cx.theme().muted_foreground,
                StepStatusTone::Running | StepStatusTone::Breakpoint => appearance::to_hsla(palette.warning),
                StepStatusTone::Success => appearance::to_hsla(palette.success),
                StepStatusTone::Failed => appearance::to_hsla(palette.error),
            };
            let tooltip: SharedString = status.tooltip.into();
            cell = cell.role(Role::Group).aria_label(status.label)
                .tooltip(move |_, cx| step_tooltip(tooltip.clone(), cx))
                .child(Label::new(status.glyph).id("value").text_size(px(13.)).text_color(color));
        }
        Self::finish_step_cell(cell, receipt, selection, cx)
    }

    fn editable_caption(
        &self,
        cell: Stateful<Div>,
        column: StepColumn,
        step: &MkStep,
        locked: bool,
        receipt: &RowReceipt,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if locked || !matches!(column, StepColumn::Action | StepColumn::Detail) {
            return cell;
        }
        let marker = step.action.is_block_marker();
        let receipt = receipt.clone();
        let revision = self.draft.revision().clone();
        cell.on_click(cx.listener(move |view, event: &gpui::ClickEvent, window, cx| {
            if !edits_caption(column, event.click_count(), locked)
                || !Arc::ptr_eq(&revision, view.draft.revision())
                || view.field_host != window.window_handle().window_id()
                || cx.has_active_drag()
                || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            {
                return;
            }
            if !marker {
                view.run_row_command(&receipt, RowCommand::Edit, window, cx);
            } else if let Some(target) = view.marker_target_current(&receipt, window, cx) {
                let (id, kind) = target.edit();
                view.prior_focus = Some(ManagerFocus::StepTable);
                view.begin_action(Some(id), kind, window, cx);
            }
        }))
    }

    fn finish_step_cell(
        cell: Stateful<Div>,
        receipt: &RowReceipt,
        selection: CellSelection,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let left = receipt.clone();
        let right = receipt.clone();
        match selection {
            CellSelection::Disabled => cell.into_any_element(),
            CellSelection::Ordinary => cell.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    view.select_step_row(&left, RowSelectionInput::Click(event.modifiers), window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |view, _, window, cx| {
                    view.select_step_row(&right, RowSelectionInput::Context, window, cx);
                }),
            )
            .into_any_element(),
        }
    }

    fn structured_action_cell(
        &self,
        receipt: &RowReceipt,
        action: &str,
        step: &MkStep,
        projection: step_folding::Row,
        diagnostic: Option<AnyElement>,
        selection: CellSelection,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = SharedString::from(action.to_owned());
        let tooltip = title.clone();
        let marker = matches!(step.action.block_marker(),
            Some(multi_launcher::mkmacro::MkBlockMarker::Else | multi_launcher::mkmacro::MkBlockMarker::Close(_)));
        let content_has_disclosure = projection.block.is_some();
        let mut content = div().flex().items_center().gap(px(2.));
        if let Some(disclosure) = projection.block {
            let target = format!("fold/{}/{}", receipt.key.0, receipt.key.1);
            let receipt = receipt.clone();
            let (glyph, label) = if disclosure.collapsed {
                ("▶", "Expand block")
            } else {
                ("▼", "Collapse block")
            };
            content = content.child(
                self.jump.button(Button::new(format!("mkmacro-step-fold-{}-{}", receipt.key.0, receipt.key.1))
                    .small()
                    .w(px(19.))
                    .h(px(22.))
                    .px(px(0.))
                    .flex_shrink_0()
                    .label(glyph)
                    .accessibility_label(label)
                    .tab_stop(!locked)
                    .disabled(locked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !receipt.matches(view.selected, &view.step_table_epoch, &view.mount)
                            || !view.live(&receipt.mount, window)
                            || !view.authoring_unblocked(cx)
                            || window.has_active_dialog(cx)
                            || window.has_active_prompt()
                        {
                            return;
                        }
                        let Some(item) = view.draft.macros.iter().find(|item| item.id == receipt.key.0) else {
                            return;
                        };
                        if view.step_folds.toggle(item.id, &item.steps, &disclosure) {
                            view.finish_step_fold(window, cx);
                        }
                    })), target, label, !locked, cx),
            );
        }
        let shares_disclosure_and_badge = content_has_disclosure && diagnostic.is_some();
        let caption_min = if shares_disclosure_and_badge { 8. } else { 18. };
        let cell = StepColumn::Action
            .size_cell(div().id("step-action"))
            .overflow_hidden()
            .tooltip(move |_, cx| step_tooltip(tooltip.clone(), cx))
            .child(content.child(self.editable_caption(
                div().id(("mkmacro-action-caption", step.id))
                    .flex()
                    .flex_1()
                    .min_w(px(caption_min))
                    // Give the caption room before the badge takes its preferred width.
                    // The badge already paints its compact marker when its label no longer fits.
                    .when(diagnostic.is_some(), |caption| {
                        caption.flex_basis(px(44.)).flex_shrink(0.2)
                    })
                    .child(div().w(px((projection.depth.min(7) * 4) as f32)))
                    .child(
                        Label::new(title)
                            .id("value")
                            .flex_1()
                            .min_w(px(caption_min))
                            .truncate()
                            .when(marker, |label| label.font_weight(FontWeight::SEMIBOLD)),
                    ),
                StepColumn::Action, step, locked, receipt, cx,
            )).children(diagnostic));
        Self::finish_step_cell(cell, receipt, selection, cx)
    }

    #[inline(never)]
    pub(super) fn step_row(
        &self,
        owner: u64,
        step: &MkStep,
        projection: step_folding::Row,
        action: &str,
        detail: String,
        status: Option<playback::StepStatusPresentation>,
        diagnostic: Option<AnyElement>,
        locked: bool,
        flat: bool,
        breakpoints_locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (owner, step.id);
        let receipt = self.step_row_receipt(key);
        let commands = !locked && !step.action.is_block_marker() && !self.preserves_numeric_text(cx);
        let selectable = !locked && !self.preserves_numeric_text(cx);
        let selection = if selectable {
            CellSelection::Ordinary
        } else {
            CellSelection::Disabled
        };
        let number = self.step_drag_handle(&receipt, projection.source_index + 1, selection,
            !locked && !self.preserves_numeric_text(cx), cx);
        let number = self.jump.target(number, format!("step/{owner}/{}", step.id), "Step",
            TargetKind::Action, selectable.then(|| self.step_table_focus.clone()), cx);
        let striped = projection.visible_index % 2 == 0;
        let action = if flat && diagnostic.is_none() {
            self.step_cell(
                "step-action",
                StepColumn::Action,
                action.into(),
                step,
                locked,
                &receipt,
                selection,
                cx,
            )
        } else {
            self.structured_action_cell(
                &receipt, action, step, projection, diagnostic, selection, locked, cx,
            )
        };
        let detail = self.step_cell(
            "step-detail",
            StepColumn::Detail,
            detail,
            step,
            locked,
            &receipt,
            selection,
            cx,
        );
        let status = Self::step_status_cell(status, &receipt, selection, cx);
        let palette = appearance::current(cx).palette;
        let selected = selected_step_row(&self.step_selection, step.id);
        let base_fill = if striped {
            palette.panel_surface
        } else {
            palette.window_surface
        };
        let mut row = div()
            .id(("mkmacro-step-row", step.id))
            .bg(appearance::to_hsla(base_fill))
            .when(!selected && commands, |row| {
                let hover = appearance::to_hsla(palette.control_hover_fill);
                row.hover(move |row| row.bg(hover))
            })
            .when(selected, |row| {
                row.bg(appearance::to_hsla(palette.selection_fill))
            })
            .flex()
            .flex_1()
            .min_w(px(0.))
            .items_center()
            .gap(px(StepColumn::GAP))
            .child(self.breakpoint_cell(&receipt, step.breakpoint, locked, breakpoints_locked, cx))
            .child(number)
            .child(
                StepColumn::Enabled
                    .size_cell(div())
                    .child(self.step_enabled(key, step, locked, cx)),
            )
            .child(action)
            .child(detail);
        if let Some(fields) = self.step_rows.get(&key) {
            for (index, (title, column)) in [
                ("Step repeat", StepColumn::Repeat),
                ("Step delay after (ms)", StepColumn::Delay),
            ]
            .into_iter()
            .enumerate()
            {
                let field = fields.fields[index].clone();
                let current = field.entity_id();
                let mount = self.mount.clone();
                row = row.child(
                    column
                        .size_cell(div().id(("mkmacro-row-number", index as u64)))
                        .overflow_hidden()
                        .capture_any_mouse_down(cx.listener(
                            move |view, event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left
                                    && view.live(&mount, window)
                                    && view.authoring_unblocked(cx)
                                    && view.selected == Some(key.0)
                                    && let Some(row) = view.step_rows.get(&key)
                                    && row.fields[index].entity_id() == current
                                {
                                    row.fields[index].focus_handle(cx).focus(window, cx);
                                }
                            },
                        ))
                        .child(Input::new(&field).aria_label(title).disabled(locked)),
                );
            }
        }
        let mut row = row.child(status);
        row = self.step_drop_indicator(row, step.id, cx);
        if let Some(reveal) = &self.step_reveal
            && reveal.row.key == key
            && reveal
                .row
                .matches(self.selected, &self.step_table_epoch, &self.mount)
            && Arc::ptr_eq(&reveal.selection_epoch, &self.step_selection_epoch)
        {
            let view = cx.weak_entity();
            let scroll = self.step_body_scroll.clone();
            let epoch = reveal.selection_epoch.clone();
            row = row.relative().child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, app| {
                        let viewport = scroll.bounds();
                        let offset = scroll.offset();
                        window.defer(app, move |window, app| {
                            let _ = view.update(app, |view, cx| {
                                let Some(reveal) = &view.step_reveal else {
                                    return;
                                };
                                if !Arc::ptr_eq(&epoch, &reveal.selection_epoch) {
                                    return;
                                }
                                let current = Arc::ptr_eq(&epoch, &view.step_selection_epoch)
                                    && view.step_selection.primary == Some(key.1)
                                    && reveal.row.matches(
                                        view.selected,
                                        &view.step_table_epoch,
                                        &view.mount,
                                    )
                                    && view.live(&reveal.row.mount, window)
                                    && view.authoring_unblocked(cx)
                                    && match reveal.search.as_ref() {
                                        Some(issued) => view.find.reveal.as_ref()
                                            .is_some_and(|current| Arc::ptr_eq(current, issued)),
                                        None => view.step_table_focus.is_focused(window),
                                    };
                                view.step_reveal = None;
                                if !current
                                    || scroll.offset() != offset
                                    || scroll.bounds() != viewport
                                {
                                    return;
                                }
                                let y = reveal_vertical(
                                    bounds,
                                    viewport,
                                    offset.y,
                                    scroll.max_offset().y,
                                );
                                if y != offset.y {
                                    scroll.set_offset(point(offset.x, y));
                                    cx.notify();
                                }
                            });
                        });
                    },
                )
                .absolute()
                .inset_0(),
            );
        }
        if commands {
            self.step_row_context_menu(row, receipt, cx)
        } else if !locked && matches!(
            step.action,
            MkAction::If(_) | MkAction::Else | MkAction::EndIf
                | MkAction::RepeatStart { .. } | MkAction::RepeatEnd | MkAction::WhileStart { .. } | MkAction::WhileEnd
        ) {
            marker_menu::attach(row, receipt, cx)
        } else {
            row.into_any_element()
        }
    }

    pub(super) fn sync_step_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected().map(|item| {
            (
                item.id,
                item.steps.iter().map(|step| step.id).collect::<Vec<_>>(),
                item.steps
                    .iter()
                    .map(|step| (step.id, Common::read(step)))
                    .collect::<std::collections::BTreeMap<_, _>>(),
            )
        });
        let Some((macro_id, order, steps)) = selected else {
            if !self.step_selection.ids.is_empty() {
                self.step_selection.clear();
                self.step_selection_epoch = Arc::new(());
            }
            self.step_rows.clear();
            return;
        };
        if self
            .step_selection
            .ids
            .iter()
            .copied()
            .chain(self.step_selection.anchor)
            .chain(self.step_selection.primary)
            .any(|id| !steps.contains_key(&id))
        {
            self.step_selection.reconcile(&order);
            self.step_selection_epoch = Arc::new(());
        }
        self.step_rows
            .retain(|&(owner, step), _| owner == macro_id && steps.contains_key(&step));
        for (step_id, common) in steps {
            let key = (macro_id, step_id);
            if let Some(row) = self.step_rows.get_mut(&key) {
                if row.canonical != common {
                    row.canonical = common;
                    row.invalid_edits = [false; 2];
                    for (field, value) in row
                        .fields
                        .iter()
                        .zip([u64::from(common.repeat), common.delay])
                    {
                        field.update(cx, |field, cx| {
                            field.set_value(value.to_string(), window, cx)
                        });
                    }
                }
            } else {
                let fields = [u64::from(common.repeat), common.delay].map(|value| {
                    cx.new(|cx| InputState::new(window, cx).default_value(value.to_string()))
                });
                self.step_rows
                    .insert(key, Self::attach_step_row(key, fields, common, cx));
            }
        }
    }

    pub(super) fn attach_step_row(
        key: RowId,
        fields: [Entity<InputState>; 2],
        canonical: Common,
        cx: &mut Context<Self>,
    ) -> Row {
        let subscriptions = std::array::from_fn(|index| {
            cx.observe(&fields[index], move |view, field, cx| {
                if !view.authoring_unblocked(cx)
                    || view.selected != Some(key.0)
                    || !view.mount.is_current()
                    || !view
                        .step_rows
                        .get(&key)
                        .is_some_and(|row| row.fields[index].entity_id() == field.entity_id())
                {
                    return;
                }
                let input = field.read(cx).value();
                let Some(current) = view.selected().and_then(|item| {
                    item.steps.iter().find(|step| step.id == key.1)
                }).map(Common::read) else {
                    return;
                };
                let value = match current.authoring_value(index, input.as_str()) {
                    Ok(value) => value,
                    Err(error) => {
                        if let Some(row) = view.step_rows.get_mut(&key) {
                            row.invalid_edits[index] =
                                invalid_edit(index, input.as_str(), row.canonical);
                        }
                        view.status = Some(error.into());
                        cx.notify();
                        return;
                    }
                };
                let updated = if index == 0 {
                    Common { repeat: value as u32, ..current }
                } else {
                    Common { delay: value, ..current }
                };
                if updated != current
                    && let Some(step) = exact_step(&mut view.draft, view.selected, key)
                {
                    updated.apply(step);
                }
                if let Some(row) = view.step_rows.get_mut(&key) {
                    row.canonical = updated;
                    row.invalid_edits[index] = false;
                }
                if view.authoring_rows_valid(cx)
                    && matches!(
                        view.status.as_deref(),
                        Some(
                            "Repeat must be from 1 to 1000000."
                                | "Delay after must be from 0 to 86400000 milliseconds."
                        )
                    )
                {
                    view.status = None;
                }
                cx.notify();
            })
        });
        let invalid_edits = std::array::from_fn(|index| {
            invalid_edit(index, fields[index].read(cx).value().as_str(), canonical)
        });
        Row {
            fields,
            canonical,
            invalid_edits,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn has_pending_numeric_text(&self) -> bool {
        self.step_rows.iter().any(|(&(owner, _), row)| {
            Some(owner) == self.selected && row.invalid_edits.iter().any(|edited| *edited)
        })
    }

    pub(super) fn preserves_numeric_text(&self, cx: &App) -> bool {
        self.signature_editor.invalid(cx) || self.has_pending_numeric_text()
            || self.step_rows.iter().any(|(&(owner, _), row)| {
                Some(owner) == self.selected
                    && row.fields.iter().enumerate().any(|(index, field)| {
                        invalid_edit(index, field.read(cx).value().as_str(), row.canonical)
                    })
            })
    }

    pub(super) fn rows_valid(&self, cx: &App) -> bool {
        self.validate_rows(cx, false)
    }

    pub(super) fn authoring_rows_valid(&self, cx: &App) -> bool {
        self.validate_rows(cx, true)
    }

    fn validate_rows(&self, cx: &App, preserve_stored: bool) -> bool {
        self.step_rows
            .iter()
            .filter(|((owner, _), _)| Some(*owner) == self.selected)
            .all(|(_, row)| {
                Common::parse_for_authoring(
                    preserve_stored.then_some(row.canonical),
                    row.fields[0].read(cx).value().as_str(),
                    row.fields[1].read(cx).value().as_str(),
                )
                .is_ok()
            })
    }

    pub(super) fn manager_inputs(&self) -> Vec<Entity<InputState>> {
        self.fields
            .iter()
            .chain(self.step_rows.values().flat_map(|row| row.fields.iter()))
            .cloned()
            .collect()
    }

    pub(super) fn adopt_row_inputs(
        &mut self,
        mut fields: impl Iterator<Item = Entity<InputState>>,
        cx: &mut Context<Self>,
    ) {
        for field in &mut self.fields {
            if let Some(next) = fields.next() {
                *field = next;
            }
        }
        for (&key, row) in &mut self.step_rows {
            if let (Some(repeat), Some(delay)) = (fields.next(), fields.next()) {
                *row = Self::attach_step_row(key, [repeat, delay], row.canonical, cx);
            }
        }
    }

    #[inline(never)]
    pub(super) fn step_enabled(
        &self,
        key: RowId,
        step: &MkStep,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let receipt = self.step_row_receipt(key);
        let enabled = step.enabled;
        let eligible = step.action.can_be_disabled();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(enabled)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.border)
            .when(enabled, |indicator| {
                indicator
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
            })
            .flex()
            .text_size(px(12.))
            .line_height(px(14.))
            .items_center()
            .justify_center()
            .child(if enabled { "✓" } else { "" });
        Checkbox::new("mkmacro-step-enabled")
            .checked(enabled)
            .disabled(locked || !eligible)
            .accessibility_label("Step enabled")
            .child(indicator)
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if receipt.matches(view.selected, &view.step_table_epoch, &view.mount)
                        && view.live(&receipt.mount, window)
                        && view.authoring_unblocked(cx)
                        && !window.has_active_dialog(cx)
                        && let Some(step) = exact_step(&mut view.draft, view.selected, key)
                        && step.action.can_be_disabled()
                        && step.enabled == enabled
                        && step.enabled != (state == CheckboxState::Checked)
                    {
                        step.enabled = state == CheckboxState::Checked;
                        view.step_table_epoch = Arc::new(());
                        cx.notify();
                    }
                });
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Common, MkAction, MkDelayPayload, MkMacroDocument, MkStep, add_macro, exact_step};

    #[::core::prelude::v1::test]
    fn mkmacro_delete_marker_respects_complete_multi_selection_and_fallback() {
        use super::{Selection, block_for_exact_marker, delete_selected_marker_block};
        use multi_launcher::mkmacro::MkCondition;

        let steps = vec![
            row(1),
            MkStep { action: MkAction::If(MkCondition::All { conditions: vec![] }), ..row(2) },
            row(3), MkStep { action: MkAction::Else, ..row(4) }, row(5),
            MkStep { action: MkAction::EndIf, ..row(6) },
            MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(7) }, row(8),
            MkStep { action: MkAction::RepeatEnd, ..row(9) }, row(10), row(11),
        ];
        let block = block_for_exact_marker(&steps, 4).unwrap();
        let mut selection = Selection::default();
        selection.replace([4, 7, 10]);
        let (remaining, primary) = delete_selected_marker_block(&steps, 4, &block, &selection).unwrap();
        assert_eq!(remaining, [steps[0].clone(), steps[10].clone()]);
        assert_eq!(primary, Some(11));

        selection.replace([7, 10]);
        assert!(delete_selected_marker_block(&steps, 4, &block, &selection).is_err());
        selection.replace([4, 999]);
        assert!(delete_selected_marker_block(&steps, 4, &block, &selection).is_err());
        let mut changed = steps.clone();
        changed[3].action = MkAction::EndIf;
        selection.replace([4]);
        assert!(delete_selected_marker_block(&changed, 4, &block, &selection).is_err());
        assert_eq!(steps.len(), 11);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_malformed_structure_allows_only_identifiable_visible_ordinary_edit_rows() {
        use super::{editable_ordinary_row_index, ordinary_row_index, selection_row_index, step_folding::Folds};
        use multi_launcher::mkmacro::MkCondition;

        let mut steps = vec![
            row(1),
            MkStep { action: MkAction::If(MkCondition::All { conditions: vec![] }), ..row(2) },
            row(3), MkStep { action: MkAction::EndIf, ..row(4) },
            MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(5) }, row(6),
        ];
        let mut folds = Folds::default();
        assert_eq!(ordinary_row_index(&steps, &folds, (1, 1)), None);
        assert_eq!(editable_ordinary_row_index(&steps, &folds, (1, 1)), Some(0));
        assert_eq!(selection_row_index(&steps, &folds, (1, 6)), Some(5));
        assert_eq!(editable_ordinary_row_index(&steps, &folds, (1, 5)), None);
        let disclosure = folds.project(1, &steps, false).remove(1).block.unwrap();
        assert!(folds.toggle(1, &steps, &disclosure));
        assert_eq!(editable_ordinary_row_index(&steps, &folds, (1, 3)), None);
        assert_eq!(editable_ordinary_row_index(&steps, &folds, (1, 6)), Some(5));
        steps[5].id = 1;
        assert_eq!(editable_ordinary_row_index(&steps, &folds, (1, 1)), None);
        steps[5].id = 0;
        assert_eq!(editable_ordinary_row_index(&steps, &folds, (1, 1)), None);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_step_caption_double_click_only_edits_unlocked_action_and_detail() {
        use super::{StepColumn, edits_caption};
        for column in StepColumn::ALL {
            assert_eq!(edits_caption(column, 2, false), matches!(column, StepColumn::Action | StepColumn::Detail));
            assert!(!edits_caption(column, 1, false));
            assert!(!edits_caption(column, 3, false));
            assert!(!edits_caption(column, 2, true));
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_detail_hover_preserves_full_comment_without_changing_other_cells() {
        use super::{StepColumn, caption_tooltip};
        let comment = "line one\n  line two Ω ";
        assert_eq!(caption_tooltip(StepColumn::Detail, "≡ · Wait", comment).as_deref(), Some("≡ · Wait\nline one\n  line two Ω "));
        assert_eq!(caption_tooltip(StepColumn::Detail, "Wait", "").as_deref(), Some("Wait"));
        assert_eq!(caption_tooltip(StepColumn::Action, "Delay", comment).as_deref(), Some("Delay"));
        assert_eq!(caption_tooltip(StepColumn::Status, "Pending", comment), None);
    }

    #[test]
    fn mkmacro_step_table_preserves_compact_width_with_edit_and_grip() {
        assert_eq!(super::StepColumn::table_minimum(), 424.);
    }

    #[test]
    fn mkmacro_step_table_default_allows_nested_caption_warning_and_delay_details() {
        use super::{MACRO_LIST_SHARE, PANE_GAP, StepColumn as Column};
        // 920px attached shell, 9px insets and the closed 30px Outline rail.
        let body = 920.0_f32 - 18.;
        let list = (body * MACRO_LIST_SHARE).ceil();
        assert!(list >= 182.); // New Macro and New Folder on the same line.
        let table = body - list - 30. - 2. * PANE_GAP;
        let unit = (table - Column::table_minimum())
            / (Column::ACTION_GROW + Column::DETAIL_GROW + Column::STATUS_GROW);
        let action = (Column::Action.minimum() + unit * Column::ACTION_GROW).min(Column::ACTION_CAP);
        let detail = Column::Detail.minimum() + unit * Column::DETAIL_GROW;
        // One level of indentation, Delay, the inner gap and the full Warning button.
        assert!(action.floor() >= 4. + 44. + 2. + 52.);
        assert!(detail.floor() >= 202.);
    }

    #[test]
    fn unclosed_openers_have_edit_targets_without_structural_authority() {
        use super::{MarkerTarget, action_draft::Kind, block_for_exact_marker, unclosed_opener};
        use multi_launcher::mkmacro::MkCondition;
        let condition = || MkCondition::All { conditions: vec![] };
        for (action, closer, expected) in [
            (MkAction::If(condition()), MkAction::EndIf, Kind::If),
            (MkAction::WhileStart { condition: condition() }, MkAction::WhileEnd, Kind::While),
            (MkAction::RepeatStart { count: 2 }, MkAction::RepeatEnd, Kind::Repeat),
        ] {
            let mut steps = vec![row(41), row(42)];
            steps[0].action = action;
            let target = MarkerTarget::resolve(&steps, 41).unwrap();
            assert_eq!(target.edit(), (41, expected));
            assert!(block_for_exact_marker(&steps, 41).is_none());
            assert!(MarkerTarget::resolve(&steps, 42).is_none());
            steps[1].id = 41;
            assert!(MarkerTarget::resolve(&steps, 41).is_none());
            steps[1].id = 0;
            assert!(MarkerTarget::resolve(&steps, 41).is_none());
            steps[1].id = 42;
            steps[1].action = closer;
            assert!(unclosed_opener(&steps, 41).is_none());
            assert_ne!(MarkerTarget::resolve(&steps, 41), Some(target));
            assert_eq!(MarkerTarget::resolve(&steps, 42).unwrap().edit(), (41, expected));
            assert!(MarkerTarget::resolve(&steps[1..], 42).is_none());
        }
        let mut orphan = row(42);
        orphan.action = MkAction::Else;
        assert!(MarkerTarget::resolve(&[orphan], 42).is_none());
    }

    #[test]
    fn mkmacro_while_marker_lifecycle_is_exact_with_nested_repeat_witness() {
        use super::{BlockMarkerCommand, block_for_exact_marker, mutate_exact_marker_block};
        use multi_launcher::mkmacro::MkCondition;
        let marker = |id, action| {
            let mut step = row(id);
            step.action = action;
            step
        };
        let steps = vec![
            row(71),
            marker(4, MkAction::WhileStart { condition: MkCondition::All { conditions: vec![] } }),
            marker(22, MkAction::RepeatStart { count: 2 }),
            row(12),
            marker(23, MkAction::RepeatEnd),
            marker(5, MkAction::WhileEnd),
            row(91),
        ];
        let issued = block_for_exact_marker(&steps, 5).unwrap();
        assert_eq!(block_for_exact_marker(&steps, 4), Some(issued.clone()));
        let (unwrapped, selected) = mutate_exact_marker_block(&steps, 5, &issued, BlockMarkerCommand::Unwrap).unwrap();
        assert_eq!(selected, Some(22));
        assert_eq!(unwrapped, [&steps[..1], &steps[2..5], &steps[6..]].concat());
        let (deleted, selected) = mutate_exact_marker_block(&steps, 4, &issued, BlockMarkerCommand::Delete).unwrap();
        assert_eq!(selected, Some(91));
        assert_eq!(deleted, [steps[0].clone(), steps[6].clone()]);
        assert!(mutate_exact_marker_block(&steps, 23, &issued, BlockMarkerCommand::Delete).is_err());
        assert!(block_for_exact_marker(&steps[..5], 4).is_none());
    }

    #[test]
    fn mkmacro_repeat_marker_lifecycle_checked_nested_selection() {
        use super::{BlockMarkerCommand, mutate_exact_marker_block, block_for_exact_marker};

        let marker = |id, action| MkStep { action, ..row(id) };
        let steps = [
            row(11),
            marker(12, MkAction::RepeatStart { count: 2 }),
            marker(13, MkAction::RepeatStart { count: 3 }),
            row(14),
            marker(15, MkAction::RepeatEnd),
            marker(16, MkAction::RepeatEnd),
            row(17),
        ];
        let inner = block_for_exact_marker(&steps, 15).unwrap();
        assert_eq!(block_for_exact_marker(&steps, 13), Some(inner.clone()));
        assert_eq!((inner.opener_id, inner.closer_id), (13, 15));

        let (unwrapped, primary) =
            mutate_exact_marker_block(&steps, 15, &inner, BlockMarkerCommand::Unwrap).unwrap();
        assert_eq!(unwrapped, [&steps[..2], &steps[3..4], &steps[5..]].concat());
        assert_eq!(primary, Some(14));
        assert!(block_for_exact_marker(&unwrapped, 12).is_some());

        let (deleted, primary) =
            mutate_exact_marker_block(&steps, 13, &inner, BlockMarkerCommand::Delete).unwrap();
        assert_eq!(deleted, [&steps[..2], &steps[5..]].concat());
        assert_eq!(primary, Some(16));

        let (deleted_outer, primary) = mutate_exact_marker_block(
            &steps,
            16,
            &block_for_exact_marker(&steps, 12).unwrap(),
            BlockMarkerCommand::Delete,
        ).unwrap();
        assert_eq!(deleted_outer, [steps[0].clone(), steps[6].clone()]);
        assert_eq!(primary, Some(17));

        assert!(mutate_exact_marker_block(&steps, 16, &inner, BlockMarkerCommand::Delete).is_err());
        assert!(block_for_exact_marker(&steps[..4], 13).is_none());
        let mut duplicate = steps.to_vec();
        duplicate[6].id = 15;
        assert!(block_for_exact_marker(&duplicate, 15).is_none());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_if_markers_share_exact_opener_and_unwrap_preserves_branch_order() {
        use super::{
            Arc, BlockMarkerCommand, IfUnwrap, MkAction, RowReceipt, block_for_exact_marker,
            mutate_exact_marker_block, utility_mount::MountOwner,
        };
        use multi_launcher::mkmacro::MkCondition;

        let mut steps = (1..=7).map(row).collect::<Vec<_>>();
        steps[1].action = MkAction::If(MkCondition::All { conditions: Vec::new() });
        steps[3].action = MkAction::Else;
        steps[5].action = MkAction::EndIf;
        let block = block_for_exact_marker(&steps, 4).unwrap();
        assert_eq!(block.opener_id, 2);
        assert_eq!(block_for_exact_marker(&steps, 2), Some(block.clone()));
        assert_eq!(block_for_exact_marker(&steps, 6), Some(block.clone()));
        assert!(block_for_exact_marker(&steps, 3).is_none());

        let (unwrapped, selected) =
            mutate_exact_marker_block(&steps, 6, &block, BlockMarkerCommand::Unwrap).unwrap();
        assert_eq!(unwrapped, [steps[0].clone(), steps[2].clone(), steps[4].clone(), steps[6].clone()]);
        assert_eq!(selected, Some(3));
        let (deleted, selected) =
            mutate_exact_marker_block(&steps, 4, &block, BlockMarkerCommand::Delete).unwrap();
        assert_eq!(deleted, [steps[0].clone(), steps[6].clone()]);
        assert_eq!(selected, Some(7));

        let mount = MountOwner::default().attach();
        let revision = Arc::new(());
        let selection = Arc::new(());
        let intent = IfUnwrap {
            row: RowReceipt { key: (1, 4), epoch: Arc::new(()), mount },
            block,
            revision: revision.clone(),
            selection: selection.clone(),
        };
        assert!(intent.current(&revision, &selection));
        assert!(!intent.current(&revision, &Arc::new(())));
        assert!(!intent.current(&Arc::new(()), &selection));

        steps.remove(3);
        let plain = block_for_exact_marker(&steps, 6).unwrap();
        assert!(plain.else_marker.is_none());
        assert!(mutate_exact_marker_block(&steps, 6, &intent.block, BlockMarkerCommand::Unwrap).is_err());
        assert!(mutate_exact_marker_block(&steps, 6, &plain, BlockMarkerCommand::Unwrap).is_ok());
    }

    #[test]
    fn mkmacro_if_marker_menu_matches_stock_order_and_lock_states() {
        use super::{MkBlockKind, marker_menu_entries};

        let entries = marker_menu_entries(MkBlockKind::If, false, true);
        let mut labels = Vec::new();
        for entry in &entries {
            if entry.separator_before {
                labels.push("");
            }
            labels.push(entry.label);
        }
        assert_eq!(
            labels,
            [
                "Edit Condition",
                "Run From Here",
                "Debug From Here",
                "",
                "Toggle Breakpoint",
                "Insert Above",
                "Insert Below",
                "",
                "Delete Block",
                "Unwrap Block",
                "",
                "Copy",
                "Cut",
                "Paste",
                "Edit annotations",
                "Duplicate",
                "Expand / collapse block",
            ]
        );
        let locked = marker_menu_entries(MkBlockKind::If, true, false);
        assert!(!locked[3].enabled, "breakpoints lock during active playback");
        assert!(!locked[8].enabled && !locked[9].enabled && !locked[12].enabled);
        assert!(locked[10].enabled, "Paste remains available and reports empty/stale input");
    }

    #[test]
    fn mkmacro_folded_primary_renders_highlight_without_expanding_selection() {
        use super::{Selection, selected_step_row};

        let mut selection = Selection::default();
        selection.replace([3]);
        selection.primary = Some(1);

        assert!(selected_step_row(&selection, 1));
        assert!(selected_step_row(&selection, 3));
        assert!(!selected_step_row(&selection, 2));
        assert_eq!(selection.ids, [3].into());
    }

    #[test]
    fn mkmacro_duplicate_from_else_clones_complete_if_and_selects_copies() {
        use super::{RowCommand, Selection, mutate_rows};
        use multi_launcher::mkmacro::MkCondition;

        let marker = |id, action| MkStep { action, ..row(id) };
        let steps_before = vec![
            row(1),
            marker(2, MkAction::If(MkCondition::All { conditions: vec![] })),
            row(3),
            marker(4, MkAction::Else),
            row(5),
            marker(6, MkAction::EndIf),
            row(7),
        ];
        let mut steps = steps_before.clone();
        let mut selection = Selection::default();
        selection.replace([4]);

        mutate_rows(&mut steps, &mut selection, RowCommand::Duplicate).unwrap();

        // Duplicate inserts after the normalized block (through End If), before
        // the following outside row.
        assert_eq!(&steps[..6], &steps_before[..6]);
        let copied = &steps[6..11];
        assert_eq!(copied.len(), 5);
        assert_eq!(copied.iter().map(|step| step.id).collect::<Vec<_>>(), [8, 9, 10, 11, 12]);
        for (original, duplicate) in steps_before[1..6].iter().zip(copied) {
            assert_ne!(duplicate.id, original.id);
            let mut expected = original.clone();
            expected.id = duplicate.id;
            assert_eq!(duplicate, &expected);
        }
        assert_eq!(
            copied.iter().map(|step| step.breakpoint).collect::<Vec<_>>(),
            steps_before[1..6].iter().map(|step| step.breakpoint).collect::<Vec<_>>(),
        );
        assert_eq!(&steps[11..], &steps_before[6..]);
        assert_eq!(
            selection.ids,
            copied.iter().map(|step| step.id).collect()
        );
        assert_eq!(selection.primary, copied.first().map(|step| step.id));
    }

    fn row(id: u64) -> MkStep {
        MkStep {
            id,
            enabled: false,
            breakpoint: true,
            repeat: 3,
            delay_after_ms: 40,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload::default()),
        }
    }

    #[test]
    fn mkmacro_single_step_commands_duplicate_move_delete_and_preserve_edge() {
        use super::{RowCommand as Command, Selection, mutate_rows};
        fn mutate_row(
            steps: &mut Vec<MkStep>,
            index: usize,
            command: Command,
        ) -> Result<Option<u64>, super::MutationError> {
            let mut selection = Selection::default();
            let clicked = steps[index].id;
            selection.replace([clicked]);
            mutate_rows(steps, &mut selection, command)?;
            Ok(selection.primary)
        }
        let middle = row(53);
        let mut steps = vec![row(51), middle.clone(), row(54)];
        assert_eq!(
            mutate_row(&mut steps, 0, Command::MoveUp).unwrap(),
            Some(51)
        );
        assert_eq!(steps, [row(51), middle.clone(), row(54)]);
        let copy_id = mutate_row(&mut steps, 1, Command::Duplicate)
            .unwrap()
            .unwrap();
        let mut copy = middle.clone();
        copy.id = copy_id;
        assert_ne!(copy_id, middle.id);
        assert_eq!(steps[2], copy);
        assert_eq!(
            mutate_row(&mut steps, 2, Command::MoveUp).unwrap(),
            Some(copy_id)
        );
        assert_eq!(
            mutate_row(&mut steps, 0, Command::Delete).unwrap(),
            Some(copy_id)
        );
        assert_eq!(steps, [copy, middle, row(54)]);
        assert_eq!(
            mutate_row(&mut steps, 2, Command::Delete).unwrap(),
            Some(53)
        );
    }

    #[test]
    fn mkmacro_step_selection_matches_stock_modifiers_anchor_and_context() {
        use super::{
            Modifiers,
            RowSelectionInput::{Click, Context},
            Selection, select_row,
        };
        let rows = [50, 30, 91, 20, 12, 7];
        let mut selection = Selection::default();
        let plain = Modifiers::default();
        let control = Modifiers {
            control: true,
            ..plain
        };
        let shift = Modifiers {
            shift: true,
            ..plain
        };
        let both = Modifiers {
            control: true,
            shift: true,
            ..plain
        };
        assert!(select_row(&mut selection, &rows, 0, Click(plain)));
        assert!(select_row(&mut selection, &rows, 4, Click(shift)));
        assert_eq!(selection.ids, [50, 30, 91, 20, 12].into());
        assert_eq!((selection.anchor, selection.primary), (Some(50), Some(12)));
        assert!(select_row(&mut selection, &rows, 2, Click(control)));
        assert_eq!(selection.ids, [50, 30, 20, 12].into());
        assert_eq!((selection.anchor, selection.primary), (Some(91), Some(50)));
        assert!(select_row(&mut selection, &rows, 5, Click(both)));
        assert_eq!(selection.ids, rows.into());
        assert_eq!((selection.anchor, selection.primary), (Some(91), Some(7)));
        assert!(!select_row(&mut selection, &rows, 0, Context));
        assert_eq!(selection.ids, rows.into());
        assert!(select_row(&mut selection, &rows, 0, Click(plain)));
        assert!(select_row(&mut selection, &rows, 4, Context));
        assert_eq!(selection.ids, [12].into());
        assert_eq!((selection.anchor, selection.primary), (Some(12), Some(12)));
    }

    #[test]
    fn mkmacro_breakpoint_edits_single_stable_row_and_locks_active_runtime_states() {
        use super::{RuntimeState, breakpoint_edit_locked, toggle_breakpoint_by_id};
        let mut steps = [row(25), row(7), row(13)];
        let before = steps.clone();
        assert!(toggle_breakpoint_by_id(&mut steps, 7));
        assert_eq!(steps[0], before[0]);
        assert_eq!(steps[2], before[2]);
        let mut toggled = before[1].clone();
        toggled.breakpoint = !toggled.breakpoint;
        assert_eq!(steps[1], toggled);
        assert!(!toggle_breakpoint_by_id(&mut steps, 400));
        steps[0].id = 7;
        let duplicated = steps.clone();
        assert!(!toggle_breakpoint_by_id(&mut steps, 7));
        assert_eq!(steps, duplicated);
        for state in [RuntimeState::Running, RuntimeState::Paused, RuntimeState::Stopping] {
            assert!(breakpoint_edit_locked(Some(state)));
        }
        for state in [RuntimeState::Idle, RuntimeState::Stopped, RuntimeState::Completed, RuntimeState::Failed] {
            assert!(!breakpoint_edit_locked(Some(state)));
        }
        assert!(!breakpoint_edit_locked(None));
    }

    #[test]
    fn mkmacro_context_inserts_stock_delay_beside_clicked_row_without_replacing_selection() {
        use super::{
            MkAction, MkMacroDocument, MutationError, RowCommand as Command, Selection,
            mutate_context_row,
        };
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [
                {"id": 100, "name": "Target", "steps": [row(25), row(7), row(13)]},
                {"id": 701, "name": "Unrelated", "description": "keep", "steps": [row(4000)]}
            ]
        }))
        .unwrap();
        let unrelated = document.macros[1].clone();
        let settings = document.settings.clone();
        let mut selection = Selection::default();
        selection.replace([25, 13]);
        let expected = selection.clone();
        mutate_context_row(
            &mut document,
            &mut selection,
            (100, 13),
            Command::InsertBelow,
        )
        .unwrap();
        mutate_context_row(
            &mut document,
            &mut selection,
            (100, 25),
            Command::InsertAbove,
        )
        .unwrap();
        let steps = &document.macros[0].steps;
        let upper = &steps[0];
        let lower = &steps[4];
        assert_eq!((upper.id, lower.id), (4002, 4001));
        for inserted in [upper, lower] {
            assert!(inserted.enabled && !inserted.breakpoint);
            assert_eq!((inserted.repeat, inserted.delay_after_ms), (1, 0));
            assert!(matches!(&inserted.action, MkAction::Delay(delay) if delay.fixed_ms == 1000));
        }
        assert_eq!(&steps[1..4], &[row(25), row(7), row(13)]);
        assert_eq!(document.macros[1], unrelated);
        assert_eq!(document.settings, settings);
        assert_eq!(selection.ids, expected.ids);
        assert_eq!(
            (selection.primary, selection.anchor),
            (expected.primary, expected.anchor)
        );

        let before = document.clone();
        assert!(matches!(
            mutate_context_row(
                &mut document,
                &mut selection,
                (100, 999),
                Command::InsertBelow
            ),
            Err(MutationError::MissingStep(999))
        ));
        assert_eq!(document, before);
        assert_eq!(selection.ids, expected.ids);
    }

    #[test]
    fn mkmacro_context_toggle_inverts_each_eligible_selected_step() {
        use super::{MutationError, toggle_selected_steps};
        let mut steps = vec![
            MkStep {
                enabled: true,
                ..row(11)
            },
            row(22),
            MkStep {
                enabled: true,
                action: MkAction::EndIf,
                ..row(33)
            },
            row(44),
        ];
        let selected = [11, 22, 33].into();
        let original = steps.clone();
        assert!(toggle_selected_steps(&mut steps, &selected, 33).is_ok());
        assert_eq!(steps, original);
        assert!(matches!(
            toggle_selected_steps(&mut steps, &selected, 99),
            Err(MutationError::MissingStep(99))
        ));
        assert!(matches!(
            toggle_selected_steps(&mut steps, &[11, 99].into(), 11),
            Err(MutationError::MissingStep(99))
        ));
        assert_eq!(steps, original);
        toggle_selected_steps(&mut steps, &selected, 11).unwrap();
        assert_eq!(
            steps,
            [
                MkStep {
                    enabled: false,
                    ..original[0].clone()
                },
                MkStep {
                    enabled: true,
                    ..original[1].clone()
                },
                original[2].clone(),
                original[3].clone(),
            ]
        );
    }

    #[test]
    fn mkmacro_group_duplicate_delete_follow_source_order_and_reject_stale_ids() {
        use super::{RowCommand as Command, Selection, mutate_rows};
        let mut steps = vec![row(35), row(10), row(20), row(5)];
        let mut selection = Selection::default();
        selection.replace([20, 35]);
        mutate_rows(&mut steps, &mut selection, Command::Duplicate).unwrap();
        assert_eq!(steps.len(), 6);
        let first_copy = steps[3].id;
        let second_copy = steps[4].id;
        assert_eq!(
            steps,
            [
                row(35),
                row(10),
                row(20),
                row(first_copy),
                row(second_copy),
                row(5)
            ]
        );
        assert_eq!(selection.ids, [first_copy, second_copy].into());
        assert_eq!(
            (selection.anchor, selection.primary),
            (Some(first_copy), Some(first_copy))
        );

        selection.ids.insert(u64::MAX);
        let before = steps.clone();
        let selected_before = selection.ids.clone();
        assert!(mutate_rows(&mut steps, &mut selection, Command::Delete).is_err());
        assert_eq!(steps, before);
        assert_eq!(selection.ids, selected_before);
        selection.ids.remove(&u64::MAX);
        mutate_rows(&mut steps, &mut selection, Command::Delete).unwrap();
        assert_eq!(steps, [row(35), row(10), row(20), row(5)]);
        assert_eq!(selection.ids, [5].into());
        assert_eq!((selection.anchor, selection.primary), (Some(5), Some(5)));
    }

    #[test]
    fn mkmacro_duplicate_reveal_centers_primary_and_clamps_to_viewport() {
        use super::{gpui::Bounds, point, px, reveal_vertical, size};
        let bounds = |y, height| Bounds::new(point(px(0.), px(y)), size(px(100.), px(height)));
        let viewport = bounds(30., 100.);
        assert_eq!(
            reveal_vertical(bounds(50., 20.), viewport, px(-20.), px(200.)),
            px(0.)
        );
        assert_eq!(
            reveal_vertical(bounds(122., 20.), viewport, px(-20.), px(200.)),
            px(-72.)
        );
        assert_eq!(
            reveal_vertical(bounds(260., 20.), viewport, px(-20.), px(200.)),
            px(-200.)
        );
    }

    #[test]
    fn mkmacro_ordinary_rows_require_visible_valid_structure_and_preserve_else_target() {
        use super::{RowSelectionInput, Selection, ordinary_row_index, select_row, step_folding::Folds};
        use multi_launcher::mkmacro::{MkCondition, editor_mutation::else_insertion_target};
        let mut steps = [row(81), row(3), row(52), row(4), row(19)];
        steps[1].action = MkAction::If(MkCondition::All { conditions: vec![] });
        steps[3].action = MkAction::EndIf;
        let mut folds = Folds::default();
        let ids = steps.each_ref().map(|step| step.id);
        assert_eq!(ordinary_row_index(&steps, &folds, (1, 81)), Some(0));
        assert_eq!(ordinary_row_index(&steps, &folds, (1, 3)), None);
        let nested = ordinary_row_index(&steps, &folds, (1, 52)).unwrap();
        let mut selected = Selection::default();
        assert!(select_row(&mut selected, &ids, nested, RowSelectionInput::Context));
        assert_eq!(selected.primary, Some(52));
        assert!(else_insertion_target(&steps, &[selected.primary.unwrap()]).is_ok());
        let disclosure = folds.project(1, &steps, false).remove(1).block.unwrap();
        assert!(folds.toggle(1, &steps, &disclosure));
        assert_eq!(ordinary_row_index(&steps, &folds, (1, 52)), None);
        assert_eq!(ordinary_row_index(&steps, &folds, (1, 19)), Some(4));
        assert_eq!(ordinary_row_index(&steps[..3], &folds, (1, 81)), None);
        steps[4].id = 81;
        assert_eq!(ordinary_row_index(&steps, &folds, (1, 81)), None);
    }

    #[test]
    fn mkmacro_folded_primary_keeps_the_exact_selected_fragment() {
        use super::{RowCommand, Selection, mutate_rows, selection_receipt_matches, selection_row_index, step_folding::Folds};
        use multi_launcher::mkmacro::MkCondition;

        let steps = vec![row(1),
            MkStep { action: MkAction::If(MkCondition::All { conditions: vec![] }), ..row(2) },
            MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(3) },
            row(4), MkStep { action: MkAction::RepeatEnd, ..row(5) },
            MkStep { action: MkAction::Else, ..row(6) }, row(7),
            MkStep { action: MkAction::EndIf, ..row(8) }, row(9)];
        let mut folds = Folds::default();
        let mut selection = Selection::default();
        selection.replace([4]);
        let disclosure = folds.project(1, &steps, false).remove(1).block.unwrap();
        assert!(folds.toggle(1, &steps, &disclosure));
        selection.primary = Some(folds.visible_primary(1, 4, &steps));
        assert_eq!(selection.primary, Some(2));
        assert_eq!(selection.ids, [4].into());
        assert_eq!(selection_row_index(&steps, &folds, (1, 2)), Some(1));
        assert_eq!(selection_row_index(&steps, &folds, (1, 4)), None);
        assert!(selection_receipt_matches(&steps, &selection, 2));
        assert!(!selection_receipt_matches(&steps, &selection, 6));

        let mut edited = steps.clone();
        mutate_rows(&mut edited, &mut selection, RowCommand::Duplicate).unwrap();
        assert_eq!(&edited[..4], &steps[..4]);
        let mut copy = steps[3].clone();
        copy.id = edited[4].id;
        assert_ne!(copy.id, 4);
        assert_eq!(edited[4], copy);
        assert_eq!(&edited[5..], &steps[4..]);
        assert_eq!(selection.ids, [copy.id].into());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_structural_marker_selection_drives_checked_block_commands() {
        use super::{RowCommand, Selection, mutate_rows, selection_receipt_matches, selection_row_index, step_folding::Folds};
        use multi_launcher::mkmacro::MkCondition;

        let original = vec![row(1), MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(2) },
            MkStep { action: MkAction::If(MkCondition::All { conditions: vec![] }), ..row(3) },
            row(4), MkStep { action: MkAction::Else, ..row(5) }, row(6),
            MkStep { action: MkAction::EndIf, ..row(7) }, row(8),
            MkStep { action: MkAction::RepeatEnd, ..row(9) }, row(10)];
        let folds = Folds::default();
        for id in [2, 3, 5, 7, 9] {
            assert!(selection_row_index(&original, &folds, (1, id)).is_some());
        }
        let mut selection = Selection::default();
        selection.replace([5]);
        assert!(selection_receipt_matches(&original, &selection, 5));
        assert!(!selection_receipt_matches(&original, &selection, 2));

        let mut duplicated = original.clone();
        mutate_rows(&mut duplicated, &mut selection, RowCommand::Duplicate).unwrap();
        assert_eq!(&duplicated[..7], &original[..7]);
        assert_eq!(selection.ids.len(), 5);
        assert!(duplicated[7..12].iter().all(|step| selection.ids.contains(&step.id)));
        assert_eq!(&duplicated[12..], &original[7..]);

        let mut moved = original.clone();
        selection.replace([5]);
        mutate_rows(&mut moved, &mut selection, RowCommand::MoveDown).unwrap();
        assert_eq!(moved.iter().map(|step| step.id).collect::<Vec<_>>(), [1, 2, 8, 3, 4, 5, 6, 7, 9, 10]);
        assert_eq!(selection.ids, [3, 4, 5, 6, 7].into());
        mutate_rows(&mut moved, &mut selection, RowCommand::Delete).unwrap();
        assert_eq!(moved.iter().map(|step| step.id).collect::<Vec<_>>(), [1, 2, 8, 9, 10]);
        assert_eq!(selection.ids, [9].into());

        let mut malformed = original[..7].to_vec();
        malformed[6].action = MkAction::RepeatEnd;
        selection.replace([5]);
        let before = malformed.clone();
        assert!(mutate_rows(&mut malformed, &mut selection, RowCommand::Delete).is_err());
        assert_eq!(malformed, before);
        assert_eq!(selection.ids, [5].into());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_row_debug_scopes_clicked_step_without_changing_multi_selection() {
        use super::{MkInvocationSubset, RowDebug, Selection};
        let steps = [row(82), row(9), row(51)];
        let mut selection = Selection::default();
        selection.replace([82, 9, 51]);
        selection.anchor = Some(51);
        assert_eq!(RowDebug::MENU.map(|(_, label)| label), ["Debug This Step", "Debug From Here"]);
        assert_eq!(RowDebug::ThisStep.subset(&steps, &selection, 9), Some(MkInvocationSubset::Selected(vec![9])));
        assert_eq!(RowDebug::FromHere.subset(&steps, &selection, 9), Some(MkInvocationSubset::From(9)));
        assert_eq!(selection.ids, [82, 9, 51].into());
        assert_eq!((selection.primary, selection.anchor), (Some(82), Some(51)));
    }

    #[test]
    fn mkmacro_row_debug_rejects_unselected_stale_ambiguous_and_structured_rows() {
        use super::{RowDebug, Selection};
        let mut selection = Selection::default();
        selection.replace([9]);
        let structured = [
            MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(1) },
            row(9),
            MkStep { action: MkAction::RepeatEnd, ..row(3) },
        ];
        for (command, _) in RowDebug::MENU {
            assert!(command.subset(&[row(9), row(11)], &selection, 11).is_none());
            assert!(command.subset(&[row(11)], &selection, 9).is_none());
            assert!(command.subset(&[row(9), row(9)], &selection, 9).is_none());
            assert!(command.subset(&structured, &selection, 9).is_none());
        }
    }

    #[test]
    fn mkmacro_ordinary_structured_menu_admits_edits_and_rejects_stale_sources() {
        use super::{Arc, RowCommand::*, RowMenuEpoch, command_availability, step_clipboard};
        let epoch = RowMenuEpoch { revision: Arc::new(()), selection: Arc::new(()) };
        assert!(epoch.current(&epoch.revision, &epoch.selection));
        assert!(!epoch.current(&Arc::new(()), &epoch.selection));
        assert!(!epoch.current(&epoch.revision, &Arc::new(())));
        let steps = [MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(1) },
            row(2), row(3), row(4), MkStep { action: MkAction::RepeatEnd, ..row(5) }];
        for command in [Edit, ToggleEnabled, ToggleBreakpoint, InsertAbove, InsertBelow,
            Duplicate, Delete, MoveUp, MoveDown,
            Clipboard(step_clipboard::Command::Copy), Clipboard(step_clipboard::Command::Cut),
            Clipboard(step_clipboard::Command::Paste)] {
            assert!(command_availability(command, &steps, 2, &[3].into()), "{command:?}");
        }
        for command in [step_clipboard::Command::Copy, step_clipboard::Command::Cut] {
            assert!(!command_availability(Clipboard(command), &steps, 2, &[3, 99].into()));
        }
    }

    #[test]
    fn mkmacro_ordinary_structured_duplicate_reveals_mixed_selection_inside_folded_repeat() {
        use super::{RowCommand, Selection, expand_inserted_primary, mutate_rows, ordinary_row_index, step_folding::Folds};
        let mut steps = vec![row(90), MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(1) },
            row(7), MkStep { action: MkAction::RepeatEnd, ..row(4) }, row(2)];
        let mut folds = Folds::default();
        let disclosure = folds.project(11, &steps, false).remove(1).block.unwrap();
        assert!(folds.toggle(11, &steps, &disclosure));
        let mut selection = Selection::default();
        selection.replace([90, 7]);
        mutate_rows(&mut steps, &mut selection, RowCommand::Duplicate).unwrap();
        let key = (11, selection.primary.unwrap());
        assert_eq!(key.1, steps[3].id);
        assert_eq!(ordinary_row_index(&steps, &folds, key), None);
        assert_eq!(expand_inserted_primary(&mut folds, &steps, (11, 999)), None);
        assert_eq!(ordinary_row_index(&steps, &folds, key), None);
        assert_eq!(expand_inserted_primary(&mut folds, &steps, key), Some(key));
        assert_eq!(ordinary_row_index(&steps, &folds, key), Some(3));
        assert_eq!(selection.ids, [steps[3].id, steps[4].id].into());
    }

    #[test]
    fn mkmacro_ordinary_structured_move_normalizes_markers_and_keeps_primary_anchor() {
        use super::{RowCommand::*, Selection, command_availability, mutate_rows};
        let mut steps = vec![row(90), MkStep { action: MkAction::RepeatStart { count: 2 }, ..row(1) },
            row(7), MkStep { action: MkAction::RepeatEnd, ..row(4) }, row(2)];
        let mut selection = Selection::default();
        selection.replace([7, 4]);
        selection.anchor = Some(4);
        assert!(command_availability(MoveUp, &steps, 2, &selection.ids));
        mutate_rows(&mut steps, &mut selection, MoveUp).unwrap();
        assert_eq!(steps.iter().map(|step| step.id).collect::<Vec<_>>(), [1, 7, 4, 90, 2]);
        assert_eq!(selection.ids, [1, 7, 4].into());
        assert_eq!((selection.primary, selection.anchor), (Some(7), Some(4)));
        assert!(!command_availability(MoveUp, &steps, 1, &[7, 4].into()));
        assert!(command_availability(MoveDown, &steps, 1, &selection.ids));
        mutate_rows(&mut steps, &mut selection, Delete).unwrap();
        assert_eq!(steps, [row(90), row(2)]);
        assert_eq!(selection.primary, Some(90));
    }

    #[test]
    fn mkmacro_ordinary_structured_insertion_uses_clicked_row_not_primary() {
        use super::{RowCommand::*, Selection, mutate_context_row};
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 100, "name": "Repeat", "steps": [row(1), row(9), row(2), row(7)]}]
        })).unwrap();
        document.macros[0].steps[0].action = MkAction::RepeatStart { count: 2 };
        document.macros[0].steps[3].action = MkAction::RepeatEnd;
        let mut selection = Selection::default();
        selection.replace([9, 2]);
        for command in [InsertAbove, InsertBelow] {
            mutate_context_row(&mut document, &mut selection, (100, 2), command).unwrap();
        }
        let steps = &document.macros[0].steps;
        assert_eq!(steps[3].id, 2);
        assert_eq!(selection.ids, [9, 2].into());
        assert_eq!((selection.primary, selection.anchor), (Some(9), Some(9)));
        assert_ne!(steps[2].id, steps[4].id);
        for i in [2, 4] {
            assert!(matches!(&steps[i].action, MkAction::Delay(delay) if delay.fixed_ms == 1000));
        }
    }

    #[test]
    fn mkmacro_ordinary_nested_toggle_preserves_exact_annotations_and_neighbors() {
        use super::{toggle_breakpoint_by_id, toggle_selected_steps};
        let mut steps = [row(41), row(7), row(9)];
        steps[0].action = MkAction::RepeatStart { count: 2 };
        steps[2].action = MkAction::RepeatEnd;
        steps[1].metadata.label = "é label".into();
        steps[1].metadata.comment = "line one\n  line two ".into();
        steps[1].metadata.bookmarked = true;
        let mut expected = steps.clone();
        expected[1].enabled = !expected[1].enabled;
        expected[1].breakpoint = !expected[1].breakpoint;
        toggle_selected_steps(&mut steps, &[7].into(), 7).unwrap();
        assert!(toggle_breakpoint_by_id(&mut steps, 7));
        assert_eq!(steps, expected);
    }

    #[test]
    fn mkmacro_single_step_scope_rejects_structure_duplicate_ids_and_stale_receipts() {
        use super::{Arc, RowReceipt, flat_step_rows, utility_mount::MountOwner};
        assert!(flat_step_rows(&[row(1), row(2)]));
        assert!(!flat_step_rows(&[row(1), row(1)]));
        assert!(!flat_step_rows(&[row(0)]));
        assert!(!flat_step_rows(&[MkStep {
            action: MkAction::EndIf,
            ..row(2)
        }]));
        let owner = MountOwner::default();
        let mount = owner.attach();
        let epoch = Arc::new(());
        let receipt = RowReceipt {
            key: (4, 9),
            epoch: epoch.clone(),
            mount: mount.clone(),
        };
        assert!(receipt.matches(Some(4), &epoch, &mount));
        assert!(!receipt.matches(Some(5), &epoch, &mount));
        assert!(!receipt.matches(Some(4), &Arc::new(()), &mount));
        let rehost = owner.attach();
        assert!(!receipt.matches(Some(4), &epoch, &rehost));
    }

    #[test]
    fn mkmacro_step_table_consumes_shortcuts_during_drag_but_leaves_escape_to_cancel() {
        use super::{Modifiers, consume_drag_shortcut};
        let plain = Modifiers::default();
        let control = Modifiers { control: true, ..plain };
        for key in ["x", "c", "v", "d"] {
            assert!(consume_drag_shortcut(key, control, true));
            assert!(!consume_drag_shortcut(key, control, false));
        }
        for key in ["up", "down", "delete", "enter"] {
            assert!(consume_drag_shortcut(key, plain, true));
        }
        assert!(!consume_drag_shortcut("escape", plain, true));
        assert!(!consume_drag_shortcut("x", plain, true));
    }

    #[test]
    fn mkmacro_step_table_keys_match_stock_plain_alt_and_control_commands() {
        use super::{Modifiers, RowCommand as Command, row_key};
        let plain = Modifiers::default();
        let alt = Modifiers { alt: true, ..plain };
        let control = Modifiers {
            control: true,
            ..plain
        };
        assert_eq!(row_key("up", plain), Some(Command::MoveUp));
        assert_eq!(row_key("down", alt), Some(Command::MoveDown));
        assert_eq!(row_key("delete", plain), Some(Command::Delete));
        assert_eq!(row_key("enter", plain), Some(Command::Edit));
        assert_eq!(row_key("d", control), Some(Command::Duplicate));
        assert_eq!(row_key("c", control), Some(Command::Clipboard(super::step_clipboard::Command::Copy)));
        assert_eq!(row_key("x", control), Some(Command::Clipboard(super::step_clipboard::Command::Cut)));
        assert_eq!(row_key("v", control), Some(Command::Clipboard(super::step_clipboard::Command::Paste)));
        assert_eq!(row_key("v", plain), None);
        assert_eq!(row_key("up", control), None);
        assert_eq!(row_key("delete", alt), None);
        assert_eq!(row_key("d", plain), None);
    }

    #[test]
    fn mkmacro_common_step_values_check_exact_bounds() {
        assert!(Common::parse("1", "0").is_ok());
        assert!(Common::parse("1000000", "86400000").is_ok());
        for (repeat, delay) in [
            ("0", "0"),
            ("1000001", "0"),
            ("1", "-1"),
            ("1", "86400001"),
            ("", "0"),
        ] {
            assert!(Common::parse(repeat, delay).is_err());
        }
    }

    #[test]
    fn untouched_legacy_values_survive_duplicate_and_annotation_edits_but_not_playback() {
        let mut original = row(51);
        original.enabled = false;
        original.breakpoint = true;
        original.repeat = 1_000_001;
        original.delay_after_ms = 86_400_001;
        let mut steps = vec![original.clone()];
        super::duplicate_selection(&mut steps, &[51].into()).unwrap();
        let copy = &mut steps[1];
        let stored = Common::read(copy);
        let common = Common::parse_for_authoring(Some(stored), "1000001", "86400001").unwrap();
        common.apply(copy);
        copy.metadata.label = "Edited annotation".into();
        assert_ne!(original.id, copy.id);
        original.id = copy.id;
        original.metadata.label = copy.metadata.label.clone();
        assert_eq!(copy, &original);
        assert!(Common::parse("1000001", "86400001").is_err());
        assert!(Common::parse_for_authoring(None, "1000001", "86400001").is_err());
    }

    #[test]
    fn authoring_validates_each_changed_number_independently() {
        let stored = Common { repeat: 1_000_001, delay: 86_400_001 };
        let parse = |repeat, delay| Common::parse_for_authoring(Some(stored), repeat, delay);
        assert!(parse("3", "86400001") == Ok(Common { repeat: 3, ..stored }));
        assert!(parse("1000001", "15") == Ok(Common { delay: 15, ..stored }));
        for (repeat, delay) in [
            ("1000002", "86400001"),
            ("1000001", "86400002"),
            ("01000001", "86400001"),
            ("1000001", "86400001 "),
            ("", "86400001"),
            ("1000001", "bad"),
        ] {
            assert!(parse(repeat, delay).is_err());
        }
        assert!(!super::invalid_edit(0, "1000001", stored));
        assert!(!super::invalid_edit(1, "86400001", stored));
    }

    #[test]
    fn mkmacro_invalid_numeric_edit_is_unsaved_text() {
        let canonical = Common {
            repeat: 1,
            delay: 0,
        };
        assert!(super::invalid_edit(0, "", canonical));
        assert!(super::invalid_edit(1, "86400001", canonical));
        assert!(!super::invalid_edit(0, "2", canonical));
        assert!(!super::invalid_edit(
            0,
            "0",
            Common {
                repeat: 0,
                delay: 0
            }
        ));
    }

    #[test]
    fn mkmacro_common_step_edit_only_changes_the_exact_selected_row() {
        let mut document = MkMacroDocument::default();
        let first = add_macro(&mut document).unwrap();
        let second = add_macro(&mut document).unwrap();
        let original = MkStep {
            id: 9,
            enabled: false,
            breakpoint: true,
            repeat: 1,
            delay_after_ms: 0,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload::default()),
        };
        document.macros[0].steps.push(original.clone());
        document.macros[1].steps.push(original.clone());
        assert!(exact_step(&mut document, Some(second), (first, 9)).is_none());
        assert!(exact_step(&mut document, Some(first), (first, 7)).is_none());
        let common = Common::parse("3", "40").unwrap();
        common.apply(exact_step(&mut document, Some(first), (first, 9)).unwrap());
        assert_eq!(document.macros[1].steps[0], original);
        let mut expected = original;
        expected.repeat = 3;
        expected.delay_after_ms = 40;
        assert_eq!(document.macros[0].steps[0], expected);
    }
}
