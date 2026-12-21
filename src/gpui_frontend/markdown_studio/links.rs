//! Checked activation of links in the current Studio preview.
use super::*;

#[derive(Clone)]
pub(super) struct Receipt {
    mount: utility_mount::MountReceipt,
    document_epoch: u64,
    document_revision: u64,
    link_revision: u64,
}

impl Receipt {
    fn matches_current(&self, current: &Self) -> bool {
        self.mount.is_current()
            && self.mount.matches(&current.mount)
            && self.document_epoch == current.document_epoch
            && self.document_revision == current.document_revision
            && self.link_revision == current.link_revision
    }
}

fn projection_current(
    rendered: &str,
    document: &str,
    input: &str,
    composing: bool,
) -> bool {
    !composing && rendered == document && document == input
}

fn revoke_unless(lease: &std::sync::atomic::AtomicBool, current: bool) {
    if !current {
        lease.store(false, Ordering::Release);
    }
}

fn safe_destination(href: &str) -> Option<String> {
    let safe = multi_launcher::notes_markdown::html::safe_link_destination(href)?;
    // Relative destinations have no external authority in Studio. Never expand them
    // against the working directory or the document's path.
    let url = url::Url::parse(&safe).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then_some(safe)
}

fn dispatch(
    href: &str,
    current: impl Fn() -> bool,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let destination = safe_destination(href)
        .ok_or_else(|| anyhow::anyhow!("Unsafe or unsupported Markdown link"))?;
    anyhow::ensure!(current(), "Markdown link is no longer current");
    launch(&destination)
}

