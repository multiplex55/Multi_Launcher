//! Direct appearance choices edit only the local draft. Session effects remain explicit.
use super::*;
use gpui_kit::base::Selectable as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChoiceGroup {
    Space,
    HudDetail,
    ClickStyle,
    ZoomMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Space(CoordinateSpace),
    Hud(HudDetail),
    Click(ClickEffectStyle),
    Zoom(ZoomMode),
}

impl Choice {
    fn group(self) -> ChoiceGroup {
        match self {
            Self::Space(_) => ChoiceGroup::Space,
            Self::Hud(_) => ChoiceGroup::HudDetail,
            Self::Click(_) => ChoiceGroup::ClickStyle,
            Self::Zoom(_) => ChoiceGroup::ZoomMode,
        }
    }

    fn apply(self, draft: &mut CoordinateToolPreferences) {
        match self {
            Self::Space(value) => draft.space = value,
            Self::Hud(value) => draft.hud_detail = value,
            Self::Click(value) => draft.click.style = value,
            Self::Zoom(value) => draft.zoom.mode = value,
        }
    }
}

#[derive(Clone, Copy)]
struct OptionChoice {
    name: &'static str,
    label: &'static str,
    value: Choice,
}

impl ChoiceGroup {
    fn section(self) -> Group {
        match self {
            Self::Space | Self::HudDetail => Group::Coordinates,
            Self::ClickStyle => Group::Click,
            Self::ZoomMode => Group::Magnifier,
        }
    }

    fn selected(self, draft: &CoordinateToolPreferences) -> Choice {
        match self {
            Self::Space => Choice::Space(draft.space),
            Self::HudDetail => Choice::Hud(draft.hud_detail),
            Self::ClickStyle => Choice::Click(draft.click.style),
            Self::ZoomMode => Choice::Zoom(draft.zoom.mode),
        }
    }

    fn options(self) -> (&'static str, u64, &'static [OptionChoice]) {
        use Choice::{Click, Hud, Space, Zoom};
        match self {
            Self::Space => (
                "Coordinate space",
                11,
                &[
                    OptionChoice {
                        name: "space/desktop",
                        label: "Desktop",
                        value: Space(CoordinateSpace::Desktop),
                    },
                    OptionChoice {
                        name: "space/monitor",
                        label: "Monitor",
                        value: Space(CoordinateSpace::Monitor),
                    },
                    OptionChoice {
                        name: "space/foreground-client",
                        label: "Foreground client",
                        value: Space(CoordinateSpace::ForegroundClient),
                    },
                ],
            ),
            Self::HudDetail => (
                "HUD detail",
                14,
                &[
                    OptionChoice {
                        name: "hud/detail-compact",
                        label: "Compact HUD",
                        value: Hud(HudDetail::Compact),
                    },
                    OptionChoice {
                        name: "hud/detail-detailed",
                        label: "Detailed HUD",
                        value: Hud(HudDetail::Detailed),
                    },
                ],
            ),
            Self::ClickStyle => (
                "Click effect style",
                11,
                &[
                    OptionChoice {
                        name: "style/ripple",
                        label: "Ripple",
                        value: Click(ClickEffectStyle::Ripple),
                    },
                    OptionChoice {
                        name: "style/circle",
                        label: "Circle",
                        value: Click(ClickEffectStyle::Circle),
                    },
                    OptionChoice {
                        name: "style/flash",
                        label: "Flash",
                        value: Click(ClickEffectStyle::Flash),
                    },
                ],
            ),
            Self::ZoomMode => (
                "Magnifier destination",
                11,
                &[
                    OptionChoice {
                        name: "mode/offset",
                        label: "Offset",
                        value: Zoom(ZoomMode::Offset),
                    },
                    OptionChoice {
                        name: "mode/centered",
                        label: "Centered on cursor",
                        value: Zoom(ZoomMode::Centered),
                    },
                ],
            ),
        }
    }
}

#[derive(Clone, PartialEq)]
struct ChoiceReceipt {
    mount: floating_workspace::MountIdentity,
    popout: bool,
    group: ChoiceGroup,
    baseline: CoordinateToolPreferences,
    draft: CoordinateToolPreferences,
}

