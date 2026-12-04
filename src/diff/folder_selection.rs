//! Frontend-neutral selection and difference navigation for projected Folder rows.
use super::model::FolderCompareState;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionGesture {
    Click,
    Toggle,
    Range,
    SelectAll,
    MoveUp,
    MoveDown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DifferenceNavigation {
    First,
    Previous,
    Next,
    Last,
}

pub fn apply_selection(
    state: &mut FolderCompareState,
    rows: &[impl AsRef<Path>],
    target: Option<&Path>,
    gesture: SelectionGesture,
) {
    if rows.is_empty() {
        if gesture == SelectionGesture::SelectAll {
            state.selected_paths.clear();
            state.primary_selection = None;
        }
        return;
    }
    let target_index = target.and_then(|p| rows.iter().position(|r| r.as_ref() == p));
    match gesture {
        SelectionGesture::Click => {
            if let Some(i) = target_index {
                state.selected_paths.clear();
                state.selected_paths.insert(rows[i].as_ref().to_path_buf());
                state.primary_selection = Some(rows[i].as_ref().to_path_buf());
            }
        }
        SelectionGesture::Toggle => {
            if let Some(i) = target_index {
                let path = rows[i].as_ref().to_path_buf();
                let removed = state.selected_paths.remove(&path);
                if !removed {
                    state.selected_paths.insert(path.clone());
                }
                // Ctrl-click changes membership without moving the range anchor.
                // Only replace the primary selection when it no longer belongs to
                // the selection (or when this is the first selected row).
                if state
                    .primary_selection
                    .as_ref()
                    .is_none_or(|primary| !state.selected_paths.contains(primary))
                {
                    state.primary_selection = if removed {
                        state.selected_paths.iter().next().cloned()
                    } else {
                        Some(path)
                    };
                }
            }
        }
        SelectionGesture::Range => {
            if let Some(end) = target_index {
                let start = state
                    .primary_selection
                    .as_ref()
                    .and_then(|p| rows.iter().position(|r| r.as_ref() == p.as_path()))
                    .unwrap_or(end);
                state.selected_paths.clear();
                for path in &rows[start.min(end)..=start.max(end)] {
                    state.selected_paths.insert(path.as_ref().to_path_buf());
                }
                state.primary_selection = Some(rows[end].as_ref().to_path_buf());
            }
        }
        SelectionGesture::SelectAll => {
            state.selected_paths = rows.iter().map(|row| row.as_ref().to_path_buf()).collect();
            if state
                .primary_selection
                .as_ref()
                .is_none_or(|p| !state.selected_paths.contains(p))
            {
                state.primary_selection = rows.first().map(|row| row.as_ref().to_path_buf());
            }
        }
        SelectionGesture::MoveUp | SelectionGesture::MoveDown => {
            let current = state
                .primary_selection
                .as_ref()
                .and_then(|p| rows.iter().position(|r| r.as_ref() == p.as_path()));
            let i = match (gesture, current) {
                (SelectionGesture::MoveUp, Some(i)) => i.saturating_sub(1),
                (SelectionGesture::MoveDown, Some(i)) => (i + 1).min(rows.len() - 1),
                (SelectionGesture::MoveUp, None) => rows.len() - 1,
                _ => 0,
            };
            state.selected_paths.clear();
            state.selected_paths.insert(rows[i].as_ref().to_path_buf());
            state.primary_selection = Some(rows[i].as_ref().to_path_buf());
        }
    }
    state.scroll_anchor = state.primary_selection.clone();
}

pub fn difference_index(
    count: usize,
    at: Option<usize>,
    nav: DifferenceNavigation,
) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match nav {
        DifferenceNavigation::First => 0,
        DifferenceNavigation::Last => count - 1,
        DifferenceNavigation::Next => at.map_or(0, |i| (i + 1) % count),
        DifferenceNavigation::Previous => {
            at.map_or(count - 1, |i| if i == 0 { count - 1 } else { i - 1 })
        }
    })
}
