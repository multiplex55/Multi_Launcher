# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Stock Note Save as New no-clobber checkpoint `2ef5f846334b865d1ff7e021a331ef9cdbbdd3bf` was verified on GitLab. The locked Windows library run `22c8ae79-b041-408e-87d3-415939baf872` passed all 20 selected tests. The corrected native replay follows this build.
- Explorer presentation and shared collapse anchor `b7bfa29d11a75e7d027ffb2acc16b55aefa43594` were verified on GitLab. The paired stable launcher SHA-256 was `DA30411DC3500F86B9F06191255EB59FC01F306FA7055B70817EFD09E1BF0314`.
- Clipboard confirmation auto-reveal `301da0ee5167d5b68b9145ccbc0045cd606854a2` was verified on GitLab. The paired recheck launcher used SHA-256 `9919123017F5F35A7039360211940816BBF6491227CC9AF81A278F3E70BC2E28`.
- Reference placement and controls `0ab7cc5096d54809befd4e8fc54425d3b1d80bd9` and Dependency full-line selection `962f806da3dea34df45ef23a5120250939844d23` were verified on GitLab. The combined launcher run `6eaf2863-b288-45e8-8fb6-73b7bc426496` passed all ten selected tests.
- Dependency Explorer and the shared Pad caret receipt checkpoint `416483e35c500040ea91d51a00173617f7cb8de1` was verified on GitLab. The stable Windows SHA-256 was `2FD6F7A473F5B171A4298663D290E564F3DDF03110A7ACE8AAECD1B650842F85`.
- Paired Reference and Recovery evidence checkpoint `bfccde06a3cfb18faec09ebcf92770f1abec5fa8` was verified on GitLab. The GitHub read-only check required credentials, and GitHub was absent from `origin`'s reported push destinations.
- Launcher key ownership `75514d761ecd3fce40cde2fb392e8b436965c0a4` and Notes Settings `b8a269b7a3e16b2aba965c656f36201154e9801f` were pushed and verified on GitLab. They follow Note Save Conflict `f670b109` and the Note Editor shortcut `fc1512de`.
- Latest source checkpoint `9da1f8fac9f079bc6bcdf80964644fb2e49ba520` (Reference accessibility), Clipboard Modify factory reset `d11fece1` and Calculation Pad Reference `301fb39a` were pushed and verified on GitLab.
- At the latest evidence and Notes checkpoints, `origin` reported only its GitLab push URL. A separate read-only check of the GitHub alias required credentials. GitHub last confirmed `71a088b657b0ae7df821f1d94a3f688221bd9992`. Preserve the current remote configuration.
- Latest stable native artifact built from `9da1f8fa` with SHA-256 `4A43C05B7A7CC0632B417B0C926C3B769E039293EAF6CA75191B3E36E61DED2B`.

## Active work

G15/P0.11 [Calculation Pad Examples & Reference](gui/calculation-pad-reference.md) passed first paint, real-caret insertion, independent Pop Out and Dock, and one Undo. The [latest paired replay](evidence/visual/calculation-pad/README.md#matched-explorer-placement-and-reference-collapse) matched initial Explorer position and first Reference collapse. GPUI retained moved Explorer geometry and delivered an exact selection across native windows. Explorer survived native Pad close and docked in its inactive state. Fine visual treatments and horizontal reveal remain open.

G13/P0.07 Clipboard Modify Settings [paired native replay](VALIDATION_LOG.md#clipboard-modify-factory-reset-paired-windows-replay) verified Cancel and exact reset and backup bytes. The corrected GPUI Settings window revealed both confirmation buttons without the extra scroll and confirmed the same hashes.

G12/P0.09 Notes Settings and G05/P0.12 Search key ownership passed grouped focused checks. Ordinary Left and Right in an empty Grid reach the input caret, while populated Grid boundaries and physical keypad navigation remain owned by Search.

G12/P0.09 [Note conflict replay](evidence/visual/note-editor/README.md#paired-save-conflict-and-plain-links) found that stock Save as New replaced an unindexed case-variant target. GPUI preserved the original and created a fresh suffixed note. Both modes preserved the draft and original on Cancel and verified unsaved Plain Links confirmation, conversion and Undo. GPUI also verified explicit Overwrite, plus native Insert Link and Link New with exact source Undo and continued target availability. The stock correction passed focused tests. Both prompt title and placement differences are the next GPUI presentation package.

G06/P0.14 now has [paired Bookmarks Restore and Reset outcomes](evidence/visual/data-health/README.md#paired-bookmarks-restore-and-stock-reset). Both modes preserved original bytes and unrelated Actions. The scoped functional checkpoint is complete, with broader Recovery and visual criteria open.

## Immediate next actions

1. Verify stock Save as New using a fresh case-variant original and the same native scenario. Continue the paired Notes Settings, Insert Link and Link New checks and existing image menu and Quick Notes focus and dismissal.
2. Return to scoped Calculation Pad horizontal source navigation and remaining companion acceptance after the Notes batch.
3. Continue with the next independently actionable P0 GUI family based on source and [the parity matrix](PARITY_MATRIX.md).

## Active blockers and evidence gaps

- Note Save Conflict uses pinned Windows relocation and no-clobber publication. The exact named backup can be recovered manually after interruption. Automatic crash recovery, paired native dialog behavior and visual equivalence remain open.
- Foreground access recovered in the corrected Reference and paired Restore replay. Use the exact target window and full client screenshot when several owned launchers are present. Hardware keypad and some foreground scenarios remain open.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).

For Note Conflict native replay, set `ML_NOTES_DIR` in the launched child's environment to its synthetic profile's `notes` directory. The ordinary default resolves beside the executable. Test with the case-variant `alpha.MD` fixture and confirm that lowercase `alpha.md` resolves to the same path before launching.

The scoped shared and stock Dependency Explorer run `fa367fa3-b935-420f-8534-86bfcfc7e4a8` and GPUI launcher run `50f757d0-ef8f-4445-83dd-107c94693128` each passed all nine selected tests. Independent review confirmed that source caret keys need a dispatched editor action and a current, focused Pad. The Explorer's remaining native and visual cases and protected Reference Copy stay open.
