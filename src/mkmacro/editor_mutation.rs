//! Atomic editor operations. Step identity is local to the destination macro.
use super::{
    MkAction, MkCondition, MkCoordinateTarget, MkMacroDocument, MkMouseScrollAxis, MkStep,
    StructureAnalysis, analyze_structure, model::next_unused_id,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderNameError {
    Empty,
    Duplicate(String),
    MissingFolder(u64),
}

impl std::fmt::Display for FolderNameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "A macro folder name cannot be empty."),
            Self::Duplicate(name) => write!(f, "A macro folder named \"{name}\" already exists."),
            Self::MissingFolder(_) => write!(f, "This macro folder no longer exists."),
        }
    }
}

impl std::error::Error for FolderNameError {}

/// Append a folder using the first available stock name and canonical ID repair.
pub fn create_folder(draft: &mut MkMacroDocument) -> u64 {
    let names: HashSet<_> = draft
        .folders
        .iter()
        .map(|folder| folder.name.to_lowercase())
        .collect();
    let mut name = "New Folder".to_owned();
    let mut suffix = 2;
    while names.contains(&name.to_lowercase()) {
        name = format!("New Folder {suffix}");
        suffix += 1;
    }
    let index = draft.folders.len();
    draft.folders.push(super::MkMacroFolder { id: 0, name });
    super::repair_ids(draft);
    draft.folders[index].id
}

pub fn rename_folder(
    draft: &mut MkMacroDocument,
    folder_id: u64,
    proposed: &str,
) -> Result<bool, FolderNameError> {
    let index = draft
        .folders
        .iter()
        .position(|folder| folder.id == folder_id)
        .ok_or(FolderNameError::MissingFolder(folder_id))?;
    let name = proposed.trim();
    if name.is_empty() {
        return Err(FolderNameError::Empty);
    }
    let normalized = name.to_lowercase();
    if let Some(conflict) = draft
        .folders
        .iter()
        .find(|folder| folder.id != folder_id && folder.name.trim().to_lowercase() == normalized)
    {
        return Err(FolderNameError::Duplicate(conflict.name.clone()));
    }
    if draft.folders[index].name == name {
        return Ok(false);
    }
    draft.folders[index].name = name.to_owned();
    Ok(true)
}

/// Remove only the identified folder and move its members to Unfiled.
pub fn delete_folder(draft: &mut MkMacroDocument, folder_id: u64) -> bool {
    let Some(index) = draft
        .folders
        .iter()
        .position(|folder| folder.id == folder_id)
    else {
        return false;
    };
    for item in &mut draft.macros {
        if item.folder_id == Some(folder_id) {
            item.folder_id = None;
        }
    }
    draft.folders.remove(index);
    true
}

pub fn create_macro_in_folder(draft: &mut MkMacroDocument, folder_id: Option<u64>) -> Option<u64> {
    if folder_id.is_some_and(|id| id == 0 || !draft.folders.iter().any(|folder| folder.id == id)) {
        return None;
    }
    draft.macros.push(super::MkMacro {
        signature: Default::default(),
        id: 0,
        name: "New Macro".into(),
        description: String::new(),
        enabled: true,
        hotkey: None,
        hotkey_scope: Default::default(),
        folder_id,
        playback: Default::default(),
        steps: Vec::new(),
    });
    super::repair_ids(draft);
    draft.macros.last().map(|item| item.id)
}

pub const MOUSE_WHEEL_DELTA: i32 = 120;
pub const MAX_MOUSE_SCROLL_NOTCHES: u32 = i32::MAX as u32 / MOUSE_WHEEL_DELTA as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseScrollDirection {
    VerticalUp,
    VerticalDown,
    HorizontalLeft,
    HorizontalRight,
}

pub fn mouse_scroll_direction(axis: MkMouseScrollAxis, delta: i32) -> MouseScrollDirection {
    match (axis, delta.is_negative()) {
        (MkMouseScrollAxis::Vertical, false) => MouseScrollDirection::VerticalUp,
        (MkMouseScrollAxis::Vertical, true) => MouseScrollDirection::VerticalDown,
        (MkMouseScrollAxis::Horizontal, true) => MouseScrollDirection::HorizontalLeft,
        (MkMouseScrollAxis::Horizontal, false) => MouseScrollDirection::HorizontalRight,
    }
}

/// Change axis/direction while retaining whole-notch magnitude. A legacy raw
/// wheel delta normalizes to one notch only when the user selects a direction.
pub fn apply_mouse_scroll_direction(
    axis: &mut MkMouseScrollAxis,
    delta: &mut i32,
    direction: MouseScrollDirection,
) {
    let (selected_axis, positive) = match direction {
        MouseScrollDirection::VerticalUp => (MkMouseScrollAxis::Vertical, true),
        MouseScrollDirection::VerticalDown => (MkMouseScrollAxis::Vertical, false),
        MouseScrollDirection::HorizontalLeft => (MkMouseScrollAxis::Horizontal, false),
        MouseScrollDirection::HorizontalRight => (MkMouseScrollAxis::Horizontal, true),
    };
    let max_delta = (MAX_MOUSE_SCROLL_NOTCHES as i32) * MOUSE_WHEEL_DELTA;
    let magnitude = if *delta % MOUSE_WHEEL_DELTA == 0 {
        delta
            .unsigned_abs()
            .max(MOUSE_WHEEL_DELTA as u32)
            .min(max_delta as u32) as i32
    } else {
        MOUSE_WHEEL_DELTA
    };
    *axis = selected_axis;
    *delta = if positive { magnitude } else { -magnitude };
}

pub fn mouse_scroll_notches(delta: i32) -> Option<u32> {
    (delta % MOUSE_WHEEL_DELTA == 0)
        .then_some((delta.unsigned_abs() / MOUSE_WHEEL_DELTA as u32).max(1))
}

pub fn apply_mouse_scroll_notches(
    axis: MkMouseScrollAxis,
    delta: &mut i32,
    notches: u32,
) -> Result<(), &'static str> {
    if !(1..=MAX_MOUSE_SCROLL_NOTCHES).contains(&notches) {
        return Err("Notches must be a whole number within the supported range.");
    }
    let direction = mouse_scroll_direction(axis, *delta);
    let magnitude = (notches as i32) * MOUSE_WHEEL_DELTA;
    *delta = match direction {
        MouseScrollDirection::VerticalUp | MouseScrollDirection::HorizontalRight => magnitude,
        MouseScrollDirection::VerticalDown | MouseScrollDirection::HorizontalLeft => -magnitude,
    };
    Ok(())
}

pub const MAX_REPEAT_BLOCK_COUNT: u32 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairedBlockReceipt {
    /// Physical order. These are the two rows the authoring UI selects.
    pub boundary_ids: [u64; 2],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairedBlockError {
    InvalidMacro(u64),
    InvalidOpener,
    InvalidIfOpener,
    InvalidWhileOpener,
    InvalidElseTarget,
    StaleElseTarget,
    ElseIdExhausted,
    InvalidCount,
    InvalidSelection,
    InvalidStructure,
    InvalidCandidate(String),
    IdExhausted,
}

impl std::fmt::Display for PairedBlockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidMacro(id) => write!(f, "Macro {id} is missing or ambiguous"),
            Self::InvalidOpener => f.write_str("The authored action is not a Repeat opener"),
            Self::InvalidIfOpener => f.write_str("The authored action is not an If opener"),
            Self::InvalidWhileOpener => f.write_str("The authored action is not a While opener"),
            Self::InvalidElseTarget => f.write_str("Else is not valid at the current insertion position"),
            Self::StaleElseTarget => f.write_str("The If branch or selected insertion position changed"),
            Self::ElseIdExhausted => f.write_str("A fresh Else step ID is unavailable"),
            Self::InvalidCount => write!(f, "Repeat count must be from 1 to {MAX_REPEAT_BLOCK_COUNT}"),
            Self::InvalidSelection => f.write_str("Block wrapping requires one contiguous selection in physical order"),
            Self::InvalidStructure => f.write_str("The selection cuts through an existing block boundary or the macro has malformed structure"),
            Self::InvalidCandidate(message) => f.write_str(message),
            Self::IdExhausted => f.write_str("Two fresh step IDs are unavailable"),
        }
    }
}
impl std::error::Error for PairedBlockError {}

pub use PairedBlockError as RepeatBlockError;
pub use PairedBlockReceipt as RepeatBlockReceipt;

