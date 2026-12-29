use super::*;
use multi_launcher::mkmacro::{
    MkMacroTemplate, MkMacroTemplateCatalog, PackageImportPlan, export_package, plan_package_import,
    plan_template_instantiation,
};
use std::collections::BTreeSet;

pub(super) enum Page {
    Menu,
    Export(BTreeSet<u64>),
    SaveTemplate { root: u64, name: Entity<InputState>, description: Entity<InputState> },
    Templates { catalog: MkMacroTemplateCatalog, selected: Option<u64>, preview: Option<PackageImportPlan> },
    ImportPreview(PackageImportPlan),
    Help,
}

pub(super) struct Panel {
    token: Arc<()>,
    revision: Arc<()>,
    page: Page,
    picking: bool,
}

enum Work {
    Export(std::path::PathBuf, Vec<u64>),
    Import(std::path::PathBuf),
    SaveTemplate(u64, String, String),
    LoadTemplates,
    PreviewTemplate(MkMacroTemplate),
}

enum WorkResult {
    Exported,
    SavedTemplate,
    Templates(MkMacroTemplateCatalog),
    Preview(PackageImportPlan),
    TemplatePreview(u64, PackageImportPlan),
}

impl Panel {
    fn select_template(&mut self, id: u64) {
        let Page::Templates { catalog, selected, preview } = &mut self.page else { return; };
        if !catalog.templates.iter().any(|item| item.id == id) { return; }
        *selected = Some(id);
        *preview = None;
        self.token = Arc::new(());
    }

    fn review_template(&mut self, id: u64, plan: PackageImportPlan) {
        let Page::Templates { selected: Some(current), preview, .. } = &mut self.page else { return; };
        if *current != id || preview.is_some() { return; }
        *preview = Some(plan);
        self.token = Arc::new(());
    }

    fn reviewed_plan(&self) -> Option<&PackageImportPlan> {
        match &self.page {
            Page::Templates { selected: Some(_), preview, .. } => preview.as_ref(),
            Page::ImportPreview(plan) => Some(plan),
            _ => None,
        }
    }

    pub(super) fn is_picking(&self) -> bool { self.picking }

    fn matches(&self, token: &Arc<()>, revision: &Arc<()>) -> bool {
        !self.picking && Arc::ptr_eq(&self.token, token) && Arc::ptr_eq(&self.revision, revision)
    }
}

fn review_lines(plan: &PackageImportPlan, template: bool) -> Vec<String> {
    let summary = &plan.summary;
    let mut lines = vec![
        "Preview".into(),
        format!("Add {} macros ({} roots), {} dependency links, {} folders and {} new images. Reuse {} images.",
            summary.added_macros, plan.imported_root_ids.len(), summary.added_dependencies,
            summary.added_folders, summary.added_images, summary.reused_images),
        format!("Rename {} macros, {} folders and {} images to resolve conflicts.",
            summary.renamed_macros, summary.renamed_folders, summary.renamed_images),
        "Copies receive fresh IDs and independent assets and dependencies.".into(),
    ];
    if template {
        lines.push("All copied hotkeys will be cleared.".into());
    } else {
        lines.push("Imported macros retain authored hotkeys.".into());
        let conflicts = multi_launcher::mkmacro::hotkeys::validate_hotkeys(plan.candidate(), &[]);
        if conflicts.is_empty() {
            lines.push("No hotkey conflicts detected after import.".into());
        } else {
            lines.push("Hotkey conflicts after import".into());
            lines.extend(conflicts.into_iter().map(|conflict| conflict.message));
        }
    }
    lines.extend(summary.warnings.iter().cloned());
    lines.push("Creating a copy or importing saves the current draft and new content together. Cancel leaves the draft and files unchanged. Changes to the draft or saved file require a new preview.".into());
    lines
}

