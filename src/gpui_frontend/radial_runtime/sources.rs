//! Read-only projections of the retained GPUI data owners for radial menus.
use super::*;
use multi_launcher::radial::dynamic::{DynamicCandidate, FrozenEntryKind, RuntimeTargetIdentity};
use multi_launcher::universal_actions::ResolvedActionTarget;
use std::thread::JoinHandle;

#[derive(Default)]
pub(super) struct Sources {
    _subscription: Option<super::super::dashboard::PinnedChoicesSubscription>,
    macro_worker: Option<JoinHandle<()>>,
}

impl Sources {
    pub(super) fn start(
        enabled: bool,
        dashboard: Arc<super::super::dashboard::Source>,
        macros: super::super::mkmacro::named::StoreSource,
        directory: &std::path::Path,
        wake: Sender<()>,
    ) -> Self {
        let subscription = enabled.then(|| dashboard.subscribe_pinned_choices());
        let macro_worker = enabled.then(|| {
            let directory = directory.to_path_buf();
            std::thread::spawn(move || {
                if let Err(error) = macros.open(directory) {
                    tracing::warn!(%error, "Radial macro catalog unavailable");
                }
                let _ = wake.send(());
            })
        });
        Self { _subscription: subscription, macro_worker }
    }

    pub(super) fn shutdown(&mut self) -> Result<(), String> {
        if let Some(worker) = self.macro_worker.take() {
            worker.join().map_err(|_| "Radial macro catalog initialization failed".to_owned())?;
        }
        self._subscription.take();
        Ok(())
    }
}

fn entry(target: ActionTarget, label: String, desc: &str, command: String) -> ResolvedActionTarget {
    ResolvedActionTarget {
        target,
        selected_action: Action { label, desc: desc.into(), action: command, args: None },
        custom_action_index: None,
    }
}

fn status(id: String, label: String, reason: &str) -> DynamicCandidate {
    DynamicCandidate {
        stable_id: id, label, action: None, runtime_action: None, runtime_identity: None,
        unavailable_reason: Some(reason.into()), history_query: None, kind: FrozenEntryKind::Manage,
    }
}

fn unavailable(source: &str, reason: &str) -> DynamicCandidate {
    let mut candidate = status(format!("{source}:unavailable"), format!("{source} unavailable"), reason);
    candidate.kind = FrozenEntryKind::Unavailable;
    candidate
}

fn clipboard_candidate(entry: &ResolvedActionTarget, index: usize, stamp: (u64, u64)) -> DynamicCandidate {
    let mut candidate = dynamic_candidate(entry);
    retain_runtime_binding(&mut candidate, entry);
    candidate.stable_id = format!("clipboard:{index}");
    candidate.runtime_identity = Some(RuntimeTargetIdentity::ClipboardSnapshot {
        epoch: stamp.0, catalog_version: stamp.1,
    });
    candidate
}

fn retain_runtime_binding(candidate: &mut DynamicCandidate, entry: &ResolvedActionTarget) {
    if candidate.runtime_action.is_none() {
        let action_id = candidate.action.take().map(|action| action.action_id)
            .unwrap_or(action_ids::RESULT_EXECUTE);
        candidate.runtime_action = Some((entry.target.clone(), entry.selected_action.clone(), action_id));
    }
}

fn snippet_requires_launcher(entry: &multi_launcher::plugins::snippets::SnippetEntry) -> bool {
    !matches!(multi_launcher::snippet_prompt::prepare(entry),
        Ok(multi_launcher::snippet_prompt::PreparedInvocation::Plain(_)))
}

fn window_candidate(entry: &ResolvedActionTarget, window: &multi_launcher::window_catalog::WindowDescriptor, generation: u64,
    native: Option<multi_launcher::window_catalog::WindowNativeIdentity>) -> DynamicCandidate {
    let mut candidate = dynamic_candidate(entry);
    if let Some(native) = native.filter(|native| native.hwnd == window.hwnd && native.pid == window.pid) {
        candidate.runtime_identity = Some(RuntimeTargetIdentity::WindowNativeSnapshot {
            target: multi_launcher::window_catalog::WindowTargetIdentity::from_descriptor(window),
            native, catalog_generation: generation,
        });
    } else {
        candidate.unavailable_reason = Some("The native window identity is unavailable".into());
    }
    candidate
}

