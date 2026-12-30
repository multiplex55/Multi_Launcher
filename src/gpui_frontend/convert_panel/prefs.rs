//! The retained session owns both the editable display settings and their disk baseline.
use super::*;
use multi_launcher::convert_panel::preferences::{MAX_DECIMAL_PLACES, MAX_FAVORITES, NumberFormat};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edit {
    Format(NumberFormat),
    Digits(u8),
    Favorite(PanelUnit),
}

impl Session {
    pub(super) fn edit_preferences(&mut self, preferences: &mut PreferencesState, edit: Edit) {
        let current = &mut preferences.current;
        match edit {
            Edit::Format(format) => current.number_format = format,
            Edit::Digits(digits) => {
                if current.number_format == NumberFormat::Smart || digits > MAX_DECIMAL_PLACES {
                    return;
                }
                current.decimal_places = digits;
            }
            Edit::Favorite(unit) => {
                if self.draft.from != Some(unit) && !self.draft.targets.contains(&Some(unit)) {
                    return;
                }
                if !current.toggle_favorite(unit) {
                    preferences.feedback = Some(format!(
                        "Converter favorites are limited to {MAX_FAVORITES} units"
                    ));
                    return;
                }
            }
        }
        preferences.feedback = None;
        self.refresh(current);
    }
}

