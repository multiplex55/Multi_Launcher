//! Authored Type, extension and directory-exclusion filters.
use super::*;
use gpui_kit::component::radio::{Radio, RadioGroup};
use multi_launcher::file_search::{
    model::FileTypeFilter, predicate::{MetadataPreferences, SizeMode}, settings::{FileSearchColumn, FileSearchContentSort, FileSearchFilenameSort, FileSearchUiPreferences},
};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Criteria {
    kind: FileTypeFilter,
    include: Vec<String>,
    exclude: Vec<String>,
    directories: Option<Vec<String>>,
    pub(super) metadata: MetadataPreferences,
    pub(super) filename_sort: FileSearchFilenameSort,
    pub(super) content_sort: FileSearchContentSort,
    pub(super) filename_columns: Vec<FileSearchColumn>,
    pub(super) filename_widths: std::collections::BTreeMap<FileSearchColumn, u32>,
}

impl Criteria {
    fn from_preferences(prefs: &FileSearchUiPreferences) -> Self {
        Self {
            kind: prefs.file_type_filter,
            include: prefs.included_extensions.clone(),
            exclude: prefs.excluded_extensions.clone(),
            directories: None,
            metadata: prefs.metadata.clone(),
            filename_sort: prefs.filename_sort,
            content_sort: prefs.content_sort,
            filename_columns: prefs.visible_columns.clone(),
            filename_widths: prefs.column_widths.clone(),
        }
    }

    fn settle_text(
        mut self,
        include: &str,
        exclude: &str,
        names: Vec<String>,
        inherited: &[String],
    ) -> Self {
        self.include = normalize_extensions(include);
        self.exclude = normalize_extensions(exclude);
        if names.as_slice() != self.directories.as_deref().unwrap_or(inherited) {
            self.directories = Some(names);
        }
        self
    }

    pub(super) fn apply(&self, prefs: &mut FileSearchUiPreferences) {
        prefs.file_type_filter = self.kind;
        prefs.included_extensions.clone_from(&self.include);
        prefs.excluded_extensions.clone_from(&self.exclude);
        prefs.metadata.clone_from(&self.metadata);
        prefs.filename_sort = self.filename_sort;
        prefs.content_sort = self.content_sort;
        prefs.visible_columns.clone_from(&self.filename_columns);
        prefs.column_widths.clone_from(&self.filename_widths);
    }

    pub(super) fn directories(&self, inherited: &[String]) -> Vec<String> {
        self.directories.as_deref().unwrap_or(inherited).to_vec()
    }

    fn read(plugin: Option<&Value>) -> anyhow::Result<Self> {
        let Some(plugin) = plugin else {
            return Ok(Self::from_preferences(&FileSearchUiPreferences::default()));
        };
        anyhow::ensure!(
            plugin.is_object(),
            "File Search settings are not an object."
        );
        let Some(prefs) = plugin.get("ui_preferences") else {
            return Ok(Self::from_preferences(&FileSearchUiPreferences::default()));
        };
        anyhow::ensure!(
            prefs.is_object(),
            "File Search preferences are not an object."
        );
        let mut criteria = Self::from_preferences(&serde_json::from_value(prefs.clone())?);
        criteria.directories = prefs
            .get("excluded_directory_names")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?;
        Ok(criteria)
    }

    pub(super) fn load(path: &str) -> anyhow::Result<Self> {
        let settings = multi_launcher::settings::Settings::load(path)?;
        Self::read(settings.plugin_settings.get("file_search"))
    }

    pub(super) fn resolve_directory_override(&mut self, path: &str) {
        if let Ok(saved) = Self::load(path) {
            self.directories = saved.directories;
        }
    }

    pub(super) fn differs_for(
        &self,
        other: &Self,
        kind: SearchKind,
        inherited: &[String],
    ) -> bool {
        (kind == SearchKind::Filename && self.metadata.size.mode == SizeMode::Any && self.kind != other.kind)
            || self.metadata.semantic() != other.metadata.semantic()
            || self.include != other.include
            || self.exclude != other.exclude
            || self.directories(inherited) != other.directories(inherited)
    }
}

fn normalize_extensions(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.split(',')
        .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|ext| !ext.is_empty() && seen.insert(ext.clone()))
        .collect()
}

#[derive(Clone, Copy)]
enum Field {
    Include,
    Exclude,
    Directory(usize),
    Metadata(metadata_filters::TextField),
}

