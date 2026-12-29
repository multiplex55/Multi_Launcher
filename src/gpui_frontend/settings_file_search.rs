//! File Search configuration in the common Settings session. Search-window
//! preferences are deliberately not part of this editor's transaction.
use super::*;
use multi_launcher::file_search::{
    discovery::{discover_ripgrep, ExecutableResolutionSource, ExecutableSearchContext, RipgrepResolution},
    settings::{FileSearchDiagnosticsState, FileSearchExecutableProbe, FileSearchSettings, detect_ripgrep_executable},
};
use multi_launcher::settings::{
    FileSearchConfiguration, ScopedSetting as Field, ScopedSettingChange, ScopedSettingValue as Value,
    ScopedSettingsAcknowledgement, ScopedSettingsError,
};
use settings_host::{InputControl, InputSlot};
use std::path::{Path, PathBuf};
use std::collections::HashSet;

pub(super) const WAIT: &str = "Wait for File Search Settings to finish.";
pub(super) const DIRTY: &str = "Save File Search Settings or cancel Settings before closing.";
const MIB: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Control {
    Results, Matches, Content, Preview, Everything, Ripgrep, Editor, Terminal,
    Roots, Exclusions, EditorArgs, TerminalArgs, Hidden, Case, UseEverything,
}
use Control::*;
pub(super) const INPUTS: [Control; 8] = [
    Results, Matches, Content, Preview,
    Everything, Ripgrep, Editor, Terminal,
];
pub(super) const LISTS: [Control; 4] = [Roots, Exclusions, EditorArgs, TerminalArgs];
const FORM: [(Control, &str, &str); 15] = [
    (Roots, "global_roots", "Global search roots"),
    (Exclusions, "excluded_directory_names", "Excluded directory names"),
    (Results, "max_results", "Max search results (1–10000)"),
    (Matches, "max_matches", "Max matches per content file (1–1000)"),
    (Content, "max_content_file_size", "Max content-search file size (bytes)"),
    (Preview, "max_full_preview_size", "Full-file preview limit (MiB)"),
    (Hidden, "include_hidden", "Include hidden by default"),
    (Case, "case_sensitive", "Case-sensitive by default"),
    (UseEverything, "everything_enabled", "Use Everything ES CLI for global filename search"),
    (Everything, "everything_executable", "Everything ES CLI executable path (es.exe)"),
    (Ripgrep, "ripgrep", "ripgrep executable — Absolute path"),
    (Editor, "preferred_editor_command", "Preferred editor command"),
    (EditorArgs, "preferred_editor_arguments", "Preferred editor args"),
    (Terminal, "preferred_terminal_command", "Preferred terminal command"),
    (TerminalArgs, "preferred_terminal_arguments", "Preferred terminal args"),
];

impl Control {
    pub(super) fn from_id(id: &str) -> Option<Self> {
        let key = id.strip_prefix("plugin.file_search.")?;
        FORM.iter().find(|(_, suffix, _)| *suffix == key).map(|row| row.0)
    }

    fn list_len(self, config: &FileSearchSettings) -> Option<usize> {
        Some(match self {
            Roots => config.global_search_roots.len(),
            Exclusions => config.excluded_directory_names.len(),
            EditorArgs => config.preferred_editor_args.len(),
            TerminalArgs => config.preferred_terminal_args.len(),
            _ => return None,
        })
    }

    fn text(self, config: &FileSearchSettings, index: usize) -> String {
        match self {
            Roots => config.global_search_roots.get(index).map(|p| p.display().to_string()).unwrap_or_default(),
            Exclusions => config.excluded_directory_names.get(index).cloned().unwrap_or_default(),
            EditorArgs => config.preferred_editor_args.get(index).cloned().unwrap_or_default(),
            TerminalArgs => config.preferred_terminal_args.get(index).cloned().unwrap_or_default(),
            Results => config.max_search_results.to_string(),
            Matches => config.max_matches_per_content_file.to_string(),
            Content => config.max_content_search_file_size_bytes.to_string(),
            Preview => (config.max_full_preview_file_size_bytes / MIB).max(1).to_string(),
            Everything => config.everything_executable_path.display().to_string(),
            Ripgrep => config.ripgrep_executable_path.display().to_string(),
            Editor => config.preferred_editor_command.clone(),
            Terminal => config.preferred_terminal_command.clone(),
            _ => unreachable!("checkbox is not a text input"),
        }
    }

    fn edit(self, config: &mut FileSearchSettings, index: usize, text: String) -> Option<()> {
        let number = || text.trim().parse::<u64>().ok().filter(|n| *n > 0);
        match self {
            Roots => *config.global_search_roots.get_mut(index)? = text.trim().into(),
            Exclusions => *config.excluded_directory_names.get_mut(index)? = text,
            EditorArgs => *config.preferred_editor_args.get_mut(index)? = text,
            TerminalArgs => *config.preferred_terminal_args.get_mut(index)? = text,
            Results => config.max_search_results = number().filter(|n| *n <= 10_000)? as usize,
            Matches => config.max_matches_per_content_file = number().filter(|n| *n <= 1_000)? as usize,
            Content => config.max_content_search_file_size_bytes = number()?,
            Preview => config.max_full_preview_file_size_bytes = number()?.checked_mul(MIB)?,
            Everything => config.everything_executable_path = text.trim().into(),
            Ripgrep => config.ripgrep_executable_path = text.trim().into(),
            Editor => config.preferred_editor_command = text,
            Terminal => config.preferred_terminal_command = text,
            _ => return None,
        }
        Some(())
    }
}

// IDs survive index shifts and host changes. Discard rebuilds the rows but
// never reuses an ID from a previously mounted editor in this section.
struct Rows<T> {
    next: u64,
    entries: Vec<(u64, T)>,
}

impl<T> Rows<T> {
    fn new() -> Self { Self { next: 1, entries: Vec::new() } }

    fn push(&mut self, input: T) {
        self.entries.push((self.next, input));
        self.next += 1;
    }

    fn reset(&mut self, inputs: impl Iterator<Item = T>) {
        self.entries.clear();
        for input in inputs { self.push(input); }
    }

    fn index(&self, id: u64) -> Option<usize> {
        self.entries.binary_search_by_key(&id, |entry| entry.0).ok()
    }

    fn current_index(&self, id: u64, is_source: impl FnOnce(&T) -> bool) -> Option<usize> {
        let index = self.index(id)?;
        is_source(&self.entries[index].1).then_some(index)
    }

