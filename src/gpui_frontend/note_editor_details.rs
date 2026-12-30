use super::*;
use crate::gpui_restart::EffectPermit;
use gpui_kit::component::notification::{Notification, NotificationDelivery};
use gpui_kit::component::scroll::ScrollableElement as _;
use multi_launcher::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue};
use std::collections::VecDeque;

pub(super) const JUMP_SURFACE: &str = "note-details";

struct DetailsJump {
    find: Option<find::JumpState>,
    outline: Option<outline::JumpState>,
    scope: scoped_jump::ScopedJump,
    layout: EditorLayout,
    details: DetailsReceipt,
    mount: utility_mount::MountReceipt,
    view_revision: u64,
    slug: String,
    aliases: Vec<gpui::EntityId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct EditorLayout {
    mode: NoteViewMode,
    details: bool,
    split_available: bool,
    find_open: bool,
    decision_epoch: u64,
    outline_open: Option<bool>,
    sections_revision: Option<u64>,
}

impl EditorLayout {
    fn capture(view: &NoteEditor) -> Self {
        Self {
            mode: view.mode,
            details: view.details.is_visible(),
            split_available: view.settings.can_use_split(),
            find_open: view.find.model.is_open(),
            decision_epoch: view.decision_epoch.load(Ordering::Acquire),
            outline_open: view.settings.outline_sidebar_enabled.then(|| view.outline.is_open()),
            sections_revision: view.settings.collapsible_sections_enabled.then(|| view.section_projection_revision()),
        }
    }