impl RootWindow {
    pub(super) fn radial_identity_current(&mut self, binding: &FrozenBinding) -> bool {
        let FrozenBinding::Runtime { target, identity, selected_action, .. } = binding else { return true; };
        match (target, identity) {
            (_, Some(identity @ (RuntimeTargetIdentity::CalculatorScalar { .. } | RuntimeTargetIdentity::CalculatorHistory { .. }))) => {
                multi_launcher::commands::parse_action(selected_action).is_ok_and(|command|
                    super::super::calculator_search::radial_command_matches(identity, selected_action, &command))
            }
            (ActionTarget::Window { hwnd }, Some(RuntimeTargetIdentity::WindowNativeSnapshot { target, native, catalog_generation })) => {
                usize::try_from(*hwnd).is_ok_and(|hwnd| {
                    let owner = self.shared_window_catalog();
                    let catalog = owner.window_catalog();
                    hwnd == target.hwnd && multi_launcher::window_catalog::native_window_identity(hwnd) == Some(*native)
                        && catalog.generation() == *catalog_generation
                        && catalog.describe_current(hwnd).is_some_and(|window| target.matches(&window))
                        && catalog.generation() == *catalog_generation
                })
            }
            (ActionTarget::ClipboardEntry { index }, Some(RuntimeTargetIdentity::ClipboardSnapshot { epoch, catalog_version })) => {
                self.dashboard_source.radial_clipboard_rows().is_some_and(|(stamp, rows)| {
                    stamp == (*epoch, *catalog_version) && rows.get(*index) == Some(&selected_action.label)
                })
            }
            (ActionTarget::Snippet { alias }, Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version, requires_launcher })) => {
                self.snippets_membership_enabled() && self.search_catalog.providers.snippets_owner().is_some_and(|owner| {
                    let snapshot = owner.snapshot();
                    snapshot.healthy && snapshot.generation == *catalog_version
                        && super::super::snippets::exact_named_index(&snapshot.entries, &snapshot.entries, alias)
                            .is_some_and(|index| snippet_requires_launcher(&snapshot.entries[index]) == *requires_launcher)
                })
            }
            (ActionTarget::Note { slug }, Some(RuntimeTargetIdentity::Note { catalog_version })) => {
                multi_launcher::plugins::note::note_cache_snapshot_with_version().ok().is_some_and(|(version, notes)| {
                    version == *catalog_version && notes.iter().filter(|note| note.slug == *slug).count() == 1
                })
            }
            (ActionTarget::MkMacro { id }, Some(RuntimeTargetIdentity::MacroSnapshot { document })) => {
                self.mkmacro_search_enabled() && self.mkmacro_playback.lifetime.source.snapshot().is_some_and(|snapshot| {
                    document.matches(&snapshot) && snapshot.macros.iter().filter(|item| item.id == *id).count() == 1
                })
            }
            (ActionTarget::Window { .. } | ActionTarget::ClipboardEntry { .. } | ActionTarget::Snippet { .. }
                | ActionTarget::Todo { .. } | ActionTarget::Note { .. } | ActionTarget::MkMacro { .. }, _) => false,
            (_, identity) => identity.is_none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn snippet_modes_require_launcher_for_automatic_prompted_and_invalid_templates() {
        use multi_launcher::plugins::snippets::{SnippetEntry, SnippetFieldDefinition};
        let mut entry = SnippetEntry { alias: "ticket".into(), text: "literal".into(),
            hide_contents: false, prompt_for_fields: false, fields: vec![], tags: vec![] };
        assert!(!snippet_requires_launcher(&entry));
        entry.text = "{{sys.window_title}}".into();
        assert!(snippet_requires_launcher(&entry));
        entry.text = "{{name}}".into();
        entry.prompt_for_fields = true;
        entry.fields = vec![SnippetFieldDefinition::new("name")];
        assert!(snippet_requires_launcher(&entry));
        entry.text = "{{unfinished".into();
        assert!(snippet_requires_launcher(&entry));
    }

    #[::core::prelude::v1::test]
    fn clipboard_projection_keeps_index_and_version() {
        let item = entry(ActionTarget::ClipboardEntry { index: 2 }, "Text".into(), "Clipboard", "clipboard:copy:2".into());
        let candidate = clipboard_candidate(&item, 2, (11, 19));
        assert_eq!(candidate.stable_id, "clipboard:2");
        assert_eq!(candidate.runtime_identity, Some(RuntimeTargetIdentity::ClipboardSnapshot { epoch: 11, catalog_version: 19 }));
        assert!(candidate.runtime_action.is_some());
    }

    #[::core::prelude::v1::test]
    fn window_projection_keeps_process_identity_and_generation() {
        let window = multi_launcher::window_catalog::WindowDescriptor {
            hwnd: 42, pid: 7, title: "Editor".into(), executable: None,
            process_path: None, class_name: Some("EditorClass".into()),
        };
        let item = entry(ActionTarget::Window { hwnd: 42 }, window.title.clone(), "Windows", "window:switch:42".into());
        let native = multi_launcher::window_catalog::WindowNativeIdentity { hwnd: 42, pid: 7, tid: 8 };
        let candidate = window_candidate(&item, &window, 9, Some(native));
        assert_eq!(candidate.runtime_identity, Some(RuntimeTargetIdentity::WindowNativeSnapshot {
            target: multi_launcher::window_catalog::WindowTargetIdentity::from_descriptor(&window),
            native, catalog_generation: 9,
        }));
        assert!(window_candidate(&item, &window, 9, None).unavailable_reason.is_some());
    }

