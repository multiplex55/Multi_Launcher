//! Scratchpad uses the four retained inputs and the mounted mode trigger.
use super::*;
use multi_launcher::dashboard::widgets::RefreshMode;

const WIDGET: &str = "scratchpad";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum ScratchpadControl {
    Interval,
    Mode,
    Throttle,
    Debounce,
    Path,
}

impl ScratchpadControl {
    const ALL: [Self; 5] = [
        Self::Interval,
        Self::Mode,
        Self::Throttle,
        Self::Debounce,
        Self::Path,
    ];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{ComboBox, Slider, TextEntry};
        match self {
            Self::Interval => ("scratchpad/refresh-interval", "Refresh interval", Slider),
            Self::Mode => ("scratchpad/refresh-mode", "Refresh mode", ComboBox),
            Self::Throttle => ("scratchpad/refresh-throttle", "Refresh throttle", Slider),
            Self::Debounce => ("scratchpad/debounce", "Save debounce", Slider),
            Self::Path => (
                "scratchpad/storage-path",
                "Scratchpad storage file",
                TextEntry,
            ),
        }
    }

    fn mounted(mode: RefreshMode) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |role| *role != Self::Throttle || mode == RefreshMode::Throttled)
    }

    fn focus(self, fields: &scratchpad_properties::Fields, cx: &App) -> FocusHandle {
        let [interval, throttle, debounce] = &fields.inputs;
        match self {
            Self::Interval => interval.focus_handle(cx),
            Self::Throttle => throttle.focus_handle(cx),
            Self::Debounce => debounce.focus_handle(cx),
            Self::Mode => fields.mode_focus.clone(),
            Self::Path => fields.path.focus_handle(cx),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity<T = FocusHandle> {
    token: SlotToken,
    mount: (u64, u64),
    inputs: [EntityId; 4],
    trigger: T,
    popup: T,
    mode: RefreshMode,
}

impl Identity {
    fn current(editor: &Editor) -> Option<Self> {
        let fields = editor.current_scratchpad_fields()?;
        let [interval, throttle, debounce] = &fields.inputs;
        Some(Self {
            token: fields.token,
            mount: (fields.mount.owner_identity(), fields.mount.generation()),
            inputs: [interval, throttle, debounce, &fields.path].map(|input| input.entity_id()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
            mode: editor.scratchpad_effective_mode(fields.token)?,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<ScratchpadControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != WIDGET {
            return None;
        }
        let identity = Identity::current(editor)?;
        let fields = editor.current_scratchpad_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, WIDGET)?;
        let rows = ScratchpadControl::mounted(identity.mode)
            .enumerate()
            .map(|(position, role)| {
                let (path, label, kind) = role.spec();
                (
                    role,
                    Target {
                        name: format!("slot/{:?}/widget/{WIDGET}/{path}", fields.token),
                        label,
                        kind,
                        order: orders.at(position),
                        focus: role.focus(fields, cx),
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
    pub(super) fn scratchpad_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != WIDGET
            || properties
                .scratchpad
                .as_ref()
                .map(|targets| &targets.identity)
                == Identity::current(self).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn scratchpad_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> RowBindings<'_, ScratchpadControl> {
        let bindings = self
            .property_target(token, WIDGET, Property::Reset, disabled)
            .filter(|_| self.scratchpad_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.scratchpad.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, ScratchpadControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn scratchpad_control(
        &self,
        role: ScratchpadControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        self.wrap(target, element, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, Orders, Owner, Property, RefreshMode, ScratchpadControl as Role};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, PhysicalKeydown, clipped_jump_geometry,
        scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn measured(
        core: &ScopedJump,
        mode: Option<RefreshMode>,
        height: f32,
        grid_visible: bool,
    ) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "scratchpad").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "scratchpad".into(),
            count: None,
            quick: None,
        };
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        if !grid_visible {
            let grid = [core.id("grid/rows"), core.id("grid/columns")];
            draft
                .targets
                .retain(|target| !grid.contains(target.metadata.id()));
        }
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(400.), px(height)));
        let (reset, label, kind, _) = owner.spec(Property::Reset);
        let meta = TargetMetadata::new(core.id(reset), label, kind, orders.reset);
        draft
            .targets
            .push(clipped_jump_geometry(meta, viewport, viewport).unwrap());
        for (position, role) in mode.into_iter().flat_map(Role::mounted).enumerate() {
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
    fn scratchpad_parent_interleaves_controls_and_focus_needs_fresh_activation() {
        for (mode, debounce, path, reset) in [
            (RefreshMode::Throttled, "H", "J", "ZH"),
            (RefreshMode::Manual, "F", "H", "ZG"),
            (RefreshMode::Auto, "F", "H", "ZG"),
        ] {
            let mut core = mounted();
            let frame = measured(&core, Some(mode), 300., true);
            assert!(core.controller.start(&frame));
            for (path, expected) in [
                ("host/presentation", "A"),
                ("scratchpad/refresh-interval", "B"),
                ("scratchpad/refresh-mode", "C"),
                ("grid/rows", "D"),
                ("grid/columns", "E"),
                ("scratchpad/debounce", debounce),
                ("scratchpad/storage-path", path),
            ] {
                assert_eq!(
                    core.controller.hint_for(&core.id(path)).unwrap().as_str(),
                    expected,
                    "{path}"
                );
            }
            let slot = collapsed_pair(&core, 0).0.selected.unwrap();
            assert_eq!(
                core.controller
                    .hint_for(&core.id(format!("slot/{slot:?}/reset-settings")))
                    .unwrap()
                    .as_str(),
                reset
            );
            let throttle = core.id(Role::Throttle.spec().0);
            if mode == RefreshMode::Throttled {
                assert_eq!(core.controller.hint_for(&throttle).unwrap().as_str(), "F");
            } else {
                assert!(!frame.has_target(&throttle));
            }
            let event = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'C'.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let result = core
                .controller
                .process_key_down(event, Some(&frame), core.generation);
            assert_eq!(
                result.selected_target,
                Some(core.id("scratchpad/refresh-mode"))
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
                    virtual_key: 0x0d,
                    ..event
                },
                Some(&frame),
                core.generation,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }

    #[test]
    fn scratchpad_scrolled_throttle_matches_stock_with_both_grid_fields_above_the_viewport() {
        let mut core = mounted();
        let frame = measured(&core, Some(RefreshMode::Throttled), 300., false);
        assert!(core.controller.start(&frame));
        for (name, expected) in [
            ("host/presentation", "A"),
            ("scratchpad/refresh-interval", "B"),
            ("scratchpad/refresh-mode", "C"),
            ("scratchpad/refresh-throttle", "D"),
            ("show-preview", "E"),
            ("scratchpad/debounce", "F"),
            ("snap-on-edit", "G"),
            ("scratchpad/storage-path", "H"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(name)).unwrap().as_str(),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn scratchpad_omit_unmounted_and_clipped_branches_and_retire_replaced_fields() {
        let core = mounted();
        let mode = RefreshMode::Throttled;
        let clipped = measured(&core, Some(mode), 96., true);
        for role in [Role::Interval, Role::Mode, Role::Throttle] {
            assert!(clipped.has_target(&core.id(role.spec().0)));
        }
        for role in [Role::Debounce, Role::Path] {
            assert!(!clipped.has_target(&core.id(role.spec().0)));
        }
        let invalid = measured(&core, None, 300., true);
        for role in Role::ALL {
            assert!(!invalid.has_target(&core.id(role.spec().0)));
        }
        let identity = Identity {
            token: collapsed_pair(&core, 0).0.selected.unwrap(),
            mount: (9, 1),
            inputs: [1u64, 2, 3, 4].map(EntityId::from),
            trigger: EntityId::from(5u64),
            popup: EntityId::from(6u64),
            mode,
        };
        assert!(invalid.has_target(&core.id(format!("slot/{:?}/reset-settings", identity.token))));
        for index in 0..4 {
            let mut replaced = identity;
            replaced.inputs[index] = EntityId::from(20u64);
            assert_ne!(identity, replaced);
        }
        assert_ne!(
            identity,
            Identity {
                mount: (9, 2),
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
        assert_ne!(
            identity,
            Identity {
                trigger: EntityId::from(8u64),
                ..identity
            }
        );
        assert_ne!(
            identity,
            Identity {
                popup: EntityId::from(8u64),
                ..identity
            }
        );
        assert_ne!(
            identity,
            Identity {
                mode: RefreshMode::Auto,
                ..identity
            }
        );
    }
}
