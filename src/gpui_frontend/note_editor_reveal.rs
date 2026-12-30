//! Reuse a retained editor without replacing its draft or its return focus.
use super::*;
use note_editor_host::InheritedSource;

// A link may be resolved from a detached editor inside a root window update.
// The presenting parent still owns foreground in that case.
fn activation_source<T>(root: T, linked: Option<T>, parent: Option<T>) -> Option<T> {
    match (linked, parent) {
        (Some(_), Some(_)) => None,
        (Some(source), None) | (None, Some(source)) => Some(source),
        (None, None) => Some(root),
    }
}

fn link_current(
    source: &utility_mount::MountReceipt,
    signal: &AtomicU64,
    revision: u64,
    lease: &AtomicBool,
    before_activation: bool,
) -> bool {
    source.is_current()
        && signal.load(Ordering::Acquire) == revision
        && (!before_activation || lease.load(Ordering::Acquire))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusPolicy {
    Preserve,
    FillMissing,
    Content,
}

fn focus_policy(quick_notes: bool, todo: bool) -> FocusPolicy {
    if quick_notes {
        FocusPolicy::Preserve
    } else if todo {
        FocusPolicy::FillMissing
    } else {
        FocusPolicy::Content
    }
}

struct Origin {
    host: AnyWindowHandle,
    native: NativeWindow,
    link: Option<LinkedOpen>,
    parent: Option<NativeNoteParent>,
    _parent_focus: Option<Subscription>,
    gesture: Option<Arc<gesture_query::GestureNoteReceipt>>,
    root_focus: Option<FocusHandle>,
    revision: u64,
    command: u64,
}

impl Origin {
    fn current(
        &self,
        root: &RootWindow,
        foreground: ForegroundIdentity,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        let before = foreground == self.native.identity;
        if !checked_hash_popup_visible(self.native)
            || root.search_command_epoch != self.command
            || self.link.as_ref().is_some_and(|link| {
                !link_current(
                    &link.mount,
                    &link.signal,
                    link.revision,
                    &link.lease,
                    before,
                )
            })
        {
            return false;
        }
        if let Some(parent) = &self.parent {
            return root.native_note_parent_current(parent, cx, before)
                && (!before
                    || self
                        .host
                        .update(cx, |_, window, app| match parent {
                            NativeNoteParent::QuickNotes(receipt) => root
                                .quick_notes_native_note_open_current(
                                    receipt,
                                    Some(window),
                                    app,
                                    true,
                                    true,
                                ),
                            NativeNoteParent::TodoView { source, .. } => {
                                source.foreground_current(root, window, app)
                            }
                        })
                        .unwrap_or(false));
        }
        if let Some(source) = self.link.as_ref().and_then(|link| link.source) {
            if !root.inherited_note_host_current(source, cx) {
                return false;
            }
        } else if root.native_window != Some(self.native)
            || root
                .root_window
                .is_none_or(|window| window.window_id() != self.host.window_id())
            || !root
                .root_visibility
                .is_current_visible_revision(self.revision, self.native)
            || root.root_visibility.has_current_visibility_request()
        {
            return false;
        }
        let focus = self
            .link
            .as_ref()
            .map(|link| &link.focus)
            .or(self.root_focus.as_ref());
        self.host
            .update(cx, |_, window, app| {
                root.external_owner_is_current(focus, window, app)
                    && self.link.as_ref().is_none_or(|link| {
                        link.editor.upgrade().is_some_and(|editor| {
                            let source = editor.read(app);
                            if !source.open
                                || source.pending
                                || source.transition_pending
                                || source.decision.is_some()
                                || !link.mount.matches(&source.mount)
                                || source.host.window_id() != self.host.window_id()
                                || source.native != Some(self.native)
                            {
                                return false;
                            }
                            let body = source.body.clone();
                            body.update(app, |body, cx| {
                                body.marked_text_range(window, cx).is_none()
                            })
                        })
                    })
                    && self.gesture.as_ref().is_none_or(|gesture| {
                        if before {
                            gesture.presentation_current(root, window, app)
                        } else {
                            gesture.root_current(root, app)
                        }
                    })
            })
            .unwrap_or(false)
    }
}

impl RootWindow {
    pub(super) fn reveal_existing_note_editor(
        &mut self,
        editor: Entity<NoteEditor>,
        target: InheritedSource,
        root_native: NativeWindow,
        link: Option<LinkedOpen>,
        parent: Option<NativeNoteParent>,
        parent_focus: Option<Subscription>,
        gesture: Option<Arc<gesture_query::GestureNoteReceipt>>,
        witness: GestureNotePresentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) =
            self.note_native_hosts
                .current(target.key, target.host, target.host.window)
        else {
            return;
        };
        let target_window = host.window;
        let target_live = host.liveness.clone();
        let Some(initial) = checked_hash_popup_state(target.native) else {
            return;
        };
        if gesture.is_some() && initial != (true, false) {
            return;
        }
        if !witness.current(&editor, cx)
            || !self.inherited_note_host_current(target, cx)
            || witness.native != Some(target.native)
            || witness.host != target.host.window
        {
            return;
        }
        let inherited = link.as_ref().and_then(|link| link.source);
        let linked_endpoint = if let Some(source) = inherited {
            let Some(host) =
                self.note_native_hosts
                    .current(source.key, source.host, source.host.window)
            else {
                return;
            };
            Some((host.window, source.native))
        } else {
            None
        };
        let parent_endpoint = parent.as_ref().map(|source| match source {
            NativeNoteParent::QuickNotes(receipt) => (receipt.window, receipt.native),
            NativeNoteParent::TodoView { source, .. } => (source.host(), source.native()),
        });
        let Some((source_window, source_native)) = activation_source(
            (window.window_handle(), root_native),
            linked_endpoint,
            parent_endpoint,
        ) else {
            return;
        };
        if current_foreground_identity() != Some(source_native.identity)
            || source_native == target.native
        {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let revision = gesture.as_ref().map_or_else(
            || {
                self.root_visibility
                    .request_revision
                    .load(Ordering::Acquire)
            },
            |gesture| gesture.revision(),
        );
        let origin = Rc::new(Origin {
            host: source_window,
            native: source_native,
            link,
            parent,
            _parent_focus: parent_focus,
            gesture,
            root_focus: window.focused(cx),
            revision,
            command: self.search_command_epoch,
        });
        let admission = self.restart_admission.clone();
        let authority = self.quick_notes_host_authority.clone();
        let visibility = self.root_visibility.clone();
        let epoch = self.note_open_epoch.clone();
        let attempt = epoch.load(Ordering::Acquire);
        let version = note::note_version();
        let input = editor.read(cx).link_revision.clone();
        let input_revision = input.load(Ordering::Acquire);
        let editor = editor.downgrade();
        let mount = witness.mount.clone();
        let focus = focus_policy(
            matches!(&origin.parent, Some(NativeNoteParent::QuickNotes(_))),
            matches!(&origin.parent, Some(NativeNoteParent::TodoView { .. })),
        );
        cx.spawn(async move |root, cx| {
            if !NativeNoteParent::durable_current(origin.parent.as_ref(), &epoch, &admission, cx)
                .await
            {
                return;
            }
            let _ = root.update(cx, |root, cx| {
                if !open_attempt_current(&epoch, attempt)
                    || !root.inherited_note_host_current(target, cx)
                    || !origin.current(root, source_native.identity, cx)
                    || note::note_version() != version
                {
                    return;
                }
                let checked = origin.clone();
                let destination = editor.clone();
                let request = utility_host::ForegroundDelivery::start_unbound(
                    cx,
                    permit,
                    (source_window, source_native),
                    (target_window, target.native),
                    move |root, expected, cx| {
                        checked.current(root, expected, cx)
                            && root.inherited_note_host_current(target, cx)
                            && editor.upgrade().is_some_and(|editor| {
                                witness.current(&editor, cx)
                                    && editor.read(cx).floating_mount_identity()
                                        == target.host.mount
                                    && root
                                        .note_editors
                                        .editor_by_window_key(
                                            floating_workspace::FloatingWindowKey::NoteEditor(
                                                target.key,
                                            ),
                                            cx,
                                        )
                                        .is_some_and(|live| live.entity_id() == editor.entity_id())
                            })
                    },
                    move || {
                        let before = current_foreground_identity() == Some(source_native.identity);
                        target_live.load(Ordering::Acquire)
                            && mount.is_current()
                            && input.load(Ordering::Acquire) == input_revision
                            && open_attempt_current(&epoch, attempt)
                            && note::note_version() == version
                            && origin
                                .gesture
                                .as_ref()
                                .is_none_or(|gesture| gesture.worker_current(&visibility))
                            && origin.link.as_ref().is_none_or(|link| {
                                link_current(
                                    &link.mount,
                                    &link.signal,
                                    link.revision,
                                    &link.lease,
                                    before,
                                )
                            })
                            && (!before
                                || origin.parent.as_ref().is_none_or(|parent| {
                                    parent.activation_current(&authority, &epoch, &admission)
                                }))
                    },
                    move || {
                        checked_hash_popup_state(target.native) == Some(initial)
                            && (initial == (true, false)
                                || set_native_window_visible(target.native, true).is_ok())
                    },
                    move |window, app| {
                        destination
                            .update(app, |view, cx| {
                                if !view.host_current(window, cx)
                                    || view.host_receipt() != Some(target.host)
                                    || view.decision.is_some()
                                    || view.markdown_menu.is_some()
                                    || view.body.update(cx, |body, cx| {
                                        body.marked_text_range(window, cx).is_some()
                                    })
                                {
                                    return false;
                                }
                                match focus {
                                    FocusPolicy::Preserve => {}
                                    FocusPolicy::FillMissing
                                        if view.capture_focus(window, cx).is_some() => {}
                                    _ => view.focus_existing(None, window, cx),
                                }
                                true
                            })
                            .unwrap_or(false)
                    },
                    move |root, _, _| root.note_native_hosts.set_reveal(target, None),
                );
                root.note_native_hosts.set_reveal(target, Some(request));
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn an_existing_linked_editor_activates_from_the_other_popup_instead_of_root() {
        assert_eq!(
            activation_source("root", Some("Alpha"), None),
            Some("Alpha")
        );
        assert_eq!(
            activation_source("root", None, Some("Quick Notes")),
            Some("Quick Notes")
        );
        assert_eq!(
            activation_source("root", None, Some("View Todos")),
            Some("View Todos")
        );
        assert_eq!(activation_source("root", None, None), Some("root"));
        assert_eq!(
            activation_source("root", Some("Alpha"), Some("View Todos")),
            None
        );
    }

    #[::core::prelude::v1::test]
    fn linked_editor_requires_exact_input_revision_and_current_source_mount() {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let signal = AtomicU64::new(2);
        let lease = AtomicBool::new(true);
        assert!(link_current(&mount, &signal, 2, &lease, true));
        lease.store(false, Ordering::Release);
        assert!(!link_current(&mount, &signal, 2, &lease, true));
        assert!(link_current(&mount, &signal, 2, &lease, false));
        signal.store(3, Ordering::Release);
        assert!(!link_current(&mount, &signal, 2, &lease, false));
        owner.retire();
        assert!(!link_current(&mount, &signal, 3, &lease, false));
    }

    #[::core::prelude::v1::test]
    fn parent_reuse_keeps_target_focus_and_draft_ownership() {
        assert_eq!(focus_policy(true, false), FocusPolicy::Preserve);
        assert_eq!(focus_policy(false, true), FocusPolicy::FillMissing);
        assert_eq!(focus_policy(false, false), FocusPolicy::Content);
    }
}
