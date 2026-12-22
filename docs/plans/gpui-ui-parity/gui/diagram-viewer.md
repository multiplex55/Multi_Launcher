# Diagram Viewer

G17 owns `diagram-viewer`. Current [Diagram Studio](diagram-studio.md) Open Viewer or the Visual View menu creates or focuses the distinct viewer. The child owns host generation, sizing, scope, camera and native lifecycle. Preview data comes from the authoritative Studio document.

| Criterion | Source-backed behavior |
| --- | --- |
| DIAGRAM-VIEW-01 | Observe the exact current Mermaid or Visual document and revision, pending state, errors and last good preview. Share the bounded render cache. Visual mode is read-only. Keep separate zoom, pan, minimap, Fit and 100% controls. |
| DIAGRAM-VIEW-02 | Preserve independent mode/geometry, eligible parent promotion, and scoped owner, viewport, keyboard and pointer roles. Native viewer can stay live while a docked root is hidden. Fit follows resize until manual zoom. |
| DIAGRAM-VIEW-03 | Accept current open/drag/focus/close only through exact retained parent and child receipt. Child Close retains Studio. Canceled parent dirty close retains the viewer. Accepted parent close retires it. Reject stale document, transition or simultaneous mutation input. |

Select `studio_usability_diagram_viewer_uses_a_distinct_callback_and_independent_camera`, `studio_usability_diagram_viewer_discard_close_and_reopen_are_generation_scoped`, `studio_usability_diagram_viewer_same_revision_document_switch_updates_identity`, `studio_usability_diagram_viewer_generic_resize_and_camera_share_one_render_result`, `diagram_viewer_jump_has_its_own_docked_and_native_owner` and `diagram_viewer_preview_drag_rejects_stale_discarded_and_transition_effects`. `G17-EGUI-DIAGRAM-VIEWER-DRAFT` covers native viewer entry, independent zoom, retained camera after parent Cancel and scoped child Close.
Paired Windows replay covers the attached GPUI and egui paths for initial Fit, independent zoom, dirty Cancel, child-only Close, stale-frame update and accepted parent Discard. GPUI drag and focus return also have Windows evidence. Keep the native host, Visual mode, camera scale and canvas controls open. [Paired replay](../evidence/visual/diagram-studio/README.md#paired-windows-mermaid-viewer)

## Mermaid Viewer native hosting checkpoint

The Mermaid Viewer supports native Pop Out and Dock with retained camera, frame and document. Exact parent and child mounts, exclusive host ownership, focus including staged dock delivery, guarded retirement, geometry and quit protect the retained viewer. Parent rehosting remains restricted while the child is active. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-viewer-hosting-and-asynchronous-window-switch-quick-tools)

## Visual Viewer checkpoint

Visual Viewer projects the typed committed shared scene using the parent asset cache. Independent read-only Fit, zoom and pan capture retain the same-document camera. Exact host and revision checks and stale retirement protect the viewer. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-viewer-and-asynchronous-file-search-quick-tools)
