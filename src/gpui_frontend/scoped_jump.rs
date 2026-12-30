//! Shared mounted utility Jump transport; feature adapters own scopes and targets.
use super::*;
use multi_launcher::launcher::jump_mode::{
    SemanticTargetId, SurfaceId, TargetGeneration, TargetId, TargetKind, TargetMetadata,
};
use std::{cell::RefCell, rc::Rc};
static NEXT_MOUNT: AtomicU64 = AtomicU64::new(1);
pub(super) fn target_id(kind: &str, generation: u64, name: impl Into<String>) -> TargetId {
    TargetId::new(
        SurfaceId::dialog(kind, generation),
        SemanticTargetId::named(name),
        TargetGeneration(generation),
    )
}
// The stock list includes both partially visible edge rows. Badges are
// positioned in the viewport's right gutter, independently of scrolled text.
// An edge row must still have a positive measured intersection before it can
// use a slot. Inset its badge horizontally if it could overlap the next one.
pub(super) fn badge_slot(
    visible: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
    height: Pixels,
    inset: Pixels,
    scale: f32,
) -> Option<Bounds<Pixels>> {
    let mut slot = visible.intersect(&viewport);
    // Kit snaps the badge's position and dimensions to device pixels. Project
    // the clipped slot onto that same grid so a snapped badge still fits the
    // strict paint-time containment check at either edge.
    let height = px((height.as_f32() * scale).ceil() / scale);
    if slot.size.height <= px(0.) || slot.size.width <= px(0.) || viewport.size.height < height {
        return None;
    }
    if slot.size.height < height {
        slot.origin.y = slot.origin.y.min(viewport.bottom() - height);
        slot.size.height = height;
        slot.size.width = px(((slot.size.width - inset).as_f32() * scale).floor() / scale);
    }
    (slot.size.width > px(0.)).then_some(slot)
}

// The allocator expands the shortest leaves first and assigns shorter codes
// first. Each expansion replaces one leaf with an alphabet of longer codes.
fn reserved_symbols(maximum: usize, order: u64, alphabet: usize) -> usize {
    if maximum <= alphabet { return 1; }
    let depth = (maximum - 1).ilog(alphabet);
    let leaves = alphabet.pow(depth);
    let shorter = leaves - (maximum - leaves).div_ceil(alphabet - 1);
    depth as usize + usize::from(order >= shorter as u64)
}

pub(super) struct ScopedJump {
    pub controller: JumpModeController,
    pub generation: u64,
    pub frame: Rc<RefCell<Option<JumpGeometryFrame>>>,
    kind: &'static str,
}
impl ScopedJump {
    pub fn reserve_button_hint(&self, button: Button, maximum: usize, order: u64, app: &App) -> Button {
        if !self.controller.enabled() { return button; }
        let symbols = reserved_symbols(maximum, order, self.controller.alphabet().symbols().len());
        let metrics = appearance::current(app).metrics;
        button.pr(px(jump_mode::jump_badge_width(symbols, metrics) + 3.))
            .min_h(px(jump_mode::jump_badge_height(metrics)))
    }
    pub fn new(kind: &'static str, controller: JumpModeController) -> Self {
        Self {
            controller,
            generation: NEXT_MOUNT.fetch_add(1, Ordering::Relaxed),
            frame: Rc::new(RefCell::new(None)),
            kind,
        }
    }
    pub fn id(&self, name: impl Into<String>) -> TargetId {
        target_id(self.kind, self.generation, name)
    }
    pub fn begin(&self) -> Option<Rc<RefCell<JumpGeometryDraft>>> {
        self.controller
            .enabled()
            .then(|| Rc::new(RefCell::new(JumpGeometryDraft::new(self.generation))))
    }
    pub fn wrap<E: IntoElement>(
        &self,
        element: E,
        name: String,
        label: &str,
        kind: TargetKind,
        order: u64,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        self.wrap_inner(element, name, label, kind, order, draft, false, app)
    }

    pub fn wrap_button_above(
        &self,
        button: impl IntoElement,
        name: &str,
        label: &str,
        order: u64,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let Some(draft) = draft else { return button.into_any_element() };
        let theme = appearance::current(app);
        let badge_space = jump_mode::jump_badge_height(theme.metrics) + 2.;
        let target = self.id(name);
        let badge = jump_hint_badge(
            self.controller.hint_for(&target), &target, self.generation, self.frame.clone(),
            theme.palette, theme.metrics,
        );
        // Measure a strip above the button for its hint. The matching
        // negative margin keeps the real button and its hitbox in place.
        let row = div()
            .id(format!("{}-jump-{name}", self.kind))
            .relative().mt(px(-badge_space)).pt(px(badge_space))
            .child(button).children(badge);
        JumpGeometryElement::observe(
            row,
            TargetMetadata::new(target, label, TargetKind::Button, order),
            move |target, _, _| {
                // The hint strip alone must never expose a clipped action.
                if let Some(target) = target
                    && jump_mode::bounds_are_contained_by(&target.bounds, &target.visible_bounds)
                {
                    draft.borrow_mut().targets.push(target);
                }
            },
        ).into_any_element()
    }

    pub fn wrap_filling<E: IntoElement>(
        &self,
        element: E,
        name: String,
        label: &'static str,
        kind: TargetKind,
        order: u64,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        self.wrap_inner(element, name, label, kind, order, draft, true, app)
    }