    #[::core::prelude::v1::test]
    fn status_rows_have_no_dispatch_binding() {
        let item = unavailable("Notes", "Catalog is unavailable");
        assert_eq!(item.kind, FrozenEntryKind::Unavailable);
        assert!(item.action.is_none() && item.runtime_action.is_none());
        assert_eq!(item.unavailable_reason.as_deref(), Some("Catalog is unavailable"));
    }
}

impl RootWindow {
    pub(super) fn project_radial_sources(
        &self,
        snapshots: &mut DynamicSnapshots,
        entries: &mut Vec<ResolvedActionTarget>,
        context: &ActionTargetResolverContext<'_>,
        windows: Option<&multi_launcher::window_catalog::WindowCatalog>,
    ) {
        let resolve = |action: &Action| ActionTargetResolver.resolve(action, context);
        let mut add = |entry: ResolvedActionTarget| {
            let candidate = dynamic_candidate(&entry);
            if !entries.iter().any(|existing| existing.target == entry.target && existing.selected_action == entry.selected_action) {
                entries.push(entry);
            }
            candidate
        };
        if let Some((_, favorites)) = self.dashboard_source.pinned_choice_favorites() {
            snapshots.favorites = favorites.iter().map(|favorite| {
                add(resolve(&Action { label: favorite.label.clone(), desc: "Fav".into(), action: favorite.action.clone(), args: favorite.args.clone() }))
            }).collect();
        } else {
            snapshots.favorites.push(unavailable("Favorites", "Favorites have not loaded"));
        }
        if let Some((stamp, rows)) = self.dashboard_source.radial_clipboard_rows() {
            snapshots.clipboard = rows.iter().enumerate().map(|(index, text)| {
                let item = entry(ActionTarget::ClipboardEntry { index }, text.clone(), "Clipboard", format!("clipboard:copy:{index}"));
                let candidate = clipboard_candidate(&item, index, stamp);
                add(item);
                candidate
            }).collect();
        } else {
            snapshots.clipboard.push(unavailable("Clipboard", "Clipboard history has not loaded"));
        }
        snapshots.recent = multi_launcher::history::with_history(|history| {
            history.iter().rev().take(32).map(|item| {
                let mut candidate = add(resolve(&item.action));
                candidate.history_query = Some(item.query.clone());
                candidate
            }).collect()
        }).unwrap_or_default();
        if !self.snippets_membership_enabled() {
            // A retained store remains available to other owners while its provider is disabled.
        } else if let Some(owner) = self.search_catalog.providers.snippets_owner() {
            let snapshot = owner.snapshot();
            if snapshot.healthy {
                snapshots.snippets = snapshot.entries.iter().map(|snippet| {
                    let item = entry(ActionTarget::Snippet { alias: snippet.alias.clone() }, snippet.alias.clone(), "Snippet", multi_launcher::plugins::snippets::snippet_run_action(&snippet.alias));
                    let mut candidate = add(item.clone());
                    retain_runtime_binding(&mut candidate, &item);
                    let requires_launcher = snippet_requires_launcher(snippet);
                    candidate.runtime_identity = Some(RuntimeTargetIdentity::SnippetSnapshot { catalog_version: snapshot.generation, requires_launcher });
                    candidate
                }).collect();
            } else {
                snapshots.snippets.push(unavailable("Snippets", "The snippet catalog is unavailable"));
            }
        } else {
            snapshots.snippets.push(unavailable("Snippets", "The snippet catalog has not loaded"));
        }
        if self.search_catalog.providers.notes_owner().lock().ok().is_some_and(|owner| owner.is_some())
            && let Ok((version, notes)) = multi_launcher::plugins::note::note_cache_snapshot_with_version()
        {
            snapshots.notes = notes.iter().map(|note| {
                let item = entry(ActionTarget::Note { slug: note.slug.clone() }, note.title.clone(), "Note", format!("note:open:{}", note.slug));
                let mut candidate = add(item.clone());
                retain_runtime_binding(&mut candidate, &item);
                candidate.runtime_identity = Some(RuntimeTargetIdentity::Note { catalog_version: version });
                candidate
            }).collect();
        } else {
            snapshots.notes.push(unavailable("Notes", "The note catalog has not loaded"));
        }
        if let Some(document) = self.mkmacro_playback.lifetime.source.snapshot().filter(|_| self.mkmacro_search_enabled()) {
            snapshots.macros = document.macros.iter().filter(|value| value.id != 0).map(|value| {
                let item = entry(ActionTarget::MkMacro { id: value.id }, value.name.clone(), "Mouse/keyboard macro", format!("mkmacro:run:{}", value.id));
                let mut candidate = add(item.clone());
                retain_runtime_binding(&mut candidate, &item);
                candidate.runtime_identity = Some(RuntimeTargetIdentity::MacroSnapshot {
                    document: multi_launcher::radial::dynamic::MacroDocumentSnapshot::new(document.clone()),
                });
                candidate
            }).collect();
        } else {
            snapshots.macros.push(unavailable("Macros", "The macro catalog has not loaded"));
        }
        if let Some(windows) = windows {
            let (rows, generation) = windows.snapshot_and_refresh_with_generation();
            snapshots.windows = rows.iter().map(|window| {
                let item = entry(ActionTarget::Window { hwnd: window.hwnd as isize }, window.title.clone(), "Windows", format!("window:switch:{}", window.hwnd));
                let candidate = window_candidate(&item, window, generation, multi_launcher::window_catalog::native_window_identity(window.hwnd));
                add(item);
                candidate
            }).collect();
            if generation == 0 {
                snapshots.windows.push(unavailable("Windows", "The window catalog is refreshing"));
            }
        }
        for (command, target) in [
            ("fav:dialog:", &mut snapshots.favorites), ("mkmacro:dialog", &mut snapshots.macros),
            ("note:dialog", &mut snapshots.notes), ("snippet:dialog", &mut snapshots.snippets),
            ("clipboard:dialog", &mut snapshots.clipboard),
        ] {
            if let Some(action) = self.search_catalog.commands.iter().find(|action| action.action == command) {
                let mut candidate = add(resolve(action));
                candidate.kind = FrozenEntryKind::Manage;
                target.push(candidate);
            }
        }
        snapshots.dashboard.extend(snapshots.notes.iter().chain(&snapshots.snippets).filter(|item| item.kind == FrozenEntryKind::Action).cloned());
        snapshots.dashboard.extend(snapshots.favorites.iter().filter(|item| item.kind == FrozenEntryKind::Action).cloned().map(|mut item| {
            item.stable_id = format!("dashboard:favorite:{}", item.stable_id);
            item
        }));
        snapshots.dashboard.extend(snapshots.clipboard.iter().filter(|item| item.kind == FrozenEntryKind::Action).cloned().map(|mut item| {
            item.stable_id = format!("dashboard:{}", item.stable_id);
            item
        }));
        if let Some(Ok(owner)) = self.todo_owner.lock().ok().and_then(|slot| slot.clone()) {
            snapshots.dashboard.extend(owner.snapshot().entries.iter().map(|todo| {
                status(format!("dashboard:todo:{}", todo.id), format!("Todo: {}", todo.text), "Open Dashboard or Todo View to edit this stable todo")
            }));
        }
        if let Some(Ok(owner)) = self.calendar_owner.lock().ok().and_then(|slot| slot.clone()) {
            snapshots.dashboard.extend(owner.snapshot().events.iter().map(|event| {
                status(format!("dashboard:calendar:{}", event.id), format!("Calendar: {}", event.title), "Open Dashboard or Calendar to act on this event")
            }));
        }
        let data = self.dashboard_source.radial_data_snapshot();
        if let Some(data) = &data {
            snapshots.dashboard.extend(data.gestures.db.gestures.iter().map(|gesture| {
                status(format!("dashboard:gesture:{}", gesture.tokens), format!("Gesture: {}", gesture.label), "Open Mouse Gesture Settings to edit this gesture")
            }));
            snapshots.dashboard.extend(data.processes.iter().map(|action| add(resolve(action))));
        }
        match data.as_ref().and_then(|data| data.system_status.as_ref()) {
            Some(value) => snapshots.dashboard.push(status("dashboard:system-status".into(),
                format!("System: CPU {:.0}% · memory {:.0}% · disk {:.0}%", value.cpu_percent, value.mem_percent, value.disk_percent), "System status is informational")),
            None => snapshots.dashboard.push(status("dashboard:system-status-unavailable".into(), "System status unavailable".into(), "Dashboard system status has not loaded")),
        }
        match data.as_ref().and_then(|data| data.recycle_bin.as_ref()) {
            Some(value) => snapshots.dashboard.push(status("dashboard:recycle-bin".into(), format!("Recycle Bin: {} item(s)", value.items), "Open Dashboard or Recycle Bin commands to manage these items")),
            None => snapshots.dashboard.push(status("dashboard:recycle-bin-unavailable".into(), "Recycle Bin status unavailable".into(), "Dashboard recycle-bin status has not loaded")),
        }
        if let Some(action) = self.search_catalog.commands.iter().find(|action| action.action == "dashboard:settings") {
            let mut candidate = add(resolve(action));
            candidate.kind = FrozenEntryKind::Manage;
            snapshots.dashboard.push(candidate);
        }
    }
}
