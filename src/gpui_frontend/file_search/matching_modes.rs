use super::*;
use gpui_kit::component::radio::{Radio, RadioGroup};
use multi_launcher::file_search::{
    model::{ContentMatchMode, FilenameMatchMode},
    settings::FileSearchUiPreferences,
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MatchingModes {
    filename: FilenameMatchMode,
    content: ContentMatchMode,
    whole_word: bool,
}

impl From<&FileSearchUiPreferences> for MatchingModes {
    fn from(prefs: &FileSearchUiPreferences) -> Self {
        Self {
            filename: prefs.filename_match_mode,
            content: prefs.content_match_mode,
            whole_word: prefs.whole_word,
        }
    }
}

impl MatchingModes {
    pub(super) fn apply(self, prefs: &mut FileSearchUiPreferences) {
        prefs.filename_match_mode = self.filename;
        prefs.content_match_mode = self.content;
        prefs.whole_word = self.whole_word;
    }

    pub(super) fn differs_for(self, applied: Self, kind: SearchKind) -> bool {
        match kind {
            SearchKind::Filename => self.filename != applied.filename,
            SearchKind::Content => {
                self.content != applied.content || self.whole_word != applied.whole_word
            }
        }
    }

    fn acknowledge(self, written: Self, outcome: &MatchingCommit) -> Self {
        let committed = outcome.committed;
        Self {
            filename: if outcome.conflicts[0] || self.filename == written.filename {
                committed.filename
            } else {
                self.filename
            },
            content: if outcome.conflicts[1] || self.content == written.content {
                committed.content
            } else {
                self.content
            },
            whole_word: if outcome.conflicts[2] || self.whole_word == written.whole_word {
                committed.whole_word
            } else {
                self.whole_word
            },
        }
    }

    fn patch(self, desired: Self, plugin: &mut Value) -> anyhow::Result<MatchingCommit> {
        let plugin = plugin
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("File Search settings are not an object."))?;
        let mut prefs = plugin
            .get("ui_preferences")
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let current: FileSearchUiPreferences = serde_json::from_value(prefs.clone())?;
        let current = MatchingModes::from(&current);
        let object = prefs
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("File Search preferences are not an object."))?;
        let edits = [
            (
                serde_json::to_value(self.filename)?,
                serde_json::to_value(desired.filename)?,
                serde_json::to_value(current.filename)?,
            ),
            (
                serde_json::to_value(self.content)?,
                serde_json::to_value(desired.content)?,
                serde_json::to_value(current.content)?,
            ),
            (
                self.whole_word.into(),
                desired.whole_word.into(),
                current.whole_word.into(),
            ),
        ];
        let mut conflicts = [false; 3];
        let mut changed = false;
        for (index, (expected, value, actual)) in edits.into_iter().enumerate() {
            if expected != value && actual != value {
                if actual == expected {
                    object.insert(MATCHING_FIELDS[index].0.to_owned(), value);
                    changed = true;
                } else {
                    conflicts[index] = true;
                }
            }
        }
        let merged = serde_json::from_value::<FileSearchUiPreferences>(prefs.clone())?;
        if changed {
            plugin.insert("ui_preferences".to_owned(), prefs);
        }
        Ok(MatchingCommit {
            committed: MatchingModes::from(&merged),
            conflicts,
            changed,
        })
    }
}

const MATCHING_FIELDS: [(&str, &str); 3] = [
    ("filename_match_mode", "Filename matching"),
    ("content_match_mode", "Content matching"),
    ("whole_word", "Whole word"),
];

struct MatchingCommit {
    committed: MatchingModes,
    conflicts: [bool; 3],
    changed: bool,
}

impl MatchingCommit {
    fn check_queued_preimage(
        &mut self,
        expected: MatchingModes,
        written: MatchingModes,
        queued: MatchingModes,
    ) {
        // Unedited leaves can change on disk during a different attempted write.
        // A queued edit was made against the old value, not this fresh baseline.
        self.conflicts[0] |= expected.filename == written.filename
            && self.committed.filename != expected.filename
            && queued.filename != written.filename
            && queued.filename != self.committed.filename;
        self.conflicts[1] |= expected.content == written.content
            && self.committed.content != expected.content
            && queued.content != written.content
            && queued.content != self.committed.content;
        self.conflicts[2] |= expected.whole_word == written.whole_word
            && self.committed.whole_word != expected.whole_word
            && queued.whole_word != written.whole_word
            && queued.whole_word != self.committed.whole_word;
    }