    fn change<V: Default>(&mut self, values: &mut Vec<V>, action: ListAction<T>) -> bool {
        if values.len() != self.entries.len() { return false; }
        match action {
            ListAction::Add(input) => {
                values.push(V::default());
                self.push(input);
            }
            ListAction::Remove(id) => {
                let Some(index) = self.index(id) else { return false; };
                values.remove(index);
                self.entries.remove(index);
            }
        }
        true
    }
}

enum ListAction<T> { Add(T), Remove(u64) }

fn row_editors<T>(groups: &[Rows<T>; LISTS.len()]) -> impl Iterator<Item = (InputSlot, &T)> {
    groups.iter().zip(LISTS).flat_map(|(rows, field)| {
        rows.entries.iter().map(move |(id, input)| (InputSlot::FileSearchRow(field, *id), input))
    })
}

fn row_manifest_matches<T>(
    groups: &[Rows<T>; LISTS.len()],
    draft: Option<&FileSearchSettings>,
    slots: impl Iterator<Item = InputSlot>,
) -> bool {
    groups.iter().zip(LISTS).all(|(rows, field)| {
        draft.and_then(|draft| field.list_len(draft)).unwrap_or_default() == rows.entries.len()
    }) && row_editors(groups).map(|(slot, _)| slot).eq(slots)
}

// The host verifies the entire live manifest before installing any section.
fn install_rows<T>(groups: &mut [Rows<T>; LISTS.len()], inputs: impl Iterator<Item = T>) {
    for ((_, input), replacement) in groups.iter_mut().flat_map(|rows| &mut rows.entries).zip(inputs) {
        *input = replacement;
    }
}

#[derive(Default)]
struct ProbeResults {
    detected: Option<Option<RipgrepResolution>>,
    tested: Option<(PathBuf, Option<RipgrepResolution>)>,
    diagnostics: Option<String>,
}

impl ProbeResults {
    fn test_label(&self, path: &Path) -> String {
        match &self.tested {
            Some((tested, result)) if tested.as_os_str() == path.as_os_str() => resolution_label(result.as_ref()),
            _ => "not tested".into(),
        }
    }

    fn candidate(&self) -> Option<&Path> {
        self.detected.as_ref()?.as_ref()
            .filter(|r| usable(r))
            .map(|r| r.path.as_path())
    }

    fn folder_target(&self, configured: &Path) -> Option<&Path> {
        let resolution = self.tested.as_ref()
            .filter(|(path, _)| path.as_os_str() == configured.as_os_str())
            .and_then(|(_, result)| result.as_ref())
            .or_else(|| self.detected.as_ref()?.as_ref())?;
        if !usable(resolution) || resolution.path.parent()?.as_os_str().is_empty() { return None; }
        Some(&resolution.path)
    }
}

fn usable(result: &RipgrepResolution) -> bool {
    !result.path.as_os_str().is_empty() && result.version.as_deref().is_some_and(|v| !v.trim().is_empty())
}

fn open_resolved_folder(path: &Path, current: impl FnOnce() -> bool,
    open: impl FnOnce(&Path) -> std::io::Result<()>) -> Result<(), String> {
    let folder = path.parent().filter(|parent| !parent.as_os_str().is_empty() && parent.is_dir())
        .filter(|_| path.is_file()).ok_or_else(|| "The resolved ripgrep executable is no longer available.".to_owned())?;
    if !current() { return Err("File Search Settings are no longer active.".into()); }
    open(folder).map_err(|error| format!("Could not open ripgrep folder: {error}"))
}

fn diagnostics_text(config: &FileSearchSettings, diagnostics: FileSearchDiagnosticsState) -> String {
    let mut lines: Vec<_> = config.validate().iter().map(ToString::to_string).collect();
    lines.push(diagnostics.to_string());
    lines.join("\n")
}

fn resolution_label(result: Option<&RipgrepResolution>) -> String {
    let Some(r) = result else { return "not found".into(); };
    let source = match r.source {
        ExecutableResolutionSource::ConfiguredPath => "configured path",
        ExecutableResolutionSource::LauncherSidecar => "launcher sidecar",
        ExecutableResolutionSource::PortableToolsDirectory => "portable tools directory",
        ExecutableResolutionSource::ProcessPath => "process PATH",
    };
    format!("{} ({}, {source}) {}", r.path.display(), r.version.as_deref().unwrap_or("version unavailable"),
        r.warnings.join("; "))
}

#[derive(Clone, Copy)]
enum Tool { Browse, Detect, Test, Refresh, OpenFolder }
enum Output {
    Selected(Option<PathBuf>),
    Detected(Option<RipgrepResolution>),
    Tested(PathBuf, Option<RipgrepResolution>),
    Diagnostics(String),
    Opened(Result<(), String>),
}

fn run_tool(tool: Tool, config: &FileSearchSettings, pick: impl FnOnce() -> Option<PathBuf>,
    probe: impl FnOnce(&Path) -> Option<RipgrepResolution>, open: impl FnOnce() -> Result<(), String>) -> Output {
    match tool {
        Tool::Browse => Output::Selected(pick().map(|p| p.canonicalize().unwrap_or(p))),
        Tool::Detect => Output::Detected(probe(Path::new(""))),
        Tool::Test => Output::Tested(config.ripgrep_executable_path.clone(), probe(&config.ripgrep_executable_path)),
        Tool::OpenFolder => Output::Opened(open()),
        Tool::Refresh => {
            let mut diagnostics = FileSearchDiagnosticsState::from_settings(config);
            let detected = |path: Option<PathBuf>| path.map(FileSearchExecutableProbe::Detected)
                .unwrap_or(FileSearchExecutableProbe::NotDetected);
            diagnostics.detected_everything = detected(multi_launcher::file_search::everything::detect_everything_executable(config));
            diagnostics.detected_ripgrep = detected(detect_ripgrep_executable(config));
            Output::Diagnostics(diagnostics_text(config, diagnostics))
        }
    }
}

fn configuration_change(
    baseline: &FileSearchSettings,
    desired: &FileSearchSettings,
    invalid: &HashSet<Control>,
) -> Result<Option<ScopedSettingChange>, String> {
    if let Some((_, _, label)) = FORM.iter().find(|(field, _, _)| invalid.contains(field)) {
        return Err(format!("Correct {label} in File Search before saving Settings."));
    }
    Ok((!FileSearchConfiguration::matches(baseline, desired)).then(|| ScopedSettingChange {
        field: Field::FileSearchConfiguration,
        baseline: Value::FileSearch(FileSearchConfiguration(Box::new(baseline.clone()))),
        desired: Value::FileSearch(FileSearchConfiguration(Box::new(desired.clone()))),
    }))
}

