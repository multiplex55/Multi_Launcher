# Screenshot Editor

Keys 1–5 select stock palette colors. Brackets adjust thickness within the existing bounds. Keyboard routing respects editor focus, text input, modifiers and modal state, and retains undo and redo. [Focused verification](../VALIDATION_LOG.md#mkmacro-reference-capture-and-screenshot-editor-shortcuts) passed. Native interaction remains pending.

G18 owns `screenshot-editor`. An accepted capture opens the retained annotation utility when the configured editor policy permits it. The capture/delivery owner supplies RGBA and destination context. The editor owns markup, crop, history and explicit output.

| Criterion | Source-backed behavior |
| --- | --- |
| SHOT-EDIT-01 | Preserve captured source, requested starting Pen/Rectangle, supported Pen/Arrow/Rectangle/Highlight/Marker/Text/Redact tools, color/thickness, text size, zoom, crop and reachable controls. Existing undo/redo and shortcuts operate on the current markup. |
| SHOT-EDIT-02 | Compose markup in source pixels, then crop and output exact result. Preserve Solid/Blur/Pixelate bounds and settings, current preview/history identity and failure behavior. Display zoom cannot change export pixels. |
| SHOT-EDIT-03 | Explicit Save uses configured destination or selected PNG path with cancellation. Explicit Copy uses the approved edited RGBA and current extra-file preference. Close releases textures and has no implicit output. |

Select `screenshot_redaction_drag_captures_effects_and_history_shortcuts`, `screenshot_redaction_apply_edits_crops_after_effect_and_saved_png_matches`, `screenshot_marker_canvas_click_is_single_shot_zoomed_and_matches_preview_export`, `screenshot_redaction_render_error_never_displays_stale_pixels_or_retries_idle` and `screenshot_chrome_scaled_toolbar_controls_remain_reachable_without_editing_image`. Existing generated RGBA `ScreenshotEditor::new` fixtures avoid desktop capture. Native and GPUI evidence are pending.

GPUI replay verified Rectangle, Arrow, Pen, focused Undo/Redo, and Close without output on the existing captured image. The retained RGBA and shared history underpin the remaining tools and export. [Checkpoint](../CHECKPOINTS.md#g18-p113-basic-screenshot-markup)

Windows replay also verified Highlight, click Marker, and Solid/Blur/Pixelate with focused history. The source-pixel operations use the shared compositor. Text, zoom, crop, export, and broader native verification remain open. [Checkpoint](../CHECKPOINTS.md#g18-p113-screenshot-highlight-marker-and-redact)

The Text tool now places and commits retained input in source pixels. Windows verified Enter, Escape, draft-local Undo, tool-switch commit and the shared size control. Zoom, crop and export remain open. [Checkpoint](../CHECKPOINTS.md#g18-p113-screenshot-text)

GPUI viewport zoom, two-axis scrolling and secondary-drag crop are implemented with a single source-pixel transform. Focused cases verify crop bounds and compose-then-crop pixels. Native viewport replay and explicit export remain open. [Checkpoint](../CHECKPOINTS.md#g18-p113-screenshot-viewport-and-crop)

GPUI explicit Save now uses the configured path or cancellable PNG picker and publishes the exact compose-then-crop result. Focused tests cover PNG pixels and stale authority. Native GPUI picker and Save, clipboard Copy and extra-file delivery remain open. [Checkpoint](../CHECKPOINTS.md#g18-p113-screenshot-explicit-png-save)

GPUI explicit Copy now hands the exact accepted RGBA pixels to the image clipboard writer. The optional PNG starts after successful Copy and uses the same snapshot. Fake-sink evidence covers output bytes and effect ordering. Native clipboard and optional picker verification remain open. [Checkpoint](../CHECKPOINTS.md#g18-p113-screenshot-explicit-copy)

All stock Window, Desktop, and Region destinations consult the current Screenshot Settings at delivery. With the editor enabled, both destination labels open the retained editor and wait for its explicit output actions. With it disabled, both frontends use the same raw delivery path. Clipboard copies first, then saves a PNG when the extra-file option is enabled. The regular route saves and opens its PNG regardless of the clipboard extra-file option. Both use the effective Screenshot directory and stock timestamped filename.

## Active-window Screenshot replay

Stock opened Editor from the disposable active-window capture and verified Pen, Undo, Redo and explicit PNG Save. GPUI refused the covered window without writing output or history. Positive GPUI replay requires an unobstructed display. [Evidence](../VALIDATION_LOG.md#g18-p113-active-window-screenshot-obstruction)

Numeric entry, bounds and first-gesture ownership have focused automated coverage. No screen capture was performed in this batch. [B01 replay](../VALIDATION_LOG.md#b01-pad-controls-and-file-review)
