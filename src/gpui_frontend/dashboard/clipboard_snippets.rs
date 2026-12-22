//! Saved Snippets projection for the Dashboard Clipboard and Snippets card.
use super::*;
use multi_launcher::dashboard::widgets::{
    snippet_button_label, snippet_button_tooltip, snippet_widget_action,
};
use multi_launcher::plugins::snippets::{SnippetEntry, SnippetSearchOwner, SnippetSearchSnapshot};

#[derive(Clone)]
pub(in crate::gpui_frontend) enum DashboardOrigin {
    Clipboard(Origin),
    Favorite(super::FavoriteSnippetOrigin),
}

impl DashboardOrigin {
    pub(in crate::gpui_frontend) fn host_revision_current(&self, revision: u64) -> bool {
        match self {
            Self::Clipboard(origin) => origin.host_revision_current(revision),
            Self::Favorite(origin) => origin.host_revision_current(revision),
        }
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        match self {
            Self::Clipboard(origin) => origin.layout_current(),
            Self::Favorite(origin) => origin.layout_current(),
        }
    }
}

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    source: Arc<Source>,
    slot: SlotIdentity,
    generation: u64,
    epoch: u64,
    revision: u64,
    index: usize,
}

impl Origin {
    pub(in crate::gpui_frontend) fn host_revision_current(&self, revision: u64) -> bool {
        self.revision == revision
    }

    pub(in crate::gpui_frontend) fn layout_current(&self) -> bool {
        self.source.claim(|source| {
            source.generation == self.generation && source.slots.iter().any(|slot| {
                slot.identity == self.slot
                    && matches!(&slot.widget, Widget::ClipboardSnippets(config) if self.index < config.snippet_count)
            })
        })
    }
}

fn visible_rows(entries: &[SnippetEntry], count: usize) -> &[SnippetEntry] {
    &entries[..entries.len().min(count)]
}

fn exact_entry(entries: &[SnippetEntry], index: usize) -> Option<&SnippetEntry> {
    let entry = entries.get(index)?;
    (super::super::snippets::exact_named_index(entries, entries, &entry.alias) == Some(index)).then_some(entry)
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn dashboard_needs_clipboard_snippets(&self, cx: &App) -> bool {
        self.dashboard_body_owned(cx) && self.dashboard_source.snapshot().is_some_and(|snapshot| {
            snapshot.slots.iter().any(|slot| {
                matches!(&slot.widget, Widget::ClipboardSnippets(config) if config.snippet_count > 0)
            })
        })
    }

    pub(super) fn dashboard_clipboard_snippets_tile(
        &self,
        slot: &Slot,
        config: &ClipboardSnippetsConfig,
        generation: u64,
        epoch: u64,
        revision: u64,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(owner) = self.search_catalog.providers.snippets_owner() else {
            return gpui::Empty.into_any_element();
        };
        let snapshot = owner.snapshot();
        let rows = visible_rows(&snapshot.entries, config.snippet_count);
        if rows.is_empty() {
            return gpui::Empty.into_any_element();
        }
        let theme = appearance::current(cx);
        let metrics = theme.metrics;
        let mut card = div().id("dashboard-clipboard-snippets").flex_shrink_0().flex().flex_col().items_start()
            .gap(px(metrics.item_spacing_y)).pt(px(metrics.item_spacing_y))
            .border_t_1().border_color(appearance::to_hsla(theme.palette.control_border))
            .child(Label::new("Snippets").text_size(px(metrics.body_text_size)));
        for (index, entry) in rows.iter().enumerate() {
            let origin = Origin { source: self.dashboard_source.clone(), slot: slot.identity.clone(), generation, epoch, revision, index };
            let painted_owner = owner.clone();
            let painted = snapshot.clone();
            card = card.child(Button::new(("dashboard-snippet-row", index))
                .label(snippet_button_label(entry))
                .tooltip(SharedString::from(snippet_button_tooltip(entry).to_owned()))
                .small().h(px(metrics.row_min_height)).px(px(metrics.button_padding_x)).max_w_full()
                .tab_stop(true)
                .disabled(!snapshot.healthy || exact_entry(&snapshot.entries, index).is_none())
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.activate_dashboard_clipboard_snippet(origin.clone(), &painted_owner, painted.clone(), window, cx);
                })));
        }
        card.into_any_element()
    }

    fn activate_dashboard_clipboard_snippet(
        &mut self,
        origin: Origin,
        owner: &Arc<SnippetSearchOwner>,
        snapshot: SnippetSearchSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx)
            || !Arc::ptr_eq(&self.dashboard_source, &origin.source)
            || !self.dashboard_action_current(origin.generation, &origin.slot, origin.epoch, origin.revision, window, cx)
            || !origin.layout_current()
            || !snapshot.healthy
            || !self.search_catalog.providers.snippets_owner().is_some_and(|live| Arc::ptr_eq(&live, owner))
            || !owner.snapshot_is_current(&snapshot)
        {
            return;
        }
        let Some(entry) = exact_entry(&snapshot.entries, origin.index).cloned() else { return; };
        let invocation = snippet_widget_action(&entry);
        let Some(query_override) = invocation.query_override else { return; };
        self.start_dashboard_snippet_run(invocation.action, entry, snapshot, DashboardOrigin::Clipboard(origin), query_override, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{exact_entry, snippet_button_label, snippet_button_tooltip, snippet_widget_action, visible_rows};
    use multi_launcher::plugins::snippets::SnippetEntry;

    fn entry(alias: &str, text: &str, hide_contents: bool) -> SnippetEntry {
        SnippetEntry {
            alias: alias.into(), text: text.into(), hide_contents, tags: Vec::new(),
            prompt_for_fields: false, fields: Vec::new(),
        }
    }

    #[test]
    fn dashboard_clipboard_snippets_keep_stock_order_preview_and_exact_safe_action() {
        let body = "λ".repeat(45);
        let mut rows = vec![entry("visible", &body, false), entry("hidden", "private template", true)];
        assert!(visible_rows(&rows, 0).is_empty());
        assert_eq!(visible_rows(&rows, 1)[0].alias, "visible");
        assert_eq!(snippet_button_label(&rows[0]), format!("visible: {}…", "λ".repeat(40)));
        let hidden = exact_entry(&rows, 1).unwrap();
        assert_eq!(snippet_button_label(hidden), "hidden: ******");
        assert_eq!(snippet_button_tooltip(hidden), "Contents are hidden in previews.");
        let run = snippet_widget_action(hidden);
        assert_eq!(run.query_override.as_deref(), Some("cs hidden"));
        assert_eq!(run.action.label, "hidden");
        assert!(run.action.args.is_none());
        assert_eq!(run.action.action, multi_launcher::plugins::snippets::snippet_run_action("hidden"));
        rows.push(entry("hidden", "replacement", false));
        assert!(exact_entry(&rows, 1).is_none());
        assert!(exact_entry(&rows, 2).is_none());
    }
}
