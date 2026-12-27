//! Saved Regex presets and their serialized canonical store.
use super::regex_tester::{RegexWorkspace, Section};
use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::component::ActiveTheme;
use multi_launcher::regex_tester::{
    PresetContent, PresetId, PresetInput, PresetStore, RegexPreset,
};
use std::path::PathBuf;

pub(super) const WAIT_RESTART: &str = "Wait for Regex Tester presets to finish before restarting.";
pub(super) const WAIT_QUIT: &str = "Wait for Regex Tester presets to finish before quitting.";
pub(super) const WAIT_CLOSE: &str = "Wait for Regex Tester presets to finish before closing.";
fn is_wait(message: &str) -> bool {
    matches!(message, WAIT_RESTART | WAIT_QUIT | WAIT_CLOSE)
}

#[derive(Clone)]
struct Confirmation {
    generation: u64,
    token: u64,
    mount: utility_mount::MountReceipt,
    reviewed: Arc<RegexPreset>,
}

pub(super) struct PresetLane {
    path: Option<PathBuf>,
    store: Arc<Mutex<Option<PresetStore>>>,
    busy: bool,
    initialized: bool,
    generation: u64,
    entries: Arc<Vec<RegexPreset>>,
    writable: bool,
    diagnostic: Option<String>,
    selected: Option<PresetId>,
    pub(super) name: String,
    include_sample: bool,
    include_replacement: bool,
    confirmation: Option<Confirmation>,
    confirmation_revision: u64,
}
impl PresetLane {
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            store: Arc::new(Mutex::new(None)),
            busy: false,
            initialized: false,
            generation: 0,
            entries: Arc::new(Vec::new()),
            writable: false,
            diagnostic: None,
            selected: None,
            name: String::new(),
            include_sample: false,
            include_replacement: false,
            confirmation: None,
            confirmation_revision: 0,
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.busy
    }
    pub(super) fn has_confirmation(&self) -> bool {
        self.confirmation.is_some()
    }
    pub(super) fn can_edit_name(&self) -> bool {
        !self.busy && self.confirmation.is_none()
    }
    pub(super) fn blocks_host(&self) -> bool {
        self.busy || self.confirmation.is_some()
    }
    pub(super) fn cancel_confirmation(&mut self) -> bool {
        let removed = self.confirmation.take().is_some();
        if removed {
            self.confirmation_revision = self.confirmation_revision.wrapping_add(1);
        }
        removed
    }
}

enum Operation {
    Inspect,
    Reload,
    Create(PresetInput),
    Rename(PresetId, String),
    Update(PresetId, PresetContent),
    Delete(RegexPreset),
}
fn perform(
    store: &mut PresetStore,
    operation: Operation,
) -> (
    Vec<RegexPreset>,
    bool,
    Option<String>,
    bool,
    Option<PresetId>,
) {
    let reloading = matches!(&operation, Operation::Reload);
    let result = match operation {
        Operation::Inspect => Ok(None),
        Operation::Reload => store.reload().map(|()| None),
        Operation::Create(input) => store.create(input).map(Some),
        Operation::Rename(id, name) => store.rename(id, &name).map(|()| None),
        Operation::Update(id, content) => store.update_content(id, content).map(|()| None),
        Operation::Delete(reviewed) => store.delete_checked(&reviewed).map(|()| None),
    };
    let reloaded = reloading && result.is_ok();
    let (created, error) = match result {
        Ok(created) => (created, None),
        Err(error) => (None, Some(error.to_string())),
    };
    let diagnostic = store
        .diagnostic()
        .map(|diagnostic| diagnostic.message.clone())
        .or(error);
    (
        store.entries().to_vec(),
        store.is_writable(),
        diagnostic,
        reloaded,
        created,
    )
}

impl RegexWorkspace {
    pub(super) fn inspect_presets(&mut self, cx: &mut Context<Self>) {
        self.presets.generation = self.presets.generation.wrapping_add(1);
        if !self.presets.initialized {
            self.preset_operation(Operation::Inspect, cx);
        }
    }

