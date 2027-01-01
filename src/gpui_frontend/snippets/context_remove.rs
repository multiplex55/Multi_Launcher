//! Checked removal of the snippet named by a launcher result.
use super::*;
use multi_launcher::universal_actions::{ActionSafety, ActionTarget, action_ids};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct ContextSnippetRemoveTarget {
    witness: NamedEditWitness,
}

impl PartialEq for ContextSnippetRemoveTarget {
    fn eq(&self, other: &Self) -> bool { self.witness.same(&other.witness) }
}
impl Eq for ContextSnippetRemoveTarget {}
impl std::fmt::Debug for ContextSnippetRemoveTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("ContextSnippetRemoveTarget") }
}

fn remove_operation(item: &multi_launcher::universal_actions::UniversalAction, action: &Action) -> Option<String> {
    if !item.is_available() || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.safety != ActionSafety::Destructive || action.args.is_some() || item.id != action_ids::SNIPPET_REMOVE
    { return None; }
    let (ActionTarget::Snippet { alias: target }, UniversalActionOperation::Command {
        command: Command::Storage(multi_launcher::commands::StorageCommand::SnippetRemove(alias)), original_action,
    }) = (&item.target, &item.operation) else { return None; };
    (!alias.is_empty() && alias == target && original_action == action
        && snippets::decode_snippet_run_action(&action.action).as_ref() == Some(alias)).then(|| alias.clone())
}

fn remove_unique(rows: &[SnippetEntry], alias: &str) -> Option<Vec<SnippetEntry>> {
    let index = exact_named_index(rows, rows, alias)?;
    let mut candidate = rows.to_vec();
    candidate.remove(index);
    Some(candidate)
}

fn capture_remove_key(key: &str, held: bool) -> bool {
    key == "escape" || (held && matches!(key, "enter" | "space"))
}

