use std::sync::Arc;
#[cfg(not(windows))]
use std::sync::atomic::Ordering;

use gpui_kit::base::Disableable;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::{
    button::Button,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    label::Label,
    select::{Select, SelectEvent, SelectState},
};
use gpui_kit::*;
use multi_launcher::actions::Action;
use multi_launcher::gui::Panel;
use multi_launcher::gui::panel_stack::{self, SavedToolbarAction};
use multi_launcher::gui::theme::{SemanticPalette, ThemeMetrics};
use multi_launcher::plugins::fav::{
    FAV_FILE, FavEntry, FavoriteRowTarget, ManualFavoriteOrigin, PrefilledFavoriteDraft,
    PrefilledFavoriteSaveError, FavoritePickerCategory, FavoritePickerSnapshot,
    favorite_picker_categories, favorite_picker_choices, load_favorite_picker_snapshot,
    favorite_picker_pick, favorite_row_target, load_favs, named_favorite_origin,
    prefilled_favorite_draft, remove_favorite_row, resolve_with_plugin, save_manual_favorite,
    save_prefilled_favorite,
};

use multi_launcher::plugins::bookmarks::BOOKMARKS_FILE;
use multi_launcher::plugins::folders::FOLDERS_FILE;

use super::{RootWindow, appearance};

mod floating;
pub(super) use floating::{KEY, DEFAULT_SIZE, MAX_SIZE, MIN_SIZE, render_current_frame};
use super::floating_workspace::MountIdentity;

pub(super) const FAVORITES_WRITE_PENDING: &str =
    "Wait for the Favorites write to finish before closing Multi Launcher.";
const FAVORITES_RESTART_WRITE_PENDING: &str =
    "Wait for the Favorites write to finish before switching to egui.";
const PINNED_FAVORITES_RELOAD: &str = "Run fav in Search or restart Multi Launcher to reload.";

fn refresh_after_removal(query: &str) -> bool {
    let (effective, _) = multi_launcher::common::query::split_action_filters(query);
    multi_launcher::common::strip_prefix_ci(effective.trim(), "fav ").is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Load(u64),
    Write(u64),
}

#[derive(Default)]
pub(super) struct ResultFavorites {
    rows: Arc<[FavEntry]>,
    browse_scroll: ScrollHandle,
    owner: Option<FocusHandle>,
    return_focus: Option<FocusHandle>,
    mount_serial: u64,
    chrome: Option<floating::FrameFocus>,
    draft: Option<FavoriteFields>,
    removal: Option<FavoriteRowTarget>,
    status: Option<String>,
    pending: Option<Request>,
    pending_draft: Option<OpenDraft>,
    loaded: bool,
    pinned: bool,
    unpin_pending: Option<u64>,
    unpin_error: Option<String>,
    sequence: u64,
}

impl ResultFavorites {
    pub(super) fn new(pinned: bool) -> Self {
        Self {
            pinned,
            ..Self::default()
        }
    }

    pub(super) fn is_pinned(&self) -> bool {
        self.pinned
    }

    fn unpin_pending(&self) -> bool {
        self.unpin_pending.is_some()
    }

    pub(super) fn unpin_status(&self) -> Option<&str> {
        if self.unpin_pending() {
            Some("Unpinning Favorites…")
        } else {
            self.unpin_error.as_deref()
        }
    }

    pub(super) fn toolbar_disabled(&self, stack: &[Panel]) -> bool {
        self.unpin_pending()
            || (self.write_pending()
                && panel_stack::saved_toolbar_action(stack, Panel::FavDialog)
                    == SavedToolbarAction::Unpin)
    }

    fn is_open(&self) -> bool {
        self.owner.is_some()
    }

    fn advance_mount(&mut self) -> MountIdentity {
        self.mount_serial = self.mount_serial.wrapping_add(1).max(1);
        self.mount_identity()
    }

    fn mount_identity(&self) -> MountIdentity {
        MountIdentity {
            generation: self.mount_serial,
            session_epoch: self.mount_serial,
        }
    }

    pub(super) fn current_mount(&self) -> Option<MountIdentity> {
        self.is_open().then(|| self.mount_identity())
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.owner
            .as_ref()
            .is_some_and(|owner| owner.contains_focused(window, cx))
    }

    pub(super) fn write_pending(&self) -> bool {
        self.unpin_pending() || matches!(self.pending, Some(Request::Write(_)))
    }