    fn preset_operation(&mut self, operation: Operation, cx: &mut Context<Self>) {
        if self.presets.busy || !self.open || self.rehosting || self.admission.is_fenced() {
            return;
        }
        let Some(path) = self.presets.path.clone() else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.presets.busy = true;
        let store = self.presets.store.clone();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let mut store = store
                .lock()
                .map_err(|_| "Preset store is unavailable.".to_owned())?;
            let store = store.get_or_insert_with(|| PresetStore::open(path));
            Ok::<_, String>(perform(store, operation))
        });
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = owner.update(cx, |view, cx| {
                view.presets.busy = false;
                match result {
                    Ok((entries, writable, diagnostic, reloaded, created)) => {
                        let changed = !view.presets.initialized
                            || reloaded
                            || view.presets.entries.as_ref() != &entries;
                        if changed {
                            view.presets.generation = view.presets.generation.wrapping_add(1);
                            view.presets.cancel_confirmation();
                        }
                        view.presets.initialized = true;
                        view.presets.entries = Arc::new(entries);
                        view.presets.writable = writable;
                        view.presets.diagnostic = diagnostic;
                        if let Some(id) = created {
                            view.presets.selected = Some(id);
                        }
                        if view.presets.selected.is_some_and(|id| {
                            !view.presets.entries.iter().any(|entry| entry.id == id)
                        }) {
                            view.presets.selected = None;
                        }
                    }
                    Err(error) => view.presets.diagnostic = Some(error),
                }
                let _ = view.root.update(cx, |root, cx| {
                    if root.restart_status.as_deref().is_some_and(is_wait) {
                        root.restart_status = None;
                        cx.notify();
                    }
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn preset_content(&self) -> PresetContent {
        PresetContent {
            pattern: self.session.draft.pattern.clone(),
            flags: self.session.draft.flags,
            sample_text: self
                .presets
                .include_sample
                .then(|| self.session.draft.test_text.clone()),
            replacement: self
                .presets
                .include_replacement
                .then(|| self.session.draft.replacement.clone()),
            test_cases: self.session.draft.test_cases.clone(),
        }
    }
    fn load_preset(&mut self, preset: &RegexPreset, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.draft.pattern != preset.pattern {
            self.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
        }
        self.clipboard_epochs.main_changed(true);
        if preset.sample_text.is_some() {
            self.clipboard_epochs.source.fetch_add(1, Ordering::AcqRel);
        }
        if preset.replacement.is_some() {
            self.clipboard_epochs
                .replacement
                .fetch_add(1, Ordering::AcqRel);
        }
        self.session.draft.pattern = preset.pattern.clone();
        self.session.draft.flags = preset.flags;
        if let Some(text) = &preset.sample_text {
            self.session.draft.test_text = text.clone();
        }
        if let Some(text) = &preset.replacement {
            self.session.draft.replacement = text.clone();
        }
        self.session.draft.test_cases = preset.test_cases.clone();
        self.mount.case_receipt = self.mount.case_owner.attach();
        self.mount.cases.clear();
        self.session
            .mark_test_cases_changed(std::time::Instant::now());
        if preset.pattern.len() <= self.session.policy().pattern_bytes {
            self.mount.pattern.focus_handle(cx).focus(window, cx);
        } else {
            self.focus_anchor(window, cx);
        }
        self.finish_prepared_change(cx);
        let displayed_pattern = super::regex_tester::editable_pattern(
            &preset.pattern,
            self.session.policy().pattern_bytes,
        );
        self.mount.pattern.update(cx, |input, cx| {
            input.set_value(displayed_pattern, window, cx)
        });
        if let Some(text) = &preset.sample_text {
            self.mount
                .text
                .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        }
        if let Some(text) = &preset.replacement {
            self.mount
                .replacement
                .update(cx, |input, cx| input.set_value(text.clone(), window, cx));
        }
        super::regex_cases::sync_editors(self, window, cx);
    }
}

type Draft = Option<std::rc::Rc<std::cell::RefCell<JumpGeometryDraft>>>;
use super::regex_jump::{Control, Role};
use multi_launcher::launcher::jump_mode::TargetKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Action {
    Reload,
    Row(u64, usize, PresetId),
    Sample,
    Replacement,
    Save,
    Load(PresetId),
    Rename(PresetId),
    Update(PresetId),
    Delete(PresetId),
    Review(u64, u64, PresetId, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct JumpScope {
    pub generation: u64,
    pub count: usize,
    selected: Option<PresetId>,
    busy: bool,
    reload: bool,
    writable: bool,
    pub review: Option<(u64, PresetId)>,
}

impl JumpScope {
    pub fn new(view: &RegexWorkspace) -> Option<Self> {
        if !view.showing(Section::Presets) {
            return None;
        }
        Self::from_lane(&view.presets, &view.mount.receipt)
    }

    fn from_lane(lane: &PresetLane, mount: &utility_mount::MountReceipt) -> Option<Self> {
        if !mount.is_current() {
            return None;
        }
        let selected = lane
            .selected
            .filter(|id| lane.entries.iter().any(|entry| entry.id == *id));
        let review = if let Some(item) = &lane.confirmation {
            if !item.mount.matches(mount)
                || !item.mount.is_current()
                || item.generation != lane.generation
                || selected != Some(item.reviewed.id)
                || !lane
                    .entries
                    .iter()
                    .any(|entry| entry == item.reviewed.as_ref())
            {
                return None;
            }
            Some((item.token, item.reviewed.id))
        } else {
            None
        };
        Some(Self {
            count: lane.entries.len(),
            generation: lane.generation,
            selected,
            busy: lane.busy,
            reload: lane.path.is_some(),
            writable: lane.initialized && lane.writable,
            review,
        })
    }

    pub fn editor(self) -> bool {
        !self.busy && self.review.is_none()
    }

    pub fn retains(self, action: Action) -> bool {
        match action {
            Action::Row(generation, index, _) => {
                generation == self.generation && index < self.count
            }
            Action::Load(id) | Action::Rename(id) | Action::Update(id) | Action::Delete(id) => {
                self.selected == Some(id)
            }
            Action::Review(..) => self.allows(action),
            _ => true,
        }
    }

    pub fn allows(self, action: Action) -> bool {
        if self.busy {
            return false;
        }
        if let Action::Review(generation, token, id, confirm) = action {
            return generation == self.generation
                && self.review == Some((token, id))
                && self.selected == Some(id)
                && (!confirm || self.writable);
        }
        if self.review.is_some() {
            return false;
        }
        match action {
            Action::Reload => self.reload,
            Action::Row(generation, index, _) => {
                generation == self.generation && index < self.count
            }
            Action::Sample | Action::Replacement => true,
            Action::Save => self.writable,
            Action::Load(id) => self.selected == Some(id),
            Action::Rename(id) | Action::Update(id) | Action::Delete(id) => {
                self.writable && self.selected == Some(id)
            }
            Action::Review(..) => false,
        }
    }
}

impl Action {
    pub fn metadata(self) -> (&'static str, TargetKind, u64) {
        match self {
            Self::Reload => ("Reload presets", TargetKind::Button, 0),
            Self::Row(_, index, _) => ("Saved preset", TargetKind::Action, 1 + index as u64),
            Self::Sample => ("Include sample text", TargetKind::Checkbox, 2),
            Self::Replacement => ("Include replacement", TargetKind::Checkbox, 3),
            Self::Save => ("Save preset", TargetKind::Button, 4),
            Self::Load(_) => ("Load preset", TargetKind::Button, 5),
            Self::Rename(_) => ("Rename preset", TargetKind::Button, 6),
            Self::Update(_) => ("Update preset", TargetKind::Button, 7),
            Self::Delete(_) => ("Request preset removal", TargetKind::Button, 8),
            Self::Review(_, _, _, true) => ("Confirm preset removal", TargetKind::Button, 0),
            Self::Review(_, _, _, false) => ("Cancel preset removal", TargetKind::Button, 1),
        }
    }
}

impl RegexWorkspace {
    pub(super) fn select_saved_preset(
        &mut self,
        generation: u64,
        index: usize,
        id: PresetId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !current(self, &self.mount.receipt, generation, window, cx)
            || self.presets.has_confirmation()
        {
            return false;
        }
        let Some(preset) = self.presets.entries.get(index).filter(|item| item.id == id) else {
            return false;
        };
        let name = preset.name.clone();
        self.presets.selected = Some(id);
        self.presets.name = name.clone();
        self.mount
            .preset_name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        cx.notify();
        true
    }
}

fn wrap(
    view: &RegexWorkspace,
    button: Button,
    action: Action,
    draft: Draft,
    app: &App,
) -> AnyElement {
    let jump = &view.mount.jump;
    let button = button.when(jump.core.controller.enabled(), |button| {
        button.pr(px(super::jump_mode::jump_badge_width(
            2,
            appearance::current(app).metrics,
        ) + 4.))
    });
    jump.button(button, Control::Preset(action), draft, app)
}

fn current(
    view: &RegexWorkspace,
    receipt: &utility_mount::MountReceipt,
    generation: u64,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    view.mount.window.window_id() == window.window_handle().window_id()
        && window.is_window_active()
        && !window.has_active_dialog(cx)
        && !window.has_active_prompt()
        && receipt.is_current()
        && receipt.matches(&view.mount.receipt)
        && view.open
        && !view.rehosting
        && !view.admission.is_fenced()
        && view.showing(Section::Presets)
        && view.presets.generation == generation
        && !view.presets.busy
}
#[inline(never)]
pub(super) fn render(
    view: &mut RegexWorkspace,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    let enabled = view.open && !view.rehosting && !view.admission.is_fenced() && !view.presets.busy;
    let panel = div().id("regex-presets").flex().flex_col().gap_2();
    if view.presets.has_confirmation() {
        return render_preset_confirmation(view, panel, enabled, draft, cx).into_any_element();
    }
    let panel = render_preset_list(view, panel, enabled, draft.clone(), cx);
    let panel = render_preset_editor(view, panel, enabled, draft.clone(), cx);
    let panel = render_preset_actions(view, panel, enabled, draft, cx);
    panel.into_any_element()
}

#[inline(never)]
fn render_preset_list(
    view: &RegexWorkspace,
    mut panel: Stateful<Div>,
    enabled: bool,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> Stateful<Div> {
    let receipt = view.mount.receipt.clone();
    let generation = view.presets.generation;
    let reload = receipt.clone();
    panel = panel.child(wrap(
        view,
        Button::new("regex-presets-reload")
            .label("Reload presets")
            .disabled(!enabled || view.presets.path.is_none() || view.presets.has_confirmation())
            .on_click(cx.listener(move |view, _, window, cx| {
                if current(view, &reload, generation, window, cx)
                    && !view.presets.has_confirmation()
                {
                    view.preset_operation(Operation::Reload, cx);
                }
            })),
        Action::Reload,
        draft.clone(),
        cx,
    ));
    if let Some(error) = &view.presets.diagnostic {
        panel = panel.child(Label::new(format!("Presets: {error}")).id("regex-presets-error"));
    }
    if view.presets.initialized && !view.presets.writable {
        panel = panel.child(
            Label::new("Preset writes are blocked. Repair the file and reload.")
                .id("regex-presets-blocked"),
        );
    }
    let mut rows = div()
        .id("regex-preset-list")
        .flex()
        .flex_col()
        .max_h(px(180.0))
        .overflow_y_scroll();
    for (index, preset) in view.presets.entries.iter().enumerate() {
        let id = preset.id;
        let row_receipt = receipt.clone();
        rows = rows.child(wrap(
            view,
            Button::new(SharedString::from(format!(
                "regex-preset-{generation}-{}",
                id.value()
            )))
            .label(preset.name.clone())
            .selected(view.presets.selected == Some(id))
            .disabled(!enabled || view.presets.confirmation.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if row_receipt.matches(&view.mount.receipt) && row_receipt.is_current() {
                    view.select_saved_preset(generation, index, id, window, cx);
                }
            })),
            Action::Row(generation, index, id),
            draft.clone(),
            cx,
        ));
    }
    panel.child(rows)
}

#[inline(never)]
fn render_preset_editor(
    view: &RegexWorkspace,
    mut panel: Stateful<Div>,
    enabled: bool,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> Stateful<Div> {
    let receipt = view.mount.receipt.clone();
    let generation = view.presets.generation;
    panel = panel.child(
        view.mount.jump.wrap(
            Input::new(&view.mount.preset_name)
                .disabled(!enabled || view.presets.confirmation.is_some())
                .aria_label("Preset name"),
            Role::PresetName,
            draft.clone(),
            cx,
        ),
    );
    for (key, label, selected) in [
        ("sample", "Include sample text", view.presets.include_sample),
        (
            "replacement",
            "Include replacement",
            view.presets.include_replacement,
        ),
    ] {
        let receipt = receipt.clone();
        let owner = cx.entity().downgrade();
        let control = Control::Preset(if key == "sample" {
            Action::Sample
        } else {
            Action::Replacement
        });
        panel = panel.child(
            view.mount.jump.wrap(
                Checkbox::new(SharedString::from(format!("regex-preset-{key}")))
                    .track_focus(&view.mount.jump.control_focus(control, cx))
                    .when(view.mount.jump.core.controller.enabled(), |checkbox| {
                        let metrics = appearance::current(cx).metrics;
                        checkbox
                            .min_h(px(super::jump_mode::jump_badge_height(metrics)))
                            .pr(px(super::jump_mode::jump_badge_width(2, metrics) + 4.))
                    })
                    .checked(selected)
                    .disabled(!enabled || view.presets.confirmation.is_some())
                    .accessibility_label(label)
                    .on_change(move |state, _, window, app| {
                        let _ = owner.update(app, |view, cx| {
                            if current(view, &receipt, generation, window, cx)
                                && view.presets.confirmation.is_none()
                            {
                                if key == "sample" {
                                    view.presets.include_sample = state == CheckboxState::Checked;
                                } else {
                                    view.presets.include_replacement =
                                        state == CheckboxState::Checked;
                                }
                                cx.notify();
                            }
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                CheckboxIndicator::new()
                                    .checked(selected)
                                    .size(px(16.0))
                                    .border_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(if selected { "✓" } else { "" }),
                            )
                            .child(
                                Label::new(label)
                                    .id(SharedString::from(format!("regex-preset-label-{key}"))),
                            ),
                    ),
                Role::Control(control),
                draft.clone(),
                cx,
            ),
        );
    }
    panel
}

fn buffer_summary(preset: &RegexPreset) -> String {
    let status = |buffer: &Option<String>| {
        if buffer.is_some() {
            "stored"
        } else {
            "omitted"
        }
    };
    format!(
        "Sample text: {} · Replacement: {}",
        status(&preset.sample_text),
        status(&preset.replacement)
    )
}

fn selected_context(preset: &RegexPreset, generation: u64, cx: &App) -> AnyElement {
    let id = |part: &str| {
        SharedString::from(format!(
            "regex-preset-detail-{generation}-{}-{part}",
            preset.id.value()
        ))
    };
    let muted = cx.theme().muted_foreground;
    let end = preset.pattern.floor_char_boundary(160);
    div().flex().flex_col().gap_1().min_w(px(0.)).border_t_1().pt_1()
        .border_color(appearance::to_hsla(appearance::current(cx).palette.control_border))
        .child(Label::new(format!("Selected: {}", preset.name)).id(id("name")).font_weight(gpui_kit::FontWeight::BOLD))
        .child(div().font_family("Consolas").child(Label::new(preset.pattern[..end].to_string()).id(id("pattern"))))
        .child(Label::new(format!("Flags {} · ID {}", preset.flags.suffix(), preset.id.value())).id(id("flags")).text_color(muted))
        .child(Label::new("Load restores pattern and flags. Stored buffers replace current values, including empty values; omitted buffers preserve current values.")
            .id(id("load-help")).text_color(muted))
        .child(Label::new(buffer_summary(preset)).id(id("buffers")).text_color(muted))
        .into_any_element()
}

#[inline(never)]
fn render_preset_actions(
    view: &RegexWorkspace,
    mut panel: Stateful<Div>,
    enabled: bool,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> Stateful<Div> {
    let receipt = view.mount.receipt.clone();
    let generation = view.presets.generation;
    let selected = view
        .presets
        .selected
        .and_then(|id| view.presets.entries.iter().find(|entry| entry.id == id));
    let writable = enabled
        && view.presets.initialized
        && view.presets.writable
        && view.presets.confirmation.is_none();
    let save = receipt.clone();
    panel = panel.child(wrap(
        view,
        Button::new("regex-preset-save")
            .label("Save new preset")
            .disabled(!writable)
            .on_click(cx.listener(move |view, _, window, cx| {
                if current(view, &save, generation, window, cx)
                    && view.presets.writable
                    && view.presets.confirmation.is_none()
                {
                    let content = view.preset_content();
                    view.preset_operation(
                        Operation::Create(PresetInput {
                            name: view.presets.name.clone(),
                            pattern: content.pattern,
                            flags: content.flags,
                            sample_text: content.sample_text,
                            replacement: content.replacement,
                            test_cases: content.test_cases,
                        }),
                        cx,
                    );
                }
            })),
        Action::Save,
        draft.clone(),
        cx,
    ));
    if let Some(preset) = selected {
        let id = preset.id;
        panel = panel.child(selected_context(preset, generation, cx));
        let load = receipt.clone();
        panel = panel.child(wrap(
            view,
            Button::new("regex-preset-load")
                .label("Load selected preset")
                .disabled(!enabled || view.presets.confirmation.is_some())
                .on_click(cx.listener(move |view, _, window, cx| {
                    if current(view, &load, generation, window, cx)
                        && view.presets.selected == Some(id)
                        && view.presets.confirmation.is_none()
                    {
                        let Some(preset) = view
                            .presets
                            .entries
                            .iter()
                            .find(|entry| entry.id == id)
                            .cloned()
                        else {
                            return;
                        };
                        view.load_preset(&preset, window, cx);
                    }
                })),
            Action::Load(id),
            draft.clone(),
            cx,
        ));
        let rename = receipt.clone();
        panel = panel.child(wrap(
            view,
            Button::new("regex-preset-rename")
                .label("Rename selected preset")
                .disabled(!writable)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if current(view, &rename, generation, window, cx)
                        && view.presets.writable
                        && view.presets.confirmation.is_none()
                        && view.presets.selected == Some(id)
                    {
                        view.preset_operation(Operation::Rename(id, view.presets.name.clone()), cx);
                    }
                })),
            Action::Rename(id),
            draft.clone(),
            cx,
        ));
        let update = receipt.clone();
        panel = panel.child(wrap(
            view,
            Button::new("regex-preset-update")
                .label("Update selected preset")
                .disabled(!writable)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if current(view, &update, generation, window, cx)
                        && view.presets.writable
                        && view.presets.confirmation.is_none()
                        && view.presets.selected == Some(id)
                    {
                        view.preset_operation(Operation::Update(id, view.preset_content()), cx);
                    }
                })),
            Action::Update(id),
            draft.clone(),
            cx,
        ));
        let delete = receipt.clone();
        panel = panel.child(wrap(
            view,
            Button::new("regex-preset-delete")
                .label("Delete selected preset…")
                .disabled(!writable)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if current(view, &delete, generation, window, cx)
                        && view.presets.writable
                        && view.presets.confirmation.is_none()
                        && view.presets.selected == Some(id)
                    {
                        let Some(reviewed) = view
                            .presets
                            .entries
                            .iter()
                            .find(|entry| entry.id == id)
                            .cloned()
                        else {
                            return;
                        };
                        view.retire_jump(cx);
                        view.inspectors.revoke(&view.clipboard_epochs);
                        view.presets.confirmation_revision =
                            view.presets.confirmation_revision.wrapping_add(1);
                        view.presets.confirmation = Some(Confirmation {
                            generation,
                            token: view.presets.confirmation_revision,
                            mount: delete.clone(),
                            reviewed: Arc::new(reviewed),
                        });
                        view.mount.preset_confirmation_focus.focus(window, cx);
                        cx.notify();
                    }
                })),
            Action::Delete(id),
            draft.clone(),
            cx,
        ));
    }
    panel
}

