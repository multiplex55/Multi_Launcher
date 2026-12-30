use super::*;
use multi_launcher::mouse_gestures::{
    db::GestureEntry,
    recorder::{GestureRecorder, STROKE_I16_SCALE, default_recorder_config},
};

// Bound both input events and the distance the shared recorder can interpolate.
const MAX_SAMPLES: usize = 512;
const MAX_DISTANCE: f32 = 8192.0;

pub(super) struct Recording {
    host: GestureHostReceipt,
    index: usize,
    row: GestureEntry,
    recorder: GestureRecorder,
    last: [f32; 2],
    samples: usize,
    distance: f32,
    _blur: Subscription,
    _activation: Subscription,
}

pub(super) struct RecordedStroke {
    index: usize,
    row: GestureEntry,
    tokens: String,
    stroke: Vec<[i16; 2]>,
}

impl Recording {
    fn push(&mut self, position: Point<Pixels>) -> bool {
        let next: [f32; 2] = [position.x.into(), position.y.into()];
        if next == self.last {
            return true;
        }
        let distance = (next[0] - self.last[0]).hypot(next[1] - self.last[1]);
        if !within_recording_budget(self.samples, self.distance + distance) {
            return false;
        }
        self.samples += 1;
        self.distance += distance;
        self.last = next;
        self.recorder.push_point(next);
        true
    }
}

fn within_recording_budget(samples: usize, distance: f32) -> bool {
    samples < MAX_SAMPLES && distance.is_finite() && distance <= MAX_DISTANCE
}

