use super::*;
use multi_launcher::mkmacro::{
    analyze_structure,
    editor_mutation::{MAX_REPEAT_BLOCK_COUNT, insert_if_block, insert_repeat_block, insert_while_block},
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
                || !analyze_structure(&item.steps)
                    .block_for_marker(id)
                    .is_some_and(|block| block.opener_id == id)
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
