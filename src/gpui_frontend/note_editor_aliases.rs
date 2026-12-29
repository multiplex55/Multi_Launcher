use super::*;
use super::details::{AliasRole, DetailsFrame};
use gpui_kit::base::input::{InputTransferReceipt, ValidatedInputTransfer};
use gpui_kit::component::notification::{Notification, NotificationDelivery};
use multi_launcher::notes_markdown::alias_metadata::{
    add_alias_metadata, remove_alias_metadata, rename_alias_metadata,
};

const ALIAS_RENAME_ROW_WIDTH: f32 = 352.0;
const ALIAS_GROUP_GAP: f32 = 3.0;

pub(super) struct Aliases {
    // The Add alias field is first. Each remaining field belongs to its exact alias.
    fields: Vec<(Option<String>, Entity<InputState>)>,
}

pub(super) struct PreparedAliases {
    target: Aliases,
    transfers: Option<Vec<InputTransferReceipt>>,
}

pub(super) struct AliasEdit {
    pub(super) original: SharedString,
    pub(super) content: String,
    pub(super) input_reset: Option<AliasInputReset>,
    warning: Option<String>,
}

pub(super) struct AliasInputReset {
    pub(super) input: Entity<InputState>,
    pub(super) original: SharedString,
    pub(super) replacement: SharedString,
}

impl AliasEdit {
    pub(super) fn matches_source(&self, source: &str) -> bool {
        self.original.as_ref() == source
    }
}

enum AliasAction {
    Add,
    Remove(String),
    Rename(String),
}

impl AliasAction {
    fn transform(&self, source: &str, value: &str) -> Option<String> {
        Some(match self {
            Self::Add if value.trim().is_empty() => return None,
            Self::Add => add_alias_metadata(source, value),
            Self::Remove(alias) => remove_alias_metadata(source, alias),
            Self::Rename(alias) => rename_alias_metadata(source, alias, value),
        })
    }
}

impl Aliases {
    pub(super) fn new(
        aliases: &[String],
        window: &mut Window,
        cx: &mut Context<NoteEditor>,
    ) -> Self {
        let mut result = Self {
            fields: vec![(None, cx.new(|cx| InputState::new(window, cx)))],
        };
        result.sync(aliases, window, cx);
        result
    }

