use super::*;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::file_search::request::resolve_valid_roots;

pub(super) struct SearchForm {
    pub(super) scope: RootScope,
    pub(super) match_options: MatchOptions,
    roots: Vec<DirectoryRow>,
    next_row: u64,
    pub(super) picker_attempt: u64,
    pub(super) picker_pending: bool,
    global_request: Option<utility_mount::MountReceipt>,
    global_roots: Option<Vec<PathBuf>>,
    global_expanded: bool,
}

#[derive(Clone, Copy)]
pub(super) struct MatchOptions {
    pub(super) case_sensitive: bool,
    pub(super) include_hidden: bool,
}

struct DirectoryRow {
    id: u64,
    input: Entity<InputState>,
    _subscription: Subscription,
}

impl SearchForm {
    pub(super) fn new(settings: &FileSearchSettings) -> Self {
        Self {
            scope: RootScope::Global,
            match_options: MatchOptions {
                case_sensitive: settings.case_sensitive,
                include_hidden: settings.include_hidden_files,
            },
            roots: Vec::new(),
            next_row: 0,
            picker_attempt: 0,
            picker_pending: false,
            global_request: None,
            global_roots: None,
            global_expanded: false,
        }
    }
}

fn picker_delivery_current(
    mount: &utility_mount::MountReceipt,
    issued_attempt: u64,
    live_attempt: u64,
    same_generation: bool,
    same_scope_and_host: bool,
) -> bool {
    mount.is_current() && issued_attempt == live_attempt && same_generation && same_scope_and_host
}

impl FileSearchView {
    #[inline(never)]
    pub(super) fn render_match_options(&self, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let options = self.form.match_options;
        [
            self.render_match_option("file-search-case-sensitive", "Case-sensitive", options.case_sensitive,
                |options| &mut options.case_sensitive, cx),
            self.render_match_option("file-search-include-hidden", "Include hidden", options.include_hidden,
                |options| &mut options.include_hidden, cx),
        ]
    }

