//! Unused Note Assets inventory shared by Launcher Search and Quick Notes.
use super::*;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::plugins::note;

pub(super) fn action(query: &str) -> Option<Action> {
    let mut words = query.split_whitespace();
    let prefix = words.next()?;
    let verb = words.next()?;
    if !(prefix.eq_ignore_ascii_case("note") || prefix.eq_ignore_ascii_case("notes"))
        || !verb.eq_ignore_ascii_case("unused")
        || words.next().is_some()
    {
        return None;
    }
    Some(Action {
        label: "notes unused".into(),
        desc: "Note".into(),
        action: "note:unused_assets".into(),
        args: None,
    })
}

pub(super) fn current_provider(
    query: &str,
    row: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    enabled.is_none_or(|set| set.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "notes")
        && action(&effective).as_ref() == Some(row)
}

#[derive(Clone)]
pub(super) struct Host {
    native: NativeWindow,
    window: WindowId,
    visibility: RootVisibility,
    revision: u64,
    admission: Arc<RestartAdmission>,
    parent: Option<utility_mount::MountReceipt>,
    popout: bool,
}

impl Host {
    pub(super) fn new(
        native: NativeWindow,
        window: &Window,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        parent: Option<utility_mount::MountReceipt>,
        popout: bool,
    ) -> Self {
        let revision = visibility.request_revision.load(Ordering::Acquire);
        Self {
            native,
            window: window.window_handle().window_id(),
            visibility,
            revision,
            admission,
            parent,
            popout,
        }
    }

    fn authority_current(&self) -> bool {
        self.parent
            .as_ref()
            .is_none_or(utility_mount::MountReceipt::is_current)
            && !self.admission.is_fenced()
            && json_utility::native_host_current(
                &self.visibility,
                self.revision,
                Some(self.native),
                self.popout,
            )
            && current_foreground_identity() == Some(self.native.identity)
    }

    fn current(&self, window: &mut Window, cx: &mut App) -> bool {
        window.window_handle().window_id() == self.window
            && window.is_window_active()
            && window.has_active_dialog(cx)
            && self.authority_current()
    }
}

#[derive(Default)]
struct UnusedAssets {
    names: Vec<String>,
    selected: HashSet<String>,
    pending: bool,
    message: Option<String>,
}

pub(super) fn open<T: 'static>(
    host: Host,
    return_focus: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if window.has_active_dialog(cx) || !host.authority_current() {
        return;
    }
    let assets = cx.new(|_| UnusedAssets {
        pending: true,
        ..Default::default()
    });
    let result = cx
        .background_executor()
        .spawn(async { note::checked_unused_assets() });
    let load_target = assets.downgrade();
    cx.spawn(async move |_, cx| {
        let result = result.await;
        let _ = load_target.update(cx, |view, cx| {
            view.pending = false;
            match result {
                Ok(names) => view.names = names,
                Err(error) => view.message = Some(format!("Could not scan note assets: {error:#}")),
            }
            cx.notify();
        });
    })
    .detach();
    if let Some(focus) = return_focus {
        focus.focus(window, cx);
    }
    window.open_dialog(cx, move |dialog, _, app| {
        let pending = assets.read(app).pending;
        dialog
            .title("Unused Note Assets")
            .close_button(false)
            .overlay_closable(false)
            .keyboard(!pending)
            .child(render_inventory(&assets, &host, app))
    });
}

fn render_inventory(assets: &Entity<UnusedAssets>, host: &Host, app: &App) -> impl IntoElement {
    let view = assets.read(app);
    let theme = app.theme();
    let ring = theme.ring;
    let pending = view.pending;
    let mut list = div()
        .id("unused-note-assets-list")
        .flex()
        .flex_col()
        .gap_1()
        .max_h(px(250.0))
        .overflow_y_scroll();
    if pending && view.names.is_empty() {
        list = list.child(Label::new("Scanning note assets…"));
    } else if view.names.is_empty() && view.message.is_none() {
        list = list.child(Label::new("No unused assets found"));
    }
    for name in &view.names {
        let target = assets.downgrade();
        let name = name.clone();
        let checked = view.selected.contains(&name);
        list = list.child(
            Checkbox::new(SharedString::from(format!("unused-note-asset-{name}")))
                .accessibility_label(format!("Select {name}"))
                .checked(checked)
                .rounded(px(3.0))
                .border_1()
                .border_color(gpui::transparent_black())
                .focus_visible(move |style| style.border_color(ring))
                .disabled(pending)
                .tab_stop(true)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            CheckboxIndicator::new()
                                .checked(checked)
                                .size(px(16.0))
                                .flex_shrink_0()
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(theme.input)
                                .when(checked, |indicator| {
                                    indicator.bg(theme.accent).text_color(theme.accent_foreground)
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(Label::new(name.clone())),
                )
                .on_change(move |state, _, _, app| {
                    let _ = target.update(app, |view, cx| {
                        if view.pending || !view.names.contains(&name) {
                            return;
                        }
                        if state == CheckboxState::Checked {
                            view.selected.insert(name.clone());
                        } else {
                            view.selected.remove(&name);
                        }
                        cx.notify();
                    });
                }),
        );
    }
    let delete_target = assets.clone();
    let host = host.clone();
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(list)
        .children(
            view.message
                .as_ref()
                .map(|message| Label::new(message.clone())),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("unused-note-assets-delete")
                        .label("Delete Selected")
                        .danger()
                        .disabled(pending || view.selected.is_empty())
                        .on_click(move |_, window, app| {
                            let _ = delete_target.update(app, |view, cx| {
                                view.delete_selected(&host, window, cx);
                            });
                        }),
                )
                .child(
                    Button::new("unused-note-assets-close")
                        .label("Close")
                        .disabled(pending)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
        )
}

impl UnusedAssets {
    fn delete_selected(&mut self, host: &Host, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.selected.is_empty() || !host.current(window, cx) {
            return;
        }
        let Some(permit) = host.admission.admit() else {
            return;
        };
        self.pending = true;
        self.message = None;
        let names = self
            .names
            .iter()
            .filter(|name| self.selected.contains(*name))
            .cloned()
            .collect::<Vec<_>>();
        cx.notify();
        let host = host.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let current = || host.authority_current();
            names
                .into_iter()
                .map(|name| {
                    let result = note::remove_unused_asset_if(&name, current);
                    (name, result)
                })
                .collect::<Vec<_>>()
        });
        let target = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let results = task.await;
            let _ = target.update(cx, |view, cx| {
                view.pending = false;
                let mut errors = Vec::new();
                for (name, result) in results {
                    match result {
                        Ok(()) => {
                            view.names.retain(|listed| listed != &name);
                            view.selected.remove(&name);
                        }
                        Err(error) => errors.push(format!("{name}: {error:#}")),
                    }
                }
                view.message = (!errors.is_empty()).then(|| errors.join("\n"));
                cx.notify();
            });
        })
        .detach();
    }
}