impl GestureEditor {
    fn recorder_available(
        &self,
        index: usize,
        row: &GestureEntry,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        !self.busy
            && self.pending_projection.is_none()
            && (self.host_popout || !self.collapsed)
            && !self.dirty(cx)
            && self.selected == Some(index)
            && self.selected_basis.as_ref() == Some(row)
            && self
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| self.owner.editor_snapshot_is_current(snapshot))
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
    }

    pub(super) fn cancel_recording(&mut self, cx: &mut Context<Self>) -> bool {
        if self.recording.take().is_none() {
            return false;
        }
        cx.notify();
        true
    }

    pub(super) fn check_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = &self.recording else {
            return false;
        };
        let valid = draft.host.owns_window(
            &self.mount,
            window.window_handle().window_id(),
            checked_native_window(window).ok().flatten(),
            self.transition_generation,
        ) && self.root.upgrade().is_some_and(|root| {
            root.read(cx)
                .root_visibility
                .request_revision
                .load(Ordering::Acquire)
                == draft.host.visibility_revision
        }) && self.focus.is_focused(window)
            && self.recorder_available(draft.index, &draft.row, window, cx);
        if !valid {
            self.cancel_recording(cx);
        }
        valid
    }

    fn begin_recording(
        &mut self,
        index: usize,
        row: &GestureEntry,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recording.is_some() || !self.recorder_available(index, row, window, cx) {
            return;
        }
        let (Some(root), Some(native)) = (self.root.upgrade(), self.host_native) else {
            return;
        };
        let revision = root
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        self.focus.focus(window, cx);
        let blur = cx.on_blur(&self.focus, window, |view, _, cx| {
            view.cancel_recording(cx);
        });
        let activation = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.cancel_recording(cx);
            }
        });
        let first = [position.x.into(), position.y.into()];
        let mut recorder = GestureRecorder::new(row.dir_mode, default_recorder_config());
        recorder.push_point(first);
        self.recording = Some(Recording {
            host: self.receipt_for(native, revision),
            index,
            row: row.clone(),
            recorder,
            last: first,
            samples: 1,
            distance: 0.0,
            _blur: blur,
            _activation: activation,
        });
        cx.notify();
    }

    fn sample_recording(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.check_recording(window, cx) {
            if self
                .recording
                .as_mut()
                .is_some_and(|draft| !draft.push(position))
            {
                self.cancel_recording(cx);
                self.status = Some("The recording was too long. Draw a shorter gesture.".into());
            }
            cx.notify();
        }
    }

    fn finish_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.check_recording(window, cx) {
            return;
        }
        let Some(draft) = self.recording.take() else {
            return;
        };
        let tokens = draft.recorder.tokens_string();
        let stroke = draft.recorder.normalized_stroke();
        if !tokens.is_empty() && stroke.len() >= 2 {
            self.recording_preview = Some(RecordedStroke {
                index: draft.index,
                row: draft.row,
                tokens,
                stroke,
            });
            self.use_recording(window, cx);
        }
        cx.notify();
    }

    fn use_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(preview) = &self.recording_preview else {
            return;
        };
        if self.recorder_available(preview.index, &preview.row, window, cx) {
            self.run(
                Some(GestureEdit::Recording {
                    index: preview.index,
                    expected: preview.row.clone(),
                    tokens: preview.tokens.clone(),
                    stroke: preview.stroke.clone(),
                }),
                window,
                cx,
            );
        }
    }

    // The Windows host retains pointer input during a drag. Listen on the
    // window so leaving the canvas never drops intermediate samples.
    pub(super) fn recorder_pointer_capture(&self, cx: &Context<Self>) -> impl IntoElement {
        let owner = cx.weak_entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let movement_owner = owner.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, app| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = movement_owner.update(app, |view, cx| {
                        if event.pressed_button == Some(MouseButton::Left) {
                            view.sample_recording(event.position, window, cx);
                        } else {
                            view.cancel_recording(cx);
                        }
                    });
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, app| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let _ = owner.update(app, |view, cx| {
                            view.sample_recording(event.position, window, cx);
                            view.finish_recording(window, cx);
                        });
                    }
                });
            },
        )
        .absolute()
        .size(px(0.0))
    }

    #[inline(never)]
    pub(super) fn render_recorder(
        &self,
        index: usize,
        row: &GestureEntry,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = appearance::current(cx).palette;
        let disabled = busy || self.dirty(cx);
        let preview = self
            .recording_preview
            .as_ref()
            .filter(|draft| draft.index == index && &draft.row == row);
        let tokens = self
            .recording
            .as_ref()
            .map(|draft| draft.recorder.tokens_string())
            .or_else(|| preview.map(|draft| draft.tokens.clone()))
            .unwrap_or_default();
        let points = self
            .recording
            .as_ref()
            .map(|draft| draft.recorder.points().to_vec())
            .unwrap_or_default();
        let preview_stroke = preview
            .map(|draft| draft.stroke.clone())
            .unwrap_or_default();
        let recorded_tokens = if tokens.is_empty() {
            "—"
        } else {
            tokens.as_str()
        };
        let press_row = row.clone();
        let clear_row = row.clone();
        let press_mount = self.mount.clone();
        let clear_mount = self.mount.clone();
        let saved = row.stroke.clone();
        let canvas = div()
            .id("gesture-recorder-canvas")
            .h(px(120.0))
            .w_full()
            .overflow_hidden()
            .border_1()
            .border_color(appearance::to_hsla(palette.control_border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    if press_mount.matches(&view.mount) {
                        view.begin_recording(index, &press_row, event.position, window, cx);
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let center = bounds.center();
                        let scale = (bounds.size.width.min(bounds.size.height) - px(24.0))
                            .max(px(0.0))
                            * 0.45;
                        let fit_point = |&[x, y]: &[i16; 2]| {
                            point(
                                center.x + scale * (f32::from(x) / STROKE_I16_SCALE),
                                center.y + scale * (f32::from(y) / STROKE_I16_SCALE),
                            )
                        };
                        paint_stroke(
                            saved.iter().map(fit_point),
                            appearance::to_hsla(palette.control_border),
                            window,
                        );
                        if points.is_empty() {
                            paint_stroke(
                                preview_stroke.iter().map(fit_point),
                                appearance::to_hsla(palette.accent),
                                window,
                            );
                        }
                        paint_stroke(
                            points.iter().map(|&[x, y]| point(px(x), px(y))),
                            appearance::to_hsla(palette.accent),
                            window,
                        );
                    },
                )
                .size_full(),
            );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Recorder"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(Label::new(format!("Recorded tokens: {recorded_tokens}")))
                    .child(
                        self.editor_jump_button(format!("record-use-{index}"), "Use Recording", Button::new("gesture-use-recording")
                            .label("Use Recording")
                            .disabled(disabled || preview.is_none() || self.recording.is_some())
                            .on_click(
                                cx.listener(|view, _, window, cx| view.use_recording(window, cx)),
                            ), !(disabled || preview.is_none() || self.recording.is_some()), cx),
                    )
                    .child(
                        self.editor_jump_button(format!("record-clear-{index}"), "Clear Recording", Button::new("gesture-clear-recording")
                            .label("Clear Recording")
                            .disabled(busy || (preview.is_none() && self.recording.is_none()))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.cancel_recording(cx);
                                view.recording_preview = None;
                                cx.notify();
                            })), !(busy || (preview.is_none() && self.recording.is_none())), cx),
                    )
                    .when(!row.stroke.is_empty(), |controls| {
                        controls.child(
                            self.editor_jump_button(format!("record-clear-saved-{index}"), "Clear Saved", Button::new("gesture-clear-saved")
                                .label("Clear Saved")
                                .disabled(disabled)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if clear_mount.matches(&view.mount)
                                        && view.recorder_available(index, &clear_row, window, cx)
                                    {
                                        view.run(
                                            Some(GestureEdit::ClearStroke {
                                                index,
                                                expected: clear_row.clone(),
                                            }),
                                            window,
                                            cx,
                                        );
                                    }
                                })), !disabled, cx),
                        )
                    }),
            )
            .child(canvas)
    }
}

fn paint_stroke(mut points: impl Iterator<Item = Point<Pixels>>, color: Hsla, window: &mut Window) {
    let (Some(start), Some(next)) = (points.next(), points.next()) else {
        return;
    };
    let mut path = PathBuilder::stroke(px(2.0));
    path.move_to(start);
    path.line_to(next);
    for point in points {
        path.line_to(point);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_DISTANCE, MAX_SAMPLES, within_recording_budget};

    #[test]
    fn gesture_recorder_bounds_samples_and_interpolated_distance() {
        assert!(within_recording_budget(MAX_SAMPLES - 1, MAX_DISTANCE));
        assert!(!within_recording_budget(MAX_SAMPLES, 1.0));
        assert!(!within_recording_budget(1, MAX_DISTANCE + 1.0));
        assert!(!within_recording_budget(1, f32::NAN));
    }
}