    fn current(self, layout: Self, mount: &utility_mount::MountReceipt, live: &utility_mount::MountReceipt) -> bool {
        self == layout && mount.matches(live) && mount.is_current()
    }
}

impl DetailsJump {
    fn matches(&self, view: &NoteEditor, cx: &App) -> bool {
        self.details == view.details_receipt()
            && self.find == view.find_jump_state(cx)
            && self.outline == view.outline_jump_state(cx)
            && self.view_revision == view.backlinks.view_revision
            && self.slug == view.note.slug
            && self.aliases.iter().copied().eq(view.aliases.field_ids())
            && self.layout.current(EditorLayout::capture(view), &self.mount, &view.mount)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum AliasRole {
    Remove,
    RenameInput,
    Rename,
    NewInput,
    Add,
}

#[derive(Debug, Eq, Hash, PartialEq)]
enum DetailControl {
    Navigation(jump::Control),
    Toolbar(&'static str),
    Source,
    Preview,
    Tag(usize, String),
    TagsMore,
    Alias(gpui::EntityId, AliasRole),
    Link(usize, DetailLink),
    LinksMore,
}

impl DetailControl {
    fn in_details(&self) -> bool {
        !matches!(self, Self::Toolbar(_) | Self::Source | Self::Preview | Self::Navigation(_))
    }

    fn name(&self) -> String {
        match self {
            Self::Navigation(control) => control.name(),
            Self::Toolbar(key) => format!("toolbar/{key}"),
            Self::Source => "editor/source".into(),
            Self::Preview => "editor/preview".into(),
            Self::Tag(index, _) => format!("tag/{index}"),
            Self::TagsMore => "tags/more".into(),
            Self::Alias(field, role) => format!("alias/{field}/{role:?}"),
            Self::Link(index, _) => format!("link/{index}"),
            Self::LinksMore => "links/more".into(),
        }
    }

    fn matches(&self, target: &TargetId, generation: u64) -> bool {
        *target == scoped_jump::target_id(JUMP_SURFACE, generation, self.name())
    }

    fn kind(&self) -> TargetKind {
        match self {
            Self::Navigation(control) => control.kind(),
            Self::Source | Self::Alias(_, AliasRole::RenameInput | AliasRole::NewInput) => TargetKind::TextEntry,
            Self::Preview => TargetKind::Selectable,
            _ => TargetKind::Button,
        }
    }
}

// Each section appends to one traversal. Keep matching buttons focused across
// repaints, but never transfer a handle to a different tag, link or alias.
pub(super) struct DetailsFrame {
    jump: Option<DetailsJump>,
    draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    previous: HashMap<DetailControl, FocusHandle>,
    controls: HashMap<DetailControl, FocusHandle>,
    pub(super) extra_rows_top: Option<Rc<Cell<Option<Pixels>>>>,
}

impl DetailsFrame {
    pub(super) fn navigation(
        &mut self, element: impl IntoElement, target: jump::Control, label: &str,
        focus: FocusHandle, cx: &App,
    ) -> AnyElement {
        let control = DetailControl::Navigation(target);
        self.previous.remove(&control);
        self.wrap(element, control, label, focus, cx)
    }

    pub(super) fn backlink_scope(&self) -> Option<(&scoped_jump::ScopedJump, Rc<RefCell<JumpGeometryDraft>>, u64)> {
        Some((&self.jump.as_ref()?.scope, self.draft.clone()?, self.controls.len() as u64))
    }

    pub(super) fn toolbar(&mut self, button: Button, key: &'static str, label: &str, cx: &App) -> AnyElement {
        self.button(button, DetailControl::Toolbar(key), label, cx)
    }

    pub(super) fn external(&mut self, element: AnyElement, focus: FocusHandle, cx: &App) -> AnyElement {
        let control = DetailControl::Toolbar("external");
        self.previous.remove(&control);
        self.wrap(element, control, "Open externally", focus, cx)
    }

    pub(super) fn source(&mut self, element: AnyElement, focus: FocusHandle, cx: &App) -> AnyElement {
        self.previous.remove(&DetailControl::Source);
        self.wrap(element, DetailControl::Source, "Note Markdown", focus, cx)
    }

    pub(super) fn preview(&mut self, element: impl IntoElement, focus: FocusHandle, cx: &App) -> AnyElement {
        self.previous.remove(&DetailControl::Preview);
        self.wrap(element, DetailControl::Preview, "Note preview", focus, cx)
    }

    fn button(&mut self, button: Button, control: DetailControl, label: &str, cx: &App) -> AnyElement {
        let focus = self.previous.remove(&control).unwrap_or_else(|| cx.focus_handle().tab_stop(true));
        let button = button.track_focus(&focus);
        self.wrap(button, control, label, focus, cx)
    }

    pub(super) fn alias_button(
        &mut self, button: Button, input: &Entity<InputState>, role: AliasRole, label: &str, cx: &App,
    ) -> AnyElement {
        self.button(button, DetailControl::Alias(input.entity_id(), role), label, cx)
    }

    pub(super) fn alias_input(
        &mut self, field: impl IntoElement, input: &Entity<InputState>, role: AliasRole, label: &str, cx: &App,
    ) -> AnyElement {
        let control = DetailControl::Alias(input.entity_id(), role);
        self.previous.remove(&control);
        self.wrap(field, control, label, input.focus_handle(cx), cx)
    }

    fn wrap(
        &mut self, element: impl IntoElement, control: DetailControl, label: &str, focus: FocusHandle, cx: &App,
    ) -> AnyElement {
        let name = control.name();
        let kind = control.kind();
        let compact = matches!(control, DetailControl::Tag(..) | DetailControl::Link(..));
        // Backlink controls follow Details and have their own variable-length traversal.
        let order = match control {
            DetailControl::Navigation(target) => target.order(self.controls.len() as u64),
            DetailControl::Source => u64::MAX - 1,
            DetailControl::Preview => u64::MAX,
            _ => self.controls.len() as u64,
        };
        let editor = matches!(control, DetailControl::Source | DetailControl::Preview);
        let navigation = matches!(control, DetailControl::Navigation(_));
        self.controls.insert(control, focus);
        let theme = appearance::current(cx);
        // Link-style buttons have no padding and can be shorter than a hint.
        // Keep the same centered row and real button hitbox across focus changes.
        let body = div().id(format!("{JUMP_SURFACE}-jump-{name}")).relative()
            .when(compact, |body| {
                body.flex().items_center().justify_center()
                    .min_h(px(jump_mode::jump_badge_height(theme.metrics)))
                    .min_w(px(jump_mode::jump_badge_width(1, theme.metrics)))
            })
            .when(editor, |body| body.flex().flex_col().flex_1().min_w(px(0.)).min_h(px(0.)))
            .when(!editor && !navigation && kind == TargetKind::TextEntry, |body| body.flex().flex_1().min_w(px(72.)))
            .when(navigation && kind == TargetKind::TextEntry, |body| body.flex().flex_shrink_0().min_w(px(0.)))
            .child(element);
        let (Some(jump), Some(draft)) = (self.jump.as_ref(), self.draft.clone()) else {
            return body.into_any_element();
        };
        let scope = &jump.scope;
        let id = scope.id(name);
        let badge = jump_hint_badge(
            scope.controller.hint_for(&id), &id, scope.generation, scope.frame.clone(),
            theme.palette, theme.metrics,
        );
        JumpGeometryElement::observe(
            body.children(badge), TargetMetadata::new(id, label, kind, order),
            move |target, _, _| {
                if let Some(target) = target
                    && jump_mode::bounds_are_contained_by(&target.bounds, &target.visible_bounds)
                {
                    draft.borrow_mut().targets.push(target);
                }
            },
        ).into_any_element()
    }
}

pub(super) struct Details {
    jump: Option<DetailsJump>,
    controls: HashMap<DetailControl, FocusHandle>,
    visible: bool,
    more_limit: usize,
    expanded: bool,
    links_expanded: bool,
    links: Option<Vec<DetailLink>>,
    revision: u64,
    visibility_revision: u64,
    tags: Option<Vec<String>>,
    scroll: ScrollHandle,
    attached_height: Rc<std::cell::Cell<Pixels>>,
}

impl Details {
    pub(super) fn new(visible: bool, more_limit: usize) -> Self {
        Self {
            jump: None,
            controls: HashMap::new(),
            visible,
            more_limit,
            expanded: false,
            links_expanded: false,
            links: None,
            revision: 0,
            visibility_revision: 0,
            tags: None,
            scroll: ScrollHandle::new(),
            attached_height: Rc::new(std::cell::Cell::new(px(0.0))),
        }
    }

    pub(super) fn control_focused(&self, window: &Window) -> bool {
        self.controls.iter().any(|(control, handle)| {
            control.in_details() && handle.is_focused(window)
        })
    }

    pub(super) fn is_visible(&self) -> bool {
        self.visible
    }

    pub(super) fn invalidate_source(&mut self) {
        self.tags = None;
        self.links = None;
    }

    fn load_tags(&mut self, source: &str) {
        self.tags
            .get_or_insert_with(|| note::extract_editor_tags(source));
    }

    fn tag_visibility(&self, count: usize) -> (usize, Option<&'static str>) {
        self.item_visibility(count, self.expanded)
    }

    fn item_visibility(&self, count: usize, expanded: bool) -> (usize, Option<&'static str>) {
        if count <= self.more_limit {
            (count, None)
        } else if expanded {
            (count, Some("collapse"))
        } else {
            (self.more_limit, Some("... (more)"))
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum DetailLink {
    Wiki(String),
    Web { label: String, url: String },
}

fn extract_detail_links(source: &str) -> Vec<DetailLink> {
    note::extract_editor_wiki_links(source)
        .into_iter()
        .map(DetailLink::Wiki)
        .chain(
            note::extract_editor_web_links(source)
                .into_iter()
                .map(|(label, url)| DetailLink::Web { label, url }),
        )
        .collect()
}

impl DetailLink {
    fn is_visible(&self, slug: &str) -> bool {
        match self {
            Self::Wiki(raw) => multi_launcher::common::slug::slugify(raw) != slug,
            Self::Web { .. } => true,
        }
    }
}

fn wiki_query(raw: &str) -> &str {
    raw.split('|').next().unwrap_or(raw).trim()
}

pub(super) enum ExternalNoteLink {
    Web(String),
    File(url::Url),
}

fn dispatch_note_file_link(url: &url::Url, current: impl Fn() -> bool) -> anyhow::Result<()> {
    use multi_launcher::notes_markdown::links::{
        execute_markdown_file_link_if_current, resolve_markdown_file_link,
    };

    execute_markdown_file_link_if_current(resolve_markdown_file_link(url)?, current)
}

fn dispatch_note_web_link(
    target: &str,
    allow_http: bool,
    launch: impl FnOnce(&str) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        url::Url::parse(target).is_ok_and(|url| {
            url.scheme() == "https" || (allow_http && url.scheme() == "http")
        }),
        "Invalid web note link"
    );
    launch(target)
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct DetailsReceipt {
    revision: u64,
    source: u64,
    presentation: u64,
    window: WindowId,
}

pub(super) struct WriteOrigin {
    editor: WeakEntity<NoteEditor>,
    mount: utility_mount::MountReceipt,
    revision: u64,
    _permit: EffectPermit,
}

struct WriteRequest<T> {
    serial: u64,
    visible: bool,
    origin: T,
}

pub(super) struct WriteQueue<T> {
    serial: u64,
    active: Option<u64>,
    waiting: VecDeque<WriteRequest<T>>,
}

pub(super) type DetailsWrites = WriteQueue<WriteOrigin>;

impl<T> Default for WriteQueue<T> {
    fn default() -> Self {
        Self {
            serial: 0,
            active: None,
            waiting: VecDeque::new(),
        }
    }
}

impl<T> WriteQueue<T> {
    pub(super) fn pending(&self) -> bool {
        self.active.is_some() || !self.waiting.is_empty()
    }

    fn push(&mut self, visible: bool, origin: T) {
        self.serial = self.serial.wrapping_add(1);
        self.waiting.push_back(WriteRequest {
            serial: self.serial,
            visible,
            origin,
        });
    }

    fn can_start(&self) -> bool {
        self.active.is_none() && !self.waiting.is_empty()
    }

    fn start(&mut self) -> Option<WriteRequest<T>> {
        if self.active.is_some() {
            return None;
        }
        let request = self.waiting.pop_front()?;
        self.active = Some(request.serial);
        Some(request)
    }

    fn finish(&mut self, serial: u64) -> bool {
        if self.active != Some(serial) {
            return false;
        }
        self.active = None;
        true
    }
}

// The attached editor normally leaves room for its title, toolbar and a
// readable document. Additional Backlinks rows consume spare document space
// before growing the frame, retaining about 80px for the document itself.
fn attached_details_height(full: f32, before_extra_rows: Option<f32>) -> f32 {
    const EDITOR_SPACE: f32 = 228.0;
    const MIN_EDITOR_SPACE: f32 = 162.0;
    let initial = before_extra_rows.unwrap_or(full).clamp(0.0, full);
    (initial + EDITOR_SPACE).max(full + MIN_EDITOR_SPACE)
}

fn attached_find_height(details: f32, top: f32, scrolled_top: f32, offset: f32) -> f32 {
    // The measured span includes the gap above Details. Undo scrolling so a
    // user scrolling Details cannot resize the window. Keep
    // enough source and preview lines visible beneath the wrapped Find controls.
    const BODY: f32 = 110.0;
    let header = scrolled_top - offset - top;
    ATTACHED_TITLE_HEIGHT + 2.0 + 16.0 + header + NOTE_PANEL_SPACING + details + BODY
}

fn note_tag_query(tag: &str) -> String {
    format!("note list #{tag}")
}

fn tag_search_destination_current(
    expected: WindowId,
    actual: WindowId,
    native_valid: bool,
    available: bool,
) -> bool {
    expected == actual && native_valid && available
}

fn editor_jump_inputs_clear(composing: impl IntoIterator<Item = bool>) -> bool {
    !composing.into_iter().any(|active| active)
}

impl NoteEditor {
    fn jump_inputs_clear(&self, cx: &App) -> bool {
        editor_jump_inputs_clear([
            self.body.read(cx).has_active_composition(),
            self.find.query.read(cx).has_active_composition(),
            self.find.replacement.read(cx).has_active_composition(),
            self.aliases.has_active_composition(cx),
            self.outline.has_active_composition(cx),
        ])
    }

    fn details_jump_available(&self, window: &Window, cx: &App) -> bool {
        self.open && !self.attached_collapsed
            && !self.pending && !self.transition_pending && !self.admission.is_fenced()
            && self.decision.is_none() && self.markdown_menu.is_none()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active() && !window.has_active_prompt()
            && self.focus.contains_focused(window, cx)
            && self.jump_inputs_clear(cx)
    }

    fn take_details_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<DetailsJump> {
        let previous = self.details.jump.take();
        if !self.details_jump_available(window, cx) || window.has_active_dialog(cx) {
            return None;
        }
        if let Some(jump) = previous.filter(|jump| jump.matches(self, cx)) {
            return Some(jump);
        }
        let root = self.root.upgrade()?;
        Some(DetailsJump {
            find: self.find_jump_state(cx),
            outline: self.outline_jump_state(cx),
            layout: EditorLayout::capture(self),
            scope: scoped_jump::ScopedJump::new(JUMP_SURFACE, root.read(cx).search_jump_mode.fresh()),
            details: self.details_receipt(),
            mount: self.mount.clone(),
            view_revision: self.backlinks.view_revision,
            slug: self.note.slug.clone(),
            aliases: self.aliases.field_ids().collect(),
        })
    }

    pub(in crate::gpui_frontend) fn handle_details_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(issued) = &self.details.jump else { return false };
        if !self.details_jump_available(window, cx) || !issued.matches(self, cx) {
            self.details.jump = None;
            cx.notify();
            return false;
        }
        if !issued.scope.controller.should_process_key_down(receipt)
            || !self.details_action_current(issued.details, &issued.mount, window, cx)
            || ((self.details.is_visible() || issued.outline.is_some() || issued.find.is_some())
                && self.body.read(cx).value() != self.preview_source)
            || !scoped_jump::host_matches(
                self.native, self.host.window_id() == window.window_handle().window_id(),
                self.presentation == note_editor_host::Presentation::Popout
                    || (self.visibility.active.load(Ordering::Acquire) && self.visibility.visible.load(Ordering::Acquire)),
                window.is_window_active(), receipt,
            )
        {
            return false;
        }
        let Some(jump) = &mut self.details.jump else { return false };
        let scope = &mut jump.scope;
        let frame = scope.frame.borrow();
        let retired = scope.controller.reconcile_frame(frame.as_ref());
        if !scope.controller.owns_key(receipt.virtual_key)
            && frame.as_ref().is_none_or(|frame| frame.targets.is_empty())
        {
            if retired { cx.notify(); }
            return false;
        }
        let outcome = scope.controller.process_key_down(receipt, frame.as_ref(), scope.generation);
        let generation = scope.generation;
        let selected = outcome.selected_target.filter(|id| frame.as_ref().is_some_and(|frame| frame.has_target(id)));
        drop(frame);
        if let Some(id) = selected {
            if let Some((_, handle)) = self.details.controls.iter().find(|(control, _)| {
                control.matches(&id, generation)
            }) {
                handle.focus(window, cx);
            } else {
                self.focus_backlink_target(&id, generation, window, cx);
            }
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }

    pub(super) fn details_pane_is_visible(&self) -> bool {
        self.details.visible
            && (self.backlinks_visible()
                || self.settings.aliases_enabled
                || self.details.tags.as_ref().map_or_else(
                    || !note::extract_editor_tags(&self.preview_source).is_empty(),
                    |tags| !tags.is_empty(),
                )
                || self.details.links.as_ref().map_or_else(
                    || {
                        extract_detail_links(&self.preview_source)
                            .iter()
                            .any(|link| link.is_visible(&self.note.slug))
                    },
                    |links| links.iter().any(|link| link.is_visible(&self.note.slug)),
                ))
    }

    pub(super) fn attached_content_height(&self) -> f32 {
        if !self.details.visible {
            return 0.0;
        }
        self.details.attached_height.get().as_f32()
    }

    pub(super) fn begin_editor_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> DetailsFrame {
        self.sync_backlink_controls(window, cx);
        if self.aliases_visible() {
            self.aliases.sync(&self.note.aliases, window, cx);
        }
        let jump = self.take_details_jump(window, cx);
        let measure_attached = self.presentation == note_editor_host::Presentation::Docked;
        DetailsFrame {
            draft: jump.as_ref().and_then(|jump| jump.scope.begin()),
            jump,
            previous: std::mem::take(&mut self.details.controls),
            controls: HashMap::new(),
            extra_rows_top: measure_attached.then(|| Rc::new(Cell::new(None))),
        }
    }

    pub(super) fn finish_editor_frame(
        &mut self, frame: DetailsFrame, window: &mut Window, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if frame.previous.iter().any(|(control, handle)| {
            control.in_details() && handle.is_focused(window)
        }) && self.details_pane_is_visible() {
            self.details_focus.focus(window, cx);
        }
        self.details.controls = frame.controls;
        let jump = frame.jump;
        let publisher = jump.as_ref().zip(frame.draft).map(|(jump, draft)| {
            let generation = jump.scope.generation;
            jump.scope.publish(draft, cx, move |view, frame, window, cx, changed| {
                let current = view.details_jump_available(window, cx)
                    && view.details.jump.as_ref().is_some_and(|issued| issued.matches(view, cx));
                let Some(jump) = &mut view.details.jump else { return };
                if jump.scope.generation != generation { return; }
                let controller = &mut jump.scope.controller;
                let repaint = if !current {
                    controller.retire()
                } else {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                };
                if repaint { cx.notify(); }
            })
        });
        self.details.jump = jump;
        publisher
    }

    #[inline(never)]
    pub(super) fn render_details(
        &mut self,
        frame: &mut DetailsFrame,
        header_top: Option<Rc<Cell<Option<Pixels>>>>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.details.visible {
            return None;
        }
        let tags = self.render_details_tags(frame, cx);
        let aliases = self.render_details_aliases(frame, cx);
        let links = self.render_details_links(frame, cx);
        let sections = [tags, aliases, links, self.render_backlinks(frame, cx)];
        if sections.iter().all(Option::is_none) {
            return None;
        }
        let extra_rows_top = frame.extra_rows_top.clone();
        let scroll = self.details.scroll.clone();
        let measured_scroll = scroll.clone();
        let attached_height = self.details.attached_height.clone();
        let root = self.root.clone();
        Some(
            div()
                .id("note-editor-details")
                .track_focus(&self.details_focus)
                .tab_stop(true)
                .flex()
                .flex_col()
                .flex_shrink_1()
                .min_h(px(0.))
                .min_w(px(0.))
                .overflow_y_scroll()
                .track_scroll(&scroll)
                .on_key_down({
                    let scroll = scroll.clone();
                    move |event, window, cx| {
                        let keystroke = &event.keystroke;
                        if keystroke.modifiers != Modifiers::none() {
                            return;
                        }
                        let page = scroll.bounds().size.height;
                        let delta = match keystroke.key.as_str() {
                            "pageup" => page,
                            "pagedown" => -page,
                            _ => return,
                        };
                        let offset = scroll.offset();
                        let y = (offset.y + delta).clamp(-scroll.max_offset().y, px(0.));
                        if y != offset.y {
                            scroll.set_offset(point(offset.x, y));
                            window.prevent_default();
                            window.refresh();
                            cx.stop_propagation();
                        }
                    }
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .relative()
                        .gap_2()
                        .children(sections.into_iter().flatten())
                        .when_some(extra_rows_top, |this, extra_rows_top| {
                            this.child(canvas(
                                move |bounds, window, cx| {
                                    // Both measurements share a prepaint and scroll offset.
                                    let initial = extra_rows_top.get().map(|top| (top - bounds.origin.y).as_f32());
                                    let full = bounds.size.height.as_f32();
                                    let mut height = attached_details_height(full, initial);
                                    if let Some(top) = header_top.and_then(|top| top.get()) {
                                        height = height.max(attached_find_height(full, top.as_f32(),
                                            bounds.origin.y.as_f32(), measured_scroll.offset().y.as_f32()));
                                    }
                                    let height = px(height);
                                    if attached_height.replace(height) != height {
                                        window.defer(cx, move |_, cx| {
                                            let _ = root.update(cx, |_, cx| cx.notify());
                                        });
                                    }
                                },
                                |_, _, _, _| {},
                            ).absolute().top_0().left_0().w_full().h_full())
                        }),
                )
                .vertical_scrollbar(&scroll)
                .into_any_element(),
        )
    }

    pub(super) fn details_receipt(&self) -> DetailsReceipt {
        DetailsReceipt {
            revision: self.details.revision,
            source: self.find.model.content_revision(),
            presentation: self.presentation_epoch,
            window: self.host.window_id(),
        }
    }

    fn details_action_current(
        &self,
        issued: DetailsReceipt,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        mount.is_current()
            && mount.matches(&self.mount)
            && issued == self.details_receipt()
            && !self.pending
            && self.decision.is_none()
            && self.markdown_menu.is_none()
            && self.current(window, cx)
    }

    pub(super) fn render_details_toggle(&self, cx: &mut Context<Self>) -> Button {
        let receipt = self.details_receipt();
        let mount = self.mount.clone();
        let label = if self.details.visible {
            "Hide Details"
        } else {
            "Show Details"
        };
        toolbar_button("note-details-toggle")
            .label(label)
            .disabled(self.pending || self.transition_pending || self.decision.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.details_action_current(receipt, &mount, window, cx) {
                    return;
                }
                let Some(permit) = view.admission.admit() else {
                    return;
                };
                view.details.visible = !view.details.visible;
                if !view.details.visible {
                    view.link_revision.fetch_add(1, Ordering::AcqRel);
                    if view.aliases.focused_input(window, cx).is_some() {
                        view.focus_content(window, cx);
                    }
                }
                view.details.revision = view.details.revision.wrapping_add(1);
                view.details.visibility_revision = view.details.visibility_revision.wrapping_add(1);
                let visible = view.details.visible;
                let editor = cx.weak_entity();
                let origin = WriteOrigin {
                    editor,
                    mount: mount.clone(),
                    revision: view.details.visibility_revision,
                    _permit: permit,
                };
                let root = view.root.clone();
                window.defer(cx, move |_, app| {
                    let _ = root.update(app, |root, cx| {
                        root.note_editors.details_writes.push(visible, origin);
                        root.start_note_details_write(cx);
                        cx.notify();
                    });
                });
                cx.notify();
            }))
    }

    #[inline(never)]
    fn render_details_tags(
        &mut self, frame: &mut DetailsFrame, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.details.visible {
            return None;
        }
        self.details.load_tags(&self.preview_source);
        let tags = self.details.tags.as_ref()?;
        if tags.is_empty() {
            return None;
        }
        let receipt = self.details_receipt();
        let disabled = self.pending || self.transition_pending || self.decision.is_some();
        let (limit, more_label) = self.details.tag_visibility(tags.len());
        let mut strip = div()
            .id("note-details-tags")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Tags:"));
        for (index, tag) in tags.iter().take(limit).enumerate() {
            let control = DetailControl::Tag(index, tag.clone());
            let jump_label = format!("Filter tag {tag}");
            let mount = self.mount.clone();
            let tag = tag.clone();
            strip = strip.child(frame.button(
                Button::new(SharedString::from(format!("note-details-tag-{tag}")))
                    .label(format!("#{tag}"))
                    .small()
                    .link()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.tag_lookup_current(receipt, &mount, &tag, window, cx) {
                            return;
                        }
                        let editor = cx.weak_entity();
                        let mount = mount.clone();
                        let tag = tag.clone();
                        window.defer(cx, move |window, app| {
                            let root = editor
                                .update(app, |view, cx| {
                                    view.tag_lookup_current(receipt, &mount, &tag, window, cx)
                                        .then(|| view.root.clone())
                                })
                                .ok()
                                .flatten();
                            if let Some(root) = root {
                                dispatch_note_tag_query(root, tag, window, app);
                            }
                        });
                    })),
                control, &jump_label, cx,
            ));
        }
        if let Some(label) = more_label {
            let mount = self.mount.clone();
            strip = strip.child(frame.button(
                Button::new("note-details-tags-more")
                    .label(label)
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.details.visible
                            || !view.details_action_current(receipt, &mount, window, cx)
                        {
                            return;
                        }
                        view.details.expanded = !view.details.expanded;
                        view.details.revision = view.details.revision.wrapping_add(1);
                        cx.notify();
                    })),
                DetailControl::TagsMore, "Show more or fewer tags", cx,
            ));
        }
        Some(strip.into_any_element())
    }

