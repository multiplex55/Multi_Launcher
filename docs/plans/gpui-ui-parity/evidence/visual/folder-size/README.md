# Folder Size matched Windows replay

Both frontends scanned the same generated tree, with a 3-byte top-level file, a 5-byte file under Nested, and an empty directory. Folder selection stayed idle until Scan. Recursive scan reported 8 bytes and zero issues. The report exposed Nested, top.bin, and Empty. Both showed the table and treemap. Opening Nested and navigating Up retained the original report, and the next explicit nonrecursive scan returned 3 bytes. Pop Out and Dock preserved that result. Both owned processes exited 0.

| View | Stock egui | GPUI |
| --- | --- | --- |
| Recursive table | [Table](egui/recursive-table.jpg) | [Table](gpui/recursive-table.jpg) |
| Recursive combined view | [Both](egui/recursive-both.jpg) | [Both](gpui/recursive-both.jpg) |
| Native nonrecursive window | [Native](egui/native-nonrecursive.jpg) | [Native](gpui/native-nonrecursive.jpg) |

The stock attached tool uses its own internal floating frame and places the table and treemap side by side. GPUI displays an inline attached pane and stacks the combined views. The replay covered scan and read-only navigation without exercising clipboard, Explorer, or File Search prefill. [Validation](../../../VALIDATION_LOG.md#g10-p201-folder-size-matched-windows-replay)
