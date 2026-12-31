use super::*;
use action_draft::{CLICK_PROCESS, CLICK_X, CLICK_Y, ClickTarget};
use multi_launcher::mkmacro::{MkValueType, authoring_analysis::VariableValueType};

impl Pane {
    pub(super) fn coordinate_reference_fields(
        &self, target: ClickTarget, start: usize, enabled: bool, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !matches!(target, ClickTarget::Variable | ClickTarget::Image | ClickTarget::Pixel) {
            return None;
        }
        let editor = self.editor.as_ref()?;
        let fields = editor.fields.get(start..start + action_draft::COORDINATE_FIELD_COUNT)?;
        let mut form = div().id(("mkmacro-coordinate-reference", start as u64))
            .flex().flex_col().items_start().gap_1();
        match target {
            ClickTarget::Variable => {
                form = form.child(Self::click_input(fields, CLICK_PROCESS, "Point variable", 200., enabled));
                if let Some(context) = &editor.binding_context {
                    for (index, variable) in context.variables().effective_variables().iter().enumerate() {
                        if variable.value_type != VariableValueType::Known(MkValueType::Point) { continue; }
                        let name = variable.name.clone();
                        let mount = self.mount.clone();
                        let draft = editor.comment.entity_id();
                        let field = fields[CLICK_PROCESS].entity_id();
                        form = form.child(Button::new(("mkmacro-point-variable", index as u64))
                            .label(name.clone()).small().disabled(!enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if !mount.is_current() || !mount.matches(&pane.mount) || !pane.in_host(window)
                                    || !pane.interactive(cx) || window.has_active_dialog(cx) || window.has_active_prompt()
                                { return; }
                                let Some(editor) = pane.editor.as_ref().filter(|editor| {
                                    editor.comment.entity_id() == draft
                                        && editor.payload.coordinate_target_at(start) == Some(target)
                                        && editor.fields[start + CLICK_PROCESS].entity_id() == field
                                }) else { return; };
                                editor.fields[start + CLICK_PROCESS].update(cx, |field, cx| field.set_value(name.clone(), window, cx));
                                cx.notify();
                            })));
                    }
                }
            }
            ClickTarget::Image => {
                let current = fields[CLICK_PROCESS].read(cx).value().to_string();
                form = form.child(Label::new(if current.is_empty() {
                    "No reference image selected".to_owned()
                } else { current.clone() }).id("mkmacro-coordinate-image-current"))
                    .child(Label::new("Uses the selected image-search result without running a new search.")
                        .id("mkmacro-coordinate-image-description").text_sm())
                    .child(Button::new("mkmacro-coordinate-image-refresh").label("Refresh Images").small()
                        .disabled(!enabled).on_click(cx.listener(|pane, _, _, cx| {
                            if pane.interactive(cx) { pane.refresh_image_assets(cx); }
                        })));
                if !current.is_empty() {
                    let image = multi_launcher::mkmacro::MkImageRef::from_filename(current.clone());
                    if self.image_assets.contains(&image) {
                        form = form.child(self.image_reference_preview(&image, cx));
                    } else {
                        form = form.child(Label::new(format!("Missing reference image · {current}"))
                            .id("mkmacro-coordinate-image-missing").text_sm());
                    }
                }
                for (index, image) in self.image_assets.iter().enumerate() {
                    let image = image.clone();
                    let mount = self.mount.clone();
                    let draft = editor.comment.entity_id();
                    let field = fields[CLICK_PROCESS].entity_id();
                    form = form.child(Button::new(("mkmacro-coordinate-image", index as u64))
                        .label(image.filename().to_owned()).small().disabled(!enabled)
                        .selected(current == image.filename())
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if !mount.is_current() || !mount.matches(&pane.mount) || !pane.in_host(window)
                                || !pane.interactive(cx) || window.has_active_dialog(cx) || window.has_active_prompt()
                                || !pane.image_assets.contains(&image)
                            { return; }
                            let Some(editor) = pane.editor.as_ref().filter(|editor| {
                                editor.comment.entity_id() == draft
                                    && editor.payload.coordinate_target_at(start) == Some(target)
                                    && editor.fields[start + CLICK_PROCESS].entity_id() == field
                            }) else { return; };
                            if editor.fields[start + CLICK_PROCESS].read(cx).has_active_composition() { return; }
                            editor.fields[start + CLICK_PROCESS].update(cx, |field, cx| field.set_value(image.filename(), window, cx));
                            pane.refresh_image_preview(cx);
                            cx.notify();
                        })));
                }
            }
            ClickTarget::Pixel => {
                form = form.child(Self::click_input(fields, CLICK_PROCESS, "Search ID", 120., enabled));
            }
            _ => return None,
        }
        if matches!(target, ClickTarget::Image | ClickTarget::Pixel) {
            form = form.child(Label::new("Offset").id("mkmacro-coordinate-offset"))
                .child(Self::click_input(fields, CLICK_X, "X", 100., enabled))
                .child(Self::click_input(fields, CLICK_Y, "Y", 100., enabled));
        }
        Some(form.into_any_element())
    }
}