struct Inputs {
    mount: utility_mount::MountReceipt,
    include: Entity<InputState>,
    exclude: Entity<InputState>,
    directories: Vec<Entity<InputState>>,
    metadata: [Entity<InputState>; 4],
    _subscriptions: Vec<Subscription>,
}

impl Inputs {
    fn field(&self, field: Field) -> Option<&Entity<InputState>> {
        match field {
            Field::Include => Some(&self.include),
            Field::Exclude => Some(&self.exclude),
            Field::Directory(index) => self.directories.get(index),
            Field::Metadata(field) => self.metadata.get(field as usize),
        }
    }

    fn fields(&self) -> impl Iterator<Item = (Field, &Entity<InputState>)> {
        [
            (Field::Include, &self.include),
            (Field::Exclude, &self.exclude),
        ]
        .into_iter()
        .chain(
            self.directories
                .iter()
                .enumerate()
                .map(|(index, input)| (Field::Directory(index), input)),
        ).chain(metadata_filters::TextField::ALL.into_iter().zip(&self.metadata)
            .map(|(field, input)| (Field::Metadata(field), input)))
    }
}

pub(super) struct FilterState {
    pub(super) draft: Criteria,
    committed: Criteria,
    pub(super) loaded: bool,
    pub(super) applied: Option<Criteria>,
    pub(super) date_open: bool,
    pub(super) size_open: bool,
    pub(super) metadata_submission_error: Option<String>,
    saving: bool,
    queued: Option<EffectPermit>,
    inputs: Option<Inputs>,
    error: Option<String>,
}

impl FilterState {
    pub(super) fn new(prefs: &FileSearchUiPreferences) -> Self {
        let draft = Criteria::from_preferences(prefs);
        Self {
            committed: draft.clone(),
            draft,
            loaded: false,
            applied: None,
            date_open: false,
            size_open: false,
            metadata_submission_error: None,
            saving: false,
            queued: None,
            inputs: None,
            error: None,
        }
    }
}

#[derive(Debug)]
struct Unchanged;
impl std::fmt::Display for Unchanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("filter settings unchanged")
    }
}
impl std::error::Error for Unchanged {}

fn patch(
    expected: &Criteria,
    desired: &Criteria,
    plugin: &mut Value,
) -> anyhow::Result<(Criteria, bool)> {
    let current = Criteria::read(Some(plugin))?;
    let object = plugin
        .as_object_mut()
        .expect("validated File Search object");
    let mut prefs = object
        .get("ui_preferences")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    let leaves = prefs.as_object_mut().expect("validated preference object");
    let mut changed = false;
    macro_rules! write_leaf {
        ($field:ident, $key:literal) => {
            if expected.$field != desired.$field && current.$field == expected.$field {
                leaves.insert($key.into(), serde_json::to_value(&desired.$field)?);
                changed = true;
            }
        };
    }
    write_leaf!(kind, "file_type_filter");
    write_leaf!(include, "included_extensions");
    write_leaf!(exclude, "excluded_extensions");
    write_leaf!(filename_sort, "filename_sort");
    write_leaf!(content_sort, "content_sort");
    write_leaf!(filename_columns, "visible_columns");
    let date_current = expected.metadata.date != desired.metadata.date && current.metadata.date == expected.metadata.date;
    let size_current = expected.metadata.size != desired.metadata.size && current.metadata.size == expected.metadata.size;
    if date_current || size_current {
        let mut metadata = leaves.get("metadata").cloned().unwrap_or_else(|| serde_json::json!({}));
        let map = metadata.as_object_mut().expect("validated metadata object");
        if date_current { metadata_filters::write_record(map, "date", &desired.metadata.date)?; }
        if size_current { metadata_filters::write_record(map, "size", &desired.metadata.size)?; }
        leaves.insert("metadata".into(), metadata);
        changed = true;
    }
    if expected.directories != desired.directories && current.directories == expected.directories {
        if let Some(values) = &desired.directories {
            leaves.insert(
                "excluded_directory_names".into(),
                serde_json::to_value(values)?,
            );
        } else {
            leaves.remove("excluded_directory_names");
        }
        changed = true;
    }
    if changed {
        object.insert("ui_preferences".into(), prefs);
    }
    Ok((Criteria::read(Some(plugin))?, changed))
}

