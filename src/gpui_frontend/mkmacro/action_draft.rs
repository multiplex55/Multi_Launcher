use super::*;
use multi_launcher::mkmacro::{
    MkKey, MkMouseScrollAxis, MkTextMode, MkTextPayload,
    keyboard::{display_name, key_inventory, key_validation_error},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Delay,
    Press,
    Down,
    Up,
    Hotkey,
    Text,
    MouseScroll,
}

impl Kind {
    pub const ALL: [Self; 7] = [
        Self::Delay,
        Self::Press,
        Self::Down,
        Self::Up,
        Self::Hotkey,
        Self::Text,
        Self::MouseScroll,
    ];
    pub fn index(self) -> usize {
        match self {
            Self::Delay => 0,
            Self::Press => 1,
            Self::Down => 2,
            Self::Up => 3,
            Self::Hotkey => 4,
            Self::Text => 5,
            Self::MouseScroll => 6,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Delay => "Delay",
            Self::Press => "Key Press",
            Self::Down => "Key Down",
            Self::Up => "Key Up",
            Self::Hotkey => "Hotkey",
            Self::Text => "Text",
            Self::MouseScroll => "Mouse Scroll",
        }
    }
    pub fn of(action: &MkAction) -> Option<Self> {
        match action {
            MkAction::Delay(_) => Some(Self::Delay),
            MkAction::KeyPress(_) => Some(Self::Press),
            MkAction::KeyDown(_) => Some(Self::Down),
            MkAction::KeyUp(_) => Some(Self::Up),
            MkAction::Hotkey(_) => Some(Self::Hotkey),
            MkAction::Text(_) => Some(Self::Text),
            MkAction::MouseScroll { .. } => Some(Self::MouseScroll),
            _ => None,
        }
    }
    pub fn default_action(self) -> MkAction {
        match self {
            Self::Delay => MkAction::Delay(MkDelayPayload::default()),
            Self::Press => MkAction::KeyPress(MkKey::Enter),
            Self::Down => MkAction::KeyDown(MkKey::Enter),
            Self::Up => MkAction::KeyUp(MkKey::Enter),
            Self::Hotkey => MkAction::Hotkey(vec![MkKey::Control, MkKey::Character("C".into())]),
            Self::Text => MkAction::Text(MkTextPayload {
                text: String::new(),
                mode: MkTextMode::Type,
            }),
            Self::MouseScroll => MkAction::MouseScroll {
                axis: MkMouseScrollAxis::Vertical,
                i32_delta: -120,
            },
        }
    }
    pub fn category(self) -> &'static str {
        match self {
            Self::Delay => "Timing",
            Self::MouseScroll => "Mouse",
            Self::Press | Self::Down | Self::Up | Self::Hotkey | Self::Text => "Keyboard & Text",
        }
    }
    pub fn matches_query(self, query: &str) -> bool {
        self.name().to_ascii_lowercase().contains(query)
            || self.category().to_ascii_lowercase().contains(query)
    }
}

pub(super) enum Payload {
    Delay {
        original: MkDelayPayload,
        mode: MkDelayMode,
    },
    Key {
        kind: Kind,
        key: MkKey,
        picker: bool,
        extended: bool,
    },
    Hotkey {
        keys: Vec<MkKey>,
        picker: bool,
        extended: bool,
    },
    MouseScroll {
        axis: MkMouseScrollAxis,
        i32_delta: i32,
    },
    Text(MkTextPayload),
}

impl Payload {
    pub fn from_action(action: MkAction) -> Option<Self> {
        let kind = Kind::of(&action)?;
        Some(match action {
            MkAction::Delay(original) => Self::Delay {
                mode: original.mode,
                original,
            },
            MkAction::KeyPress(key) | MkAction::KeyDown(key) | MkAction::KeyUp(key) => {
                let extended = matches!(&key, MkKey::RawVirtualKey { extended: true, .. });
                Self::Key {
                    kind,
                    key,
                    picker: false,
                    extended,
                }
            }
            MkAction::Hotkey(keys) => Self::Hotkey {
                keys,
                picker: false,
                extended: false,
            },
            MkAction::MouseScroll { axis, i32_delta } => Self::MouseScroll { axis, i32_delta },
            MkAction::Text(payload) => Self::Text(payload),
            _ => return None,
        })
    }

    pub fn values(&self) -> Vec<String> {
        match self {
            Self::Delay { original, .. } => vec![
                original.fixed_ms.to_string(),
                original.minimum_ms.to_string(),
                original.maximum_ms.to_string(),
            ],
            Self::Key {
                key: MkKey::RawVirtualKey { vk, scan_code, .. },
                ..
            } => vec![String::new(), format!("{vk:X}"), format!("{scan_code:X}")],
            Self::Key { .. } => vec![String::new(); 3],
            Self::Hotkey { .. } => vec![String::new(); 3],
            Self::MouseScroll { i32_delta, .. } => vec![
                multi_launcher::mkmacro::editor_mutation::mouse_scroll_notches(*i32_delta)
                    .map_or_else(String::new, |notches| notches.to_string()),
                String::new(),
                String::new(),
            ],
            Self::Text(_) => Vec::new(),
        }
    }

