# Note Editor visual evidence

On November 29, 2026, the locked Windows GPUI candidate built over `b81072a3f` at SHA-256 `76B449648202D3E7A3C87B87453A9FC2FE2A36B4BB3470DEA07E4B950DAD2CDD` opened the same synthetic note as the [Quick Notes replay](../quick-notes/README.md). The dark launcher measured 1516 × 937 physical pixels. The attached Note Editor was approximately 420 × 320 pixels. Both Paste Sequence shortcuts were disabled.

From Launcher Search `note`, select **edit notes** and click **Open** next to the synthetic note. The corrected render path displayed the exact heading and body. Split exposed the Markdown source alongside the rendered content. This replay left the draft unsaved.

- [GPUI Render](gpui/render.jpg)
- [GPUI Split](gpui/split.jpg)

A matched stock capture and checked native Note Editor window transitions remain open.

The stock egui baseline used the same executable and Markdown fixture, with Search `note open synthetic quick note` and the exact note result. Stock groups Pop Out, Save and view controls above the note, and widens the frame for Split. The source and preview sit side by side. The stock toolbar also exposes Find, Open Externally, details and outline actions.

- [Stock Render](egui/render.jpg)
- [Stock Split](egui/split.jpg)

The grouped GPUI candidate built over `2cc4eb149` used SHA-256 `3A213B00C7E98C9C80C34CC2223DE35A99F7E4BCFBB930FEC796A0A09716B2DE`. Pop Out, Save and mode selection now share the top toolbar. The Windows replay switched Render to Split, with source left and preview right. The attached frame remained approximately 420 × 320, and the Text area reached into the Close row at that height. Compact Split sizing and native transitions remain open.

- [Grouped GPUI Render](gpui/render-grouped.jpg)
- [Grouped GPUI Split](gpui/split-grouped.jpg)