#[inline(never)]
fn render_preset_confirmation(
    view: &RegexWorkspace,
    mut panel: Stateful<Div>,
    enabled: bool,
    draft: Draft,
    cx: &mut Context<RegexWorkspace>,
) -> Stateful<Div> {
    if let Some(confirmation) = view.presets.confirmation.clone() {
        let confirm = confirmation.clone();
        let cancel = confirmation.clone();
        panel = panel.child(
            div()
                .id("regex-preset-confirmation-scope")
                .track_focus(&view.mount.preset_confirmation_focus)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Label::new(format!(
                        "Delete {:?} (ID {})?",
                        confirmation.reviewed.name,
                        confirmation.reviewed.id.value()
                    ))
                    .text_color(appearance::to_hsla(appearance::current(cx).palette.error))
                    .id("regex-preset-confirmation"),
                )
                .child(wrap(
                    view,
                    Button::new("regex-preset-confirm-delete")
                        .label("Confirm delete")
                        .disabled(!enabled || !view.presets.writable)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if current(view, &confirm.mount, confirm.generation, window, cx)
                                && JumpScope::new(view).is_some_and(|scope| {
                                    scope.allows(Action::Review(
                                        confirm.generation,
                                        confirm.token,
                                        confirm.reviewed.id,
                                        true,
                                    ))
                                })
                                && view.presets.writable
                                && view.presets.confirmation.as_ref().is_some_and(|item| {
                                    item.token == confirm.token
                                        && item.generation == confirm.generation
                                        && item.reviewed == confirm.reviewed
                                })
                                && view.presets.selected == Some(confirm.reviewed.id)
                            {
                                view.focus_anchor(window, cx);
                                view.presets.cancel_confirmation();
                                view.preset_operation(
                                    Operation::Delete((*confirm.reviewed).clone()),
                                    cx,
                                );
                            }
                        })),
                    Action::Review(
                        confirmation.generation,
                        confirmation.token,
                        confirmation.reviewed.id,
                        true,
                    ),
                    draft.clone(),
                    cx,
                ))
                .child(wrap(
                    view,
                    Button::new("regex-preset-cancel-delete")
                        .label("Cancel")
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if current(view, &cancel.mount, cancel.generation, window, cx)
                                && JumpScope::new(view).is_some_and(|scope| {
                                    scope.allows(Action::Review(
                                        cancel.generation,
                                        cancel.token,
                                        cancel.reviewed.id,
                                        false,
                                    ))
                                })
                                && view.presets.confirmation.as_ref().is_some_and(|item| {
                                    item.token == cancel.token
                                        && item.generation == cancel.generation
                                        && item.reviewed == cancel.reviewed
                                })
                            {
                                view.focus_anchor(window, cx);
                                view.presets.cancel_confirmation();
                                cx.notify();
                            }
                        })),
                    Action::Review(
                        confirmation.generation,
                        confirmation.token,
                        confirmation.reviewed.id,
                        false,
                    ),
                    draft.clone(),
                    cx,
                )),
        );
    }
    panel
}
#[cfg(test)]
mod tests {
    use super::{Operation, perform};
    use multi_launcher::regex_tester::{PresetInput, PresetStore, RegexFlags, RegexTestCases};

