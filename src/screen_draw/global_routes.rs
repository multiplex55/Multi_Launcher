//! Screen Draw's process-wide routes. Canvas shortcuts remain local to the
//! native canvas and use the shared local shortcut resolver.

use crate::hotkey::{
    Hotkey, parse_hotkey,
    directory::{AppliedRouteReceipt, EntryId},
    launcher_invocation::{RelatedAction, RelatedBinding},
    validation::hotkeys_can_cofire,
};
use crate::settings::Settings;

use super::ScreenDrawSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenDrawGlobalRoute {
    Launch,
    Emergency,
}

impl ScreenDrawGlobalRoute {
    pub const ALL: [Self; 2] = [Self::Launch, Self::Emergency];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Launch => "screen_draw.launch",
            Self::Emergency => "screen_draw.emergency",
        }
    }

    pub fn action(self) -> RelatedAction {
        match self {
            Self::Launch => RelatedAction::ScreenDrawLaunch,
            Self::Emergency => RelatedAction::ScreenDrawEmergency,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenDrawRouteState {
    Disabled,
    Invalid,
    Conflict(&'static str),
    Configured(Hotkey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenDrawGlobalRoutes {
    routes: [(Option<String>, ScreenDrawRouteState); 2],
}

impl ScreenDrawGlobalRoutes {
    /// Match the stock process-wide registration policy. An absent plugin
    /// entry leaves launch unconfigured and retains the default emergency key.
    pub fn from_settings(settings: &Settings) -> Self {
        let configured = settings.plugin_settings.get("screen_draw").cloned();
        let present = configured.is_some();
        let draw = configured
            .map(serde_json::from_value::<ScreenDrawSettings>)
            .transpose();
        let Ok(draw) = draw else {
            return Self {
                routes: [(None, ScreenDrawRouteState::Invalid), (None, ScreenDrawRouteState::Invalid)],
            };
        };
        let draw = draw.unwrap_or_default();
        let reserved = [
            ("launcher toggle", Some(settings.hotkey())),
            ("quit launcher", settings.quit_hotkey()),
            ("help launcher", settings.help_hotkey()),
        ];
        let classify = |chord: Option<&str>| {
            let Some(chord) = chord else { return ScreenDrawRouteState::Disabled };
            let Some(parsed) = parse_hotkey(chord) else { return ScreenDrawRouteState::Invalid };
            if let Some((name, _)) = reserved.iter().find(|(_, existing)| {
                existing.is_some_and(|existing| hotkeys_can_cofire(parsed, existing))
            }) {
                ScreenDrawRouteState::Conflict(name)
            } else {
                ScreenDrawRouteState::Configured(parsed)
            }
        };
        let emergency_text = draw.emergency_hotkey.as_str();
        let emergency = classify(Some(emergency_text));
        let launch_text = present.then(|| draw.launch_hotkey.as_ref().map(|c| c.as_str())).flatten();
        let mut launch = classify(launch_text);
        if let (ScreenDrawRouteState::Configured(launch_key), ScreenDrawRouteState::Configured(emergency_key)) =
            (launch, emergency)
            && hotkeys_can_cofire(launch_key, emergency_key)
        {
            launch = ScreenDrawRouteState::Conflict("Screen Draw emergency");
        }
        Self {
            routes: [
                (launch_text.map(str::to_owned), launch),
                (Some(emergency_text.to_owned()), emergency),
            ],
        }
    }

    fn index(route: ScreenDrawGlobalRoute) -> usize {
        match route {
            ScreenDrawGlobalRoute::Launch => 0,
            ScreenDrawGlobalRoute::Emergency => 1,
        }
    }

    pub fn state(&self, route: ScreenDrawGlobalRoute) -> ScreenDrawRouteState {
        self.routes[Self::index(route)].1
    }

    pub fn chord(&self, route: ScreenDrawGlobalRoute) -> Option<&str> {
        self.routes[Self::index(route)].0.as_deref()
    }

    pub fn bindings(&self) -> Vec<RelatedBinding> {
        ScreenDrawGlobalRoute::ALL
            .into_iter()
            .filter_map(|route| match self.state(route) {
                ScreenDrawRouteState::Configured(hotkey) => Some(RelatedBinding {
                    hotkey,
                    action: route.action(),
                }),
                _ => None,
            })
            .collect()
    }

    /// Publish only routes present in the runtime owner's acknowledged
    /// binding set. A configured chord alone is never an installation receipt.
    pub fn applied_receipts(
        &self,
        installed: &[RelatedBinding],
        source_revision: u64,
        generation: u64,
    ) -> Vec<AppliedRouteReceipt> {
        ScreenDrawGlobalRoute::ALL
            .into_iter()
            .filter_map(|route| {
                let ScreenDrawRouteState::Configured(hotkey) = self.state(route) else { return None };
                if !installed.iter().any(|binding| binding.hotkey == hotkey && binding.action == route.action()) {
                    return None;
                }
                Some(AppliedRouteReceipt {
                        id: EntryId::new(route.id()),
                        chord: self.chord(route)?.to_owned(),
                        source_revision,
                        generation,
                    })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn absent_and_disabled_launch_do_not_create_a_receipt() {
        let mut settings = Settings::default();
        let routes = ScreenDrawGlobalRoutes::from_settings(&settings);
        assert_eq!(routes.state(ScreenDrawGlobalRoute::Launch), ScreenDrawRouteState::Disabled);
        assert!(matches!(routes.state(ScreenDrawGlobalRoute::Emergency), ScreenDrawRouteState::Configured(_)));
        settings.plugin_settings.insert("screen_draw".into(), json!({ "launch_hotkey": null }));
        let routes = ScreenDrawGlobalRoutes::from_settings(&settings);
        let installed = routes.bindings();
        let receipts = routes.applied_receipts(&installed, 2, 3);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].id.as_str(), "screen_draw.emergency");
    }

    #[test]
    fn conflicts_and_invalid_chords_are_omitted_before_registration() {
        let mut settings = Settings::default();
        settings.plugin_settings.insert("screen_draw".into(), json!({
            "launch_hotkey": "Ctrl+Shift+F12",
            "emergency_hotkey": "Ctrl+Shift+F12"
        }));
        let routes = ScreenDrawGlobalRoutes::from_settings(&settings);
        assert_eq!(routes.state(ScreenDrawGlobalRoute::Launch), ScreenDrawRouteState::Conflict("Screen Draw emergency"));
        assert_eq!(routes.bindings().len(), 1);
        settings.hotkey = Some("F2".into());
        settings.plugin_settings.insert("screen_draw".into(), json!({
            "launch_hotkey": "F2",
            "emergency_hotkey": "invalid"
        }));
        let routes = ScreenDrawGlobalRoutes::from_settings(&settings);
        assert!(matches!(routes.state(ScreenDrawGlobalRoute::Launch), ScreenDrawRouteState::Conflict(_)));
        assert_eq!(routes.state(ScreenDrawGlobalRoute::Emergency), ScreenDrawRouteState::Invalid);
        assert!(routes.bindings().is_empty());
    }

    #[test]
    fn receipts_require_exact_installed_action_and_chord() {
        let mut settings = Settings::default();
        settings.plugin_settings.insert("screen_draw".into(), json!({ "launch_hotkey": "Alt+F11" }));
        let routes = ScreenDrawGlobalRoutes::from_settings(&settings);
        let mut installed = routes.bindings();
        assert_eq!(installed.len(), 2);
        installed[0].hotkey = parse_hotkey("Alt+F10").unwrap();
        let receipts = routes.applied_receipts(&installed, 12, 17);
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].id.as_str(), "screen_draw.emergency");
        assert_eq!((receipts[0].source_revision, receipts[0].generation), (12, 17));
        assert!(routes.applied_receipts(&[], 13, 18).is_empty());
    }
}
