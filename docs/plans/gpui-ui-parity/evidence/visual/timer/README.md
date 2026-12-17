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

### Create Timer and Set Alarm authoring layout

The `41B581` stable Windows launcher ran both frontends at 1516 × 937 with matched dark settings, no saved Timer geometry and both Paste Sequence hotkeys unset. Stock Create Timer and Set Alarm opened at x17, y47 with 480 × 320 attached bounds, a centered mode title, Pop Out first, and compact inline labels. Sound opened a scrollable chooser with None selected. Escape dismissed only that chooser. GPUI opened at x29, y157 with the same outer size, a left-aligned short caption, near-full-width stacked inputs, a cycling Sound button and Pop Out in the footer. [egui Timer](egui/dec11-timer-egui-authoring-attached.jpg) · [GPUI Timer](gpui/dec11-timer-gpui-authoring-attached.jpg) · [egui Sound](egui/dec11-timer-egui-authoring-sound.jpg) · [GPUI Sound](gpui/dec11-timer-gpui-authoring-sound.jpg)

Both retained the disposable name and the same next-alarm preview from `1d 12:00` through Pop Out and Dock. Stock opened a 482 × 352 native Set Alarm. GPUI opened a 1906 × 1052 native window titled Timer with no previous Timer geometry. Cancel or Close after Dock left no alarm file in either profile. [egui attached](egui/dec11-timer-egui-alarm-authoring-attached.jpg) · [GPUI attached](gpui/dec11-timer-gpui-alarm-authoring-attached.jpg) · [egui native](egui/dec11-timer-egui-alarm-authoring-native.jpg) · [GPUI native](gpui/dec11-timer-gpui-alarm-authoring-native.jpg) · [GPUI after Dock](gpui/dec11-timer-gpui-alarm-authoring-docked.jpg)

### Paired Timer Sound and Alarm authoring

GPUI `43FB3B` matched the stock attached 480 × 320 frame and native 482 × 352 Set Alarm title and bounds. GPUI retained the disposable name and `1d 12:00` draft through Pop Out and Dock, saved the expected alarm, and removed it through Cancel. The silent two-minute Countdown also started and was cancelled in its isolated profile. [Attached Alarm](gpui/dec11-timer-gpui-alarm-reconciled-attached.jpg) [Native Alarm](gpui/dec11-timer-gpui-alarm-reconciled-native.jpg) [Docked Alarm](gpui/dec11-timer-gpui-alarm-reconciled-docked.jpg) [Started Alarm](gpui/dec11-timer-gpui-alarm-reconciled-started.jpg) [Running Alarm](gpui/dec11-timer-gpui-alarm-reconciled-running.jpg)

The paired `FAF3FE` Sound replay ran at 1516 × 937 with matching initial settings. Both selected Alarm.wav by mouse and escaped only the open chooser. GPUI selected Alarm02.wav with arrow keys and Enter while restoring Duration focus. Both drafts were cancelled. Stock showed a taller row and a blue selected background where GPUI used a compact checked row. No sound was played. [Stock form](egui/dec11-timer-egui-sound-final-form.jpg) [Stock chooser](egui/dec11-timer-egui-sound-final-open.jpg) [Stock pointer](egui/dec11-timer-egui-sound-final-pointer.jpg) [Stock Escape](egui/dec11-timer-egui-sound-final-escape.jpg) [GPUI chooser](gpui/dec11-timer-gpui-sound-final-open.jpg) [GPUI pointer](gpui/dec11-timer-gpui-sound-final-pointer.jpg) [GPUI keyboard highlight](gpui/dec11-timer-gpui-sound-final-highlight.jpg) [GPUI keyboard selection](gpui/dec11-timer-gpui-sound-final-keyboard.jpg) [GPUI Escape](gpui/dec11-timer-gpui-sound-final-escape.jpg)

### Paired Sound spacing and stock picker scrub

The `E26467` pair placed the Timer Sound trigger at about y258 with a filled triangle. GPUI still selected one sound by mouse and another via arrow keys and Enter. Escape dismissed the menu only. GPUI kept named standard menu actions. The row spacing and selected fill remain different. [Stock form](egui/dec11-timer-egui-final-form.jpg) [GPUI form](gpui/dec11-timer-gpui-final-form.jpg) [Stock menu](egui/dec11-timer-egui-final-sound.jpg) [GPUI menu](gpui/dec11-timer-gpui-final-sound.jpg) [Mouse](gpui/dec11-timer-gpui-final-mouse.jpg) [Keyboard](gpui/dec11-timer-gpui-final-keyboard.jpg) [Escape](gpui/dec11-timer-gpui-final-escape.jpg)

