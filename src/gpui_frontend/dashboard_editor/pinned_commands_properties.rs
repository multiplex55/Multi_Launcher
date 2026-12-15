use super::*;
use super::jump::PinnedControl;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, IconName};
use multi_launcher::dashboard::checked_editor::PinnedCommandsProperty;
use multi_launcher::dashboard::widgets::{
    PinnedCommandsConfig, PinnedLayout, pinned_settings_choices,
};
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CatalogRevision {
    pub(super) actions: u64,
    pub(super) favorites: u64,
}

#[derive(Clone)]
pub(super) struct Catalog {
    pub(super) revision: CatalogRevision,
    pub(super) choices: Arc<[(String, String)]>,
}

impl Catalog {
    fn caption(&self, key: &str) -> String {
        self.choices
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map_or_else(|| key.to_owned(), |(_, label)| label.clone())
    }

    fn first(&self) -> Option<&str> {
        self.choices.first().map(|(key, _)| key.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct RowToken(pub(super) u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct JumpIdentity {
    pub(super) slot: SlotToken,
    pub(super) selection_epoch: u64,
    pub(super) rows: Vec<RowToken>,
    pub(super) catalog: Option<CatalogRevision>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    token: RowToken,
    key: String,
}

#[derive(Default)]
pub(super) struct State {
    pub(super) catalog: Option<Catalog>,
    subscription: Option<super::super::dashboard::PinnedChoicesSubscription>,
    rows: HashMap<SlotToken, Vec<Row>>,
    next_row: u64,
    selection_epoch: u64,
}

impl State {
    pub(super) fn reset_rows(&mut self) {
        self.rows.clear();
        self.selection_changed();
    }

    pub(super) fn selection_changed(&mut self) {
        self.selection_epoch = self.selection_epoch.wrapping_add(1);
        self.subscription = None;
        self.catalog = None;
    }

    fn allocate(&mut self, key: String) -> Option<Row> {
        self.next_row = self.next_row.checked_add(1)?;
        Some(Row {
            token: RowToken(self.next_row),
            key,
        })
    }

    fn matching_rows(&self, slot: SlotToken, action_ids: &[String]) -> Option<&[Row]> {
        self.rows
            .get(&slot)
            .map(Vec::as_slice)
            .filter(|rows| rows.iter().map(|row| &row.key).eq(action_ids))
    }

    fn sync_rows(&mut self, slot: SlotToken, action_ids: &[String]) -> bool {
        if self.matching_rows(slot, action_ids).is_some() {
            return true;
        }
        let mut rows = Vec::with_capacity(action_ids.len());
        for key in action_ids {
            let Some(row) = self.allocate(key.clone()) else {
                return false;
            };
            rows.push(row);
        }
        self.rows.insert(slot, rows);
        true
    }
}

#[derive(IntoElement)]
pub(super) struct Properties {
    pub(super) editor: WeakEntity<Editor>,
    pub(super) disabled: bool,
}

impl RenderOnce for Properties {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.editor
            .update(app, |editor, cx| {
                editor.render_pinned_commands_properties(self.disabled, cx)
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[derive(Clone)]
enum Edit {
    Replace(Row, String),
    Remove(Row),
    Add,
    Layout(PinnedLayout),
    Seed,
    Reset,
}

#[derive(Clone)]
struct Receipt {
    editor: WeakEntity<Editor>,
    slot: SlotToken,
    revision: u64,
    selection_epoch: u64,
    mount: utility_mount::MountReceipt,
    catalog: Option<CatalogRevision>,
}

#[derive(Clone)]
struct MenuOpening {
    host: HostAuthority,
    trigger: FocusHandle,
}

impl Receipt {
    fn current(&self, view: &Editor) -> bool {
        view.open
            && view.selected == Some(self.slot)
            && view.revision == self.revision
            && view.pinned_commands.selection_epoch == self.selection_epoch
            && view.mount_is_current(&self.mount)
            && !view.busy
            && !view.unverified
            && !view.rehosting
    }

    fn deliver_menu(
        self,
        edit: Edit,
        opening: MenuOpening,
        menu_focus: Option<FocusHandle>,
        retries: u8,
        window: &mut Window,
        app: &mut App,
    ) {
        let mut edit = Some(edit);
        let wait = self
            .editor
            .update(app, |view, cx| {
                if !self.current(view)
                    || !window.is_window_active()
                    || !opening.host.owns(view, window)
                    || opening
                        .host
                        .visibility
                        .request_revision
                        .load(Ordering::Acquire)
                        != opening.host.visibility_revision
                    || window.has_active_dialog(cx)
                {
                    return false;
                }
                let contexts = window.context_stack();
                if context_stack_has_primary(&contexts, "PopupMenu") {
                    return menu_focus.is_some() && window.focused(cx) == menu_focus;
                }
                if context_stack_has_primary(&contexts, "Dialog")
                    || context_stack_has_primary(&contexts, "AlertDialog")
                {
                    return false;
                }
                if opening.trigger.is_focused(window)
                    && let Some(edit) = edit.take()
                    && view.current(window, cx)
                {
                    view.apply_pinned_commands_edit(&self, edit, window, cx);
                }
                false
            })
            .unwrap_or(false);
        if wait
            && retries > 0
            && let Some(edit) = edit
        {
            window.on_next_frame(move |window, app| {
                self.deliver_menu(edit, opening, menu_focus, retries - 1, window, app)
            });
        }
    }
}

impl Editor {
    fn pinned_catalog_revision(&self, cx: &App) -> Option<CatalogRevision> {
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        Some(CatalogRevision {
            actions: root.search_catalog.canonical_revision,
            favorites: root.dashboard_source.pinned_choice_revision()?,
        })
    }

    fn refresh_pinned_commands_catalog(&mut self, cx: &App) {
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        if self.pinned_commands.subscription.is_none() {
            self.pinned_commands.subscription =
                Some(root.dashboard_source.subscribe_pinned_choices());
        }
        let Some((favorites_revision, favorites)) = root.dashboard_source.pinned_choice_favorites()
        else {
            return;
        };
        let revision = CatalogRevision {
            actions: root.search_catalog.canonical_revision,
            favorites: favorites_revision,
        };
        if self
            .pinned_commands
            .catalog
            .as_ref()
            .is_some_and(|catalog| catalog.revision == revision)
        {
            return;
        }
        self.pinned_commands.catalog = Some(Catalog {
            revision,
            choices: pinned_settings_choices(&root.search_catalog.canonical_saved, &favorites)
                .into(),
        });
    }

    pub(super) fn schedule_pinned_commands_activation(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.selected else {
            return;
        };
        let Some(Ok(_)) = self.pinned_commands_config(slot) else {
            return;
        };
        let receipt = self.pinned_commands_receipt(slot, cx);
        window.defer(cx, move |window, app| {
            let _ = receipt.editor.update(app, |view, cx| {
                if receipt.current(view) {
                    view.activate_pinned_commands_properties(window, cx);
                }
            });
        });
    }

    fn pinned_commands_config(
        &self,
        token: SlotToken,
    ) -> Option<Result<PinnedCommandsConfig, serde_json::Error>> {
        let draft = self.draft.as_ref()?.try_lock().ok()?;
        let slot = &draft.slots().iter().find(|slot| slot.token == token)?.slot;
        (slot.widget == "pinned_commands").then(|| {
            if slot.settings.is_null() {
                Ok(PinnedCommandsConfig::default())
            } else {
                serde_json::from_value(slot.settings.clone())
            }
        })
    }

    pub(super) fn pinned_jump_identity(&self, slot: SlotToken, cx: &App) -> Option<JumpIdentity> {
        let config = self.pinned_commands_config(slot)?.ok()?;
        let state = &self.pinned_commands;
        let rows = state.matching_rows(slot, &config.action_ids)?;
        Some(JumpIdentity {
            slot,
            selection_epoch: state.selection_epoch,
            rows: rows.iter().map(|row| row.token).collect(),
            catalog: state.catalog.as_ref().map(|catalog| catalog.revision)
                .filter(|revision| Some(*revision) == self.pinned_catalog_revision(cx)),
        })
    }

    fn pinned_commands_receipt(&self, slot: SlotToken, cx: &Context<Self>) -> Receipt {
        Receipt {
            editor: cx.weak_entity(),
            slot,
            revision: self.revision,
            selection_epoch: self.pinned_commands.selection_epoch,
            mount: self.mount.clone(),
            catalog: self
                .pinned_commands
                .catalog
                .as_ref()
                .map(|catalog| catalog.revision),
        }
    }

    pub(in crate::gpui_frontend) fn activate_pinned_commands_properties(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.selected else {
            return;
        };
        let Some(Ok(config)) = self.pinned_commands_config(slot) else {
            return;
        };
        let interactive = self.open
            && !self.busy
            && !self.unverified
            && self.current(window, cx)
            && !window.has_active_dialog(cx);
        if !interactive && self.pinned_commands.subscription.is_none() {
            return;
        }
        // A catalog publication can arrive while a menu owns focus. Refresh
        // the projection so the next menu has current options, but leave the
        // draft and its row receipts alone until the editor owns interaction.
        self.refresh_pinned_commands_catalog(cx);
        if !interactive {
            cx.notify();
            return;
        }
        if !self.pinned_commands.sync_rows(slot, &config.action_ids) {
            return;
        }
        if config.action_ids.is_empty() {
            let receipt = self.pinned_commands_receipt(slot, cx);
            self.apply_pinned_commands_edit(&receipt, Edit::Seed, window, cx);
        }
        cx.notify();
    }

    fn apply_pinned_commands_edit(
        &mut self,
        receipt: &Receipt,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !receipt.current(self) {
            return false;
        }
        let reset = matches!(edit, Edit::Reset);
        let removing_focus = matches!(&edit, Edit::Remove(row)
            if self.pinned_remove_focused(row.token, window));
        let config = match self.pinned_commands_config(receipt.slot) {
            Some(Ok(config)) => config,
            Some(Err(_)) if reset => PinnedCommandsConfig::default(),
            _ => return false,
        };
        let mut rows = match self
            .pinned_commands
            .matching_rows(receipt.slot, &config.action_ids)
        {
            Some(rows) => rows.to_vec(),
            None if reset => Vec::new(),
            None => return false,
        };
        let choice = |catalog: &Catalog| {
            receipt.catalog == Some(catalog.revision)
                && self.pinned_catalog_revision(cx) == receipt.catalog
        };
        let property = match edit {
            Edit::Replace(row, chosen) => {
                let Some(catalog) = self
                    .pinned_commands
                    .catalog
                    .as_ref()
                    .filter(|catalog| choice(catalog))
                else {
                    return false;
                };
                if !catalog.choices.iter().any(|(key, _)| key == &chosen) {
                    return false;
                }
                let Some(index) = rows.iter().position(|current| current == &row) else {
                    return false;
                };
                rows[index].key = chosen.clone();
                PinnedCommandsProperty::Replace {
                    index,
                    expected: row.key,
                    key: chosen,
                }
            }
            Edit::Remove(row) => {
                let Some(index) = rows.iter().position(|current| current == &row) else {
                    return false;
                };
                rows.remove(index);
                PinnedCommandsProperty::Remove {
                    index,
                    expected: row.key,
                }
            }
            Edit::Add | Edit::Seed => {
                let seed = matches!(edit, Edit::Seed);
                if seed && !rows.is_empty() {
                    return false;
                }
                let Some(catalog) = self
                    .pinned_commands
                    .catalog
                    .as_ref()
                    .filter(|catalog| choice(catalog))
                else {
                    return false;
                };
                if seed && catalog.first().is_none() {
                    return false;
                }
                let key = catalog.first().unwrap_or_default().to_owned();
                let Some(row) = self.pinned_commands.allocate(key.clone()) else {
                    return false;
                };
                rows.push(row);
                if seed {
                    PinnedCommandsProperty::Seed(key)
                } else {
                    PinnedCommandsProperty::Add(key)
                }
            }
            Edit::Layout(layout) => PinnedCommandsProperty::Layout(layout),
            Edit::Reset => {
                rows.clear();
                let current = self.pinned_catalog_revision(cx);
                let first_choice = self.pinned_commands.catalog.as_ref()
                    .filter(|catalog| Some(catalog.revision) == current)
                    .and_then(Catalog::first).map(str::to_owned);
                if let Some(key) = first_choice.as_ref() {
                    let Some(row) = self.pinned_commands.allocate(key.clone()) else { return false; };
                    rows.push(row);
                }
                PinnedCommandsProperty::Reset { first_choice }
            }
        };
        let Some(draft) = self.draft.clone() else {
            return false;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| {
                draft
                    .set_pinned_commands_property(receipt.slot, property)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(changed) => {
                if changed {
                    self.pinned_commands.rows.insert(receipt.slot, rows);
                    if removing_focus {
                        self.focus.focus(window, cx);
                    }
                    self.preview_pointer = None;
                    self.dirty = true;
                    self.revision = self.revision.wrapping_add(1);
                    self.status = None;
                    if !reset && self.pinned_commands.rows[&receipt.slot].is_empty() {
                        self.schedule_pinned_commands_activation(window, cx);
                    }
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                false
            }
        }
    }

    fn review_pinned_commands_reset(
        &mut self,
        receipt: Receipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !receipt.current(self) || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let weak = cx.weak_entity();
        self.open_widget_reset_confirmation(window, cx, move |window, app| {
            weak.update(app, |view, cx| {
                if !receipt.current(view) || !view.review_is_current(&authority, receipt.revision, window, cx) {
                    return false;
                }
                view.refresh_pinned_commands_catalog(cx);
                if !view.apply_pinned_commands_edit(&receipt, Edit::Reset, window, cx) {
                    return false;
                }
                view.schedule_pinned_commands_activation(window, cx);
                true
            }).unwrap_or(false)
        });
    }

    fn render_pinned_commands_properties(
        &self,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let slot = self.selected?;
        let config = self.pinned_commands_config(slot)?;
        let receipt = self.pinned_commands_receipt(slot, cx);
        let disabled = disabled || self.rehosting;
        let reset = receipt.clone();
        let mut panel = div()
            .id("dashboard-pinned-commands-properties")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Settings"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Widget: pinned_commands"))
                    .child(settings_available(cx))
                    .child(self.jump_reset(
                        slot, "pinned_commands", disabled,
                        Button::new("dashboard-pinned-commands-reset")
                            .small()
                            .label("Reset to defaults")
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.review_pinned_commands_reset(reset.clone(), window, cx);
                            })),
                        cx,
                    )),
            );
        let Ok(config) = config else {
            return Some(panel.child(Label::new("Pinned Commands settings are invalid. Reset to defaults to edit this widget.")).into_any_element());
        };
        let Some(rows) = self.pinned_commands.matching_rows(slot, &config.action_ids) else {
            return Some(panel.into_any_element());
        };
        let catalog = self
            .pinned_commands
            .catalog
            .as_ref()
            .filter(|catalog| Some(catalog.revision) == self.pinned_catalog_revision(cx));
        let jump = self.pinned_bindings(slot, disabled, cx);
        for (index, row) in rows.iter().enumerate() {
            let row = row.clone();
            let token = row.token.0;
            let caption =
                catalog.map_or_else(|| row.key.clone(), |catalog| catalog.caption(&row.key));
            let choices = catalog.map(|catalog| catalog.choices.clone());
            let choice_row = row.clone();
            let remove = receipt.clone();
            panel = panel.child(
                div()
                    .id(("dashboard-pinned-property-row", token))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        Label::new(format!("Action {}", index + 1))
                            .text_sm()
                            .flex_shrink_0(),
                    )
                    .child(jump.menu(PinnedControl::Choice(row.token), |trigger| choice_menu(
                        trigger,
                        ("dashboard-pinned-property-choice", token),
                        "Pinned action",
                        caption,
                        move || {
                            choices
                                .iter()
                                .flat_map(|options| options.iter())
                                .map(|(key, label)| {
                                    (
                                        label.clone(),
                                        choice_row.key == *key,
                                        Edit::Replace(choice_row.clone(), key.clone()),
                                    )
                                })
                                .collect()
                        },
                        receipt.clone(),
                        disabled || catalog.is_none(),
                    ), cx))
                    .child(jump.button(
                        PinnedControl::Remove(row.token),
                        Button::new(("dashboard-pinned-property-remove", token))
                            .label("✕")
                            .small()
                            .h(px(22.))
                            .accessibility_label(format!("Remove pinned action {}", index + 1))
                            .disabled(disabled)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.current(window, cx) && !window.has_active_dialog(cx) {
                                    view.apply_pinned_commands_edit(
                                        &remove,
                                        Edit::Remove(row.clone()),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                        cx,
                    )),
            );
        }
        let add = receipt.clone();
        Some(
            panel
                .child(
                    div().flex().child(jump.button(
                        PinnedControl::Add,
                        Button::new("dashboard-pinned-property-add")
                            .label("Add action")
                            .small()
                            .h(px(28.))
                            .disabled(disabled || catalog.is_none())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.current(window, cx) && !window.has_active_dialog(cx) {
                                    view.apply_pinned_commands_edit(&add, Edit::Add, window, cx);
                                }
                            })),
                        cx,
                    )),
                )
                .child(div().flex().child(jump.menu(PinnedControl::Layout, |trigger| choice_menu(
                    trigger,
                    "dashboard-pinned-property-layout",
                    "Pinned layout",
                    layout_caption(config.layout).into(),
                    move || {
                        [PinnedLayout::Grid, PinnedLayout::List]
                            .into_iter()
                            .map(|layout| {
                                (
                                    layout_caption(layout).into(),
                                    layout == config.layout,
                                    Edit::Layout(layout),
                                )
                            })
                            .collect()
                    },
                    receipt,
                    disabled,
                ), cx)))
                .into_any_element(),
        )
    }
}

fn layout_caption(layout: PinnedLayout) -> &'static str {
    match layout {
        PinnedLayout::Grid => "Grid",
        PinnedLayout::List => "List",
    }
}

