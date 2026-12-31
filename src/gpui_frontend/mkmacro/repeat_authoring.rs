use super::*;
use multi_launcher::mkmacro::{
    analyze_structure,
    editor_mutation::{MAX_REPEAT_BLOCK_COUNT, InsertionAnchor, insert_fragment, insert_if_block, insert_repeat_block, insert_while_block},
};
use std::collections::BTreeSet;

#[derive(Clone)]
pub(super) struct Intent {
    kind: action_draft::Kind,
    revision: Arc<()>,
    target: Target,
}

#[derive(Clone)]
pub(super) struct OrdinaryInsert {
    editor: u64,
    macro_id: u64,
    revision: Arc<()>,
    selection_epoch: Arc<()>,
    selected: Vec<u64>,
}

impl OrdinaryInsert {
    pub(super) fn capture(
        editor: u64, macro_id: u64, revision: &Arc<()>, selection_epoch: &Arc<()>,
        steps: &[MkStep], selected: &BTreeSet<u64>,
    ) -> Option<Self> {
        Some(Self {
            editor, macro_id, revision: revision.clone(), selection_epoch: selection_epoch.clone(),
            selected: physical_selection(steps, selected)?,
        })
    }

    pub(super) fn current(
        &self, editor: u64, macro_id: u64, revision: &Arc<()>, selection_epoch: &Arc<()>,
        steps: &[MkStep], selected: &BTreeSet<u64>,
    ) -> bool {
        self.editor == editor && self.macro_id == macro_id
            && Arc::ptr_eq(&self.revision, revision)
            && Arc::ptr_eq(&self.selection_epoch, selection_epoch)
            && physical_selection(steps, selected).as_ref() == Some(&self.selected)
    }

    pub(super) fn position(&self, steps: &[MkStep]) -> Result<usize, String> {
        match self.selected.last() {
            Some(id) => steps.iter().position(|step| step.id == *id)
                .map(|index| index + 1).ok_or_else(|| "The insertion anchor changed.".into()),
            None => Ok(steps.len()),
        }
    }

    pub(super) fn insert(&self, document: &mut MkMacroDocument, mut step: MkStep) -> Result<u64, String> {
        let mut owners = document.macros.iter().enumerate()
            .filter(|(_, item)| item.id == self.macro_id && item.id != 0);
        let (owner, item) = owners.next().ok_or("The selected macro no longer exists.")?;
        if owners.next().is_some() { return Err("The selected macro is ambiguous.".into()); }
        let index = self.position(&item.steps)?;
        // Assign the new ID after existing IDs have been reserved, even on wraparound.
        step.id = 0;
        document.macros[owner].steps.push(step);
        repair_ids(document);
        let steps = &mut document.macros[owner].steps;
        let id = steps.last().filter(|step| step.id != 0)
            .ok_or("A fresh step ID is unavailable.")?.id;
        steps[index..].rotate_right(1);
        Ok(id)
    }
}

#[derive(Clone)]
enum Target {
    Insert {
        selection_epoch: Arc<()>,
        physical_ids: Vec<u64>,
    },
    Edit(u64),
}

pub(super) fn authored_step(
    action: MkAction,
    common: step_fields::Common,
    settings: action_draft::StepSettings,
) -> MkStep {
    let mut step = MkStep {
        id: 0,
        enabled: true,
        breakpoint: false,
        repeat: common.repeat,
        delay_after_ms: common.delay,
        on_error: Default::default(),
        metadata: Default::default(),
        action,
    };
    settings.apply(&mut step);
    step
}

pub(super) fn physical_selection(steps: &[MkStep], selected: &BTreeSet<u64>) -> Option<Vec<u64>> {
    let ids: Vec<_> = steps
        .iter()
        .filter(|step| selected.contains(&step.id))
        .map(|step| step.id)
        .collect();
    (ids.len() == selected.len() && ids.iter().copied().collect::<BTreeSet<_>>() == *selected)
        .then_some(ids)
}