fn reconcile(
    expected: &Criteria,
    written: &Criteria,
    saved: &Criteria,
    draft: &mut Criteria,
) -> bool {
    let mut conflict = false;
    macro_rules! merge_leaf {
        ($($field:ident).+) => {
            if (saved.$($field).+ != written.$($field).+ && saved.$($field).+ != draft.$($field).+)
                || (expected.$($field).+ != written.$($field).+ && saved.$($field).+ == expected.$($field).+)
            {
                conflict |= expected.$($field).+ != draft.$($field).+;
                draft.$($field).+ = saved.$($field).+.clone();
            } else if draft.$($field).+ == written.$($field).+ {
                draft.$($field).+ = saved.$($field).+.clone();
            }
        };
    }
    merge_leaf!(kind);
    merge_leaf!(include);
    merge_leaf!(exclude);
    merge_leaf!(directories);
    merge_leaf!(filename_sort);
    merge_leaf!(content_sort);
    merge_leaf!(filename_columns);
    merge_leaf!(filename_widths);
    merge_leaf!(metadata.date);
    merge_leaf!(metadata.size);
    conflict
}

impl FileSearchView {
    pub(super) fn request_filter_input_state(&self, window: &Window, cx: &App) -> (bool, bool) {
        let Some(inputs) = &self.request_filters.inputs else { return (false, false); };
        let focused = inputs.fields().any(|(_, input)| input.focus_handle(cx).is_focused(window));
        let composing = inputs.fields().any(|(_, input)| input.read(cx).has_active_composition());
        (focused, composing)
    }

