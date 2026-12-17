//! Rate math only. The caller supplies each complete interface sample in display
//! order and decides when to refresh. Projecting cached rows never polls a device.
use super::fmt_speed;
use crate::actions::Action;
use crate::settings::NetUnit;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Per-refresh byte deltas and cumulative counters from the same observation.
pub(super) struct Counters {
    pub name: String,
    pub received: u64,
    pub transmitted: u64,
    pub total_received: u64,
    pub total_transmitted: u64,
}

pub(super) struct Rates {
    last_refresh: Instant,
    interfaces: Vec<Interface>,
}

struct Interface {
    name: String,
    rx: Direction,
    tx: Direction,
}

#[derive(Default)]
struct Direction {
    delta: u64,
    total: u64,
    history: VecDeque<(Instant, u64)>,
}

fn elapsed(now: Instant, since: Instant) -> f64 {
    now.saturating_duration_since(since)
        .as_secs_f64()
        .max(0.001)
}

impl Direction {
    fn record(&mut self, now: Instant, total: u64, delta: u64) {
        if total < self.total {
            // A counter can reset independently of the opposite direction.
            self.history.clear();
            self.delta = 0;
        } else {
            self.delta = delta;
        }
        self.total = total;
        self.history.push_back((now, total));
        while self
            .history
            .front()
            .is_some_and(|(time, _)| now.saturating_duration_since(*time) > Duration::from_secs(10))
        {
            self.history.pop_front();
        }
    }

    fn measurement(&self) -> Measurement {
        Measurement {
            delta: self.delta,
            window: self
                .history
                .front()
                .map(|&(time, first)| (time, self.total.saturating_sub(first))),
        }
    }
}

#[derive(Debug)]
struct Measurement {
    delta: u64,
    window: Option<(Instant, u64)>,
}

impl Measurement {
    fn average(&self, now: Instant) -> f64 {
        self.window
            .map_or(0.0, |(time, bytes)| bytes as f64 / elapsed(now, time))
    }
}

#[derive(Debug)]
struct Row {
    name: String,
    rx: Measurement,
    tx: Measurement,
}

/// Immutable projection inputs. Delivery time does not affect fresh rates.
#[derive(Clone, Debug)]
pub struct NetworkSnapshot {
    rows: Arc<[Row]>,
    last_refresh: Instant,
    observed: Instant,
    seconds: f64,
}

fn due(now: Instant, last: Instant, refresh_seconds: f32) -> bool {
    now.saturating_duration_since(last).as_secs_f32() >= refresh_seconds
}

impl Rates {
    pub(super) fn new(now: Instant, counters: impl IntoIterator<Item = Counters>) -> Self {
        let mut rates = Self {
            last_refresh: now,
            interfaces: Vec::new(),
        };
        // The stock initial observation can already carry a measured delta.
        rates.record(now, counters, true);
        rates
    }

    pub(super) fn due(&self, now: Instant, refresh_seconds: f32) -> bool {
        due(now, self.last_refresh, refresh_seconds)
    }

    /// Fresh rows divide the new deltas by the interval between samples.
    pub(super) fn refresh(
        &mut self,
        now: Instant,
        counters: impl IntoIterator<Item = Counters>,
    ) -> NetworkSnapshot {
        let seconds = elapsed(now, self.last_refresh);
        self.record(now, counters, false);
        self.last_refresh = now;
        self.snapshot(now, seconds)
    }

    /// Cached rows use the same deltas but divide by time since the last
    /// refresh, with the stock 1 ms floor. History advances only on refresh.
    pub(super) fn cached(&self, now: Instant) -> NetworkSnapshot {
        self.snapshot(now, elapsed(now, self.last_refresh))
    }

    pub(super) fn clear_history(&mut self) {
        for interface in &mut self.interfaces {
            interface.rx.history.clear();
            interface.tx.history.clear();
        }
    }

