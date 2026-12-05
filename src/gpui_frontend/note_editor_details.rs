use super::*;
use crate::gpui_restart::EffectPermit;
use multi_launcher::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue};
use std::collections::VecDeque;

pub(super) struct Details {
    visible: bool,
    more_limit: usize,
    expanded: bool,
    revision: u64,
    visibility_revision: u64,
    tags: Option<Vec<String>>,
}

impl Details {
    pub(super) fn new(visible: bool, more_limit: usize) -> Self {
        Self {
            visible,
            more_limit,
            expanded: false,
            revision: 0,
            visibility_revision: 0,
            tags: None,
        }
    }

    pub(super) fn invalidate_tags(&mut self) {
        self.tags = None;
    }

    fn load_tags(&mut self, source: &str) {
        self.tags
            .get_or_insert_with(|| note::extract_editor_tags(source));
    }

    fn tag_visibility(&self, count: usize) -> (usize, Option<&'static str>) {
        if count <= self.more_limit {
            (count, None)
        } else if self.expanded {
            (count, Some("collapse"))
        } else {
            (self.more_limit, Some("... (more)"))
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct DetailsReceipt {
    revision: u64,
    source: u64,
    presentation: u64,
    window: WindowId,
}

pub(super) struct WriteOrigin {
    editor: WeakEntity<NoteEditor>,
    mount: utility_mount::MountReceipt,
    revision: u64,
    _permit: EffectPermit,
}

struct WriteRequest<T> {
    serial: u64,
    visible: bool,
    origin: T,
}

pub(super) struct WriteQueue<T> {
    serial: u64,
    active: Option<u64>,
    waiting: VecDeque<WriteRequest<T>>,
}

pub(super) type DetailsWrites = WriteQueue<WriteOrigin>;

impl<T> Default for WriteQueue<T> {
    fn default() -> Self {
        Self {
            serial: 0,
            active: None,
            waiting: VecDeque::new(),
        }
    }
}

impl<T> WriteQueue<T> {
    fn push(&mut self, visible: bool, origin: T) {
        self.serial = self.serial.wrapping_add(1);
        self.waiting.push_back(WriteRequest {
            serial: self.serial,
            visible,
            origin,
        });
    }

    fn can_start(&self) -> bool {
        self.active.is_none() && !self.waiting.is_empty()
    }

    fn start(&mut self) -> Option<WriteRequest<T>> {
        if self.active.is_some() {
            return None;
        }
        let request = self.waiting.pop_front()?;
        self.active = Some(request.serial);
        Some(request)
    }

    fn finish(&mut self, serial: u64) -> bool {
        if self.active != Some(serial) {
            return false;
        }
        self.active = None;
        true
    }
}

fn note_tag_query(tag: &str) -> String {
    format!("note list #{tag}")
}

fn tag_search_destination_current(
    expected: WindowId,
    actual: WindowId,
    native_valid: bool,
    available: bool,
) -> bool {
    expected == actual && native_valid && available
}

impl NoteEditor {
    fn details_receipt(&self) -> DetailsReceipt {
        DetailsReceipt {
            revision: self.details.revision,
            source: self.find.model.content_revision(),
            presentation: self.presentation_epoch,
            window: self.host.window_id(),
        }
    }

    fn details_action_current(
        &self,
        issued: DetailsReceipt,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        mount.is_current()
            && mount.matches(&self.mount)
            && issued == self.details_receipt()
            && !self.pending
            && self.decision.is_none()
            && self.markdown_menu.is_none()
            && self.current(window, cx)
    }

    pub(super) fn render_details_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let receipt = self.details_receipt();
        let mount = self.mount.clone();
        let label = if self.details.visible {
            "Hide Details"
        } else {
            "Show Details"
        };
        Button::new("note-details-toggle")
            .label(label)
            .disabled(self.pending || self.transition_pending || self.decision.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.details_action_current(receipt, &mount, window, cx) {
                    return;
                }
                let Some(permit) = view.admission.admit() else {
                    return;
                };
                view.details.visible = !view.details.visible;
                view.details.revision = view.details.revision.wrapping_add(1);
                view.details.visibility_revision = view.details.visibility_revision.wrapping_add(1);
                let visible = view.details.visible;
                let editor = cx.weak_entity();
                let origin = WriteOrigin {
                    editor,
                    mount: mount.clone(),
                    revision: view.details.visibility_revision,
                    _permit: permit,
                };
                let root = view.root.clone();
                window.defer(cx, move |_, app| {
                    let _ = root.update(app, |root, cx| {
                        root.note_editors.details_writes.push(visible, origin);
                        root.start_note_details_write(cx);
                    });
                });
                cx.notify();
            }))
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_details_tags(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.details.visible {
            return None;
        }
        self.details.load_tags(&self.preview_source);
        let tags = self.details.tags.as_ref()?;
        if tags.is_empty() {
            return None;
        }
        let receipt = self.details_receipt();
        let disabled = self.pending || self.transition_pending || self.decision.is_some();
        let (limit, more_label) = self.details.tag_visibility(tags.len());
        let mut strip = div()
            .id("note-details-tags")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Tags:"));
        for tag in tags.iter().take(limit) {
            let mount = self.mount.clone();
            let tag = tag.clone();
            strip = strip.child(
                Button::new(SharedString::from(format!("note-details-tag-{tag}")))
                    .label(format!("#{tag}"))
                    .small()
                    .link()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.tag_lookup_current(receipt, &mount, &tag, window, cx) {
                            return;
                        }
                        let editor = cx.weak_entity();
                        let mount = mount.clone();
                        let tag = tag.clone();
                        window.defer(cx, move |window, app| {
                            let root = editor
                                .update(app, |view, cx| {
                                    view.tag_lookup_current(receipt, &mount, &tag, window, cx)
                                        .then(|| view.root.clone())
                                })
                                .ok()
                                .flatten();
                            if let Some(root) = root {
                                dispatch_note_tag_query(root, tag, window, app);
                            }
                        });
                    })),
            );
        }
        if let Some(label) = more_label {
            let mount = self.mount.clone();
            strip = strip.child(
                Button::new("note-details-tags-more")
                    .label(label)
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.details.visible
                            || !view.details_action_current(receipt, &mount, window, cx)
                        {
                            return;
                        }
                        view.details.expanded = !view.details.expanded;
                        view.details.revision = view.details.revision.wrapping_add(1);
                        cx.notify();
                    })),
            );
        }
        Some(strip.into_any_element())
    }

    fn tag_lookup_current(
        &self,
        receipt: DetailsReceipt,
        mount: &utility_mount::MountReceipt,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.details.visible
            && self.details_action_current(receipt, mount, window, cx)
            && self.body.read(cx).value() == self.preview_source
            && self.details.tags.as_ref().is_some_and(|tags| {
                let (limit, _) = self.details.tag_visibility(tags.len());
                tags[..limit].iter().any(|candidate| candidate == tag)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Details, WriteQueue, note_tag_query, tag_search_destination_current};
    use crate::gpui_restart::{HashWork, RestartAdmission, RestartBlocker};
    use gpui_kit::WindowId;
    use multi_launcher::settings::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
        Settings,
    };
    use std::sync::Arc;

    #[test]
    fn note_details_tags_follow_current_draft_and_stock_threshold() {
        let mut details = Details::new(true, 2);
        details.load_tags("#Second #FIRST #first @indexonly\n```rust\n#hidden\n```\n#Third");
        assert_eq!(
            details.tags.as_deref().unwrap(),
            ["first", "second", "third"]
        );
        assert_eq!(details.tag_visibility(2), (2, None));
        assert_eq!(details.tag_visibility(3), (2, Some("... (more)")));
        details.expanded = true;
        assert_eq!(details.tag_visibility(3), (3, Some("collapse")));
        details.invalidate_tags();
        details.load_tags("#New");
        assert_eq!(details.tags.as_deref().unwrap(), ["new"]);
        assert_eq!(details.tag_visibility(1), (1, None));
        assert_eq!(
            Details::new(false, 0).tag_visibility(1),
            (0, Some("... (more)"))
        );
    }

    #[test]
    fn note_details_default_writes_settle_once_in_acceptance_order() {
        let mut queue = WriteQueue::default();
        queue.push(true, "first editor");
        queue.push(false, "second editor");
        let first = queue.start().unwrap();
        assert!(first.visible);
        assert_eq!(first.origin, "first editor");
        assert!(queue.start().is_none());
        assert!(!queue.finish(first.serial + 1));
        assert!(queue.finish(first.serial));
        let second = queue.start().unwrap();
        assert!(!second.visible);
        assert_eq!(second.origin, "second editor");
        assert!(!queue.finish(first.serial));
        assert!(queue.finish(second.serial));
        assert!(!queue.can_start());
    }

    #[test]
    fn note_details_queued_writes_hold_restart_admission_until_settlement() {
        let admission = Arc::new(RestartAdmission::default());
        let mut queue = WriteQueue::default();
        queue.push(true, admission.admit().unwrap());
        let first = queue.start().unwrap();
        queue.push(false, admission.admit().unwrap());

        assert!(admission.begin_confirmation());
        assert_eq!(
            admission.try_accept(HashWork::Idle),
            Err(RestartBlocker::PendingEffects(2))
        );
        assert!(queue.finish(first.serial));
        drop(first);
        assert_eq!(
            admission.try_accept(HashWork::Idle),
            Err(RestartBlocker::PendingEffects(1))
        );

        admission.fence();
        assert!(admission.admit().is_none());
        let second = queue.start().unwrap();
        assert!(!second.visible);
        assert!(queue.finish(second.serial));
        assert_eq!(admission.pending_effects(), 1);
        drop(second);
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn note_details_checked_default_updates_only_the_stock_visibility_leaf() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        std::fs::write(&path, br#"{"note_more_limit":3,"future":{"kept":true}}"#).unwrap();
        assert!(!Settings::read_current(&path).unwrap().note_show_details);
        for (visible, persisted) in [(true, true), (true, false), (false, true)] {
            let value = Value::Bool(visible);
            let change = Change {
                field: Field::NoteShowDetails,
                baseline: Value::Bool(!visible),
                desired: value.clone(),
            };
            let ack = Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
            assert_eq!(ack.values, [(Field::NoteShowDetails, value)]);
            assert_eq!(ack.persisted, persisted);
            let future = Settings::read_current(&path).unwrap();
            assert_eq!(future.note_show_details, visible);
            assert_eq!(future.note_more_limit, 3);
        }
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["future"]["kept"], true);
    }

    #[test]
    fn note_details_tag_search_uses_exact_query_and_current_root() {
        let root = WindowId::from(20);
        assert_eq!(note_tag_query("in_work"), "note list #in_work");
        assert!(tag_search_destination_current(root, root, true, true));
        assert!(!tag_search_destination_current(
            root,
            WindowId::from(21),
            true,
            true
        ));
        assert!(!tag_search_destination_current(root, root, false, true));
        assert!(!tag_search_destination_current(root, root, true, false));
    }
}

