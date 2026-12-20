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
        match self.apply_block_intent(None, Some(intent), step) {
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
                        .is_some_and(|block| block.opener_id == id))
            {
                return Err(format!("The selected {} opener is no longer a complete block.", kind.name()));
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
        match intent.target {
            Target::Insert { physical_ids, .. } => {
                let owner = self
                    .selected
                    .ok_or("The block macro is no longer selected.")?;
                let mut candidate = self.draft.clone();
                if matches!(intent.kind, action_draft::Kind::Break | action_draft::Kind::Continue) || intent.kind.is_direct_desktop() {
                    let item = candidate.macros.iter_mut().find(|item| item.id == owner)
                        .ok_or("The selected macro no longer exists.")?;
                    let id = insert_catalog_direct(&mut item.steps, &physical_ids, opener)?;
                    self.draft.replace_preserving_step_instances(candidate);
                    self.step_selection.replace([id]);
                    self.step_selection_epoch = Arc::new(());
                    return Ok(());
                }
                let insert = match intent.kind {
                    action_draft::Kind::Repeat => insert_repeat_block,
                    action_draft::Kind::If => insert_if_block,
                    action_draft::Kind::While => insert_while_block,
                    _ => return Err("This action has no paired-block editor.".into()),
                };
                let receipt = insert(&mut candidate, owner, &physical_ids, opener)
                    .map_err(|error| error.to_string())?;
                self.draft.replace_preserving_step_instances(candidate);
                self.step_selection.replace(receipt.boundary_ids);
                self.step_selection_epoch = Arc::new(());
            }
            Target::Edit(id) => {
                let step = self
                    .selected_mut()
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
                self.step_selection.replace([id]);
                self.step_selection_epoch = Arc::new(());
                self.step_reveal = None;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
