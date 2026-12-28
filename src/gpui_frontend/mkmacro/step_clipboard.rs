use super::*;
use multi_launcher::mkmacro::editor_mutation::{
    InsertionAnchor, copy_fragment, delete_selection, insert_fragment, normalize_selection,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Copy,
    Cut,
    Paste,
}

#[derive(Default)]
pub(super) struct Clipboard {
    fragment: Vec<MkStep>,
    pub(super) epoch: Arc<()>,
}

enum Change {
    Copy(Vec<MkStep>),
    Cut {
        fragment: Vec<MkStep>,
        steps: Vec<MkStep>,
        selected: Vec<u64>,
    },
    Paste {
        steps: Vec<MkStep>,
        selected: Vec<u64>,
    },
}

impl Clipboard {
    pub(super) fn has_steps(&self) -> bool {
        !self.fragment.is_empty()
    }

    fn set(&mut self, fragment: Vec<MkStep>) {
        self.fragment = fragment;
        self.epoch = Arc::new(());
    }

    fn prepare(
        &self,
        command: Command,
        steps: &[MkStep],
        selection: &step_fields::Selection,
    ) -> Result<Change, String> {
        match command {
            Command::Copy | Command::Cut => {
                if selection.ids.is_empty() {
                    return Err("Select one or more steps".into());
                }
                let fragment =
                    copy_fragment(steps, &selection.ids).map_err(|error| error.to_string())?;
                if command == Command::Copy {
                    return Ok(Change::Copy(fragment));
                }
                let mut candidate = steps.to_vec();
                let fallback = delete_selection(&mut candidate, &selection.ids)
                    .map_err(|error| error.to_string())?;
                Ok(Change::Cut {
                    fragment,
                    steps: candidate,
                    selected: fallback.into_iter().collect(),
                })
            }
            Command::Paste => {
                if !self.has_steps() {
                    return Err("The MkMacro step clipboard is empty".into());
                }
                let anchor = if let Some(primary) = selection.primary {
                    normalize_selection(steps, &std::collections::BTreeSet::from([primary]))
                        .map_err(|error| error.to_string())?
                        .ids
                        .last()
                        .copied()
                        .map_or(InsertionAnchor::End, InsertionAnchor::After)
                } else {
                    InsertionAnchor::End
                };
                let mut candidate = steps.to_vec();
                let inserted = insert_fragment(&mut candidate, &self.fragment, anchor)
                    .map_err(|error| error.to_string())?;
                Ok(Change::Paste {
                    steps: candidate,
                    selected: inserted.inserted_ids,
                })
            }
        }
    }
}