    fn wrap_inner<E: IntoElement>(
        &self,
        element: E,
        name: String,
        label: &str,
        kind: TargetKind,
        order: u64,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        fill_available_height: bool,
        app: &App,
    ) -> AnyElement {
        let Some(draft) = draft else {
            return element.into_any_element();
        };
        let id = self.id(name.clone());
        let resolved = appearance::current(app);
        let badge = jump_hint_badge(
            self.controller.hint_for(&id),
            &id,
            self.generation,
            self.frame.clone(),
            resolved.palette,
            resolved.metrics,
        );
        let body = div()
            .id(SharedString::from(format!("{}-jump-{name}", self.kind)))
            .relative()
            .when(fill_available_height, |body| {
                body.flex().flex_col().flex_1().min_h(px(0.))
            })
            .child(element)
            .children(badge);
        JumpGeometryElement::new(body, TargetMetadata::new(id, label, kind, order), draft)
            .into_any_element()
    }
    pub fn publish<T: 'static>(
        &self,
        draft: Rc<RefCell<JumpGeometryDraft>>,
        cx: &mut Context<T>,
        callback: impl Fn(&mut T, &JumpGeometryFrame, &Window, &mut Context<T>, bool) + 'static,
    ) -> AnyElement {
        let resolved = appearance::current(cx);
        jump_geometry_publisher(
            draft,
            self.frame.clone(),
            cx.entity().downgrade(),
            self.controller.session_generation(),
            Rc::new(self.controller.target_ids().to_vec()),
            self.controller.alphabet(),
            resolved.metrics,
            callback,
        )
        .into_any_element()
    }
}
fn exact_host(
    root: &RootWindow,
    popup: Option<&utility_mount::UtilityPopup>,
    popout: bool,
    receipt: PhysicalKeydown,
    window: &Window,
) -> bool {
    let (native, matches, visible) = if popout {
        let Some(popup) = popup else {
            return false;
        };
        (
            popup.native,
            popup.window.window_id() == window.window_handle().window_id(),
            true,
        )
    } else {
        (
            root.native_window,
            root.root_window
                .is_some_and(|host| host.window_id() == window.window_handle().window_id()),
            root.root_visibility.active.load(Ordering::Acquire)
                && root.root_visibility.visible.load(Ordering::Acquire),
        )
    };
    host_matches(
        native,
        matches,
        visible,
        !popout || window.is_window_active(),
        receipt,
    )
}
fn grip_jump_current(
    workspace: &floating_workspace::FloatingWorkspace,
    key: floating_workspace::FloatingWindowKey,
    mount: Option<floating_workspace::MountIdentity>,
) -> bool {
    workspace.active_capture().is_none()
        && mount.is_some_and(|mount| workspace.is_mounted(key, mount))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum EditorScope {
    FileSearch,
    FilePreview,
    DuplicateFinder,
    FolderSize,
    FileLock,
    BatchRename,
    SearchReplace,
    MkMacro,
    ExplorerTabs,
    #[cfg(windows)]
    FileOperations,
    #[cfg(windows)]
    DownloadsTriage,
    #[cfg(windows)]
    Zip,
    Assets,
    Templates,
    Qr,
    Password,
    DateStudio,
    Diagram,
    Viewer,
    Convert,
    Resize,
    QuickNotes,
    TodoList,
    TodoQuickAdd,
    Calendar,
    CalendarChild,
    Pad,
    Reference,
    Snippets,
    SnippetPreview,
    StandaloneFill,
    Hotkeys,
    MarkdownStudio,
    ImageCompare,
    Recorder,
    HotFolder,
    Dependencies,
    Charts,
    Sensitivity,
}

// Repeats remain owned even if Jump moves focus or retires its host.
pub(super) fn transfer_held(child: &mut JumpModeController, root: &mut JumpModeController) {
    root.held_owned_vkeys.extend(child.held_owned_vkeys.drain());
}

// GPUI supplies contexts from the root to the focused control. A native
// submenu must retain its own keys even while its parent chooser is mounted.
fn innermost_popup(contexts: &[KeyContext]) -> Option<&[KeyContext]> {
    let popup = contexts.iter().rposition(|context| {
        context_stack_has_primary(std::slice::from_ref(context), "PopupMenu")
    })?;
    Some(&contexts[popup + 1..])
}

fn editor_popup_scope(contexts: &[KeyContext]) -> Option<EditorScope> {
    let inner = innermost_popup(contexts)?;
    let mut owners = [
        ("CalculationPadConfig", EditorScope::Pad),
        ("CalculationChartSelector", EditorScope::Charts),
        ("MarkdownStudioPopup", EditorScope::MarkdownStudio),
        ("DiagramStudioPopup", EditorScope::Diagram),
        ("BatchRenameRuleChooser", EditorScope::BatchRename),
        ("DateStudioUnitChooser", EditorScope::DateStudio),
        ("ConvertUnitChooser", EditorScope::Convert),
    ].into_iter().filter_map(|(name, owner)| {
        context_stack_has_primary(inner, name).then_some(owner)
    });
    let owner = owners.next()?;
    owners.next().is_none().then_some(owner)
}

fn binding_dialog_owns_popup(contexts: &[KeyContext]) -> bool {
    innermost_popup(contexts).is_none_or(|inner| {
        context_stack_has_primary(inner, "GestureBindingCategory")
    })
}

fn editor_scope(contexts: &[KeyContext]) -> Option<EditorScope> {
    let has = |name| context_stack_has_primary(contexts, name);
    // A child may share the Pad's window. Never fall through to the parent
    // or Dashboard when the focused child has no available Jump targets.
    if has("ConvertPanelResize") || has("PasswordGeneratorResize") || has("DateTimeStudioResize") {
        Some(EditorScope::Resize)
    } else if has("ConvertPanelPane") {
        Some(EditorScope::Convert)
    } else if has("DiagramViewerPane") {
        Some(EditorScope::Viewer)
    } else if has("DiagramStudioPane") {
        Some(EditorScope::Diagram)
    } else if has("DateTimeStudioPane") {
        Some(EditorScope::DateStudio)
    } else if has("PasswordGeneratorPane") {
        Some(EditorScope::Password)
    } else if has("QrGeneratorPane") {
        Some(EditorScope::Qr)
    } else if has("UnusedNoteAssetsPane") {
        Some(EditorScope::Assets)
    } else if has("NoteTemplatesPane") {
        Some(EditorScope::Templates)
    } else if has("MkMacroPane") {
        (!has("MkMacroStepSearch") && !has("MkMacroRecordingAnnotation")).then_some(EditorScope::MkMacro)
    } else if has("ExplorerTabsPane") {
        Some(EditorScope::ExplorerTabs)
    } else if has("FileOperationsCenterPane") || has("DownloadsTriagePane") {
        #[cfg(not(windows))]
        return None;
        #[cfg(windows)]
        Some(if has("FileOperationsCenterPane") { EditorScope::FileOperations } else { EditorScope::DownloadsTriage })
    } else if has("BatchRenamePane") {
        Some(EditorScope::BatchRename)
    } else if has("SearchReplacePane") {
        Some(EditorScope::SearchReplace)
    } else if has("ZipExtractorPane") {
        #[cfg(not(windows))]
        return None;
        #[cfg(windows)]
        Some(EditorScope::Zip)
    } else if has("FileLockPane") {
        Some(EditorScope::FileLock)
    } else if has("FolderSizePane") {
        Some(EditorScope::FolderSize)
    } else if has("DuplicateFinderPane") {
        Some(EditorScope::DuplicateFinder)
    } else if has("FileSearchPreviewPane") {
        Some(EditorScope::FilePreview)
    } else if has("FileSearchPane") {
        Some(EditorScope::FileSearch)
    } else if has("TodoQuickAddPane") {
        Some(EditorScope::TodoQuickAdd)
    } else if has("TodoListPane") {
        Some(EditorScope::TodoList)
    } else if has("CalendarChildPane") {
        Some(EditorScope::CalendarChild)
    } else if has("CalendarPane") {
        Some(EditorScope::Calendar)
    } else if has("CalculationReference") {
        Some(EditorScope::Reference)
    } else if has("SnippetFillWindow") {
        Some(EditorScope::StandaloneFill)
    } else if has("SnippetPreviewPrompt") {
        Some(EditorScope::SnippetPreview)
    } else if has("SnippetsWindow") {
        Some(EditorScope::Snippets)
    } else if has("HotkeyDirectoryPane") {
        Some(EditorScope::Hotkeys)
    } else if has("MarkdownStudioPane") {
        Some(EditorScope::MarkdownStudio)
    } else if has("ScreenRecorderSetupPane") {
        Some(EditorScope::Recorder)
    } else if has("ImageComparePane") {
        Some(EditorScope::ImageCompare)
    } else if has("HotFolderPane") {
        Some(EditorScope::HotFolder)
    } else if has("CalculationDependencies") {
        Some(EditorScope::Dependencies)
    } else if has("CalculationCharts") {
        Some(EditorScope::Charts)
    } else if has("CalculationSensitivity") {
        Some(EditorScope::Sensitivity)
    } else if has("CalculationPad") || has("CalculationPadWindow") {
        Some(EditorScope::Pad)
    } else if has("QuickNotesPane") || has("QuickNotesWindow") {
        Some(EditorScope::QuickNotes)
    } else {
        None
    }
}

fn hosted_jump_view<T: utility_host::HostedUtility>(
    root: &RootWindow,
    view: Option<Entity<T>>,
    contexts: &[KeyContext],
    receipt: PhysicalKeydown,
    window: &Window,
    cx: &App,
) -> Option<Entity<T>> {
    let view = view?;
    let state = view.read(cx);
    let popout = state.popout();
    if state.rehosting() || !state.mounted(window.window_handle().window_id(), popout) {
        return None;
    }
    // A docked viewer can belong to a detached Diagram Studio.
    let inside_studio = T::KIND == utility_mount::UtilityKind::DiagramViewer && !popout
        && root.diagram_studio_popup.as_ref().is_some_and(|popup| popup.window == window.window_handle());
    let host = if inside_studio { root.diagram_studio_popup.as_ref() } else { T::popup(root) };
    let detached = inside_studio || popout;
    ((detached || !root.root_menu_or_dialog_open(contexts))
        && exact_host(root, host, detached, receipt, window)).then_some(view)
}

pub(super) fn dispatch(
    root: &WeakEntity<RootWindow>,
    contexts: &[KeyContext],
    receipt: PhysicalKeydown,
    window: &mut Window,
    app: &mut App,
) -> bool {
    // Retired utility hosts can return held keys to the root after closing.
    // Consume repeats before routing to the newly focused surface.
    if root.update(app, |root, _| consume_owned_held(&mut root.search_jump_mode, receipt))
        .unwrap_or(false)
    {
        return true;
    }
    let dialog = context_stack_has_primary(contexts, "Dialog")
        || context_stack_has_primary(contexts, "AlertDialog");
    if context_stack_has_primary(contexts, "PasteParameterPrompt") {
        let mut editor = None;
        let handled = root.update(app, |root, cx| {
            if let Some(handled) = root.handle_named_prompt_jump(receipt, window, cx) {
                return handled;
            }
            if let Some(view) = root.paste_sequences.clone()
                && exact_host(root, root.paste_sequences_popup.as_ref(), view.read(cx).popout, receipt, window)
            {
                editor = Some(view);
            }
            false
        }).unwrap_or(false);
        return editor.map_or(handled, |view| {
            view.update(app, |view, cx| view.handle_prompt_jump(receipt, window, cx))
        });
    }
    let popup = context_stack_has_primary(contexts, "PopupMenu");
    if context_stack_has_primary(contexts, "GestureBindingDialog") {
        if !binding_dialog_owns_popup(contexts) || !dialog
            || context_stack_has_primary(contexts, "AlertDialog")
            || !window.is_window_active() || window.has_active_prompt()
        {
            return false;
        }
        let editor = root.upgrade().and_then(|root| {
            let state = root.read(app);
            if state.restart_admission.is_fenced() { return None; }
            state.gesture_editor.clone()
        });
        return editor.is_some_and(|editor| {
            gesture_editor::dispatch_binding_jump(&editor, receipt, window, app)
        });
    }
    if context_stack_has_primary(contexts, "MouseGestureSettings") {
        return gesture_settings::dispatch_settings_jump(root, contexts, receipt, window, app);
    }
    if context_stack_has_primary(contexts, "MouseSettingsPane") {
        let Some(root) = root.upgrade() else { return false; };
        let state = root.read(app);
        let Some(view) = state.mouse_settings.view.clone() else { return false; };
        let allowed = !dialog && !popup && !state.restart_admission.is_fenced()
            && !context_stack_has_primary(contexts, "MouseSettingsResize")
            && window.is_window_active() && !window.has_active_prompt()
            && hosted_jump_view(state, Some(view.clone()), contexts, receipt, window, app).is_some();
        return view.update(app, |view, cx| {
            view.handle_mouse_settings_jump(receipt, allowed, window, cx)
        });
    }
    if context_stack_has_primary(contexts, "MouseGesturesPane")
        || context_stack_has_primary(contexts, "MouseGesturesWindow")
    {
        if dialog || popup || !window.is_window_active() || window.has_active_prompt() {
            return false;
        }
        let editor = root.upgrade().and_then(|root| {
            let state = root.read(app);
            if state.restart_admission.is_fenced() { return None; }
            hosted_jump_view(state, state.gesture_editor.clone(), contexts, receipt, window, app)
        });
        return editor.is_some_and(|editor| {
            gesture_editor::dispatch_editor_jump(&editor, receipt, window, app)
        });
    }
    if context_stack_has_primary(contexts, "DataHealthPane") {
        if dialog || popup || context_stack_has_primary(contexts, "DataHealthResize") {
            return false;
        }
        return root.update(app, |root, cx| {
            exact_host(root, None, false, receipt, window)
                && !root.root_menu_or_dialog_open(contexts)
                && root.handle_data_health_jump(receipt, window, cx)
        }).unwrap_or(false);
    }
    if context_stack_has_primary(contexts, "NotificationInboxPane") {
        return root.update(app, |root, cx| {
            let Some(view) = root.notification_inbox_view.clone() else { return false; };
            let popout = utility_host::HostedUtility::popout(view.read(cx));
            let allowed = !dialog && !popup
                && exact_host(root, root.notification_inbox_popup.as_ref(), popout, receipt, window)
                && (popout || !root.root_menu_or_dialog_open(contexts));
            view.update(cx, |view, cx| view.handle_inbox_jump(root, allowed, receipt, window, cx))
        }).unwrap_or(false);
    }
    if context_stack_has_primary(contexts, "PluginEditorPane") {
        return root.update(app, |root, cx| {
            let Some(view) = root.plugin_editor.clone() else { return false; };
            let popout = view.read(cx).popout();
            let allowed = !dialog && !popup
                && exact_host(root, root.plugin_editor_popup.as_ref(), popout, receipt, window)
                && (popout || !root.root_menu_or_dialog_open(contexts));
            view.update(cx, |view, cx| view.handle_plugin_jump(root, allowed, receipt, window, cx))
        }).unwrap_or(false);
    }
    if context_stack_has_primary(contexts, "SettingsEditor") {
        return root.update(app, |root, cx| {
            let Some(shell) = root.settings_editor.shell_receipt() else { return false; };
            if shell.window != window.window_handle().window_id()
                || shell.native.identity.hwnd != receipt.hwnd
            {
                return false;
            }
            let attached = shell.presentation == settings_editor::SettingsPresentation::Attached;
            if dialog || popup || window.has_active_prompt() || window.has_active_dialog(cx)
                || !window.is_window_active()
                || root.restart_admission.is_fenced()
                || root.settings_host.transition_pending() || root.settings_host.recovery_pending()
                || !root.settings_owner_focus_handle.contains_focused(window, cx)
                || (attached && (root.settings_editor.attached_collapsed()
                    || root.floating_workspace.active_capture().is_some()
                    || root.root_menu_or_dialog_open(contexts)))
                || !root.settings_interaction_current(window, cx)
            {
                if root.retire_settings_jump() {
                    cx.notify();
                    window.refresh();
                }
                return false;
            }
            if attached && root.retire_dashboard_pinned_jump() {
                cx.notify();
            }
            root.handle_settings_jump(receipt, window, cx)
        }).unwrap_or(false);
    }
    if popup && !dialog && context_stack_has_primary(contexts, "DashboardTodoFilter") {
        return root.update(app, |root, cx| {
            exact_host(root, None, false, receipt, window)
                && root.handle_todo_filter_key(receipt, window, cx)
        }).unwrap_or(false);
    }
    let timer_sound = popup && context_stack_has_primary(contexts, "TimerSoundChooser");
    let slot_chooser = popup && context_stack_has_primary(contexts, "DashboardSlotChooser");
    let pinned_chooser = popup && context_stack_has_primary(contexts, "DashboardPinnedChooser");
    let todo_chooser = popup && context_stack_has_primary(contexts, "DashboardTodoChooser");
    let mode_chooser = popup && context_stack_has_primary(contexts, "DashboardModeChooser");
    let results_chooser = popup && context_stack_has_primary(contexts, "DashboardResultsChooser");
    let note_close = context_stack_has_primary(contexts, "NoteCloseDecision");
    let note_pane = context_stack_has_primary(contexts, "NoteEditorPane");
    let json = context_stack_has_primary(contexts, "JsonUtilityWindow");
    let xml = context_stack_has_primary(contexts, "XmlUtilityWindow");
    let regex = context_stack_has_primary(contexts, "RegexUtilityWindow");
    let paste = context_stack_has_primary(contexts, "PasteSequencesPane");
    let clipboard = context_stack_has_primary(contexts, "ClipboardHistoryWindow");
    let table = context_stack_has_primary(contexts, "TableUtilityPane");
    let image = context_stack_has_primary(contexts, "NoteImageViewer");
    let timer = context_stack_has_primary(contexts, "TimerWindow");
    let dashboard = context_stack_has_primary(contexts, "DashboardEditorWindow");
    let dashboard_review = context_stack_has_primary(contexts, "DashboardWidgetReset")
        || context_stack_has_primary(contexts, "DashboardSlotRemove");
    let editor_popup = if popup && !dialog { editor_popup_scope(contexts) } else { None };
    let editor = editor_popup.or_else(|| editor_scope(contexts));
    if editor.is_none() && !dialog && !popup && !note_close && !note_pane && !json && !xml && !regex && !paste && !clipboard && !table && !image && !timer && !dashboard && !dashboard_review {
        return root.update(app, |root, cx| root.handle_dashboard_pinned_jump(receipt, window, cx))
            .unwrap_or(false);
    }
    let mut note = None;
    let mut timer_view = None;
    let mut dashboard_editor = None;
    let mut paste_view = None;
    let mut clipboard_view = None;
    let mut table_view = None;
    let mut quick_notes = None;
    let mut file_search = None;
    let mut file_preview = None;
    let mut duplicates = None;
    let mut folder_size = None;
    let mut file_lock = None;
    let mut batch_rename = None;
    let mut search_replace = None;
    let mut mkmacro = None;
    let mut explorer_tabs = None;
    #[cfg(windows)]
    let mut file_operations = None;
    #[cfg(windows)]
    let mut downloads_triage = None;
    #[cfg(windows)]
    let mut zip = None;
    let mut assets = None;
    let mut templates = None;
    let mut qr = None;
    let mut password = None;
    let mut date_studio = None;
    let mut diagram = None;
    let mut viewer = None;
    let mut convert = None;
    let mut calendar = None;
    let mut pad = None;
    let mut reference = None;
    let mut snippets = None;
    let mut snippet_preview = None;
    let mut hotkey_directory = None;
    let mut markdown = None;
    let mut image_compare = None;
    let mut recorder = None;
    let mut hotfolder = None;
    let mut dependencies = None;
    let mut charts = None;
    let mut sensitivity = None;
    let handled = root.update(app, |root, cx| {
        if root.root_window.is_some_and(|owner| owner.window_id() == window.window_handle().window_id())
            && root.retire_dashboard_pinned_jump()
        {
            cx.notify();
        }
        // The custom Dashboard reviews disable Kit's default dialog key map.
        // Capture its exact editor before the generic XML review route.
        if dashboard_review {
            if !popup && !context_stack_has_primary(contexts, "AlertDialog")
                && let Some(view) = &root.dashboard_editor
                && exact_host(root, root.dashboard_editor_popup.as_ref(), view.read(cx).popout, receipt, window)
            {
                dashboard_editor = Some(view.clone());
            }
            return false;
        }
        if dialog {
            let Some(view) = root.xml_view.clone() else {
                return false;
            };
            let state = view.read(cx);
            if !state.save_review_pending()
                || !window.is_window_active()
                || !exact_host(root, root.xml_popup.as_ref(), state.popout, receipt, window)
            {
                return false;
            }
            return view.update(cx, |view, cx| view.handle_review_jump(receipt, window, cx));
        }
        if let Some(owner @ (EditorScope::MarkdownStudio | EditorScope::Diagram
            | EditorScope::BatchRename | EditorScope::DateStudio | EditorScope::Convert)) = editor_popup
        {
            if !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
                || root.restart_admission.is_fenced() || root.floating_workspace.active_capture().is_some()
            {
                return false;
            }
            match owner {
                EditorScope::BatchRename => batch_rename = hosted_jump_view(root, root.batch_rename_view.clone(), contexts, receipt, window, cx),
                EditorScope::MarkdownStudio => markdown = hosted_jump_view(root, root.markdown_studio.clone(), contexts, receipt, window, cx),
                EditorScope::Diagram => diagram = hosted_jump_view(root, root.diagram_studio.clone(), contexts, receipt, window, cx),
                EditorScope::DateStudio => date_studio = hosted_jump_view(root, root.date_time_studio.view.clone(), contexts, receipt, window, cx),
                EditorScope::Convert => {
                    if !root.root_menu_or_dialog_open(contexts) && exact_host(root, None, false, receipt, window) {
                        convert = root.convert_panel.clone();
                    }
                }
                _ => return false,
            }
            return false;
        }
        if popup && editor_popup.is_none() && !timer_sound && !slot_chooser && !pinned_chooser && !todo_chooser
            && !mode_chooser && !results_chooser
        {
            note = root.note_editors.focused_image_menu(window, cx)
                .or_else(|| root.note_editors.focused_markdown_menu(window, cx));
            if note.is_none() {
                // Popup layers may sit outside the pane's context stack. The
                // retained menu checks its own focus and host before routing.
                quick_notes = root.quick_notes_view.clone();
            }
            return false;
        }
        if note_close || note_pane {
            note = root.note_editors.focused_editor(window, cx);
            return false;
        }
        if image {
            return root.handle_note_image_jump(receipt, window, cx);
        }
        if let Some(scope @ (EditorScope::TodoList | EditorScope::TodoQuickAdd)) = editor {
            return !popup && root.handle_todo_jump(scope == EditorScope::TodoList, receipt, window, cx);
        }
        if dashboard || slot_chooser || pinned_chooser || todo_chooser || mode_chooser || results_chooser {
            if let Some(view) = &root.dashboard_editor
                && exact_host(root, root.dashboard_editor_popup.as_ref(), view.read(cx).popout, receipt, window)
            {
                dashboard_editor = Some(view.clone());
            }
            return false;
        }
        if timer || timer_sound {
            if let Some(view) = &root.timer_view
                && exact_host(root, root.timer_popup.as_ref(), view.read(cx).host_popout, receipt, window)
            {
                timer_view = Some(view.clone());
            }
            return false;
        }
        if let Some(scope) = editor {
            match scope {
                EditorScope::FileSearch => {
                    file_search = hosted_jump_view(root, root.file_search.clone(), contexts, receipt, window, cx);
                }
                EditorScope::FilePreview => {
                    file_preview = root.file_search.as_ref().and_then(|search| search.read(cx).preview_entity(cx));
                }
                EditorScope::DuplicateFinder => {
                    duplicates = hosted_jump_view(root, root.duplicate_finder_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::FolderSize => {
                    folder_size = hosted_jump_view(root, root.folder_size_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::FileLock => {
                    file_lock = hosted_jump_view(root, root.file_lock_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::BatchRename => {
                    batch_rename = hosted_jump_view(root, root.batch_rename_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::SearchReplace => {
                    search_replace = hosted_jump_view(root, root.search_replace_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::MkMacro => {
                    mkmacro = hosted_jump_view(root, root.mkmacro.clone(), contexts, receipt, window, cx);
                }
                EditorScope::ExplorerTabs => {
                    if let Some(view) = root.explorer_tabs_view.clone() {
                        let state = view.read(cx);
                        if exact_host(root, root.explorer_tabs_host.popup.as_ref(), state.popout, receipt, window)
                            && (state.popout || !root.root_menu_or_dialog_open(contexts))
                        {
                            explorer_tabs = Some(view);
                        }
                    }
                }
                #[cfg(windows)]
                EditorScope::FileOperations => {
                    file_operations = hosted_jump_view(root, root.file_operations_center_view.clone(), contexts, receipt, window, cx);
                }
                #[cfg(windows)]
                EditorScope::DownloadsTriage => {
                    downloads_triage = hosted_jump_view(root, root.downloads_triage.clone(), contexts, receipt, window, cx);
                }
                #[cfg(windows)]
                EditorScope::Zip => {
                    zip = hosted_jump_view(root, root.zip_extractor_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::Assets => {
                    assets = hosted_jump_view(root, root.unused_note_assets.clone(), contexts, receipt, window, cx);
                }
                EditorScope::Templates => {
                    templates = hosted_jump_view(root, root.note_templates.clone(), contexts, receipt, window, cx);
                }
                EditorScope::Qr => {
                    qr = hosted_jump_view(root, root.qr_generator_view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::Password => {
                    password = hosted_jump_view(root, root.password_generator.view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::DateStudio => {
                    date_studio = hosted_jump_view(root, root.date_time_studio.view.clone(), contexts, receipt, window, cx);
                }
                EditorScope::Diagram => {
                    diagram = hosted_jump_view(root, root.diagram_studio.clone(), contexts, receipt, window, cx);
                }
                EditorScope::Viewer => {
                    viewer = hosted_jump_view(root, root.diagram_viewer(cx), contexts, receipt, window, cx);
                }
                EditorScope::Convert => {
                    if !root.root_menu_or_dialog_open(contexts) && exact_host(root, None, false, receipt, window) {
                        convert = root.convert_panel.clone();
                    }
                }
                EditorScope::Resize => {}
                EditorScope::Reference => reference = root.reference_view(cx),
                EditorScope::Pad => pad = root.calculation_pad_view.clone(),
                EditorScope::QuickNotes => quick_notes = root.quick_notes_view.clone(),
                EditorScope::Calendar | EditorScope::CalendarChild => calendar = root.calendar_view.clone(),
                EditorScope::StandaloneFill => {}
                EditorScope::Snippets | EditorScope::SnippetPreview => {
                    if let Some(view) = &root.snippets_view {
                        let state = view.read(cx);
                        if !state.rehosting
                            && state.is_mounted_in(window.window_handle().window_id(), state.popout)
                            && (state.popout || !root.root_menu_or_dialog_open(contexts))
                            && exact_host(root, root.snippets_popup.as_ref(), state.popout, receipt, window)
                        {
                            if scope == EditorScope::SnippetPreview {
                                snippet_preview = state.preview_jump_child(window);
                            } else {
                                snippets = Some(view.clone());
                            }
                        }
                    }
                }
                EditorScope::Hotkeys => hotkey_directory = hosted_jump_view(root, root.hotkey_directory.clone(), contexts, receipt, window, cx),
                EditorScope::MarkdownStudio => markdown = hosted_jump_view(root, root.markdown_studio.clone(), contexts, receipt, window, cx),
                EditorScope::ImageCompare => image_compare = hosted_jump_view(root, root.image_compare.view.clone(), contexts, receipt, window, cx),
                EditorScope::Recorder => {
                    recorder = hosted_jump_view(root, root.screen_recorder.view.clone(), contexts, receipt, window, cx)
                        .filter(|view| !view.read(cx).resize_focus.is_focused(window));
                }
                EditorScope::HotFolder => {
                    if !root.root_menu_or_dialog_open(contexts) && exact_host(root, None, false, receipt, window) {
                        hotfolder = root.hotfolder_view.clone();
                    }
                }
                EditorScope::Dependencies => dependencies = root.dependency_explorer.clone(),
                EditorScope::Charts => charts = root.charts.clone(),
                EditorScope::Sensitivity => sensitivity = root.sensitivity_explorer.clone(),
                EditorScope::TodoList | EditorScope::TodoQuickAdd => {}
            }
            return false;
        }
        if json {
            let Some(view) = root.json_view.clone() else {
                return false;
            };
            let state = view.read(cx);
            if state.resize_focused(window)
                && !grip_jump_current(&root.floating_workspace, json_utility::KEY, state.floating_mount())
            {
                return false;
            }
            if !exact_host(
                root,
                root.json_popup.as_ref(),
                state.popout,
                receipt,
                window,
            ) {
                return false;
            }
            return view.update(cx, |view, cx| view.handle_json_jump(receipt, window, cx));
        }
        if regex {
            let Some(view) = root.regex_view.clone() else {
                return false;
            };
            let state = view.read(cx);
            if !exact_host(
                root,
                root.regex_popup.as_ref(),
                state.popout,
                receipt,
                window,
            ) {
                return false;
            }
            return view.update(cx, |view, cx| view.handle_regex_jump(receipt, window, cx));
        }
        if paste {
            let Some(view) = root.paste_sequences.clone() else { return false; };
            let state = view.read(cx);
            if exact_host(root, root.paste_sequences_popup.as_ref(), state.popout, receipt, window) {
                paste_view = Some(view.clone());
            }
            return false;
        }
        if clipboard {
            if let Some(view) = &root.clipboard_history {
                let state = view.read(cx);
                if state.is_mounted_in(window.window_handle().window_id(), state.popout)
                    && exact_host(root, root.clipboard_popup.as_ref(), state.popout, receipt, window)
                {
                    clipboard_view = Some(view.clone());
                }
            }
            return false;
        }
        if table {
            if let Some(view) = &root.table_utility_view
                && root.floating_workspace_host_is_current()
                && view.read(cx).mount().is_some_and(|mount| root.floating_workspace_mount_is_current(table_utility::FLOATING_KEY, mount, cx))
                && exact_host(root, None, false, receipt, window)
            {
                table_view = Some(view.clone());
            }
            return false;
        }
        if xml {
            let Some(view) = root.xml_view.clone() else {
                return false;
            };
            let state = view.read(cx);
            if state.resize_focused(window)
                && !grip_jump_current(&root.floating_workspace, xml_utility::KEY, state.floating_mount())
            {
                return false;
            }
            if !exact_host(root, root.xml_popup.as_ref(), state.popout, receipt, window) {
                return false;
            }
            return view.update(cx, |view, cx| view.handle_xml_jump(receipt, window, cx));
        }
        false
    })
    .unwrap_or(false);
    // These editors revalidate the root owner outside its update.
    if let Some(view) = file_preview {
        return view.update(app, |view, cx| view.handle_file_preview_jump(receipt, window, cx));
    }
    if let Some(view) = file_search {
        return view.update(app, |view, cx| view.handle_file_search_jump(receipt, window, cx));
    }
    if let Some(view) = duplicates {
        return view.update(app, |view, cx| view.handle_duplicate_jump(receipt, window, cx));
    }
    if let Some(view) = folder_size {
        return view.update(app, |view, cx| view.handle_folder_size_jump(receipt, window, cx));
    }
    if let Some(view) = file_lock {
        return view.update(app, |view, cx| view.handle_file_lock_jump(receipt, window, cx));
    }
    if let Some(view) = batch_rename {
        if editor_popup == Some(EditorScope::BatchRename) {
            return view.update(app, |view, cx| view.handle_batch_rename_rule_chooser_key(receipt, window, cx));
        }
        return view.update(app, |view, cx| view.handle_batch_rename_jump(receipt, window, cx));
    }
    if let Some(view) = search_replace {
        return view.update(app, |view, cx| view.handle_search_replace_jump(receipt, window, cx));
    }
    if let Some(view) = mkmacro {
        return view.update(app, |view, cx| view.handle_mkmacro_jump(receipt, window, cx));
    }
    if let Some(view) = explorer_tabs {
        return view.update(app, |view, cx| view.handle_explorer_tabs_jump(receipt, window, cx));
    }
    #[cfg(windows)]
    if let Some(view) = file_operations {
        return view.update(app, |view, cx| view.handle_file_operations_jump(receipt, window, cx));
    }
    #[cfg(windows)]
    if let Some(view) = downloads_triage {
        return view.update(app, |view, cx| view.handle_downloads_triage_jump(receipt, window, cx));
    }
    #[cfg(windows)]
    if let Some(view) = zip {
        return view.update(app, |view, cx| view.handle_zip_jump(receipt, window, cx));
    }
    if let Some(view) = assets {
        return view.update(app, |view, cx| view.handle_unused_assets_jump(receipt, window, cx));
    }
    if let Some(view) = templates {
        return view.update(app, |view, cx| view.handle_templates_jump(receipt, window, cx));
    }
    if let Some(view) = qr {
        return view.update(app, |view, cx| view.handle_qr_jump(receipt, window, cx));
    }
    if let Some(view) = password {
        return view.update(app, |view, cx| view.handle_password_jump(receipt, window, cx));
    }
    if let Some(view) = date_studio {
        if editor_popup == Some(EditorScope::DateStudio) {
            return view.update(app, |view, cx| view.handle_date_studio_unit_key(receipt, window, cx));
        }
        return view.update(app, |view, cx| view.handle_date_studio_jump(receipt, window, cx));
    }
    if let Some(view) = diagram {
        if editor_popup == Some(EditorScope::Diagram) {
            return view.update(app, |view, cx| view.handle_popup_jump(receipt, window, cx));
        }
        return view.update(app, |view, cx| view.handle_diagram_jump(receipt, window, cx));
    }
    if let Some(view) = viewer {
        return view.update(app, |view, cx| view.handle_viewer_jump(receipt, window, cx));
    }
    if let Some(view) = convert {
        if editor_popup == Some(EditorScope::Convert) {
            return view.update(app, |view, cx| view.handle_convert_chooser_key(receipt, window, cx));
        }
        return view.update(app, |view, cx| view.handle_convert_jump(receipt, window, cx));
    }
    if let Some(view) = calendar {
        return view.update(app, |view, cx| {
            if editor == Some(EditorScope::CalendarChild) {
                view.handle_calendar_child_jump(receipt, window, cx)
            } else {
                view.handle_calendar_jump(receipt, window, cx)
            }
        });
    }
    if let Some(view) = snippet_preview {
        return view.update(app, |view, cx| view.handle_preview_jump(receipt, window, cx));
    }
    if let Some(view) = snippets {
        return view.update(app, |view, cx| view.handle_snippets_jump(receipt, window, cx));
    }
    if let Some(view) = hotkey_directory {
        return view.update(app, |view, cx| view.handle_hotkey_directory_jump(receipt, window, cx));
    }
    if let Some(view) = markdown {
        if editor_popup == Some(EditorScope::MarkdownStudio) {
            return view.update(app, |view, cx| view.handle_popup_jump(receipt, window, cx));
        }
        return view.update(app, |view, cx| view.handle_markdown_jump(receipt, window, cx));
    }
    if let Some(view) = recorder {
        return view.update(app, |view, cx| view.handle_recorder_jump(receipt, window, cx));
    }
    if let Some(view) = image_compare {
        return view.update(app, |view, cx| view.handle_image_compare_jump(receipt, window, cx));
    }
    if let Some(view) = hotfolder {
        return view.update(app, |view, cx| view.handle_hotfolder_jump(receipt, window, cx));
    }
    if let Some(view) = dependencies {
        return view.update(app, |view, cx| view.handle_dependencies_jump(receipt, window, cx));
    }
    if let Some(view) = charts {
        return view.update(app, |view, cx| view.handle_charts_jump(receipt, window, cx));
    }
    if let Some(view) = sensitivity {
        return view.update(app, |view, cx| view.handle_sensitivity_jump(receipt, window, cx));
    }
    if let Some(view) = reference {
        return view.update(app, |view, cx| view.handle_reference_jump(receipt, window, cx));
    }
    if let Some(view) = pad {
        return view.update(app, |view, cx| view.handle_pad_jump(receipt, window, cx));
    }
    if let Some(view) = quick_notes {
        return view.update(app, |view, cx| view.handle_quick_notes_jump(receipt, window, cx));
    }
    if let Some(view) = paste_view {
        return view.update(app, |view, cx| view.handle_paste_jump(receipt, window, cx));
    }
    if let Some(view) = clipboard_view {
        return view.update(app, |view, cx| view.handle_clipboard_jump(receipt, window, cx));
    }
    if let Some(view) = table_view {
        return view.update(app, |view, cx| view.handle_table_jump(receipt, window, cx));
    }
    if let Some(view) = dashboard_editor {
        return view.update(app, |view, cx| {
            if dashboard_review {
                view.handle_review_jump(receipt, window, cx)
            } else if results_chooser {
                view.handle_results_chooser_key(receipt, window, cx)
            } else if mode_chooser {
                view.handle_mode_chooser_key(receipt, window, cx)
            } else if todo_chooser {
                view.handle_todo_chooser_key(receipt, window, cx)
            } else if pinned_chooser {
                view.handle_pinned_chooser_key(receipt, window, cx)
            } else if slot_chooser {
                view.handle_slot_chooser_key(receipt, window, cx)
            } else {
                view.handle_toolbar_jump(receipt, window, cx)
            }
        });
    }
    if let Some(view) = timer_view {
        return view.update(app, |view, cx| {
            if timer_sound {
                view.handle_sound_jump(receipt, window, cx)
            } else {
                view.handle_timer_jump(receipt, window, cx)
            }
        });
    }
    handled || note.is_some_and(|editor| {
        editor.update(app, |view, cx| {
            if popup {
                view.handle_image_menu_jump(receipt, window, cx)
                    || view.handle_markdown_menu_jump(receipt, window, cx)
            } else if note_close {
                view.handle_close_decision_jump(receipt, window, cx)
            } else {
                view.handle_details_jump(receipt, window, cx)
            }
        })
    })
}
pub(super) fn consume_owned_held(
    controller: &mut JumpModeController,
    receipt: PhysicalKeydown,
) -> bool {
    if !controller.owns_key(receipt.virtual_key) {
        return false;
    }
    if receipt.held {
        return true;
    }
    controller.release_fresh_key(receipt);
    false
}
fn ownership_allows(host: bool, visible: bool, active: bool, hwnd: bool, foreground: bool) -> bool {
    host && visible && active && hwnd && foreground
}
pub(super) fn host_matches(
    native: Option<NativeWindow>,
    host_matches: bool,
    visible: bool,
    active: bool,
    receipt: PhysicalKeydown,
) -> bool {
    native
        .filter(|native| native_window_is_valid(*native))
        .is_some_and(|native| {
            ownership_allows(
                host_matches,
                visible,
                active,
                receipt.hwnd == native.identity.hwnd,
                current_foreground_identity() == Some(native.identity),
            )
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn binding_category_never_claims_a_nested_popup() {
        use super::{binding_dialog_owns_popup, KeyContext};
        let owns = |names: &[&str]| {
            let stack: Vec<_> = names.iter().map(|name| KeyContext::parse(name).unwrap()).collect();
            binding_dialog_owns_popup(&stack)
        };
        assert!(owns(&["Dialog", "GestureBindingDialog", "Input"]));
        assert!(owns(&["PopupMenu", "GestureBindingCategory", "Button"]));
        assert!(!owns(&["PopupMenu", "GestureBindingCategory", "PopupMenu", "Button"]));
        assert!(!owns(&["GestureBindingCategory", "PopupMenu", "Input"]));
    }

    #[test]
    fn editor_popup_jump_stays_with_the_innermost_menu() {
        use super::{editor_popup_scope, EditorScope, KeyContext};
        let route = |names: &[&str]| {
            let contexts: Vec<_> = names.iter().map(|name| KeyContext::parse(name).unwrap()).collect();
            editor_popup_scope(&contexts)
        };
        for (name, scope) in [
            ("CalculationPadConfig", EditorScope::Pad),
            ("CalculationChartSelector", EditorScope::Charts),
            ("MarkdownStudioPopup", EditorScope::MarkdownStudio),
            ("DiagramStudioPopup", EditorScope::Diagram),
            ("BatchRenameRuleChooser", EditorScope::BatchRename),
            ("DateStudioUnitChooser", EditorScope::DateStudio),
            ("ConvertUnitChooser", EditorScope::Convert),
        ] {
            assert_eq!(route(&["CalculationPad", "PopupMenu", name, "Button"]), Some(scope));
            assert_eq!(route(&["PopupMenu", name, "PopupMenu", "Button"]), None);
            assert_eq!(route(&[name]), None);
        }
        assert_eq!(route(&["PopupMenu", "CalculationPadConfig", "CalculationChartSelector"]), None);
        assert_eq!(route(&["PopupMenu", "MarkdownStudioPopup", "DiagramStudioPopup"]), None);
        assert_eq!(route(&["PopupMenu", "DateStudioUnitChooser", "ConvertUnitChooser"]), None);
        assert_eq!(route(&["PopupMenu", "MarkdownStudioPopup", "PopupMenu", "DiagramStudioPopup"]), Some(EditorScope::Diagram));
    }

    #[test]
    fn editor_scope_keeps_pad_children_separate_and_routes_both_hosts() {
        use super::{editor_scope, EditorScope::*, KeyContext};
        let route = |names: &[&str]| {
            let contexts: Vec<_> = names.iter().map(|name| KeyContext::parse(name).unwrap()).collect();
            editor_scope(&contexts)
        };
        assert_eq!(route(&["RootWindow", "LauncherSearch"]), None);
        assert_eq!(route(&["RootWindow", "ConvertPanelPane"]), Some(Convert));
        assert_eq!(route(&["DiagramStudioPane", "DiagramViewerPane"]), Some(Viewer));
        assert_eq!(route(&["FileSearchPane", "FileSearchPreviewPane"]), Some(FilePreview));
        assert_eq!(route(&["QuickNotesPane", "NoteTemplatesPane"]), Some(Templates));
        assert_eq!(route(&["PasswordGeneratorPane", "PasswordGeneratorResize"]), Some(Resize));
        assert_eq!(route(&["DateTimeStudioPane", "DateTimeStudioResize"]), Some(Resize));
        assert_eq!(route(&["ConvertPanelPane", "ConvertPanelResize"]), Some(Resize));
        #[cfg(windows)]
        assert_eq!(route(&["ZipExtractorPane", "Input"]), Some(Zip));
        #[cfg(windows)]
        assert_eq!(route(&["DownloadsTriagePane", "Input"]), Some(DownloadsTriage));
        #[cfg(windows)]
        assert_eq!(route(&["FileOperationsCenterPane", "Input"]), Some(FileOperations));
        assert_eq!(route(&["MkMacroPane", "MkMacroStepSearch"]), None);
        assert_eq!(route(&["MkMacroPane", "MkMacroRecordingAnnotation"]), None);
        for (pane, expected) in [
            ("FileSearchPane", FileSearch), ("FileSearchPreviewPane", FilePreview), ("DuplicateFinderPane", DuplicateFinder),
            ("FolderSizePane", FolderSize), ("FileLockPane", FileLock),
            ("BatchRenamePane", BatchRename), ("SearchReplacePane", SearchReplace),
            ("MkMacroPane", MkMacro), ("ExplorerTabsPane", ExplorerTabs),
            ("UnusedNoteAssetsPane", Assets), ("NoteTemplatesPane", Templates), ("QrGeneratorPane", Qr),
            ("PasswordGeneratorPane", Password), ("DateTimeStudioPane", DateStudio),
            ("DiagramStudioPane", Diagram), ("DiagramViewerPane", Viewer),
        ] {
            assert_eq!(route(&[pane, "Input"]), Some(expected));
            assert_eq!(route(&["RootWindow", pane]), Some(expected));
        }
        assert_eq!(route(&["RootWindow", "QuickNotesPane"]), Some(QuickNotes));
        assert_eq!(route(&["QuickNotesWindow"]), Some(QuickNotes));
        assert_eq!(route(&["RootWindow", "TodoListPane", "Input"]), Some(TodoList));
        assert_eq!(route(&["RootWindow", "TodoQuickAddPane", "Input"]), Some(TodoQuickAdd));
        assert_eq!(route(&["RootWindow", "CalendarPane"]), Some(Calendar));
        assert_eq!(route(&["CalendarPane", "CalendarChildPane"]), Some(CalendarChild));
        assert_eq!(route(&["CalendarChildPane"]), Some(CalendarChild));
        assert_eq!(route(&["CalculationPadWindow", "CalculationPad"]), Some(Pad));
        assert_eq!(route(&["CalculationPad", "CalculationReference"]), Some(Reference));
        assert_eq!(route(&["CalculationReference"]), Some(Reference));
        assert_eq!(route(&["SnippetsWindow", "Input"]), Some(Snippets));
        assert_eq!(route(&["SnippetsWindow", "SnippetPreviewPrompt", "Input"]), Some(SnippetPreview));
        assert_eq!(route(&["SnippetFillWindow", "Input"]), Some(StandaloneFill));
        assert_eq!(route(&["HotkeyDirectoryPane"]), Some(Hotkeys));
        assert_eq!(route(&["MarkdownStudioPane", "Input"]), Some(MarkdownStudio));
        assert_eq!(route(&["ImageComparePane"]), Some(ImageCompare));
        assert_eq!(route(&["ScreenRecorderSetupPane", "Input"]), Some(Recorder));
        assert_eq!(route(&["HotFolderPane"]), Some(HotFolder));
        assert_eq!(route(&["CalculationPadWindow", "CalculationDependencies"]), Some(Dependencies));
        assert_eq!(route(&["CalculationPadWindow", "CalculationCharts"]), Some(Charts));
        assert_eq!(route(&["CalculationPadWindow", "CalculationSensitivity"]), Some(Sensitivity));
    }

    #[test]
    fn attached_utility_grip_jump_requires_released_capture_and_exact_live_mount() {
        use super::{floating_workspace::{FloatingWorkspace, MountIdentity, PointerKind},
            grip_jump_current, json_utility, xml_utility, AppliedWindowSize, PreferredWindowSize};
        for (key, foreign) in [(json_utility::KEY, xml_utility::KEY), (xml_utility::KEY, json_utility::KEY)] {
            let mut workspace = FloatingWorkspace::default();
            let mount = MountIdentity { session_epoch: 1, generation: 2 };
            let available = AppliedWindowSize { width: 1024., height: 768. };
            workspace.set_client_viewport(available);
            workspace.mount(key, mount);
            let fitted = workspace.fitted_rect(key, PreferredWindowSize { width: 642., height: 480. }, available).unwrap();
            let capture = workspace.reserve_capture(key, mount, PointerKind::Resize).unwrap();
            assert!(workspace.begin_capture(capture, 642., 480., fitted));
            assert!(!grip_jump_current(&workspace, key, Some(mount)));
            assert!(workspace.finish_capture(capture));
            assert!(grip_jump_current(&workspace, key, Some(mount)));
            assert!(!grip_jump_current(&workspace, foreign, Some(mount)));
            assert!(!grip_jump_current(&workspace, key, None));
            workspace.mount(key, MountIdentity { generation: 3, ..mount });
            assert!(!grip_jump_current(&workspace, key, Some(mount)));
        }
    }
    #[test]
    fn reserved_hint_symbols_cover_expansion_boundaries_and_short_alphabets() {
        use super::reserved_symbols;
        assert_eq!(reserved_symbols(26, 25, 26), 1);
        assert_eq!(reserved_symbols(35, 24, 26), 1);
        assert_eq!(reserved_symbols(35, 25, 26), 2);
        assert_eq!(reserved_symbols(35, u64::MAX, 26), 2);
        assert_eq!(reserved_symbols(35, 28, 2), 5);
        assert_eq!(reserved_symbols(35, 29, 2), 6);
        assert_eq!(reserved_symbols(64, 63, 8), 2);
        assert_eq!(reserved_symbols(65, 63, 8), 3);
    }
    use super::{consume_owned_held, ownership_allows};
    use crate::gpui_frontend::{JumpModeController, Modifiers, PhysicalKeydown};
    use multi_launcher::settings::{HintAlphabet, JumpModeChord};
    #[test]
    fn modal_latch_consumes_only_owned_held_and_releases_on_fresh() {
        let mut controller =
            JumpModeController::new(true, JumpModeChord::default(), HintAlphabet::default());
        controller.held_owned_vkeys.insert(0x1b);
        let held = PhysicalKeydown {
            hwnd: 1,
            virtual_key: 0x1b,
            scan_code: 0,
            extended: false,
            modifiers: Modifiers::default(),
            held: true,
        };
        assert!(consume_owned_held(&mut controller, held));
        assert!(!consume_owned_held(
            &mut controller,
            PhysicalKeydown {
                held: false,
                ..held
            }
        ));
        assert!(!consume_owned_held(&mut controller, held));
    }
    #[test]
    fn scoped_native_dispatch_requires_exact_active_foreground_owner() {
        assert!(ownership_allows(true, true, true, true, true));
        for denied in [
            (false, true, true, true, true),
            (true, false, true, true, true),
            (true, true, false, true, true),
            (true, true, true, false, true),
            (true, true, true, true, false),
        ] {
            assert!(!ownership_allows(
                denied.0, denied.1, denied.2, denied.3, denied.4
            ));
        }
    }
}