    #[test]
    fn preset_review_is_exclusive_and_bound_to_the_exact_opening_selection_and_publication() {
        use super::{
            Action, Confirmation, JumpScope, PresetId, PresetLane, RegexPreset, utility_mount,
        };
        use std::sync::Arc;
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let mut lane = PresetLane::new(Some("unused".into()));
        let id = PresetId::new(1).unwrap();
        let other = PresetId::new(2).unwrap();
        let preset = RegexPreset {
            id,
            name: "Digits".into(),
            pattern: "digit".into(),
            flags: Default::default(),
            sample_text: Some(String::new()),
            replacement: None,
            test_cases: Default::default(),
        };
        lane.entries = Arc::new(vec![preset.clone()]);
        assert_eq!(
            super::buffer_summary(&preset),
            "Sample text: stored · Replacement: omitted"
        );
        lane.selected = Some(id);
        lane.initialized = true;
        lane.writable = true;
        lane.generation = 4;
        let current = |lane: &PresetLane| JumpScope::from_lane(lane, &mount).unwrap();
        let row = Action::Row(4, 0, id);
        assert!(current(&lane).allows(row));
        assert!(!current(&lane).allows(Action::Row(3, 0, id)));
        assert!(!current(&lane).allows(Action::Delete(other)));
        lane.busy = true;
        assert!(!current(&lane).allows(row));
        assert!(!current(&lane).allows(Action::Reload));
        lane.busy = false;
        lane.writable = false;
        assert!(current(&lane).allows(Action::Load(id)));
        assert!(!current(&lane).allows(Action::Save));
        lane.writable = true;
        let open = |token| Confirmation {
            generation: 4,
            token,
            mount: mount.clone(),
            reviewed: Arc::new(preset.clone()),
        };
        lane.confirmation = Some(open(1));
        let confirm = Action::Review(4, 1, id, true);
        let cancel = Action::Review(4, 1, id, false);
        assert!(current(&lane).allows(confirm) && current(&lane).allows(cancel));
        assert!(!current(&lane).allows(row) && !current(&lane).editor());
        assert!(lane.cancel_confirmation());
        assert!(!current(&lane).allows(confirm));
        assert_eq!(lane.entries[0], preset);
        lane.confirmation = Some(open(3));
        assert!(!current(&lane).allows(confirm) && !current(&lane).allows(cancel));
        lane.selected = Some(other);
        assert!(JumpScope::from_lane(&lane, &mount).is_none());
        lane.selected = Some(id);
        Arc::make_mut(&mut lane.entries)[0].sample_text = None;
        assert!(JumpScope::from_lane(&lane, &mount).is_none());
        lane.entries = Arc::new(vec![preset]);
        let replacement = owner.attach();
        assert!(JumpScope::from_lane(&lane, &replacement).is_none());
    }

