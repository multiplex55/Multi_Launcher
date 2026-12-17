# Calculation Pad visual evidence

The stock Windows capture was taken on November 29, 2026 using the locked executable at SHA-256 `38C09DB23A042CB35CF72B156FF4FDB82422162A05019C9905400ABF526E11A8`. The disposable profile enabled Calculator and disabled both Paste Sequence shortcuts. The dark launcher measured 1516 × 937 physical pixels, with an approximately 900 × 650 attached Pad.

In Launcher Search, enter `calc pad`, open **Calculation Pad**, and enter two synthetic lines, `total = 7 + 5` and `r1 * 3`. The document stayed unsaved. Stock displays the source and Results side by side, with the document status and Config Menu above. The exact results are 12 and 36.

- [Stock two-line calculation](egui/two-line-results.jpg)

The GPUI replay terminated on the same Search route with a main-thread stack overflow. Separate attached frame and results builders still reproduced the crash in the first candidate. The corrected GPUI capture remains open.

The corrected GPUI candidate built over `16e572387` used SHA-256 `6A447FDE7F17AAB291658EDABC206E09CD2B32FCEF28BDC27AA60FA095F2FAEC`. The Pad opened from Search and evaluated the same two-line source to 12 and 36. The title and source are visible on entry, but Results currently sit below formatting and saved-document controls and require scrolling. Close offered Discard for the unsaved calculation.

- [GPUI source before scrolling](gpui/two-line-source.jpg)
- [GPUI results after scrolling](gpui/two-line-results.jpg)

The side-by-side candidate built over `4c4e555eb` used SHA-256 `A4077D58CD09A938D9C2E497D26E544E242EC172ACADE021EE6585B97F2D0FD1`. At the same default attached size, Source and Results showed both inputs and both values without scrolling. Dirty Pop Out retained the two-line calculation and its results. Dock retired the native window and restored both values in the attached Pad. Compact resizing and stock Config Menu grouping remain open.

- [GPUI side-by-side two-line calculation](gpui/two-line-side-by-side.jpg)

The Config disclosure candidate built over `2c4e38950` used SHA-256 `9BEE1636C4B01F711CE2DAE541C62EDA51DB41B8F9A102589A48EFE107717C80`. The Windows replay opened and hid Number format and Saved Pads, and resized the attached Pad to approximately 624 × 446 physical pixels. With Config closed, the two results stayed visible and their actions wrapped within Results. Closing the dirty Pad displayed Discard above the panes. Discard closed the Pad while leaving Search open.

- [GPUI with Config closed](gpui/two-line-config-collapsed.jpg)
- [GPUI compact view with wrapped result actions](gpui/two-line-config-compact.jpg)

The saved-document candidate built over `964c9bde4` used SHA-256 `653768D8743ED907383D48644DE7CCD3B77DB1C992FEA2AAD7B35B2DF285DD9B`. Save As persisted the synthetic Pad and immediately added its Open row to Saved Pads. New returned to an empty document. Opening the newly listed Pad without Refresh restored both source lines and recomputed 12 and 36.

On the saved-document candidate, switching from Automatic to Manual and editing `r1 * 3` to `r1 * 4` kept the prior 12 and 36 results visible as stale. Copy All and both per-row copy actions were disabled. Calculate returned 12 and 48 and restored current result actions. Switching back to Automatic and entering `r1 * 5` computed 60 without pressing Calculate. The synthetic draft was discarded.

- [GPUI manual stale results](gpui/manual-stale-results.jpg)

On the same saved-document candidate, a synthetic Pad put `19 * 3` on physical source line 34. The source pane initially showed only line 1. Scrolling Results exposed row 34 with value 57 while Source stayed at its original position. The row context action Go to source scrolled Source to the exact expression. The draft was discarded.

- [GPUI offscreen source revealed](gpui/offscreen-source-revealed.jpg)

On the same candidate, the replay changed `r1 * 3` to `r1 * 4` in the native Pad, then docked the calculation with result 48. The docked Undo button restored `r1 * 3` and 36. Redo restored `r1 * 4` and 48. Discard closed the unsaved Pad. This checks retained document history through the Pad controls. Keyboard shortcut delivery and exact caret position remain open.

## Paired CRLF source navigation baseline

The December 5 replay used the same stable launcher in both frontends at 1516 × 937 (SHA-256 `64C0730AD2E9E68A4612509E3A737B296DC6B9339C323E98CDC8A28B69B4B423`), with an owned manual document containing 82 physical CRLF lines, division by zero on line 80, and a final blank line. Both files retained SHA-256 `D1BCDAA4CA15CEFFEE751E3286A66778BC03B0E033E08AA2B520F192253FF938`.

- Stock Ctrl+G focused the compact Go to line field. Enter reached 80 before evaluation, 83 produced feedback, and 82 reached the final blank line. Escape retired the strip. [Line 80](egui/dec05-pad-goto-80.jpg) · [Invalid line](egui/dec05-pad-invalid.jpg) · [Blank line](egui/dec05-pad-goto-82.jpg)
- In the GPUI baseline, Ctrl+G opened the full-width strip and left Source focused. Typing 80 and Enter edited Source. After explicitly clicking the field, Enter still left Source in place, while the Go button scrolled to the tail. Escape retired the strip. The diagnostic edit was discarded. [Focus leak](gpui/dec05-baseline-pad-goto-80.jpg) · [Enter after pointer focus](gpui/dec05-baseline-pad-goto-80-pointer.jpg) · [Go button](gpui/dec05-baseline-pad-goto-80-go.jpg)
- The stock value row used a popup with Go to source, Select for comparison, Copy and Copy formatted. The GPUI baseline inserted Go to source into the row and kept separate copy controls. Pointer Go to source returned the source to row 1 in both. [egui result menu](egui/dec05-pad-result-context.jpg) · [egui source reveal](egui/dec05-pad-result-source.jpg) · [GPUI result actions](gpui/dec05-baseline-pad-result-context.jpg)

The frames measured approximately 900 × 650 with different placement and chrome. Root Ctrl+G did not open Hash during either short controller replay after closing the Pad. The stock error row kept Go to source enabled and disabled the three value actions. Pointer Go revealed physical line 80. Root shortcut handling and paired keyboard and error-row checks remain open. [egui error menu](egui/dec05-pad-error-context.jpg) · [egui error source](egui/dec05-pad-error-source.jpg)

The stock stale result kept its popup with all four actions disabled. After Discard closed the Pad, Search opened Hash Generator. Root Ctrl+G is a separate GPUI shortcut and is outside the paired egui expectation. The stock click-then-Shift+F10 probe did not open a popup, so keyboard menu parity needs a focused-row replay. [egui stale menu](egui/dec05-pad-stale-context.jpg) · [egui root Search route](egui/dec05-pad-root-hash.jpg)

### GPUI Go and result popup reconciliation

Two configured workers handled the Go strip and result menu in disjoint source files. Independent review checked focus restoration and receipt authority. The final locked candidate SHA-256 was `73561E76AF7D886662FF4578936EEA8D655800BFF25F3D4E95713F371A9B2B6C`. All 18 targeted Windows Nextest cases passed.

- Ctrl+G focused the compact field from Source. Enter reached line 80 before evaluation, 83 displayed validation feedback, and 82 reached the final blank line. Escape closed the strip. The preceding corrected build also reached line 81 after a draft edit. The saved fixture SHA-256 stayed unchanged in both frontends. [Line 80](gpui/dec05-pad-goto-80.jpg) · [Invalid line](gpui/dec05-pad-invalid.jpg) · [Blank line](gpui/dec05-pad-goto-82.jpg) · [Current draft](gpui/dec05-pad-fresh-goto.jpg)
- Right-click opened a popup from the full value row. Copy dispatched, and Copy formatted pasted the expected value 2 into the Go field. Shift+F10 opened the popup from a focused value row. The error popup kept Go enabled and Copy disabled. Pointer Go revealed physical line 80 from the top of Source. The preceding corrected build showed disabled actions for stale results. [Value popup](gpui/dec05-pad-value-context.jpg) · [Pasted formatted result](gpui/dec05-pad-formatted-copy.jpg) · [Keyboard value menu](gpui/dec05-pad-keyboard-context.jpg) · [Error popup](gpui/dec05-pad-error-context.jpg) · [Error source](gpui/dec05-pad-error-source.jpg) · [Stale popup](gpui/dec05-pad-stale-context.jpg)
- After closing Pad, opening Hash through Search worked in both modes. With Search focused, the separate GPUI root Ctrl+G also opened Hash. [GPUI Search](gpui/dec05-pad-root-search.jpg) · [GPUI shortcut](gpui/dec05-pad-root-hotkey.jpg)

GPUI comparison selection is disabled until the Programmer Inspector G15 companion owns it, and Inspect bits remains absent. Keyboard invocation on the final scrolled error row did not open the popup during the replay. The stock keyboard probe also remains inconclusive. Pad frame placement and chrome, source line-number and syntax presentation, visible result density, and Config menu structure differ from stock. Visual acceptance remains open.

### Attached frame and scrolled keyboard popup

The stock reference used the stable Windows launcher at SHA-256 `73561E76AF7D886662FF4578936EEA8D655800BFF25F3D4E95713F371A9B2B6C`. The GPUI candidate used `D3EE43764703F68F60A7909133A2C8520AABE7B4CCE0FF8686C78049B0634456`. Both opened at x17, y47 with a 900 × 650 expanded frame in a dark 1516 × 937 launcher and collapsed to approximately 207 × 43 at the same origin. [egui expanded](egui/dec05-pad-frame-expanded.jpg) · [GPUI expanded](gpui/dec05-pad-frame-expanded.jpg) · [egui collapsed](egui/dec05-pad-frame-collapsed.jpg) · [GPUI collapsed](gpui/dec05-pad-frame-collapsed.jpg)

Both restored the dirty draft after expand. In GPUI, typing after expand without clicking Source completed `7 + 5` and produced 12. Close from the collapsed state expanded into the dirty decision. Cancel retained the draft. The GPUI title drag moved the frame by (80, 60). Resize produced 783 × 568. Pop Out and Dock retained the expression, result, and the moved and resized attached rectangle. The stock controller drag did not move the frame during this probe. [egui draft](egui/dec05-pad-frame-restored-draft.jpg) · [GPUI draft](gpui/dec05-pad-frame-restored-draft.jpg) · [egui dirty close](egui/dec05-pad-frame-dirty-close.jpg) · [GPUI dirty close](gpui/dec05-pad-frame-dirty-close.jpg) · [GPUI resized](gpui/dec05-pad-frame-resized.jpg) · [GPUI Pop Out](gpui/dec05-pad-frame-popout.jpg) · [GPUI Dock](gpui/dec05-pad-frame-docked.jpg)

In the manual CRLF fixture, Shift+F10 opened the popup below the focused scrolled error row. Down and Enter moved Source from line 1 to physical line 80. A partially visible row also anchored its menu at the visible edge. The fixture hashes were preserved. All 45 Calculation Pad and floating workspace tests passed on the corrected Windows runner. [Scrolled error popup](gpui/dec05-pad-frame-scrolled-keyboard.jpg) · [Keyboard Go to source](gpui/dec05-pad-frame-scrolled-keyboard-source.jpg) · [Partially visible row](gpui/dec05-pad-frame-partial-keyboard.jpg)

Source gutter and syntax, toolbar grouping, Config menu, comparison actions, and remaining frame decoration differences stay open.

### Stock source presentation references