fn accepted_configuration(
    desired: &FileSearchSettings,
    live: &FileSearchSettings,
    ack: &ScopedSettingsAcknowledgement,
) -> Option<FileSearchSettings> {
    let [(Field::FileSearchConfiguration, Value::FileSearch(FileSearchConfiguration(saved)))] =
        ack.values.as_slice() else { return None; };
    if !FileSearchConfiguration::matches(desired, saved) { return None; }
    let mut accepted = desired.clone();
    accepted.ui_preferences = live.ui_preferences.clone();
    Some(accepted)
}

pub(super) struct FileSearchSection {
    root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    attempt: u64,
    busy: bool,
    footer_token: Option<u64>,
    unverified: bool,
    baseline: Option<FileSearchSettings>,
    draft: Option<FileSearchSettings>,
    inputs: [Entity<InputState>; INPUTS.len()],
    subscriptions: Vec<Subscription>,
    scroll: ScrollHandle,
    focus: [FocusHandle; FORM.len()],
    rows: [Rows<Entity<InputState>>; LISTS.len()],
    expanded: HashSet<Control>,
    invalid: HashSet<Control>,
    validating: bool,
    results: ProbeResults,
    status: Option<String>,
}

impl FileSearchSection {
    pub(super) fn busy(&self) -> bool { self.busy }
    pub(super) fn dirty(&self) -> bool {
        !self.invalid.is_empty() || self.baseline.as_ref().zip(self.draft.as_ref())
            .is_some_and(|(baseline, draft)| !FileSearchConfiguration::matches(baseline, draft))
    }
    pub(super) fn enabled(&self) -> bool {
        self.mount.is_current() && !self.busy && !self.unverified && self.draft.is_some()
    }
    pub(super) fn retire(&mut self) { self.owner.retire(); }

