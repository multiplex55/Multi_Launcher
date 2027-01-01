use super::*;
use gpui_kit::component::input::InputEvent;
use floating_workspace::{
    FittedFloatingRect, FloatingWindowKey, MountIdentity, PointerCapturePayload, PointerKind,
};
use multi_launcher::mkmacro::MkValue;

mod native;
pub(super) mod review;
mod condition;
mod notify;
mod process;
mod play_sound;
mod direct_open;
mod image_assets;
#[cfg(test)]
mod image_initialization_tests;
#[cfg(test)]
mod action_matrix_tests;
mod image_test;
mod pixel_test;
mod pixel_color;
mod ocr_actions;
mod ocr_test;
mod binding_form;
mod clipboard_write;
mod mouse_targets;
pub(super) use binding_form::BindingContext;
mod repeat_form;
mod catalog_terminators;
mod numeric_fields;
mod action_numeric;
mod mouse_numeric;
mod position_picker;
mod region;
mod visual_regions;
pub(super) mod activation;
mod window_picker;
pub(in crate::gpui_frontend) use native::{ChildHosts, NativeChild};

pub(in crate::gpui_frontend) const CATALOG_KEY: FloatingWindowKey =
    FloatingWindowKey::MkMacroCatalog;
pub(in crate::gpui_frontend) const EDITOR_KEY: FloatingWindowKey =
    FloatingWindowKey::MkMacroActionEditor;

