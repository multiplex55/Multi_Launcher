//! Checked external-editor actions for the selected Notes result.

use super::*;
use multi_launcher::plugins::note::{self, Note, NoteExternalOpen};
use multi_launcher::universal_actions::{
    ActionSafety, ActionTarget, NoteExternalEditor, UniversalAction, action_ids,
};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) struct Target {
    slug: String,
    editor: NoteExternalEditor,
}

impl Target {
    fn open_choice(&self) -> NoteExternalOpen {
        match self.editor {
            NoteExternalEditor::Notepad => NoteExternalOpen::Notepad,
            NoteExternalEditor::Neovim => NoteExternalOpen::Wezterm,
        }
    }
}

fn target_for(item: &UniversalAction, action: &Action) -> Option<Target> {
    use multi_launcher::commands::NoteCommand;

    if !item.is_available()
        || !item
            .effective_presentation(ActionSurface::ContextMenu)
            .visible
        || item.safety != ActionSafety::Normal
        || action.desc != "Note"
        || action.args.is_some()
    {
        return None;
    }
    let (
        ActionTarget::Note { slug: target },
        UniversalActionOperation::UiIntent(UniversalUiIntent::OpenNoteExternal { slug, editor }),
        Command::Note(NoteCommand::Open { slug: source }),
    ) = (&item.target, &item.operation, parse_action(action).ok()?)
    else {
        return None;
    };
    let id = match editor {
        NoteExternalEditor::Notepad => action_ids::NOTE_OPEN_NOTEPAD,
        NoteExternalEditor::Neovim => action_ids::NOTE_OPEN_NEOVIM,
    };
    (item.id == id && !slug.is_empty() && slug == target && slug == &source).then(|| Target {
        slug: slug.clone(),
        editor: *editor,
    })
}

/// Recheck the exact file before calling the platform launcher. The injected
/// reader and launcher also let tests exercise the effect boundary safely.
fn same_source(live: &Note, expected: &Note) -> bool {
    live.slug == expected.slug && live.path == expected.path && live.content == expected.content
}

