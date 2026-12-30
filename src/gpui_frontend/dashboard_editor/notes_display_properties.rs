use super::jump::NotesDisplayControl as Control;
use super::*;
use multi_launcher::dashboard::checked_editor::{
    NotesGraphProperty as Graph, NotesRecentProperty as Recent,
};
use multi_launcher::dashboard::widgets::{NotesGraphConfig, NotesRecentConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Display {
    Recent {
        count: usize,
        snippet: bool,
        tags: bool,
    },
    Graph {
        nodes: usize,
    },
}

impl Display {
    pub(super) fn parse(widget: &str, settings: &serde_json::Value) -> Option<Self> {
        match widget {
            "notes_recent" => {
                let config: NotesRecentConfig = if settings.is_null() {
                    Default::default()
                } else {
                    serde_json::from_value(settings.clone()).ok()?
                };
                Some(Self::Recent {
                    count: config.count,
                    snippet: config.show_snippet,
                    tags: config.show_tags,
                })
            }
            "notes_graph" => {
                let config: NotesGraphConfig = if settings.is_null() {
                    Default::default()
                } else {
                    serde_json::from_value(settings.clone()).ok()?
                };
                Some(Self::Graph {
                    nodes: config.max_nodes,
                })
            }
            _ => None,
        }
    }
}
#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        self.editor
            .update(cx, |editor, cx| {
                editor.notes_display_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[derive(Clone, Copy)]
enum Edit {
    Recent(Recent),
    Graph(Graph),
}

impl Edit {
    fn requires_confirmation(self) -> bool {
        matches!(
            self,
            Self::Recent(Recent::Reset) | Self::Graph(Graph::Reset)
        )
    }
}

impl Editor {
    fn apply_notes_display(
        &mut self,
        token: SlotToken,
        edit: Edit,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.selected != Some(token) || self.busy || self.unverified || self.rehosting {
            return false;
        }
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                match edit {
                    Edit::Recent(property) => draft.set_notes_recent_property(token, property),
                    Edit::Graph(property) => draft.set_notes_graph_property(token, property),
                }
                .map_err(|error| error.to_string())
            });
        match result {
            Ok(changed) => {
                if changed {
                    self.preview_pointer = None;
                    self.dirty = true;
                    let previous = self.revision;
                    self.revision = self.revision.wrapping_add(1);
                    self.rebase_unchanged_numeric_edits(previous);
                    self.status = None;
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn notes_display_properties(&self, disabled: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let token = self.selected?;
        let (slot, _) = self.slot_metadata(token)?;
        let reset = match slot.widget.as_str() {
            "notes_recent" => Edit::Recent(Recent::Reset),
            "notes_graph" => Edit::Graph(Graph::Reset),
            _ => return None,
        };
        let revision = self.revision;
        let disabled = disabled || self.rehosting;
        let button = |id: &'static str, label: &'static str, edit: Edit, blocked: bool| {
            let mount = self.mount.clone();
            let expected = slot.clone();
            Button::new(id)
                .small()
                .label(label)
                .disabled(disabled || blocked)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if disabled
                        || blocked
                        || view.selected != Some(token)
                        || view.revision != revision
                        || !view.mount_is_current(&mount)
                        || !view.current(window, cx)
                        || view.busy
                        || view.unverified
                        || view.rehosting
                        || window.has_active_dialog(cx)
                        || !view
                            .slot_metadata(token)
                            .is_some_and(|(slot, _)| slot == expected)
                    {
                        return;
                    }
                    if !edit.requires_confirmation() {
                        view.apply_notes_display(token, edit, cx);
                        return;
                    }
                    let Some(authority) = view.host_authority(cx) else {
                        return;
                    };
                    let weak = cx.weak_entity();
                    let expected = expected.clone();
                    view.open_widget_reset_confirmation(window, cx, move |window, app| {
                        weak.update(app, |view, cx| {
                            view.review_is_current(&authority, revision, window, cx)
                                && view
                                    .slot_metadata(token)
                                    .is_some_and(|(slot, _)| slot == expected)
                                && view.apply_notes_display(token, edit, cx)
                        })
                        .unwrap_or(false)
                    });
                }))
        };
        let mut panel = div()
            .id("dashboard-notes-display-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(Label::new(format!("Widget: {}", slot.widget)))
            .child(self.jump_reset(
                token,
                &slot.widget,
                disabled,
                button(
                    "dashboard-notes-display-reset",
                    "Reset to defaults",
                    reset,
                    false,
                ),
                cx,
            ));
        let invalid = || Label::new("Invalid settings. Reset to defaults to edit this widget.");
        let row = div().flex().items_center().gap_2();
        let Some(display) = Display::parse(&slot.widget, &slot.settings) else {
            return Some(panel.child(invalid()).into_any_element());
        };
        let jump = self.notes_display_bindings(token, &slot.widget, disabled);
        let control = |role: Control, edit, selected| {
            let (id, label, _) = role.spec();
            let button = button(id, label, edit, !role.enabled(display)).selected(selected);
            jump.button(role, button, cx)
        };
        match display {
            Display::Recent {
                count: n,
                snippet,
                tags,
            } => {
                panel = panel
                    .child(
                        row.child(Label::new(format!("Count: {n}")))
                            .child(control(
                                Control::CountLess,
                                Edit::Recent(Recent::Count(n.saturating_sub(1).clamp(1, 50))),
                                false,
                            ))
                            .child(control(
                                Control::CountMore,
                                Edit::Recent(Recent::Count(n.saturating_add(1).clamp(1, 50))),
                                false,
                            )),
                    )
                    .child(control(
                        Control::Snippet,
                        Edit::Recent(Recent::ShowSnippet(!snippet)),
                        snippet,
                    ))
                    .child(control(
                        Control::Tags,
                        Edit::Recent(Recent::ShowTags(!tags)),
                        tags,
                    ));
            }
            Display::Graph { nodes: n } => {
                panel = panel.child(
                    row.child(Label::new(format!("Max nodes: {n}")))
                        .child(control(
                            Control::NodesLess,
                            Edit::Graph(Graph::MaxNodes(n.saturating_sub(1).clamp(4, 64))),
                            false,
                        ))
                        .child(control(
                            Control::NodesMore,
                            Edit::Graph(Graph::MaxNodes(n.saturating_add(1).clamp(4, 64))),
                            false,
                        )),
                );
            }
        }
        Some(panel.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, Graph, Recent};

    #[test]
    fn notes_display_resets_require_confirmation_before_checked_dispatch() {
        assert!(Edit::Recent(Recent::Reset).requires_confirmation());
        assert!(Edit::Graph(Graph::Reset).requires_confirmation());
        assert!(!Edit::Recent(Recent::ShowTags(false)).requires_confirmation());
        assert!(!Edit::Graph(Graph::MaxNodes(16)).requires_confirmation());
    }
}
