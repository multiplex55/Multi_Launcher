//! Navigation never submits an Inbox worker command.
use super::*;
use multi_launcher::plugins::timer_session::{InboxRelated, InboxRelatedRoute as Route};

#[derive(Clone)]
pub(in crate::gpui_frontend) struct Origin {
    mount: MountIdentity,
    revision: u64,
    fact: InboxFactId,
    receipt: InboxRelated,
}

impl Origin {
    pub(in crate::gpui_frontend) fn fact(&self) -> InboxFactId {
        self.fact.clone()
    }

    fn resolve(&self, root: &RootWindow, cx: &App) -> Option<Route> {
        let view = root.notification_inbox_view.as_ref()?.read(cx);
        if !view.is_current(self.mount)
            || !view.host_current(root)
            || view.presentation.rehosting
            || view.write_busy()
            || view.selected.as_ref() != Some(&self.fact)
            || root.restart_admission.is_fenced()
            || root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire)
                != self.revision
            || !mounted_provider_enabled(
                root.enabled_plugins.as_ref(),
                root.plugin_membership_pending,
                root.plugin_membership_uncertain,
            )
        {
            return None;
        }
        view.session
            .resolve_inbox_related(&self.receipt, view.selected.as_ref())
    }

    pub(in crate::gpui_frontend) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.resolve(root, cx).is_some()
    }
}

impl InboxView {
    pub(super) fn run_related(
        &mut self,
        mount: MountIdentity,
        receipt: &InboxRelated,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.clear_action_current(mount, window, cx)
            || self.write_busy()
            || !receipt.matches_selection(self.selected.as_ref())
        {
            return;
        }
        let route = self.session.resolve_inbox_related(receipt, self.selected.as_ref());
        if !self.presentation.popout && self.settings.is_some() && matches!(route, Some(Route::Activity { .. })) {
            self.notice = Some("Apply or cancel Inbox settings before opening Activity.".into());
            cx.notify();
            return;
        }
        if route.is_none() || !self.dispatch_related(receipt.clone(), window, cx) {
            self.notice =
                Some("The related item is unavailable. Check the source and try again.".into());
            cx.notify();
        }
    }
}

impl RootWindow {
    pub(super) fn open_inbox_related(
        &mut self,
        receipt: InboxRelated,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.notification_inbox_view.clone() else {
            return false;
        };
        let state = view.read(cx);
        let mount = state.mount;
        let attached = !state.presentation.popout;
        let Some(fact) = state.selected.clone() else {
            return false;
        };
        let origin = Origin {
            mount,
            revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            fact,
            receipt,
        };
        match origin.resolve(self, cx) {
            Some(Route::Timer { alarm }) => self.open_inbox_timer(alarm, origin, window, cx),
            Some(Route::Macro { id }) => self.open_inbox_macro(id, origin, window, cx),
            Some(Route::Activity { id, generation }) => {
                if attached && state.settings.is_some() { return false; }
                let opened = self.open_inbox_activity(id, generation, window, cx);
                // Activity is rendered in the launcher body beneath floating utilities.
                // Retire the attached Inbox only after the target accepted navigation.
                if opened && attached
                    && self.notification_inbox_view.as_ref() == Some(&view)
                    && view.read(cx).is_current(mount)
                    && self.floating_workspace.is_mounted(KEY, mount)
                {
                    let writes = view.update(cx, |view, cx| {
                        let writes = view.take_writes();
                        view.retire();
                        cx.notify();
                        writes
                    });
                    self.notification_inbox_retirements.track(writes);
                    self.notification_inbox_view = None;
                    self.floating_workspace.unmount(KEY);
                    cx.notify();
                }
                opened
            }
            Some(Route::HotFolder { rule }) => self.open_inbox_rule(&rule, window, cx),
            Some(Route::Calendar(_)) => self.open_inbox_calendar(origin, window, cx),
            #[cfg(windows)]
            Some(Route::Transfer { job }) => self.open_inbox_transfer(job, origin, window, cx),
            #[cfg(not(windows))]
            Some(Route::Transfer { .. }) => false,
            None => false,
        }
    }
}
