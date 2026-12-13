# Table Utility and CSV Viewer visual evidence

## Stock typed input and retained profiles

December 13, 2026, explicit egui on stable launcher SHA-256 `D11B593F0DDD36ECDFBBAB3F1820AFCA3FD463C0FDFD304BB845BD9130954BED`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with only Table Utility and CSV Viewer enabled and both Paste Sequence shortcuts unset.

Bare `csv` opened the strict CSV Viewer with comma delimiter and Has Header on. Typing `name,value`, `Alpha,2`, and `Beta,5` into the source left the output empty until Parse / Refresh. Parsing yielded two rows across two columns. Literal filter `Beta` left one visible, selected row across two columns. [Empty](egui/p3-table-egui-csv-empty.jpg) · [Parsed](egui/p3-table-egui-csv-parsed.jpg) · [Filtered](egui/p3-table-egui-csv-filtered.jpg)

Title Close followed by bare `table` opened Table Utility with the same source, accepted data and filter. Its new options were Auto delimiter, Has Header off and Lenient row widths, and the status identified the previous CSV parse. Clearing the filter and parsing `name,value,flag`, `Alpha,2,yes`, and `Beta,5` yielded three rows and three columns, with one parse diagnostic for the shorter row. No file or clipboard action was invoked. [Retained data](egui/p3-table-egui-table-open.jpg) · [Lenient result](egui/p3-table-egui-table-lenient.jpg)