    #[inline(never)]
    fn render_details_links(
        &mut self, frame: &mut DetailsFrame, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.details.visible {
            return None;
        }
        self.details
            .links
            .get_or_insert_with(|| extract_detail_links(&self.preview_source));
        let links = self
            .details
            .links
            .as_ref()?
            .iter()
            .filter(|link| link.is_visible(&self.note.slug));
        let count = links.clone().count();
        if count == 0 {
            return None;
        }

        let receipt = self.details_receipt();
        let disabled = self.pending || self.transition_pending || self.decision.is_some();
        let (limit, more_label) = self
            .details
            .item_visibility(count, self.details.links_expanded);
        let mut strip = div()
            .id("note-details-links")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Links:"));
        for (index, link) in links.take(limit).enumerate() {
            let palette = appearance::current(cx).palette;
            let (label, foreground) = match link {
                DetailLink::Wiki(raw) => {
                    let (suffix, foreground) = match note::resolve_note_query(wiki_query(raw)) {
                        note::NoteTarget::Resolved(_) => ("", None),
                        note::NoteTarget::Broken => (" (missing)", Some(palette.error)),
                        note::NoteTarget::Ambiguous(_) => (" (ambiguous)", Some(palette.warning)),
                    };
                    (format!("[[{raw}]]{suffix}"), foreground)
                }
                DetailLink::Web { label, .. } => (label.clone(), None),
            };
            let control = DetailControl::Link(index, link.clone());
            let jump_label = match link {
                DetailLink::Wiki(raw) => format!("Open note {raw}"),
                DetailLink::Web { label, .. } => format!("Open link {label}"),
            };
            let link = link.clone();
            let mount = self.mount.clone();
            let button = Button::new(SharedString::from(format!("note-details-link-{index}")));
            let button = match foreground {
                Some(color) => button
                    .accessibility_label(label.clone())
                    .child(div().text_color(appearance::to_hsla(color)).child(label)),
                None => button.label(label),
            };
            strip = strip.child(frame.button(
                button
                    .small()
                    .link()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.details_link_source_current(receipt, &mount, window, cx)
                            && link.is_visible(&view.note.slug)
                            && !view
                                .body
                                .update(cx, |body, cx| body.marked_text_range(window, cx).is_some())
                        {
                            view.open_details_link(&link, receipt, &mount, window, cx);
                        }
                    })),
                control, &jump_label, cx,
            ));
        }
        if let Some(label) = more_label {
            let mount = self.mount.clone();
            strip = strip.child(frame.button(
                Button::new("note-details-links-more")
                    .label(label)
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.details_link_source_current(receipt, &mount, window, cx) {
                            view.details.links_expanded = !view.details.links_expanded;
                            view.details.revision = view.details.revision.wrapping_add(1);
                            cx.notify();
                        }
                    })),
                DetailControl::LinksMore, "Show more or fewer links", cx,
            ));
        }
        Some(strip.into_any_element())
    }

    pub(super) fn details_link_source_current(
        &self,
        receipt: DetailsReceipt,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.details.visible
            && !self.transition_pending
            && self.details_action_current(receipt, mount, window, cx)
            && self.body.read(cx).value() == self.preview_source
    }

    fn open_details_link(
        &mut self,
        link: &DetailLink,
        receipt: DetailsReceipt,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match link {
            DetailLink::Wiki(raw) => {
                let slug = self.note.slug.clone();
                let path = self.note.path.clone();
                self.open_checked_note_link(
                    NoteLinkTarget::DetailsQuery(wiki_query(raw).to_owned()),
                    NoteLinkOrigin::Details(receipt),
                    self.presentation_epoch,
                    &slug,
                    &path,
                    mount,
                    window,
                    cx,
                );
            }
            DetailLink::Web { url, .. } => {
                self.open_checked_external_link(ExternalNoteLink::Web(url.clone()), Some(receipt), mount, window, cx);
            }
        }
    }

    pub(super) fn open_checked_external_link(
        &mut self,
        target: ExternalNoteLink,
        details: Option<DetailsReceipt>,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(native) = self.native else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let revoked = lease.clone();
        let guard = cx.on_blur(&focus, window, move |_, _, _| {
            revoked.store(false, Ordering::Release);
        });
        let revision = self.link_revision.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        cx.notify();
        let epoch = self.link_revision.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let host_revision = visibility.request_revision.load(Ordering::Acquire);
        let floating = self.presentation == note_editor_host::Presentation::Popout;
        let worker_mount = mount.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                lease.load(Ordering::Acquire)
                    && epoch.load(Ordering::Acquire) == revision
                    && !admission.is_fenced()
                    && worker_mount.is_current()
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &visibility, host_revision, Some(native), floating,
                    )
            };
            match target {
                ExternalNoteLink::Web(url) => dispatch_note_web_link(&url, details.is_none(), |target| {
                    multi_launcher::actions::exec::launch_association_if_current(target, current)
                }),
                ExternalNoteLink::File(url) => dispatch_note_file_link(&url, current),
            }
        });
        let host = self.host;
        let mount = mount.clone();
        cx.spawn(async move |editor, cx| {
            let result = task.await;
            let _permit = permit;
            let _guard = guard;
            if let Err(error) = result {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = editor.update(cx, |view, cx| {
                        if mount.is_current() && mount.matches(&view.mount)
                            && view.current(window, cx)
                            && view.link_revision.load(Ordering::Acquire) == revision
                            && focus.is_focused(window)
                            && details.is_none_or(|receipt| {
                                view.details_link_source_current(receipt, &mount, window, cx)
                            })
                        {
                            view.message = Some(format!("Failed to open note link: {error}"));
                            cx.notify();
                        }
                    });
                });
            }
        }).detach();
    }

    pub(super) fn report_broken_details_link(
        &mut self,
        notice: String,
        inline: bool,
        toast: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if toast {
            window.push_notification(
                Notification::error(notice.clone()).delivery(NotificationDelivery::InApp),
                cx,
            );
        }
        if inline {
            self.message = Some(notice);
            cx.notify();
        }
    }

    fn tag_lookup_current(
        &self,
        receipt: DetailsReceipt,
        mount: &utility_mount::MountReceipt,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.details.visible
            && self.details_action_current(receipt, mount, window, cx)
            && self.body.read(cx).value() == self.preview_source
            && self.details.tags.as_ref().is_some_and(|tags| {
                let (limit, _) = self.details.tag_visibility(tags.len());
                tags[..limit].iter().any(|candidate| candidate == tag)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DetailLink, Details, WriteQueue, dispatch_note_web_link, extract_detail_links,
        note_tag_query, tag_search_destination_current, wiki_query,
    };
    use crate::gpui_restart::{HashWork, RestartAdmission, RestartBlocker};
    use gpui_kit::WindowId;
    use multi_launcher::settings::{
        ScopedSetting as Field, ScopedSettingChange as Change, ScopedSettingValue as Value,
        Settings,
    };
    use std::sync::Arc;

    #[test]
    fn attached_find_reserves_document_lines_across_wrapping_and_details_scroll() {
        use super::attached_find_height;
        let height = attached_find_height(149., 98., 252., 0.);
        assert_eq!(height, 477.);
        assert_eq!(attached_find_height(149., 98., 220., -32.), height);
        assert_eq!(attached_find_height(149., 98., 282., 0.), height + 30.);
        assert_eq!(attached_find_height(175., 208., 362., 0.), height + 26.);
    }

    #[test]
    fn note_details_attached_rows_consume_spare_document_height_before_growing() {
        use super::attached_details_height;

        assert_eq!(attached_details_height(330.0, None), 558.0);
        assert_eq!(attached_details_height(370.0, Some(330.0)), 558.0);
        assert_eq!(attached_details_height(454.0, Some(330.0)), 616.0);
        assert_eq!(attached_details_height(578.0, Some(330.0)), 740.0);
    }

    #[test]
    fn note_details_jump_hidden_pane_keeps_editor_targets_separate_from_close_and_links() {
        use super::{DetailControl, JUMP_SURFACE, TargetKind, scoped_jump};
        use super::super::jump::Control;
        let targets = [
            DetailControl::Toolbar("presentation"),
            DetailControl::Toolbar("save"),
            DetailControl::Toolbar("find"),
            DetailControl::Toolbar("external"),
            DetailControl::Toolbar("details"),
            DetailControl::Toolbar("note-sections-expand"),
            DetailControl::Toolbar("note-sections-collapse"),
            DetailControl::Toolbar("outline/toggle"),
            DetailControl::Navigation(Control::Query),
            DetailControl::Navigation(Control::Replacement),
            DetailControl::Navigation(Control::Width),
            DetailControl::Navigation(Control::Filter),
            DetailControl::Navigation(Control::Heading(0)),
            DetailControl::Navigation(Control::Heading(34)),
            DetailControl::Source,
            DetailControl::Preview,
        ];
        for target in &targets {
            assert!(!target.in_details());
            let id = scoped_jump::target_id(JUMP_SURFACE, 7, target.name());
            assert_eq!(targets.iter().filter(|candidate| candidate.matches(&id, 7)).count(), 1);
            assert!(!target.matches(&id, 8));
            let close = scoped_jump::target_id(super::super::CLOSE_JUMP_SURFACE, 7, target.name());
            assert!(!target.matches(&close, 7));
        }
        assert!(DetailControl::LinksMore.in_details());
        assert_eq!(DetailControl::Source.kind(), TargetKind::TextEntry);
        assert_eq!(DetailControl::Preview.kind(), TargetKind::Selectable);
    }

    #[test]
    fn note_details_jump_yields_to_composition_in_each_editor_input_family() {
        use super::editor_jump_inputs_clear;
        assert!(editor_jump_inputs_clear([false; 5]));
        for index in 0..5 {
            let mut composing = [false; 5];
            composing[index] = true;
            assert!(!editor_jump_inputs_clear(composing));
        }
    }

    #[test]
    fn note_details_jump_rejects_sibling_editor_remount_mode_and_decision_changes() {
        use super::{EditorLayout, NoteViewMode, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let mount = owner.attach();
        let sibling = MountOwner::default().attach();
        let initial = EditorLayout {
            mode: NoteViewMode::Edit, details: false, split_available: true,
            find_open: false, decision_epoch: 4,
            outline_open: Some(false), sections_revision: Some(1),
        };
        assert!(initial.current(initial, &mount, &mount));
        assert!(!initial.current(initial, &mount, &sibling));
        for changed in [
            EditorLayout { mode: NoteViewMode::Split, ..initial },
            EditorLayout { mode: NoteViewMode::Preview, ..initial },
            EditorLayout { details: true, ..initial },
            EditorLayout { split_available: false, ..initial },
            EditorLayout { find_open: true, ..initial },
            EditorLayout { decision_epoch: 6, ..initial },
            EditorLayout { outline_open: None, ..initial },
            EditorLayout { outline_open: Some(true), ..initial },
            EditorLayout { sections_revision: None, ..initial },
            EditorLayout { sections_revision: Some(2), ..initial },
        ] {
            assert!(!initial.current(changed, &mount, &mount));
        }
        let replaced = owner.attach();
        assert!(!initial.current(initial, &mount, &replaced));
        assert!(!initial.current(initial, &mount, &mount));
    }

    #[test]
    fn note_details_jump_keeps_alias_fields_and_link_occurrences_distinct() {
        use super::{AliasRole, DetailControl, JUMP_SURFACE, TargetKind, scoped_jump};

        let alias = 17_u64.into();
        let add = 18_u64.into();
        let wiki = DetailLink::Wiki("missing".into());
        let controls = [
            DetailControl::Tag(0, "more".into()),
            DetailControl::TagsMore,
            DetailControl::Alias(alias, AliasRole::Remove),
            DetailControl::Alias(alias, AliasRole::RenameInput),
            DetailControl::Alias(alias, AliasRole::Rename),
            DetailControl::Alias(add, AliasRole::NewInput),
            DetailControl::Alias(add, AliasRole::Add),
            DetailControl::Link(0, wiki.clone()),
            DetailControl::Link(1, wiki),
            DetailControl::LinksMore,
        ];
        for (index, control) in controls.iter().enumerate() {
            let id = scoped_jump::target_id(JUMP_SURFACE, 42, control.name());
            assert_eq!(controls.iter().filter(|item| item.matches(&id, 42)).count(), 1);
            assert!(!control.matches(&id, 43));
            assert_eq!(control.kind() == TargetKind::TextEntry, matches!(index, 3 | 5));
        }
        let rename = scoped_jump::target_id(JUMP_SURFACE, 42, controls[3].name());
        assert!(!DetailControl::Alias(add, AliasRole::RenameInput).matches(&rename, 42));
        // Replacing a link at the same position must also replace its focus handle.
        assert_ne!(controls[7], DetailControl::Link(0, DetailLink::Wiki("other".into())));
    }

    #[test]
    fn note_details_tags_follow_current_draft_and_stock_threshold() {
        let mut details = Details::new(true, 2);
        details.load_tags("#Second #FIRST #first @indexonly\n```rust\n#hidden\n```\n#Third");
        assert_eq!(
            details.tags.as_deref().unwrap(),
            ["first", "second", "third"]
        );
        assert_eq!(details.tag_visibility(2), (2, None));
        assert_eq!(details.tag_visibility(3), (2, Some("... (more)")));
        details.expanded = true;
        assert_eq!(details.tag_visibility(3), (3, Some("collapse")));
        details.invalidate_source();
        details.load_tags("#New");
        assert_eq!(details.tags.as_deref().unwrap(), ["new"]);
        assert_eq!(details.tag_visibility(1), (1, None));
        assert_eq!(
            Details::new(false, 0).tag_visibility(1),
            (0, Some("... (more)"))
        );
    }

    #[test]
    fn note_details_links_keep_stock_order_raw_labels_and_independent_threshold() {
        let links = extract_detail_links(
            "[[beta|suffix]] [[alpha]] [[alpha]] [[alpha|label]] [[beta|suffix]] \
             [a](https://example.com/one) [a](https://example.com/one) \
             [b](http://example.com/ignored) www.example.net [x](javascript:unsafe)",
        );
        let visible = links
            .iter()
            .filter(|link| link.is_visible("alpha"))
            .collect::<Vec<_>>();
        assert_eq!(
            visible,
            [
                &DetailLink::Wiki("alpha|label".into()),
                &DetailLink::Wiki("beta|suffix".into()),
                &DetailLink::Web {
                    label: "a".into(),
                    url: "https://example.com/one".into()
                },
                &DetailLink::Web {
                    label: "www.example.net".into(),
                    url: "https://www.example.net".into()
                },
            ]
        );
        assert_eq!(wiki_query(" beta | suffix | other"), "beta");
        let mut details = Details::new(true, 1);
        details.expanded = true;
        assert_eq!(details.tag_visibility(2), (2, Some("collapse")));
        assert_eq!(
            details.item_visibility(visible.len(), details.links_expanded),
            (1, Some("... (more)"))
        );
        details.links_expanded = true;
        details.invalidate_source();
        assert_eq!(
            details.item_visibility(visible.len(), details.links_expanded),
            (4, Some("collapse"))
        );
    }

    #[test]
    fn note_preview_file_dispatch_checks_kind_and_rejects_a_retired_activation() {
        use multi_launcher::file_search::actions::ExplorerAction;
        use multi_launcher::notes_markdown::links::resolve_markdown_file_link;

        let scratch = tempfile::tempdir().unwrap();
        let file = scratch.path().join("fixture note.txt");
        std::fs::write(&file, "disposable").unwrap();
        let file_url = url::Url::from_file_path(&file).unwrap();
        let directory_url = url::Url::from_directory_path(scratch.path()).unwrap();
        assert_eq!(resolve_markdown_file_link(&file_url).unwrap(), ExplorerAction::RevealFile(file));
        assert_eq!(
            resolve_markdown_file_link(&directory_url).unwrap(),
            ExplorerAction::OpenDirectory(scratch.path().to_owned()),
        );
        let checks = std::cell::Cell::new(0);
        for target in [file_url, directory_url] {
            assert!(super::dispatch_note_file_link(&target, || {
                checks.set(checks.get() + 1);
                false
            }).is_err());
        }
        assert_eq!(checks.get(), 2);

        let missing = url::Url::from_file_path(scratch.path().join("missing.txt")).unwrap();
        let error = super::dispatch_note_file_link(&missing, || panic!("missing path reached the shell guard"))
            .unwrap_err();
        assert!(error.to_string().contains("missing or inaccessible"));
    }

    #[test]
    fn note_details_https_dispatch_rejects_non_https_before_shell() {
        let mut launched = Vec::new();
        let valid = "https://example.net/a?tag=na%C3%AFve&mode=read";
        dispatch_note_web_link(valid, false, |target| {
            launched.push(target.to_owned());
            Ok(())
        })
        .unwrap();
        for target in [
            "https://",
            "http://example.net",
            "file:///document.md",
            "javascript:alert(1)",
            "www.example.net",
        ] {
            assert!(
                dispatch_note_web_link(target, false, |_| panic!("rejected target reached shell")).is_err()
            );
        }
        assert_eq!(launched, [valid]);
    }

    #[test]
    fn note_details_default_writes_settle_once_in_acceptance_order() {
        let mut queue = WriteQueue::default();
        queue.push(true, "first editor");
        queue.push(false, "second editor");
        let first = queue.start().unwrap();
        assert!(first.visible);
        assert_eq!(first.origin, "first editor");
        assert!(queue.start().is_none());
        assert!(!queue.finish(first.serial + 1));
        assert!(queue.finish(first.serial));
        let second = queue.start().unwrap();
        assert!(!second.visible);
        assert_eq!(second.origin, "second editor");
        assert!(!queue.finish(first.serial));
        assert!(queue.finish(second.serial));
        assert!(!queue.can_start());
    }

    #[test]
    fn note_details_queued_writes_hold_restart_admission_until_settlement() {
        let admission = Arc::new(RestartAdmission::default());
        let mut queue = WriteQueue::default();
        queue.push(true, admission.admit().unwrap());
        let first = queue.start().unwrap();
        queue.push(false, admission.admit().unwrap());

        assert!(admission.begin_confirmation());
        assert_eq!(
            admission.try_accept(HashWork::Idle),
            Err(RestartBlocker::PendingEffects(2))
        );
        assert!(queue.finish(first.serial));
        drop(first);
        assert_eq!(
            admission.try_accept(HashWork::Idle),
            Err(RestartBlocker::PendingEffects(1))
        );

        admission.fence();
        assert!(admission.admit().is_none());
        let second = queue.start().unwrap();
        assert!(!second.visible);
        assert!(queue.finish(second.serial));
        assert_eq!(admission.pending_effects(), 1);
        drop(second);
        assert_eq!(admission.pending_effects(), 0);
    }

    #[test]
    fn note_details_checked_default_updates_only_the_stock_visibility_leaf() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        std::fs::write(&path, br#"{"note_more_limit":3,"future":{"kept":true}}"#).unwrap();
        assert!(!Settings::read_current(&path).unwrap().note_show_details);
        for (visible, persisted) in [(true, true), (true, false), (false, true)] {
            let value = Value::Bool(visible);
            let change = Change {
                field: Field::NoteShowDetails,
                baseline: Value::Bool(!visible),
                desired: value.clone(),
            };
            let ack = Settings::save_scoped_preferences_checked(&path, &[change]).unwrap();
            assert_eq!(ack.values, [(Field::NoteShowDetails, value)]);
            assert_eq!(ack.persisted, persisted);
            let future = Settings::read_current(&path).unwrap();
            assert_eq!(future.note_show_details, visible);
            assert_eq!(future.note_more_limit, 3);
        }
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["future"]["kept"], true);
    }

    #[test]
    fn note_details_tag_search_uses_exact_query_and_current_root() {
        let root = WindowId::from(20);
        assert_eq!(note_tag_query("in_work"), "note list #in_work");
        assert!(tag_search_destination_current(root, root, true, true));
        assert!(!tag_search_destination_current(
            root,
            WindowId::from(21),
            true,
            true
        ));
        assert!(!tag_search_destination_current(root, root, false, true));
        assert!(!tag_search_destination_current(root, root, true, false));
    }
}

fn dispatch_note_tag_query(
    root: WeakEntity<RootWindow>,
    tag: String,
    source: &mut Window,
    cx: &mut App,
) {
    let Some(root) = root.upgrade() else {
        return;
    };
    let Some(destination) = root.read(cx).root_window else {
        return;
    };
    let apply = move |window: &mut Window, app: &mut App| {
        root.update(app, |root, cx| {
            if root.root_window != Some(destination)
                || !tag_search_destination_current(
                    destination.window_id(),
                    window.window_handle().window_id(),
                    root.native_window.is_some_and(native_window_is_valid),
                    root.gesture_query_destination_available(window, cx),
                )
            {
                return;
            }
            let Some(_permit) = root.restart_admission.admit() else {
                return;
            };
            root.set_launcher_query_and_local_focus(note_tag_query(&tag), true, window, cx);
            cx.notify();
        });
    };
    if destination.window_id() == source.window_handle().window_id() {
        apply(source, cx);
    } else {
        let _ = destination.update(cx, |_, window, app| apply(window, app));
    }
}

impl RootWindow {
    fn start_note_details_write(&mut self, cx: &mut Context<Self>) {
        while self.note_editors.details_writes.can_start() {
            let Some(request) = self.note_editors.details_writes.start() else {
                return;
            };
            let desired = ScopedSettingValue::Bool(request.visible);
            // A current value already equal to the desired value also receives
            // the checked transaction's idempotent acknowledgement.
            let change = ScopedSettingChange {
                field: ScopedSetting::NoteShowDetails,
                baseline: ScopedSettingValue::Bool(!request.visible),
                desired: desired.clone(),
            };
            let (receiver, _token) = match self
                .settings_save_workers
                .begin_scoped_preferences_save(self.settings_path.clone(), vec![change])
            {
                Ok(started) => started,
                Err(error) => {
                    self.finish_note_details_write(request, Err(error), cx);
                    continue;
                }
            };
            cx.spawn(async move |root, cx| {
                let result =
                    loop {
                        match receiver.try_recv() {
                            Ok(Ok(ack))
                                if ack.values
                                    == [(ScopedSetting::NoteShowDetails, desired.clone())] =>
                            {
                                break Ok(());
                            }
                            Ok(Ok(_)) => break Err(
                                "Settings acknowledgement did not match the requested visibility."
                                    .into(),
                            ),
                            Ok(Err(error)) => break Err(error.to_string()),
                            Err(TryRecvError::Disconnected) => {
                                break Err("Settings writer ended without a receipt.".into());
                            }
                            Err(TryRecvError::Empty) => {
                                cx.background_executor()
                                    .timer(Duration::from_millis(16))
                                    .await
                            }
                        }
                    };
                let _ = root.update(cx, |root, cx| {
                    root.finish_note_details_write(request, result, cx);
                    root.start_note_details_write(cx);
                });
            })
            .detach();
            return;
        }
    }

    fn finish_note_details_write(
        &mut self,
        request: WriteRequest<WriteOrigin>,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if !self.note_editors.details_writes.finish(request.serial) {
            return;
        }
        if let Err(error) = result {
            let origin = request.origin;
            let _ = origin.editor.update(cx, |view, cx| {
                if view.open
                    && origin.mount.matches(&view.mount)
                    && origin.mount.is_current()
                    && origin.revision == view.details.visibility_revision
                {
                    view.message = Some(format!(
                        "Failed to save note detail visibility setting: {error}"
                    ));
                    cx.notify();
                }
            });
        } else {
            self.search_catalog.note_show_details = request.visible;
            cx.notify();
        }
    }
}
