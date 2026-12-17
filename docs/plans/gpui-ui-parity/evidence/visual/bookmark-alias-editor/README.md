# Bookmark Alias

GUI ID `bookmark-alias-editor`. Windows captures from November 30, 2026 use the dark theme, 100% scaling, the 1516 × 937 physical-pixel launcher and both Paste Sequence shortcuts disabled. Enter `bm Paired Bookmark 173`, select the saved bookmark, press Ctrl+Enter and choose Set Alias. The synthetic URL is `https://example.test/paired-fixture`.

- [Stock attached form](egui/default-form.jpg), source `805495b4d`, locked executable SHA-256 `AE6AD6142F76CC985BD0990E75769E6E6C3FE48552F18837A634FA53559F23A7`.
- [Corrected GPUI attached form](gpui/default-form.jpg), source in this checkpoint, locked executable SHA-256 `C29B8E4ADC211BEF1901432CC8A66E3E3BA388F91D3F4123DA71A161AF15873D`.

The stock form is approximately 340 × 210. The original GPUI form measured 500 × 340 with Cancel first. The corrected 380 × 250 form restores the URL caption, existing Alias, clear guidance and Save before Cancel. GPUI uses the workspace header and an independently scrollable body. Windows confirmed that Enter from the Alias input wrote the replacement alias to the exact URL, left the other bookmark intact and restored Search focus. Cancel discarded a draft on the preceding compact-layout build. No bookmark was opened.
