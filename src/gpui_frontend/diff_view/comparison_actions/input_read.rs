//! Protected, user-initiated text acquisition shared by Edit Inputs and
//! Compare Selection with Clipboard. Never import into a different draft.
use super::*;
use multi_launcher::{
    diff::model::{SourceLineSelection, validate_memory_text},
    platform::protected_clipboard::{ClipboardStamp, current_clipboard_stamp},
};

#[derive(Default)]
pub(in super::super) struct InputRead {
    active: Option<Arc<AtomicBool>>,
}

impl InputRead {
    pub(in super::super) fn pending(&self) -> bool {
        self.active.is_some()
    }

    pub(in super::super) fn retire(&mut self) {
        if let Some(active) = self.active.take() {
            active.store(false, Ordering::Release);
        }
    }

    fn owns(&self, token: &Arc<AtomicBool>) -> bool {
        self.active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, token))
    }
}

impl Drop for InputRead {
    fn drop(&mut self) {
        self.retire();
    }
}

pub(super) enum PasteMode {
    WholeSide,
    Selection,
}

struct PasteTarget {
    revision: u64,
    selection: Option<(Range<usize>, bool)>,
}

impl PasteTarget {
    fn current(&self, revision: u64, range: Range<usize>, reversed: bool) -> bool {
        self.revision == revision
            && self
                .selection
                .as_ref()
                .is_none_or(|(expected, direction)| *expected == range && *direction == reversed)
    }
}

fn validated_insertion(draft: &str, range: Range<usize>, text: &str) -> Result<String, String> {
    if draft.get(range.clone()).is_none() {
        return Err("The text selection changed. Paste again.".into());
    }
    let bytes = draft.len() - range.len() + text.len();
    if bytes > multi_launcher::diff::model::MEMORY_TEXT_MAX_BYTES {
        return Err("The pasted text would exceed 8 MiB on this side.".into());
    }
    let mut next = String::with_capacity(bytes);
    next.push_str(&draft[..range.start]);
    next.push_str(text);
    next.push_str(&draft[range.end..]);
    validate_memory_text(&next)?;
    Ok(next)
}

enum Intent {
    Paste {
        session: EntityId,
        index: usize,
        paste: PasteTarget,
    },
    Compare {
        origin: TextCompareOrigin,
        selection: SourceLineSelection,
        text: String,
    },
}

fn selection_text(
    model: &TextViewModel,
    origin: TextCompareOrigin,
    selection: SourceLineSelection,
) -> Result<String, String> {
    if model.origin != origin || model.source_line_selection != Some(selection) {
        return Err("The selected comparison changed. Select the lines again.".into());
    }
    let selected = model.selected_raw_source_text()?;
    validate_memory_text(&selected.text)?;
    Ok(selected.text)
}

fn checked_read(
    stamp: ClipboardStamp,
    current: impl Fn() -> bool,
    read: impl FnOnce() -> Result<(String, ClipboardStamp), ClipboardError>,
) -> Result<String, String> {
    if !current() {
        return Err("The clipboard request is no longer active.".into());
    }
    let (text, acquired) = read().map_err(|error| format!("Could not read clipboard: {error}"))?;
    if acquired != stamp || !current() {
        return Err("The clipboard changed. Try again.".into());
    }
    validate_memory_text(&text)?;
    Ok(text)
}

