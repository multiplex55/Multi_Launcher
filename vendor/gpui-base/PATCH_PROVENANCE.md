# Local GPUI Base Patch

This directory is the published `gpui-base` 0.10.0 crate, copied from the
verified Cargo registry archive `gpui-base-0.10.0.crate` with SHA-256
`4f4e5aff50636223b268a687ad5788ec54fa77c8e57ca9e53d158f19e0425d95`.

The published package's `LICENSE-APACHE` is retained. The source changes add
opaque, mode-specific checked transfer receipts for ordinary Textarea and
unmasked single-line Input editing history, directional selection, caret
affinity, and deferred scroll when a host transition creates fresh editor
entities. Receipts bind the exact source and destination state and revalidate
text, document revisions, selections, composition, and scroll before history
moves. Masked or specially configured single-line inputs are refused. The
existing Textarea API is retained. No registry source was changed.

The local Textarea also exposes a range reveal that centers laid-out source
text while another control, such as Find, keeps keyboard focus. It uses the
editor's wrapped rows and scroll bounds and leaves selection and history
alone. Ordinary caret-follow behavior continues to use the existing path.

The retained Note preview opts out of GFM bare-prose autolinking and default
link underlines to match the stock Note presentation. Explicit Markdown links,
angle-bracket autolinks, text selection and link activation remain available.
The parser option participates in configuration identity. Both Kit defaults
are preserved for other callers.

Source-backed quote cards allow the Note callout header to keep the document
selection and copy behavior. The existing decorative quote-card API remains
available for callers with independent labels.

Plain Note source opts into preferring ordinary word boundaries before
punctuation. The display map still uses the existing shaped widths, cached
wrap thresholds, Unicode breaks and complete-grapheme fallback. Default
wrapping is retained for other inputs and for inline element runs.

Calculation Pad opts its retained Textarea into the existing line-number
gutter. The opt-in uses physical line numbers and the shared wrapped-row
layout, scrolling, and hit testing. Other textareas keep their original
default, and CodeEditor keeps its existing gutter sizing.

The optional Textarea typed-character hook accepts a host-supplied provenance
check and a UTF-8 byte edit proposal. Matching replacement proposals use the
existing atomic history path. Caret-only proposals move the selection without
publishing a text edit. Textareas without the hook retain their existing input
path.

The shared Positioner adds opt-in pointer-menu placement matching egui's
zero-size pointer anchor, BottomStart preference, symmetry and menu-alignment
search, and preferred-placement viewport clamp fallback. Existing side and
corner placement behavior is unchanged.

Single-line inputs retain the entire triple-clicked line during pointer
movement until release or gesture cancellation. Multi-line selection and
the existing word selection path keep their behavior.