impl Studio {
    fn link_host_current(
        &self, owner: gpui::EntityId, window: &mut Window, cx: &mut App,
    ) -> bool {
        if window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.owns_focus(window, cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        self.mount.is_current()
            && root.markdown_studio.as_ref().is_some_and(|view| view.entity_id() == owner)
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && if self.popout {
                root.markdown_studio_popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == window.window_handle().window_id()
                        && popup.native == self.native
                })
            } else {
                root.floating_workspace.focused_window() == Some(FLOATING_KEY)
                    && root.floating_workspace.is_mounted(
                        FLOATING_KEY,
                        floating_workspace::MountIdentity {
                            generation: self.mount.generation(),
                            session_epoch: self.mount.owner_identity(),
                        },
                    )
            }
    }

    pub(super) fn preview_link_receipt(&self, cx: &App) -> Option<Receipt> {
        if !self.open || self.mode == ViewMode::Edit || self.busy() || self.pending() {
            return None;
        }
        let document = self.document.as_ref()?;
        let input = self.source.read(cx);
        if !projection_current(
            self.preview.read(cx).rendered_text().source(),
            document.source()?,
            input.value().as_str(),
            input.has_active_composition(),
        ) {
            return None;
        }
        Some(Receipt {
            mount: self.mount.clone(),
            document_epoch: self.document_epoch,
            document_revision: document.revision()?,
            link_revision: self.link_revision.load(Ordering::Acquire),
        })
    }

    fn preview_link_current(&self, receipt: &Receipt, owner: gpui::EntityId, window: &mut Window, cx: &mut App) -> bool {
        self.input_owner_current(window, cx)
            && self.link_host_current(owner, window, cx)
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && self.preview_link_receipt(cx).is_some_and(|current| receipt.matches_current(&current))
    }

    pub(super) fn open_preview_link(
        &mut self,
        receipt: &Receipt,
        href: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity().entity_id();
        if safe_destination(href).is_none() || !self.preview_link_current(receipt, owner, window, cx) {
            return;
        }
        let Some(native) = self.native else { return };
        let Some(focus) = window.focused(cx) else { return };
        let Some(permit) = self.admission.admit() else { return };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let visibility = root.read(cx).root_visibility.clone();
        let host_revision = visibility.request_revision.load(Ordering::Acquire);
        let floating = self.popout;
        let mut receipt = receipt.clone();
        receipt.link_revision = self.link_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let lease = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let revoked = lease.clone();
        let blur_guard = cx.on_blur(&focus, window, move |_, _, _| {
            revoked.store(false, Ordering::Release);
        });
        let activation = lease.clone();
        let activation_guard = cx.observe_window_activation(window, move |_, window, _| {
            revoke_unless(&activation, window.is_window_active());
        });
        let workspace = lease.clone();
        let workspace_window = self.host;
        let workspace_guard = cx.observe(&root, move |studio, _, cx| {
            if workspace_window.update(cx, |_, window, cx| {
                revoke_unless(&workspace, studio.link_host_current(owner, window, cx));
            }).is_err() {
                workspace.store(false, Ordering::Release);
            }
        });
        if !self.preview_link_current(&receipt, owner, window, cx) {
            lease.store(false, Ordering::Release);
            return;
        }
        let epoch = self.link_revision.clone();
        let admission = self.admission.clone();
        let worker_receipt = receipt.clone();
        let worker_lease = lease.clone();
        let href = href.to_owned();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_lease.load(Ordering::Acquire)
                    && epoch.load(Ordering::Acquire) == worker_receipt.link_revision
                    && worker_receipt.mount.is_current()
                    && !admission.is_fenced()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, host_revision, Some(native), floating)
            };
            dispatch(&href, || current(), |target| {
                multi_launcher::actions::exec::launch_association_if_current(target, || current())
            })
        });
        let host = self.host;
        cx.notify();
        cx.spawn(async move |studio, cx| {
            let result = task.await;
            let _permit = permit;
            let _guards = (blur_guard, activation_guard, workspace_guard);
            if let Err(error) = result {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = studio.update(cx, |studio, cx| {
                        if lease.load(Ordering::Acquire)
                            && focus.is_focused(window)
                            && studio.preview_link_current(&receipt, owner, window, cx)
                        {
                            studio.message = Some(format!("Failed to open Markdown link: {error}"));
                            cx.notify();
                        }
                    });
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[::core::prelude::v1::test]
    fn only_safe_absolute_destinations_reach_the_opener() {
        for href in ["https://example.com/path", "http://example.com/", "mailto:person@example.com"] {
            let calls = Cell::new(0);
            dispatch(href, || true, |_| {
                calls.set(calls.get() + 1);
                Ok(())
            }).unwrap();
            assert_eq!(calls.get(), 1);
        }
        for href in ["javascript:alert(1)", "file:///C:/test", "custom:run", "../test.md", "//example.com", "https://user@example.com", "https://example.com/\n"] {
            assert!(dispatch(href, || true, |_| panic!("unsafe link reached opener")).is_err());
        }
        assert!(dispatch("https://example.com", || false, |_| panic!("stale link reached opener")).is_err());
    }

    #[::core::prelude::v1::test]
    fn preview_requires_the_exact_current_uncomposed_source() {
        assert!(projection_current("a", "a", "a", false));
        assert!(!projection_current("a", "b", "b", false));
        assert!(!projection_current("a", "a", "b", false));
        assert!(!projection_current("a", "a", "a", true));
    }

    #[::core::prelude::v1::test]
    fn receipt_rejects_changed_document_revision_and_retired_mount() {
        let owner = utility_mount::MountOwner::default();
        let receipt = Receipt {
            mount: owner.attach(),
            document_epoch: 1,
            document_revision: 2,
            link_revision: 3,
        };
        assert!(receipt.matches_current(&receipt));
        let mut current = receipt.clone();
        current.document_revision += 1;
        assert!(!receipt.matches_current(&current));
        current = receipt.clone();
        current.document_epoch += 1;
        assert!(!receipt.matches_current(&current));
        current = receipt.clone();
        current.link_revision += 1;
        assert!(!receipt.matches_current(&current));
        current = receipt.clone();
        current.mount = owner.attach();
        assert!(!receipt.matches_current(&current));
    }

    #[::core::prelude::v1::test]
    fn workspace_or_activation_loss_permanently_revokes_dispatch() {
        let lease = std::sync::atomic::AtomicBool::new(true);
        revoke_unless(&lease, true);
        assert!(lease.load(Ordering::Acquire));
        revoke_unless(&lease, false);
        revoke_unless(&lease, true);
        assert!(dispatch("https://example.com", || lease.load(Ordering::Acquire), |_| {
            panic!("revoked link reached opener")
        }).is_err());
    }
}
