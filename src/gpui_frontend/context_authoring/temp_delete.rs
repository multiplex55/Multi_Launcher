//! Delete the exact temporary file represented by a clicked Search row.
use super::*;
use multi_launcher::actions::tempfiles::ListedTempFile;
use multi_launcher::commands::{Command, StorageCommand};
use multi_launcher::universal_actions::{ActionSafety, ActionTarget, UniversalAction, action_ids};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Target {
    row: ListedTempFile,
    catalog: Arc<AtomicBool>,
}

impl std::fmt::Debug for Target {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("TempDeleteTarget").field(&self.row.action).finish()
    }
}

impl PartialEq for Target {
    fn eq(&self, other: &Self) -> bool {
        self.row.same_listing_target(&other.row) && Arc::ptr_eq(&self.catalog, &other.catalog)
    }
}
impl Eq for Target {}

fn matches_delete(item: &UniversalAction, action: &Action) -> bool {
    if !item.is_available() || !item.effective_presentation(ActionSurface::ContextMenu).visible
        || item.id != action_ids::TEMPFILE_DELETE || item.safety != ActionSafety::Destructive
        || action.desc != "Tempfile" || action.args.is_some()
    {
        return false;
    }
    matches!(
        (&item.target, &item.operation),
        (ActionTarget::Tempfile { path }, UniversalActionOperation::Command {
            command: Command::Storage(StorageCommand::TempfileRemove(remove)), original_action,
        }) if path == remove && path == &action.action && original_action == action
    )
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn context_temp_delete_choice(
        &self, item: &UniversalAction, receipt: &ContextFavoriteReceipt, cx: &App,
    ) -> Option<Choice> {
        if !matches_delete(item, &receipt.result.action) {
            return None;
        }
        let path = &receipt.result.action.action;
        self.context_tempfile_publication(receipt, path, cx)?;
        let (row, catalog) = self.tempfile_search.receipt(
            receipt.generation, &receipt.invocation.history_query, &receipt.result.action,
        )?;
        row.is_search_open().then_some(Choice::DeleteTemp(Target { row, catalog }))
    }

    // The dialog can own focus while the original Search publication remains current.
    fn context_temp_delete_current(&self, receipt: &ContextFavoriteReceipt, target: &Target, cx: &App) -> bool {
        let query = self.query.read(cx).value();
        self.context_favorite_serial == receipt.serial
            && receipt.matches(&self.launcher_results, query.as_str(), self.root_visibility.request_revision.load(Ordering::Acquire))
            && self.context_tempfile_publication(receipt, &target.row.action.action, cx).is_some()
            && self.tempfile_search.receipt(receipt.generation, query.as_str(), &receipt.result.action)
                .is_some_and(|(row, catalog)| row.same_listing_target(&target.row) && Arc::ptr_eq(&catalog, &target.catalog))
            && !self.restart_admission.is_fenced()
    }

    pub(in crate::gpui_frontend) fn start_context_temp_delete(
        &mut self, receipt: ContextFavoriteReceipt, target: Target, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.context_favorite_is_live(&receipt, window, cx)
            || !self.context_temp_delete_current(&receipt, &target, cx)
            || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || current_foreground_identity() != self.native_window.map(|native| native.identity)
        {
            return;
        }
        if !self.require_confirm_destructive {
            self.dispatch_context_temp_delete(receipt, target, window, cx);
            return;
        }
        let cancel_focus = cx.focus_handle();
        let owner = cx.focus_handle();
        let first = Cell::new(true);
        let root = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) { cancel_focus.focus(window, cx); }
            let valid = root.upgrade().is_some_and(|root| root.read(cx).context_temp_delete_current(&receipt, &target, cx));
            let accept = root.clone();
            let cancel = root.clone();
            let escape = root.clone();
            let accepted_receipt = receipt.clone();
            let accepted_target = target.clone();
            let key_owner = owner.clone();
            let click_owner = owner.clone();
            let cancel_focus = cancel_focus.clone();
            dialog.title("Delete temporary file?").keyboard(false).close_button(false).overlay_closable(false)
                .child(div().track_focus(&key_owner.clone())
                    .capture_key_down(move |event: &KeyDownEvent, window, cx| {
                        if !key_owner.contains_focused(window, cx) || event.keystroke.modifiers != Modifiers::default() { return; }
                        let escape_key = event.keystroke.key == "escape";
                        if escape_key || (event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space")) {
                            window.prevent_default();
                            cx.stop_propagation();
                            if escape_key && !event.is_held {
                                let _ = cancel.update(cx, |root, cx| {
                                    root.pane_escape_latched = true;
                                    window.close_dialog(cx);
                                    cx.notify();
                                });
                            }
                        }
                    })
                    .capture_action(move |_: &gpui_kit::base::input::Escape, window, cx| {
                        let _ = escape.update(cx, |root, cx| {
                            root.pane_escape_latched = true;
                            window.close_dialog(cx);
                            cx.stop_propagation();
                            cx.notify();
                        });
                    })
                    .flex().flex_col().gap_2()
                    .child(Label::new(if valid {
                        format!("Delete {}? This action cannot be undone.", receipt.result.action.label)
                    } else {
                        "The temporary-file result changed. Cancel and search again.".into()
                    }))
                    .child(div().flex().gap_2()
                        .child(Button::new("context-temp-delete-cancel").label("Cancel").track_focus(&cancel_focus)
                            .on_click(move |_, window, cx| { window.close_dialog(cx); }))
                        .child(Button::new("context-temp-delete-confirm").label("Delete").disabled(!valid)
                            .on_click(move |_, window, cx| {
                                let _ = accept.update(cx, |root, cx| {
                                    if !click_owner.contains_focused(window, cx)
                                        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                                        || context_stack_has_primary(&window.context_stack(), "AlertDialog")
                                        || !root.context_temp_delete_current(&accepted_receipt, &accepted_target, cx)
                                    { return; }
                                    window.close_dialog(cx);
                                    let weak = cx.entity().downgrade();
                                    let receipt = accepted_receipt.clone();
                                    let target = accepted_target.clone();
                                    window.defer(cx, move |window, cx| {
                                        let _ = weak.update(cx, |root, cx| root.dispatch_context_temp_delete(receipt, target, window, cx));
                                    });
                                });
                            }))))
        });
    }

    fn dispatch_context_temp_delete(
        &mut self, receipt: ContextFavoriteReceipt, target: Target, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.context_favorite_is_live(&receipt, window, cx)
            || !self.context_temp_delete_current(&receipt, &target, cx)
            || self.external_launch.operation_pending()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        { return; }
        let Some(native) = self.native_window.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        if checked_native_window(window) != Ok(Some(native)) { return; }
        let Some(row) = target.row.search_remove() else { return; };
        let guard = external_launch::OmniGuard {
            catalog: target.catalog, lease: Arc::new(AtomicBool::new(true)),
            effect_gate: Arc::new(external_launch::EffectGate::default()),
            visibility: self.root_visibility.clone(), revision: receipt.visibility_revision,
            native, admission: self.restart_admission.clone(),
        };
        self.start_context_tempfile_mutation(row, guard, (self.context_favorite_epoch.clone(), receipt.serial),
            receipt.invocation.history_query, receipt.invocation.source, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::universal_actions::{ActionResolutionContext, ActionTargetResolver,
        ActionTargetResolverContext, UniversalActionRegistry};

    #[::core::prelude::v1::test]
    fn context_temp_delete_accepts_only_the_exact_stock_action() {
        let action = Action { label: "sample.txt".into(), desc: "Tempfile".into(),
            action: "C:\\fixture\\sample.txt".into(), args: None };
        let aliases = HashMap::new();
        let resolver = ActionTargetResolverContext::new(&aliases, &aliases, &[]);
        let context = ActionResolutionContext::new(ActionSurface::ContextMenu, "tmp list");
        let items = UniversalActionRegistry.resolve(&ActionTargetResolver.resolve(&action, &resolver), &context);
        let item = items.iter().find(|item| item.id == action_ids::TEMPFILE_DELETE).unwrap();
        assert!(matches_delete(item, &action));
        let mut altered = item.clone();
        altered.safety = ActionSafety::Normal;
        assert!(!matches_delete(&altered, &action));
        altered = item.clone();
        altered.target = ActionTarget::Tempfile { path: "C:\\fixture\\other.txt".into() };
        assert!(!matches_delete(&altered, &action));
        let mut changed = action.clone();
        changed.action.push('x');
        assert!(!matches_delete(item, &changed));
        changed = action.clone();
        changed.args = Some("unexpected".into());
        assert!(!matches_delete(item, &changed));
    }
}
