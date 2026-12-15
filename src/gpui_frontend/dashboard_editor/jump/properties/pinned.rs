//! Pinned Commands Jump stops at the two existing dropdown triggers.
//! Popup choices continue through the catalog-checked menu receipts.
use super::*;
use pinned_commands_properties::{JumpIdentity, RowToken};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum PinnedControl {
    Choice(RowToken),
    Remove(RowToken),
    Add,
    Layout,
}

impl PinnedControl {
    fn spec(self) -> (String, &'static str, TargetKind) {
        match self {
            Self::Choice(token) => (
                format!("row/{}/choice", token.0),
                "Pinned action",
                TargetKind::ComboBox,
            ),
            Self::Remove(token) => (
                format!("row/{}/remove", token.0),
                "Remove pinned action",
                TargetKind::Button,
            ),
            Self::Add => ("add".into(), "Add action", TargetKind::Button),
            Self::Layout => ("layout".into(), "Pinned layout", TargetKind::ComboBox),
        }
    }

    fn controls(identity: &JumpIdentity) -> impl Iterator<Item = (usize, Self)> + '_ {
        identity
            .rows
            .iter()
            .flat_map(|&token| [Self::Choice(token), Self::Remove(token)])
            .chain([Self::Add, Self::Layout])
            .enumerate()
            .filter(move |(_, role)| {
                identity.catalog.is_some() || matches!(role, Self::Remove(_) | Self::Layout)
            })
    }
}

pub(super) struct Targets {
    identity: JumpIdentity,
    pub(super) controls: RowTargets<PinnedControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != "pinned_commands" {
            return None;
        }
        let identity = editor.pinned_jump_identity(owner.token, cx)?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, &owner.widget)?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.pinned.as_ref())
            .filter(|p| {
                p.identity.slot == identity.slot
                    && p.identity.selection_epoch == identity.selection_epoch
            });
        let rows = PinnedControl::controls(&identity)
            .map(|(position, role)| {
                let (path, label, kind) = role.spec();
                let focus = previous
                    .and_then(|prev| prev.controls.rows.get(&role))
                    .map(|target| target.focus.clone())
                    .unwrap_or_else(|| cx.focus_handle());
                let name = format!(
                    "slot/{:?}/widget/pinned_commands/pinned-commands/{path}",
                    identity.slot
                );
                (
                    role,
                    Target {
                        name,
                        label,
                        kind,
                        order: orders.at(position),
                        focus,
                    },
                )
            })
            .collect();
        Some(Self {
            identity,
            controls: RowTargets {
                rows,
                reset_order: orders.reset,
            },
        })
    }
}

impl Editor {
    pub(super) fn pinned_targets_current(&self, cx: &App) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != "pinned_commands"
            || properties.pinned.as_ref().map(|p| &p.identity)
                == self
                    .pinned_jump_identity(properties.owner.token, cx)
                    .as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn pinned_remove_focused(
        &self,
        token: RowToken,
        window: &Window,
    ) -> bool {
        self.jump
            .properties
            .as_ref()
            .and_then(|p| p.pinned.as_ref())
            .and_then(|p| p.controls.rows.get(&PinnedControl::Remove(token)))
            .is_some_and(|target| target.focus.is_focused(window))
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn pinned_bindings(
        &self,
        slot: SlotToken,
        disabled: bool,
        cx: &App,
    ) -> RowBindings<'_, PinnedControl> {
        let bindings = self
            .property_target(slot, "pinned_commands", Property::Reset, disabled)
            .filter(|_| self.pinned_targets_current(cx));
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.pinned.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, PinnedControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn menu(
        &self,
        role: PinnedControl,
        render: impl FnOnce(Option<FocusHandle>) -> AnyElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return render(None);
        };
        self.wrap(target, render(Some(target.focus.clone())), cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::super::{Owner, Property};
    use super::{JumpIdentity, Orders, PinnedControl as Pin, RowToken};
    use crate::gpui_frontend::dashboard_editor::pinned_commands_properties::CatalogRevision;
    use crate::gpui_frontend::{JumpGeometryDraft, clipped_jump_geometry};
    use gpui_kit::{Bounds, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    #[test]
    fn pinned_controls_interleave_choice_remove_add_layout_and_reset_by_row_token() {
        let mut core = mounted();
        let (scope, slots, frame) = collapsed_pair(&core, 0);
        let slot = scope.selected.unwrap();
        let identity = JumpIdentity {
            slot,
            selection_epoch: 8,
            rows: vec![RowToken(5), RowToken(11), RowToken(13)],
            catalog: Some(CatalogRevision {
                actions: 3,
                favorites: 4,
            }),
        };
        let orders = Orders::new(scope, &slots, "pinned_commands").unwrap();
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(280.)));
        for (position, role) in Pin::controls(&identity) {
            let (name, label, kind) = role.spec();
            let row = Bounds::new(
                point(px(0.), px(position as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, orders.at(position));
            draft
                .targets
                .push(clipped_jump_geometry(meta, row, viewport).unwrap());
        }
        let owner = Owner {
            token: slot,
            widget: "pinned_commands".into(),
            count: None,
            quick: None,
        };
        let (reset, label, kind, _) = owner.spec(Property::Reset);
        let meta = TargetMetadata::new(core.id(reset.clone()), label, kind, orders.reset);
        draft
            .targets
            .push(clipped_jump_geometry(meta, viewport, viewport).unwrap());
        draft.targets.reverse();
        let frame = draft.finish(
            None,
            &[],
            &core.controller.alphabet,
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(core.controller.start(&frame));
        for (path, hint) in [
            ("host/presentation", "A"),
            ("row/5/choice", "B"),
            ("row/5/remove", "C"),
            ("grid/rows", "D"),
            ("grid/columns", "E"),
            ("row/11/choice", "F"),
            ("row/11/remove", "H"),
            ("row/13/choice", "J"),
            ("row/13/remove", "K"),
            ("add", "N"),
            ("layout", "P"),
            (reset.as_str(), "ZK"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(path)).unwrap().as_str(),
                hint,
                "{path}"
            );
        }
    }

    #[test]
    fn pinned_control_receipts_reject_replaced_catalog_selection_and_removed_duplicate() {
        let (scope, _, _) = collapsed_pair(&mounted(), 0);
        let identity = JumpIdentity {
            slot: scope.selected.unwrap(),
            selection_epoch: 3,
            rows: vec![RowToken(4), RowToken(7)],
            catalog: Some(CatalogRevision {
                actions: 5,
                favorites: 8,
            }),
        };
        let mut current = identity.clone();
        current.selection_epoch += 1;
        assert_ne!(identity, current);
        let mut current = identity.clone();
        current.catalog.as_mut().unwrap().favorites += 1;
        assert_ne!(identity, current);
        current.catalog = None;
        assert_eq!(
            Pin::controls(&current).collect::<Vec<_>>(),
            vec![
                (1, Pin::Remove(RowToken(4))),
                (3, Pin::Remove(RowToken(7))),
                (5, Pin::Layout)
            ]
        );
        let mut current = identity.clone();
        current.rows.remove(0);
        assert_ne!(identity, current);
        assert_eq!(
            Pin::controls(&current).collect::<Vec<_>>(),
            vec![
                (0, Pin::Choice(RowToken(7))),
                (1, Pin::Remove(RowToken(7))),
                (2, Pin::Add),
                (3, Pin::Layout)
            ]
        );
    }
}