    // Coalesce edits behind one filesystem-only check. A completed explicit
    // Refresh takes precedence over a still-running static check.
    fn validate_draft(&mut self, cx: &mut Context<Self>) {
        self.results.diagnostics = None;
        if self.validating || !self.invalid.is_empty() { return; }
        let Some(config) = self.draft.clone() else { return; };
        self.validating = true;
        let task = cx.background_executor().spawn(async move {
            let text = diagnostics_text(&config, FileSearchDiagnosticsState::from_settings(&config));
            (config, text)
        });
        cx.spawn(async move |weak, cx| {
            let (checked, text) = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.validating = false;
                if !view.mount.is_current() || view.results.diagnostics.is_some() || !view.invalid.is_empty() { return; }
                if view.draft.as_ref().is_some_and(|draft| FileSearchConfiguration::matches(&checked, draft)) {
                    view.results.diagnostics = Some(text);
                    cx.notify();
                } else {
                    view.validate_draft(cx);
                }
            });
        }).detach();
    }

    fn rows(&self, field: Control) -> &Rows<Entity<InputState>> {
        &self.rows[field as usize - INPUTS.len()]
    }

    fn editors(&self) -> impl Iterator<Item = (InputSlot, &Entity<InputState>)> {
        self.inputs.iter().zip(INPUTS).map(|(input, field)| (InputSlot::FileSearch(field), input))
            .chain(row_editors(&self.rows))
    }

    fn subscribe(&mut self, cx: &mut Context<Self>) {
        let subscriptions = self.editors().map(|(slot, input)| {
            cx.subscribe(input, move |view: &mut Self, input, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) || !view.enabled() { return; }
                let (field, index) = match slot {
                    InputSlot::FileSearch(field) => {
                        if view.inputs[field as usize].entity_id() != input.entity_id() { return; }
                        (field, 0)
                    }
                    InputSlot::FileSearchRow(field, id) => {
                        let Some(index) = view.rows(field).current_index(id, |current| {
                            current.entity_id() == input.entity_id()
                        }) else { return; };
                        (field, index)
                    }
                    _ => return,
                };
                let text = input.read(cx).value().to_string();
                let Some(config) = view.draft.as_mut() else { return; };
                if field.text(config, index) == text {
                    view.invalid.remove(&field);
                } else if field.edit(config, index, text).is_some() {
                    view.invalid.remove(&field);
                    if field == Ripgrep { view.results.tested = None; }
                } else {
                    view.invalid.insert(field);
                }
                view.validate_draft(cx);
                view.status = None;
                cx.notify();
            })
        }).collect();
        self.subscriptions = subscriptions;
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(config) = self.baseline.clone() else { return; };
        self.invalid.clear();
        self.results = ProbeResults::default();
        self.status = None;
        for (input, field) in self.inputs.iter().zip(INPUTS) {
            input.update(cx, |input, cx| input.set_value(field.text(&config, 0), window, cx));
        }
        for (rows, field) in self.rows.iter_mut().zip(LISTS) {
            rows.reset((0..field.list_len(&config).unwrap_or_default()).map(|index| {
                cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(field.text(&config, index), window, cx);
                    input
                })
            }));
        }
        self.draft = Some(config);
        self.subscribe(cx);
        self.validate_draft(cx);
        cx.notify();
    }

    pub(super) fn transfer_controls(&self, cx: &App) -> Vec<InputControl> {
        self.editors().map(|(slot, input)| InputControl {
            slot, input: input.clone(),
            readonly: input.read(cx).presentation().is_readonly(),
        }).collect()
    }
    pub(super) fn manifest_matches(&self, slots: &[InputSlot]) -> bool {
        slots.starts_with(&INPUTS.map(InputSlot::FileSearch))
            && row_manifest_matches(&self.rows, self.draft.as_ref(), slots[INPUTS.len()..].iter().copied())
    }
    pub(super) fn stage_controls(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<InputControl> {
        let mut controls = self.transfer_controls(cx);
        for control in &mut controls {
            let text = control.input.read(cx).value().to_string();
            control.input = cx.new(|cx| {
                let mut input = InputState::new(window, cx);
                input.set_value(text, window, cx);
                input.set_readonly(true, cx);
                input
            });
        }
        controls
    }
    pub(super) fn install_controls(&mut self, controls: &[InputControl], cx: &mut Context<Self>) {
        self.inputs = std::array::from_fn(|i| controls[i].input.clone());
        install_rows(&mut self.rows, controls[INPUTS.len()..].iter().map(|control| control.input.clone()));
        self.subscribe(cx);
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.editors().any(|(_, input)| input.focus_handle(cx).is_focused(window))
            || self.focus.iter().any(|focus| focus.is_focused(window))
    }
    pub(super) fn focus_control(&mut self, target: settings_navigation::Target, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let settings_navigation::Target::FileSearch(field) = target else { return false; };
        if !self.enabled() { return false; }
        let Some(index) = FORM.iter().position(|row| row.0 == field) else { return false; };
        self.scroll.scroll_to_top_of_item(index);
        if matches!(field, Roots | Exclusions | EditorArgs | TerminalArgs) { self.expanded.insert(field); }
        if matches!(field, Roots | Exclusions | EditorArgs | TerminalArgs | Hidden | Case | UseEverything) {
            self.focus[field as usize].focus(window, cx);
        } else {
            self.inputs[field as usize].focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        true
    }

    fn current(&self, root: &RootWindow, section: EntityId, path: &str, receipt: &settings_editor::SettingsOperationReceipt) -> bool {
        root.settings_path == path && root.settings_operation_session_current(receipt, section, &self.mount, self.attempt)
            && root.settings_file_search.as_ref().is_some_and(|entity| entity.entity_id() == section)
    }

    fn settle_save(
        &mut self,
        root: &Entity<RootWindow>,
        config: FileSearchSettings,
        result: Result<ScopedSettingsAcknowledgement, ScopedSettingsError>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(ack) => {
                if let Some(accepted) = accepted_configuration(&config, &root.read(cx).file_search_settings, &ack) {
                    self.baseline = Some(config);
                    self.status = Some("File Search Settings saved.".into());
                    root.update(cx, |root, cx| {
                        root.radial_runtime.invalidate_query_configuration();
                        root.file_search_settings = accepted.clone();
                        if let Some(search) = root.file_search.clone() {
                            search.update(cx, |search, cx| search.apply_configuration(accepted, cx));
                        }
                        cx.notify();
                    });
                    return;
                }
            }
            Err(ScopedSettingsError::CommittedUnverified(_)) => {}
            Err(error) => {
                self.status = Some(format!("Could not save File Search Settings: {error}"));
                return;
            }
        }
        root.update(cx, |root, _| root.radial_runtime.invalidate_query_configuration());
        self.unverified = true;
        self.status = Some("File Search Settings could not be verified. Cancel Settings and relaunch from the canonical Settings file.".into());
    }

    pub(super) fn prepare_footer(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<settings_footer::Participant>, String> {
        if self.busy || !self.mount.is_current() { return Err(WAIT.into()); }
        if self.unverified {
            return Err("File Search Settings could not be verified. Cancel Settings and relaunch before saving.".into());
        }
        let (Some(baseline), Some(config)) = (&self.baseline, &self.draft) else { return Ok(None); };
        let Some(change) = configuration_change(baseline, config, &self.invalid)? else { return Ok(None); };
        let root = self.root.upgrade().ok_or(WAIT)?;
        let state = root.read(cx);
        let section = cx.entity_id();
        if state.settings_file_search.as_ref().is_none_or(|owner| owner.entity_id() != section) {
            return Err(WAIT.into());
        }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let receipt = state.capture_settings_operation(
            section, self.mount.clone(), attempt, window.window_handle().window_id(), cx,
        ).ok_or(WAIT)?;
        let path = state.settings_path.clone();
        let desired = config.clone();
        let freeze = cx.entity();
        let current = freeze.clone();
        let settle = freeze.clone();
        let check_root = root.clone();
        let check_receipt = receipt.clone();
        let check_path = path.clone();
        Ok(Some(settings_footer::Participant {
            changes: vec![change],
            readback: None,
            freeze: Box::new(move |token, cx| {
                // The host freezes the full transfer manifest, including all dynamic list rows.
                freeze.update(cx, |view, cx| {
                    view.attempt = attempt;
                    view.footer_token = Some(token.id());
                    view.busy = true;
                    view.status = None;
                    cx.notify();
                });
            }),
            current: Box::new(move |id, cx| {
                let view = current.read(cx);
                view.busy && view.footer_token == Some(id)
                    && view.current(check_root.read(cx), section, &check_path, &check_receipt)
            }),
            settle: Box::new(move |result, cx, _| {
                settle.update(cx, |view, cx| {
                    if view.attempt != attempt || view.footer_token.take().is_none() { return; }
                    view.busy = false;
                    cx.notify();
                    if view.current(root.read(cx), section, &path, &receipt) {
                        view.settle_save(&root, desired, result, cx);
                    }
                });
            }),
            abort: Box::new(|_| {}),
        }))
    }

    fn action(&mut self, tool: Option<Tool>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled() || window.has_active_dialog(cx) || !window.is_window_active() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        let section = cx.entity_id();
        let host = window.window_handle();
        let window_id = host.window_id();
        if !state.settings_interaction_current(window, cx)
            || state.settings_file_search.as_ref().is_none_or(|view| view.entity_id() != section)
            || !state.settings_editor.section_expanded(settings_editor::MainSection::FileSearch) { return; }
        let attempt = self.attempt.wrapping_add(1).max(1);
        let Some(receipt) = state.capture_settings_operation(section, self.mount.clone(), attempt, window_id, cx) else { return; };
        let Some(permit) = state.restart_admission.admit() else { return; };
        let Some(config) = self.draft.clone() else { return; };
        let path = state.settings_path.clone();
        let weak = cx.weak_entity();
        if let Some(tool) = tool {
            let target = self.results.folder_target(&config.ripgrep_executable_path).map(Path::to_owned);
            if matches!(tool, Tool::OpenFolder) && target.is_none() { return; }
            let picker = matches!(tool, Tool::Browse).then(|| {
                let picker = rfd::FileDialog::new().set_parent(&*window);
                #[cfg(windows)]
                let picker = picker.add_filter("Executable", &["exe"]);
                picker
            });
            let worker = receipt.clone();
            let visibility = state.root_visibility.clone();
            let mount = self.mount.clone();
            let task = cx.background_executor().spawn(async move {
                let shell = worker.shell_receipt();
                let current = || match shell.presentation {
                    settings_editor::SettingsPresentation::Attached => worker.visible_current(&visibility, section, &mount, attempt, window_id),
                    settings_editor::SettingsPresentation::Popout => worker.session_current(section, &mount, attempt)
                        && shell.window == window_id
                        && json_utility::native_host_current(&visibility, worker.visibility_revision(), Some(shell.native), true),
                };
                if !current() { return None; }
                Some(run_tool(tool, &config, || picker.and_then(|dialog| dialog.pick_file()),
                    |path| discover_ripgrep(path, &ExecutableSearchContext::from_process()),
                    || open_resolved_folder(target.as_deref().ok_or("No usable ripgrep resolution.")?,
                        current, |folder| open::that(folder))))
            });
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let result = task.await;
                let Some(entity) = weak.upgrade() else { return; };
                let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                    if !receipt.session_current(section, &view.mount, view.attempt) { return; }
                    view.busy = false;
                    cx.notify();
                    let root = root.read(cx);
                    if !view.current(root, section, &path, &receipt)
                        || !root.settings_operation_visible_current(&receipt, section, &view.mount, attempt, window_id, cx) { return; }
                    match result {
                        Some(Output::Selected(Some(selected))) => view.set_ripgrep(selected, window, cx),
                        Some(Output::Detected(result)) => view.results.detected = Some(result),
                        Some(Output::Tested(path, result)) => view.results.tested = Some((path, result)),
                        Some(Output::Diagnostics(text)) => view.results.diagnostics = Some(text),
                        Some(Output::Opened(Err(error))) => view.status = Some(error),
                        _ => {}
                    }
                });
            }).detach();
        } else {
            let Some(baseline) = &self.baseline else { return; };
            let Ok(Some(change)) = configuration_change(baseline, &config, &self.invalid) else { return; };
            let workers = state.settings_save_workers.clone();
            let (receiver, token) = match workers.begin_scoped_preferences_save(path.clone(), vec![change]) {
                Ok(work) => work,
                Err(error) => { self.status = Some(error); cx.notify(); return; }
            };
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let result = loop {
                    match receiver.try_recv() {
                        Ok(result) => break result,
                        Err(TryRecvError::Disconnected) => break Err(ScopedSettingsError::CommittedUnverified("No acknowledgement".into())),
                        Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                    }
                };
                workers.acknowledge_boolean_preference_save(token.id());
                let Some(entity) = weak.upgrade() else { return; };
                let _ = update_kit_window_content(host, &entity, cx, |view, _, cx| {
                    if !receipt.session_current(section, &view.mount, view.attempt) { return; }
                    view.busy = false;
                    cx.notify();
                    if !view.current(root.read(cx), section, &path, &receipt) { return; }
                    view.settle_save(&root, config, result, cx);
                });
            }).detach();
        }
        self.attempt = attempt;
        self.busy = true;
        self.status = None;
        cx.notify();
    }

    fn set_ripgrep(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled() { return; }
        let Some(config) = self.draft.as_mut() else { return; };
        let Some(text) = path.to_str() else {
            self.status = Some("The chosen path cannot be stored as text.".into());
            cx.notify();
            return;
        };
        self.inputs[Ripgrep as usize].update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
        config.ripgrep_executable_path = path;
        self.results.tested = None;
        self.validate_draft(cx);
        self.status = None;
        cx.notify();
    }

    fn change_item(&mut self, field: Control, remove: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.enabled() || !self.expanded.contains(&field) || !LISTS.contains(&field)
            || window.has_active_dialog(cx) || !window.is_window_active() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let state = root.read(cx);
        if !state.settings_interaction_current(window, cx)
            || state.settings_file_search.as_ref().is_none_or(|view| view.entity_id() != cx.entity_id())
            || !state.settings_editor.section_expanded(settings_editor::MainSection::FileSearch) { return; }
        let Some(config) = self.draft.as_mut() else { return; };
        let rows = &mut self.rows[field as usize - INPUTS.len()];
        let action = match remove {
            Some(id) => ListAction::Remove(id),
            None => ListAction::Add(cx.new(|cx| InputState::new(window, cx))),
        };
        let changed = match field {
            Roots => rows.change(&mut config.global_search_roots, action),
            Exclusions => rows.change(&mut config.excluded_directory_names, action),
            EditorArgs => rows.change(&mut config.preferred_editor_args, action),
            TerminalArgs => rows.change(&mut config.preferred_terminal_args, action),
            _ => return,
        };
        if !changed { return; }
        if remove.is_none() && let Some((_, input)) = rows.entries.last() {
            input.focus_handle(cx).focus(window, cx);
        }
        self.subscribe(cx);
        self.validate_draft(cx);
        self.status = None;
        cx.notify();
    }
}

