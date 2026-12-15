# GPUI parity status

## Current checkpoint

- The [original G00–G26 goal](../../CODEX_GOAL_GPUI_UI_PARITY.md) and final acceptance remain unfinished. The [parity matrix](PARITY_MATRIX.md) owns per-interface maturity and gaps. The [validation log](VALIDATION_LOG.md) retains detailed receipts.
- Product checkpoint `6ed993f440c1165b9a19ec971c6ad5f6f2acb883` is on `feat/gpui-ui-parity-gitlab`, tracking `origin/feat/gpui-ui-parity`. GitLab HTTPS and SSH readback confirmed the checkpoint on `feat/gpui-ui-parity`. GitHub is absent from the configured push destinations and independent access requires credentials. Preserve the remote configuration.
- The [P0.11 source navigation replay](VALIDATION_LOG.md#mux-p011-calculation-pad-source-navigation) verified result, Go to line and native dependency navigation after two-axis scrolling. Compact native sizing, broader visual and IME coverage remain open.

## Active order

The standalone execution-efficiency checkpoint updates [EXECUTION.md](EXECUTION.md). Follow it and [user priorities](USER_PRIORITIES.md) while preserving the full product scope and acceptance requirements. The [policy observation](EXECUTION_STRATEGY.md#record-progress-and-coordinate-ownership) records the available aggregate telemetry and its limits.

P0.14 grouped Launcher branding and Text Case Settings are integrated on `67ed14c069eadfa48fac64e1fcfc3aa5d7010a21`. All five source preimages matched the recorded Git blobs and `git diff --check` passed. Focused Nextest passed 3/3 library and 7/7 binary checks. Paired Windows verification covered independent branding changes, cancellation, live effect and Text Case membership and Search behavior. See the [P0.14 receipt](VALIDATION_LOG.md#p014-launcher-branding-and-text-case-membership). Full visual and accessibility acceptance, Pop Out and compact scenarios remain open.

The paired disposable fixtures under `target/mux-p014-paired-20261215-072038` used both Paste Sequence shortcuts null. Both owned launchers exited successfully. The next eligible package is P0.17 Timer and Alarm sound None/Play stock feedback after this checkpoint. Preserve the remaining G00–G26 acceptance gates.

The branding draft owns `settings/scoped_preferences.rs`, `gpui_frontend/settings_navigation.rs` and `gpui_frontend/settings_search.rs` under `src/`. Their base Git blobs are `d7992935e46f462192c172efd3bfd729d23c2ed7`, `061027adb0d8ebd3848a5f7c0640f50041095b88` and `4a3473a3c06c00a4e0d2b197b8657af923787b63`. It adds independent Icon and Title settings with a wrapping row and checked live branding acknowledgement. The Text Case draft owns `settings/plugin_membership.rs` and `gpui_frontend/plugin_editor.rs`, based on `4b420f8721e84775050537c503b02003f684c68c` and `c1949f56716738a7093f499b8b12d44fb9c84c9c`. It adds the stateless membership identity and tests scoped Search fencing and retained capabilities.

Continue eligible work in user-priority order. Physical Explorer drop ingress, physical keypad and Num Lock, hardware F2, mixed-DPI behavior and other foreground scenarios require suitable Windows hardware or interaction. Clipboard Modify native replay needs an isolated clipboard. Safe root pinning needs a window-ordering design that preserves independent native tools. Keep affected acceptance criteria open while advancing independent work.

## Evidence and remaining work

- [Note editor receipts](VALIDATION_LOG.md#mux-g12-compact-note-child-and-dismissal-baseline) and [Notes Details](VALIDATION_LOG.md#mux-g12-details-links-aliases-and-backlinks) cover focused workflows. Compact layout differences, automatic recovery and broader native stale-review coverage remain open.
- [Search List and header](VALIDATION_LOG.md#mux-g05-ordinary-search-list-rows), [bounded result viewport](VALIDATION_LOG.md#mux-g05-bounded-search-result-viewport), [History](VALIDATION_LOG.md#mux-g05-checked-history-replay-and-clear) and [provider watchers](VALIDATION_LOG.md#mux-p003-p004-watched-folder-and-bookmark-search) have scoped evidence. Remaining provider and physical ingress cases stay open.
- [Clipboard Settings opener](VALIDATION_LOG.md#mux-p007-clipboard-modify-settings-opener), [Snippet tag Enter](VALIDATION_LOG.md#mux-p008-snippet-editor-tag-enter), [MultiManager draft geometry](VALIDATION_LOG.md#mux-p010-unsaved-member-home-and-target) and [Recovery publication](VALIDATION_LOG.md#p014-recovery-publication-after-authorization) have focused receipts. The [matrix](PARITY_MATRIX.md) retains the outstanding controls and acceptance gates.

## Local setup

Use Windows x64, stable Rust with the `x86_64-pc-windows-msvc` target, MSVC Build Tools, a Windows SDK, Git and cargo-nextest. The MUX run used Rust and Cargo 1.100.0, SDK 10.0.26100.0 and Nextest 0.9.135. Preserve the lockfile and vendor tree.

Follow [EXECUTION.md](EXECUTION.md) for the applicable resumption and verification path. Check branch, working tree, index and remotes before continuing. Build the stable launcher with `cargo build --locked --profile fast-dev --bin multi_launcher` when the scoped native replay requires it. Record the executable hash and use the same `target/fast-dev/multi_launcher.exe` with `--ui=egui` and `--ui=gpui` in separate disposable profiles. Disable both Paste Sequence shortcuts before constructing test applications. Use synthetic data, separate `ML_NOTES_DIR` values where applicable, and preserve production clipboard and data. Record native geometry, DPI and theme, and close only owned processes. Ordinary launch continues to select egui.
