use super::db::GestureEntry;
use super::engine::{DirMode, GestureTracker};
use super::service::MouseGestureConfig;

#[derive(Debug, Clone, Copy)]
pub struct RecorderConfig {
    threshold_px: f32,
    long_threshold_x: f32,
    long_threshold_y: f32,
    max_tokens: usize,
}

impl RecorderConfig {
    pub fn new(
        threshold_px: f32,
        long_threshold_x: f32,
        long_threshold_y: f32,
        max_tokens: usize,
    ) -> Self {
        Self {
            threshold_px,
            long_threshold_x,
            long_threshold_y,
            max_tokens,
        }
    }

    pub fn from_gesture_config(config: &MouseGestureConfig) -> Self {
        Self {
            threshold_px: config.threshold_px,
            long_threshold_x: config.long_threshold_x,
            long_threshold_y: config.long_threshold_y,
            max_tokens: config.max_tokens,
        }
    }

    pub fn tracker(&self, dir_mode: DirMode) -> GestureTracker {
        GestureTracker::new(
            dir_mode,
            self.threshold_px,
            self.long_threshold_x,
            self.long_threshold_y,
            self.max_tokens,
        )
    }
}

pub fn default_recorder_config() -> RecorderConfig {
    RecorderConfig::from_gesture_config(&MouseGestureConfig::default())
}

const STROKE_MAX_POINTS: usize = 256;
pub const STROKE_I16_SCALE: f32 = 32767.0;

fn normalize_stroke_points<P>(points: &[P]) -> Vec<[i16; 2]>
where
    P: Copy + Into<[f32; 2]>,
{
    if points.len() < 2 {
        return Vec::new();
    }

    // Preserve the stock sampling stride and endpoint for the stored stroke.
    let step = (points.len() / STROKE_MAX_POINTS).max(1);
    let mut sampled: Vec<[f32; 2]> = points
        .iter()
        .copied()
        .step_by(step)
        .map(Into::into)
        .collect();
    if let Some(last) = points.last().copied().map(Into::into)
        && sampled.last().copied() != Some(last)
    {
        sampled.push(last);
    }

    let [mut min_x, mut min_y] = sampled[0];
    let [mut max_x, mut max_y] = sampled[0];
    for &[x, y] in &sampled[1..] {
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    let center_x = (min_x + max_x) * 0.5;
    let center_y = (min_y + max_y) * 0.5;
    let half_span = ((max_x - min_x).max(max_y - min_y)) * 0.5;
    if half_span <= f32::EPSILON {
        return Vec::new();
    }

    let mut stroke = Vec::with_capacity(sampled.len());
    for [x, y] in sampled {
        let nx = ((x - center_x) / half_span).clamp(-1.0, 1.0);
        let ny = ((y - center_y) / half_span).clamp(-1.0, 1.0);
        let point = [
            (nx * STROKE_I16_SCALE).round() as i16,
            (ny * STROKE_I16_SCALE).round() as i16,
        ];
        if stroke.last().copied() != Some(point) {
            stroke.push(point);
        }
    }

    stroke
}

const AUTO_LABEL_PREFIX: &str = "Gesture";
const AUTO_LABEL_TOKEN_MAX: usize = 24;

fn normalize_recorded_tokens_for_label(tokens: &str) -> String {
    tokens
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .take(AUTO_LABEL_TOKEN_MAX)
        .collect()
}

fn label_from_recorded_tokens(tokens: &str) -> Option<String> {
    let normalized = normalize_recorded_tokens_for_label(tokens);
    if normalized.is_empty() {
        None
    } else {
        Some(format!("{AUTO_LABEL_PREFIX} {normalized}"))
    }
}

fn is_default_generated_label(label: &str) -> bool {
    let trimmed = label.trim();
    if trimmed.is_empty() {
        return true;
    }

    let Some(rest) = trimmed.strip_prefix(AUTO_LABEL_PREFIX) else {
        return false;
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return true;
    }

    rest.chars().all(|c| c.is_ascii_digit()) || rest == normalize_recorded_tokens_for_label(rest)
}

pub(crate) fn apply_recording(
    entry: &mut GestureEntry,
    recorded_tokens: &str,
    normalized_stroke: Vec<[i16; 2]>,
) {
    entry.tokens = recorded_tokens.to_string();
    entry.stroke = normalized_stroke;

    if is_default_generated_label(&entry.label)
        && let Some(auto_label) = label_from_recorded_tokens(recorded_tokens)
    {
        entry.label = auto_label;
    }
}

/// Tracks recognition and sampled drawing points in the frontend's coordinate type.
#[derive(Clone)]
pub struct GestureRecorder<P = [f32; 2]> {
    config: RecorderConfig,
    tracker: GestureTracker,
    draw_points: Vec<P>,
    next_time_ms: u64,
}

impl<P> GestureRecorder<P>
where
    P: Copy + From<[f32; 2]> + Into<[f32; 2]>,
{
    pub fn new(dir_mode: DirMode, config: RecorderConfig) -> Self {
        Self::with_tracker(config.tracker(dir_mode), config)
    }

    pub fn with_tracker(tracker: GestureTracker, config: RecorderConfig) -> Self {
        Self {
            config,
            tracker,
            draw_points: Vec::new(),
            next_time_ms: 0,
        }
    }

    pub fn tokens_string(&self) -> String {
        self.tracker.tokens_string()
    }

    pub fn points(&self) -> &[P] {
        &self.draw_points
    }

    pub fn normalized_stroke(&self) -> Vec<[i16; 2]> {
        normalize_stroke_points(&self.draw_points)
    }

    pub fn reset(&mut self) {
        self.tracker.reset();
        self.draw_points.clear();
        self.next_time_ms = 0;
    }

    pub fn set_dir_mode(&mut self, dir_mode: DirMode) {
        self.tracker = self.config.tracker(dir_mode);
        self.reset();
    }

    pub fn push_point(&mut self, pos: P) -> Option<char> {
        let [x, y] = pos.into();
        let step = 4.0;
        if let Some(last) = self.draw_points.last().copied() {
            let [last_x, last_y] = last.into();
            let dx = x - last_x;
            let dy = y - last_y;
            let distance = dx.hypot(dy);
            if distance > step {
                let steps = (distance / step).ceil() as usize;
                for i in 1..steps {
                    let t = i as f32 / steps as f32;
                    self.draw_points
                        .push(P::from([last_x + dx * t, last_y + dy * t]));
                }
            }
        }
        self.draw_points.push(pos);

        let time = self.next_time_ms;
        self.next_time_ms = self.next_time_ms.saturating_add(16);
        self.tracker.feed_point((x, y), time)
    }
}

#[cfg(test)]
mod tests {
    use super::{DirMode, GestureRecorder, default_recorder_config};

    #[test]
    fn recorder_interpolates_and_normalizes_the_displayed_stroke() {
        let mut recorder: GestureRecorder =
            GestureRecorder::new(DirMode::Four, default_recorder_config());
        recorder.push_point([10.0, 30.0]);
        recorder.push_point([18.0, 30.0]);
        assert_eq!(
            recorder.points(),
            &[[10.0, 30.0], [14.0, 30.0], [18.0, 30.0]]
        );
        assert_eq!(
            recorder.normalized_stroke(),
            vec![[-32767, 0], [0, 0], [32767, 0]]
        );
        recorder.reset();
        assert!(recorder.points().is_empty());
        assert!(recorder.normalized_stroke().is_empty());
    }
}