impl RootWindow {
    fn direct_snippet_remove_witness(&self, receipt: &ContextFavoriteReceipt, cx: &App) -> Option<NamedEditWitness> {
        let query = &receipt.invocation.history_query;
        if !self.snippets_membership_enabled() || self.plugin_membership_uncertain
            || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            || !receipt.matches(&self.launcher_results, self.query.read(cx).value().as_str(),
                self.root_visibility.request_revision.load(Ordering::Acquire))
            || !matches!(&receipt.result.origin, LauncherResultOrigin::Provider(name) if name == "snippets")
        { return None; }
        let (raw, effective, generation, snapshot) = self.snippets_search.published.as_ref()?;
        let owner = self.search_catalog.providers.snippets_owner()?;
        let action = &receipt.result.action;
        let Command::Storage(multi_launcher::commands::StorageCommand::SnippetRemove(alias)) = parse_action(action).ok()? else { return None; };
        if raw != query || *generation != receipt.generation
            || *effective != multi_launcher::common::query::split_action_filters(query).0
            || action.args.is_some() || action.desc != "Snippet" || action.label != format!("Remove snippet {alias}")
            || action.action != format!("snippet:remove:{alias}")
            || self.launcher_results.actions.iter().filter(|row| &row.action == action).count() != 1
            || !named_row_is_current(query, action, snapshot, Some(&owner), self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        { return None; }
        let index = exact_named_index(&snapshot.entries, &snapshot.entries, &alias)?;
        Some(NamedEditWitness { entry: snapshot.entries[index].clone(), snapshot: snapshot.clone(), owner })
    }

    pub(in crate::gpui_frontend) fn start_direct_snippet_remove(&mut self, generation: u64, row: usize,
        source: ActivationSource, origin: LauncherResultActivationOrigin, query: String, result: LauncherSearchResult,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !ordinary_result_activation_is_supported(origin, source)
            || !self.launcher_result_activation_is_live(origin, window, cx)
            || (source == ActivationSource::Enter && self.launcher_results.enter_target(&query) != Some((generation, row)))
        { return; }
        let previous_focus = window.focused(cx).filter(|focus| self.focus_handle.contains(focus, window));
        self.retire_context_favorite();
        let receipt = ContextFavoriteReceipt {
            serial: self.context_favorite_serial, generation, row,
            invocation: UniversalActionInvocationContext {
                history_query: query,
                root_policy: RootLauncherPolicy::PreserveOrdinaryState,
                ..UniversalActionInvocationContext::legacy(
                    if self.launcher_results.layout.grid { ActionSurface::LauncherGrid } else { ActionSurface::LauncherList }, source)
            },
            result, host: window.window_handle().window_id(), native: self.native_window,
            visibility_revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            previous_focus, initiating_focus: window.focused(cx), timer_watch: None,
        };
        let Some(witness) = self.direct_snippet_remove_witness(&receipt, cx) else { return; };
        let target = ContextSnippetRemoveTarget { witness };
        self.start_context_snippet_remove(receipt, target, window, cx);
    }

    pub(in crate::gpui_frontend) fn context_snippet_remove_choice(&self,
        item: &multi_launcher::universal_actions::UniversalAction, receipt: &ContextFavoriteReceipt, cx: &App,
    ) -> Option<context_authoring::Choice> {
        let alias = remove_operation(item, &receipt.result.action)?;
        let witness = self.context_snippet_witness(receipt, &alias, cx)?;
        Some(context_authoring::Choice::RemoveSnippet(ContextSnippetRemoveTarget { witness }))
    }

    fn context_snippet_remove_current(&self, receipt: &ContextFavoriteReceipt, target: &ContextSnippetRemoveTarget, cx: &App) -> bool {
        let current = if matches!(receipt.invocation.surface, ActionSurface::LauncherList | ActionSurface::LauncherGrid) {
            self.direct_snippet_remove_witness(receipt, cx)
        } else {
            self.context_snippet_witness(receipt, &target.witness.entry.alias, cx)
        };
        current.is_some_and(|current| target.witness.same(&current))
            && self.snippets_view.as_ref().is_none_or(|view| {
                let view = view.read(cx);
                !view.loading && !view.pending && !view.rehosting && !view.preview_pending && view.preview_child.is_none()
                    && view.edit.is_none() && view.removal.is_none() && view.pending_named.is_none()
                    && view.cold_origin.is_none() && view.gesture_open.is_none() && !view.cold_popout
            })
    }

    fn context_snippet_remove_review_current(&self, receipt: &ContextFavoriteReceipt,
        target: &ContextSnippetRemoveTarget, window: &Window, cx: &App,
    ) -> bool {
        self.context_favorite_serial == receipt.serial && self.native_window == receipt.native
            && self.root_window.is_some_and(|host| host.window_id() == receipt.host)
            && window.window_handle().window_id() == receipt.host && window.is_window_active()
            && !window.has_active_prompt() && !self.restart_admission.is_fenced()
            && self.root_visibility.visible.load(Ordering::Acquire) && self.root_visibility.active.load(Ordering::Acquire)
            && self.root_visibility.request_revision.load(Ordering::Acquire) == receipt.visibility_revision
            && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && !self.file_menu_open && !self.settings_menu_open && !self.help_menu_open && self.action_sheet.is_none()
            && !self.dashboard_body_owned(cx) && !self.pending_search_save.blocks_result(&receipt.result)
            && self.context_snippet_remove_current(receipt, target, cx)
    }

    pub(in crate::gpui_frontend) fn start_context_snippet_remove(&mut self, receipt: ContextFavoriteReceipt,
        target: ContextSnippetRemoveTarget, window: &mut Window, cx: &mut Context<Self>) {
        if !self.context_favorite_is_live(&receipt, window, cx) || window.has_active_dialog(cx)
            || !self.context_snippet_remove_review_current(&receipt, &target, window, cx) { return; }
        if !self.require_confirm_destructive {
            self.complete_context_snippet_remove(receipt, target, None, window, cx);
            return;
        }
        let cancel_focus = cx.focus_handle();
        let owner = cx.focus_handle();
        let first = Cell::new(true);
        let root = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let valid = root.upgrade().is_some_and(|root| root.read(cx).context_snippet_remove_review_current(&receipt, &target, window, cx));
            let cancel = root.clone();
            let escape = root.clone();
            let accept = root.clone();
            let close = root.clone();
            let close_serial = receipt.serial;
            let accepted_receipt = receipt.clone();
            let accepted_target = target.clone();
            let key_owner = owner.clone();
            let click_owner = owner.clone();
            let cancel_focus = cancel_focus.clone();
            dialog.title("Remove snippet?").keyboard(false).close_button(false).overlay_closable(false)
                .child(div().track_focus(&key_owner.clone())
                    .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                        if !key_owner.contains_focused(window, cx) || event.keystroke.modifiers != Modifiers::default() { return; }
                        let escape_key = event.keystroke.key == "escape";
                        if capture_remove_key(event.keystroke.key.as_str(), event.is_held) {
                            window.prevent_default();
                            cx.stop_propagation();
                            if escape_key && !event.is_held {
                                let _ = cancel.update(cx, |root, cx| {
                                    if root.context_favorite_serial == close_serial { root.retire_context_favorite(); }
                                    root.pane_escape_latched = true;
                                    window.close_dialog(cx);
                                    cx.notify();
                                });
                            }
                        }
                    })
                    .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                        let _ = escape.update(cx, |root, cx| {
                            if root.context_favorite_serial == close_serial { root.retire_context_favorite(); }
                            root.pane_escape_latched = true;
                            window.close_dialog(cx);
                            cx.stop_propagation();
                            cx.notify();
                        });
                    })
                    .flex().flex_col().gap_2()
                    .child(Label::new(if valid {
                        format!("Remove {}? This action cannot be undone.", target.witness.entry.alias)
                    } else {
                        "The snippet result changed. Cancel and search again.".into()
                    }))
                    .child(div().flex().gap_2()
                        .child(Button::new("context-snippet-remove-cancel").label("Cancel").track_focus(&cancel_focus)
                            .on_click(move |_, window, cx| {
                                let _ = close.update(cx, |root, cx| {
                                    if root.context_favorite_serial == close_serial { root.retire_context_favorite(); }
                                    window.close_dialog(cx);
                                    cx.notify();
                                });
                            }))
                        .child(Button::new("context-snippet-remove-confirm").label("Remove").disabled(!valid)
                            .on_click(move |_, window, cx| {
                                let _ = accept.update(cx, |root, cx| {
                                    if !click_owner.contains_focused(window, cx)
                                        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                                        || context_stack_has_primary(&window.context_stack(), "AlertDialog")
                                        || !root.context_snippet_remove_review_current(&accepted_receipt, &accepted_target, window, cx)
                                    { return; }
                                    let dialog_focus = window.focused(cx);
                                    window.close_dialog(cx);
                                    let weak = cx.entity().downgrade();
                                    let receipt = accepted_receipt.clone(); let target = accepted_target.clone();
                                    window.on_next_frame(move |window, app| {
                                        let _ = weak.update(app, |root, cx| root.complete_context_snippet_remove(receipt, target, dialog_focus, window, cx));
                                    });
                                });
                            }))))
        });
    }

    fn complete_context_snippet_remove(&mut self, receipt: ContextFavoriteReceipt, target: ContextSnippetRemoveTarget,
        dialog_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.context_snippet_remove_review_current(&receipt, &target, window, cx)
            || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
        let query_focus = self.query.focus_handle(cx);
        let focus = window.focused(cx);
        if focus.as_ref().is_some_and(|focus| Some(focus) != dialog_focus.as_ref()
            && Some(focus) != receipt.previous_focus.as_ref() && focus != &query_focus) { return; }
        query_focus.focus(window, cx);
        let root = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root.context_snippet_remove_review_current(&receipt, &target, window, cx)
                    && !window.has_active_dialog(cx) && !window.has_active_prompt() && root.query.focus_handle(cx).is_focused(window)
                    && root.context_favorite_is_live(&receipt, window, cx)
                { root.submit_context_snippet_remove(receipt, target, window, cx); }
            });
        });
    }

    fn submit_context_snippet_remove(&mut self, receipt: ContextFavoriteReceipt, target: ContextSnippetRemoveTarget,
        window: &mut Window, cx: &mut Context<Self>) {
        if !self.context_snippet_remove_current(&receipt, &target, cx) || !self.context_favorite_is_live(&receipt, window, cx) { return; }
        let Some(candidate) = remove_unique(&target.witness.snapshot.entries, &target.witness.entry.alias) else { return; };
        let Some(native) = receipt.native else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        if receipt.invocation.source == ActivationSource::Enter {
            self.snippets_search.pending_enter_remove = Arc::downgrade(&lease);
        }
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let epoch = self.context_favorite_epoch.clone();
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let membership = self.snippet_membership_guard();
        let owner = target.witness.owner.clone();
        let snapshot = target.witness.snapshot.clone();
        let serial = receipt.serial;
        let revision = receipt.visibility_revision;
        #[cfg(windows)]
        let path = self.app_data_root.path().join(snippets::SNIPPETS_FILE);
        #[cfg(not(windows))]
        let path = PathBuf::from(snippets::SNIPPETS_FILE);
        let task = cx.background_executor().spawn(async move {
            snippets::update_snapshot_checked(path, &snapshot.entries, candidate, None, || {
                lease.load(Ordering::Acquire) && epoch.load(Ordering::Acquire) == serial && !admission.is_fenced()
                    && membership() && owner.snapshot_is_current(&snapshot) && json_utility::native_host_current(&visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity)
            })
        });
        let root = cx.weak_entity();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let _focus_guard = focus_guard;
            let result = task.await;
            let _ = host.update(cx, |_, window, app| { let _ = root.update(app, |root, cx| {
                if root.root_window != Some(host) || root.native_window != Some(native) || !window.is_window_active()
                    || !focus.is_focused(window) || window.has_active_dialog(cx) || window.has_active_prompt() { return; }
                if !matches!(&result, Ok(snippets::CheckedSnapshotUpdate::Saved(_) | snippets::CheckedSnapshotUpdate::Unchanged(_)))
                    && (root.context_favorite_serial != serial || root.context_favorite_epoch.load(Ordering::Acquire) != serial
                        || !root.context_favorite_is_live(&receipt, window, cx)) { return; }
                match result {
                    Ok(snippets::CheckedSnapshotUpdate::Saved(_) | snippets::CheckedSnapshotUpdate::Unchanged(_)) => {}
                    Ok(_) => root.launcher_search_error = Some("Snippets changed before removal. Refresh and try again.".into()),
                    Err(_) => root.launcher_search_error = Some("Could not remove the snippet. Check the snippet store and try again.".into()),
                }
                cx.notify();
            }); });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::universal_actions::{ActionAvailability, ActionPresentationOverride, ActionResolutionContext,
        ActionTargetResolver, ActionTargetResolverContext, UniversalActionRegistry};

    #[::core::prelude::v1::test]
    fn snippet_selection_change_revokes_waiting_enter_removal() {
        let mut state = SearchState::default();
        let lease = Arc::new(AtomicBool::new(true));
        state.pending_enter_remove = Arc::downgrade(&lease);
        state.selection_changed();
        assert!(!lease.load(Ordering::Acquire));
        assert!(state.pending_enter_remove.upgrade().is_none());
    }

    #[::core::prelude::v1::test]
    fn context_snippet_remove_suppresses_held_confirmation_keys() {
        assert!(capture_remove_key("enter", true));
        assert!(capture_remove_key("space", true));
        assert!(!capture_remove_key("enter", false));
        assert!(!capture_remove_key("space", false));
        assert!(capture_remove_key("escape", false));
        assert!(capture_remove_key("escape", true));
        assert!(!capture_remove_key("tab", true));
    }

    #[::core::prelude::v1::test]
    fn context_snippet_remove_accepts_only_the_visible_destructive_stock_action() {
        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "cs alpha");
        let row = Action { label: "alpha".into(), desc: "Snippet".into(), action: "snippet:run:alpha".into(), args: None };
        let resolved = ActionTargetResolver.resolve(&row, &resolver);
        let items = UniversalActionRegistry.resolve(&resolved, &context);
        let item = items.iter().find(|item| item.id == action_ids::SNIPPET_REMOVE).unwrap();
        assert_eq!(remove_operation(item, &row).as_deref(), Some("alpha"));
        for other in items.iter().filter(|other| other.id != item.id) { assert!(remove_operation(other, &row).is_none()); }
        let mut changed = item.clone();
        changed.presentation.surface_overrides.insert(ActionSurface::ContextMenu,
            ActionPresentationOverride { visible: Some(false), ..Default::default() });
        assert!(remove_operation(&changed, &row).is_none());
        changed = item.clone(); changed.availability = ActionAvailability::Disabled { reason: "Unavailable".into() };
        assert!(remove_operation(&changed, &row).is_none());
        changed = item.clone(); changed.safety = ActionSafety::Normal;
        assert!(remove_operation(&changed, &row).is_none());
        let mut other = row.clone(); other.action = "snippet:run:beta".into();
        assert!(remove_operation(item, &other).is_none());
        other = row.clone(); other.args = Some("unexpected".into());
        assert!(remove_operation(item, &other).is_none());
    }

    #[::core::prelude::v1::test]
    fn context_snippet_remove_changes_only_the_unique_exact_alias() {
        let mut first = new_snippet(); first.alias = "alpha".into(); first.text = "private first".into();
        let mut second = new_snippet(); second.alias = "Alpha".into(); second.text = "private second".into();
        let rows = vec![first.clone(), second.clone()];
        assert_eq!(remove_unique(&rows, "Alpha"), Some(vec![first.clone()]));
        assert_eq!(remove_unique(&rows, "alpha"), Some(vec![second]));
        assert!(remove_unique(&rows, "missing").is_none());
        assert!(remove_unique(&[first.clone(), first], "alpha").is_none());
        assert_eq!(rows.len(), 2);
    }
}
