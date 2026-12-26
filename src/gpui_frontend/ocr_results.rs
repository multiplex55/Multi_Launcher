//! The transient result belongs to the same controller that admitted the capture.
//! A new generation gets a new Kit editor, including its undo history.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::component::{ActiveTheme as _, spinner::Spinner};
use multi_launcher::{
    activity::ActivityCenter,
    mkmacro::{OcrBackend, ScreenCaptureBackend},
    ocr::{
        OcrGeneration, OcrJob, OcrJobEvent, OcrJobEventKind, OcrPresentation,
        OcrSelectionController, error_guidance,
    },
};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::OcrResults;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 560.,
    height: 360.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 220.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};

#[derive(Default)]
pub(super) struct OcrResults {
    pub(super) controller: OcrSelectionController,
    job: Option<(OcrGeneration, OcrJob)>,
    pane: Option<Pane>,
}

struct Pane {
    generation: OcrGeneration,
    focus: FocusHandle,
    resize: FocusHandle,
    editor: Option<Editor>,
    feedback: Option<Result<&'static str, String>>,
}

struct Editor {
    field: Entity<TextareaState>,
    _subscription: Subscription,
}

fn mount_for(generation: OcrGeneration) -> MountIdentity {
    MountIdentity {
        generation: generation.get(),
        session_epoch: generation.get(),
    }
}

impl OcrResults {
    /// Only the exact selection's confirmation can be consumed, once. The
    /// stock worker captures, acknowledges capture, and recognizes off-thread.
    pub(super) fn start_capture(
        &mut self,
        generation: OcrGeneration,
        activity: ActivityCenter,
        desktop: Arc<dyn ScreenCaptureBackend>,
        recognizer: Arc<dyn OcrBackend>,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        if self.job.is_some() || self.controller.confirmed().map(|(id, _)| id) != Some(generation) {
            return false;
        }
        let Some((generation, rect)) = self.controller.take_capture() else {
            return false;
        };
        match OcrJob::start_with_activity(activity, generation, rect, desktop, recognizer, wake) {
            Ok(job) => self.job = Some((generation, job)),
            Err(error) => self.controller.worker_event(OcrJobEvent {
                generation,
                kind: OcrJobEventKind::Finished(Err(error)),
            }),
        }
        true
    }

    pub(super) fn drain_job(&mut self, generation: OcrGeneration) {
        let Some((_, job)) = self.job.as_mut().filter(|(id, _)| *id == generation) else {
            return;
        };
        while let Some(event) = job.poll() {
            let finished = matches!(event.kind, OcrJobEventKind::Finished(_));
            self.controller.worker_event(event);
            if finished {
                self.job = None;
                break;
            }
        }
    }

    pub(super) fn has_job(&self) -> bool {
        self.job.is_some()
    }

    /// Closing removes the presentation immediately. Retain the worker until
    /// its terminal acknowledgement so restart cannot race native cleanup.
    pub(super) fn cancel(&mut self) -> Option<u64> {
        if let Some((_, job)) = &self.job {
            job.cancel();
        }
        self.controller.cancel()
    }

    pub(super) fn mount(&self) -> Option<MountIdentity> {
        let generation = self.pane.as_ref()?.generation;
        (self.controller.presented_generation() == Some(generation)).then(|| mount_for(generation))
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.pane.as_ref().is_some_and(|pane| {
            pane.focus.contains_focused(window, cx) || pane.resize.is_focused(window)
        })
    }

    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        self.pane
            .as_ref()
            .is_some_and(|pane| pane.resize.is_focused(window))
    }

    pub(super) fn focus(&self, kind: PointerKind, window: &mut Window, cx: &mut App) {
        let Some(pane) = &self.pane else { return };
        match kind {
            PointerKind::Resize => pane.resize.focus(window, cx),
            PointerKind::Move if !self.owns_focus(window, cx) => {
                if let Some(editor) = &pane.editor {
                    editor.field.focus_handle(cx).focus(window, cx);
                } else {
                    pane.focus.focus(window, cx);
                }
            }
            PointerKind::Move => {}
        }
    }
}

