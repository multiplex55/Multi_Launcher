use super::*;
use multi_launcher::mkmacro::direct_open::{
    DirectOpenError, DirectOpenField, validate_open_folder_template, validate_open_url_template,
};
use multi_launcher::mkmacro::interpolation::{TemplatePart, scan_template};
use std::path::Path;

// A selected directory is literal text. Escape interpolation openers so a
// directory named `${name}` remains a directory name when the macro runs.
fn folder_choice(selected: Option<&Path>) -> Result<Option<String>, &'static str> {
    let Some(path) = selected else {
        return Ok(None);
    };
    if !path.is_absolute() {
        return Err("The selected folder path is not absolute.");
    }
    let text = path
        .to_str()
        .ok_or("The selected folder path cannot be represented as Unicode text.")?;
    let escaped = text.replace("${", "$${");
    if scan_template(&escaped).any(|part| matches!(part, Err(_) | Ok(TemplatePart::Reference(_)))) {
        return Err(
            "The selected folder contains interpolation text that cannot be represented. Choose another folder or edit the path.",
        );
    }
    Ok(Some(escaped))
}

fn same_attempt(active: Option<&Arc<()>>, token: &Arc<()>) -> bool {
    active.is_some_and(|active| Arc::ptr_eq(active, token))
}

fn same_mount(source: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt) -> bool {
    source.is_current() && source.matches(current)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Browse {
    OpenFolder,
    Program,
    WorkingDirectory,
}

struct PathEdit {
    first: Option<String>,
    directory: Option<String>,
}

impl Browse {
    fn field_count(self, payload: &action_draft::Payload) -> Option<usize> {
        match (self, payload) {
            (Self::OpenFolder, action_draft::Payload::OpenFolder(_)) => Some(1),
            (Self::Program | Self::WorkingDirectory, action_draft::Payload::Process { .. }) => {
                Some(action_draft::PROCESS_FIELD_COUNT)
            }
            _ => None,
        }
    }

    fn fields(self, editor: &Editor) -> Option<&[Entity<InputState>]> {
        let count = self.field_count(&editor.payload)?;
        if editor.payload_field_count != count { return None; }
        editor.fields.get(..count)
    }

    fn selection(self, path: &Path, directory: &str) -> Result<PathEdit, &'static str> {
        match self {
            Self::OpenFolder => Ok(PathEdit { first: folder_choice(Some(path))?, directory: None }),
            Self::WorkingDirectory => Ok(PathEdit { first: None, directory: folder_choice(Some(path))? }),
            Self::Program => {
                if !path.is_absolute() || path.file_name().is_none() {
                    return Err("Select an absolute program path.");
                }
                // Process arguments and working directory interpolate variables.
                // The executable itself is passed literally to Command::new.
                let program = path.to_str().ok_or("The selected program path is not Unicode text.")?;
                Ok(PathEdit {
                    first: Some(program.to_owned()),
                    directory: if directory.trim().is_empty() { folder_choice(path.parent())? } else { None },
                })
            }
        }
    }
}

struct BrowseBasis {
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    target: Browse,
    draft: EditorDraftReceipt,
}

impl BrowseBasis {
    fn current(&self, pane: &Pane, cx: &App) -> bool {
        same_mount(&self.mount, &pane.mount)
            && self.receipt == pane.receipt
            && !pane.rehosting
            && pane.editor.as_ref().is_some_and(|editor| {
                self.target.fields(editor).is_some_and(|fields| {
                    !fields.iter().any(|input| input.read(cx).has_active_composition())
                        && self.draft.matches(editor, fields, cx)
                })
            })
    }
}

