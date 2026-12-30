//! Register only mounted monitor buttons. Jump focus never invokes a checked edit.
use super::*;
use multi_launcher::dashboard::{
    checked_editor::MonitorSettings, config::SlotConfig, widgets::RefreshMode,
};

pub(in crate::gpui_frontend::dashboard_editor) type MonitorBindings<'a> =
    RowBindings<'a, MonitorControl>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum MonitorControl {
    LimitLess,
    Limit,
    LimitMore,
    Close,
    IntervalLess,
    Interval,
    IntervalMore,
    Auto,
    Manual,
    Throttled,
    ThrottleLess,
    Throttle,
    ThrottleMore,
}

impl MonitorControl {
    fn spec(self) -> (&'static str, &'static str) {
        match self {
            Self::LimitLess => ("limit-less", "Decrease limit"),
            Self::Limit => ("limit", "Edit limit"),
            Self::LimitMore => ("limit-more", "Increase limit"),
            Self::Close => ("show-close", "Show close buttons"),
            Self::IntervalLess => ("interval-less", "Decrease refresh interval"),
            Self::Interval => ("refresh-interval", "Edit refresh interval"),
            Self::IntervalMore => ("interval-more", "Increase refresh interval"),
            Self::Auto => ("refresh-mode/auto", "Auto"),
            Self::Manual => ("refresh-mode/manual", "Manual"),
            Self::Throttled => ("refresh-mode/throttled", "Throttled"),
            Self::ThrottleLess => ("throttle-less", "Decrease minimum interval"),
            Self::Throttle => ("refresh-throttle", "Edit minimum interval"),
            Self::ThrottleMore => ("throttle-more", "Increase minimum interval"),
        }
    }

    fn mounted(settings: MonitorSettings) -> Vec<Self> {
        use self::MonitorControl::*;
        let mut rows = Vec::new();
        if let Some(limit) = settings.limit {
            if limit > 1 {
                rows.push(LimitLess);
            }
            rows.push(Limit);
            if limit < 25 {
                rows.push(LimitMore);
            }
        }
        if settings.show_close.is_some() {
            rows.push(Close);
        }
        if settings.interval > 1. {
            rows.push(IntervalLess);
        }
        rows.push(Interval);
        if settings.interval < 300. {
            rows.push(IntervalMore);
        }
        rows.extend([Auto, Manual, Throttled]);
        if settings.mode == RefreshMode::Throttled {
            if settings.throttle > 1. {
                rows.push(ThrottleLess);
            }
            rows.push(Throttle);
            if settings.throttle < 300. {
                rows.push(ThrottleMore);
            }
        }
        rows
    }
}

#[derive(Debug, PartialEq)]
struct Identity {
    token: SlotToken,
    slot: SlotConfig,
}

impl Identity {
    fn current(editor: &Editor, owner: &Owner) -> Option<Self> {
        if editor.selected != Some(owner.token)
            || !matches!(
                owner.widget.as_str(),
                "windows" | "windows_overview" | "processes" | "recycle_bin"
            )
        {
            return None;
        }
        let (slot, _) = editor.slot_metadata(owner.token)?;
        (slot.widget == owner.widget).then_some(Self {
            token: owner.token,
            slot,
        })
    }