    #[inline(never)]
    fn render_match_option(&self, id: &'static str, label: &'static str, checked: bool,
        option: fn(&mut MatchOptions) -> &mut bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        let mount = self.mount_receipt.clone();
        let weak = cx.entity().downgrade();
        let theme = cx.theme();
        let ring = theme.ring;
        let indicator = CheckboxIndicator::new()
            .checked(checked)
            .size(px(16.0))
            .flex_shrink_0()
            .rounded(px(3.0))
            .border_1()
            .border_color(theme.input)
            .when(checked, |indicator| indicator.bg(theme.accent).text_color(theme.accent_foreground))
            .flex()
            .items_center()
            .justify_center()
            .child(if checked { "✓" } else { "" })
            .into_any_element();
        Checkbox::new(id).accessibility_label(label).checked(checked)
            .rounded(px(3.0)).border_1().border_color(gpui::transparent_black())
            .focus_visible(move |style| style.border_color(ring))
            .disabled(self.rehosting || self.form.picker_pending)
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if !view.form_gesture_current(&mount, window, cx) { return; }
                    let enabled = option(&mut view.form.match_options);
                    if *enabled != checked { return; }
                    *enabled = state == CheckboxState::Checked;
                    view.invalidate("Search options changed. Search again.", cx);
                    cx.notify();
                });
            })
            .child(div().flex().items_center().gap_2()
                .child(indicator).child(Label::new(label)))
            .into_any_element()
    }
    pub(super) fn directory_draft(&self, cx: &App) -> Vec<PathBuf> {
        self.form
            .roots
            .iter()
            .map(|row| PathBuf::from(row.input.read(cx).value().as_str()))
            .collect()
    }

    fn push_directory_row(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.form.next_row = self.form.next_row.wrapping_add(1).max(1);
        let id = self.form.next_row;
        let mount = self.mount_receipt.clone();
        let readonly = self.rehosting || self.form.picker_pending;
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder("Directory to search");
            input.set_value(value, window, cx);
            input.set_readonly(readonly, cx);
            input
        });
        let subscription = cx.subscribe(&input, move |view, _, event: &InputEvent, cx| {
            if !mount.is_current()
                || view.form.scope != RootScope::Directory
                || view.rehosting
                || view.form.picker_pending
                || !view.form.roots.iter().any(|row| row.id == id)
            {
                return;
            }
            match event {
                InputEvent::Change => {
                    view.invalidate("Search roots changed. Search again.", cx);
                    cx.notify();
                }
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false,
                } => view.start(cx),
                _ => {}
            }
        });
        self.form.roots.push(DirectoryRow {
            id,
            input,
            _subscription: subscription,
        });
    }

    pub(super) fn restore_directory_rows(
        &mut self,
        roots: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.form.roots.clear();
        for root in roots {
            self.push_directory_row(root.to_string_lossy().into_owned(), window, cx);
        }
    }

    pub(super) fn set_directory_readonly(&mut self, value: bool, cx: &mut Context<Self>) {
        for row in &self.form.roots {
            row.input
                .update(cx, |input, cx| input.set_readonly(value, cx));
        }
    }

    pub(super) fn refresh_global_roots(&mut self, cx: &mut Context<Self>) {
        let mount = self.mount_receipt.clone();
        if self.form.scope != RootScope::Global
            || !self.open
            || self.rehosting
            || self
                .form
                .global_request
                .as_ref()
                .is_some_and(|pending| pending.matches(&mount))
        {
            return;
        }
        self.form.global_request = Some(mount.clone());
        let paths = self.settings.global_search_roots.clone();
        let task = cx
            .background_executor()
            .spawn(async move { resolve_valid_roots(paths) });
        cx.spawn(async move |view, cx| {
            let roots = task.await;
            let _ = view.update(cx, |view, cx| {
                if view
                    .form
                    .global_request
                    .as_ref()
                    .is_none_or(|current| !current.matches(&mount))
                {
                    return;
                }
                view.form.global_request = None;
                if mount.is_current() && view.open {
                    view.form.global_roots = Some(roots);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn form_gesture_current(
        &self,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.form_host_current(mount, window, cx) && self.root.upgrade().is_some_and(|root| {
            root.read(cx)
                .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        })
    }

    pub(super) fn form_host_current(
        &self,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !mount.is_current()
            || !mount.matches(&self.mount_receipt)
            || self.rehosting
            || self.form.picker_pending
            || self.admission.is_fenced()
            || !self.is_mounted_in(window.window_handle().window_id(), self.popout)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.native.is_some_and(|native| {
                native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            })
        {
            return false;
        }
        true
    }

    fn choose_directory_root(
        &mut self,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.form.scope != RootScope::Directory || !self.form_gesture_current(mount, window, cx)
        {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|native| self.native == Some(*native))
        else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let visibility = root.read(cx).root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let popup = self.popout;
        if !json_utility::native_host_current(&visibility, revision, Some(native), popup) {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let original = self.directory_draft(cx);
        self.form.picker_attempt = self.form.picker_attempt.wrapping_add(1).max(1);
        let attempt = self.form.picker_attempt;
        self.form.picker_pending = true;
        let generation = self.generation;
        let worker_mount = mount.clone();
        let mount = mount.clone();
        let worker_visibility = visibility.clone();
        let admission = self.admission.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current()
                || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    popup,
                )
            {
                return None;
            }
            let path = picker.pick_folder()?;
            let Some(canonical) = checked_directory_identity(&path) else {
                return Some(Err(()));
            };
            let duplicate = resolve_valid_roots(original).iter().any(|root| {
                multi_launcher::file_search::sorting::path_identity(root)
                    == multi_launcher::file_search::sorting::path_identity(&canonical)
            });
            (!duplicate).then_some(Ok(path))
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let selected = task.await;
            let Some(view) = weak.upgrade() else { return };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.form.picker_attempt != attempt || !view.form.picker_pending {
                    return;
                }
                view.form.picker_pending = false;
                if picker_delivery_current(
                    &mount,
                    attempt,
                    view.form.picker_attempt,
                    view.generation == generation,
                    view.form.scope == RootScope::Directory
                        && view.native == Some(native)
                        && view.popout == popup
                        && mount.matches(&view.mount_receipt)
                        && view.form_gesture_current(&mount, window, cx)
                        && json_utility::native_host_current(
                            &visibility,
                            revision,
                            Some(native),
                            popup,
                        ),
                ) {
                    match selected {
                        Some(Ok(path)) => {
                            let empty = view
                                .form
                                .roots
                                .iter()
                                .position(|row| row.input.read(cx).value().trim().is_empty());
                            if let Some(index) = empty {
                                view.form.roots.remove(index);
                            }
                            view.push_directory_row(
                                path.to_string_lossy().into_owned(),
                                window,
                                cx,
                            );
                            view.invalidate("Search roots changed. Search again.", cx);
                        }
                        Some(Err(())) => {
                            view.status = "The selected directory is unavailable.".into()
                        }
                        None => {}
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn render_scope_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let scope = self.form.scope;
        let disabled = self.rehosting || self.form.picker_pending;
        div()
            .flex()
            .gap_2()
            .children(
                [RootScope::Global, RootScope::Directory]
                    .into_iter()
                    .map(|choice| {
                        let (id, label) = match choice {
                            RootScope::Global => ("file-search-global", "Global"),
                            RootScope::Directory => ("file-search-directory", "Directory"),
                        };
                        let mount = self.mount_receipt.clone();
                        Self::search_choice(id, scope == choice, cx)
                            .label(label)
                            .tab_stop(true)
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.form.scope == choice
                                    || !view.form_gesture_current(&mount, window, cx)
                                {
                                    return;
                                }
                                view.form.scope = choice;
                                if choice == RootScope::Directory && view.form.roots.is_empty() {
                                    view.push_directory_row(String::new(), window, cx);
                                }
                                view.invalidate("Search scope changed. Search again.", cx);
                                view.refresh_global_roots(cx);
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn render_scope_roots(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.form.scope == RootScope::Global {
            let status = match self.form.global_roots.as_ref() {
                None => "Checking configured Global roots…".to_owned(),
                Some(roots) if roots.is_empty() => {
                    "Configure a valid Global root in File Search settings.".to_owned()
                }
                Some(roots) => format!("Global roots: {} configured", roots.len()),
            };
            let mount = self.mount_receipt.clone();
            return div()
                .id("file-search-global-roots")
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new(status).id("file-search-global-summary")
                    .text_size(px(appearance::current(cx).metrics.small_text_size)))
                .when(
                    self.form
                        .global_roots
                        .as_ref()
                        .is_some_and(|roots| !roots.is_empty()),
                    |panel| {
                        panel.child(
                            div().flex().child(
                                Button::new("file-search-global-list")
                                    .tab_stop(true)
                                    .label(if self.form.global_expanded {
                                        "▾ Global root list"
                                    } else {
                                        "▸ Global root list"
                                    })
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if view.form.scope == RootScope::Global
                                            && view.form_gesture_current(&mount, window, cx)
                                        {
                                            view.form.global_expanded = !view.form.global_expanded;
                                            if view.form.global_expanded {
                                                view.refresh_global_roots(cx);
                                            }
                                            cx.notify();
                                        }
                                    })),
                            ),
                        )
                    },
                )
                .when(self.form.global_expanded, |panel| {
                    panel.children(self.form.global_roots.iter().flatten().enumerate().map(
                        |(index, root)| {
                            Label::new(root.display().to_string())
                                .id(("file-search-global-root", index))
                        },
                    ))
                })
                .into_any_element();
        }
        let disabled = self.rehosting || self.form.picker_pending;
        let mount = self.mount_receipt.clone();
        div()
            .id("file-search-directory-roots")
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div().flex().child(
                    Button::new("file-search-add-root")
                        .label("Add folder…")
                        .tab_stop(true)
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.choose_directory_root(&mount, window, cx)
                        })),
                ),
            )
            .children(
                self.form
                    .roots
                    .iter()
                    .map(|row| self.render_directory_row(row, disabled, cx)),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_directory_row(
        &self,
        row: &DirectoryRow,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id;
        let mount = self.mount_receipt.clone();
        div()
            .id(("file-search-root", id))
            .flex()
            .gap_2()
            .items_center()
            .child(Label::new("Root"))
            .child(
                div().flex_1().min_w(px(0.0)).child(
                    Input::new(&row.input)
                        .readonly(disabled)
                        .aria_label("Search directory"),
                ),
            )
            .child(
                Button::new("remove")
                    .label("Remove")
                    .tab_stop(true)
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.form.scope != RootScope::Directory
                            || !view.form_gesture_current(&mount, window, cx)
                        {
                            return;
                        }
                        let Some(index) = view.form.roots.iter().position(|row| row.id == id)
                        else {
                            return;
                        };
                        view.form.roots.remove(index);
                        if view.form.roots.is_empty() {
                            view.push_directory_row(String::new(), window, cx);
                        }
                        view.invalidate("Search roots changed. Search again.", cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::picker_delivery_current;
    use crate::gpui_frontend::utility_mount::MountOwner;

    #[test]
    fn directory_picker_rejects_replaced_mount_attempt_and_draft() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        assert!(picker_delivery_current(&mount, 7, 7, true, true));
        assert!(!picker_delivery_current(&mount, 7, 8, true, true));
        assert!(!picker_delivery_current(&mount, 7, 7, false, true));
        assert!(!picker_delivery_current(&mount, 7, 7, true, false));
        owner.attach();
        assert!(!picker_delivery_current(&mount, 7, 7, true, true));
    }
}