The stable stock Windows launcher at SHA-256 `D3EE43764703F68F60A7909133A2C8520AABE7B4CCE0FF8686C78049B0634456` replayed two disposable drafts in the dark 1516 × 937 root. The four-line fixture shows number, operator, and comment styling with gutter enabled and disabled. The wrapped three-line fixture uses a 34-term expression on its first physical line and shows no repeated number on visual continuations. [Mixed syntax](egui/dec05-pad-source-syntax.jpg) · [Source display submenu](egui/dec05-pad-source-options.jpg) · [Line numbers off](egui/dec05-pad-source-no-gutter.jpg) · [Wrap and continuation lines](egui/dec05-pad-source-wrapped.jpg)

### GPUI source presentation replay

The locked launcher SHA-256 was `DC59AAC066B4FB875F274B52A51BCB5CFF6E761486CCD816A65EC80E323D35E6`. Delegated work added opt-in retained Textarea numbering and ported the stock classifier unchanged into the shared calculation module. Independent review checked both primitives and integration. The corrected Windows runner passed the stock editor module tests and all 19 selected GPUI Calculation Pad tests.

- Both frontends showed syntax classes and number gutter for the same four physical lines, with results 12, 36, and 9. The GPUI editor also honored the persisted no-gutter preference while retaining syntax colors. [GPUI mixed syntax](gpui/dec05-pad-source-syntax.jpg) · [GPUI numbers off](gpui/dec05-pad-source-no-gutter.jpg)
- With Word wrap enabled, continuation rows showed no repeated number. Clicking line 3 below wrapped rows and appending 0 changed its result from 1190 to 11900. The separate CRLF fixture showed aligned gutter line 80 after keyboard navigation and retained its exact bytes. [GPUI wrap](gpui/dec05-pad-source-wrapped.jpg) · [Caret edit below wraps](gpui/dec05-pad-source-wrapped-edit.jpg) · [Scrolled CRLF source](gpui/dec05-pad-source-scrolled.jpg)
- Dirty Pop Out preserved line numbers, colors and the changed result of 16. Dock followed by Undo restored the exact final line and result 9. [GPUI Pop Out](gpui/dec05-pad-source-popout.jpg) · [GPUI Dock and Undo](gpui/dec05-pad-source-docked-undo.jpg)

GPUI uses the shared syntax classifications with the current frontend palette. Monospace glyph size, background, gutter styling, and pane height still differ from the stock captures. Source display menu authoring remains open. The added vendored gutter unit test belongs to the standalone crate and was outside this launcher replay.

### Stock Config Menu reference

The stock replay used SHA-256 `DC59AAC066B4FB875F274B52A51BCB5CFF6E761486CCD816A65EC80E323D35E6` and the disposable CRLF profile. Config Menu opened a compact popup under the title strip. Document exposed New, Open, Save, and Save As. Calculation exposed Automatic and Manual followed by Standard document and Extended document. [Document](egui/dec05-pad-config-document.jpg) · [Calculation](egui/dec05-pad-config-calculation.jpg)

Manual and Extended made the untitled draft dirty. Save As showed a compact name field with Save Copy and Cancel. Open reached the saved list directly, and opening its document from the dirty draft offered Save, Discard, and Keep Editing. Discard loaded the original 82-line Manual document without calculating. [Save As](egui/dec05-pad-config-save-as.jpg) · [Open chooser](egui/dec05-pad-config-open.jpg) · [Dirty decision](egui/dec05-pad-config-open-dirty.jpg) · [Loaded document](egui/dec05-pad-config-open-loaded.jpg)

The same run captured the remaining submenu inventory for the subsequent Config work. [Tools](egui/dec05-pad-config-tools.jpg) · [View](egui/dec05-pad-config-view.jpg) · [Number format](egui/dec05-pad-config-format.jpg) · [Editor options](egui/dec05-pad-config-editor.jpg) · [Source display](egui/dec05-pad-source-options.jpg)

Stock Save Copy wrote the named disposable document with exact source `7 + 5`, Manual calculation, and Extended profile. The seeded CRLF document remained byte-identical. [Saved stock copy](egui/dec05-pad-config-save-copy.jpg)

### Initial GPUI Config Menu replay

On the locked build at SHA-256 `5513C7B8D55DD150BE919004871AAD3C1785D335FAE59E806CB63A2F5D4F12D4`, Down and Right entered Document and Escape dismissed the popup. Manual and Extended applied from the submenu. Save As accepted direct typing on open and required Save Copy. The resulting fixture matched the stock name, source and options. Open loaded the original CRLF document with Manual mode and no calculation. Dirty New allowed Cancel to retain the draft and Discard to start an empty Pad. The 19 focused launcher tests passed with the corrected Windows runner.

The first replay showed the inline chooser below the editor, where a tall source hid its rows, and the chooser persisted after selection. The corrected build below moved both document panels above the source.

### Paired compact document panels

The matched locked artifact SHA-256 `B987E1D6DFD0A1EEB00A11D18EB3C92EFBC3E99B0C36339BE91712A4175D335C` ran both frontends at 1516 × 937 with identical disposable seed profiles. The Pad occupied the same attached 900 × 650 frame in both. The GPUI menu now starts at the lower-left of its button. Save As and Open sit above Source and Results with widths close to stock. Save As accepted typing without a field click. Explicit Save Copy wrote the same `Config menu parity` title, exact `7 + 5` source, Manual calculation and Extended profile in both frontends. Selecting the original CRLF document retired each chooser and left the seed bytes unchanged.

- Calculation submenu [egui](egui/dec05-pad-final-calculation.jpg) · [GPUI](gpui/dec05-pad-final-calculation.jpg)
- Document submenu [egui](egui/dec05-pad-final-document.jpg) · [GPUI](gpui/dec05-pad-final-document.jpg)
- Save As [egui](egui/dec05-pad-final-save-as.jpg) · [GPUI](gpui/dec05-pad-final-save-as.jpg)
- Open chooser [egui](egui/dec05-pad-final-open.jpg) · [GPUI](gpui/dec05-pad-final-open.jpg)
- Loaded CRLF document [egui](egui/dec05-pad-final-loaded.jpg) · [GPUI](gpui/dec05-pad-final-loaded.jpg)

Down and Right entered Document on the popped-out GPUI Pad, Escape dismissed the popup, and Dock retained the open CRLF document. [Native submenu](gpui/dec05-pad-final-popout-menu.jpg) · [Docked document](gpui/dec05-pad-final-docked.jpg)

Escape closed stock Save As and kept the draft. The GPUI name field kept focus and its panel stayed open. Parent shortcut ownership while a document panel is active also requires correction. GPUI truncates the final bytes label on the stock CRLF fixture. Menu width, row height, selection color, and editor and result presentation still differ. [Stock after Escape](egui/dec05-pad-final-save-as-escape.jpg) · [GPUI after Escape](gpui/dec05-pad-final-save-as-escape.jpg)

### Source display controls and document keyboard ownership

On the matched locked artifact SHA-256 `87479F99B95B926ECE5BF1698A59D5B04B2443BC2C20390C3B054F3397DFB4AF`, both frontends used the same 42-term expression followed by `7 + 5`. Word wrap reflowed the long physical line and Line numbers removed the gutter. Both actions closed the popup and retained the dirty draft and results 4200 and 12. GPUI retained the view and draft through Pop Out and Dock. Both modes saved Line numbers off and Word wrap on after discarding their draft, with all other Calculation Pad display settings equal and the CRLF document byte-identical. GPUI restart and stock egui reading a copy of the GPUI profile restored those checks.

- Source display menu [egui](egui/dec06-display-menu.jpg) · [GPUI](gpui/dec06-display-menu.jpg)
- Wrap with physical line numbers [egui](egui/dec06-display-wrap.jpg) · [GPUI](gpui/dec06-display-wrap.jpg)
- Wrap with numbers off [egui](egui/dec06-display-no-lines.jpg) · [GPUI](gpui/dec06-display-no-lines.jpg) · [After GPUI Dock](gpui/dec06-display-docked.jpg)
- [GPUI after restart](gpui/dec06-display-restart.jpg) · [Stock reading GPUI settings](egui/dec06-display-readback.jpg)

Escape dismissed the painted GPUI Save As panel. While Open was on screen, Ctrl+G and Ctrl+Z did not open Go or alter the source. Choosing the CRLF document from the dirty draft and selecting Save opened a focused naming field that accepted input without a click. The next Escape returned to the pending decision, and a fresh Escape kept the original draft. The compact row's stacked name and metadata still clip vertically, and the naming guidance briefly persists after dismissing the nested panel. [Chooser and shortcuts](gpui/dec06-display-open-fence.jpg) · [Dirty name field](gpui/dec06-display-dirty-name.jpg) · [Draft retained](gpui/dec06-display-dirty-escape.jpg)

Focused launcher Nextest run `bebade13-b9cb-42d1-b6b1-929267ec7cca` passed 40 selected Pad, Find, Settings and placement tests with exit status 0. Menu width, typography and wrap breakpoints remain visibly different.

The grouped correction at SHA-256 `03018BE6C1A8252600955BC0583AA8368D3500F0DB8C8B23DA8E94676FBBF7D9` rendered the full stock CRLF row on one line. Escape removed the dismissed Save As guidance and left the original dirty decision visible. Discard then loaded the stock CRLF document. Nextest run `cdd1acbd-0263-4f01-a0d9-1f96916a5698` passed all 40 selected tests. [Full row](gpui/dec06-chooser-finish.jpg) · [Pending decision after Escape](gpui/dec06-chooser-finish-escape.jpg) · [Loaded CRLF](gpui/dec06-chooser-finish-loaded.jpg)

### Stock Number format reference

On the same artifact, the empty Pad disabled Fixed decimal, Scientific, precision and Percent for scalars. With `1 / 3`, `12345.6789`, `1 / 8` and `2 m`, choosing Fixed decimal closed the entire popup. Dragging Decimal places from 2 to 12 kept the submenu open, updated both scalar and unit output, and persisted the final value while the submenu was still open. Percent for scalars closed the popup and kept the unit result formatted in metres. Group digits also closed the popup. [Empty](egui/dec06-format-empty.jpg) · [Results](egui/dec06-format-ready.jpg) · [Fixed decimal](egui/dec06-format-fixed.jpg) · [After drag](egui/dec06-format-drag.jpg) · [Percent](egui/dec06-format-percent.jpg) · [Digit grouping](egui/dec06-format-group.jpg)

Stock restart restored Fixed decimal, 12 places, Group digits and Percent for scalars. Clicking the precision track directly changed the value to 6 and closed the popup. With six places and percent enabled, the first row's right-click menu copied `0.333333` via Copy and `33.333333%` via Copy formatted, verified by pasting each value into the disposable source editor. [Restart](egui/dec06-format-restart.jpg) · [Result menu](egui/dec06-format-copy-menu.jpg) · [Canonical](egui/dec06-format-copy-canonical.jpg) · [Formatted](egui/dec06-format-copy-formatted.jpg)

The GPUI comparison on the same artifact still used an inline panel below the editor with separate Apply and Reload actions. In that panel, a Fixed decimal draft survived toggling Word wrap through Config. The source-display write persisted Word wrap without saving the pending Number format value. Apply then wrote Fixed at two places and preserved Word wrap. [Existing GPUI panel](gpui/dec06-format-old-panel.jpg) · [Draft after Source display save](gpui/dec06-format-draft-source-toggle.jpg) · [Both preferences after Apply](gpui/dec06-format-after-source-apply.jpg)

