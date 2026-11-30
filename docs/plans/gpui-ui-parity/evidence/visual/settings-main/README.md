# Native Settings geometry

GUI ID `settings-main`. Captured November 29, 2026 on Windows in a disposable profile without a saved Settings native rectangle. Both Paste Sequence shortcuts were unset. The GPUI launcher measured 1516 × 937 physical pixels and used the dark theme. Display scaling was not independently measured. Candidate SHA-256 `FAA37FA1E91C713B4C0BB8F2A675F05AFCCE5427B5ACFD3E9D2D19D03C4AEDD4` was built from this checkpoint.

Settings → Edit Settings → Pop Out opened Settings at 642 × 485 physical pixels including window chrome. A title-bar drag moved the origin from (925, 570) to (805, 610). Dock and Pop Out restored the latter origin and the same dimensions. The capture covers native GPUI geometry. An equivalent stock Settings comparison remains open.

- [Settings after native geometry restoration](gpui/native-geometry-restored.jpg)

On November 30, 2026, the dark 642 × 485 native Settings window opened from `settings preserve command` in the 1516 × 937 launcher. Both Paste Sequence shortcuts were disabled. After selecting the Search settings result, the Actions and Feedback section and its scoped Save control were reachable without maximizing. Toggling Preserve and saving persisted the exact Boolean. Dock retained the controls in the attached editor. The source is in this checkpoint and the locked artifact SHA-256 is `2B45EA313FC5E3953BEEC570CC28472558BA9366E5CE9B66A35ECACDE68AB4C0`.

- [Compact native Actions and Feedback](gpui/compact-actions-feedback.jpg)

The Search & Results section uses the same bounded-scroll layout. On November 30, 2026, `settings autocomplete` opened the attached editor, then Pop Out transferred it to the 642 × 485 native window. Selecting Query autocomplete revealed Search & Results, where the option could be changed. Scrolling the section exposed Save Search Settings without maximizing, and Save persisted `query_autocomplete: false`. The locked artifact built in 25.43 seconds from this checkpoint with SHA-256 `AD1A00539F8F123F6BCD4AE40571B416BAEFF526402F03BDF84DB06746C91D75`. The disposable profile used the same dark launcher and had both Paste Sequence shortcuts disabled.

- [Search Settings Save at compact native size](gpui/compact-search-save.jpg)
