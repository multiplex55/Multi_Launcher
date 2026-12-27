# Timer and Alarm Authoring

G23 owns `timer-manager`. Bare `timer` and `alarm` open the same retained authoring host in their respective modes. List commands produce launcher results. The scheduler owns admitted timers and alarms.

| Criterion | Source-backed behavior |
| --- | --- |
| TIMER-FORM-01 | Preserve duration and local date/time controls, label, sound selection and explicit preview. Fresh mode opens a fresh draft with no sound. Dock and popout retain the same draft and focused field. |
| TIMER-FORM-02 | Start acts once through the accepted owner and current local time. Validation and start failure keep the editable draft. Cancel and dismissal leave the scheduler unchanged. |

Select `timer_and_alarm_authoring_keep_their_drafts_across_actual_host_moves`, `actual_duration_picker_edits_submit_exact_timer_once`, `alarm_preview_and_start_use_the_current_local_clock` and `start_failure_stays_open_and_cancel_does_not_submit`. `G23-EGUI-TIMER-LOCAL-INBOX` verifies the real Timer draft, duration and Escape. Form Start, Alarm and GPUI remain pending in that native replay.

## Retained GPUI routes

The exact stock bare `timer` and `alarm` rows open the retained form. Start, sound Preview, current active rows, countdown Pause and Resume and exact cancellation use the shared scheduler. [Countdown controls](../CHECKPOINTS.md#p017-checked-countdown-pause-and-resume) Checked `timer add <duration> [label]` and `alarm <time or date/time> [label]` start the stock typed operation from Search. Canonical Alarm restore, Start and Cancel have focused evidence. [Typed creation checkpoint](../CHECKPOINTS.md#p017-checked-typed-timer-and-alarm-creation) Numeric duration and time controls update the submitted text and preserve valid alarm date forms. The alarm preview resolves the next local time with its offset. The retained form now opens in an attached workspace frame. Checked Dock and Pop Out have focused evidence. Matched Windows interactions and remaining active-entry controls are open. [Native Timer checkpoint](../CHECKPOINTS.md#p017-checked-native-timer-and-alarm-rehosting) [Timer attachment checkpoint](../CHECKPOINTS.md#p017-attached-timer-and-alarm-form) [Timer authoring checkpoint](../CHECKPOINTS.md#p017-guided-timer-and-alarm-authoring) [Timer and Alarm checkpoint](../CHECKPOINTS.md#p017-retained-timers-and-checked-alarms)

## Authoring Jump Mode

The [G05 overlay](jump-mode-overlay.md) follows the parent registrations in `src/gui/timer_dialog.rs`. Pop Out or Dock comes first. Timer then offers Duration, Hours, Minutes and Seconds. Alarm offers Time, Hour and Minute. Blank Time permits the numeric picker. A malformed nonempty Time removes both numeric targets while Start remains available for validation. Both modes end with Name, Sound, Play, Start and Cancel. Selecting a hint focuses the control. A separate activation invokes its existing action.

[GPUI verification](../VALIDATION_LOG.md#p019-timer-and-alarm-parent-jump-mode) covers the retained draft, scoped field focus and cancellation. Initial native focus after transfer and remembered presentation remain open.

### Sound chooser

The [Sound chooser replay](../VALIDATION_LOG.md#p019-timer-sound-chooser-jump-mode) exercises the shared authoring control in Timer. Its own Jump scope follows the visible rows in `SOUND_NAMES` order. Hint selection moves focus while preserving the checked sound. A separate Enter or Space checks the focused sound and keeps the chooser open. Pointer selection updates the sound and closes the chooser. Escape first cancels active hints, then closes the chooser without discarding the last checked choice. Preview and Start remain separate form actions.

## Timer/Alarm Guided Gesture Open

Exact bare Timer/Alarm Guided Open opens the existing dialog through a strict receipt without scheduling. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#exact-timeralarm-guided-gesture-open)

## Timer controls and Alarm draft

Paired Windows verified the active countdown, Pause and Resume, Cancel, and an unscheduled Alarm draft retained through Pop Out and Dock. GPUI baseline showed duplicate Play. Corrected Windows replay verified one Play action, focus-only Jump until fresh Return, and matching None feedback on keyboard and pointer paths. The draft stayed intact through Dock and Cancel. Audible playback and broader acceptance remain open. [Evidence](../VALIDATION_LOG.md#g23-p017-timer-controls-and-alarm-draft)
