//! Refresh mode and the legacy manual flag describe the same user choice.
use multi_launcher::dashboard::widgets::RefreshMode;

pub(super) fn select_mode(mode: RefreshMode) -> (RefreshMode, bool) {
    (mode, mode == RefreshMode::Manual)
}

pub(super) fn select_manual(mode: RefreshMode, enabled: bool) -> (RefreshMode, bool) {
    let mode = if enabled {
        RefreshMode::Manual
    } else if mode == RefreshMode::Manual {
        RefreshMode::Auto
    } else {
        mode
    };
    select_mode(mode)
}

#[cfg(test)]
mod tests {
    use super::{RefreshMode, select_manual, select_mode};

    #[test]
    fn dashboard_refresh_selection_keeps_manual_and_mode_consistent() {
        assert_eq!(
            select_mode(RefreshMode::Manual),
            (RefreshMode::Manual, true)
        );
        assert_eq!(select_mode(RefreshMode::Auto), (RefreshMode::Auto, false));
        assert_eq!(
            select_mode(RefreshMode::Throttled),
            (RefreshMode::Throttled, false)
        );
        assert_eq!(
            select_manual(RefreshMode::Auto, true),
            (RefreshMode::Manual, true)
        );
        assert_eq!(
            select_manual(RefreshMode::Manual, false),
            (RefreshMode::Auto, false)
        );
        assert_eq!(
            select_manual(RefreshMode::Throttled, false),
            (RefreshMode::Throttled, false)
        );
    }
}