    fn conflict_message(&self) -> Option<String> {
        let fields: Vec<_> = MATCHING_FIELDS
            .iter()
            .zip(self.conflicts)
            .filter_map(|(&(_, label), conflict)| conflict.then_some(label))
            .collect();
        (!fields.is_empty()).then(|| {
            format!(
                "Settings changed elsewhere. Using the saved value for {}.",
                fields.join(", "),
            )
        })
    }
}

// Settings::update owns the transaction lock. Use its error path to skip an
// unnecessary rewrite after a checked read finds only conflicts or no changes.
#[derive(Debug)]
struct MatchingWriteUnneeded;

impl std::fmt::Display for MatchingWriteUnneeded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("no matching preferences need writing")
    }
}

impl std::error::Error for MatchingWriteUnneeded {}

pub(super) struct ModePreferences {
    pub(super) draft: MatchingModes,
    committed: MatchingModes,
    expanded: bool,
    saving: bool,
    queued: Option<EffectPermit>,
    error: Option<String>,
}

impl ModePreferences {
    pub(super) fn filters_expanded(&self) -> bool { self.expanded }

    pub(super) fn new(prefs: &FileSearchUiPreferences) -> Self {
        let committed = MatchingModes::from(prefs);
        Self {
            draft: committed,
            committed,
            expanded: false,
            saving: false,
            queued: None,
            error: None,
        }
    }
}

const FILENAME_MODES: [(FilenameMatchMode, &str); 3] = [
    (FilenameMatchMode::RankedSubstring, "Ranked substring"),
    (FilenameMatchMode::FilenameContains, "Filename contains"),
    (FilenameMatchMode::Fuzzy, "Fuzzy"),
];
const CONTENT_MODES: [(ContentMatchMode, &str); 2] = [
    (ContentMatchMode::ExactPhrase, "Exact phrase"),
    (ContentMatchMode::AnyTerm, "Match any term"),
];

