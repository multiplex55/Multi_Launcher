# Regex Tester visual evidence

## Stock floating and native Regex Tester

The stock run used artifact `3216ECC805F693CBCC1D0120EBB980569FC0BEE450E98B6ED1EB0D5EE98F2E7A` and matched 1516 × 937 launcher settings at 100% scaling. Both Paste Sequence shortcuts were disabled. The saved docked pin opened an independent 960 × 680 frame with the Pattern, flags, Test Text and Matches workspace. [Default](egui/floating-default.jpg)

Pattern `(?P<word>é+)(x)?` and Test Text `é éx` showed two exact matches. Selecting the second highlighted `éx` and showed Match 2 of 2. Pop Out opened the stock 962 × 712 native window with the same inputs and selection. Dock restored the same attached draft. [Matches](egui/unicode-matches.jpg) · [Selected match](egui/second-match.jpg) · [Native](egui/native-retained.jpg) · [Docked](egui/docked-retained.jpg)

The unsupported look-around pattern `(?<=é)x` showed the exact Rust parser error and invalid-pattern state. The disposable history contained just the accepted Unicode pattern and default Unicode flags. Both launches exited 0. No clipboard operation was requested. [Diagnostic](egui/unsupported-pattern.jpg)

A separate saved pin with remembered native presentation opened a blank independent Regex Tester at startup. The docked pin retained its frame when its title Close was invoked. [Saved native pin](egui/saved-native-pin.jpg)

## GPUI floating and native Regex Tester

Artifact `0E3D38D17F4CE63F7CBD91817A8940C37739A31204100D46B4F3FC24AC11B4EE` opened exact typed `regex` into the saved Dock presentation. The same fixture produced the Unicode matches and exact capture details. The second match remained selected through Pop Out at the matched 962 × 712 native size. Both Pattern and Test Text accepted immediate replacement of their retained selections after Pop Out and Dock, and Undo restored the exact inputs. The attached frame moved and resized over Search and Dashboard without losing its draft. [Default](gpui/floating-default.jpg) · [Matches](gpui/unicode-matches.jpg) · [Selected match](gpui/second-match.jpg) · [Native](gpui/native-retained.jpg) · [Docked](gpui/docked-retained.jpg) · [Resized](gpui/floating-resized-dashboard.jpg)

Invalid input retired the prior match rows. The displayed diagnostic showed the first parser-error line. The later look-around reason is still clipped. The two history files matched SHA-256 `32AC31E007B2589809D7B319E1196EAE30884A4A5B215C50B2DE678A4E41992F`. GPUI cold restart listed the exact accepted Unicode pattern and loaded it into Pattern. All fixtures exited 0. Passive saved pin startup and clipboard effects remain open. [Invalid state](gpui/unsupported-pattern.jpg)

## GPUI saved pin and complete parser diagnostic

The later pin candidate passively restored both presentations with Search focused. The attached and native title Close controls kept the pin. The attached toolbar unpin persisted to settings. Dock retained the unsupported pattern and complete parser message in the same attached editor. The 962 × 712 saved native capture pairs with the stock saved native capture above. [Attached pin](gpui/saved-docked-pin.jpg) · [Full diagnostic](gpui/complete-parser-diagnostic.jpg) · [Native pin](gpui/saved-native-pin.jpg)