### Paired Number format submenu

The locked Windows artifact SHA-256 `3F635A201178EF3809A795154E0E12A4E4A40F9BB12A7D25AB07013C44CF028D` used identical starting settings, the same dark 1516 × 937 launcher geometry and the same four-line source. GPUI now opens Number format as a submenu. Both disabled precision and scalar-percent controls on an empty Pad. Selecting Fixed decimal applied immediately and closed each menu. Dragging to 14 kept each submenu open and produced the same displayed scalar and unit output. GPUI's canonical Settings file showed 14 while the menu was still open. Clicking the track at six places closed each menu. Group digits and Percent for scalars then produced the same displayed output, including the unchanged unit treatment for metres.

- Empty [egui](egui/dec06-format-final-empty.jpg) · [GPUI](gpui/dec06-format-final-empty.jpg)
- Fixed [egui](egui/dec06-format-final-fixed.jpg) · [GPUI](gpui/dec06-format-final-fixed.jpg)
- Drag to 14 [egui](egui/dec06-format-final-drag.jpg) · [GPUI](gpui/dec06-format-final-drag.jpg)
- Grouping and six-place percent [egui](egui/dec06-format-final-percent.jpg) · [GPUI](gpui/dec06-format-final-percent.jpg)

GPUI's result menu copied `0.333333` and `33.333333%` through the separate actions, matching the stock scratch paste evidence. Keyboard Down and Right reached the submenu. A fresh launch showed the final saved Fixed, 10-place, grouping and percent choices. [Right-click menu](gpui/dec06-format-final-copy-menu.jpg) · [Canonical](gpui/dec06-format-final-copy-canonical.jpg) · [Formatted](gpui/dec06-format-final-copy-formatted.jpg) · [Keyboard](gpui/dec06-format-final-keyboard.jpg) · [Restart](gpui/dec06-format-final-restart.jpg)

Changing the disposable profile's saved precision from six to seven while the menu was open made the next Scientific write report a conflict. Discard restored the accepted display and left Reload visible. Reload adopted the external seven-place Fixed value and cleared the recovery panel. [Conflict](gpui/dec06-format-final-conflict.jpg) · [After Discard](gpui/dec06-format-final-conflict-discard.jpg) · [Reloaded](gpui/dec06-format-final-conflict-reloaded.jpg)

The corrected Windows Nextest run `dd4d0146-1a65-4977-b973-b6cf295317a4` passed all 32 selected tests. Slider-only keyboard stepping was not established. The slider styling, check and selected indicators, menu sizes and remaining stock Config groups still require reconciliation.

A follow-up on the same artifact verified the keyboard difference. In stock, Tab reached the accessible Decimal places slider at 6. Right changed it to 7, updated formatted results and left the submenu open. GPUI exposed the slider in its accessibility tree, but Tab focused the launcher Search field behind the still-open popup. Arrow keys after a GPUI pointer drag did not change precision. [Stock keyboard step](egui/dec06-format-keyboard-step.jpg) · [GPUI focus after Tab](gpui/dec06-format-keyboard-focus-gap.jpg)

### Paired Decimal places keyboard replay

Both modes ran SHA-256 `0EBC00EE720F61150BF6E3D263B6346ADAC6B8688488F243465F9CC28D787930` with identical 1516 × 937 roots, 900 × 650 attached Pads and disposable Fixed six-place settings. Both evaluated the four expressions above and showed the same formatted results. With the pointer-opened submenu, stock traversed ordinary menu items by Tab before reaching the slider. GPUI Tab moved directly to the slider without reaching launcher chrome. Left and Right stepped the focused control and retained its submenu. At seven places, both showed `33.3333333%` and `2.0000000 m`. [Stock focus](egui/dec06-precision-paired-focus.jpg) · [GPUI focus](gpui/dec06-precision-paired-focus.jpg) · [Stock seven places](egui/dec06-precision-paired-right.jpg) · [GPUI seven places](gpui/dec06-precision-paired-right.jpg)

With the GPUI keyboard-only menu route, Down four times and Right opened Number format, then Tab and Right changed and persisted seven places. Left restored six and Escape closed the menu. The full stock Tab sequence across menu rows, popup dimensions, and selection styling remain open for Config menu reconciliation. [Keyboard-only route](gpui/dec06-precision-paired-keyboard-menu.jpg) · [Left step](gpui/dec06-precision-paired-left.jpg) · [Escape](gpui/dec06-precision-paired-escape.jpg)

### Stock View and Document usage

Artifact SHA-256 `3F635A201178EF3809A795154E0E12A4E4A40F9BB12A7D25AB07013C44CF028D` showed View → Document usage immediately above the source/results divider. The disclosure opened collapsed. Standard limits displayed 65536 bytes and 256 physical rows. The original CRLF document showed 638 bytes and 82 rows, with evaluation counters unavailable before Calculate. After calculation, the present-basis work, vector component and loop counters were visible. Changing to Extended changed limits to 131072 bytes and 1024 rows and hid the stale counters. Discard left the CRLF document byte-identical and preserved the separate display preference.

- [View menu](egui/dec06-usage-menu.jpg) · [Collapsed usage](egui/dec06-usage-collapsed.jpg) · [Empty details](egui/dec06-usage-expanded-empty.jpg)
- [Manual before Calculate](egui/dec06-usage-crlf-uncalculated.jpg) · [After Calculate](egui/dec06-usage-crlf-calculated.jpg) · [Extended with stale result](egui/dec06-usage-extended-stale.jpg)

### GPUI Document Usage behavior

Both modes ran `0EBC00EE720F61150BF6E3D263B6346ADAC6B8688488F243465F9CC28D787930` from matching disposable profiles and matched attached bounds. The GPUI disclosure expanded repeatedly after assigning distinct accessibility IDs. The CRLF source showed 638 bytes and 82 physical rows. The current counters appeared after Calculate, stayed expanded through Pop Out and Dock, and became unavailable after switching to Extended. Discard preserved the seed SHA-256 `D1BCDAA4CA15CEFFEE751E3286A66778BC03B0E033E08AA2B520F192253FF938` in both modes. A fresh stock launcher opened a copy of the GPUI-written settings and displayed the collapsed disclosure immediately. [Before Calculate](gpui/dec06-usage-functional-stale.jpg) · [Calculated](gpui/dec06-usage-functional-calculated.jpg) · [Pop Out](gpui/dec06-usage-functional-native.jpg) · [Dock](gpui/dec06-usage-functional-docked.jpg) · [Extended](gpui/dec06-usage-functional-extended.jpg) · [Stock settings readback](egui/dec06-usage-gpui-preference-readback.jpg)

The paired density build `EE3C3C3AB3000C5511AAD46ED292B647B7AD3E8AAD1C85FF53ECBCCEA4301753` used identical saved settings and 900 × 650 attached Pads in 1516 × 937 roots. The revised 20 px count rows and 18 px limit rows placed the Source heading at about y461, close to stock y457 and up from the initial GPUI y513. The GPUI disclosure heading remains about 11 px lower, and the separator and typography still differ. [Stock collapsed](egui/dec06-usage-density-collapsed.jpg) · [GPUI collapsed](gpui/dec06-usage-density-collapsed.jpg) · [Stock expanded](egui/dec06-usage-density-expanded.jpg) · [GPUI expanded](gpui/dec06-usage-density-expanded.jpg)

After resizing the GPUI Pad to 700 × 388, a wheel over the expanded details reached Source, Results and the footer. The stock resize grip stayed at its original bounds during this controller replay, so the compact resize evidence covers GPUI only. [Resized](gpui/dec06-usage-density-resized.jpg) · [Scrolled](gpui/dec06-usage-density-scrolled.jpg)

### Stock Output watches

On SHA-256 `D5EFB71C2CBC4FC014BCF2D9F08D7D4C1429EAF47BB12605B8C57CA1CF84B5DE`, View → Output watches opened an intrinsic-width panel above the Source divider in the 900 × 650 attached Pad. The empty panel measured about 156 × 66 pixels at (26, 130). With Fixed six places and percent formatting, pinning `theta`, `missing`, and `error` showed a formatted scalar with both Copy actions, a muted Missing state, and the red diagnostic from the last assignment. Invalid and duplicate names remained in the field and added no rows. Moving `missing` up and removing `error` changed the watch order while preserving the source and result rows. [View menu](egui/dec06-watches-menu.jpg) · [Empty panel](egui/dec06-watches-empty.jpg) · [Watch states](egui/dec06-watches-values.jpg) · [Reordered](egui/dec06-watches-reordered.jpg)

The source was `theta = 1 / 3`, `removed = 5`, `error = 7`, `error = 1 / 0` on separate lines. Appending `theta = 2 / 3` in Manual mode showed Outdated results, retained `33.333333%`, and disabled both Copy actions. Calculate updated the value to `66.666667%`. Save Copy persisted the five LF-delimited lines, Manual mode, and watch order `missing`, `theta` in the disposable document. [Outdated](egui/dec06-watches-stale.jpg) · [Calculated](egui/dec06-watches-recalculated.jpg) · [Saved](egui/dec06-watches-saved.jpg)

On `EE3C3C3AB3000C5511AAD46ED292B647B7AD3E8AAD1C85FF53ECBCCEA4301753`, reopening that document started with the panel hidden. Enabling it showed the saved order and both Manual watches marked Not calculated. The separate stock Pop Out capture was blank and exposed no relevant accessibility text during this replay, so watch draft retention across the stock native host remains open. [Reopened](egui/dec06-watches-reopened.jpg)

### Paired Output Watches

Both modes ran `EC513B6B01641AB6A2EE9848C93FC389AFA67358ABCBE6840A8E4692FDEC4F46` in identical 1516 × 937 roots with 900 × 650 attached Pads, the same fixed six-place settings and both Paste Sequences shortcuts disabled. Both showed the same scalar, missing binding and final failed reassignment. GPUI rejected an invalid name and a duplicate while retaining the entry. [GPUI View menu](gpui/dec06-watches-paired-menu.jpg) · [Stock empty](egui/dec06-watches-paired-empty.jpg) · [GPUI empty](gpui/dec06-watches-paired-empty.jpg) · [Stock rows](egui/dec06-watches-paired-values.jpg) · [GPUI rows](gpui/dec06-watches-paired-values.jpg)

Windows scratch paste confirmed `0.333333` and `33.333333%` for canonical and formatted Copy in both modes. After reordering and removal, Manual editing retained the old value and disabled both copy actions. Calculate refreshed the value to `66.666667%`. [Stock canonical](egui/dec06-watches-paired-copy-canonical.jpg) · [GPUI canonical](gpui/dec06-watches-paired-copy-canonical.jpg) · [Stock formatted](egui/dec06-watches-paired-copy-formatted.jpg) · [GPUI formatted](gpui/dec06-watches-paired-copy-formatted.jpg) · [Reordered](gpui/dec06-watches-paired-reordered.jpg) · [Stock stale](egui/dec06-watches-paired-stale.jpg) · [GPUI stale](gpui/dec06-watches-paired-stale.jpg) · [Stock calculated](egui/dec06-watches-paired-recalculated.jpg) · [GPUI calculated](gpui/dec06-watches-paired-recalculated.jpg)