fn edit_result(controller: &mut OcrSelectionController, generation: OcrGeneration, text: String) {
    if controller.presented_generation() == Some(generation)
        && let Some(OcrPresentation::Result(current)) = controller.presentation_mut()
    {
        *current = text;
    }
}

fn copy_result(
    presentation: Option<&OcrPresentation>,
    clipboard: &dyn ClipboardBackend,
) -> Option<Result<&'static str, String>> {
    let Some(OcrPresentation::Result(text)) = presentation else { return None };
    if text.trim().is_empty() {
        return None;
    }
    Some(clipboard.write_text(text)
        .map(|()| "Copied to clipboard")
        .map_err(|error| format!("Could not copy text: {error}")))
}

impl RootWindow {
    /// Called by the native owner only after restoration and source revalidation.
    /// A progress update must never recreate a dismissed or replaced pane.
    pub(super) fn present_ocr_results(
        &mut self,
        generation: OcrGeneration,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mount = mount_for(generation);
        if self.restart_admission.is_fenced()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || self.ocr_results.controller.presented_generation() != Some(generation)
        {
            return;
        }
        let opening = self.ocr_results.pane.is_none();
        if opening {
            self.ocr_results.pane = Some(Pane {
                generation,
                focus: cx.focus_handle(),
                resize: cx.focus_handle(),
                editor: None,
                feedback: None,
            });
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
        } else if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }

        let Some(pane) = self.ocr_results.pane.as_mut() else {
            return;
        };
        if pane.editor.is_none()
            && let Some(OcrPresentation::Result(text)) = self.ocr_results.controller.presentation()
        {
            let field = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(text.clone())
                    .soft_wrap(false)
                    .line_numbers(false)
            });
            let subscription = cx.subscribe_in(
                &field,
                window,
                move |root, field, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change)
                        || root.root_window.is_none_or(|host| {
                            host.window_id() != window.window_handle().window_id()
                        })
                        || !root.floating_workspace_mount_is_current(KEY, mount, cx)
                        || root
                            .ocr_results
                            .pane
                            .as_ref()
                            .and_then(|pane| pane.editor.as_ref())
                            .is_none_or(|editor| &editor.field != field)
                    {
                        return;
                    }
                    edit_result(
                        &mut root.ocr_results.controller,
                        generation,
                        field.read(cx).value().to_string(),
                    );
                    if let Some(pane) = root.ocr_results.pane.as_mut() {
                        pane.feedback = None;
                    }
                },
            );
            if !opening
                && pane.focus.is_focused(window)
                && window.is_window_active()
                && !window.has_active_dialog(cx)
                && !window.has_active_prompt()
                && self.floating_workspace.focused_window() == Some(KEY)
            {
                field.focus_handle(cx).focus(window, cx);
            }
            pane.editor = Some(Editor {
                field,
                _subscription: subscription,
            });
        }
        if opening {
            self.raise_floating_workspace_window(KEY, mount, window, cx);
        }
        cx.notify();
    }

    pub(super) fn retire_ocr_pane(&mut self, cx: &mut Context<Self>) {
        if self.ocr_results.pane.take().is_some() {
            self.floating_workspace.unmount(KEY);
            cx.notify();
        }
    }

    fn close_ocr_results(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        self.cancel_ocr_selection(cx);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    fn ocr_action_current(&self, mount: MountIdentity, window: &mut Window, cx: &mut App) -> bool {
        self.floating_workspace_mount_is_current(KEY, mount, cx)
            && self.ocr_results.mount() == Some(mount)
            && self.live_ocr_source(cx)
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && self.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
    }

    fn copy_ocr_results(&mut self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ocr_action_current(mount, window, cx) { return; }
        let Some(pane) = self.ocr_results.pane.as_mut() else { return };
        pane.feedback = copy_result(self.ocr_results.controller.presentation(), &ArboardClipboardBackend);
        cx.notify();
    }

    fn recapture_ocr_results(&mut self, mount: MountIdentity, window: &mut Window, cx: &mut Context<Self>) {
        if self.ocr_action_current(mount, window, cx) {
            self.recapture_ocr(window, cx);
        }
    }

    pub(super) fn handle_ocr_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(mount) = self.ocr_results.mount() else {
            return false;
        };
        if !self.ocr_results.owns_focus(window, cx)
            || !self.floating_workspace_mount_is_current(KEY, mount, cx)
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        window.prevent_default();
        if !held && !self.pane_escape_latched {
            self.pane_escape_latched = true;
            self.close_ocr_results(mount, window, cx);
        }
        true
    }
}