impl RootWindow {
    pub(super) fn open_settings_file_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_file_search.is_some() { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let root = cx.weak_entity();
        let entity = cx.new(|cx| {
            let owner = utility_mount::MountOwner::default();
            let mut view = FileSearchSection {
                root, mount: owner.attach(), owner, attempt: 1, busy: false, footer_token: None, unverified: false,
                baseline: None, draft: None, results: ProbeResults::default(), status: None, validating: false,
                inputs: std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx))),
                subscriptions: Vec::new(), focus: std::array::from_fn(|_| cx.focus_handle()),
                scroll: ScrollHandle::new(),
                rows: std::array::from_fn(|_| Rows::new()), invalid: HashSet::new(), expanded: HashSet::new(),
            };
            view.subscribe(cx);
            view
        });
        self.settings_file_search = Some(entity.clone());
        let host = window.window_handle();
        let path = self.settings_path.clone();
        let section = entity.entity_id();
        let Some(receipt) = self.settings_editor.host_owner().operation(section, entity.read(cx).mount.clone(),
            1, self.root_visibility.request_revision.load(Ordering::Acquire), host.window_id()) else { return; };
        let receiver = match self.settings_save_workers.begin_scoped_preferences_read(path.clone()) {
            Ok(receiver) => receiver,
            Err(error) => { entity.update(cx, |view, cx| { view.status = Some(error); cx.notify(); }); return; }
        };
        entity.update(cx, |view, cx| {
            view.busy = true;
            let weak = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let result = loop {
                    match receiver.try_recv() {
                        Ok(result) => break result,
                        Err(TryRecvError::Disconnected) => break Err("File Search Settings reader ended without a snapshot.".into()),
                        Err(TryRecvError::Empty) => cx.background_executor().timer(Duration::from_millis(20)).await,
                    }
                };
                let Some(entity) = weak.upgrade() else { return; };
                let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                    if !view.root.upgrade().is_some_and(|root| view.current(root.read(cx), section, &path, &receipt)) { return; }
                    view.busy = false;
                    match result.and_then(|settings| settings.plugin_settings.get("file_search").cloned()
                        .map(serde_json::from_value::<FileSearchSettings>).transpose()
                        .map(Option::unwrap_or_default).map_err(|error| error.to_string())) {
                        Ok(mut config) => {
                            config.ui_preferences = Default::default();
                            view.baseline = Some(config);
                            view.reset(window, cx);
                        }
                        Err(error) => view.status = Some(format!("Could not read File Search Settings: {error}")),
                    }
                    cx.notify();
                });
            }).detach();
        });
    }
}