impl Pane {
    pub(super) fn direct_open_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else {
            return Empty.into_any_element();
        };
        let (heading, label, help, field_kind, valid) = match &editor.payload {
            action_draft::Payload::OpenFolder(_) => (
                "Open Folder",
                "Folder path",
                "Use an absolute folder path. Browse fills the field. The folder is checked when the macro runs.",
                DirectOpenField::FolderPath,
                validate_open_folder_template as fn(&str) -> Result<(), DirectOpenError>,
            ),
            action_draft::Payload::OpenUrl(_) => (
                "Open URL",
                "HTTP or HTTPS URL",
                "Only explicit HTTP and HTTPS URLs are accepted. The default browser handles the URL when the macro runs.",
                DirectOpenField::Url,
                validate_open_url_template as fn(&str) -> Result<(), DirectOpenError>,
            ),
            _ => return Empty.into_any_element(),
        };
        let enabled = self.interactive(cx);
        let Some(field) = editor.fields.first().filter(|_| editor.payload_field_count == 1) else {
            return Label::new("The path field is unavailable. Reopen the action.").into_any_element();
        };
        let value = field.read(cx).value();
        let error = valid(value.as_str())
            .err()
            .map(|error| error.safe_message(field_kind));
        let error_color = appearance::to_hsla(appearance::current(cx).palette.error);
        let row = div()
            .id("mkmacro-direct-open-target")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .w_full()
            .child(Label::new(label).id("mkmacro-direct-open-target-label"))
            .child(
                div().flex_1().min_w(px(120.)).max_w(px(420.)).child(
                    Input::new(field)
                        .aria_label(label)
                        .disabled(!enabled),
                ),
            );
        let row = if field_kind == DirectOpenField::FolderPath {
            row.child(self.browse_button(Browse::OpenFolder, editor, cx))
        } else {
            row
        };
        div()
            .id("mkmacro-direct-open-fields")
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .p_2()
            .child(
                Label::new(heading)
                    .id("mkmacro-direct-open-heading")
                    .text_size(px(18.)),
            )
            .child(row)
            .child(Label::new(help).text_sm().whitespace_normal())
            .child(
                Label::new(
                    "Templates use ${name} for a runtime value and $${name} for literal ${name}.",
                )
                .text_sm()
                .whitespace_normal(),
            )
            .when_some(error, |form, message| {
                form.child(
                    Label::new(message)
                        .id("mkmacro-direct-open-error")
                        .text_sm()
                        .text_color(error_color)
                        .whitespace_normal(),
                )
            })
            .into_any_element()
    }

    pub(super) fn browse_button(&self, target: Browse, editor: &Editor, cx: &Context<Self>) -> AnyElement {
        let (id, label) = match target {
            Browse::OpenFolder => ("mkmacro-open-folder-browse", "Browse for folder"),
            Browse::Program => ("mkmacro-process-program-browse", "Browse for program"),
            Browse::WorkingDirectory => ("mkmacro-process-directory-browse", "Browse for working directory"),
        };
        let mount = self.mount.clone();
        let receipt = self.receipt;
        let draft = editor.comment.entity_id();
        Button::new(id).label("Browse…").accessibility_label(label)
            .disabled(!self.interactive(cx))
            .on_click(cx.listener(move |pane, _, window, cx| {
                let Some(editor) = pane.editor.as_ref().filter(|editor| editor.comment.entity_id() == draft) else { return };
                let Some(fields) = target.fields(editor) else { return };
                let basis = BrowseBasis {
                    mount: mount.clone(), receipt, target,
                    draft: EditorDraftReceipt::capture(editor, fields, cx),
                };
                pane.browse_path(basis, window, cx);
            })).into_any_element()
    }

    fn browse_path(&mut self, basis: BrowseBasis, window: &mut Window, cx: &mut Context<Self>) {
        if !self.in_host(window) || !self.interactive(cx) || !basis.current(self, cx) {
            return;
        }
        let target = basis.target;
        let Some(native) = checked_active_dialog_owner(window)
            .ok()
            .flatten()
            .filter(|native| Some(*native) == self.native_host && native_window_is_valid(*native))
        else {
            if let Some(editor) = self.editor.as_mut() {
                editor.error =
                    Some("Activate the Action Editor before browsing.".into());
            }
            cx.notify();
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let admission = root.restart_admission.clone();
        let visibility = root.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let host = self.host;
        let popout = self.popout;
        let token = Arc::new(());
        self.folder_picker = Some(token.clone());
        let worker_mount = self.mount.clone();
        let worker_visibility = visibility.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current()
                || admission.is_fenced()
                || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(
                    &worker_visibility,
                    revision,
                    Some(native),
                    popout,
                )
            {
                return None;
            }
            match target {
                Browse::Program => picker.add_filter("Executable", &["exe", "bat", "cmd", "com"]).pick_file(),
                Browse::OpenFolder | Browse::WorkingDirectory => picker.pick_folder(),
            }
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let selected = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &view, cx, |pane, window, cx| {
                if !same_attempt(pane.folder_picker.as_ref(), &token) {
                    return;
                }
                let current = basis.current(pane, cx)
                    && pane.in_host(window)
                    && pane.native_host == Some(native)
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    )
                    && match &pane.review {
                        Some(review) => review.live(pane),
                        None => pane.picker_parent_interactive(cx),
                    };
                pane.folder_picker = None;
                if current && let Some(path) = selected.as_deref()
                    && let Some(editor) = pane.editor.as_mut()
                    && let Some(fields) = target.fields(editor)
                {
                    let directory = fields.get(action_draft::PROCESS_WORKING_DIRECTORY_FIELD)
                        .map(|field| field.read(cx).value()).unwrap_or_default();
                    match target.selection(path, directory.as_str()) {
                        Ok(edit) => {
                            for (index, value) in [(0, edit.first), (action_draft::PROCESS_WORKING_DIRECTORY_FIELD, edit.directory)] {
                                if let (Some(field), Some(value)) = (fields.get(index), value) {
                                    field.update(cx, |field, cx| field.set_value(value, window, cx));
                                }
                            }
                            editor.error = None;
                        }
                        Err(error) => editor.error = Some(error.into()),
                    }
                }
                cx.notify();
            });
            // The old host may have retired during the dialog. Release only
            // this attempt's lease if the entity survived a host transfer.
            let _ = view.update(cx, |pane, cx| {
                if same_attempt(pane.folder_picker.as_ref(), &token) {
                    pane.folder_picker = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::child_interaction_allowed;
    use super::{
        Browse, action_draft, action_edit_matches, folder_choice, same_attempt, same_mount, utility_mount,
    };
    use multi_launcher::mkmacro::{MkAction, MkOpenFolderPayload, MkOpenUrlPayload};
    use std::{path::Path, sync::Arc};

    #[test]
    fn mkmacro_folder_picker_blocks_even_a_live_review_editor() {
        assert!(!child_interaction_allowed(true, || true));
        assert!(!child_interaction_allowed(true, || panic!("live check must be deferred")));
        assert!(child_interaction_allowed(false, || true));
        assert!(!child_interaction_allowed(false, || false));
    }

    #[test]
    fn mkmacro_direct_open_catalog_and_defaults_match_stock() {
        use action_draft::{Kind, Payload};
        for (kind, action, terms) in [
            (
                Kind::OpenFolder,
                MkAction::OpenFolder(MkOpenFolderPayload {
                    path: r"C:\Temp\DirectOpenDemo".into(),
                }),
                &["folder", "directory", "browse", "explorer", "path"][..],
            ),
            (
                Kind::OpenUrl,
                MkAction::OpenUrl(MkOpenUrlPayload {
                    url: "https://example.test/".into(),
                }),
                &["url", "http", "https", "browser", "website", "direct"][..],
            ),
        ] {
            assert_eq!(kind.category(), "Programs & Launcher");
            assert!(Kind::ALL.contains(&kind));
            assert_eq!(kind.default_action(), action);
            assert_eq!(Kind::of(&action), Some(kind));
            for term in terms {
                assert!(kind.matches_query(term));
            }
            let draft = Payload::from_action(action.clone()).unwrap();
            assert_eq!(
                draft.compose(
                    draft
                        .values()
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                ),
                Ok(action)
            );
        }
    }

    #[test]
    fn mkmacro_direct_open_roundtrips_edits_and_safe_validation() {
        use action_draft::Payload;
        for (original, changed, target) in [
            (
                MkAction::OpenFolder(MkOpenFolderPayload {
                    path: r"C:\Málaga\${folder}".into(),
                }),
                MkAction::OpenFolder(MkOpenFolderPayload {
                    path: r"C:\Other\$${literal}".into(),
                }),
                r"C:\Other\$${literal}",
            ),
            (
                MkAction::OpenUrl(MkOpenUrlPayload {
                    url: "https://${host}/p?q=${value}".into(),
                }),
                MkAction::OpenUrl(MkOpenUrlPayload {
                    url: "https://example.test/é?q=${value}".into(),
                }),
                "https://example.test/é?q=${value}",
            ),
        ] {
            let draft = Payload::from_action(original.clone()).unwrap();
            let fields = draft.values();
            assert_eq!(draft.compose([fields[0].as_str()]), Ok(original.clone()));
            let replacement = draft.compose([target]).unwrap();
            assert_eq!(replacement, changed);
            assert!(action_edit_matches(&original, &replacement));
            assert!(draft.compose([]).is_err());
            assert!(draft.compose(["secret ${broken"]).is_err());
            let error = draft.compose(["secret ${broken"]).unwrap_err();
            assert!(!error.contains("secret"));
            assert!(!format!("{original:?}").contains("Málaga"));
            assert!(!format!("{original:?}").contains("example"));
            drop(draft); // Cancel leaves the source untouched.
            let reopened = Payload::from_action(original.clone()).unwrap();
            let fields = reopened.values();
            assert_eq!(reopened.compose([fields[0].as_str()]), Ok(original));
        }
        let url = Payload::from_action(action_draft::Kind::OpenUrl.default_action()).unwrap();
        for invalid in ["", "file:///secret", "javascript:secret", "example.test"] {
            assert!(!url.compose([invalid]).unwrap_err().contains("secret"));
        }
        let folder = Payload::from_action(action_draft::Kind::OpenFolder.default_action()).unwrap();
        assert!(folder.compose([""]).is_err());
    }

    #[::core::prelude::v1::test]
    fn mkmacro_program_browse_keeps_literal_program_and_only_infers_a_blank_directory() {
        let parent = std::env::temp_dir().join("tools ${name}");
        let path = parent.join("tool ${literal}.exe");
        for blank in ["", "   "] {
            let edit = Browse::Program.selection(&path, blank).unwrap();
            assert_eq!(edit.first.as_deref(), path.to_str());
            assert_eq!(edit.directory, folder_choice(Some(&parent)).unwrap());
            assert!(edit.directory.unwrap().ends_with("tools $${name}"));
        }
        let explicit = Browse::Program.selection(&path, "${current_folder}").unwrap();
        assert_eq!(explicit.first.as_deref(), path.to_str());
        assert_eq!(explicit.directory, None);
        let directory = Browse::WorkingDirectory.selection(&parent, "old").unwrap();
        assert_eq!(directory.first, None);
        assert_eq!(directory.directory, folder_choice(Some(&parent)).unwrap());
        for target in [Browse::Program, Browse::WorkingDirectory] {
            assert!(target.selection(Path::new("relative"), "").is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_browse_rejects_replacement_payloads_even_with_the_same_field_count() {
        use action_draft::{Kind, Payload};
        let process = Payload::from_action(Kind::Process.default_action()).unwrap();
        let folder = Payload::from_action(Kind::OpenFolder.default_action()).unwrap();
        let url = Payload::from_action(Kind::OpenUrl.default_action()).unwrap();
        let launcher = Payload::from_action(Kind::LauncherCommand.default_action()).unwrap();
        assert_eq!(Browse::OpenFolder.field_count(&folder), Some(1));
        assert_eq!(Browse::OpenFolder.field_count(&url), None);
        assert_eq!(Browse::OpenFolder.field_count(&launcher), None);
        for target in [Browse::Program, Browse::WorkingDirectory] {
            assert_eq!(target.field_count(&process), Some(3));
            assert_eq!(target.field_count(&folder), None);
            assert_eq!(target.field_count(&launcher), None);
        }
    }

    #[test]
    fn mkmacro_folder_picker_cancel_literal_and_retired_or_rehosted_receipts() {
        assert_eq!(folder_choice(None), Ok(None));
        assert!(folder_choice(Some(Path::new("relative"))).is_err());
        let path = std::env::temp_dir().join("${folder}");
        let chosen = folder_choice(Some(&path)).unwrap().unwrap();
        assert!(chosen.ends_with("$${folder}"));
        let owner = utility_mount::MountOwner::default();
        let source = owner.attach();
        assert!(same_mount(&source, &source));
        let destination = owner.attach();
        assert!(!same_mount(&source, &destination));
        assert!(same_mount(&destination, &destination));
        owner.retire();
        assert!(!same_mount(&destination, &destination));
        let first = Arc::new(());
        let second = Arc::new(());
        assert!(same_attempt(Some(&first), &first));
        assert!(!same_attempt(Some(&second), &first));
        assert!(!same_attempt(None, &first));
    }
}