impl FileSearchView {
    fn change_matching_modes(
        &mut self,
        kind: SearchKind,
        mount: &utility_mount::MountReceipt,
        painted: MatchingModes,
        desired: MatchingModes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.kind != kind
            || self.mode_preferences.draft != painted
            || !self.mode_preferences.expanded
            || !self.form_gesture_current(mount, window, cx)
            || (desired == painted && self.mode_preferences.error.is_none())
        {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.mode_preferences.draft = desired;
        self.mode_preferences.error = None;
        self.mode_preferences.queued = Some(permit);
        self.flush_matching_modes(cx);
        cx.notify();
    }

    fn flush_matching_modes(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.mode_preferences;
        if state.saving {
            return;
        }
        let Some(permit) = state.queued.take() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let path = root.read(cx).settings_path.clone();
        let expected = state.committed;
        let desired = state.draft;
        if expected == desired {
            return;
        }
        state.saving = true;
        let task = cx.background_executor().spawn(async move {
            let mut outcome = None;
            let result = multi_launcher::settings::Settings::update(&path, |settings| {
                let plugin = settings
                    .plugin_settings
                    .entry("file_search".into())
                    .or_insert_with(|| serde_json::json!({}));
                let reply = expected.patch(desired, plugin)?;
                let changed = reply.changed;
                outcome = Some(reply);
                if changed {
                    Ok(())
                } else {
                    Err(MatchingWriteUnneeded.into())
                }
            });
            let result = match result {
                Ok(_) => Ok(outcome),
                Err(error) if error.is::<MatchingWriteUnneeded>() => Ok(outcome),
                Err(error) => Err(error),
            }
            .and_then(|reply| {
                reply.ok_or_else(|| anyhow::anyhow!("No matching preferences acknowledgement."))
            });
            (result, permit)
        });
        cx.spawn(async move |owner, cx| {
            let (result, _permit) = task.await;
            let _ = owner.update(cx, |view, cx| {
                view.mode_preferences.saving = false;
                match result {
                    Ok(mut outcome) => {
                        let state = &mut view.mode_preferences;
                        outcome.check_queued_preimage(expected, desired, state.draft);
                        let committed = outcome.committed;
                        state.committed = committed;
                        state.draft = state.draft.acknowledge(desired, &outcome);
                        if let Some(conflict) = outcome.conflict_message() {
                            state.error = Some(conflict);
                        }
                        committed.apply(&mut view.settings.ui_preferences);
                        let _ = view.root.update(cx, |root, _| {
                            committed.apply(&mut root.file_search_settings.ui_preferences)
                        });
                        view.flush_matching_modes(cx);
                    }
                    Err(error) => {
                        view.mode_preferences.queued = None;
                        view.mode_preferences.error =
                            Some(format!("Could not save matching preferences: {error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[inline(never)]
    pub(super) fn render_matching_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let expanded = self.mode_preferences.expanded;
        let blocked = self.rehosting || self.form.picker_pending;
        let mut filters = div()
            .flex()
            .flex_col()
            .when(!expanded, |panel| panel.flex_row().flex_wrap().items_center())
            .gap(px(5.0))
            .child(self.render_metadata_summary(cx))
            .child(
                self.jump_button(Button::new("file-search-filters-disclosure")
                    .label(if expanded {
                        "▾ Filters"
                    } else {
                        "▸ Filters"
                    })
                    .accessibility_label(if expanded {
                        "Collapse Filters"
                    } else {
                        "Expand Filters"
                    })
                    .small()
                    .ghost()
                    .self_start()
                    .h(px(24.0))
                    .tab_stop(true)
                    .disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.mode_preferences.expanded == expanded
                            && view.form_gesture_current(&mount, window, cx)
                        {
                            view.mode_preferences.expanded = !expanded;
                            cx.notify();
                        }
                    })), "filters", "Filters", !blocked, cx),
            );
        if expanded {
            let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
            let divider = || div().ml(px(17.0)).h(px(1.0)).flex_shrink_0().bg(border);
            filters = filters.child(self.form_section(self.render_matching_choices(cx), cx))
                .child(divider())
                .child(self.form_section(self.render_result_sort_choices(cx), cx))
                .child(divider())
                .child(self.form_section(self.render_request_filters(cx), cx));
        }
        if self
            .applied_matching_modes
            .is_some_and(|applied| self.mode_preferences.draft.differs_for(applied, self.kind))
            || self.request_filters.applied.as_ref().is_some_and(|applied| {
                self.request_filters.draft.differs_for(
                    applied,
                    self.kind,
                    &self.settings.excluded_directory_names,
                )
            })
        {
            filters = filters.child(
                Label::new("Search again to apply changed filters")
                    .id("file-search-matching-rerun")
                    .text_sm(),
            );
        }
        if let Some(error) = &self.mode_preferences.error {
            filters = filters.child(
                Label::new(error.clone())
                    .id("file-search-matching-save-error")
                    .text_sm(),
            );
        }
        if let Some(error) = self.request_filters_error() {
            filters = filters.child(
                Label::new(error.to_owned()).id("file-search-request-filters-error").text_sm(),
            );
        }
        filters.into_any_element()
    }

    #[inline(never)]
    fn render_matching_choices(&self, cx: &mut Context<Self>) -> AnyElement {
        let modes = self.mode_preferences.draft;
        let blocked = self.rehosting || self.form.picker_pending;
        let mount = self.mount_receipt.clone();
        let (heading, controls) = match self.kind {
            SearchKind::Filename => (
                "Filename matching",
                div().flex().items_center().child(
                    RadioGroup::horizontal("file-search-filename-matching")
                        .selected_index(
                            FILENAME_MODES
                                .iter()
                                .position(|(mode, _)| *mode == modes.filename),
                        )
                        .children(FILENAME_MODES.iter().map(|(_, label)| *label))
                        .disabled(blocked)
                        .on_change(cx.listener(move |view, index, window, cx| {
                            if let Some((filename, _)) = FILENAME_MODES.get(*index) {
                                view.change_matching_modes(
                                    SearchKind::Filename,
                                    &mount,
                                    modes,
                                    MatchingModes {
                                        filename: *filename,
                                        ..modes
                                    },
                                    window,
                                    cx,
                                );
                            }
                        })),
                ),
            ),
            SearchKind::Content => {
                let word_mount = mount.clone();
                let word_focus = self.jump_handle("whole-word", cx);
                let owner = cx.weak_entity();
                (
                    "Content matching",
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            div().w(px(231.0)).max_w_full().flex_none().child(
                                RadioGroup::horizontal("file-search-content-matching")
                                    .w_full().min_w_0()
                                    .selected_index(
                                        CONTENT_MODES
                                            .iter()
                                            .position(|(mode, _)| *mode == modes.content),
                                    )
                                    .children(CONTENT_MODES.iter().zip([104.0, 112.0]).map(|((_, label), width)| {
                                        Radio::from(*label).gap(px(4.0)).w(px(width)).flex_shrink_0()
                                    }))
                                    .disabled(blocked)
                                    .on_change(cx.listener(move |view, index, window, cx| {
                                        if let Some((content, _)) = CONTENT_MODES.get(*index) {
                                            view.change_matching_modes(
                                                SearchKind::Content,
                                                &mount,
                                                modes,
                                                MatchingModes {
                                                    content: *content,
                                                    ..modes
                                                },
                                                window,
                                                cx,
                                            );
                                        }
                                    })),
                            ),
                        )
                        .child(
                            {
                            let checkbox = Checkbox::new("file-search-whole-word")
                                .when_some(word_focus.as_ref(), |checkbox, focus| checkbox.track_focus(focus).tab_stop(true).min_h(px(26.)))
                                .accessibility_label("Whole word")
                                .checked(modes.whole_word)
                                .disabled(blocked)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .child(
                                            CheckboxIndicator::new()
                                                .size(px(16.0))
                                                .rounded(px(3.0))
                                                .checked(modes.whole_word)
                                                .border_1()
                                                .border_color(appearance::to_hsla(
                                                    appearance::current(cx).palette.control_border,
                                                ))
                                                .child(if modes.whole_word { "✓" } else { "" }),
                                        )
                                        .child(
                                            Label::new("Whole word")
                                                .id("file-search-whole-word-label")
                                                .text_sm(),
                                        ),
                                )
                                .on_change(move |value, _, window, cx| {
                                    let _ = owner.update(cx, |view, cx| {
                                        view.change_matching_modes(
                                            SearchKind::Content,
                                            &word_mount,
                                            modes,
                                            MatchingModes {
                                                whole_word: value == CheckboxState::Checked,
                                                ..modes
                                            },
                                            window,
                                            cx,
                                        );
                                    });
                                });
                            if let Some(focus) = word_focus {
                                self.jump_wrap(checkbox, "whole-word", "Whole word",
                                    multi_launcher::launcher::jump_mode::TargetKind::Checkbox, &focus, None, cx)
                            } else {
                                checkbox.into_any_element()
                            }
                            },
                        ),
                )
            }
        };
        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .pl(px(17.0))
            .child(
                Label::new(heading)
                    .id("file-search-matching-heading")
                    .text_sm(),
            )
            .child(controls)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ContentMatchMode, FileSearchUiPreferences, FilenameMatchMode, MatchingCommit,
        MatchingModes, SearchKind,
    };
    use serde_json::json;

    #[test]
    fn matching_preferences_patch_only_changed_leaves_and_keep_concurrent_unowned_values() {
        let baseline = MatchingModes::from(&FileSearchUiPreferences::default());
        let desired = MatchingModes {
            filename: FilenameMatchMode::Fuzzy,
            ..baseline
        };
        let mut plugin = json!({
            "excluded_directory_names": ["private"],
            "ui_preferences": {
                "content_match_mode": "any_term",
                "whole_word": true,
                "metadata": {"opaque": 2},
                "opaque": "preserve"
            }
        });
        let committed = baseline.patch(desired, &mut plugin).unwrap();
        assert_eq!(
            committed.committed,
            MatchingModes {
                filename: FilenameMatchMode::Fuzzy,
                content: ContentMatchMode::AnyTerm,
                whole_word: true
            }
        );
        assert_eq!(plugin["ui_preferences"]["filename_match_mode"], "fuzzy");
        assert_eq!(plugin["ui_preferences"]["metadata"]["opaque"], 2);
        assert_eq!(plugin["ui_preferences"]["opaque"], "preserve");
        assert_eq!(plugin["excluded_directory_names"][0], "private");
    }

    #[test]
    fn matching_preferences_rebase_conflict_without_dropping_queued_independent_edit() {
        let baseline = MatchingModes::from(&FileSearchUiPreferences::default());
        let in_flight = MatchingModes {
            filename: FilenameMatchMode::Fuzzy,
            ..baseline
        };
        let queued = MatchingModes {
            content: ContentMatchMode::AnyTerm,
            whole_word: true,
            ..in_flight
        };
        let mut plugin = json!({"ui_preferences": {"filename_match_mode": "filename_contains"}});
        let original = plugin.clone();

        let rejected = baseline.patch(in_flight, &mut plugin).unwrap();
        assert_eq!(rejected.conflicts, [true, false, false]);
        assert!(!rejected.changed);
        assert_eq!(plugin, original);
        assert!(
            rejected
                .conflict_message()
                .unwrap()
                .contains("Filename matching")
        );

        let rebased = queued.acknowledge(in_flight, &rejected);
        assert_eq!(rebased.filename, FilenameMatchMode::FilenameContains);
        let accepted = rejected.committed.patch(rebased, &mut plugin).unwrap();
        assert_eq!(accepted.committed, rebased);
        assert_eq!(accepted.conflicts, [false; 3]);
        assert!(accepted.changed);
        assert_eq!(
            plugin["ui_preferences"]["filename_match_mode"],
            "filename_contains"
        );
        assert_eq!(plugin["ui_preferences"]["content_match_mode"], "any_term");
        assert_eq!(plugin["ui_preferences"]["whole_word"], true);
    }

    #[test]
    fn matching_preferences_do_not_rebase_a_queued_edit_over_an_external_edit_to_its_leaf() {
        let baseline = MatchingModes::from(&FileSearchUiPreferences::default());
        let in_flight = MatchingModes {
            content: ContentMatchMode::AnyTerm,
            ..baseline
        };
        let queued = MatchingModes {
            filename: FilenameMatchMode::Fuzzy,
            whole_word: true,
            ..in_flight
        };
        let mut plugin = json!({"ui_preferences": {"filename_match_mode": "filename_contains"}});

        let mut committed = baseline.patch(in_flight, &mut plugin).unwrap();
        committed.check_queued_preimage(baseline, in_flight, queued);
        assert_eq!(committed.conflicts, [true, false, false]);
        let rebased = queued.acknowledge(in_flight, &committed);
        assert_eq!(rebased.filename, FilenameMatchMode::FilenameContains);
        assert!(rebased.whole_word);
    }

    #[test]
    fn matching_request_comparison_and_acknowledgement_use_exact_mode_leaves() {
        let applied = MatchingModes::from(&FileSearchUiPreferences::default());
        let written = MatchingModes {
            filename: FilenameMatchMode::Fuzzy,
            ..applied
        };
        assert!(written.differs_for(applied, SearchKind::Filename));
        assert!(!written.differs_for(applied, SearchKind::Content));
        let newer_draft = MatchingModes {
            whole_word: true,
            ..written
        };
        let committed = MatchingModes {
            content: ContentMatchMode::AnyTerm,
            ..written
        };
        let acknowledged = newer_draft.acknowledge(
            written,
            &MatchingCommit {
                committed,
                conflicts: [false; 3],
                changed: true,
            },
        );
        assert_eq!(
            acknowledged,
            MatchingModes {
                whole_word: true,
                ..committed
            }
        );
        let mut preferences = FileSearchUiPreferences::default();
        acknowledged.apply(&mut preferences);
        assert_eq!(MatchingModes::from(&preferences), acknowledged);
    }
}