// The editor selects both boundaries after wrapping. Treat that exact pair as
// the complete block when wrapping again, leaving other partial selections to
// the checked paired-block operation.
fn wrapping_selection(steps: &[MkStep], selected: &[u64]) -> Vec<u64> {
    if let [first, last] = selected {
        let analysis = analyze_structure(steps);
        if let Some(block) = analysis.block_for_marker(*first)
            && block.opener_id == *first && block.closer_id == *last
            && let Some(rows) = steps.get(block.range.clone())
        {
            return rows.iter().map(|step| step.id).collect();
        }
    }
    selected.to_vec()
}

// Match the catalog's insertion-context stack, including loops around nested If blocks.
fn has_enclosing_loop(prefix: &[MkStep]) -> bool {
    let mut stack = Vec::new();
    for step in prefix {
        match step.action {
            MkAction::If(_) => stack.push(false),
            MkAction::RepeatStart { .. } | MkAction::WhileStart { .. } => stack.push(true),
            MkAction::EndIf | MkAction::RepeatEnd | MkAction::WhileEnd => { stack.pop(); }
            _ => {}
        }
    }
    stack.into_iter().any(|is_loop| is_loop)
}

fn insert_catalog_direct(steps: &mut Vec<MkStep>, selected: &[u64], step: MkStep) -> Result<u64, String> {
    let kind = action_draft::Kind::of(&step.action).ok_or("The loop control action changed.")?;
    if !matches!(kind, action_draft::Kind::Break | action_draft::Kind::Continue) && !kind.is_direct_desktop() {
        return Err("The loop control action changed.".into());
    }
    let anchor = selected.last().copied().map_or(InsertionAnchor::End, InsertionAnchor::After);
    let position = match selected.last() {
        Some(id) => steps.iter().position(|step| step.id == *id).ok_or("The selected step changed.")? + 1,
        None => steps.len(),
    };
    if !kind.is_direct_desktop() && !has_enclosing_loop(&steps[..position]) {
        return Err(format!("{} is not valid at the current insertion position", kind.name()));
    }
    let receipt = insert_fragment(steps, &[step], anchor).map_err(|error| error.to_string())?;
    receipt.inserted_ids.first().copied().ok_or_else(|| "The inserted step is unavailable.".into())
}

impl Intent {
    fn current(
        &self,
        revision: &Arc<()>,
        editor_step: Option<u64>,
        selection_epoch: &Arc<()>,
        selected: &BTreeSet<u64>,
    ) -> bool {
        Arc::ptr_eq(&self.revision, revision)
            && match &self.target {
                Target::Edit(id) => editor_step == Some(*id),
                Target::Insert {
                    selection_epoch: issued_epoch,
                    physical_ids,
                } => {
                    editor_step.is_none()
                        && Arc::ptr_eq(issued_epoch, selection_epoch)
                        && physical_ids.len() == selected.len()
                        && physical_ids.iter().all(|id| selected.contains(id))
                }
            }
    }
}

impl Manager {
    pub(super) fn direct_catalog_intent(&self, kind: action_draft::Kind) -> Option<Intent> {
        if self.child != Child::Catalog || (!matches!(kind, action_draft::Kind::Break | action_draft::Kind::Continue) && !kind.is_direct_desktop()) {
            return None;
        }
        let item = self.selected()?;
        let selected = physical_selection(&item.steps, &self.step_selection.ids)?;
        let position = selected.last().and_then(|id| item.steps.iter().position(|step| step.id == *id))
            .map_or(item.steps.len(), |index| index + 1);
        (kind.is_direct_desktop() || has_enclosing_loop(&item.steps[..position])).then(|| self.begin_block_intent(item, None, kind).ok()).flatten()
    }

