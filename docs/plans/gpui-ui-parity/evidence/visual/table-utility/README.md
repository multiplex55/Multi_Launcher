# Table Utility and CSV Viewer visual evidence

## Stock typed input and retained profiles

December 13, 2026, explicit egui on stable launcher SHA-256 `D11B593F0DDD36ECDFBBAB3F1820AFCA3FD463C0FDFD304BB845BD9130954BED`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with only Table Utility and CSV Viewer enabled and both Paste Sequence shortcuts unset.

Bare `csv` opened the strict CSV Viewer with comma delimiter and Has Header on. Typing `name,value`, `Alpha,2`, and `Beta,5` into the source left the output empty until Parse / Refresh. Parsing yielded two rows across two columns. Literal filter `Beta` left one visible, selected row across two columns. [Empty](egui/p3-table-egui-csv-empty.jpg) · [Parsed](egui/p3-table-egui-csv-parsed.jpg) · [Filtered](egui/p3-table-egui-csv-filtered.jpg)

Title Close followed by bare `table` opened Table Utility with the same source, accepted data and filter. Its new options were Auto delimiter, Has Header off and Lenient row widths, and the status identified the previous CSV parse. Clearing the filter and parsing `name,value,flag`, `Alpha,2,yes`, and `Beta,5` yielded three rows and three columns, with one parse diagnostic for the shorter row. No file or clipboard action was invoked. [Retained data](egui/p3-table-egui-table-open.jpg) · [Lenient result](egui/p3-table-egui-table-lenient.jpg)

## Paired Windows typed workflow

December 13, 2026, stable launcher SHA-256 `106488BE04E5308E0B41819850E9B2ED8CA719C874A9FDCD19325F0E9C891782` from `0c758c0c` and the Table/CSV changes committed with this record. Both frontends used identical starting settings, the dark 1516 × 937 launcher, and the same Computer Use application and clean shortcut configuration above.

Both frontends kept the CSV source unparsed until Parse / Refresh. Both CSV views loaded the same two rows and columns, sorted the value column descending, and filtered to Beta. Toggling the visible row moved between zero and one selected row across two columns. Title Close preserved the held source, filter and last accepted table for the subsequent Table Utility route. GPUI title Close and Escape restored Search focus.

Both Table profiles accepted the uneven fixture as three rows by three columns and showed the same diagnostic for the padded third record. GPUI column selection reduced the output to three rows by two columns. The attached GPUI view follows stock window size and section order. Initial placement, checkbox styling, spoken status, compact/move/resize replay, file and clipboard controls, JSON output and native hosting remain open.

| State | egui | GPUI |
| --- | --- | --- |
| CSV descending sort | [Capture](egui/p3-table-egui-paired-csv-sorted.jpg) | [Capture](gpui/p3-table-gpui-paired-csv-sorted.jpg) |
| Beta filter | [Capture](egui/p3-table-egui-paired-csv-filtered.jpg) | [Capture](gpui/p3-table-gpui-paired-csv-filtered.jpg) |
| Table with retained CSV result | [Capture](egui/p3-table-egui-paired-table-open.jpg) | [Capture](gpui/p3-table-gpui-paired-table-open.jpg) |
| Uneven-row diagnostic | [Capture](egui/p3-table-egui-paired-table-diagnostic.jpg) | [Capture](gpui/p3-table-gpui-paired-table-diagnostic.jpg) |

[Typed draft before Parse](gpui/p3-table-gpui-paired-csv-unparsed.jpg) · [Deselected row](gpui/p3-table-gpui-paired-csv-deselected.jpg) · [Deselected column](gpui/p3-table-gpui-paired-table-columns.jpg)

## Dock and caret baseline

Stock and GPUI Dock captures show native Pop Out, retained attached source and a second direct transfer. Stock ordinary typing preserved caret progression. GPUI's first correction exposed reversed insertion after Dock. [Replay](../../../VALIDATION_LOG.md#g16-table-dock-and-caret-baseline)

| Step | Stock egui | GPUI |
| --- | --- | --- |
| Pop Out | [Stock](egui/dock-pop.jpg) | [GPUI](gpui/dock-pop.jpg) |
| Dock | [Stock](egui/dock-docked.jpg) | [GPUI](gpui/dock-docked.jpg) |
| Direct transfer | [Stock](egui/dock-direct.jpg) | [GPUI](gpui/dock-direct.jpg) |
| Caret | [Stock typing](egui/dock-typed.jpg) | [GPUI reverse input](gpui/dock-reverse.jpg) |

### Corrected GPUI caret after Dock

[Matched typing](gpui/dock-typed.jpg) and [middle insertion and Backspace](gpui/dock-mid.jpg).
