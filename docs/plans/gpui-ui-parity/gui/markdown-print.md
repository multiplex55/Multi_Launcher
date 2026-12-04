# Export / Print

G12 owns `markdown-print`, titled Export / Print. [Markdown Studio](markdown-studio.md) and [Note Editor](note-editor.md) open the child using an accepted current document/host receipt. `src/gui/markdown_print/` owns presentation and worker admission. `notes_markdown::print_layout` owns prepared layout.

| Criterion | Source-backed behavior |
| --- | --- |
| MD-PRINT-01 | Show paper, orientation, margins, font sizes and optional title/header/footer. Preview reports pages, warnings and errors. Next/Previous, Fit and explicit zoom reuse the current scene. Superseded workers and scene revisions cannot overwrite the current preview. |
| MD-PRINT-02 | Save PDF uses the native owner and a reviewed target. A file replacement needs explicit Replace PDF/Cancel. Reject the active source path or alias and preserve exact source/target identity through output admission. |
| MD-PRINT-03 | The owned Windows printer chooser supports the allowed page ranges and a single copy. Current printer/layout review reports scaling and possible clipping. Submit print job is a separate, exact approval. Preserve cancellation and worker outcomes. |
| MD-PRINT-04 | Preserve Dock/Pop Out and the exact live source owner through child refresh. Changes to source, settings or host retire stale scene/output approvals. A retired document closes its child. |

Select `markdown_print_studio_opens_from_same_retained_frame_as_draft_edit`, `markdown_print_native_child_keeps_root_ui_alive_when_launcher_hidden`, `markdown_print_host_retires_draft_and_reuses_current_scene_for_page_and_zoom`, `markdown_print_pdf_chooser_requires_exact_current_scene_and_cancel_keeps_output_idle`, `markdown_print_pdf_writes_new_and_waits_for_exact_replacement`, `printer_chooser_result_gate_and_owner_validation` and `markdown_print_printer_reserves_output_until_exact_approval_or_retirement` for the applicable boundaries. `G12-EGUI-MARKDOWN-PREVIEW` verifies the live Studio handoff, one-page preview and close retaining the parent draft. The GPUI Note Editor route now opens a retained native preview with shared Note pagination, local assets, page navigation, Letter and A4 selection, orientation, Fit and 100%. Source edits supersede pending previews. The side panel adds custom dimensions, margin presets and per-side values, body and code sizes, and title, header and footer. The preview adds editable 20–300% zoom and warning details. Save PDF uses the current preview scene, a native destination chooser and explicit replacement confirmation. The owner-bound Windows printer chooser lives with the shared print engine and remains in use by egui. The GPUI preview wires that chooser to printer scaling, device and page review, separate submission approval, and cancellation. The launcher type check passed. Focused execution and Windows replay evidence for this route are pending. Attached hosting and paired native replay remain open.

## Pending Windows replay

Use the same Windows candidate with explicit egui and GPUI startup selections. Use a disposable profile with both Paste Sequence shortcuts disabled. Open a synthetic unsaved Quick Note with two pages, a local fixture image, and a title that makes the draft identifiable. Record the launcher candidate, initial editor presentation, and whether the preview retained the draft after close.

- Open Export / Print from attached and native Note Editors. Check presentation inheritance and switch the preview through Pop Out and Dock. Confirm the same source, print settings, selected page, and zoom survive. Close the parent and check that its preview retires.
- Cancel Save PDF and verify the destination is absent. Save to a fresh path, then verify the PDF contains the unsaved draft. Choose that path again, cancel replacement and compare the file bytes. Repeat and approve replacement after a source change and a fresh preview. Exercise a stale review by changing the source or host before approval.
- Cancel the Windows printer chooser, then select a printer and the current page or an explicit page range. Compare the selected device, pages, scaling, hard margins and warnings with egui. Check that canceling a review leaves the print queue unchanged. Verify that changing source, settings or host invalidates the review.
- Use a disposable queue or the Microsoft Print to PDF virtual printer when available for submission replay. Record the submission outcome and any resulting test file or job. Track physical printer verification separately.

### Source review before native replay

The printer chooser now enters its Windows modal loop from a foreground task before borrowing the GPUI app. Verify owner lifetime, foreground admission and app responsiveness while the modal runs. Preview Close now defers owner retirement until the entity update returns. Escape cancels a pending review while retaining the preview. Initial focus on Cancel and delivery of accepted jobs and spool abort failures after preview retirement remain open.

For attached hosting, preserve the one preview entity under its Note Editor. Bind input controls to the destination window during a checked transition and keep the old host if the destination cannot accept the preview. Every host change invalidates pending output, including Dock into a launcher HWND that remains alive.