pub(super) fn render_frame(
    root: &RootWindow,
    cx: &Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount: root.ocr_results.mount()?,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let pane = root.ocr_results.pane.as_ref()?;
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;

    let title = div()
        .flex()
        .items_center()
        .flex_shrink_0()
        .h(px(36.))
        .px_2()
        .child(floating_workspace::pointer_region(
            div()
                .id("ocr-result-title")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .child(
                    Label::new("Screen Region OCR")
                        .id("ocr-result-title-label")
                        .text_size(px(metrics.heading_text_size)),
                ),
            movement,
            fitted,
            cx,
        ))
        .child(
            Button::new("ocr-title-close")
                .label("×")
                .accessibility_label("Close Screen Region OCR")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_ocr_results(mount, window, cx)
                })),
        );
    let content = match root.ocr_results.controller.presentation()? {
        OcrPresentation::Recognizing => div()
            .flex()
            .items_center()
            .gap_2()
            .child(Spinner::new().small())
            .child(Label::new("Recognizing text...").id("ocr-result-progress-label"))
            .into_any_element(),
        OcrPresentation::NoText => Label::new("No text was recognized in the selected region.")
            .id("ocr-result-empty-label")
            .whitespace_normal()
            .into_any_element(),
        OcrPresentation::Error(error) => div()
            .id("ocr-result-error")
            .overflow_y_scroll()
            .min_h(px(0.))
            .child(
                Label::new(error_guidance(error))
                    .id("ocr-result-error-label")
                    .whitespace_normal()
                    .text_color(cx.theme().danger),
            )
            .into_any_element(),
        OcrPresentation::Result(_) => Textarea::new(&pane.editor.as_ref()?.field)
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .aria_label("Recognized text")
            .into_any_element(),
    };
    let grip = div()
        .id("ocr-result-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Screen Region OCR")
        .track_focus(&pane.resize)
        .tab_index(0)
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").id("ocr-result-resize-label"));
    let body = div()
        .id("ocr-result-body")
        .role(Role::Group)
        .aria_label("Screen Region OCR")
        .key_context("OcrResultPane")
        .track_focus(&pane.focus)
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .p_2()
        .gap_1()
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if !window.default_prevented()
                && event.keystroke.key == "w"
                && event.keystroke.modifiers
                    == (Modifiers {
                        control: true,
                        ..Modifiers::default()
                    })
                && root.ocr_results.owns_focus(window, cx)
                && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            {
                window.prevent_default();
                cx.stop_propagation();
                if !event.is_held {
                    root.close_ocr_results(mount, window, cx);
                }
            }
        }))
        .child(
            div().flex().flex_shrink_0().gap_2()
            .when(matches!(root.ocr_results.controller.presentation(), Some(OcrPresentation::Result(_))), |row| row.child(
                Button::new("ocr-result-copy").label("Copy All").small()
                    .disabled(!matches!(root.ocr_results.controller.presentation(), Some(OcrPresentation::Result(text)) if !text.trim().is_empty()))
                    .on_click(cx.listener(move |root, _, window, cx| root.copy_ocr_results(mount, window, cx)))
            ))
            .child(Button::new("ocr-result-recapture").label("Re-capture").small()
                .on_click(cx.listener(move |root, _, window, cx| root.recapture_ocr_results(mount, window, cx))))
            .child(
                Button::new("ocr-result-close")
                    .label("Close")
                    .small()
                    .on_click(cx.listener(move |root, _, window, cx| {
                        root.close_ocr_results(mount, window, cx)
                    })),
            ),
        )
        .when_some(pane.feedback.as_ref(), |body, feedback| {
            let (message, error) = match feedback {
                Ok(message) => (*message, false),
                Err(message) => (message.as_str(), true),
            };
            let label = Label::new(message.to_owned()).id("ocr-result-feedback");
            body.child(if error { label.text_color(cx.theme().danger) } else { label })
        })
        .child(
            div()
                .flex()
                .flex_1()
                .min_h(px(0.))
                .min_w(px(0.))
                .child(content),
        )
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "ocr-result-frame".into(),
            "Screen Region OCR",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{
        ActivityCenter, OcrBackend, OcrGeneration, OcrJobEvent, OcrJobEventKind, OcrPresentation,
        OcrResults, ScreenCaptureBackend, copy_result, edit_result, error_guidance, mount_for,
    };
    use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
    use image::RgbaImage;
    use multi_launcher::{
        mkmacro::{
            DiagnosticKind, ExecResult, ExecutionDiagnostic, MkOcrLanguage, OcrDocument,
            OcrLanguageInfo, OcrLine, ScreenRect, SearchRegion,
        },
        ocr::{SelectionEffect, SelectionOutcome},
    };
    use std::{
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };

    fn confirm(results: &mut OcrResults, rect: ScreenRect) -> OcrGeneration {
        let controller = &mut results.controller;
        let now = Instant::now();
        let generation = controller.request(now).unwrap().unwrap();
        assert_eq!(
            controller.poll(now, true),
            Some(SelectionEffect::Park(generation))
        );
        controller.parking_applied(generation, Ok(()));
        assert_eq!(
            controller.poll(now, true),
            Some(SelectionEffect::Verify(generation))
        );
        assert!(controller.parking_verified(generation, Ok(true)));
        controller.selector_started(generation, Ok(17));
        controller.terminal(generation, 17, Ok(Some(rect)));
        generation
    }

    fn recognizing(results: &mut OcrResults) -> OcrGeneration {
        let rect = ScreenRect::new(-132, 20, 90, 45);
        let generation = confirm(results, rect);
        assert_eq!(results.controller.take_capture(), Some((generation, rect)));
        results.controller.worker_event(OcrJobEvent {
            generation,
            kind: OcrJobEventKind::Captured,
        });
        assert!(results.controller.presentation().is_none());
        assert_eq!(
            results.controller.restore_outcome(),
            Some(&SelectionOutcome::Continue)
        );
        results.controller.restored();
        assert!(matches!(
            results.controller.presentation(),
            Some(OcrPresentation::Recognizing)
        ));
        generation
    }

    fn finish(results: &mut OcrResults, generation: OcrGeneration, result: ExecResult<String>) {
        results.controller.worker_event(OcrJobEvent {
            generation,
            kind: OcrJobEventKind::Finished(result),
        });
    }

    #[derive(Default)]
    struct TestClipboard {
        writes: std::sync::Mutex<Vec<String>>,
        fail: bool,
    }

    impl ClipboardBackend for TestClipboard {
        fn read_text(&self) -> Result<String, ClipboardError> {
            panic!("copy must not read the clipboard")
        }

        fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
            if self.fail {
                return Err(ClipboardError::Busy("fixture".into()));
            }
            self.writes.lock().unwrap().push(text.to_owned());
            Ok(())
        }
    }

    #[test]
    fn copy_uses_exact_current_edit_and_reports_failure_without_mutating_it() {
        let mut results = OcrResults::default();
        let generation = recognizing(&mut results);
        finish(&mut results, generation, Ok("original".into()));
        let clipboard = TestClipboard::default();
        edit_result(&mut results.controller, generation, "  edited\ntext  ".into());
        assert_eq!(copy_result(results.controller.presentation(), &clipboard), Some(Ok("Copied to clipboard")));
        assert_eq!(*clipboard.writes.lock().unwrap(), ["  edited\ntext  "]);
        let failing = TestClipboard { fail: true, ..Default::default() };
        assert!(matches!(copy_result(results.controller.presentation(), &failing), Some(Err(message)) if message.starts_with("Could not copy text:")));
        edit_result(&mut results.controller, generation, " \n ".into());
        assert_eq!(copy_result(results.controller.presentation(), &clipboard), None);
        results.cancel();
        assert_eq!(copy_result(results.controller.presentation(), &clipboard), None);
        assert_eq!(clipboard.writes.lock().unwrap().len(), 1);
    }

    #[test]
    fn retired_worker_and_editor_cannot_replace_the_next_result() {
        let mut results = OcrResults::default();
        let previous = recognizing(&mut results);
        results.cancel();
        assert!(!results.controller.is_active());
        let current = recognizing(&mut results);
        assert_ne!(mount_for(previous), mount_for(current));
        finish(&mut results, previous, Ok("late".into()));
        assert!(matches!(
            results.controller.presentation(),
            Some(OcrPresentation::Recognizing)
        ));
        finish(&mut results, current, Ok("current".into()));
        edit_result(
            &mut results.controller,
            current,
            "  edited\nsecond line  ".into(),
        );
        edit_result(&mut results.controller, previous, "stale".into());
        finish(&mut results, current, Ok("duplicate".into()));
        assert!(matches!(results.controller.presentation(),
            Some(OcrPresentation::Result(text)) if text == "  edited\nsecond line  "));
        edit_result(&mut results.controller, current, String::new());
        assert!(
            matches!(results.controller.presentation(), Some(OcrPresentation::Result(text)) if text.is_empty())
        );
        results.cancel();
        assert!(results.controller.presentation().is_none());
    }

    #[test]
    fn empty_and_missing_language_states_reject_editor_changes() {
        let mut results = OcrResults::default();
        let empty = recognizing(&mut results);
        finish(&mut results, empty, Ok(" \n\t ".into()));
        edit_result(&mut results.controller, empty, "unexpected".into());
        assert!(matches!(
            results.controller.presentation(),
            Some(OcrPresentation::NoText)
        ));
        results.cancel();
        let failed = recognizing(&mut results);
        let error =
            ExecutionDiagnostic::new(DiagnosticKind::UnsupportedOperation, "unrelated wording")
                .context("operation", "resolve English OCR language");
        finish(&mut results, failed, Err(error));
        edit_result(&mut results.controller, failed, "unexpected".into());
        let Some(OcrPresentation::Error(error)) = results.controller.presentation() else {
            panic!("the original diagnostic should survive");
        };
        assert!(error_guidance(error).starts_with("No English OCR language is installed."));
    }

    struct OwnedFrame(RgbaImage);

    impl ScreenCaptureBackend for OwnedFrame {
        fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
            Ok(ScreenRect::new(
                -1000,
                -100,
                self.0.width(),
                self.0.height(),
            ))
        }

        fn region_bounds(&self, region: &SearchRegion) -> ExecResult<ScreenRect> {
            let SearchRegion::Rectangle { rect } = *region else {
                panic!("expected rectangle")
            };
            assert_eq!(rect, self.virtual_desktop()?);
            Ok(rect)
        }

        fn capture_rect(&self, rect: ScreenRect, _: &dyn Fn() -> bool) -> ExecResult<RgbaImage> {
            assert_eq!(rect, self.virtual_desktop()?);
            Ok(self.0.clone())
        }
    }

    struct LocalRecognizer;

    impl OcrBackend for LocalRecognizer {
        fn available_languages(&self) -> ExecResult<Vec<OcrLanguageInfo>> {
            Ok(vec![OcrLanguageInfo {
                tag: "en-US".into(),
                display_name: "English".into(),
            }])
        }
        fn max_image_dimension(&self) -> ExecResult<u32> {
            Ok(2048)
        }
        fn recognize(
            &self,
            image: &RgbaImage,
            language: &MkOcrLanguage,
            _: &dyn Fn() -> bool,
        ) -> ExecResult<OcrDocument> {
            assert_eq!(image.dimensions(), (100, 40));
            assert_eq!(language, &MkOcrLanguage::LanguageTag("en-US".into()));
            Ok(OcrDocument {
                lines: vec![OcrLine {
                    text: "worker witness".into(),
                    words: Vec::new(),
                }],
                ..OcrDocument::default()
            })
        }
    }

    fn run_owned_frame(image: RgbaImage, recognizer: Arc<dyn OcrBackend>) -> String {
        let mut results = OcrResults::default();
        let source = Arc::new(OwnedFrame(image));
        let id = confirm(&mut results, source.virtual_desktop().unwrap());
        let (send, recv) = mpsc::channel();
        let wake = Arc::new(move || {
            let _ = send.send(());
        });
        let activity = ActivityCenter::new();
        assert!(results.start_capture(
            id,
            activity.clone(),
            source.clone(),
            recognizer.clone(),
            wake.clone()
        ));
        assert!(!results.start_capture(id, activity, source, recognizer, wake));
        while results.job.is_some() {
            recv.recv_timeout(Duration::from_secs(20))
                .expect("OCR worker must wake its owner");
            results.drain_job(id);
            if let Some(outcome) = results.controller.restore_outcome() {
                assert_eq!(outcome, &SelectionOutcome::Continue);
                assert!(results.controller.presentation().is_none());
                results.controller.restored();
            }
        }
        match results.controller.presentation() {
            Some(OcrPresentation::Result(text)) => text.clone(),
            other => panic!("unexpected OCR presentation {other:?}"),
        }
    }

    #[test]
    fn cancelled_capture_keeps_its_worker_until_terminal_and_cannot_present() {
        let mut results = OcrResults::default();
        let source = Arc::new(OwnedFrame(RgbaImage::new(100, 40)));
        let generation = confirm(&mut results, source.virtual_desktop().unwrap());
        let (send, recv) = mpsc::channel();
        assert!(results.start_capture(
            generation,
            ActivityCenter::new(),
            source,
            Arc::new(LocalRecognizer),
            Arc::new(move || {
                let _ = send.send(());
            }),
        ));
        results.cancel();
        assert!(results.has_job());
        assert!(
            results
                .controller
                .request(Instant::now())
                .unwrap()
                .is_none()
        );
        while results.has_job() {
            recv.recv_timeout(Duration::from_secs(20))
                .expect("worker acknowledgement");
            results.drain_job(generation);
            if let Some(outcome) = results.controller.restore_outcome() {
                assert_eq!(outcome, &SelectionOutcome::Cancelled);
                results.controller.restored();
            }
            assert!(results.controller.presentation().is_none());
        }
        assert!(!results.controller.is_active());
    }

    #[test]
    fn one_shared_worker_recognizes_the_selected_frame_after_restoration() {
        assert_eq!(
            run_owned_frame(RgbaImage::new(100, 40), Arc::new(LocalRecognizer)),
            "worker witness"
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires Windows English OCR and an owned PARITY OCR WITNESS PNG"]
    fn windows_ocr_recognizes_owned_witness_png() {
        let path = std::env::var_os("MULTI_LAUNCHER_OCR_TEST_IMAGE")
            .expect("set the owned witness PNG path");
        let image = image::open(path).unwrap().into_rgba8();
        let text = run_owned_frame(
            image,
            Arc::new(multi_launcher::mkmacro::WindowsOcrBackend::new()),
        );
        assert_eq!(
            text.split_whitespace().collect::<Vec<_>>(),
            ["PARITY", "OCR", "WITNESS"]
        );
    }
}
