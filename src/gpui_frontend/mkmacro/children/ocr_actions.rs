use super::*;
use multi_launcher::mkmacro::{OcrBackend, OcrLanguageInfo};

fn language_selection_current(
    rendered: &Rc<()>, current: &Rc<()>, pending: bool,
    languages: Option<&[OcrLanguageInfo]>, tag: &str,
) -> bool {
    Rc::ptr_eq(rendered, current) && !pending
        && languages.is_some_and(|items| items.iter().any(|item| item.tag.eq_ignore_ascii_case(tag)))
}

impl Pane {
    pub(super) fn refresh_ocr_languages(&mut self, cx: &mut Context<Self>) {
        let mount = self.mount.clone();
        let request = Rc::new(());
        self.ocr_language_generation = request.clone();
        self.ocr_language_request = Some(request.clone());
        self.ocr_languages = None;
        let task = cx.background_executor().spawn(async move {
            #[cfg(windows)]
            let backend = multi_launcher::mkmacro::WindowsOcrBackend::new();
            #[cfg(not(windows))]
            let backend = multi_launcher::mkmacro::UnsupportedOcrBackend;
            backend.available_languages().map_err(|error| error.to_string())
        });
        cx.spawn(async move |pane, cx| {
            let result = task.await;
            let _ = pane.update(cx, |pane, cx| {
                if !pane.ocr_language_request.as_ref().is_some_and(|current| Rc::ptr_eq(current, &request)) {
                    return;
                }
                pane.ocr_language_request = None;
                if !mount.is_current() || !mount.matches(&pane.mount) {
                    // The new host may have adopted the editor while this request was pending.
                    if pane.mount.is_current() && pane.open() {
                        pane.ensure_ocr_languages(cx);
                    }
                    cx.notify();
                    return;
                }
                pane.ocr_languages = Some(result);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn ocr_language_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        if !matches!(editor.payload, action_draft::Payload::Ocr { .. }) {
            return Empty.into_any_element();
        }
        let enabled = self.interactive(cx);
        let draft = editor.comment.entity_id();
        let mut form = div().id("mkmacro-ocr-languages").flex().flex_col().gap_1()
            .child(Button::new("mkmacro-ocr-refresh-languages").label("Refresh installed languages").small()
                .disabled(!enabled || self.ocr_language_request.is_some())
                .on_click(cx.listener(|pane, _, _, cx| {
                    if pane.interactive(cx) { pane.refresh_ocr_languages(cx); }
                })));
        if self.ocr_language_request.is_some() {
            form = form.child(Label::new("Loading installed OCR languages…").id("mkmacro-ocr-loading"));
        }
        match &self.ocr_languages {
            Some(Err(error)) => {
                form = form.child(Label::new(error.clone()).id("mkmacro-ocr-language-error"));
            }
            Some(Ok(languages)) => {
                let selected = editor.fields[11].read(cx).value().as_str() == "Language tag";
                let tag = editor.fields[12].read(cx).value().to_string();
                if super::ocr_test::language_unavailable(selected.then_some(tag.as_str()), languages) {
                    form = form.child(Label::new(format!("OCR language '{tag}' is not currently installed."))
                        .id("mkmacro-ocr-language-unavailable"));
                }
                form = form.child(div().flex().flex_wrap().gap_1().children(
                    languages.iter().enumerate().map(|(index, language)| {
                        let tag = language.tag.clone();
                        let generation = self.ocr_language_generation.clone();
                        let label = format!("{} ({})", language.display_name, language.tag);
                        Button::new(("mkmacro-ocr-language", index as u64)).label(label).small().disabled(!enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if !pane.interactive(cx) || !language_selection_current(
                                    &generation, &pane.ocr_language_generation, pane.ocr_language_request.is_some(),
                                    pane.ocr_languages.as_ref().and_then(|result| result.as_ref().ok()).map(Vec::as_slice),
                                    &tag,
                                ) { return; }
                                let Some(editor) = pane.editor.as_ref().filter(|editor| {
                                    editor.comment.entity_id() == draft
                                        && matches!(editor.payload, action_draft::Payload::Ocr { .. })
                                }) else { return; };
                                editor.fields[11].update(cx, |input, cx| input.set_value("Language tag", window, cx));
                                editor.fields[12].update(cx, |input, cx| input.set_value(tag.clone(), window, cx));
                                cx.notify();
                            }))
                    })
                ));
            }
            None => {}
        }
        form.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn stale_language_choices_are_rejected() {
        let generation = Rc::new(());
        let refreshed = Rc::new(());
        let languages = [OcrLanguageInfo { tag: "en-US".into(), display_name: "English".into() }];
        assert!(language_selection_current(&generation, &generation, false, Some(&languages), "EN-us"));
        assert!(!language_selection_current(&generation, &generation, true, Some(&languages), "en-US"));
        assert!(!language_selection_current(&generation, &refreshed, false, Some(&languages), "en-US"));
        assert!(!language_selection_current(&generation, &generation, false, Some(&[]), "en-US"));
        assert!(!language_selection_current(&generation, &generation, false, None, "en-US"));
    }
}
