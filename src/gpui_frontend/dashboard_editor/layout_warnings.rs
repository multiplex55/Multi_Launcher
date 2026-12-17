//! Stock placement advice is independent of the red conflicts that gate Save.
use super::*;
use multi_launcher::dashboard::{checked_editor::LayoutRejection, placement::PlacementError};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Nearest {
    Toolbar,
    Warning,
}

fn merged_warnings(
    normalized: &[String],
    blocked: Option<&str>,
    presentation: Option<&str>,
) -> Vec<String> {
    let mut warnings = normalized.to_vec();
    warnings.extend(blocked.into_iter().chain(presentation).map(str::to_owned));
    warnings.sort();
    warnings.dedup();
    warnings
}

enum Feedback {
    Clear,
    Warn(String),
    Unrelated,
}

impl Feedback {
    fn from_result(result: &anyhow::Result<PlacementOutcome>) -> Self {
        match result {
            Ok(PlacementOutcome::Placed { .. }) => Self::Clear,
            Ok(PlacementOutcome::Snapped { .. }) => {
                Self::Warn("Slot snapped to the nearest free space after a conflict.".into())
            }
            Err(error)
                if error.is::<LayoutRejection>()
                    || error
                        .downcast_ref::<PlacementError>()
                        .is_some_and(|error| *error != PlacementError::SlotChanged) =>
            {
                Self::Warn(error.to_string())
            }
            Err(_) => Self::Unrelated,
        }
    }
}

impl Editor {
    fn current_blocked_warning(&self) -> Option<&str> {
        self.blocked_warning
            .as_ref()
            .filter(|(revision, _)| *revision == self.revision)
            .map(|(_, text)| text.as_str())
    }

    pub(super) fn has_layout_warning(&self) -> bool {
        self.current_blocked_warning().is_some()
            || self.presentation_warning.is_some()
            || self
                .painted
                .as_ref()
                .is_some_and(|draft| !draft.normalization_warnings.is_empty())
    }

    pub(super) fn edit_placement(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DashboardDraft) -> anyhow::Result<PlacementOutcome>,
    ) {
        let mut feedback = Feedback::Unrelated;
        self.edit_checked(window, cx, |draft| {
            let result = update(draft);
            feedback = Feedback::from_result(&result);
            result.map(|outcome| outcome.changed())
        });
        match feedback {
            Feedback::Clear => self.blocked_warning = None,
            Feedback::Warn(message) => {
                self.blocked_warning = Some((self.revision, message));
                self.status = None;
            }
            Feedback::Unrelated => {}
        }
    }

    pub(super) fn nearest_control(
        &self,
        draft: &PaintedDraft,
        kind: Nearest,
        cx: &mut Context<Self>,
    ) -> Button {
        let selected = draft
            .slots
            .iter()
            .find(|slot| self.selected == Some(slot.token))
            .map(|slot| (slot.token, slot.placement()));
        let (id, title) = match kind {
            Nearest::Toolbar => ("dashboard-editor-auto-place-nearest", "Auto-place nearest"),
            Nearest::Warning => (
                "dashboard-editor-auto-place-free-slot",
                "Auto-place nearest free slot",
            ),
        };
        let receipt = self.mount.clone();
        let revision = self.revision;
        Button::new(id)
            .label(title)
            .small()
            .h(px(28.0))
            .disabled(self.busy || self.rehosting || self.unverified)
            .on_click(cx.listener(move |view, _, window, cx| {
                let Some((token, expected)) = selected else {
                    return;
                };
                if view.selected != Some(token)
                    || view.presentation.exit_draining()
                    || !view.slot_control_current(token, &receipt, revision, window, cx)
                {
                    return;
                }
                // Disclosure completion can clear a warning without editing the draft.
                if kind == Nearest::Warning
                    && view.current_blocked_warning().is_none()
                    && view.presentation_warning.is_none()
                    && !view.draft.as_ref().is_some_and(|draft| {
                        draft.try_lock().is_ok_and(|draft| {
                            !draft
                                .normalization_warnings(&WidgetRegistry::with_defaults())
                                .is_empty()
                        })
                    })
                {
                    return;
                }
                view.edit_placement(window, cx, |draft| draft.place_nearest(token, expected));
            }))
    }

    pub(super) fn append_layout_warnings(
        &self,
        mut preview: Stateful<Div>,
        draft: &PaintedDraft,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let warnings = merged_warnings(
            &draft.normalization_warnings,
            self.current_blocked_warning(),
            self.presentation_warning.as_deref(),
        );
        if warnings.is_empty() {
            return preview;
        }
        let warning = appearance::to_hsla(appearance::current(cx).palette.warning);
        for (index, text) in warnings.into_iter().enumerate() {
            preview = preview.child(
                div()
                    .id(("dashboard-editor-layout-warning", index))
                    .role(Role::Status)
                    .text_color(warning)
                    .child(text),
            );
        }
        if draft
            .slots
            .iter()
            .any(|slot| self.selected == Some(slot.token))
        {
            let button = self.nearest_control(draft, Nearest::Warning, cx);
            preview = preview.child(div().flex().child(self.jump.button(
                button,
                Control::FreeSlot,
                cx,
            )));
        }
        preview
    }
}

#[cfg(test)]
mod tests {
    use super::{Feedback, merged_warnings};
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::dashboard::placement::{
        Placement, PlacementError, PlacementOutcome, SplitDirection,
    };
    use multi_launcher::dashboard::widgets::WidgetRegistry;

    #[test]
    fn dashboard_layout_warnings_are_sorted_unique_and_exclude_stale_or_unrelated_errors() {
        assert_eq!(
            merged_warnings(&["z".into(), "b".into(), "z".into()], Some("a"), Some("b")),
            ["a", "b", "z"]
        );
        assert_eq!(
            merged_warnings(&[], None, Some("disclosure")),
            ["disclosure"]
        );
        for err in [
            PlacementError::SlotChanged.into(),
            anyhow::anyhow!("Dashboard changed before Save"),
        ] {
            assert!(matches!(
                Feedback::from_result(&Err(err)),
                Feedback::Unrelated
            ));
        }
        assert!(matches!(
            Feedback::from_result(&Ok(PlacementOutcome::Snapped { changed: false })),
            Feedback::Warn(_)
        ));
        assert!(matches!(
            Feedback::from_result(&Ok(PlacementOutcome::Placed { changed: false })),
            Feedback::Clear
        ));
    }

    #[test]
    fn dashboard_layout_warning_keeps_no_space_and_unsplittable_rejections() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        let json = r#"{"grid":{"rows":1,"cols":1},"slots":[
            {"widget":"timers","row":0,"col":0},
            {"widget":"quick_tools","row":0,"col":0}
        ]}"#;
        std::fs::write(&path, json).unwrap();
        let mut draft = DashboardDraft::load(&path).unwrap();
        let selected = draft.slots()[1].token;
        let slot = draft.slots()[1].slot.clone();
        let failed = draft.place_nearest(selected, Placement::from(&slot));
        assert!(
            matches!(Feedback::from_result(&failed), Feedback::Warn(text) if text == "No free space for this span")
        );
        assert_eq!(draft.slots()[1].slot, slot);
        let failed = draft
            .split_slot(
                selected,
                &slot,
                SplitDirection::Horizontal,
                &WidgetRegistry::with_defaults(),
            )
            .map(|_| PlacementOutcome::Placed { changed: true });
        assert!(
            matches!(Feedback::from_result(&failed), Feedback::Warn(text) if text == "Selected slot cannot be split horizontally.")
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), json);
    }
}
