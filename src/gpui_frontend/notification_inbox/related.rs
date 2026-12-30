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
            || plugin_editor::effective_membership(
                root.enabled_plugins.as_ref(),
                root.plugin_membership_pending,
            )
            .is_some_and(|set| !set.contains("notification_inbox"))
            || !multi_launcher::settings::provider_search_capability_enabled(
                root.enabled_capabilities.as_ref(),
                "notification_inbox",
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
        if self
            .session
            .resolve_inbox_related(receipt, self.selected.as_ref())
            .is_none()
            || !self.dispatch_related(receipt.clone(), window, cx)
        {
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
        let Some(view) = self.notification_inbox_view.as_ref() else {
            return false;
        };
        let view = view.read(cx);
        let Some(fact) = view.selected.clone() else {
            return false;
        };
        let origin = Origin {
            mount: view.mount,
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
                self.open_inbox_activity(id, generation, window, cx)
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