GPUI Pop Out and Dock retained `unpinned` in Name, both watch rows and the current results. Both modes saved the same 63 source bytes, Manual/Standard options and canonical watch order `missing`, `theta`. Reopening in GPUI reset the panel visibility and Name, then re-enabling restored both saved rows marked Not calculated. [Pop Out](gpui/dec06-watches-paired-native.jpg) · [Dock](gpui/dec06-watches-paired-docked.jpg) · [Stock Save](egui/dec06-watches-paired-saved.jpg) · [GPUI Save](gpui/dec06-watches-paired-saved.jpg) · [Reopened](gpui/dec06-watches-paired-reopened.jpg)

Stock egui on that artifact also opened a copy of the GPUI-saved document. It displayed the same five lines and watch order, and Calculate restored `66.666667%` for `theta`. The copied envelope retained its SHA-256 `A22291F2997364E67F1FF38BA4328DD42C74F9B19603C29B584C172E5609218E`. [Stock readback](egui/dec06-watches-gpui-readback.jpg) · [Stock recalculation](egui/dec06-watches-gpui-readback-calculated.jpg)

The first candidate measured 156 × 66 for the empty stock panel and 160 × 66 for GPUI. Its populated GPUI panel was wider and its rows were closer together. The captures showed that GPUI inserted feedback above Watches and moved the rows, while stock placed it below. The first candidate also hid the panel during Save As, while stock showed it disabled.

The correction on `238543ECD026CBD0522CB54E3213724F46F34DB19F2FCE389632633C62950C98` placed copy feedback below the card, kept both copy targets fixed, and retained the disabled card above Save As and Open. Clicking a disabled remove button left the row order intact and the focused Save As field accepted the test text. Escape left both rows and the Name draft intact. The fixture envelope stayed byte-identical. Width and overall Pad toolbar offsets still differ. [Before Copy](gpui/dec06-watches-reconcile-before-copy.jpg) · [Formatted Copy](gpui/dec06-watches-reconcile-formatted.jpg) · [Save As focus](gpui/dec06-watches-reconcile-fence.jpg) · [After Escape](gpui/dec06-watches-reconcile-after-escape.jpg) · [Open](gpui/dec06-watches-reconcile-open.jpg)

### Stock Parameter hints

On `EE3C3C3AB3000C5511AAD46ED292B647B7AD3E8AAD1C85FF53ECBCCEA4301753`, the stock attached Pad showed a compact hint beneath the focused Source. With `extract(extract(239, 1, 5), 1, 2)` followed by `# extract(1,`, the caret in the inner call showed `extract(value, start, count) · start`, and just before the final closing parenthesis it showed `extract(value, start, count) · count`. Moving the caret into the comment cleared the hint. Editor options → Parameter hints cleared the active hint without changing the source or the result `3`. The disposable profile saved the disabled preference while preserving the separate Completions and Auto-close delimiters values. [Inner](egui/dec06-hints-inner.jpg) · [Enclosing](egui/dec06-hints-enclosing.jpg) · [Comment](egui/dec06-hints-comment.jpg) · [Menu](egui/dec06-hints-options.jpg) · [Disabled](egui/dec06-hints-off.jpg)

### Paired Parameter hints

On `238543ECD026CBD0522CB54E3213724F46F34DB19F2FCE389632633C62950C98`, both modes showed the same inner and outer hints and removed the hint on the comment line with caret movement alone. GPUI also cleared the hint when focus moved to Results. The compact hint appears below Source in both modes. Its vertical position follows the different editor heights. [Stock inner](egui/dec06-hints-paired-inner.jpg) · [GPUI inner](gpui/dec06-hints-paired-inner.jpg) · [Stock outer](egui/dec06-hints-paired-enclosing.jpg) · [GPUI outer](gpui/dec06-hints-paired-enclosing.jpg) · [Stock comment](egui/dec06-hints-paired-comment.jpg) · [GPUI comment](gpui/dec06-hints-paired-comment.jpg) · [GPUI focus away](gpui/dec06-hints-paired-focus-away.jpg)

GPUI showed the hint after source focus and caret movement in both the popped-out and docked Pad. Disabling the option removed the hint while leaving the source and result unchanged. After a fresh launch, the same saved document opened with the hint off. Re-enabling it restored the same hint and left the saved SHA-256 `9DB6EF3964538944358988CA94E01863D0624772DE752A29625D3D4AA7AAC0A3` unchanged. Stock read a separate copy of the GPUI-written disabled settings and document. [GPUI option](gpui/dec06-hints-paired-options.jpg) · [Stock off](egui/dec06-hints-paired-off.jpg) · [GPUI off](gpui/dec06-hints-paired-off.jpg) · [Pop Out](gpui/dec06-hints-paired-native.jpg) · [Dock](gpui/dec06-hints-paired-docked.jpg) · [Restart off](gpui/dec06-hints-paired-restart-off.jpg) · [Restart option](gpui/dec06-hints-paired-restart-menu.jpg) · [Re-enabled](gpui/dec06-hints-paired-restart-on.jpg) · [Stock readback](egui/dec06-hints-gpui-readback-off.jpg)

The longer `long_hint(first_parameter_name, second_parameter_name, third_parameter_name)` signature wrapped under stock Source. On the first GPUI candidate at compact width it painted across the Source boundary. [Stock wrapped](egui/dec06-hints-stock-long.jpg) · [GPUI before correction](gpui/dec06-hints-paired-compact-long.jpg)

On the paired wrapping build `E4E0C4776CA2DB3A3192EC4A9E0A751E06CC62023126B02DED0E76C452079E11`, the authored signature wrapped under Source in both 900 × 650 Pads. At 433 × 453, GPUI kept all four hint lines within Source and kept its footer reachable. Stock compact resize remains open. [Stock full width](egui/dec06-hints-wrap-full.jpg) · [GPUI full width](gpui/dec06-hints-wrap-full.jpg) · [GPUI compact](gpui/dec06-hints-wrap-compact.jpg)

### Stock Completions

The stock attached Pad on `EC513B6B01641AB6A2EE9848C93FC389AFA67358ABCBE6840A8E4692FDEC4F46` placed the candidate list immediately below Source. Typing `sqr` selected `sqrt`. Tab inserted `sqrt()` with the caret between the parentheses, and typing `9` evaluated to 3, displayed as `300.000000%` by the fixture. Two Undo presses reversed the digit and the completion, leaving `sqr`. With the caret after `sq` in `squareroot(9)`, Tab replaced the token with `sqrt` and retained the existing `(9)`. [Candidate](egui/dec06-completions-candidates.jpg) · [Accepted](egui/dec06-completions-accepted.jpg) · [Evaluation](egui/dec06-completions-result.jpg) · [Undo](egui/dec06-completions-undo.jpg) · [Suffix replacement](egui/dec06-completions-suffix-accepted.jpg)

Typing `ma` showed `map` and `map_range`. Down selected `map_range` and Escape dismissed the list while leaving the draft and Pad open. `# sqr` showed no list. Disabling Completions made Enter after `sqr` insert a second line. The disposable settings retained `completion: false`, Parameter hints on and Auto-close delimiters off. [Down](egui/dec06-completions-down.jpg) · [Escape](egui/dec06-completions-list-escape.jpg) · [Comment](egui/dec06-completions-comment.jpg) · [Disabled](egui/dec06-completions-off.jpg)

A supplemental egui replay on `E4E0C4776CA2DB3A3192EC4A9E0A751E06CC62023126B02DED0E76C452079E11` confirmed that Enter accepts `sqrt` with the caret inside the parentheses, and typing `9` renders `300.000000%`. Clicking the visible row with the Windows controller twice dismissed the list and blurred Source with `sqr` unchanged. Keep the discrepancy open for the paired pointer replay. [Enter result](egui/dec10-completions-enter-result.jpg) · [Pointer result](egui/dec10-completions-pointer-focus.jpg)

### Stock Auto-close delimiters

On stable launcher SHA-256 `E4E0C4776CA2DB3A3192EC4A9E0A751E06CC62023126B02DED0E76C452079E11`, the attached egui Pad used a 1516 × 937 launcher and a separate copy of the Completions fixture. Editor options opened with Auto-close delimiters off and Completions and Parameter hints on. After enabling Auto-close delimiters, selecting `9` and pressing Shift+9 wrapped the selection. Shift+0 moved across the existing closer, leaving `(9)`. One Ctrl+Z restored `9`. Inserting a literal `(` through the controller's text insertion path produced a single opener. The disposable settings saved Auto-close delimiters on and retained both sibling preferences. [Default](egui/dec10-autoclose-default.jpg) · [Skip](egui/dec10-autoclose-numeric-skip.jpg) · [Undo](egui/dec10-autoclose-numeric-undo.jpg) · [Literal insertion](egui/dec10-autoclose-literal-paste.jpg)

Additional stock cases on `EC750DF7215FBC82ECCDA20B8C0E296F0F019EB98C61CA4F70C6C98F116845EE` separated actual printable keys from text insertion. With Auto-close disabled, Shift+9 inserted a single opener. With it enabled, the `[` key inserted `[]` and the `]` key stepped over the closer. When a `sqrt` candidate was visible for `sqr`, Shift+9 inserted only `(` and left `sqr(`. [Disabled key](egui/dec10-auto-off-typed.jpg) · [Brackets](egui/dec10-auto-bracket.jpg) · [Bracket skip](egui/dec10-auto-bracket-skip.jpg) · [Visible completion](egui/dec10-auto-completion-arbitration.jpg)

### Paired Completions functional replay

Both modes used the stable launcher `FD4477301456AC850AF2E2AAF2C23510252740FC08B7E9A038CFD1DB3948D7EA` with the same display and dark settings, a 1516 × 937 launcher, and 900 × 650 attached Pad. The disposable baseline settings hash was `4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED`. Tab and then 9 turned `sqr` into `sqrt(9)` with result `300.000000%` in both modes. GPUI Undo restored `sqrt()` and then `sqr`. It also preserved existing arguments when completing `squareroot(9)`, and Enter after `sq` in an existing `sqrt(9)` moved the caret to the end of the name with no source change. [egui result](egui/dec10-completion-paired-result.jpg) · [GPUI result](gpui/dec10-completion-result.jpg) · [Undo](gpui/dec10-completion-undo-settled.jpg) · [Suffix](gpui/dec10-completion-suffix.jpg) · [Caret-only](gpui/dec10-completion-identical.jpg)

Down selected `map_range` in both modes. In GPUI, Escape dismissed the list and left `ma` and the Pad open, comments suppressed suggestions, and a candidate click kept Source focused for the subsequent 9. With Completions disabled, Enter inserted a newline. Stock read back the GPUI-written preference and kept Parameter hints on and Auto-close delimiters off. Re-enabling Completions in egui then restarting GPUI restored suggestions. Tab accepted the retained draft in the popped-out native window, and Dock preserved Source and the result. [Escape](gpui/dec10-completion-escape.jpg) · [Pointer](gpui/dec10-completion-pointer.jpg) · [Disabled](gpui/dec10-completion-off.jpg) · [Stock readback](egui/dec10-completion-stock-readback.jpg) · [Native](gpui/dec10-completion-pop-result.jpg) · [Docked](gpui/dec10-completion-docked.jpg)

The `sqrt` control in this GPUI candidate was full width with a gray selection. Stock used a compact, left-aligned blue control, with unselected entries drawn flat. The completion list correction is open. Source geometry, divider, result-row treatment and toolbar placement remain part of the consolidated Pad reconciliation. [egui single](egui/dec10-completion-paired-candidate.jpg) · [GPUI single](gpui/dec10-completion-candidate.jpg) · [egui Down](egui/dec10-completion-paired-down.jpg) · [GPUI Down](gpui/dec10-completion-down.jpg)

### Corrected completion controls

