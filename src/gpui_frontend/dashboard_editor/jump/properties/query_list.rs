//! Query List uses the four retained inputs and the mounted mode trigger.
use super::*;
use multi_launcher::dashboard::widgets::RefreshMode;
use query_list_properties::QUERY;
use tempfiles_properties::Number;

const WIDGET: &str = "query_list";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum QueryListControl {
    Query,
    Count,
    Interval,
    Mode,
    Throttle,
    Descriptions,
}
pub(in crate::gpui_frontend::dashboard_editor) type QueryListBindings<'a> =
    RowBindings<'a, QueryListControl>;

impl QueryListControl {
    const ALL: [Self; 6] = [
        Self::Query,
        Self::Count,
        Self::Interval,
        Self::Mode,
        Self::Throttle,
        Self::Descriptions,
    ];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{Checkbox, ComboBox, Slider, TextEntry};
        match self {
            Self::Query => ("query-list/query", "Search query", TextEntry),
            Self::Count => ("query-list/count", "Search result count", Slider),
            Self::Interval => ("query_list/refresh-interval", "Refresh interval", Slider),
            Self::Mode => ("query_list/refresh-mode", "Refresh mode", ComboBox),
            Self::Throttle => ("query_list/refresh-throttle", "Refresh throttle", Slider),
            Self::Descriptions => (
                "query-list/show-descriptions",
                "Show descriptions",
                Checkbox,
            ),
        }
    }

    fn mounted(mode: RefreshMode) -> impl Iterator<Item = Self> {
        Self::ALL
            .into_iter()
            .filter(move |role| *role != Self::Throttle || Number::Throttle.visible(mode))
    }

    fn focus(self, fields: &query_list_properties::Fields, cx: &App) -> FocusHandle {
        match self {
            Self::Query => fields.inputs[QUERY].focus_handle(cx),
            Self::Count => fields.inputs[Number::Limit as usize].focus_handle(cx),
            Self::Interval => fields.inputs[Number::Interval as usize].focus_handle(cx),
            Self::Throttle => fields.inputs[Number::Throttle as usize].focus_handle(cx),
            Self::Mode => fields.mode_focus.clone(),
            Self::Descriptions => fields.descriptions_focus.clone(),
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
        let fields = editor
            .current_query_list_fields()
            .filter(|fields| fields.valid)?;
        Some(Self {
            token: fields.token,
            mount: (fields.mount.owner_identity(), fields.mount.generation()),
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            trigger: fields.mode_focus.clone(),
            popup: fields.mode_popup.clone(),
            mode: editor.query_list_config(fields.token)?.refresh_mode,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<QueryListControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != WIDGET {
            return None;
        }
        let identity = Identity::current(editor)?;
        let fields = editor.current_query_list_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, WIDGET)?;
        let rows = QueryListControl::mounted(identity.mode)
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
    pub(super) fn query_list_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != WIDGET
            || properties
                .query_list
                .as_ref()
                .map(|targets| &targets.identity)
                == Identity::current(self).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn query_list_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
    ) -> QueryListBindings<'_> {
        let bindings = self
            .property_target(token, WIDGET, Property::Reset, disabled)
            .filter(|_| self.query_list_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.query_list.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, QueryListControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn query_list_control(
        &self,
        role: QueryListControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        let measured = self.wrap(target, element, cx);
        if role == QueryListControl::Descriptions {
            div().flex().child(measured).into_any_element()
        } else {
            measured
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, Orders, Owner, Property, QueryListControl as Role, RefreshMode};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, PhysicalKeydown, clipped_jump_geometry,
        scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn measured(core: &ScopedJump, mode: Option<RefreshMode>, height: f32) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "query_list").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "query_list".into(),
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
    fn query_list_parent_interleaves_controls_and_focus_needs_fresh_activation() {
        for (mode, descriptions, reset) in [
            (RefreshMode::Throttled, "K", "ZI"),
            (RefreshMode::Manual, "J", "ZH"),
        ] {
            let mut core = mounted();
            let frame = measured(&core, Some(mode), 300.);
            assert!(core.controller.start(&frame));
            for (path, expected) in [
                ("host/presentation", "A"),
                ("query-list/query", "B"),
                ("query-list/count", "C"),
                ("grid/rows", "D"),
                ("grid/columns", "E"),
                ("query_list/refresh-interval", "F"),
                ("query_list/refresh-mode", "H"),
                ("query-list/show-descriptions", descriptions),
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
                assert_eq!(core.controller.hint_for(&throttle).unwrap().as_str(), "J");
            } else {
                assert!(!frame.has_target(&throttle));
            }
            let event = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'H'.into(),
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
                Some(core.id("query_list/refresh-mode"))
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
    fn query_list_omit_unmounted_and_clipped_branches_and_retire_replaced_fields() {
        let core = mounted();
        let mode = RefreshMode::Throttled;
        let clipped = measured(&core, Some(mode), 96.);
        for role in [Role::Query, Role::Count, Role::Interval] {
            assert!(clipped.has_target(&core.id(role.spec().0)));
        }
        for role in [Role::Mode, Role::Throttle, Role::Descriptions] {
            assert!(!clipped.has_target(&core.id(role.spec().0)));
        }
        let invalid = measured(&core, None, 300.);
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
