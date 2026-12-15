# GPUI parity status

## Current checkpoint

- The [original G00–G26 goal](../../CODEX_GOAL_GPUI_UI_PARITY.md) and final acceptance remain unfinished. The [parity matrix](PARITY_MATRIX.md) owns per-interface maturity and gaps. The [validation log](VALIDATION_LOG.md) retains detailed receipts.
- The preceding Dashboard Editor Properties Jump checkpoint `59bf7a7fc` was pushed to GitLab and verified. Local `feat/gpui-ui-parity-gitlab` tracks `origin/feat/gpui-ui-parity`. Follow the [immediate GitLab push procedure](EXECUTION.md#verification-and-checkpoints) after every commit.
- The [P0.11 source navigation replay](VALIDATION_LOG.md#mux-p011-calculation-pad-source-navigation) verified result, Go to line and native dependency navigation after two-axis scrolling. Compact native sizing, broader visual and IME coverage remain open.

## Active order

The standalone execution-efficiency checkpoint updates [EXECUTION.md](EXECUTION.md). Follow it and [user priorities](USER_PRIORITIES.md) while preserving the full product scope and acceptance requirements. The [policy observation](EXECUTION_STRATEGY.md#record-progress-and-coordinate-ownership) records the available aggregate telemetry and its limits.

P0.17 Timer and Alarm sound preview has focused implementation and paired Windows evidence. Nextest passed 1/1. Both frontends showed the None error and cleared it on sound selection. GPUI Cancel and Alarm error were verified. Valid Alarm.wav Play exited both sandboxed frontends with 0xC0000008. Both remained responsive in the controlled replay outside the command sandbox. No audio signal was captured. See the [P0.17 receipt](VALIDATION_LOG.md#p017-timer-and-alarm-sound-preview). The exact cause, audible playback, remembered hosts and full visual and accessibility acceptance remain open.

P0.17 was committed as 59d3a3a5df126dae4a00294785163efec619b5f6 and verified on GitLab. The [P0.14 receipt](VALIDATION_LOG.md#p014-launcher-branding-and-text-case-membership) covers independent Launcher branding and Text Case membership.

P0.14/G18 [Color Picker popup channels](VALIDATION_LOG.md#p014-color-picker-popup-channels) passed 20/20 focused tests. Both frontends saved `[255, 72, 0, 255]` and carried Linear format into attached and native Trail popups. GPUI also verified Discard.

P0.14/G18 [Color Picker popup Copy](VALIDATION_LOG.md#p014-color-picker-popup-copy) passed 22/22 focused tests, including checked fake-backend writes. Both Windows frontends showed Copy in attached and native Settings. GPUI verified Shift+Tab focus in each. Its compact row wrapped while stock stayed horizontal. Stock focus order and live publication remain open.

P0.14/G18 [Normal popup alpha](VALIDATION_LOG.md#p014-color-picker-normal-popup-alpha) passed 29/29 focused tests. Both Windows frontends showed `#992c0f` live after a single Alpha edit and `#5d1b09` after Save reloaded the stored bytes.

P0.14/G18 [Screen Additive blending](VALIDATION_LOG.md#p014-color-picker-additive-blending) passed 27/27 focused tests. Both Windows frontends showed `#ff4800` live and `#000000` after saving `[255, 72, 0, 0]`. Additive on opaque black hid the alpha controls and Normal restored them. Exact pointer scrubbing and shared cache behavior remain open.

P0.18 Mouse Gesture Settings now has an interactive Trail color swatch. [Focused Nextest and paired Windows replay](VALIDATION_LOG.md#p018-mouse-gesture-trail-color-swatch) verified 9/9 tests and matching translucent output after correcting hue retention. Both frontends saved `[124, 13, 13, 126]`. The [paired captures](evidence/visual/mouse-gesture-settings/README.md#p018-trail-color-popup) show differences in popup placement and indicator sizes.

P0.18 [editable Trail color channels](VALIDATION_LOG.md#p018-trail-color-numeric-channels) passed 11/11 focused tests after fixing Escape from a focused channel. Both frontends saved and reloaded `[251, 72, 0, 255]` after Linear alpha and U8 blue edits. GPUI retained the format through Pop Out. The subsequent Color Picker work shares that format across both popups for the session.

P0.18 [Additive blending](VALIDATION_LOG.md#p018-trail-color-additive-blending) passed 13/13 focused tests. Both frontends saved `[251, 72, 0, 0]` after selecting Additive on the opaque seed. Both retained Additive on black, hid the alpha field and slider, then restored them on Normal.

P0.18 [Trail color Copy](VALIDATION_LOG.md#p018-trail-color-copy) passed 15/15 focused tests, including fake clipboard checks for exact output, cancellation and errors. Both Windows popups displayed Copy. GPUI verified keyboard focus and Escape. Live publication remains open for an isolated clipboard.

P0.18/G06 [Mouse Gesture Settings Search](VALIDATION_LOG.md#p018-mouse-gesture-settings-search) maps 14 stock controls. Focused Nextest passed 37/37. Paired Windows checks covered attached swatch and Ignore focus, native wheel and recognition controls, and retained dirty Settings. GPUI expands a collapsed destination automatically. Stock required manual expansion.

P0.18/G21 [Mouse Gestures Plugin Settings](VALIDATION_LOG.md#p018-mouse-gestures-plugin-settings-opener) passed 46/46 focused GPUI tests and 2/2 stock tests. Both Windows frontends opened the attached editor and reused an existing native editor from the Settings button while preserving the unsaved hotkey draft. Stock nests the section under Plugin Settings. GPUI shows it beside the other plugin sections.

P0.19/G05/G23 [Timer and Alarm parent Jump Mode](VALIDATION_LOG.md#p019-timer-and-alarm-parent-jump-mode) passed 21/21 focused tests. Both Windows frontends verified Timer field hints, focus-only Start, separate Pop Out activation and Alarm picker eligibility. [Sound chooser Jump Mode](VALIDATION_LOG.md#p019-timer-sound-chooser-jump-mode) passed 25/25 focused tests. GPUI now scopes hints to the open chooser, including clipped rows. Windows replay verified keyboard and pointer selection after fixes for duplicate accessibility IDs and hidden edge badges. Initial native focus, remembered Alarm presentation, physical held keys and overlay appearance remain open.

P0.19/G05 and P1.02/G23 [Dashboard Editor toolbar Jump Mode](VALIDATION_LOG.md#p019-dashboard-editor-toolbar-jump-mode) passed 13/13 focused tests. Both Windows frontends showed A–P and preserved the 4 × 3 draft across Pop Out. [Basic slot hints](VALIDATION_LOG.md#p019-dashboard-editor-slot-jump-mode) passed 16/16. Both unselected native editors showed Q–ZM across two expanded rows. [Widget and Overflow chooser hints](VALIDATION_LOG.md#p019-dashboard-editor-chooser-jump-mode) passed 24/24 with paired Windows evidence. GPUI retained a pending Timers count across two Widget edits. [Properties Jump](VALIDATION_LOG.md#p019-dashboard-editor-properties-jump-mode) passed 22/22. Both Windows frontends verified Timers fields and separate Reset activation. GPUI also verified Pinned Commands Reset. [Warning recovery](VALIDATION_LOG.md#p019-dashboard-editor-warning-recovery) passed 31/31. Both frontends repaired the selected overlap only after fresh activation and preserved opaque fields on Save. [Reset review Jump](VALIDATION_LOG.md#p019-dashboard-editor-reset-review-jump-mode) passed 28/28. Both hosts showed only A Confirm and B Cancel. The second Escape closes the GPUI review and leaves stock open. [Remove review Jump](VALIDATION_LOG.md#p019-dashboard-editor-remove-review-jump-mode) passed 30/30. Both native editors removed only the intended Timers slot despite duplicate IDs. [Quick Tools Properties Jump](VALIDATION_LOG.md#p019-dashboard-editor-quick-tools-properties-jump-mode) passed 32/32. Both frontends retained the edited query across Pop Out and reopened Jump from the keyboard after removal and edge moves. Next are the count and toggle fields for Recent Commands, Frequent Commands, and Clipboard and Snippets. Quick Tools defaults on Save, other widget fields, ordinary Weather properties, initial focus, dirty Alt+F4 and the banner remain open.

Continue independently actionable work in user-priority order. Cross-widget color cache sharing, exact scrub deltas, compact layout, IME, visual dimensions, physical gesture release and hidden-launcher execution remain open. P0.19 ordinary Jump is already Stage 3. Preserve the remaining G00–G26 acceptance gates.

Continue eligible work in user-priority order. Physical Explorer drop ingress, physical keypad and Num Lock, hardware F2, mixed-DPI behavior and other foreground scenarios require suitable Windows hardware or interaction. Clipboard Modify native replay needs an isolated clipboard. Safe root pinning needs a window-ordering design that preserves independent native tools. Keep affected acceptance criteria open while advancing independent work.

## Evidence and remaining work

- [Note editor receipts](VALIDATION_LOG.md#mux-g12-compact-note-child-and-dismissal-baseline) and [Notes Details](VALIDATION_LOG.md#mux-g12-details-links-aliases-and-backlinks) cover focused workflows. Compact layout differences, automatic recovery and broader native stale-review coverage remain open.
- [Search List and header](VALIDATION_LOG.md#mux-g05-ordinary-search-list-rows), [bounded result viewport](VALIDATION_LOG.md#mux-g05-bounded-search-result-viewport), [History](VALIDATION_LOG.md#mux-g05-checked-history-replay-and-clear) and [provider watchers](VALIDATION_LOG.md#mux-p003-p004-watched-folder-and-bookmark-search) have scoped evidence. Remaining provider and physical ingress cases stay open.
- [Clipboard Settings opener](VALIDATION_LOG.md#mux-p007-clipboard-modify-settings-opener), [Snippet tag Enter](VALIDATION_LOG.md#mux-p008-snippet-editor-tag-enter), [MultiManager draft geometry](VALIDATION_LOG.md#mux-p010-unsaved-member-home-and-target) and [Recovery publication](VALIDATION_LOG.md#p014-recovery-publication-after-authorization) have focused receipts. The [matrix](PARITY_MATRIX.md) retains the outstanding controls and acceptance gates.

## Local setup

Use Windows x64, stable Rust with the `x86_64-pc-windows-msvc` target, MSVC Build Tools, a Windows SDK, Git and cargo-nextest. The MUX run used Rust and Cargo 1.100.0, SDK 10.0.26100.0 and Nextest 0.9.135. Preserve the lockfile and vendor tree.

Follow [EXECUTION.md](EXECUTION.md) for the applicable resumption and verification path. Check branch, working tree, index and remotes before continuing. Build the stable launcher with `cargo build --locked --profile fast-dev --bin multi_launcher` when the scoped native replay requires it. Record the executable hash and use the same `target/fast-dev/multi_launcher.exe` with `--ui=egui` and `--ui=gpui` in separate disposable profiles. Disable both Paste Sequence shortcuts before constructing test applications. Use synthetic data, separate `ML_NOTES_DIR` values where applicable, and preserve production clipboard and data. Record native geometry, DPI and theme, and close only owned processes. Ordinary launch continues to select egui.
