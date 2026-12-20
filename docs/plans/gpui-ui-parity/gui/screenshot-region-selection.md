# Screenshot Region Selection

G18 owns `screenshot-region-selection` as an external Windows Snipping Tool handoff. Immediate or delayed Region, Region Markup and Region Clip reach `actions::screenshot` through the typed screenshot command. Windows owns the selection UI. The application owns acquisition timing and result delivery.

| Criterion | Source-backed behavior |
| --- | --- |
| SHOT-REGION-01 | Use the current region destination policy and accepted capture owner. Snapshot existing clipboard image identity, invoke Windows region selection and poll within the existing bound. A changed valid RGBA image is the existing completion condition. |
| SHOT-REGION-02 | Preserve typed cancellation/timeout/error and avoid success/history on missing result. Delayed caller retires stale results and restores its own parking authority. The current clipboard comparison does not establish provenance. |
| SHOT-REGION-03 | Deliver current capture to the existing [Screenshot Editor](screenshot-editor.md), clipboard or file path according to the current request and configured policy. Existing Snipping Tool window lifecycle belongs to Windows. |

Use integration target `screenshot_cancel` for changed snapshots, timeouts, cancellation classification and rejection of an image read after cancellation. These closure-fed fixtures avoid system clipboard and screen interaction.

GPUI routes immediate and delayed Region to the retained Editor with Rectangle or Pen selected. Immediate capture checks the visible launcher at the worker grant. Delayed capture requires the verified launcher park and countdown hide before granting. Typed or GPUI Escape cancellation retires the receipt and interrupts polling. Escape inside the stock picker ends Windows selection, which GPUI observes as no changed image by the existing deadline. The clipboard comparison still cannot determine image provenance. Region-to-clipboard and the file fallback now use the common delivery policy. Isolated live selection remains open. [Region validation](../VALIDATION_LOG.md#g18-p113-region-screenshot-editor-routes)

MkMacro loads monitor descriptors on admission and supports refresh. Desktop preview draws current per-monitor overlays. Monitor, window and client previews use their corresponding stock overlays. Stale monitor selections are rejected. Native verification remains pending.
