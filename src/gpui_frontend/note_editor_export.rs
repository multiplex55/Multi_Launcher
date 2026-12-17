use super::*;
use multi_launcher::notes_markdown::{
    MarkdownExportFormat, export_markdown,
    publication::{ensure_extension, export_note_html, publish_export_if},
};

impl NoteEditor {
    pub(super) fn start_note_export(
        &mut self,
        format: MarkdownExportFormat,
        source: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.export_in_progress
            || !self.current(window, cx)
            || self.body.read(cx).value() != source
        {
            return;
        }
        let Some(native) = self.native else { return };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let extension = match format {
            MarkdownExportFormat::Markdown => "md",
            MarkdownExportFormat::Html => "html",
        };
        let notes_dir = note::notes_dir();
        let path = self.note.path.clone();
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or(if self.note.slug.is_empty() {
                "note"
            } else {
                &self.note.slug
            });
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter("Markdown export", &[extension])
            .set_file_name(format!("{stem}.{extension}"));

        let revision = self.link_revision.clone();
        let expected_revision = revision.load(Ordering::Acquire);
        let mount = self.mount.clone();
        let admission = self.admission.clone();
        let visibility = self.visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let popped_out = self.presentation == note_editor_host::Presentation::Popout;
        self.export_in_progress = true;
        self.message = None;
        let job = cx.background_executor().spawn(async move {
            let _permit = permit;
            let current = || {
                mount.is_current()
                    && revision.load(Ordering::Acquire) == expected_revision
                    && !admission.is_fenced()
                    && native_window_is_valid(native)
                    && json_utility::native_host_current(
                        &visibility,
                        visibility_revision,
                        Some(native),
                        popped_out,
                    )
            };
            if !current() {
                return Ok(None);
            }
            let artifact = match format {
                MarkdownExportFormat::Markdown => {
                    export_markdown(&source).map_err(|error| error.to_string())
                }
                MarkdownExportFormat::Html => export_note_html(&source, &notes_dir.join("assets")),
            }?;
            if !current() || current_foreground_identity() != Some(native.identity) {
                return Ok(None);
            }
            let directory = path
                .parent()
                .filter(|directory| directory.is_dir())
                .unwrap_or(&notes_dir);
            let Some(destination) = picker.set_directory(directory).save_file() else {
                return Ok(None);
            };
            let destination = ensure_extension(destination, extension);
            let active_path = (!path.as_os_str().is_empty()).then_some(path.as_path());
            publish_export_if(&artifact, &destination, active_path, current)?;
            let warnings = artifact.warnings();
            let warning_parts: Vec<_> = [
                (warnings.unsafe_links(), "unsafe links omitted"),
                (warnings.unavailable_images(), "images unavailable"),
                (warnings.blocked_remote_images(), "remote images blocked"),
                (
                    warnings.unavailable_mermaid_previews(),
                    "Mermaid previews unavailable",
                ),
            ]
            .into_iter()
            .filter(|(count, _)| *count != 0)
            .map(|(count, label)| format!("{count} {label}"))
            .collect();
            let suffix = if warning_parts.is_empty() {
                String::new()
            } else {
                format!(" ({})", warning_parts.join(", "))
            };
            Ok::<_, String>(Some(format!(
                "Exported to {}{suffix}",
                destination.display()
            )))
        });
        cx.spawn(async move |weak, cx| {
            let result = job.await;
            let _ = weak.update(cx, |view, cx| {
                view.export_in_progress = false;
                if view.open {
                    if let Ok(Some(message)) | Err(message) = result {
                        view.message = Some(message);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}