    pub(super) fn apply_catalog_direct(
        &mut self,
        preview: children::Receipt,
        intent: Intent,
        kind: action_draft::Kind,
        cx: &mut Context<Self>,
    ) {
        if !matches!(preview, children::Receipt::Manager { origin: Child::Catalog, .. })
            || !preview.matches(self.selected, self.child)
            || (!matches!(kind, action_draft::Kind::Break | action_draft::Kind::Continue) && !kind.is_direct_desktop())
            || intent.kind != kind
        {
            return;
        }
        let step = authored_step(kind.default_action(), step_fields::Common { repeat: 1, delay: 0 }, Default::default());
        match self.apply_block_intent(None, Some(intent), step, Default::default()) {
            Ok(()) => {
                self.step_table_epoch = Arc::new(());
                self.step_reveal = None;
                if self.child_blocks_manager(cx) { self.dismiss_child(cx); }
            }
            Err(error) => self.status = Some(error),
        }
        cx.notify();
    }

    pub(super) fn begin_block_intent(
        &self,
        item: &MkMacro,
        step: Option<u64>,
        kind: action_draft::Kind,
    ) -> Result<Intent, String> {
        if self
            .draft
            .macros
            .iter()
            .filter(|candidate| candidate.id == item.id)
            .take(2)
            .count()
            != 1
        {
            return Err("The block macro owner is ambiguous.".into());
        }
        let target = if let Some(id) = step {
            let mut matches = item.steps.iter().filter(|step| id != 0 && step.id == id);
            if !matches
                .next()
                .is_some_and(|step| action_draft::Kind::of(&step.action) == Some(kind))
                || matches.next().is_some()
                || (!matches!(kind, action_draft::Kind::Break | action_draft::Kind::Continue)
                    && !analyze_structure(&item.steps)
                        .block_for_marker(id)
                        .is_some_and(|block| block.opener_id == id)
                    && step_fields::unclosed_opener(&item.steps, id).is_none())
            {
                return Err(format!("The selected {} opener is missing or ambiguous.", kind.name()));
            }
            Target::Edit(id)
        } else {
            let physical_ids = physical_selection(&item.steps, &self.step_selection.ids)
                .ok_or("The selected steps changed before the block editor opened.")?;
            Target::Insert {
                selection_epoch: self.step_selection_epoch.clone(),
                physical_ids,
            }
        };
        Ok(Intent {
            kind,
            revision: self.draft.revision().clone(),
            target,
        })
    }

