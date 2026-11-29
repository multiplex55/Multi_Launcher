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