    pub fn compose(&self, fields: [&str; 3]) -> Result<MkAction, &'static str> {
        match self {
            Self::Delay { original, mode } => {
                update_delay(original.clone(), *mode, fields).map(MkAction::Delay)
            }
            Self::Key { kind, key, .. } => {
                if let Some(reason) = key_validation_error(key) {
                    return Err(reason);
                }
                Ok(match kind {
                    Kind::Press => MkAction::KeyPress(key.clone()),
                    Kind::Down => MkAction::KeyDown(key.clone()),
                    Kind::Up => MkAction::KeyUp(key.clone()),
                    Kind::Delay | Kind::Hotkey | Kind::Text | Kind::MouseScroll => {
                        return Err("The action type changed.");
                    }
                })
            }
            Self::Hotkey { keys, .. } => Ok(MkAction::Hotkey(keys.clone())),
            Self::MouseScroll { axis, i32_delta } => {
                let mut delta = *i32_delta;
                if multi_launcher::mkmacro::editor_mutation::mouse_scroll_notches(delta).is_some() {
                    let notches = fields[0]
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| "Enter a whole notch count within the supported range.")?;
                    multi_launcher::mkmacro::editor_mutation::apply_mouse_scroll_notches(
                        *axis, &mut delta, notches,
                    )?;
                }
                Ok(MkAction::MouseScroll {
                    axis: *axis,
                    i32_delta: delta,
                })
            }
            Self::Text(_) => Err("The Text editor is unavailable."),
        }
    }

    pub fn compose_text(&self, value: &str) -> Result<MkAction, &'static str> {
        let Self::Text(original) = self else {
            return Err("The action type changed.");
        };
        Ok(MkAction::Text(MkTextPayload {
            text: value.to_owned(),
            mode: original.mode.clone(),
        }))
    }
}

pub(super) fn toggle_hotkey_key(keys: &mut Vec<MkKey>, key: MkKey) {
    if let Some(index) = keys.iter().position(|current| current == &key) {
        if keys.len() > 1 {
            keys.remove(index);
        }
    } else {
        keys.push(key);
    }
}

pub(super) fn append_hotkey_key(keys: &mut Vec<MkKey>, key: MkKey) {
    if !keys.contains(&key) {
        keys.push(key);
    }
}

pub(super) fn raw_key(vk: &str, scan: &str, extended: bool) -> Result<MkKey, &'static str> {
    let hex = |text: &str| {
        let text = text.trim();
        let digits = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))
            .unwrap_or(text);
        if digits.is_empty() {
            Ok(0)
        } else {
            u16::from_str_radix(digits, 16)
                .map_err(|_| "Use hexadecimal VK and Scan values from 0 to FFFF.")
        }
    };
    let key = MkKey::RawVirtualKey {
        vk: hex(vk)?,
        scan_code: hex(scan)?,
        extended,
    };
    if let Some(reason) = key_validation_error(&key) {
        return Err(reason);
    }
    Ok(key)
}