    pub(super) fn apply_block_intent(
        &mut self,
        editor_step: Option<u64>,
        intent: Option<Intent>,
        mut opener: MkStep,
        related: children::activation::RelatedActions,
    ) -> Result<(), String> {
        let Some(intent) = intent.filter(|intent| {
            intent.current(
                self.draft.revision(),
                editor_step,
                &self.step_selection_epoch,
                &self.step_selection.ids,
            )
        }) else {
            return Err("The macro or step selection changed. Reopen the block editor.".into());
        };
        if action_draft::Kind::of(&opener.action) != Some(intent.kind) {
            return Err("The editor no longer contains the original block action.".into());
        }
        if let MkAction::RepeatStart { count } = &opener.action
            && !(1..=MAX_REPEAT_BLOCK_COUNT).contains(count)
        {
            return Err("Repeat count must be a whole number from 1 to 1,000,000.".into());
        }
        let mut candidate = self.draft.clone();
        let owner = self.selected.ok_or("The block macro is no longer selected.")?;
        let selected_after = match intent.target {
            Target::Insert { physical_ids, .. } => {
                if matches!(intent.kind, action_draft::Kind::Break | action_draft::Kind::Continue) || intent.kind.is_direct_desktop() {
                    let item = candidate.macros.iter_mut().find(|item| item.id == owner)
                        .ok_or("The selected macro no longer exists.")?;
                    let id = insert_catalog_direct(&mut item.steps, &physical_ids, opener)?;
                    vec![id]
                } else {
                    let item = candidate.macros.iter().find(|item| item.id == owner)
                        .ok_or("The selected macro no longer exists.")?;
                    let wrap_ids = wrapping_selection(&item.steps, &physical_ids);
                    let insert = match intent.kind {
                        action_draft::Kind::Repeat => insert_repeat_block,
                        action_draft::Kind::If => insert_if_block,
                        action_draft::Kind::While => insert_while_block,
                        _ => return Err("This action has no paired-block editor.".into()),
                    };
                    let receipt = insert(&mut candidate, owner, &wrap_ids, opener)
                        .map_err(|error| error.to_string())?;
                    receipt.boundary_ids.to_vec()
                }
            }
            Target::Edit(id) => {
                let step = candidate.macros.iter_mut().find(|item| item.id == owner)
                    .and_then(|item| {
                        item.steps.iter_mut().find(|step| {
                            step.id == id && action_draft::Kind::of(&step.action) == Some(intent.kind)
                        })
                    })
                    .ok_or("The block opener no longer exists.")?;
                opener.id = step.id;
                opener.enabled = step.enabled;
                opener.breakpoint = step.breakpoint;
                opener.metadata = step.metadata.clone();
                *step = opener;
                vec![id]
            }
        };
        let anchor = *selected_after.first().ok_or("The authored action is unavailable.")?;
        related.insert(&mut candidate, owner, anchor)?;
        self.draft.replace_preserving_step_instances(candidate);
        self.step_selection.replace(selected_after);
        self.step_selection_epoch = Arc::new(());
        self.step_reveal = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_step(id: u64, action: MkAction) -> MkStep {
        let mut step = authored_step(action, step_fields::Common { repeat: 1, delay: 0 }, Default::default());
        step.id = id;
        step
    }

    fn test_document(steps: Vec<MkStep>) -> (MkMacroDocument, u64) {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(&mut document, None).unwrap();
        document.macros[0].steps = steps;
        (document, id)
    }

    #[::core::prelude::v1::test]
    fn mkmacro_ordinary_insert_preserves_physical_anchor_and_rejects_stale_offers() {
        let rows = [9, 2, 48].map(|id| test_step(id, MkAction::Delay(Default::default())));
        let (mut document, macro_id) = test_document(rows.to_vec());
        let revision = Arc::new(());
        let epoch = Arc::new(());
        let selected = BTreeSet::from([2, 9]);
        let intent = OrdinaryInsert::capture(7, macro_id, &revision, &epoch, &rows, &selected).unwrap();
        assert_eq!(intent.position(&rows), Ok(2));
        assert!(intent.current(7, macro_id, &revision, &epoch, &rows, &selected));
        assert!(!intent.current(8, macro_id, &revision, &epoch, &rows, &selected));
        assert!(!intent.current(7, macro_id + 1, &revision, &epoch, &rows, &selected));
        assert!(!intent.current(7, macro_id, &Arc::new(()), &epoch, &rows, &selected));
        assert!(!intent.current(7, macro_id, &revision, &Arc::new(()), &rows, &selected));
        assert!(!intent.current(7, macro_id, &revision, &epoch, &rows, &BTreeSet::from([9, 48])));
        let id = intent.insert(&mut document, test_step(0, MkAction::Return(Default::default()))).unwrap();
        let steps = &document.macros[0].steps;
        assert_eq!(steps.iter().map(|step| step.id).collect::<Vec<_>>(), vec![9, 2, id, 48]);
        assert!(matches!(steps[2].action, MkAction::Return(_)));
        assert_eq!(steps[0], rows[0]);
        assert_eq!(steps[1], rows[1]);
        assert_eq!(steps[3], rows[2]);
        let end = OrdinaryInsert::capture(7, macro_id, &revision, &epoch, steps, &BTreeSet::new()).unwrap();
        assert_eq!(end.position(steps), Ok(steps.len()));
        assert!(OrdinaryInsert::capture(7, macro_id, &revision, &epoch, steps, &BTreeSet::from([999])).is_none());

        let rows = [u64::MAX, 1].map(|id| test_step(id, MkAction::Delay(Default::default())));
        let (mut document, owner) = test_document(rows.to_vec());
        let intent = OrdinaryInsert::capture(8, owner, &revision, &epoch, &rows, &BTreeSet::from([u64::MAX])).unwrap();
        let id = intent.insert(&mut document, test_step(0, MkAction::Return(Default::default()))).unwrap();
        assert_eq!(document.macros[0].steps.iter().map(|s| s.id).collect::<Vec<_>>(), [u64::MAX, id, 1]);
        assert!(![0, 1, u64::MAX].contains(&id));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_repeated_wrapping_expands_only_the_exact_selected_boundary_pair() {
        let (mut document, owner) = test_document(vec![test_step(41, MkAction::Return(Default::default()))]);
        let condition = || multi_launcher::mkmacro::MkCondition::All { conditions: vec![] };
        let first = insert_if_block(&mut document, owner, &[41], test_step(0, MkAction::If(condition()))).unwrap();
        let selected = first.boundary_ids.to_vec();
        let steps = &document.macros[0].steps;
        assert_eq!(wrapping_selection(steps, &selected), vec![selected[0], 41, selected[1]]);
        assert_eq!(wrapping_selection(steps, &[selected[0], 41]), vec![selected[0], 41]);
        assert!(insert_repeat_block(&mut document, owner, &[selected[0], 41], test_step(0, MkAction::RepeatStart { count: 2 })).is_err());
        let wrapped = wrapping_selection(&document.macros[0].steps, &selected);
        let second = insert_repeat_block(&mut document, owner, &wrapped, test_step(0, MkAction::RepeatStart { count: 2 })).unwrap();
        let wrapped = wrapping_selection(&document.macros[0].steps, &second.boundary_ids);
        let third = insert_while_block(&mut document, owner, &wrapped, test_step(0, MkAction::WhileStart { condition: condition() })).unwrap();
        let steps = &document.macros[0].steps;
        assert_eq!(steps.iter().map(|step| step.id).collect::<Vec<_>>(), vec![
            third.boundary_ids[0], second.boundary_ids[0], first.boundary_ids[0], 41,
            first.boundary_ids[1], second.boundary_ids[1], third.boundary_ids[1],
        ]);
        assert!(analyze_structure(steps).diagnostics.is_empty());
        assert!(matches!(steps[3].action, MkAction::Return(_)));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_virtual_desktop_direct_insertion_uses_current_offer() {
        let step = |action| authored_step(action, step_fields::Common { repeat: 1, delay: 0 }, Default::default());
        let mut rows = vec![step(MkAction::Break)];
        rows[0].id = 1;
        let revision = Arc::new(());
        let epoch = Arc::new(());
        let selected = BTreeSet::from([1]);
        let offer = Intent {
            kind: action_draft::Kind::DesktopCreate,
            revision: revision.clone(),
            target: Target::Insert { selection_epoch: epoch.clone(), physical_ids: vec![1] },
        };
        assert!(offer.current(&revision, None, &epoch, &selected));
        assert!(!offer.current(&Arc::new(()), None, &epoch, &selected));
        assert!(!offer.current(&revision, None, &Arc::new(()), &selected));
        let action = action_draft::Kind::DesktopCreate.default_action();
        let id = insert_catalog_direct(&mut rows, &[1], step(action.clone())).unwrap();
        assert_eq!(rows[1].id, id);
        assert_eq!(rows[1].action, action);
        let before = rows.clone();
        assert!(insert_catalog_direct(&mut rows, &[999], step(action)).is_err());
        assert_eq!(rows, before);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_loop_control_context_tracks_nested_blocks() {
        let step = |action| authored_step(action, step_fields::Common { repeat: 1, delay: 0 }, Default::default());
        let rows = [
            MkAction::RepeatStart { count: 2 },
            MkAction::If(multi_launcher::mkmacro::MkCondition::All { conditions: vec![] }),
            MkAction::WhileStart { condition: multi_launcher::mkmacro::MkCondition::All { conditions: vec![] } },
            MkAction::WhileEnd,
            MkAction::EndIf,
            MkAction::RepeatEnd,
        ].map(step);
        assert!(!has_enclosing_loop(&rows[..0]));
        for end in 1..=5 {
            assert!(has_enclosing_loop(&rows[..end]));
        }
        assert!(!has_enclosing_loop(&rows));
        assert!(!has_enclosing_loop(&rows[1..2]));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_loop_control_insertion_checks_scope_and_stale_offer() {
        let step = |action| authored_step(action, step_fields::Common { repeat: 1, delay: 0 }, Default::default());
        let mut rows: Vec<_> = [
            MkAction::RepeatStart { count: 2 },
            MkAction::If(multi_launcher::mkmacro::MkCondition::All { conditions: vec![] }),
            MkAction::EndIf,
            MkAction::RepeatEnd,
        ].into_iter().enumerate().map(|(index, action)| {
            let mut row = step(action);
            row.id = index as u64 + 1;
            row
        }).collect();
        let revision = Arc::new(());
        let epoch = Arc::new(());
        let selected = BTreeSet::from([2]);
        let offer = Intent {
            kind: action_draft::Kind::Break,
            revision: revision.clone(),
            target: Target::Insert { selection_epoch: epoch.clone(), physical_ids: vec![2] },
        };
        assert!(offer.current(&revision, None, &epoch, &selected));
        assert!(!offer.current(&Arc::new(()), None, &epoch, &selected));
        assert!(!offer.current(&revision, None, &Arc::new(()), &selected));
        let id = insert_catalog_direct(&mut rows, &[2], step(MkAction::Break)).unwrap();
        assert_eq!(rows[2].id, id);
        assert_eq!(rows[2].action, MkAction::Break);
        let before = rows.clone();
        assert!(insert_catalog_direct(&mut rows, &[4], step(MkAction::Continue)).is_err());
        assert!(insert_catalog_direct(&mut rows, &[999], step(MkAction::Continue)).is_err());
        assert_eq!(rows, before);
        let id = insert_catalog_direct(&mut rows, &[2], step(MkAction::Continue)).unwrap();
        assert_eq!(rows[2].id, id);
        assert_eq!(rows[2].action, MkAction::Continue);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_repeat_intent_uses_physical_order_and_rejects_changed_selection_or_draft() {
        let common = step_fields::Common {
            repeat: 1,
            delay: 0,
        };
        let fields = action_draft::StepSettings::default();
        let mut rows = [9, 2, 48].map(|id| {
            let mut step =
                authored_step(MkAction::Delay(Default::default()), common, fields.clone());
            step.id = id;
            step
        });
        let selection = BTreeSet::from([2, 9]);
        assert_eq!(physical_selection(&rows, &selection), Some(vec![9, 2]));
        assert_eq!(physical_selection(&rows, &BTreeSet::new()), Some(vec![]));
        rows[2].id = 2;
        assert!(physical_selection(&rows, &selection).is_none());
        let revision = Arc::new(());
        let selection_epoch = Arc::new(());
        let intent = Intent {
            kind: action_draft::Kind::Repeat,
            revision: revision.clone(),
            target: Target::Insert {
                selection_epoch: selection_epoch.clone(),
                physical_ids: vec![9, 2],
            },
        };
        assert!(intent.current(&revision, None, &selection_epoch, &selection));
        assert!(!intent.current(&revision, Some(2), &selection_epoch, &selection));
        assert!(!intent.current(&revision, None, &Arc::new(()), &selection));
        assert!(!intent.current(&Arc::new(()), None, &selection_epoch, &selection));
        assert!(!intent.current(&revision, None, &selection_epoch, &BTreeSet::from([9, 48])));
    }
}