fn choice_menu(
    jump_trigger: Option<FocusHandle>,
    id: impl Into<ElementId>,
    accessible_name: &'static str,
    caption: String,
    choices: impl Fn() -> Vec<(String, bool, Edit)> + 'static,
    receipt: Receipt,
    disabled: bool,
) -> AnyElement {
    ChoiceMenu {
        jump_trigger,
        id: id.into(),
        accessible_name,
        caption,
        choices: Box::new(choices),
        receipt,
        disabled,
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct ChoiceMenu {
    jump_trigger: Option<FocusHandle>,
    id: ElementId,
    accessible_name: &'static str,
    caption: String,
    choices: Box<dyn Fn() -> Vec<(String, bool, Edit)>>,
    receipt: Receipt,
    disabled: bool,
}

struct ChoiceMenuState {
    trigger: FocusHandle,
    opening: Rc<RefCell<Option<MenuOpening>>>,
}

impl RenderOnce for ChoiceMenu {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), app, |_, cx| ChoiceMenuState {
            trigger: cx.focus_handle(),
            opening: Default::default(),
        });
        let trigger = self.jump_trigger.unwrap_or_else(|| state.read(app).trigger.clone());
        let opening = state.read(app).opening.clone();
        let opening_state = opening.clone();
        let receipt = self.receipt.clone();
        let open_receipt = receipt.clone();
        let open_trigger = trigger.clone();
        let pressed_trigger = trigger.clone();
        let pressed_receipt = receipt.clone();
        let disabled = self.disabled;
        let menu = Button::new(self.id)
            .small()
            .min_w(px(100.))
            .max_w(px(300.))
            .h(px(28.))
            .px(px(6.))
            .disabled(self.disabled)
            .accessibility_label(self.accessible_name)
            .track_focus(&trigger)
            .tab_stop(true)
            .child(
                div()
                    .flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(4.))
                    .child(Label::new(self.caption).text_sm().min_w_0().truncate())
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(Icon::new(IconName::ChevronDown).size_3()),
                    ),
            )
            .dropdown_menu(move |mut menu, _, _| {
                let Some(opening) = opening.borrow().clone() else {
                    return menu;
                };
                for (label, checked, edit) in (self.choices)() {
                    let receipt = receipt.clone();
                    let opening = opening.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                        move |_, window, cx| {
                            let receipt = receipt.clone();
                            let opening = opening.clone();
                            let edit = edit.clone();
                            let menu_focus = window.focused(cx);
                            window.on_next_frame(move |window, app| {
                                receipt.deliver_menu(edit, opening, menu_focus, 2, window, app)
                            });
                        },
                    ));
                }
                menu
            })
            .on_open_change(move |open, window, cx| {
                *opening_state.borrow_mut() = if *open {
                    open_receipt.editor.upgrade().and_then(|editor| {
                        let view = editor.read(cx);
                        let host = view
                            .host_authority(cx)
                            .filter(|host| host.owns(view, window))?;
                        open_receipt.current(view).then(|| MenuOpening {
                            host,
                            trigger: open_trigger.clone(),
                        })
                    })
                } else {
                    None
                };
            });
        div()
            .capture_any_mouse_down(move |event, window, cx| {
                if !disabled
                    && event.button == MouseButton::Left
                    && pressed_receipt.editor.upgrade().is_some_and(|editor| {
                        let view = editor.read(cx);
                        pressed_receipt.current(view) && view.current(window, cx)
                    })
                {
                    pressed_trigger.focus(window, cx);
                }
            })
            .child(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::{Catalog, CatalogRevision, State};
    use multi_launcher::actions::Action;
    use multi_launcher::dashboard::checked_editor::DashboardDraft;
    use multi_launcher::dashboard::widgets::pinned_settings_choices;
    use multi_launcher::plugins::fav::FavEntry;
    use std::sync::Arc;

    #[test]
    fn pinned_commands_properties_caption_exact_keys_and_duplicate_row_tokens() {
        let catalog = Catalog {
            revision: CatalogRevision {
                actions: 2,
                favorites: 3,
            },
            choices: Arc::from(pinned_settings_choices(
                &["query:Two", "query:One"].map(|wire| Action {
                    label: "Same".into(),
                    desc: String::new(),
                    action: wire.into(),
                    args: None,
                }),
                &[FavEntry {
                    label: "Café".into(),
                    action: "query:favorite".into(),
                    args: None,
                }],
            )),
        };
        assert_eq!(catalog.caption("fav:Café"), "Favorite: Café");
        assert_eq!(catalog.caption("fav:café"), "fav:café");
        assert_eq!(catalog.caption("query:missing"), "query:missing");
        assert_eq!(catalog.first(), Some("fav:Café"));
        assert_eq!(catalog.caption("query:One"), "Same (query:One)");
        assert_eq!(catalog.caption("query:Two"), "Same (query:Two)");

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dashboard.json");
        std::fs::write(
            &path,
            br#"{"slots":[{"widget":"pinned_commands","row":0,"col":0}]}"#,
        )
        .unwrap();
        let draft = DashboardDraft::load(&path).unwrap();
        let slot = draft.slots()[0].token;
        let ids = ["query:One".into(), "query:Two".into(), "query:One".into()];
        let mut state = State::default();
        assert!(state.sync_rows(slot, &ids));
        let before = state.matching_rows(slot, &ids).unwrap().to_vec();
        assert_ne!(before[0].token, before[2].token);
        assert!(state.sync_rows(slot, &ids));
        assert_eq!(state.matching_rows(slot, &ids).unwrap(), before);
        let mut edited = before;
        let retired = edited.remove(2).token;
        state.rows.insert(slot, edited.clone());
        assert_eq!(state.matching_rows(slot, &ids[..2]).unwrap(), edited);
        let appended = state.allocate("fav:Café".into()).unwrap();
        assert!(appended.token.0 > retired.0);
    }
}