    pub(super) fn initialize_request_filters(&mut self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |owner, cx| {
            let path = cx.update(|app| {
                root.upgrade()
                    .map(|root| root.read(app).settings_path.clone())
            });
            let Some(path) = path else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move { Criteria::load(&path) })
                .await;
            let _ = owner.update(cx, |view, cx| {
                match result {
                    Ok(criteria) => {
                        let changed_sort = result_sort::active_sort_changed(
                            &view.request_filters.draft, &criteria, view.kind,
                        );
                        view.request_filters.committed = criteria.clone();
                        view.request_filters.draft = criteria;
                        view.request_filters.loaded = true;
                        if changed_sort { view.resort_completed_results(cx); }
                    }
                    Err(error) => {
                        view.request_filters.error =
                            Some(format!("Could not load filters: {error:#}"))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn reset_filter_inputs(&mut self) {
        self.request_filters.inputs = None;
    }

    pub(super) fn settle_request_filter_inputs(&mut self, cx: &mut Context<Self>) -> bool {
        const COMPOSING: &str = "Finish composing the File Search filter text first.";
        let Some(inputs) = self.request_filters.inputs.as_ref() else {
            return true;
        };
        if !inputs.mount.matches(&self.mount_receipt) || !inputs.mount.is_current() {
            return false;
        }
        if inputs
            .fields()
            .any(|(_, input)| input.read(cx).has_active_composition())
        {
            self.presentation_error = Some(COMPOSING.into());
            cx.notify();
            return false;
        }
        let names = inputs
            .directories
            .iter()
            .map(|input| input.read(cx).value().to_string())
            .collect();
        let mut desired = self.request_filters.draft.clone().settle_text(
            inputs.include.read(cx).value().as_str(),
            inputs.exclude.read(cx).value().as_str(),
            names,
            &self.settings.excluded_directory_names,
        );
        for (field, input) in metadata_filters::TextField::ALL.into_iter().zip(&inputs.metadata) {
            *field.text_mut(&mut desired.metadata) = input.read(cx).value().to_string();
        }
        if self.presentation_error.as_deref() == Some(COMPOSING) {
            self.presentation_error = None;
            cx.notify();
        }
        self.author_request_filters(desired, cx);
        true
    }

    pub(super) fn set_request_filter_inputs_readonly(&self, value: bool, cx: &mut Context<Self>) {
        if let Some(inputs) = &self.request_filters.inputs {
            for (_, input) in inputs.fields() {
                input.update(cx, |input, cx| input.set_readonly(value, cx));
            }
        }
    }

    pub(super) fn rebind_filter_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(previous) = self.request_filters.inputs.take() else {
            return;
        };
        self.mount_filter_inputs(Some(&previous), window, cx);
    }

    pub(super) fn sync_filter_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.request_filters.inputs.is_some()
            || !self.request_filters.loaded
            || !self.mode_preferences.filters_expanded()
            || self.rehosting
        {
            return;
        }
        self.mount_filter_inputs(None, window, cx);
    }

    fn mount_filter_inputs(
        &mut self,
        previous: Option<&Inputs>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let criteria = &self.request_filters.draft;
        let include_text = criteria.include.join(", ");
        let exclude_text = criteria.exclude.join(", ");
        let exclusions = criteria.directories(&self.settings.excluded_directory_names);
        let metadata = criteria.metadata.clone();
        let mut subscriptions = Vec::new();
        let include =
            self.make_filter_input(Field::Include, include_text, window, cx, &mut subscriptions);
        let exclude =
            self.make_filter_input(Field::Exclude, exclude_text, window, cx, &mut subscriptions);
        let directories = exclusions
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                self.make_filter_input(
                    Field::Directory(index),
                    value,
                    window,
                    cx,
                    &mut subscriptions,
                )
            })
            .collect();
        let metadata = metadata_filters::TextField::ALL.map(|field| {
            self.make_filter_input(Field::Metadata(field), field.text(&metadata).to_owned(), window, cx, &mut subscriptions)
        });
        let fresh = Inputs {
            mount: self.mount_receipt.clone(),
            include,
            exclude,
            directories,
            metadata,
            _subscriptions: subscriptions,
        };
        if let Some(previous) = previous {
            for (field, source) in previous.fields() {
                let Some(destination) = fresh.field(field) else {
                    continue;
                };
                let raw = source.read(cx).value().to_string();
                destination.update(cx, |input, cx| input.set_value(raw, window, cx));
                let old = source.read(cx);
                let new = destination.read(cx);
                let transfer = old
                    .preflight_transfer_to(new)
                    .and_then(|receipt| old.validate_transfer_to(new, receipt));
                if let Ok(receipt) = transfer {
                    let _ = source.update(cx, |old, cx| {
                        destination.update(cx, |new, cx| {
                            new.apply_prevalidated_transfer_from(old, receipt, cx)
                        })
                    });
                }
            }
        }
        self.request_filters.inputs = Some(fresh);
        self.set_request_filter_inputs_readonly(self.rehosting, cx);
    }

    fn make_filter_input(
        &self,
        field: Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Entity<InputState> {
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            if let Field::Metadata(field) = field {
                input = input.character_limit(field.character_limit());
            }
            input.set_value(value, window, cx);
            input
        });
        let mount = self.mount_receipt.clone();
        subscriptions.push(cx.subscribe_in(
            &input,
            window,
            move |view, input, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change)
                    || !view.mode_preferences.filters_expanded()
                    || !view.form_gesture_current(&mount, window, cx)
                    || !view
                        .request_filters
                        .inputs
                        .as_ref()
                        .is_some_and(|inputs| inputs.field(field) == Some(input))
                {
                    return;
                }
                if input.read(cx).has_active_composition() {
                    return;
                }
                let text = input.read(cx).value().to_string();
                let mut changed = view.request_filters.draft.clone();
                match field {
                    Field::Include => changed.include = normalize_extensions(&text),
                    Field::Exclude => changed.exclude = normalize_extensions(&text),
                    Field::Metadata(field) => *field.text_mut(&mut changed.metadata) = text,
                    Field::Directory(index) => {
                        let mut dirs = changed.directories(&view.settings.excluded_directory_names);
                        if dirs[index] == text {
                            return;
                        }
                        dirs[index] = text;
                        changed.directories = Some(dirs);
                    }
                }
                view.author_request_filters(changed, cx);
            },
        ));
        input
    }

    pub(super) fn author_request_filters(&mut self, desired: Criteria, cx: &mut Context<Self>) {
        if desired == self.request_filters.draft {
            return;
        }
        let Some(permit) = self.admission.admit() else {
            return;
        };
        if self.request_filters.draft.metadata != desired.metadata {
            self.request_filters.metadata_submission_error = None;
        }
        let changed_sort = result_sort::active_sort_changed(&self.request_filters.draft, &desired, self.kind);
        self.request_filters.draft = desired;
        self.request_filters.error = None;
        if changed_sort { self.resort_completed_results(cx); }
        self.request_filters.queued = Some(permit);
        self.flush_request_filters(cx);
        cx.notify();
    }

    fn flush_request_filters(&mut self, cx: &mut Context<Self>) {
        if self.request_filters.saving {
            return;
        }
        let Some(permit) = self.request_filters.queued.take() else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let path = root.read(cx).settings_path.clone();
        let expected = self.request_filters.committed.clone();
        let written = self.request_filters.draft.clone();
        if expected == written {
            return;
        }
        self.request_filters.saving = true;
        let expected_worker = expected.clone();
        let written_worker = written.clone();
        let task = cx.background_executor().spawn(async move {
            let mut result = None;
            let update = multi_launcher::settings::Settings::update(&path, |settings| {
                let plugin = settings
                    .plugin_settings
                    .entry("file_search".into())
                    .or_insert_with(|| serde_json::json!({}));
                let (committed, changed) = patch(&expected_worker, &written_worker, plugin)?;
                result = Some(committed);
                if changed {
                    Ok(())
                } else {
                    Err(Unchanged.into())
                }
            });
            let result = match update {
                Ok(_) => Ok(result),
                Err(error) if error.is::<Unchanged>() => Ok(result),
                Err(error) => Err(error),
            }
            .and_then(|value| {
                value.ok_or_else(|| anyhow::anyhow!("No filter settings acknowledgement."))
            });
            (result, permit)
        });
        cx.spawn(async move |owner, cx| {
            let (result, _permit) = task.await;
            let _ = owner.update(cx, |view, cx| {
                let state = &mut view.request_filters;
                state.saving = false;
                match result {
                    Ok(saved) => {
                        let draft = state.draft.clone();
                        let conflict = reconcile(&expected, &written, &saved, &mut state.draft);
                        state.committed = saved.clone();
                        let changed_sort = result_sort::active_sort_changed(&draft, &state.draft, view.kind);
                        view.filename_columns.reconcile_widths(&draft.filename_widths, &state.draft.filename_widths);
                        if state.draft.metadata != draft.metadata || state.draft.include != draft.include
                            || state.draft.exclude != draft.exclude || state.draft.directories != draft.directories
                        {
                            state.inputs = None;
                        }
                        if conflict {
                            state.error =
                                Some("Filters changed elsewhere. Using the saved values.".into());
                        }
                        saved.apply(&mut view.settings.ui_preferences);
                        let _ = view.root.update(cx, |root, _| {
                            saved.apply(&mut root.file_search_settings.ui_preferences)
                        });
                        if changed_sort { view.resort_completed_results(cx); }
                        view.flush_request_filters(cx);
                    }
                    Err(error) => {
                        state.queued = None;
                        state.error = Some(format!("Could not save filters: {error:#}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_request_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.request_filters;
        let Some(inputs) = &state.inputs else {
            return Empty.into_any_element();
        };
        let options = [
            (FileTypeFilter::FilesOnly, "Files", 48.0),
            (FileTypeFilter::DirectoriesOnly, "Directories", 90.0),
            (FileTypeFilter::FilesAndDirectories, "Files and directories", 145.0),
        ];
        let size_active = self.request_filters.draft.metadata.size.mode != SizeMode::Any;
        let blocked = self.rehosting || self.form.picker_pending;
        let mount = self.mount_receipt.clone();
        let criteria = state.draft.clone();
        let kind = criteria.kind;
        let types = RadioGroup::horizontal("file-search-type")
            .flex_1().min_w_0()
            .selected_index(options.iter().position(|(value, _, _)| *value == kind))
            // Kit's wrapping line measures its children before shrinking them.
            // Use compact widths for the fixed captions so a third option does
            // not break away solely because the radio label fills its parent.
            .children(options.iter().map(|(_, label, width)| {
                Radio::from(*label).gap(px(4.0)).w(px(*width)).flex_shrink_0()
            }))
            .disabled(blocked || self.kind != SearchKind::Filename || size_active)
            .on_change(cx.listener(move |view, index, window, cx| {
                if view.kind == SearchKind::Filename
                    && view.request_filters.draft.metadata.size.mode == SizeMode::Any
                    && view.mode_preferences.filters_expanded()
                    && view.request_filters.draft.kind == kind
                    && view.form_gesture_current(&mount, window, cx)
                    && let Some((kind, _, _)) = options.get(*index)
                {
                    let mut draft = view.request_filters.draft.clone();
                    draft.kind = *kind;
                    view.author_request_filters(draft, cx);
                }
            }));
        let metadata = self.render_metadata_sections(cx);
        let extension_row = |label: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(Label::new(label).id(label).w(px(134.0)))
                .child(
                    self.jump_input(Input::new(input)
                        .small()
                        .h(px(24.0))
                        .w(px(280.0))
                        .readonly(blocked)
                        .aria_label(label), label, label, input, !blocked, cx),
                )
        };
        let mut panel = div().flex().flex_col().gap(px(5.0))
            .child(div().flex().flex_wrap().items_center().gap(px(6.0))
                .child(div().flex().items_center().gap(px(6.0)).w(px(346.0)).max_w_full().flex_shrink_0()
                    .child(Label::new("Type").id("file-search-type-label").text_size(px(13.0)).flex_shrink_0())
                    .child(types))
                .when(size_active, |row| row.child(
                    Label::new("Files only while File Size is active; your type preference is retained.")
                        .id("file-search-type-size-hint").text_size(px(12.5)).line_height(px(16.0))
                        .max_w_full()
                )))
            .child(self.form_section(metadata, cx))
            .child(self.form_section(extension_row("Include extensions", &inputs.include), cx))
            .child(self.form_section(extension_row("Exclude extensions", &inputs.exclude), cx))
            .child(Label::new("Excluded directories"));
        for (index, input) in inputs.directories.iter().enumerate() {
            let mount = self.mount_receipt.clone();
            let input_id = input.entity_id();
            panel = panel.child(self.form_section(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        self.jump_input(Input::new(input)
                            .small()
                            .h(px(24.0))
                            .w(px(280.0))
                            .readonly(blocked)
                            .aria_label("Excluded directory"), &format!("exclusion/{index}"), "Excluded directory", input, !blocked, cx),
                    )
                    .child(
                        self.jump_button(Button::new(("file-search-remove-exclusion", index))
                            .label("Remove")
                            .small()
                            .disabled(blocked)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if !view.mode_preferences.filters_expanded()
                                    || !view.form_gesture_current(&mount, window, cx)
                                    || !view
                                        .request_filters
                                        .inputs
                                        .as_ref()
                                        .and_then(|inputs| inputs.directories.get(index))
                                        .is_some_and(|input| input.entity_id() == input_id)
                                {
                                    return;
                                }
                                let mut desired = view.request_filters.draft.clone();
                                let mut directories =
                                    desired.directories(&view.settings.excluded_directory_names);
                                directories.remove(index);
                                desired.directories = Some(directories);
                                view.reset_filter_inputs();
                                view.author_request_filters(desired, cx);
                            })), &format!("exclusion/{index}/remove"), "Remove exclusion", !blocked, cx),
                    ), cx,
            ));
        }
        let mut actions = div().flex().flex_wrap().gap(px(6.0));
        for (index, label) in ["Add exclusion", "Restore defaults", "Clear"]
            .into_iter()
            .enumerate()
        {
            let mount = self.mount_receipt.clone();
            let painted = criteria.directories.clone();
            actions = actions.child(
                self.jump_button(Button::new(("file-search-exclusion-action", index))
                    .label(label)
                    .small()
                    .disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.request_filters.draft.directories != painted
                            || !view.mode_preferences.filters_expanded()
                            || !view.form_gesture_current(&mount, window, cx)
                        {
                            return;
                        }
                        let mut desired = view.request_filters.draft.clone();
                        let inherited = &view.settings.excluded_directory_names;
                        let mut directories = desired.directories(inherited);
                        match index {
                            0 => directories.push(String::new()),
                            1 => directories.clone_from(inherited),
                            _ => directories.clear(),
                        }
                        desired.directories = Some(directories);
                        if desired != view.request_filters.draft {
                            view.reset_filter_inputs();
                            view.author_request_filters(desired, cx);
                        }
                    })), &format!("exclusion/action/{index}"), label, !blocked, cx),
            );
        }
        panel.child(actions).into_any_element()
    }

    pub(super) fn metadata_input(&self, field: metadata_filters::TextField) -> Option<&Entity<InputState>> {
        self.request_filters.inputs.as_ref()?.field(Field::Metadata(field))
    }

    pub(super) fn request_filters_error(&self) -> Option<&str> {
        self.request_filters.error.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Criteria, FileSearchUiPreferences, FileTypeFilter, normalize_extensions, patch, reconcile,
    };
    use serde_json::json;

    #[test]
    fn file_search_type_extension_exclusions_preserve_inheritance_and_explicit_empty() {
        let mut plugin = json!({"excluded_directory_names": [".git"], "ui_preferences": {
            "metadata": {"opaque": 42}, "filename_match_mode": "fuzzy"
        }});
        let before = Criteria::read(Some(&plugin)).unwrap();
        assert_eq!(before.directories(&[".git".into()]), [".git"]);
        let mut desired = before.clone();
        desired.kind = FileTypeFilter::DirectoriesOnly;
        desired.include = normalize_extensions(" .RS,rs, .TXT, ");
        desired.exclude = normalize_extensions(".bak, BAK");
        desired.directories = Some(Vec::new());
        let (after, changed) = patch(&before, &desired, &mut plugin).unwrap();
        assert!(changed);
        assert_eq!(after, desired);
        assert!(after.directories(&[".git".into()]).is_empty());
        assert_eq!(
            plugin["ui_preferences"]["excluded_directory_names"],
            json!([])
        );
        assert_eq!(plugin["ui_preferences"]["metadata"]["opaque"], 42);
        assert_eq!(plugin["ui_preferences"]["filename_match_mode"], "fuzzy");
        let mut preferences = FileSearchUiPreferences::default();
        after.apply(&mut preferences);
        assert_eq!(
            preferences.file_type_filter,
            FileTypeFilter::DirectoriesOnly
        );
        assert_eq!(preferences.included_extensions, ["rs", "txt"]);
        assert_eq!(preferences.excluded_extensions, ["bak"]);
    }

    #[test]
    fn file_search_metadata_date_size_update_preserves_conflicting_and_opaque_leaves() {
        use multi_launcher::file_search::predicate::{DateMode, SizeMode};
        let mut plugin = json!({"ui_preferences": {"metadata": {
            "date": {"mode": "yesterday", "future_date": true},
            "size": {"mode": "any", "future_size": 5},
            "future_metadata": ["preserve"]
        }}});
        let expected = Criteria::from_preferences(&FileSearchUiPreferences::default());
        let mut written = expected.clone();
        written.metadata.date.mode = DateMode::Today;
        written.metadata.size.mode = SizeMode::Between;
        written.metadata.size.lower = "1".into();
        written.metadata.size.upper = "2".into();
        let (saved, changed) = patch(&expected, &written, &mut plugin).unwrap();
        assert!(changed);
        assert_eq!(saved.metadata.date.mode, DateMode::Yesterday);
        assert_eq!(saved.metadata.size, written.metadata.size);
        let persisted = &plugin["ui_preferences"]["metadata"];
        assert_eq!(persisted["date"]["future_date"], true);
        assert_eq!(persisted["size"]["future_size"], 5);
        assert_eq!(persisted["future_metadata"], json!(["preserve"]));
        let mut queued = written.clone();
        queued.metadata.size.upper = "3".into();
        assert!(reconcile(&expected, &written, &saved, &mut queued));
        assert_eq!(queued.metadata.date.mode, DateMode::Yesterday);
        assert_eq!(queued.metadata.size.upper, "3");
    }

    #[test]
    fn file_search_metadata_search_captures_rolling_time_and_inclusive_size_with_retained_type() {
        use multi_launcher::file_search::{
            model::SearchKind, predicate::{DateMode, SizeMode, SizePredicate},
            request::{RequestInput, RootScope}, settings::FileSearchSettings,
        };
        let corpus = tempfile::tempdir().unwrap();
        let settings = FileSearchSettings::default();
        let mut draft = Criteria::from_preferences(&settings.ui_preferences);
        draft.kind = FileTypeFilter::DirectoriesOnly;
        draft.metadata.date.mode = DateMode::Last24Hours;
        draft.metadata.size.mode = SizeMode::Between;
        draft.metadata.size.lower = "1".into();
        draft.metadata.size.upper = "2".into();
        let mut preferences = settings.ui_preferences.clone();
        draft.apply(&mut preferences);
        let seconds = 1_800_000_000;
        let pressed = chrono::DateTime::from_timestamp(seconds, 0).unwrap();
        let captured = draft.metadata.resolve_at(
            pressed, None, SearchKind::Filename, settings.max_content_search_file_size_bytes,
        ).unwrap();
        let search = super::metadata_filters::build_submitted_request(&RequestInput {
            text: "fixture", kind: SearchKind::Filename, scope: RootScope::Directory,
            custom_roots: vec![corpus.path().to_owned()], case_sensitive: false, include_hidden: false,
            excluded_directory_names: Vec::new(), settings: &settings, preferences: &preferences,
        }, captured).unwrap();
        assert_eq!(search.file_type_filter, FileTypeFilter::FilesOnly);
        assert_eq!(draft.kind, FileTypeFilter::DirectoriesOnly);
        let date = search.metadata.date.unwrap();
        assert!(date.end_inclusive);
        assert_eq!(date.end, std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds as u64));
        assert_eq!(date.end.duration_since(date.start).unwrap().as_secs(), 86_400);
        draft.metadata.size.upper = "10".into();
        assert_eq!(search.metadata.size, Some(SizePredicate::Between(1, 2)));
    }

    #[test]
    fn file_search_column_visibility_write_keeps_latest_authored_widths_and_sort() {
        use multi_launcher::file_search::settings::FileSearchColumn;
        let before = Criteria::from_preferences(&FileSearchUiPreferences::default());
        let mut desired = before.clone();
        desired.filename_columns.push(FileSearchColumn::Modified);
        let mut plugin = json!({"ui_preferences": {
            "column_widths": {"directory": 312, "modified": 150},
            "filename_sort": "size_largest", "opaque": 19
        }});
        let (saved, changed) = patch(&before, &desired, &mut plugin).unwrap();
        assert!(changed);
        assert_eq!(saved.filename_columns, desired.filename_columns);
        assert_eq!(saved.filename_widths.get(&FileSearchColumn::Directory), Some(&312));
        assert_eq!(plugin["ui_preferences"]["filename_sort"], "size_largest");
        assert_eq!(plugin["ui_preferences"]["opaque"], 19);
    }

    #[test]
    fn file_search_sort_preferences_keep_mode_leaves_and_external_edits_independent() {
        use multi_launcher::file_search::settings::{FileSearchContentSort, FileSearchFilenameSort};
        let before = Criteria::from_preferences(&FileSearchUiPreferences::default());
        let mut desired = before.clone();
        desired.filename_sort = FileSearchFilenameSort::FilenameDescending;
        desired.content_sort = FileSearchContentSort::MatchCountDescending;
        let mut plugin = json!({"ui_preferences": {"filename_sort": "size_largest", "metadata": {"opaque": 42}}});
        let (saved, changed) = patch(&before, &desired, &mut plugin).unwrap();
        assert!(changed);
        assert_eq!(saved.filename_sort, FileSearchFilenameSort::SizeLargest);
        assert_eq!(saved.content_sort, FileSearchContentSort::MatchCountDescending);
        assert_eq!(plugin["ui_preferences"]["metadata"]["opaque"], 42);
    }

    #[test]
    fn file_search_filter_settlement_keeps_inheritance_and_freezes_exact_live_text() {
        let inherited = vec!["target".into()];
        let baseline = Criteria::from_preferences(&FileSearchUiPreferences::default());
        let settled =
            baseline
                .clone()
                .settle_text(".RS, rust", ".BAK", inherited.clone(), &inherited);
        assert_eq!(settled.include, ["rs", "rust"]);
        assert_eq!(settled.exclude, ["bak"]);
        assert!(settled.directories.is_none());
        let next = settled
            .clone()
            .settle_text("txt", ".BAK", vec!["custom".into()], &inherited);
        assert_eq!(next.directories(&inherited), ["custom"]);
        assert_eq!(settled.directories(&inherited), ["target"]);
        assert_eq!(settled.include, ["rs", "rust"]);
    }

    #[test]
    fn file_search_type_extension_exclusions_keep_external_value_and_independent_queued_edit() {
        let before = Criteria::from_preferences(&FileSearchUiPreferences::default());
        let mut submitted = before.clone();
        submitted.include = vec!["txt".into()];
        let mut plugin = json!({"ui_preferences": {"included_extensions": ["md"], "opaque": true}});
        let (saved, changed) = patch(&before, &submitted, &mut plugin).unwrap();
        assert!(!changed);
        let mut queued = submitted.clone();
        queued.exclude = vec!["bak".into()];
        assert!(reconcile(&before, &submitted, &saved, &mut queued));
        assert_eq!(queued.include, ["md"]);
        assert_eq!(queued.exclude, ["bak"]);
        assert_eq!(plugin["ui_preferences"]["opaque"], true);
    }
}
