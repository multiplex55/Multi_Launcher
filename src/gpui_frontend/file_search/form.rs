use super::*;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::file_search::request::resolve_valid_roots;

pub(super) struct SearchForm {
    pub(super) scope: RootScope,
    pub(super) match_options: MatchOptions,
    roots: Vec<DirectoryRow>,
    directory_check: DirectoryCheck,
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
    valid: Option<bool>,
    _subscription: Subscription,
}

#[derive(Default)]
struct DirectoryCheck {
    revision: u64,
    running: bool,
}

impl DirectoryCheck {
    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn begin(&mut self) -> Option<u64> {
        if self.running { return None; }
        self.running = true;
        Some(self.revision)
    }

    fn finish(&mut self, revision: u64, issued: &utility_mount::MountReceipt,
        current: &utility_mount::MountReceipt, visible: bool) -> bool {
        self.running = false;
        visible && revision == self.revision && issued.is_current() && issued.matches(current)
    }
}

fn valid_directory(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && PathBuf::from(value).canonicalize().is_ok_and(|path| path.is_dir())
}

fn only_invalid_directories(scope: RootScope, mut states: impl Iterator<Item = Option<bool>>) -> bool {
    // Pending checks must not block submission to the authoritative validator.
    scope == RootScope::Directory && states.all(|valid| valid == Some(false))
}

impl SearchForm {
    pub(super) fn search_available(&self, term: &str) -> bool {
        !term.trim().is_empty() && match self.scope {
            RootScope::Global => self.global_request.is_some()
                || self.global_roots.as_ref().is_none_or(|roots| !roots.is_empty()),
            RootScope::Directory => !only_invalid_directories(self.scope, self.roots.iter().map(|row| row.valid)),
        }
    }

