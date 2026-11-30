# Attached Timer

November 30, 2026 Windows captures used the dark theme, the same 1516 × 937 launcher and the default approximately 480 × 320 attached form. Both Paste Sequence shortcuts were disabled. Search `timer` and select Open timer dialog.

- [Stock egui form](egui/attached-timer.jpg), locked build from `8cb75c578`.
- [GPUI compact form](gpui/attached-timer.jpg), same source with the compact layout applied.

Both group the duration inputs, name, sound and primary actions in that reading order. GPUI now fits its numeric picker on one row and keeps sound selection beside preview. Start, Close and Pop Out are visible together at default size. Stock places Pop Out above the duration and uses a sound selector. GPUI keeps Pop Out with its footer and cycles the selected sound.

The locked fast-dev build took 34.78 seconds. At default size, Start created the two-minute disposable timer. Reopening showed the exact active entry. Pause displayed its retained remaining time, Resume restarted the countdown, and Cancel removed it.

## Attached Alarm

The same dark-mode setup and default attached size were used with `alarm` and Open alarm dialog.

- [Stock egui Alarm](egui/attached-alarm.jpg), locked SHA-256 `1A7BF0448AF5FAC6879000BA622EB7C25EB8ABBE28EA07035AA11567EDB09D21`.
- [GPUI Alarm](gpui/attached-alarm.jpg), locked SHA-256 `EBEF10F6A5D9BCD02EDF6293F1B3059DB753AF2A3BB023A128CC6B98C31833F2`.

Both forms group time entry, the numeric picker, next occurrence preview, name, sound and primary actions. GPUI now gives the mode-specific time format by the field instead of the Timer duration example. The same Pop Out placement and sound control differences noted above apply.

The locked build took 32.86 seconds. At the default GPUI size, entering `1d 12:00` previewed the expected local noon. Start persisted the named alarm. Reopening and canceling that exact row emptied the disposable alarm store. Together with the Timer and Alarm transfer, persistence and completion replays, this establishes the ordinary Stage 3 workflow.
