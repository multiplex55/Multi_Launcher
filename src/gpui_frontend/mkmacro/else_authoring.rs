use super::*;
use multi_launcher::mkmacro::editor_mutation::{
    ElseInsertionTarget, else_insertion_target, insert_else,
};

#[derive(Clone)]
pub(super) struct Intent {
    macro_id: u64,
    revision: Arc<()>,
    selection_epoch: Arc<()>,
    selected: Vec<u64>,
    target: ElseInsertionTarget,
}

impl Intent {
    fn matches(
        &self,
        macro_id: u64,
        revision: &Arc<()>,
        epoch: &Arc<()>,
        selected: &std::collections::BTreeSet<u64>,
    ) -> bool {
        self.macro_id == macro_id
            && Arc::ptr_eq(revision, &self.revision)
            && Arc::ptr_eq(epoch, &self.selection_epoch)
            && self.selected.len() == selected.len()
            && self.selected.iter().all(|id| selected.contains(id))
    }
}

pub(super) fn catalog_matches(query: &str) -> bool {
    ["else", "alternate condition branch", "condition", "logic"]
        .iter()
        .any(|text| text.contains(query))
}

impl Manager {
    pub(super) fn else_intent(&self) -> Option<Intent> {
        if self.child != Child::Catalog {
            return None;
        }
        let item = self.selected()?;
        let selected = repeat_authoring::physical_selection(&item.steps, &self.step_selection.ids)?;
        let target = else_insertion_target(&item.steps, &selected).ok()?;
        Some(Intent {
            macro_id: item.id,
            revision: self.draft.revision().clone(),
            selection_epoch: self.step_selection_epoch.clone(),
            selected,
            target,
        })
    }

    pub(super) fn apply_else(
        &mut self,
        preview: children::Receipt,
        intent: Intent,
        cx: &mut Context<Self>,
    ) {
        let children::Receipt::Manager { macro_id, origin: Child::Catalog } = preview else { return; };
        if !preview.matches(self.selected, self.child)
            || !intent.matches(
                macro_id,
                self.draft.revision(),
                &self.step_selection_epoch,
                &self.step_selection.ids,
            )
        {
            return;
        }
        let mut candidate = self.draft.clone();
        match insert_else(
            &mut candidate,
            intent.macro_id,
            &intent.selected,
            intent.target,
        ) {
            Ok(id) => {
                self.draft.replace_preserving_step_instances(candidate);
                self.step_selection.replace([id]);
                self.step_selection_epoch = Arc::new(());
                self.step_table_epoch = Arc::new(());
                self.step_reveal = None;
                if self.child_blocks_manager(cx) {
                    self.dismiss_child(cx);
                }
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_else_catalog_scope_rejects_changed_selection_draft_or_owner() {
    use std::collections::BTreeSet;
    let settings = action_draft::StepSettings::default();
    let common = step_fields::Common {
        repeat: 1,
        delay: 0,
    };
    let rows = [
        MkAction::If(multi_launcher::mkmacro::MkCondition::All { conditions: vec![] }),
        MkAction::Delay(Default::default()),
        MkAction::EndIf,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, action)| {
        let mut step = repeat_authoring::authored_step(action, common, settings.clone());
        step.id = index as u64 + 1;
        step
    })
    .collect::<Vec<_>>();
    let revision = Arc::new(());
    let selection_epoch = Arc::new(());
    let intent = Intent {
        macro_id: 9,
        revision: revision.clone(),
        selection_epoch: selection_epoch.clone(),
        selected: vec![2],
        target: else_insertion_target(&rows, &[2]).unwrap(),
    };
    let selected = BTreeSet::from([2]);
    assert!(intent.matches(9, &revision, &selection_epoch, &selected));
    assert!(!intent.matches(7, &revision, &selection_epoch, &selected));
    assert!(!intent.matches(9, &Arc::new(()), &selection_epoch, &selected));
    assert!(!intent.matches(9, &revision, &Arc::new(()), &selected));
    assert!(!intent.matches(9, &revision, &selection_epoch, &BTreeSet::from([3])));
    assert!(catalog_matches("alternate"));
    assert!(!catalog_matches("repeat"));
}
