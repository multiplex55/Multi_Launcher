//! Contextual closing markers for incomplete blocks in the action catalog.
use super::*;
use multi_launcher::mkmacro::{
    MkBlockKind, MkBlockMarker, StructureDiagnosticKind, analyze_structure,
};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Target {
    kind: MkBlockKind,
    opener: u64,
    after: Option<u64>,
}

/// Resolve the innermost open block at the insertion point. A closer may
/// repair that block only if it is also unclosed in the complete document.
fn target(steps: &[MkStep], selected: &[u64], kind: MkBlockKind) -> Option<Target> {
    let mut ids = HashSet::new();
    if !steps.iter().all(|step| step.id != 0 && ids.insert(step.id)) {
        return None;
    }
    let mut position = 0;
    for id in selected {
        let offset = steps[position..].iter().position(|step| step.id == *id)?;
        position += offset + 1;
    }
    if selected.is_empty() {
        position = steps.len();
    }
    let prefix = analyze_structure(&steps[..position]);
    let open = prefix.diagnostics.iter()
        .filter(|issue| issue.kind == StructureDiagnosticKind::UnclosedOpener)
        .last()?;
    if steps[open.index].action.block_marker() != Some(MkBlockMarker::Open(kind)) {
        return None;
    }
    let full = analyze_structure(steps);
    let unclosed = full.diagnostics.iter().any(|issue| {
        issue.step_id == open.step_id && issue.kind == StructureDiagnosticKind::UnclosedOpener
    });
    if !unclosed {
        return None;
    }
    // A closer inserted before an existing Else must not transfer that Else to
    // another unfinished If.
    if else_owners(steps, None) != else_owners(steps, Some((position, kind))) {
        return None;
    }
    Some(Target { kind, opener: open.step_id, after: selected.last().copied() })
}

fn closing_action(kind: MkBlockKind) -> MkAction {
    match kind {
        MkBlockKind::If => MkAction::EndIf,
        MkBlockKind::Repeat => MkAction::RepeatEnd,
        MkBlockKind::While => MkAction::WhileEnd,
    }
}

/// Include unfinished If blocks when recording which opener owns each Else.
/// Complete-block analysis alone cannot detect an Else moving between drafts.
fn else_owners(steps: &[MkStep], insertion: Option<(usize, MkBlockKind)>) -> Vec<(u64, Option<u64>, bool)> {
    let mut stack: Vec<(MkBlockKind, u64, bool)> = Vec::new();
    let mut owners = Vec::new();
    for index in 0..=steps.len() {
        if let Some((at, kind)) = insertion {
            if at == index && stack.last().is_some_and(|top| top.0 == kind) {
                stack.pop();
            }
        }
        let Some(step) = steps.get(index) else { break; };
        match step.action.block_marker() {
            Some(MkBlockMarker::Open(kind)) => stack.push((kind, step.id, false)),
            Some(MkBlockMarker::Else) => match stack.last_mut() {
                Some((MkBlockKind::If, id, has_else)) => {
                    owners.push((step.id, Some(*id), !*has_else));
                    *has_else = true;
                }
                _ => owners.push((step.id, None, false)),
            },
            Some(MkBlockMarker::Close(kind)) if stack.last().is_some_and(|top| top.0 == kind) => {
                stack.pop();
            }
            _ => {}
        }
    }
    owners
}

