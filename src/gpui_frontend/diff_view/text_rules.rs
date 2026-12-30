//! Transactional editor for the current text comparison rules.
use super::*;
use multi_launcher::diff::text_compare::{CompiledRules, RegexReplacement, TextComparisonRules};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RulesBasis {
    text: TextNavigationTarget,
    rules: u64,
    annotations: u64,
}

impl RulesBasis {
    fn capture(id: u64, model: &TextViewModel) -> Self {
        Self {
            text: TextNavigationTarget {
                id,
                sources: [model.left.source_id(), model.right.source_id()],
                revisions: [model.left.revision, model.right.revision],
            },
            rules: model.rules.revision,
            annotations: model.annotation_revision,
        }
    }
}

fn candidate(
    draft: &TextComparisonRules,
    replacements: &str,
    unimportant: &str,
) -> Result<TextComparisonRules, String> {
    let mut rules = draft.clone();
    // Preserve existing values that cannot be represented unambiguously in
    // the line-oriented editor when the corresponding field is unchanged.
    if unimportant != draft.unimportant_sections.join("\n") {
        rules.unimportant_sections = unimportant
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect();
    }
    if replacements != Editor::replacement_text(draft) {
        rules.replacements = replacements
            .lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(index, line)| {
                line.split_once("=>")
                    .map(|(pattern, replacement)| RegexReplacement {
                        pattern: pattern.trim().into(),
                        replacement: replacement.trim().into(),
                    })
                    .ok_or_else(|| {
                        format!(
                            "Replacement line {}: expected PATTERN => REPLACEMENT",
                            index + 1
                        )
                    })
            })
            .collect::<Result<_, _>>()?;
    }
    CompiledRules::compile(&rules).map_err(|errors| errors.join("\n"))?;
    Ok(rules)
}

pub(super) struct Editor {
    basis: RulesBasis,
    original: TextComparisonRules,
    draft: TextComparisonRules,
    replacements: Entity<TextareaState>,
    unimportant: Entity<TextareaState>,
    error: Option<String>,
    _subscriptions: [Subscription; 2],
}

