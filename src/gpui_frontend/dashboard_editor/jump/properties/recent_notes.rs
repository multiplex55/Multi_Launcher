//! Recent Notes transfers Tag first, while stock registers Count first.
use super::*;
use recent_notes_properties::{COUNT, TAG};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum NotesControl {
    Count,
    Tag,
    Snippet,
    Mode,
}

impl NotesControl {
    const ALL: [Self; 4] = [Self::Count, Self::Tag, Self::Snippet, Self::Mode];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Checkbox, ComboBox, Slider, TextEntry};
        match self {
            Self::Count => ("recent-notes/count", "Recent note count", Slider),
            Self::Tag => ("recent-notes/filter-tag", "Filter notes by tag", TextEntry),
            Self::Snippet => ("recent-notes/show-snippet", "Show note snippets", Checkbox),
            Self::Mode => ("recent-notes/open-mode", "Note open mode", ComboBox),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity<T = FocusHandle> {
    token: SlotToken,
    inputs: [EntityId; 2],
    mode: T,
}

impl Identity {
    fn current(editor: &Editor) -> Option<Self> {
        let fields = editor.current_recent_notes_fields()?;
        editor.recent_notes_config(fields.token)?.ok()?;
        Some(Self {
            token: fields.token,
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            mode: fields.mode_focus.clone(),
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<NotesControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != "recent_notes" {
            return None;
        }
        let identity = Identity::current(editor)?;
        let fields = editor.current_recent_notes_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, "recent_notes")?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.notes.as_ref())
            .filter(|previous| previous.identity == identity);
        let rows = NotesControl::ALL
            .into_iter()
            .enumerate()
            .map(|(position, role)| {
                let (path, label, kind) = role.spec();
                let focus = match role {
                    NotesControl::Count => fields.inputs[COUNT].focus_handle(cx),
                    NotesControl::Tag => fields.inputs[TAG].focus_handle(cx),
                    NotesControl::Mode => fields.mode_focus.clone(),
                    NotesControl::Snippet => previous
                        .and_then(|p| p.controls.rows.get(&role))
                        .map(|target| target.focus.clone())
                        .unwrap_or_else(|| cx.focus_handle()),
                };
                (
                    role,
                    Target {
                        name: format!("slot/{:?}/widget/recent_notes/{path}", fields.token),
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
    pub(super) fn notes_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != "recent_notes"
            || properties.notes.as_ref().map(|targets| &targets.identity)
                == Identity::current(self).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn notes_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> RowBindings<'_, NotesControl> {
        let bindings = self
            .property_target(token, "recent_notes", Property::Reset, disabled)
            .filter(|_| self.notes_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings.and_then(|p| p.notes.as_ref()).map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, NotesControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn notes_focus(
        &self,
        role: NotesControl,
    ) -> Option<&FocusHandle> {
        self.targets?.rows.get(&role).map(|target| &target.focus)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn notes_control(
        &self,
        role: NotesControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        let measured = self.wrap(target, element, cx);
        // Inputs already sit in horizontal label rows. Give standalone
        // controls the same intrinsic width inside the settings column.
        if matches!(role, NotesControl::Snippet | NotesControl::Mode) {
            div().flex().child(measured).into_any_element()
        } else {
            measured
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, NotesControl as Notes, Orders, Owner, Property};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, PhysicalKeydown, clipped_jump_geometry,
        scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn measured(core: &ScopedJump, valid: bool, height: f32) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "recent_notes").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "recent_notes".into(),
            count: None,
            quick: None,
        };
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(height)));
        let (reset, label, kind, _) = owner.spec(Property::Reset);
        let meta = TargetMetadata::new(core.id(reset), label, kind, orders.reset);
        draft
            .targets
            .push(clipped_jump_geometry(meta, viewport, viewport).unwrap());
        for (position, role) in Notes::ALL.into_iter().enumerate() {
            if !valid {
                continue;
            }
            let (name, label, kind) = role.spec();
            let row = Bounds::new(
                point(px(0.), px(position as f32 * 32.)),
                size(px(100.), px(28.)),
            );
            let meta = TargetMetadata::new(core.id(name), label, kind, orders.at(position));
            if let Some(target) = clipped_jump_geometry(meta, row, viewport) {
                draft.targets.push(target);
            }
        }
        draft.targets.reverse();
        draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        )
    }

    #[test]
    fn recent_notes_controls_interleave_with_both_collapsed_slots_and_focus_before_activation() {
        let mut core = mounted();
        let frame = measured(&core, true, 280.);
        assert!(core.controller.start(&frame));
        for (path, hint) in [
            ("host/presentation", "A"),
            ("recent-notes/count", "B"),
            ("recent-notes/filter-tag", "C"),
            ("grid/rows", "D"),
            ("grid/columns", "E"),
            ("recent-notes/show-snippet", "F"),
            ("recent-notes/open-mode", "H"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(path)).unwrap().as_str(),
                hint,
                "{path}"
            );
        }
        let (scope, _, _) = collapsed_pair(&core, 0);
        let reset = format!("slot/{:?}/reset-settings", scope.selected.unwrap());
        assert_eq!(
            core.controller.hint_for(&core.id(reset)).unwrap().as_str(),
            "ZG"
        );
        let event = PhysicalKeydown {
            hwnd: 42,
            virtual_key: b'F'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let focus = core
            .controller
            .process_key_down(event, Some(&frame), core.generation);
        assert_eq!(
            focus.selected_target,
            Some(core.id("recent-notes/show-snippet"))
        );
        let held = core.controller.process_key_down(
            PhysicalKeydown {
                held: true,
                ..event
            },
            Some(&frame),
            core.generation,
        );
        assert!(held.consumed && held.selected_target.is_none());
        let fresh = core.controller.process_key_down(
            PhysicalKeydown {
                virtual_key: 0x20,
                ..event
            },
            Some(&frame),
            core.generation,
        );
        assert!(!fresh.consumed && fresh.selected_target.is_none());
    }

    #[test]
    fn recent_notes_requires_exact_inputs_and_mode_trigger_and_visible_valid_controls() {
        let core = mounted();
        let (scope, _, _) = collapsed_pair(&core, 0);
        let identity = Identity {
            token: scope.selected.unwrap(),
            inputs: [1u64, 2].map(EntityId::from),
            mode: EntityId::from(3u64),
        };
        for index in 0..2 {
            let mut replaced = identity;
            replaced.inputs[index] = EntityId::from(23u64);
            assert_ne!(identity, replaced);
        }
        assert_ne!(
            identity,
            Identity {
                mode: EntityId::from(4u64),
                ..identity
            }
        );
        assert_ne!(
            identity,
            Identity {
                token: collapsed_pair(&core, 1).0.selected.unwrap(),
                ..identity
            }
        );
        let clipped = measured(&core, true, 96.);
        assert!(!clipped.has_target(&core.id("recent-notes/open-mode")));
        assert!(clipped.has_target(&core.id("recent-notes/show-snippet")));
        let invalid = measured(&core, false, 280.);
        for role in Notes::ALL {
            assert!(!invalid.has_target(&core.id(role.spec().0)));
        }
        assert!(invalid.has_target(&core.id(format!("slot/{:?}/reset-settings", identity.token))));
    }
}