impl Manager {
    fn package_work(&mut self, token: Arc<()>, work: Work, window: &mut Window, cx: &mut Context<Self>) {
        if !self.package_current(&token, window) { return; }
        let Some(store) = self.store.clone() else { return; };
        let Some(baseline) = self.baseline.clone() else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let visibility = root.read(cx).root_visibility.clone();
        let revision = visibility.request_revision.load(std::sync::atomic::Ordering::Acquire);
        let Some(native) = self.native.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let mount = self.mount.clone();
        let admission = self.admission.clone();
        let popout = self.popout;
        let draft = self.draft.clone();
        let operation = Arc::new(());
        self.pending = Some(operation.clone());
        let host = self.host;
        let task = cx.background_executor().spawn(async move {
            let current = || mount.is_current() && !admission.is_fenced()
                && current_foreground_identity() == Some(native.identity)
                && visibility.request_revision.load(std::sync::atomic::Ordering::Acquire) == revision
                && json_utility::native_host_current(&visibility, revision, Some(native), popout);
            anyhow::ensure!(current(), "The macro editor is no longer current.");
            match work {
                Work::Export(path, roots) => {
                    let bytes = export_package(&store, &draft, &roots)?;
                    anyhow::ensure!(current(), "The macro editor changed before export.");
                    multi_launcher::common::atomic_file::save_atomic(&path, &bytes)?;
                    Ok(WorkResult::Exported)
                }
                Work::Import(path) => {
                    let bytes = std::fs::read(path)?;
                    Ok(WorkResult::Preview(plan_package_import(&store, &bytes, &draft, 0, baseline.document())?))
                }
                Work::SaveTemplate(root, name, description) => {
                    anyhow::ensure!(current(), "The macro editor changed before saving the template.");
                    store.save_macro_template_checked(&draft, root, &name, &description, current)?;
                    Ok(WorkResult::SavedTemplate)
                }
                Work::LoadTemplates => Ok(WorkResult::Templates(store.load_template_catalog()?)),
                Work::PreviewTemplate(template) => Ok(WorkResult::TemplatePreview(template.id, plan_template_instantiation(
                    &store, &template, &draft, 0, baseline.document(),
                )?)),
            }
        });
        cx.spawn(async move |view, cx| {
            let _permit = permit;
            let result: anyhow::Result<WorkResult> = task.await;
            if let Some(view) = view.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, _, cx| {
                    if !view.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &operation)) { return; }
                    view.pending = None;
                    if !view.package_panel.as_ref().is_some_and(|panel| panel.matches(&token, view.draft.revision())) {
                        view.status = Some("Command failed: The macro draft changed during the package operation.".into());
                        view.package_panel = None;
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(WorkResult::Exported) => { view.package_panel = None; view.status = Some("Macro package exported.".into()); }
                        Ok(WorkResult::SavedTemplate) => { view.package_panel = None; view.status = Some("Template saved.".into()); }
                        Ok(WorkResult::Templates(catalog)) => {
                            let panel = view.package_panel.as_mut().unwrap();
                            panel.page = Page::Templates { catalog, selected: None, preview: None };
                            panel.token = Arc::new(());
                        }
                        Ok(WorkResult::TemplatePreview(id, plan)) => {
                            view.package_panel.as_mut().unwrap().review_template(id, plan);
                        }
                        Ok(WorkResult::Preview(plan)) => {
                            let panel = view.package_panel.as_mut().unwrap();
                            panel.page = Page::ImportPreview(plan);
                            panel.token = Arc::new(());
                        }
                        Err(error) => view.status = Some(format!("Command failed: {error}")),
                    }
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }
    fn package_apply(&mut self, token: Arc<()>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.package_current(&token, window) { return; }
        let Some(plan) = self.package_panel.as_ref().and_then(Panel::reviewed_plan) else { return; };
        let plan = plan.clone();
        let selected = plan.imported_root_ids.first().copied();
        let Some(store) = self.store.clone() else { return; };
        let Some(permit) = self.admission.admit() else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let visibility = root.read(cx).root_visibility.clone();
        let revision = visibility.request_revision.load(std::sync::atomic::Ordering::Acquire);
        let Some(native) = self.native.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let mount = self.mount.clone();
        let admission = self.admission.clone();
        let popout = self.popout;
        let draft = self.draft.clone();
        let operation = Arc::new(());
        self.pending = Some(operation.clone());
        let host = self.host;
        let task = cx.background_executor().spawn(async move {
            let current = || mount.is_current() && !admission.is_fenced()
                && current_foreground_identity() == Some(native.identity)
                && visibility.request_revision.load(std::sync::atomic::Ordering::Acquire) == revision
                && json_utility::native_host_current(&visibility, revision, Some(native), popout);
            anyhow::ensure!(current(),
                "The macro editor changed before applying the package.");
            let saved = plan.apply_checked(&store, &draft, 0, current)?;
            Ok::<_, anyhow::Error>((saved, store.authoring_baseline()))
        });
        cx.spawn(async move |view, cx| {
            let _permit = permit;
            let result = task.await;
            if let Some(view) = view.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if !view.pending.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &operation)) { return; }
                    view.pending = None;
                    match result {
                        Ok((saved, baseline)) => {
                            view.draft.replace_preserving_step_instances(saved.as_ref().clone());
                            view.observed = Some(saved.clone());
                            let baseline = baseline.ok().filter(|baseline| baseline.document().as_ref() == saved.as_ref());
                            let baseline_missing = baseline.is_none();
                            view.baseline = baseline;
                            view.package_panel = None;
                            view.step_table_epoch = Arc::new(());
                            view.select(selected, window, cx);
                            view.status = Some(if baseline_missing {
                                "Command failed: Package saved, but the current authoring baseline could not be read. Reopen the editor.".into()
                            } else { "Macro package applied and saved.".into() });
                        }
                        Err(error) => {
                            if let Some(panel) = view.package_panel.as_mut()
                                && panel.matches(&token, view.draft.revision())
                                && let Page::Templates { preview, .. } = &mut panel.page
                            {
                                *preview = None;
                                panel.token = Arc::new(());
                            }
                            view.status = Some(format!("Command failed: {error}"));
                        }
                    }
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }

    pub(super) fn package_panel_view(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(panel) = self.package_panel.as_ref() else { return Empty.into_any_element(); };
        let token = panel.token.clone();
        let mut body = div().id("mkmacro-package-panel").track_focus(&self.focus)
            .flex().flex_col().gap_2().size_full().overflow_y_scroll().p_3()
            .child(Label::new("MkMacro Reuse"));
        if let Some(status) = self.status.as_ref() { body = body.child(Label::new(status.clone())); }
        match &panel.page {
            Page::Menu => {
                for (index, label) in ["Export Selected Macro…", "Export Library…", "Import Library…", "Save as Template…", "New from Template…", "MkMacro Help"].into_iter().enumerate() {
                    let token = token.clone();
                    let disabled = matches!(index, 0 | 3) && self.selected.is_none() || index == 1 && self.draft.macros.is_empty();
                    body = body.child(self.button(format!("mkmacro-package-menu-{index}"), label, disabled, cx, move |view, window, cx| {
                        if !view.package_current(&token, window) { return; }
                        match index {
                            0 => if let Some(id) = view.selected { view.package_choose(token.clone(), Some(vec![id]), window, cx); },
                            1 => {
                                let roots = view.draft.macros.iter().map(|item| item.id).collect();
                                view.package_page(&token, Page::Export(roots), window, cx);
                            }
                            2 => view.package_choose(token.clone(), None, window, cx),
                            3 => if let Some(item) = view.selected().cloned() {
                                let name = cx.new(|cx| InputState::new(window, cx).default_value(item.name.clone()));
                                let description = cx.new(|cx| InputState::new(window, cx).default_value(item.description.clone()));
                                view.package_page(&token, Page::SaveTemplate { root: item.id, name, description }, window, cx);
                            },
                            4 => view.package_work(token.clone(), Work::LoadTemplates, window, cx),
                            _ => view.package_page(&token, Page::Help, window, cx),
                        }
                    }));
                }
            }
            Page::Export(roots) => {
                body = body.child(Label::new("Select library roots"));
                for item in &self.draft.macros {
                    let id = item.id;
                    let token = token.clone();
                    let selected = roots.contains(&id);
                    body = body.child(self.button(format!("mkmacro-package-root-{id}"), format!("{} {}", if selected { "✓" } else { "○" }, item.name), false, cx, move |view, window, cx| {
                        if !view.package_current(&token, window) { return; }
                        if let Some(Panel { page: Page::Export(roots), .. }) = view.package_panel.as_mut() {
                            if !roots.remove(&id) { roots.insert(id); }
                            view.package_panel.as_mut().unwrap().token = Arc::new(());
                            cx.notify();
                        }
                    }));
                }
                let roots = roots.iter().copied().collect::<Vec<_>>();
                let token = token.clone();
                body = body.child(self.button("mkmacro-package-export", "Export…", roots.is_empty(), cx, move |view, window, cx| view.package_choose(token.clone(), Some(roots.clone()), window, cx)));
            }
            Page::SaveTemplate { root, name, description } => {
                body = body.child(Label::new("Template name")).child(Input::new(name))
                    .child(Label::new("Description")).child(Input::new(description));
                let root = *root;
                let token = token.clone();
                body = body.child(self.button("mkmacro-package-save-template", "Save Template", false, cx, move |view, window, cx| {
                    if !view.package_current(&token, window) { return; }
                    let Some(Panel { page: Page::SaveTemplate { root: current, name, description }, .. }) = view.package_panel.as_ref() else { return; };
                    if *current != root { return; }
                    let name = name.read(cx).value().to_string();
                    let description = description.read(cx).value().to_string();
                    view.package_work(token.clone(), Work::SaveTemplate(root, name, description), window, cx);
                }));
            }
            Page::Templates { catalog, selected, preview } => {
                if catalog.templates.is_empty() {
                    body = body.child(Label::new("No saved macro templates."));
                }
                for template in &catalog.templates {
                    let id = template.id;
                    let token = token.clone();
                    body = body.child(self.button(format!("mkmacro-template-{id}"), format!("{} {}", if *selected == Some(id) { "✓" } else { "○" }, template.name), false, cx, move |view, window, cx| {
                        if !view.package_current(&token, window) { return; }
                        if let Some(panel) = view.package_panel.as_mut() {
                            panel.select_template(id);
                            view.status = None;
                            cx.notify();
                        }
                    }));
                    if *selected == Some(id) && !template.description.is_empty() {
                        body = body.child(Label::new(template.description.clone()));
                    }
                }
                if preview.is_none() {
                    let token = token.clone();
                    body = body.child(self.button("mkmacro-template-preview", "Preview Copy", selected.is_none(), cx, move |view, window, cx| {
                        if !view.package_current(&token, window) { return; }
                        let Some(Panel { page: Page::Templates { catalog, selected, preview: None }, .. }) = view.package_panel.as_ref() else { return; };
                        let Some(template) = catalog.templates.iter().find(|item| Some(item.id) == *selected) else { return; };
                        let template = template.clone();
                        view.package_work(token.clone(), Work::PreviewTemplate(template), window, cx);
                    }));
                }
            }
            Page::ImportPreview(_) => {}
            Page::Help => {
                body = body.child(Label::new("Packages include referenced Call Macro dependencies and images. Library exports use the selected roots."))
                    .child(Label::new("Import previews additions and conflicts before saving. Templates capture independent snapshots and clear copied hotkeys when instantiated."))
                    .child(Label::new("Call Macro binds typed parameters and outputs using stable IDs. Recursive calls are prohibited."));
            }
        }
        if let Some(plan) = panel.reviewed_plan() {
            let template = matches!(panel.page, Page::Templates { .. });
            for (index, line) in review_lines(plan, template).into_iter().enumerate() {
                body = body.child(Label::new(line).id(("mkmacro-package-review", index)));
            }
            let token = token.clone();
            let label = if template { "Create Independent Copy" } else { "Apply Import" };
            body = body.child(self.button("mkmacro-package-apply", label, false, cx, move |view, window, cx| view.package_apply(token.clone(), window, cx)));
        }
        let token = token.clone();
        body.child(self.button("mkmacro-package-close", "Cancel / Close", false, cx, move |view, window, cx| {
            if view.package_current(&token, window) { view.package_panel = None; cx.notify(); }
        })).into_any_element()
    }
    pub(super) fn package_toolbar(&self, cx: &mut Context<Self>) -> Button {
        self.button("mkmacro-packages", "Reuse", self.baseline.is_none() || !self.authoring_unblocked(cx), cx,
            |view, window, cx| {
                if !view.authoring_unblocked(cx) || view.baseline.is_none() { return; }
                view.sync_description_draft(cx);
                if !view.settle_playback_values(window, cx) || !view.rows_valid(cx) { return; }
                view.package_panel = Some(Panel {
                    token: Arc::new(()), revision: view.draft.revision().clone(), page: Page::Menu, picking: false,
                });
                view.status = None;
                cx.notify();
            })
    }

    fn package_current(&self, token: &Arc<()>, window: &Window) -> bool {
        self.live(&self.mount, window) && self.baseline.is_some() && !self.busy()
            && self.package_panel.as_ref().is_some_and(|panel| !panel.picking && panel.matches(token, self.draft.revision()))
    }

    fn package_page(&mut self, token: &Arc<()>, page: Page, window: &Window, cx: &mut Context<Self>) {
        if self.package_current(token, window) {
            let panel = self.package_panel.as_mut().unwrap();
            panel.page = page;
            panel.token = Arc::new(());
            self.status = None;
            cx.notify();
        }
    }

    fn package_choose(&mut self, token: Arc<()>, roots: Option<Vec<u64>>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.package_current(&token, window) || self.package_panel.as_ref().unwrap().picking { return; }
        if self.store.is_none() || self.baseline.is_none() { return; }
        let Some(native) = self.native.filter(|native| current_foreground_identity() == Some(native.identity)) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let root = root.read(cx);
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(std::sync::atomic::Ordering::Acquire);
        let popout = self.popout;
        let Some(permit) = self.admission.admit() else { return; };
        let picker = rfd::FileDialog::new().set_parent(&*window).add_filter("MkMacro package", &["mkmacro", "json"]);
        let mount = self.mount.clone();
        let callback_mount = mount.clone();
        let callback_visibility = visibility.clone();
        let host = self.host;
        let exporting = roots.is_some();
        self.package_panel.as_mut().unwrap().picking = true;
        let task = cx.background_executor().spawn(async move {
            if !mount.is_current() || current_foreground_identity() != Some(native.identity)
                || visibility.request_revision.load(std::sync::atomic::Ordering::Acquire) != revision
                || !json_utility::native_host_current(&visibility, revision, Some(native), popout) { return None; }
            if exporting {
                picker.set_file_name("macro-library.mkmacro").save_file()
            } else {
                picker.pick_file()
            }
        });
        cx.spawn(async move |view, cx| {
            let _permit = permit;
            let path = task.await;
            let Some(view) = view.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if !view.package_panel.as_ref().is_some_and(|panel| Arc::ptr_eq(&panel.token, &token)) { return; }
                view.package_panel.as_mut().unwrap().picking = false;
                if !callback_mount.matches(&view.mount) || view.native != Some(native)
                    || current_foreground_identity() != Some(native.identity)
                    || callback_visibility.request_revision.load(std::sync::atomic::Ordering::Acquire) != revision
                    || !json_utility::native_host_current(&callback_visibility, revision, Some(native), popout)
                    || !view.package_current(&token, window) { cx.notify(); return; }
                let Some(path) = path else { cx.notify(); return; };
                let work = if let Some(roots) = roots {
                    Work::Export(path, roots)
                } else {
                    Work::Import(path)
                };
                view.package_work(token.clone(), work, window, cx);
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template_fixture(store: &MkMacroStore) -> (Panel, MkMacroTemplate, MkMacroDocument) {
        let mut draft = MkMacroDocument::default();
        let root = add_macro(&mut draft).unwrap();
        let template = MkMacroTemplate {
            id: 1,
            name: "Synthetic".into(),
            description: "Review this copy".into(),
            package: serde_json::from_slice(&export_package(store, &draft, &[root]).unwrap()).unwrap(),
        };
        let mut catalog = MkMacroTemplateCatalog::default();
        catalog.templates.push(template.clone());
        catalog.templates.push(MkMacroTemplate { id: 2, name: "Second".into(), ..template.clone() });
        let panel = Panel {
            token: Arc::new(()), revision: Arc::new(()), picking: false,
            page: Page::Templates { catalog, selected: None, preview: None },
        };
        (panel, template, draft)
    }

    #[::core::prelude::v1::test]
    fn template_preview_and_cancel_preserve_draft_and_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let (mut panel, template, draft) = template_fixture(&store);
        let original = draft.clone();
        let baseline = store.snapshot();
        let document = dir.path().join("mkmacros.json");
        let before = std::fs::read(&document).ok();
        panel.select_template(template.id);
        let plan = plan_template_instantiation(&store, &template, &draft, 0, &baseline).unwrap();
        panel.review_template(template.id, plan);
        assert!(matches!(panel.page, Page::Templates { selected: Some(1), .. }));
        let review = panel.reviewed_plan().unwrap();
        assert_eq!(review.summary.renamed_macros, 1);
        let lines = review_lines(review, true).join(" ");
        for text in ["dependency links", "resolve conflicts", "fresh IDs", "hotkeys", "Cancel"] {
            assert!(lines.contains(text));
        }
        drop(panel);
        assert_eq!(draft, original);
        assert_eq!(store.snapshot(), baseline);
        assert_eq!(std::fs::read(document).ok(), before);
        assert!(!store.template_catalog_path().exists());
    }

    #[::core::prelude::v1::test]
    fn template_reselection_retires_preview_and_rejects_stale_callbacks() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        let (mut panel, template, draft) = template_fixture(&store);
        let plan = plan_template_instantiation(&store, &template, &draft, 0, &store.snapshot()).unwrap();
        assert!(panel.reviewed_plan().is_none());
        panel.select_template(1);
        let preview_token = panel.token.clone();
        panel.review_template(1, plan.clone());
        assert!(!panel.matches(&preview_token, &panel.revision));
        let apply_token = panel.token.clone();
        panel.select_template(1);
        assert!(!panel.matches(&apply_token, &panel.revision));
        assert!(panel.reviewed_plan().is_none());
        panel.review_template(1, plan.clone());
        panel.select_template(2);
        panel.review_template(1, plan);
        assert!(panel.reviewed_plan().is_none());
        assert!(matches!(panel.page, Page::Templates { selected: Some(2), .. }));
    }

    #[::core::prelude::v1::test]
    fn package_receipt_rejects_replacement_panel_and_changed_draft() {
        let token = Arc::new(());
        let revision = Arc::new(());
        let mut panel = Panel { token: token.clone(), revision: revision.clone(), page: Page::Menu, picking: false };
        assert!(panel.matches(&token, &revision));
        assert!(!panel.matches(&Arc::new(()), &revision));
        assert!(!panel.matches(&token, &Arc::new(())));
        panel.picking = true;
        assert!(!panel.matches(&token, &revision));
    }
}