pub(in crate::gpui_frontend) fn dimensions(
    key: FloatingWindowKey,
) -> (
    PreferredWindowSize,
    PreferredWindowSize,
    PreferredWindowSize,
) {
    use utility_host::HostedUtility as _;
    let (width, height) = if key == CATALOG_KEY {
        NativeChild::<false>::INITIAL
    } else {
        NativeChild::<true>::INITIAL
    };
    (
        PreferredWindowSize {
            width: 300.,
            height: 240.,
        },
        PreferredWindowSize {
            width: 2000.,
            height: 1600.,
        },
        PreferredWindowSize { width, height },
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Receipt {
    Manager { macro_id: u64, origin: Child },
    Review { epoch: u64, step: multi_launcher::mkmacro::ReviewStepId },
}

impl Receipt {
    fn stored_common(self, common: step_fields::Common) -> Option<step_fields::Common> {
        matches!(
            self,
            Self::Manager { origin: Child::Editor { step: Some(_), .. }, .. }
        ).then_some(common)
    }

    pub(super) fn matches(self, selected: Option<u64>, active: Child) -> bool {
        matches!(self, Self::Manager { macro_id, origin }
            if selected == Some(macro_id) && origin == active)
    }

    fn catalog(self) -> bool {
        matches!(self, Self::Manager { origin: Child::Catalog, .. })
    }

    fn admits(
        self,
        selected: Option<u64>,
        active: Child,
        shown: bool,
        mount: &utility_mount::MountReceipt,
    ) -> bool {
        shown && mount.is_current() && self.matches(selected, active)
    }
}

#[derive(Clone)]
pub(super) struct CatalogOffer {
    macro_id: u64,
    revision: Arc<()>,
    selection: Arc<()>,
    manager_mount: utility_mount::MountReceipt,
}

impl CatalogOffer {
    pub(super) fn capture(manager: &Manager, macro_id: u64) -> Self {
        Self {
            macro_id,
            revision: manager.draft.revision().clone(),
            selection: manager.step_selection_epoch.clone(),
            manager_mount: manager.mount.clone(),
        }
    }

    fn current(&self, manager: &Manager) -> bool {
        self.matches(manager.selected, manager.draft.revision(), &manager.step_selection_epoch, &manager.mount)
    }

    fn belongs_to(&self, selected: Option<u64>, mount: &utility_mount::MountReceipt) -> bool {
        self.manager_mount.is_current()
            && self.manager_mount.matches(mount)
            && selected == Some(self.macro_id)
    }

    fn matches(&self, selected: Option<u64>, revision: &Arc<()>, selection: &Arc<()>, mount: &utility_mount::MountReceipt) -> bool {
        self.belongs_to(selected, mount)
            && Arc::ptr_eq(&self.revision, revision)
            && Arc::ptr_eq(&self.selection, selection)
    }
}

#[derive(Clone)]
pub(super) struct CatalogSource {
    entity: EntityId,
    mount: utility_mount::MountReceipt,
}

impl Manager {
    pub(super) fn catalog_source(&self, cx: &App) -> Option<CatalogSource> {
        let pane = self.catalog.as_ref()?;
        let view = pane.read(cx);
        (self.child == Child::Catalog && view.catalog_offer_current(self) && !view.rehosting)
            .then(|| CatalogSource { entity: pane.entity_id(), mount: view.mount.clone() })
    }

    fn catalog_source_current(&self, source: &CatalogSource, cx: &App) -> bool {
        self.catalog.as_ref().is_some_and(|pane| {
            let view = pane.read(cx);
            source.entity == pane.entity_id() && source.mount.is_current()
                && source.mount.matches(&view.mount) && !view.rehosting
                && view.catalog_offer_current(self)
        })
    }

    pub(super) fn rebase_catalog(&self, source: CatalogSource, cx: &mut Context<Self>) {
        let Some(pane) = self.catalog.as_ref() else { return; };
        if source.entity != pane.entity_id() || !source.mount.is_current()
            || !source.mount.matches(&pane.read(cx).mount)
        {
            return;
        }
        let Some(id) = self.selected else { return; };
        let offer = CatalogOffer::capture(self, id);
        pane.update(cx, |pane, cx| {
            pane.catalog_offer = Some(offer);
            cx.notify();
        });
    }
}

struct Editor {
    binding_context: Option<BindingContext>,
    catalog_source: Option<CatalogSource>,
    payload: action_draft::Payload,
    payload_field_count: usize,
    block_intent: Option<repeat_authoring::Intent>,
    related: activation::Queue,
    condition: Option<condition::Tree>,
    fields: Vec<Entity<InputState>>,
    visual_title_edit: Option<usize>,
    visual_regions: Option<visual_regions::Drafts>,
    text: Option<Entity<TextareaState>>,
    clipboard_literal_initial: Option<String>,
    comment: Entity<TextareaState>,
    settings: action_draft::StepSettings,
    error: Option<String>,
}

fn child_interaction_allowed(folder_picker_pending: bool, live: impl FnOnce() -> bool) -> bool {
    !folder_picker_pending && live()
}

#[derive(Clone)]
struct EditorDraftReceipt {
    draft: EntityId,
    fields: Vec<(EntityId, SharedString)>,
}

impl EditorDraftReceipt {
    fn capture(editor: &Editor, fields: &[Entity<InputState>], app: &App) -> Self {
        Self {
            draft: editor.comment.entity_id(),
            fields: fields
                .iter()
                .map(|field| (field.entity_id(), field.read(app).value()))
                .collect(),
        }
    }

    fn matches(
        &self,
        editor: &Editor,
        fields: &[Entity<InputState>],
        app: &App,
    ) -> bool {
        editor.comment.entity_id() == self.draft
            && fields.len() == self.fields.len()
            && fields
                .iter()
                .zip(&self.fields)
                .all(|(field, (id, value))| {
                    field.entity_id() == *id && field.read(app).value() == *value
                })
    }
}

impl Editor {
    fn has_common_fields(&self) -> bool {
        self.fields.len().checked_sub(3) == Some(self.payload_field_count)
    }

    fn notify_title_empty(&self, cx: &App) -> bool {
        matches!(self.payload, action_draft::Payload::Notify(_))
            && self.fields[0].read(cx).value().trim().is_empty()
    }

    fn clipboard_prompt_destination_invalid(&self, cx: &App) -> bool {
        let index = match self.payload {
            action_draft::Payload::PromptInput(_) => 3,
            action_draft::Payload::ReadClipboardText { .. } => 0,
            _ => return false,
        };
        multi_launcher::mkmacro::variables::validate_variable_name(
            self.fields[index].read(cx).value().as_str(),
        ).is_err()
    }
}

pub(in crate::gpui_frontend) struct Pane {
    stored_common: Option<step_fields::Common>,
    manager: WeakEntity<Manager>,
    review: Option<review::Link>,
    root: WeakEntity<RootWindow>,
    receipt: Receipt,
    catalog_offer: Option<CatalogOffer>,
    catalog_error: Option<String>,
    host: AnyWindowHandle,
    field_host: WindowId,
    native_host: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    host_error: Rc<RefCell<Option<String>>>,
    transfer: Option<native::Transfer>,
    focus_field: Option<FieldFocus>,
    focus_when_active: bool,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    resize: FocusHandle,
    key_picker_focus: FocusHandle,
    key_capture_focus: FocusHandle,
    key_capture: Option<KeyCapture>,
    mouse_button_menu_epoch: Rc<std::cell::Cell<u64>>,
    repeat_form_menu_epoch: Rc<std::cell::Cell<u64>>,
    numeric_drag: Option<numeric_fields::NumericDrag>,
    variable_value_epoch: Rc<()>,
    mouse_numeric_epoch: Rc<()>,
    triggers: [FocusHandle; action_draft::Kind::ALL.len()],
    catalog_trigger: action_draft::Kind,
    notification_preview: Option<Rc<()>>,
    filter: Option<Entity<InputState>>,
    _filter_observer: Option<Subscription>,
    _notify_description_observer: Option<Subscription>,
    click_matcher_observers: Vec<Subscription>,
    _launcher_query_observer: Option<Subscription>,
    _process_arguments_observer: Option<Subscription>,
    editor: Option<Editor>,
    pixel_color: Option<pixel_color::Control>,
    position_picker: Option<position_picker::PositionPicker>,
    region_pick: Option<region::RegionPick>,
    region_capture_error: Option<String>,
    visual_test_feedback: Option<image_test::VisualTestFeedback>,
    visual_monitors: Option<Vec<multi_launcher::mkmacro::MonitorDescriptor>>,
    visual_monitor_generation: Rc<()>,
    ocr_languages: Option<Result<Vec<multi_launcher::mkmacro::OcrLanguageInfo>, String>>,
    ocr_language_request: Option<Rc<()>>,
    ocr_language_generation: Rc<()>,
    ocr_test_preview: Option<ocr_test::OcrTestPreview>,
    position_capture_error: Option<String>,
    window_picker: Option<Entity<window_picker::Picker>>,
    folder_picker: Option<Arc<()>>,
    image_picker: Option<Arc<()>>,
    pending_image_import: Option<image_assets::PendingImageImport>,
    image_assets: Vec<multi_launcher::mkmacro::MkImageRef>,
    image_refresh: Rc<()>,
    image_browser_query: Option<Entity<InputState>>,
    image_preview: Option<image_assets::ImageAssetPreview>,
    image_preview_request: Rc<()>,
    image_crop: Option<image_assets::ImageCrop>,
    rehost_button_bounds: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    attached_frame_bounds: Rc<std::cell::Cell<Option<(MountIdentity, gpui::Bounds<gpui::Pixels>)>>>,
}

#[derive(Clone, Copy)]
enum FieldFocus {
    Input(usize),
    ActionText,
    Comment,
}

struct KeyCapture {
    draft: EntityId,
    phase: KeyCapturePhase,
    ticket: Rc<()>,
    _keys: Subscription,
    _blur: Subscription,
    _activation: Subscription,
}

enum KeyCapturePhase {
    Waiting,
    Held { key: String, complete: bool },
}

enum KeyCapturePress {
    Consume,
    Cancel,
    Chord(Vec<multi_launcher::mkmacro::MkKey>),
}

impl KeyCapturePhase {
    fn press(&mut self, key: &str, modifiers: Modifiers, held: bool) -> KeyCapturePress {
        if held || matches!(self, Self::Held { .. }) {
            return KeyCapturePress::Consume;
        }
        if key == "escape" {
            *self = Self::Held { key: key.into(), complete: true };
            return KeyCapturePress::Cancel;
        }
        let Some(chord) = action_draft::captured_key(key, modifiers) else {
            return KeyCapturePress::Consume;
        };
        *self = Self::Held { key: key.into(), complete: true };
        KeyCapturePress::Chord(chord)
    }

    fn retry(&mut self) {
        if let Self::Held { complete, .. } = self { *complete = false; }
    }

    /// Returns whether this was the captured release and whether capture is finished.
    fn release(&mut self, released: &str) -> Option<bool> {
        let Self::Held { key, complete } = self else { return None; };
        if key != released { return None; }
        let complete = *complete;
        *self = Self::Waiting;
        Some(complete)
    }
}

#[derive(Clone, Copy)]
enum CoordinateSelector {
    Click,
    Pixel,
    Move,
    Drag(action_draft::DragEndpoint),
}

fn coordinate_target_available(target: action_draft::ClickTarget, has_images: bool) -> bool {
    target != action_draft::ClickTarget::Image || has_images
}

enum Action {
    Open(action_draft::Kind, CatalogOffer, utility_mount::MountReceipt),
    OpenVisualWait(action_draft::VisualWaitPreset, CatalogOffer, utility_mount::MountReceipt),
    InsertElse(else_authoring::Intent, CatalogOffer, utility_mount::MountReceipt),
    InsertTerminator(catalog_terminators::Intent, CatalogOffer, utility_mount::MountReceipt),
    InsertLoop(action_draft::Kind, repeat_authoring::Intent, CatalogOffer, utility_mount::MountReceipt),
    Close,
    Apply(
        MkAction,
        step_fields::Common,
        action_draft::StepSettings,
        Option<repeat_authoring::Intent>,
        Option<binding_form::OpenTarget>,
        activation::RelatedActions,
    ),
}

#[derive(Clone)]
struct MouseButtonChoice {
    pane: WeakEntity<Pane>,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    draft: EntityId,
    opening: u64,
    expected: multi_launcher::mkmacro::MkMouseButton,
    selected: multi_launcher::mkmacro::MkMouseButton,
}

impl MouseButtonChoice {
    fn deliver(self, popup_focus: Option<FocusHandle>, retries: u8, window: &mut Window, app: &mut App) {
        let waiting = self.pane.update(app, |pane, cx| {
            if !self.mount.is_current() || !self.mount.matches(&pane.mount)
                || self.receipt != pane.receipt || self.opening != pane.mouse_button_menu_epoch.get()
                || !pane.in_host(window) || !pane.interactive(cx)
                || !window.is_window_active() || window.has_active_dialog(cx)
                || !pane.native_host.is_some_and(|native| native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity))
            {
                return false;
            }
            let owner_is_current = if pane.review.is_some() {
                pane.scope_current(cx)
            } else {
                pane.manager.upgrade().is_some_and(|manager| manager.read(cx).action_editor
                    .as_ref().is_some_and(|editor| editor.entity_id() == cx.entity_id()))
            };
            if !owner_is_current {
                return false;
            }
            let stack = window.context_stack();
            let focus = window.focused(cx);
            if context_stack_has_primary(&stack, "PopupMenu") {
                return popup_focus.is_some() && focus == popup_focus;
            }
            if (focus.is_some() && !pane.owns_focus(window, cx))
                || context_stack_has_primary(&stack, "Dialog")
                || context_stack_has_primary(&stack, "AlertDialog")
            {
                return false;
            }
            if let Some(editor) = pane.editor.as_mut().filter(|editor| editor.comment.entity_id() == self.draft)
                && let Some(button) = editor.payload.mouse_button_mut()
                && *button == self.expected
            {
                *button = self.selected.clone();
                editor.error = None;
                cx.notify();
            }
            false
        }).unwrap_or(false);
        if waiting && retries > 0 {
            window.on_next_frame(move |window, app| self.deliver(popup_focus, retries - 1, window, app));
        }
    }
}

impl Pane {
    pub(in crate::gpui_frontend) fn native_key_capture_candidate(&self, receipt: PhysicalKeydown, window: &Window) -> bool {
        self.key_capture.is_some() && self.in_host(window)
            && self.native_host.is_some_and(|host| host.identity.hwnd == receipt.hwnd)
    }

    pub(in crate::gpui_frontend) fn handle_native_captured_key(
        &mut self, key: &gpui::Keystroke, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        self.native_host.is_some_and(|host| host.identity.hwnd == receipt.hwnd)
            && self.handle_captured_key(key, receipt.held, window, cx)
    }

    fn key_capture_current(&self, draft: EntityId, window: &mut Window, cx: &mut App) -> bool {
        self.interactive(cx)
            && self.in_host(window)
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
            && !context_stack_has_primary(&window.context_stack(), "MkMacroSuggestions")
            && self.key_capture_focus.is_focused(window)
            && self.native_host.is_none_or(|host| current_foreground_identity() == Some(host.identity))
            && self.editor.as_ref().is_some_and(|editor| editor.comment.entity_id() == draft)
    }

    fn start_key_capture(&mut self, draft: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || !self.editor.as_ref().is_some_and(|editor| editor.comment.entity_id() == draft)
            || self.native_host.is_some_and(|host| current_foreground_identity() != Some(host.identity))
        { return; }
        if self.key_capture.take().is_some() {
            cx.notify();
            return;
        }

        // Key bindings are resolved before raw key-down handlers. Capture only
        // while this button owns focus, before any window or global action runs.
        let focus = self.key_capture_focus.clone();
        focus.focus(window, cx);
        let ticket = Rc::new(());
        let owner = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            // Native dispatch may already have handled this event. Interceptors
            // are all visited even after propagation is stopped.
            if window.default_prevented() { return; }
            if owner.update(cx, |pane, cx| pane.handle_captured_key(&event.keystroke, false, window, cx))
                .unwrap_or(false)
            {
                window.prevent_default();
                cx.stop_propagation();
            }
        });
        let blur_ticket = ticket.clone();
        let blur = cx.on_blur(&focus, window, move |pane, _, cx| {
            pane.retire_key_capture(&blur_ticket, cx);
        });
        let activation_ticket = ticket.clone();
        let activation = cx.observe_window_activation(window, move |pane, window, cx| {
            if !window.is_window_active() {
                pane.retire_key_capture(&activation_ticket, cx);
            }
        });
        self.key_capture = Some(KeyCapture {
            draft, phase: KeyCapturePhase::Waiting, ticket,
            _keys: keys, _blur: blur, _activation: activation,
        });
        cx.notify();
    }

    fn retire_key_capture(&mut self, ticket: &Rc<()>, cx: &mut Context<Self>) {
        if self.key_capture.as_ref().is_some_and(|capture| Rc::ptr_eq(&capture.ticket, ticket)) {
            self.key_capture = None;
            cx.notify();
        }
    }

    fn handle_captured_key(
        &mut self, key: &gpui::Keystroke, held: bool, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !self.in_host(window) { return false; }
        let Some(draft) = self.key_capture.as_ref().map(|capture| capture.draft) else { return false; };
        if !self.key_capture_current(draft, window, cx) {
            self.key_capture = None;
            cx.notify();
            return false;
        }
        let Some(capture) = self.key_capture.as_mut() else { return false; };
        let press = capture.phase.press(&key.key, key.modifiers, held);
        match press {
            KeyCapturePress::Chord(chord) => {
                if let Some(editor) = self.editor.as_mut() {
                    match editor.payload.apply_captured_keys(chord) {
                        Ok(()) => editor.error = None,
                        Err(error) => {
                            editor.error = Some(error.to_owned());
                            if let Some(capture) = self.key_capture.as_mut() { capture.phase.retry(); }
                        }
                    }
                }
            }
            KeyCapturePress::Consume | KeyCapturePress::Cancel => {}
        }
        cx.notify();
        true
    }

    fn release_captured_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = self.key_capture.as_ref().map(|capture| capture.draft) else { return false; };
        if !self.key_capture_current(draft, window, cx) { return false; }
        let released = self.key_capture.as_mut().and_then(|capture| capture.phase.release(key));
        if let Some(complete) = released {
            if complete { self.key_capture = None; }
            cx.notify();
            return true;
        }
        false
    }

    fn new(
        manager: WeakEntity<Manager>,
        root: WeakEntity<RootWindow>,
        receipt: Receipt,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        Self {
            manager,
            review: None,
            root,
            receipt,
            catalog_offer: None,
            catalog_error: None,
            host: window.window_handle(),
            field_host: window.window_handle().window_id(),
            native_host: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            host_error: Rc::default(),
            transfer: None,
            focus_field: None,
            focus_when_active: false,
            mount: owner.attach(),
            owner,
            focus: cx.focus_handle(),
            resize: cx.focus_handle(),
            key_picker_focus: cx.focus_handle(),
            key_capture_focus: cx.focus_handle(),
            key_capture: None,
            mouse_button_menu_epoch: Default::default(),
            repeat_form_menu_epoch: Default::default(),
            numeric_drag: None,
            variable_value_epoch: Rc::new(()),
            mouse_numeric_epoch: Rc::new(()),
            triggers: std::array::from_fn(|_| cx.focus_handle()),
            catalog_trigger: action_draft::Kind::Delay,
            notification_preview: None,
            filter: None,
            _filter_observer: None,
            _notify_description_observer: None,
            click_matcher_observers: Vec::new(),
            _launcher_query_observer: None,
            _process_arguments_observer: None,
            editor: None,
            stored_common: None,
            pixel_color: None,
            position_picker: None,
            region_pick: None,
            region_capture_error: None,
            visual_test_feedback: None,
            visual_monitors: None,
            visual_monitor_generation: Rc::new(()),
            ocr_languages: None,
            ocr_language_request: None,
            ocr_language_generation: Rc::new(()),
            ocr_test_preview: None,
            position_capture_error: None,
            window_picker: None,
            folder_picker: None,
            image_picker: None,
            pending_image_import: None,
            image_assets: Vec::new(),
            image_refresh: Rc::new(()),
            image_browser_query: None,
            image_preview: None,
            image_preview_request: Rc::new(()),
            image_crop: None,
            rehost_button_bounds: Rc::default(),
            attached_frame_bounds: Rc::default(),
        }
    }

    pub(super) fn catalog(
        manager: WeakEntity<Manager>,
        root: WeakEntity<RootWindow>,
        receipt: Receipt,
        offer: CatalogOffer,
        query: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pane = Self::new(manager, root, receipt, window, cx);
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search actions")
                .default_value(query)
        });
        pane._filter_observer = Some(cx.observe(&filter, |_, _, cx| cx.notify()));
        pane.filter = Some(filter);
        pane.catalog_offer = Some(offer);
        pane
    }

    pub(super) fn catalog_query(&self, cx: &App) -> String {
        self.filter
            .as_ref()
            .map(|filter| filter.read(cx).value().to_string())
            .unwrap_or_default()
    }

    pub(super) fn editor(
        manager: WeakEntity<Manager>,
        root: WeakEntity<RootWindow>,
        receipt: Receipt,
        payload: action_draft::Payload,
        common: step_fields::Common,
        settings: action_draft::StepSettings,
        block_intent: Option<repeat_authoring::Intent>,
        catalog_source: Option<CatalogSource>,
        binding_context: Option<BindingContext>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut pane = Self::new(manager, root, receipt, window, cx);
        let payload_values = payload.values();
        let payload_field_count = payload_values.len();
        let visual_regions = window_picker::has_visual_matcher(&payload, payload_field_count)
            .then(|| visual_regions::Drafts::new(&payload_values)).flatten();
        let text = match &payload {
            action_draft::Payload::Text(original) => Some((8, &original.text)),
            action_draft::Payload::Notify(original) => Some((4, &original.description)),
            action_draft::Payload::PromptInput(original) => Some((4, &original.prompt)),
            _ => None,
        }.map(|(rows, value)| cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(rows, 10)
                .default_value(value.clone())
        }));
        let text = if let action_draft::Payload::WriteClipboardText(payload) = &payload {
            let value = match &payload.source {
                multi_launcher::mkmacro::MkValueSource::Literal(MkValue::String(value)) => value.clone(),
                _ => String::new(),
            };
            Some(cx.new(|cx| TextareaState::new(window, cx).auto_grow(4, 10).default_value(value)))
        } else { text };
        let clipboard_literal_initial = if matches!(payload, action_draft::Payload::WriteClipboardText(_)) {
            text.as_ref().map(|text| text.read(cx).value().to_string())
        } else { None };
        let condition = match &payload {
            action_draft::Payload::If(condition)
            | action_draft::Payload::While(condition)
            | action_draft::Payload::WaitUntil { condition, .. } => {
                Some(condition::Tree::new(condition.clone(), window, cx))
            }
            _ => None,
        };
        let comment = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .default_value(settings.metadata.comment.clone())
        });
        let fields: Vec<_> = payload_values
            .into_iter()
            .chain([
                settings.metadata.label.clone(),
                common.repeat.to_string(),
                common.delay.to_string(),
            ])
            .map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
            .collect();
        let color_index = match &payload {
            action_draft::Payload::PixelFind(_) => Some(10),
            action_draft::Payload::PixelCheck(_) => Some(7),
            _ => None,
        };
        if let Some(index) = color_index {
            pane.pixel_color = Some(pixel_color::Control::new(&fields[index], window, cx));
        }
        pane._notify_description_observer = notify::observe_description(&payload, text.as_ref(), cx);
        if let Some(index) = Self::observed_action_field(&payload) {
            pane._filter_observer = Some(cx.observe(&fields[index], |_, _, cx| cx.notify()));
        }
        if matches!(payload, action_draft::Payload::CallMacro(_)) {
            let filter = cx.new(|cx| InputState::new(window, cx));
            pane._filter_observer = Some(cx.observe(&filter, |_, _, cx| cx.notify()));
            pane.filter = Some(filter);
        }
        pane.stored_common = receipt.stored_common(common);
        pane.editor = Some(Editor {
            binding_context,
            catalog_source,
            payload,
            payload_field_count,
            block_intent,
            related: activation::Queue::default(),
            condition,
            fields,
            visual_title_edit: None,
            visual_regions,
            text,
            clipboard_literal_initial,
            comment,
            settings,
            error: None,
        });
        if pane.editor.as_ref().is_some_and(|editor| {
            matches!(editor.payload, action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_))
                && matches!(editor.fields[4].read(cx).value().as_str(), "Monitor" | "Desktop")
        }) {
            pane.refresh_visual_monitors(cx);
        }
        pane.defer_image_initialization(window, cx);
        pane.ensure_ocr_languages(cx);
        pane.observe_click_matcher(window, cx);
        pane.observe_launcher_query(window, cx);
        pane.observe_process_arguments(window, cx);
        pane
    }

    // Editor construction can run inside a mutable Manager update. Reading the
    // manager for its store must wait until that update has completed.
    fn defer_image_initialization(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_ref().filter(|editor| matches!(
            editor.payload, action_draft::Payload::Image { .. } | action_draft::Payload::If(_)
                | action_draft::Payload::While(_) | action_draft::Payload::WaitUntil { .. }
                | action_draft::Payload::MouseClick { .. } | action_draft::Payload::MouseMove(_)
                | action_draft::Payload::MouseDrag(_) | action_draft::Payload::PixelCheck(_)
        )) else { return; };
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let pane = cx.weak_entity();
        window.defer(cx, move |window, app| {
            let _ = pane.update(app, |pane, cx| {
                if !mount.is_current() || !mount.matches(&pane.mount)
                    || !pane.editor.as_ref().is_some_and(|editor| editor.comment.entity_id() == draft)
                {
                    return;
                }
                let visual = pane.editor.as_ref().is_some_and(|editor| matches!(editor.payload,
                    action_draft::Payload::Image { .. } | action_draft::Payload::If(_)
                    | action_draft::Payload::While(_) | action_draft::Payload::WaitUntil { .. }
                ));
                if visual {
                    pane.initialize_image_browser(window, cx);
                }
                pane.refresh_image_assets(cx);
            });
        });
    }

    fn observed_action_field(payload: &action_draft::Payload) -> Option<usize> {
        use action_draft::Payload;
        match payload {
            Payload::Key { .. } | Payload::Hotkey { .. } | Payload::Notify(_)
            | Payload::OpenFolder(_) | Payload::OpenUrl(_) => Some(0),
            Payload::Ocr { .. } => Some(12),
            Payload::Screenshot(_) => Some(14),
            _ => payload.clipboard_observed_field(),
        }
    }

    fn observe_click_matcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use action_draft::{CLICK_REGEX, CLICK_TITLE, COORDINATE_FIELD_COUNT, ClickTarget};

        let Some(editor) = &self.editor else { return; };
        self.click_matcher_observers = [0, COORDINATE_FIELD_COUNT].into_iter()
            .filter(|&start| editor.payload.coordinate_target_at(start).is_some())
            .flat_map(|start| [
                (start, start + CLICK_TITLE, start + CLICK_REGEX),
                (start, start + CLICK_REGEX, start + CLICK_TITLE),
            ])
            .map(|(start, index, other)| {
                cx.subscribe_in(
                    &editor.fields[index],
                    window,
                    move |pane, source, event: &InputEvent, window, cx| {
                        if !matches!(event, InputEvent::Change)
                            || !pane.interactive(cx)
                            || source.read(cx).value().is_empty()
                        {
                            return;
                        }
                        let Some(editor) = pane.editor.as_mut() else {
                            return;
                        };
                        if source.entity_id() != editor.fields[index].entity_id()
                            || editor.payload.coordinate_target_at(start)
                                != Some(ClickTarget::MatchedWindow)
                        {
                            return;
                        }
                        editor.fields[other].update(cx, |input, cx| {
                            if !input.value().is_empty() {
                                input.set_value("", window, cx);
                            }
                        });
                        cx.notify();
                    },
                )
            })
            .collect();
        if let Some(fields) = editor.search_output_fields() {
            self.click_matcher_observers.extend(fields.iter().map(|field| {
                cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) { cx.notify(); }
                })
            }));
        }
        if matches!(editor.payload, action_draft::Payload::MouseClick { .. } | action_draft::Payload::MouseMove(_)) {
            if let Some(field) = editor.fields.get(action_draft::CLICK_PROCESS) {
                let draft = editor.comment.entity_id();
                self.click_matcher_observers.push(cx.observe(field, move |pane, source, cx| {
                    if pane.editor.as_ref().is_some_and(|editor| {
                        editor.comment.entity_id() == draft
                            && editor.fields.get(action_draft::CLICK_PROCESS)
                                .is_some_and(|field| field.entity_id() == source.entity_id())
                    }) {
                        cx.notify();
                    }
                }));
            }
        }
        if editor.payload.window_picker_shape().is_some() {
            for (index, other) in [(1, 2), (2, 1)] {
                self.click_matcher_observers.push(cx.subscribe_in(
                    &editor.fields[index],
                    window,
                    move |pane, source, event: &InputEvent, window, cx| {
                        if !matches!(event, InputEvent::Change) || !pane.interactive(cx) {
                            return;
                        }
                        if source.read(cx).value().is_empty() {
                            cx.notify();
                            return;
                        }
                        let Some(editor) = pane.editor.as_mut() else { return; };
                        if editor.payload.window_picker_shape().is_none()
                            || source.entity_id() != editor.fields[index].entity_id()
                        {
                            return;
                        }
                        editor.fields[other].update(cx, |input, cx| {
                            if !input.value().is_empty() {
                                input.set_value("", window, cx);
                            }
                        });
                        cx.notify();
                    },
                ));
            }
        }
        if window_picker::has_visual_matcher(&editor.payload, editor.payload_field_count)
            && editor.has_common_fields()
        {
            let draft = editor.comment.entity_id();
            let mount = self.mount.clone();
            for index in [7, 8] {
                let mount = mount.clone();
                self.click_matcher_observers.push(cx.subscribe_in(
                    &editor.fields[index],
                    window,
                    move |pane, source, event: &InputEvent, window, cx| {
                        if !matches!(event, InputEvent::Change)
                            || !mount.is_current() || !mount.matches(&pane.mount)
                            || !pane.in_host(window) || !pane.interactive(cx)
                        {
                            return;
                        }
                        let Some(editor) = pane.editor.as_mut().filter(|editor| {
                            editor.comment.entity_id() == draft && editor.has_common_fields()
                        }) else { return; };
                        let Some(mode) = editor.fields.get(4) else { return; };
                        let Some(other) = window_picker::visual_title_peer(
                            &editor.payload, editor.payload_field_count,
                            mode.read(cx).value().as_str(), index,
                        ) else { return; };
                        if editor.fields[index].entity_id() != source.entity_id() { return; }
                        editor.visual_title_edit = Some(index);
                        if !source.read(cx).value().is_empty()
                            && !editor.fields[other].read(cx).value().is_empty()
                        {
                            editor.fields[other].update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        cx.notify();
                    },
                ));
            }
        }
    }

    fn observe_launcher_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._launcher_query_observer = None;
        let Some(editor) = &self.editor else { return; };
        if !matches!(&editor.payload, action_draft::Payload::LauncherCommand(_)) {
            return;
        }
        let query_field = editor.fields[0].clone();
        let query_field_id = query_field.entity_id();
        let receipt = self.receipt;
        let mount = self.mount.clone();
        self._launcher_query_observer = Some(cx.subscribe_in(
            &query_field,
            window,
            move |pane, source, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change)
                    || source.entity_id() != query_field_id
                    || pane.receipt != receipt
                    || !mount.is_current()
                    || !mount.matches(&pane.mount)
                    || !pane.in_host(window)
                    || !pane.interactive(cx)
                {
                    return;
                }
                let Some(editor) = pane.editor.as_mut() else { return; };
                if editor
                    .fields
                    .first()
                    .is_none_or(|field| field.entity_id() != query_field_id)
                {
                    return;
                }
                if editor.payload.mark_launcher_query_edited() {
                    editor.error = None;
                    cx.notify();
                }
            },
        ));
    }

    fn observe_process_arguments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._process_arguments_observer = None;
        let Some(editor) = &self.editor else { return; };
        if !matches!(&editor.payload, action_draft::Payload::Process { .. }) {
            return;
        }
        let field = editor.fields[action_draft::PROCESS_ARGUMENTS_FIELD].clone();
        let field_id = field.entity_id();
        let receipt = self.receipt;
        let mount = self.mount.clone();
        self._process_arguments_observer = Some(cx.subscribe_in(
            &field,
            window,
            move |pane, source, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change)
                    || source.entity_id() != field_id
                    || pane.receipt != receipt
                    || !mount.is_current()
                    || !mount.matches(&pane.mount)
                    || !pane.in_host(window)
                    || !pane.interactive(cx)
                {
                    return;
                }
                let Some(editor) = pane.editor.as_mut() else { return; };
                if editor
                    .fields
                    .get(action_draft::PROCESS_ARGUMENTS_FIELD)
                    .is_none_or(|field| field.entity_id() != field_id)
                {
                    return;
                }
                if editor.payload.mark_process_arguments_edited() {
                    editor.error = None;
                    cx.notify();
                }
            },
        ));
    }

    #[inline(never)]
    fn text_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use multi_launcher::mkmacro::MkTextMode;
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let (action_draft::Payload::Text(payload), Some(text)) = (&editor.payload, &editor.text)
        else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        div()
            .id("mkmacro-text-fields")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("mkmacro-text-value")
                    .w_full()
                    .child(Textarea::new(text).aria_label("Text").disabled(!enabled)),
            )
            .child(
                div()
                    .id("mkmacro-text-mode")
                    .role(Role::Group)
                    .aria_label("Text mode")
                    .flex()
                    .items_center()
                    .gap_2()
                    .children(
                        [
                            ("mkmacro-text-type", "Type", MkTextMode::Type),
                            ("mkmacro-text-paste", "Paste", MkTextMode::Paste),
                        ]
                        .map(|(id, label, mode)| {
                            Button::new(id)
                                .label(label)
                                .selected(payload.mode == mode)
                                .tab_stop(enabled)
                                .disabled(!enabled)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    if !pane.interactive(cx) {
                                        return;
                                    }
                                    if let Some(editor) = pane.editor.as_mut()
                                        && let action_draft::Payload::Text(payload) =
                                            &mut editor.payload
                                    {
                                        payload.mode = mode.clone();
                                        editor.error = None;
                                        cx.notify();
                                    }
                                }))
                        }),
                    ),
            )
            .children((payload.mode == MkTextMode::Paste).then(|| {
                Label::new("Temporarily replaces clipboard text during playback and attempts to restore it. Non-text clipboard contents cannot be preserved.")
                    .id("mkmacro-text-paste-help").text_size(px(13.))
            }))
            .into_any_element()
    }

    fn launcher_command_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let action_draft::Payload::LauncherCommand(payload) = &editor.payload else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        div()
            .id("mkmacro-launcher-command-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .p_2()
            .child(
                Label::new("Launcher Command")
                    .id("mkmacro-launcher-command-heading")
                    .text_size(px(18.)),
            )
            .child(
                div()
                    .id("mkmacro-launcher-command-row")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Command").id("mkmacro-launcher-command-label"))
                    .child(
                        div().w(px(420.)).max_w_full().child(
                            Input::new(&editor.fields[0])
                                .aria_label("Command")
                                .disabled(!enabled),
                        ),
                    ),
            )
            .child(
                Label::new(
                    "Executes this text through Multi Launcher's normal search/command system.",
                )
                .id("mkmacro-launcher-command-help")
                .text_sm()
                .whitespace_normal(),
            )
            .child(
                Label::new(
                    "Examples: note list · note open daily-note · bm list · bm github · f list · calc 12 * 4 · Notepad",
                )
                .id("mkmacro-launcher-command-examples")
                .text_sm()
                .whitespace_normal(),
            )
            .when(payload.legacy_resolved_action.is_some(), |form| {
                form.child(
                    Label::new(
                        "This action was migrated from the older resolved-action format. Editing the Command converts it to normal Launcher-query behavior.",
                    )
                    .id("mkmacro-launcher-command-legacy")
                    .text_sm()
                    .whitespace_normal(),
                )
            })
            .child(
                Button::new("mkmacro-choose-launcher-command")
                    .label("Choose Launcher Command…")
                    .disabled(!enabled || self.review.is_some())
                    .on_click(cx.listener(|pane, _, window, cx| {
                        pane.open_launcher_picker(window, cx);
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn annotations_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use multi_launcher::mkmacro::MkStepAccent;
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let compact = self.compact_block_form();
        let palette = appearance::current(cx).palette;
        let separator = appearance::to_hsla(palette.control_border);
        let field_fill = appearance::to_hsla(palette.window_surface);
        let label_index = editor.payload_field_count;
        let bookmarked = editor.settings.metadata.bookmarked;
        let owner = cx.weak_entity();
        let theme = cx.theme();
        let bookmark_indicator = CheckboxIndicator::new()
            .checked(bookmarked)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.input)
            .when(bookmarked, |square| {
                square.bg(theme.accent).text_color(theme.accent_foreground)
            })
            .items_center()
            .justify_center()
            .child(if bookmarked { "✓" } else { "" });
        let mut section = div()
            .id("mkmacro-step-annotations")
            .flex()
            .flex_col()
            .gap_2()
            .when(compact, |section| section.gap_1().border_t_1().border_b_1()
                .border_color(separator).pt(px(6.)).pb(px(6.)))
            .child(Label::new("Annotations").id("mkmacro-annotations-heading"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Label").id("mkmacro-step-label-label")
                        .when(compact, |label| label.text_size(px(13.))))
                    .child(
                        div().min_w(px(100.))
                            .when(compact, |field| field.w(px(280.)).min_w(px(56.)))
                            .when(!compact, |field| field.flex_1())
                            .child(
                            Input::new(&editor.fields[label_index])
                                .aria_label("Label")
                                .disabled(!enabled)
                                .when(compact, |input| Styled::h(input.small().text_size(px(13.)).bg(field_fill), px(24.))),
                        ),
                    )
                    .child(
                        Checkbox::new("mkmacro-step-bookmark")
                            .checked(bookmarked)
                            .disabled(!enabled)
                            .accessibility_label("Bookmark")
                            .on_change(move |state, _, _, app| {
                                let _ = owner.update(app, |pane, cx| {
                                    if pane.interactive(cx)
                                        && let Some(editor) = pane.editor.as_mut()
                                        && editor.settings.metadata.bookmarked == bookmarked
                                    {
                                        editor.settings.metadata.bookmarked =
                                            state == CheckboxState::Checked;
                                        cx.notify();
                                    }
                                });
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(bookmark_indicator)
                                    .when(compact, |label| label.child(Label::new("Bookmark")
                                        .id("mkmacro-step-bookmark-label").text_size(px(13.))))
                                    .when(!compact, |label| label.child("Bookmark")),
                            ),
                    ),
            )
            .child(Label::new("Comment").id("mkmacro-step-comment-label")
                .when(compact, |label| label.text_size(px(13.))))
            .child(
                div()
                    .id("mkmacro-step-comment-field")
                    .w_full()
                    .min_h(px(if compact { 64. } else { 72. }))
                    .child(
                        Textarea::new(&editor.comment)
                            .aria_label("Comment")
                            .disabled(!enabled)
                            .when(compact, |textarea| Styled::h(textarea.small().text_size(px(13.)).bg(field_fill), px(64.))),
                    ),
            );
        if compact {
            return section.child(self.compact_repeat_accent(cx)).into_any_element();
        }
        section = section.child(Label::new("Accent").id("mkmacro-step-accent-label"));
        let accents = [
            ("Default", MkStepAccent::Default),
            ("Red", MkStepAccent::Red),
            ("Orange", MkStepAccent::Orange),
            ("Yellow", MkStepAccent::Yellow),
            ("Green", MkStepAccent::Green),
            ("Blue", MkStepAccent::Blue),
            ("Purple", MkStepAccent::Purple),
            ("Gray", MkStepAccent::Gray),
        ];
        section = section.child(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(
                    accents
                        .into_iter()
                        .enumerate()
                        .map(|(index, (label, accent))| {
                            Button::new(("mkmacro-step-accent", index))
                                .label(label)
                                .xsmall()
                                .selected(editor.settings.metadata.accent == accent)
                                .disabled(!enabled)
                                .tab_stop(enabled)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    if !pane.interactive(cx) {
                                        return;
                                    }
                                    if let Some(editor) = pane.editor.as_mut() {
                                        editor.settings.metadata.accent = accent;
                                        cx.notify();
                                    }
                                }))
                        }),
                ),
        );
        section.into_any_element()
    }

    #[inline(never)]
    fn on_error_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use action_draft::ErrorChoice;
        use multi_launcher::mkmacro::MkErrorPolicy;
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let current = editor.settings.on_error.clone();
        let current_retry = match &current {
            MkErrorPolicy::Retry(retry) => Some(retry.clone()),
            MkErrorPolicy::Stop | MkErrorPolicy::Continue => None,
        };
        if self.compact_block_form() {
            return div().flex().flex_col().gap_1()
                .child(self.compact_repeat_error_policy(cx))
                .children(current_retry.map(|retry| Label::new(format!(
                    "{} attempts · {} ms delay", retry.attempts, retry.delay_ms,
                )).id("mkmacro-on-error-retry-details")))
                .into_any_element();
        }
        let choices = [
            ("Stop", ErrorChoice::Stop),
            ("Continue", ErrorChoice::Continue),
            ("Retry", ErrorChoice::Retry),
        ];
        let mut section = div()
            .id("mkmacro-step-on-error")
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(Label::new("On error").id("mkmacro-on-error-label"));
        for (index, (label, choice)) in choices.into_iter().enumerate() {
            let selected = match (&current, choice) {
                (MkErrorPolicy::Stop, ErrorChoice::Stop)
                | (MkErrorPolicy::Continue, ErrorChoice::Continue)
                | (MkErrorPolicy::Retry(_), ErrorChoice::Retry) => true,
                _ => false,
            };
            section = section.child(
                Button::new(("mkmacro-on-error-choice", index))
                    .label(label)
                    .xsmall()
                    .selected(selected)
                    .disabled(!enabled)
                    .tab_stop(enabled)
                    .on_click(cx.listener(move |pane, _, _, cx| {
                        if !pane.interactive(cx) {
                            return;
                        }
                        if let Some(editor) = pane.editor.as_mut() {
                            editor.settings.select_error_policy(choice);
                            cx.notify();
                        }
                    })),
            );
        }
        if let Some(retry) = current_retry {
            section = section.child(
                Label::new(format!(
                    "{} attempts · {} ms delay",
                    retry.attempts, retry.delay_ms
                ))
                .id("mkmacro-on-error-retry-details"),
            );
        }
        section.into_any_element()
    }

    fn title(&self) -> &'static str {
        if self.editor.is_some() {
            "Action Editor"
        } else {
            "Add Action"
        }
    }
    fn mount_id(&self) -> Option<MountIdentity> {
        self.mount.is_current().then(|| MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        })
    }

    pub(in crate::gpui_frontend) fn retire(&mut self, cx: &mut Context<Self>) {
        self.image_crop = None;
        self.image_preview = None;
        self.image_preview_request = Rc::new(());
        self.pending_image_import = None;
        self.key_capture = None;
        let popup = self.popout.then_some(self.host);
        self.region_pick = None;
        self.region_capture_error = None;
        self.visual_test_feedback = None;
        self.position_picker = None;
        self.position_capture_error = None;
        self.owner.retire();
        if let Some(popup) = popup {
            cx.defer(move |app| {
                let _ = popup.update(app, |_, window, _| window.remove_window());
            });
        }
        cx.notify();
    }

    pub(super) fn independent_catalog(&self, manager: WindowId) -> bool {
        self.receipt.catalog() && self.mount.is_current()
            && self.popout && !self.rehosting
            && self.native_host.is_some_and(native_window_is_valid)
            && self.host.window_id() != manager
    }

    fn catalog_offer_current(&self, manager: &Manager) -> bool {
        self.catalog_offer.as_ref().is_some_and(|offer| offer.current(manager))
    }

    fn action_scope(&self, manager: &Manager) -> bool {
        if self.receipt.catalog() {
            manager.child == Child::Catalog
        } else {
            self.receipt.matches(manager.selected, manager.child)
        }
    }

    fn deliver(&self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if !self.in_host(window) || !self.dialog_interactive(cx)
            || (!matches!(&action, Action::Close) && self.reference_pending()) {
            return;
        }
        if let Some(review) = &self.review {
            review.deliver(self, action, window, cx);
            return;
        }
        if self.popout && let Some(native) = self.native_host {
            // Apply and Close can retire the mount before the native close
            // observer runs. Drain first, keeping the observer if validation fails.
            let root = self.root.clone();
            let mount = self.mount.clone();
            let catalog = self.receipt.catalog();
            window.defer(cx, move |window, app| {
                if !mount.is_current() || checked_native_window(window) != Ok(Some(native)) {
                    return;
                }
                let _ = root.update(app, |root, cx| {
                    let id = window.window_handle().window_id();
                    if catalog {
                        root.drain_mkmacro_action_geometry::<false>(&mount, id, native, cx);
                    } else {
                        root.drain_mkmacro_action_geometry::<true>(&mount, id, native, cx);
                    }
                });
            });
        }
        let Some(manager) = self.manager.upgrade() else { return; };
        let dispatch_epoch = manager.read(cx).child_dispatch_epoch.clone();
        let manager_host = manager.read(cx).host;
        let manager_mount = manager.read(cx).mount.clone();
        let navigate = matches!(&action, Action::Apply(_, _, _, _, Some(_), _));
        let editor_native = self.native_host;
        let owner = self.manager.clone();
        let receipt = self.receipt;
        let mount = self.mount.clone();
        let entity = cx.entity_id();
        let offered = match &action {
            Action::Open(_, offer, shown) | Action::OpenVisualWait(_, offer, shown) | Action::InsertElse(_, offer, shown)
                | Action::InsertTerminator(_, offer, shown)
                | Action::InsertLoop(_, _, offer, shown) => {
                if !shown.is_current() || !shown.matches(&mount) { return; }
                Some(offer.clone())
            }
            _ => None,
        };
        window.defer(cx, move |window, app| {
            let Some(owner) = owner.upgrade() else { return };
            let source_host = window.window_handle();
            if navigate && (!window.is_window_active() || window.has_active_dialog(app)
                || window.has_active_prompt() || context_stack_has_primary(&window.context_stack(), "PopupMenu"))
            {
                return;
            }
            let return_from = if navigate && source_host != manager_host && cfg!(windows) {
                let Some(native) = editor_native else { return };
                if checked_native_window(window) != Ok(Some(native))
                    || !native_window_is_valid(native)
                    || current_foreground_identity() != Some(native.identity)
                {
                    return;
                }
                Some(native)
            } else {
                None
            };
            let dispatch = |manager: &mut Manager, window: &mut Window, cx: &mut Context<Manager>| {
                let pane = if receipt.catalog() {
                    manager.catalog.as_ref()
                } else {
                    manager.action_editor.as_ref()
                };
                if !manager.open
                    || !Arc::ptr_eq(&dispatch_epoch, &manager.child_dispatch_epoch)
                    || manager.authoring_confirmation.is_some()
                    || manager.folder_operation.is_some()
                    || manager.busy()
                    || manager.fenced()
                    || manager.close_prompt
                    || !mount.is_current()
                    || !pane.is_some_and(|pane| {
                        let shown = pane.read(cx);
                        pane.entity_id() == entity && shown.mount.matches(&mount)
                            && shown.host == source_host && !shown.rehosting
                            && (!matches!(&action, Action::Apply(..)) || shown.image_apply_allowed())
                            && (if receipt.catalog() {
                                manager.child == Child::Catalog
                            } else {
                                receipt.admits(manager.selected, manager.child, true, &mount)
                            })
                    })
                {
                    return;
                }
                if matches!(&action, Action::Open(_, _, _) | Action::OpenVisualWait(_, _, _) | Action::InsertElse(_, _, _) | Action::InsertTerminator(_, _, _) | Action::InsertLoop(_, _, _, _))
                    && (!window.is_window_active()
                        || window.has_active_dialog(cx)
                        || window.has_active_prompt()
                        || context_stack_has_primary(&window.context_stack(), "PopupMenu"))
                {
                    return;
                }
                let catalog_choice = receipt.catalog()
                    && matches!(&action, Action::Open(_, _, _) | Action::OpenVisualWait(_, _, _) | Action::InsertElse(_, _, _) | Action::InsertTerminator(_, _, _) | Action::InsertLoop(_, _, _, _));
                if catalog_choice {
                    let Some(offer) = offered.as_ref() else { return; };
                    if !offer.current(manager) {
                        if let Some(catalog) = manager.catalog.as_ref() {
                            catalog.update(cx, |pane, cx| {
                                pane.catalog_error = Some(
                                    "The macro or draft changed. Reopen Add Action.".into(),
                                );
                                cx.notify();
                            });
                        }
                        return;
                    }
                }
                match action {
                    Action::Open(kind, _, _) => {
                        manager.begin_action(None, kind, window, cx);
                    }
                    Action::OpenVisualWait(preset, _, _) => {
                        if manager.preserves_numeric_text(cx) { return; }
                        let source = CatalogSource { entity, mount: mount.clone() };
                        manager.begin_action_payload(
                            None, preset.action(), step_fields::Common { repeat: 1, delay: 0 },
                            action_draft::StepSettings::default(), None, Some(source), window, cx,
                        );
                    }
                    Action::InsertElse(intent, _, _) => {
                        let before = manager.draft.revision().clone();
                        let source = CatalogSource { entity, mount: mount.clone() };
                        manager.apply_else(receipt, intent, cx);
                        if !Arc::ptr_eq(&before, manager.draft.revision()) {
                            manager.rebase_catalog(source, cx);
                        }
                    }
                    Action::InsertTerminator(intent, _, _) => {
                        let before = manager.draft.revision().clone();
                        let source = CatalogSource { entity, mount: mount.clone() };
                        manager.apply_catalog_terminator(receipt, intent, cx);
                        if !Arc::ptr_eq(&before, manager.draft.revision()) {
                            manager.rebase_catalog(source, cx);
                        }
                    }
                    Action::InsertLoop(kind, intent, _, _) => {
                        let before = manager.draft.revision().clone();
                        let source = CatalogSource { entity, mount: mount.clone() };
                        manager.apply_catalog_direct(receipt, intent, kind, cx);
                        if !Arc::ptr_eq(&before, manager.draft.revision()) {
                            manager.rebase_catalog(source, cx);
                        }
                    }
                    Action::Apply(payload, common, settings, block_intent, target, related) => {
                        if let Some(target) = &target {
                            if !manager.live(&manager_mount, window)
                                || manager.host != manager_host
                                || manager.field_host != window.window_handle().window_id()
                                || window.has_active_dialog(cx) || window.has_active_prompt()
                                || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                                || !pane.is_some_and(|pane| pane.read(cx).editor.as_ref().is_some_and(|editor| {
                                    editor.binding_context.as_ref().is_some_and(|context| {
                                        target.current(context, &editor.payload, &payload)
                                    })
                                }))
                                || manager.preserves_numeric_text(cx)
                                || manager.description.read(cx).has_active_composition()
                                || manager.fields[NAME].read(cx).has_active_composition()
                            {
                                return;
                            }
                        }
                        let source = pane.and_then(|pane| pane.read(cx).editor.as_ref())
                            .and_then(|editor| editor.catalog_source.clone());
                        if source.as_ref().is_some_and(|source| !manager.catalog_source_current(source, cx)) {
                            return;
                        }
                        let navigation = if let Some(target) = target {
                            let Some(playback) = manager.playback_for_navigation(cx) else { return };
                            if return_from.is_some() && !manager.native.is_some_and(|native| {
                                checked_native_window(window) == Ok(Some(native)) && native_window_is_valid(native)
                            }) {
                                return;
                            }
                            let retire_catalog = manager.catalog.as_ref().is_some_and(|catalog| {
                                let catalog = catalog.read(cx);
                                catalog.catalog_offer.as_ref().is_some_and(|offer| {
                                    offer.belongs_to(manager.selected, &manager.mount)
                                })
                            });
                            if retire_catalog && manager.children_moving(cx) { return; }
                            Some((target.id, playback, retire_catalog))
                        } else {
                            None
                        };
                        let before = manager.draft.revision().clone();
                        if let Err(error) = manager.apply_action(receipt, payload, common, settings, block_intent, related, cx) {
                            if let Some(pane) = manager.action_editor.as_ref() {
                                pane.update(cx, |pane, cx| {
                                    if let Some(editor) = pane.editor.as_mut() {
                                        editor.error = Some(error);
                                        cx.notify();
                                    }
                                });
                            }
                            return;
                        }
                        if let Some((id, playback, retire_catalog)) = navigation {
                            if let Some(caller) = manager.selected_mut() {
                                caller.playback = playback;
                            }
                            manager.sync_description_draft_value(cx);
                            manager.select(Some(id), window, cx);
                            if retire_catalog && manager.child == Child::Catalog {
                                manager.dismiss_child(cx);
                            }
                            if !manager.child_blocks_manager(cx) {
                                // Return activation only from this exact foreground editor,
                                // before its deferred retirement removes the native window.
                                if let Some(editor) = return_from {
                                    let Some(parent) = manager.native else { return };
                                    if checked_native_window(window) != Ok(Some(parent))
                                        || !native_window_is_valid(parent)
                                        || !native_window_is_visible(parent).unwrap_or(false)
                                        || !native_window_is_valid(editor)
                                        || current_foreground_identity() != Some(editor.identity)
                                        || activate_native_window(parent).is_err()
                                        || current_foreground_identity() != Some(parent.identity)
                                    {
                                        return;
                                    }
                                }
                                manager.focus_host(window, cx);
                                return;
                            }
                        } else if let Some(source) = source.filter(|_| !Arc::ptr_eq(&before, manager.draft.revision())) {
                            manager.rebase_catalog(source, cx);
                        }
                    }
                    Action::Close => manager.dismiss_child(cx),
                }
                let next = manager.action_editor.as_ref().or(manager.catalog.as_ref());
                if let Some(next) = next {
                    next.update(cx, |pane, cx| {
                        if pane.in_host(window) {
                            pane.focus_trigger(window, cx);
                        } else {
                            pane.focus_when_active = true;
                            cx.notify();
                        }
                    });
                } else if manager.host.window_id() == window.window_handle().window_id() {
                    manager.focus_host(window, cx);
                }
                cx.notify();
            };
            // Resolve the exact manager window before committing anything. Its input
            // entities must never be installed using the editor's native window.
            if navigate && manager_host != source_host {
                let _ = update_kit_window_content(manager_host, &owner, app, dispatch);
            } else {
                owner.update(app, |manager, cx| dispatch(manager, window, cx));
            }
        });
    }

    fn interactive(&self, cx: &App) -> bool {
        !self.reference_pending() && self.dialog_interactive(cx)
    }

    fn dialog_interactive(&self, cx: &App) -> bool {
        child_interaction_allowed(self.folder_picker.is_some() || self.image_picker.is_some(), || {
            if let Some(review) = &self.review {
                return review.live(self);
            }
            self.window_picker.is_none() && !self.selecting_region() && self.picker_parent_interactive(cx)
        })
    }

    fn picker_parent_interactive(&self, cx: &App) -> bool {
        !self.rehosting
            && self.manager.upgrade().is_some_and(|owner| {
                let owner = owner.read(cx);
                owner.open
                    && !owner.busy()
                    && !owner.fenced()
                    && !owner.close_prompt
                    && !owner.rehosting
                    && owner.authoring_confirmation.is_none()
                    && owner.folder_operation.is_none()
                    && self.action_scope(owner)
            })
    }

    fn composing_editor_input(&self, cx: &App) -> bool {
        self.filter.iter().chain(self.image_browser_query.iter())
            .any(|input| input.read(cx).has_active_composition())
            || self.editor.as_ref().is_some_and(|editor| {
                editor.fields.iter().any(|field| field.read(cx).has_active_composition())
                    || editor.comment.read(cx).has_active_composition()
                    || editor.text.as_ref().is_some_and(|field| field.read(cx).has_active_composition())
                    || editor.condition.as_ref().is_some_and(|condition| {
                        condition.inputs().iter().any(|field| field.read(cx).has_active_composition())
                    })
            })
    }

    fn escape_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_crop.is_some() {
            self.cancel_image_crop(window, cx);
            return;
        }
        if let Some(editor) = self.editor.as_mut()
            && let Some(picker) = match &mut editor.payload {
                action_draft::Payload::Key { picker, .. }
                | action_draft::Payload::Hotkey { picker, .. } => Some(picker),
                _ => None,
            }
            && *picker
        {
            *picker = false;
            self.focus_field = None;
            self.key_picker_focus.focus(window, cx);
            cx.notify();
        } else {
            self.deliver(Action::Close, window, cx);
        }
    }

    fn apply(&mut self, target: Option<binding_form::OpenTarget>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) { return; }
        if self.image_crop.is_some() || self.composing_editor_input(cx) { return; }
        if self.position_picker.is_some() || self.selecting_region() { return; }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if !editor.has_common_fields() {
            editor.error = Some("Action fields changed. Cancel and reopen this step.".into());
            cx.notify();
            return;
        }
        if editor.search_output_error(cx).is_some() {
            cx.notify();
            return;
        }
        let mut values = editor
            .fields
            .iter()
            .map(|field| field.read(cx).value())
            .collect::<Vec<_>>();
        let visual_title = editor.visual_title_edit.and_then(|edited| {
            window_picker::prepare_visual_title(&editor.payload, editor.payload_field_count, &mut values, edited)
        });
        let label_index = editor.payload_field_count;
        let repeat_index = label_index + 1;
        let payload_values = || values[..label_index].iter().map(|value| value.as_str()).collect::<Vec<_>>();
        let action = if let Some(condition) = &editor.condition {
            condition.compose(cx).and_then(|condition| {
                editor.payload.compose_condition(condition, &payload_values()).map_err(str::to_owned)
            })
        } else if let (action_draft::Payload::Notify(_), Some(description)) = (&editor.payload, &editor.text) {
            editor.payload.compose([values[0].as_str(), description.read(cx).value().as_str()])
                .map_err(str::to_owned)
        } else if let (action_draft::Payload::PromptInput(_), Some(prompt)) = (&editor.payload, &editor.text) {
            editor.payload.compose([
                values[0].as_str(), prompt.read(cx).value().as_str(),
                values[2].as_str(), values[3].as_str(),
            ]).map_err(str::to_owned)
        } else if let (action_draft::Payload::WriteClipboardText(_), Some(text)) = (&editor.payload, &editor.text) {
            let literal = text.read(cx).value().to_string();
            let value = match &editor.payload {
                action_draft::Payload::WriteClipboardText(payload) => match &payload.source {
                    multi_launcher::mkmacro::MkValueSource::Variable { .. } => values[0].as_str(),
                    multi_launcher::mkmacro::MkValueSource::Literal(MkValue::String(original))
                        if editor.clipboard_literal_initial.as_deref() == Some(literal.as_str()) => original.as_str(),
                    _ => literal.as_str(),
                },
                _ => literal.as_str(),
            };
            editor.payload.compose([value]).map_err(str::to_owned)
        } else if let Some(text) = &editor.text {
            editor.payload.compose_text(text.read(cx).value().as_str()).map_err(str::to_owned)
        } else {
            editor.payload.compose(payload_values()).map_err(str::to_owned)
        };
        let action = action.map(|mut payload| {
            if let Some((title, regex)) = visual_title {
                window_picker::finish_visual_title(&mut payload, title, regex);
            }
            payload
        });
        let result = action.and_then(|payload| {
            step_fields::Common::parse_for_authoring(
                self.stored_common,
                values[repeat_index].as_str(),
                values[repeat_index + 1].as_str(),
            )
            .map_err(str::to_owned)
            .map(|common| {
                let mut settings = editor.settings.clone();
                settings.metadata.label = values[label_index].to_string();
                settings.metadata.comment = editor.comment.read(cx).value().to_string();
                (payload, common, settings)
            })
        });
        let result = result.and_then(|(payload, common, settings)| {
            let related = editor.related.resolve(&payload, &self.image_assets)?;
            Ok((payload, common, settings, related))
        });
        let block_intent = editor.block_intent.clone();
        match result {
            Ok((payload, common, settings, related)) => {
                self.deliver(Action::Apply(payload, common, settings, block_intent, target, related), window, cx)
            }
            Err(error) => {
                editor.error = Some(error.into());
                cx.notify();
            }
        }
    }

    #[inline(never)]
    fn catalog_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let disabled = !self.interactive(cx);
        let actions_disabled = disabled;
        let Some(filter) = self.filter.as_ref() else {
            return Empty.into_any_element();
        };
        let query = filter.read(cx).value().trim().to_lowercase();
        let close = self.footer(cx);
        let error_color = appearance::to_hsla(appearance::current(cx).palette.error);
        div()
            .id("mkmacro-catalog-results")
            .flex()
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex_col()
            .items_start()
            .gap_2()
            .p_2()
            .when_some(self.catalog_error.as_ref(), |body, error| {
                body.child(
                    Label::new(error.clone())
                        .id("mkmacro-catalog-stale")
                        .text_sm()
                        .text_color(error_color),
                )
            })
            .child(
                div().id("mkmacro-action-query").w(px(280.)).child(
                    Input::new(filter)
                        .aria_label("Search actions")
                        .disabled(disabled),
                ),
            )
            .children(
                [
                    (0u64, "Keyboard & Text"),
                    (2, "Mouse"),
                    (1, "Timing"),
                    (4, "Notifications"),
                    (6, "Programs & Launcher"),
                    (5, "Variables"),
                    (3, "Logic"),
                    (7, "Windows"),
                    (8, "Visual"),
                ]
                    .into_iter()
                    .filter_map(|(index, heading)| {
                        let logic = heading == "Logic";
                        let end_if = logic && action_draft::catalog_matches("End If", &query);
                        let end_repeat = logic && (action_draft::catalog_matches("End Repeat", &query)
                            || repeat_form::repeat_catalog_matches(&query, true));
                        let end_while = logic && (action_draft::catalog_matches("End While", &query)
                            || repeat_form::while_catalog_matches(&query, true));
                        let show_else = logic && (action_draft::catalog_matches("Else", &query)
                            || else_authoring::catalog_matches(&query));
                        let visual_presets = if heading == "Visual" {
                            action_draft::VisualWaitPreset::ALL.into_iter()
                                .filter(|preset| preset.matches_query(&query)).collect::<Vec<_>>()
                        } else { Vec::new() };
                        let else_intent = if show_else && !actions_disabled {
                            self.manager.upgrade().and_then(|owner| owner.read(cx).else_intent())
                        } else {
                            None
                        };
                        let actions = action_draft::Kind::ALL
                            .into_iter()
                            .filter(|kind| kind.category() == heading
                                && (kind.matches_query(&query) || match kind {
                                    action_draft::Kind::Repeat => repeat_form::repeat_catalog_matches(&query, false),
                                    action_draft::Kind::While => repeat_form::while_catalog_matches(&query, false),
                                    _ => false,
                                }))
                            .collect::<Vec<_>>();
                        if actions.is_empty() && visual_presets.is_empty() && !end_if && !end_repeat && !end_while && !show_else {
                            return None;
                        }
                        let else_position = actions.iter().position(|kind| {
                            matches!(kind, action_draft::Kind::Repeat | action_draft::Kind::While)
                        }).unwrap_or(actions.len());
                        let end_repeat_position = actions.iter().position(|kind| *kind == action_draft::Kind::While)
                            .unwrap_or(actions.len());
                        let mut entries: Vec<_> = actions.into_iter().map(|kind| {
                            let offer = self.catalog_offer.clone();
                            let mount = self.mount.clone();
                            let is_loop = matches!(kind, action_draft::Kind::Break | action_draft::Kind::Continue) || kind.is_direct_desktop();
                            let loop_intent = if is_loop {
                                self.manager.upgrade().and_then(|owner| owner.read(cx).direct_catalog_intent(kind))
                            } else { None };
                            let loop_available = loop_intent.is_some();
                            Button::new(("mkmacro-catalog-action", kind.index() as u64))
                                .label(kind.name())
                                .when(kind == action_draft::Kind::Notify, |button| {
                                    button.tooltip(action_draft::NOTIFY_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::PlaySound, |button| {
                                    button.tooltip(action_draft::PLAY_SOUND_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::Return, |button| {
                                    button.tooltip(action_draft::RETURN_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::CallMacro, |button| {
                                    button.tooltip(action_draft::CALL_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::WaitUntil, |button| {
                                    button.tooltip(action_draft::WAIT_UNTIL_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::SetVariable, |button| {
                                    button.tooltip(action_draft::SET_VARIABLE_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::UnsetVariable, |button| {
                                    button.tooltip(action_draft::UNSET_VARIABLE_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::PromptInput, |button| {
                                    button.tooltip(action_draft::PROMPT_INPUT_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::WriteClipboardText, |button| {
                                    button.tooltip(action_draft::WRITE_CLIPBOARD_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::ReadClipboardText, |button| {
                                    button.tooltip(action_draft::READ_CLIPBOARD_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::LauncherCommand, |button| {
                                    button.tooltip(action_draft::LAUNCHER_COMMAND_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::Process, |button| {
                                    button.tooltip(action_draft::RUN_PROGRAM_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::OpenFolder, |button| {
                                    button.tooltip(action_draft::OPEN_FOLDER_DESCRIPTION)
                                })
                                .when(kind == action_draft::Kind::OpenUrl, |button| {
                                    button.tooltip(action_draft::OPEN_URL_DESCRIPTION)
                                })
                                .when(logic, |button| button.small().h(px(28.)))
                                .track_focus(&self.triggers[kind.index()])
                                .disabled(actions_disabled || (is_loop && !loop_available))
                                .tab_stop(!actions_disabled && (!is_loop || loop_available))
                                .on_click(cx.listener(move |pane, _, window, cx| {
                                    pane.catalog_trigger = kind;
                                    if let Some(offer) = offer.clone() {
                                        if is_loop {
                                            if let Some(intent) = loop_intent.clone() {
                                                pane.deliver(Action::InsertLoop(kind, intent, offer, mount.clone()), window, cx);
                                            }
                                        } else {
                                            pane.deliver(Action::Open(kind, offer, mount.clone()), window, cx);
                                        }
                                    }
                                }))
                        }).collect();
                        for preset in visual_presets {
                            let offer = self.catalog_offer.clone();
                            let mount = self.mount.clone();
                            entries.push(Button::new(("mkmacro-visual-wait-preset", preset.index()))
                                .label(preset.name()).disabled(actions_disabled).tab_stop(!actions_disabled)
                                .on_click(cx.listener(move |pane, _, window, cx| {
                                    if let Some(offer) = offer.clone() {
                                        pane.deliver(Action::OpenVisualWait(preset, offer, mount.clone()), window, cx);
                                    }
                                })));
                        }
                        if end_while {
                            entries.push(self.terminator_button(
                                multi_launcher::mkmacro::MkBlockKind::While, actions_disabled, cx,
                            ));
                        }
                        if end_repeat {
                            entries.insert(end_repeat_position, self.terminator_button(
                                multi_launcher::mkmacro::MkBlockKind::Repeat, actions_disabled, cx,
                            ));
                        }
                        if show_else {
                            let offer = self.catalog_offer.clone();
                            let mount = self.mount.clone();
                            entries.insert(else_position,
                                Button::new("mkmacro-catalog-else").label("Else").small().h(px(28.))
                                    .tooltip(if else_intent.is_some() {
                                        "Alternate condition branch"
                                    } else {
                                        "Else is not valid at the current insertion position"
                                    })
                                    .disabled(else_intent.is_none()).tab_stop(else_intent.is_some())
                                    .on_click(cx.listener(move |pane, _, window, cx| {
                                        if let (Some(intent), Some(offer)) = (else_intent.clone(), offer.clone()) {
                                            pane.deliver(Action::InsertElse(intent, offer, mount.clone()), window, cx);
                                        }
                                    })),
                            );
                        }
                        if end_if {
                            entries.insert(else_position + usize::from(show_else), self.terminator_button(
                                multi_launcher::mkmacro::MkBlockKind::If, actions_disabled, cx,
                            ));
                        }
                        Some(
                            div()
                                .id(("mkmacro-catalog-action-group", index))
                                .flex()
                                .flex_col()
                                .items_start()
                                .gap_1()
                                .child(Label::new(heading).id("mkmacro-action-group-title"))
                                .children(entries),
                        )
                    }),
            )
            .child(close)
            .into_any_element()
    }

    #[inline(never)]
    fn key_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use multi_launcher::mkmacro::keyboard::display_name;
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let (kind_name, chord_label, picker, extended) = match &editor.payload {
            action_draft::Payload::Key {
                kind,
                key,
                picker,
                extended,
            } => (kind.name(), display_name(key), picker, extended),
            action_draft::Payload::Hotkey {
                keys,
                picker,
                extended,
            } => (
                action_draft::Kind::Hotkey.name(),
                keys.iter()
                    .map(display_name)
                    .collect::<Vec<_>>()
                    .join(" + "),
                picker,
                extended,
            ),
            _ => return Empty.into_any_element(),
        };
        let enabled = self.interactive(cx);
        let mut section = div()
            .id("mkmacro-key-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(Label::new(kind_name).id("mkmacro-current-key-action"))
            .child(Label::new(chord_label).id("mkmacro-current-key"))
            .child(
                Button::new("mkmacro-capture-key")
                    .label(if self.key_capture.is_some() { "Cancel capture" } else { "Capture key" })
                    .track_focus(&self.key_capture_focus)
                    .disabled(!enabled)
                    .tab_stop(enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if mount.is_current() && mount.matches(&pane.mount) && pane.receipt == receipt {
                            pane.start_key_capture(draft, window, cx);
                        }
                    })),
            )
            .children(self.key_capture.as_ref().map(|_| {
                Label::new("Key capture · Press the next real key or chord. Escape cancels capture.").id("mkmacro-capture-status")
            }))
            .child(
                Button::new("mkmacro-key-picker")
                    .label("Key Picker")
                    .track_focus(&self.key_picker_focus)
                    .selected(*picker)
                    .disabled(!enabled)
                    .tab_stop(enabled)
                    .on_click(cx.listener(|pane, _, window, cx| {
                        if !pane.interactive(cx) {
                            return;
                        }
                        if let Some(editor) = pane.editor.as_mut() {
                            let picker = match &mut editor.payload {
                                action_draft::Payload::Key { picker, .. }
                                | action_draft::Payload::Hotkey { picker, .. } => picker,
                                _ => return,
                            };
                            *picker = !*picker;
                            if *picker {
                                editor.fields[0].focus_handle(cx).focus(window, cx);
                            } else {
                                pane.focus_field = None;
                            }
                            cx.notify();
                        }
                    })),
            );
        if *picker {
            let query = editor.fields[0].read(cx).value();
            let keys = action_draft::matching_keys(query.as_str());
            section = section
                .child(
                    div().id("mkmacro-key-query").w(px(280.)).child(
                        Input::new(&editor.fields[0])
                            .aria_label("Search keys")
                            .disabled(!enabled),
                    ),
                )
                .child(
                    div()
                        .id("mkmacro-key-options")
                        .max_h(px(180.))
                        .overflow_y_scroll()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .children(keys.into_iter().map(|(index, choice, label)| {
                            let selected = match &editor.payload {
                                action_draft::Payload::Key { key, .. } => *key == choice,
                                action_draft::Payload::Hotkey { keys, .. } => {
                                    keys.contains(&choice)
                                }
                                _ => false,
                            };
                            Button::new(("mkmacro-key-choice", index as u64))
                                .label(label)
                                .xsmall()
                                .selected(selected)
                                .disabled(!enabled)
                                .tab_stop(enabled)
                                .on_click(cx.listener(move |pane, _, _, cx| {
                                    if !pane.interactive(cx) {
                                        return;
                                    }
                                    if let Some(editor) = pane.editor.as_mut() {
                                        match &mut editor.payload {
                                            action_draft::Payload::Key { key, .. } => {
                                                *key = choice.clone();
                                            }
                                            action_draft::Payload::Hotkey { keys, .. } => {
                                                action_draft::toggle_hotkey_key(
                                                    keys,
                                                    choice.clone(),
                                                );
                                            }
                                            _ => return,
                                        }
                                        editor.error = None;
                                        cx.notify();
                                    }
                                }))
                        })),
                )
                .child(self.raw_key_fields(*extended, enabled, cx));
        }
        section.into_any_element()
    }

    #[inline(never)]
    fn mouse_scroll_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use multi_launcher::mkmacro::editor_mutation::{
            MouseScrollDirection, apply_mouse_scroll_direction, mouse_scroll_direction,
            mouse_scroll_notches,
        };
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let action_draft::Payload::MouseScroll { axis, i32_delta } = &editor.payload else {
            return Empty.into_any_element();
        };
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let enabled = self.interactive(cx);
        let direction = mouse_scroll_direction(*axis, *i32_delta);
        let directions = [
            ("Vertical Up", MouseScrollDirection::VerticalUp),
            ("Vertical Down", MouseScrollDirection::VerticalDown),
            ("Horizontal Left", MouseScrollDirection::HorizontalLeft),
            ("Horizontal Right", MouseScrollDirection::HorizontalRight),
        ];
        let mut section = div()
            .id("mkmacro-mouse-scroll-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(Label::new("Mouse Scroll").id("mkmacro-mouse-scroll-title"))
            .child(Label::new("Direction").id("mkmacro-mouse-scroll-direction-label"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(directions.into_iter().enumerate().map(
                        |(index, (label, choice))| {
                            let mount = mount.clone();
                            Button::new(("mkmacro-mouse-scroll-direction", index))
                                .label(label)
                                .xsmall()
                                .selected(direction == choice)
                                .disabled(!enabled)
                                .tab_stop(enabled)
                                .on_click(cx.listener(move |pane, _, window, cx| {
                                    if !mount.is_current() || !mount.matches(&pane.mount)
                                        || pane.receipt != receipt || !pane.in_host(window)
                                        || !pane.interactive(cx)
                                    {
                                        return;
                                    }
                                    if let Some(editor) = pane.editor.as_mut()
                                        .filter(|editor| editor.comment.entity_id() == draft)
                                        && let action_draft::Payload::MouseScroll {
                                            axis,
                                            i32_delta,
                                        } = &mut editor.payload
                                    {
                                        if mouse_scroll_direction(*axis, *i32_delta) == choice {
                                            return;
                                        }
                                        pane.numeric_drag = None;
                                        pane.mouse_numeric_epoch = Rc::new(());
                                        let was_raw = mouse_scroll_notches(*i32_delta).is_none();
                                        apply_mouse_scroll_direction(axis, i32_delta, choice);
                                        if was_raw {
                                            editor.fields[0].update(cx, |field, cx| {
                                                field.set_value("1", window, cx);
                                            });
                                        }
                                        editor.error = None;
                                        cx.notify();
                                    }
                                }))
                        },
                    )),
            );
        if mouse_scroll_notches(*i32_delta).is_some() {
            section = section.child(
                div()
                    .id("mkmacro-mouse-scroll-notches")
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Notches").id("mkmacro-mouse-scroll-notches-label"))
                    .child(
                        self.scalar_input(numeric_fields::Field::Mouse(mouse_numeric::MouseField::ScrollNotches),
                            "Notches", 112., numeric_fields::Style::Normal, !enabled, cx),
                    ),
            );
        } else {
            section = section
                .child(
                    Label::new(format!("Legacy raw wheel delta: {i32_delta}"))
                        .id("mkmacro-mouse-scroll-raw-delta"),
                )
                .child(
                    Label::new(
                        "The raw delta is preserved. Select a direction to normalize it to one whole notch.",
                    )
                    .id("mkmacro-mouse-scroll-raw-hint"),
                );
        }
        section.into_any_element()
    }

    #[inline(never)]
    fn raw_key_fields(&self, extended: bool, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        div()
            .id("mkmacro-raw-key")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Raw Windows Key").id("mkmacro-raw-key-title"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(Label::new("VK").id("mkmacro-raw-vk-label"))
                    .child(
                        div().id("mkmacro-raw-vk-field").w(px(72.)).child(
                            Input::new(&editor.fields[1])
                                .aria_label("VK")
                                .disabled(!enabled),
                        ),
                    )
                    .child(Label::new("Scan").id("mkmacro-raw-scan-label"))
                    .child(
                        div().id("mkmacro-raw-scan-field").w(px(72.)).child(
                            Input::new(&editor.fields[2])
                                .aria_label("Scan")
                                .disabled(!enabled),
                        ),
                    )
                    .child(
                        Button::new("mkmacro-raw-extended")
                            .label("Extended")
                            .selected(extended)
                            .disabled(!enabled)
                            .tab_stop(enabled)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                if !pane.interactive(cx) {
                                    return;
                                }
                                if let Some(editor) = pane.editor.as_mut() {
                                    let extended = match &mut editor.payload {
                                        action_draft::Payload::Key { extended, .. }
                                        | action_draft::Payload::Hotkey { extended, .. } => {
                                            extended
                                        }
                                        _ => return,
                                    };
                                    *extended = !*extended;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("mkmacro-use-raw-key")
                            .label("Use Raw Key")
                            .disabled(!enabled)
                            .tab_stop(enabled)
                            .on_click(cx.listener(|pane, _, _, cx| {
                                if !pane.interactive(cx) {
                                    return;
                                }
                                let Some(editor) = pane.editor.as_mut() else {
                                    return;
                                };
                                let extended = match &mut editor.payload {
                                    action_draft::Payload::Key { extended, .. }
                                    | action_draft::Payload::Hotkey { extended, .. } => *extended,
                                    _ => return,
                                };
                                let vk = editor.fields[1].read(cx).value();
                                let scan = editor.fields[2].read(cx).value();
                                match action_draft::raw_key(vk.as_str(), scan.as_str(), extended) {
                                    Ok(raw) => {
                                        match &mut editor.payload {
                                            action_draft::Payload::Key { key, .. } => *key = raw,
                                            action_draft::Payload::Hotkey { keys, .. } => {
                                                action_draft::append_hotkey_key(keys, raw);
                                            }
                                            _ => return,
                                        }
                                        editor.error = None;
                                    }
                                    Err(error) => editor.error = Some(error.into()),
                                }
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn pixel_check_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use action_draft::{ClickTarget, Payload};
        let Some(editor @ Editor { payload: Payload::PixelCheck(draft), fields, .. }) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let target = draft.target();
        let selector = self.coordinate_target_choices(target, enabled, CoordinateSelector::Pixel, cx);
        let mut form = div().id("mkmacro-pixel-check").flex().flex_col().gap_2()
            .child(Label::new("Check Pixel Color").id("title"))
            .child(selector);
        if target == ClickTarget::MatchedWindow {
            form = form.child(Self::click_matcher_fields(fields, enabled))
                .child(self.window_picker_trigger(position_picker::PositionSlot::Pixel, enabled, cx));
        }
        if matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow) {
            form = form.child(self.mouse_point_fields(0, target, enabled, cx))
                .child(self.render_position_picker_button(position_picker::PositionSlot::Pixel, target, enabled, cx));
        }
        if let Some(reference) = self.coordinate_reference_fields(target, 0, enabled, cx) {
            form = form.child(reference);
        }
        for (index, label) in [(7, "Color (#RRGGBB)"), (8, "RGB tolerance (0–255)")] {
            form = form.child(div().id(("mkmacro-pixel-field", index as u64)).flex().flex_col().gap_1()
                .child(Label::new(label).id("label"))
                .child(self.visual_input(editor, index, label, enabled, cx)));
        }
        form = form.child(self.pixel_color_control(enabled, cx));
        form = form.child(self.render_position_picker_button(
            position_picker::PositionSlot::PixelCheckColor, ClickTarget::Screen, enabled, cx,
        ));
        form = form.child(self.pixel_test_control(cx));
        if let Some(message) = &self.region_capture_error {
            form = form.child(Label::new(message.clone()).id("pixel-test-result"));
        }
        if let Some(message) = self.visual_test_feedback_message(None, cx) {
            form = form.child(Label::new(message.to_owned()).id("pixel-visual-test-feedback"));
        }
        form.into_any_element()
    }

    #[inline(never)]
    fn mouse_click_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use action_draft::{ClickTarget, Payload};

        let Some(Editor {
            payload: Payload::MouseClick { draft, .. },
            fields,
            ..
        }) = &self.editor
        else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let target = draft.target();
        let selector = self.coordinate_target_choices(target, enabled, CoordinateSelector::Click, cx);
        let matcher = (target == ClickTarget::MatchedWindow)
            .then(|| div().flex().flex_col().gap_1()
                .child(Self::click_matcher_fields(fields, enabled))
                .child(self.window_picker_trigger(position_picker::PositionSlot::Click, enabled, cx)));
        let point = matches!(
            target,
            ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow
        )
        .then(|| self.mouse_point_fields(0, target, enabled, cx));
        let buttons = self.mouse_button_choice(&draft.button, enabled, cx);
        div()
            .id("mkmacro-click-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(Label::new("Mouse Click").id("mkmacro-click-title"))
            .child(Label::new("Target").id("mkmacro-click-target-label"))
            .child(selector)
            .children(matcher)
            .children(point)
            .children(self.coordinate_reference_fields(target, 0, enabled, cx))
            .when(matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow), |row| {
                row.child(self.render_position_picker_button(position_picker::PositionSlot::Click, target, enabled, cx))
            })
            .child(Label::new("Button").id("mkmacro-click-button-label"))
            .child(buttons)
            .child(self.mouse_numeric_input(mouse_numeric::MouseField::ClickCount, "Click count", 105., enabled, cx))
            .into_any_element()
    }

    #[inline(never)]
    fn mouse_button_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Editor {
            payload: action_draft::Payload::MouseButton { button, .. },
            ..
        }) = &self.editor else {
            return Empty.into_any_element();
        };
        div().flex().items_center().gap(px(6.0))
            .child(self.mouse_button_choice(button, self.interactive(cx), cx))
            .child(Label::new("Button").id("mkmacro-mouse-edge-button-label").text_sm())
            .into_any_element()
    }

    #[inline(never)]
    fn mouse_move_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use action_draft::{
            CLICK_COUNT, ClickTarget, DEFAULT_SMOOTH_DURATION_MS, MoveMode, Payload,
        };
        let Some(Editor {
            payload: Payload::MouseMove(draft),
            fields,
            ..
        }) = &self.editor
        else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let target = draft.target();
        let selector = self.coordinate_target_choices(target, enabled, CoordinateSelector::Move, cx);
        let matcher = (target == ClickTarget::MatchedWindow)
            .then(|| div().flex().flex_col().gap_1()
                .child(Self::click_matcher_fields(fields, enabled))
                .child(self.window_picker_trigger(position_picker::PositionSlot::Move, enabled, cx)));
        let point = matches!(
            target,
            ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow
        )
        .then(|| self.mouse_point_fields(0, target, enabled, cx));
        let mode = draft.mode();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let editor_id = self.editor.as_ref().map(|editor| editor.comment.entity_id());
        let mode_buttons = [
            ("mkmacro-move-instant", "Instant", MoveMode::Instant),
            ("mkmacro-move-smooth", "Smooth", MoveMode::Smooth),
        ]
        .map(|(id, label, choice)| {
            Button::new(id)
                .label(label)
                .selected(mode == choice)
                .disabled(!enabled)
                .tab_stop(enabled)
                .on_click(cx.listener({
                    let mount = mount.clone();
                    move |pane, _, window, cx| {
                    if !mount.is_current() || !mount.matches(&pane.mount) || pane.receipt != receipt
                        || !pane.in_host(window) || !pane.interactive(cx) || !window.is_window_active()
                        || window.has_active_dialog(cx) || window.has_active_prompt()
                        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                    {
                        return;
                    }
                    let Some(editor) = pane.editor.as_mut() else {
                        return;
                    };
                    if Some(editor.comment.entity_id()) != editor_id { return; }
                    let Payload::MouseMove(draft) = &mut editor.payload else {
                        return;
                    };
                    let prior = draft.mode();
                    if prior != mode || prior == choice { return; }
                    draft.select_mode(choice);
                    if choice != prior {
                        pane.numeric_drag = None;
                        pane.mouse_numeric_epoch = Rc::new(());
                        let duration = match choice {
                            MoveMode::Instant => 0,
                            MoveMode::Smooth => DEFAULT_SMOOTH_DURATION_MS,
                        };
                        editor.fields[CLICK_COUNT].update(cx, |field, cx| {
                            field.set_value(duration.to_string(), window, cx)
                        });
                    }
                    editor.error = None;
                    cx.notify();
                }}))
        });
        let mut section = div()
            .id("mkmacro-move-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(Label::new("Mouse Move").id("mkmacro-move-title"))
            .child(Label::new("Target").id("mkmacro-move-target-label"));
        if target == ClickTarget::CurrentPosition {
            section = section.child(
                Label::new("Legacy target: Current Position; choose a target to Apply.")
                    .id("mkmacro-move-current-position"),
            );
        }
        section = section
            .child(selector)
            .children(matcher)
            .children(point)
            .children(self.coordinate_reference_fields(target, 0, enabled, cx))
            .when(matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow), |row| {
                row.child(self.render_position_picker_button(position_picker::PositionSlot::Move, target, enabled, cx))
            })
            .child(Label::new("Movement").id("mkmacro-move-mode-label"))
            .child(div().flex().gap_1().children(mode_buttons));
        if mode == MoveMode::Smooth {
            section = section.child(self.mouse_numeric_input(mouse_numeric::MouseField::MoveDuration,
                "Duration (ms)", 120., enabled, cx));
        }
        section.into_any_element()
    }

    #[inline(never)]
    fn mouse_drag_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        use action_draft::{COORDINATE_FIELD_COUNT, ClickTarget, DragEndpoint, Payload};

        let Some(Editor { payload: Payload::MouseDrag(draft), fields, .. }) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let mut panel = div().id("mkmacro-drag-fields").flex().flex_col().items_start().gap_2();
        for (endpoint, label, id) in [
            (DragEndpoint::Start, "Start", "mkmacro-drag-start"),
            (DragEndpoint::Destination, "Destination", "mkmacro-drag-destination"),
        ] {
            let start = endpoint.fields_start();
            let values = &fields[start..start + COORDINATE_FIELD_COUNT];
            let target = draft.target(endpoint);
            let mut row = div().id(id).flex().flex_col().items_start().gap_1()
                .child(Label::new(label).id("mkmacro-drag-endpoint-label"));
            row = row.child(self.coordinate_target_choices(
                target, enabled, CoordinateSelector::Drag(endpoint), cx,
            ));
            row = row.children(self.coordinate_reference_fields(target, start, enabled, cx));
            if target == ClickTarget::CurrentPosition {
                row = row.child(Label::new("Legacy target: Current Position; choose a target to Apply.")
                    .id("mkmacro-drag-current-position"));
            }
            if target == ClickTarget::MatchedWindow {
                row = row.child(Self::click_matcher_fields(values, enabled))
                    .child(self.window_picker_trigger(position_picker::PositionSlot::Drag(endpoint), enabled, cx));
            }
            if matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow) {
                row = row.child(self.mouse_point_fields(start, target, enabled, cx));
            }
            if matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow) {
                row = row.child(self.render_position_picker_button(position_picker::PositionSlot::Drag(endpoint), target, enabled, cx));
            }
            panel = panel.child(row);
        }
        panel
            .child(div().flex().items_center().gap(px(6.0))
                .child(self.mouse_button_choice(&draft.button, enabled, cx))
                .child(Label::new("Button").id("mkmacro-drag-button-label").text_sm()))
            .child(self.mouse_numeric_input(mouse_numeric::MouseField::DragDuration, "Duration (ms)", 100., enabled, cx))
            .into_any_element()
    }

    #[inline(never)]
    fn coordinate_target_choices(
        &self,
        target: action_draft::ClickTarget,
        enabled: bool,
        selector: CoordinateSelector,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use action_draft::{ClickTarget, Payload};
        let (id, targets) = match selector {
            CoordinateSelector::Click => ("mkmacro-click-target", ClickTarget::ALL.as_slice()),
            CoordinateSelector::Pixel => ("mkmacro-pixel-target", ClickTarget::STANDARD.as_slice()),
            CoordinateSelector::Move => ("mkmacro-move-target", ClickTarget::STANDARD.as_slice()),
            CoordinateSelector::Drag(action_draft::DragEndpoint::Start) =>
                ("mkmacro-drag-start-target", ClickTarget::STANDARD.as_slice()),
            CoordinateSelector::Drag(action_draft::DragEndpoint::Destination) =>
                ("mkmacro-drag-destination-target", ClickTarget::STANDARD.as_slice()),
        };
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = self.editor.as_ref().map(|editor| editor.comment.entity_id());
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .children(targets.into_iter().enumerate().map(|(index, choice)| {
                let choice = *choice;
                let mount = mount.clone();
                let available = enabled && coordinate_target_available(choice, !self.image_assets.is_empty());
                Button::new((id, index))
                .label(choice.label())
                .xsmall()
                .selected(target == choice)
                .disabled(!available)
                .tab_stop(available)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    if !coordinate_target_available(choice, !pane.image_assets.is_empty()) {
                        return;
                    }
                    let start = match selector {
                        CoordinateSelector::Drag(endpoint) => endpoint.fields_start(),
                        _ => 0,
                    };
                    let image = (choice == ClickTarget::Image)
                        .then(|| pane.image_assets.first().map(|image| image.filename().to_owned()))
                        .flatten();
                    if mount.is_current() && mount.matches(&pane.mount)
                        && pane.receipt == receipt
                        && pane.editor.as_ref().map(|editor| editor.comment.entity_id()) == draft
                        && pane.in_host(window) && pane.interactive(cx)
                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                        && let Some(editor) = pane.editor.as_mut()
                    {
                        if choice == target || editor.payload.coordinate_target_at(start) != Some(target)
                            || editor.fields[start..start + action_draft::COORDINATE_FIELD_COUNT]
                                .iter().any(|field| field.read(cx).has_active_composition())
                        {
                            return;
                        }
                        match (selector, &mut editor.payload) {
                            (CoordinateSelector::Click, Payload::MouseClick { draft, .. }) => draft.select_target(choice),
                            (CoordinateSelector::Pixel, Payload::PixelCheck(draft)) => draft.select_target(choice),
                            (CoordinateSelector::Move, Payload::MouseMove(draft)) => draft.select_target(choice),
                            (CoordinateSelector::Drag(endpoint), Payload::MouseDrag(draft)) => {
                                if draft.target(endpoint) != target {
                                    return;
                                }
                                draft.select_target(endpoint, choice);
                            }
                            _ => return,
                        }
                        if let Some(context) = editor.binding_context.as_mut() {
                            context.retire_controls();
                        }
                        pane.numeric_drag = None;
                        pane.mouse_numeric_epoch = Rc::new(());
                        for (index, value) in choice.initial_fields() {
                            let value = if choice == ClickTarget::Image && index == action_draft::CLICK_PROCESS {
                                image.as_deref().unwrap_or(value)
                            } else { value };
                            editor.fields[start + index].update(cx, |field, cx| field.set_value(value, window, cx));
                        }
                        pane.position_capture_error = None;
                        pane.visual_test_feedback = None;
                        editor.error = None;
                        if choice == ClickTarget::Image {
                            pane.refresh_image_preview(cx);
                        }
                        cx.notify();
                    }
                }))
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn mouse_button_choice(
        &self,
        button: &multi_launcher::mkmacro::MkMouseButton,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use gpui_kit::component::{Icon, IconName};
        use multi_launcher::mkmacro::MkMouseButton::{Left, Middle, Right, X1, X2};
        let choices = [
            ("Left", Left),
            ("Right", Right),
            ("Middle", Middle),
            ("X1", X1),
            ("X2", X2),
        ];
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let epoch = self.mouse_button_menu_epoch.clone();
        let pane = cx.weak_entity();
        let current = button.clone();
        let caption = choices.iter().find(|(_, choice)| choice == button).map(|(label, _)| *label);
        Button::new("mkmacro-mouse-button")
            .small()
            .w(px(100.0))
            .h(px(28.0))
            .px(px(6.0))
            .disabled(!enabled)
            .tab_stop(enabled)
            .accessibility_label("Button")
            .child(div().flex().w_full().items_center().justify_between()
                .child(Label::new(caption.unwrap_or("")).id("mkmacro-mouse-button-caption").text_sm())
                .child(Icon::new(IconName::ChevronDown).size_3()))
            .dropdown_menu(move |mut menu, _, _| {
                let opening = epoch.get().wrapping_add(1);
                epoch.set(opening);
                for (label, choice) in &choices {
                    let admission = MouseButtonChoice {
                        pane: pane.clone(), mount: mount.clone(), receipt, draft, opening,
                        expected: current.clone(), selected: choice.clone(),
                    };
                    menu = menu.item(PopupMenuItem::new(*label).checked(*choice == current)
                        .on_click(move |_, window, app| {
                            let admission = admission.clone();
                            let popup_focus = window.focused(app);
                            window.on_next_frame(move |window, app| admission.deliver(popup_focus, 2, window, app));
                        }));
                }
                menu
            })
            .into_any_element()
    }

    #[inline(never)]
    fn click_input(
        fields: &[Entity<InputState>],
        index: usize,
        label: &'static str,
        width: f32,
        enabled: bool,
    ) -> AnyElement {
        div()
            .id(("mkmacro-click-field", index))
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new(label).id("mkmacro-click-field-label"))
            .child(
                div().w(px(width)).child(
                    Input::new(&fields[index])
                        .aria_label(label)
                        .disabled(!enabled),
                ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn click_matcher_fields(fields: &[Entity<InputState>], enabled: bool) -> AnyElement {
        use action_draft::{CLICK_CLASS, CLICK_PROCESS, CLICK_REGEX, CLICK_TITLE};
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Window").id("mkmacro-click-window"))
            .children(
                [
                    (CLICK_PROCESS, "Executable"),
                    (CLICK_TITLE, "Title contains"),
                    (CLICK_REGEX, "Title regex"),
                    (CLICK_CLASS, "Class"),
                ]
                .into_iter()
                .map(|(index, label)| Self::click_input(fields, index, label, 165., enabled)),
            )
            .into_any_element()
    }

    fn variable_type_choice(
        &self,
        expected: action_draft::VariableValueKind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use action_draft::VariableValueKind;

        const KINDS: &[(&str, VariableValueKind)] = &[
            ("String", VariableValueKind::String),
            ("Number", VariableValueKind::Number),
            ("Boolean", VariableValueKind::Boolean),
            ("Point", VariableValueKind::Point),
            ("Null", VariableValueKind::Null),
        ];

        let enabled = self.interactive(cx);
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = self.editor.as_ref().map(|editor| editor.comment.entity_id());
        let menu_epoch = self.repeat_form_menu_epoch.clone();
        let selected = KINDS
            .iter()
            .find_map(|(label, kind)| (*kind == expected).then_some(*label))
            .unwrap_or_default();

        div()
            .id("mkmacro-variable-type-choice")
            .flex()
            .items_center()
            .gap_1()
            .child(
                Button::new("mkmacro-variable-type")
                    .small()
                    .h(px(28.))
                    .w(px(130.))
                    .px(px(6.))
                    .accessibility_label("Type")
                    .disabled(!enabled)
                    .tab_stop(enabled)
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(Label::new(selected).id("choice").text_size(px(13.)))
                            .child(Label::new("▼").id("caret").text_size(px(10.))),
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        let opening = menu_epoch.get().wrapping_add(1);
                        menu_epoch.set(opening);
                        for &(label, selected_kind) in KINDS {
                            let owner = owner.clone();
                            let mount = mount.clone();
                            menu = menu.item(
                                PopupMenuItem::new(label)
                                    .checked(expected == selected_kind)
                                    .on_click(move |_, window, app| {
                                        let _ = owner.update(app, |pane, cx| {
                                            if pane.receipt != receipt
                                                || pane.repeat_form_menu_epoch.get() != opening
                                                || !mount.matches(&pane.mount)
                                                || !pane.in_host(window)
                                                || !pane.interactive(cx)
                                                || !window.is_window_active()
                                                || window.has_active_dialog(cx)
                                                || window.has_active_prompt()
                                            {
                                                return;
                                            }
                                            let Some(editor) = pane.editor.as_mut() else {
                                                return;
                                            };
                                            if Some(editor.comment.entity_id()) != draft
                                                || editor.payload.variable_value_kind()
                                                    != Some(expected)
                                                || !editor
                                                    .payload
                                                    .select_variable_value_kind(selected_kind)
                                            {
                                                return;
                                            }
                                            let values = editor.payload.values();
                                            // Type changes reuse the field entities, even on a Point round trip.
                                            pane.numeric_drag = None;
                                            pane.variable_value_epoch = Rc::new(());
                                            pane.position_picker = None;
                                            pane.position_capture_error = None;
                                            let fields = editor.fields
                                                [action_draft::VARIABLE_VALUE_FIELD
                                                    ..action_draft::VARIABLE_FIELD_COUNT]
                                                .to_vec();
                                            for (field, value) in fields.into_iter().zip(
                                                values
                                                    .into_iter()
                                                    .skip(action_draft::VARIABLE_VALUE_FIELD),
                                            ) {
                                                field.update(cx, |input, cx| {
                                                    input.set_value(value, window, cx);
                                                });
                                            }
                                            editor.error = None;
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            )
            .child(Label::new("Type").id("mkmacro-variable-type-label").text_size(px(13.)))
            .into_any_element()
    }

    fn variable_boolean_field(&self, expected: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(expected)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.input)
            .when(expected, |square| {
                square.bg(theme.accent).text_color(theme.accent_foreground)
            })
            .items_center()
            .justify_center()
            .child(if expected { "✓" } else { "" });

        Checkbox::new("mkmacro-variable-boolean")
            .checked(expected)
            .disabled(!enabled)
            .accessibility_label("Value")
            .on_change(move |state, _, window, app| {
                let selected = state == CheckboxState::Checked;
                let _ = owner.update(app, |pane, cx| {
                    if pane.receipt != receipt
                        || !mount.matches(&pane.mount)
                        || !pane.in_host(window)
                        || !pane.interactive(cx)
                    {
                        return;
                    }
                    if let Some(editor) = pane.editor.as_mut()
                        && editor.comment.entity_id() == draft
                        && editor
                            .payload
                            .select_variable_boolean_value(expected, selected)
                    {
                        editor.error = None;
                        cx.notify();
                    }
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(indicator)
                    .child(
                        Label::new("Value")
                            .id("mkmacro-variable-boolean-label")
                            .text_size(px(13.)),
                    ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn prompt_copy_field(&self, expected: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let enabled = self.interactive(cx);
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(expected).size(px(16.)).rounded(px(3.)).border_1()
            .border_color(theme.input)
            .when(expected, |square| square.bg(theme.accent).text_color(theme.accent_foreground))
            .items_center().justify_center().child(if expected { "✓" } else { "" });
        Checkbox::new("mkmacro-prompt-copy")
            .checked(expected).disabled(!enabled)
            .accessibility_label("Copy result to clipboard")
            .on_change(move |state, _, window, app| {
                let selected = state == CheckboxState::Checked;
                let _ = owner.update(app, |pane, cx| {
                    if pane.receipt != receipt || !mount.matches(&pane.mount)
                        || !pane.in_host(window) || !pane.interactive(cx) { return; }
                    if let Some(editor) = pane.editor.as_mut()
                        && editor.comment.entity_id() == draft
                        && editor.payload.select_prompt_copy_to_clipboard(expected, selected)
                    {
                        editor.error = None;
                        cx.notify();
                    }
                });
            })
            .child(div().flex().items_center().gap_1().child(indicator)
                .child(Label::new("Copy result to clipboard").id("mkmacro-prompt-copy-label")))
            .into_any_element()
    }

    fn screenshot_output_toggle(&self, editor: &Editor, cx: &mut Context<Self>) -> AnyElement {
        let output = editor.fields[14].clone();
        let value = output.read(cx).value();
        let checked = !value.trim().is_empty();
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new().checked(checked)
            .size(px(16.)).rounded(px(3.)).border_1().border_color(theme.input)
            .when(checked, |square| square.bg(theme.accent).text_color(theme.accent_foreground))
            .items_center().justify_center().child(if checked { "✓" } else { "" });
        Checkbox::new("mkmacro-screenshot-store-path")
            .checked(checked).disabled(!self.interactive(cx))
            .accessibility_label("Store written path")
            .on_change(move |state, _, window, app| {
                let selected = state == CheckboxState::Checked;
                let _ = owner.update(app, |pane, cx| {
                    if selected == checked || pane.receipt != receipt || !mount.matches(&pane.mount)
                        || !pane.in_host(window) || !pane.interactive(cx) { return; }
                    let Some(editor) = pane.editor.as_mut() else { return; };
                    if editor.comment.entity_id() != draft || !matches!(editor.payload, action_draft::Payload::Screenshot(_))
                        || editor.fields.get(14) != Some(&output) || output.read(cx).value() != value
                        || output.read(cx).has_active_composition()
                        || editor.fields[10].read(cx).value().as_str() == "Clipboard" { return; }
                    output.update(cx, |field, cx| field.set_value(if selected { "screenshot_path" } else { "" }, window, cx));
                    editor.error = None;
                    cx.notify();
                });
            })
            .child(div().flex().items_center().gap_1().child(indicator)
                .child(Label::new("Store written path").id("mkmacro-screenshot-store-path-label")))
            .into_any_element()
    }

    #[inline(never)]
    fn visual_action_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let enabled = self.interactive(cx);
        let draft = editor.comment.entity_id();
        let field = |index: usize, label: &'static str, cx: &Context<Self>| {
            div().id(("mkmacro-visual-field", index as u64)).flex().flex_col().gap_1()
                .child(Label::new(label).id("label"))
                .child(div().w(px(280.)).max_w_full().child(
                    self.visual_input(editor, index, label, enabled, cx)))
        };
        let choice = |index: usize, label: &'static str, choices: &'static [&'static str], cx: &mut Context<Self>| {
            let current = editor.fields[index].read(cx).value().to_string();
            div().id(("mkmacro-visual-choice", index as u64)).flex().flex_col().gap_1()
                .child(Label::new(label).id("label"))
                .child(div().flex().flex_wrap().gap_1().children(choices.iter().enumerate().map(|(option, &value)| {
                    let expected = current.clone();
                    let source = editor.fields[index].entity_id();
                    let mount = self.mount.clone();
                    Button::new(("option", option as u64)).label(value).small()
                        .disabled(!enabled || current == value)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if !mount.is_current() || !mount.matches(&pane.mount) || !pane.in_host(window)
                                || !window.is_window_active() || window.has_active_dialog(cx)
                                || window.has_active_prompt() || !pane.interactive(cx) { return; }
                            let Some(editor) = pane.editor.as_mut().filter(|e| e.comment.entity_id() == draft) else { return; };
                            if editor.fields[index].entity_id() != source
                                || editor.fields[index].read(cx).value().as_str() != expected { return; }
                            if index == 4 {
                                let Some(regions) = editor.visual_regions.as_mut() else { return; };
                                let Some(edited) = visual_regions::switch_fields(
                                    regions, &editor.fields, value, editor.visual_title_edit, window, cx,
                                ) else { return; };
                                editor.visual_title_edit = edited;
                                pane.visual_monitor_generation = Rc::new(());
                            } else {
                                editor.fields[index].update(cx, |input, cx| input.set_value(value, window, cx));
                            }
                            if matches!(index, 4 | 15) {
                                pane.mouse_numeric_epoch = Rc::new(());
                                pane.numeric_drag = None;
                            }
                            pane.region_capture_error = None;
                            if index == 4 && matches!(value, "Monitor" | "Desktop") {
                                pane.refresh_visual_monitors(cx);
                            }
                            cx.notify();
                        }))
                })))
        };
        let region = editor.fields[4].read(cx).value().to_string();
        let mut form = div().id("mkmacro-visual-action").flex().flex_col().items_start().gap_2()
            .child(choice(4, "Search region", &["Desktop", "Monitor", "Rectangle", "Window", "Client Area"], cx));
        match region.as_str() {
            "Monitor" => {
                form = form.child(field(5, "Monitor index", cx))
                    .child(Button::new("mkmacro-refresh-monitors").label("Refresh Monitors").small().disabled(!enabled)
                        .on_click(cx.listener(|pane, _, _, cx| {
                            if pane.interactive(cx) { pane.refresh_visual_monitors(cx); }
                        })))
                    .child(div().flex().flex_wrap().gap_1().children(
                        self.visual_monitors.iter().flatten().map(|monitor| {
                            let index = monitor.index;
                            let selected = monitor.clone();
                            let generation = self.visual_monitor_generation.clone();
                            let mount = self.mount.clone();
                            Button::new(("mkmacro-monitor", index as u64)).label(monitor.label()).small().disabled(!enabled)
                                .on_click(cx.listener(move |pane, _, window, cx| {
                                    if !pane.interactive(cx) || !mount.is_current() || !mount.matches(&pane.mount)
                                        || !region::monitor_selection_current(
                                            &generation,
                                            &pane.visual_monitor_generation,
                                            pane.visual_monitors.as_deref(),
                                            &selected,
                                        ) { return; }
                                    let Some(editor) = pane.editor.as_ref().filter(|e| e.comment.entity_id() == draft) else { return; };
                                    if editor.fields[4].read(cx).value().as_str() != "Monitor" { return; }
                                    editor.fields[5].update(cx, |input, cx| input.set_value(index.to_string(), window, cx));
                                    pane.region_capture_error = None;
                                    cx.notify();
                                }))
                        })
                    ))
                    .child(Button::new("mkmacro-visual-preview-monitor").label("Preview Region").small().disabled(!enabled)
                        .on_click(cx.listener(|pane, _, window, cx| pane.begin_region(false, window, cx))));
            }
            "Rectangle" => {
                form = form.children(["X", "Y", "Width", "Height"].into_iter().enumerate().map(|(i, label)| field(i, label, cx)))
                    .child(div().flex().gap_2().children(
                        [("select", "Select Region", true), ("preview", "Preview Region", false)].map(|(id, label, select)| {
                            Button::new(id).label(label).small().disabled(!enabled)
                                .on_click(cx.listener(move |pane, _, window, cx| pane.begin_region(select, window, cx)))
                        })));
            }
            "Window" | "Client Area" => {
                let kind = if let action_draft::Payload::Image { kind, .. } | action_draft::Payload::Ocr { kind, .. } = &editor.payload {
                    *kind
                } else if matches!(editor.payload, action_draft::Payload::Screenshot(_)) {
                    action_draft::Kind::CaptureScreenshot
                } else if matches!(editor.payload, action_draft::Payload::PixelFind(_)) {
                    action_draft::Kind::PixelFind
                } else {
                    action_draft::Kind::WaitForVisualChange
                };
                form = form.child(self.visual_window_picker_trigger(kind, region == "Client Area", enabled, cx));
                form = form.children(["Executable", "Title contains", "Title regex", "Class"]
                    .into_iter().enumerate().map(|(i, label)| field(i + 6, label, cx)))
                    .child(Button::new("mkmacro-visual-preview-window").label("Preview Region").small().disabled(!enabled)
                        .on_click(cx.listener(|pane, _, window, cx| pane.begin_region(false, window, cx))));
            }
            "Desktop" => {
                form = form.child(Button::new("mkmacro-visual-preview-desktop").label("Preview Region").small().disabled(!enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if !pane.interactive(cx) || !pane.editor.as_ref().is_some_and(|editor| {
                            editor.comment.entity_id() == draft && editor.fields[4].read(cx).value().as_str() == "Desktop"
                        }) { return; }
                        pane.refresh_visual_monitors(cx);
                        if pane.visual_monitors.is_some() {
                            pane.begin_region(false, window, cx);
                        }
                    })));
            }
            _ => {}
        }
        match &editor.payload {
            action_draft::Payload::PixelFind(_) => {
                form = form.child(field(10, "Color (#RRGGBB)", cx))
                    .child(self.pixel_color_control(enabled, cx))
                    .child(self.render_position_picker_button(
                        position_picker::PositionSlot::PixelFindColor, action_draft::ClickTarget::Screen, enabled, cx,
                    ))
                    .child(field(11, "RGB tolerance (0–255)", cx))
                    .child(field(12, "Search ID", cx))
                    .child(field(13, "Timeout (ms, 0 = unlimited)", cx))
                    .child(field(14, "Poll interval (ms)", cx))
                    .child(choice(15, "When not found", &["Continue", "Fail"], cx))
                    .child(self.image_auto_populate_control(cx))
                    .child(field(16, "Found variable (optional)", cx))
                    .child(field(17, "Point variable (optional)", cx))
                    .child(field(18, "X variable (optional)", cx))
                    .child(field(19, "Y variable (optional)", cx));
                form = form.child(self.pixel_test_control(cx));
                if let Some(message) = self.visual_test_feedback_message(None, cx) {
                    form = form.child(Label::new(message.to_owned()).id("pixel-find-test-feedback"));
                }
            }
            action_draft::Payload::Ocr { kind, .. } => {
                if *kind != action_draft::Kind::OcrRead {
                    form = form.child(field(10, "Text or template", cx));
                }
                form = form.child(choice(11, "OCR language", &["Auto", "Language tag"], cx));
                if editor.fields[11].read(cx).value().as_str() == "Language tag" {
                    form = form.child(field(12, "Language tag", cx));
                }
                form = form.child(self.ocr_language_controls(cx));
                form = form.child(self.ocr_test_control(cx));
                if *kind == action_draft::Kind::OcrRead {
                    form = form.child(field(20, "Output variable", cx));
                } else {
                    form = form.child(choice(13, "Match mode", &["Contains", "Whole word phrase", "Regex"], cx))
                        .child(choice(14, "Case sensitive", &["No", "Yes"], cx))
                        .child(choice(15, "Occurrence", &["First", "Nth"], cx));
                    if editor.fields[15].read(cx).value().as_str() == "Nth" {
                        form = form.child(field(16, "Occurrence number", cx));
                    }
                    form = form.child(field(17, "Timeout (ms, 0 = unlimited)", cx))
                        .child(field(18, "Poll interval (ms)", cx))
                        .child(choice(19, "When not found", &["Continue", "Fail"], cx));
                    if *kind == action_draft::Kind::OcrFind {
                        form = form.children([
                            "Found variable (optional)", "Matched text variable (optional)",
                            "Point variable (optional)", "X variable (optional)",
                            "Y variable (optional)", "Match count variable (optional)",
                        ].into_iter().enumerate().map(|(index, label)| field(20 + index, label, cx)));
                    } else {
                        form = form.child(choice(26, "Mouse button", &["Left", "Right", "Middle", "X1", "X2"], cx))
                            .child(field(27, "Clicks", cx)).child(field(28, "X offset", cx)).child(field(29, "Y offset", cx));
                    }
                }
            }
            action_draft::Payload::Image { kind, .. } => {
                form = form.child(self.image_asset_controls(cx)).child(field(10, "Managed PNG filename", cx))
                    .child(field(11, "Timeout (ms, 0 = unlimited)", cx))
                    .child(field(12, "Poll interval (ms)", cx))
                    .child(field(13, "Color tolerance", cx))
                    .child(choice(14, "Alpha", &["Compare", "Ignore"], cx))
                    .child(choice(15, "Return point", &["Center", "Top Left"], cx));
                if *kind == action_draft::Kind::ImageFind {
                    form = form.child(choice(16, "When not found", &["Continue", "Fail"], cx));
                }
                form = form.child(self.image_test_control(cx));
                if let Some(message) = self.visual_test_feedback_message(None, cx) {
                    form = form.child(Label::new(message.to_owned()).id("image-visual-test-feedback"));
                }
                if *kind == action_draft::Kind::ImageFind {
                    form = form.child(self.image_auto_populate_control(cx))
                        .child(field(17, "Found variable (optional)", cx))
                        .child(field(18, "Point variable (optional)", cx))
                        .child(field(19, "X variable (optional)", cx))
                        .child(field(20, "Y variable (optional)", cx));
                }
            }
            action_draft::Payload::Screenshot(_) => {
                form = form.child(choice(10, "Destination", &["File", "Clipboard", "Both"], cx));
                if editor.fields[10].read(cx).value().as_str() != "Clipboard" {
                    form = form.child(field(11, "File path", cx)).child(choice(12, "Format", &["PNG", "JPEG", "BMP"], cx))
                        .child(choice(13, "Existing file", &["Error", "Overwrite", "Unique"], cx))
                        .child(self.screenshot_output_toggle(editor, cx))
                        .child(field(14, "Path output variable (optional)", cx));
                }
                form = form.child(Label::new("GPUI playback requires Rectangle and File, an absolute local image path in an existing folder, and Error or Unique.")
                    .id("mkmacro-screenshot-playback-scope").whitespace_normal().text_sm());
            }
            action_draft::Payload::VisualWait(_) => {
                form = form.child(field(15, "Timeout (ms, 0 = unlimited)", cx))
                    .child(field(16, "Poll interval (ms)", cx)).child(field(17, "Change threshold (%)", cx))
                    .child(field(18, "Pixel tolerance (optional)", cx)).child(field(19, "Consecutive changed frames (optional)", cx));
            }
            _ => return Empty.into_any_element(),
        }
        form = form.child(self.visual_related_controls(cx));
        if let Some(error) = self.region_capture_error.as_deref() {
            form = form.child(Label::new(error.to_owned()).id("visual-capture-error"));
        }
        form.into_any_element()
    }

    #[inline(never)]
    fn clipboard_prompt_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let enabled = self.interactive(cx);
        let field = |index: usize, label: &'static str| {
            div().id(("mkmacro-clipboard-prompt-field", index as u64)).flex().flex_col().gap_1()
                .child(Label::new(label).id("mkmacro-clipboard-prompt-label"))
                .child(div().w(px(280.)).max_w_full()
                    .child(Input::new(&editor.fields[index]).aria_label(label).disabled(!enabled)))
        };
        let variable_index = match &editor.payload {
            action_draft::Payload::PromptInput(_) => 3,
            action_draft::Payload::ReadClipboardText { .. } => 0,
            _ => return Empty.into_any_element(),
        };
        let mut form = div().id("mkmacro-clipboard-prompt").flex().flex_col().items_start().gap_2();
        match &editor.payload {
            action_draft::Payload::PromptInput(payload) => {
                form = form.child(Label::new("Prompt for Input").id("mkmacro-prompt-heading").text_size(px(18.)))
                    .child(field(0, "Dialog title"));
                if let Some(prompt) = &editor.text {
                    form = form.child(Label::new("Prompt text").id("mkmacro-prompt-text-label"))
                        .child(div().w_full().child(Textarea::new(prompt).aria_label("Prompt text").disabled(!enabled)));
                }
                form = form.child(field(2, "Default value")).child(field(3, "Destination variable"))
                    .child(self.prompt_copy_field(payload.copy_to_clipboard, cx))
                    .child(Label::new("During playback, Cancel or closing the prompt stops the macro.")
                        .id("mkmacro-prompt-help").text_size(px(13.)));
            }
            action_draft::Payload::ReadClipboardText { .. } => {
                form = form.child(Label::new("Read Clipboard Text").id("mkmacro-read-clipboard-heading").text_size(px(18.)))
                    .child(field(0, "Destination variable"))
                    .child(Label::new("Reads plain text when this step runs; the value is stored as a String.")
                        .id("mkmacro-read-clipboard-help").text_size(px(13.)));
            }
            _ => {}
        }
        let variable = editor.fields[variable_index].read(cx).value();
        if let Err(reason) = multi_launcher::mkmacro::variables::validate_variable_name(variable.as_str()) {
            form = form.child(Label::new(reason).id("mkmacro-clipboard-prompt-error"));
        }
        form.into_any_element()
    }

    #[inline(never)]
    fn variable_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let enabled = self.interactive(cx);
        let name_field = div()
            .id("mkmacro-variable-name")
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Name").id("mkmacro-variable-name-label"))
            .child(
                div()
                    .w(px(280.))
                    .max_w_full()
                    .child(
                        Input::new(&editor.fields[action_draft::VARIABLE_NAME_FIELD])
                            .aria_label("Name")
                            .disabled(!enabled),
                    ),
            );

        match &editor.payload {
            action_draft::Payload::SetVariable { value, .. } => {
                let Some(kind) = editor.payload.variable_value_kind() else {
                    return Empty.into_any_element();
                };
                let value_fields = match value {
                    MkValue::String(_) => div()
                        .id("mkmacro-variable-string-value")
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Label::new("Value").id("mkmacro-variable-value-label"))
                        .child(
                            div()
                                .w(px(280.))
                                .max_w_full()
                                .child(
                                    Input::new(
                                        &editor.fields[action_draft::VARIABLE_VALUE_FIELD],
                                    )
                                    .aria_label("Value")
                                    .disabled(!enabled),
                                ),
                        )
                        .into_any_element(),
                    MkValue::Number(_) => {
                        let field = &editor.fields[action_draft::VARIABLE_VALUE_FIELD];
                        let digits = field.read(cx).value().as_str().chars().take(15).count();
                        div()
                            .id("mkmacro-variable-number-value")
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(Label::new("Value").id("mkmacro-variable-value-label"))
                            .child(
                                self.scalar_input(numeric_fields::Field::VariableNumber, "Value",
                                    40. + 8. * digits.saturating_sub(3) as f32,
                                    numeric_fields::Style::Normal, !enabled, cx),
                            )
                            .into_any_element()
                    }
                    MkValue::Boolean(value) => self.variable_boolean_field(*value, cx),
                    MkValue::Point(_) => div()
                        .id("mkmacro-variable-point-fields")
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(Label::new("X").id("mkmacro-variable-point-x-label"))
                                .child(
                                    self.scalar_input(numeric_fields::Field::VariableX, "X", 88.,
                                        numeric_fields::Style::Normal, !enabled, cx),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(Label::new("Y").id("mkmacro-variable-point-y-label"))
                                .child(
                                    self.scalar_input(numeric_fields::Field::VariableY, "Y", 88.,
                                        numeric_fields::Style::Normal, !enabled, cx),
                                ),
                        )
                        .into_any_element(),
                    MkValue::Null => div()
                        .id("mkmacro-variable-null-value")
                        .child(Label::new("Null has no value.").text_sm())
                        .into_any_element(),
                };
                div()
                    .id("mkmacro-variable-fields")
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .child(Label::new("Set Variable").id("mkmacro-variable-heading").text_size(px(18.)))
                    .child(name_field)
                    .child(self.variable_type_choice(kind, cx))
                    .child(value_fields)
                    .when(matches!(value, MkValue::Point(_)), |form| {
                        form.child(self.render_position_picker_button(
                            position_picker::PositionSlot::SetVariablePoint,
                            action_draft::ClickTarget::Screen,
                            enabled,
                            cx,
                        ))
                    })
                    .into_any_element()
            }
            action_draft::Payload::UnsetVariable { .. } => div()
                .id("mkmacro-variable-fields")
                .flex()
                .flex_col()
                .items_start()
                .gap_1()
                .child(Label::new("Unset Variable").id("mkmacro-variable-heading").text_size(px(18.)))
                .child(name_field)
                .into_any_element(),
            _ => Empty.into_any_element(),
        }
    }

    #[inline(never)]
    fn action_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.image_crop.is_some() {
            return self.image_crop_editor(cx);
        }
        let Some(delay) = &self.editor else {
            return Empty.into_any_element();
        };
        if !delay.has_common_fields() {
            return Label::new("Action fields changed. Cancel and reopen this step.")
                .id("mkmacro-incomplete-action-fields").into_any_element();
        }
        let disabled = !self.interactive(cx);
        let compact = self.compact_block_form();
        let field = |index: usize, label: &'static str, cx: &mut Context<Self>| {
            let digits = delay.fields[index].read(cx).value().as_str().chars().take(11).count();
            div()
                .id(("mkmacro-delay-field", index as u64))
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new(label).id("mkmacro-delay-label")
                    .when(compact, |label| label.text_size(px(13.))))
                .child(
                    if let Some(field) = numeric_fields::Field::for_index(delay, index) {
                        self.numeric_field(field, label, compact, disabled, cx)
                    } else {
                        div().w(px(if compact { 40. + 8. * digits.saturating_sub(3) as f32 } else { 100. })).child(
                            Input::new(&delay.fields[index])
                                .aria_label(label)
                                .disabled(disabled)
                                .when(compact, |input| Styled::h(input.small().text_size(px(13.)), px(28.))),
                        ).into_any_element()
                    },
                )
        };
        let fields = if let action_draft::Payload::Delay {
            mode: current_mode, ..
        } = &delay.payload
        {
            let mode = div()
                .flex()
                .items_center()
                .gap_2()
                .child(Label::new("Mode").id("mkmacro-delay-mode"))
                .children(
                    [
                        ("mkmacro-delay-fixed", "Fixed", MkDelayMode::Fixed),
                        (
                            "mkmacro-delay-random",
                            "Random Range",
                            MkDelayMode::RandomRange,
                        ),
                    ]
                    .map(|(id, label, mode)| {
                        Button::new(id)
                            .label(label)
                            .disabled(disabled)
                            .selected(*current_mode == mode)
                            .tab_stop(true)
                            .on_click(cx.listener(move |pane, _, _, cx| {
                                pane.numeric_drag = None;
                                if let Some(editor) = pane.editor.as_mut()
                                    && let action_draft::Payload::Delay { mode: current, .. } =
                                        &mut editor.payload
                                {
                                    *current = mode;
                                    editor.error = None;
                                    cx.notify();
                                }
                            }))
                    }),
                );
            let mut fields = div().flex().flex_1().flex_col().gap_2().p_2().child(mode);
            fields = match current_mode {
                MkDelayMode::Fixed => fields.child(field(0, "Duration (ms)", cx)),
                MkDelayMode::RandomRange => fields
                    .child(field(1, "Minimum (ms)", cx))
                    .child(field(2, "Maximum (ms)", cx)),
            };
            fields
        } else {
            div()
                .flex()
                .flex_1()
                .flex_col()
                .gap_2()
                .p_2()
                .when(compact, |form| form.pt(px(0.)))
                .child(if matches!(delay.payload, action_draft::Payload::WaitUntil { .. }) {
                    div().id("mkmacro-wait-until").flex().flex_col().gap_1()
                        .child(self.condition_fields(cx))
                        .child(field(0, "Timeout (ms)", cx))
                        .child(Label::new("0 = wait forever").text_sm())
                        .child(field(1, "Poll (ms)", cx))
                        .into_any_element()
                } else if delay.condition.is_some() {
                    self.condition_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::Legacy(_)) {
                    div()
                        .id("mkmacro-legacy-action-unavailable")
                        .p_2()
                        .child(Label::new(
                            "This legacy action is unavailable for editing; its saved payload is preserved.",
                        ))
                        .into_any_element()
                } else if matches!(delay.payload, action_draft::Payload::LoopControl(_)) {
                    div().id("mkmacro-loop-control").p_2()
                        .child(Label::new("Requires an enclosing Repeat or While loop."))
                        .into_any_element()
                } else if delay.payload.window_picker_shape().is_some() {
                    self.window_action_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::LauncherCommand(_)) {
                    self.launcher_command_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::Process { .. }) {
                    self.process_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::OpenFolder(_) | action_draft::Payload::OpenUrl(_)) {
                    self.direct_open_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::Notify(_)) {
                    self.notify_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::PlaySound(_)) {
                    self.play_sound_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::Return(_) | action_draft::Payload::CallMacro(_)) {
                    self.binding_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::WriteClipboardText(_)) {
                    self.clipboard_write_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::PromptInput(_) | action_draft::Payload::ReadClipboardText { .. }) {
                    self.clipboard_prompt_fields(cx)
                } else if matches!(
                    delay.payload,
                    action_draft::Payload::SetVariable { .. }
                        | action_draft::Payload::UnsetVariable { .. }
                ) {
                    self.variable_fields(cx)
                } else if delay.text.is_some() {
                    self.text_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::MouseScroll { .. }) {
                    self.mouse_scroll_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::MouseClick { .. }) {
                    self.mouse_click_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::MouseMove(_)) {
                    self.mouse_move_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::MouseDrag(_)) {
                    self.mouse_drag_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::Screenshot(_) | action_draft::Payload::VisualWait(_) | action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. } | action_draft::Payload::PixelFind(_)) {
                    self.visual_action_fields(cx)
                } else if matches!(delay.payload, action_draft::Payload::PixelCheck(_)) {
                    self.pixel_check_fields(cx)
                } else if let action_draft::Payload::ClickWithinRegion(payload) = &delay.payload {
                    self.region_fields(payload, cx)
                } else if matches!(delay.payload, action_draft::Payload::DesktopGoTo(_)) {
                    div().id("mkmacro-desktop-number").flex().flex_col().gap_1()
                        .child(field(0, "Desktop number", cx))
                        .child(Label::new("Desktop numbers start at 1. The desktop must exist when the macro runs.").id("mkmacro-desktop-help"))
                        .into_any_element()
                } else if matches!(delay.payload, action_draft::Payload::DesktopDirect(_)) {
                    div().id("mkmacro-desktop-direct").into_any_element()
                } else if matches!(delay.payload, action_draft::Payload::Repeat(_)) {
                    div().id("mkmacro-repeat-count").flex().items_center().gap_1()
                        .child(Label::new("Repeat count").id("mkmacro-repeat-count-label").text_size(px(13.)))
                        .child(self.numeric_field(numeric_fields::Field::BlockRepeat, "Repeat count", true, disabled, cx))
                        .into_any_element()
                } else if matches!(delay.payload, action_draft::Payload::MouseButton { .. }) {
                    self.mouse_button_fields(cx)
                } else {
                    self.key_fields(cx)
                })
        };
        let common = delay.fields.len() - 2;
        let step_settings = vec![
            Label::new("Step settings").id("mkmacro-step-settings-label").into_any_element(),
            div().id("mkmacro-common-step-settings").flex().items_center().gap_2()
                .child(field(common, "Repeat", cx))
                .child(field(common + 1, "Delay after (ms)", cx)).into_any_element(),
            self.on_error_fields(cx),
        ];
        let step_settings = if compact {
            vec![div().id("mkmacro-compact-step-settings").flex().flex_col().gap_1()
                .children(step_settings).into_any_element()]
        } else {
            step_settings
        };
        fields
            .id("mkmacro-action-editor-scroll")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .children({
                let palette = appearance::current(cx).palette;
                let status = if self.position_picker.is_some() {
                    Some(("mkmacro-position-picker-help", palette.warning,
                        "Position capture: Move the mouse to the desired location. Left-click or press Enter to capture. Escape cancels.".to_owned()))
                } else {
                    self.position_capture_error.as_ref().map(|error| {
                        ("mkmacro-position-picker-error", palette.error, format!("Capture error: {error}"))
                    })
                };
                status.map(|(id, color, text)| {
                    let color = appearance::to_hsla(color);
                    div().flex().items_center().gap(px(5.0))
                        .child(div().size(px(7.0)).flex_shrink_0().rounded_full().bg(color))
                        .child(Label::new(text).id(id).text_sm().text_color(color)
                            .flex_1().min_w(px(0.0)).whitespace_normal())
                })
            })
            .child(self.annotations_fields(cx))
            .children(self.related_status(cx))
            .children(step_settings)
            .when(compact, |form| form.child(div().h(px(1.)).w_full().bg(
                appearance::to_hsla(appearance::current(cx).palette.control_border),
            )))
            .children(
                delay
                    .error
                    .as_ref()
                    .map(|error| Label::new(error.clone()).id("mkmacro-delay-error")),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.image_crop.is_some() {
            return Empty.into_any_element();
        }
        let disabled = !self.interactive(cx);
        let shown = self.mount.clone();
        let compact = self.compact_block_form();
        let mut footer = div().flex().gap_2().p_2()
            .when(compact, |footer| footer.gap_1().pt(px(6.)).pb(px(13.)).border_t_1()
                .border_color(appearance::to_hsla(appearance::current(cx).palette.control_border)));
        if let Some(editor) = &self.editor {
            let shown = shown.clone();
            let invalid = !editor.has_common_fields() || editor.search_output_error(cx).is_some()
                || editor.notify_title_empty(cx) || editor.clipboard_prompt_destination_invalid(cx)
                || matches!(&editor.payload, action_draft::Payload::PlaySound(payload) if !action_draft::play_sound_supported(&payload.sound))
                || editor.clipboard_write_diagnostic(cx).is_some_and(|(severity, _)| severity == multi_launcher::mkmacro::DiagnosticSeverity::Fatal);
            footer = footer.child(
                Button::new("mkmacro-delay-apply")
                    .label("Apply")
                    .when(compact, |button| button.small().h(px(28.)))
                    .disabled(disabled || invalid)
                    .tab_stop(!disabled && !invalid)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if pane.mount.matches(&shown) && pane.in_host(window) && pane.interactive(cx) {
                            pane.apply(None, window, cx);
                        }
                    })),
            );
        }
        footer
            .child(
                Button::new("mkmacro-child-dismiss")
                    .label(if self.editor.is_some() {
                        "Cancel"
                    } else {
                        "Close"
                    })
                    .when(compact, |button| button.small().h(px(28.)))
                    .tab_stop(true)
                    .disabled(!self.dialog_interactive(cx))
                    .on_click(
                        cx.listener(move |pane, _, window, cx| {
                            if pane.mount.matches(&shown) {
                                pane.deliver(Action::Close, window, cx);
                            }
                        }),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn key_capture_keeps_chords_and_escape_until_their_release() {
        use super::{KeyCapturePhase, KeyCapturePress, Modifiers};
        use multi_launcher::mkmacro::MkKey;

        let control = Modifiers { control: true, ..Modifiers::default() };
        for (key, modifiers, expected) in [
            ("g", control, vec![MkKey::Control, MkKey::Character("G".into())]),
            ("k", control, vec![MkKey::Control, MkKey::Character("K".into())]),
            ("j", Modifiers::default(), vec![MkKey::Character("J".into())]),
        ] {
            let mut phase = KeyCapturePhase::Waiting;
            // A key held before Capture was armed is not a new chord.
            assert!(matches!(phase.press(key, modifiers, true), KeyCapturePress::Consume));
            assert_eq!(phase.release(key), None);
            let KeyCapturePress::Chord(chord) = phase.press(key, modifiers, false) else { panic!("expected chord") };
            assert_eq!(chord, expected);
            assert!(matches!(phase.press(key, modifiers, false), KeyCapturePress::Consume));
            assert_eq!(phase.release("other"), None);
            assert_eq!(phase.release(key), Some(true));
        }
        let mut phase = KeyCapturePhase::Waiting;
        assert!(matches!(phase.press("escape", Modifiers::default(), false), KeyCapturePress::Cancel));
        assert!(matches!(phase.press("escape", Modifiers::default(), true), KeyCapturePress::Consume));
        assert_eq!(phase.release("escape"), Some(true));
    }

    #[::core::prelude::v1::test]
    fn rejected_key_chord_rearms_only_after_release() {
        use super::{KeyCapturePhase, KeyCapturePress, Modifiers};

        let mut phase = KeyCapturePhase::Waiting;
        assert!(matches!(phase.press("control", Modifiers::default(), false), KeyCapturePress::Consume));
        assert!(matches!(phase.press("g", Modifiers { control: true, ..Modifiers::default() }, false), KeyCapturePress::Chord(_)));
        phase.retry();
        assert!(matches!(phase.press("g", Modifiers::default(), false), KeyCapturePress::Consume));
        assert_eq!(phase.release("g"), Some(false));
        assert!(matches!(phase.press("j", Modifiers::default(), false), KeyCapturePress::Chord(_)));
        assert_eq!(phase.release("j"), Some(true));
    }

    #[test]
    fn only_existing_manager_steps_keep_original_out_of_range_fields() {
        use super::{Child, Receipt, step_fields::Common};
        let common = Common { repeat: 1_000_001, delay: 86_400_001 };
        let receipt = |step| Receipt::Manager {
            macro_id: 41,
            origin: Child::Editor { editor: 3, step },
        };
        let existing = receipt(Some(51)).stored_common(common);
        assert!(Common::parse_for_authoring(existing, "1000001", "86400001") == Ok(common));
        let new = receipt(None).stored_common(common);
        assert!(Common::parse_for_authoring(new, "1000001", "86400001").is_err());
    }

    #[::core::prelude::v1::test]
    fn coordinate_image_target_requires_available_results() {
        use super::{action_draft::ClickTarget, coordinate_target_available};

        assert!(!coordinate_target_available(ClickTarget::Image, false));
        assert!(coordinate_target_available(ClickTarget::Image, true));
        for target in ClickTarget::ALL {
            if target != ClickTarget::Image {
                assert!(coordinate_target_available(target, false));
                assert!(coordinate_target_available(target, true));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_catalog_offer_rejects_other_macro_revision_selection_or_manager_mount() {
        use super::{Arc, CatalogOffer, utility_mount::MountOwner};

        let owner = MountOwner::default();
        let mount = owner.attach();
        let revision = Arc::new(());
        let selection = Arc::new(());
        let offer = CatalogOffer {
            macro_id: 7,
            revision: revision.clone(),
            selection: selection.clone(),
            manager_mount: mount.clone(),
        };
        assert!(offer.matches(Some(7), &revision, &selection, &mount));
        assert!(offer.belongs_to(Some(7), &mount));
        assert!(!offer.belongs_to(Some(8), &mount));
        assert!(!offer.matches(Some(8), &revision, &selection, &mount));
        assert!(!offer.matches(Some(7), &Arc::new(()), &selection, &mount));
        assert!(!offer.matches(Some(7), &revision, &Arc::new(()), &mount));
        let replacement = owner.attach();
        assert!(!offer.belongs_to(Some(7), &replacement));
        assert!(!offer.matches(Some(7), &revision, &selection, &replacement));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_catalog_offer_stales_with_parent_mount_while_catalog_mount_stays_live() {
        use super::{Arc, CatalogOffer, utility_mount::MountOwner};

        let manager_owner = MountOwner::default();
        let original_manager_mount = manager_owner.attach();
        let catalog_owner = MountOwner::default();
        let catalog_mount = catalog_owner.attach();
        let revision = Arc::new(());
        let selection = Arc::new(());
        let offer = CatalogOffer {
            macro_id: 7,
            revision: revision.clone(),
            selection: selection.clone(),
            manager_mount: original_manager_mount,
        };

        let manager_mount_after_rehost = manager_owner.attach();

        assert!(catalog_mount.is_current());
        assert!(!offer.matches(
            Some(7),
            &revision,
            &selection,
            &manager_mount_after_rehost,
        ));
    }

    use super::{Child, Receipt, utility_mount::MountOwner};

    #[test]
    fn mkmacro_child_apply_rejects_retired_mount_reopened_editor_and_changed_selection() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let phase = Child::Editor {
            editor: 1,
            step: Some(51),
        };
        let receipt = Receipt::Manager {
            macro_id: 41,
            origin: phase,
        };
        assert!(receipt.admits(Some(41), phase, true, &mount));
        assert!(!receipt.admits(Some(42), phase, true, &mount));
        assert!(!receipt.admits(
            Some(41),
            Child::Editor {
                editor: 2,
                step: Some(51)
            },
            true,
            &mount
        ));
        assert!(!receipt.admits(Some(41), phase, false, &mount));
        owner.retire();
        assert!(!receipt.admits(Some(41), phase, true, &mount));
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn mkmacro_child(
        &self,
        key: FloatingWindowKey,
        cx: &App,
    ) -> Option<Entity<Pane>> {
        let manager = self.mkmacro.as_ref()?.read(cx);
        if !manager.open {
            return None;
        }
        match key {
            CATALOG_KEY => manager.catalog.clone(),
            EDITOR_KEY => manager.action_editor.clone().or_else(|| {
                manager.recording_review.as_ref()?.read(cx).editor.as_ref().map(review::Host::child)
            }),
            _ => None,
        }
    }

    pub(in crate::gpui_frontend) fn mkmacro_position_picker_active(&self, cx: &App) -> bool {
        self.mkmacro_child(EDITOR_KEY, cx)
            .is_some_and(|pane| pane.read(cx).position_picker.is_some())
    }

    pub(in crate::gpui_frontend) fn capture_attached_mkmacro_position(
        &self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if event.button != MouseButton::Left
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return false;
        }
        let Some(view) = self.mkmacro_child(EDITOR_KEY, cx) else {
            return false;
        };
        let pane = view.read(cx);
        if pane.popout || !pane.in_host(window) || pane.position_picker.is_none() {
            return false;
        }
        let Some((mount, bounds)) = pane.attached_frame_bounds.get() else {
            return false;
        };
        if pane.mount_id() != Some(mount)
            || !self.floating_workspace.is_mounted(EDITOR_KEY, mount)
            || bounds.contains(&event.position)
        {
            return false;
        }
        view.update(cx, |pane, cx| pane.position_picker_mouse(event, window, cx))
    }

    pub(in crate::gpui_frontend) fn sync_mkmacro_child_mount(
        &mut self,
        key: FloatingWindowKey,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<Pane>, MountIdentity)> {
        let view = self.mkmacro_child(key, cx);
        let current = view.and_then(|view| {
            let pane = view.read(cx);
            if pane.popout || self.root_window?.window_id() != pane.host.window_id() {
                return None;
            }
            Some((view.clone(), pane.mount_id()?))
        });
        let Some((view, mount)) = current else {
            self.floating_workspace.unmount(key);
            return None;
        };
        if !self.floating_workspace.is_mounted(key, mount) {
            let available = self
                .root_body_viewport
                .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
            let base = self
                .floating_workspace
                .fitted_rect(FLOATING_KEY, DEFAULT_SIZE, available)
                .map(|rect| rect.fitted);
            let catalog_is_native = key == EDITOR_KEY
                && self.mkmacro_child(CATALOG_KEY, cx).is_some_and(|catalog| {
                    let catalog = catalog.read(cx);
                    catalog.popout && catalog.open()
                });
            let position = if view.read(cx).review.is_some() {
                Some((16., 16.))
            } else {
                base.map(|base| {
                    if key == CATALOG_KEY || catalog_is_native {
                        let (_, _, size) = dimensions(key);
                        floating_workspace::adjacent_right_position(base, size, available, 16.)
                            .unwrap_or(((available.width - size.width).max(0.), base.y))
                    } else {
                        (base.x, base.y + 169.)
                    }
                })
            };
            self.floating_workspace
                .mount_at_initial_position(key, mount, position);
            let tool = if key == EDITOR_KEY {
                NativeChild::<true>::TOOL
            } else {
                NativeChild::<false>::TOOL
            };
            if let Ok(tool) = UtilityToolKey::parse(tool) {
                let preference = self
                    .utility_size_store
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .preference(tool);
                if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preference
                {
                    self.floating_workspace.seed_preferred_size(key, size);
                }
            }
        }
        Some((view, mount))
    }

    pub(in crate::gpui_frontend) fn mkmacro_child_mount_current(
        &self,
        key: FloatingWindowKey,
        mount: MountIdentity,
        cx: &App,
    ) -> bool {
        self.mkmacro_child(key, cx)
            .is_some_and(|pane| pane.read(cx).mount_id() == Some(mount))
    }
}

impl Pane {
    pub(super) fn focus_trigger(&self, window: &mut Window, cx: &mut App) {
        if let Some(filter) = &self.filter {
            let query = filter.read(cx).value().trim().to_lowercase();
            if self.receipt.catalog() && self.catalog_trigger.matches_query(&query) {
                self.triggers[self.catalog_trigger.index()].focus(window, cx);
            } else {
                filter.focus_handle(cx).focus(window, cx);
            }
        } else if let Some(text) = self.editor.as_ref().and_then(|editor| editor.text.as_ref()) {
            text.focus_handle(cx).focus(window, cx);
        } else if let Some(editor) = &self.editor
            && matches!(
                editor.payload,
                action_draft::Payload::Key { picker: true, .. }
                    | action_draft::Payload::Hotkey { picker: true, .. }
            )
        {
            if let Some(field) = editor.fields.first() {
                field.focus_handle(cx).focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        } else {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn in_host(&self, window: &Window) -> bool {
        self.mount.is_current() && self.host.window_id() == window.window_handle().window_id()
    }

    pub(in crate::gpui_frontend) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.host.window_id() == window.window_handle().window_id()
            && self.mount.is_current()
            && (self.focus.is_focused(window)
                || self.focus.contains_focused(window, cx)
                || self.resize.is_focused(window))
    }
    pub(in crate::gpui_frontend) fn resize_focused(&self, window: &Window) -> bool {
        self.resize.is_focused(window)
    }
    pub(in crate::gpui_frontend) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.interactive(cx) && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }
    pub(in crate::gpui_frontend) fn focus_pointer(
        &self,
        kind: PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.interactive(cx) {
            match kind {
                PointerKind::Move => self.focus(window, cx),
                PointerKind::Resize => self.resize.focus(window, cx),
            }
        }
    }
}

#[inline(never)]
pub(in crate::gpui_frontend) fn render_frame(
    root: &mut RootWindow,
    key: FloatingWindowKey,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let (view, mount) = root.sync_mkmacro_child_mount(key, cx)?;
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(key, dimensions(key).2, available)?;
    let movement = workspace.reserve_capture(key, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(key, mount, PointerKind::Resize)?;
    Some(
        Frame {
            root: cx.weak_entity(),
            view,
            key,
            mount,
            fitted,
            movement,
            resize,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct Frame {
    root: WeakEntity<RootWindow>,
    view: Entity<Pane>,
    key: FloatingWindowKey,
    mount: MountIdentity,
    fitted: FittedFloatingRect,
    movement: PointerCapturePayload,
    resize: PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for Frame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(self.key, self.mount, cx)
                    .then(|| self.frame(cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl Frame {
    #[inline(never)]
    fn title(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let view = self.view.downgrade();
        let mount = self.mount;
        let title = self.view.read(cx).title();
        let active = self.view.read(cx).dialog_interactive(cx);
        let drag = div()
            .id("mkmacro-child-title-drag")
            .flex()
            .flex_1()
            .h_full()
            .justify_center()
            .items_center()
            .child(
                Label::new(title)
                    .id("mkmacro-child-title")
                    .text_size(px(self.metrics.heading_text_size)),
            );
        let drag = if active {
            floating_workspace::pointer_region(drag, self.movement, self.fitted, cx)
                .into_any_element()
        } else {
            drag.into_any_element()
        };
        div()
            .flex()
            .items_center()
            .h(px(36.))
            .px_2()
            .child(drag)
            .child(
                Button::new("mkmacro-child-title-close")
                    .label("×")
                    .accessibility_label(format!("Close {title}"))
                    .tab_stop(active)
                    .disabled(!active)
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let _ = view.update(cx, |pane, cx| {
                            if pane.mount_id() == Some(mount) {
                                pane.deliver(Action::Close, window, cx);
                            }
                        });
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn body(&self, cx: &mut Context<RootWindow>) -> AnyElement {
        let key = self.key;
        let mount = self.mount;
        let title = self.view.read(cx).title();
        let body = div()
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .min_w(px(0.))
            .child(self.view.clone());
        if !self.view.read(cx).interactive(cx) {
            return body.into_any_element();
        }
        let grip = div()
            .id("mkmacro-child-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label(format!("Resize {title}"))
            .track_focus(&self.view.read(cx).resize)
            .tab_index(0)
            .child(Label::new("↘").id("mkmacro-child-grip"))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        key,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }));
        body.child(floating_workspace::pointer_region(
            grip,
            self.resize,
            self.fitted,
            cx,
        ))
        .into_any_element()
    }

    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let key = self.key;
        let mount = self.mount;
        let title = self.view.read(cx).title();
        let active = self.view.read(cx).dialog_interactive(cx);
        let title_row = self.title(cx);
        let body = self.body(cx);
        let element_id = if key == CATALOG_KEY {
            "mkmacro-catalog-frame"
        } else {
            "mkmacro-editor-frame"
        };
        let frame = floating_workspace::floating_frame(
            element_id.into(),
            title,
            self.fitted,
            appearance::to_hsla(self.palette.panel_surface),
            appearance::to_hsla(self.palette.control_border),
            self.metrics.corner_radius,
            title_row,
            body,
        );
        if !active {
            return frame.into_any_element();
        }
        let bounds = self.view.read(cx).attached_frame_bounds.clone();
        frame
            .when(key == EDITOR_KEY, |frame| {
                frame.child(
                    gpui::canvas(|_, _, _| (), move |painted, _, _, _| {
                        bounds.set(Some((mount, painted)));
                    })
                    .absolute()
                    .inset_0(),
                )
            })
            .capture_any_mouse_down(
                cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |root, _, window, cx| {
                    root.raise_floating_utility_preserving_child_focus(key, mount, window, cx)
                }),
            )
            .on_drag_move(cx.listener(
                move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                    let payload = event.drag(cx).clone();
                    root.update_floating_workspace_pointer_drag(
                        key,
                        &payload,
                        event.event.position,
                        cx,
                    );
                },
            ))
            .into_any_element()
    }
}

impl Pane {
    #[inline(never)]
    fn toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.interactive(cx);
        let shown = self.mount.clone();
        let rehost_bounds = self.rehost_button_bounds.clone();
        div()
            .flex()
            .items_center()
            .gap_2()
            .p_2()
            .when(self.compact_block_form(), |toolbar| toolbar.pb(px(5.)))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .child(
                        Button::new("mkmacro-child-rehost")
                            .label(if self.popout { "Dock" } else { "Pop Out" })
                            .when(self.compact_block_form(), |button| button.small().h(px(28.)))
                            .tab_stop(enabled)
                            .disabled(!enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if !pane.mount.matches(&shown) { return; }
                                pane.request_rehost(window, cx);
                                if pane.rehosting {
                                    pane.retire_position_picker(cx);
                                }
                            })),
                    )
                    .child(
                        gpui::canvas(|_, _, _| (), move |bounds, _, _, _| {
                            rehost_bounds.set(Some(bounds));
                        })
                        .absolute()
                        .inset_0(),
                    ),
            )
            .children(
                self.host_error
                    .borrow()
                    .clone()
                    .map(|error| Label::new(error).id("mkmacro-child-host-error")),
            )
            .into_any_element()
    }
}

impl Render for Pane {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_stale_image_offer(cx);
        if self.key_capture.as_ref().is_some_and(|capture| !self.key_capture_current(capture.draft, window, cx))
        {
            self.key_capture = None;
        }
        if self.rehosting {
            self.key_capture = None;
            self.region_pick = None;
            self.region_capture_error = None;
            self.visual_test_feedback = None;
            self.position_picker = None;
            self.position_capture_error = None;
        }
        if !self.in_host(window) {
            return Empty.into_any_element();
        }
        if self.field_host != window.window_handle().window_id() {
            return div()
                .id("mkmacro-child-transfer")
                .role(Role::Group)
                .aria_label(self.title())
                .track_focus(&self.focus)
                .size_full()
                .into_any_element();
        }
        if self.focus_when_active
            && window.is_window_active()
            && self.interactive(cx)
            && self
                .native_host
                .is_none_or(|host| current_foreground_identity() == Some(host.identity))
        {
            self.focus_when_active = false;
            self.focus_trigger(window, cx);
        }
        if !self.rehosting {
            self.remember_field_focus(window, cx);
        }
        let toolbar = self.toolbar(cx);
        let body = if self.editor.is_some() {
            self.action_fields(cx)
        } else {
            self.catalog_body(cx)
        };
        let footer = self.editor.is_some().then(|| self.footer(cx));
        div()
            .id("mkmacro-child-body")
            .role(Role::Group)
            .aria_label(self.title())
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .size_full()
            .capture_any_mouse_down(cx.listener(|pane, event, window, cx| {
                if pane.position_picker_mouse(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .when(self.review.is_some(), |body| body.capture_action(
                cx.listener(|pane, _: &gpui_kit::base::input::Escape, window, cx| {
                    if context_stack_has_primary(&window.context_stack(), "MkMacroSuggestions") { return; }
                    if pane.dialog_interactive(cx) && !pane.composing_editor_input(cx)
                        && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    {
                        pane.escape_editor(window, cx);
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }),
            ))
            .capture_key_up(cx.listener(|pane, event: &KeyUpEvent, window, cx| {
                if pane.release_captured_key(&event.keystroke.key, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_key_down(cx.listener(|pane, event: &KeyDownEvent, window, cx| {
                // GPUI still invokes the first raw key listener after an
                // interceptor stops propagation. In a detached editor this is
                // the first listener on the focus path.
                if window.default_prevented() { return; }
                if context_stack_has_primary(&window.context_stack(), "MkMacroSuggestions") { return; }
                if pane.region_escape(event, window, cx) || pane.position_picker_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held
                    && !pane.composing_editor_input(cx)
                    && pane.dialog_interactive(cx)
                    && !window.has_active_dialog(cx)
                {
                    pane.escape_editor(window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(toolbar)
            .child(body)
            .children(footer)
            .into_any_element()
    }
}