impl Manager {
    pub(super) fn run_step_clipboard(
        &mut self,
        command: Command,
        macro_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected != Some(macro_id)
            || !self.live(&self.mount, window)
            || !window.is_window_active()
            || !self.authoring_unblocked(cx)
            || self.preserves_numeric_text(cx)
            || self.pending_playback_value(cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
        {
            return false;
        }
        let mut candidates = self
            .draft
            .macros
            .iter()
            .enumerate()
            .filter(|(_, item)| item.id == macro_id && macro_id != 0);
        let Some((owner, item)) = candidates.next() else {
            return false;
        };
        if candidates.next().is_some() {
            return false;
        }
        match self
            .step_clipboard
            .prepare(command, &item.steps, &self.step_selection)
        {
            Ok(Change::Copy(fragment)) => self.step_clipboard.set(fragment),
            Ok(Change::Cut {
                fragment,
                steps,
                selected,
            }) => {
                self.draft.macros[owner].steps = steps;
                self.draft.reconcile_step_instances();
                self.step_clipboard.set(fragment);
                self.finish_step_clipboard_edit(macro_id, selected, false, window, cx);
            }
            Ok(Change::Paste { steps, selected }) => {
                self.draft.macros[owner].steps = steps;
                self.draft.reconcile_step_instances();
                self.finish_step_clipboard_edit(macro_id, selected, true, window, cx);
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return true;
            }
        }
        self.status = None;
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Change, Clipboard, Command, MkAction, MkStep, step_fields::Selection};
    use multi_launcher::mkmacro::{MkTextMode, MkTextPayload};
    use std::sync::Arc;

    fn row(id: u64, text: &str) -> MkStep {
        MkStep {
            id,
            enabled: true,
            breakpoint: true,
            repeat: 2,
            delay_after_ms: 40,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Text(MkTextPayload {
                text: text.into(),
                mode: MkTextMode::Type,
            }),
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_internal_clipboard_copies_exact_payload_and_rekeys_paste_after_primary() {
        let steps = [row(23, "Alpha"), row(8, "Café"), row(19, "Delta")];
        let mut selection = Selection::default();
        selection.replace([19, 23]);
        let mut clipboard = Clipboard::default();
        let Change::Copy(fragment) = clipboard
            .prepare(Command::Copy, &steps, &selection)
            .unwrap()
        else {
            panic!("expected copy");
        };
        assert_eq!(fragment, [steps[0].clone(), steps[2].clone()]);
        clipboard.set(fragment.clone());
        let prior = clipboard.epoch.clone();
        selection.replace([8, 19]);
        let Change::Paste {
            steps: candidate,
            selected,
        } = clipboard
            .prepare(Command::Paste, &steps, &selection)
            .unwrap()
        else {
            panic!("expected paste");
        };
        assert_eq!(&candidate[..2], &steps[..2]);
        assert_eq!(candidate[4], steps[2]);
        assert_eq!(selected.len(), 2);
        for (index, id) in selected.iter().enumerate() {
            assert!(![23, 8, 19].contains(id));
            let mut expected = fragment[index].clone();
            expected.id = *id;
            assert_eq!(candidate[2 + index], expected);
        }
        assert_eq!(clipboard.fragment, fragment);
        assert!(Arc::ptr_eq(&clipboard.epoch, &prior));
        selection.clear();
        assert!(clipboard.prepare(Command::Paste, &[], &selection).is_ok());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_internal_cut_prepares_atomically_and_refuses_stale_ids() {
        let steps = [row(11, "One"), row(22, "Two"), row(33, "Three")];
        let mut clipboard = Clipboard::default();
        clipboard.set(vec![row(81, "Previous")]);
        let mut selection = Selection::default();
        selection.replace([11, 99]);
        assert!(clipboard.prepare(Command::Cut, &steps, &selection).is_err());
        assert_eq!(clipboard.fragment, [row(81, "Previous")]);
        assert_eq!(steps.len(), 3);
        selection.replace([11, 22]);
        let Change::Cut {
            fragment,
            steps: candidate,
            selected,
        } = clipboard.prepare(Command::Cut, &steps, &selection).unwrap()
        else {
            panic!("expected cut");
        };
        assert_eq!(fragment, steps[..2]);
        assert_eq!(candidate, [steps[2].clone()]);
        assert_eq!(selected, [33]);
        let structural = [MkStep {
            action: MkAction::EndIf,
            ..steps[0].clone()
        }];
        assert!(
            clipboard
                .prepare(Command::Paste, &structural, &selection)
                .is_err()
        );
        selection.replace([99]);
        assert!(
            clipboard
                .prepare(Command::Paste, &steps, &selection)
                .is_err()
        );
    }

    #[::core::prelude::v1::test]
    fn mkmacro_internal_mixed_repeat_if_cut_is_atomic_and_paste_rekeys_after_primary() {
        use multi_launcher::mkmacro::MkCondition;
        let marker = |id, action| MkStep { action, ..row(id, "marker") };
        let steps = [
            marker(1, MkAction::RepeatStart { count: 2 }),
            row(2, "before"),
            marker(3, MkAction::If(MkCondition::All { conditions: vec![] })),
            row(4, "then"), marker(5, MkAction::Else), row(6, "otherwise"),
            marker(7, MkAction::EndIf), row(8, "after"), marker(9, MkAction::RepeatEnd),
        ];
        let mut selection = Selection::default();
        selection.replace([2, 5, 4]);
        let mut clipboard = Clipboard::default();
        assert_eq!(clipboard.prepare(Command::Paste, &steps, &selection).err().as_deref(),
            Some("The MkMacro step clipboard is empty"));
        let Change::Copy(fragment) = clipboard.prepare(Command::Copy, &steps, &selection).unwrap()
            else { panic!("expected a normalized copy") };
        assert_eq!(fragment, steps[1..7]);
        clipboard.set(fragment);
        let prior = clipboard.epoch.clone();
        selection.ids.insert(999);
        assert!(clipboard.prepare(Command::Cut, &steps, &selection).is_err());
        assert!(std::sync::Arc::ptr_eq(&prior, &clipboard.epoch));
        assert_eq!(clipboard.fragment, steps[1..7]);
        selection.ids.remove(&999);
        let Change::Cut { fragment, steps: cut, selected } =
            clipboard.prepare(Command::Cut, &steps, &selection).unwrap()
            else { panic!("expected a normalized cut") };
        assert_eq!(fragment, steps[1..7]);
        assert_eq!(cut, [steps[0].clone(), steps[7].clone(), steps[8].clone()]);
        assert_eq!(selected, [8]);
        let Change::Paste { steps: pasted, selected } =
            clipboard.prepare(Command::Paste, &steps, &selection).unwrap()
            else { panic!("expected paste after ordinary primary") };
        assert_eq!(pasted[..2], steps[..2]);
        assert_eq!(pasted[8..], steps[2..]);
        assert_eq!(selected.len(), 6);
        for (index, id) in selected.iter().enumerate() {
            assert_eq!(pasted[2 + index].id, *id);
            assert!(!steps.iter().any(|step| step.id == *id));
            assert_eq!(pasted[2 + index].action, steps[1 + index].action);
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_internal_clipboard_normalizes_if_marker_selection_to_complete_block() {
        use multi_launcher::mkmacro::MkCondition;

        let mut opener = row(10, "If");
        opener.action = MkAction::If(MkCondition::All { conditions: vec![] });
        let mut else_marker = row(30, "Else");
        else_marker.action = MkAction::Else;
        let mut closer = row(50, "End If");
        closer.action = MkAction::EndIf;
        let steps = vec![
            row(1, "Before"),
            opener,
            row(20, "Then"),
            else_marker,
            row(40, "Else branch"),
            closer,
            row(60, "After"),
        ];
        let mut selection = Selection::default();
        selection.replace([30]);
        let clipboard = Clipboard::default();

        let Change::Copy(copied) = clipboard
            .prepare(Command::Copy, &steps, &selection)
            .unwrap()
        else {
            panic!("expected the selected Else marker to copy its complete If block");
        };
        assert_eq!(copied, steps[1..6]);

        let Change::Cut {
            fragment,
            steps: cut,
            selected: fallback,
        } = clipboard
            .prepare(Command::Cut, &steps, &selection)
            .unwrap()
        else {
            panic!("expected the selected Else marker to cut its complete If block");
        };
        assert_eq!(fragment, steps[1..6]);
        assert_eq!(cut, [steps[0].clone(), steps[6].clone()]);
        assert_eq!(fallback, [60]);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_internal_paste_anchors_after_the_selected_if_block() {
        use multi_launcher::mkmacro::MkCondition;

        let mut opener = row(10, "If");
        opener.action = MkAction::If(MkCondition::All { conditions: vec![] });
        let mut else_marker = row(30, "Else");
        else_marker.action = MkAction::Else;
        let mut closer = row(50, "End If");
        closer.action = MkAction::EndIf;
        let steps = vec![
            opener,
            row(20, "Then"),
            else_marker,
            row(40, "Else branch"),
            closer,
            row(60, "After"),
        ];

        for marker in [10, 30] {
            let mut selection = Selection::default();
            selection.replace([marker]);
            let mut clipboard = Clipboard::default();
            clipboard.set(vec![row(80, "Pasted")]);
            let Change::Paste {
                steps: pasted,
                selected,
            } = clipboard
                .prepare(Command::Paste, &steps, &selection)
                .unwrap()
            else {
                panic!("expected a paste after the selected complete If block");
            };
            assert_eq!(pasted[..5], steps[..5]);
            assert_eq!(pasted[6], steps[5]);
            assert_eq!(pasted[5].action, MkAction::Text(MkTextPayload {
                text: "Pasted".into(),
                mode: MkTextMode::Type,
            }));
            assert_eq!(selected, [pasted[5].id]);
        }
    }
}