The locked launcher `EC750DF7215FBC82ECCDA20B8C0E296F0F019EB98C61CA4F70C6C98F116845EE` used fresh matched profiles and the same attached dimensions as the functional pair. The selected `sqrt` control measured about 40 × 27 px in GPUI and 41 × 27 px in egui, with left alignment, blue fill and flat unselected rows. Down selected `map_range` in both. A second Down selected `max`. GPUI scrolled the short list to show it; egui accepted that same entry on Enter while it was still below the viewport. GPUI also retained Source focus after clicking the compact candidate and accepted the following 9. The surrounding Source height, divider and toolbar differences remain open for the consolidated Pad reconciliation. [egui single](egui/dec10-compact-sqr.jpg) · [GPUI single](gpui/dec10-compact-sqr.jpg) · [egui Down](egui/dec10-compact-down.jpg) · [GPUI Down](gpui/dec10-compact-down.jpg) · [egui third selection](egui/dec10-compact-reveal.jpg) · [egui third acceptance](egui/dec10-compact-third-accept.jpg) · [GPUI reveal](gpui/dec10-compact-reveal.jpg) · [GPUI pointer](gpui/dec10-compact-pointer.jpg)

### Stock Editable inputs

The attached egui Pad on `EC750DF7215FBC82ECCDA20B8C0E296F0F019EB98C61CA4F70C6C98F116845EE` used a 1516 × 937 launcher, a 900 × 650 Pad and the same disposable dark settings and percent display as the completion replays. Config → View → Editable inputs opened the compact panel before the Source/Results divider. For `x = 2 # keep` and `y = x * 3`, Choose inputs offered only `x · line 1`. Drafting 4 left Source at 2 and results at 2/6. Apply replaced the literal while preserving `# keep` and recalculated 4/12. One Ctrl+Z from Source restored 2/6 and reset the projected value to 2. [Menu](egui/dec10-inputs-menu.jpg) · [Empty](egui/dec10-inputs-empty.jpg) · [Chooser](egui/dec10-inputs-choose.jpg) · [Draft](egui/dec10-inputs-draft.jpg) · [Apply](egui/dec10-inputs-applied.jpg) · [Undo](egui/dec10-inputs-undo.jpg)

Configure opened an inline settings form below the selected row. Saving label `Amount`, suffix `units`, bounds 0–10, step 1, and Step buttons changed the input presentation. The plus button drafted 3 and left the source and results intact. Reset restored the draft to 2. [Configure](egui/dec10-inputs-config.jpg) · [Step draft](egui/dec10-inputs-step-draft.jpg) · [Reset](egui/dec10-inputs-reset.jpg)

A stock slider configured for steps of 1 over 0–10 drafted 7 while Source stayed at 2. Apply produced `x = 7 # keep` and results 7/21. Save Copy produced the disposable format-v4 document `Editable Inputs Slider Reference`, SHA-256 `81BCA56D701C554C541ED8F12D34BA132EC76F9B9D172B7BF9F5F497232D4CC3`, with stable line IDs 1 and 2 and input 1 storing `Amount`, `units`, the bounds and slider control. [Slider draft](egui/dec10-inputs-slider-draft.jpg) · [Saved slider](egui/dec10-inputs-slider-saved.jpg)

After restarting stock egui on `F6944D5271010105123E842071EA23B04317B278BB23673443A08B98993088F7`, opening the same saved document restored 7/21 and kept Editable inputs hidden. Opening View → Editable inputs restored the selected Amount slider with 7 units. Document → New hid the panel again. The saved file hash remained unchanged. [Reopened](egui/dec10-inputs-slider-reopened.jpg) · [Revealed](egui/dec10-inputs-slider-revealed.jpg) · [New](egui/dec10-inputs-after-new.jpg)

In the same saved fixture, renaming `x` to `z` in Source marked Amount unavailable and removed its controls except Remove. Undo restored `x` and its line number while keeping the input unavailable. Selecting `x` again through Choose inputs restored a default field at value 7. The old Amount label, units and slider configuration did not carry over. The disposable saved file was never rewritten. [Unavailable](egui/dec10-inputs-unavailable.jpg) · [Undo](egui/dec10-inputs-unavailable-undo.jpg) · [Reselected](egui/dec10-inputs-reselected.jpg)

### Stock wide and stacked Source and Results

Stock launcher `EC750DF7215FBC82ECCDA20B8C0E296F0F019EB98C61CA4F70C6C98F116845EE` showed `sqrt(9)` at the default 900 × 650 attached geometry in the 1516 × 937 dark fixture. Dragging the vertical divider right saved the wide Source ratio near 0.59. Resizing the same Pad to approximately 593 × 493 stacked Source above Results, with a horizontal divider and the same draft and result. The stacked ratio was still 0.48 after the attempted horizontal drag, so stacked ratio changes remain open for further replay. [Default](egui/dec10-pad-geometry-default.jpg) · [Wide divider](egui/dec10-pad-geometry-wide-drag.jpg) · [Stacked](egui/dec10-pad-geometry-stacked.jpg)

On stock `F6944D5271010105123E842071EA23B04317B278BB23673443A08B98993088F7`, a 40 px downward drag moved the stacked divider from y328 to y368 in the compact attached Pad. The disposable settings saved `stacked_source_ratio = 0.58752686` and retained `wide_source_ratio = 0.5`. Source and results stayed intact. [Before](egui/dec10-pad-geometry-stacked-before-control.jpg) · [After](egui/dec10-pad-geometry-stacked-after-control.jpg)

The same stock replay carried a current value draft of 5 through Dock and a second Pop Out. Dock placed keyboard focus in Source. The native Pad kept the draft separate from 2/6 until Apply, which preserved the comment and recalculated 5/15. In this session the launcher covered the native egui viewport in controller captures. Minimizing the disposable launcher exposed the actual native viewport, and activating the launcher restored its attached Pad after Dock. [Docked](egui/dec10-inputs-stock-docked-draft.jpg) · [Popped out](egui/dec10-inputs-stock-pop-out-current-replay.jpg) · [Applied](egui/dec10-inputs-stock-pop-out-current-applied.jpg)

### Paired Editable inputs findings

Both modes ran the stable launcher at `F8414E12EA4C18ECF31A307C72F32EE8CC335EEB85AA27CED3A16AE7D5173C89` with the same 1516 × 937 launcher and 900 × 650 attached Pad, display, dark settings and stock-created document. The settings started with SHA-256 `4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED` and the saved fixture with `81BCA56D701C554C541ED8F12D34BA132EC76F9B9D172B7BF9F5F497232D4CC3`. Both choosers offered only `x · line 1`. Stock selected the row by click. In GPUI, click and Down/Enter dismissed the chooser without selecting. A separate GPUI Configure click on the reopened fixture terminated the launcher. Redirected stderr on a clean replay confirmed a duplicate accessibility node ID in GPUI's Label rendering. [Stock chooser](egui/dec10-inputs-egui-paired-chooser.jpg) · [Stock selection](egui/dec10-inputs-egui-paired-selected.jpg) · [GPUI chooser](gpui/dec10-inputs-gpui-paired-chooser.jpg) · [Stock Configure](egui/dec10-inputs-egui-paired-stock-configure.jpg)

Reopening the stock document in either frontend kept the panel hidden and restored 7/21. The revealed Amount slider retained its units, range and step. A 29 px slider drag drafted 4 in both modes, and Right immediately afterward left the draft at 4. GPUI `+` drafted 5, Apply preserved `# keep` and recalculated 5/15, and one Source Ctrl+Z restored 7/21. The stock slider had a dark 100 × 8 track and pale outline around its 16 × 22 thumb. GPUI used a bright track and narrow black thumb. The stock card started 4 px farther left and 12 px higher, with a source pane roughly 69 px taller in this state. [Stock revealed](egui/dec10-inputs-egui-paired-stock-revealed.jpg) · [GPUI revealed](gpui/dec10-inputs-gpui-paired-stock-revealed.jpg) · [Stock drag](egui/dec10-inputs-egui-paired-slider-draft.jpg) · [GPUI drag](gpui/dec10-inputs-gpui-paired-slider-draft.jpg) · [Apply](gpui/dec10-inputs-gpui-paired-stock-applied.jpg) · [Undo](gpui/dec10-inputs-gpui-paired-stock-undone.jpg)

GPUI retained the Value field and caret across Pop Out and Dock through the toolbar. Typing 5 in the native field required no fresh click. After saving an isolated copy, an independent source edit made draft 6 stale. Apply left Source unchanged and Reset restored value 5. Renaming x and undoing the edit restored the original source while the old input stayed unavailable. The GPUI-saved copy retained format version 4, Source `x = 5 # keep` and `y = x * 3`, line IDs 1 and 2, the Amount slider and its scalar anchor. Stock opened the copy with the card hidden, then revealed the same slider at 5 units and the same 5/15 results. The copy SHA-256 remained `F6722A7D52ABEAD432258A9C80CD2E833255F354C2EDF82F7BCBCC216F3BC126`. [Docked value](gpui/dec10-inputs-gpui-paired-field-docked.jpg) · [Stale Apply](gpui/dec10-inputs-gpui-paired-stale-apply.jpg) · [Unavailable after Undo](gpui/dec10-inputs-gpui-paired-undo-unavailable.jpg) · [GPUI saved](gpui/dec10-inputs-gpui-paired-copy-saved.jpg) · [Stock readback](egui/dec10-inputs-egui-gpui-copy-revealed.jpg)

### Corrected Editable inputs replay

On `05A34468DC8597B93403897CB955F20B6789B9A4F65799E7EE84EEE2026EF064`, pointer selection created the value row. Down/Enter reselected the sticky unavailable binding after Undo and restored a default value field. Configure opened with Windows accessibility active and all six fields separately exposed. A half-edited Description accepted more text after Pop Out with no new field click, and retained the text and caret after Dock. Saving an Amount slider and applying 7 preserved the source comment and yielded 7/21. An independent source edit disabled Save settings and kept the committed label when clicked. [Pointer selection](gpui/dec10-inputs-gpui-corrected-selected.jpg) · [Keyboard reselection](gpui/dec10-inputs-gpui-corrected-keyboard-reselect.jpg) · [Docked Configure](gpui/dec10-inputs-gpui-corrected-config-docked.jpg) · [Applied](gpui/dec10-inputs-gpui-corrected-slider-applied.jpg) · [Stale settings](gpui/dec10-inputs-gpui-corrected-stale-config.jpg)

In the 1516 × 937 launcher and 900 × 650 Pad, both frontends reopened the same saved fixture at 7 units. The GPUI slider now has the stock dark track and outlined thumb. Remaining visual differences include the card origin, control spacing, the width of the expanded card, the wrapped Suffix label, Source height and the pane separator. Carry these into the consolidated Pad layout along with stock typing limits. Toolbar-driven GPUI rehost retains field focus. Stock Config → Dock focused Source. Compare again through the matched menu routes. [Stock slider](egui/dec10-inputs-egui-corrected-stock-slider.jpg) · [GPUI slider](gpui/dec10-inputs-gpui-corrected-stock-slider.jpg) · [Stock Configure](egui/dec10-inputs-egui-corrected-stock-configure.jpg) · [GPUI Configure](gpui/dec10-inputs-gpui-corrected-stock-configure.jpg)

### Result and Source context menus before consolidated layout