    pub(super) fn new(settings: &FileSearchSettings) -> Self {
        Self {
            scope: RootScope::Global,
            match_options: MatchOptions {
                case_sensitive: settings.case_sensitive,
                include_hidden: settings.include_hidden_files,
            },
            roots: Vec::new(),
            directory_check: DirectoryCheck::default(),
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
    pub(super) fn directory_input_state(&self, window: &Window, cx: &App) -> (bool, bool) {
        if self.form.scope != RootScope::Directory {
            return (false, false);
        }
        let focused = self.form.roots.iter().any(|row| row.input.focus_handle(cx).is_focused(window));
        let composing = self.form.roots.iter().any(|row| row.input.read(cx).has_active_composition());
        (focused, composing)
    }

    pub(super) fn focus_directory_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.scope != RootScope::Directory {
            return;
        }
        if self.form.roots.is_empty() {
            self.push_directory_row(String::new(), window, cx);
            self.queue_directory_check(cx);
            cx.notify();
        }
        if let Some(row) = self.form.roots.first() {
            row.input.focus_handle(cx).focus(window, cx);
        }
    }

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
        let focus = self.jump_handle(id, cx);
        let checkbox = Checkbox::new(id).accessibility_label(label).checked(checked)
            .when_some(focus.as_ref(), |checkbox, focus| checkbox.track_focus(focus).tab_stop(true).min_h(px(26.)))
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
                .child(indicator).child(Label::new(label)));
        let Some(focus) = focus else { return checkbox.into_any_element() };
        self.jump_wrap(checkbox, id, label, multi_launcher::launcher::jump_mode::TargetKind::Checkbox, &focus, None, cx)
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
                    if let Some(row) = view.form.roots.iter_mut().find(|row| row.id == id) {
                        row.valid = None;
                    }
                    view.queue_directory_check(cx);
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
            valid: None,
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
        self.queue_directory_check(cx);
    }

    fn checking_directories(&self) -> bool {
        self.open && !self.rehosting && self.mount_receipt.is_current()
            && self.form.scope == RootScope::Directory
    }

    fn queue_directory_check(&mut self, cx: &mut Context<Self>) {
        self.form.directory_check.invalidate();
        self.drive_directory_check(cx);
    }

    // Only one filesystem batch may run. Changes while it runs leave the latest
    // draft in the fields, so intermediate keystrokes never queue more jobs.
    fn drive_directory_check(&mut self, cx: &mut Context<Self>) {
        if !self.checking_directories() || !self.form.roots.iter().any(|row| row.valid.is_none()) {
            return;
        }
        let Some(revision) = self.form.directory_check.begin() else { return; };
        let mount = self.mount_receipt.clone();
        let pending: Vec<_> = self.form.roots.iter().filter(|row| row.valid.is_none())
            .map(|row| (row.id, row.input.read(cx).value().to_string())).collect();
        let task = cx.background_executor().spawn(async move {
            pending.into_iter().map(|(id, value)| {
                let valid = valid_directory(&value);
                (id, value, valid)
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |view, cx| {
            let checks = task.await;
            let _ = view.update(cx, |view, cx| {
                let visible = view.checking_directories();
                if view.form.directory_check.finish(revision, &mount, &view.mount_receipt, visible) {
                    for (row, (id, value, valid)) in view.form.roots.iter_mut()
                        .filter(|row| row.valid.is_none()).zip(checks)
                    {
                        if row.id == id && row.input.read(cx).value().as_str() == value {
                            row.valid = Some(valid);
                        }
                    }
                    cx.notify();
                }
                view.drive_directory_check(cx);
            });
        }).detach();
    }

    pub(super) fn set_directory_readonly(&mut self, value: bool, cx: &mut Context<Self>) {
        for row in &self.form.roots {
            row.input
                .update(cx, |input, cx| input.set_readonly(value, cx));
        }
    }

    pub(super) fn refresh_scope_roots(&mut self, cx: &mut Context<Self>) {
        for row in &mut self.form.roots { row.valid = None; }
        self.queue_directory_check(cx);
        self.refresh_global_roots(cx);
    }

    fn refresh_global_roots(&mut self, cx: &mut Context<Self>) {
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
                            view.queue_directory_check(cx);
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
                        self.jump_button(Self::search_choice(id, scope == choice, cx)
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
                                view.refresh_scope_roots(cx);
                                cx.notify();
                            })), id, label, !disabled, cx)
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
                                self.jump_button(Button::new("file-search-global-list")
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
                                    })), "global-roots", "Global root list", true, cx),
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
            .when(self.form.roots.len() == 1, |panel| panel.flex_row().flex_wrap().items_center())
            .gap_1()
            .child(
                div().flex().child(
                    self.jump_button(Button::new("file-search-add-root")
                        .label("Add folder…")
                        .tab_stop(true)
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.choose_directory_root(&mount, window, cx)
                        })), "add-root", "Add folder", !disabled, cx),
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
        let palette = appearance::current(cx).palette;
        let (status, color) = match row.valid {
            Some(true) => ("valid", palette.success),
            Some(false) => ("invalid", palette.error),
            None => ("Checking…", palette.primary_text),
        };
        div()
            .id(("file-search-root", id))
            .flex()
            .when(self.form.roots.len() == 1, |row| row.flex_1().min_w(px(300.0)))
            .gap_2()
            .items_center()
            .child(Label::new("Root"))
            .child(
                div().flex_1().min_w(px(0.0)).child(
                    self.jump_input(Input::new(&row.input)
                        .readonly(disabled)
                        .aria_label("Search directory"), &format!("root/{id}/path"), "Root path", &row.input, !disabled, cx),
                ),
            )
            .child(div().id("validity").role(Role::Status)
                .aria_label(format!("Search directory {status}"))
                .text_color(appearance::to_hsla(color)).child(status))
            .child(
                self.jump_button(Button::new("remove")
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
                        view.queue_directory_check(cx);
                        view.invalidate("Search roots changed. Search again.", cx);
                        cx.notify();
                    })), &format!("root/{id}/remove"), "Remove root", !disabled, cx),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{DirectoryCheck, RootScope, only_invalid_directories, picker_delivery_current, valid_directory};
    use crate::gpui_frontend::utility_mount::MountOwner;

    #[test]
    fn directory_status_checks_trimmed_canonical_directory_not_file_or_missing_path() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("Café Selected");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("test.txt");
        std::fs::write(&file, b"fixture").unwrap();
        assert!(valid_directory(&format!("  {}  ", dir.display())));
        assert!(!valid_directory(&file.to_string_lossy()));
        assert!(!valid_directory(&format!("{}x", dir.display())));
        assert!(!valid_directory("   "));
    }

    #[test]
    fn directory_status_coalesces_changes_and_rejects_stale_scope_mount_or_close() {
        let owner = MountOwner::default();
        let first = owner.attach();
        let mut checks = DirectoryCheck::default();
        let issued = checks.begin().unwrap();
        for _ in 0..20 {
            checks.invalidate();
            assert_eq!(checks.begin(), None);
        }
        assert!(!checks.finish(issued, &first, &first, true));
        let current = checks.begin().unwrap();
        assert!(!checks.finish(current, &first, &first, false));
        let old = checks.begin().unwrap();
        let second = owner.attach();
        assert!(!checks.finish(old, &first, &second, true));
        let latest = checks.begin().unwrap();
        assert!(checks.finish(latest, &second, &second, true));
    }

    #[test]
    fn search_button_requires_text_and_distinguishes_pending_from_empty_global_roots() {
        let mut form = super::SearchForm::new(&Default::default());
        assert!(!form.search_available("  \t"));
        assert!(form.search_available("needle"));
        form.global_roots = Some(Vec::new());
        assert!(!form.search_available("needle"));
        form.global_request = Some(MountOwner::default().attach());
        assert!(form.search_available("needle"));
        assert!(!form.search_available(""));
        form.global_request = None;
        form.global_roots = Some(vec!["root".into()]);
        assert!(form.search_available(" needle "));
        assert!(!form.search_available("  "));
        form.scope = RootScope::Directory;
        assert!(!form.search_available("needle"));
    }

    #[test]
    fn directory_status_blocks_search_only_for_known_invalid_directory_roots() {
        let invalid = Some(false);
        assert!(only_invalid_directories(RootScope::Directory, [invalid, invalid].into_iter()));
        assert!(!only_invalid_directories(RootScope::Directory, [invalid, None].into_iter()));
        assert!(!only_invalid_directories(RootScope::Directory, [invalid, Some(true)].into_iter()));
        assert!(!only_invalid_directories(RootScope::Global, [invalid].into_iter()));
    }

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
