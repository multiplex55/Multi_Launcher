# Clipboard Modify visual evidence

The stock egui baseline was captured on November 29, 2026, from commit `094057527` with the locked `fast-dev` Windows launcher. The executable SHA-256 was `59C618BB0701D954AB2E3073BA26C2950606308D29242624DDC2E7B1129E2901`. The owned profile used the dark theme and the established 1516 × 937 physical-pixel launcher viewport. Both Paste Sequence shortcuts were disabled. Display scaling was held constant across the replays.

In Launcher Search, type `cm` and select **Open Clipboard Modify**. In the attached Modify tab, replace Source with two synthetic lines, `alpha beta` and `second line`. Add the default Uppercase stage and scroll the body to inspect Result.

- [Stage and source](egui/uppercase-stage.jpg)
- [Uppercase result](egui/uppercase-result.jpg)

The reference uses a compact horizontal tab and stage toolbar, followed by Source, Stages and Result in reading order. The attached frame has Pop Out in its title area and a fixed horizontal footer with Apply, Apply and Close, Copy Result and Cancel.

The GPUI Windows candidate was built over `0076b43f3` with the attached frame, section and stage row render changes in this checkpoint. Its executable SHA-256 was `75917C325DE53DC3AEF2C65962EE7FC309386302B65B84744C707C9569EAB5D5`. It used the same date, display, dark theme, route and synthetic fixture.

- [GPUI Uppercase result](gpui/uppercase-result.jpg)

The corrected candidate opened through Search, accepted both lines and displayed the correct uppercase preview. Its remaining structural differences are a full-width Pop Out control beneath a duplicate title, scattered stage and reset controls, and stacked effect buttons below the visible portion of the attached frame. Compact layout and native Dock/Pop Out acceptance remain open.