On the same `05A34468DC8597B93403897CB955F20B6789B9A4F65799E7EE84EEE2026EF064` launcher with fresh identical settings, both modes opened the result row's four actions by right-click and Go to source focused the first source line. Stock enabled Select for comparison. GPUI displayed it disabled. Right-clicking the first assignment in Source opened Rename Variable in stock and the native text editing menu in GPUI. Result comparison and variable rename remain open functional parity. The GPUI result menu was about 160 × 120 px at the pointer, while the stock menu was about 154 × 138 px. [Stock result](egui/dec10-pad-egui-result-menu-baseline.jpg) · [GPUI result](gpui/dec10-pad-gpui-result-menu-baseline.jpg) · [Stock Source](egui/dec10-pad-egui-source-menu-baseline.jpg) · [GPUI Source](gpui/dec10-pad-gpui-source-menu-popup.jpg)

### Consolidated Pad initial layout replay

Both modes ran `71FC418C9B698DDDD174237CC13AB27988E831949E72521827E94A84501A18E1` with byte-identical dark settings and source in a 1516 × 937 launcher. At 900 × 650, dragging the wide divider 80 px right saved 0.5915332 in stock and 0.5917431 in GPUI. At approximately 598 × 494 with the same source and results, a stacked divider drag of 40 px saved 0.58752686 in stock and 0.5844386 in GPUI. Each mode retained the wide ratio while saving the stacked one. The GPUI separator and headings remained about 13–14 px above stock and the idle grip painted a line within its 8 px hit area. [Stock wide](egui/dec10-pad-layout-egui-wide.jpg) · [GPUI wide](gpui/dec10-pad-layout-gpui-wide.jpg) · [Stock stacked](egui/dec10-pad-layout-egui-stacked-drag.jpg) · [GPUI stacked](gpui/dec10-pad-layout-gpui-stacked-drag.jpg)

Config → Copy all copied the same source and result groups in both modes. Pasting the groups back made 13 source lines. Stock scrolled Source to the caret and Results to the active row. GPUI painted Source into Results below the stacked split and kept Results at the top. Undo restored the original source. The corrective work targets the editor viewport, scrolling and measured pane offsets. [Stock long Source](egui/dec10-pad-layout-egui-stacked-long.jpg) · [GPUI overflow](gpui/dec10-pad-layout-gpui-stacked-long-overflow.jpg)

The GPUI Configure card expanded to the available width. Saving remained reachable by scrolling at approximately 598 × 418. Windows accessibility confirmed a pasted 258-scalar Label kept the first 257, including the final CJK character and emoji, and a multiline Description became `a b c`. Native Config → Pop Out and Dock preserved Source and the evaluated results. Windows system-menu sizing brought GPUI to 1081 × 788 for comparison with the 1082 × 792 stock native viewport. These native frame sizes differ by 1 px in width and 4 px in height. [Wide Configure](gpui/dec10-pad-layout-gpui-configure-wide.jpg) · [Compact form scrolled](gpui/dec10-pad-layout-gpui-configure-compact-scrolled.jpg) · [Stock native](egui/dec10-pad-layout-egui-native-default.jpg) · [GPUI native](gpui/dec10-pad-layout-gpui-native-resized.jpg) · [GPUI docked](gpui/dec10-pad-layout-gpui-docked.jpg)

In Manual mode, editing 2 to 4 preserved the displayed 2/6 and showed Outdated results. The toolbar Calculate action restored current 4/12 in both frontends. The Calculate control was about 14 px farther right in GPUI before toolbar spacing reconciliation. [Stock Manual](egui/dec10-pad-layout-egui-manual-outdated.jpg) · [GPUI Manual](gpui/dec10-pad-layout-gpui-manual-outdated.jpg)

### Corrected Pad clipping and splitter replay

Both frontends ran `4CB7A1818509AC9A1ED7110BD4853073EBF892B6B53867421339258DD25E4AEF` with fresh identical settings. At the same attached width and height, the corrected GPUI separator and pane headings were within about 1–4 px of stock. The splitter painted the stock-width solid bar and the empty Source displayed the same two-line placeholder. Source text still started about 10 px lower and looked smaller. [Stock empty](egui/dec10-pad-layout-egui-corrected-empty.jpg) · [GPUI empty](gpui/dec10-pad-layout-gpui-corrected-empty.jpg) · [Stock wide](egui/dec10-pad-layout-egui-corrected-wide.jpg) · [GPUI wide](gpui/dec10-pad-layout-gpui-corrected-wide.jpg)

The same 13-line paste stayed inside the GPUI Source frame, and Results revealed the active r13. Ctrl+Home and Ctrl+End moved both panes between their first and last rows, and wheel scrolling Source left Results in place. Native Pop Out and Dock retained the document with Source clipped. In the stock workflow Source immediately scrolled to the new caret after paste. GPUI still required Ctrl+End to reveal that caret. [Stock paste](egui/dec10-pad-layout-egui-corrected-stacked-long.jpg) · [GPUI paste](gpui/dec10-pad-layout-gpui-corrected-stacked-long.jpg) · [GPUI Ctrl+End](gpui/dec10-pad-layout-gpui-corrected-source-end.jpg) · [GPUI Ctrl+Home](gpui/dec10-pad-layout-gpui-corrected-source-home.jpg)

### Paired Auto-close delimiters

The Windows pair used stable launcher `F6944D5271010105123E842071EA23B04317B278BB23673443A08B98993088F7`, the same 1516 × 937 launcher and 900 × 650 attached Pad, and dark disposable baseline settings `4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED`. Both modes placed Auto-close after Completions and Parameter hints. With the option off, Shift+9 inserted one opener. With it on, Shift+9 wrapped selected `9`, Shift+0 skipped the existing closer and one Ctrl+Z restored `9`. [egui menu](egui/dec10-auto-paired-menu.jpg) · [GPUI menu](gpui/dec10-auto-menu-off.jpg) · [egui off](egui/dec10-auto-paired-off.jpg) · [GPUI off](gpui/dec10-auto-off-typed.jpg) · [egui skip](egui/dec10-auto-paired-skip.jpg) · [GPUI skip](gpui/dec10-auto-skip.jpg) · [egui Undo](egui/dec10-auto-paired-undo.jpg) · [GPUI Undo](gpui/dec10-auto-undo.jpg)

Both modes paired brackets and skipped the existing closer, inserted a pasted opener literally, and produced `sqr(` when a completion was visible. GPUI also wrapped and then restored the complete Unicode selection `雪`. Native GPUI Pop Out wrapped `9` as `[9]`. Dock restored the attached editor, and skipping the closer followed by one Undo restored `9`. Stock read back the GPUI-enabled preference while retaining both sibling check marks. GPUI then restarted with the stock-disabled preference and typed a single `[`. Actual IME composition and alternate keyboard layouts remain open on the US English test desktop. [egui brackets](egui/dec10-auto-paired-bracket.jpg) · [GPUI brackets](gpui/dec10-auto-bracket-skip.jpg) · [egui paste](egui/dec10-auto-paired-paste.jpg) · [GPUI paste](gpui/dec10-auto-paste.jpg) · [egui completion](egui/dec10-auto-paired-arbitration.jpg) · [GPUI completion](gpui/dec10-auto-completion-arbitration.jpg) · [Unicode wrap](gpui/dec10-auto-unicode-wrap.jpg) · [Unicode Undo](gpui/dec10-auto-unicode-undo.jpg) · [Pop Out](gpui/dec10-auto-pop-wrap.jpg) · [Dock Undo](gpui/dec10-auto-docked-undo.jpg) · [egui readback](egui/dec10-auto-gpui-readback.jpg) · [GPUI readback](gpui/dec10-auto-stock-readback-off.jpg)

## Stock Rename Variable

The stable Windows launcher `4CB7A1818509AC9A1ED7110BD4853073EBF892B6B53867421339258DD25E4AEF` ran in an isolated profile with a 598 × 494 attached Pad. Source contained `x = 2 # keep`, `y = x * 3`, and `x + y` on separate lines. A left click placed the caret on row 1. A right click on the `y` binding on row 2 opened the one-item Rename Variable menu at the pointer. Its inline panel targeted `y` in document scope, including loop bindings. The panel dimmed the main controls and initially disabled Apply. Previewing `total` enabled Apply and showed two occurrences on two physical lines. Applying changed both locations, kept the comment, and left the numerical results intact.

- [Right-click on the row 2 binding](egui/dec10-pad-egui-rename-clicked-binding.jpg)
- [Inline panel before preview](egui/dec10-pad-egui-rename-panel.jpg)
- [Two-row preview](egui/dec10-pad-egui-rename-preview.jpg)
- [Source and results after Apply](egui/dec10-pad-egui-rename-applied.jpg)

The GPUI replay, F2, Cancel and Undo remain open for the Rename Variable checkpoint.

## Matched immediate paste and Undo replay

Both profiles started from identical settings (SHA-256 `4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED`) with Paste Sequences shortcuts disabled. Windows launched the same stable executable (SHA-256 `49A2A60589F3AE5C4F2341CACD42785F78DC2ADD4D9B2386DBEE830D50800AE4`) in each mode. The dark attached Pad measured 900 × 650 before resizing and 598 × 494 afterward. At the default stacked split, both modes started with `x = 2 # keep` and `y = x * 3`. Config Menu → Copy all gave the same 13-line Source after appending a newline and pasting.

Immediately after Ctrl+V, both modes revealed the final Source line and selected the visible r13 diagnostic without additional input. Ctrl+Home revealed the first line and r1. Ctrl+End and one Ctrl+Z removed the pasted block and restored the two evaluated rows in both modes. During the stock immediate Undo capture, Source briefly showed an empty viewport at the prior scroll position. GPUI immediately showed the original two lines and the blank third line. The matched compact paste captures still show GPUI Results about 10 pixels higher, tighter Source line spacing, and different gutter/frame and scrollbar treatment. The earlier corrected replay covers wheel and rehosting.

| State | egui | GPUI |
| --- | --- | --- |
| Wide, empty | [Capture](egui/dec10-pad-final-egui-wide-empty.jpg) | [Capture](gpui/dec10-pad-final-gpui-wide-empty.jpg) |
| Immediately after paste | [Capture](egui/dec10-pad-final-egui-paste.jpg) | [Capture](gpui/dec10-pad-final-gpui-paste.jpg) |
| Ctrl+Home | [Capture](egui/dec10-pad-final-egui-home.jpg) | [Capture](gpui/dec10-pad-final-gpui-home.jpg) |
| Immediately after one Undo | [Capture](egui/dec10-pad-final-egui-undo.jpg) | [Capture](gpui/dec10-pad-final-gpui-undo.jpg) |

## Stock keyboard rename and dirty Close references

With the same three-line Source, F2 from the `x` binding opened Rename Variable for `x`. Escape returned to Source. Shift+F10 from the same spot opened the stock one-item menu anchored at the Source frame. Applying a rename and pressing Ctrl+Z once restored the three original lines. Stock dirty Close shows a bordered inline card with Save, Discard and Keep Editing, and dims Source and Results. Keep Editing dismisses the card and retains Source. The GPUI layout candidate used a single row with a generic question and Cancel. The corrective batch keeps the existing checked document transition.

- [Stock F2](egui/dec10-pad-egui-rename-f2.jpg)
- [Stock Shift+F10](egui/dec10-pad-egui-rename-key-menu.jpg)
- [Stock rename Undo](egui/dec10-pad-egui-rename-undo.jpg)
- [Stock dirty Close](egui/dec10-pad-final-egui-dirty-wide.jpg)
- [Stock Keep Editing](egui/dec10-pad-final-egui-keep-editing.jpg)
- [GPUI dirty Close baseline at compact size](gpui/dec10-pad-final-gpui-dirty.jpg)

