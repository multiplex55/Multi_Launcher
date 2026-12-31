use super::*;
use multi_launcher::mkmacro::{
    editor_mutation::{insert_fragment, InsertionAnchor}, MkCoordinateTarget, MkErrorPolicy,
    MkImageRef, MkMouseMovePayload, MkPoint, MkWindowMatcher, MkWindowPayload, SearchRegion,
};

#[derive(Clone)]
enum Activation {
    FinalRegion,
    Matcher(MkWindowMatcher),
}

#[derive(Clone, Default)]
pub(super) struct Queue {
    activation: Option<Activation>,
    smooth: bool,
}

/// Related rows are authored only after the main action has passed validation.
/// The caller publishes the document containing all rows in one operation.
#[derive(Clone, Default)]
pub(in crate::gpui_frontend::mkmacro) struct RelatedActions {
    activation: Option<MkWindowMatcher>,
    smooth: bool,
}

fn matcher(region: &SearchRegion) -> Option<MkWindowMatcher> {
    match region {
        SearchRegion::Window { matcher } | SearchRegion::ClientArea { matcher } => Some(matcher.clone()),
        _ => None,
    }
}

fn direct_region(action: &MkAction) -> Option<&SearchRegion> {
    match action {
        MkAction::ImageFind(p) | MkAction::ImageClick(p) => Some(&p.region),
        MkAction::OcrFindText(p) => Some(&p.search.region),
        MkAction::OcrClickText(p) => Some(&p.search.region),
        MkAction::OcrReadText(p) => Some(&p.region),
        _ => None,
    }
}

fn managed(image: &MkImageRef, assets: &[MkImageRef]) -> bool {
    !image.is_empty() && assets.contains(image)
}

impl Queue {
    pub(super) fn resolve(&self, action: &MkAction, assets: &[MkImageRef]) -> Result<RelatedActions, String> {
        let activation = match &self.activation {
            None => None,
            Some(Activation::FinalRegion) => Some(direct_region(action).and_then(matcher)
                .ok_or("The search no longer uses a window. Cancel the queued activation or choose a window region.")?),
            Some(Activation::Matcher(value)) if matches!(action,
                MkAction::If(_) | MkAction::WhileStart { .. } | MkAction::WaitUntil { .. }
            ) => Some(value.clone()),
            Some(Activation::Matcher(_)) => return Err("The condition changed. Cancel the queued activation.".into()),
        };
        if self.smooth {
            let MkAction::ImageFind(payload) = action else {
                return Err("The image search changed. Cancel the queued smooth move.".into());
            };
            if !managed(&payload.image, assets) {
                return Err("Select an available managed image before applying the queued smooth move.".into());
            }
        }
        Ok(RelatedActions { activation, smooth: self.smooth })
    }

    fn any(&self) -> bool { self.activation.is_some() || self.smooth }
}

fn step(action: MkAction) -> MkStep {
    MkStep {
        id: 0, enabled: true, breakpoint: false, repeat: 1, delay_after_ms: 0,
        on_error: MkErrorPolicy::Stop, metadata: Default::default(), action,
    }
}

impl RelatedActions {
    pub(super) fn is_empty(&self) -> bool {
        self.activation.is_none() && !self.smooth
    }

    pub(in crate::gpui_frontend::mkmacro) fn insert(
        &self, document: &mut MkMacroDocument, macro_id: u64, anchor_id: u64,
    ) -> Result<(), String> {
        if self.is_empty() { return Ok(()); }
        let mut owners = document.macros.iter_mut().filter(|item| item.id == macro_id && item.id != 0);
        let owner = owners.next().ok_or("The macro for the related actions no longer exists.")?;
        if owners.next().is_some() { return Err("The macro for the related actions is ambiguous.".into()); }
        let mut anchors = owner.steps.iter().filter(|s| s.id == anchor_id && s.id != 0);
        let anchor = anchors.next().ok_or("The search step no longer exists.")?;
        if anchors.next().is_some() { return Err("The search step is ambiguous.".into()); }
        let image = if self.smooth {
            match &anchor.action {
                MkAction::ImageFind(p) if !p.image.is_empty() => Some(p.image.clone()),
                _ => return Err("The search step cannot supply a smooth-move target.".into()),
            }
        } else { None };
        let mut candidate = owner.steps.clone();
        if let Some(matcher) = &self.activation {
            let row = step(MkAction::WindowActivate(MkWindowPayload { matcher: matcher.clone(), wait: None }));
            insert_fragment(&mut candidate, &[row], InsertionAnchor::Before(anchor_id))
                .map_err(|e| e.to_string())?;
        }
        if let Some(image) = image {
            let row = step(MkAction::MouseMove(MkMouseMovePayload {
                target: MkCoordinateTarget::Image { image, offset: MkPoint { x: 0, y: 0 } },
                duration_ms: 500,
            }));
            insert_fragment(&mut candidate, &[row], InsertionAnchor::After(anchor_id))
                .map_err(|e| e.to_string())?;
        }
        owner.steps = candidate;
        Ok(())
    }
}

