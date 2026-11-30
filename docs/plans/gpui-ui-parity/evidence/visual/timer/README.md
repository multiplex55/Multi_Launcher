# Attached Timer

November 30, 2026 Windows captures used the dark theme, the same 1516 × 937 launcher and the default approximately 480 × 320 attached form. Both Paste Sequence shortcuts were disabled. Search `timer` and select Open timer dialog.

- [Stock egui form](egui/attached-timer.jpg), locked build from `8cb75c578`.
- [GPUI compact form](gpui/attached-timer.jpg), same source with the compact layout applied.

Both group the duration inputs, name, sound and primary actions in that reading order. GPUI now fits its numeric picker on one row and keeps sound selection beside preview. Start, Close and Pop Out are visible together at default size. Stock places Pop Out above the duration and uses a sound selector. GPUI keeps Pop Out with its footer and cycles the selected sound.

The locked fast-dev build took 34.78 seconds. At default size, Start created the two-minute disposable timer. Reopening showed the exact active entry. Pause displayed its retained remaining time, Resume restarted the countdown, and Cancel removed it.