fn launch_if_current(
    target: &Target,
    expected: &Note,
    current: impl Fn() -> bool,
    read: impl FnOnce(&Note, &dyn Fn() -> bool) -> anyhow::Result<Option<Note>>,
    launch: impl FnOnce(&Path, NoteExternalOpen) -> std::io::Result<()>,
) -> anyhow::Result<bool> {
    if target.slug != expected.slug || expected.path.as_os_str().is_empty() || !current() {
        return Ok(false);
    }
    let Some(live) = read(expected, &current)? else {
        return Ok(false);
    };
    if !same_source(&live, expected) || !current() {
        return Ok(false);
    }
    launch(&expected.path, target.open_choice())?;
    Ok(true)
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn context_note_external_choice(
        &self,
        item: &UniversalAction,
        receipt: &ContextFavoriteReceipt,
        cx: &App,
    ) -> Option<Choice> {
        let target = target_for(item, &receipt.result.action)?;
        self.context_note_current(receipt, &target.slug, cx)
            .then_some(Choice::OpenNoteExternal(target))
    }

    pub(in crate::gpui_frontend) fn open_context_note_external(
        &mut self,
        receipt: ContextFavoriteReceipt,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.context_favorite_is_live(&receipt, window, cx)
            || !self.context_note_current(&receipt, &target.slug, cx)
            || self.restart_admission.is_fenced()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let (Some(native), Some(focus)) = (self.native_window, window.focused(cx)) else {
            return;
        };
        if checked_native_window(window) != Ok(Some(native))
            || current_foreground_identity() != Some(native.identity)
        {
            return;
        }
        let expected = match &receipt.result.origin {
            LauncherResultOrigin::Note { note, .. }
            | LauncherResultOrigin::OmniNote { note, .. } => note.clone(),
            LauncherResultOrigin::LinkNote(link) => link.note.clone(),
            _ => return,
        };
        let version = match &receipt.result.origin {
            LauncherResultOrigin::Note { version, .. }
            | LauncherResultOrigin::OmniNote { version, .. } => *version,
            LauncherResultOrigin::LinkNote(link) => link.version,
            _ => return,
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let revision = receipt.visibility_revision;
        let serial = receipt.serial;
        let context_epoch = self.context_favorite_epoch.clone();
        let epoch = self.note_open_epoch.clone();
        let attempt = epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let lease = Arc::new(AtomicBool::new(true));
        let blurred = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| {
            blurred.store(false, Ordering::Release);
        });
        let inactive = lease.clone();
        let activation_guard = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        });
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let current = Arc::new(move || {
            lease.load(Ordering::Acquire)
                && context_epoch.load(Ordering::Acquire) == serial
                && epoch.load(Ordering::Acquire) == attempt
                && note::note_version() == version
                && !admission.is_fenced()
                && json_utility::native_host_current(&visibility, revision, Some(native), false)
                && current_foreground_identity() == Some(native.identity)
        });
        let read_current = current.clone();
        let read_expected = expected.clone();
        let task = cx.background_executor().spawn(async move {
            let result =
                note::read_note_exact_if(&read_expected.slug, Some(&read_expected.path), || {
                    read_current()
                });
            (permit, result)
        });
        cx.spawn_in(window, async move |root, cx| {
            let _guards = (focus_guard, activation_guard);
            let (permit, result) = task.await;
            let approved = root
                .update_in(cx, |root, window, cx| {
                    if root.context_favorite_serial != receipt.serial
                        || !root.context_favorite_is_live(&receipt, window, cx)
                        || !root.context_note_current(&receipt, &target.slug, cx)
                        || root.native_window != Some(native)
                        || !focus.is_focused(window)
                        || !window.is_window_active()
                        || window.has_active_dialog(cx)
                        || window.has_active_prompt()
                        || checked_native_window(window) != Ok(Some(native))
                        || !current()
                        || !root.external_owner_is_current(Some(&focus), window, cx)
                    {
                        return false;
                    }
                    match result {
                        Ok(Some(live)) if same_source(&live, &expected) => true,
                        Ok(_) => {
                            root.launcher_search_error =
                                Some("That note changed or is unavailable. Try again.".into());
                            cx.notify();
                            false
                        }
                        Err(error) => {
                            root.launcher_search_error =
                                Some(format!("Could not open note: {error:#}"));
                            cx.notify();
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !approved {
                return;
            }
            let report_current = current.clone();
            let report_slug = target.slug.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let _permit = permit;
                    launch_if_current(
                        &target,
                        &expected,
                        || current(),
                        |note, current| {
                            note::read_note_exact_if(&note.slug, Some(&note.path), current)
                        },
                        note::spawn_external,
                    )
                })
                .await;
            let message = match result {
                Ok(true) => return,
                Ok(false) => "That note changed or is unavailable. Try again.".into(),
                Err(error) => format!("Could not open note: {error:#}"),
            };
            let _ = root.update_in(cx, |root, window, cx| {
                if report_current()
                    && root.context_favorite_serial == receipt.serial
                    && root.context_favorite_is_live(&receipt, window, cx)
                    && root.context_note_current(&receipt, &report_slug, cx)
                    && focus.is_focused(window)
                    && !window.has_active_dialog(cx)
                    && !window.has_active_prompt()
                    && root.external_owner_is_current(Some(&focus), window, cx)
                {
                    root.launcher_search_error = Some(message);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::universal_actions::{
        ActionAvailability, ActionPresentationOverride, ActionTargetResolver,
        ActionTargetResolverContext, UniversalActionRegistry,
    };

    fn row() -> Action {
        Action {
            label: "Alpha".into(),
            desc: "Note".into(),
            action: "note:open:alpha".into(),
            args: None,
        }
    }

    fn note() -> Note {
        Note {
            title: "Alpha".into(),
            path: "notes/alpha.md".into(),
            content: "Draft".into(),
            tags: vec![],
            links: vec![],
            slug: "alpha".into(),
            alias: None,
            aliases: vec![],
            entity_refs: vec![],
        }
    }

    #[::core::prelude::v1::test]
    fn only_stock_visible_safe_external_note_operations_are_accepted() {
        let action = row();
        let aliases = std::collections::HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "fixture");
        let items = UniversalActionRegistry
            .resolve(&ActionTargetResolver.resolve(&action, &resolver), &context);
        for (id, editor, open) in [
            (
                action_ids::NOTE_OPEN_NOTEPAD,
                NoteExternalEditor::Notepad,
                NoteExternalOpen::Notepad,
            ),
            (
                action_ids::NOTE_OPEN_NEOVIM,
                NoteExternalEditor::Neovim,
                NoteExternalOpen::Wezterm,
            ),
        ] {
            let item = items.iter().find(|item| item.id == id).unwrap();
            let target = target_for(item, &action).unwrap();
            assert_eq!(
                target,
                Target {
                    slug: "alpha".into(),
                    editor
                }
            );
            assert_eq!(target.open_choice(), open);

            let mut changed = item.clone();
            changed.availability = ActionAvailability::Disabled {
                reason: "Unavailable".into(),
            };
            assert!(target_for(&changed, &action).is_none());
            changed = item.clone();
            changed.safety = ActionSafety::Destructive;
            assert!(target_for(&changed, &action).is_none());
            changed = item.clone();
            changed.presentation.surface_overrides.insert(
                ActionSurface::ContextMenu,
                ActionPresentationOverride {
                    visible: Some(false),
                    ..Default::default()
                },
            );
            assert!(target_for(&changed, &action).is_none());
            changed = item.clone();
            changed.target = ActionTarget::Note {
                slug: "other".into(),
            };
            assert!(target_for(&changed, &action).is_none());
            changed = item.clone();
            changed.id = if editor == NoteExternalEditor::Notepad {
                action_ids::NOTE_OPEN_NEOVIM
            } else {
                action_ids::NOTE_OPEN_NOTEPAD
            };
            assert!(target_for(&changed, &action).is_none());
            let mut other = action.clone();
            other.action = "note:open:other".into();
            assert!(target_for(item, &other).is_none());
            other = action.clone();
            other.args = Some("unexpected".into());
            assert!(target_for(item, &other).is_none());
        }
        for item in items.iter().filter(|item| {
            item.id != action_ids::NOTE_OPEN_NOTEPAD && item.id != action_ids::NOTE_OPEN_NEOVIM
        }) {
            assert!(target_for(item, &action).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn launch_requires_exact_live_note_and_current_authority() {
        let expected = note();
        let target = Target {
            slug: expected.slug.clone(),
            editor: NoteExternalEditor::Neovim,
        };
        let calls = std::cell::Cell::new(0);
        let launch = |path: &Path, editor| {
            calls.set(calls.get() + 1);
            assert_eq!(path, expected.path.as_path());
            assert_eq!(editor, NoteExternalOpen::Wezterm);
            Ok(())
        };
        assert!(
            launch_if_current(
                &target,
                &expected,
                || true,
                |note, _| Ok(Some(note.clone())),
                launch
            )
            .unwrap()
        );
        assert_eq!(calls.get(), 1);
        for change in 0..3 {
            let mut stale = expected.clone();
            match change {
                0 => stale.slug = "other".into(),
                1 => stale.path = "notes/other.md".into(),
                _ => stale.content = "Changed".into(),
            }
            assert!(
                !launch_if_current(&target, &expected, || true, |_, _| Ok(Some(stale)), launch)
                    .unwrap()
            );
        }
        let current = std::cell::Cell::new(true);
        assert!(
            !launch_if_current(
                &target,
                &expected,
                || current.get(),
                |note, _| {
                    current.set(false);
                    Ok(Some(note.clone()))
                },
                launch
            )
            .unwrap()
        );
        assert!(
            !launch_if_current(
                &target,
                &expected,
                || false,
                |_, _| panic!("stale read"),
                launch
            )
            .unwrap()
        );
        assert!(!launch_if_current(&target, &expected, || true, |_, _| Ok(None), launch).unwrap());
        assert_eq!(calls.get(), 1);
    }

    #[::core::prelude::v1::test]
    fn final_read_rejects_a_changed_or_missing_note_after_preflight() {
        let expected = note();
        let target = Target {
            slug: expected.slug.clone(),
            editor: NoteExternalEditor::Notepad,
        };
        assert!(same_source(&expected.clone(), &expected));
        let mut changed = expected.clone();
        changed.content.push_str(" updated");
        for final_read in [None, Some(changed)] {
            assert!(
                !launch_if_current(
                    &target,
                    &expected,
                    || true,
                    |_, _| Ok(final_read),
                    |_, _| panic!("stale note must not launch"),
                )
                .unwrap()
            );
        }
    }

    #[::core::prelude::v1::test]
    fn retiring_context_during_final_read_revokes_the_launch() {
        let expected = note();
        let target = Target {
            slug: expected.slug.clone(),
            editor: NoteExternalEditor::Notepad,
        };
        let epoch = AtomicU64::new(7);
        assert!(
            !launch_if_current(
                &target,
                &expected,
                || epoch.load(Ordering::Acquire) == 7,
                |note, _| {
                    epoch.store(8, Ordering::Release);
                    Ok(Some(note.clone()))
                },
                |_, _| panic!("retired context must not launch"),
            )
            .unwrap()
        );
    }
}
