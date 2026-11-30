# Calculation Pad visual evidence

The stock Windows capture was taken on November 29, 2026 using the locked executable at SHA-256 `38C09DB23A042CB35CF72B156FF4FDB82422162A05019C9905400ABF526E11A8`. The disposable profile enabled Calculator and disabled both Paste Sequence shortcuts. The dark launcher measured 1516 × 937 physical pixels, with an approximately 900 × 650 attached Pad.

In Launcher Search, enter `calc pad`, open **Calculation Pad**, and enter two synthetic lines, `total = 7 + 5` and `r1 * 3`. The document stayed unsaved. Stock displays the source and Results side by side, with the document status and Config Menu above. The exact results are 12 and 36.

- [Stock two-line calculation](egui/two-line-results.jpg)

The GPUI replay terminated on the same Search route with a main-thread stack overflow. Separate attached frame and results builders still reproduced the crash in the first candidate. The corrected GPUI capture remains open.

The corrected GPUI candidate built over `16e572387` used SHA-256 `6A447FDE7F17AAB291658EDABC206E09CD2B32FCEF28BDC27AA60FA095F2FAEC`. The Pad opened from Search and evaluated the same two-line source to 12 and 36. The title and source are visible on entry, but Results currently sit below formatting and saved-document controls and require scrolling. Close offered Discard for the unsaved calculation.

- [GPUI source before scrolling](gpui/two-line-source.jpg)
- [GPUI results after scrolling](gpui/two-line-results.jpg)

The side-by-side candidate built over `4c4e555eb` used SHA-256 `A4077D58CD09A938D9C2E497D26E544E242EC172ACADE021EE6585B97F2D0FD1`. At the same default attached size, Source and Results showed both inputs and both values without scrolling. Dirty Pop Out retained the two-line calculation and its results. Dock retired the native window and restored both values in the attached Pad. Compact resizing and stock Config Menu grouping remain open.

- [GPUI side-by-side two-line calculation](gpui/two-line-side-by-side.jpg)

The Config disclosure candidate built over `2c4e38950` used SHA-256 `9BEE1636C4B01F711CE2DAE541C62EDA51DB41B8F9A102589A48EFE107717C80`. The Windows replay opened and hid Number format and Saved Pads, and resized the attached Pad to approximately 624 × 446 physical pixels. With Config closed, the two results stayed visible and their actions wrapped within Results. Closing the dirty Pad displayed Discard above the panes. Discard closed the Pad while leaving Search open.

- [GPUI with Config closed](gpui/two-line-config-collapsed.jpg)
- [GPUI compact view with wrapped result actions](gpui/two-line-config-compact.jpg)

The saved-document candidate built over `964c9bde4` used SHA-256 `653768D8743ED907383D48644DE7CCD3B77DB1C992FEA2AAD7B35B2DF285DD9B`. Save As persisted the synthetic Pad and immediately added its Open row to Saved Pads. New returned to an empty document. Opening the newly listed Pad without Refresh restored both source lines and recomputed 12 and 36.

On the saved-document candidate, switching from Automatic to Manual and editing `r1 * 3` to `r1 * 4` kept the prior 12 and 36 results visible as stale. Copy All and both per-row copy actions were disabled. Calculate returned 12 and 48 and restored current result actions. Switching back to Automatic and entering `r1 * 5` computed 60 without pressing Calculate. The synthetic draft was discarded.

- [GPUI manual stale results](gpui/manual-stale-results.jpg)

On the same saved-document candidate, a synthetic Pad put `19 * 3` on physical source line 34. The source pane initially showed only line 1. Scrolling Results exposed row 34 with value 57 while Source stayed at its original position. The row context action Go to source scrolled Source to the exact expression. The draft was discarded.

- [GPUI offscreen source revealed](gpui/offscreen-source-revealed.jpg)

On the same candidate, the replay changed `r1 * 3` to `r1 * 4` in the native Pad, then docked the calculation with result 48. The docked Undo button restored `r1 * 3` and 36. Redo restored `r1 * 4` and 48. Discard closed the unsaved Pad. This checks retained document history through the Pad controls. Keyboard shortcut delivery and exact caret position remain open.
