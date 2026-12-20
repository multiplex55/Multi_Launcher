//! Active timer subjects are stable across countdown paints, but not across
//! replacements of an occurrence, its owning session, or the visible order.
use super::*;
use multi_launcher::plugins::timer_session::{
    DashboardTimerAction, TimerKind, TimerRow, TimerSession,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Occurrence {
    id: u64,
    generation: u64,
    kind: TimerKind,
}

fn visible(running: &[TimerRow], count: usize) -> Vec<Occurrence> {
    running
        .iter()
        .take(count)
        .map(|row| Occurrence {
            id: row.id,
            generation: row.generation,
            kind: row.kind,
        })
        .collect()
}

// A cached paint may retain the focused button for receipt delivery. Even
// if the lane has since recovered, only a new live paint may arm it again.
fn admits_row(
    available: bool,
    painted: &[Occurrence],
    index: usize,
    operation: DashboardTimerAction,
    current: impl FnOnce() -> Option<Vec<Occurrence>>,
) -> bool {
    available
        && painted
            .get(index)
            .is_some_and(|row| row.id == operation.id())
        && current().as_deref() == Some(painted)
}

pub(super) struct Projection {
    session: Arc<TimerSession>,
    count: usize,
    rows: Vec<Occurrence>,
    pub(super) available: bool,
}

impl Projection {
    pub(super) fn new(
        session: Arc<TimerSession>,
        running: &[TimerRow],
        count: usize,
        available: bool,
    ) -> Rc<Self> {
        Rc::new(Self {
            session,
            count,
            rows: visible(running, count),
            available,
        })
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.session, &other.session)
            && self.count == other.count
            && self.rows == other.rows
    }

    pub(super) fn retired_names<'a>(
        &'a self,
        next: &'a Self,
        slot: &'a SlotIdentity,
    ) -> impl Iterator<Item = String> + 'a {
        self.rows
            .iter()
            .filter(move |row| {
                !Arc::ptr_eq(&self.session, &next.session) || !next.rows.contains(row)
            })
            .flat_map(move |row| {
                [
                    DashboardTimerAction::Pause(row.id),
                    DashboardTimerAction::Cancel(row.id),
                ]
            })
            .map(move |op| metadata(slot, op, 0).0)
    }
}

fn metadata(
    slot: &SlotIdentity,
    operation: DashboardTimerAction,
    index: usize,
) -> (String, &'static str, usize) {
    let (verb, caption, offset) = match operation {
        DashboardTimerAction::Pause(_) => ("pause", "Pause", 0),
        DashboardTimerAction::Cancel(_) => ("cancel", "Cancel", 1),
    };
    let local = format!("timer:{}:{verb}", operation.id());
    (
        pinned_commands::stock_target_name(slot, "body", &local),
        caption,
        index * 2 + offset,
    )
}

#[derive(Clone)]
pub(super) struct Target {
    origin: TimerActionOrigin,
    pub(super) projection: Rc<Projection>,
    index: usize,
    operation: DashboardTimerAction,
}

impl Target {
    pub(super) fn current(&self, root: &RootWindow, window: &Window, cx: &App) -> bool {
        !root.timer_busy.load(Ordering::Acquire)
            && Arc::ptr_eq(&root.dashboard_source, &self.origin.source)
            && root.dashboard_timer_origin_current(&self.origin, window, cx)
            && root.timer_session.as_ref().is_some_and(|session| {
                Arc::ptr_eq(session, &self.projection.session)
                    && admits_row(
                        self.projection.available,
                        &self.projection.rows,
                        self.index,
                        self.operation,
                        || {
                            let running = running_rows(&session.try_rows()?, self.projection.count);
                            Some(visible(&running, self.projection.count))
                        },
                    )
            })
    }
}

