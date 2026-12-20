//! Parent hints resolve to the mounted editor inputs and dropdown triggers.
use super::*;
use multi_launcher::dashboard::widgets::RefreshMode;
use pinned_results_properties::QUERY;
use tempfiles_properties::Number;

const WIDGET: &str = "pinned_query_results";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum PinnedResultsControl {
    Engine,
    Query,
    Suggestions,
    Limit,
    Interval,
    Mode,
    Throttle,
    Click,
}
pub(in crate::gpui_frontend::dashboard_editor) type PinnedResultsBindings<'a> =
    RowBindings<'a, PinnedResultsControl>;

impl PinnedResultsControl {
    const ALL: [Self; 8] = [
        Self::Engine,
        Self::Query,
        Self::Suggestions,
        Self::Limit,
        Self::Interval,
        Self::Mode,
        Self::Throttle,
        Self::Click,
    ];

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        use TargetKind::{ComboBox, Slider, TextEntry};
        match self {
            Self::Engine => ("pinned-query-results/engine", "Search engine", ComboBox),
            Self::Query => ("pinned-query-results/query", "Pinned query", TextEntry),
            Self::Suggestions => (
                "pinned-query-results/suggestions",
                "Pinned query suggestions",
                ComboBox,
            ),
            Self::Limit => ("pinned-query-results/limit", "Pinned result limit", Slider),
            Self::Interval => (
                "pinned_query_results/refresh-interval",
                "Refresh interval",
                Slider,
            ),
            Self::Mode => (
                "pinned_query_results/refresh-mode",
                "Refresh mode",
                ComboBox,
            ),
            Self::Throttle => (
                "pinned_query_results/refresh-throttle",
                "Refresh throttle",
                Slider,
            ),
            Self::Click => (
                "pinned-query-results/click-behavior",
                "Pinned result click behavior",
                ComboBox,
            ),
        }
    }

    fn mounted(mode: RefreshMode, engines: bool, suggestions: bool) -> impl Iterator<Item = Self> {
        Self::ALL.into_iter().filter(move |role| match role {
            Self::Engine => engines,
            Self::Suggestions => suggestions,
            Self::Throttle => Number::Throttle.visible(mode),
            _ => true,
        })
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn trigger(self) -> Option<usize> {
        match self {
            Self::Engine => Some(0),
            Self::Suggestions => Some(1),
            Self::Mode => Some(2),
            Self::Click => Some(3),
            _ => None,
        }
    }

    fn focus(self, fields: &pinned_results_properties::Fields, cx: &App) -> Option<FocusHandle> {
        Some(match self {
            Self::Query => fields.inputs[QUERY].focus_handle(cx),
            Self::Limit => fields.inputs[Number::Limit as usize].focus_handle(cx),
            Self::Interval => fields.inputs[Number::Interval as usize].focus_handle(cx),
            Self::Throttle => fields.inputs[Number::Throttle as usize].focus_handle(cx),
            _ => fields.triggers[self.trigger()?].clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity<T = FocusHandle> {
    token: SlotToken,
    mount: (u64, u64),
    inputs: [EntityId; 4],
    triggers: [T; 4],
    mode: RefreshMode,
    engines: Vec<String>,
    suggestions: bool,
}

impl Identity {
    fn current(editor: &Editor, cx: &App) -> Option<Self> {
        let fields = editor
            .current_pinned_results_fields()
            .filter(|fields| fields.valid)?;
        let config = editor.pinned_results_config(fields.token)?;
        let (engines, suggestions) = editor.pinned_results_branches(&config, cx);
        Some(Self {
            token: fields.token,
            mount: (fields.mount.owner_identity(), fields.mount.generation()),
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            triggers: fields.triggers.clone(),
            mode: config.refresh_mode,
            engines,
            suggestions,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<PinnedResultsControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != WIDGET {
            return None;
        }
        let identity = Identity::current(editor, cx)?;
        let fields = editor.current_pinned_results_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, WIDGET)?;
        let rows = PinnedResultsControl::mounted(
            identity.mode,
            !identity.engines.is_empty(),
            identity.suggestions,
        )
        .enumerate()
        .filter_map(|(position, role)| {
            let (path, label, kind) = role.spec();
            Some((
                role,
                Target {
                    name: format!("slot/{:?}/widget/{WIDGET}/{path}", fields.token),
                    label,
                    kind,
                    order: orders.at(position),
                    focus: role.focus(fields, cx)?,
                },
            ))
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
    pub(super) fn pinned_results_targets_current(&self, cx: &App) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != WIDGET
            || properties
                .pinned_results
                .as_ref()
                .map(|targets| &targets.identity)
                == Identity::current(self, cx).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn pinned_results_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
        cx: &App,
    ) -> PinnedResultsBindings<'_> {
        let bindings = self
            .property_target(token, WIDGET, Property::Reset, disabled)
            .filter(|_| self.pinned_results_targets_current(cx));
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.pinned_results.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, PinnedResultsControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn pinned_result_control(
        &self,
        role: PinnedResultsControl,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        let wrapped = self.wrap(target, element, cx);
        if role.trigger().is_some() {
            div().flex().child(wrapped).into_any_element()
        } else {
            wrapped
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, Orders, Owner, PinnedResultsControl as Role, Property, RefreshMode};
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
        engines: bool,
        suggestions: bool,
        height: f32,
    ) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "pinned_query_results").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "pinned_query_results".into(),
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
        for (position, role) in mode
            .into_iter()
            .flat_map(|mode| Role::mounted(mode, engines, suggestions))
            .enumerate()
        {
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
    fn pinned_results_parent_interleaves_controls_and_focus_needs_fresh_activation() {
        for (mode, click, reset) in [
            (RefreshMode::Throttled, "P", "ZK"),
            (RefreshMode::Manual, "N", "ZJ"),
        ] {
            let mut core = mounted();
            let frame = measured(&core, Some(mode), true, true, 300.);
            assert!(core.controller.start(&frame));
            for (path, expected) in [
                ("host/presentation", "A"),
                ("pinned-query-results/engine", "B"),
                ("pinned-query-results/query", "C"),
                ("grid/rows", "D"),
                ("grid/columns", "E"),
                ("pinned-query-results/suggestions", "F"),
                ("pinned-query-results/limit", "H"),
                ("pinned_query_results/refresh-interval", "J"),
                ("pinned_query_results/refresh-mode", "K"),
                ("pinned-query-results/click-behavior", click),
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
                assert_eq!(core.controller.hint_for(&throttle).unwrap().as_str(), "N");
            } else {
                assert!(!frame.has_target(&throttle));
            }
            let event = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'B'.into(),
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
                Some(core.id("pinned-query-results/engine"))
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
    fn pinned_results_omit_unmounted_and_clipped_branches_and_retire_replaced_fields() {
        let core = mounted();
        let mode = RefreshMode::Throttled;
        let clipped = measured(&core, Some(mode), true, true, 160.);
        for role in [
            Role::Engine,
            Role::Query,
            Role::Suggestions,
            Role::Limit,
            Role::Interval,
        ] {
            assert!(clipped.has_target(&core.id(role.spec().0)));
        }
        for role in [Role::Mode, Role::Throttle, Role::Click] {
            assert!(!clipped.has_target(&core.id(role.spec().0)));
        }
        let reduced = measured(&core, Some(RefreshMode::Auto), false, false, 300.);
        for role in [Role::Engine, Role::Suggestions, Role::Throttle] {
            assert!(!reduced.has_target(&core.id(role.spec().0)));
        }
        assert!(reduced.has_target(&core.id(Role::Click.spec().0)));
        let invalid = measured(&core, None, true, true, 300.);
        for role in Role::ALL {
            assert!(!invalid.has_target(&core.id(role.spec().0)));
        }
        let identity = Identity {
            token: collapsed_pair(&core, 0).0.selected.unwrap(),
            mount: (9, 1),
            inputs: [1u64, 2, 3, 4].map(EntityId::from),
            triggers: [5u64, 6, 7, 8].map(EntityId::from),
            mode,
            engines: vec!["folders".into()],
            suggestions: true,
        };
        assert!(invalid.has_target(&core.id(format!("slot/{:?}/reset-settings", identity.token))));
        for index in 0..4 {
            let mut replaced = identity.clone();
            replaced.inputs[index] = EntityId::from(20u64);
            assert_ne!(identity, replaced);
            let mut replaced = identity.clone();
            replaced.triggers[index] = EntityId::from(30u64);
            assert_ne!(identity, replaced);
        }
        assert_ne!(
            identity,
            Identity {
                mount: (9, 2),
                ..identity.clone()
            }
        );
        assert_ne!(
            identity,
            Identity {
                token: collapsed_pair(&core, 1).0.selected.unwrap(),
                ..identity.clone()
            }
        );
        assert_ne!(
            identity,
            Identity {
                engines: vec!["omni_search".into()],
                ..identity.clone()
            }
        );
    }
}
