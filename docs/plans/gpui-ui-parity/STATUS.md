# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Paired Reference and Recovery evidence checkpoint `bfccde06a3cfb18faec09ebcf92770f1abec5fa8` was verified on GitLab. The GitHub read-only check required credentials, and GitHub was absent from `origin`'s reported push destinations.
- Launcher key ownership `75514d761ecd3fce40cde2fb392e8b436965c0a4` and Notes Settings `b8a269b7a3e16b2aba965c656f36201154e9801f` were pushed and verified on GitLab. They follow Note Save Conflict `f670b109` and the Note Editor shortcut `fc1512de`.
- Latest source checkpoint `9da1f8fac9f079bc6bcdf80964644fb2e49ba520` (Reference accessibility), Clipboard Modify factory reset `d11fece1` and Calculation Pad Reference `301fb39a` were pushed and verified on GitLab.
- At the latest evidence and Notes checkpoints, `origin` reported only its GitLab push URL. A separate read-only check of the GitHub alias required credentials. GitHub last confirmed `71a088b657b0ae7df821f1d94a3f688221bd9992`. Preserve the current remote configuration.
- Latest stable native artifact built from `9da1f8fa` with SHA-256 `4A43C05B7A7CC0632B417B0C926C3B769E039293EAF6CA75191B3E36E61DED2B`.

## Active work

G15/P0.11 [Calculation Pad Examples & Reference](gui/calculation-pad-reference.md) recovered from the first-paint fault. The corrected artifact opened on Windows and passed exact insertion, independent Pop Out and Dock, and one Undo. The latest source package adds [Dependency Explorer](gui/calculation-pad-dependencies.md) and shares the checked Pad caret receipt across both companions. Paired Windows replay for these changes and the Reference geometry, collapse and density work remain open.

G13/P0.07 Clipboard Modify Settings now has a confirmed factory reset and exact timestamped backup. Six shared store tests and the grouped launcher checks passed. Native Settings interaction remains open.

G12/P0.09 Notes Settings and G05/P0.12 Search key ownership passed grouped focused checks. Ordinary Left and Right in an empty Grid reach the input caret, while populated Grid boundaries and physical keypad navigation remain owned by Search.

G06/P0.14 now has [paired Bookmarks Restore and Reset outcomes](evidence/visual/data-health/README.md#paired-bookmarks-restore-and-stock-reset). Both modes preserved original bytes and unrelated Actions. The scoped functional checkpoint is complete, with broader Recovery and visual criteria open.

## Immediate next actions

1. Address the Reference side-by-side placement and collapse control against the matched captures. Replay the checked caret and Dependency Explorer navigation on Windows.
2. When native control is available, batch Reference and Clipboard Settings replay with Notes conflict and settings, source menus, existing image menu and Quick Notes focus and dismissal.
3. Continue with the next independently actionable P0 GUI family based on source and [the parity matrix](PARITY_MATRIX.md).

## Active blockers and evidence gaps

- Note Save Conflict uses pinned Windows relocation and no-clobber publication. The exact named backup can be recovered manually after interruption. Automatic crash recovery, paired native dialog behavior and visual equivalence remain open.
- Foreground access recovered in the corrected Reference and paired Restore replay. Use the exact target window and full client screenshot when several owned launchers are present. Hardware keypad and some foreground scenarios remain open.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).

For Note Conflict native replay, set `ML_NOTES_DIR` in the launched child's environment to its synthetic profile's `notes` directory. The ordinary default resolves beside the executable. Test with the case-variant `alpha.MD` fixture and confirm that lowercase `alpha.md` resolves to the same path before launching.

The scoped shared and stock Dependency Explorer run `fa367fa3-b935-420f-8534-86bfcfc7e4a8` and GPUI launcher run `50f757d0-ef8f-4445-83dd-107c94693128` each passed all nine selected tests. Independent review confirmed that source caret keys need a dispatched editor action and a current, focused Pad. Matched native replay remains open.