/// Publish only the new marker, retaining all existing rows and relationships.
fn insert(
    document: &mut MkMacroDocument,
    macro_id: u64,
    selected: &[u64],
    issued: Target,
) -> Result<u64, &'static str> {
    let mut owners = document.macros.iter().enumerate()
        .filter(|(_, item)| macro_id != 0 && item.id == macro_id);
    let (index, item) = owners.next().ok_or("The selected macro no longer exists.")?;
    if owners.next().is_some() || target(&item.steps, selected, issued.kind) != Some(issued) {
        return Err("The block or insertion position changed.");
    }
    let position = match issued.after {
        Some(id) => item.steps.iter().position(|step| step.id == id)
            .ok_or("The insertion position changed.")? + 1,
        None => item.steps.len(),
    };
    let id = document.macros.iter()
        .flat_map(|item| std::iter::once(item.id).chain(item.steps.iter().map(|step| step.id)))
        .max().unwrap_or(0).checked_add(1).ok_or("No fresh step ID is available.")?;
    let before = analyze_structure(&item.steps);
    let mut candidate = item.steps.clone();
    candidate.insert(position, MkStep {
        id,
        enabled: true,
        breakpoint: false,
        repeat: 1,
        delay_after_ms: 0,
        on_error: Default::default(),
        metadata: Default::default(),
        action: closing_action(issued.kind),
    });
    let after = analyze_structure(&candidate);
    let paired = after.block_for_marker(id).is_some_and(|block| {
        block.opener_id == issued.opener && block.closer_id == id && block.kind == issued.kind
    });
    let existing_blocks_unchanged = after.blocks.len() == before.blocks.len() + 1
        && before.blocks.iter().all(|old| {
            after.block_for_marker(old.opener_id).is_some_and(|new| {
                new.opener_id == old.opener_id && new.kind == old.kind
                    && new.closer_id == old.closer_id
                    && new.else_marker.map(|(id, _)| id) == old.else_marker.map(|(id, _)| id)
            })
        });
    let retained_issues: Vec<_> = before.diagnostics.iter().filter(|issue| {
        !(issue.step_id == issued.opener && issue.kind == StructureDiagnosticKind::UnclosedOpener)
    }).collect();
    let existing_issues_unchanged = after.diagnostics.len() == retained_issues.len()
        && retained_issues.iter().all(|old| after.diagnostics.iter().any(|new| {
            new.step_id == old.step_id && new.kind == old.kind
        }));
    if !paired || !existing_blocks_unchanged || !existing_issues_unchanged
        || else_owners(&item.steps, None) != else_owners(&candidate, None)
    {
        return Err("The closing marker would change another block.");
    }
    document.macros[index].steps = candidate;
    Ok(id)
}

#[derive(Clone)]
pub(super) struct Intent {
    macro_id: u64,
    revision: Arc<()>,
    selection_epoch: Arc<()>,
    selected: Vec<u64>,
    target: Target,
}

impl Intent {
    fn matches(
        &self, macro_id: u64, revision: &Arc<()>, selection_epoch: &Arc<()>,
        selected: &[u64], steps: &[MkStep],
    ) -> bool {
        self.macro_id == macro_id
            && Arc::ptr_eq(&self.revision, revision)
            && Arc::ptr_eq(&self.selection_epoch, selection_epoch)
            && self.selected.as_slice() == selected
            && target(steps, selected, self.target.kind) == Some(self.target)
    }

    fn current(&self, manager: &Manager) -> bool {
        manager.child == Child::Catalog && manager.selected == Some(self.macro_id)
            && manager.selected().is_some_and(|item| {
                repeat_authoring::physical_selection(&item.steps, &manager.step_selection.ids)
                    .is_some_and(|selected| self.matches(
                        item.id, manager.draft.revision(), &manager.step_selection_epoch,
                        &selected, &item.steps,
                    ))
            })
    }
}

impl Manager {
    fn terminator_intent(&self, kind: MkBlockKind) -> Option<Intent> {
        if self.child != Child::Catalog {
            return None;
        }
        let item = self.selected()?;
        if item.id == 0 || self.draft.macros.iter().filter(|m| m.id == item.id).count() != 1 {
            return None;
        }
        let selected = repeat_authoring::physical_selection(&item.steps, &self.step_selection.ids)?;
        Some(Intent {
            macro_id: item.id,
            revision: self.draft.revision().clone(),
            selection_epoch: self.step_selection_epoch.clone(),
            target: target(&item.steps, &selected, kind)?,
            selected,
        })
    }

