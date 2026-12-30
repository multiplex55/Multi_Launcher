//! Refresh settings have different row orders for Stopwatch and System widgets.
use super::*;
use multi_launcher::dashboard::widgets::{
    RefreshMode, StopwatchConfig, SystemConfig, SystemControlsConfig, SystemStatusConfig,
    VolumeConfig,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Identity {
    token: SlotToken,
    widget: String,
    mode: RefreshMode,
}

fn mode(widget: &str, settings: serde_json::Value) -> Option<RefreshMode> {
    macro_rules! read_mode {
        ($config:ty) => {{
            let config = if settings.is_null() {
                <$config>::default()
            } else {
                serde_json::from_value::<$config>(settings).ok()?
            };
            config.refresh_mode
        }};
    }
    Some(match widget {
        "system" => read_mode!(SystemConfig),
        "system_controls" => read_mode!(SystemControlsConfig),
        "system_status" => read_mode!(SystemStatusConfig),
        "volume" => read_mode!(VolumeConfig),
        "stopwatch" => read_mode!(StopwatchConfig),
        _ => return None,
    })
}

impl Identity {
    fn current(editor: &Editor, owner: &Owner) -> Option<Self> {
        if editor.selected != Some(owner.token) {
            return None;
        }
        let (slot, _) = editor.slot_metadata(owner.token)?;
        if slot.widget != owner.widget {
            return None;
        }
        let mode = mode(&slot.widget, slot.settings)?;
        Some(Self {
            token: owner.token,
            widget: slot.widget,
            mode,
        })
    }

    fn rows(&self) -> Vec<(&'static str, &'static str)> {
        let mut rows = vec![("interval", "Refresh interval")];
        let manual = ("manual-only", "Manual refresh only");
        rows.extend([
            ("auto", "Auto"),
            ("manual", "Manual"),
            ("throttled", "Throttled"),
        ]);
        if self.mode == RefreshMode::Throttled {
            rows.push(("throttle", "Refresh throttle"));
        }
        rows.push(manual);
        if self.widget == "system_status" {
            rows.extend([
                ("cpu", "CPU usage"),
                ("memory", "Memory usage"),
                ("disk", "Disk usage"),
                ("network", "Network throughput"),
                ("volume", "Volume level"),
                ("brightness", "Brightness level"),
            ]);
        }
        rows
    }

    fn name(&self, path: &str) -> String {
        format!("slot/{:?}/widget/{}/{path}", self.token, self.widget)
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<usize>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        let identity = Identity::current(editor, owner)?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, &owner.widget)?;
        let rows = identity
            .rows()
            .into_iter()
            .enumerate()
            .map(|(index, (path, label))| {
                (
                    index,
                    Target {
                        name: identity.name(path),
                        label,
                        kind: if matches!(path, "interval" | "throttle") {
                            TargetKind::Slider
                        } else { TargetKind::Button },
                        order: orders.at(index),
                        focus: match path {
                            "interval" => editor.refresh_number_focus(refresh_fields::Number::Interval, cx),
                            "throttle" => editor.refresh_number_focus(refresh_fields::Number::Throttle, cx),
                            _ => None,
                        }.unwrap_or_else(|| cx.focus_handle()),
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
    pub(super) fn system_targets_current(&self) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        if !matches!(
            properties.owner.widget.as_str(),
            "system" | "system_controls" | "system_status" | "volume" | "stopwatch"
        ) {
            return true;
        }
        properties.system.as_ref().map(|targets| &targets.identity)
            == Identity::current(self, &properties.owner).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn system_bindings(
        &self,
        token: SlotToken,
        widget: &str,
        disabled: bool,
    ) -> RowBindings<'_, usize> {
        let bindings = self
            .property_target(token, widget, Property::Reset, disabled)
            .filter(|_| self.system_targets_current());
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.system.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{slots::tests::collapsed_pair, tests::mounted};
    use super::{Identity, RefreshMode, mode};

    #[test]
    fn system_jump_measures_partial_rows_and_excludes_offscreen_controls() {
        use crate::gpui_frontend::clipped_jump_geometry;
        use gpui_kit::{Bounds, point, px, size};
        use multi_launcher::launcher::jump_mode::{TargetKind, TargetMetadata};
        let core = mounted();
        let (scope, slots, _) = collapsed_pair(&core, 0);
        let identity = Identity {
            token: scope.selected.unwrap(),
            widget: "system_status".into(),
            mode: RefreshMode::Throttled,
        };
        let orders = super::Orders::new(scope, &slots, &identity.widget).unwrap();
        let viewport = Bounds::new(point(px(0.), px(0.)), size(px(240.), px(86.)));
        for (position, (path, label)) in identity.rows().into_iter().enumerate() {
            let row = Bounds::new(
                point(px(0.), px(position as f32 * 32.)),
                size(px(240.), px(28.)),
            );
            let id = core.id(identity.name(path));
            let metadata = TargetMetadata::new(id, label, TargetKind::Button, orders.at(position));
            assert_eq!(
                clipped_jump_geometry(metadata, row, viewport).is_some(),
                position < 3
            );
        }
    }

    #[test]
    fn system_jump_tracks_slot_widget_and_throttled_row_order() {
        let core = mounted();
        let first = collapsed_pair(&core, 0).0.selected.unwrap();
        let second = collapsed_pair(&core, 1).0.selected.unwrap();
        for widget in [
            "system",
            "system_controls",
            "system_status",
            "volume",
            "stopwatch",
        ] {
            assert!(mode(widget, serde_json::Value::Null).is_some());
            assert!(mode(widget, serde_json::json!(false)).is_none());
            let base = Identity {
                token: first,
                widget: widget.into(),
                mode: RefreshMode::Manual,
            };
            let throttled = Identity {
                mode: RefreshMode::Throttled,
                ..base.clone()
            };
            let other = Identity {
                token: second,
                ..base.clone()
            };
            assert_ne!(base, throttled);
            assert_ne!(base.name("manual"), other.name("manual"));
            let rows = base.rows();
            assert_eq!(rows.len(), if widget == "system_status" { 11 } else { 5 });
            assert_eq!(rows[4].0, "manual-only");
            let mut expanded = throttled.rows();
            assert_eq!(expanded.len(), rows.len() + 1);
            expanded.retain(|(path, _)| *path != "throttle");
            assert_eq!(expanded, rows);
        }
    }
}