impl ChoiceReceipt {
    fn accepts(&self, current: &Self, requested: Choice) -> bool {
        self == current
            && requested.group() == self.group
            && requested != self.group.selected(&self.draft)
    }
}

impl Panel {
    fn choice_receipt(&self, group: ChoiceGroup) -> Option<ChoiceReceipt> {
        (self.section == group.section()).then_some(ChoiceReceipt {
            mount: self.mount()?,
            popout: self.popout,
            group,
            baseline: self.draft.baseline.clone(),
            draft: self.draft.draft.clone(),
        })
    }

    fn choice_host_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.current(window)
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && checked_active_dialog_owner(window).ok().flatten() == Some(native)
            })
        {
            return false;
        }
        self.root.upgrade().is_some_and(|root| {
            let root = root.read(cx);
            !root.restart_admission.is_fenced()
                && root
                    .mouse_settings
                    .view
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == cx.entity_id())
                && if self.popout {
                    root.mouse_settings.popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == self.host && popup.native == self.native
                    })
                } else {
                    !root.root_menu_or_dialog_open(&window.context_stack())
                        && root.floating_workspace.focused_window() == Some(KEY)
                        && self
                            .mount()
                            .is_some_and(|mount| root.floating_workspace.is_mounted(KEY, mount))
                }
        })
    }

    pub(super) fn choice_row(&self, group: ChoiceGroup, cx: &mut Context<Self>) -> AnyElement {
        let Some(issued) = self.choice_receipt(group) else {
            return Empty.into_any_element();
        };
        let (title, order, options) = group.options();
        let selected = group.selected(&issued.draft);
        let mut row = div()
            .id(("mouse-choice-group", group as usize))
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .role(Role::Group)
            .aria_label(title)
            .child(Label::new(title));
        for (index, option) in options.iter().copied().enumerate() {
            let receipt = issued.clone();
            let button = Button::new(option.name)
                .small()
                .label(option.label)
                .tab_stop(true)
                .selected(selected == option.value)
                .on_click(cx.listener(move |panel, _, window, cx| {
                    if panel.choice_host_current(window, cx)
                        && panel
                            .choice_receipt(group)
                            .is_some_and(|current| receipt.accepts(&current, option.value))
                    {
                        option.value.apply(&mut panel.draft.draft);
                        cx.notify();
                    }
                }));
            row = row.child(self.jump.button(
                button,
                jump::Control::Option(option.name, option.label, order + index as u64),
                true,
                cx,
            ));
        }
        row.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn options_select_exact_values_with_unique_jump_targets() {
        let mut names = HashSet::new();
        let mut draft = CoordinateToolPreferences::default();
        for group in [
            ChoiceGroup::Space,
            ChoiceGroup::HudDetail,
            ChoiceGroup::ClickStyle,
            ChoiceGroup::ZoomMode,
        ] {
            let (_, _, options) = group.options();
            for option in options {
                assert!(names.insert(option.name));
                assert_eq!(option.value.group(), group);
                let before = draft.clone();
                option.value.apply(&mut draft);
                assert_eq!(group.selected(&draft), option.value);
                let mut expected = before;
                option.value.apply(&mut expected);
                assert!(draft == expected);
            }
        }
        assert_eq!(names.len(), 10);
    }

    #[::core::prelude::v1::test]
    fn stale_or_reselected_choices_cannot_change_a_draft() {
        let draft = CoordinateToolPreferences::default();
        let receipt = ChoiceReceipt {
            mount: floating_workspace::MountIdentity {
                generation: 1,
                session_epoch: 2,
            },
            popout: false,
            group: ChoiceGroup::Space,
            baseline: draft.clone(),
            draft,
        };
        let requested = Choice::Space(CoordinateSpace::Monitor);
        assert!(receipt.accepts(&receipt, requested));
        assert!(!receipt.accepts(&receipt, receipt.group.selected(&receipt.draft)));
        assert!(!receipt.accepts(&receipt, Choice::Zoom(ZoomMode::Centered)));
        let mut changed = receipt.clone();
        changed.mount.generation += 1;
        assert!(!receipt.accepts(&changed, requested));
        changed = receipt.clone();
        changed.popout = true;
        assert!(!receipt.accepts(&changed, requested));
        changed = receipt.clone();
        changed.draft.click.size_px += 1;
        assert!(!receipt.accepts(&changed, requested));
    }
}