impl Render for FileSearchSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div().id("settings-file-search").flex().flex_col().min_w_0().gap_2();
        let enabled = self.enabled();
        let palette = appearance::current(cx).palette;
        if let Some(config) = &self.draft {
            let scroll = self.scroll.clone();
            let line_height = px(appearance::current(cx).metrics.line_height);
            let mut fields = div().id("file-search-settings-fields").flex().flex_col().gap_2()
                .min_w_0().flex_shrink_0().max_h(px(350.0)).line_height(line_height)
                .overflow_y_scroll().track_scroll(&scroll)
                .on_scroll(move |event, _, cx| settings_editor::settings_wheel_handoff(&scroll, event.delta, line_height, cx));
            for (field, key, label) in FORM {
                let mut row = div().flex().flex_col().flex_shrink_0().min_w_0().gap_1();
                let i = field as usize;
                let checked = match field {
                    Hidden => Some(config.include_hidden_files),
                    Case => Some(config.case_sensitive),
                    UseEverything => Some(config.everything_enabled),
                    _ => None,
                };
                if let Some(checked) = checked {
                    let owner = cx.weak_entity();
                    let focused = self.focus[i].is_focused(window);
                    row = row.child(Checkbox::new(("file-search-settings-check", i))
                        .checked(checked).disabled(!enabled).accessibility_label(label)
                        .track_focus(&self.focus[i])
                        .on_change(move |state, _, _, app| {
                            let _ = owner.update(app, |view, cx| {
                                if !view.enabled() { return; }
                                let Some(config) = view.draft.as_mut() else { return; };
                                let value = state == CheckboxState::Checked;
                                match field {
                                    Hidden => config.include_hidden_files = value,
                                    Case => config.case_sensitive = value,
                                    UseEverything => config.everything_enabled = value,
                                    _ => return,
                                }
                                view.validate_draft(cx);
                                view.status = None;
                                cx.notify();
                            });
                        })
                        .child(div().flex().items_center().gap_2()
                            .child(CheckboxIndicator::new().checked(checked).size(px(18.0)).rounded(px(3.0))
                                .border_1().border_color(appearance::to_hsla(if focused { palette.focus } else { palette.control_border }))
                                .when(checked, |el| el.bg(appearance::to_hsla(palette.accent)))
                                .items_center().justify_center().child(if checked { "✓" } else { "" }))
                            .child(Label::new(label))));
                    if field == UseEverything {
                        row = row.child(Label::new("When disabled, global filename searches fall back to WalkDir/ripgrep as applicable."));
                    }
                    fields = fields.child(row);
                    continue;
                }
                if let Some(len) = field.list_len(config) {
                    let open = self.expanded.contains(&field);
                    row = row.child(Button::new(("file-search-list", i)).small().ghost()
                        .track_focus(&self.focus[i]).disabled(!enabled)
                        .label(format!("{} {label} ({len})", if open { "▾" } else { "▸" }))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if !view.enabled() { return; }
                            if !view.expanded.remove(&field) { view.expanded.insert(field); }
                            cx.notify();
                        })));
                    if !open { fields = fields.child(row); continue; }
                    for (index, (id, input)) in self.rows(field).entries.iter().enumerate() {
                        let id = *id;
                        row = row.child(Input::new(input).aria_label(format!("{label} {}", index + 1))
                            .disabled(!enabled).w_full().min_w_0())
                            .child(div().flex().child(Button::new(SharedString::from(format!("file-search-{key}-remove-{id}")))
                                .small().label("Remove").disabled(!enabled)
                                .on_click(cx.listener(move |view, _, window, cx| view.change_item(field, Some(id), window, cx)))));
                    }
                    row = row.child(div().flex().child(Button::new(("file-search-add", i))
                        .small().label(if field == Roots { "Add root" } else { "Add" }).disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| view.change_item(field, None, window, cx)))));
                    fields = fields.child(row);
                    continue;
                }
                row = row.child(Label::new(label))
                    .child(Input::new(&self.inputs[i]).aria_label(label).disabled(!enabled).w_full().min_w_0());
                if self.invalid.contains(&field) {
                    row = row.child(Label::new("Enter a positive whole number within the supported range."));
                }
                if field == Preview {
                    row = row.child(Label::new(format!("{} bytes", config.max_full_preview_file_size_bytes)));
                }
                if field == Ripgrep {
                    let mut actions = div().flex().flex_wrap().gap_1();
                    for (id, name, tool) in [
                        ("fs-settings-browse", "Browse…", Tool::Browse),
                        ("fs-settings-detect", "Auto-detect", Tool::Detect),
                        ("fs-settings-test", "Test", Tool::Test),
                    ] {
                        actions = actions.child(Button::new(id).small().label(name).disabled(!enabled)
                            .on_click(cx.listener(move |view, _, window, cx| view.action(Some(tool), window, cx))));
                    }
                    actions = actions.child(Button::new("fs-settings-open-folder").small().label("Open folder")
                        .disabled(!enabled || self.results.folder_target(&config.ripgrep_executable_path).is_none())
                        .on_click(cx.listener(|view, _, window, cx| view.action(Some(Tool::OpenFolder), window, cx))));
                    if self.results.candidate().is_some_and(|path| path.as_os_str() != config.ripgrep_executable_path.as_os_str()) {
                        actions = actions.child(Button::new("fs-settings-use").small().label("Use detected path").disabled(!enabled)
                            .on_click(cx.listener(|view, _, window, cx| {
                                if let Some(path) = view.results.candidate().map(Path::to_path_buf) {
                                    view.set_ripgrep(path, window, cx);
                                }
                            })));
                    }
                    let detected = self.results.detected.as_ref().map(|r| resolution_label(r.as_ref())).unwrap_or_else(|| "not checked".into());
                    row = row.child(actions)
                        .child(Label::new(format!("Best detected candidate: {detected}")))
                        .child(Label::new(format!("Configured ripgrep: {}", self.results.test_label(&config.ripgrep_executable_path))));
                }
                fields = fields.child(row);
            }
            panel = panel.child(fields).child(Button::new("fs-settings-refresh").label("Refresh diagnostics")
                .disabled(!enabled || !self.invalid.is_empty())
                .on_click(cx.listener(|view, _, window, cx| view.action(Some(Tool::Refresh), window, cx))));
            if let Some(text) = &self.results.diagnostics {
                panel = panel.child(Label::new(text.clone()).whitespace_normal());
            } else if self.validating {
                panel = panel.child(Label::new("Validating File Search settings…"));
            }
            panel = panel.child(div().flex().flex_wrap().gap_2()
                .child(Button::new("fs-settings-save").label("Save File Search Settings")
                    .disabled(!enabled || !self.dirty() || !self.invalid.is_empty())
                    .on_click(cx.listener(|view, _, window, cx| view.action(None, window, cx))))
                .child(Button::new("fs-settings-discard").label("Discard changes").disabled(!enabled || !self.dirty())
                    .on_click(cx.listener(|view, _, window, cx| {
                        if view.enabled() { view.reset(window, cx); }
                    }))));
        }
        if self.busy { panel = panel.child(Label::new(WAIT)); }
        if let Some(status) = &self.status { panel = panel.child(Label::new(status.clone())); }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Content, ExecutableResolutionSource, FORM, FileSearchConfiguration, FileSearchDiagnosticsState,
        FileSearchSettings, INPUTS, ListAction, MIB, Matches, Output, Preview, ProbeResults, Results,
        Ripgrep, RipgrepResolution, TerminalArgs, Tool, Rows, LISTS, diagnostics_text,
        open_resolved_folder, run_tool,
    };
    use std::{collections::HashSet, path::Path};

    #[test]
    fn settings_footer_file_search_reports_invalid_collapsed_fields_before_noop() {
        let baseline = FileSearchSettings::default();
        let invalid = HashSet::from([Matches, Results]);
        let error = super::configuration_change(&baseline, &baseline, &invalid).unwrap_err();
        assert!(error.contains("Max search results"));
        assert!(super::configuration_change(&baseline, &baseline, &HashSet::new()).unwrap().is_none());
        let mut edited = baseline.clone();
        edited.include_hidden_files = !edited.include_hidden_files;
        assert!(super::configuration_change(&baseline, &edited, &invalid).is_err());
    }

    #[test]
    fn settings_footer_file_search_requires_exact_paths_and_preserves_live_window_preferences() {
        let baseline = FileSearchSettings::default();
        let mut edited = baseline.clone();
        edited.global_search_roots = vec!["fixture//nested".into()];
        edited.preferred_terminal_args = vec!["--path".into(), String::new()];
        let change = super::configuration_change(&baseline, &edited, &HashSet::new()).unwrap().unwrap();
        let mut live = baseline;
        live.ui_preferences.whole_word = !live.ui_preferences.whole_word;
        let mut ack = super::ScopedSettingsAcknowledgement {
            values: vec![(change.field, change.desired)],
            persisted: true,
        };
        let accepted = super::accepted_configuration(&edited, &live, &ack).unwrap();
        assert_eq!(accepted.ui_preferences, live.ui_preferences);
        assert_eq!(accepted.preferred_terminal_args, edited.preferred_terminal_args);
        let mut normalized = edited.clone();
        normalized.global_search_roots = vec!["fixture/nested".into()];
        ack.values[0].1 = super::Value::FileSearch(FileSearchConfiguration(Box::new(normalized)));
        assert!(super::accepted_configuration(&edited, &live, &ack).is_none());
        ack.values.clear();
        assert!(super::accepted_configuration(&edited, &live, &ack).is_none());
    }

    #[test]
    fn file_search_inputs_use_unique_stable_form_slots() {
        assert_eq!(FORM.iter().map(|row| row.0).collect::<HashSet<_>>().len(), FORM.len());
        for (index, field) in INPUTS.into_iter().chain(LISTS).enumerate() {
            assert_eq!(field as usize, index);
            assert!(FORM.iter().any(|row| row.0 == field));
        }
    }

    #[test]
    fn file_search_form_rejects_invalid_limits_and_preserves_unedited_preview_bytes() {
        let mut config = FileSearchSettings { max_full_preview_file_size_bytes: MIB + 77, ..Default::default() };
        assert_eq!(Preview.text(&config, 0), "1");
        for (field, text) in [(Preview, u64::MAX.to_string()), (Content, "0".into()),
            (Results, "10001".into()), (Matches, "1001".into())] {
            let original = config.clone();
            assert_eq!(field.edit(&mut config, 0, text), None);
            assert_eq!(config, original);
        }
        Content.edit(&mut config, 0, u64::MAX.to_string()).unwrap();
        assert_eq!(config.max_content_search_file_size_bytes, u64::MAX);
        assert_eq!(config.max_full_preview_file_size_bytes, MIB + 77);
        Preview.edit(&mut config, 0, "2".into()).unwrap();
        assert_eq!(config.max_full_preview_file_size_bytes, 2*MIB);
    }

    #[test]
    fn file_search_list_items_preserve_order_spaces_and_empty_arguments() {
        let mut config = FileSearchSettings::default();
        let mut rows = Rows::new();
        for input in ["first", "middle", "last"] {
            assert!(rows.change(&mut config.preferred_terminal_args, ListAction::Add(input)));
        }
        let [first, middle, last] = std::array::from_fn(|i| rows.entries[i].0);
        TerminalArgs.edit(&mut config, rows.index(middle).unwrap(), "remove".into()).unwrap();
        TerminalArgs.edit(&mut config, rows.index(first).unwrap(), " --dir {directory} ".into()).unwrap();
        assert_eq!(config.preferred_terminal_args, [" --dir {directory} ", "remove", ""]);
        assert!(rows.change(&mut config.preferred_terminal_args, ListAction::Remove(middle)));
        assert_eq!(config.preferred_terminal_args, [" --dir {directory} ", ""]);
        assert_eq!(rows.entries, [(first, "first"), (last, "last")]);
        TerminalArgs.edit(&mut config, rows.index(last).unwrap(), "last edit".into()).unwrap();
        assert!(rows.change(&mut config.preferred_terminal_args, ListAction::Add("new")));
        assert!(!rows.change(&mut config.preferred_terminal_args, ListAction::Remove(middle)));
        assert_eq!(config.preferred_terminal_args, [" --dir {directory} ", "last edit", ""]);
    }

    #[test]
    fn file_search_row_transfer_keeps_survivor_slot_and_rejects_retired_sources() {
        use super::{InputSlot, install_rows, row_editors, row_manifest_matches};
        use std::rc::Rc;

        // Exercise the production routing/installation boundary with distinct
        // text allocations. Actual selection and Window focus are GPUI-owned.
        let mut draft = FileSearchSettings {
            global_search_roots: vec!["root".into()],
            excluded_directory_names: vec![],
            preferred_editor_args: vec!["editor".into()],
            preferred_terminal_args: vec!["before".into(), " survivor ".into(), "after".into()],
            ..Default::default()
        };
        let mut groups: [Rows<Rc<str>>; LISTS.len()] = std::array::from_fn(|_| Rows::new());
        for (rows, field) in groups.iter_mut().zip(LISTS) {
            for index in 0..field.list_len(&draft).unwrap() {
                rows.push(Rc::from(field.text(&draft, index)));
            }
        }
        let terminal = TerminalArgs as usize - INPUTS.len();
        let (id, source) = groups[terminal].entries[1].clone();
        let focus_slot = InputSlot::FileSearchRow(TerminalArgs, id);
        let before = row_editors(&groups).map(|(slot, _)| slot).collect::<Vec<_>>();
        let preceding = groups[terminal].entries[0].0;
        assert!(groups[terminal].change(&mut draft.preferred_terminal_args, ListAction::Remove(preceding)));
        assert_eq!(groups[terminal].current_index(id, |input| Rc::ptr_eq(input, &source)), Some(0));
        assert!(!row_manifest_matches(&groups, Some(&draft), before.into_iter()));

        let staged = row_editors(&groups)
            .map(|(slot, text)| (slot, Rc::<str>::from(text.as_ref())))
            .collect::<Vec<_>>();
        let slots = || staged.iter().map(|(slot, _)| *slot);
        assert!(row_manifest_matches(&groups, Some(&draft), slots()));
        assert!(!row_manifest_matches(&groups, Some(&draft), slots().filter(|slot| *slot != focus_slot)));
        let missing = groups[terminal].entries.pop().unwrap();
        assert!(!row_manifest_matches(&groups, Some(&draft), row_editors(&groups).map(|(slot, _)| slot)));
        groups[terminal].entries.push(missing);

        install_rows(&mut groups, staged.iter().map(|(_, text)| text.clone()));
        let (_, installed) = row_editors(&groups).find(|(slot, _)| *slot == focus_slot).unwrap();
        assert_eq!(installed.as_ref(), " survivor ");
        let installed = installed.clone();
        assert_eq!(groups[terminal].current_index(id, |input| Rc::ptr_eq(input, &source)), None);
        let index = groups[terminal].current_index(id, |input| Rc::ptr_eq(input, &installed)).unwrap();
        TerminalArgs.edit(&mut draft, index, "edited".into()).unwrap();
        assert_eq!(draft.preferred_terminal_args, ["edited", "after"]);

        // Discard repopulates the same collection without recycling its IDs.
        groups[terminal].reset([" survivor ", "after"].into_iter().map(Rc::<str>::from));
        assert!(!row_manifest_matches(&groups, Some(&draft), slots()));
        assert_eq!(groups[terminal].current_index(id, |_| true), None);
    }

    #[test]
    fn file_search_fake_probe_separates_detection_and_exact_configured_test() {
        let config = FileSearchSettings { ripgrep_executable_path: "tools/rg.exe".into(), ..Default::default() };
        let fake = |path: &Path| Some(RipgrepResolution {
            path: "detected.exe".into(), source: ExecutableResolutionSource::ProcessPath,
            version: Some("rg 1".into()), warnings: if path.as_os_str().is_empty() { vec![] } else { vec!["fallback".into()] },
        });
        let Output::Detected(result) = run_tool(Tool::Detect, &config, || panic!(), fake, || panic!()) else { panic!() };
        let mut results = ProbeResults { detected: Some(result), ..Default::default() };
        assert_eq!(results.candidate(), Some(Path::new("detected.exe")));
        assert_eq!(results.test_label(&config.ripgrep_executable_path), "not tested");
        let Output::Tested(path, result) = run_tool(Tool::Test, &config, || panic!(), fake, || panic!()) else { panic!() };
        results.tested = Some((path, result));
        assert!(results.test_label(&config.ripgrep_executable_path).contains("fallback"));
        assert_eq!(results.test_label(Path::new("tools//rg.exe")), "not tested");
        assert_eq!(results.test_label(Path::new("detected.exe")), "not tested");
    }

    #[test]
    fn file_search_static_diagnostics_show_warnings_without_probing_and_track_spelling() {
        let config = FileSearchSettings {
            global_search_roots: vec![],
            ripgrep_executable_path: "tools/rg.exe".into(),
            ..Default::default()
        };
        let text = diagnostics_text(&config, FileSearchDiagnosticsState::from_settings(&config));
        assert!(text.contains("Missing ripgrep executable"));
        assert!(text.contains("detected rg: not checked"));
        assert!(text.contains("detected es.exe: not checked"));
        let mut draft = config.clone();
        Ripgrep.edit(&mut draft, 0, "tools//rg.exe".into()).unwrap();
        assert!(!FileSearchConfiguration::matches(&config, &draft));
    }

    #[test]
    fn file_search_open_folder_requires_current_resolution_and_effect_authority() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("rg.exe");
        std::fs::write(&exe, b"fake").unwrap();
        let resolution = RipgrepResolution {
            path: exe.clone(), source: ExecutableResolutionSource::ConfiguredPath,
            version: Some("rg 1".into()), warnings: vec![],
        };
        let configured = Path::new("tools/rg.exe");
        let mut results = ProbeResults {
            tested: Some((configured.into(), Some(resolution.clone()))), ..Default::default()
        };
        assert_eq!(results.folder_target(configured), Some(exe.as_path()));
        assert!(results.folder_target(Path::new("tools//rg.exe")).is_none());
        results.detected = Some(Some(resolution.clone()));
        assert_eq!(results.folder_target(Path::new("other")), Some(exe.as_path()));
        results.tested = Some((configured.into(), Some(RipgrepResolution { version: None, ..resolution })));
        assert!(results.folder_target(configured).is_none());
        assert!(open_resolved_folder(&exe, || false, |_| panic!()).is_err());
        open_resolved_folder(&exe, || true, |folder| {
            assert_eq!(folder, dir.path());
            Ok(())
        }).unwrap();
        std::fs::remove_file(&exe).unwrap();
        assert!(open_resolved_folder(&exe, || true, |_| panic!()).is_err());
    }
}
