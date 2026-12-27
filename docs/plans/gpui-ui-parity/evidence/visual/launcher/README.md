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

## Direct History executable

Paired dark Windows controls showed the same exact saved executable row. The owned fixture titles reported each profile's absolute working directory. GPUI refused a row whose History file changed after rendering. [Replay](../../../VALIDATION_LOG.md#g05-p001-direct-history-executable-replay)

| View | Stock egui | GPUI |
| --- | --- | --- |
| History result | [Result](egui/history-direct.jpg) | [Result](gpui/history-direct.jpg) |
| Args and working directory witness | [Witness](egui/history-cwd.jpg) | [Witness](gpui/history-cwd.jpg) |
| Stale History refusal | | [Refusal](gpui/history-changed.jpg) |

## Command Help and Quick Help

Paired captures show the MultiManager catalog, usage examples and shared Help filtering. Stock uses movable overlays and GPUI stacks inline panels. In the shared-filter capture, Show examples is on in GPUI and off in stock. [Replay](../../../VALIDATION_LOG.md#g05-p001-command-help-and-quick-help-navigation)

| View | Stock egui | GPUI |
| --- | --- | --- |
| MultiManager | [Catalog](egui/help-mm.jpg) | [Catalog](gpui/help-mm.jpg) |
| Examples | [Examples](egui/help-mm-examples.jpg) | [Examples](gpui/help-mm-examples.jpg) |
| Shared filtering | [Help](egui/help-shared.jpg) | [Help](gpui/help-shared.jpg) |

## Omni mixed categories

Paired dark Windows captures show the same initial Calendar, Folder, Note and Todo order, included-category Settings and the exact Note. Stock uses general Save and GPUI saves the Omni section. [Replay](../../../VALIDATION_LOG.md#g05-p006-omni-mixed-categories)

| View | Stock egui | GPUI |
| --- | --- | --- |
| Mixed results | [Results](egui/omni-mixed.jpg) | [Results](gpui/omni-mixed.jpg) |
| Included categories | [Settings](egui/omni-settings.jpg) | [Settings](gpui/omni-settings.jpg) |
| Exact Note | [Note](egui/omni-note.jpg) | [Note](gpui/omni-note.jpg) |

## Timer and Alarm draft

The baseline Alarm draft retained its time and name across host changes. Before correction, GPUI displayed two Play controls. [Replay](../../../VALIDATION_LOG.md#g23-p017-timer-controls-and-alarm-draft)

- [Stock detached Alarm](egui/alarm-draft-detached.jpg)
- [GPUI duplicate Play](gpui/alarm-draft-duplicate.jpg)
- [Corrected GPUI detached Alarm](gpui/alarm-draft-detached.jpg)

The three captures measure 482 × 352. The corrected GPUI view has one Play action.

## Web provider browser handoffs

Ten paired dark 1518 × 969 captures show the launcher results for five exercised routes. [Replay](../../../VALIDATION_LOG.md#g05-p015-web-provider-browser-handoffs)

| Query prefix | Stock egui | GPUI |
| --- | --- | --- |
| rs | [Stock](egui/web-provider-rs.jpg) | [GPUI](gpui/web-provider-rs.jpg) |
| osrs | [Stock](egui/web-provider-osrs.jpg) | [GPUI](gpui/web-provider-osrs.jpg) |
| red | [Stock](egui/web-provider-red.jpg) | [GPUI](gpui/web-provider-red.jpg) |
| yt | [Stock](egui/web-provider-yt.jpg) | [GPUI](gpui/web-provider-yt.jpg) |
| weather | [Stock](egui/web-provider-weather.jpg) | [GPUI](gpui/web-provider-weather.jpg) |

## Help minimize and restore

Paired 1518 × 969 captures show the retained Help query, filter and result after restoring the exact minimized launcher. [Stock](egui/help-restored.jpg) · [GPUI](gpui/help-restored.jpg) · [Replay](../../../VALIDATION_LOG.md#g05-help-minimize-and-restore)
