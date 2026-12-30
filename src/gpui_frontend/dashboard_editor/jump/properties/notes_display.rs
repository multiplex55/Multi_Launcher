//! Only mounted, enabled Notes controls participate. A Jump never submits an edit.
use super::*;
use notes_display_properties::Display;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum NotesDisplayControl {
    CountLess,
    CountMore,
    Snippet,
    Tags,
    NodesLess,
    NodesMore,
}

impl NotesDisplayControl {
    pub(in crate::gpui_frontend::dashboard_editor) fn spec(
        self,
    ) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Button, Checkbox};
        match self {
            Self::CountLess => ("notes-recent-less", "Count −", Button),
            Self::CountMore => ("notes-recent-more", "Count +", Button),
            Self::Snippet => ("notes-recent-snippet", "Show snippet", Checkbox),
            Self::Tags => ("notes-recent-tags", "Show tags", Checkbox),
            Self::NodesLess => ("notes-graph-less", "Nodes −", Button),
            Self::NodesMore => ("notes-graph-more", "Nodes +", Button),
        }
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn enabled(self, display: Display) -> bool {
        match (self, display) {
            (Self::CountLess, Display::Recent { count, .. }) => count != 1,
            (Self::CountMore, Display::Recent { count, .. }) => count != 50,
            (Self::Snippet | Self::Tags, Display::Recent { .. }) => true,
            (Self::NodesLess, Display::Graph { nodes }) => nodes != 4,
            (Self::NodesMore, Display::Graph { nodes }) => nodes != 64,
            _ => false,
        }
    }

    fn mounted(display: Display) -> impl Iterator<Item = Self> {
        [
            Self::CountLess,
            Self::CountMore,
            Self::Snippet,
            Self::Tags,
            Self::NodesLess,
            Self::NodesMore,
        ]
        .into_iter()
        .filter(move |role| role.enabled(display))
    }

    fn name(self, owner: &Owner) -> String {
        format!(
            "slot/{:?}/widget/{}/{}",
            owner.token,
            owner.widget,
            self.spec().0
        )
    }
}

fn current(editor: &Editor, owner: &Owner) -> Option<Display> {
    if editor.selected != Some(owner.token)
        || !matches!(owner.widget.as_str(), "notes_recent" | "notes_graph")
    {
        return None;
    }
    let (slot, _) = editor.slot_metadata(owner.token)?;
    if slot.widget != owner.widget {
        return None;
    }
    Display::parse(&slot.widget, &slot.settings)
}

pub(super) struct Targets {
    display: Display,
    pub(super) controls: RowTargets<NotesDisplayControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        let display = current(editor, owner)?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, &owner.widget)?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .filter(|p| p.owner == *owner)
            .and_then(|p| p.notes_display.as_ref());
        let rows = NotesDisplayControl::mounted(display)
            .enumerate()
            .map(|(position, role)| {
                let (_, label, kind) = role.spec();
                let focus = previous
                    .and_then(|p| p.controls.rows.get(&role))
                    .map(|target| target.focus.clone())
                    .unwrap_or_else(|| cx.focus_handle());
                (
                    role,
                    Target {
                        name: role.name(owner),
                        label,
                        kind,
                        order: orders.at(position),
                        focus,
                    },
                )
            })
            .collect();
        Some(Self {
            display,
            controls: RowTargets {
                rows,
                reset_order: orders.reset,
            },
        })
    }
}

impl Editor {
    pub(super) fn notes_display_targets_current(&self) -> bool {
        self.jump.properties.as_ref().is_none_or(|p| {
            p.notes_display.as_ref().map(|targets| targets.display) == current(self, &p.owner)
        })
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn notes_display_bindings(
        &self,
        token: SlotToken,
        widget: &str,
        disabled: bool,
    ) -> RowBindings<'_, NotesDisplayControl> {
        let bindings = self
            .property_target(token, widget, Property::Reset, disabled)
            .filter(|_| self.notes_display_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.notes_display.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Display, NotesDisplayControl as Role, Orders, Owner, Property};
    use crate::gpui_frontend::{JumpGeometryDraft, PhysicalKeydown, clipped_jump_geometry};
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[test]
    fn notes_display_jump_omits_invalid_and_disabled_controls() {
        for (widget, settings, expected) in [
            (
                "notes_recent",
                serde_json::json!({"count":1}),
                vec![Role::CountMore, Role::Snippet, Role::Tags],
            ),
            (
                "notes_recent",
                serde_json::json!({"count":50}),
                vec![Role::CountLess, Role::Snippet, Role::Tags],
            ),
            (
                "notes_graph",
                serde_json::json!({"max_nodes":4}),
                vec![Role::NodesMore],
            ),
            (
                "notes_graph",
                serde_json::json!({"max_nodes":64}),
                vec![Role::NodesLess],
            ),
        ] {
            let display = Display::parse(widget, &settings).unwrap();
            assert_eq!(Role::mounted(display).collect::<Vec<_>>(), expected);
            assert!(Display::parse(widget, &serde_json::json!(42)).is_none());
        }
    }

    #[test]
    fn notes_display_jump_only_focuses_measured_selected_slot() {
        for widget in ["notes_graph", "notes_recent"] {
            let mut core = mounted();
            let (scope, slots, _) = collapsed_pair(&core, 0);
            let other = collapsed_pair(&core, 1).0.selected.unwrap();
            let orders = Orders::new(scope, &slots, widget).unwrap();
            let owner = Owner {
                token: scope.selected.unwrap(),
                widget: widget.into(),
                count: None,
                quick: None,
            };
            assert!(owner.allows(scope, Property::Reset));
            assert!(!owner.allows(
                super::Scope {
                    blocked: true,
                    ..scope
                },
                Property::Reset
            ));
            let display = Display::parse(widget, &serde_json::Value::Null).unwrap();
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(160.), px(30.)));
            for (index, role) in Role::mounted(display).enumerate() {
                let (_, label, kind) = role.spec();
                let bounds = Bounds::new(
                    point(px(0.), px(index as f32 * 32.)),
                    size(px(130.), px(28.)),
                );
                let meta =
                    TargetMetadata::new(core.id(role.name(&owner)), label, kind, orders.at(index));
                if let Some(target) = clipped_jump_geometry(meta, bounds, viewport) {
                    draft.targets.push(target);
                }
            }
            let frame = draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            );
            let first = Role::mounted(display).next().unwrap();
            assert!(!frame.has_target(&core.id(first.name(&Owner {
                token: other,
                ..owner.clone()
            }))));
            assert_eq!(frame.targets.len(), 1);
            assert!(core.controller.start(&frame));
            let key = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'A'.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let focus = core
                .controller
                .process_key_down(key, Some(&frame), core.generation);
            assert_eq!(focus.selected_target, Some(core.id(first.name(&owner))));
            let held = core.controller.process_key_down(
                PhysicalKeydown { held: true, ..key },
                Some(&frame),
                core.generation,
            );
            assert!(held.consumed && held.selected_target.is_none());
        }
    }
}
