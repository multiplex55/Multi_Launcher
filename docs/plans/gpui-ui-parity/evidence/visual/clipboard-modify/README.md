# Clipboard Modify visual evidence

The stock egui baseline was captured on November 29, 2026, from commit `094057527` with the locked `fast-dev` Windows launcher. The executable SHA-256 was `59C618BB0701D954AB2E3073BA26C2950606308D29242624DDC2E7B1129E2901`. The owned profile used the dark theme and the established 1516 × 937 physical-pixel launcher viewport. Both Paste Sequence shortcuts were disabled. Display scaling was held constant across the replays.

In Launcher Search, type `cm` and select **Open Clipboard Modify**. In the attached Modify tab, replace Source with two synthetic lines, `alpha beta` and `second line`. Add the default Uppercase stage and scroll the body to inspect Result.

- [Stage and source](egui/uppercase-stage.jpg)
- [Uppercase result](egui/uppercase-result.jpg)

The reference uses a compact horizontal tab and stage toolbar, followed by Source, Stages and Result in reading order. The attached frame has Pop Out in its title area and a fixed horizontal footer with Apply, Apply and Close, Copy Result and Cancel.

The GPUI Windows candidate was built over `0076b43f3` with the attached frame, section and stage row render changes in this checkpoint. Its executable SHA-256 was `75917C325DE53DC3AEF2C65962EE7FC309386302B65B84744C707C9569EAB5D5`. It used the same date, display, dark theme, route and synthetic fixture.

- [GPUI Uppercase result](gpui/uppercase-result.jpg)

The corrected candidate opened through Search, accepted both lines and displayed the correct uppercase preview. Its remaining structural differences are a full-width Pop Out control beneath a duplicate title, scattered stage and reset controls, and stacked effect buttons below the visible portion of the attached frame. Compact layout and native Dock/Pop Out acceptance remain open.

The next candidate, built over `fb355b089`, moved the effect actions to a fixed horizontal footer and removed the duplicate heading. The locked Windows executable SHA-256 was `200FBF3C2CE46CA661E5189F5E21D80D8859548E1ADA9A315DC0B4229818A6DF`. The 1516 × 937 replay retained the two-line source, Uppercase stage and correct preview through native Pop Out and Dock. The stage controls still occupy separate rows, and compact sizing remains open.

- [GPUI Uppercase result with fixed footer](gpui/uppercase-result-fixed-footer.jpg)

The grouped-toolbar candidate was built over `dd83592a5`. Its locked Windows executable SHA-256 was `F5EF98236956FCC61D0D6CFA5C689D13997730BA6C5074FF207798A512131740`. Add stage, Reload clipboard, Reset, Wrap preview and Cancel Preview share a wrapping toolbar above Source. In the same 1516 × 937 launcher, the attached frame was resized to approximately 620 × 460 physical pixels. Scrolling revealed both result lines and all four footer actions stayed visible.

- [GPUI compact scrolled Uppercase result](gpui/uppercase-result-compact.jpg)

The chooser candidate was built over `7a39f1a02` with executable SHA-256 `F5DD0E641B5A6051D23A61FCC610782717EE5238AF43783EA603DDEF66F55E87`. Windows replay selected Lowercase before Add stage, transformed `Alpha BETA` and `Second LINE` to lowercase, and retained the selected operation through Pop Out and Dock. Clipboard-write verification remains open.

- [GPUI selected Lowercase stage and result](gpui/lowercase-stage-chooser.jpg)
