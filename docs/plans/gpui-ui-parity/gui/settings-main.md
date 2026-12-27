# Main Settings

## Radial tooltip preferences

The Radial section exposes tooltip scope, delay and diagnostics. Checked saves update only selected leaves. Semantic dirty tracking ignores numeric formatting changes. A disabled legacy delay is preserved, and delay validation applies when enabled. Restart handling uses the existing classifier and save failures retain the acknowledgement guard. Other Radial preferences remain pending. [Focused receipts](../VALIDATION_LOG.md#radial-preferences-and-mkmacro-ocr-drafts)

G06 owns `settings-main`. `settings` is its canonical utility presentation and geometry key. The native egui toolbar and Settings search exposure are recorded in `G06-EGUI-SETTINGS-NAVIGATION`. `G03-C2B-REVERSE-SETTINGS-WINDOWS` verifies the idle restart footer, dirty draft denial, confirmation Cancel and one same-profile GPUI child. [Validation log](../VALIDATION_LOG.md)

## Routes and ownership

- The launcher **Settings → Edit Settings** menu toggles the editor. The Settings plugin routes `settings` to the typed dialog command and `settings <query>` to typed Settings search with the original query. Reentry can replace or clear transient search without discarding the editor draft. See `src/plugins/settings.rs`, `src/gui/command_host.rs`, and `src/gui/mod.rs`.
- `SettingsEditor` owns the draft, acknowledged baseline and search/navigation state. `SettingsWindowHost` hosts one editor in docked Settings or the resizable `Settings — {instance}` popout. It accepts effects using the retained frame, instance and host revision. The canonical settings save path queues `SettingsSaveIntent::general` and reconciles runtime state only after the accepted outcome.
- Theme, Mouse, Mouse Gestures, Plugin Editor, dashboard configuration, Hotkey Directory and Clipboard Modify have separate child hosts. `SettingsOpenOrigin` proves the accepted parent instance. Eligible children opened by a popout can use native presentation even if previously saved as docked. A stale or moved Settings host cannot deliver an old child request. Built-in plugin settings embedded in the parent edit its draft and track catalog revision.

## Parity criteria

| Criterion | Required behavior |
| --- | --- |
| SETTINGS-01 | Preserve toolbar, typed open and typed search. Repeat open focuses the current editor and retains the draft. A fresh session loads the committed baseline. |
| SETTINGS-02 | Preserve Search settings, Expand/Collapse all, all eight registered sections, scrolling, default expansion and section owners. The sections cover Hotkeys, Paste Sequences, Launcher Window & Appearance, Search & Results, Actions/Safety/Feedback, Dashboard, Radial and Plugin Settings. |
| SETTINGS-03 | Search shows relevant control matches, owner breadcrumbs, help and availability, with up to eight per page. Enter routes the current match to its exact control or child. Escape clears search while that input owns the key, then performs normal dismissal through the active container. Revealing a conditional prerequisite preserves its value. |
| SETTINGS-04 | Save validates and submits the accepted draft to the settings worker. During a pending save, Save and Cancel are disabled and status is shown. Success advances the baseline and applies runtime state while the editor stays open. Failure preserves the draft and presents the applicable error or reconciliation state. Cancel resets to the committed baseline and closes. |
| SETTINGS-05 | Dock and Pop Out retain the current draft, search and eligible pending state. Independent popout stays available with the launcher hidden. Normal close dismisses the current editor. Track presentation and geometry through canonical settings and retire stale viewport and child callbacks. |
| SETTINGS-06 | A controlled frontend switch honors the current main and child drafts and the actual save acknowledgement. Normal close can discard edits, and ordinary shutdown requests cancellation of pending Settings writes. A switch requiring Save must wait for the accepted save outcome before releasing ownership. |

## Verification

Scope the existing library regressions to the changed boundary. Relevant cases include `settings_search_entry_reaches_gui_host_losslessly_without_replacing_draft`, `settings_search_navigation_consumes_enter_before_focus_in_both_jump_settings`, `main_settings_popout_preserves_draft_with_launcher_hidden_and_docks_back`, `popped_settings_opens_children_over_saved_docked_preferences`, and `hidden_settings_editor_completes_and_a_second_save_uses_the_new_baseline`.

On Windows, exercise both entry routes, a search destination, an accepted scratch Save and Cancel of a separate unsaved change. Verify exact editor focus and Escape ownership with the actual focused child. Reopen the profile in both frontends, then verify a native popout while the root is hidden and one child opened from that popup. Check persistence and recovery using the selected runtime and disposable data.

## First native Settings save

Use one retained docked Settings editor with the existing Search & Results control **Enable query autocomplete** and its normal Save and Cancel behavior. Enter through the installed Settings route from G05. A repeat open focuses the current editor and keeps its draft. An unsaved toggle edits the draft. On Save, capture its current editor and request identity, freeze the acknowledged Boolean and desired value, and take the existing restart permit through acknowledgement. Pending disables edits and dismissal. A dirty idle draft needs Save or Cancel before a frontend switch.

### Launcher and typed entry

The first Settings checkpoint joins the relevant G05-C launcher handoff with this G06 editor. In `src/gpui_frontend.rs`, use Kit `Button::dropdown_menu` and a `PopupMenu` action targeting the current launcher root focus scope. The Settings menu item **Edit Settings** toggles the retained docked editor. The menu owns navigation and Escape, then restores the originating focus unless the selected action hands focus to the editor. Keep menu availability independent of the Settings plugin. Use the same idle cancel and close operation when the menu toggles an open editor. Pending Save keeps the editor and its admitted write active.

Admit the bare `DialogCommand::Settings` invocation through the existing installed route, shared provider admission and typed live result activation. The command opens or refocuses the editor and retains exact Search query and result state. Filter the Settings results to installed routes before composer formatting and cached fallback admission. The plugin's Search capability controls its **Open settings** provider row. Its enabled state controls the cached bare command and completion label, consistent with the existing launcher catalog. Explicit saved actions follow the shared local-action rules. Typed Settings search and its raw suffix are a later slice. `SettingsPlugin::search` accepts its suffix verbatim in direct tests, while the current launcher filter normalizes ordinary provider input through `split_action_filters`. Verify actual launcher input when supplying the full typed search route.

Fresh editor admission loads the current canonical baseline off the UI thread. Only the current editor can consume the result. The actual Kit checkbox can own the initial focus through `base::Checkbox::track_focus`. Opening or refocusing Settings reveals its panel in the current root viewport, including when a docked Hash panel is mounted. Build the panel as a child during layout to keep its builder frame out of the root render call stack. Editor-scoped Escape cancels an idle draft and respects the pending Save owner. On current active root close, return focus to Search when it is the original owner and the handoff has not been superseded. Keep the existing keyboard ownership boundaries for Hash, Jump Mode and popup or restart confirmation. Exclude the Settings editor from `root_tab_traversed_to_search` completion admission, and check the popup focus path for the same protection. Ordinary toolbar traversal remains eligible. Include current Settings admission in the restart snapshot so dirty or pending sessions cannot release the data owner. Preserve the existing checked registry retirement and real save acknowledgement below.

Verify the true menu keyboard and pointer routes, popup-only Escape, bare typed repeat-open preserving the draft, and idle toggling and cancellation. Use the owned Unicode completion profile for false and true writes, live suggestion changes with retained Search text and selection, and same-profile reopen. Exercise a write failure and dirty restart refusal within the existing pending and acknowledgement cases. This increment addresses the scoped Settings entry and typed dispatch in LAUNCH-06/08/09 and the first control and lifecycle guards in SETTINGS-01/04/06. Broader section and search behavior, additional editors, popout, geometry, and cross-frontend persistence remain separately tracked.

### Acknowledged preference write

Submit the typed preference edit via `SettingsSaveWorkerRegistry` on the canonical path and transaction lock. GPUI returns from startup before the egui main-loop hotkey reconfiguration receiver is installed. The general Settings worker always requests a hotkey ticket. The scoped non-invocation preference edit needs genuine store acknowledgement on its own transaction. Validate the current typed settings under lock, check the owned baseline, and atomically update that raw JSON leaf while preserving all other JSON values. Already committed desired state can acknowledge directly. A conflicting value or malformed input preserves the bytes and leaves the draft retryable. Follow existing missing and empty default behavior.

Retain raw unowned JSON values in the patch transaction so opaque numbers and nested values survive without precision loss. Use the existing atomic store writer and preserve the recorded recovery boundary.

The owned `settings-g06-typed-opaque-exact-number-seed.json` (`F7999AD7…`) extends the verified Settings-enabled profile with two synthetic signed large integers in an unknown nested object. It can verify the one-leaf write without using a production settings file.

## Reload application index

The GPUI Settings action reads the committed `index_paths` and `max_indexed_items` through the shared Settings transaction and shows the scan result. It is available with a clean or dirty Query Autocomplete draft when no Settings read, save or index scan is active. Reload keeps the draft and Settings bytes intact. The egui Settings Save applies its acknowledged index configuration through the stock coordinator. [Launcher index behavior](launcher.md#live-application-index-reload)

On the current terminal receipt, advance the editor baseline and apply the real GPUI completion preference. Reuse the live Search query to refresh suggestions and reset the cycle while keeping its existing text, caret, result selection and history. Hidden or unfocused root must still receive the worker receipt. Ordinary quit cancels eligible pending work and uses checked registry retirement. Test opaque values, conflicting owned data, malformed input, current acknowledgement and failure. Use the owned Unicode completion fixture for native Save, second Save, Cancel, write failure and same-profile reopen. This verifies one control within SETTINGS-04. The broader Settings controls and G06-D round trip are pending. The ordinary egui close prerequisite is recorded below.

For the scoped Windows write-failure check, hold the owned Settings file open for shared reads without delete sharing. Verify that the real atomic replacement reports failure, the prior bytes and live completion preference remain effective, and the editor keeps the draft. Release the test handle before retrying Save.

`G06-EGUI-COMPLETION-PREFERENCE-SAVE` verified the exact search result focus, draft-only toggle, real save acknowledgement, Cancel and immediate live preference in the same egui process. [Validation log](../VALIDATION_LOG.md#g06-settings-completion-preference-native-baseline)

`G06-EGUI-TYPED-SETTINGS-ENTRY` verified the actual installed **Open settings** result, fresh Enter into the real editor and Cancel with the launcher query and selected row retained. Its owned Settings seed also enables Unicode completion and preserves the synthetic opaque fields at input. [Validation log](../VALIDATION_LOG.md#g06-settings-completion-preference-native-baseline)

`G06-EGUI-CACHED-SETTINGS-CAPABILITY` verified that an enabled Settings plugin with an explicit empty capability list still offers its cached **settings** row. The row opens the actual editor and preserves the launcher query. [Validation log](../VALIDATION_LOG.md#g06-settings-completion-preference-native-baseline)

`G06-GPUI-SETTINGS-LAYOUT-SAVE`, `G06-GPUI-SETTINGS-FINAL-INPUT`, `G06-GPUI-SETTINGS-EMPTY-SOURCE-DEFAULTS` and `G06-FIRST-SETTINGS-FOCUSED` verify the scoped GPUI checkpoint. It covers menu and typed entry, an acknowledged autocomplete preference, UI retry after a failed Windows write, compact focus restoration and the current restart guards. The 19 focused Rust tests passed. Settings search, the remaining controls, popout, child editors and the full round trip are still pending. [Validation log](../VALIDATION_LOG.md#g06-settings-completion-preference-native-baseline)

`G06-OPAQUE-SETTINGS-CLOSE-BASELINE` confirmed on the same Windows executable and owned seed that egui ordinary close dropped both an unknown top-level object and an unknown nested Dashboard value. GPUI ordinary close preserved the exact seed. Verify the egui close writer and accepted writes when closing the G06-D cross-frontend round trip. [Validation log](../VALIDATION_LOG.md#g06-settings-completion-preference-native-baseline)

### Ordinary egui close prerequisite for the shared round trip

Both direct and deferred egui shutdown call `Settings::save_launcher_close_preferences`. The checked atomic transaction writes root size and pins, optional dirty File Search UI preferences, and any pending Calculation Pad display preferences. It retains raw sibling values under the canonical Settings lock. A missing or whitespace-only store starts from serialized `Settings::default`, and a sparse object keeps its unowned shape. Equal values still attempt the replacement and propagate failure through the checked restart receipt.

`G06-CLOSE-NATIVE-ROUND-TRIP` verified ordinary egui close on the archived cross-frontend receipt and GPUI reopen with the same unowned values and preferences. `G03-C2B-REVERSE-CLOSE-WRITE-FAILURE-REPLAY` verified the checked Windows refusal. Ten focused cases passed for the store and both shutdown paths. This prerequisite covers idle root close and deferred close-owned preferences. Utility resize, other immediate writers, explicit Settings Save and recovery have separate transactions and evidence. [Validation log](../VALIDATION_LOG.md#g06-d-ordinary-egui-close-preservation)

Existing JSON object roots keep unowned raw member values. A legacy positional root accepted by the typed Settings reader is canonicalized through that reader, preserving its decoded settings with the same normalization as the previous close writer.

## Live Actions and Feedback

The retained GPUI Settings pane offers Preserve command after run, Clear Query, Hide Window, Require confirm for destructive actions, Enable Toasts, Toast Duration, Inline Errors and Error Toasts. Save Actions and Feedback writes the changed fields in one checked transaction. Its acknowledgement applies the values to later launch admissions. Existing launch attempts keep their captured preferences. The stock search `settings preserve command` targets the checkbox. Paired replay remains open for saving both states, performing an owned Bookmark Add with Clear query enabled, and reading the setting back in egui. [Preserve command checkpoint](../CHECKPOINTS.md#p014-live-preserve-command-after-run)

Require confirm for destructive actions applies to new History Clear and Note Remove requests after its checked Save. An admitted request keeps the value it captured. Use paired owned profiles to verify an in-session Save, Cancel, one guarded direct action and egui readback. [Confirmation setting checkpoint](../CHECKPOINTS.md#p014-live-destructive-action-confirmation)

Use paired owned profiles at 1516 × 937 with matching display scale and both Paste Sequences shortcuts disabled. Open Settings through Menu and Search, change two preferences, and check a subsequent owned application launch for the resulting query, visibility and feedback. Toggle toast notifications and edit duration using the visible control. Exercise Cancel and a controlled read-sharing replacement failure with a retry. Reopen the same owned profile through egui and compare the touched values and raw unowned siblings. Native replay remains open.

## Live Search Results

The [matched attached Settings overview and ranking captures](../evidence/visual/settings-main/README.md#matched-attached-overview-and-search-ranking) establish the stock section controls, compact numeric rows, visible checkbox state and footer organization. Preserve the checked Settings Search focus route and scoped Save while reconciling the attached and native form.

Search & Results now uses the stock order for the supported controls, inline numeric inputs, and visible checkbox state. Rendering and typed navigation share the conditional row list. Windows verified that typing after Settings Search reaches the exact weight input, that Grid reveals its supported conditional controls, and that Pop Out and Dock retain the unsaved draft. Scoped Save changed only Fuzzy weight. See the [corrected attached and native captures](../evidence/visual/settings-main/README.md#compact-search--results-replay).

Main Settings now retains individual disclosure for Hotkeys, Search & Results, Actions and Feedback, and Omni Search. Expand all and Collapse all preserve the existing drafts and operation owners. Typed navigation waits for the current section render and only the newest valid intent can move focus. Nextest run `e902c39e-f798-4de0-9a0a-392a73ab29ed` passed four disclosure and navigation cases. Windows verified targeted reveal from Collapse all, dirty collapse and rehost, exact scoped Save after Dock, and default expansion after reopening. See the [paired collapsed Settings captures](../evidence/visual/settings-main/README.md).

The Search Results section applies the acknowledged Autocomplete, Match Exact, weights, Page Jump and Grid preferences to the current launcher. Page Jump preserves the selected row, while Grid changes update the presentation of current results. Ranking changes refresh ordinary results while preserving Calculator scalar state. Grid Rows and Plugin Opt-Out now use a checked retained draft with stock row limits and comma parsing. Focused tests passed 6/6. Native and visual comparison remain pending. [Validation receipt](../VALIDATION_LOG.md#p014-grid-rows-and-grid-plugin-opt-out)

Extend the paired Settings replay with a retained query and known result order. Change one ranking field and Grid, confirm the anchored query stays in place and check the updated rows. Verify Page Jump retains the selected result. Reopen through egui and verify the stored values and untouched layout keys. [Search Results checkpoint](../CHECKPOINTS.md#g06-and-g05-live-search-results-settings)

## Typed Settings search

Enter `settings toast duration` to open the retained Settings pane and focus its filter. The shared catalog finds currently available mounted controls. A fresh Enter from the filter or a result click focuses the target. Escape in the filter or results clears that query. Bare `settings` returns to the primary control. Reopening through a typed Settings result preserves both drafts and their save ownership.

The retained GPUI Settings session now uses an independent attached frame with local scroll and checked typed focus. Checked Pop Out and Dock have focused evidence. Matched Windows interaction and inherited native child presentations remain open. [Native Settings checkpoint](../CHECKPOINTS.md#g06p014-checked-native-settings-rehosting) [Settings attachment checkpoint](../CHECKPOINTS.md#g06p014-attached-floating-settings) For the paired native replay, use fuzzy Search and matched profiles. Check Menu and bare and typed Search entry, a repeated typed query while a draft is dirty, exact focus and fresh key handling, and the 1516 × 937 and compact viewport. Exact-mode cross-frontend behavior and navigation to remaining Settings pages stay open. [Navigation checkpoint](../CHECKPOINTS.md#g06-typed-settings-navigation)

## Launcher Window placement

The retained Launcher Window controls match the stock Follow mouse, Use static position and signed position and size fields. Typed Settings navigation targets the available control. Applying Follow mouse clears the saved static placement and retains the editor's coordinates until reload. Save checks the entire four-field group, and the exact acknowledgement applies the new policy to the next reveal.

The matched 1516 × 937 replay remains open for focus at matched scale, compact scrolling, Save and Cancel, a subsequent checked reveal, and egui settings readback. Snapshot, live hotkey editing and the remaining settings retain their original gates. [Placement checkpoint](../CHECKPOINTS.md#p014-checked-launcher-window-placement-settings)

## Live Launcher hotkey

The retained Launcher hotkey field is reachable through typed Settings navigation. The shared typed save worker checks the exact launcher value and the current invocation generation. Confirmed success updates the live label. Cancel and reconciliation preserve the authority of the exact durable and active values. Physical chord replay, keyboard recording, and the remaining Hotkeys controls are open. [Live hotkey checkpoint](../CHECKPOINTS.md#p014-live-launcher-hotkey-settings)

[Windows native Settings geometry replay](../evidence/visual/settings-main/README.md)

The checked Search & Results and Actions and Feedback nested panes hand the wheel to the outer Settings scroll at the content edge using the rendered line height. Windows replay exposed the scoped Search Save from a fixed pointer in both attached and native Settings. See the [Settings wheel replay](../evidence/visual/settings-main/README.md#settings-wheel-handoff).

Launcher Window & Appearance and Search & Results now have separate disclosures and scroll positions with one shared draft and Save. Attached and native Settings Search revealed the correct section throughout Pop Out and Dock. Closing both sections leaves the shared Save available. [Matched placement and shared Save replay](../evidence/visual/settings-main/README.md#gpui-launcher-window-and-search-split)

The four static placement inputs now share one responsive row while preserving their individual typed navigation, accessible names and input state. The matched 642 × 485 native view, 462-pixel resize, and dirty Dock replay verified the retained and scoped Save behavior. [Compact tuple replay](../evidence/visual/settings-main/README.md#compact-static-placement-tuple)

Cancel stays in a fixed lower-left footer for attached and native Settings. Windows replay confirmed that both presentations discard unsaved edits while preserving a previously committed scoped Save. [Compact Cancel replay](../evidence/visual/settings-main/README.md#fixed-cancel-footer)

The existing File restart includes the admitted native Settings window in checked retirement. Windows verified dirty refusal, cancel with the same live Settings window, and a confirmed restart into stock on the same profile. [Native Settings retirement replay](../evidence/visual/settings-main/README.md#existing-file-restart-with-native-settings-open)

Restart in egui is available from the fixed Settings footer. The existing checked restart owner presents the decision in the exact invoking attached or native Settings host. Native Windows replay covered dirty refusal with local feedback, Escape, native Close, Cancel, hidden-launcher confirmation and same-profile egui readback. [Settings footer restart replay](../evidence/visual/settings-main/README.md#restart-from-the-settings-footer)

## Radial submenu restoration

Restore Submenus uses an exact confirmation receipt bound to the Settings mount and generation. The shared persisted receipt uses version compare-and-swap. Asynchronous restart reconciles the permit and session. GPUI startup uses the gated shared migration and actual persisted radial document, including for inert invocation. Live radial runtime, Designer, skin and menu editing remain pending. Native and visual verification remain pending. [Validation](../VALIDATION_LOG.md#radial-startup-restoration-and-mkmacro-pixel-actions)

## Radial preferences

Ordinary Radial enablement, shared tap/hold threshold, default menu, interaction, submenu presentation, safety, global inputs and scope use the retained Settings draft. Current document choices and shared hotkey diagnostics/reservations participate in pre-save validation. Sparse saves preserve raw values and defaults and use restart classification. Global scope normalization occurs only on explicit disabling. Concurrent document publication can race the pre-save check. Menu editing and skin remain pending. Restore Submenus uses the checked workflow described above. Native and visual verification remain pending. [Validation](../VALIDATION_LOG.md#radial-settings-and-mkmacro-test-ocr)

## Cold Theme destination checkpoint

Cold Theme entry shares the retained Settings transfer and awaits existing operation blockers. Typed source and entry receipts guard native destination acknowledgement, Theme reveal and attached rollback. The ordinary Settings entry and retained owners continue through the same transfer lifecycle. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#cold-theme-settings-and-calendar-rehosting)

## Utility Window Sizes

The shared catalog preserves stock choices and keys. Accepted resets apply immediately and Settings retains stock Retry. Live matched docks and the generic opt-in native path use the catalog. Custom native owners remain pending. Active-drag completion is a no-op after reset. Position-only native reset preserves size, and newer native resize supersedes older work. The initial scoped run passed 244/245. The corrected Notes scroll index passed its exact 1/1 rerun. Specialized native owners and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#utility-window-sizes-settings)

### Utility Window Sizes search

The stock search catalog excludes Utility Window Sizes. Matched Windows replay confirmed the stock no-result response, and GPUI preserves that membership. Open the control by scrolling within Launcher Window & Appearance. [Membership evidence](../VALIDATION_LOG.md#g06-utility-window-sizes-search)

GPUI aligns the heading, placeholder, help and no-match feedback with stock. Escape gives the composing filter priority, then clears nonblank search and relinquishes edit focus while keeping the region open. Paired Windows replay verified the no-match text and Escape handling in both Settings hosts. IME, accessibility focus readback and full visual acceptance remain open. [Verification](../VALIDATION_LOG.md#g06-settings-search-feedback-and-escape)

### G06 utility size coverage

The table classifies all 111 registry keys by source ownership after the Screen Recorder and attached form changes based on `7c231793f`. It records geometry routing. Runtime, visual and formal acceptance follow the individual scenarios.

| Geometry route | Source and scope | Registry keys |
| --- | --- | --- |
| Shared hosted reset (38) | `utility_host.rs::apply_hosted_utility_reset` | `batch-rename`, `calendar`, `calendar-event-details`, `calendar-event-editor`, `clipboard-history`, `clipboard-modify`, `dashboard-editor`, `date-time-studio`, `diagram-studio`, `diagram-viewer`, `diff`, `duplicate-finder`, `file-lock`, `file-operations-center`, `file-search`, `folder-size`, `gesture-settings`, `hotkey-directory`, `image-comparison`, `json-utility`, `markdown-studio`, `mkmacro`, `mkmacro-action-catalog`, `mkmacro-action-editor`, `mkmacro-recording-review`, `mouse-gestures`, `mouse-settings`, `paste-sequences`, `plugin-settings`, `quick-notes`, `search-replace`, `snippets`, `table-utility`, `timer`, `todo-view`, `unused-note-assets`, `zip-extractor`, `screen-recording` |
| Dedicated native reset (22) | `utility_host.rs` and Note Editor modules | `calculation-pad`, `calculation-pad-charts`, `calculation-pad-dependencies`, `calculation-pad-reference`, `calculation-pad-sensitivity`, `file-preview`, `gesture-binding-editor`, `gesture-settings-window-picker`, `hash-generator`, `image-viewer`, `markdown-print`, `mkmacro-launcher-picker`, `mkmacro-parameters`, `mkmacro-recording-annotation`, `mkmacro-runtime-prompt`, `mkmacro-step-search`, `mkmacro-window-picker`, `note-custom-table-builder`, `note-editor`, `note-insert-link`, `note-link-new`, `settings` |
| Attached resize and reset (26) | `docked_utility_sizes.rs` | `brightness`, `cpu-usage`, `create-tempfile`, `data-recovery`, `explorer-tabs`, `favorites`, `hotfolder-manager`, `image-crop-editor`, `legacy-macros`, `multi-manager`, `multi-manager-settings`, `note-graph`, `notification-inbox`, `ocr-result`, `password-generator`, `custom-apps`, `add-action`, `folder-alias`, `add-bookmark`, `bookmark-alias`, `snippet-prompt`, `screenshot-editor`, `screenshot-pin-list`, `tempfile-alias`, `todos`, `volume` |
| Special geometry (4) | QR has attached resize and reset only. Stock `gui/qr_dialog.rs` has a native presentation, but GPUI lacks that host. Regex uses shared native restore, XML uses dedicated native restore and Draw tracks orientation and position. | `qr-generator`, `regex-tester`, `xml-toolkit`, `screen-draw-toolbar` |
| Inline, overlay, Kit dialog or fixed geometry (18) | No separate resizable GPUI host identified | `action-sheet`, `command-help`, `quick-help`, `activity`, `downloads-triage`, `toast-log`, `diff-comparison-rules`, `diff-folder-rules`, `diff-text-input`, `mkmacro-help`, `mkmacro-package-export`, `mkmacro-package-import`, `mkmacro-template-save`, `mkmacro-templates`, `note-templates`, `shell-commands`, `programmer-inspector`, `theme-settings` |
| GPUI geometry owner unconfirmed (3) | Stock Gesture Ignore picker is separate from the dedicated Gesture Settings picker. Stock reference crop is in `gui/mkmacro_dialog/image_crop_editor.rs`. Only the registry entry was found for Unicode Inspector. | `gesture-ignore-window-picker`, `mkmacro-reference-crop`, `unicode-inspector` |

Windows verification and remaining checks are tracked in the [checkpoint receipt](../VALIDATION_LOG.md#g06g19-screen-recorder-setup-and-attached-forms).

## Clipboard Modify and Calendar native reset routing

Clipboard Modify and Calendar Event Editor/Details use shared native reset routing with current dynamic child mount and key. Factory sizes are 900 × 640 and 560 × 540 respectively. Other dedicated hosts remain pending. Focused verification passed 12/12. Real native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#clipboard-modify-and-calendar-native-reset-routing)

## Settings and XML dedicated native reset

Settings and XML reset bind the exact current shell and XML owner. Settings uses creation-time factory height, retains its draft, avoids activation and handles pending drag. Other native owners remain pending. Focused verification passed 37/37. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#settings-and-xml-dedicated-native-reset)

## Calculation Pad dedicated native reset

Calculation Pad reset binds the exact current host with separate editor and observer mounts. Factory size is 1080 × 760 with minimum 500 × 380. Reset retains editor, recovery and focus. Focused verification passed 18/18. Native, visual and formal acceptance and other native owners remain pending. [Verification](../VALIDATION_LOG.md#calculation-pad-dedicated-native-reset)

## File Preview live native reset

File Preview reset binds the exact parent, child, current load and host receipt. Both creation paths use 860 × 620 with minimum 320 × 240. Stale transitions and active gesture, position and size precedence are covered by the repair. Focused verification passed 124/124. Native, visual and formal acceptance and other native owners remain pending. [Verification](../VALIDATION_LOG.md#file-preview-live-native-reset)

## Gesture Bind Action and Settings window picker live reset

Gesture Bind Action and the Gesture Settings window picker bind exact lease/epoch, parent and current native host. Reset uses existing factory and minimum sizes, preserves form and focus, and retains unchanged drag through root wake. No live GPUI geometry owner was found for gesture-ignore-window-picker. Separate ignore picker and other native owners remain pending. Focused verification passed 48/48. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#gesture-bind-action-and-settings-window-picker-live-reset)

## Note Editor child forms live native reset

Three exact child kinds bind multi-instance parent, form and observer authority. Siblings drain before shared size resets. Factory size is 460 × 460 with minimum 320 × 220. Draft and focus remain intact. Focused verification passed 138/138. Native, visual and formal acceptance and other owners remain pending. [Verification](../VALIDATION_LOG.md#note-editor-child-forms-live-native-reset)

## Image Viewer native reset

Image Viewer reset binds the exact per-instance key, path and observer. Sibling samples drain before shared reset. Factory size is 620 × 480 with minimum 200 × 160. Focused verification passed 20/20. Native, visual and formal acceptance and remaining owners stay pending. [Verification](../VALIDATION_LOG.md#image-viewer-native-reset)

## Hash Generator native reset

Hash Generator reset covers window sizing through the current native host. Focused verification passed 17/17. Native, visual and formal acceptance and remaining owners are pending. [Verification](../VALIDATION_LOG.md#hash-generator-native-reset)

## Settings search pagination

GPUI retains pages through host and activation changes, resets the page as the filter changes, and centers measured offscreen Notes controls on selection. Windows verified the width spinner and unchanged checkbox state. UI Automation focus readback and broader membership remain open. [Evidence](../VALIDATION_LOG.md#g06-p014-settings-search-pagination-baseline)

## Always on top

The preference applies on Save. GPUI keeps the active overlapping native Settings or Snippets above a visible pinned launcher, releases elevation after deactivation, and retains the draft and launcher geometry on hidden-root Dock. Other hosts, physical activation and mixed DPI remain open. [Evidence](../VALIDATION_LOG.md#g06-p014-always-on-top-baseline)

## Query and List text scales

The Query and List controls update the draft and apply on Save. Settings search can focus the numeric input in either host. Windows verified matching measured field and row extremes, retained query and navigation, and refusal of an out-of-range value. UI Automation focus readback differs from the actual edit target. [Evidence](../VALIDATION_LOG.md#g06-p014-query-and-list-scale-baseline)

## Remember last Calculation Pad source

Settings search reveals the recovery checkbox even in a short window. The edit stays in the draft until Save Actions. Saved On preserves unsaved source for explicit reopen. Saved Off removes only recovery and preserves live dirty source and named documents. Paired Windows verified Cancel and rehosting. UI Automation focus readback remains open. [Evidence](../VALIDATION_LOG.md#g06-calculation-pad-draft-recovery-preference-baseline)

## Timer list refresh

The rate and Disable controls remain draft until Save Actions. Windows verified rehost and Cancel, disabled countdown freeze, the 0.1–60 s range check, saved cadence and cold readback. GPUI showed idle repaint in this replay while stock updated after input woke it. UI Automation focus readback remains open. [Evidence](../VALIDATION_LOG.md#g06-timer-list-refresh-controls-stock-baseline)