pub(super) fn matching_keys(query: &str) -> Vec<(usize, MkKey, String)> {
    let query = query.trim().to_ascii_lowercase();
    key_inventory()
        .into_iter()
        .enumerate()
        .map(|(index, key)| {
            let name = display_name(&key);
            (index, key, name)
        })
        .filter(|(_, _, name)| name.to_ascii_lowercase().contains(&query))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{
        Kind, MkAction, MkKey, MkTextMode, MkTextPayload, Payload, append_hotkey_key,
        matching_keys, raw_key, toggle_hotkey_key,
    };

    #[test]
    fn mkmacro_text_draft_keeps_exact_unicode_newlines_and_mode() {
        let default = Payload::from_action(Kind::Text.default_action()).unwrap();
        let text = "Málaga λ\r\nSecond line\nÉlan — paste draft \r\n";
        assert_eq!(
            default.compose_text(text).unwrap(),
            MkAction::Text(MkTextPayload {
                text: text.into(),
                mode: MkTextMode::Type
            })
        );
        let paste = Payload::Text(MkTextPayload {
            text: text.into(),
            mode: MkTextMode::Paste,
        });
        assert_eq!(
            paste.compose_text(text).unwrap(),
            MkAction::Text(MkTextPayload {
                text: text.into(),
                mode: MkTextMode::Paste
            })
        );
    }

    #[test]
    fn mkmacro_single_key_drafts_preserve_variants_and_exact_raw_identity() {
        for kind in [Kind::Press, Kind::Down, Kind::Up] {
            let default = kind.default_action();
            assert_eq!(
                Payload::from_action(default.clone())
                    .unwrap()
                    .compose(["", "", ""])
                    .unwrap(),
                default
            );
            let raw = raw_key("0xA3", "0X1D", true).unwrap();
            let action = match kind {
                Kind::Press => MkAction::KeyPress(raw),
                Kind::Down => MkAction::KeyDown(raw),
                Kind::Up => MkAction::KeyUp(raw),
                Kind::Delay | Kind::Hotkey | Kind::Text | Kind::MouseScroll => unreachable!(),
            };
            let editor = Payload::from_action(action.clone()).unwrap();
            assert_eq!(editor.compose(["", "0", "0"]).unwrap(), action);
        }
        assert!(raw_key("0", "", false).is_err());
        assert!(raw_key("10000", "1", false).is_err());
        assert!(
            matching_keys("NUMPAD")
                .iter()
                .any(|(_, key, _)| *key == MkKey::Numpad(0))
        );
    }

    #[test]
    fn mkmacro_hotkey_draft_preserves_stock_default_order_toggle_and_empty_chord() {
        let default = Kind::Hotkey.default_action();
        assert_eq!(Kind::of(&default), Some(Kind::Hotkey));
        assert_eq!(Kind::ALL[4], Kind::Hotkey);
        assert_eq!(
            default,
            MkAction::Hotkey(vec![MkKey::Control, MkKey::Character("C".into())])
        );
        assert_eq!(
            Payload::from_action(default.clone())
                .unwrap()
                .compose(["", "", ""])
                .unwrap(),
            default
        );
        let Payload::Hotkey { keys, .. } = Payload::from_action(default).unwrap() else {
            panic!("Hotkey should open in the retained Hotkey editor")
        };
        assert_eq!(keys, vec![MkKey::Control, MkKey::Character("C".into())]);

        let mut keys = keys;
        toggle_hotkey_key(&mut keys, MkKey::Character("V".into()));
        assert_eq!(
            keys,
            vec![
                MkKey::Control,
                MkKey::Character("C".into()),
                MkKey::Character("V".into()),
            ]
        );
        toggle_hotkey_key(&mut keys, MkKey::Character("C".into()));
        assert_eq!(keys, vec![MkKey::Control, MkKey::Character("V".into())]);
        toggle_hotkey_key(&mut keys, MkKey::Control);
        assert_eq!(keys, vec![MkKey::Control, MkKey::Character("V".into())]);
        let raw = raw_key("A3", "1D", true).unwrap();
        append_hotkey_key(&mut keys, raw.clone());
        append_hotkey_key(&mut keys, raw.clone());
        assert_eq!(
            keys,
            vec![MkKey::Control, MkKey::Character("V".into()), raw]
        );

        let empty = Payload::Hotkey {
            keys: Vec::new(),
            picker: true,
            extended: false,
        };
        assert_eq!(
            empty.compose(["", "", ""]).unwrap(),
            MkAction::Hotkey(Vec::new())
        );
    }

    #[test]
    fn mkmacro_mouse_scroll_draft_roundtrips_direction_notches_and_raw_delta() {
        use multi_launcher::mkmacro::{
            MkMouseScrollAxis::{Horizontal, Vertical},
            editor_mutation::{MouseScrollDirection as Direction, apply_mouse_scroll_direction},
        };

        let default = Kind::MouseScroll.default_action();
        assert_eq!(
            default,
            MkAction::MouseScroll {
                axis: Vertical,
                i32_delta: -120,
            }
        );
        let default_draft = Payload::from_action(default.clone()).unwrap();
        assert_eq!(default_draft.values(), ["1", "", ""]);
        assert_eq!(default_draft.compose(["1", "", ""]).unwrap(), default);

        let mut axis = Vertical;
        let mut delta = -360;
        apply_mouse_scroll_direction(&mut axis, &mut delta, Direction::HorizontalLeft);
        let horizontal = MkAction::MouseScroll {
            axis,
            i32_delta: delta,
        };
        assert_eq!(
            horizontal,
            MkAction::MouseScroll {
                axis: Horizontal,
                i32_delta: -360
            }
        );
        assert_eq!(
            Payload::from_action(horizontal.clone())
                .unwrap()
                .compose(["3", "", ""])
                .unwrap(),
            horizontal
        );

        let raw = MkAction::MouseScroll {
            axis: Horizontal,
            i32_delta: -137,
        };
        let raw_draft = Payload::from_action(raw.clone()).unwrap();
        assert_eq!(raw_draft.values(), ["", "", ""]);
        assert_eq!(raw_draft.compose(["", "", ""]).unwrap(), raw);
        assert_eq!(
            raw_draft.compose(["2", "", ""]).unwrap(),
            raw,
            "an untouched legacy raw value must stay exact"
        );
        assert!(default_draft.compose(["0", "", ""]).is_err());
        assert!(default_draft.compose(["17895698", "", ""]).is_err());
    }
}