Stock's controller drag from x190 to x267 changed Minutes from 0 to 19 and Duration to `0:19:00`. A longer drag clamped to `0:59:00`. A settled Alarm draft `1d 12:00` changed to `1d 12:19` with the next-day preview. Both drafts were cancelled. [Minutes](egui/dec11-timer-egui-scrub-77px.jpg) [Clamp](egui/dec11-timer-egui-scrub-clamped.jpg) [Dated Alarm](egui/dec11-timer-egui-alarm-scrub-dated.jpg)

On paired `8FA862`, the controller's 40-pixel gesture applied 10 stock Minutes and 40 GPUI Minutes. A 77-pixel GPUI gesture clamped at 59. A click still allowed typed editing. GPUI's dated Alarm preserved `1d` through its scrub and refused to change the invalid Time draft. Nothing was scheduled. Stock consumes the frame delta only while a drag is held, and GPUI consumes each delivered move. The controller exposes a single end-to-end drag, so a paced held-pointer comparison remains open. [Stock 40 px](egui/dec11-timer-egui-scrub-40px-exact.jpg) [GPUI 40 px](gpui/dec11-timer-gpui-scrub-40px.jpg) [GPUI clamp](gpui/dec11-timer-gpui-scrub-77px.jpg) [Click-edit](gpui/dec11-timer-gpui-scrub-click-edit.jpg) [Dated Alarm](gpui/dec11-timer-gpui-alarm-scrub-40px.jpg) [Invalid Alarm](gpui/dec11-timer-gpui-alarm-scrub-invalid.jpg)

### P019 Timer and Alarm parent Jump Mode

The [paired Windows receipt](../../../VALIDATION_LOG.md#p019-timer-and-alarm-parent-jump-mode) records the build, fixture and actions. The native Timer captures show the same `10m` and `muxjump` draft. Stock places a Jump instruction strip beside Dock. GPUI omits that strip and its badges cover part of the Dock, Play, Start and Cancel labels. In the Sound chooser stock shows item letters and a blue selection. GPUI shows a checkmark without item hints. Both suppress the parent hints while the chooser owns focus.

| State | egui | GPUI |
| --- | --- | --- |
| Attached Timer | [Stock](egui/p019-jump-timer-attached.jpg) | [GPUI](gpui/p019-jump-timer-attached.jpg) |
| Start focused | [Stock](egui/p019-jump-timer-start-focus.jpg) | [GPUI](gpui/p019-jump-timer-start-focus.jpg) |
| Native Timer | [Stock](egui/p019-jump-timer-native.jpg) | [GPUI](gpui/p019-jump-timer-native.jpg) |
| Sound chooser | [Stock](egui/p019-jump-sound-owner.jpg) | [GPUI](gpui/p019-jump-sound-owner.jpg) |
| Blank native Alarm | [Stock](egui/p019-jump-alarm-native.jpg) | [GPUI](gpui/p019-jump-alarm-native.jpg) |
| Malformed Time | [Stock](egui/p019-jump-alarm-invalid.jpg) | [GPUI](gpui/p019-jump-alarm-invalid.jpg) |

### P019 Timer Sound chooser Jump Mode

The [final Windows replay](../../../VALIDATION_LOG.md#p019-timer-sound-chooser-jump-mode) supersedes the earlier GPUI capture without Sound item hints. On both attached forms, the blue None selection and the separate Alarm.wav focus outline are visible together. GPUI adds a checkmark and uses a thinner focus border. Its clipped edge hint moves inward to keep the badge inside the list. In the native window stock places the chooser beside the trigger, while GPUI overlaps it. Stock also shows the Jump instruction strip.

| State | egui | GPUI |
| --- | --- | --- |
| Attached chooser hints | [Stock](egui/p019-jump-chooser-attached.jpg) | [GPUI](gpui/p019-jump-chooser-attached.jpg) |
| Alarm.wav focused | [Stock](egui/p019-jump-chooser-focus.jpg) | [GPUI](gpui/p019-jump-chooser-focus.jpg) |
| Alarm.wav checked | [Stock](egui/p019-jump-chooser-commit.jpg) | [GPUI](gpui/p019-jump-chooser-commit.jpg) |
| Scrolled chooser hints | [Stock](egui/p019-jump-chooser-scroll.jpg) | [GPUI](gpui/p019-jump-chooser-scroll.jpg) |
| Native chooser hints | [Stock](egui/p019-jump-chooser-native.jpg) | [GPUI](gpui/p019-jump-chooser-native.jpg) |