    #[test]
    fn reviewed_delete_rejects_a_changed_optional_buffer_then_removes_only_the_exact_entry() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("review.json");
        let mut store = PresetStore::open(path.clone());
        let mut input = PresetInput {
            name: "Digits".into(),
            pattern: r"\d".into(),
            flags: RegexFlags::default(),
            sample_text: Some(String::new()),
            replacement: None,
            test_cases: RegexTestCases::default(),
        };
        let reviewed = perform(&mut store, Operation::Create(input.clone())).0[0].clone();
        input.name = "Second".into();
        let initial = perform(&mut store, Operation::Create(input)).0;
        let bytes = std::fs::read(&path).unwrap();
        let mut stale = reviewed.clone();
        stale.sample_text = None;
        let (after, _, diagnostic, _, _) = perform(&mut store, Operation::Delete(stale));
        assert!(diagnostic.is_some());
        assert_eq!(after, initial);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let (remaining, _, diagnostic, _, _) = perform(&mut store, Operation::Delete(reviewed));
        assert!(diagnostic.is_none());
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].name, "Second");
    }

    #[test]
    fn failed_reload_preserves_published_rows_and_corrupt_bytes_until_repaired() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("regex_presets.json");
        let mut store = PresetStore::open(path.clone());
        let (rows, writable, diagnostic, _, _) = perform(
            &mut store,
            Operation::Create(PresetInput {
                name: "sample".into(),
                pattern: "abc".into(),
                flags: RegexFlags::default(),
                sample_text: Some(String::new()),
                replacement: None,
                test_cases: RegexTestCases::default(),
            }),
        );
        assert!(writable && diagnostic.is_none());
        let good_bytes = std::fs::read(&path).unwrap();
        let corrupt = b"{broken";
        std::fs::write(&path, corrupt).unwrap();
        let (after, writable, diagnostic, reloaded, _) = perform(&mut store, Operation::Reload);
        assert_eq!(after, rows);
        assert!(!writable && diagnostic.is_some() && !reloaded);
        assert_eq!(std::fs::read(&path).unwrap(), corrupt);
        std::fs::write(&path, good_bytes).unwrap();
        let (restored, writable, diagnostic, reloaded, _) = perform(&mut store, Operation::Reload);
        assert_eq!(restored, rows);
        assert!(writable && diagnostic.is_none() && reloaded);
        assert_eq!(restored[0].sample_text.as_deref(), Some(""));
        assert_eq!(restored[0].replacement, None);
    }
}
