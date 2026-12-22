//! Template selection uses the same document transition owner as New and Open.
use super::*;
use multi_launcher::diagram::{DiagramTemplate, MermaidStyle, MermaidTheme, VisualAuthoringTemplate};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Mermaid(DiagramTemplate, Option<MermaidTheme>),
    Visual(VisualAuthoringTemplate),
    Preset(Option<MermaidTheme>),
}

fn choices(kind: DiagramAuthoringKind, preset: Option<MermaidTheme>) -> Vec<(String, Choice)> {
    match kind {
        DiagramAuthoringKind::Visual => VisualAuthoringTemplate::ALL.into_iter()
            .map(|template| (template.name().to_owned(), Choice::Visual(template))).collect(),
        DiagramAuthoringKind::Mermaid => {
            let mut choices: Vec<_> = DiagramTemplate::ALL.into_iter()
                .map(|template| (template.name().to_owned(), Choice::Mermaid(template, preset))).collect();
            for (theme, label) in [(None, "App default"), (Some(MermaidTheme::Default), "Mermaid default"),
                (Some(MermaidTheme::Dark), "Dark"), (Some(MermaidTheme::Forest), "Forest"),
                (Some(MermaidTheme::Neutral), "Neutral")] {
                let selected = if theme == preset { " ✓" } else { "" };
                choices.push((format!("Preset for new templates · {label}{selected}"), Choice::Preset(theme)));
            }
            choices
        }
    }
}

#[derive(Clone)]
struct MenuReceipt {
    mount: utility_mount::MountReceipt,
    identity: RenderDocumentIdentity,
    native: Option<NativeWindow>,
    mode: ViewMode,
    kind: DiagramAuthoringKind,
    revision: u64,
    source: Option<String>,
    preset: Option<MermaidTheme>,
}

impl MenuReceipt {
    fn current(&self, studio: &DiagramStudio, cx: &App) -> bool {
        self.mount.is_current() && self.mount.matches(&studio.mount)
            && self.identity == studio.identity && self.native == studio.native && self.mode == studio.mode
            && self.preset == studio.template_preset
            && studio.document.as_ref().is_some_and(|document| {
                document.authoring_kind() == Some(self.kind)
                    && match self.kind {
                        DiagramAuthoringKind::Visual => document.visual_revision() == Some(self.revision),
                        DiagramAuthoringKind::Mermaid => document.session().is_some_and(|session|
                            session.revision() == self.revision
                                && self.source.as_deref() == Some(studio.source.read(cx).value().as_str())),
                    }
            })
    }
}

impl DiagramStudio {
    fn template_receipt(&self, cx: &App) -> Option<MenuReceipt> {
        if self.visual.template_interaction_blocked() || self.source.read(cx).has_active_composition() { return None; }
        let document = self.document.as_ref()?;
        let kind = document.authoring_kind()?;
        let revision = match kind {
            DiagramAuthoringKind::Visual => document.visual_revision()?,
            DiagramAuthoringKind::Mermaid => document.session()?.revision(),
        };
        Some(MenuReceipt { mount: self.mount.clone(), identity: self.identity.clone(), native: self.native,
            mode: self.mode, kind, revision, preset: self.template_preset,
            source: (kind == DiagramAuthoringKind::Mermaid).then(|| self.source.read(cx).value().to_string()) })
    }

    fn apply_template_choice(&mut self, receipt: &MenuReceipt, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        if !receipt.current(self, cx) || !self.input_owner_current(window, cx) || window.has_active_prompt()
            || self.busy() || self.pending() || self.visual.template_interaction_blocked() || self.source.read(cx).has_active_composition()
            || !self.settle_visual_properties(cx) || !self.sync_source(cx) { return; }
        if let Choice::Preset(preset) = choice {
            if receipt.kind == DiagramAuthoringKind::Mermaid {
                self.template_preset = preset;
                cx.notify();
            }
            return;
        }
        let Some(document) = self.document.as_mut() else { return; };
        let result = match choice {
            Choice::Mermaid(template, theme) if receipt.kind == DiagramAuthoringKind::Mermaid =>
                document.request_template_with_style(template, theme.map(|theme| MermaidStyle { theme: Some(theme), ..Default::default() })),
            Choice::Visual(template) if receipt.kind == DiagramAuthoringKind::Visual => document.request_visual_template(template),
            _ => return,
        };
        match result {
            Ok(TransitionOutcome::Applied) => self.install_document(true, window, cx),
            Ok(_) => { self.publish_viewer(cx); cx.notify(); }
            Err(error) => { self.message = Some(error.to_string()); cx.notify(); }
        }
    }

    pub(super) fn template_menu(&self, locked: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let receipt = self.template_receipt(cx);
        let owner = cx.weak_entity();
        Button::new("diagram-studio-templates").label("Templates").disabled(locked || receipt.is_none())
            .dropdown_menu(move |mut menu, _, _| {
                if let Some(receipt) = &receipt {
                    for (label, choice) in choices(receipt.kind, receipt.preset) {
                        let receipt = receipt.clone();
                        let owner = owner.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, app| {
                            let receipt = receipt.clone();
                            let owner = owner.clone();
                            window.defer(app, move |window, app| {
                                let _ = owner.update(app, |studio, cx| studio.apply_template_choice(&receipt, choice, window, cx));
                            });
                        }));
                    }
                }
                menu
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::diagram::{DiagramSourceCopy, DiagramSourceCopyOrigin};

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
