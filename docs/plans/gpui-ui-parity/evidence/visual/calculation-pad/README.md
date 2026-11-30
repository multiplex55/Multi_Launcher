# Calculation Pad visual evidence

The stock Windows capture was taken on November 29, 2026 using the locked executable at SHA-256 `38C09DB23A042CB35CF72B156FF4FDB82422162A05019C9905400ABF526E11A8`. The disposable profile enabled Calculator and disabled both Paste Sequence shortcuts. The dark launcher measured 1516 × 937 physical pixels, with an approximately 900 × 650 attached Pad.

In Launcher Search, enter `calc pad`, open **Calculation Pad**, and enter two synthetic lines, `total = 7 + 5` and `r1 * 3`. The document stayed unsaved. Stock displays the source and Results side by side, with the document status and Config Menu above. The exact results are 12 and 36.

- [Stock two-line calculation](egui/two-line-results.jpg)

The GPUI replay terminated on the same Search route with a main-thread stack overflow. Separate attached frame and results builders still reproduced the crash in the first candidate. The corrected GPUI capture remains open.