impl ConvertPanel {
    pub(super) fn favorite_button(
        &self,
        id: String,
        index: Option<usize>,
        unit: PanelUnit,
        mount: MountIdentity,
        cx: &Context<Self>,
    ) -> AnyElement {
        let favorite = self.preferences.current.favorites.contains(&unit);
        let revision = self.session.revision;
        let verb = if favorite { "Remove from" } else { "Add to" };
        let focus = &self.reveal.favorite[index.unwrap_or(MAX_TARGETS)];
        let button = self
            .reveal_wrapper(focus, false, mount, cx)
            .child(
                Button::new(format!("{id}-favorite-toggle"))
                    .track_focus(focus)
                    .small()
                    .label(if favorite { "★" } else { "☆" })
                    .accessibility_label(format!("{verb} favorites: {}", unit.label()))
                    .disabled(self.loading_preferences || self.saving_preferences)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.apply(
                            mount,
                            revision,
                            Change::Preference(Edit::Favorite(unit)),
                            window,
                            cx,
                        );
                    })),
            )
            .into_any_element();
        self.jump.button(
            &format!("{id}-favorite-toggle"),
            verb,
            focus,
            button,
            !self.loading_preferences && !self.saving_preferences,
            cx,
        )
    }

    pub(super) fn format_controls(&self, mount: MountIdentity, cx: &mut Context<Self>) -> AnyElement {
        if self.loading_preferences {
            return div()
                .child("Loading display preferences…")
                .into_any_element();
        }
        let prefs = &self.preferences.current;
        let revision = self.session.revision;
        let format = |value| Change::Preference(Edit::Format(value));
        let options = if self.saving_preferences {
            Vec::new()
        } else {
            NumberFormat::ALL
                .iter()
                .map(|&item| (item.label(), format(item)))
                .collect()
        };
        let digits = prefs.decimal_places;
        let format_control = self.choices(
            "convert-number-format".into(),
            prefs.number_format.label(),
            Some(format(prefs.number_format)),
            options,
            mount,
            cx,
        );
        let step = |focus: &FocusHandle,
                    id: &'static str,
                    label: &'static str,
                    description: &'static str,
                    value: Option<u8>| {
            let button = self.reveal_wrapper(focus, false, mount, cx).child(
                Button::new(id)
                    .track_focus(focus)
                    .small()
                    .label(label)
                    .accessibility_label(description)
                    .disabled(
                        self.saving_preferences
                            || prefs.number_format == NumberFormat::Smart
                            || value.is_none(),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some(value) = value {
                            view.apply(
                                mount,
                                revision,
                                Change::Preference(Edit::Digits(value)),
                                window,
                                cx,
                            );
                        }
                    })),
            );
            self.jump.button(
                id,
                description,
                focus,
                button,
                self.digits_enabled() && value.is_some(),
                cx,
            )
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child("Number format")
            .child(format_control)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(step(
                        &self.reveal.fewer,
                        "convert-fewer-digits",
                        "−",
                        "Fewer digits",
                        digits.checked_sub(1),
                    ))
                    .child(self.digits_control(mount, cx))
                    .child(step(
                        &self.reveal.more,
                        "convert-more-digits",
                        "+",
                        "More digits",
                        digits
                            .checked_add(1)
                            .filter(|value| *value <= MAX_DECIMAL_PLACES),
                    )),
            )
            .into_any_element()
    }

    pub(super) fn preference_footer(&self, mount: MountIdentity, cx: &Context<Self>) -> AnyElement {
        let revision = self.session.revision;
        let can_save = !self.loading_preferences
            && !self.saving_preferences
            && self.preferences.load_error.is_none()
            && !self.digits_invalid(cx);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pt_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                self.jump.button(
                    "save-preferences",
                    "Save Preferences",
                    &self.reveal.save,
                    self.reveal_wrapper(&self.reveal.save, false, mount, cx)
                        .child(
                            Button::new("convert-save-preferences")
                                .track_focus(&self.reveal.save)
                                .label("Save Preferences")
                                .disabled(!can_save)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.save_preferences(mount, revision, window, cx);
                                })),
                        ),
                    can_save,
                    cx,
                ),
            )
            .when(self.preferences.has_unsaved_changes(), |row| {
                row.child("Unsaved preferences")
            })
            .when(self.saving_preferences, |row| {
                row.child("Saving preferences…")
            })
            .when_some(self.preferences.feedback.clone(), |row, message| {
                row.child(
                    Label::new(message)
                        .id("convert-save-feedback")
                        .whitespace_normal(),
                )
            })
            .into_any_element()
    }

    fn save_preferences(
        &mut self,
        mount: MountIdentity,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.loading_preferences
            || self.saving_preferences
            || self.preferences.load_error.is_some()
            || self.digits_invalid(cx)
            || self.session.revision != revision
            || !self.current(mount, window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if root.plugin_membership_uncertain
            || root
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "convert_panel")
            || root
                .enabled_plugins
                .as_ref()
                .is_some_and(|enabled| !enabled.contains("convert_panel"))
            || !root
                .convert_panel
                .as_ref()
                .is_some_and(|panel| panel.entity_id() == cx.entity_id())
        {
            return;
        }
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        self.copy.invalidate();
        self.saving_preferences = true;
        self.preferences.feedback = None;
        let mut submitted = self.preferences.clone();
        let task = cx.background_executor().spawn(async move {
            submitted.save_explicitly();
            submitted
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let saved = task.await;
            // Close only retires the editors. The same retained panel must receive the
            // baseline even if it was reopened while the atomic write was in progress.
            let _ = weak.update(cx, |view, cx| {
                view.saving_preferences = false;
                view.preferences = saved;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, MAX_DECIMAL_PLACES, NumberFormat, PanelUnit, PreferencesState, Session};
    use multi_launcher::platform::app_data::AppDataRoot;
    use multi_launcher::unit_conversion::Unit;

    #[test]
    fn display_edits_reformat_current_results_and_invalidate_old_rows_only_on_valid_changes() {
        let mut session = Session::default();
        let mut state = PreferencesState::default();
        session.draft.input = "10".into();
        session.draft.from = Some(PanelUnit::Physical(Unit::Kilometer));
        let mile = PanelUnit::Physical(Unit::Mile);
        session.draft.targets = vec![Some(mile)];
        session.draft.to_filter = "mile".into();
        let draft = session.draft.clone();
        session.refresh(&state.current);
        let original = session.revision;
        session.edit_preferences(&mut state, Edit::Digits(2));
        session.edit_preferences(&mut state, Edit::Favorite(PanelUnit::Physical(Unit::Meter)));
        assert_eq!(session.revision, original);
        assert!(!state.has_unsaved_changes());
        session.edit_preferences(&mut state, Edit::Format(NumberFormat::Fixed));
        session.edit_preferences(&mut state, Edit::Digits(2));
        assert_eq!(
            session.results[0].value.as_ref().unwrap().display(),
            "6.21 mi"
        );
        session.edit_preferences(&mut state, Edit::Digits(MAX_DECIMAL_PLACES + 1));
        assert_eq!(state.current.decimal_places, 2);
        session.edit_preferences(&mut state, Edit::Format(NumberFormat::Scientific));
        assert_eq!(
            session.results[0].value.as_ref().unwrap().display(),
            "6.21e0 mi"
        );
        session.edit_preferences(&mut state, Edit::Favorite(mile));
        assert_eq!(state.current.favorites, [mile]);
        session.edit_preferences(&mut state, Edit::Favorite(mile));
        assert!(state.current.favorites.is_empty());
        assert_eq!(session.draft, draft);
        assert_ne!(session.revision, original);
        assert!(state.has_unsaved_changes());
    }

    #[test]
    fn explicit_display_save_reopens_favorites_and_refuses_replaced_or_invalid_data() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join("converter_preferences.json");
        let mut session = Session::default();
        let mut state = PreferencesState::with_data_root(&root);
        session.draft.reconcile_selections();
        let source = session.draft.from.unwrap();
        session.edit_preferences(&mut state, Edit::Favorite(source));
        session.edit_preferences(&mut state, Edit::Format(NumberFormat::Fixed));
        session.edit_preferences(&mut state, Edit::Digits(0));
        assert!(!path.exists());
        let mut worker = state.clone();
        worker.save_explicitly();
        assert!(!worker.has_unsaved_changes());
        assert_eq!(worker.feedback.as_deref(), Some("Preferences saved."));
        let mut other = PreferencesState::with_data_root(&root);
        assert_eq!(other.current, state.current);
        other.current.decimal_places = MAX_DECIMAL_PLACES;
        other.save_explicitly();
        let outside = std::fs::read(&path).unwrap();
        session.edit_preferences(&mut worker, Edit::Digits(7));
        assert!(worker.feedback.is_none());
        worker.save_explicitly();
        assert!(
            worker
                .feedback
                .as_deref()
                .unwrap()
                .contains("changed on disk")
        );
        assert!(worker.has_unsaved_changes());
        assert_eq!(std::fs::read(&path).unwrap(), outside);
        std::fs::write(&path, b"invalid").unwrap();
        let mut invalid = PreferencesState::with_data_root(&root);
        assert!(invalid.load_error.is_some());
        invalid.save_explicitly();
        assert_eq!(std::fs::read(path).unwrap(), b"invalid");
    }
}
