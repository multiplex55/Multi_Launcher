# Mouse Gesture Settings window picker reference

The [stock attached picker](egui/picker-attached.jpg) was captured November 29, 2026 from the same egui reference executable as the [parent form](../mouse-gesture-settings/README.md). A disposable profile with both Paste Sequence shortcuts unset opened Search `mg settings`, then Ignore windows → Select window. The 1516 × 937 dark launcher showed a 480 × 376 picker beside the 520 × 480 Settings form. Display scale was not recorded independently.

The parent is dimmed. The picker has Pop Out above a compact list of Add buttons with their offered titles and Close below. The visible titles are generic app windows from the test desktop. No title was added during this capture.

The GPUI candidate SHA-256 `9DBDD0BFC273EC14FF0A7599ED1CC7EAA598C9250414F5B331BF995CD0460AB3` ran in a disposable profile with the same dark theme and 1516 × 937 launcher. Windows accessibility was active. The 480-pixel picker is a modal inside the current parent. Its Add button becomes disabled when the title has already been applied. In the 522 × 512 native Settings window, the modal fit within the parent and retained the exact title selection workflow.

- [GPUI attached picker after Add](gpui/picker-attached-added.jpg)
- [GPUI native-parent picker after Add](gpui/picker-native-parent-added.jpg)

The independent GPUI picker candidate SHA-256 `CD8AF7C5EBEC521FB99DBF7CC7C93F13F964CFFBF31540CEE6F51D5E4D257FC5` opened at 482 × 412 physical pixels including frame chrome. Dock and Pop Out restored its moved position. [Independent native picker](gpui/picker-independent-native.jpg)
