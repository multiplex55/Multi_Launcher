//! Stock interleaves the selected Tempfiles settings with the editor toolbar.
use super::*;
use multi_launcher::dashboard::widgets::RefreshMode;
use tempfiles_properties::Number;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum TempfilesControl {
    Limit,
    Interval,
    Mode,
    Throttle,
}

impl TempfilesControl {
    const ALL: [Self; 4] = [Self::Limit, Self::Interval, Self::Mode, Self::Throttle];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{ComboBox, Slider};
        match self {
            Self::Limit => ("limit", "Temporary file limit", Slider),
            Self::Interval => ("tempfiles/refresh-interval", "Refresh interval", Slider),
            Self::Mode => ("tempfiles/refresh-mode", "Refresh mode", ComboBox),
            Self::Throttle => ("tempfiles/refresh-throttle", "Refresh throttle", Slider),
        }
    }

    fn visible(self, mode: RefreshMode) -> bool {
        self != Self::Throttle || Number::Throttle.visible(mode)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity<T = FocusHandle> {
    token: SlotToken,
    inputs: [EntityId; 3],
    mode: T,
    effective: RefreshMode,
}

impl Identity {
    fn current(editor: &Editor) -> Option<Self> {
        let fields = editor.current_tempfiles_fields()?;
        if !fields.valid {
            return None;
        }
        let effective = editor.tempfiles_config(fields.token)?.refresh_mode;
        Some(Self {
            token: fields.token,
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            mode: fields.mode_focus.clone(),
            effective,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<TempfilesControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != "tempfiles" {
            return None;
        }
        let identity = Identity::current(editor)?;
        let fields = editor.current_tempfiles_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, "tempfiles")?;
        let rows = TempfilesControl::ALL
            .into_iter()
            .enumerate()
            .filter(|(_, role)| role.visible(identity.effective))
            .map(|(position, role)| {
                let (path, label, kind) = role.spec();
                let focus = match role {
                    TempfilesControl::Limit => {
                        fields.inputs[Number::Limit as usize].focus_handle(cx)
                    }
                    TempfilesControl::Interval => {
                        fields.inputs[Number::Interval as usize].focus_handle(cx)
                    }
                    TempfilesControl::Throttle => {
                        fields.inputs[Number::Throttle as usize].focus_handle(cx)
                    }
                    TempfilesControl::Mode => fields.mode_focus.clone(),
                };
                (
                    role,
                    Target {
                        name: format!("slot/{:?}/widget/tempfiles/{path}", fields.token),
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
    pub(super) fn tempfiles_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != "tempfiles"
            || properties
                .tempfiles
                .as_ref()
                .map(|targets| &targets.identity)
                == Identity::current(self).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn tempfiles_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> RowBindings<'_, TempfilesControl> {
        let bindings = self
            .property_target(token, "tempfiles", Property::Reset, disabled)
            .filter(|_| self.tempfiles_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.tempfiles.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, TempfilesControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn tempfiles_control(
        &self,
        role: TempfilesControl,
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
    use super::{Identity, Orders, Owner, Property, RefreshMode, TempfilesControl as Tempfiles};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, PhysicalKeydown, clipped_jump_geometry,
        scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn measured(core: &ScopedJump, mode: Option<RefreshMode>, height: f32) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "tempfiles").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "tempfiles".into(),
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
        for (position, role) in Tempfiles::ALL.into_iter().enumerate() {
            if !mode.is_some_and(|mode| role.visible(mode)) {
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
    fn tempfiles_controls_interleave_with_both_collapsed_slots_and_focus_before_activation() {
        let mut core = mounted();
        let frame = measured(&core, Some(RefreshMode::Throttled), 280.);
        assert!(core.controller.start(&frame));
        for (path, hint) in [
            ("host/presentation", "A"),
            ("limit", "B"),
            ("tempfiles/refresh-interval", "C"),
            ("grid/rows", "D"),
            ("grid/columns", "E"),
            ("tempfiles/refresh-mode", "F"),
            ("tempfiles/refresh-throttle", "H"),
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
            Some(core.id("tempfiles/refresh-mode"))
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
    fn tempfiles_requires_exact_inputs_and_mode_trigger_and_visible_valid_controls() {
        let core = mounted();
        let (scope, _, _) = collapsed_pair(&core, 0);
        let identity = Identity {
            token: scope.selected.unwrap(),
            inputs: [1u64, 2, 6].map(EntityId::from),
            mode: EntityId::from(3u64),
            effective: RefreshMode::Throttled,
        };
        for index in 0..3 {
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
        for mode in [RefreshMode::Auto, RefreshMode::Manual] {
            assert_ne!(
                identity,
                Identity {
                    effective: mode,
                    ..identity
                }
            );
            let hidden = measured(&core, Some(mode), 280.);
            assert!(!hidden.has_target(&core.id("tempfiles/refresh-throttle")));
            assert!(hidden.has_target(&core.id("tempfiles/refresh-mode")));
        }
        let clipped = measured(&core, Some(RefreshMode::Throttled), 96.);
        assert!(!clipped.has_target(&core.id("tempfiles/refresh-throttle")));
        assert!(clipped.has_target(&core.id("tempfiles/refresh-mode")));
        let invalid = measured(&core, None, 280.);
        for role in Tempfiles::ALL {
            assert!(!invalid.has_target(&core.id(role.spec().0)));
        }
        assert!(invalid.has_target(&core.id(format!("slot/{:?}/reset-settings", identity.token))));
    }
}
