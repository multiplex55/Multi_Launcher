# Mouse/Keyboard Macros

G19 owns `mkmacro`. Exact `mkmacro` emits `mkmacro:dialog` and opens the retained authoring manager. Named run results are separate typed commands. `MkMacroDialog` owns the editable `MkMacroDocument`, selections, revision and conflict state. `MkMacroStore`, compiler and runtime retain canonical persistence, validation and execution authority.

| Criterion | Source-backed behavior |
| --- | --- |
| MKMACRO-01 | Preserve list/folder grouping, filter/collapse, new, duplicate, delete, move and rename. New and duplicate are draft-only and receive stable fresh identities. Duplicate clears copied hotkey. Preserve macro and step selection through current typed edits. |
| MKMACRO-02 | Preserve properties, step table and scoped editing, multiselection, structural folds, diagnostics, + Action → [Action Catalog](mkmacro-action-catalog.md) and direct [Action Editor](mkmacro-action-editor.md). Execution and recording remain explicit separate operations. |
| MKMACRO-03 | Save validates and publishes current draft through canonical storage. Clean external refresh updates baseline, dirty conflict remains visible. Close prompts Save/Discard/Cancel. Cancel retains, Discard reloads current store/retire. |
| MKMACRO-04 | Preserve accepted owner, retained draft, child scope and stable macro/step generations across Dock/Pop Out. A retired frame or authority cannot deliver stale mutations or execute. |

Select `create_duplicate_and_delete_are_draft_only`, `new_folder_marks_draft_dirty_without_changing_saved_document`, `moving_macro_changes_only_folder_and_retains_macro_and_step_selection` and `minimum_size_main_layout_keeps_toolbar_and_steps_reachable_without_mutation`. The paired replay verifies GPUI selection, Name and Delay authoring, checked Save, independent rehosting and dirty close. Duplicate, Enabled and exact Delete work in the retained draft, with the live destructive-confirmation preference and Stop available during confirmation. The step table edits Enabled, Repeat and Delay after for the exact step. The initial shared-runtime scope adds clean and dirty Delay-only Run, exact Stop and active shutdown. Folder editing, broader step metadata, additional actions, broader playback and recording remain open. [Paired Windows evidence](../evidence/visual/mkmacro/README.md)

GPUI named Search uses the Manager's canonical watched store. Paired Windows verified the cold enabled list and disabled description result. GPUI ran a saved Delay without saving or replacing an unsaved Manager draft and exposed Stop in both the launcher and the existing Manager. A watched file update refreshed the same active query. Named keyboard delivery and broader action profiles remain open. [Named Search replay](../VALIDATION_LOG.md#g19-paired-named-mkmacro-search-and-watch)

## Membership lifecycle

Checked membership reserves the macro-only poller and retains the runtime pair. Ordinary macro routes wait during pending membership changes. No real native hotkey or recording was exercised. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mkmacro-membership-and-gesture-omni-note-and-calendar)

## Step table pointer reorder

GPUI Windows replay verified individual, folded-block and selected-block moves with selection and fold retention. Outside drop canceled, dropping into the selected fragment was rejected, and Dock kept the unsaved order. Save produced byte-identical disposable files to stock keyboard reorder. Stock pointer commit, modifier-click, live invalid hover, drag Escape and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-step-reorder-stock-baseline)

## Compact step table

GPUI default native size shows all Delay details and aligns the eight headers and controls. At 700 × 492 attached, details ellipsize while UI Automation retains the full values. The visible controls remain aligned. Windows replay verified toggle, reorder, Pop Out and discard with no saved-file change. [Evidence](../VALIDATION_LOG.md#g19-mkmacro-step-table-layout)

## Structured ordinary step context menus

Paired attached Windows replay verified full Action Editor annotations, retained selection through fold and unfold, and exact breakpoint and enable changes on Save. GPUI exposes Edit, Toggle Breakpoint, Enable or Disable and Edit annotations. The later ordinary row mutation replay is recorded below. Compact label clipping remains open. The drag shortcut guard has automated evidence only. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-structured-step-context-stock-baseline)

## Structured ordinary row mutations

Paired Windows verified exact ordinary row inserts, moves, internal clipboard, duplicate and delete within a Repeat draft. Fold and unfold preserved the expected steps and Save matched stock bytes. Duplicate and Paste reveal through folded ancestors have focused evidence. Runtime mixed modifier and folded selection remain untested. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-structured-row-mutations-stock-baseline)

## Structured step width

Paired Windows replay verified the full annotated Delay details, warning row and End Repeat at default attached and native sizes. Fold, unfold and Dock kept the rows and left the saved file unchanged. Narrower layouts and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-structured-step-width-stock-baseline)

## Ordinary Delay debug

Paired Windows verified Debug This Step and Debug From Here on flat Delay rows, exact breakpoint progression, retained selection and unchanged saved bytes. The later subset Run replay below verified corrected pause counters, row feedback and tooltip placement. Multi-selection has automated evidence only. Structured runtime and visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-ordinary-delay-debug-stock-baseline)

## Normal subset Run

Paired Windows verified Run Selected, Run From Here and both ordinary row equivalents for clean, saved, flat Delay drafts. Normal Run proceeded without breakpoint pauses. Debug retained both pauses and now shows counters and row status. Broader playback and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-normal-subset-run-stock-baseline)

## Mixed normal subset Run

Paired Windows verified Set Variable and Delay in clean, flat, saved NoInput subsets, including exact completion marks and unread-variable diagnostics. Dirty drafts and a macro containing unsupported Unset Variable kept both subset controls disabled. Broader playback remains open. [Evidence](../VALIDATION_LOG.md#g19-p108-mkmacro-mixed-variable-and-delay-subsets-stock-baseline)
