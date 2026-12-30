//! Template selection uses the same document transition owner as New and Open.
use super::*;
use super::super::{external_launch, json_utility};
use gpui_kit::component::popover::{Popover, PopoverState};
use multi_launcher::clipboard_modify::clipboard::{ArboardClipboardBackend, ClipboardBackend};
use multi_launcher::diagram::{DiagramFamily, DiagramTemplate, MermaidStyle, MermaidTheme, VisualAuthoringTemplate, HELP_COLOR_EXAMPLE};
use std::sync::atomic::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Mermaid(DiagramTemplate, Option<MermaidTheme>),
    Visual(VisualAuthoringTemplate),
    Preset(Option<MermaidTheme>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelpExample {
    Color,
    Template(DiagramTemplate),
}

impl HelpExample {
    fn source(self) -> &'static str {
        match self {
            Self::Color => HELP_COLOR_EXAMPLE,
            Self::Template(template) => template.source(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HelpChoice {
    Copy(HelpExample),
    Open(DiagramTemplate),
}

impl HelpChoice {
    fn accessible_name(self) -> String {
        match self {
            Self::Copy(HelpExample::Color) => "Copy color example".into(),
            Self::Copy(HelpExample::Template(template)) => format!("Copy {} example", template.name()),
            Self::Open(template) => format!("Open {} example", template.name()),
        }
    }
}

const HELP_GUIDE: &[&str] = &[
    "Flowcharts are editable on the canvas. Other supported families render from source. Source remains authoritative.",
    "Tab indents and Shift+Tab removes indentation in Source. Ctrl+Z and Ctrl+Y use document history.",
    "Use Source, Split, Visual and Show preview to change the Mermaid view. Colors is available with the source or preview.",
    "In Visual documents, Align and Distribute are above the canvas. Show properties or Hide properties controls the sidebar.",
    "From and To show an object's text and ID. Add connector connects two selected objects or lets you choose endpoints. Escape cancels. Drag an endpoint handle to reconnect it. Double-click a connector for properties or a primitive to edit its label.",
    "Use File for New, Open, Save and Export. A stale preview shows the last successful result until the new source renders.",
    "Sources are limited to 65,536 bytes, 4,096 lines and 8,192 bytes per line. Unsupported CSS, frontmatter and configuration remain in the draft with a diagnostic.",
    "Colors accepts #RGB or #RRGGBB. Presets and overrides use a bounded Mermaid JSON init directive. Native nodes support style ID fill, stroke and color.",
    "ER headers use secondaryColor and sectioned Gantt tasks use primaryBorderColor and automatic label contrast. Pie slices, GitGraph branches and Timeline cards use their respective palette keys.",
    "Mindmap indentation defines hierarchy. Branch palettes have up to eight colors, and global edge overrides branch edges. Renderer keys include mindmapRootFill, mindmapRootText, mindmapEdgeColor, mindmapSectionColors, mindmapSectionLabelColors, mindmapSectionLineColors, timelineEventColors, pieColors, gitColors, gitInvColors and gitBranchLabelColors.",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HelpEntry {
    example: HelpExample,
    title: &'static str,
    guidance: &'static str,
}

impl HelpEntry {
    fn actions(self) -> Vec<(&'static str, HelpChoice)> {
        match self.example {
            HelpExample::Color => vec![("Copy color example", HelpChoice::Copy(self.example))],
            HelpExample::Template(template) => vec![
                ("Copy example", HelpChoice::Copy(self.example)),
                ("Open example", HelpChoice::Open(template)),
            ],
        }
    }
}

fn help_entries() -> Vec<HelpEntry> {
    let mut entries = vec![HelpEntry { example: HelpExample::Color, title: "Color example", guidance: "" }];
    for template in DiagramTemplate::ALL {
        let guidance = match template.family() {
            DiagramFamily::Flowchart => "Flowchart: declare nodes and --> edges; native canvas editing is available.",
            DiagramFamily::Mindmap => "Mindmap: indent child nodes beneath their parent.",
            DiagramFamily::Sequence => "Sequence: declare participants and arrow messages.",
            DiagramFamily::Class => "Class: declare classes, members and relationships.",
            DiagramFamily::State => "State: use --> transitions, including [*] start and end.",
            DiagramFamily::EntityRelationship => "ER: use labeled relationship statements.",
            DiagramFamily::Gantt => "Gantt: use sections, dates and task statements.",
            DiagramFamily::Timeline => "Timeline: use time : event lines and optional sections.",
            DiagramFamily::UserJourney => "Journey: use task: score: actors, with scores from 0 to 5.",
            DiagramFamily::Pie => "Pie: use quoted labels and positive values.",
            DiagramFamily::GitGraph => "GitGraph: use commits, branches, checkout and merge.",
            DiagramFamily::Other => "Other Mermaid syntax may be unsupported.",
        };
        let title = if template == DiagramTemplate::Linear { "Flowchart" } else { template.name() };
        let guidance = if matches!(template, DiagramTemplate::Decision | DiagramTemplate::Process) { "" } else { guidance };
        entries.push(HelpEntry { example: HelpExample::Template(template), title, guidance });
    }
    entries
}

#[derive(Clone)]
struct HelpOpening {
    token: Rc<()>,
    receipt: MenuReceipt,
}

#[derive(Default)]
pub(super) struct HelpState(HelpPhase);

#[derive(Default)]
enum HelpPhase {
    #[default]
    Closed,
    Open(HelpOpening),
    Delivering(HelpOpening, HelpChoice),
}

impl HelpState {
    fn opening(&self) -> Option<&HelpOpening> {
        match &self.0 { HelpPhase::Open(opening) => Some(opening), _ => None }
    }

    fn queue(&mut self, token: &Rc<()>, choice: HelpChoice) -> bool {
        let HelpPhase::Open(opening) = &self.0 else { return false; };
        if !Rc::ptr_eq(&opening.token, token) { return false; }
        self.0 = HelpPhase::Delivering(opening.clone(), choice);
        true
    }

    fn take(&mut self, token: &Rc<()>) -> Option<(MenuReceipt, HelpChoice)> {
        if !matches!(&self.0, HelpPhase::Delivering(opening, _) if Rc::ptr_eq(&opening.token, token)) { return None; }
        let HelpPhase::Delivering(opening, choice) = std::mem::take(&mut self.0) else { return None; };
        Some((opening.receipt, choice))
    }
}

fn copy_help_example(backend: &dyn ClipboardBackend, example: HelpExample, current: &dyn Fn() -> bool) -> Result<(), String> {
    external_launch::copy_if_current(backend, example.source(), current)
}

fn open_help_example(document: &mut DiagramDocumentController, template: DiagramTemplate, preset: Option<MermaidTheme>)
    -> Result<TransitionOutcome, DiagramDocumentError>
{
    document.request_template_with_style(template, template_style(preset))
}

fn help_action_button(
    index: usize,
    label: &'static str,
    choice: HelpChoice,
    opening: HelpOpening,
    owner: WeakEntity<DiagramStudio>,
    popover: WeakEntity<PopoverState>,
) -> impl IntoElement {
    Button::new(("diagram-help-action", index)).label(label).accessibility_label(choice.accessible_name()).on_click(move |_, window, app| {
        let token = opening.token.clone();
        let accepted = owner.update(app, |studio, cx| {
            studio.menu_action_current(&opening.receipt, window, cx) && studio.help.queue(&token, choice)
        }).unwrap_or(false);
        if !accepted { return; }
        if popover.update(app, |state, cx| state.dismiss(window, cx)).is_err() {
            let _ = owner.update(app, |studio, _| { studio.help.take(&token); });
            return;
        }
        let owner = owner.clone();
        window.defer(app, move |window, app| {
            let _ = owner.update(app, |studio, cx| {
                if let Some((receipt, choice)) = studio.help.take(&token) {
                    studio.apply_help_choice(&receipt, choice, window, cx);
                }
            });
        });
    })
}

fn help_source_block(index: usize, source: &'static str) -> impl IntoElement {
    let lines = source.split('\n').map(|line| {
        div().whitespace_nowrap().child(if line.is_empty() { " " } else { line })
    });
    div().id(("diagram-help-source", index)).w_full().min_w_0().overflow_x_scroll()
        .child(div().flex().flex_col().font_family("Consolas").text_size(px(12.)).children(lines))
}

fn help_content(
    opening: HelpOpening,
    owner: WeakEntity<DiagramStudio>,
    popover: WeakEntity<PopoverState>,
    width: gpui::Pixels,
    height: gpui::Pixels,
) -> impl IntoElement {
    let mut body = div().id("diagram-help-scroll").flex().flex_col().gap_2()
        .w(width).max_h(height).overflow_y_scroll()
        .child(Label::new("Diagram Studio — Mermaid guide"));
    for (index, paragraph) in HELP_GUIDE.iter().enumerate() {
        body = body.child(Label::new(*paragraph).id(("diagram-help-paragraph", index)).whitespace_normal());
    }
    for (index, entry) in help_entries().into_iter().enumerate() {
        let mut actions = div().flex().gap_1();
        for (action_index, (label, choice)) in entry.actions().into_iter().enumerate() {
            actions = actions.child(help_action_button(index * 2 + action_index, label, choice,
                opening.clone(), owner.clone(), popover.clone()));
        }
        body = body.child(div().id(("diagram-help-entry", index)).flex().flex_col().gap_1()
            .child(Label::new(entry.title).id("diagram-help-entry-title"))
            .when(!entry.guidance.is_empty(), |section| section.child(Label::new(entry.guidance).id("diagram-help-entry-guidance").whitespace_normal()))
            .child(help_source_block(index, entry.example.source())).child(actions));
    }
    div().flex().flex_col().gap_2().child(body).child(
        Button::new("diagram-help-close").label("Close help").on_click(move |_, window, app| {
            let _ = popover.update(app, |state, cx| state.dismiss(window, cx));
        }),
    )
}

const PRESETS: [(Option<MermaidTheme>, &str); 5] = [
    (None, "App default"),
    (Some(MermaidTheme::Default), "Mermaid default"),
    (Some(MermaidTheme::Dark), "Dark"),
    (Some(MermaidTheme::Forest), "Forest"),
    (Some(MermaidTheme::Neutral), "Neutral"),
];

fn choices(kind: DiagramAuthoringKind, preset: Option<MermaidTheme>) -> Vec<(String, Choice)> {
    match kind {
        DiagramAuthoringKind::Visual => VisualAuthoringTemplate::ALL.into_iter()
            .map(|template| (template.name().to_owned(), Choice::Visual(template))).collect(),
        DiagramAuthoringKind::Mermaid => {
            let mut choices: Vec<_> = DiagramTemplate::ALL.into_iter()
                .map(|template| (template.name().to_owned(), Choice::Mermaid(template, preset))).collect();
            for (theme, label) in PRESETS {
                choices.push((label.to_owned(), Choice::Preset(theme)));
            }
            choices
        }
    }
}

fn source_is_current(session_source: Option<&str>, editor_source: &str) -> bool {
    session_source == Some(editor_source)
}

fn template_style(theme: Option<MermaidTheme>) -> Option<MermaidStyle> {
    theme.map(|theme| MermaidStyle { theme: Some(theme), ..Default::default() })
}

#[derive(Clone, Copy)]
struct TemplateInteraction {
    source_composing: bool,
    graph_ready: bool,
    colors_ready: bool,
    structural_capture: bool,
    visual_blocked: bool,
}

impl TemplateInteraction {
    fn allows(self, kind: DiagramAuthoringKind) -> bool {
        !self.source_composing && !self.visual_blocked && (kind != DiagramAuthoringKind::Mermaid
            || self.graph_ready && self.colors_ready && !self.structural_capture)
    }
}

#[derive(Clone)]
struct MenuReceipt {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    native: Option<NativeWindow>,
    host: WindowId,
    editor: Entity<TextareaState>,
    mode: ViewMode,
    kind: DiagramAuthoringKind,
    revision: u64,
    source: Option<Rc<str>>,
    preset: Option<MermaidTheme>,
}

impl MenuReceipt {
    fn current(&self, studio: &DiagramStudio, cx: &App) -> bool {
        self.mount.is_current() && self.mount.matches(&studio.mount)
            && studio.open && self.identity == studio.identity && self.native == studio.native && self.mode == studio.mode
            && self.host == studio.host.window_id() && self.editor == studio.source
            && self.preset == studio.template_preset
            && !studio.busy() && !studio.pending() && studio.template_interaction_allowed(self.kind, cx)
            && studio.document.as_ref().is_some_and(|document| {
                document.authoring_kind() == Some(self.kind)
                    && match self.kind {
                        DiagramAuthoringKind::Visual => document.visual_revision() == Some(self.revision),
                        DiagramAuthoringKind::Mermaid => document.session().is_some_and(|session|
                            session.revision() == self.revision
                                && self.source.as_deref() == Some(session.draft())
                                && source_is_current(Some(session.draft()), studio.source.read(cx).value().as_str())),
                    }
            })
    }
}

impl DiagramStudio {
    fn template_interaction_allowed(&self, kind: DiagramAuthoringKind, cx: &App) -> bool {
        TemplateInteraction {
            source_composing: self.source.read(cx).has_active_composition(),
            graph_ready: self.mermaid_graph_rehost_ready(cx),
            colors_ready: self.mermaid_colors_rehost_ready(cx),
            structural_capture: self.editor_camera.structural_capture_active(),
            visual_blocked: self.visual.template_interaction_blocked(),
        }.allows(kind)
    }

    fn template_receipt(&self, cx: &App) -> Option<MenuReceipt> {
        if !self.open || self.busy() || self.pending() { return None; }
        let document = self.document.as_ref()?;
        let kind = document.authoring_kind()?;
        if !self.template_interaction_allowed(kind, cx) { return None; }
        let revision = match kind {
            DiagramAuthoringKind::Visual => document.visual_revision()?,
            DiagramAuthoringKind::Mermaid => {
                let session = document.session()?;
                if !source_is_current(Some(session.draft()), self.source.read(cx).value().as_str()) { return None; }
                session.revision()
            }
        };
        Some(MenuReceipt { mount: self.mount.clone(), identity: self.identity.clone(), native: self.native,
            host: self.host.window_id(), editor: self.source.clone(),
            mode: self.mode, kind, revision, preset: self.template_preset,
            source: (kind == DiagramAuthoringKind::Mermaid).then(|| Rc::<str>::from(self.source.read(cx).value().as_str())) })
    }

    fn menu_action_current(&self, receipt: &MenuReceipt, window: &mut Window, cx: &mut App) -> bool {
        receipt.current(self, cx) && window.window_handle().window_id() == receipt.host
            && self.input_owner_current(window, cx) && !window.has_active_prompt()
    }

    fn finish_template_transition(&mut self, result: Result<TransitionOutcome, DiagramDocumentError>, window: &mut Window, cx: &mut Context<Self>) {
        match result {
            Ok(TransitionOutcome::Applied) => self.install_document(true, window, cx),
            Ok(_) => { self.publish_viewer(cx); cx.notify(); }
            Err(error) => { self.message = Some(error.to_string()); cx.notify(); }
        }
    }

    fn apply_template_choice(&mut self, receipt: &MenuReceipt, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menu_action_current(receipt, window, cx) { return; }
        if let Choice::Preset(preset) = choice {
            if receipt.kind == DiagramAuthoringKind::Mermaid {
                self.template_preset = preset;
                cx.notify();
            }
            return;
        }
        // Template selection never creates a source edit. The source observer
        // owns user edits, and the receipt requires that it has caught up.
        if !self.settle_visual_properties(cx) { return; }
        let Some(document) = self.document.as_mut() else { return; };
        let result = match choice {
            Choice::Mermaid(template, theme) if receipt.kind == DiagramAuthoringKind::Mermaid && theme == receipt.preset =>
                document.request_template_with_style(template, template_style(theme)),
            Choice::Visual(template) if receipt.kind == DiagramAuthoringKind::Visual => document.request_visual_template(template),
            _ => return,
        };
        self.finish_template_transition(result, window, cx);
    }

    fn apply_help_choice(&mut self, receipt: &MenuReceipt, choice: HelpChoice, window: &mut Window, cx: &mut Context<Self>) {
        if !self.menu_action_current(receipt, window, cx) { return; }
        match choice {
            HelpChoice::Copy(example) => {
                let (Some(native), Some(root)) = (self.native, self.root.upgrade()) else { return; };
                let visibility = root.read(cx).root_visibility.clone();
                let revision = visibility.request_revision.load(Ordering::Acquire);
                let mount = self.mount.clone();
                let admission = self.admission.clone();
                let popout = self.popout;
                let current = || mount.is_current() && !admission.is_fenced()
                    && visibility.request_revision.load(Ordering::Acquire) == revision
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&visibility, revision, Some(native), popout);
                let result = copy_help_example(&ArboardClipboardBackend, example, &current);
                if !current() { return; }
                self.message = Some(match result { Ok(()) => "Example copied.".into(), Err(error) => error });
                cx.notify();
            }
            HelpChoice::Open(template) => {
                if !self.settle_visual_properties(cx) { return; }
                let Some(document) = self.document.as_mut() else { return; };
                let result = open_help_example(document, template, receipt.preset);
                self.finish_template_transition(result, window, cx);
            }
        }
    }

    pub(super) fn help_examples_menu(&self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let available = self.template_receipt(cx).is_some();
        let opening = self.help.opening().cloned();
        let owner = cx.weak_entity();
        let open_owner = owner.clone();
        let mount = self.mount.clone();
        let enabled = !locked && available;
        let popover = Popover::new(SharedString::from(format!("diagram-help-popover-{}", mount.generation())))
            .trigger(self.jump.bind(Button::new("diagram-studio-help").label("Help").disabled(!enabled), "help", enabled, cx))
            .overlay_closable(true)
            .open(opening.is_some())
            .on_open_change(move |open, window, app| {
                let _ = open_owner.update(app, |studio, cx| {
                    if !mount.is_current() || !studio.mount.matches(&mount) || window.window_handle().window_id() != studio.host.window_id() { return; }
                    if *open {
                        studio.help = HelpState::default();
                        if !locked && studio.input_owner_current(window, cx) && !window.has_active_prompt()
                            && let Some(receipt) = studio.template_receipt(cx)
                        {
                            studio.help.0 = HelpPhase::Open(HelpOpening { token: Rc::new(()), receipt });
                        }
                    } else if matches!(&studio.help.0, HelpPhase::Open(_)) {
                        studio.help = HelpState::default();
                    }
                    cx.notify();
                });
            })
            .content(move |_, window, cx| {
                let Some(opening) = opening.clone() else { return div().into_any_element(); };
                let viewport = window.viewport_size();
                let width = (viewport.width - px(32.)).max(px(80.)).min(px(480.));
                let height = (viewport.height - px(100.)).max(px(80.)).min(px(560.));
                help_content(opening, owner.clone(), cx.weak_entity(), width, height).into_any_element()
            });
        self.jump.wrap(popover, "help", "Help", 29, enabled, cx)
    }

    pub(super) fn template_menu(&self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let receipt = self.template_receipt(cx);
        let owner = cx.weak_entity();
        let enabled = !locked && receipt.is_some();
        let menu = self.jump.bind(Button::new("diagram-studio-templates"), "templates", enabled, cx).label("Templates").disabled(!enabled)
            .dropdown_menu(move |mut menu, _, _| {
                if let Some(receipt) = &receipt {
                    for (label, choice) in choices(receipt.kind, receipt.preset) {
                        if choice == Choice::Preset(None) {
                            menu = menu.separator().item(PopupMenuItem::label("Preset for new templates"));
                        }
                        let receipt = receipt.clone();
                        let owner = owner.clone();
                        let item = PopupMenuItem::new(label);
                        let item = if let Choice::Preset(theme) = choice { item.checked(theme == receipt.preset) } else { item };
                        menu = menu.item(item.on_click(move |_, window, app| {
                            let receipt = receipt.clone();
                            let owner = owner.clone();
                            window.defer(app, move |window, app| {
                                let _ = owner.update(app, |studio, cx| studio.apply_template_choice(&receipt, choice, window, cx));
                            });
                        }));
                    }
                }
                menu
            });
        self.jump.wrap(menu, "templates", "Templates", 28, enabled, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::clipboard_modify::clipboard::ClipboardError;
    use multi_launcher::diagram::{DiagramSourceCopy, DiagramSourceCopyOrigin};
    use std::sync::Mutex;

    #[derive(Default)]
    struct HelpClipboard(Mutex<String>);

    impl ClipboardBackend for HelpClipboard {
        fn read_text(&self) -> Result<String, ClipboardError> { Ok(self.0.lock().unwrap().clone()) }
        fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
            *self.0.lock().unwrap() = text.to_owned();
            Ok(())
        }
        fn write_text_acquired_if(&self, text: &str, current: &dyn Fn() -> bool) -> Result<bool, ClipboardError> {
            self.write_text_if(text, current)
        }
    }

    #[::core::prelude::v1::test]
    fn help_copies_each_unstyled_canonical_example_and_rejects_revocation() {
        let clipboard = HelpClipboard::default();
        let entries = help_entries();
        assert_eq!(entries.len(), 1 + DiagramTemplate::ALL.len());
        assert_eq!(entries[0].example, HelpExample::Color);
        assert_eq!(entries[0].actions(), vec![("Copy color example", HelpChoice::Copy(HelpExample::Color))]);
        copy_help_example(&clipboard, HelpExample::Color, &|| true).unwrap();
        assert_eq!(clipboard.read_text().unwrap(), HELP_COLOR_EXAMPLE);
        assert!(multi_launcher::diagram::parse_mermaid(HELP_COLOR_EXAMPLE).is_ok());
        for (index, template) in DiagramTemplate::ALL.into_iter().enumerate() {
            let entry = entries[index + 1];
            assert_eq!(entry.example, HelpExample::Template(template));
            assert_eq!(entry.title, if template == DiagramTemplate::Linear { "Flowchart" } else { template.name() });
            assert_eq!(entry.guidance.is_empty(), matches!(template, DiagramTemplate::Decision | DiagramTemplate::Process));
            assert_eq!(entry.actions(), vec![
                ("Copy example", HelpChoice::Copy(HelpExample::Template(template))),
                ("Open example", HelpChoice::Open(template)),
            ]);
            assert_eq!(HelpChoice::Copy(entry.example).accessible_name(), format!("Copy {} example", template.name()));
            assert_eq!(HelpChoice::Open(template).accessible_name(), format!("Open {} example", template.name()));
            copy_help_example(&clipboard, HelpExample::Template(template), &|| true).unwrap();
            assert_eq!(clipboard.read_text().unwrap(), template.source());
        }
        let prior = clipboard.read_text().unwrap();
        assert!(copy_help_example(&clipboard, HelpExample::Color, &|| false).is_err());
        assert_eq!(clipboard.read_text().unwrap(), prior);
    }

    #[::core::prelude::v1::test]
    fn help_open_uses_the_captured_preset_and_dirty_decision_from_either_kind() {
        let mut document = DiagramDocumentController::new();
        document.request_visual_template(VisualAuthoringTemplate::Architecture).unwrap();
        assert_eq!(document.authoring_kind(), Some(DiagramAuthoringKind::Visual));
        assert!(document.is_dirty());
        assert_eq!(open_help_example(&mut document, DiagramTemplate::Decision, Some(MermaidTheme::Dark)).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.authoring_kind(), Some(DiagramAuthoringKind::Visual));
        assert_eq!(open_help_example(&mut document, DiagramTemplate::Decision, Some(MermaidTheme::Dark)).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Discard).unwrap(), TransitionOutcome::Applied);
        assert_eq!(document.authoring_kind(), Some(DiagramAuthoringKind::Mermaid));
        assert_eq!(multi_launcher::diagram::mermaid_source_style(document.session().unwrap().draft()).unwrap().theme, Some(MermaidTheme::Dark));

        let edited = "flowchart TD\nA --> B\n";
        document.replace_source(edited).unwrap();
        assert_eq!(open_help_example(&mut document, DiagramTemplate::Sequence, Some(MermaidTheme::Forest)).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.session().unwrap().draft(), edited);
        assert_eq!(open_help_example(&mut document, DiagramTemplate::Sequence, Some(MermaidTheme::Forest)).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Discard).unwrap(), TransitionOutcome::Applied);
        let source = document.session().unwrap().draft();
        assert_eq!(multi_launcher::diagram::mermaid_source_style(source).unwrap().theme, Some(MermaidTheme::Forest));
        assert!(source.contains("sequenceDiagram"));
    }

    #[::core::prelude::v1::test]
    fn template_admission_and_late_choice_share_composition_and_capture_guards() {
        let ready = TemplateInteraction {
            source_composing: false, graph_ready: true, colors_ready: true,
            structural_capture: false, visual_blocked: false,
        };
        assert!(ready.allows(DiagramAuthoringKind::Mermaid));
        for changed in [
            TemplateInteraction { source_composing: true, ..ready },
            TemplateInteraction { graph_ready: false, ..ready },
            TemplateInteraction { colors_ready: false, ..ready },
            TemplateInteraction { structural_capture: true, ..ready },
            TemplateInteraction { visual_blocked: true, ..ready },
        ] {
            assert!(!changed.allows(DiagramAuthoringKind::Mermaid));
        }
        assert!(TemplateInteraction { graph_ready: false, colors_ready: false, structural_capture: true, ..ready }
            .allows(DiagramAuthoringKind::Visual));
        assert!(!TemplateInteraction { visual_blocked: true, ..ready }.allows(DiagramAuthoringKind::Visual));
    }

    #[::core::prelude::v1::test]
    fn menu_exposes_all_canonical_templates_and_presets() {
        let mermaid = choices(DiagramAuthoringKind::Mermaid, Some(MermaidTheme::Dark));
        assert_eq!(mermaid.len(), DiagramTemplate::ALL.len() + 5);
        for (index, template) in DiagramTemplate::ALL.into_iter().enumerate() {
            assert_eq!(mermaid[index].0, template.name());
            assert_eq!(mermaid[index].1, Choice::Mermaid(template, Some(MermaidTheme::Dark)));
            let mut document = DiagramDocumentController::new();
            assert_eq!(document.request_template_with_style(template, None).unwrap(), TransitionOutcome::Applied);
            assert_eq!(document.session().unwrap().draft(), template.source());
        }
        let visual = choices(DiagramAuthoringKind::Visual, None);
        assert_eq!(visual.len(), VisualAuthoringTemplate::ALL.len());
        for (index, template) in VisualAuthoringTemplate::ALL.into_iter().enumerate() {
            assert_eq!(visual[index].0, template.name());
            assert_eq!(visual[index].1, Choice::Visual(template));
            let mut document = DiagramDocumentController::new();
            assert_eq!(document.request_visual_template(template).unwrap(), TransitionOutcome::Applied);
            assert!(document.visual_scene().is_some());
        }
    }

    #[::core::prelude::v1::test]
    fn dark_preset_is_applied_to_created_mermaid_source() {
        let mut document = DiagramDocumentController::new();
        let style = MermaidStyle { theme: Some(MermaidTheme::Dark), ..Default::default() };
        assert_eq!(document.request_template_with_style(DiagramTemplate::Decision, Some(style)).unwrap(), TransitionOutcome::Applied);
        let source = document.session().unwrap().draft();
        assert!(source.contains("\"theme\":\"dark\""));
        assert!(source.contains("Decision"));
    }

    #[::core::prelude::v1::test]
    fn all_template_presets_are_choices_for_future_documents() {
        for (theme, label) in PRESETS {
            let menu = choices(DiagramAuthoringKind::Mermaid, theme);
            for (index, (preset, name)) in PRESETS.into_iter().enumerate() {
                assert_eq!(menu[DiagramTemplate::ALL.len() + index], (name.to_owned(), Choice::Preset(preset)));
            }
            assert!(menu.iter().take(DiagramTemplate::ALL.len()).all(|(_, choice)| {
                matches!(choice, Choice::Mermaid(_, selected) if *selected == theme)
            }), "{label}");
            let mut document = DiagramDocumentController::new();
            assert_eq!(document.request_template_with_style(DiagramTemplate::Decision, template_style(theme)).unwrap(), TransitionOutcome::Applied);
            let source = document.session().unwrap().draft();
            assert_eq!(multi_launcher::diagram::mermaid_source_style(source).unwrap().theme, theme);
        }
    }

    #[::core::prelude::v1::test]
    fn an_unobserved_source_edit_blocks_template_selection_until_synchronized() {
        let mut document = DiagramDocumentController::new();
        let initial = "flowchart TD\nA --> B\n";
        let edited = "flowchart TD\nA --> C\n";
        document.replace_source(initial).unwrap();
        let revision = document.session().unwrap().revision();
        assert!(!source_is_current(Some(document.session().unwrap().draft()), edited));
        assert_eq!(document.session().unwrap().revision(), revision);
        assert!(document.replace_source(edited).unwrap());
        assert!(source_is_current(Some(document.session().unwrap().draft()), edited));
        let theme = Some(MermaidTheme::Dark);
        assert_eq!(document.request_template_with_style(DiagramTemplate::Decision, template_style(theme)).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.session().unwrap().draft(), edited);
        assert_eq!(document.request_template_with_style(DiagramTemplate::Decision, template_style(theme)).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Discard).unwrap(), TransitionOutcome::Applied);
        assert_eq!(multi_launcher::diagram::mermaid_source_style(document.session().unwrap().draft()).unwrap().theme, theme);
    }

    #[::core::prelude::v1::test]
    fn saving_a_dirty_document_applies_the_captured_template_theme() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("original.mld");
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart TD\nA --> B\n").unwrap();
        document.save_as(&path).unwrap();
        let edited = "flowchart TD\nA --> C\n";
        document.replace_source(edited).unwrap();
        assert_eq!(document.request_template_with_style(DiagramTemplate::Decision, template_style(Some(MermaidTheme::Dark))).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Save).unwrap(), TransitionOutcome::Applied);
        let saved = multi_launcher::diagram::decode_session(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved.draft(), edited);
        assert_eq!(multi_launcher::diagram::mermaid_source_style(document.session().unwrap().draft()).unwrap().theme, Some(MermaidTheme::Dark));
    }

    #[::core::prelude::v1::test]
    fn linked_template_cancel_and_save_as_preserve_original_until_applied() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("original.mld");
        let origin = DiagramSourceCopyOrigin::fresh();
        let mut document = DiagramDocumentController::new();
        let copy = DiagramSourceCopy::new("flowchart TD\nA --> B\n").unwrap().with_origin(origin.clone());
        assert_eq!(document.request_source_copy(copy).unwrap(), TransitionOutcome::Applied);
        let original = document.session().unwrap().draft().to_owned();
        assert_eq!(document.request_visual_template(VisualAuthoringTemplate::Architecture).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.source_copy_origin(), Some(&origin));
        assert_eq!(document.resolve_pending(TransitionDecision::Cancel).unwrap(), TransitionOutcome::Cancelled);
        assert_eq!(document.session().unwrap().draft(), original);
        assert_eq!(document.source_copy_origin(), Some(&origin));
        assert_eq!(document.request_template(DiagramTemplate::Decision).unwrap(), TransitionOutcome::DecisionRequired);
        assert_eq!(document.resolve_pending(TransitionDecision::Save).unwrap_err().to_string(),
            DiagramDocumentError::SaveAsRequired.to_string());
        assert_eq!(document.resolve_pending_save_as(&path).unwrap(), TransitionOutcome::Applied);
        assert!(path.exists());
        assert_eq!(document.session().unwrap().draft(), DiagramTemplate::Decision.source());
        assert!(document.source_copy_origin().is_none());
    }
}