    fn mounted(&self) -> Vec<MonitorControl> {
        MonitorSettings::read(&self.slot)
            .map(MonitorControl::mounted)
            .unwrap_or_default()
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<MonitorControl>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        let identity = Identity::current(editor, owner)?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, &owner.widget)?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.monitor.as_ref())
            .filter(|p| p.identity.token == owner.token && p.identity.slot.widget == owner.widget);
        let rows = identity
            .mounted()
            .into_iter()
            .enumerate()
            .map(|(position, role)| {
                let (path, label) = role.spec();
                let focus = previous
                    .and_then(|p| p.controls.rows.get(&role))
                    .map(|target| target.focus.clone())
                    .unwrap_or_else(|| cx.focus_handle());
                (
                    role,
                    Target {
                        name: format!("slot/{:?}/widget/{}/{path}", owner.token, owner.widget),
                        label,
                        kind: if role == MonitorControl::Close {
                            TargetKind::Checkbox
                        } else {
                            TargetKind::Button
                        },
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
    pub(super) fn monitor_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.monitor.as_ref().map(|t| &t.identity)
            == Identity::current(self, &properties.owner).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn monitor_bindings(
        &self,
        token: SlotToken,
        widget: &str,
        disabled: bool,
    ) -> MonitorBindings<'_> {
        let bindings = self
            .property_target(token, widget, Property::Reset, disabled)
            .filter(|_| self.monitor_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.monitor.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{
        Identity, MonitorControl::*, MonitorSettings, Owner, Property, RefreshMode, SlotConfig,
    };

    #[test]
    fn monitor_jump_measures_only_visible_buttons_in_order() {
        use crate::gpui_frontend::{JumpGeometryDraft, clipped_jump_geometry};
        use gpui_kit::{Bounds, point, px, size};
        use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
        use multi_launcher::launcher::jump_mode::TargetMetadata;

        let mut core = mounted();
        let (scope, slots, frame) = collapsed_pair(&core, 0);
        let orders = super::Orders::new(scope, &slots, "recycle_bin").unwrap();
        let mut draft = JumpGeometryDraft::new(core.generation);
        draft.targets = frame.targets;
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(320.), px(60.)));
        for (position, role) in [Auto, Manual, Throttled].into_iter().enumerate() {
            let (name, label) = role.spec();
            let meta = TargetMetadata::new(
                core.id(name),
                label,
                super::TargetKind::Button,
                orders.at(position),
            );
            let bounds = Bounds::new(
                point(px(0.), px(position as f32 * 32.)),
                size(px(80.), px(28.)),
            );
            draft
                .targets
                .extend(clipped_jump_geometry(meta, bounds, viewport));
        }
        draft.targets.reverse();
        let frame = draft.finish(
            None,
            &[],
            &core.controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(core.controller.start(&frame));
        for role in [Auto, Manual] {
            assert!(core.controller.hint_for(&core.id(role.spec().0)).is_some());
        }
        assert!(!frame.has_target(&core.id(Throttled.spec().0)));
    }

    #[test]
    fn monitor_jump_tracks_widget_slot_invalid_settings_and_blocked_scope() {
        let core = mounted();
        let (scope, _, _) = collapsed_pair(&core, 0);
        let token = scope.selected.unwrap();
        for widget in ["windows", "windows_overview", "processes", "recycle_bin"] {
            let owner = Owner {
                token,
                widget: widget.into(),
                count: None,
                quick: None,
            };
            let mut identity = Identity {
                token,
                slot: SlotConfig::with_widget(widget, 0, 0),
            };
            let rows = identity.mounted();
            assert_eq!(rows.contains(&Limit), widget != "recycle_bin");
            assert_eq!(rows.contains(&Close), widget == "windows_overview");
            assert!(rows.contains(&Interval));
            assert!(owner.allows(scope, Property::Reset));
            let mut blocked = scope;
            blocked.blocked = true;
            assert!(!owner.allows(blocked, Property::Reset));
            blocked = scope;
            blocked.unverified = true;
            assert!(!owner.allows(blocked, Property::Reset));
            assert!(!owner.allows(collapsed_pair(&core, 1).0, Property::Reset));
            identity.slot.settings = serde_json::json!(false);
            assert!(identity.mounted().is_empty());
        }
    }

    #[test]
    fn monitor_jump_excludes_disabled_steps_and_hidden_throttle() {
        let mut settings = MonitorSettings {
            limit: Some(1),
            show_close: Some(false),
            interval: 300.,
            mode: RefreshMode::Manual,
            throttle: 1.,
        };
        assert_eq!(
            super::MonitorControl::mounted(settings),
            [
                Limit,
                LimitMore,
                Close,
                IntervalLess,
                Interval,
                Auto,
                Manual,
                Throttled
            ]
        );
        settings.mode = RefreshMode::Throttled;
        settings.limit = Some(25);
        settings.interval = 1.;
        assert_eq!(
            super::MonitorControl::mounted(settings),
            [
                LimitLess,
                Limit,
                Close,
                Interval,
                IntervalMore,
                Auto,
                Manual,
                Throttled,
                Throttle,
                ThrottleMore
            ]
        );
        settings.throttle = 300.;
        assert!(super::MonitorControl::mounted(settings).ends_with(&[ThrottleLess, Throttle]));
    }
}
