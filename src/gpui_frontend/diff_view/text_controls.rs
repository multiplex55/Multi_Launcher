//! Navigation and display controls for a committed text comparison.
use super::*;
use multi_launcher::diff::text_compare::{
    FindScope, MAX_ROW_PROJECTION_CONTEXT, RowProjectionMode,
};

mod annotations;

pub(super) struct FindInput {
    pub(super) input: Entity<InputState>,
    pub(super) target: Option<TextNavigationTarget>,
    _subscription: Subscription,
}

impl FindInput {
    pub(super) fn new(window: &mut Window, cx: &mut Context<DiffView>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in comparison"));
        let subscription = cx.subscribe(&input, |view, input, event: &InputEvent, cx| {
            if !view.open
                || view.rehosting
                || !view.receipt.is_current()
                || input.entity_id() != view.find.input.entity_id()
            {
                return;
            }
            let Some(target) = view
                .find
                .target
                .filter(|target| view.text_control_target() == Some(*target))
            else {
                return;
            };
            let Some(comparison) = view.comparisons.get_mut(&target.id) else {
                return;
            };
            match event {
                InputEvent::Change => {
                    comparison.model.find_query = input.read(cx).value().to_string();
                    comparison.model.refresh_find();
                }
                InputEvent::PressEnter { shift, .. }
                    if !input.read(cx).has_active_composition() =>
                {
                    comparison.model.navigate_find(!*shift);
                    comparison.reveal_requested_row();
                }
                _ => return,
            }
            cx.notify();
        });
        Self {
            input,
            target: None,
            _subscription: subscription,
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    OpenFind,
    CloseFind,
    Find(bool),
    FindScope(FindScope),
    FindCase,
    FindProjection,
    Navigate(NavigationDirection),
    Intraline(NavigationDirection),
    Bookmark(bool),
    ToggleBookmark,
    Option(TextOption),
    Whitespace,
    LineEndings,
    Details,
    DetailsHeight(isize),
    Sync,
    SyncVertical,
    SyncHorizontal,
    IgnoreWhitespace,
    Projection(RowProjectionMode),
    Context(isize),
    Annotation(annotations::Action, annotations::Receipt),
}

fn menu_item(
    label: impl Into<SharedString>,
    action: Action,
    checked: Option<bool>,
    enabled: bool,
    owner: WeakEntity<DiffView>,
    mount: MountIdentity,
    target: TextNavigationTarget,
) -> PopupMenuItem {
    let item = PopupMenuItem::new(label).disabled(!enabled);
    let item = if let Some(checked) = checked {
        item.checked(checked)
    } else {
        item
    };
    item.on_click(move |_, window, app| {
        let owner = owner.clone();
        window.defer(app, move |window, app| {
            let _ = owner.update(app, |view, cx| {
                view.text_action(mount, target, action, window, cx);
            });
        });
    })
}

impl DiffView {
    pub(super) fn text_control_target(&self) -> Option<TextNavigationTarget> {
        if self.rehosting
            || self.folder_rules.is_some()
            || self.running.get()
            || self.pending.is_some()
            || self.path_request.is_some()
            || self.picker_pending()
            || !matches!(
                &self.workspace.current_view.view,
                DomainView::TextCompare(_)
            )
        {
            return None;
        }
        let id = self.current_view_id();
        self.comparisons.get(&id)?.control_target(id)
    }

    fn text_action(
        &mut self,
        mount: MountIdentity,
        target: TextNavigationTarget,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.callback_current(mount, window, cx)
            || self.composing(cx)
            || self.text_control_target() != Some(target)
        {
            return false;
        }
        let Some(comparison) = self.comparisons.get_mut(&target.id) else {
            return false;
        };
        let mut compare = false;
        match action {
            Action::OpenFind => {
                comparison.model.find_open = true;
                let query = comparison.model.find_query.clone();
                self.find.target = Some(target);
                self.find
                    .input
                    .update(cx, |input, cx| input.set_value(query, window, cx));
                self.find.input.focus_handle(cx).focus(window, cx);
            }
            Action::CloseFind => {
                comparison.model.find_open = false;
                self.find.target = None;
            }
            Action::Find(forward) => {
                comparison.model.navigate_find(forward);
                comparison.reveal_requested_row();
            }
            Action::FindScope(scope) => {
                comparison.model.find_scope = scope;
                comparison.model.refresh_find();
            }
            Action::FindCase => {
                comparison.model.find_case_sensitive = !comparison.model.find_case_sensitive;
                comparison.model.refresh_find();
            }
            Action::FindProjection => {
                comparison.model.find_projection_only = !comparison.model.find_projection_only;
                comparison.model.refresh_find();
            }
            Action::Navigate(direction) => comparison.navigate(direction),
            Action::Intraline(direction) => {
                comparison.model.navigate_intraline(direction);
                comparison.reveal_requested_row();
            }
            Action::Bookmark(forward) => match comparison.model.navigate_bookmark(forward) {
                Ok(()) => comparison.reveal_requested_row(),
                Err(error) => comparison.model.annotation_notice = Some(error),
            },
            Action::ToggleBookmark => {
                let model = &mut comparison.model;
                model.annotation_notice = Some(match model.toggle_bookmark_at_selection() {
                    Ok(true) => "Bookmark added.".into(),
                    Ok(false) => "Bookmark removed.".into(),
                    Err(error) => error,
                });
            }
            Action::Option(option) => comparison.toggle_option(option),
            Action::Whitespace => {
                comparison.model.visible_whitespace = !comparison.model.visible_whitespace
            }
            Action::LineEndings => {
                comparison.model.visible_line_endings = !comparison.model.visible_line_endings
            }
            Action::Details => {
                comparison.model.text_details_open = !comparison.model.text_details_open
            }
            Action::DetailsHeight(delta) => {
                let height = comparison.model.text_details_height + delta as f32;
                comparison.model.text_details_height = height.clamp(72.0, 400.0);
            }
            Action::Sync => {
                let count = comparison.projected_rows().len();
                let wrap = comparison.model.wrap;
                let scroll = &mut comparison.model.scroll;
                let sync = !(scroll.sync_vertical && scroll.sync_horizontal);
                if scroll.sync_vertical != sync {
                    comparison
                        .viewport
                        .align_vertical(sync, scroll.active_driver, wrap, count);
                }
                scroll.set_sync(sync, sync);
            }
            Action::SyncVertical => {
                let count = comparison.projected_rows().len();
                let wrap = comparison.model.wrap;
                let scroll = &mut comparison.model.scroll;
                comparison.viewport.align_vertical(
                    !scroll.sync_vertical,
                    scroll.active_driver,
                    wrap,
                    count,
                );
                scroll.set_sync(!scroll.sync_vertical, scroll.sync_horizontal);
            }
            Action::SyncHorizontal => {
                let scroll = &mut comparison.model.scroll;
                scroll.set_sync(scroll.sync_vertical, !scroll.sync_horizontal);
            }
            Action::IgnoreWhitespace => {
                let ignore = !comparison.model.rules.ignore_all_whitespace;
                comparison.model.set_ignore_all_whitespace(ignore);
                compare = true;
            }
            Action::Projection(mode) => {
                comparison
                    .model
                    .set_row_projection(mode, comparison.model.projection_context);
                comparison.viewport.invalidate();
                comparison.reveal_requested_row();
            }
            Action::Context(delta) => {
                let context = comparison
                    .model
                    .projection_context
                    .saturating_add_signed(delta)
                    .min(MAX_ROW_PROJECTION_CONTEXT);
                comparison
                    .model
                    .set_row_projection(comparison.model.projection_mode, context);
                comparison.viewport.invalidate();
                comparison.reveal_requested_row();
            }
            Action::Annotation(action, receipt) => {
                compare = annotations::apply(comparison, receipt, action);
            }
        }
        if compare {
            self.poll_text_comparison(target, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn poll_text_comparison(
        &self,
        target: TextNavigationTarget,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(32))
                    .await;
                let Ok(waiting) = owner.update(cx, |view, cx| {
                    let Some(comparison) = view.comparisons.get_mut(&target.id) else {
                        return false;
                    };
                    let model = &mut comparison.model;
                    if [model.left.source_id(), model.right.source_id()] != target.sources
                        || [model.left.revision, model.right.revision] != target.revisions
                    {
                        return false;
                    }
                    model.poll();
                    let waiting = model.recalculating;
                    if !waiting {
                        comparison.viewport.invalidate();
                        comparison.reveal_requested_row();
                    }
                    cx.notify();
                    waiting
                }) else {
                    break;
                };
                if !waiting {
                    break;
                }
            }
        })
        .detach();
    }

    fn text_button(
        &self,
        label: &'static str,
        action: Action,
        selected: bool,
        enabled: bool,
        target: TextNavigationTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mount = self.mount;
        Button::new(SharedString::from(format!("diff-text-control-{label}")))
            .label(label)
            .small()
            .tab_stop(true)
            .selected(selected)
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.text_action(mount, target, action, window, cx);
            }))
            .into_any_element()
    }

    pub(super) fn render_text_controls(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(target) = self.text_control_target() else {
            return Vec::new();
        };
        let model = &self.comparisons[&target.id].model;
        let mount = self.mount;
        let owner = cx.weak_entity();
        let more_owner = owner.clone();
        let view_owner = owner.clone();
        let differences = model
            .comparison
            .as_ref()
            .is_some_and(|c| !c.navigation.all_difference_rows.is_empty());
        let intraline = model
            .comparison
            .as_ref()
            .is_some_and(|c| !c.navigation.intraline_ranges.is_empty());
        let annotations = annotations::Menu::capture(model);
        let view_items = [
            (
                "Wrap",
                Action::Option(TextOption::Wrap),
                Some(model.wrap),
                true,
            ),
            (
                "Syntax",
                Action::Option(TextOption::Syntax),
                Some(model.syntax),
                model.large_file_tier.syntax_enabled(),
            ),
            (
                "Sync vertical",
                Action::SyncVertical,
                Some(model.scroll.sync_vertical),
                true,
            ),
            (
                "Sync horizontal",
                Action::SyncHorizontal,
                Some(model.scroll.sync_horizontal),
                true,
            ),
            (
                "Visible whitespace",
                Action::Whitespace,
                Some(model.visible_whitespace),
                true,
            ),
            (
                "Line endings",
                Action::LineEndings,
                Some(model.visible_line_endings),
                model.visible_whitespace,
            ),
            (
                "Text details",
                Action::Details,
                Some(model.text_details_open),
                true,
            ),
            (
                "All rows",
                Action::Projection(RowProjectionMode::All),
                Some(model.projection_mode == RowProjectionMode::All),
                true,
            ),
            (
                "Differences only",
                Action::Projection(RowProjectionMode::DifferencesOnly),
                Some(model.projection_mode == RowProjectionMode::DifferencesOnly),
                true,
            ),
            (
                "Identical only",
                Action::Projection(RowProjectionMode::IdenticalOnly),
                Some(model.projection_mode == RowProjectionMode::IdenticalOnly),
                true,
            ),
            (
                "Less context",
                Action::Context(-1),
                None,
                model.projection_mode == RowProjectionMode::DifferencesOnly
                    && model.projection_context > 0,
            ),
            (
                "More context",
                Action::Context(1),
                None,
                model.projection_mode == RowProjectionMode::DifferencesOnly
                    && model.projection_context < MAX_ROW_PROJECTION_CONTEXT,
            ),
            (
                "Ignore whitespace differences",
                Action::IgnoreWhitespace,
                Some(model.rules.ignore_all_whitespace),
                true,
            ),
        ];
        let mut controls = vec![
            self.text_button("Find", Action::OpenFind, model.find_open, true, target, cx),
            self.text_button(
                "Previous bookmark",
                Action::Bookmark(false),
                false,
                true,
                target,
                cx,
            ),
            self.text_button(
                "Next bookmark",
                Action::Bookmark(true),
                false,
                true,
                target,
                cx,
            ),
            self.text_button(
                "Toggle bookmark",
                Action::ToggleBookmark,
                false,
                model.has_fresh_source_selection(),
                target,
                cx,
            ),
            self.text_button(
                "Sync Scroll",
                Action::Sync,
                model.scroll.sync_vertical && model.scroll.sync_horizontal,
                true,
                target,
                cx,
            ),
        ];
        controls.push(
            Button::new("diff-text-view-menu")
                .label("View ▾")
                .small()
                .tab_stop(true)
                .dropdown_menu(move |mut menu, _, _| {
                    let item = |label, action, checked, enabled| {
                        menu_item(
                            label,
                            action,
                            checked,
                            enabled,
                            view_owner.clone(),
                            mount,
                            target,
                        )
                    };
                    for (label, action, checked, enabled) in view_items {
                        menu = menu.item(item(label, action, checked, enabled));
                    }
                    menu
                })
                .into_any_element(),
        );
        controls.push(
            Button::new("diff-text-more-menu")
                .label("More ▾")
                .small()
                .tab_stop(true)
                .dropdown_menu(move |mut menu, _, _| {
                    for (label, action, enabled) in [
                        (
                            "First difference",
                            Action::Navigate(NavigationDirection::First),
                            differences,
                        ),
                        (
                            "Last difference",
                            Action::Navigate(NavigationDirection::Last),
                            differences,
                        ),
                        (
                            "Previous intraline difference",
                            Action::Intraline(NavigationDirection::Previous),
                            intraline,
                        ),
                        (
                            "Next intraline difference",
                            Action::Intraline(NavigationDirection::Next),
                            intraline,
                        ),
                    ] {
                        menu = menu.item(menu_item(
                            label,
                            action,
                            None,
                            enabled,
                            more_owner.clone(),
                            mount,
                            target,
                        ));
                    }
                    annotations::append_menu(menu, &annotations, more_owner.clone(), mount, target)
                })
                .into_any_element(),
        );
        controls
    }

    pub(super) fn render_text_find(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let target = self.text_control_target()?;
        let model = &self.comparisons.get(&target.id)?.model;
        if !model.find_open || self.find.target != Some(target) {
            return None;
        }
        let mount = self.mount;
        let owner = cx.weak_entity();
        let scope = model.find_scope;
        let scope_label = match scope {
            FindScope::Both => "Both panes",
            FindScope::CurrentSide => "Current pane",
            FindScope::Left => "Left pane",
            FindScope::Right => "Right pane",
        };
        let count = model.find_matches.len();
        let match_label = model.current_find_match.map_or_else(
            || format!("{count} matches"),
            |i| format!("{} of {count} matches", i + 1),
        );
        Some(
            div()
                .id("diff-text-find")
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    Input::new(&self.find.input)
                        .small()
                        .aria_label("Find in comparison")
                        .w(px(180.)),
                )
                .child(
                    Button::new("diff-find-scope")
                        .label(scope_label)
                        .small()
                        .dropdown_menu(move |mut menu, _, _| {
                            for (label, value) in [
                                ("Both panes", FindScope::Both),
                                ("Current pane", FindScope::CurrentSide),
                                ("Left pane", FindScope::Left),
                                ("Right pane", FindScope::Right),
                            ] {
                                menu = menu.item(menu_item(
                                    label,
                                    Action::FindScope(value),
                                    Some(scope == value),
                                    true,
                                    owner.clone(),
                                    mount,
                                    target,
                                ));
                            }
                            menu
                        }),
                )
                .child(self.text_button(
                    "Match case",
                    Action::FindCase,
                    model.find_case_sensitive,
                    true,
                    target,
                    cx,
                ))
                .child(self.text_button(
                    "Visible rows only",
                    Action::FindProjection,
                    model.find_projection_only,
                    true,
                    target,
                    cx,
                ))
                .child(self.text_button(
                    "Previous match",
                    Action::Find(false),
                    false,
                    count > 0,
                    target,
                    cx,
                ))
                .child(self.text_button(
                    "Next match",
                    Action::Find(true),
                    false,
                    count > 0,
                    target,
                    cx,
                ))
                .child(Label::new(match_label))
                .child(self.text_button("Close find", Action::CloseFind, false, true, target, cx))
                .into_any_element(),
        )
    }

    pub(super) fn render_text_details(&self, id: u64, cx: &Context<Self>) -> Option<AnyElement> {
        let comparison = self.comparisons.get(&id)?;
        let model = &comparison.model;
        if !model.text_details_open {
            return None;
        }
        let target = self.text_control_target()?;
        let row = model
            .current_row
            .and_then(|i| model.comparison.as_ref()?.rows.get(i));
        let texts = [
            row.and_then(|r| r.left)
                .and_then(|i| comparison.lines[0].get(i))
                .and_then(|range| model.left.source().get(range.clone()))
                .unwrap_or(""),
            row.and_then(|r| r.right)
                .and_then(|i| comparison.lines[1].get(i))
                .and_then(|range| model.right.source().get(range.clone()))
                .unwrap_or(""),
        ];
        Some(
            div()
                .id("diff-text-details")
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Text details"))
                        .child(self.text_button(
                            "Smaller",
                            Action::DetailsHeight(-20),
                            false,
                            true,
                            target,
                            cx,
                        ))
                        .child(self.text_button(
                            "Larger",
                            Action::DetailsHeight(20),
                            false,
                            true,
                            target,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .h(px(model.text_details_height))
                        .min_h(px(0.))
                        .children(texts.into_iter().enumerate().map(|(side, text)| {
                            div()
                                .id(("diff-text-details-side", side))
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_y_scroll()
                                .overflow_x_scroll()
                                .child(Label::new(text.to_owned()))
                        })),
                )
                .into_any_element(),
        )
    }

    pub(super) fn open_text_find(
        &mut self,
        mount: MountIdentity,
        target: TextNavigationTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.text_action(mount, target, Action::OpenFind, window, cx)
    }
}
