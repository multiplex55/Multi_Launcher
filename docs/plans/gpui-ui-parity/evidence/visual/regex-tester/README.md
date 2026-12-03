# Regex Tester visual evidence

## Stock floating and native Regex Tester

The stock run used artifact `3216ECC805F693CBCC1D0120EBB980569FC0BEE450E98B6ED1EB0D5EE98F2E7A` and matched 1516 × 937 launcher settings at 100% scaling. Both Paste Sequence shortcuts were disabled. The saved docked pin opened an independent 960 × 680 frame with the Pattern, flags, Test Text and Matches workspace. [Default](egui/floating-default.jpg)

Pattern `(?P<word>é+)(x)?` and Test Text `é éx` showed two exact matches. Selecting the second highlighted `éx` and showed Match 2 of 2. Pop Out opened the stock 962 × 712 native window with the same inputs and selection. Dock restored the same attached draft. [Matches](egui/unicode-matches.jpg) · [Selected match](egui/second-match.jpg) · [Native](egui/native-retained.jpg) · [Docked](egui/docked-retained.jpg)

The unsupported look-around pattern `(?<=é)x` showed the exact Rust parser error and invalid-pattern state. The disposable history contained just the accepted Unicode pattern and default Unicode flags. Both launches exited 0. No clipboard operation was requested. [Diagnostic](egui/unsupported-pattern.jpg)