/// Append an empty Repeat pair or wrap the exact contiguous rows supplied in
/// physical order. Existing marker pairs and their Else boundaries must remain
/// well formed. Assign both IDs while retaining the authored opener settings.
pub fn insert_repeat_block(
    document: &mut MkMacroDocument,
    macro_id: u64,
    selected_step_ids: &[u64],
    opener: MkStep,
) -> Result<RepeatBlockReceipt, RepeatBlockError> {
    let MkAction::RepeatStart { count } = &opener.action else {
        return Err(RepeatBlockError::InvalidOpener);
    };
    if !(1..=MAX_REPEAT_BLOCK_COUNT).contains(count) {
        return Err(RepeatBlockError::InvalidCount);
    }
    insert_paired_block(document, macro_id, selected_step_ids, opener, MkAction::RepeatEnd)
}

/// Append or wrap an authored If with its canonical End If boundary.
pub fn insert_if_block(
    document: &mut MkMacroDocument,
    macro_id: u64,
    selected_step_ids: &[u64],
    opener: MkStep,
) -> Result<PairedBlockReceipt, PairedBlockError> {
    if !matches!(&opener.action, MkAction::If(_)) {
        return Err(PairedBlockError::InvalidIfOpener);
    }
    insert_paired_block(document, macro_id, selected_step_ids, opener, MkAction::EndIf)
}

