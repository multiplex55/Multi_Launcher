# Legacy Macros visual baseline

On 2026-12-02, the stock Windows launcher used a disposable 1516 × 937 profile at 100% scale with both Paste Sequences shortcuts disabled. Exact `macro` showed **macro: edit macros** and opened the compact attached **Macros** window. It showed label/description rows and exact Edit/Remove actions above the fixed Add Macro and Close footer. The observed stock surface supported an attached presentation and exposed no Pop Out control. [Saved list](egui/list.jpg)

Edit kept the Identity and Steps sections in the same window. Save and Cancel stayed visible when the stock compact form scrolled. Automatic delay projected the 1.0 s default; turning it off exposed a per-step delay alongside Arguments, Up, Down and Remove. Add a step offered fuzzy Category, Filter, Arguments and provider results. [Compact edit](egui/edit-compact.jpg) · [Automatic delay](egui/edit-automatic.jpg) · [Category](egui/category.jpg) · [Provider result](egui/step-result.jpg) · [Manual delay](egui/step-manual.jpg)

Adding the inert `mkmacro list` result and setting a manual 0.3 s delay saved one step on **Inert legacy fixture**. The unrelated **Legacy witness** row remained unchanged. The canonical file SHA-256 was `560371B5FEC1AC0DC8E318B6F267ED54527926808FBC1F1F9D3D6542E5C37FC5` and the fixture exited 0. No macro or step was executed. [Saved acknowledgement](egui/saved.jpg)

A separate clone of the saved fixture removed only `Inert legacy fixture` through its saved row. Stock removed it immediately with the general destructive-confirmation preference enabled. The file retained only `Legacy witness` at SHA-256 `A3CDC3E0C495348735EDE1D9DB83541ECE0BE4DF71B8670AA10D177F5D639026`. The process exited 0. [Remaining witness](egui/removed.jpg)