    pub(super) fn field_ids(&self) -> impl Iterator<Item = gpui::EntityId> + '_ {
        self.fields.iter().map(|(_, input)| input.entity_id())
    }

    pub(super) fn sync(&mut self, aliases: &[String], window: &mut Window, cx: &mut Context<NoteEditor>) {
        if self
            .fields
            .iter()
            .skip(1)
            .map(|(alias, _)| alias.as_deref())
            .eq(aliases.iter().map(|alias| Some(alias.as_str())))
        {
            return;
        }
        let previous = self.fields.split_off(1);
        self.fields.extend(aliases.iter().map(|alias| {
            let input = previous
                .iter()
                .find(|(key, _)| key.as_ref() == Some(alias))
                .map(|(_, input)| input.clone())
                .unwrap_or_else(|| {
                    cx.new(|cx| InputState::new(window, cx).default_value(alias.clone()))
                });
            (Some(alias.clone()), input)
        }));
    }

    pub(super) fn input_focus(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        Some(self.fields.get(index)?.1.focus_handle(cx))
    }

    pub(super) fn focused_input(&self, window: &Window, cx: &App) -> Option<usize> {
        self.fields
            .iter()
            .position(|(_, input)| input.focus_handle(cx).is_focused(window))
    }

    pub(super) fn has_active_composition(&self, cx: &App) -> bool {
        self.fields.iter().any(|(_, input)| input.read(cx).has_active_composition())
    }

    pub(super) fn composing(&self, window: &mut Window, cx: &mut Context<NoteEditor>) -> bool {
        self.fields.iter().any(|(_, input)| {
            input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        })
    }

    pub(super) fn prepare(
        &self,
        window: &mut Window,
        cx: &mut Context<NoteEditor>,
        transfer: bool,
    ) -> Result<PreparedAliases, String> {
        let mut fields = Vec::with_capacity(self.fields.len());
        let mut transfers = transfer.then(|| Vec::with_capacity(self.fields.len()));
        for (alias, source) in &self.fields {
            let value = source.read(cx).value();
            let destination = cx.new(|cx| InputState::new(window, cx).default_value(value));
            if let Some(transfers) = &mut transfers {
                transfers.push(
                    source
                        .read(cx)
                        .preflight_transfer_to(&destination.read(cx))
                        .map_err(transfer_error_feedback)?,
                );
            }
            fields.push((alias.clone(), destination));
        }
        Ok(PreparedAliases {
            target: Self { fields },
            transfers,
        })
    }

    pub(super) fn validate(
        &self,
        prepared: &mut PreparedAliases,
        cx: &App,
    ) -> Result<Option<Vec<ValidatedInputTransfer>>, String> {
        let Some(transfers) = prepared.transfers.take() else {
            return Ok(None);
        };
        if self.fields.len() != transfers.len()
            || self.fields.iter().map(|(alias, _)| alias).ne(prepared
                .target
                .fields
                .iter()
                .map(|(alias, _)| alias))
        {
            return Err("The alias fields changed while moving the Note Editor.".into());
        }
        self.fields
            .iter()
            .zip(&prepared.target.fields)
            .zip(transfers)
            .map(|(((_, source), (_, target)), receipt)| {
                source
                    .read(cx)
                    .validate_transfer_to(&target.read(cx), receipt)
                    .map_err(transfer_error_feedback)
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    pub(super) fn install(
        &mut self,
        prepared: PreparedAliases,
        transfers: Option<Vec<ValidatedInputTransfer>>,
        cx: &mut Context<NoteEditor>,
    ) -> Result<(), String> {
        if let Some(transfers) = transfers {
            for (((_, source), (_, target)), transfer) in self
                .fields
                .iter()
                .zip(&prepared.target.fields)
                .zip(transfers)
            {
                source
                    .update(cx, |source, cx| {
                        target.update(cx, |target, cx| {
                            target.apply_prevalidated_transfer_from(source, transfer, cx)
                        })
                    })
                    .map_err(transfer_error_feedback)?;
            }
        }
        *self = prepared.target;
        Ok(())
    }
}

impl PreparedAliases {
    pub(super) fn input_focus(&self, index: usize, cx: &App) -> Option<FocusHandle> {
        self.target.input_focus(index, cx)
    }
}

impl NoteEditor {
    pub(super) fn aliases_visible(&self) -> bool {
        self.details.is_visible() && self.settings.aliases_enabled
    }

    pub(super) fn details_aliases_width(&self, maximum: f32, window: &mut Window, cx: &App) -> f32 {
        if !self.aliases_visible() || self.note.aliases.is_empty() {
            return 0.0;
        }
        use gpui_kit::base::plot::label::measure_text_width;
        let measure = |text: SharedString, size, window: &mut Window| measure_text_width(&text, size, window);
        let label_size = cx.theme().font_size;
        let metadata = format!("{} · {}", self.note.title, self.note.slug);
        let alias_metadata_width = measure(metadata.into(), px(12.0), window);
        let remove_width = measure("Remove".into(), label_size, window) + 22.0;
        let group_fixed_width = alias_metadata_width + remove_width + ALIAS_RENAME_ROW_WIDTH
            + ALIAS_GROUP_GAP * 3.0 + 10.0;
        let mut width = measure("Aliases:".into(), label_size, window);
        for alias in &self.note.aliases {
            width += 4.0 + group_fixed_width + measure(alias.clone().into(), label_size, window);
            if width >= maximum {
                return maximum;
            }
        }
        width
    }

    #[inline(never)]
    pub(super) fn render_details_aliases(
        &self,
        frame: &mut DetailsFrame,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.aliases_visible() {
            return None;
        }
        let mut rows = div()
            .id("note-details-aliases")
            .flex()
            .flex_wrap()
            .items_start()
            .gap_1()
            .child(Label::new("Aliases:"));
        let disabled = self.pending || self.transition_pending || self.decision.is_some();
        if self.note.aliases.is_empty() {
            rows = rows.child(div().text_xs().child("None"));
        }
        let metadata = format!("{} · {}", self.note.title, self.note.slug);
        for (index, (alias, input)) in self.aliases.fields.iter().enumerate().skip(1) {
            let Some(alias) = alias else {
                continue;
            };
            let remove = self.alias_button(
                index,
                "Remove",
                AliasAction::Remove(alias.clone()),
                disabled,
                cx,
            );
            let rename = self.alias_button(
                index,
                "Rename",
                AliasAction::Rename(alias.clone()),
                disabled,
                cx,
            );
            let group = div()
                .id(gpui::ElementId::View(input.entity_id()))
                .flex()
                .flex_wrap()
                .items_center()
                .max_w_full()
                .gap(px(ALIAS_GROUP_GAP))
                .border_1()
                .border_color(appearance::to_hsla(
                    appearance::current(cx).palette.control_border,
                ))
                .rounded_sm()
                .p_1()
                .when(self.presentation == note_editor_host::Presentation::Docked, |group| group.py_2())
                .child(Label::new(alias.clone()).max_w_full())
                .child(div().max_w_full().text_xs().child(metadata.clone()))
                .child(frame.alias_button(
                    remove.flex_shrink_0(), input, AliasRole::Remove, &format!("Remove alias {alias}"), cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .w(px(ALIAS_RENAME_ROW_WIDTH))
                        .max_w_full()
                        .child(frame.alias_input(
                            Input::new(input)
                                .small()
                                .flex_1()
                                .min_w(px(72.))
                                .readonly(disabled)
                                .aria_label(format!("Rename alias {alias}")),
                            input, AliasRole::RenameInput, &format!("Rename alias {alias}"), cx,
                        ))
                        .child(frame.alias_button(
                            rename.flex_shrink_0(), input, AliasRole::Rename, &format!("Apply alias rename {alias}"), cx,
                        )),
                );
            rows = rows.child(group);
        }
        let add = self.alias_button(0, "Add", AliasAction::Add, disabled, cx);
        let input = &self.aliases.fields[0].1;
        let add_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Add alias:"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .w(px(326.))
                    .max_w_full()
                    .child(frame.alias_input(
                        Input::new(input)
                            .small()
                            .flex_1()
                            .min_w(px(72.))
                            .readonly(disabled)
                            .aria_label("New alias"),
                        input, AliasRole::NewInput, "New alias", cx,
                    ))
                    .child(frame.alias_button(
                        add.flex_shrink_0(), input, AliasRole::Add, "Add alias", cx,
                    )),
            );
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(rows)
                .child(add_row)
                .into_any_element(),
        )
    }

    fn alias_button(
        &self,
        index: usize,
        label: &'static str,
        action: AliasAction,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let mount = self.mount.clone();
        let receipt = self.details_receipt();
        let input = self.aliases.fields[index].1.clone();
        Button::new(SharedString::from(format!(
            "note-details-alias-{index}-{label}"
        )))
        .label(label)
        .small()
        .when(index == 0, |button| button.h(px(28.)).px(px(7.)))
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, window, cx| {
            if !view.aliases_visible()
                || !view.details_link_source_current(receipt, &mount, window, cx)
                || view.committed_quick_notes_wrap.is_some()
                || view
                    .aliases
                    .fields
                    .get(index)
                    .is_none_or(|(_, field)| field.entity_id() != input.entity_id())
                || view.find_composing(window, cx)
                || view.aliases.composing(window, cx)
            {
                return;
            }
            if let AliasAction::Rename(alias) | AliasAction::Remove(alias) = &action
                && !view.note.aliases.contains(alias)
            {
                return;
            }
            let value = input.read(cx).value();
            let original = view.body.read(cx).value();
            let Some(content) = action.transform(&original, &value) else {
                return;
            };
            let warning = if !matches!(&action, AliasAction::Remove(_)) && !value.trim().is_empty()
            {
                match note::note_alias_conflict_display_labels(value.trim(), &view.note.slug) {
                    Ok((_, Some(labels))) => Some(format!(
                        "Alias \"{}\" is already used by {}",
                        value.trim(),
                        labels.join(", ")
                    )),
                    Ok((_, None)) => None,
                    Err(error) => Some(format!(
                        "Could not check for conflicting note aliases: {error}"
                    )),
                }
            } else {
                None
            };
            let edit = AliasEdit {
                original,
                content,
                input_reset: match &action {
                    AliasAction::Add => Some(AliasInputReset {
                        input: input.clone(),
                        original: value,
                        replacement: "".into(),
                    }),
                    AliasAction::Rename(alias) => Some(AliasInputReset {
                        input: input.clone(),
                        original: value,
                        replacement: alias.clone().into(),
                    }),
                    AliasAction::Remove(_) => None,
                },
                warning,
            };
            view.save_with_origin(AfterSave::Stay, None, Some(edit), window, cx);
        }))
    }

    pub(super) fn apply_admitted_alias_edit(
        &mut self,
        edit: &AliasEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keep the explicit edit with its retained draft, including conflict
        // retries. The checked writer still compares the original disk bytes.
        note::sync_edited_aliases(&mut self.note, &edit.content);
        if edit.content != edit.original.as_ref() {
            self.body.update(cx, |body, cx| {
                body.replace_all(edit.content.clone(), window, cx)
            });
        }
        if let Some(warning) = &edit.warning
            && self
                .root
                .upgrade()
                .is_some_and(|root| root.read(cx).external_launch_preferences.enable_toasts)
        {
            window.push_notification(
                Notification::warning(warning.clone()).delivery(NotificationDelivery::InApp),
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AliasAction, AliasEdit};

    #[test]
    fn note_details_alias_transforms_apply_to_the_full_current_draft() {
        let source = "# Café\nAlias: Old\n\nUnsaved body 🌿\n";
        assert_eq!(AliasAction::Add.transform(source, "  "), None);
        assert_eq!(
            AliasAction::Add.transform(source, "OLD").as_deref(),
            Some(source)
        );
        let added = AliasAction::Add.transform(source, " 東京 ").unwrap();
        assert_eq!(added, "# Café\nAliases: Old, 東京\n\nUnsaved body 🌿\n");
        let renamed = AliasAction::Rename("Old".into())
            .transform(&added, "new")
            .unwrap();
        assert_eq!(renamed, "# Café\nAliases: 東京, new\n\nUnsaved body 🌿\n");
        assert_eq!(
            AliasAction::Rename("東京".into()).transform(&renamed, ""),
            AliasAction::Remove("東京".into()).transform(&renamed, "")
        );
    }
    #[test]
    fn note_details_alias_admission_requires_the_same_original_draft() {
        let original = "# Note\n\nunsaved draft";
        let edit = AliasEdit {
            original: original.into(),
            content: AliasAction::Add.transform(original, "new alias").unwrap(),
            input_reset: None,
            warning: None,
        };
        assert!(edit.matches_source(original));
        assert!(!edit.matches_source(&edit.content));
        assert!(!edit.matches_source("# Note\n\na newer unsaved draft"));
    }
}