    fn record(
        &mut self,
        now: Instant,
        counters: impl IntoIterator<Item = Counters>,
        initial: bool,
    ) {
        let mut previous: HashMap<_, _> = self
            .interfaces
            .drain(..)
            .map(|row| (row.name, (row.rx, row.tx)))
            .collect();
        for sample in counters {
            let prior = previous.remove(&sample.name);
            // A missing interface loses its history. On arrival or reappearance
            // its lifetime byte counts cannot be attributed to this interval.
            let measured = initial || prior.is_some();
            let (mut rx, mut tx) = prior.unwrap_or_default();
            rx.record(
                now,
                sample.total_received,
                if measured { sample.received } else { 0 },
            );
            tx.record(
                now,
                sample.total_transmitted,
                if measured { sample.transmitted } else { 0 },
            );
            self.interfaces.push(Interface {
                name: sample.name,
                rx,
                tx,
            });
        }
    }

    fn snapshot(&self, now: Instant, seconds: f64) -> NetworkSnapshot {
        NetworkSnapshot {
            rows: self
                .interfaces
                .iter()
                .map(|row| Row {
                    name: row.name.clone(),
                    rx: row.rx.measurement(),
                    tx: row.tx.measurement(),
                })
                .collect(),
            last_refresh: self.last_refresh,
            observed: now,
            seconds,
        }
    }
}

impl NetworkSnapshot {
    /// Format at the original sample time, independent of worker delivery latency.
    pub fn actions(&self, unit: NetUnit) -> Vec<Action> {
        self.project(self.observed, self.seconds, unit)
    }

    /// Reuse this sample for a later Search without polling any interfaces.
    pub fn cached(&self, now: Instant, unit: NetUnit) -> Vec<Action> {
        self.project(now, elapsed(now, self.last_refresh), unit)
    }

    pub fn due(&self, now: Instant, refresh_seconds: f32) -> bool {
        due(now, self.last_refresh, refresh_seconds)
    }

    /// Recheck due after each wait. Long legacy intervals use bounded waits
    /// without refreshing counters early.
    pub fn delay_until_due(&self, now: Instant, refresh_seconds: f32) -> Duration {
        if self.due(now, refresh_seconds) {
            return Duration::ZERO;
        }
        Duration::try_from_secs_f32(refresh_seconds)
            .unwrap_or(Duration::MAX)
            .saturating_sub(now.saturating_duration_since(self.last_refresh))
            .min(Duration::from_secs(60))
    }

