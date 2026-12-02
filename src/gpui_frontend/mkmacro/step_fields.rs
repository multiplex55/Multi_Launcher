use super::*;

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

type RowId = (u64, u64);

fn invalid_edit(index: usize, text: &str, canonical: Common) -> bool {
    let stored = [u64::from(canonical.repeat), canonical.delay][index];
    Common::value(index, text).is_err() && text != stored.to_string()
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
    #[inline(never)]
    pub(super) fn step_row(
        &self,
        owner: u64,
        step: &MkStep,
        index: usize,
        action: &str,
        detail: String,
        status: &str,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cell = |id, width, value: String| {
            div()
                .w(px(width))
                .overflow_hidden()
                .child(Label::new(value).id(id))
        };
        let key = (owner, step.id);
        let mut row = div()
            .id(("mkmacro-step-row", step.id))
            .flex()
            .items_center()
            .gap_1()
            .child(cell("step-index", 28., (index + 1).to_string()))
            .child(
                div()
                    .w(px(59.))
                    .child(self.step_enabled(key, step.enabled, locked, cx)),
            )
            .child(cell("step-action", 94., action.into()))
            .child(cell("step-detail", 157., detail));
        if let Some(fields) = self.step_rows.get(&key) {
            for (index, (title, width)) in [("Step repeat", 50.), ("Step delay after (ms)", 57.)]
                .into_iter()
                .enumerate()
            {
                let field = fields.fields[index].clone();
                let current = field.entity_id();
                let mount = self.mount.clone();
                row = row.child(
                    div()
                        .id(("mkmacro-row-number", index as u64))
                        .w(px(width))
                        .min_w(px(width))
                        .flex_shrink_0()
                        .overflow_hidden()
                        .capture_any_mouse_down(cx.listener(
                            move |view, event: &MouseDownEvent, window, cx| {
                                if event.button == MouseButton::Left
                                    && view.live(&mount, window)
                                    && view.authoring_unblocked()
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
        row.child(cell("step-status", 74., status.into()))
            .into_any_element()
    }

    pub(super) fn sync_step_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.selected().map(|item| {
            (
                item.id,
                item.steps
                    .iter()
                    .map(|step| (step.id, Common::read(step)))
                    .collect::<std::collections::BTreeMap<_, _>>(),
            )
        });
        let Some((macro_id, steps)) = selected else {
            self.step_rows.clear();
            return;
        };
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
                if !view.authoring_unblocked()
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
                let value = match Common::value(index, input.as_str()) {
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
                let Some(step) = exact_step(&mut view.draft, view.selected, key) else {
                    return;
                };
                if index == 0 {
                    step.repeat = value as u32;
                } else {
                    step.delay_after_ms = value;
                }
                let updated = Common::read(step);
                if let Some(row) = view.step_rows.get_mut(&key) {
                    row.canonical = updated;
                    row.invalid_edits[index] = false;
                }
                if view.rows_valid(cx)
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
        self.has_pending_numeric_text()
            || self.step_rows.iter().any(|(&(owner, _), row)| {
                Some(owner) == self.selected
                    && row.fields.iter().enumerate().any(|(index, field)| {
                        invalid_edit(index, field.read(cx).value().as_str(), row.canonical)
                    })
            })
    }

    pub(super) fn rows_valid(&self, cx: &App) -> bool {
        self.step_rows
            .iter()
            .filter(|((owner, _), _)| Some(*owner) == self.selected)
            .all(|(_, row)| {
                Common::parse(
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
        enabled: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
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
            .items_center()
            .justify_center()
            .child(if enabled { "✓" } else { "" });
        Checkbox::new("mkmacro-step-enabled")
            .checked(enabled)
            .disabled(locked)
            .accessibility_label("Step enabled")
            .child(indicator)
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.live(&mount, window)
                        && view.authoring_unblocked()
                        && view.selected == Some(key.0)
                        && let Some(step) = exact_step(&mut view.draft, view.selected, key)
                    {
                        step.enabled = state == CheckboxState::Checked;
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