    pub(super) fn restart_blocker(&self) -> Option<&'static str> {
        if self.write_pending() {
            Some(FAVORITES_RESTART_WRITE_PENDING)
        } else if self.removal.is_some() {
            Some("Confirm or cancel the Favorites removal before switching to egui.")
        } else if self.draft.is_some() || self.pending_draft.is_some() {
            Some("Save or cancel the current Favorites draft before switching to egui.")
        } else {
            None
        }
    }

    fn finish_unpin(&mut self, request: u64, result: Result<(), String>) -> bool {
        if self.unpin_pending != Some(request) {
            return false;
        }
        self.unpin_pending = None;
        match result {
            Ok(()) => {
                self.pinned = false;
                self.retire_mount();
                self.unpin_error = None;
            }
            Err(error) => self.unpin_error = Some(format!("Could not unpin Favorites: {error}")),
        }
        true
    }

    fn should_mount_pinned(&self) -> bool {
        self.pinned && !self.is_open() && self.pending.is_none()
    }

    fn dismiss(&mut self, source: DismissSource) -> Dismiss {
        if self.write_pending() || (source == DismissSource::Title && self.pinned) {
            Dismiss::Blocked
        } else if source == DismissSource::Body && self.cancel_draft() {
            Dismiss::Canceled
        } else if self.pinned {
            Dismiss::Blocked
        } else {
            Dismiss::Close
        }
    }

    fn begin_load(&mut self, action: Option<OpenDraft>) -> Request {
        self.status = Some("Loading Favorites…".to_owned());
        self.loaded = false;
        self.pending_draft = action;
        let request = Request::Load(self.next());
        self.pending = Some(request);
        request
    }

    fn should_reload_browse(&self) -> bool {
        self.pinned && !self.loaded && self.draft.is_none() && self.pending.is_none()
    }

    fn next(&mut self) -> u64 {
        self.sequence = self.sequence.wrapping_add(1);
        self.sequence
    }

    fn consume(&mut self, request: Request) -> bool {
        if self.pending != Some(request) {
            return false;
        }
        self.pending = None;
        true
    }

    fn row_target(
        &self,
        index: usize,
        displayed: &FavEntry,
        sequence: u64,
    ) -> Option<FavoriteRowTarget> {
        if !self.is_open()
            || !self.loaded
            || self.pending.is_some()
            || self.draft.is_some()
            || self.removal.is_some()
            || self.sequence != sequence
            || self.rows.get(index) != Some(displayed)
        {
            return None;
        }
        favorite_row_target(&self.rows, index)
    }

    fn finish_write(
        &mut self,
        request: Request,
        operation: WriteKind,
        result: Result<Vec<FavEntry>, PrefilledFavoriteSaveError>,
    ) -> bool {
        if !self.consume(request) {
            return false;
        }
        match result {
            Ok(rows) => {
                self.rows = rows.into();
                if matches!(operation, WriteKind::Save { .. }) {
                    self.draft = None;
                }
                self.status = Some(
                    match operation {
                        WriteKind::Save { .. } => "Favorite saved.",
                        WriteKind::Remove => "Favorite removed.",
                    }
                    .to_owned(),
                );
            }
            Err(error) => {
                self.browse_scroll.set_offset(point(px(0.0), px(0.0)));
                if let Some(draft) = &self.draft {
                    draft.scroll.set_offset(point(px(0.0), px(0.0)));
                }
                let verb = match operation {
                    WriteKind::Save { .. } => "save",
                    WriteKind::Remove => "remove",
                };
                self.status = Some(match error {
                    PrefilledFavoriteSaveError::Store(_) if self.pinned => {
                        self.loaded = false;
                        format!("Could not {verb} Favorite: {error}. {PINNED_FAVORITES_RELOAD}")
                    }
                    PrefilledFavoriteSaveError::Store(_) => {
                        self.loaded = false;
                        format!("Could not {verb} Favorite: {error}. Close and reopen Favorites to reload.")
                    }
                    PrefilledFavoriteSaveError::StaleTarget if self.pinned => {
                        self.loaded = false;
                        let reason = match operation {
                            WriteKind::Save { .. } => "Favorites changed while this draft was open.",
                            WriteKind::Remove => "Favorites changed before this row could be removed.",
                        };
                        format!("{reason} {PINNED_FAVORITES_RELOAD}")
                    }
                    PrefilledFavoriteSaveError::StaleTarget => match operation {
                        WriteKind::Remove => "Favorites changed before this row could be removed. Close and reopen Favorites to reload.".to_owned(),
                        WriteKind::Save { prefilled: false } => "Favorites changed while this draft was open. Reopen it before saving.".to_owned(),
                        WriteKind::Save { prefilled: true } => format!("Could not save Favorite: {error}"),
                    },
                    PrefilledFavoriteSaveError::InvalidDraft => {
                        format!("Could not {verb} Favorite: {error}")
                    }
                });
            }
        }
        true
    }

    fn retire_mount(&mut self) -> Option<FocusHandle> {
        self.retire_load();
        self.owner = None;
        self.chrome = None;
        self.draft = None;
        self.removal = None;
        self.pending_draft = None;
        self.status = None;
        self.return_focus.take()
    }

    fn retire_load(&mut self) {
        if matches!(self.pending, Some(Request::Load(_))) {
            self.pending = None;
        }
    }

    fn cancel_draft(&mut self) -> bool {
        let had_editor = self.draft.take().is_some();
        let had_draft = self.removal.take().is_some() || had_editor;
        let was_prefilling = self.pending_draft.take().is_some();
        if had_draft && self.loaded {
            self.status = None;
        }
        had_draft || was_prefilling
    }

    fn review_removal(&mut self, target: FavoriteRowTarget, rows: Vec<FavEntry>) {
        self.loaded = true;
        self.rows = rows.into();
        self.removal = None;
        if target.matches_rows(&self.rows) {
            self.removal = Some(target);
            self.status = None;
        } else {
            self.status = Some("Favorites changed. Search again before removing this favorite.".into());
        }
    }

    fn take_removal(&mut self, sequence: u64) -> Option<FavoriteRowTarget> {
        if self.sequence != sequence || self.pending.is_some() || self.unpin_pending() || !self.loaded {
            return None;
        }
        self.removal.take().filter(|target| target.matches_rows(&self.rows))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DismissSource {
    Body,
    Title,
}

#[derive(Debug, PartialEq, Eq)]
enum Dismiss {
    Blocked,
    Canceled,
    Close,
}

#[derive(Clone, Copy)]
enum WriteKind {
    Save { prefilled: bool },
    Remove,
}

enum FavoriteWrite {
    Save {
        origin: DraftOrigin,
        entry: FavEntry,
        snapshot: Option<Arc<FavoritePickerSnapshot>>,
    },
    Remove(FavoriteRowTarget),
}

#[derive(Clone)]
enum OpenDraft {
    Prefilled(Action),
    Named(String),
    Remove(FavoriteRowTarget),
}

#[derive(Clone)]
enum DraftOrigin {
    Prefilled(PrefilledFavoriteDraft),
    Manual(ManualFavoriteOrigin),
}

fn picker_category(name: &str) -> Option<FavoritePickerCategory> {
    match name {
        "folders" => Some(FavoritePickerCategory::Folders),
        "bookmarks" => Some(FavoritePickerCategory::Bookmarks),
        _ => None,
    }
}

#[derive(Default)]
struct PickerSlot {
    snapshot: Option<Arc<FavoritePickerSnapshot>>,
    error: Option<String>,
}

#[derive(Default)]
struct PickerState {
    folders: PickerSlot,
    bookmarks: PickerSlot,
    revision: u64,
    pending: Option<(FavoritePickerCategory, u64)>,
}

impl PickerState {
    fn slot(&self, category: FavoritePickerCategory) -> &PickerSlot {
        match category {
            FavoritePickerCategory::Folders => &self.folders,
            FavoritePickerCategory::Bookmarks => &self.bookmarks,
        }
    }

    fn slot_mut(&mut self, category: FavoritePickerCategory) -> &mut PickerSlot {
        match category {
            FavoritePickerCategory::Folders => &mut self.folders,
            FavoritePickerCategory::Bookmarks => &mut self.bookmarks,
        }
    }

    fn snapshot(&self, category: FavoritePickerCategory) -> Option<&Arc<FavoritePickerSnapshot>> {
        self.slot(category).snapshot.as_ref()
    }

    fn begin(
        &mut self,
        category: Option<FavoritePickerCategory>,
    ) -> Option<(FavoritePickerCategory, u64, bool)> {
        self.revision = self.revision.wrapping_add(1);
        self.pending = category.map(|category| (category, self.revision));
        category.map(|category| {
            let present = self.snapshot(category).is_some_and(|snapshot| snapshot.is_present());
            (category, self.revision, present)
        })
    }

    fn finish(
        &mut self,
        category: FavoritePickerCategory,
        revision: u64,
        result: Result<FavoritePickerSnapshot, String>,
    ) -> bool {
        if self.pending != Some((category, revision)) {
            return false;
        }
        self.pending = None;
        let slot = self.slot_mut(category);
        match result {
            Ok(snapshot) => {
                slot.snapshot = Some(Arc::new(snapshot));
                slot.error = None;
            }
            Err(error) => slot.error = Some(error),
        }
        true
    }

    fn status(&self, selected: Option<&String>) -> Option<String> {
        let category = selected.and_then(|name| picker_category(name))?;
        if self.pending.is_some_and(|(pending, _)| pending == category) {
            Some("Loading saved choices…".to_owned())
        } else {
            self.slot(category).error.as_ref().map(|error| {
                format!("Could not load saved choices. {error}. Confirm the category to retry.")
            })
        }
    }
}

struct FavoriteFields {
    scroll: ScrollHandle,
    picker_scroll: ScrollHandle,
    origin: DraftOrigin,
    original: FavEntry,
    label: FavoriteField,
    command: FavoriteField,
    args: FavoriteField,
    category: Entity<SelectState<Vec<String>>>,
    filter: Entity<InputState>,
    picker: PickerState,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone)]
struct FavoriteField {
    input: Entity<TextareaState>,
    initial: String,
}

impl FavoriteFields {
    fn new(
        origin: DraftOrigin,
        original: FavEntry,
        categories: Vec<String>,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Self {
        let category = cx.new(|cx| SelectState::new(categories, None, window, cx));
        let filter = cx.new(|cx| InputState::new(window, cx));
        let category_subscription = cx.subscribe(
            &category,
            |root, source, event: &SelectEvent<Vec<String>>, cx| {
                if matches!(event, SelectEvent::Confirm(_)) {
                    root.confirm_favorite_category(source, cx);
                }
            },
        );
        let filter_subscription = cx.subscribe(&filter, |root, source, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && root
                    .result_favorites
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.filter == source)
            {
                if let Some(draft) = root.result_favorites.draft.as_ref() {
                    draft.picker_scroll.set_offset(point(px(0.0), px(0.0)));
                }
                cx.notify();
            }
        });
        Self {
            scroll: ScrollHandle::default(),
            picker_scroll: ScrollHandle::default(),
            picker: PickerState::default(),
            category,
            filter,
            _subscriptions: vec![category_subscription, filter_subscription],
            label: FavoriteField::new(&original.label, window, cx),
            command: FavoriteField::new(&original.action, window, cx),
            args: FavoriteField::new(original.args.as_deref().unwrap_or_default(), window, cx),
            origin,
            original,
        }
    }
}

