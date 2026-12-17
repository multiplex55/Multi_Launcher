//! Read-only CPU Usage list. The host owns admission, scheduling and retirement.
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::time::{Duration, Instant};
use sysinfo::{MINIMUM_CPU_UPDATE_INTERVAL, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Clone, Debug, PartialEq)]
pub struct CpuUsageRow {
    pub name: String,
    pub percent: f32,
}

pub(crate) fn ranked_cpu_rows(system: &System, count: usize) -> Vec<CpuUsageRow> {
    rank(
        system
            .processes()
            .values()
            .map(|process| (process.name(), process.cpu_usage())),
        system.cpus().len(),
        count,
    )
}

fn rank<'a>(
    samples: impl Iterator<Item = (&'a OsStr, f32)>,
    logical_cpus: usize,
    count: usize,
) -> Vec<CpuUsageRow> {
    if count == 0 {
        return Vec::new();
    }
    // Preserve the stock ordering for ties and allocate only from observed
    // samples. The requested count may be as large as usize::MAX.
    let mut samples: Vec<_> = samples.collect();
    samples.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    samples
        .into_iter()
        .take(count)
        .map(|(name, raw)| CpuUsageRow {
            name: name.to_string_lossy().into_owned(),
            percent: if logical_cpus == 0 {
                0.0
            } else {
                raw / logical_cpus as f32
            },
        })
        .collect()
}

/// A single admitted list lifetime. Construction does not enumerate processes.
pub struct CpuListSampler {
    count: usize,
    system: Option<System>,
    timing: SampleTiming,
}

impl CpuListSampler {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            system: None,
            timing: SampleTiming::default(),
        }
    }

    /// Delay for the host's next one-shot timer, measured from refresh completion.
    pub fn delay_until_due(&self) -> Duration {
        self.timing.delay(Instant::now())
    }

    /// Call on a background worker only while the list is admitted. The first
    /// refresh establishes a baseline. Early calls and the baseline return None.
    pub fn sample(&mut self) -> Option<Vec<CpuUsageRow>> {
        let ready = self.timing.refresh(Instant::now, || {
            if self.count == 0 {
                return;
            }
            let system = self.system.get_or_insert_with(System::new);
            // The Windows process sampler uses the already populated CPU list.
            system.refresh_cpu_usage();
            system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_cpu(),
            );
        });
        ready.then(|| {
            self.system
                .as_ref()
                .map(|system| ranked_cpu_rows(system, self.count))
                .unwrap_or_default()
        })
    }
}

#[derive(Default)]
struct SampleTiming {
    last_completed: Option<Instant>,
}

impl SampleTiming {
    fn delay(&self, now: Instant) -> Duration {
        self.last_completed.map_or(Duration::ZERO, |last| {
            MINIMUM_CPU_UPDATE_INTERVAL.saturating_sub(now.saturating_duration_since(last))
        })
    }

    fn refresh(&mut self, now: impl Fn() -> Instant, refresh: impl FnOnce()) -> bool {
        if !self.delay(now()).is_zero() {
            return false;
        }
        refresh();
        self.last_completed.replace(now()).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn cpu_list_ranks_raw_usage_then_normalizes_and_limits() {
        let rows = [
            ("low", 20.0),
            ("first", 210.0),
            ("second", 210.0),
            ("mid", 80.0),
        ];
        let samples = || rows.iter().map(|(name, raw)| (OsStr::new(name), *raw));
        let ranked = rank(samples(), 4, 3);
        assert_eq!(
            ranked
                .iter()
                .map(|row| (row.name.as_str(), row.percent))
                .collect::<Vec<_>>(),
            [("first", 52.5), ("second", 52.5), ("mid", 20.0)]
        );
        let all = rank(samples(), 0, usize::MAX);
        assert_eq!(all.len(), rows.len());
        assert_eq!(all.last().unwrap().name, "low");
        assert!(all.iter().all(|row| row.percent == 0.0));
        assert!(rank(samples(), 4, 0).is_empty());
    }

    #[test]
    fn cpu_list_waits_for_second_sample_and_skips_early_ticks() {
        let mut sampler = CpuListSampler::new(5);
        assert!(sampler.system.is_none());
        assert_eq!(sampler.delay_until_due(), Duration::ZERO);
        let now = Cell::new(Instant::now());
        let samples = Cell::new(0);
        let refresh = || {
            samples.set(samples.get() + 1);
            now.set(now.get() + Duration::from_millis(25));
        };
        let clock = || now.get();
        assert!(!sampler.timing.refresh(clock, refresh));
        assert_eq!(sampler.timing.delay(clock()), MINIMUM_CPU_UPDATE_INTERVAL);
        if !MINIMUM_CPU_UPDATE_INTERVAL.is_zero() {
            now.set(clock() + MINIMUM_CPU_UPDATE_INTERVAL - Duration::from_nanos(1));
            assert!(!sampler.timing.refresh(clock, refresh));
            assert_eq!(samples.get(), 1);
            now.set(clock() + Duration::from_nanos(1));
        }
        assert!(sampler.timing.refresh(clock, refresh));
        assert_eq!(samples.get(), 2);
        assert_eq!(sampler.timing.delay(clock()), MINIMUM_CPU_UPDATE_INTERVAL);
    }
}
