//! Jump only focuses these buttons. The checked property callbacks own every edit.
use super::*;
use multi_launcher::dashboard::widgets::RefreshMode;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum MediaControl {
    LimitDown,
    LimitUp,
    Interval,
    ManualOnly,
    Auto,
    Manual,
    Throttled,
    Throttle,
    Play,
    Pause,
    Previous,
    Next,
    Health,
    Autosave,
}

impl MediaControl {
    pub(in crate::gpui_frontend::dashboard_editor) fn mode(mode: RefreshMode) -> Self {
        match mode {
            RefreshMode::Auto => Self::Auto,
            RefreshMode::Manual => Self::Manual,
            RefreshMode::Throttled => Self::Throttled,
        }
    }

    fn spec(self) -> (&'static str, &'static str) {
        match self {
            Self::LimitDown => ("limit-down", "Decrease tab limit"),
            Self::LimitUp => ("limit-up", "Increase tab limit"),
            Self::Interval => ("interval", "Refresh interval"),
            Self::ManualOnly => ("manual-only", "Manual refresh only"),
            Self::Auto => ("auto", "Automatic refresh"),
            Self::Manual => ("manual", "Manual refresh"),
            Self::Throttled => ("throttled", "Throttled refresh"),
            Self::Throttle => ("throttle", "Refresh throttle"),
            Self::Play => ("play", "Show play"),
            Self::Pause => ("pause", "Show pause"),
            Self::Previous => ("previous", "Show previous"),
            Self::Next => ("next", "Show next"),
            Self::Health => ("health", "Show health indicator"),
            Self::Autosave => ("autosave", "Autosave on change"),
        }
    }

    fn mounted(widget: &str, settings: serde_json::Value) -> Option<Vec<Self>> {
        use MediaControl::*;
        let (mut roles, mode) = match widget {
            "now_playing" => {
                now_playing_properties::config(settings).ok()?;
                return Some(vec![Play, Pause, Previous, Next]);
            }
            "browser_tabs" => (
                vec![LimitDown, LimitUp, Interval, ManualOnly],
                browser_tabs_properties::config(settings).ok()?.refresh_mode,
            ),
            "layouts" => (
                vec![Interval],
                layouts_properties::config(settings).ok()?.refresh_mode,
            ),
            _ => return None,
        };
        roles.extend([Auto, Manual, Throttled]);
        if mode == RefreshMode::Throttled {
            roles.push(Throttle);
        }
        if widget == "layouts" {
            roles.extend([Health, Autosave]);
        }
        Some(roles)
    }

    fn name(self, token: SlotToken, widget: &str) -> String {
        format!("slot/{token:?}/widget/{widget}/{}", self.spec().0)
    }
}

#[derive(PartialEq, Eq)]
struct Identity {
    token: SlotToken,
    widget: String,
    settings: serde_json::Value,
}

