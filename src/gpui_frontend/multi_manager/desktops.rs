//! Virtual desktop discovery and checked workspace binding authoring.
use super::*;
use multi_launcher::virtual_desktop::{
    VirtualDesktopBinding, VirtualDesktopInfo, VirtualDesktopService,
};

#[derive(Default)]
pub(super) enum Catalog {
    #[default]
    Unverified,
    Loading,
    Ready(Arc<Vec<VirtualDesktopInfo>>),
    Failed(String),
}

impl MultiManagerView {
    #[inline(never)]
    pub(super) fn render_refresh_desktops(&self, cx: &mut Context<Self>) -> Button {
        let mount = self.mount.clone();
        let loading = matches!(self.desktops, Catalog::Loading);
        Button::new("mm-refresh-desktops")
            .label(if loading {
                "Refreshing Desktops…"
            } else {
                "Refresh Desktops"
            })
            .small()
            .h(px(28.0))
            .disabled(self.pending || loading)
            .on_click(cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) {
                    view.refresh_desktops(window, cx);
                }
            }))
    }

    fn refresh_desktops(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || matches!(self.desktops, Catalog::Loading) || !self.current(window, cx) {
            return;
        }
        self.desktops = Catalog::Loading;
        let task = cx
            .background_executor()
            .spawn(async { VirtualDesktopService.snapshot() });
        cx.spawn(async move |view, cx| {
            let catalog = match task.await {
                Ok(snapshot) => Catalog::Ready(Arc::new(snapshot.desktops)),
                Err(error) => Catalog::Failed(error.to_string()),
            };
            let _ = view.update(cx, |view, cx| {
                view.desktops = catalog;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn render_desktop_binding(
        &self,
        index: usize,
        row: &MmWorkspace,
        cx: &mut Context<Self>,
    ) -> Div {
        let status = match (&row.virtual_desktop, &self.desktops) {
            (None, _) => "Unbound".into(),
            (Some(binding), catalog) => {
                let cached = binding
                    .cached_name
                    .clone()
                    .unwrap_or_else(|| binding.id.to_string());
                match catalog {
                    Catalog::Unverified => format!("{cached} (not refreshed)"),
                    Catalog::Loading => format!("{cached} (refreshing)"),
                    Catalog::Failed(_) => format!("{cached} (refresh failed)"),
                    Catalog::Ready(desktops) => desktops
                        .iter()
                        .find(|desktop| desktop.id == binding.id)
                        .map(VirtualDesktopInfo::display_name)
                        .unwrap_or_else(|| format!("{cached} (stale)")),
                }
            }
        };
        let mount = self.mount.clone();
        let revision = self.revision;
        let expected = Arc::new(row.clone());
        let disabled = self.pending || self.capture_slot.is_some();
        let mut section = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new(format!("Desktop: {status}")));
        if row.virtual_desktop.is_some() {
            let mount = mount.clone();
            let expected = expected.clone();
            section = section.child(
                Button::new(SharedString::from(format!("mm-desktop-clear-{index}")))
                    .label("Clear")
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) {
                            view.set_desktop_binding(index, &expected, revision, None, window, cx);
                        }
                    })),
            );
        }
        match &self.desktops {
            Catalog::Ready(desktops) => {
                let catalog = desktops.clone();
                let view = cx.entity().downgrade();
                section = section.child(
                    Button::new(SharedString::from(format!("mm-desktop-bind-{index}")))
                        .label("Bind / rebind…")
                        .small()
                        .disabled(disabled || catalog.is_empty())
                        .dropdown_menu(move |mut menu, _, _| {
                            for desktop in catalog.iter() {
                                let binding = VirtualDesktopBinding {
                                    id: desktop.id.clone(),
                                    cached_name: desktop.name.clone(),
                                };
                                let selected = expected.virtual_desktop.as_ref() == Some(&binding);
                                let catalog = catalog.clone();
                                let expected = expected.clone();
                                let mount = mount.clone();
                                let view = view.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(format!("{} — Desktop {}", desktop.display_name(), desktop.index))
                                        .checked(selected)
                                        .disabled(selected)
                                        .on_click(move |_, window, _| {
                                            let view = view.clone();
                                            let mount = mount.clone();
                                            let catalog = catalog.clone();
                                            let expected = expected.clone();
                                            let binding = binding.clone();
                                            // Recheck authority after the menu retires from the dispatch tree.
                                            window.on_next_frame(move |window, app| {
                                                let _ = view.update(app, |view, cx| {
                                                    if mount.is_current() && mount.matches(&view.mount)
                                                        && matches!(&view.desktops, Catalog::Ready(current) if Arc::ptr_eq(current, &catalog))
                                                    {
                                                        view.set_desktop_binding(index, &expected, revision, Some(binding), window, cx);
                                                    }
                                                });
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                );
            }
            Catalog::Failed(error) => section = section.child(Label::new(error.clone())),
            Catalog::Unverified => {
                section = section.child(Label::new("Refresh desktops to load choices"))
            }
            Catalog::Loading => {}
        }
        section
    }

    fn set_desktop_binding(
        &mut self,
        index: usize,
        expected: &MmWorkspace,
        revision: u64,
        binding: Option<VirtualDesktopBinding>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending
            || self.capture_slot.is_some()
            || self.review.is_some()
            || self.editing()
            || !self.current(window, cx)
            || !row_current(&self.rows, index, expected, revision, self.revision)
            || expected.virtual_desktop == binding
        {
            return;
        }
        self.retire_auto_reconnect();
        self.overlays.clear();
        self.rows[index].virtual_desktop = binding;
        self.revision = self.revision.wrapping_add(1);
        cx.notify();
    }
}
