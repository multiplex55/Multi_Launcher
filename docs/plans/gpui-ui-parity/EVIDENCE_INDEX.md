# GPUI evidence index

Use this index for targeted retrieval. The detailed [checkpoint history](CHECKPOINTS.md) and [validation log](VALIDATION_LOG.md) remain the evidence of record; both files and their paths are preserved. Do not load either whole file for routine continuation.

## Current continuation receipts

- [Priority Zero native activation and plugin focus](VALIDATION_LOG.md#priority-zero-native-activation-and-plugin-focus): focused 7/7 and independent review passed; paired native first-keystroke and focus replay is still pending.
- [G07 File Search configured editor](VALIDATION_LOG.md#p104-file-search-configured-editor), [configured terminal](VALIDATION_LOG.md#p104-file-search-configured-terminal), [nested Filename and Content](VALIDATION_LOG.md#p104-file-search-nested-filename-and-content), [Show All Matches](VALIDATION_LOG.md#p104-file-search-show-all-matches), and [Open containing directory](VALIDATION_LOG.md#p104-file-search-open-containing-directory): focused implementation receipts. The current G07/G11 host transfer replay remains pending; see [STATUS](STATUS.md).
- [G11 File Operations read-only Duplicate review](VALIDATION_LOG.md#p210-file-operations-read-only-duplicate-review): prior paired attached handoff and read-only review evidence. The new G07/G11 Pop Out scope has focused tests but no paired native receipt yet.
- [G07/G04 File Search to Hash](VALIDATION_LOG.md#g07-and-g04-checked-file-search-to-hash-handoff) and [G11/G04 Downloads Triage to Hash](VALIDATION_LOG.md#g11-and-g04-checked-downloads-triage-inspect-to-hash): earlier scoped handoff receipts.
- [G19 saved Program transfer and explicit conversion](VALIDATION_LOG.md#g19-saved-program-transfer-and-explicit-conversion): focused hosted test and review receipt; native and visual evidence remain pending. See [Choose Launcher Action](gui/mkmacro-launcher-picker.md) and the current [continuation](STATUS.md).
- [P0.09/G12 Note Editor Find](VALIDATION_LOG.md#p009g12-note-editor-find-first-paragraph): worker-verified app tests passed 5/5 and isolated-vendor tests 3/3; independent re-review and native replay remain pending. See the current [continuation](STATUS.md).
- [G19 launcher command and runtime prompt references](VALIDATION_LOG.md#g19-launcher-command-and-runtime-prompt-stock-reference), [recording review rehost](VALIDATION_LOG.md#g19-paired-review-action-editor-rehost), and [recorded wheel/button edit](VALIDATION_LOG.md#g19-paired-recorded-wheel-and-button-edit): prior G19 evidence.

## Fast retrieval

Stable Markdown links above are preferred. For discovery by heading or receipt text, run focused searches from the repository root:

```text
rg -n -i "Priority Zero native activation and plugin focus" docs/plans/gpui-ui-parity/VALIDATION_LOG.md
rg -n -i "G07|G11|File Operations Center Pop Out|6637df08" docs/plans/gpui-ui-parity/STATUS.md docs/plans/gpui-ui-parity/VALIDATION_LOG.md docs/plans/gpui-ui-parity/CHECKPOINTS.md
rg -n -i "G19|Run Program|Launcher Action" docs/plans/gpui-ui-parity/STATUS.md docs/plans/gpui-ui-parity/CHECKPOINTS.md docs/plans/gpui-ui-parity/VALIDATION_LOG.md
```

For a log section, first locate its heading with `rg -n '^#{1,6} ' <file>` or a narrower heading expression, then read only that range. Markdown heading links use the usual lowercase, hyphenated heading slug. Detailed evidence, image paths, run IDs, and results stay in their original records.

## Register boundaries

Acceptance state remains in [PARITY_MATRIX.md](PARITY_MATRIX.md). [PLUGIN_MATURITY_REGISTER.md](PLUGIN_MATURITY_REGISTER.md), [DAILY_DRIVER_READINESS.md](DAILY_DRIVER_READINESS.md), and [GOAL_REGISTER.md](GOAL_REGISTER.md) keep their separate maturity, daily-driver readiness, and goal/dependency semantics. This index only locates evidence; it does not merge or redefine those registers.