impl Pane {
    pub(super) fn queue_activation_region(&mut self, region: SearchRegion, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive(cx) || !self.in_host(window) || window.has_active_dialog(cx)
            || window.has_active_prompt() || self.review.is_some() || self.composing_editor_input(cx) { return; }
        let Some(matcher) = matcher(&region) else { return; };
        let Some(editor) = self.editor.as_mut().filter(|editor| matches!(editor.payload,
            action_draft::Payload::If(_) | action_draft::Payload::While(_) | action_draft::Payload::WaitUntil { .. }
        )) else { return; };
        editor.related.activation = Some(Activation::Matcher(matcher));
        editor.error = None;
        cx.notify();
    }

    pub(super) fn visual_related_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        if self.review.is_some() { return Empty.into_any_element(); }
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let enabled = self.interactive(cx);
        let window_region = editor.fields.get(4).is_some_and(|field| {
            matches!(field.read(cx).value().as_str(), "Window" | "Client Area")
        });
        let find = matches!(editor.payload, action_draft::Payload::Image { kind: action_draft::Kind::ImageFind, .. });
        let visual = matches!(editor.payload, action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. });
        let available = editor.fields.get(10).and_then(|field| MkImageRef::new(field.read(cx).value().as_str()).ok())
            .is_some_and(|image| managed(&image, &self.image_assets));
        let mut controls = div().id("mkmacro-related-actions").flex().flex_col().gap_1();
        if find {
            let mount = mount.clone();
            controls = controls.child(Button::new("mkmacro-queue-smooth-move").label("Add Smooth Mouse Move to Result")
                .small().disabled(!enabled || !available).on_click(cx.listener(move |pane, _, window, cx| {
                    if !pane.related_input_current(draft, &mount, window, cx) { return; }
                    let Some(editor) = pane.editor.as_mut() else { return; };
                    if !matches!(editor.payload, action_draft::Payload::Image { kind: action_draft::Kind::ImageFind, .. }) { return; }
                    let Some(image) = editor.fields.get(10).and_then(|f| MkImageRef::new(f.read(cx).value().as_str()).ok()) else { return; };
                    if !managed(&image, &pane.image_assets) { return; }
                    editor.related.smooth = true;
                    editor.error = None;
                    cx.notify();
                })));
            if !available { controls = controls.child(Label::new("Select a valid reference image to enable the smooth-move shortcut.").id("mkmacro-smooth-move-help")); }
        }
        if visual && window_region {
            controls = controls.child(Button::new("mkmacro-queue-activation").label("Add Activate Window Before")
                .small().disabled(!enabled).on_click(cx.listener(move |pane, _, window, cx| {
                    if !pane.related_input_current(draft, &mount, window, cx) { return; }
                    let Some(editor) = pane.editor.as_mut() else { return; };
                    if !matches!(editor.payload, action_draft::Payload::Image { .. } | action_draft::Payload::Ocr { .. })
                        || !editor.fields.get(4).is_some_and(|f| matches!(f.read(cx).value().as_str(), "Window" | "Client Area")) { return; }
                    editor.related.activation = Some(Activation::FinalRegion);
                    editor.error = None;
                    cx.notify();
                })));
        }
        controls.into_any_element()
    }

    fn related_input_current(&self, draft: EntityId, mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.review.is_none() && self.interactive(cx) && self.in_host(window)
            && mount.is_current() && mount.matches(&self.mount)
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !self.composing_editor_input(cx)
            && self.editor.as_ref().is_some_and(|editor| editor.comment.entity_id() == draft)
    }

    pub(super) fn related_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editor = self.editor.as_ref().filter(|editor| editor.related.any())?;
        let draft = editor.comment.entity_id();
        let mount = self.mount.clone();
        let mut form = div().id("mkmacro-related-queue").flex().flex_col().gap_1();
        if editor.related.activation.is_some() {
            form = form.child(Label::new("Queued: Activate Window before this action.").id("mkmacro-activation-queued"));
        }
        if editor.related.smooth {
            form = form.child(Label::new("Queued: Smooth Mouse Move after this action.").id("mkmacro-smooth-queued"));
        }
        form = form.child(Button::new("mkmacro-cancel-related").label("Cancel queued actions").small()
            .disabled(!self.interactive(cx)).on_click(cx.listener(move |pane, _, window, cx| {
                if !pane.related_input_current(draft, &mount, window, cx) { return; }
                if let Some(editor) = pane.editor.as_mut() { editor.related = Queue::default(); editor.error = None; }
                cx.notify();
            })));
        Some(form.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image_action(region: SearchRegion) -> MkAction {
        let MkAction::ImageFind(mut payload) = action_draft::Kind::ImageFind.default_action() else { unreachable!() };
        payload.image = MkImageRef::new("target.png").unwrap();
        payload.region = region;
        MkAction::ImageFind(payload)
    }

    fn document(action: MkAction) -> MkMacroDocument {
        let mut document: MkMacroDocument = serde_json::from_value(serde_json::json!({
            "macros": [{"id": 1, "name": "Owner"}]
        })).unwrap();
        document.macros[0].steps = [20, 10, 30].into_iter().map(|id| {
            let mut row = step(action.clone());
            row.id = id;
            row
        }).collect();
        document
    }

    #[::core::prelude::v1::test]
    fn related_rows_use_final_image_and_preserve_anchor_order_and_ids() {
        let matcher = MkWindowMatcher { title: Some("Editor".into()), ..Default::default() };
        let action = image_action(SearchRegion::ClientArea { matcher: matcher.clone() });
        let assets = [MkImageRef::new("target.png").unwrap()];
        let queue = Queue { activation: Some(Activation::FinalRegion), smooth: true };
        let related = queue.resolve(&action, &assets).unwrap();
        let mut doc = document(action.clone());
        let old = doc.macros[0].steps.clone();
        related.insert(&mut doc, 1, 10).unwrap();
        let rows = &doc.macros[0].steps;
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0], old[0]);
        assert_eq!(rows[2], old[1]);
        assert_eq!(rows[4], old[2]);
        assert!(matches!(&rows[1].action, MkAction::WindowActivate(p) if p.matcher == matcher && p.wait.is_none()));
        assert!(matches!(&rows[3].action, MkAction::MouseMove(p) if p.duration_ms == 500
            && p.target == MkCoordinateTarget::Image { image: assets[0].clone(), offset: MkPoint { x: 0, y: 0 } }));
        for row in [&rows[1], &rows[3]] {
            assert_ne!(row.id, 0);
            assert!(!old.iter().any(|existing| existing.id == row.id));
            assert!(row.enabled && !row.breakpoint && row.repeat == 1 && row.delay_after_ms == 0);
            assert_eq!(row.on_error, MkErrorPolicy::Stop);
        }
        assert_ne!(rows[1].id, rows[3].id);
    }

    #[::core::prelude::v1::test]
    fn cancel_and_invalid_requests_never_mutate_the_document() {
        let action = image_action(SearchRegion::Desktop);
        let mut doc = document(action.clone());
        let before = doc.clone();
        let cancelled = Queue::default().resolve(&action, &[]).unwrap();
        cancelled.insert(&mut doc, 1, 10).unwrap();
        assert_eq!(doc, before);
        let activation = Queue { activation: Some(Activation::FinalRegion), smooth: false };
        assert!(activation.resolve(&action, &[]).is_err());
        let smooth = Queue { activation: None, smooth: true };
        assert!(smooth.resolve(&action, &[]).is_err());
        let related = smooth.resolve(&action, &[MkImageRef::new("target.png").unwrap()]).unwrap();
        assert!(related.insert(&mut doc, 2, 10).is_err());
        assert!(related.insert(&mut doc, 1, 99).is_err());
        assert_eq!(doc, before);
        let duplicate = doc.macros[0].steps[1].clone();
        doc.macros[0].steps.push(duplicate);
        let ambiguous = doc.clone();
        assert!(related.insert(&mut doc, 1, 10).is_err());
        assert_eq!(doc, ambiguous);
    }

    #[::core::prelude::v1::test]
    fn nested_activation_retains_the_clicked_matcher() {
        let matcher = MkWindowMatcher { process: Some("example.exe".into()), ..Default::default() };
        let queue = Queue { activation: Some(Activation::Matcher(matcher.clone())), smooth: false };
        let condition = action_draft::Kind::If.default_action();
        let related = queue.resolve(&condition, &[]).unwrap();
        assert_eq!(related.activation, Some(matcher));
        assert!(queue.resolve(&image_action(SearchRegion::Desktop), &[]).is_err());
    }
}
