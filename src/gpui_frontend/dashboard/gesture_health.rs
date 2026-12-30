//! Gesture health counts and fixed navigation targets for Dashboard cards.
use super::*;
use multi_launcher::commands::{Command, MouseGestureCommand};
use multi_launcher::dashboard::DashboardDataSnapshot;
use multi_launcher::mouse_gestures::stats::gesture_stats;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Edit,
    Add,
    Binding,
    Settings,
}

impl Target {
    const ALL: [Self; 4] = [Self::Edit, Self::Add, Self::Binding, Self::Settings];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Edit => "Edit gestures",
            Self::Add => "Add gesture",
            Self::Binding => "Add binding",
            Self::Settings => "Settings",
        }
    }

    fn command(self) -> Command {
        Command::MouseGesture(match self {
            Self::Edit => MouseGestureCommand::Dialog,
            Self::Add => MouseGestureCommand::Add,
            Self::Binding => MouseGestureCommand::Binding,
            Self::Settings => MouseGestureCommand::Settings,
        })
    }
}

#[derive(Default)]
pub(super) struct Schedule {
    generation: Option<u64>,
    last: Option<Instant>,
}

impl Schedule {
    pub(super) fn clear(&mut self) {
        self.generation = None;
        self.last = None;
    }

    pub(super) fn drive(&mut self, slots: &[Slot], generation: u64, visible: bool, now: Instant) -> bool {
        if !visible || !slots.iter().any(|slot| matches!(slot.widget, Widget::GestureHealth | Widget::GestureCheatSheet { .. } | Widget::GestureRecent { .. })) {
            self.clear();
            return false;
        }
        if self.generation != Some(generation)
            || self.last.is_none_or(|last| now.saturating_duration_since(last) >= Duration::from_secs(5))
        {
            self.generation = Some(generation);
            self.last = Some(now);
            return true;
        }
        false
    }

    pub(super) fn heartbeat(&self, visible: bool, now: Instant) -> Duration {
        if !visible { return Duration::from_secs(60); }
        self.last.map_or(Duration::from_secs(60), |last|
            Duration::from_secs(5).saturating_sub(now.saturating_duration_since(last)).max(Duration::from_millis(16)))
    }
}

pub(super) fn tile(slot: &SlotIdentity, snapshot: Option<&DashboardDataSnapshot>, action: impl FnMut(Target) -> AnyElement) -> AnyElement {
    let mut card = div().flex().flex_col().gap_1().child(Label::new(super::slot_heading(slot)));
    if let Some(snapshot) = snapshot {
        let stats = gesture_stats(&snapshot.gestures.db);
        card = card.child(Label::new(format!("Zero bindings: {}", stats.zero_bindings)).id("gesture-zero"))
            .child(Label::new(format!("Duplicate tokens: {}", stats.duplicate_tokens)).id("gesture-duplicates"))
            .child(Label::new(format!("Disabled gestures: {}", stats.disabled_gestures)).id("gesture-disabled"));
    } else {
        card = card.child(Label::new("Gesture data unavailable."));
    }
    card.child(Label::new("Quick actions"))
        .child(div().flex().flex_wrap().gap_1().children(Target::ALL.into_iter().map(action)))
        .into_any_element()
}

impl RootWindow {
    pub(super) fn dispatch_dashboard_gesture(
        &mut self, target: Target, generation: u64, identity: &SlotIdentity,
        epoch: u64, revision: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.dashboard_action_current(generation, identity, epoch, revision, window, cx)
            || !self.dashboard_source.snapshot().is_some_and(|snapshot| snapshot.slots.iter().any(|slot|
                &slot.identity == identity && matches!(slot.widget, Widget::GestureHealth)))
            || self.gesture_owner.is_none()
        {
            return;
        }
        match target.command() {
            Command::MouseGesture(MouseGestureCommand::Dialog) => self.open_gesture_editor(false, window, cx),
            Command::MouseGesture(MouseGestureCommand::Add) => {
                let Some(root_native) = self.native_window else { return; };
                let source = self.dashboard_source.clone();
                let slot = identity.clone();
                let origin = crate::gpui_frontend::gesture_editor::DashboardAddOrigin {
                    revision, epoch, root_window: window.window_handle().window_id(), root_native,
                    source: source.clone(),
                    layout_current: Arc::new(move || source.claim(|snapshot| snapshot.generation == generation
                        && snapshot.slots.iter().any(|candidate| candidate.identity == slot && matches!(candidate.widget, Widget::GestureHealth)))),
                };
                self.open_dashboard_gesture_add(origin, window, cx);
            }
            Command::MouseGesture(MouseGestureCommand::Binding) => self.open_gesture_editor(true, window, cx),
            Command::MouseGesture(MouseGestureCommand::Settings) => self.open_gesture_settings(window, cx),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{gesture_stats, Command, Duration, Instant, MouseGestureCommand, Schedule, Slot, SlotIdentity, Target, Widget};
    use multi_launcher::mouse_gestures::{db::{BindingEntry, BindingKind, GestureDb, GestureEntry}, engine::DirMode};

    #[test]
    fn stats_match_stock_conflict_and_disabled_counts() {
        let mut db = GestureDb::default();
        let entry = GestureEntry {
            label: "test".into(), tokens: "RD".into(), dir_mode: DirMode::Four, stroke: Vec::new(),
            enabled: true, bindings: vec![BindingEntry {
                label: "disabled".into(), kind: BindingKind::Execute, action: "test".into(), args: None, enabled: false,
            }],
        };
        db.gestures.push(entry.clone());
        db.gestures.push(entry.clone());
        db.gestures.push(GestureEntry { enabled: false, tokens: "UL".into(), ..entry });
        let stats = gesture_stats(&db);
        assert_eq!(stats.zero_bindings, 3);
        assert_eq!(stats.duplicate_tokens, 1);
        assert_eq!(stats.disabled_gestures, 1);
    }

    #[test]
    fn targets_match_stock_commands() {
        assert!(matches!(Target::Edit.command(), Command::MouseGesture(MouseGestureCommand::Dialog)));
        assert!(matches!(Target::Add.command(), Command::MouseGesture(MouseGestureCommand::Add)));
        assert!(matches!(Target::Binding.command(), Command::MouseGesture(MouseGestureCommand::Binding)));
        assert!(matches!(Target::Settings.command(), Command::MouseGesture(MouseGestureCommand::Settings)));
    }

    #[test]
    fn hidden_schedule_does_not_refresh() {
        let mut schedule = Schedule::default();
        let slot = Slot {
            identity: SlotIdentity::Position { widget: "gesture_health".into(), row: 0, col: 0, occurrence: 0 },
            widget: Widget::GestureHealth, overflow: Default::default(), row: 0, col: 0, col_span: 1, row_span: 1,
        };
        let now = Instant::now();
        assert!(!schedule.drive(std::slice::from_ref(&slot), 1, false, now));
        assert!(schedule.drive(std::slice::from_ref(&slot), 1, true, now));
        assert!(!schedule.drive(std::slice::from_ref(&slot), 1, true, now + Duration::from_secs(4)));
        assert!(schedule.drive(std::slice::from_ref(&slot), 1, true, now + Duration::from_secs(5)));
        assert!(schedule.drive(std::slice::from_ref(&slot), 2, true, now + Duration::from_secs(5)));
        assert!(!schedule.drive(std::slice::from_ref(&slot), 2, false, now + Duration::from_secs(5)));
    }
}