## Stock Remember last source

The stable launcher `49A2A60589F3AE5C4F2341CACD42785F78DC2ADD4D9B2386DBEE830D50800AE4` opened a 900 × 650 attached Pad in a disposable egui profile. The Config Menu placed the default-off checkbox between Editor options and Copy all. After enabling it and entering `x = 7 # remember` and `x * 3` on separate lines, title Close returned directly to Search. The profile contained `calculation_pad/last_source.json` (SHA-256 `5CDD2E6A9A154DBFFE58CA309A874ABB1A0DB78C8D1CD08EC5BCA12F73F366FC`) with exact Source and automatic/standard options. After a launcher restart, explicit Open restored the unnamed dirty draft and calculated both rows. Turning the checkbox off retained the open draft and cleared the recovery file. The next Close showed the dirty decision. Discard followed by Open showed a blank Pad, and the recovery file remained absent.

- [Default checkbox](egui/dec10-pad-egui-recovery-default.jpg)
- [Direct Close after editing](egui/dec10-pad-egui-recovery-closed.jpg)
- [Recovered Source after restart](egui/dec10-pad-egui-recovery-restart.jpg)
- [Enabled checkbox after restart](egui/dec10-pad-egui-recovery-enabled.jpg)
- [Source retained after disable](egui/dec10-pad-egui-recovery-disable-keeps-source.jpg)
- [Blank Pad after Discard and Open](egui/dec10-pad-egui-recovery-disabled-reopen.jpg)

A separate stock profile with Remember last source enabled and the exact malformed bytes `not-json` opened a blank Pad and showed a red inline recovery error between the toolbar and Source. [Malformed recovery capture](egui/dec10-pad-egui-recovery-malformed.jpg)

## Stock Source folding

The stable Windows egui launcher `49A2A60589F3AE5C4F2341CACD42785F78DC2ADD4D9B2386DBEE830D50800AE4` opened Source with four physical lines. An explicit region on lines 1–3 enclosed `x = 2`; `y = x * 3` was on line 4. Config Menu → Editor options initially showed **Fold line 1: # region Demo** unchecked. After checking it, Source showed physical lines 1 and 4 with no placeholder line. Results still showed r2 and r4. Ctrl+G to line 2 expanded the fold, revealed all four Source lines, and selected r2. GPUI implementation and paired replay remain open.

- [Editor options and unchecked fold](egui/dec10-pad-egui-fold-menu.jpg)
- [Collapsed region and physical numbering](egui/dec10-pad-egui-fold-collapsed.jpg)
- [Go to line 2 expands the region](egui/dec10-pad-egui-fold-reveal.jpg)

## Matched Rename and dirty Close replay

Windows used the same stable launcher, SHA-256 `A396EFA110A770FEE513A8EF1E6952D12F5F932ED82E15083F6DE47116761D3C`, with byte-identical starting settings (`4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED`) and the same dark desktop. Both attached Pads measured 900 × 650 for Rename and 598 × 494 for the stacked layout and dirty Close. Source contained `x = 2 # keep`, `y = x * 3`, and `x + y`.

Right-click on `y` offered Rename Variable in both modes and targeted the clicked binding while the prior caret was on `x`. The preview showed two affected physical lines. Apply updated the binding and use, preserved the comment and results, and one Source Undo restored the full original text. GPUI disabled Apply after changing the previewed name and reported invalid input. F2 chose the active caret binding, Escape closed the panel, and Shift+F10 opened the one-item context menu. GPUI also opened the same Rename panel in a native Pad and Dock returned the document to the attached Pad. The native F2 capture documents functionality at that host's existing geometry.

In the 598 × 494 pair, the corrected Results header and first row aligned within about 1 pixel, the line pitch matched at about 20 pixels, and the Source frame moved inside the numbered gutter. The dirty Close card used stock action names and dimmed both panes. Keep Editing retained the draft, untitled Save opened Save As, Escape returned to the same decision, and Discard closed. The GPUI card was about 45 pixels wider. Two behavioral differences remain open: GPUI right-click moved the active Source row behind the Rename panel, and Apply briefly offered completions from the inserted name. Stock retained the earlier active row and did not show those completions.

| State | egui | GPUI |
| --- | --- | --- |
| Wide empty | [Capture](egui/dec10-pad-rename-final-egui-wide-empty.jpg) | [Capture](gpui/dec10-pad-rename-final-gpui-wide-empty.jpg) |
| Compact stacked | [Capture](egui/dec10-pad-rename-final-egui-stacked.jpg) | [Capture](gpui/dec10-pad-rename-final-gpui-stacked.jpg) |
| Right-click menu | [Capture](egui/dec10-pad-rename-final-egui-menu.jpg) | [Native menu surface](gpui/dec10-pad-rename-final-gpui-menu-popup.jpg) |
| Preview | [Capture](egui/dec10-pad-rename-final-egui-preview.jpg) | [Capture](gpui/dec10-pad-rename-final-gpui-preview.jpg) |
| One Undo | [Capture](egui/dec10-pad-rename-final-egui-undo.jpg) | [Capture](gpui/dec10-pad-rename-final-gpui-undo.jpg) |
| Dirty Close | [Capture](egui/dec10-pad-rename-final-egui-dirty.jpg) | [Capture](gpui/dec10-pad-rename-final-gpui-dirty.jpg) |
| Keep Editing | [Capture](egui/dec10-pad-rename-final-egui-keep.jpg) | [Capture](gpui/dec10-pad-rename-final-gpui-keep.jpg) |

Additional GPUI captures show [invalid-name feedback](gpui/dec10-pad-rename-final-gpui-invalid.jpg), [post-Apply completions](gpui/dec10-pad-rename-final-gpui-applied.jpg), [attached F2](gpui/dec10-pad-rename-final-gpui-f2.jpg), [native F2](gpui/dec10-pad-rename-final-gpui-native-f2.jpg), [the docked document](gpui/dec10-pad-rename-final-gpui-docked.jpg), and [Save As from dirty Close](gpui/dec10-pad-rename-final-gpui-dirty-save-as.jpg).

## Paired recovery and Rename corrections

Windows used the stable launcher `CDCDFE367DA82BEE4CCFF284F4AF776A3F3A10F83E56B2755B42501584F99ED5` and byte-identical starting settings (`4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED`) for the attached 900 × 650 dark Pad. In both modes, enabling Remember last source, entering `x = 7 # remember` and `x * 3`, and title-closing returned directly to Search. The two canonical version 2 snapshots held identical Source and evaluation options, with each profile retaining its own document identity. Explicit Open recovered the unnamed dirty text. With an open remembered GPUI draft, launcher Quit flushed the newly added `x + 1`. Stock reopened and evaluated that record, edited it to `x + 2`, and GPUI read that exact update on its next launch. GPUI Pop Out and Dock preserved the document. Disabling recovery persisted false and removed the recovery file while keeping open text. Dirty Close and Discard then allowed a blank Open.

The malformed pair started with identical settings `80234D8B70FDBCC957DDF56AA2C3156D92BF2F9638C75C3663D582E4CF7A07AF` and exact bytes `not-json`, SHA-256 `0C21A879C732A67910D80988DF4919D794F6A070AAB610EF865032A28046B021`. Both frontends showed the same parse error above a blank Source. Stock kept the bytes while the untouched error remained open, then wrote on explicit Close. GPUI displayed amber text and automatically replaced the file with a blank valid snapshot while still open. The next correction keeps the original bytes until a deliberate edit or Close and matches the stock red inline status. The stock unchecked square and GPUI menu indicator also differ.

| State | egui | GPUI |
| --- | --- | --- |
| Default menu | [Capture](egui/dec10-pad-recovery-final-egui-default.jpg) | [Capture](gpui/dec10-pad-recovery-final-gpui-default.jpg) |
| Explicit Open after Close | [Capture](egui/dec10-pad-recovery-final-egui-reopen.jpg) | [Capture](gpui/dec10-pad-recovery-final-gpui-reopen.jpg) |
| Cross-mode readback | [Reads GPUI Quit snapshot](egui/dec10-pad-recovery-final-egui-reads-gpui.jpg) | [Reads stock edit](gpui/dec10-pad-recovery-final-gpui-reads-egui.jpg) |
| Malformed file | [Capture](egui/dec10-pad-recovery-final-egui-malformed.jpg) | [Capture](gpui/dec10-pad-recovery-final-gpui-malformed.jpg) |

Additional captures show [stock restart](egui/dec10-pad-recovery-final-egui-restart.jpg), [GPUI direct Close](gpui/dec10-pad-recovery-final-gpui-closed.jpg), [acknowledged GPUI setting](gpui/dec10-pad-recovery-final-gpui-enabled.jpg), [native Pad](gpui/dec10-pad-recovery-final-gpui-native.jpg), [disable retains the open draft](gpui/dec10-pad-recovery-final-gpui-disabled-retains.jpg), and [blank reopen](gpui/dec10-pad-recovery-final-gpui-disabled-blank.jpg).

The same candidate verified the Rename corrections. Right-clicking `y` opened the right target while r1 remained active. Applying `total` no longer opened completions. Undo restored both originals, and typing `sq` afterward offered `sqrt`. The 598 × 494 dirty Close card is approximately 318 pixels wide, within about two pixels of stock. [Preserved active row](gpui/dec10-pad-recovery-final-gpui-rename-keeps-caret.jpg) · [No programmatic completions](gpui/dec10-pad-recovery-final-gpui-rename-no-completion.jpg) · [Completions after typing](gpui/dec10-pad-recovery-final-gpui-rename-typing-completes.jpg) · [Corrected dirty Close](gpui/dec10-pad-recovery-final-gpui-dirty.jpg)

A separate GPUI profile used an owned directory at the expected recovery file path to trigger a write refusal. Enabling recovery reported the error. Pad Close and launcher Quit both left the dirty Source visible. After moving the owned obstruction aside, Close succeeded, the recovery record contained both exact source lines, and explicit Open restored them. [Successful retry](gpui/dec10-pad-recovery-final-gpui-retry-reopens.jpg)

## Stock edits at a folded boundary

On the same four-line region fixture, physical row 4 remained visible beside folded row 1. Home and Backspace on row 4 expanded the fold and removed only the preceding newline, merging with the closing marker. Undo restored the four original physical rows in their expanded state. At the folded header, End and Delete expanded the fold and removed only the newline before the body. Enter from the last visible line expanded the fold and appended a blank line.

- [Backspace at row 4](egui/dec10-pad-egui-fold-backspace.jpg)
- [Undo restores the expanded region](egui/dec10-pad-egui-fold-backspace-undo.jpg)
- [Delete at the header](egui/dec10-pad-egui-fold-delete.jpg)
- [Enter expands the fold](egui/dec10-pad-egui-fold-enter.jpg)

## Matched folding and corrected malformed recovery

Windows used the stable launcher `AE2C3F2B5CD7CDED47D566A88F6A7AE12301A4140D94528A8729AC3983E0BB6A` with matched 900 × 650 attached Pad dimensions, dark theme, and starting settings `4EAFE5697CC82BB88EAB17F623C576FB320B62370D49AC23AC94C4D04574BDED` for the four-line region fixture. The stock and GPUI Fold row hid physical rows 2–3, left 1 and 4 visible, and preserved the r2 and r4 results. Ctrl+G line 2 and Find Next both unfolded the exact hidden result. The Find fields in both modes showed a match count after typing, and pointer Next selected it. GPUI confirmed one-step Undo after the boundary Backspace, explicit Select All reveal, and preservation of visible rows 1 and 4 through native Pop Out and Dock. Compare GPUI's boundary Backspace with the dedicated stock row-4 run above.

