use super::*;
use multi_launcher::dashboard::checked_editor::reference_properties::ReferenceWidget;

pub(super) fn label(kind: ReferenceWidget) -> &'static str {
    match kind {
        ReferenceWidget::GestureRecent => "Recent Gestures",
        ReferenceWidget::GestureCheatSheet => "Gesture Cheat Sheet",
        ReferenceWidget::SnippetsFavorites => "Favorite Snippets",
    }
}

pub(super) fn count_label(kind: ReferenceWidget) -> &'static str {
    match kind {
        ReferenceWidget::GestureRecent => "Recent gesture count",
        ReferenceWidget::GestureCheatSheet => "Gesture count",
        ReferenceWidget::SnippetsFavorites => "Favorite snippet count",
    }
}

impl Editor {
    pub(super) fn reference_config(
        &self,
        token: SlotToken,
    ) -> Option<(ReferenceWidget, serde_json::Result<(usize, Option<bool>)>)> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        let kind = [
            ReferenceWidget::GestureRecent,
            ReferenceWidget::GestureCheatSheet,
            ReferenceWidget::SnippetsFavorites,
        ]
        .into_iter()
        .find(|kind| kind.id() == slot.widget)?;
        Some((kind, kind.settings(&slot.settings)))
    }
}
