# Known issues and parity gaps

No new application defect was reproduced by this planning task. The following are **known migration hazards from source inspection**, not claims of current baseline failure:

| Hazard | Owner | Required disposition |
| --- | --- | --- |
| LauncherApp and event outcomes carry egui dependencies | G02 | Extract semantic contracts incrementally and preserve egui |
| Default no-op command-host methods can conceal missing UI routes | G02, G25 | Explicit command/intent coverage and actual interaction |
| Existing AlreadyRunning return can ignore an explicit backend request | G03 | Defined observable existing-instance/restart behavior |
| eframe worker-thread topology may not fit GPUI | G01 | Prove correct selected event-loop/thread ownership |
| Plugin and dashboard settings are egui callbacks outside normal dialog inventory | G06 + feature owners, G23 | Inventory/port every specialized control and child |
| Large render.rs was not completely retrieved in preparation | G00 | Inspect locally; do not infer empty source |
| Prior accepted GUI evidence can become stale after shared changes | Every owner, G25/G26 | Selective revalidation with applicability record |

During execution classify issues as confirmed baseline defect, introduced migration regression, parity gap, environment limitation or optional observation. Record evidence, affected criterion, severity, owner, next action and disposition. Do not call a failure “pre-existing” without provenance, or expand unrelated repairs into this program.

## Observed validation limitation

The Windows capture tool timed out when requesting imagery of the G01-A and G01-B GPUI windows. The same owned windows exposed UI Automation content. G01-B handled native keyboard input and retained focus and text. Preserve those receipts and keep visual evidence pending. Retry visual capture from the release candidate or another working display session. See [validation log](VALIDATION_LOG.md).

## Confirmed utility Settings data loss

The scoped G04/G06 utility write defect is resolved. Both shared writers patch the affected canonical utility field under the existing Settings lock. Twenty-two focused tests and separate native Pop Out and resize operations confirmed preservation of opaque Settings values. The broader HASH-08 lifecycle and mixed-DPI criteria remain open. [Reproduction](VALIDATION_LOG.md#g04-and-g06-utility-settings-preservation-baseline) · [Correction evidence](VALIDATION_LOG.md#g04-and-g06-utility-settings-preservation)

### P0.13/P0.14 pinned launcher obscures overlapping native Settings

The final GPUI candidate resolves overlapping native Settings and Snippets for the exercised activation, minimize and hidden-root Dock paths. Other hosts, physical activation and mixed DPI remain open. [Corrected replay](VALIDATION_LOG.md#g06-p014-always-on-top-baseline)

A December 1, 2026 replay with the saved Always on top value enabled reproduced overlap in stock egui and in the GPUI window-level candidate. The earlier GPUI candidate left native Settings covered in ordinary overlap. The issue is isolated from the rest of Settings and the daily-driver Dock/Undock work. That candidate needed a window-level policy for visible and hidden launcher, overlapping utilities, minimization and exact Dock return. The candidate was compiled and retained in the local disposable replay at `always-on-top-candidate.patch`. [Replay and build identity](evidence/visual/settings-main/README.md#pinned-launcher-overlap)

### Recording Review target macro lifetime

G19 now checks the in-memory macro instance for Apply, explicit retarget offers, Undo and Redo while preserving the persisted schema and ID allocator. Same-ID deletion and recreation passed scoped tests. Paired Windows replay verified the separate missing-target path with a different-ID replacement and explicit retarget. Automatic Review reveal and Dock/Pop Out passed on the paired native fixture. Recovery text placement and broader foreground timing replay remain open. [Verification](VALIDATION_LOG.md#mkmacro-recording-target-lifetime-and-retarget)

### GPUI Recording Review production input and recorder ownership

Delay-only trial playback passed with the owned GPUI playback and recorder pair, which shares admission and checked shutdown. The live Record, Pause, Resume and Stop for Review workflow passed a keyboard-only Windows replay. Marker and Annotate passed the scoped paired Windows replay. Ordinary Record Options and the Review disclosure passed scoped Windows replay. Recorder shortcut authoring, conflict and Clear passed paired Windows checks. Positive held-key polling, cross-window release, Manager toolbar placement, selected-click Review details and remaining exact spacing stay open. The GPUI playback runtime still uses unsupported backends for ordinary recorded input. Exact foreground target admission for input-producing trial playback remains open. Separate launcher and prompt broker integration remains a dependency.