impl Editor {
    fn replacement_text(rules: &TextComparisonRules) -> String {
        rules
            .replacements
            .iter()
            .map(|rule| format!("{} => {}", rule.pattern, rule.replacement))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn new(
        basis: RulesBasis,
        rules: &TextComparisonRules,
        window: &mut Window,
        cx: &mut Context<DiffView>,
    ) -> Self {
        let replacements = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
        let unimportant = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
        replacements.update(cx, |input, cx| {
            input.set_value(Self::replacement_text(rules), window, cx)
        });
        unimportant.update(cx, |input, cx| {
            input.set_value(rules.unimportant_sections.join("\n"), window, cx)
        });
        let subscriptions = [
            cx.observe(&replacements, |_, _, cx| cx.notify()),
            cx.observe(&unimportant, |_, _, cx| cx.notify()),
        ];
        Self {
            basis,
            original: rules.clone(),
            draft: rules.clone(),
            replacements,
            unimportant,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    fn candidate(&self, cx: &App) -> Result<TextComparisonRules, String> {
        candidate(
            &self.draft,
            &self.replacements.read(cx).value().to_string(),
            &self.unimportant.read(cx).value().to_string(),
        )
    }

    fn composing(&self, cx: &App) -> bool {
        self.replacements.read(cx).has_active_composition()
            || self.unimportant.read(cx).has_active_composition()
    }

    fn matches(&self, basis: RulesBasis, session: EntityId) -> bool {
        self.basis == basis && self.replacements.entity_id() == session
    }

    fn restore(&mut self, window: &mut Window, cx: &mut Context<DiffView>) {
        self.draft = self.original.clone();
        self.error = None;
        let replacements = Self::replacement_text(&self.original);
        let unimportant = self.original.unimportant_sections.join("\n");
        self.replacements
            .update(cx, |input, cx| input.set_value(replacements, window, cx));
        self.unimportant
            .update(cx, |input, cx| input.set_value(unimportant, window, cx));
    }
}

impl DiffView {
    pub(super) fn edit_text_rules(
        &mut self,
        mount: MountIdentity,
        target: TextNavigationTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.callback_current(mount, window, cx)
            || self.action_blocked(cx)
            || self.text_control_target() != Some(target)
        {
            return;
        }
        let Some(comparison) = self.comparisons.get(&target.id) else {
            return;
        };
        let basis = RulesBasis::capture(target.id, &comparison.model);
        let rules = comparison.model.rules.clone();
        let editor = Editor::new(basis, &rules, window, cx);
        editor.replacements.focus_handle(cx).focus(window, cx);
        self.text_rules = Some(editor);
        self.error = None;
        cx.notify();
    }

    pub(super) fn cancel_text_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .text_rules
            .as_ref()
            .is_some_and(|editor| editor.composing(cx))
        {
            return;
        }
        self.text_rules = None;
        self.error = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn apply_text_rules(
        &mut self,
        mount: MountIdentity,
        basis: RulesBasis,
        session: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.callback_current(mount, window, cx) {
            return;
        }
        let Some(editor) = self
            .text_rules
            .as_ref()
            .filter(|editor| editor.matches(basis, session))
        else {
            return;
        };
        if editor.composing(cx) {
            return;
        }
        let current = matches!(
            &self.workspace.current_view.view,
            DomainView::TextCompare(_)
        ) && self.current_view_id() == basis.text.id
            && self
                .comparisons
                .get(&basis.text.id)
                .is_some_and(|comparison| {
                    RulesBasis::capture(basis.text.id, &comparison.model) == basis
                });
        let result = if current {
            editor.candidate(cx)
        } else {
            Err(
                "The comparison changed. Cancel and reopen Rules to edit the current comparison."
                    .into(),
            )
        };
        match result {
            Err(error) => {
                if let Some(editor) = self.text_rules.as_mut() {
                    editor.error = Some(error);
                }
            }
            Ok(rules) => {
                let Some(comparison) = self.comparisons.get_mut(&basis.text.id) else {
                    return;
                };
                comparison.model.set_rules(rules);
                comparison.viewport.invalidate();
                *comparison.projection.borrow_mut() = None;
                let waiting = comparison.model.recalculating;
                self.text_rules = None;
                self.focus.focus(window, cx);
                if waiting {
                    self.poll_text_comparison(basis.text, cx);
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn validates_replacements_and_unimportant_patterns_before_applying() {
        let original = TextComparisonRules {
            revision: 42,
            case_sensitive: false,
            ..Default::default()
        };
        let rules = candidate(
            &original,
            "  foo => bar  \n\n (\\d+) => $1  ",
            "  ^debug  \n\n ^trace",
        )
        .unwrap();
        assert_eq!(rules.revision, 42);
        assert!(!rules.case_sensitive);
        assert_eq!(
            rules.replacements,
            vec![
                RegexReplacement {
                    pattern: "foo".into(),
                    replacement: "bar".into()
                },
                RegexReplacement {
                    pattern: "(\\d+)".into(),
                    replacement: "$1".into()
                },
            ]
        );
        assert_eq!(rules.unimportant_sections, ["^debug", "^trace"]);
        assert!(original.replacements.is_empty());
        assert!(
            candidate(&original, "\ninvalid", "")
                .unwrap_err()
                .contains("line 2")
        );
        assert!(candidate(&original, "[ => x", "").is_err());
        assert!(candidate(&original, "", "[").is_err());
    }

    #[::core::prelude::v1::test]
    fn unchanged_rule_fields_preserve_values_with_delimiters_and_whitespace() {
        let original = TextComparisonRules {
            replacements: vec![RegexReplacement {
                pattern: "a=>b".into(),
                replacement: " spaced ".into(),
            }],
            unimportant_sections: vec!["  text  ".into()],
            ..Default::default()
        };
        let replacement = Editor::replacement_text(&original);
        let unimportant = original.unimportant_sections.join("\n");
        assert_eq!(
            candidate(&original, &replacement, &unimportant).unwrap(),
            original
        );
    }

    #[::core::prelude::v1::test]
    fn rules_basis_rejects_changed_sources_rules_and_annotations() {
        let mut model =
            TextViewModel::new_memory("left".into(), "right".into(), &Default::default()).unwrap();
        let basis = RulesBasis::capture(7, &model);
        assert_ne!(basis, RulesBasis::capture(8, &model));
        model.left.revision += 1;
        assert_ne!(basis, RulesBasis::capture(7, &model));
        model.left.revision -= 1;
        model.rules.revision += 1;
        assert_ne!(basis, RulesBasis::capture(7, &model));
        model.rules.revision -= 1;
        model.annotation_revision += 1;
        assert_ne!(basis, RulesBasis::capture(7, &model));
    }
}

#[inline(never)]
pub(super) fn render(view: &DiffView, cx: &Context<DiffView>) -> AnyElement {
    let Some(editor) = view.text_rules.as_ref() else {
        return div().into_any_element();
    };
    let basis = editor.basis;
    let session = editor.replacements.entity_id();
    let mount = view.mount;
    let toggles: [(&str, fn(&mut TextComparisonRules) -> &mut bool); 6] = [
        ("Ignore leading whitespace", |rules| {
            &mut rules.ignore_leading_whitespace
        }),
        ("Ignore trailing whitespace", |rules| {
            &mut rules.ignore_trailing_whitespace
        }),
        ("Ignore all whitespace", |rules| {
            &mut rules.ignore_all_whitespace
        }),
        ("Ignore blank lines", |rules| &mut rules.ignore_blank_lines),
        ("Case sensitive", |rules| &mut rules.case_sensitive),
        ("Treat line endings as equivalent", |rules| {
            &mut rules.line_ending_equivalence
        }),
    ];
    let toggles = toggles
        .into_iter()
        .enumerate()
        .map(|(index, (label, field))| {
            let mut draft = editor.draft.clone();
            Button::new(("diff-text-rule-toggle", index))
                .label(label)
                .small()
                .tab_stop(true)
                .selected(*field(&mut draft))
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !view.callback_current(mount, window, cx) {
                        return;
                    }
                    if let Some(editor) = view
                        .text_rules
                        .as_mut()
                        .filter(|editor| editor.matches(basis, session))
                        && !editor.composing(cx)
                    {
                        let value = field(&mut editor.draft);
                        *value = !*value;
                        editor.error = None;
                        cx.notify();
                    }
                }))
        });
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .gap_2()
        .child(Label::new("Text Rules"))
        .child(
            div()
                .id("diff-text-rules-body")
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.))
                .gap_2()
                .overflow_y_scroll()
                .child(div().flex().flex_wrap().gap_1().children(toggles))
                .child(Label::new("Replacement rules"))
                .child(Label::new("One PATTERN => REPLACEMENT per line."))
                .child(Textarea::new(&editor.replacements).aria_label("Replacement rules"))
                .child(Label::new("Unimportant-section regexes"))
                .child(Label::new("One regex per line."))
                .child(Textarea::new(&editor.unimportant).aria_label("Unimportant-section regexes"))
                .children(editor.error.clone().map(Label::new)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("diff-text-rules-apply")
                        .label("Apply")
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.apply_text_rules(mount, basis, session, window, cx);
                        })),
                )
                .child(
                    Button::new("diff-text-rules-restore")
                        .label("Restore opening rules")
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !view.callback_current(mount, window, cx) {
                                return;
                            }
                            if let Some(editor) = view
                                .text_rules
                                .as_mut()
                                .filter(|editor| editor.matches(basis, session))
                                && !editor.composing(cx)
                            {
                                editor.restore(window, cx);
                                cx.notify();
                            }
                        })),
                )
                .child(
                    Button::new("diff-text-rules-cancel")
                        .label("Cancel")
                        .tab_stop(true)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.callback_current(mount, window, cx)
                                && view
                                    .text_rules
                                    .as_ref()
                                    .is_some_and(|editor| editor.matches(basis, session))
                            {
                                view.cancel_text_rules(window, cx);
                            }
                        })),
                ),
        )
        .into_any_element()
}