    pub(super) fn apply_catalog_terminator(
        &mut self, receipt: Receipt, intent: Intent, cx: &mut Context<Self>,
    ) {
        if !receipt.matches(self.selected, self.child) || !intent.current(self) {
            return;
        }
        let mut candidate = self.draft.clone();
        match insert(&mut candidate, intent.macro_id, &intent.selected, intent.target) {
            Ok(id) => {
                self.draft.replace_preserving_step_instances(candidate);
                self.step_selection.replace([id]);
                self.step_selection_epoch = Arc::new(());
                self.step_table_epoch = Arc::new(());
                self.step_reveal = None;
                self.status = None;
                if self.child_blocks_manager(cx) {
                    self.dismiss_child(cx);
                }
            }
            Err(error) => self.status = Some(error.into()),
        }
        cx.notify();
    }
}

impl Pane {
    pub(super) fn terminator_button(
        &self, kind: MkBlockKind, disabled: bool, cx: &mut Context<Self>,
    ) -> Button {
        let (id, label) = match kind {
            MkBlockKind::If => ("mkmacro-catalog-end-if", "End If"),
            MkBlockKind::Repeat => ("mkmacro-catalog-end-repeat", "End Repeat"),
            MkBlockKind::While => ("mkmacro-catalog-end-while", "End While"),
        };
        let intent = if disabled { None } else {
            self.manager.upgrade().and_then(|manager| manager.read(cx).terminator_intent(kind))
        };
        let offer = self.catalog_offer.clone();
        let mount = self.mount.clone();
        let enabled = intent.is_some() && offer.is_some();
        Button::new(id).label(label).small().h(px(28.))
            .disabled(!enabled).tab_stop(enabled)
            .on_click(cx.listener(move |pane, _, window, cx| {
                if let (Some(intent), Some(offer)) = (intent.clone(), offer.clone()) {
                    pane.deliver(Action::InsertTerminator(intent, offer, mount.clone()), window, cx);
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, action: MkAction) -> MkStep {
        MkStep {
            id, action, enabled: true, breakpoint: false, repeat: 1, delay_after_ms: 0,
            on_error: Default::default(), metadata: Default::default(),
        }
    }

    fn opening(kind: MkBlockKind) -> MkAction {
        let condition = multi_launcher::mkmacro::MkCondition::All { conditions: vec![] };
        match kind {
            MkBlockKind::If => MkAction::If(condition),
            MkBlockKind::Repeat => MkAction::RepeatStart { count: 2 },
            MkBlockKind::While => MkAction::WhileStart { condition },
        }
    }

    fn document(steps: Vec<MkStep>) -> (MkMacroDocument, u64) {
        let mut document = MkMacroDocument::default();
        let id = multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(
            &mut document, None,
        ).unwrap();
        document.macros[0].steps = steps;
        (document, id)
    }

    #[::core::prelude::v1::test]
    fn matching_terminators_repair_only_the_open_block_at_the_selected_position() {
        for kind in [MkBlockKind::If, MkBlockKind::Repeat, MkBlockKind::While] {
            let steps = vec![
                row(10, opening(kind)),
                row(20, MkAction::Delay(Default::default())),
                row(30, MkAction::Delay(Default::default())),
            ];
            let (mut doc, owner) = document(steps.clone());
            let issued = target(&steps, &[20], kind).unwrap();
            let id = insert(&mut doc, owner, &[20], issued).unwrap();
            let result = &doc.macros[0].steps;
            assert_eq!(result[0], steps[0]);
            assert_eq!(result[1], steps[1]);
            assert_eq!(result[2].id, id);
            assert_eq!(result[2].action, closing_action(kind));
            assert_eq!(result[3], steps[2]);
            assert!(analyze_structure(result).diagnostics.is_empty());
            assert!(target(result, &[20], kind).is_none());
            assert!(insert(&mut doc, owner, &[20], issued).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn nested_closers_follow_the_innermost_open_block_and_preserve_existing_issues() {
        let steps = vec![
            row(1, MkAction::EndIf),
            row(2, opening(MkBlockKind::If)),
            row(3, MkAction::Else),
            row(4, opening(MkBlockKind::Repeat)),
            row(5, opening(MkBlockKind::While)),
        ];
        assert!(target(&steps, &[5], MkBlockKind::If).is_none());
        assert!(target(&steps, &[5], MkBlockKind::Repeat).is_none());
        let (mut doc, owner) = document(steps);
        let while_target = target(&doc.macros[0].steps, &[], MkBlockKind::While).unwrap();
        let while_end = insert(&mut doc, owner, &[], while_target).unwrap();
        let repeat_target = target(&doc.macros[0].steps, &[while_end], MkBlockKind::Repeat).unwrap();
        let repeat_end = insert(&mut doc, owner, &[while_end], repeat_target).unwrap();
        let if_target = target(&doc.macros[0].steps, &[repeat_end], MkBlockKind::If).unwrap();
        insert(&mut doc, owner, &[repeat_end], if_target).unwrap();
        let analysis = analyze_structure(&doc.macros[0].steps);
        assert_eq!(analysis.blocks.len(), 3);
        assert_eq!(analysis.diagnostics.len(), 1);
        assert_eq!(analysis.diagnostics[0].step_id, 1);
        assert_eq!(analysis.diagnostics[0].kind, StructureDiagnosticKind::UnmatchedCloser);
    }

    #[::core::prelude::v1::test]
    fn closing_before_an_else_cannot_reassign_it_to_an_outer_unclosed_if() {
        let steps = vec![
            row(1, opening(MkBlockKind::If)),
            row(2, opening(MkBlockKind::If)),
            row(3, MkAction::Else),
            row(4, MkAction::Delay(Default::default())),
        ];
        let (mut doc, owner) = document(steps.clone());
        assert!(target(&steps, &[2], MkBlockKind::If).is_none());
        let issued = Target { kind: MkBlockKind::If, opener: 2, after: Some(2) };
        let before = doc.clone();
        assert!(insert(&mut doc, owner, &[2], issued).is_err());
        assert_eq!(doc, before);
        assert_eq!(else_owners(&steps, None), vec![(3, Some(2), true)]);
    }

    #[::core::prelude::v1::test]
    fn duplicate_stale_and_exhausted_targets_leave_the_document_unchanged() {
        let steps = vec![row(8, opening(MkBlockKind::If)), row(9, MkAction::Else)];
        let (mut doc, owner) = document(steps.clone());
        let issued = target(&steps, &[9], MkBlockKind::If).unwrap();
        let revision = Arc::new(());
        let epoch = Arc::new(());
        let intent = Intent {
            macro_id: owner, revision: revision.clone(), selection_epoch: epoch.clone(),
            selected: vec![9], target: issued,
        };
        assert!(intent.matches(owner, &revision, &epoch, &[9], &steps));
        assert!(!intent.matches(owner, &Arc::new(()), &epoch, &[9], &steps));
        assert!(!intent.matches(owner, &revision, &Arc::new(()), &[9], &steps));
        assert!(!intent.matches(owner, &revision, &epoch, &[8], &steps));
        doc.macros.push(doc.macros[0].clone());
        let before = doc.clone();
        assert!(insert(&mut doc, owner, &[9], issued).is_err());
        assert_eq!(doc, before);
        doc.macros.pop();
        doc.macros[0].steps.push(row(9, MkAction::Delay(Default::default())));
        let before = doc.clone();
        assert!(insert(&mut doc, owner, &[9], issued).is_err());
        assert_eq!(doc, before);
        doc.macros[0].steps.pop();
        doc.macros[0].steps.push(row(u64::MAX, MkAction::Delay(Default::default())));
        let before = doc.clone();
        assert!(insert(&mut doc, owner, &[9], issued).is_err());
        assert_eq!(doc, before);
    }
}
