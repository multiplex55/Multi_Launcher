//! The stock Weather settings counter skips Use default only when the
//! configured preference is absent. A present empty string still gets a row.
use super::*;
use weather_properties::{LOCATION, URL};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum WeatherControl {
    Location,
    UseDefault,
    Url,
}

impl WeatherControl {
    fn ordered(default: Option<&str>) -> impl Iterator<Item = Self> {
        let has_default = default.is_some();
        [Self::Location, Self::UseDefault, Self::Url]
            .into_iter()
            .filter(move |role| *role != Self::UseDefault || has_default)
    }

    fn spec(self) -> (&'static str, &'static str, TargetKind) {
        match self {
            Self::Location => (
                "weather-site/location",
                "Weather location",
                TargetKind::TextEntry,
            ),
            Self::UseDefault => (
                "weather-site/use-default",
                "Use dashboard default location",
                TargetKind::Button,
            ),
            Self::Url => (
                "weather-site/url-template",
                "Weather URL template",
                TargetKind::TextEntry,
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    token: SlotToken,
    inputs: [EntityId; 2],
    default_location: Option<String>,
}

impl Identity {
    fn current(editor: &Editor, cx: &App) -> Option<Self> {
        let fields = editor
            .current_weather_fields()
            .filter(|fields| fields.valid)?;
        editor.weather_config(fields.token)?;
        let default_location = editor
            .root
            .upgrade()?
            .read(cx)
            .dashboard_source
            .settings
            .default_location
            .clone();
        Some(Self {
            token: fields.token,
            inputs: fields.inputs.each_ref().map(|input| input.entity_id()),
            default_location,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<WeatherControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != "weather_site" {
            return None;
        }
        let identity = Identity::current(editor, cx)?;
        let fields = editor.current_weather_fields()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, "weather_site")?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.weather.as_ref())
            .filter(|previous| previous.identity == identity);
        let rows = WeatherControl::ordered(identity.default_location.as_deref())
            .enumerate()
            .map(|(position, role)| {
                let (path, label, kind) = role.spec();
                let focus = match role {
                    WeatherControl::Location => fields.inputs[LOCATION].focus_handle(cx),
                    WeatherControl::Url => fields.inputs[URL].focus_handle(cx),
                    WeatherControl::UseDefault => previous
                        .and_then(|p| p.controls.rows.get(&role))
                        .map(|target| target.focus.clone())
                        .unwrap_or_else(|| cx.focus_handle()),
                };
                (
                    role,
                    Target {
                        name: format!("slot/{:?}/widget/weather_site/{path}", fields.token),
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
    pub(super) fn weather_targets_current(&self, cx: &App) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != "weather_site"
            || properties.weather.as_ref().map(|targets| &targets.identity)
                == Identity::current(self, cx).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn weather_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
        cx: &App,
    ) -> RowBindings<'_, WeatherControl> {
        let bindings = self
            .property_target(token, "weather_site", Property::Reset, disabled)
            .filter(|_| self.weather_targets_current(cx));
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.weather.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, WeatherControl> {
    pub(in crate::gpui_frontend::dashboard_editor) fn weather_input(
        &self,
        index: usize,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let role = match index {
            LOCATION => WeatherControl::Location,
            URL => WeatherControl::Url,
            _ => return element.into_any_element(),
        };
        let Some(target) = self.targets.and_then(|targets| targets.rows.get(&role)) else {
            return element.into_any_element();
        };
        self.wrap(target, element, cx)
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn weather_default(
        &self,
        button: Button,
        cx: &App,
    ) -> AnyElement {
        self.button(WeatherControl::UseDefault, button, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, Orders, Owner, Property, WeatherControl};
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpGeometryFrame, PhysicalKeydown, clipped_jump_geometry,
        scoped_jump::ScopedJump,
    };
    use gpui_kit::{Bounds, EntityId, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;

    fn measured(core: &ScopedJump, default: Option<&str>, height: f32) -> JumpGeometryFrame {
        let (scope, slots, frame) = collapsed_pair(core, 0);
        let orders = Orders::new(scope, &slots, "weather_site").unwrap();
        let owner = Owner {
            token: scope.selected.unwrap(),
            widget: "weather_site".into(),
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
        for (position, role) in WeatherControl::ordered(default).enumerate() {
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
    fn weather_default_button_is_present_even_for_empty_string_and_needs_fresh_activation() {
        for default in [Some("Fixture City"), Some("")] {
            let mut core = mounted();
            let frame = measured(&core, default, 96.);
            assert!(core.controller.start(&frame));
            for (path, hint) in [
                ("host/presentation", "A"),
                ("weather-site/location", "B"),
                ("weather-site/use-default", "C"),
                ("grid/rows", "D"),
                ("grid/columns", "E"),
                ("weather-site/url-template", "F"),
            ] {
                assert_eq!(
                    core.controller.hint_for(&core.id(path)).unwrap().as_str(),
                    hint,
                    "{path}"
                );
            }
            let event = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'C'.into(),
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
                Some(core.id("weather-site/use-default"))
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
    }

    #[test]
    fn weather_missing_default_compresses_order_and_only_measured_fields_are_eligible() {
        let mut core = mounted();
        let frame = measured(&core, None, 96.);
        assert!(!frame.has_target(&core.id("weather-site/use-default")));
        assert!(core.controller.start(&frame));
        for (path, hint) in [
            ("weather-site/location", "B"),
            ("weather-site/url-template", "C"),
        ] {
            assert_eq!(
                core.controller.hint_for(&core.id(path)).unwrap().as_str(),
                hint
            );
        }
        let clipped = measured(&core, Some("City"), 64.);
        assert!(clipped.has_target(&core.id("weather-site/use-default")));
        assert!(!clipped.has_target(&core.id("weather-site/url-template")));
    }

    #[test]
    fn weather_identity_rejects_replaced_fields_selection_and_changed_default() {
        let core = mounted();
        let identity = Identity {
            token: collapsed_pair(&core, 0).0.selected.unwrap(),
            inputs: [1u64, 2].map(EntityId::from),
            default_location: Some(String::new()),
        };
        for index in 0..2 {
            let mut changed = identity.clone();
            changed.inputs[index] = EntityId::from(9u64);
            assert_ne!(changed, identity);
        }
        assert_ne!(
            identity,
            Identity {
                default_location: None,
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
    }
}