/// Append or wrap an authored While with its canonical End While boundary.
pub fn insert_while_block(
    document: &mut MkMacroDocument,
    macro_id: u64,
    selected_step_ids: &[u64],
    opener: MkStep,
) -> Result<PairedBlockReceipt, PairedBlockError> {
    if !matches!(&opener.action, MkAction::WhileStart { .. }) {
        return Err(PairedBlockError::InvalidWhileOpener);
    }
    insert_paired_block(document, macro_id, selected_step_ids, opener, MkAction::WhileEnd)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElseInsertionTarget {
    after_step_id: u64,
    if_opener_id: u64,
}

fn exact_macro_index(document: &MkMacroDocument, macro_id: u64) -> Result<usize, PairedBlockError> {
    let mut targets = document.macros.iter().enumerate()
        .filter(|(_, item)| macro_id != 0 && item.id == macro_id);
    let (index, _) = targets.next().ok_or(PairedBlockError::InvalidMacro(macro_id))?;
    if targets.next().is_some() {
        return Err(PairedBlockError::InvalidMacro(macro_id));
    }
    Ok(index)
}

fn checked_structure(steps: &[MkStep]) -> Result<StructureAnalysis, PairedBlockError> {
    unique_ids(steps).map_err(|_| PairedBlockError::InvalidStructure)?;
    if steps.iter().any(|step| step.id == 0) {
        return Err(PairedBlockError::InvalidStructure);
    }
    let analysis = analyze_structure(steps);
    if !analysis.diagnostics.is_empty() {
        return Err(PairedBlockError::InvalidStructure);
    }
    Ok(analysis)
}

/// Resolve the branch still open immediately after the last selected physical
/// row. A nested block's closer is outside that block at the insertion point.
pub fn else_insertion_target(
    steps: &[MkStep],
    selected_step_ids: &[u64],
) -> Result<ElseInsertionTarget, PairedBlockError> {
    let after_step_id = *selected_step_ids.last().ok_or(PairedBlockError::InvalidElseTarget)?;
    let mut position = 0;
    for id in selected_step_ids {
        let offset = steps[position..].iter().position(|step| step.id == *id)
            .ok_or(PairedBlockError::InvalidElseTarget)?;
        position += offset + 1;
    }
    unique_ids(steps).map_err(|_| PairedBlockError::InvalidStructure)?;
    if steps.iter().any(|step| step.id == 0) {
        return Err(PairedBlockError::InvalidStructure);
    }
    let structure = analyze_structure(steps);
    let innermost = structure.blocks.iter()
        .filter(|block| block.opener_index < position && position <= block.closer_index)
        .max_by_key(|block| block.opener_index)
        .filter(|block| {
            block.kind == super::MkBlockKind::If && block.else_marker.is_none()
                && !structure.diagnostics.iter().any(|issue| block.range.contains(&issue.index))
        })
        .ok_or(PairedBlockError::InvalidElseTarget)?;
    Ok(ElseInsertionTarget { after_step_id, if_opener_id: innermost.opener_id })
}

/// Insert a single Else into the exact issued branch, with no persisted write.
pub fn insert_else(
    document: &mut MkMacroDocument,
    macro_id: u64,
    selected_step_ids: &[u64],
    issued: ElseInsertionTarget,
) -> Result<u64, PairedBlockError> {
    let index = exact_macro_index(document, macro_id)?;
    let steps = &document.macros[index].steps;
    if else_insertion_target(steps, selected_step_ids)? != issued {
        return Err(PairedBlockError::StaleElseTarget);
    }
    let position = insertion_index(steps, InsertionAnchor::After(issued.after_step_id))
        .map_err(|_| PairedBlockError::StaleElseTarget)?;
    let first_fresh = document.macros.iter()
        .flat_map(|item| std::iter::once(item.id).chain(item.steps.iter().map(|step| step.id)))
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or(PairedBlockError::ElseIdExhausted)?;

    // Stock direct insertion publishes an ID from document-wide repair.
    // Keep only that ID and never publish repairs to existing rows or macros.
    let mut allocation = document.clone();
    allocation.macros[index].steps.insert(position, boundary_step(0, MkAction::Else));
    super::repair_ids(&mut allocation);
    let marker = allocation.macros[index].steps.remove(position);
    if marker.id < first_fresh {
        return Err(PairedBlockError::ElseIdExhausted);
    }
    let id = marker.id;
    let mut candidate = steps.clone();
    candidate.insert(position, marker);
    let before = analyze_structure(steps);
    let mut after = analyze_structure(&candidate);
    let Some(branch) = after.blocks.iter_mut().find(|block| {
        block.opener_id == issued.if_opener_id && block.else_marker == Some((id, position))
    }) else {
        return Err(PairedBlockError::InvalidStructure);
    };
    // The new Else is the only allowed structural change. A pre-existing,
    // unrelated diagnostic may survive but must not be repaired or retargeted.
    branch.else_marker = None;
    if !same_structure(&before, &after) {
        return Err(PairedBlockError::InvalidStructure);
    }
    document.macros[index].steps = candidate;
    Ok(id)
}

fn last_step_id(document: &MkMacroDocument) -> u64 {
    document.macros.iter().flat_map(|item| &item.steps).map(|step| step.id).max().unwrap_or(0)
}

fn boundary_step(id: u64, action: MkAction) -> MkStep {
    MkStep {
        id,
        enabled: true,
        breakpoint: false,
        repeat: 1,
        delay_after_ms: 0,
        on_error: Default::default(),
        metadata: Default::default(),
        action,
    }
}

fn commit_structural_candidate(
    document: &mut MkMacroDocument,
    mut candidate: MkMacroDocument,
    macro_index: usize,
) -> Result<(), PairedBlockError> {
    // Evaluate the authored macro with real document references. Singleton
    // compile would incorrectly report valid calls to sibling macros missing.
    let macro_id = candidate.macros[macro_index].id;
    if let Some(error) = super::validate_document(&candidate, None).into_iter().find(|diagnostic| {
        diagnostic.macro_id == macro_id && diagnostic.severity == super::DiagnosticSeverity::Fatal
    }) {
        return Err(PairedBlockError::InvalidCandidate(error.message));
    }
    document.macros[macro_index].steps = std::mem::take(&mut candidate.macros[macro_index].steps);
    Ok(())
}

fn insert_paired_block(
    document: &mut MkMacroDocument,
    macro_id: u64,
    selected_step_ids: &[u64],
    mut opener: MkStep,
    terminator: MkAction,
) -> Result<PairedBlockReceipt, PairedBlockError> {
    let macro_index = exact_macro_index(document, macro_id)?;
    let steps = &document.macros[macro_index].steps;
    let structure = checked_structure(steps)?;
    let first = if let Some(first_id) = selected_step_ids.first() {
        steps.iter().position(|step| step.id == *first_id).ok_or(PairedBlockError::InvalidSelection)?
    } else {
        steps.len()
    };
    let last = first.checked_add(selected_step_ids.len()).ok_or(PairedBlockError::InvalidSelection)?;
    if !steps.get(first..last).is_some_and(|selected| {
        selected.iter().map(|step| step.id).eq(selected_step_ids.iter().copied())
    }) {
        return Err(PairedBlockError::InvalidSelection);
    }

    // When the existing and inserted markers have the same kind, a cut
    // can appear balanced by pairing an old opener with the new closer.
    // Compare the selected markers to their original pairs before insertion.
    if steps[first..last].iter().any(|step| {
        step.action.is_block_marker() && !structure.block_for_marker(step.id)
            .is_some_and(|block| first <= block.opener_index && block.closer_index < last)
    }) {
        return Err(PairedBlockError::InvalidStructure);
    }

    let closer = last_step_id(document).checked_add(2).ok_or(PairedBlockError::IdExhausted)?;
    opener.id = closer - 1;
    let boundary_ids = [opener.id, closer];
    let mut candidate = document.clone();
    let candidate_steps = &mut candidate.macros[macro_index].steps;
    candidate_steps.insert(last, boundary_step(closer, terminator));
    candidate_steps.insert(first, opener);
    commit_structural_candidate(document, candidate, macro_index)?;
    Ok(PairedBlockReceipt { boundary_ids })
}

/// Append a same-folder draft copy with fresh local step identities and no shortcut.
pub fn duplicate_macro(document: &mut MkMacroDocument, id: u64) -> Result<Option<u64>, MutationError> {
    let Some(source) = document.macros.iter().find(|item| item.id == id) else { return Ok(None); };
    let fragment = clone_fragment(&source.steps, &[])?;
    let mut copy = source.clone();
    copy.id = 0;
    copy.name.push_str(" Copy");
    copy.hotkey = None;
    copy.steps = fragment.steps;
    document.macros.push(copy);
    super::repair_ids(document);
    Ok(document.macros.last().map(|item| item.id))
}

/// Remove the exact draft row and choose its successor, then predecessor.
/// The outer option distinguishes a missing row from an empty document.
pub fn delete_macro(document: &mut MkMacroDocument, id: u64) -> Option<Option<u64>> {
    let index = document.macros.iter().position(|item| item.id == id)?;
    document.macros.remove(index);
    Some(document.macros.get(index)
        .or_else(|| index.checked_sub(1).and_then(|index| document.macros.get(index)))
        .map(|item| item.id))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MutationError {
    MissingStep(u64),
    DuplicateId(u64),
    MalformedMarker(u64),
    InvalidStructure,
    DestinationInSelection,
    IdExhausted,
}

impl std::fmt::Display for MutationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingStep(id) => write!(f, "Step {id} no longer exists"),
            Self::DuplicateId(id) => write!(f, "Step ID {id} is ambiguous"),
            Self::MalformedMarker(id) => {
                write!(f, "Step {id} is not part of a complete, well-formed block")
            }
            Self::InvalidStructure => {
                f.write_str("The move would invalidate block nesting or change a block's parent")
            }
            Self::DestinationInSelection => {
                f.write_str("The destination is inside the selected fragment")
            }
            Self::IdExhausted => f.write_str("No unused step ID is available"),
        }
    }
}
impl std::error::Error for MutationError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionUnit {
    pub first_id: u64,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NormalizedSelection {
    pub units: Vec<SelectionUnit>,
    /// Source order, independent of numeric ID ordering.
    pub ids: Vec<u64>,
}

fn unique_ids(steps: &[MkStep]) -> Result<(), MutationError> {
    let mut used = HashSet::new();
    for step in steps {
        if !used.insert(step.id) {
            return Err(MutationError::DuplicateId(step.id));
        }
    }
    Ok(())
}

pub fn normalize_selection(
    steps: &[MkStep],
    selected: &BTreeSet<u64>,
) -> Result<NormalizedSelection, MutationError> {
    unique_ids(steps)?;
    let analysis = analyze_structure(steps);
    let mut ranges = Vec::new();
    for id in selected {
        let index = analysis
            .step(*id)
            .ok_or(MutationError::MissingStep(*id))?
            .index;
        let range = if steps[index].action.is_block_marker() {
            let block = analysis
                .block_for_marker(*id)
                .ok_or(MutationError::MalformedMarker(*id))?;
            if analysis
                .diagnostics
                .iter()
                .any(|d| block.range.contains(&d.index))
            {
                return Err(MutationError::MalformedMarker(*id));
            }
            block.opener_index..block.closer_index + 1
        } else {
            index..index + 1
        };
        ranges.push(range);
    }
    ranges.sort_by_key(|r| (r.start, std::cmp::Reverse(r.end)));
    let mut result = NormalizedSelection::default();
    for range in ranges {
        if result
            .units
            .last()
            .is_some_and(|u| range.start < u.range.end)
        {
            continue;
        }
        result.ids.extend(steps[range.clone()].iter().map(|s| s.id));
        result.units.push(SelectionUnit {
            first_id: steps[range.start].id,
            range,
        });
    }
    Ok(result)
}

pub fn copy_fragment(
    steps: &[MkStep],
    selected: &BTreeSet<u64>,
) -> Result<Vec<MkStep>, MutationError> {
    let normalized = normalize_selection(steps, selected)?;
    Ok(normalized
        .units
        .iter()
        .flat_map(|u| steps[u.range.clone()].iter().cloned())
        .collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClonedFragment {
    pub steps: Vec<MkStep>,
    pub id_map: BTreeMap<u64, u64>,
    pub inserted_ids: Vec<u64>,
}

fn rewrite_pixel_target(target: &mut MkCoordinateTarget, search_ids: &BTreeMap<u64, u64>) {
    if let MkCoordinateTarget::Pixel { search_id, .. } = target
        && let Some(fresh) = search_ids.get(search_id)
    {
        *search_id = *fresh;
    }
}

fn rewrite_condition_pixel_targets(condition: &mut MkCondition, search_ids: &BTreeMap<u64, u64>) {
    match condition {
        MkCondition::PixelResult { target, .. } => rewrite_pixel_target(target, search_ids),
        MkCondition::All { conditions } | MkCondition::Any { conditions } => {
            for condition in conditions {
                rewrite_condition_pixel_targets(condition, search_ids);
            }
        }
        MkCondition::Not { condition } => rewrite_condition_pixel_targets(condition, search_ids),
        MkCondition::Variable { .. }
        | MkCondition::WindowExists { .. }
        | MkCondition::WindowActive { .. }
        | MkCondition::ImageSearch { .. }
        | MkCondition::OcrTextSearch { .. }
        | MkCondition::PreviousImageResult { .. } => {}
    }
}

fn rewrite_action_pixel_targets(action: &mut MkAction, search_ids: &BTreeMap<u64, u64>) {
    match action {
        MkAction::MouseMove(payload) => rewrite_pixel_target(&mut payload.target, search_ids),
        MkAction::MouseClick(payload) => rewrite_pixel_target(&mut payload.target, search_ids),
        MkAction::MouseDrag(payload) => {
            rewrite_pixel_target(&mut payload.from, search_ids);
            rewrite_pixel_target(&mut payload.to, search_ids);
        }
        MkAction::PixelCheck { target, .. } => rewrite_pixel_target(target, search_ids),
        MkAction::WaitUntil { condition, .. }
        | MkAction::If(condition)
        | MkAction::WhileStart { condition } => {
            rewrite_condition_pixel_targets(condition, search_ids);
        }
        MkAction::CallMacro(_)
        | MkAction::Return(_)
        | MkAction::KeyDown(_)
        | MkAction::KeyUp(_)
        | MkAction::KeyPress(_)
        | MkAction::Hotkey(_)
        | MkAction::Text(_)
        | MkAction::Notify(_)
        | MkAction::PlaySound(_)
        | MkAction::ClickWithinRegion(_)
        | MkAction::MouseDown(_)
        | MkAction::MouseUp(_)
        | MkAction::MouseScroll { .. }
        | MkAction::Delay(_)
        | MkAction::Process(_)
        | MkAction::LauncherCommand(_)
        | MkAction::OpenFolder(_)
        | MkAction::OpenUrl(_)
        | MkAction::WindowActivate(_)
        | MkAction::WindowClose(_)
        | MkAction::WindowWait(_)
        | MkAction::WindowMoveResize(_)
        | MkAction::WindowState { .. }
        | MkAction::VirtualDesktop(_)
        | MkAction::SetVariable { .. }
        | MkAction::UnsetVariable { .. }
        | MkAction::ReadClipboardText { .. }
        | MkAction::WriteClipboardText(_)
        | MkAction::PromptInput(_)
        | MkAction::Else
        | MkAction::EndIf
        | MkAction::RepeatStart { .. }
        | MkAction::RepeatEnd
        | MkAction::WhileEnd
        | MkAction::Break
        | MkAction::Continue
        | MkAction::ImageFind(_)
        | MkAction::ImageClick(_)
        | MkAction::OcrFindText(_)
        | MkAction::OcrClickText(_)
        | MkAction::OcrReadText(_)
        | MkAction::FindPixel(_)
        | MkAction::CaptureScreenshot(_)
        | MkAction::WaitForVisualChange(_)
        | MkAction::UiInvoke(_)
        | MkAction::UiSetValue { .. }
        | MkAction::UiReadValue { .. }
        | MkAction::UiToggle(_)
        | MkAction::UiSelect(_)
        | MkAction::UiFocus(_)
        | MkAction::UiWait(_) => {}
    }
}

/// Canonical identity boundary for copied steps. Step IDs and Find Pixel result
/// slots are local to the destination macro. Consumers copied with their
/// producer follow its fresh slot; references to producers outside the copied
/// fragment remain unchanged. External macro/signature/image references are
/// preserved verbatim.
pub fn clone_fragment(
    fragment: &[MkStep],
    destination: &[MkStep],
) -> Result<ClonedFragment, MutationError> {
    unique_ids(fragment)?;
    unique_ids(destination)?;
    let mut used: HashSet<_> = destination.iter().chain(fragment).map(|s| s.id).collect();
    let mut next = used
        .iter()
        .max()
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .unwrap_or(1);
    let mut result = ClonedFragment {
        steps: fragment.to_vec(),
        id_map: BTreeMap::new(),
        inserted_ids: Vec::new(),
    };
    for step in &mut result.steps {
        let fresh = next_unused_id(&used, &mut next).ok_or(MutationError::IdExhausted)?;
        used.insert(fresh);
        result.id_map.insert(step.id, fresh);
        step.id = fresh;
        result.inserted_ids.push(fresh);
    }

    let mut used_search_ids: HashSet<_> = destination
        .iter()
        .filter_map(|step| match &step.action {
            MkAction::FindPixel(payload) if payload.search_id != 0 => Some(payload.search_id),
            _ => None,
        })
        .collect();
    let mut next_search_id = used_search_ids
        .iter()
        .max()
        .copied()
        .unwrap_or(0)
        .checked_add(1)
        .unwrap_or(1);
    let mut search_id_map = BTreeMap::new();
    for step in &mut result.steps {
        if let MkAction::FindPixel(payload) = &mut step.action {
            let old = payload.search_id;
            let fresh = next_unused_id(&used_search_ids, &mut next_search_id)
                .ok_or(MutationError::IdExhausted)?;
            used_search_ids.insert(fresh);
            payload.search_id = fresh;
            // Invalid source fragments can contain duplicate producer IDs. The
            // first producer deterministically owns ambiguous copied consumers;
            // every producer still receives a distinct valid destination ID.
            search_id_map.entry(old).or_insert(fresh);
        }
    }
    for step in &mut result.steps {
        rewrite_action_pixel_targets(&mut step.action, &search_id_map);
    }
    Ok(result)
}

/// A boundary resolved against current stable IDs at application time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertionAnchor {
    Before(u64),
    After(u64),
    End,
}

fn insertion_index(steps: &[MkStep], anchor: InsertionAnchor) -> Result<usize, MutationError> {
    let (id, after) = match anchor {
        InsertionAnchor::End => return Ok(steps.len()),
        InsertionAnchor::Before(id) => (id, false),
        InsertionAnchor::After(id) => (id, true),
    };
    steps
        .iter()
        .position(|s| s.id == id)
        .map(|i| i + usize::from(after))
        .ok_or(MutationError::MissingStep(id))
}

// Ignore row indexes, which naturally change on a move. Compare the identities
// of malformed markers and every complete marker relationship instead.
fn same_structure(before: &StructureAnalysis, after: &StructureAnalysis) -> bool {
    before.diagnostics.len() == after.diagnostics.len()
        && before.diagnostics.iter().all(|d| {
            after
                .diagnostics
                .iter()
                .any(|a| a.step_id == d.step_id && a.kind == d.kind)
        })
        && before.blocks.len() == after.blocks.len()
        && before.blocks.iter().all(|b| {
            after
                .blocks
                .iter()
                .find(|a| a.opener_id == b.opener_id)
                .is_some_and(|a| {
                    a.opener_id == b.opener_id
                        && a.kind == b.kind
                        && a.closer_id == b.closer_id
                        && a.else_marker.map(|x| x.0) == b.else_marker.map(|x| x.0)
                        && before.step(b.opener_id).and_then(|s| s.containing_block)
                            == after.step(a.opener_id).and_then(|s| s.containing_block)
                })
        })
}

pub fn insert_fragment(
    steps: &mut Vec<MkStep>,
    fragment: &[MkStep],
    anchor: InsertionAnchor,
) -> Result<ClonedFragment, MutationError> {
    // A fragment must contain every marker's complete block. Ordinary control
    // actions are retained; semantic validation reports their destination scope.
    let all = fragment.iter().map(|s| s.id).collect();
    normalize_selection(fragment, &all)?;
    let index = insertion_index(steps, anchor)?;
    let cloned = clone_fragment(fragment, steps)?;
    let mut candidate = steps.clone();
    candidate.splice(index..index, cloned.steps.iter().cloned());
    let before = analyze_structure(steps);
    let after = analyze_structure(&candidate);
    // New blocks are allowed, but inserting complete units may not repair or
    // steal existing malformed/complete marker relationships.
    let inserted: HashSet<_> = cloned.inserted_ids.iter().copied().collect();
    let mut existing_after = after.clone();
    existing_after
        .blocks
        .retain(|b| !inserted.contains(&b.opener_id));
    if !same_structure(&before, &existing_after) {
        return Err(MutationError::InvalidStructure);
    }
    *steps = candidate;
    Ok(cloned)
}

pub fn duplicate_selection(
    steps: &mut Vec<MkStep>,
    selected: &BTreeSet<u64>,
) -> Result<BTreeSet<u64>, MutationError> {
    let fragment = copy_fragment(steps, selected)?;
    let anchor = fragment
        .last()
        .map_or(InsertionAnchor::End, |s| InsertionAnchor::After(s.id));
    Ok(insert_fragment(steps, &fragment, anchor)?
        .inserted_ids
        .into_iter()
        .collect())
}

pub fn delete_selection(
    steps: &mut Vec<MkStep>,
    selected: &BTreeSet<u64>,
) -> Result<BTreeSet<u64>, MutationError> {
    let normalized = normalize_selection(steps, selected)?;
    let (Some(first), Some(last)) = (normalized.units.first(), normalized.units.last()) else {
        return Ok(BTreeSet::new());
    };
    let fallback = steps
        .get(last.range.end)
        .or_else(|| first.range.start.checked_sub(1).and_then(|i| steps.get(i)))
        .map(|s| s.id);
    let remove: HashSet<_> = normalized.ids.into_iter().collect();
    steps.retain(|s| !remove.contains(&s.id));
    Ok(fallback.into_iter().collect())
}

fn shift_rows(steps: &mut [MkStep], ids: &BTreeSet<u64>, down: bool) {
    if down {
        for i in (0..steps.len().saturating_sub(1)).rev() {
            if ids.contains(&steps[i].id) && !ids.contains(&steps[i + 1].id) {
                steps.swap(i, i + 1);
            }
        }
    } else {
        for i in 1..steps.len() {
            if ids.contains(&steps[i].id) && !ids.contains(&steps[i - 1].id) {
                steps.swap(i, i - 1);
            }
        }
    }
}

pub fn move_selection(
    steps: &mut [MkStep],
    selected: &BTreeSet<u64>,
    down: bool,
) -> Result<BTreeSet<u64>, MutationError> {
    let expanded = normalize_selection(steps, selected)?
        .ids
        .into_iter()
        .collect();
    let before = analyze_structure(steps);
    let mut candidate = steps.to_vec();
    loop {
        let previous = candidate.clone();
        shift_rows(&mut candidate, &expanded, down);
        if candidate == previous {
            if same_structure(&before, &analyze_structure(&candidate)) {
                break;
            }
            // A complete block at its parent's boundary cannot leave that
            // parent. Ordinary rows preserve the existing cross-boundary move.
            return Ok(expanded);
        }
        if same_structure(&before, &analyze_structure(&candidate)) {
            break;
        }
    }
    steps.clone_from_slice(&candidate);
    Ok(expanded)
}

pub fn move_to(
    steps: &mut Vec<MkStep>,
    selected: &BTreeSet<u64>,
    anchor: InsertionAnchor,
) -> Result<Vec<u64>, MutationError> {
    let normalized = normalize_selection(steps, selected)?;
    let ids: HashSet<_> = normalized.ids.iter().copied().collect();
    if matches!(anchor, InsertionAnchor::Before(id) | InsertionAnchor::After(id) if ids.contains(&id))
    {
        return Err(MutationError::DestinationInSelection);
    }
    let before = analyze_structure(steps);
    let mut candidate: Vec<_> = steps
        .iter()
        .filter(|s| !ids.contains(&s.id))
        .cloned()
        .collect();
    let index = insertion_index(&candidate, anchor)?;
    candidate.splice(
        index..index,
        steps.iter().filter(|s| ids.contains(&s.id)).cloned(),
    );
    if !same_structure(&before, &analyze_structure(&candidate)) {
        return Err(MutationError::InvalidStructure);
    }
    *steps = candidate;
    Ok(normalized.ids)
}

fn resolved(steps: &[MkStep], marker_id: u64) -> Result<super::StructuralBlock, MutationError> {
    normalize_selection(steps, &BTreeSet::from([marker_id]))?;
    analyze_structure(steps)
        .block_for_marker(marker_id)
        .cloned()
        .ok_or(MutationError::MalformedMarker(marker_id))
}
pub fn delete_block(
    steps: &mut Vec<MkStep>,
    marker_id: u64,
) -> Result<super::MutationResult, MutationError> {
    let b = resolved(steps, marker_id)?;
    let first = b.opener_index;
    let following_id = steps.get(b.closer_index + 1).map(|s| s.id);
    let preceding_id = first
        .checked_sub(1)
        .and_then(|i| steps.get(i))
        .map(|s| s.id);
    steps.drain(b.range);
    Ok(super::MutationResult {
        first_removed_index: first,
        following_id,
        preceding_id,
        first_preserved_body_id: None,
    })
}
pub fn unwrap_block(
    steps: &mut Vec<MkStep>,
    marker_id: u64,
) -> Result<super::MutationResult, MutationError> {
    let b = resolved(steps, marker_id)?;
    let first = b.opener_index;
    let marker_ids = [
        Some(b.opener_id),
        b.else_marker.map(|x| x.0),
        Some(b.closer_id),
    ];
    let first_preserved_body_id = steps[b.opener_index + 1..b.closer_index]
        .iter()
        .find(|s| !marker_ids.contains(&Some(s.id)))
        .map(|s| s.id);
    let following_id = steps.get(b.closer_index + 1).map(|s| s.id);
    let preceding_id = first
        .checked_sub(1)
        .and_then(|i| steps.get(i))
        .map(|s| s.id);
    steps.retain(|s| !marker_ids.contains(&Some(s.id)));
    Ok(super::MutationResult {
        first_removed_index: first,
        following_id,
        preceding_id,
        first_preserved_body_id,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn mouse_scroll_direction_and_notch_roundtrip_preserve_typed_wheel_values() {
        use super::{
            MouseScrollDirection as Direction, apply_mouse_scroll_direction,
            apply_mouse_scroll_notches, mouse_scroll_direction, mouse_scroll_notches,
        };
        use crate::mkmacro::MkMouseScrollAxis::{Horizontal, Vertical};

        for (axis, delta, direction) in [
            (Vertical, 120, Direction::VerticalUp),
            (Vertical, -120, Direction::VerticalDown),
            (Horizontal, -240, Direction::HorizontalLeft),
            (Horizontal, 360, Direction::HorizontalRight),
        ] {
            assert_eq!(mouse_scroll_direction(axis, delta), direction);
            assert_eq!(
                mouse_scroll_notches(delta),
                Some(delta.unsigned_abs() / 120)
            );
            let mut round_trip = delta;
            apply_mouse_scroll_notches(axis, &mut round_trip, mouse_scroll_notches(delta).unwrap())
                .unwrap();
            assert_eq!(round_trip, delta);
        }

        let mut axis = Vertical;
        let mut delta = -360;
        apply_mouse_scroll_direction(&mut axis, &mut delta, Direction::HorizontalRight);
        assert_eq!((axis, delta), (Horizontal, 360));
        assert_eq!(mouse_scroll_notches(0), Some(1));
    }

    #[test]
    fn mouse_scroll_keeps_legacy_raw_delta_until_direction_is_explicit() {
        use super::{
            MouseScrollDirection as Direction, apply_mouse_scroll_direction, mouse_scroll_notches,
        };
        use crate::mkmacro::MkMouseScrollAxis::Vertical;

        let mut axis = Vertical;
        let mut delta = -37;
        assert_eq!(mouse_scroll_notches(delta), None);
        // Merely projecting a legacy action does not mutate its stored delta.
        assert_eq!((axis, delta), (Vertical, -37));
        apply_mouse_scroll_direction(&mut axis, &mut delta, Direction::HorizontalLeft);
        assert_eq!(
            (axis, delta),
            (crate::mkmacro::MkMouseScrollAxis::Horizontal, -120)
        );

        let mut extreme = i32::MIN;
        assert_eq!(mouse_scroll_notches(extreme), None);
        apply_mouse_scroll_direction(&mut axis, &mut extreme, Direction::VerticalUp);
        assert_eq!((axis, extreme), (Vertical, 120));
    }

    #[test]
    fn mouse_scroll_notch_bounds_saturate_without_overflow() {
        use super::{MAX_MOUSE_SCROLL_NOTCHES, apply_mouse_scroll_notches, mouse_scroll_notches};
        use crate::mkmacro::MkMouseScrollAxis::{Horizontal, Vertical};

        let max_delta = (MAX_MOUSE_SCROLL_NOTCHES as i32) * 120;
        assert_eq!(
            mouse_scroll_notches(max_delta),
            Some(MAX_MOUSE_SCROLL_NOTCHES)
        );
        let mut delta = 0;
        apply_mouse_scroll_notches(Vertical, &mut delta, MAX_MOUSE_SCROLL_NOTCHES).unwrap();
        assert_eq!(delta, max_delta);
        assert!(apply_mouse_scroll_notches(Vertical, &mut delta, 0).is_err());
        assert!(
            apply_mouse_scroll_notches(Vertical, &mut delta, MAX_MOUSE_SCROLL_NOTCHES + 1).is_err()
        );
        apply_mouse_scroll_notches(Horizontal, &mut delta, MAX_MOUSE_SCROLL_NOTCHES).unwrap();
        assert_eq!(delta, max_delta);
    }

    #[test]
    fn delete_macro_selects_successor_predecessor_then_nothing() {
        let mut document: super::MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 11, "name": "First"}, {"id": 22, "name": "Middle"}, {"id": 33, "name": "Last"}]
        })).unwrap();
        assert_eq!(super::delete_macro(&mut document, 22), Some(Some(33)));
        assert_eq!(super::delete_macro(&mut document, 22), None);
        assert_eq!(super::delete_macro(&mut document, 33), Some(Some(11)));
        assert_eq!(super::delete_macro(&mut document, 11), Some(None));
        assert!(document.macros.is_empty());
    }

    use super::*;
    use crate::mkmacro::{
        DiagnosticSeverity, MkAction, MkCondition, MkCoordinateTarget, MkDelayPayload, MkMacro,
        MkMacroDocument, MkMouseMovePayload, MkPixelSearchPayload, MkWaitOptions,
        validate_document,
    };

    fn step(id: u64, action: MkAction) -> MkStep {
        MkStep {
            id,
            action,
            enabled: true,
            breakpoint: true,
            repeat: 2,
            delay_after_ms: 7,
            on_error: Default::default(),
            metadata: Default::default(),
        }
    }
    fn delay(id: u64) -> MkStep {
        step(id, MkAction::Delay(MkDelayPayload::default()))
    }
    fn pixel_search(step_id: u64, search_id: u64) -> MkStep {
        step(
            step_id,
            MkAction::FindPixel(MkPixelSearchPayload {
                search_id,
                color: "#FFFFFF".into(),
                tolerance: 0,
                region: Default::default(),
                wait: Default::default(),
                not_found_policy: Default::default(),
                outputs: Default::default(),
            }),
        )
    }
    fn pixel_consumer(step_id: u64, search_id: u64) -> MkStep {
        step(
            step_id,
            MkAction::MouseMove(MkMouseMovePayload {
                target: MkCoordinateTarget::Pixel {
                    search_id,
                    offset: Default::default(),
                },
                duration_ms: 0,
            }),
        )
    }
    fn assert_no_fatal(steps: Vec<MkStep>) {
        let document = MkMacroDocument {
            macros: vec![MkMacro {
                id: 1,
                name: "Pixel copy".into(),
                description: String::new(),
                enabled: true,
                hotkey: None,
                hotkey_scope: Default::default(),
                folder_id: None,
                playback: Default::default(),
                signature: Default::default(),
                steps,
            }],
            ..Default::default()
        };
        let fatal: Vec<_> = validate_document(&document, None)
            .into_iter()
            .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Fatal)
            .collect();
        assert!(fatal.is_empty(), "unexpected fatal diagnostics: {fatal:?}");
    }
    fn nested() -> Vec<MkStep> {
        vec![
            delay(90),
            step(10, MkAction::If(MkCondition::All { conditions: vec![] })),
            step(20, MkAction::RepeatStart { count: 2 }),
            delay(30),
            step(40, MkAction::RepeatEnd),
            step(50, MkAction::Else),
            delay(60),
            step(70, MkAction::EndIf),
            delay(80),
        ]
    }

    fn repeat_document(steps: Vec<MkStep>) -> (MkMacroDocument, u64) {
        let mut document = MkMacroDocument::default();
        let selected = create_macro_in_folder(&mut document, None).unwrap();
        create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = steps;
        document.macros[1].steps = vec![delay(300_000)];
        (document, selected)
    }

    fn repeat_opener(count: u32) -> MkStep {
        step(987, MkAction::RepeatStart { count })
    }

    fn else_test_rows() -> Vec<MkStep> {
        vec![
            delay(80),
            step(10, MkAction::If(MkCondition::All { conditions: vec![] })),
            delay(70),
            step(20, MkAction::RepeatStart { count: 2 }),
            delay(30),
            step(40, MkAction::RepeatEnd),
            step(50, MkAction::WhileStart { condition: MkCondition::Any { conditions: vec![] } }),
            delay(60),
            step(61, MkAction::WhileEnd),
            delay(62),
            step(11, MkAction::EndIf),
        ]
    }

    #[test]
    fn else_inserts_after_the_last_physical_selection_and_preserves_existing_rows() {
        let (mut document, macro_id) = repeat_document(else_test_rows());
        let before = document.clone();
        let selected = [80, 70, 40];
        let target = else_insertion_target(&document.macros[0].steps, &selected).unwrap();
        let id = insert_else(&mut document, macro_id, &selected, target).unwrap();
        assert_eq!(id, 300_001);
        assert_eq!(document.macros[0].steps[6], boundary_step(id, MkAction::Else));
        let mut published = document.macros[0].steps.clone();
        published.remove(6);
        assert_eq!(published, before.macros[0].steps);
        assert_eq!(document.macros[1], before.macros[1]);
        assert_eq!(else_insertion_target(&document.macros[0].steps, &[id]), Err(PairedBlockError::InvalidElseTarget));
    }

    #[test]
    fn else_uses_stock_macro_id_scope_without_repairing_or_validating_unrelated_rows() {
        let (mut document, macro_id) = repeat_document(else_test_rows());
        document.macros[1].id = 900_000;
        document.macros[1].steps[0].id = 0;
        document.macros[0].steps[0].action = MkAction::Break;
        document.macros[0].steps.push(step(77, MkAction::WhileEnd));
        let before = document.clone();
        let target = else_insertion_target(&document.macros[0].steps, &[70]).unwrap();
        let id = insert_else(&mut document, macro_id, &[70], target).unwrap();
        assert_eq!(id, 900_001);
        assert_eq!(document.macros[0].steps.remove(3), boundary_step(id, MkAction::Else));
        assert_eq!(document, before);
    }

    #[test]
    fn else_refuses_wrapped_allocation_after_an_earlier_repair_consumes_the_last_id() {
        let (mut document, macro_id) = repeat_document(else_test_rows());
        document.macros.swap(0, 1);
        document.macros[0].id = u64::MAX - 1;
        document.macros[0].steps[0].id = 0;
        let before = document.clone();
        let target = else_insertion_target(&document.macros[1].steps, &[70]).unwrap();
        assert_eq!(insert_else(&mut document, macro_id, &[70], target), Err(PairedBlockError::ElseIdExhausted));
        assert_eq!(document, before);
    }

    #[test]
    fn else_rejects_open_inner_loops_stale_boundaries_and_overflow_atomically() {
        let (mut document, macro_id) = repeat_document(else_test_rows());
        let before = document.clone();
        for invalid in [&[][..], &[80][..], &[30][..], &[60][..], &[11][..], &[70, 70][..], &[70, 80][..]] {
            assert_eq!(else_insertion_target(&document.macros[0].steps, invalid), Err(PairedBlockError::InvalidElseTarget));
        }
        let issued = else_insertion_target(&document.macros[0].steps, &[70]).unwrap();
        assert_eq!(insert_else(&mut document, macro_id, &[62], issued), Err(PairedBlockError::StaleElseTarget));
        assert_eq!(document, before);
        document.macros[1].steps[0].id = u64::MAX;
        let before = document.clone();
        assert_eq!(insert_else(&mut document, macro_id, &[70], issued), Err(PairedBlockError::ElseIdExhausted));
        assert_eq!(document, before);
    }

    #[test]
    fn while_block_appends_wraps_and_preserves_the_authored_condition() {
        use crate::mkmacro::{MkCompareOp, MkValue};
        let condition = MkCondition::Variable {
            name: "score".into(),
            op: MkCompareOp::Less,
            value: MkValue::Number(3.0),
        };
        let mut opener = step(88, MkAction::WhileStart { condition });
        opener.metadata.label = "Witness".into();
        let (mut document, macro_id) = repeat_document(vec![delay(61)]);
        let original_row = document.macros[0].steps[0].clone();
        let append = insert_while_block(&mut document, macro_id, &[], opener.clone()).unwrap();
        assert_eq!(append.boundary_ids, [300_001, 300_002]);
        let wrap = insert_while_block(&mut document, macro_id, &[61], opener.clone()).unwrap();
        assert_eq!(wrap.boundary_ids, [300_003, 300_004]);
        let rows = &document.macros[0].steps;
        opener.id = wrap.boundary_ids[0];
        assert_eq!(rows[0], opener);
        assert_eq!(rows[1], original_row);
        assert_eq!(rows[2].action, MkAction::WhileEnd);
        assert_eq!(rows[4].action, MkAction::WhileEnd);
        let before = document.clone();
        assert_eq!(
            insert_while_block(&mut document, macro_id, &[append.boundary_ids[0]], opener),
            Err(PairedBlockError::InvalidStructure),
        );
        assert_eq!(
            insert_while_block(&mut document, macro_id, &[], repeat_opener(3)),
            Err(PairedBlockError::InvalidWhileOpener),
        );
        assert_eq!(document, before);
    }

    #[test]
    fn if_block_preserves_authored_tree_and_rejects_cut_same_kind_boundaries() {
        let (mut document, selected) = repeat_document(nested());
        let authored = step(800, MkAction::If(MkCondition::Not {
            condition: Box::new(MkCondition::Any { conditions: vec![] }),
        }));
        let before = document.clone();
        assert_eq!(
            insert_if_block(&mut document, selected, &[10], authored.clone()),
            Err(PairedBlockError::InvalidStructure),
        );
        assert_eq!(document, before);
        let receipt = insert_if_block(&mut document, selected, &[20, 30, 40], authored.clone()).unwrap();
        let rows = &document.macros[0].steps;
        let mut expected = authored;
        expected.id = receipt.boundary_ids[0];
        assert_eq!(rows[2], expected);
        assert_eq!(&rows[3..6], &before.macros[0].steps[2..5]);
        assert_eq!(rows[6].id, receipt.boundary_ids[1]);
        assert_eq!(rows[6].action, MkAction::EndIf);
        assert_eq!(document.macros[1], before.macros[1]);
    }

    #[test]
    fn repeat_block_append_allocates_checked_document_wide_boundary_ids() {
        let (mut document, selected) = repeat_document(vec![delay(9)]);
        let before = document.clone();
        let mut opener = repeat_opener(MAX_REPEAT_BLOCK_COUNT);
        opener.metadata.label = "Tight sequence".into();
        opener.metadata.comment = "Retain authored opener details".into();
        opener.metadata.bookmarked = true;
        let receipt = insert_repeat_block(&mut document, selected, &[], opener.clone()).unwrap();
        assert_eq!(receipt.boundary_ids, [300_001, 300_002]);
        assert_eq!(document.macros[1], before.macros[1]);
        let rows = &document.macros[0].steps;
        assert_eq!(rows[0], before.macros[0].steps[0]);
        opener.id = receipt.boundary_ids[0];
        assert_eq!(rows[1], opener);
        assert_eq!(rows[2].action, MkAction::RepeatEnd);
        assert!(rows[2].enabled && !rows[2].breakpoint);
        assert_eq!((rows[2].repeat, rows[2].delay_after_ms), (1, 0));
        assert_eq!(rows[2].metadata, Default::default());
        assert_eq!(rows[2].on_error, Default::default());
    }

    #[test]
    fn repeat_block_wraps_a_complete_nested_unit_or_rows_inside_one_branch() {
        let original = nested();
        let (mut document, selected) = repeat_document(original.clone());
        let receipt = insert_repeat_block(&mut document, selected, &[10, 20, 30, 40, 50, 60, 70], repeat_opener(5)).unwrap();
        let rows = &document.macros[0].steps;
        assert_eq!(rows[0], original[0]);
        assert_eq!(&rows[2..9], &original[1..8]);
        assert_eq!(rows[10], original[8]);
        assert_eq!([rows[1].id, rows[9].id], receipt.boundary_ids);
        let receipt = insert_repeat_block(&mut document, selected, &[30], repeat_opener(1)).unwrap();
        let rows = &document.macros[0].steps;
        let analysis = analyze_structure(rows);
        assert!(analysis.diagnostics.is_empty());
        assert_eq!(analysis.containing_block(30).unwrap().opener_id, receipt.boundary_ids[0]);
    }

    #[test]
    fn repeat_block_validates_the_candidate_with_real_macro_references() {
        use crate::mkmacro::MkCallMacroPayload;

        let (mut document, selected) = repeat_document(vec![step(9, MkAction::Break)]);
        let before = document.clone();
        let error = insert_repeat_block(&mut document, selected, &[], repeat_opener(5)).unwrap_err();
        assert_eq!(error, RepeatBlockError::InvalidCandidate("Break/Continue requires an enclosing loop".into()));
        assert_eq!(document, before);
        // Wrapping the control row itself gives it a valid loop scope.
        assert!(insert_repeat_block(&mut document, selected, &[9], repeat_opener(5)).is_ok());

        let (mut document, selected) = repeat_document(vec![delay(9)]);
        let callee_id = document.macros[1].id;
        document.macros[0].steps[0].action = MkAction::CallMacro(MkCallMacroPayload {
            macro_id: callee_id,
            ..Default::default()
        });
        assert!(insert_repeat_block(&mut document, selected, &[9], repeat_opener(5)).is_ok());
        document.macros.remove(1);
        let before = document.clone();
        assert!(matches!(
            insert_repeat_block(&mut document, selected, &[], repeat_opener(5)),
            Err(RepeatBlockError::InvalidCandidate(_)),
        ));
        assert_eq!(document, before);
    }

    #[test]
    fn repeat_block_rejects_cut_noncontiguous_stale_or_overflow_atomically() {
        let (mut document, selected) = repeat_document(nested());
        let before = document.clone();
        for ids in [&[40, 50][..], &[10][..], &[20][..], &[40][..]] {
            assert_eq!(insert_repeat_block(&mut document, selected, ids, repeat_opener(5)), Err(RepeatBlockError::InvalidStructure));
            assert_eq!(document, before);
        }
        for ids in [&[90, 30][..], &[30, 20][..], &[300_000][..]] {
            assert_eq!(insert_repeat_block(&mut document, selected, ids, repeat_opener(5)), Err(RepeatBlockError::InvalidSelection));
            assert_eq!(document, before);
        }
        for count in [0, MAX_REPEAT_BLOCK_COUNT + 1] {
            assert_eq!(insert_repeat_block(&mut document, selected, &[], repeat_opener(count)), Err(RepeatBlockError::InvalidCount));
            assert_eq!(document, before);
        }
        assert_eq!(insert_repeat_block(&mut document, selected, &[], delay(5)), Err(RepeatBlockError::InvalidOpener));
        assert_eq!(document, before);
        document.macros[1].steps[0].id = u64::MAX - 1;
        let before = document.clone();
        assert_eq!(insert_repeat_block(&mut document, selected, &[], repeat_opener(5)), Err(RepeatBlockError::IdExhausted));
        assert_eq!(document, before);
        assert_eq!(insert_repeat_block(&mut document, 0, &[], repeat_opener(5)), Err(RepeatBlockError::InvalidMacro(0)));
        document.macros[1].id = selected;
        let before = document.clone();
        assert_eq!(insert_repeat_block(&mut document, selected, &[], repeat_opener(5)), Err(RepeatBlockError::InvalidMacro(selected)));
        assert_eq!(document, before);
    }

    #[test]
    fn normalization_resolves_all_markers_and_deduplicates_in_source_order() {
        let steps = nested();
        for marker in [10, 50, 70] {
            let selected =
                normalize_selection(&steps, &BTreeSet::from([marker, 20, 30, 80])).unwrap();
            assert_eq!(selected.units.len(), 2);
            assert_eq!(selected.ids, [10, 20, 30, 40, 50, 60, 70, 80]);
        }
        for marker in [20, 40] {
            assert_eq!(
                normalize_selection(&steps, &BTreeSet::from([marker]))
                    .unwrap()
                    .ids,
                [20, 30, 40]
            );
        }
    }

    #[test]
    fn malformed_marker_rejects_every_mutation_atomically() {
        let mut steps = vec![
            step(1, MkAction::If(MkCondition::All { conditions: vec![] })),
            step(2, MkAction::Else),
            step(3, MkAction::Else),
            step(4, MkAction::EndIf),
        ];
        let original = steps.clone();
        for id in [1, 2, 3, 4] {
            let selected = BTreeSet::from([id]);
            assert!(matches!(
                normalize_selection(&steps, &selected),
                Err(MutationError::MalformedMarker(_))
            ));
            assert!(duplicate_selection(&mut steps, &selected).is_err());
            assert!(delete_selection(&mut steps, &selected).is_err());
            assert!(move_selection(&mut steps, &selected, true).is_err());
            assert!(unwrap_block(&mut steps, id).is_err());
            assert_eq!(steps, original);
        }
    }

    #[test]
    fn cloning_after_overflow_preserves_every_non_identity_field() {
        let mut source = vec![delay(u64::MAX), delay(5)];
        source[0].metadata.label = "label".into();
        source[0].metadata.comment = "comment".into();
        source[0].metadata.bookmarked = true;
        source[0].metadata.accent = crate::mkmacro::MkStepAccent::Purple;
        let destination = vec![delay(1), delay(2), delay(6)];
        let cloned = clone_fragment(&source, &destination).unwrap();
        assert_eq!(cloned.inserted_ids, [3, 4]);
        for (original, copy) in source.iter().zip(&cloned.steps) {
            let mut expected = original.clone();
            expected.id = cloned.id_map[&original.id];
            assert_eq!(*copy, expected);
        }
        assert_eq!(source[0].id, u64::MAX);
    }

    #[test]
    fn cloning_remaps_multiple_producers_and_nested_consumers_deterministically() {
        let source = vec![
            pixel_search(1, 7),
            pixel_search(2, 9),
            step(
                3,
                MkAction::WaitUntil {
                    condition: MkCondition::All {
                        conditions: vec![
                            MkCondition::PixelResult {
                                target: MkCoordinateTarget::Pixel {
                                    search_id: 7,
                                    offset: Default::default(),
                                },
                                color: "#FFFFFF".into(),
                                tolerance: 0,
                            },
                            MkCondition::Not {
                                condition: Box::new(MkCondition::PixelResult {
                                    target: MkCoordinateTarget::Pixel {
                                        search_id: 9,
                                        offset: Default::default(),
                                    },
                                    color: "#000000".into(),
                                    tolerance: 0,
                                }),
                            },
                        ],
                    },
                    wait: MkWaitOptions::default(),
                },
            ),
        ];
        let destination = vec![pixel_search(10, u64::MAX)];
        let cloned = clone_fragment(&source, &destination).unwrap();
        let producer_ids: Vec<_> = cloned
            .steps
            .iter()
            .filter_map(|step| match &step.action {
                MkAction::FindPixel(payload) => Some(payload.search_id),
                _ => None,
            })
            .collect();
        assert_eq!(
            producer_ids,
            [1, 2],
            "allocation must wrap deterministically"
        );
        let MkAction::WaitUntil { condition, .. } = &cloned.steps[2].action else {
            panic!("expected copied wait condition")
        };
        let MkCondition::All { conditions } = condition else {
            panic!("expected nested copied conditions")
        };
        let MkCondition::PixelResult { target, .. } = &conditions[0] else {
            panic!("expected first pixel consumer")
        };
        assert!(matches!(
            target,
            MkCoordinateTarget::Pixel { search_id: 1, .. }
        ));
        let MkCondition::Not { condition } = &conditions[1] else {
            panic!("expected nested pixel consumer")
        };
        assert!(matches!(
            condition.as_ref(),
            MkCondition::PixelResult {
                target: MkCoordinateTarget::Pixel { search_id: 2, .. },
                ..
            }
        ));
        let mut combined = destination;
        combined.extend(cloned.steps);
        assert_no_fatal(combined);
    }

    #[test]
    fn same_macro_producer_only_duplicate_gets_fresh_slot_and_preserves_external_consumer() {
        let mut steps = vec![pixel_search(1, 42), pixel_consumer(2, 42)];
        let inserted = duplicate_selection(&mut steps, &BTreeSet::from([1])).unwrap();
        assert_eq!(inserted.len(), 1);
        let copied_search_id = match &steps[1].action {
            MkAction::FindPixel(payload) => payload.search_id,
            action => panic!("expected copied producer, got {action:?}"),
        };
        assert_ne!(copied_search_id, 42);
        assert!(matches!(
            steps[2].action,
            MkAction::MouseMove(MkMouseMovePayload {
                target: MkCoordinateTarget::Pixel { search_id: 42, .. },
                ..
            })
        ));
        assert_no_fatal(steps);
    }

    #[test]
    fn copied_consumer_without_its_producer_preserves_the_external_slot() {
        let mut steps = vec![pixel_search(1, 42), pixel_consumer(2, 42)];
        let fragment = copy_fragment(&steps, &BTreeSet::from([2])).unwrap();
        insert_fragment(&mut steps, &fragment, InsertionAnchor::End).unwrap();

        assert!(matches!(
            steps[2].action,
            MkAction::MouseMove(MkMouseMovePayload {
                target: MkCoordinateTarget::Pixel { search_id: 42, .. },
                ..
            })
        ));
        assert_no_fatal(steps);
    }

    #[test]
    fn noncontiguous_producer_and_consumer_duplicate_share_the_fresh_slot() {
        let mut steps = vec![pixel_search(1, 42), delay(2), pixel_consumer(3, 42)];
        let inserted = duplicate_selection(&mut steps, &BTreeSet::from([1, 3])).unwrap();
        assert_eq!(inserted.len(), 2);
        let copied_search_id = match &steps[3].action {
            MkAction::FindPixel(payload) => payload.search_id,
            action => panic!("expected copied producer, got {action:?}"),
        };
        assert_ne!(copied_search_id, 42);
        assert!(matches!(
            steps[4].action,
            MkAction::MouseMove(MkMouseMovePayload {
                target: MkCoordinateTarget::Pixel { search_id, .. },
                ..
            }) if search_id == copied_search_id
        ));
        assert_no_fatal(steps);
    }

    #[test]
    fn duplication_inserts_complete_block_and_selects_all_new_rows() {
        let mut steps = nested();
        let original = steps.clone();
        let inserted = duplicate_selection(&mut steps, &BTreeSet::from([50, 30])).unwrap();
        assert_eq!(inserted.len(), 7);
        assert_eq!(steps.len(), 16);
        assert!(analyze_structure(&steps).diagnostics.is_empty());
        assert_eq!(&steps[..8], &original[..8]);
        assert_eq!(steps.last(), original.last());
        assert!(steps[8..15].iter().all(|s| inserted.contains(&s.id)));
    }

    #[test]
    fn drag_is_atomic_preserves_ids_and_rejects_changed_block_parent() {
        let mut steps = nested();
        let original = steps.clone();
        assert_eq!(
            move_to(
                &mut steps,
                &BTreeSet::from([20]),
                InsertionAnchor::Before(90)
            ),
            Err(MutationError::InvalidStructure)
        );
        assert_eq!(steps, original);
        assert_eq!(
            move_to(
                &mut steps,
                &BTreeSet::from([10]),
                InsertionAnchor::Before(30)
            ),
            Err(MutationError::DestinationInSelection)
        );
        assert_eq!(steps, original);
        let ids = move_to(&mut steps, &BTreeSet::from([10]), InsertionAnchor::End).unwrap();
        assert_eq!(ids, [10, 20, 30, 40, 50, 60, 70]);
        assert_eq!(
            steps.iter().map(|s| s.id).collect::<Vec<_>>(),
            [90, 80, 10, 20, 30, 40, 50, 60, 70]
        );
        assert!(analyze_structure(&steps).diagnostics.is_empty());
    }

    #[test]
    fn copy_matrix_covers_every_marker_family_nested_and_noncontiguous_units() {
        let steps = vec![
            delay(1),
            step(2, MkAction::If(MkCondition::All { conditions: vec![] })),
            step(3, MkAction::RepeatStart { count: 2 }),
            delay(4),
            step(5, MkAction::RepeatEnd),
            step(6, MkAction::Else),
            step(
                7,
                MkAction::WhileStart {
                    condition: MkCondition::All { conditions: vec![] },
                },
            ),
            delay(8),
            step(9, MkAction::WhileEnd),
            step(10, MkAction::EndIf),
            delay(11),
        ];
        for marker in [2, 6, 10] {
            assert_eq!(
                copy_fragment(&steps, &BTreeSet::from([marker]))
                    .unwrap()
                    .iter()
                    .map(|step| step.id)
                    .collect::<Vec<_>>(),
                (2..=10).collect::<Vec<_>>()
            );
        }
        for (marker, expected) in [(3, 3..=5), (5, 3..=5), (7, 7..=9), (9, 7..=9)] {
            assert_eq!(
                copy_fragment(&steps, &BTreeSet::from([marker]))
                    .unwrap()
                    .iter()
                    .map(|step| step.id)
                    .collect::<Vec<_>>(),
                expected.collect::<Vec<_>>()
            );
        }
        assert_eq!(
            copy_fragment(&steps, &BTreeSet::from([1, 4, 6, 8, 11]))
                .unwrap()
                .iter()
                .map(|step| step.id)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
        );
        let fragment = copy_fragment(&steps, &BTreeSet::from([3])).unwrap();
        let mut destination = vec![delay(20), delay(21)];
        let middle =
            insert_fragment(&mut destination, &fragment, InsertionAnchor::After(20)).unwrap();
        let end = insert_fragment(&mut destination, &fragment, InsertionAnchor::End).unwrap();
        assert_eq!(destination.len(), 8);
        assert_eq!(middle.inserted_ids.len(), 3);
        assert_eq!(end.inserted_ids.len(), 3);
        assert!(
            middle
                .inserted_ids
                .iter()
                .all(|id| !end.inserted_ids.contains(id))
        );
        assert!(analyze_structure(&destination).diagnostics.is_empty());
    }

    #[test]
    fn direct_open_payloads_are_untouched_by_pixel_identity_rewrites() {
        use crate::mkmacro::{MkOpenFolderPayload, MkOpenUrlPayload};

        let search_ids = BTreeMap::from([(7, 99)]);
        let mut actions = [
            MkAction::OpenFolder(MkOpenFolderPayload {
                path: "${folder}".into(),
            }),
            MkAction::OpenUrl(MkOpenUrlPayload {
                url: "https://${host}/path?q=${query}".into(),
            }),
        ];
        let original = actions.clone();
        for action in &mut actions {
            rewrite_action_pixel_targets(action, &search_ids);
        }
        assert_eq!(actions, original);
    }
}