fn dispatch_note_tag_query(
    root: WeakEntity<RootWindow>,
    tag: String,
    source: &mut Window,
    cx: &mut App,
) {
    let Some(root) = root.upgrade() else {
        return;
    };
    let Some(destination) = root.read(cx).root_window else {
        return;
    };
    let apply = move |window: &mut Window, app: &mut App| {
        root.update(app, |root, cx| {
            if root.root_window != Some(destination)
                || !tag_search_destination_current(
                    destination.window_id(),
                    window.window_handle().window_id(),
                    root.native_window.is_some_and(native_window_is_valid),
                    root.gesture_query_destination_available(window, cx),
                )
            {
                return;
            }
            let Some(_permit) = root.restart_admission.admit() else {
                return;
            };
            root.set_launcher_query_and_local_focus(note_tag_query(&tag), true, window, cx);
            cx.notify();
        });
    };
    if destination.window_id() == source.window_handle().window_id() {
        apply(source, cx);
    } else {
        let _ = destination.update(cx, |_, window, app| apply(window, app));
    }
}

impl RootWindow {
    fn start_note_details_write(&mut self, cx: &mut Context<Self>) {
        while self.note_editors.details_writes.can_start() {
            let Some(request) = self.note_editors.details_writes.start() else {
                return;
            };
            let desired = ScopedSettingValue::Bool(request.visible);
            // A current value already equal to the desired value also receives
            // the checked transaction's idempotent acknowledgement.
            let change = ScopedSettingChange {
                field: ScopedSetting::NoteShowDetails,
                baseline: ScopedSettingValue::Bool(!request.visible),
                desired: desired.clone(),
            };
            let (receiver, _token) = match self
                .settings_save_workers
                .begin_scoped_preferences_save(self.settings_path.clone(), vec![change])
            {
                Ok(started) => started,
                Err(error) => {
                    self.finish_note_details_write(request, Err(error), cx);
                    continue;
                }
            };
            cx.spawn(async move |root, cx| {
                let result =
                    loop {
                        match receiver.try_recv() {
                            Ok(Ok(ack))
                                if ack.values
                                    == [(ScopedSetting::NoteShowDetails, desired.clone())] =>
                            {
                                break Ok(());
                            }
                            Ok(Ok(_)) => break Err(
                                "Settings acknowledgement did not match the requested visibility."
                                    .into(),
                            ),
                            Ok(Err(error)) => break Err(error.to_string()),
                            Err(TryRecvError::Disconnected) => {
                                break Err("Settings writer ended without a receipt.".into());
                            }
                            Err(TryRecvError::Empty) => {
                                cx.background_executor()
                                    .timer(Duration::from_millis(16))
                                    .await
                            }
                        }
                    };
                let _ = root.update(cx, |root, cx| {
                    root.finish_note_details_write(request, result, cx);
                    root.start_note_details_write(cx);
                });
            })
            .detach();
            return;
        }
    }

    fn finish_note_details_write(
        &mut self,
        request: WriteRequest<WriteOrigin>,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if !self.note_editors.details_writes.finish(request.serial) {
            return;
        }
        if let Err(error) = result {
            let origin = request.origin;
            let _ = origin.editor.update(cx, |view, cx| {
                if view.open
                    && origin.mount.matches(&view.mount)
                    && origin.mount.is_current()
                    && origin.revision == view.details.visibility_revision
                {
                    view.message = Some(format!(
                        "Failed to save note detail visibility setting: {error}"
                    ));
                    cx.notify();
                }
            });
        } else {
            self.search_catalog.note_show_details = request.visible;
            cx.notify();
        }
    }
}