impl Identity {
    fn current(editor: &Editor, owner: &Owner) -> Option<Self> {
        let token = editor.selected?;
        if token != owner.token
            || !matches!(
                owner.widget.as_str(),
                "browser_tabs" | "now_playing" | "layouts"
            )
        {
            return None;
        }
        let (slot, _) = editor.slot_metadata(token)?;
        (slot.widget == owner.widget).then_some(Self {
            token,
            widget: slot.widget,
            settings: slot.settings,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<MediaControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        let identity = Identity::current(editor, owner)?;
        let roles = MediaControl::mounted(&owner.widget, identity.settings.clone())?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, &owner.widget)?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.media.as_ref());
        let rows = roles
            .into_iter()
            .enumerate()
            .map(|(position, role)| {
                let focus = previous
                    .filter(|p| {
                        p.identity.token == owner.token && p.identity.widget == owner.widget
                    })
                    .and_then(|p| p.controls.rows.get(&role))
                    .map(|target| target.focus.clone())
                    .unwrap_or_else(|| cx.focus_handle());
                (
                    role,
                    Target {
                        name: role.name(owner.token, &owner.widget),
                        label: role.spec().1,
                        kind: if matches!(role, MediaControl::Interval | MediaControl::Throttle) {
                            TargetKind::Slider
                        } else { TargetKind::Button },
                        order: orders.at(position),
                        focus: match role {
                            MediaControl::Interval => editor.refresh_number_focus(refresh_fields::Number::Interval, cx),
                            MediaControl::Throttle => editor.refresh_number_focus(refresh_fields::Number::Throttle, cx),
                            _ => None,
                        }.unwrap_or(focus),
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
    pub(super) fn media_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        let current = Identity::current(self, &properties.owner);
        match &properties.media {
            Some(targets) => current.as_ref() == Some(&targets.identity),
            None => {
                current.is_none_or(|id| MediaControl::mounted(&id.widget, id.settings).is_none())
            }
        }
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn media_bindings(
        &self,
        token: SlotToken,
        widget: &str,
        disabled: bool,
    ) -> RowBindings<'_, MediaControl> {
        let bindings = self
            .property_target(token, widget, Property::Reset, disabled)
            .filter(|_| self.media_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings.and_then(|p| p.media.as_ref()).map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, MediaControl as Role, Orders, TargetKind};
    use crate::gpui_frontend::{JumpGeometryDraft, PhysicalKeydown, clipped_jump_geometry};
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::TargetMetadata;
    use serde_json::{Value, json};

    #[test]
    fn dashboard_media_roles_follow_refresh_mode_and_reject_invalid_settings() {
        use Role::*;
        assert_eq!(
            Role::mounted("now_playing", Value::Null).unwrap(),
            [Play, Pause, Previous, Next]
        );
        for (widget, count) in [("browser_tabs", 7), ("layouts", 6)] {
            let automatic = Role::mounted(widget, Value::Null).unwrap();
            assert_eq!(automatic.len(), count);
            assert!(!automatic.contains(&Throttle));
            let throttled = Role::mounted(widget, json!({"refresh_mode": "throttled"})).unwrap();
            assert_eq!(throttled.len(), count + 1);
            assert!(throttled.contains(&Throttle));
            if widget == "layouts" {
                assert!(throttled.ends_with(&[Health, Autosave]));
            }
            assert!(Role::mounted(widget, json!({"refresh_mode":"invalid"})).is_none());
        }
        assert!(Role::mounted("now_playing", json!({"show_play":42})).is_none());
    }

    #[test]
    fn dashboard_media_identity_rejects_changed_settings_slot_or_widget() {
        let core = mounted();
        let token = collapsed_pair(&core, 0).0.selected.unwrap();
        let other = collapsed_pair(&core, 1).0.selected.unwrap();
        let identity = |token, widget: &str, settings| Identity {
            token,
            widget: widget.into(),
            settings,
        };
        let painted = identity(token, "layouts", Value::Null);
        assert!(painted != identity(token, "layouts", json!({"refresh_mode":"manual"})));
        assert!(painted != identity(other, "layouts", Value::Null));
        assert!(painted != identity(token, "browser_tabs", Value::Null));
        let name = Role::Interval.name(token, "layouts");
        assert_ne!(name, Role::Interval.name(other, "layouts"));
        assert_ne!(name, Role::Interval.name(token, "browser_tabs"));
    }

    #[test]
    fn dashboard_media_measured_buttons_only_focus_visible_rows() {
        for widget in ["browser_tabs", "layouts", "now_playing"] {
            let mut core = mounted();
            let (scope, slots, _) = collapsed_pair(&core, 0);
            let token = scope.selected.unwrap();
            let orders = Orders::new(scope, &slots, widget).unwrap();
            let roles = Role::mounted(widget, Value::Null).unwrap();
            let mut draft = JumpGeometryDraft::new(core.generation);
            let viewport = Bounds::new(point(px(0.), px(0.)), size(px(300.), px(64.)));
            for (index, role) in roles.iter().enumerate() {
                let row = Bounds::new(
                    point(px(0.), px(index as f32 * 32.)),
                    size(px(160.), px(28.)),
                );
                let meta = TargetMetadata::new(
                    core.id(role.name(token, widget)),
                    role.spec().1,
                    TargetKind::Button,
                    orders.at(index),
                );
                if let Some(target) = clipped_jump_geometry(meta, row, viewport) {
                    draft.targets.push(target);
                }
            }
            let frame = draft.finish(
                None,
                &[],
                &core.controller.alphabet(),
                resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
            );
            assert!(core.controller.start(&frame));
            assert!(!frame.has_target(&core.id(roles[2].name(token, widget))));
            let event = PhysicalKeydown {
                hwnd: 42,
                virtual_key: b'A'.into(),
                scan_code: 0,
                extended: false,
                modifiers: Modifiers::default(),
                held: false,
            };
            let outcome = core
                .controller
                .process_key_down(event, Some(&frame), core.generation);
            assert_eq!(
                outcome.selected_target,
                Some(core.id(roles[0].name(token, widget)))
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
        }
    }
}