| State | egui | GPUI |
| --- | --- | --- |
| Fold menu | [Capture](egui/dec10-pad-fold-final-egui-menu.jpg) | [Capture](gpui/dec10-pad-fold-final-gpui-menu.jpg) |
| Physical rows 1 and 4 visible | [Capture](egui/dec10-pad-fold-final-egui-collapsed.jpg) | [Capture](gpui/dec10-pad-fold-final-gpui-collapsed.jpg) |
| Go to hidden line 2 | [Capture](egui/dec10-pad-fold-final-egui-reveal.jpg) | [Capture](gpui/dec10-pad-fold-final-gpui-reveal.jpg) |
| Find Next on the hidden binding | [Capture](egui/dec10-pad-fold-final-egui-find.jpg) | [Capture](gpui/dec10-pad-fold-final-gpui-find.jpg) |

Additional captures show [GPUI boundary Backspace](gpui/dec10-pad-fold-final-gpui-boundary.jpg), [Undo](gpui/dec10-pad-fold-final-gpui-undo.jpg), [native fold](gpui/dec10-pad-fold-final-gpui-native.jpg), [Dock](gpui/dec10-pad-fold-final-gpui-docked.jpg) and [Select All](gpui/dec10-pad-fold-final-gpui-select-all.jpg). The stock [empty Find](egui/dec10-pad-fold-final-egui-find-empty.jpg), [typed Find](egui/dec10-pad-fold-final-egui-find-typed.jpg) and [Replace](egui/dec10-pad-fold-final-egui-replace.jpg) use a compact bordered row and a second row in Replace mode. The GPUI Find stack remains a measured visual discrepancy. A repeated destructive key on the selection spanning hidden bytes remains under correction.

The same build opened two matched malformed recovery profiles (`80234D8B70FDBCC957DDF56AA2C3156D92BF2F9638C75C3663D582E4CF7A07AF` settings). Both kept the exact `not-json` bytes, SHA-256 `0C21A879C732A67910D80988DF4919D794F6A070AAB610EF865032A28046B021`, while the untouched Pad and red error were visible. Deliberate Close replaced each with an empty version 2 record, matching stock. The unchecked GPUI Remember row shows the square. The checked asset is absent in the actual app, so the next batch restores the visible enabled indicator.

- [Stock recovery error](egui/dec10-pad-recovery-corrected-egui-error.jpg)
- [Corrected GPUI recovery error](gpui/dec10-pad-recovery-corrected-gpui-error.jpg)
- [Stock enabled checkbox](egui/dec10-pad-recovery-corrected-egui-on.jpg)
- [GPUI missing enabled icon](gpui/dec10-pad-recovery-corrected-gpui-on.jpg)
- [GPUI unchecked icon](gpui/dec10-pad-recovery-corrected-gpui-off.jpg)

## Repeated folded edit guard and compact Find and Replace

The same stable launcher `A2F739FA880DB25D500011AB0004168B596BA9B335205E8C9FA38B1EB907DF5B` opened matched 900 × 650 attached Pads with the same starting settings and four-line region. The GPUI checked-square asset appeared in both the fold and recovery rows. Dragging from visible row 1 to 4 selected across the collapsed interval. Two Delete gestures left the fold, selection, canonical source and results intact. Find Next unfolded and selected the hidden assignment. Replace All changed `x = 2` to `x = 5`, and one Source Undo restored both original results. The compact Find card in both frontends occupied y134–176. GPUI left about 11 additional pixels after the card. Tab and Space reached and toggled Match case, but only stock painted the visible focus indication before the toggle. Those two details are in the next scoped correction.

| State | egui | GPUI |
| --- | --- | --- |
| Checked fold | [Capture](egui/dec10-pad-fold-closeout-egui-checked.jpg) | [Capture](gpui/dec10-pad-fold-closeout-gpui-checked.jpg) |
| Find | [Capture](egui/dec10-pad-fold-closeout-egui-find.jpg) | [Capture](gpui/dec10-pad-fold-closeout-gpui-find.jpg) |
| Match case via Tab | [Capture](egui/dec10-pad-fold-closeout-egui-match-focus.jpg) | [Capture](gpui/dec10-pad-fold-closeout-gpui-match-focus.jpg) |
| Hidden match found | [Capture](egui/dec10-pad-fold-closeout-egui-found.jpg) | [Capture](gpui/dec10-pad-fold-closeout-gpui-found.jpg) |
| Replace | [Capture](egui/dec10-pad-fold-closeout-egui-replace.jpg) | [Capture](gpui/dec10-pad-fold-closeout-gpui-replace.jpg) |

Additional captures show [the crossed selection](gpui/dec10-pad-fold-closeout-gpui-cross-selection.jpg), [the protected selection after Delete](gpui/dec10-pad-fold-closeout-gpui-cross-protected.jpg), [Space toggled Match case](gpui/dec10-pad-fold-closeout-gpui-match-checked.jpg), [Replace All](gpui/dec10-pad-fold-closeout-gpui-replaced.jpg), [Replace All Undo](gpui/dec10-pad-fold-closeout-gpui-replace-undo.jpg), and [the recovery checkbox](gpui/dec10-pad-fold-closeout-gpui-recovery-checked.jpg).

## Matched Find focus and pane spacing

The 900 × 650 Windows pair used the same stable build, dark settings, display and four-line source. Find and Replace place the separator at y187 and y219 respectively in both frontends. GPUI paints a focus border on Match case after Tab, and Space toggles the checkbox. The compact GPUI card is about 7 px narrower and the pane headings differ by about 2 px.

- Find with keyboard focus [egui](egui/dec10-pad-find-focus-final-egui-find.jpg) [GPUI](gpui/dec10-pad-find-focus-final-gpui-find.jpg)
- Replace [egui](egui/dec10-pad-find-focus-final-egui-replace.jpg) [GPUI](gpui/dec10-pad-find-focus-final-gpui-replace.jpg)
- GPUI Match case [after Space](gpui/dec10-pad-find-focus-final-gpui-toggled.jpg)
## Examples & Reference recheck

Both frontends ran the stable `9da1f8fa` executable with SHA-256 `4A43C05B7A7CC0632B417B0C926C3B769E039293EAF6CA75191B3E36E61DED2B` and matched 1516 × 937 dark disposable profiles. Computer Use targeted the stable `multi_launcher.exe` identity. GPUI opened the Reference view without the prior first-paint fault. Both frontends searched `pop` and opened the first result with Enter, showed the same example and expected result, and inserted `pop([10, 20, 30])` into the Pad. GPUI Pop Out and Dock retained the open API entry and draft. Closing Reference left the Pad open, and one Ctrl+Z removed the example. Both synthetic drafts were discarded and the owned launchers closed.

The paired comparison exposed two remaining differences. Stock requires a real source caret before Insert and disables it again after insertion until source interaction. GPUI accepted the initial default range in this run. Stock also opens against the right workspace edge with a collapse control, a separate Examples Pop Out row, and intrinsic-width cards. GPUI overlaps the Pad toward the left and uses a different title and card layout. Those discrepancies, protected Copy, and broader native cases remain open.

- [GPUI Grouped Examples](g15-reference-first-paint-9da1f8fa.jpg)
- [egui Grouped Examples](g15-reference-first-paint-egui-9da1f8fa.jpg)
- [GPUI pop details](g15-reference-pop-api-9da1f8fa.jpg)
- [egui pop details](g15-reference-pop-api-egui-9da1f8fa.jpg)

## Dependency Explorer paired Windows replay

Both frontends used the stable `416483e3` launcher with SHA-256 `2FD6F7A473F5B171A4298663D290E564F3DDF03110A7ACE8AAECD1B650842F85` and separate 1516 × 937 disposable profiles initialized from identical settings. The Pad contained `total = 2 + 3` and `total * 4`. Both seeded Explorer from line 2, showed scalar 20 and the direct upstream relationship to `total`, then returned source focus to line 1 when the relationship was clicked. Stock selected the entire first line. GPUI placed a caret at its beginning, exposing a selection parity gap. Both preserved the source and retained Explorer with the same inactive message after Pad close and Discard. GPUI Pop Out and Dock also retained the inactive companion. Both launchers exited.

Stock initially positioned the attached Explorer beside the Pad at x933, y47 with a collapse control and compact disclosures. GPUI overlapped the Pad at x53, y181 with a different title and button treatment. The remaining selection, visual and inherited native-host scenarios stay open.

- [Stock inactive Explorer](g15-dependencies-inactive-egui-416483e3.jpg)
- [GPUI inactive Explorer](g15-dependencies-inactive-gpui-416483e3.jpg)

## Corrected Reference and Explorer navigation

Both modes ran the same stable Windows launcher at SHA-256 `9919123017F5F35A7039360211940816BBF6491227CC9AF81A278F3E70BC2E28` on matched 1516 × 937 disposable profiles. Both Reference frames opened at x895, y47 with a 620 × 540 frame and a right-aligned title close control. GPUI now has the second Grouped Pop Out row and intrinsic-width cards. Its first two card widths closely match stock, with tighter vertical spacing. Both collapse to a compact title. Stock stayed at x895 on first collapse and GPUI shifted to x933. Stock also retained a larger close icon and a different active-tab tint.

In GPUI, searching `pop` showed disabled Insert for an untouched Pad, enabled it after a pointer placed the source caret, and disabled it again after exact insertion of `pop([10, 20, 30])`. One source Undo removed the example. With the two-line fixture, clicking Direct upstream selected the complete `total = 2 + 3` line and preserved the source. Both owned launchers exited.

- [Stock Groups](g15-reference-client-fit-egui-99191230.jpg)
- [GPUI Groups](g15-reference-client-fit-gpui-99191230.jpg)
- [GPUI full upstream line selection](g15-dependencies-full-line-gpui-99191230.jpg)

## Matched Explorer placement and Reference collapse

The paired stable `b7bfa29d` binary had SHA-256 `DA30411DC3500F86B9F06191255EB59FC01F306FA7055B70817EFD09E1BF0314`. Both 1516 × 937 profiles showed Reference at x895, y47 before and after the first collapse, with a 390 px wide compact title. Both opened the attached Explorer at x933, y47 with a 560 × 500 frame, two host rows and compact disclosures. GPUI displays those rows slightly more densely. The GPUI collapsed Explorer dragged to x860, y136, then expanded to its full size and reopened at the moved origin after Close.

GPUI also popped out the Pad with the unsaved two-line draft, opened a separate Explorer from the native Pad, chose line 2 and followed its direct upstream relationship. The native Pad focused and selected the exact first line with the source intact. Closing and discarding the native Pad left Explorer available with the inactive message. Dock moved the intact Explorer back to the launcher. Both owned launchers exited. Horizontal reveal from a scrolled wide source, which requires additional comparison, and visual details such as control tint and icon size remain open.

| Scenario | egui | GPUI |
| --- | --- | --- |
| Reference first collapse | [Stock](g15-reference-anchor-egui-da30411d.jpg) | [GPUI](g15-reference-anchor-gpui-da30411d.jpg) |
| Explorer initial location | [Stock](g15-dependencies-client-fit-egui-da30411d.jpg) | [GPUI](g15-dependencies-client-fit-gpui-da30411d.jpg) |