impl DiffView {
    pub(super) fn compare_selection_button(
        &self,
        target: TextNavigationTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mount = self.mount;
        let selection = self.comparisons[&target.id].model.source_line_selection;
        Button::new("diff-compare-selection-clipboard")
            .small()
            .tab_stop(true)
            .label("Compare Selection with Clipboard")
            .disabled(selection.is_none() || self.close_blocked(cx))
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.callback_current(mount, window, cx)
                    || view.close_blocked(cx)
                    || view.text_control_target() != Some(target)
                {
                    return;
                }
                let Some(selection) = selection else { return };
                let model = &view.comparisons[&target.id].model;
                let DomainView::TextCompare(state) = &view.workspace.current_view.view else {
                    return;
                };
                let origin = state.origin;
                match selection_text(model, origin, selection) {
                    Ok(text) => view.start_input_read(
                        target,
                        Intent::Compare {
                            origin,
                            selection,
                            text,
                        },
                        window,
                        cx,
                    ),
                    Err(error) => {
                        view.error = Some(error);
                        cx.notify();
                    }
                }
            }))
            .into_any_element()
    }

    pub(super) fn paste_edit_input(
        &mut self,
        mount: MountIdentity,
        session: EntityId,
        index: usize,
        mode: PasteMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.callback_current(mount, window, cx) || self.picker_pending() {
            return;
        }
        let Some(editor) = &self.edit_inputs else {
            return;
        };
        if editor.session() != session
            || editor.composing(cx)
            || self.memory_target() != Some(editor.target)
        {
            return;
        }
        let Some(&revision) = editor.revisions.get(index) else {
            return;
        };
        let selection = match mode {
            PasteMode::WholeSide => None,
            PasteMode::Selection => {
                let field = &editor.fields[index];
                if !field.focus_handle(cx).is_focused(window) {
                    return;
                }
                let field = field.read(cx);
                Some((field.selected_range(), field.is_selection_reversed()))
            }
        };
        self.start_input_read(
            editor.target,
            Intent::Paste {
                session,
                index,
                paste: PasteTarget {
                    revision,
                    selection,
                },
            },
            window,
            cx,
        );
    }

    fn input_error(&mut self, error: String) {
        if let Some(editor) = &mut self.edit_inputs {
            editor.error = Some(error);
        } else {
            self.error = Some(error);
        }
    }

    fn start_input_read(
        &mut self,
        target: TextNavigationTarget,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_pending()
            || self.running.get()
            || self.pending.is_some()
            || self.path_request.is_some()
            || folder::mutation_active()
        {
            return;
        }
        let (Some(root), Some(native)) = (self.root.upgrade(), self.native) else {
            return;
        };
        let root = root.read(cx);
        let owner = cx.entity_id();
        if !root
            .diff_view
            .as_ref()
            .is_some_and(|v| v.entity_id() == owner)
        {
            return;
        }
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = root.restart_admission.clone();
        let Some(permit) = admission.admit() else {
            return;
        };
        let Some(stamp) = current_clipboard_stamp() else {
            self.input_error("The clipboard sequence is unavailable.".into());
            cx.notify();
            return;
        };
        let focus = match &intent {
            Intent::Compare { .. } => self.focus.clone(),
            Intent::Paste { index, .. } => {
                let Some(editor) = &self.edit_inputs else {
                    return;
                };
                editor.fields[*index].focus_handle(cx)
            }
        };
        focus.focus(window, cx);
        let token = Arc::new(AtomicBool::new(true));
        self.input_read.active = Some(token.clone());
        let blur = token.clone();
        let activation = token.clone();
        let guards = (
            cx.on_blur(&focus, window, move |_, _, _| {
                blur.store(false, Ordering::Release)
            }),
            cx.observe_window_activation(window, move |_, window, _| {
                if !window.is_window_active() {
                    activation.store(false, Ordering::Release);
                }
            }),
        );
        let receipt = self.receipt.clone();
        let mount = self.mount;
        let host = window.window_handle();
        let popout = self.popout;
        let weak = cx.weak_entity();
        let worker = token.clone();
        let worker_admission = admission.clone();
        let current = move || {
            worker.load(Ordering::Acquire)
                && receipt.is_current()
                && !worker_admission.is_fenced()
                && json_utility::native_host_current(&visibility, revision, Some(native), popout)
                && current_foreground_identity() == Some(native.identity)
        };
        let task = cx.background_executor().spawn(async move {
            let result = checked_read(
                stamp,
                || current() && current_clipboard_stamp() == Some(stamp),
                || ArboardClipboardBackend.read_stamped(),
            );
            (result, current)
        });
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let _guards = guards;
            let (result, current) = task.await;
            let Some(view) = weak.upgrade() else { return };
            let updated = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if !view.input_read.owns(&token) {
                    return;
                }
                let valid = current()
                    && focus.is_focused(window)
                    && view.callback_current(mount, window, cx)
                    && view.root.upgrade().is_some_and(|root| {
                        let root = root.read(cx);
                        Arc::ptr_eq(&root.restart_admission, &admission)
                            && root
                                .diff_view
                                .as_ref()
                                .is_some_and(|v| v.entity_id() == owner)
                    });
                view.input_read.retire();
                cx.notify();
                if !valid {
                    return;
                }
                let result = result.and_then(|text| {
                    if current_clipboard_stamp() == Some(stamp) {
                        Ok(text)
                    } else {
                        Err("The clipboard changed. Try again.".into())
                    }
                });
                match intent {
                    Intent::Paste {
                        session,
                        index,
                        paste,
                    } => {
                        if view.memory_target() != Some(target) {
                            return;
                        }
                        let Some(editor) = view.edit_inputs.as_mut() else {
                            return;
                        };
                        let field = editor.fields[index].read(cx);
                        if editor.session() != session || editor.composing(cx)
                            || !paste.current(editor.revisions[index], field.selected_range(), field.is_selection_reversed())
                        {
                            return;
                        }
                        match result {
                            Ok(text) if paste.selection.is_some() && text.is_empty() => {}
                            Ok(text) => {
                                editor.error = None;
                                if let Some((range, _)) = paste.selection {
                                    let caret = range.start + text.len();
                                    match validated_insertion(&field.value(), range, &text) {
                                        Ok(next) => editor.fields[index].update(cx, |field, cx| {
                                            field.replace_all(next, window, cx);
                                            field.set_selected_range(caret..caret, cx);
                                        }),
                                        Err(error) => editor.error = Some(error),
                                    }
                                } else {
                                    editor.fields[index].update(cx, |field, cx| field.replace_all(text, window, cx));
                                }
                            }
                            Err(error) => editor.error = Some(error),
                        }
                    }
                    Intent::Compare { origin, selection, text } => {
                        if view.close_blocked(cx)
                            || view.text_control_target() != Some(target)
                            || !matches!(&view.workspace.current_view.view, DomainView::TextCompare(state)
                                if state.origin == origin)
                            || view.comparisons[&target.id].model.origin != origin
                            || view.comparisons[&target.id].model.source_line_selection
                                != Some(selection)
                        {
                            return;
                        }
                        match result {
                            Ok(right) => view.compare_memory_pair(text, right, cx),
                            Err(error) => view.error = Some(error),
                        }
                    }
                }
            });
            if updated.is_err() {
                let _ = weak.update(cx, |view, cx| {
                    if view.input_read.owns(&token) {
                        view.input_read.retire();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn keyboard_paste_rejects_a_moved_caret_changed_direction_or_edited_draft() {
        let target = PasteTarget {
            revision: 4,
            selection: Some((2..6, true)),
        };
        assert!(target.current(4, 2..6, true));
        assert!(!target.current(4, 6..6, false));
        assert!(!target.current(4, 2..6, false));
        assert!(!target.current(5, 2..6, true));
        let side = PasteTarget {
            revision: 4,
            selection: None,
        };
        assert!(side.current(4, 0..0, false));
        assert!(!side.current(5, 0..0, false));
    }

    #[::core::prelude::v1::test]
    fn keyboard_paste_replaces_only_the_utf8_range_and_checks_the_combined_limit() {
        assert_eq!(
            validated_insertion("αkeepβ", 2..6, "λ\r\n").unwrap(),
            "αλ\r\nβ"
        );
        assert_eq!(validated_insertion("αβ", 2..2, "x").unwrap(), "αxβ");
        assert!(validated_insertion("αβ", 1..2, "x").is_err());
        let lines = "\n".repeat(multi_launcher::diff::model::MEMORY_TEXT_MAX_LINES);
        assert!(validated_insertion(&lines, 0..0, "x\n").is_err());
    }

    #[::core::prelude::v1::test]
    fn selected_text_uses_exact_delimiters_and_rejects_changed_or_stale_selections() {
        let mut model =
            TextViewModel::new_memory("α\r\nβ\nend".into(), "other".into(), &Default::default())
                .unwrap();
        assert!(model.select_source_line(DiffSide::Left, 0, false));
        assert!(model.select_source_line(DiffSide::Left, 1, true));
        let selection = model.source_line_selection.unwrap();
        assert_eq!(
            selection_text(&model, TextCompareOrigin::Memory, selection).unwrap(),
            "α\r\nβ\n"
        );
        assert!(selection_text(&model, TextCompareOrigin::FileBacked, selection).is_err());
        assert!(model.select_source_line(DiffSide::Right, 0, false));
        assert!(selection_text(&model, model.origin, selection).is_err());
        let changed = model.source_line_selection.unwrap();
        model.right.replace_source("replacement".into()).unwrap();
        assert!(selection_text(&model, model.origin, changed).is_err());
    }

    #[::core::prelude::v1::test]
    fn import_requires_the_reviewed_clipboard_sequence_and_live_attempt() {
        let stamp = ClipboardStamp::from_sequence(6).unwrap();
        let newer = ClipboardStamp::from_sequence(7).unwrap();
        assert!(checked_read(stamp, || false, || panic!("cancelled before acquisition")).is_err());
        assert!(checked_read(stamp, || true, || Ok(("replacement".into(), newer))).is_err());
        let live = std::cell::Cell::new(true);
        assert!(checked_read(stamp, || live.replace(false), || Ok(("old".into(), stamp))).is_err());
        assert!(checked_read(stamp, || true, || Err(ClipboardError::ProtectedItem)).is_err());
        assert!(checked_read(stamp, || true, || Err(ClipboardError::NonText)).is_err());
    }

    #[::core::prelude::v1::test]
    fn clipboard_text_is_validated_as_a_whole_and_empty_text_is_allowed() {
        let stamp = ClipboardStamp::from_sequence(4).unwrap();
        let import = |text| checked_read(stamp, || true, || Ok((text, stamp)));
        assert_eq!(import(String::new()).unwrap(), "");
        assert_eq!(import("α\r\nβ\nγ".into()).unwrap(), "α\r\nβ\nγ");
        assert!(
            import("\n".repeat(multi_launcher::diff::model::MEMORY_TEXT_MAX_LINES + 1)).is_err()
        );
    }

    #[::core::prelude::v1::test]
    fn cancelling_a_draft_revokes_only_its_own_pending_read() {
        let old = Arc::new(AtomicBool::new(true));
        let mut state = InputRead {
            active: Some(old.clone()),
        };
        state.retire();
        let next = Arc::new(AtomicBool::new(true));
        state.active = Some(next.clone());
        assert!(!old.load(Ordering::Acquire) && !state.owns(&old));
        assert!(state.owns(&next) && state.pending());
        drop(state);
        assert!(!next.load(Ordering::Acquire));
    }
}
