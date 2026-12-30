//! Plugin Home uses an inline provider list. Its targets exist only for the
//! exact provider catalog and chooser opening that rendered those buttons.
use super::*;

const WIDGET: &str = "plugin_home";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::gpui_frontend::dashboard_editor) enum PluginHomeControl {
    Provider,
    Choice(usize),
    Cancel,
    Mode(usize),
    Seed,
    Limit(usize),
}

use PluginHomeControl as Role;

impl Role {
    fn mounted(available: bool, opened: Option<usize>) -> Vec<Self> {
        let mut roles = Vec::new();
        if available {
            roles.push(Self::Provider);
            if let Some(count) = opened {
                // Index zero is the explicit "First installed" choice.
                roles.extend((0..=count).map(Self::Choice));
                roles.push(Self::Cancel);
            }
        }
        roles.extend([
            Self::Mode(0),
            Self::Mode(1),
            Self::Seed,
            Self::Limit(0),
            Self::Limit(1),
        ]);
        roles
    }

    fn spec(self, epoch: u64) -> (String, &'static str, TargetKind) {
        use TargetKind::{Button, ComboBox, TextEntry};
        match self {
            Self::Provider => ("plugin".into(), "Plugin", ComboBox),
            Self::Choice(index) => (format!("plugin/{epoch}/{index}"), "Plugin option", Button),
            Self::Cancel => (
                format!("plugin/{epoch}/cancel"),
                "Cancel plugin selection",
                Button,
            ),
            Self::Mode(0) => ("mode/commands".into(), "Commands", Button),
            Self::Mode(_) => ("mode/search".into(), "Search", Button),
            Self::Seed => ("query-seed".into(), "Plugin query seed", TextEntry),
            Self::Limit(0) => (
                "limit/decrease".into(),
                "Decrease plugin result limit",
                Button,
            ),
            Self::Limit(_) => (
                "limit/increase".into(),
                "Increase plugin result limit",
                Button,
            ),
        }
    }
}

#[derive(PartialEq, Eq)]
struct Identity {
    slot: SlotToken,
    mount: (u64, u64),
    input: EntityId,
    choices: Option<Vec<String>>,
    opening: Option<u64>,
}

impl Identity {
    fn current(editor: &Editor, cx: &App) -> Option<Self> {
        let fields = editor.plugin_home_fields.as_ref()?;
        if editor.selected != Some(fields.token)
            || !editor.mount_is_current(&fields.mount)
            || editor.plugin_home_config(fields.token)?.is_err()
        {
            return None;
        }
        let choices = editor.plugin_home_choices(cx);
        let opening = fields
            .chooser
            .as_ref()
            .filter(|(rev, saved)| *rev == editor.revision && choices.as_ref() == Some(saved))
            .map(|_| fields.chooser_epoch);
        Some(Self {
            slot: fields.token,
            mount: (fields.mount.owner_identity(), fields.mount.generation()),
            input: fields.inputs[0].entity_id(),
            choices,
            opening,
        })
    }
}

pub(super) struct Targets {
    identity: Identity,
    pub(super) controls: RowTargets<Role>,
}

impl Targets {
    pub(super) fn new(editor: &Editor, owner: &Owner, cx: &mut Context<Editor>) -> Option<Self> {
        if owner.widget != WIDGET {
            return None;
        }
        let identity = Identity::current(editor, cx)?;
        let fields = editor.plugin_home_fields.as_ref()?;
        let orders = Orders::new(editor.jump.scope?, &editor.jump.slots, WIDGET)?;
        let previous = editor
            .jump
            .properties
            .as_ref()
            .and_then(|p| p.plugin_home.as_ref())
            .filter(|p| {
                p.identity.input == identity.input
                    && p.identity.mount == identity.mount
                    && p.identity.slot == identity.slot
            });
        let opened = identity
            .opening
            .and_then(|_| identity.choices.as_ref().map(Vec::len));
        let rows = Role::mounted(identity.choices.is_some(), opened)
            .into_iter()
            .enumerate()
            .map(|(position, role)| {
                let (path, label, kind) = role.spec(fields.chooser_epoch);
                let focus = if role == Role::Seed {
                    fields.inputs[0].focus_handle(cx)
                } else {
                    previous
                        .filter(|prev| {
                            !matches!(role, Role::Choice(_) | Role::Cancel)
                                || prev.identity == identity
                        })
                        .and_then(|prev| prev.controls.rows.get(&role))
                        .map(|t| t.focus.clone())
                        .unwrap_or_else(|| cx.focus_handle())
                };
                (
                    role,
                    Target {
                        name: format!(
                            "slot/{:?}/widget/{WIDGET}/plugin-home/{path}",
                            identity.slot
                        ),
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
    pub(super) fn plugin_home_targets_current(&self, cx: &App) -> bool {
        let Some(properties) = &self.jump.properties else {
            return true;
        };
        properties.owner.widget != WIDGET
            || properties
                .plugin_home
                .as_ref()
                .map(|targets| &targets.identity)
                == Identity::current(self, cx).as_ref()
    }

    pub(in crate::gpui_frontend::dashboard_editor) fn plugin_home_bindings(
        &self,
        token: SlotToken,
        disabled: bool,
        cx: &App,
    ) -> RowBindings<'_, Role> {
        let bindings = self
            .property_target(token, WIDGET, Property::Reset, disabled)
            .filter(|_| self.plugin_home_targets_current(cx));
        RowBindings {
            core: &self.jump.core,
            targets: bindings
                .and_then(|p| p.plugin_home.as_ref())
                .map(|p| &p.controls),
            draft: bindings.and_then(|p| p.draft.upgrade()),
        }
    }
}

impl RowBindings<'_, Role> {
    pub(in crate::gpui_frontend::dashboard_editor) fn plugin_home_seed(
        &self,
        element: impl IntoElement,
        cx: &App,
    ) -> AnyElement {
        let Some(target) = self.targets.and_then(|t| t.rows.get(&Role::Seed)) else {
            return element.into_any_element();
        };
        self.wrap(target, element, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn plugin_home_jump_matches_mounted_inline_choices_and_retained_seed() {
        use Role::*;
        assert_eq!(
            Role::mounted(true, None),
            vec![Provider, Mode(0), Mode(1), Seed, Limit(0), Limit(1)]
        );
        assert_eq!(
            Role::mounted(false, Some(2)),
            vec![Mode(0), Mode(1), Seed, Limit(0), Limit(1)]
        );
        let roles = Role::mounted(true, Some(2));
        assert_eq!(
            &roles[..5],
            &[Provider, Choice(0), Choice(1), Choice(2), Cancel]
        );
        assert_eq!(Seed.spec(1).2, TargetKind::TextEntry);
        assert_eq!(Provider.spec(1).2, TargetKind::ComboBox);
        let ids: std::collections::HashSet<_> = roles.iter().map(|r| r.spec(1).0).collect();
        assert_eq!(ids.len(), roles.len());
        for role in roles {
            assert_eq!(
                role.spec(1).0 != role.spec(2).0,
                matches!(role, Choice(_) | Cancel)
            );
        }
    }
}