    fn project(&self, now: Instant, seconds: f64, unit: NetUnit) -> Vec<Action> {
        self.rows
            .iter()
            .map(|row| Action {
                label: format!(
                    "{} Rx {} Tx {} AvgRx {} AvgTx {}",
                    row.name,
                    fmt_speed(row.rx.delta as f64 / seconds, unit),
                    fmt_speed(row.tx.delta as f64 / seconds, unit),
                    fmt_speed(row.rx.average(now), unit),
                    fmt_speed(row.tx.average(now), unit)
                ),
                desc: "Network".into(),
                action: format!("net:{}", row.name),
                args: None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, rx: u64, tx: u64, total_rx: u64, total_tx: u64) -> Counters {
        Counters {
            name: name.into(),
            received: rx,
            transmitted: tx,
            total_received: total_rx,
            total_transmitted: total_tx,
        }
    }

    #[test]
    fn network_fresh_and_cached_rows_keep_distinct_elapsed_times_and_units() {
        let start = Instant::now();
        let mut rates = Rates::new(start, [sample("A", 1, 2, 40, 80)]);
        assert_eq!(
            rates.cached(start).actions(NetUnit::B)[0].label,
            "A Rx 1000 B/s Tx 2000 B/s AvgRx 0 B/s AvgTx 0 B/s"
        );
        let now = start + Duration::from_secs(2);
        assert!(rates.due(now, 2.0));
        let fresh = rates.refresh(now, [sample("A", 2048, 2_097_152, 2088, 2_097_232)]);
        let rows = fresh.actions(NetUnit::Auto);
        assert_eq!(
            rows[0].label,
            "A Rx 1.0 kB/s Tx 1.00 MB/s AvgRx 1.0 kB/s AvgTx 1.00 MB/s"
        );
        assert_eq!(rows[0].action, "net:A");
        assert_eq!(rows[0].desc, "Network");
        assert!(rows[0].args.is_none());

        let later = now + Duration::from_millis(500);
        assert_eq!(
            fresh.cached(later, NetUnit::Kb)[0].label,
            "A Rx 4.0 kB/s Tx 4096.0 kB/s AvgRx 0.8 kB/s AvgTx 819.2 kB/s"
        );
        assert_eq!(
            fresh.cached(later, NetUnit::Mb)[0].label,
            "A Rx 0.00 MB/s Tx 4.00 MB/s AvgRx 0.00 MB/s AvgTx 0.80 MB/s"
        );
        assert!(!rates.due(later, 1.0));
        assert!(rates.due(later, 0.5));
        assert_eq!(fresh.actions(NetUnit::Auto), rows);
        assert_eq!(
            fresh.delay_until_due(later, 1.0),
            Duration::from_millis(500)
        );
        assert_eq!(fresh.delay_until_due(later, 0.5), Duration::ZERO);
        assert_eq!(fresh.delay_until_due(later, 90.0), Duration::from_secs(60));
        assert!(!fresh.due(now + Duration::from_secs(60), 90.0));
        assert!(fresh.due(now + Duration::from_secs(90), 90.0));
    }

    #[test]
    fn network_history_includes_ten_second_boundary_and_can_be_cleared() {
        let start = Instant::now();
        let mut rates = Rates::new(start, [sample("A", 0, 0, 100, 50)]);
        let mut at = |seconds, delta, total| {
            rates
                .refresh(
                    start + Duration::from_secs(seconds),
                    [sample("A", delta, 0, total, 50)],
                )
                .actions(NetUnit::B)
        };
        at(2, 200, 300);
        assert_eq!(
            at(10, 80, 380)[0].label,
            "A Rx 10 B/s Tx 0 B/s AvgRx 28 B/s AvgTx 0 B/s"
        );
        assert_eq!(
            at(11, 10, 390)[0].label,
            "A Rx 10 B/s Tx 0 B/s AvgRx 10 B/s AvgTx 0 B/s"
        );
        rates.clear_history();
        assert_eq!(
            rates
                .cached(start + Duration::from_secs(12))
                .actions(NetUnit::B)[0]
                .label,
            "A Rx 10 B/s Tx 0 B/s AvgRx 0 B/s AvgTx 0 B/s"
        );
    }

    #[test]
    fn network_receive_reset_preserves_transmit_history_and_rebaselines_receive() {
        let start = Instant::now();
        let mut rates = Rates::new(start, [sample("A", 0, 0, 100, 100)]);
        let mut at = |seconds, counters| {
            rates
                .refresh(start + Duration::from_secs(seconds), [counters])
                .actions(NetUnit::B)
        };
        at(1, sample("A", 400, 20, 500, 120));
        // The new total is above the oldest sample but below the previous one.
        assert_eq!(
            at(2, sample("A", u64::MAX, 40, 200, 160))[0].label,
            "A Rx 0 B/s Tx 40 B/s AvgRx 0 B/s AvgTx 30 B/s"
        );
        assert_eq!(
            at(3, sample("A", 15, 60, 215, 220))[0].label,
            "A Rx 15 B/s Tx 60 B/s AvgRx 15 B/s AvgTx 40 B/s"
        );
    }

    #[test]
    fn network_removed_interface_returns_with_a_new_baseline_in_sample_order() {
        let start = Instant::now();
        let mut rates = Rates::new(start, [sample("A", 0, 0, 100, 100)]);
        assert!(
            rates
                .refresh(start + Duration::from_secs(1), [])
                .actions(NetUnit::B)
                .is_empty()
        );
        let rows = rates
            .refresh(
                start + Duration::from_secs(2),
                [
                    sample("B", 50, 90, 50, 90),
                    sample("A", 9000, 8000, 9100, 8100),
                ],
            )
            .actions(NetUnit::B);
        assert_eq!(rows[0].label, "B Rx 0 B/s Tx 0 B/s AvgRx 0 B/s AvgTx 0 B/s");
        assert_eq!(rows[1].label, "A Rx 0 B/s Tx 0 B/s AvgRx 0 B/s AvgTx 0 B/s");
        let rows = rates
            .refresh(
                start + Duration::from_secs(3),
                [sample("A", 15, 20, 9115, 8120)],
            )
            .actions(NetUnit::B);
        assert_eq!(
            rows[0].label,
            "A Rx 15 B/s Tx 20 B/s AvgRx 15 B/s AvgTx 20 B/s"
        );
    }
}
