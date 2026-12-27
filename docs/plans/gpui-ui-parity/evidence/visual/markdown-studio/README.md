# Standalone Markdown Studio evidence

December 13, 2026, stable launcher SHA-256 `FD2F26902959DBB1D4EFA76BF3C25050CE073E48866D2017F05B7DDC43FA85F9`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. Both modes used matched disposable profiles with only Markdown Studio enabled, the Studio attached, both Paste Sequence shortcuts unset and the dark launcher at 1516 × 937 physical pixels.

Stock `markdown studio` showed Open Markdown Studio. The attached editor rendered a synthetic two-heading draft with bold, inline code and a two-item list in Split and Preview. Title Close showed the Save, Discard and Cancel review while the preview remained visible. Cancel kept the draft. A second Close and Discard retired it with no files in the owned output directory. [Split](egui/p0-md-studio-egui-split.jpg) · [Preview](egui/p0-md-studio-egui-preview.jpg) · [Dirty review](egui/p0-md-studio-egui-dirty-review.jpg)

Under the same conditions GPUI displayed the exact query without an Open Markdown Studio row. The stored editor and typed command dispatcher exist in source. The GPUI installed provider catalog lacks `MarkdownStudioPlugin`. The standalone Search route needs its own publication and exact activation coverage. [GPUI Search capture](gpui/p0-md-studio-gpui-search-missing.jpg)

## Paired Windows Studio route

December 13, 2026, stable launcher SHA-256 `049DBD29C4450F7CB393F7AF640C8D87C2FEC670BA29488158D1263226BE9BAE`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. Matched disposable profiles used only this Studio provider, both Paste Sequence shortcuts unset, a 1516 × 937 dark launcher and an 1182 × 792 native Pop Out.

Both frontends published Open Markdown Studio for `markdown studio` and opened the retained editor with Down and Return. The exact synthetic draft used two headings, bold, inline code and a two-item list. Split and Preview rendered those constructs in both modes. Title Close opened Save, Discard and Cancel. Cancel kept the draft. Native Pop Out and Dock retained the exact dirty source. Discard retired both draft instances and GPUI returned focus to Search. The owned output directories were empty.

The stock editor showed a cancellation status message. Toolbar and status layout, typography, title geometry and dirty-review placement differ. Paired native file operations, publication, compact presentation and broader editing remain open.

- split · [egui](egui/p0-md-studio-egui-paired-split.jpg) · [GPUI](gpui/p0-md-studio-gpui-paired-split.jpg)
- preview · [egui](egui/p0-md-studio-egui-paired-preview.jpg) · [GPUI](gpui/p0-md-studio-gpui-paired-preview.jpg)
- dirty review · [egui](egui/p0-md-studio-egui-paired-dirty-review.jpg) · [GPUI](gpui/p0-md-studio-gpui-paired-dirty-review.jpg)
- dirty popout · [egui](egui/p0-md-studio-egui-paired-dirty-popout.jpg) · [GPUI](gpui/p0-md-studio-gpui-paired-dirty-popout.jpg)

## Dirty Save As and pending Open

Stock baseline and corrected GPUI show the dirty Open prompt, resumed clean document and compact stacked Split. Toolbar, full path or basename, preview typography and positioning vary. [Replay](../../../VALIDATION_LOG.md#g12-p009-markdown-studio-pending-open)

| View | Stock egui | GPUI |
| --- | --- | --- |
| Pending Open | [Review](egui/pending-open.jpg) | [Review](gpui/pending-open.jpg) |
| Resumed Open | [Document](egui/pending-saved.jpg) | [Document](gpui/pending-saved.jpg) |
| Stacked Split | [Compact](egui/pending-stacked.jpg) | [Compact](gpui/pending-stacked.jpg) |

## Dirty Markdown and Static HTML export

Paired captures show successful Static HTML export and refusal of an occupied target. Status color, path presentation and typography differ. [Replay](../../../VALIDATION_LOG.md#g12-markdown-studio-dirty-export)

| View | Stock egui | GPUI |
| --- | --- | --- |
| Static HTML | [Success](egui/dirty-export-html.jpg) | [Success](gpui/dirty-export-html.jpg) |
| Occupied output | [Refusal](egui/dirty-export-occupied.jpg) | [Refusal](gpui/dirty-export-occupied.jpg) |
