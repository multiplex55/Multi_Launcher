# Blockers

Independent implementation can continue. The current Windows environment leaves the following acceptance checks open.

| Gate | Observed limitation | Capability needed |
| --- | --- | --- |
| P0.05 Explorer drag and drop | The controller rejects the drag when its destination hits the launcher HWND, including when the destination is within the captured Explorer bounds. No OLE drop was delivered. [Replay](VALIDATION_LOG.md#p005-windows-explorer-overlap-replay) | A physical Explorer-to-launcher drag with a disposable file. |
| P0.12 Numpad | The controller replay established List/Grid navigation with its injected keypad form. Hardware behavior with Num Lock on and off remains unverified. [Replay](VALIDATION_LOG.md#g05-gpui-keypad-native-checkpoint) | A hardware keypad in both Num Lock states. |
| P0.13 Launcher invocation and mixed DPI | The measured synthetic custom chord and checked cross-desktop invocation passed their scopes. The current host exposed one 2560 × 1440 display. [Readiness](DAILY_DRIVER_READINESS.md#current-readiness) | Physical default F2 and movement across displays with distinct DPI scaling. |
| P0.18 Ordinary Mouse Gestures | Editor and settings work has Windows evidence. The gesture service excludes injected input from physical release admission. [Readiness](DAILY_DRIVER_READINESS.md#current-readiness) | A physical gesture press, movement and release with an owned target. |
| P1.07 Paste Sequences | The Windows control replay verified both hosts through Ready. No isolated Windows clipboard session was established on this host. [Replay](evidence/visual/paste-sequences/README.md#gpui-explicit-playback-controls-replay) | An isolated Windows clipboard and owned input target for real publication, delivery and active suspension replay. |
| P1.08 MkMacro keyboard Run | A shared Windows desktop has the user's foreground applications and no isolated input destination. The focused fake-input tests and native Delay/refusal replays have separate evidence. [Replay](evidence/visual/mkmacro/README.md#keyboard-run-scope-and-delay-regression) | An isolated Windows session with a disposable standard Edit control for real handback, typing, focus loss and Stop. |
| P1.10 JSON Utility clipboard | The matched Windows editor and host replay used synthetic direct input. The protected clipboard route and effects have focused evidence. A real clipboard run would touch the shared desktop clipboard. [Checkpoint](CHECKPOINTS.md#g14-p110-floating-json-utility-and-retained-editor) | An isolated Windows clipboard for typed initialization and the explicit Paste and Copy effects. |
| P1.13 Screenshot viewport and Save | Keyboard-only replay reached capture, but the guard refused foreign-window coverage before opening the editor. Focused transform, crop and PNG publication tests passed. [Viewport replay](VALIDATION_LOG.md#g18-p113-screenshot-viewport-and-crop) · [Save checks](VALIDATION_LOG.md#g18-p113-screenshot-explicit-png-save) | An unobstructed owned launcher for native Save and picker replay, plus a secondary-button drag for crop verification. |
| P1.13 Screenshot Copy | Fake clipboard tests verify output and follow-up ordering. The Windows clipboard is shared. [Copy checks](VALIDATION_LOG.md#g18-p113-screenshot-explicit-copy) | An isolated clipboard and unobstructed owned launcher for native Copy and optional PNG replay. |

These gates keep their original scope. Continue the next eligible implementation and keep unperformed native checks out of maturity claims.

When a real blocker occurs, record ID, goal/checkpoint/criteria, expected vs observed behavior, proof of cause vs hypotheses, attempts and new information, affected dependencies, safe independent work, smallest recovery action, required external capability/decision, partial-work location and linked AGENTS stall report.

Do not classify normal compiler errors or one failing migration test as a final blocker. Do not repeat identical attempts without new evidence. Preserve local commits after push failure and continue. Mandatory native checks stay unverified if the necessary Windows environment is unavailable.
