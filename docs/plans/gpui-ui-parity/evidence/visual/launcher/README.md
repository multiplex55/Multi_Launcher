# Launcher Windows evidence

## P002 Saved Actions watch

| State | Stock | GPUI |
| --- | --- | --- |
| Initial saved Search | [Stock](egui/p002-saved-actions-watch-initial.jpg) | [GPUI](gpui/p002-saved-actions-watch-initial.jpg) |
| Last usable results | [Stock](egui/p002-saved-actions-watch-last-good.jpg) | [GPUI](gpui/p002-saved-actions-watch-last-good.jpg) |
| Recovered Search | [Stock](egui/p002-saved-actions-watch-recovered.jpg) | [GPUI](gpui/p002-saved-actions-watch-recovered.jpg) |
| Edit App after external change | [Stock](egui/p002-saved-actions-watch-stale-editor.jpg) | [GPUI](gpui/p002-saved-actions-watch-stale-editor.jpg) |
| Attached Pinned chooser after replacement | [Stock](egui/p002-saved-actions-watch-pinned-refresh.jpg) | [GPUI](gpui/p002-saved-actions-watch-pinned-refresh.jpg) |

The [paired Windows replay](../../../VALIDATION_LOG.md#p002-saved-actions-watch) verified Search refresh without retyping, stale draft protection and a fresh checked save. After the Pinned chooser refreshed, Return could no longer activate the previous Jade item. Stock displayed full paths where GPUI shortened them. The last-good Search diagnostic appeared only in GPUI.
