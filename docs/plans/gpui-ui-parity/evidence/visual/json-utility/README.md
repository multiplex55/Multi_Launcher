# JSON Utility visual evidence

## Stock floating window and essential JSON workflow

An explicit egui launch used executable SHA-256 `7B63F2F942B6A992FC55E3E3F22AA3363AD97C30CCFAD4687C949BAEF89279C6` with an owned 1516 × 937 launcher at 100% scaling. The passive saved JSON Utility pin opened a blank 700 × 480 attached window with its own title, close control, Pop Out and resize grip. Both Paste Sequences shortcuts were disabled before startup. [Attached default](egui/floating-default.jpg)

Format expanded the synthetic source `{"fixture":["β",2]}`. Tree search for `β` reported one match and selected the exact JSON Pointer `/fixture/0`. Minify and Text restored the exact compact source. [Formatted source](egui/formatted-source.jpg) · [Tree pointer](egui/tree-pointer.jpg) · [Minified source](egui/minified-source.jpg)

Pop Out opened the owned native JSON Utility window with the same source. Dock restored the same source in the attached frame. The disposable process exited 0. The replay did not request clipboard access. [Native](egui/native-retained-source.jpg) · [Docked](egui/docked-retained-source.jpg)
