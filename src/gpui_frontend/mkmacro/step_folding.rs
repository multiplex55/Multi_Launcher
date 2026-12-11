use multi_launcher::mkmacro::{
    MkBlockKind, MkMacroDocument, MkStep, StructuralBlock, StructureAnalysis, analyze_structure,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
struct BlockIdentity {
    kind: MkBlockKind,
    closer: u64,
    else_marker: Option<u64>,
}

impl From<&StructuralBlock> for BlockIdentity {
    fn from(block: &StructuralBlock) -> Self {
        Self {
            kind: block.kind,
            closer: block.closer_id,
            else_marker: block.else_marker.map(|(id, _)| id),
        }
    }
}

#[derive(Default)]
pub(super) struct Folds {
    collapsed: BTreeMap<(u64, u64), BlockIdentity>,
    pruned: Option<Arc<()>>,
}

pub(super) struct Row {
    pub source_index: usize,
    pub visible_index: usize,
    pub depth: usize,
    pub block: Option<Disclosure>,
}

pub(super) struct Disclosure {
    pub block: StructuralBlock,
    pub collapsed: bool,
}

fn has_unique_ids(steps: &[MkStep]) -> bool {
    let mut ids = BTreeSet::new();
    steps.iter().all(|step| step.id != 0 && ids.insert(step.id))
}

fn foldable(analysis: &StructureAnalysis, opener: u64) -> Option<&StructuralBlock> {
    analysis.block_for_marker(opener).filter(|block| {
        block.opener_id == opener
            && matches!(block.kind, MkBlockKind::If | MkBlockKind::Repeat | MkBlockKind::While)
            && !analysis
                .diagnostics
                .iter()
                .any(|entry| block.range.contains(&entry.index))
    })
}

impl Folds {
    pub(super) fn reconcile(&mut self, document: &MkMacroDocument, epoch: &Arc<()>) {
        if self
            .pruned
            .as_ref()
            .is_some_and(|pruned| Arc::ptr_eq(pruned, epoch))
        {
            return;
        }
        self.pruned = Some(epoch.clone());
        if self.collapsed.is_empty() {
            return;
        }
        let mut analyzed = BTreeMap::new();
        self.collapsed.retain(|(macro_id, opener), identity| {
            let analysis = analyzed.entry(*macro_id).or_insert_with(|| {
                document
                    .macros
                    .iter()
                    .find(|item| item.id == *macro_id)
                    .filter(|item| has_unique_ids(&item.steps))
                    .map(|item| analyze_structure(&item.steps))
            });
            analysis
                .as_ref()
                .and_then(|analysis| foldable(analysis, *opener))
                .is_some_and(|block| BlockIdentity::from(block) == *identity)
        });
    }

    pub(super) fn project(&self, macro_id: u64, steps: &[MkStep], flat: bool) -> Vec<Row> {
        if flat {
            return (0..steps.len())
                .map(|index| Row {
                    source_index: index,
                    visible_index: index,
                    depth: 0,
                    block: None,
                })
                .collect();
        }
        let analysis = analyze_structure(steps);
        let unique = has_unique_ids(steps);
        let mut rows = Vec::new();
        let mut index = 0;
        while let Some(step) = analysis.steps.get(index) {
            let block = unique.then(|| foldable(&analysis, step.step_id)).flatten();
            let collapsed = block.is_some_and(|block| {
                self.collapsed.get(&(macro_id, block.opener_id))
                    == Some(&BlockIdentity::from(block))
            });
            rows.push(Row {
                source_index: index,
                visible_index: rows.len(),
                depth: step.depth,
                block: block.cloned().map(|block| Disclosure { block, collapsed }),
            });
            index = if collapsed {
                block.map_or(index + 1, |block| block.closer_index + 1)
            } else {
                index + 1
            };
        }
        rows
    }

    pub(super) fn expand_ancestors(&mut self, macro_id: u64, steps: &[MkStep], target: usize) {
        if !self.collapsed.keys().any(|(owner, _)| *owner == macro_id) {
            return;
        }
        let analysis = analyze_structure(steps);
        for block in &analysis.blocks {
            if block.opener_index < target
                && target <= block.closer_index
                && self.collapsed.get(&(macro_id, block.opener_id)) == Some(&BlockIdentity::from(block))
            {
                self.collapsed.remove(&(macro_id, block.opener_id));
            }
        }
    }

    /// Remap a hidden selection primary to its outermost collapsed opener while
    /// retaining the complete selected ID set, matching stock fold behavior.
    pub(super) fn visible_primary(&self, macro_id: u64, id: u64, steps: &[MkStep]) -> u64 {
        let analysis = analyze_structure(steps);
        let Some(step) = analysis.step(id) else {
            return id;
        };
        analysis
            .blocks
            .iter()
            .find(|block| {
                block.opener_index < step.index
                    && step.index <= block.closer_index
                    && self.collapsed.get(&(macro_id, block.opener_id))
                        == Some(&BlockIdentity::from(*block))
                    && foldable(&analysis, block.opener_id).is_some()
            })
            .map_or(id, |block| block.opener_id)
    }

    pub(super) fn toggle(&mut self, macro_id: u64, steps: &[MkStep], issued: &Disclosure) -> bool {
        if !has_unique_ids(steps) {
            return false;
        }
        let analysis = analyze_structure(steps);
        let Some(block) = foldable(&analysis, issued.block.opener_id) else {
            return false;
        };
        let key = (macro_id, block.opener_id);
        let identity = BlockIdentity::from(block);
        let collapsed = self.collapsed.get(&key) == Some(&identity);
        if *block != issued.block || collapsed != issued.collapsed {
            return false;
        }
        // A delayed nested disclosure cannot change state after a parent hid it.
        if analysis.blocks.iter().any(|parent| {
            parent.opener_index < block.opener_index
                && block.opener_index <= parent.closer_index
                && foldable(&analysis, parent.opener_id).is_some()
                && self.collapsed.get(&(macro_id, parent.opener_id))
                    == Some(&BlockIdentity::from(parent))
        }) {
            return false;
        }
        if collapsed {
            self.collapsed.remove(&key);
        } else {
            self.collapsed.insert(key, identity);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Folds;
    use multi_launcher::mkmacro::{MkAction, MkCondition, MkStep};

    fn steps(actions: impl IntoIterator<Item = MkAction>) -> Vec<MkStep> {
        actions
            .into_iter()
            .enumerate()
            .map(|(index, action)| MkStep {
                id: index as u64 + 1,
                enabled: true,
                breakpoint: false,
                repeat: 1,
                delay_after_ms: 0,
                on_error: Default::default(),
                metadata: Default::default(),
                action,
            })
            .collect()
    }

    #[test]
    fn mkmacro_read_only_fold_preserves_nested_state_and_physical_rows() {
        let steps = steps([
            MkAction::If(MkCondition::All { conditions: vec![] }),
            MkAction::RepeatStart { count: 2 },
            MkAction::Delay(Default::default()),
            MkAction::RepeatEnd,
            MkAction::Else,
            MkAction::Delay(Default::default()),
            MkAction::EndIf,
            MkAction::Delay(Default::default()),
        ]);
        let mut folds = Folds::default();
        let rows = folds.project(7, &steps, false);
        assert_eq!(rows[2].depth, 2);
        let nested = rows[1].block.as_ref().unwrap();
        assert!(folds.toggle(7, &steps, nested));
        assert!(!folds.toggle(7, &steps, nested));
        assert!(folds.toggle(7, &steps, rows[0].block.as_ref().unwrap()));
        let rows = folds.project(7, &steps, false);
        assert_eq!(
            rows.iter().map(|row| row.source_index).collect::<Vec<_>>(),
            [0, 7]
        );
        assert_eq!(rows[1].visible_index, 1);
        assert_eq!(folds.project(8, &steps, false).len(), steps.len());
        assert!(folds.toggle(7, &steps, rows[0].block.as_ref().unwrap()));
        assert_eq!(
            folds
                .project(7, &steps, false)
                .iter()
                .map(|row| row.source_index)
                .collect::<Vec<_>>(),
            [0, 1, 4, 5, 6, 7]
        );
    }

    #[test]
    fn mkmacro_fold_from_else_maps_primary_to_opener_and_restores_on_expand() {
        let steps = steps([
            MkAction::If(MkCondition::All { conditions: vec![] }),
            MkAction::Delay(Default::default()),
            MkAction::Else,
            MkAction::Delay(Default::default()),
            MkAction::EndIf,
            MkAction::Delay(Default::default()),
        ]);
        let mut folds = Folds::default();
        let initial = folds.project(7, &steps, false);
        let if_disclosure = initial[0].block.as_ref().unwrap();
        assert!(folds.toggle(7, &steps, if_disclosure));
        assert_eq!(folds.visible_primary(7, 3, &steps), 1);
        assert_eq!(
            folds
                .project(7, &steps, false)
                .iter()
                .map(|row| row.source_index)
                .collect::<Vec<_>>(),
            [0, 5]
        );

        let collapsed = folds.project(7, &steps, false);
        assert!(folds.toggle(7, &steps, collapsed[0].block.as_ref().unwrap()));
        assert_eq!(folds.visible_primary(7, 3, &steps), 3);
        assert_eq!(folds.project(7, &steps, false).len(), steps.len());
    }

    #[test]
    fn mkmacro_diagnostic_navigation_expands_only_the_target_ancestors() {
        let steps = steps([
            MkAction::If(MkCondition::All { conditions: vec![] }),
            MkAction::RepeatStart { count: 2 },
            MkAction::Delay(Default::default()),
            MkAction::RepeatEnd,
            MkAction::EndIf,
            MkAction::RepeatStart { count: 2 },
            MkAction::Delay(Default::default()),
            MkAction::RepeatEnd,
        ]);
        let mut folds = Folds::default();
        let rows = folds.project(7, &steps, false);
        for index in [1, 0, 5] {
            assert!(folds.toggle(7, &steps, rows[index].block.as_ref().unwrap()));
        }
        folds.expand_ancestors(8, &steps, 2);
        assert_eq!(folds.project(7, &steps, false).len(), 2);
        folds.expand_ancestors(7, &steps, 2);
        let visible = folds.project(7, &steps, false).into_iter().map(|row| row.source_index).collect::<Vec<_>>();
        assert_eq!(visible, [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn mkmacro_read_only_fold_refuses_invalid_or_replaced_structure() {
        let mut steps = steps([
            MkAction::RepeatStart { count: 2 },
            MkAction::Delay(Default::default()),
            MkAction::RepeatEnd,
        ]);
        let mut folds = Folds::default();
        let rows = folds.project(7, &steps, false);
        let issued = rows[0].block.as_ref().unwrap();
        steps[2].id = 44;
        assert!(!folds.toggle(7, &steps, issued));
        steps[2].action = MkAction::EndIf;
        let rows = folds.project(7, &steps, false);
        assert_eq!(rows.len(), steps.len());
        assert!(rows.iter().all(|row| row.block.is_none()));
        assert!(!folds.toggle(7, &steps, issued));
    }
}
