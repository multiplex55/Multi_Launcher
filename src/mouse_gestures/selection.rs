use crate::mouse_gestures::engine::DirMode;
use serde::{Deserialize, Serialize};

/// Append extra picker arguments while preserving the command's query text.
pub fn append_query_args(query: &str, add_args: &str) -> String {
    let extra = add_args.trim();
    if extra.is_empty() {
        return query.to_string();
    }
    if query.ends_with(' ') {
        format!("{query}{extra}")
    } else {
        format!("{query} {extra}")
    }
}

pub fn picked_execute_args<'a>(saved_args: Option<&'a str>, add_args: &'a str) -> &'a str {
    let extra = add_args.trim();
    if extra.is_empty() { saved_args.unwrap_or_default() } else { extra }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GestureFocusArgs {
    pub label: String,
    pub tokens: String,
    pub dir_mode: DirMode,
    #[serde(default)]
    pub binding_idx: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GestureToggleArgs {
    pub label: String,
    pub tokens: String,
    pub dir_mode: DirMode,
    pub enabled: bool,
}