impl FavoriteField {
    fn new(value: &str, window: &mut Window, cx: &mut Context<RootWindow>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(value.to_owned())
                .auto_grow(1, 3)
        });
        let initial = input.read(cx).value().to_string();
        Self { input, initial }
    }

    fn replace(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> String {
        self.input
            .update(cx, |input, cx| input.replace_all(value.clone(), window, cx));
        self.initial = self.input.read(cx).value().to_string();
        value
    }

    fn exact_value(&self, original: &str, cx: &App) -> String {
        let current = self.input.read(cx).value().to_string();
        favorite_field_value(&current, &self.initial, original)
    }
}

fn favorite_field_value(current: &str, initial: &str, original: &str) -> String {
    // Unedited legacy text must survive even if the editor normalized it.
    if current == initial { original.to_owned() } else { current.to_owned() }
}

impl RootWindow {
    fn confirm_favorite_category(
        &mut self,
        draft_id: Entity<SelectState<Vec<String>>>,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = self.result_favorites.draft.as_mut() else { return; };
        if draft.category != draft_id {
            return;
        }
        draft.picker_scroll.set_offset(point(px(0.0), px(0.0)));
        let category = draft.category.read(cx).selected_value().and_then(|name| picker_category(name));
        let request = draft.picker.begin(category);
        cx.notify();
        let Some((category, revision, previously_present)) = request else { return; };
        let task = cx.background_executor().spawn(async move {
            let path = match category {
                FavoritePickerCategory::Folders => FOLDERS_FILE,
                FavoritePickerCategory::Bookmarks => BOOKMARKS_FILE,
            };
            load_favorite_picker_snapshot(category, path, previously_present)
                .map_err(|error| error.to_string())
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let Some(draft) = root.result_favorites.draft.as_mut() else { return; };
                let selected = draft.category.read(cx).selected_value().and_then(|name| picker_category(name));
                if draft.category != draft_id || selected != Some(category) {
                    return;
                }
                if draft.picker.finish(category, revision, result) {
                    cx.notify();
                }
            });
        }).detach();
    }

    pub(super) fn open_result_favorites(
        &mut self,
        action: Action,
        previous_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_favorites(
            Some(OpenDraft::Prefilled(action)),
            previous_focus,
            false,
            window,
            cx,
        );
    }

    pub(super) fn favorite_search_available(&self) -> bool {
        !self.plugin_membership_uncertain
            && self.plugin_membership_pending != Some(multi_launcher::settings::PluginMembershipTarget::Favorites)
            && !self.pending_search_save.pending_for("favorites")
            && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains("favorites"))
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(), "favorites",
            )
    }

    pub(super) fn open_favorite_removal(
        &mut self,
        target: FavoriteRowTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = self.query.focus_handle(cx);
        self.open_favorites(Some(OpenDraft::Remove(target)), Some(focus), false, window, cx);
    }

    pub(super) fn open_favorites_browse(
        &mut self,
        previous_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_favorites(None, previous_focus, false, window, cx);
    }

    pub(super) fn open_favorites_named(
        &mut self,
        label: String,
        previous_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_favorites(
            Some(OpenDraft::Named(label)),
            previous_focus,
            false,
            window,
            cx,
        );
    }

    pub(super) fn mount_pinned_favorites(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.result_favorites.should_mount_pinned() {
            return;
        }
        self.open_favorites(None, None, true, window, cx);
    }

    fn open_favorites(
        &mut self,
        action: Option<OpenDraft>,
        previous_focus: Option<FocusHandle>,
        passive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() || self.result_favorites.unpin_pending()
            || self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::Favorites)
        {
            return;
        }
        if passive {
            panel_stack::ensure(&mut self.panel_stack, Panel::FavDialog);
        } else {
            panel_stack::promote(&mut self.panel_stack, Panel::FavDialog);
        }
        let state = &mut self.result_favorites;
        let was_open = state.is_open();
        if !was_open {
            state.advance_mount();
            state.owner = Some(cx.focus_handle());
            state.chrome = Some(floating::FrameFocus::new(cx));
        }
        if !passive {
            state.return_focus = previous_focus.filter(|focus| {
                state.owner.as_ref().is_none_or(|owner| {
                    owner != focus && !owner.contains(focus, window)
                })
            }).or_else(|| state.return_focus.clone());
            self.fresh_search_enter = None;
            self.retire_search_jump_mode();
            self.reveal_favorites_workspace(window, cx);
        } else {
            self.sync_favorites_workspace_mount();
        }
        let state = &mut self.result_favorites;
        let restart_blocked = state.restart_blocker().is_some();
        if action.is_none() && was_open && !state.should_reload_browse() {
            cx.notify();
            return;
        }
        if restart_blocked {
            if state.loaded && state.pending.is_none() {
                state.status = Some("Finish the current Favorites draft first.".to_owned());
            }
            cx.notify();
            return;
        }
        if matches!(state.pending, Some(Request::Load(_))) {
            if action.is_some() {
                state.pending_draft = action;
            }
            cx.notify();
            return;
        }
        state.browse_scroll.set_offset(point(px(0.0), px(0.0)));
        let request = state.begin_load(action);

        let task = cx
            .background_executor()
            .spawn(async { load_favs(FAV_FILE) });
        cx.spawn_in(window, async move |root, cx| {
            let rows = task.await;
            let _ = root.update_in(cx, |root, window, cx| {
                let state = &mut root.result_favorites;
                if !state.consume(request) {
                    return;
                }
                let prefill = state.pending_draft.take();
                match rows {
                    Ok(rows) => {
                        if let Some(draft) = prefill {
                            let categories = favorite_picker_categories(
                                root.search_catalog
                                    .providers
                                    .plugins()
                                    .into_iter()
                                    .map(|p| p.name())
                                    .chain(["folders", "bookmarks"]),
                            );
                            let mut categories = categories;
                            categories.dedup();
                            let (origin, original) = match draft {
                                OpenDraft::Remove(target) => {
                                    state.review_removal(target, rows);
                                    cx.notify();
                                    return;
                                }
                                OpenDraft::Prefilled(action) => {
                                    let draft = prefilled_favorite_draft(&rows, &action);
                                    let original = FavEntry {
                                        label: action.label,
                                        action: action.action,
                                        args: action.args,
                                    };
                                    (DraftOrigin::Prefilled(draft), original)
                                }
                                OpenDraft::Named(label) => {
                                    let origin = named_favorite_origin(&rows, &label);
                                    let original = rows
                                        .iter()
                                        .find(|row| row.label == label)
                                        .cloned()
                                        .unwrap_or(FavEntry {
                                            label,
                                            action: String::new(),
                                            args: None,
                                        });
                                    (DraftOrigin::Manual(origin), original)
                                }
                            };
                            state.draft = Some(FavoriteFields::new(
                                origin, original, categories, window, cx,
                            ));
                        }
                        state.loaded = true;
                        state.rows = rows.into();
                        state.status = None;
                    }
                    Err(error) if state.pinned => {
                        state.status = Some(format!(
                            "Could not load Favorites: {error}. {PINNED_FAVORITES_RELOAD}"
                        ));
                    }
                    Err(error) => state.status = Some(format!("Could not load Favorites: {error}")),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn edit_result_favorite(
        &mut self,
        row: Option<(usize, FavEntry, u64)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.result_favorites;
        if !state.is_open()
            || !state.loaded
            || state.pending.is_some()
            || state.unpin_pending()
            || state.draft.is_some()
            || state.removal.is_some()
        {
            return;
        }
        let (origin, entry) = if let Some((index, displayed, sequence)) = row {
            let Some(target) = state.row_target(index, &displayed, sequence) else {
                return;
            };
            (
                ManualFavoriteOrigin::Existing(target),
                state.rows[index].clone(),
            )
        } else {
            (
                ManualFavoriteOrigin::Append,
                FavEntry {
                    label: String::new(),
                    action: String::new(),
                    args: None,
                },
            )
        };
        let categories = favorite_picker_categories(
            self.search_catalog
                .providers
                .plugins()
                .into_iter()
                .map(|p| p.name())
                .chain(["folders", "bookmarks"]),
        );
        let mut categories = categories;
        categories.dedup();
        state.draft = Some(FavoriteFields::new(
            DraftOrigin::Manual(origin),
            entry,
            categories,
            window,
            cx,
        ));
        state.status = None;
        if let Some(owner) = &state.owner {
            owner.focus(window, cx);
        }
        cx.notify();
    }

    fn save_result_favorite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.result_favorites;
        let Some(fields) = state
            .draft
            .as_ref()
            .filter(|_| state.pending.is_none() && !state.unpin_pending() && state.loaded)
        else {
            return;
        };
        let args = fields
            .args
            .exact_value(fields.original.args.as_deref().unwrap_or_default(), cx);
        let mut entry = FavEntry {
            label: fields.label.exact_value(&fields.original.label, cx),
            action: fields.command.exact_value(&fields.original.action, cx),
            args: (!args.trim().is_empty()).then_some(args),
        };
        if entry.label.trim().is_empty() || entry.action.trim().is_empty() {
            fields.scroll.set_offset(point(px(0.0), px(0.0)));
            state.status = Some("Label and command are required".to_owned());
            cx.notify();
            return;
        }
        let mut snapshot = None;
        {
            if let Some(category) = fields.category.read(cx).selected_value() {
                if let Some(typed) = picker_category(category) {
                    if fields.picker.pending.is_some() {
                        return;
                    }
                    let Some(source) = fields.picker.snapshot(typed) else {
                        return;
                    };
                    snapshot = Some(source.clone());
                } else if let Some(plugin) = self
                    .search_catalog
                    .providers
                    .plugins()
                    .into_iter()
                    .find(|p| p.name() == category)
                {
                    let args = entry.args.as_deref().filter(|args| !args.trim().is_empty());
                    (entry.action, entry.args) = resolve_with_plugin(plugin, &entry.action, args);
                }
            }
        }
        let origin = fields.origin.clone();
        self.write_result_favorite(
            FavoriteWrite::Save { origin, entry, snapshot },
            window,
            cx,
        );
    }

    fn pick_result_favorite(
        &mut self,
        category: String,
        filter: String,
        choice: Action,
        draft_id: Entity<SelectState<Vec<String>>>,
        picker_revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.result_favorites;
        if !state.is_open() || !state.loaded || state.pending.is_some() || state.unpin_pending() {
            return;
        }
        let Some(draft) = state.draft.as_mut() else {
            return;
        };
        if draft.category != draft_id
            || draft.category.read(cx).selected_value() != Some(&category)
            || draft.filter.read(cx).value().as_str() != filter
        {
            return;
        }
        let args = draft
            .args
            .exact_value(draft.original.args.as_deref().unwrap_or_default(), cx);
        let (command, args) = if let Some(typed) = picker_category(&category) {
            if draft.picker.pending.is_some() || draft.picker.revision != picker_revision {
                return;
            }
            let Some(snapshot) = draft.picker.snapshot(typed) else { return; };
            let source = snapshot.source();
            if !source.choices(&filter).contains(&choice) { return; }
            source.pick(&choice, &args)
        } else {
            let Some(plugin) = self.search_catalog.providers.plugins().into_iter()
                .find(|p| p.name() == category) else { return; };
            if !favorite_picker_choices(plugin, &filter).contains(&choice) { return; }
            favorite_picker_pick(plugin, &choice, &args)
        };
        draft.original.action = draft.command.replace(command, window, cx);
        draft.original.args = Some(draft.args.replace(args.unwrap_or_default(), window, cx));
        cx.notify();
    }

    fn confirm_favorite_removal(&mut self, sequence: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.favorite_search_available() || self.restart_admission.is_fenced() {
            return;
        }
        if let Some(target) = self.result_favorites.take_removal(sequence) {
            self.write_result_favorite(FavoriteWrite::Remove(target), window, cx);
        }
    }

    fn remove_result_favorite(
        &mut self,
        index: usize,
        displayed: FavEntry,
        sequence: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self
            .result_favorites
            .row_target(index, &displayed, sequence)
        else {
            return;
        };
        self.write_result_favorite(FavoriteWrite::Remove(target), window, cx);
    }

    fn write_result_favorite(
        &mut self,
        write: FavoriteWrite,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.result_favorites.unpin_pending() {
            return;
        }
        let kind = match &write {
            FavoriteWrite::Save { origin, .. } => WriteKind::Save {
                prefilled: matches!(origin, DraftOrigin::Prefilled(_)),
            },
            FavoriteWrite::Remove(_) => WriteKind::Remove,
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let state = &mut self.result_favorites;
        let request = Request::Write(state.next());
        state.pending = Some(request);
        state.status = Some(
            match kind {
                WriteKind::Save { .. } => "Saving Favorite…",
                WriteKind::Remove => "Removing Favorite…",
            }
            .to_owned(),
        );
        if let Some(owner) = &state.owner {
            owner.focus(window, cx);
        }

        let task = cx.background_executor().spawn(async move {
            match write {
                FavoriteWrite::Save {
                    origin,
                    mut entry,
                    snapshot,
                } => {
                    if let Some(snapshot) = snapshot {
                        (entry.action, entry.args) = snapshot
                            .source()
                            .resolve(&entry.action, entry.args.as_deref());
                    }
                    match origin {
                        DraftOrigin::Prefilled(mut draft) => {
                            draft.label = entry.label;
                            draft.action = entry.action;
                            draft.args = entry.args;
                            save_prefilled_favorite(FAV_FILE, draft)
                        }
                        DraftOrigin::Manual(origin) => save_manual_favorite(FAV_FILE, origin, entry),
                    }
                }
                FavoriteWrite::Remove(target) => remove_favorite_row(FAV_FILE, target),
            }
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                let removed = matches!(kind, WriteKind::Remove) && result.is_ok();
                if !root.result_favorites.finish_write(request, kind, result) {
                    return;
                }
                if removed {
                    let query = root.query.read(cx).value().to_string();
                    if refresh_after_removal(&query) {
                        root.refresh_launcher_results_with_viewport(query, false, cx);
                    }
                }
                if matches!(
                    root.restart_status.as_deref(),
                    Some(FAVORITES_WRITE_PENDING | FAVORITES_RESTART_WRITE_PENDING)
                ) {
                    root.restart_status = None;
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    pub(super) fn favorites_toolbar_visibility_revision(&self, window: &Window) -> Option<u64> {
        if !window.is_window_active()
            || !self
                .root_window
                .is_some_and(|root| root.window_id() == window.window_handle().window_id())
        {
            return None;
        }
        #[cfg(windows)]
        {
            let native = self.native_window?;
            self.root_visibility
                .current_visible_revision(native)
                .filter(|_| super::current_foreground_identity() == Some(native.identity))
        }
        #[cfg(not(windows))]
        {
            (self.root_visibility.visible.load(Ordering::Acquire)
                && self.root_visibility.active.load(Ordering::Acquire))
            .then(|| self.root_visibility.request_revision.load(Ordering::Acquire))
        }
    }

    pub(super) fn pinned_favorites_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.result_favorites.pinned
            || self.result_favorites.toolbar_disabled(&self.panel_stack)
            || self.restart_admission.is_fenced()
        {
            return;
        }
        let Some(visibility_revision) = self.favorites_toolbar_visibility_revision(window) else {
            return;
        };
        match panel_stack::saved_toolbar_action(&self.panel_stack, Panel::FavDialog) {
            SavedToolbarAction::Focus => {
                panel_stack::promote(&mut self.panel_stack, Panel::FavDialog);
                self.reveal_favorites_workspace(window, cx);
                cx.notify();
            }
            SavedToolbarAction::Unpin => {
                let Some(permit) = self.restart_admission.admit() else {
                    return;
                };
                let request = self.result_favorites.next();
                self.result_favorites.unpin_pending = Some(request);
                self.result_favorites.unpin_error = None;
                let path = self.settings_path.clone();
                let task = cx.background_executor().spawn(async move {
                    multi_launcher::settings::Settings::unpin_panel_checked(path, Panel::FavDialog)
                        .map_err(|error| format!("{error:#}"))
                });
                cx.spawn_in(window, async move |root, cx| {
                    let result = task.await;
                    let _ = root.update_in(cx, |root, window, cx| {
                        let same_visible_root = root.favorites_toolbar_visibility_revision(window)
                            == Some(visibility_revision);
                        let toolbar_focused = root.favorites_pin_focus_handle.is_focused(window);
                        let state = &mut root.result_favorites;
                        let pane_focused = state.owns_focus(window, cx);
                        let focus = state.return_focus.clone().filter(|focus| {
                            focus != &root.favorites_pin_focus_handle
                                && !state.owner.as_ref().is_some_and(|owner| {
                                    owner == focus || owner.contains(focus, window)
                                })
                                && root.focus_handle.contains(focus, window)
                        });
                        if !state.finish_unpin(request, result) {
                            return;
                        }
                        if !state.pinned {
                            root.floating_workspace.unmount(KEY);
                            panel_stack::retire(&mut root.panel_stack, Panel::FavDialog);
                            if same_visible_root && pane_focused {
                                focus
                                    .unwrap_or_else(|| root.query.focus_handle(cx))
                                    .focus(window, cx);
                            } else if same_visible_root && toolbar_focused {
                                root.query.focus_handle(cx).focus(window, cx);
                            }
                        }
                        if matches!(
                            root.restart_status.as_deref(),
                            Some(FAVORITES_WRITE_PENDING | FAVORITES_RESTART_WRITE_PENDING)
                        ) {
                            root.restart_status = None;
                        }
                        cx.notify();
                    });
                    drop(permit);
                })
                .detach();
                cx.notify();
            }
        }
    }

    fn dismiss_result_favorites(
        &mut self,
        source: DismissSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.result_favorites;
        let dismissal = state.dismiss(source);
        if dismissal == Dismiss::Blocked {
            return;
        }
        if dismissal == Dismiss::Canceled {
            if let Some(owner) = &state.owner {
                owner.focus(window, cx);
            }
        } else {
            let restore = window.is_window_active() && state.owns_focus(window, cx);
            let focus = state.retire_mount();
            self.floating_workspace.unmount(KEY);
            panel_stack::retire(&mut self.panel_stack, Panel::FavDialog);
            if restore {
                focus
                    .filter(|focus| self.focus_handle.contains(focus, window))
                    .unwrap_or_else(|| self.query.focus_handle(cx))
                    .focus(window, cx);
            }
        }
        cx.notify();
    }

    fn favorites_panel(
        &self,
        mount: MountIdentity,
        metrics: ThemeMetrics,
        cx: &Context<Self>,
    ) -> FavoritesPanel {
        let state = &self.result_favorites;
        let draft = state.draft.as_ref().map(|draft| {
            let choices = draft
                .category
                .read(cx)
                .selected_value()
                .and_then(|category| {
                    let filter = draft.filter.read(cx).value().to_string();
                    let choices = if let Some(typed) = picker_category(category) {
                        if draft.picker.pending.is_some() { None } else {
                            draft.picker.snapshot(typed).map(|snapshot| snapshot.source().choices(&filter))
                        }
                    } else {
                        self.search_catalog.providers.plugins().into_iter()
                            .find(|p| p.name() == category)
                            .map(|plugin| favorite_picker_choices(plugin, &filter))
                    };
                    choices.map(|choices| (category.clone(), filter, choices))
                });
            FavoritesPanelDraft {
                title: match &draft.origin {
                    DraftOrigin::Manual(ManualFavoriteOrigin::Existing(_)) => "Edit favorite",
                    DraftOrigin::Prefilled(_) => "Save favorite",
                    _ => "New favorite",
                },
                scroll: draft.scroll.clone(),
                picker_scroll: draft.picker_scroll.clone(),
                label: draft.label.input.clone(),
                command: draft.command.input.clone(),
                args: draft.args.input.clone(),
                category: draft.category.clone(),
                filter: draft.filter.clone(),
                choices,
                picker_revision: draft.picker.revision,
                source_status: draft.picker.status(draft.category.read(cx).selected_value()),
                source_blocked: draft.category.read(cx).selected_value()
                    .and_then(|category| picker_category(category))
                    .is_some_and(|typed| {
                        draft.picker.pending.is_some() || draft.picker.snapshot(typed).is_none()
                    }),
            }
        });
        FavoritesPanel {
            root: cx.entity().downgrade(),
            mount,
            draft,
            removal: state.removal.as_ref().map(|target| target.entry().clone()),
            removal_available: self.favorite_search_available(),
            rows: state.rows.clone(),
            browse_scroll: state.browse_scroll.clone(),
            status: state.status.as_ref().map(|status| {
                if state.pinned && !state.loaded && state.draft.is_some() {
                    format!("Cancel the draft before reloading. {status}")
                } else {
                    status.clone()
                }
            }),
            pending: state.pending.is_some() || state.unpin_pending(),
            pending_draft: state.pending_draft.is_some(),
            waiting: state.write_pending(),
            loaded: state.loaded,
            sequence: state.sequence,
            metrics,
        }
    }
}

struct FavoritesPanelDraft {
    title: &'static str,
    scroll: ScrollHandle,
    picker_scroll: ScrollHandle,
    label: Entity<TextareaState>,
    command: Entity<TextareaState>,
    args: Entity<TextareaState>,
    category: Entity<SelectState<Vec<String>>>,
    filter: Entity<InputState>,
    choices: Option<(String, String, Vec<Action>)>,
    picker_revision: u64,
    source_status: Option<String>,
    source_blocked: bool,
}

#[derive(IntoElement)]
struct FavoritesPanel {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    draft: Option<FavoritesPanelDraft>,
    removal: Option<FavEntry>,
    removal_available: bool,
    rows: Arc<[FavEntry]>,
    browse_scroll: ScrollHandle,
    status: Option<String>,
    pending: bool,
    pending_draft: bool,
    waiting: bool,
    loaded: bool,
    sequence: u64,
    metrics: ThemeMetrics,
}

impl RenderOnce for FavoritesPanel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let metrics = self.metrics;
        let heading = self.heading();
        let controls = self.controls();
        let (first, second) = if let Some(entry) = &self.removal {
            let prompt = div()
                .id("result-favorites-removal")
                .w_full().flex_1().min_h(px(0.0)).overflow_y_scroll()
                .child(Label::new(format!("Remove favorite “{}”?\n{}", entry.label, entry.action))
                    .id("result-favorites-removal-prompt"))
                .when(!self.removal_available, |panel| {
                    panel.child(Label::new("Favorites Search is unavailable. Cancel and try again.")
                        .id("result-favorites-removal-unavailable"))
                });
            (prompt.into_any_element(), controls)
        } else if let Some(draft) = &self.draft {
            (self.edit_body(draft), controls)
        } else {
            (controls, self.browse_body())
        };
        div()
            .id("result-favorites-panel")
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .gap_y(px(metrics.item_spacing_y))
            .p(px(metrics.panel_padding))
            .child(heading)
            .child(first)
            .child(second)
            .into_any_element()
    }
}

impl FavoritesPanel {
    fn heading(&self) -> AnyElement {
        let metrics = self.metrics;
        Label::new(
            self.draft
                .as_ref()
                .map_or("Saved favorites", |draft| draft.title),
        )
        .id("result-favorites-title")
        .flex_shrink_0()
        .text_size(px(metrics.heading_text_size))
        .line_height(px(metrics.heading_text_size.max(metrics.line_height)))
        .into_any_element()
    }

    #[inline(never)]
    fn controls(&self) -> AnyElement {
        let (primary, dismiss) = if self.removal.is_some() {
            let sequence = self.sequence;
            let button = Button::new("result-favorites-confirm-removal")
                .label("Remove")
                .tab_stop(true)
                .disabled(self.pending || !self.removal_available)
                .on_click(self.checked_action(move |root, window, cx| {
                    root.confirm_favorite_removal(sequence, window, cx);
                }))
                .into_any_element();
            (button, "Cancel")
        } else if let Some(draft) = &self.draft {
            let button = Button::new("result-favorites-save")
                .label("Save")
                .tab_stop(true)
                .disabled(self.waiting || !self.loaded || draft.source_blocked)
                .on_click(self.checked_action(RootWindow::save_result_favorite))
                .into_any_element();
            (button, "Cancel")
        } else {
            let button = Button::new("result-favorites-add")
                .label("Add Fav")
                .tab_stop(true)
                .disabled(!self.loaded || self.pending)
                .on_click(self.checked_action(|root, window, cx| {
                    root.edit_result_favorite(None, window, cx);
                }))
                .into_any_element();
            (
                button,
                if self.pending_draft {
                    "Cancel"
                } else {
                    "Close"
                },
            )
        };
        let close = Button::new("result-favorites-close")
            .label(dismiss)
            .tab_stop(true)
            .disabled(self.waiting)
            .on_click(self.checked_action(|root, window, cx| {
                root.dismiss_result_favorites(DismissSource::Body, window, cx);
            }))
            .into_any_element();
        div()
            .flex()
            .flex_shrink_0()
            .gap_x(px(self.metrics.item_spacing_x))
            .child(primary)
            .child(close)
            .into_any_element()
    }

    fn checked_action<F>(&self, action: F) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
    where
        F: Fn(&mut RootWindow, &mut Window, &mut Context<RootWindow>) + 'static,
    {
        let mount = self.mount;
        let root = self.root.clone();
        move |_, window, app| {
            let _ = root.update(app, |root, cx| {
                if root.favorites_frame_is_current(mount, window, cx) {
                    action(root, window, cx);
                }
            });
        }
    }

    #[inline(never)]
    fn edit_body(&self, draft: &FavoritesPanelDraft) -> AnyElement {
        let metrics = self.metrics;
        let disabled = self.waiting || !self.loaded;
        let category = Select::new(&draft.category)
            .cleanable(true)
            .accessibility_label("Category")
            .placeholder("Select")
            .disabled(disabled)
            .into_any_element();
        let filter = Input::new(&draft.filter)
            .aria_label("Filter")
            .tab_index(0)
            .readonly(disabled)
            .into_any_element();

        div()
            .id("result-favorites-form")
            .flex()
            .flex_col()
            .gap_y(px(metrics.item_spacing_y))
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .occlude()
            .track_scroll(&draft.scroll)
            .children(status_label(
                "result-favorites-status",
                self.status.as_ref(),
            ))
            .children(status_label(
                "result-favorite-source-status",
                draft.source_status.as_ref(),
            ))
            .children(
                [
                    ("Label", &draft.label),
                    ("Command", &draft.command),
                    ("Args", &draft.args),
                ]
                .map(|(label, field)| {
                    favorite_field(
                        label,
                        Textarea::new(field)
                            .aria_label(label)
                            .tab_index(0)
                            .readonly(self.waiting)
                            .into_any_element(),
                    )
                }),
            )
            .child(
                Label::new("Plugin picker")
                    .id("result-favorite-plugin-picker")
                    .flex_shrink_0()
                    .into_any_element(),
            )
            .child(Label::new("Filter a plugin's actions or choose one to fill the command."))
            .child(favorite_category(metrics, category))
            .child(favorite_field("Filter", filter))
            .children(self.picker_choices(draft, disabled))
            .into_any_element()
    }

    #[inline(never)]
    fn picker_choices(&self, draft: &FavoritesPanelDraft, disabled: bool) -> Option<AnyElement> {
        let (category, filter, choices) = draft.choices.as_ref()?;
        let picker_revision = draft.picker_revision;
        Some(
            div()
                .id("result-favorite-choices")
                .flex_shrink_0()
                .flex()
                .flex_col()
                .max_h(px(160.0))
                .overflow_y_scroll()
                .occlude()
                .track_scroll(&draft.picker_scroll)
                .children(choices.iter().cloned().enumerate().map(|(index, choice)| {
                    let caption = format!("{} - {}", choice.label, choice.desc);
                    let category = category.clone();
                    let filter = filter.clone();
                    let draft_id = draft.category.clone();
                    Button::new(SharedString::from(format!(
                        "result-favorite-choice-{index}"
                    )))
                    .label(caption)
                    .tab_stop(true)
                    .disabled(disabled)
                    .on_click(self.checked_action(move |root, window, cx| {
                        root.pick_result_favorite(
                            category.clone(),
                            filter.clone(),
                            choice.clone(),
                            draft_id.clone(),
                            picker_revision,
                            window,
                            cx,
                        );
                    }))
                    .into_any_element()
                }))
                .into_any_element(),
        )
    }

    #[inline(never)]
    fn browse_body(&self) -> AnyElement {
        let body = div()
            .id("result-favorites-rows")
            .flex()
            .flex_col()
            .gap_y(px(self.metrics.item_spacing_y))
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .occlude()
            .track_scroll(&self.browse_scroll)
            .children(status_label(
                "result-favorites-status",
                self.status.as_ref(),
            ));
        if self.rows.is_empty() && self.loaded && !self.pending {
            body.child(
                Label::new("No Favorites.")
                    .id("result-favorites-empty")
                    .into_any_element(),
            )
        } else {
            body.children(
                self.rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| self.browse_row(index, row)),
            )
        }
        .into_any_element()
    }

    #[inline(never)]
    fn browse_row(&self, index: usize, row: &FavEntry) -> AnyElement {
        let disabled = !self.loaded || self.pending;
        let sequence = self.sequence;
        let displayed = row.clone();
        let remove_displayed = displayed.clone();
        let edit = Button::new(SharedString::from(format!("result-favorite-edit-{index}")))
            .label("Edit")
            .tab_stop(true)
            .disabled(disabled)
            .on_click(self.checked_action(move |root, window, cx| {
                root.edit_result_favorite(Some((index, displayed.clone(), sequence)), window, cx);
            }))
            .into_any_element();
        let remove = Button::new(SharedString::from(format!(
            "result-favorite-remove-{index}"
        )))
        .label("Remove")
        .tab_stop(true)
        .disabled(disabled)
        .on_click(self.checked_action(move |root, window, cx| {
            root.remove_result_favorite(index, remove_displayed.clone(), sequence, window, cx);
        }))
        .into_any_element();
        let caption = Label::new(format!("{} - {}", row.label, row.action))
            .id(format!("result-favorite-row-{index}"))
            .min_w(px(0.0))
            .flex_1()
            .into_any_element();
        div()
            .flex()
            .items_center()
            .gap_x(px(self.metrics.item_spacing_x))
            .flex_shrink_0()
            .w_full()
            .child(edit)
            .child(caption)
            .child(remove)
            .into_any_element()
    }
}

fn status_label(id: &'static str, status: Option<&String>) -> Option<AnyElement> {
    status.map(|status| {
        Label::new(status.clone())
            .id(id)
            .flex_shrink_0()
            .w_full()
            .into_any_element()
    })
}

#[inline(never)]
fn favorite_field(label: &'static str, control: AnyElement) -> AnyElement {
    let caption = Label::new(label).flex_shrink_0().into_any_element();
    div()
        .id(label)
        .flex_shrink_0()
        .flex()
        .flex_col()
        .min_w(px(0.0))
        .child(caption)
        .child(control)
        .into_any_element()
}

#[inline(never)]
fn favorite_category(metrics: ThemeMetrics, control: AnyElement) -> AnyElement {
    let caption = Label::new("Category").flex_shrink_0().into_any_element();
    let selector = div()
        .flex_1()
        .min_w(px(0.0))
        .child(control)
        .into_any_element();
    div()
        .id("favorite-category-field")
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_x(px(metrics.item_spacing_x))
        .child(caption)
        .child(selector)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{DismissSource, Request, ResultFavorites};

    #[test]
    fn favorite_fields_preserve_untouched_legacy_text_and_save_edits() {
        assert_eq!(super::favorite_field_value("first second", "first second", "first\nsecond"), "first\nsecond");
        assert_eq!(super::favorite_field_value("edited", "first second", "first\nsecond"), "edited");
    }

    #[test]
    fn editing_multiline_favorite_args_preserves_line_breaks() {
        use super::{Entity, TextareaState, Render, Window, Context, IntoElement, div, size, px};
        use gpui_kit::AppContext as _;

        struct Harness(Entity<TextareaState>);
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let handle = app.open_window(size(px(400.), px(300.)), |window, cx| {
            Harness(cx.new(|cx| TextareaState::new(window, cx).default_value("first".to_owned()).auto_grow(1, 3)))
        });
        handle.update(&mut app, |view, window, cx| {
            view.0.update(cx, |input, cx| {
                input.set_selected_range(5..5, cx);
                input.replace("\r\nsecond\nthird", window, cx);
            });
            assert_eq!(view.0.read(cx).value().as_str(), "first\r\nsecond\nthird");
            view.0.update(cx, |input, cx| {
                input.set_selected_range(7..8, cx);
                input.replace("S", window, cx);
            });
            assert_eq!(view.0.read(cx).value().as_str(), "first\r\nSecond\nthird");
        }).unwrap();
    }

    #[test]
    fn favorite_removal_refresh_recognizes_filter_prefixed_queries() {
        assert!(super::refresh_after_removal("!id:fav:remove:Beta FAV RM Amber"));
        assert!(super::refresh_after_removal("fav list"));
        assert!(!super::refresh_after_removal("kind:note note fav rm"));
    }

    #[test]
    fn favorite_removal_review_cancel_stale_and_single_confirmation() {
        use super::{Dismiss, FavEntry, favorite_row_target};
        let row = FavEntry { label: "Amber".into(), action: "query:amber".into(), args: None };
        let rows = vec![row.clone()];
        let target = favorite_row_target(&rows, 0).unwrap();
        let mut state = ResultFavorites::default();
        state.review_removal(target.clone(), rows.clone());
        assert!(state.restart_blocker().is_some());
        let sequence = state.sequence;
        assert_eq!(state.dismiss(DismissSource::Body), Dismiss::Canceled);
        assert!(state.take_removal(sequence).is_none());
        assert_eq!(state.rows.as_ref(), rows.as_slice());
        assert!(state.restart_blocker().is_none());
        state.review_removal(target.clone(), vec![FavEntry { action: "query:changed".into(), ..row }]);
        assert!(state.take_removal(sequence).is_none());
        assert!(state.status.as_deref().unwrap().contains("changed"));
        let current = state.next();
        state.review_removal(target.clone(), rows);
        assert!(state.take_removal(sequence).is_none());
        assert_eq!(state.take_removal(current), Some(target));
        assert!(state.take_removal(current).is_none());
    }

    #[test]
    fn canonical_write_blocks_unpin_and_allows_toolbar_reveal() {
        use multi_launcher::gui::Panel;

        let mut state = ResultFavorites::new(true);
        state.pending = Some(Request::Write(1));
        assert!(state.toolbar_disabled(&[Panel::FavDialog]));
        assert!(!state.toolbar_disabled(&[Panel::FavDialog, Panel::HelpWindow]));
        state.pending = None;
        state.unpin_pending = Some(2);
        assert!(state.toolbar_disabled(&[Panel::FavDialog, Panel::HelpWindow]));
    }

    #[test]
    fn unpin_acknowledgement_preserves_load_and_pin_on_failure_and_retires_on_success() {
        let mut state = ResultFavorites::new(true);
        let load = state.begin_load(None);
        state.unpin_pending = Some(42);
        assert!(state.write_pending());
        assert!(!state.finish_unpin(41, Ok(())));
        assert_eq!(state.pending, Some(load));
        assert!(state.finish_unpin(42, Err("settings unavailable".to_owned())));
        assert!(!state.finish_unpin(42, Ok(())));
        assert_eq!(state.pending, Some(load));
        assert!(!state.write_pending());
        assert!(state.pinned);
        state.status = None;
        assert_eq!(
            state.unpin_status(),
            Some("Could not unpin Favorites: settings unavailable")
        );

        state.unpin_pending = Some(43);
        assert!(state.finish_unpin(43, Ok(())));
        assert!(!state.pinned);
        assert!(!state.consume(load));
        assert_eq!(state.unpin_status(), None);
    }

    #[test]
    fn result_favorites_rejects_stale_receipts_and_retires_the_matching_save_once() {
        let mut state = ResultFavorites::default();
        assert!(!state.consume(Request::Load(1)));
        state.pending = Some(Request::Load(2));
        assert!(!state.consume(Request::Load(1)));
        assert!(state.consume(Request::Load(2)));
        state.pending = Some(Request::Write(3));
        assert!(state.write_pending());
        assert!(state.restart_blocker().is_some());
        assert!(!state.consume(Request::Load(3)));
        assert_eq!(state.pending, Some(Request::Write(3)));
        assert!(state.consume(Request::Write(3)));
        assert!(!state.consume(Request::Write(3)));
        assert!(!state.write_pending());
        assert!(state.restart_blocker().is_none());
    }

    #[test]
    fn remove_acknowledgement_is_matched_and_preserves_last_good_on_errors() {
        use super::{FavEntry, PrefilledFavoriteSaveError, WriteKind};
        let row = FavEntry {
            label: "same".into(),
            action: "cmd".into(),
            args: Some("one".into()),
        };
        let other = FavEntry {
            args: Some("two".into()),
            ..row.clone()
        };
        let mut state = ResultFavorites::default();
        state.rows = vec![row.clone(), other.clone()].into();
        state.loaded = true;
        state.pending = Some(Request::Write(4));
        assert!(!state.finish_write(Request::Write(3), WriteKind::Remove, Ok(vec![])));
        assert_eq!(&*state.rows, &[row.clone(), other.clone()]);
        assert!(state.finish_write(
            Request::Write(4),
            WriteKind::Remove,
            Err(PrefilledFavoriteSaveError::StaleTarget)
        ));
        assert!(state.loaded);
        assert!(state.status.as_deref().unwrap().contains("removed"));
        assert_eq!(&*state.rows, &[row.clone(), other.clone()]);
        state.pending = Some(Request::Write(5));
        assert!(state.finish_write(
            Request::Write(5),
            WriteKind::Remove,
            Err(PrefilledFavoriteSaveError::Store(anyhow::anyhow!(
                "malformed"
            )))
        ));
        assert!(!state.loaded);
        assert_eq!(&*state.rows, &[row.clone(), other]);
        assert!(state.status.as_deref().unwrap().contains("reopen"));
        state.loaded = true; // A fresh successful load re-enables mutations.
        state.pending = Some(Request::Write(6));
        assert!(state.finish_write(Request::Write(6), WriteKind::Remove, Ok(vec![row.clone()])));
        assert_eq!(&*state.rows, &[row]);
        assert_eq!(state.status.as_deref(), Some("Favorite removed."));
        assert!(!state.finish_write(Request::Write(6), WriteKind::Remove, Ok(vec![])));
    }

    #[test]
    fn result_favorites_cancels_prefill_without_discarding_browse_load() {
        let mut state = ResultFavorites::default();
        state.pending = Some(Request::Load(1));
        state.pending_draft = Some(super::OpenDraft::Prefilled(
            multi_launcher::actions::Action {
                label: "test".into(),
                desc: String::new(),
                action: "test".into(),
                args: None,
            },
        ));
        assert!(state.restart_blocker().is_some());
        assert!(state.cancel_draft());
        assert!(state.pending_draft.is_none());
        assert!(state.restart_blocker().is_none());
        assert_eq!(state.pending, Some(Request::Load(1)));
        assert!(state.consume(Request::Load(1)));
    }

    #[test]
    fn picker_receipts_reject_late_reads_and_retain_last_good() {
        use super::{FavoritePickerCategory as Category, FavoritePickerSnapshot as Snapshot, PickerState};
        let mut picker = PickerState::default();
        let (_, first, present) = picker.begin(Some(Category::Folders)).unwrap();
        assert!(!present);
        let (_, second, _) = picker.begin(Some(Category::Bookmarks)).unwrap();
        let (_, third, _) = picker.begin(Some(Category::Folders)).unwrap();
        let missing = Snapshot::Folders { entries: vec![], present: false };
        assert!(!picker.finish(Category::Folders, first, Ok(missing.clone())));
        assert!(!picker.finish(Category::Bookmarks, second, Err("late".into())));
        assert!(picker.finish(Category::Folders, third, Ok(missing.clone())));
        let (_, fourth, present) = picker.begin(Some(Category::Folders)).unwrap();
        assert!(!present);
        assert!(picker.finish(Category::Folders, fourth, Err("malformed".into())));
        assert_eq!(picker.snapshot(Category::Folders).map(|s| s.as_ref()), Some(&missing));
        assert!(picker.slot(Category::Folders).error.is_some());
        assert!(picker.snapshot(Category::Bookmarks).is_none());
        let (_, fifth, _) = picker.begin(Some(Category::Folders)).unwrap();
        picker.begin(None);
        assert!(!picker.finish(Category::Folders, fifth, Ok(missing)));
    }

    #[test]
    fn named_draft_cancellation_keeps_the_load_receipt() {
        let mut state = ResultFavorites::default();
        state.pending = Some(Request::Load(9));
        state.pending_draft = Some(super::OpenDraft::Named("Case".into()));
        assert!(state.restart_blocker().is_some());
        assert!(state.cancel_draft());
        assert_eq!(state.pending, Some(Request::Load(9)));
        assert!(state.consume(Request::Load(9)));
    }

    #[test]
    fn favorites_remount_rejects_old_pointer_and_keeps_expanded_geometry() {
        use super::{DEFAULT_SIZE, KEY};
        use crate::gpui_frontend::{
            AppliedWindowSize, PreferredWindowSize,
            floating_workspace::{FloatingWorkspace, PointerKind},
        };

        let mut state = ResultFavorites::default();
        let mut workspace = FloatingWorkspace::default();
        let first = state.advance_mount();
        workspace.mount(KEY, first);
        let size = PreferredWindowSize { width: 489.0, height: 514.0 };
        workspace.set_preferred_size(KEY, size);
        let frame = workspace
            .fitted_rect(KEY, DEFAULT_SIZE, AppliedWindowSize { width: 900.0, height: 670.0 })
            .unwrap();
        let capture = workspace.reserve_capture(KEY, first, PointerKind::Move).unwrap();
        assert!(workspace.begin_capture(capture, frame.fitted.x, frame.fitted.y, frame));

        workspace.unmount(KEY);
        let second = state.advance_mount();
        workspace.mount_preserving_focus(KEY, second);
        workspace.seed_preferred_size(KEY, DEFAULT_SIZE);

        assert_ne!(first, second);
        assert!(!workspace.capture_is_current(capture));
        assert!(workspace.is_mounted(KEY, second));
        assert_eq!(workspace.preferred_size(KEY, DEFAULT_SIZE), size);
    }

    #[test]
    fn result_favorites_close_reopen_rejects_old_browse_receipt() {
        let mut state = ResultFavorites::default();
        let first = Request::Load(state.next());
        state.pending = Some(first);
        state.retire_load();
        let second = Request::Load(state.next());
        state.pending = Some(second);
        assert!(!state.consume(first));
        assert!(state.consume(second));
    }

    #[test]
    fn favorites_title_close_preserves_the_pinned_or_writing_draft() {
        use super::{Dismiss, OpenDraft};

        let mut state = ResultFavorites::new(true);
        let load = state.begin_load(Some(OpenDraft::Named("Pinned draft".into())));
        assert_eq!(state.dismiss(DismissSource::Title), Dismiss::Blocked);
        assert!(matches!(state.pending_draft, Some(OpenDraft::Named(ref name)) if name == "Pinned draft"));
        assert_eq!(state.pending, Some(load));
        assert_eq!(state.dismiss(DismissSource::Body), Dismiss::Canceled);

        state.pinned = false;
        state.begin_load(Some(OpenDraft::Named("Unpinned draft".into())));
        assert_eq!(state.dismiss(DismissSource::Title), Dismiss::Close);
        state.retire_mount();
        assert!(state.pending_draft.is_none());
        assert!(state.pending.is_none());
        state.pending_draft = Some(OpenDraft::Named("Writing draft".into()));
        state.pending = Some(Request::Write(3));
        assert_eq!(state.dismiss(DismissSource::Title), Dismiss::Blocked);
        assert!(state.pending_draft.is_some());
    }

    #[test]
    fn pinned_mount_dismiss_and_recovery_share_state_transitions() {
        use super::{Dismiss, OpenDraft, PrefilledFavoriteSaveError, WriteKind};
        let mut state = ResultFavorites::new(true);
        assert!(state.should_mount_pinned());
        let first = state.begin_load(None);
        assert!(!state.should_mount_pinned());
        assert_eq!(state.dismiss(DismissSource::Body), Dismiss::Blocked);
        assert!(state.consume(first));
        state.loaded = true;
        state.pending_draft = Some(OpenDraft::Named("draft".into()));
        assert_eq!(state.dismiss(DismissSource::Body), Dismiss::Canceled);
        assert_eq!(state.dismiss(DismissSource::Body), Dismiss::Blocked);
        state.pending = Some(Request::Write(10));
        assert_eq!(state.dismiss(DismissSource::Body), Dismiss::Blocked);
        assert!(state.finish_write(
            Request::Write(10),
            WriteKind::Remove,
            Err(PrefilledFavoriteSaveError::StaleTarget),
        ));
        assert!(state.should_reload_browse());
        assert!(
            state
                .status
                .as_deref()
                .unwrap()
                .contains("Run fav in Search")
        );
        let reload = state.begin_load(None);
        assert!(!state.should_reload_browse());
        assert!(!state.consume(first));
        assert!(state.consume(reload));
    }
}
