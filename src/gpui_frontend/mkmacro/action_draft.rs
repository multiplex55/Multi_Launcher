use super::*;
use multi_launcher::mkmacro::{
    MkKey, MkTextMode, MkTextPayload,
    keyboard::{display_name, key_inventory, key_validation_error},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Delay,
    Press,
    Down,
    Up,
    Text,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::Delay, Self::Press, Self::Down, Self::Up, Self::Text];
    pub fn index(self) -> usize {
        match self {
            Self::Delay => 0,
            Self::Press => 1,
            Self::Down => 2,
            Self::Up => 3,
            Self::Text => 4,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Delay => "Delay",
            Self::Press => "Key Press",
            Self::Down => "Key Down",
            Self::Up => "Key Up",
            Self::Text => "Text",
        }
    }
    pub fn of(action: &MkAction) -> Option<Self> {
        match action {
            MkAction::Delay(_) => Some(Self::Delay),
            MkAction::KeyPress(_) => Some(Self::Press),
            MkAction::KeyDown(_) => Some(Self::Down),
            MkAction::KeyUp(_) => Some(Self::Up),
            MkAction::Text(_) => Some(Self::Text),
            _ => None,
        }
    }
    pub fn default_action(self) -> MkAction {
        match self {
            Self::Delay => MkAction::Delay(MkDelayPayload::default()),
            Self::Press => MkAction::KeyPress(MkKey::Enter),
            Self::Down => MkAction::KeyDown(MkKey::Enter),
            Self::Up => MkAction::KeyUp(MkKey::Enter),
            Self::Text => MkAction::Text(MkTextPayload {
                text: String::new(),
                mode: MkTextMode::Type,
            }),
        }
    }
    pub fn matches_query(self, query: &str) -> bool {
        self.name().to_ascii_lowercase().contains(query)
            || (if self == Self::Delay {
                "timing"
            } else {
                "keyboard & text"
            })
            .contains(query)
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
                    Kind::Delay | Kind::Text => return Err("The action type changed."),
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
        Kind, MkAction, MkKey, MkTextMode, MkTextPayload, Payload, matching_keys, raw_key,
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
                Kind::Delay | Kind::Text => unreachable!(),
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
}
