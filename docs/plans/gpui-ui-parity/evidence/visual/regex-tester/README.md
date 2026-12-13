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

## Paired Substitution controls

Stock and GPUI used the same launcher SHA-256 `5977843AFE313F4A5405A4F786BC153C0BFDE361C08527572E01EE287ABA2D3D`. At 962 × 712, both showed the disabled explanation, then expanded `<${word}$$>` against `é éx` into `<é$> <é$>` with two replacements and 11 output bytes. Both showed the warning for an admitted 1025-byte draft without a Clear action. GPUI retained the second match and unchanged Test Text after the replacement edits. [Stock disabled](egui/p112-sub-egui-disabled.jpg) · [Stock result](egui/p112-sub-egui-result.jpg) · [Stock warning](egui/p112-sub-egui-large.jpg) · [GPUI disabled](gpui/p112-sub-gpui-disabled.jpg) · [GPUI result](gpui/p112-sub-gpui-result.jpg) · [GPUI warning](gpui/p112-sub-gpui-large.jpg) · [GPUI retained match](gpui/p112-sub-gpui-retained-match.jpg)

At 666 × 483, both displayed the exact count. Stock clipped the result text at the information viewport. GPUI displayed the result and retained its template through Dock and Pop Out. GPUI still scrolls the entire workspace to reach Substitution. [Stock compact](egui/p112-sub-egui-compact.jpg) · [GPUI compact](gpui/p112-sub-gpui-compact.jpg) · [GPUI Dock](gpui/p112-sub-gpui-docked.jpg) · [GPUI Pop Out](gpui/p112-sub-gpui-popout.jpg)

## Paired information selector

The linked artifact `962B4104D52F97260B71B04EF5F396316D268E91887860AB1B301F4EA3FBFAC6` was used for both frontends. At 962 × 712, the information selector sits beside Test Text and retains Selected match through Dock and Pop Out. At 666 × 483, the information pane stacks below the editor. GPUI independently scrolls the pane and the compact parser diagnostic, leaving the navigation footer visible. The stock compact parser reason fits immediately. The GPUI Selected match details and title chrome remain visually distinct.

- Stock [Selector first choices](egui/p112-info-egui-order-top.jpg) · [Selector last choices](egui/p112-info-egui-order-bottom.jpg) · [Syntax](egui/p112-info-egui-syntax.jpg) · [Selected match](egui/p112-info-egui-selected.jpg) · [Hidden info](egui/p112-info-egui-hidden.jpg) · [Dock](egui/p112-info-egui-docked.jpg) · [Pop Out](egui/p112-info-egui-rehost.jpg) · [Compact invalid](egui/p112-info-egui-compact-invalid.jpg) · [Compact Test Cases](egui/p112-info-egui-compact-cases.jpg)
- GPUI [Selector first choices](gpui/p112-info-gpui-order-top.jpg) · [Selector last choices](gpui/p112-info-gpui-order-bottom.jpg) · [Syntax](gpui/p112-info-gpui-syntax.jpg) · [Selected match](gpui/p112-info-gpui-selected.jpg) · [Hidden info](gpui/p112-info-gpui-hidden.jpg) · [Dock](gpui/p112-info-gpui-docked.jpg) · [Pop Out](gpui/p112-info-gpui-rehost.jpg) · [Compact invalid](gpui/p112-info-gpui-compact-invalid.jpg) · [Open explanation](gpui/p112-info-gpui-explanation.jpg) · [Jump](gpui/p112-info-gpui-jump.jpg) · [Compact Test Cases after Escape](gpui/p112-info-gpui-compact-escape.jpg) · [Compact scroll](gpui/p112-info-gpui-compact-scroll.jpg)

## Paired Selected match details

Both frontends used SHA-256 `856648A30697CD340BB711F7831A8588181B77842A22E964DB700359BB698933`. The fixture checked the named/numbered menu, exact Unicode match and capture ranges, the unmatched and zero-width cases, full match and capture text, and compact scrolling. Both retained Capture #2 through host transitions. GPUI also carried the expanded details across hosts. Local Copy was inspected for enabled and disabled states. Actual clipboard effects and styling differences remain open.

- Stock [Capture choices](egui/p112-detail-egui-menu.jpg) · [Unmatched](egui/p112-detail-egui-unmatched.jpg) · [Expanded text](egui/p112-detail-egui-expanded.jpg) · [Dock](egui/p112-detail-egui-docked.jpg) · [Matched empty](egui/p112-detail-egui-empty.jpg) · [Compact capture controls](egui/p112-detail-egui-compact.jpg)
- GPUI [Capture choices](gpui/p112-detail-gpui-menu.jpg) · [Unmatched](gpui/p112-detail-gpui-unmatched.jpg) · [Expanded text](gpui/p112-detail-gpui-expanded.jpg) · [Dock](gpui/p112-detail-gpui-docked.jpg) · [Matched empty](gpui/p112-detail-gpui-empty.jpg) · [Compact capture controls](gpui/p112-detail-gpui-compact.jpg) · [Pop Out](gpui/p112-detail-gpui-rehost.jpg)

## Paired long disclosures

Both frontends separately scrolled the same 992-byte, 36-line match and capture to `END_OF_MATCH`, keeping the input editor, selector and navigation footer in place. No clipboard action was invoked. [Stock tails](egui/p112-long-egui-capture-tail.jpg) · [GPUI tails](gpui/p112-long-gpui-capture-tail.jpg)