impl RootWindow {
    pub(super) fn dashboard_timer_button(
        &mut self,
        origin: &TimerActionOrigin,
        projection: &Rc<Projection>,
        slot_index: usize,
        index: usize,
        operation: DashboardTimerAction,
        jump: Option<DashboardJumpDraft>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let (name, caption, order) = metadata(&origin.slot, operation, index);
        let target = Target {
            origin: origin.clone(),
            projection: projection.clone(),
            index,
            operation,
        };
        let click = target.clone();
        let occurrence = projection.rows[index];
        let button = Button::new(SharedString::from(format!(
            "dashboard-timer-{slot_index}-{}-{}-{caption}",
            occurrence.id, occurrence.generation,
        )))
        .label(caption)
        .small()
        .on_click(cx.listener(move |root, _, window, cx| {
            if click.current(root, window, cx) {
                root.start_dashboard_timer_action(
                    operation,
                    occurrence.generation,
                    occurrence.kind,
                    click.origin.clone(),
                    window,
                    cx,
                );
            }
        }));
        self.dashboard_ui
            .pinned_commands
            .wrap_timer_action(button, name, caption, order, target, jump, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DashboardTimerAction::{Cancel, Pause},
        SlotIdentity, TimerKind, TimerRow, metadata, pinned_commands, running_rows, visible,
    };
    use crate::gpui_frontend::{
        JumpGeometryDraft, JumpModeController, JumpTargetGeometry, PhysicalKeydown, scoped_jump,
    };
    use gpui_kit::{Bounds, Modifiers, point, px, size};
    use multi_launcher::gui::theme::{SystemAppearance, resolve_theme};
    use multi_launcher::launcher::jump_mode::{HintMap, TargetKind, TargetMetadata};
    use std::time::Duration;

    #[test]
    fn dashboard_timer_identity_ignores_ticks_but_rejects_reuse_expiry_and_count_displacement() {
        let row = |id, seconds| TimerRow {
            id,
            generation: 7,
            label: "same".to_owned(),
            remaining: Duration::from_secs(seconds),
            start_ts: 5,
            kind: TimerKind::Countdown,
            paused: false,
        };
        let project = |rows: &[TimerRow]| visible(&running_rows(rows, usize::MAX), 2);
        let issued = project(&[row(1, 50), row(2, 30), row(3, 90)]);
        assert_eq!(
            issued.iter().map(|item| item.id).collect::<Vec<_>>(),
            [2, 1]
        );
        assert_eq!(issued, project(&[row(1, 49), row(2, 29), row(4, 70)]));
        for changed in [
            TimerRow {
                generation: 8,
                ..row(2, 30)
            },
            TimerRow {
                kind: TimerKind::Alarm,
                ..row(2, 30)
            },
            TimerRow {
                paused: true,
                ..row(2, 30)
            },
            row(2, 0),
            row(2, 55),
            row(2, 95),
        ] {
            assert_ne!(issued, project(&[row(1, 50), changed, row(3, 90)]));
        }
        assert_ne!(issued, project(&[row(1, 50), row(3, 90)]));
        assert!(project(&[row(2, 0)]).is_empty());
        assert!(visible(&[row(1, 10)], 0).is_empty());
    }

    #[test]
    fn dashboard_timer_cached_button_cannot_rearm_when_lane_recovers_before_repaint() {
        let rows = [super::Occurrence {
            id: 9,
            generation: 8,
            kind: TimerKind::Alarm,
        }];
        let recovered = || Some(rows.to_vec());
        for operation in [Pause(9), Cancel(9)] {
            assert!(!super::admits_row(false, &rows, 0, operation, recovered));
            assert!(!super::admits_row(true, &rows, 0, operation, || None));
            assert!(super::admits_row(true, &rows, 0, operation, recovered));
            assert!(!super::admits_row(true, &rows, 0, operation, || {
                Some(vec![super::Occurrence {
                    generation: 9,
                    ..rows[0]
                }])
            }));
        }
    }

    #[test]
    fn dashboard_timer_order_clipping_and_focus_only_with_duplicate_cards() {
        let slot = |occurrence| SlotIdentity::Id {
            id: "timers".into(),
            widget: "active_timers".into(),
            occurrence,
        };
        let target = |(name, label, order): (String, &'static str, usize)| {
            TargetMetadata::new(
                scoped_jump::target_id("dashboard-pinned", 7, name),
                label,
                TargetKind::Button,
                order as u64,
            )
        };
        let first = target(metadata(&slot(0), Pause(42), 0));
        let second = target(metadata(&slot(0), Cancel(42), 0));
        assert_ne!(first.id(), target(metadata(&slot(1), Pause(42), 0)).id());
        assert_eq!(
            metadata(&slot(0), Pause(42), 0).0,
            pinned_commands::stock_target_name(&slot(0), "body", "timer:42:pause")
        );
        assert_eq!(
            metadata(&slot(0), Cancel(42), 0).0,
            pinned_commands::stock_target_name(&slot(0), "body", "timer:42:cancel")
        );
        let clipped = target(metadata(&slot(0), Cancel(1), 1));
        let controls = [
            clipped.clone(),
            second.clone(),
            target((
                pinned_commands::stock_target_name(&slot(0), "header", "timer:new"),
                "New Timer",
                0,
            )),
            target(metadata(&slot(0), Pause(1), 1)),
            first,
        ];
        let hints = HintMap::assign_with_alphabet(controls.clone(), &Default::default()).unwrap();
        assert_eq!(
            hints
                .assignments()
                .iter()
                .map(|a| a.target().label())
                .collect::<Vec<_>>(),
            ["Pause", "New Timer", "Cancel", "Pause", "Cancel"]
        );
        let mut draft = JumpGeometryDraft::new(7);
        for metadata in controls {
            let bounds = Bounds::new(point(px(0.), px(0.)), size(px(80.), px(32.)));
            let mut visible_bounds = bounds;
            if metadata.id() == clipped.id() {
                visible_bounds.size.height = px(1.);
            }
            draft.targets.push(JumpTargetGeometry {
                metadata,
                bounds,
                visible_bounds,
            });
        }
        let mut controller = JumpModeController::new(true, Default::default(), Default::default());
        let frame = draft.finish(
            None,
            &[],
            &controller.alphabet(),
            resolve_theme(&Default::default(), SystemAppearance::Dark).metrics,
        );
        assert!(!frame.has_target(clipped.id()));
        assert!(controller.start(&frame));
        let key = PhysicalKeydown {
            hwnd: 1,
            virtual_key: b'C'.into(),
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: false,
        };
        let selected = controller.process_key_down(key, Some(&frame), 7);
        assert_eq!(selected.selected_target.as_ref(), Some(second.id()));
        let held =
            controller.process_key_down(PhysicalKeydown { held: true, ..key }, Some(&frame), 7);
        assert!(held.consumed && held.selected_target.is_none());
        for virtual_key in [0x0d, 0x20] {
            let fresh = controller.process_key_down(
                PhysicalKeydown { virtual_key, ..key },
                Some(&frame),
                7,
            );
            assert!(!fresh.consumed && fresh.selected_target.is_none());
        }
    }
}
