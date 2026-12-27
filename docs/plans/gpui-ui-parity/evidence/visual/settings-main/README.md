# Native Settings geometry

GUI ID `settings-main`. Captured November 29, 2026 on Windows in a disposable profile without a saved Settings native rectangle. Both Paste Sequence shortcuts were unset. The GPUI launcher measured 1516 × 937 physical pixels and used the dark theme. Display scaling was not independently measured. Candidate SHA-256 `FAA37FA1E91C713B4C0BB8F2A675F05AFCCE5427B5ACFD3E9D2D19D03C4AEDD4` was built from this checkpoint.

Settings → Edit Settings → Pop Out opened Settings at 642 × 485 physical pixels including window chrome. A title-bar drag moved the origin from (925, 570) to (805, 610). Dock and Pop Out restored the latter origin and the same dimensions. The capture covers native GPUI geometry. An equivalent stock Settings comparison remains open.

- [Settings after native geometry restoration](gpui/native-geometry-restored.jpg)

On November 30, 2026, the dark 642 × 485 native Settings window opened from `settings preserve command` in the 1516 × 937 launcher. Both Paste Sequence shortcuts were disabled. After selecting the Search settings result, the Actions and Feedback section and its scoped Save control were reachable without maximizing. Toggling Preserve and saving persisted the exact Boolean. Dock retained the controls in the attached editor. The source is in this checkpoint and the locked artifact SHA-256 is `2B45EA313FC5E3953BEEC570CC28472558BA9366E5CE9B66A35ECACDE68AB4C0`.

- [Compact native Actions and Feedback](gpui/compact-actions-feedback.jpg)

The Search & Results section uses the same bounded-scroll layout. On November 30, 2026, `settings autocomplete` opened the attached editor, then Pop Out transferred it to the 642 × 485 native window. Selecting Query autocomplete revealed Search & Results, where the option could be changed. Scrolling the section exposed Save Search Settings without maximizing, and Save persisted `query_autocomplete: false`. The locked artifact built in 25.43 seconds from this checkpoint with SHA-256 `AD1A00539F8F123F6BCD4AE40571B416BAEFF526402F03BDF84DB06746C91D75`. The disposable profile used the same dark launcher and had both Paste Sequence shortcuts disabled.

- [Search Settings Save at compact native size](gpui/compact-search-save.jpg)

## Dirty Settings Dock from a hidden launcher

On December 1, 2026 the locked Windows artifact built over `cc2249fc6` with the retained binding editor (SHA-256 `BD415FC8D57585AD322EC8823C832A586565D46B7D14DE65D2C035432B9D445A`, PID 18476) opened a disposable dark 1516 × 937 launcher with both Paste Sequence shortcuts unset. Edit Settings opened its remembered native presentation (HWND 97585394). The checked Window Switch to an owned Character Map witness, with Hide After Run enabled, removed the original launcher (HWND 30671274) from the visible window list while native Settings remained open.

The unsaved Fuzzy weight draft changed from 1 to 2.2 in the native window. Dock restored the same launcher HWND and retired native Settings. Typing `5` without refocusing updated Fuzzy weight to 2.25 while launcher Search stayed blank. Closing the attachment without Save and reopening displayed the saved value of 1. The disposable settings file also retained 1.

The [docked Settings capture](gpui/hidden-launcher-dirty-dock.jpg) shows the restored editing focus and unsaved value. It uses the same display as the earlier captures. The scale percentage was not independently recorded. The matched stock native comparison and broader Settings layout work remain open.

## Matched attached overview and Search ranking

On December 1, 2026 both frontends used the same locked `BD415FC8D57585AD322EC8823C832A586565D46B7D14DE65D2C035432B9D445A` artifact, a dark 1516 × 937 launcher, equivalent disposable settings and dashboard files, and both Paste Sequence shortcuts unset. Display scaling was matched on the same display. The scale percentage was not independently recorded. Both opened through Settings → Edit Settings, then searched Settings for `fuzzy weight` and selected the ranking match. The persisted value stayed at 1.

- [Stock attached overview](egui/default-attached.jpg) and [GPUI attached overview](gpui/default-attached.jpg).
- [Stock Search & Results ranking](egui/search-ranking.jpg) and [GPUI Search & Results ranking](gpui/search-ranking.jpg).

Stock opens a roughly 640 × 452 attachment with a compact Hotkeys section, Expand all and Collapse all, and a fixed Save/Restart/Cancel/Pop Out footer. Its ranking controls use compact inline numeric rows, visible checkbox marks and the stock dependency order. GPUI opens a roughly 640 × 395 attachment with the stock controls distributed through one scrolling form. Its numeric edits are stacked full-width and checkbox marks are missing in this view. Both reached the editable weight through Settings Search. The captures identify structural gaps for reconciliation while preserving GPUI's checked scoped saves and retained host transitions.

## Compact Search & Results replay

On December 1, 2026 the locked Windows candidate built over `6b4e0c126` with compact Settings and binding Type conversion (SHA-256 `4D23C9721ADB23CA4F09C1BDCD63764CE354F7667DC9B1CD76E13027786BC107`) used the same dark 1516 × 937 launcher and disposable settings with both Paste Sequence shortcuts unset. The [corrected attached ranking view](gpui/search-ranking-reconciled.jpg) uses the same Settings Search route and focus target. It has compact inline values, visible checked and unchecked indicators, and the stock order for the supported ranking controls. Direct keyboard input changed Fuzzy weight while leaving launcher Search blank.

The [native ranking view](gpui/search-ranking-native-reconciled.jpg) is 642 × 485 physical pixels. Pop Out retained the unsaved value and keyboard focus. Turning Grid on revealed its supported conditional controls and made the checkbox state visible. Turning it off and docking restored the same 2.25 draft. Scoped Save changed only `fuzzy_weight`; Usage weight and the rest of the settings record stayed at the fixture baseline. Nextest run `911ee7c1-70fc-4253-83aa-22d7b8d376b7` passed the conditional navigation mapping and exact Save receipt cases. Outer section disclosure, footer organization and remaining stock controls remain open.

The [stock collapsed Settings reference](egui/collapsed-attached.jpg) used the same locked artifact and disposable profile in egui on December 1, 2026. In the dark 1516 × 937 launcher, Settings → Edit Settings → Collapse all exposed the eight stock section headings below Settings Search. Typing `fuzzy weight` and pressing Enter opened Search & Results and focused its numeric control. The value remained 1.

The [GPUI collapsed Settings comparison](gpui/collapsed-attached.jpg) used the locked Windows artifact at `2209bca06` with retained disclosure (SHA-256 `E04A073DA8ED35B4061ED88934C0A1A9896E9A4CA09684B102114A2A5A7E87D1`, build 1m 17s), on December 1, 2026. The dark 1516 × 937 launcher used the equivalent disposable profile, display and unset Paste Sequence shortcuts. Settings initially expanded Hotkeys and Search & Results. Collapse all showed four currently owned section headings. Enter after searching `fuzzy weight` opened only Search & Results, and typing `2.35` changed that field while launcher Search remained blank.

Collapsing the section and popping out retained both disclosure and draft. Expanding the native section showed 2.35 again, and Dock retained it. The inner ranking form and outer Settings viewport each scroll; scrolling over the section heading reached scoped Save after the ranking pane reached its end. Save changed only `fuzzy_weight`. Closing and reopening restored the default expansion, and Expand all opened all four owned sections. The stock fixed footer and remaining section owners are still open.

## Settings wheel handoff

On December 1, 2026 a locked fast-dev Windows build over `10d50d44b` (SHA-256 `74431C67B6064F7273A04BF07452289F3BE4D13F1971A1EEC40620F7B75F9BD9`) replayed the disposable dark 1516 × 937 fixture. With only Search & Results expanded, four downward wheel strokes at the same point exposed Save Search Settings in the 640 × 395 attachment. The preceding build kept the outer pane stationary and Save clipped under the same replay. A reverse wheel stroke moved back toward the form. The same four-stroke replay in the 642 × 485 native window exposed Save, which was clicked before docking Settings back into the original launcher. Nextest run `86ff05a7-7663-4690-9f3c-30d824ccd971` passed all three focused tests for wheel edges, disclosure retention and focus order.

## Stock Launcher Window & Appearance

On December 1, 2026 the locked Windows artifact used for the wheel replay opened with `--ui=egui` on the equivalent disposable dark fixture. In the 1516 × 937 launcher, Settings → Edit Settings → search for `always on top` → select the result revealed and focused the checked Always on top control. The [stock Launcher Window & Appearance capture](egui/launcher-window-appearance.jpg) shows the separate section, neighboring appearance controls, and fixed Settings footer on the same display. Display scale was matched, with the percentage unrecorded.

### Pinned launcher overlap

A locked Windows candidate built over `7eadd373f` (SHA-256 `4D37B4B26919ED0D850D6218E926F0062491C144AE78B9F2786467F93624A329`) applied the canonical persisted Always on top value to the GPUI launcher. With that value enabled on the disposable display fixture, 642 × 485 native Settings opened as a separate HWND. The pinned launcher covered its title bar and most of its content. The stock egui launcher also covered its 642 × 485 native Settings under the same fixture. Both captures showed the underlying launcher where Settings was covered. Native Settings must stay usable while overlapping the visible launcher, so the runtime candidate was withheld pending a window-level policy that preserves the established independent tool lifecycle.

### Stock placement controls

On December 1, 2026 the same 1516 × 937 dark stock launcher and disposable settings opened attached Settings. Settings Search for `follow mouse` revealed that control inside Launcher Window & Appearance. The [stock placement capture](egui/launcher-placement.jpg) shows Follow mouse, enabled static position, the inline X/Y/W/H tuple, and the fixed whole-editor footer. The settings values were unchanged.

## GPUI Launcher Window and Search split

On December 1, 2026 the locked Windows build over `ab4ed98a1` (SHA-256 `F9E8B53B3F09B619C3B98FAB113926377EAD4020C41FCC9AE8DDE6A2F80A24DD`) used the same dark 1516 × 937 launcher and both Paste Sequence shortcuts unset. Collapse all followed by Settings Search for `follow mouse` opened only Launcher Window & Appearance. The [GPUI attached capture](gpui/launcher-placement.jpg) and [stock placement capture](egui/launcher-placement.jpg) show the separately organized section. The stock X/Y/W/H inputs share one line. GPUI currently uses four labeled rows.

Static X was edited to 34. After collapsing all again, searching for `fuzzy weight` opened only Search & Results. Typing `.25` without clicking the revealed input changed the weight to 1.25 and launcher Search stayed blank. Native Pop Out preserved that draft and disclosure. Native Settings Search reopened Launcher Window & Appearance, where X still showed 34. Dock retained the value in the original launcher. Collapse all left one shared Save. Saving changed only `fuzzy_weight` and `static_pos`, to 1.25 and [34, 30]. The [642 × 485 native capture](gpui/launcher-placement-native-collapsed.jpg) shows the shared Save after both sections collapse. A subsequent fixed-pointer wheel replay from native Search exposed Save and Cancel. Nextest `f7da5f80-f8bc-4a04-aa72-dbb863b7b7e3` passed all five focused checks.

## Compact static placement tuple

The December 1, 2026 stock and GPUI native captures use the same display, unpinned launcher, and disposable profile. Both 642 × 485 Settings windows were opened by Settings → Edit Settings → native presentation. Searching for `static window width` focused W. The [stock native tuple](egui/launcher-placement-native.jpg) and the [GPUI native tuple](gpui/launcher-placement-native.jpg) show the same X/Y/W/H order and starting values (34, 30, 1514, 905). The stock Snapshot operation and fixed whole-editor footer remain separate parity work.

The locked GPUI candidate over `97c707e9f` (SHA-256 `D82362051FD56AC5B8675F90DCF790471C036324D4AD20B8E6BF9A9E0BC76800`) accepted direct width input of 1513 after Settings Search. Tab moved to H and accepted 906, retaining exact X and Y. The native window was resized from 642 to 462 physical pixels wide. The four inputs remained visible on one line with separate accessible names. Dock retained both dirty edits in the [attached tuple](gpui/launcher-placement-compact-attached.jpg). Scoped Save changed only `static_size`, to [1513, 906].

Nextest run `db995b91-1260-4382-95c7-a6901629fac0` passed the grouped row navigation, distinct input slots, section row order, and existing checked placement invariants within the selected batch.

## Fixed Cancel footer

On December 1, 2026 the locked GPUI candidate over `550a3288c` (SHA-256 `AC0828595D8F47291E2244E428EBD59ABCA505D09060179CA5740877FE2470AF`) replayed the disposable 1516 × 937 launcher. The [480 × 360 attachment](gpui/fixed-cancel-attached-compact.jpg) and [462 × 392 native window](gpui/fixed-cancel-native-compact.jpg) kept Cancel at the lower left while the form scrolled and scoped Save became visible. The attached resize grip stayed separate. The [stock footer](egui/default-attached.jpg) keeps its whole-editor actions at the same edge. GPUI retains its existing checked scope for each Save.

A scoped Save committed Fuzzy weight 1.2. The following Usage weight draft of 1.75 survived Pop Out and native resize. Native Cancel retired the exact Settings HWND and reopening restored Usage weight 1, with Fuzzy still 1.2. Dock returned to the original attachment. Attached Cancel discarded a second Fuzzy draft of 1.27, and the next typed character went directly to launcher Search. The settings file retained 1.2 and 1. Nextest `f5a73aa9-9dca-4060-8e6b-9c9b9808a9a4` passed all three focused tests.

## Existing File restart with native Settings open

On December 1, 2026 the locked Windows candidate over `41e61550a` (SHA-256 `0D2BBE8A7AA233AA52934B0A30298A148D4D13F0899C31CF13D8384E399530F0`) reopened a disposable 462 × 392 native Settings window. Changing Fuzzy weight from 1.2 to 1.25 made File → Restart in egui refuse with Save or Cancel guidance. The original launcher and Settings HWNDs stayed live. Returning the value to 1.2 without writing allowed a fresh confirmation. Cancel left both exact windows live. The next confirmation retired the launcher and native Settings and produced one stock egui process from the same executable and profile. The stock editor reopened the same native presentation and read Fuzzy weight 1.2 and Usage weight 1. The [stock compact restart footer](egui/restart-footer-native-compact.jpg) shows the reverse restart action. GPUI currently enters this checked flow from File.

The accepted restart reserves the exact native Settings receipt before service teardown. Observed native loss pauses ordinary recovery during that reservation. On a pre-root teardown failure, a confirmed loss of that same window returns to the usual retained Settings recovery. On success the root waits for the native HWND before completing the frontend handoff.

Nextest run `fc33cc70-6223-4ac2-8224-d8b77d5435be` passed all five selected tests, including exact restart window receipt, failure recovery admission and stale dirty-message cleanup. The Windows replay exercised successful and canceled retirement. Teardown-failure recovery was checked by source review and the receipt test.

## Restart from the Settings footer

The locked December 1, 2026 GPUI candidate over `9d268d293` (SHA-256 `AB1398ED2CB593C3226B5DBE97328324ABDC2C002304B5A0BFE2A0E11A639F65`) opened the dark 1516 × 937 launcher with both Paste Sequence shortcuts unset. A dirty attached Fuzzy weight kept the draft and displayed local Save or Cancel guidance. Restoring the saved value allowed the [attached confirmation](gpui/restart-footer-attached-confirm.jpg). Escape dismissed it and the same attachment could Pop Out. With native Settings open, the Windows close action dismissed only the active confirmation, and a subsequent Cancel left the same Settings HWND open for another request.

Checked Window Switch to an owned Character Map window hid the launcher. The [462 × 392 native confirmation](gpui/restart-footer-native-compact.jpg) opened inside the exact Settings HWND and left the launcher hidden. Cancel left that host live. A fresh dirty weight of 1.29 was refused with footer guidance while the only visible GPUI HWND remained Settings and the persisted weight stayed 1.2. Restoring 1.2 and confirming retired the old Settings and launcher. Exactly one stock egui process opened the same profile and showed Fuzzy weight 1.2 in the remembered native presentation. Character Map stayed open throughout the handoff. GPUI logged an active-status notification and an invalid HWND event during retirement. The Windows replay confirmed normal transition and readback. The stock reverse action is in the [matched compact footer](egui/restart-footer-native-compact.jpg).

Nextest run `46af0af8-5db5-4bd0-8ea1-0b6fd1f56f73` passed exact restart approval and cancellation, stale deferred-worker refusal, and admitted native retirement within the six selected tests.

## Follow mouse save and cancel

On December 5, 2026 both frontends ran from the same stable executable (SHA-256 `DC59AAC066B4FB875F274B52A51BCB5CFF6E761486CCD816A65EC80E323D35E6`), with identical disposable starting settings and both Paste Sequences shortcuts disabled. In each docked Settings panel, typing **follow mouse** and pressing Enter exposed the placement controls. Checking Follow mouse cleared Use static position and hid its coordinate fields. Save left the launcher at (37, 30), 1516 × 937. Both profiles persisted Follow mouse enabled, static placement disabled, and null static position and size. Cancel after reversing Follow mouse in the draft preserved those saved values.

- [egui after Save](egui/dec05-placement-follow-saved.jpg)
- [GPUI after Save](gpui/dec05-placement-follow-saved.jpg)

The paired Save and Cancel results agree. The screenshots show different Settings placement, header controls, and Save button sizing. Stock egui opened a disposable copy of the GPUI-saved profile and showed Follow mouse checked with Use static position disabled. Its launcher initially opened with the title bar above the visible area, so the Windows system menu was used to reach Settings. See the [egui readback](egui/dec05-placement-gpui-readback.jpg).

### Static placement on the next checked reveal

The GPUI build at SHA-256 `5513C7B8D55DD150BE919004871AAD3C1785D335FAE59E806CB63A2F5D4F12D4` saved X 220, Y 180, W 1000 and H 660 from native Settings. The visible launcher stayed at (37, 30), 1516 × 937. Window Switch to the owned synthetic fixture hid the launcher and left native Settings visible. Dock returned the launcher at (227, 180), 1002 × 692 in the same capture coordinates. The changes in origin and size matched the persisted rectangle deltas. Settings was reachable at the reduced launcher size. Stock egui used the same executable and fixture, saved the same rectangle, stayed at (37, 30), 1516 × 937, and returned at exactly (227, 180), 1002 × 692 after Switch and Dock. The stock Settings was attached for Save and popped out before Switch.

- [Before Switch](gpui/dec05-placement-before-switch.jpg)
- [After Dock](gpui/dec05-placement-after-checked-reveal.jpg)
- [Stock before Switch](egui/dec05-placement-before-switch.jpg)
- [Stock after Dock](egui/dec05-placement-after-checked-reveal.jpg)

### Follow mouse on the next checked reveal

The paired artifact SHA-256 `B987E1D6DFD0A1EEB00A11D18EB3C92EFBC3E99B0C36339BE91712A4175D335C` used identical starting profiles. Both modes checked and saved Follow mouse in attached Settings. Save left the visible launcher at (37, 30), 1516 × 937. Both popped out Settings to (805, 610), 642 × 485 and used the exact owned Window Switch row to hide the launcher before Dock. The Dock buttons occupy different locations in the two native windows. Measured in screen coordinates, stock Dock at (1082, 1071) revealed the launcher at (332, 619). GPUI Dock at (913, 665) revealed it at (163, 213). Both origins were exactly (−750, −452) relative to the Dock click. The stock capture clipped at the bottom of the display. Both settings files retained Follow mouse with static placement disabled and a cleared tuple.

- [Stock reveal](egui/dec05-placement-follow-revealed.jpg)
- [GPUI reveal](gpui/dec05-placement-follow-revealed.jpg)

### Compact attached frame and footer

Both frontends used the locked artifact SHA-256 `87479F99B95B926ECE5BF1698A59D5B04B2443BC2C20390C3B054F3397DFB4AF` with identical starting settings and a 1002 × 692 launcher. After Dock, both expanded Settings frames began at screenshot (17, 47) and measured 640 × 360. GPUI now places the compact Save at the left and Pop Out at the right of the footer controls. Searching for Follow mouse scrolled to the appropriate controls. Save wrote the same normalization in both profiles and left the launcher visible at the same location. GPUI Pop Out and Dock retained the checked state. Resizing at the bottom-right grip kept Save, Cancel, Pop Out and the acknowledgement reachable at minimum width. Cancel after reversing the option preserved the saved values.

- Expanded frame [egui](egui/dec06-chrome-open.jpg) · [GPUI](gpui/dec06-chrome-open.jpg)
- Follow mouse saved [egui](egui/dec06-chrome-save.jpg) · [GPUI](gpui/dec06-chrome-save.jpg)
- [GPUI after Dock](gpui/dec06-chrome-dock.jpg) · [Minimum width](gpui/dec06-chrome-minimum.jpg)

Stock collapses to about 149 × 43. GPUI still keeps full width and a shorter title row. The GPUI Save acknowledgement currently takes a line below the controls and moves them upward. Search instructions, title strip and body density also differ. [Collapsed egui](egui/dec06-chrome-collapsed.jpg) · [Collapsed GPUI](gpui/dec06-chrome-collapsed.jpg)

The grouped focused launcher Nextest run `bebade13-b9cb-42d1-b6b1-929267ec7cca` completed with exit status 0 and 40 selected tests passed, including the Settings mount, geometry, disclosure, checked Save and placement tests.

The follow-up GPUI artifact at SHA-256 `03018BE6C1A8252600955BC0583AA8368D3500F0DB8C8B23DA8E94676FBBF7D9` matched the existing stock 149 × 43 collapsed frame at (17, 47). Expanding restored the original frame. Save, Cancel and Pop Out remained at their pre-save locations with the acknowledgement on a line above. The alternate title glyphs and body typography still differ. The grouped Nextest run `cdd1acbd-0263-4f01-a0d9-1f96916a5698` passed all 40 selected tests. [Expanded](gpui/dec06-compact-finish-open.jpg) · [Collapsed](gpui/dec06-compact-finish-collapsed.jpg) · [Before Save](gpui/dec06-compact-finish-before-save.jpg) · [Acknowledgement](gpui/dec06-compact-finish-saved.jpg)

### Stock placement Snapshot

The locked artifact at SHA-256 `03018BE6C1A8252600955BC0583AA8368D3500F0DB8C8B23DA8E94676FBBF7D9` started at capture (37, 30), 1002 × 692. The Windows title bar was dragged 70 px right and 80 px down. At capture (107, 110), the static draft still displayed X 30, Y 30, W 1000, H 660. Snapshot changed it to X 100, Y 110, W 1000, H 660 without moving the launcher. Cancel preserved the original persisted tuple. The captured surface differs from the settings coordinates by the native frame and client-area measurements. [Before Snapshot](egui/dec06-placement-before-snapshot.jpg) · [After Snapshot](egui/dec06-placement-after-snapshot.jpg)

GPUI artifact SHA-256 `8BF7063C83C7673875C07A788B39FA1A280AAF3557DC2BA37087DAA918ED3462` repeated the same native title-bar drag and copied the exact stock tuple (100, 110, 1000, 660). Snapshot left both the captured launcher geometry and the persisted tuple unchanged. After Pop Out, a second launcher drag moved its capture to (137, 130), 1002 × 692. Snapshot from the separate 642 × 485 Settings window sampled the launcher and displayed (130, 130, 1000, 660). The checked Save wrote that tuple and Dock kept the launcher in place. Stock egui opened a copy of the saved profile at the same captured rectangle and read the four values in Settings.

- [GPUI before Snapshot](gpui/dec06-placement-before-snapshot.jpg) · [After Snapshot](gpui/dec06-placement-after-snapshot.jpg)
- [Native Settings Snapshot](gpui/dec06-placement-native-snapshot.jpg) · [Explicit Save](gpui/dec06-placement-native-snapshot-saved.jpg)
- [Stock readback](egui/dec06-placement-native-snapshot-readback.jpg)

Nextest run `b2686c83-46fe-44a8-9a4a-0ee55c887c19` passed all three selected tests for logical conversion, the shared geometry row and the checked placement write. The actual replay used one display. Fractional DPI conversion passed the focused test, and mixed-DPI native acceptance remains open.

## Settings search pagination baseline

The captures compare stock page 3, focus on Static window height and retained native presentation against the baseline GPUI unpaginated list. [Replay](../../../VALIDATION_LOG.md#g06-p014-settings-search-pagination-baseline)

- [Stock page 3](egui/search-page-three.jpg)
- [Stock height focus](egui/search-page-height.jpg)
- [Stock detached](egui/search-page-detached.jpg)
- [GPUI before pagination](gpui/search-page-before.jpg)

### First GPUI pagination replay

- [Page 3](gpui/search-page-three.jpg)
- [Focused destination clipped below the viewport](gpui/search-page-clipped.jpg)
- [Retained detached page](gpui/search-page-detached.jpg)
- [Visible height focus](gpui/search-page-height.jpg)

### Centered GPUI destinations

- [Attached width](gpui/search-page-width.jpg)
- [Detached width](gpui/search-page-width-detached.jpg)
- [Detached checkbox](gpui/search-page-checkbox-detached.jpg)

## Always on top baseline

Stock Windows captures show the enabled setting, the non-topmost native Settings window covered by the topmost launcher, and Settings exposed when the launcher is minimized. [Replay](../../../VALIDATION_LOG.md#g06-p014-always-on-top-baseline)

- [Enabled](egui/level-enabled.jpg)
- [Covered Settings](egui/level-covered.jpg)
- [Minimized launcher](egui/level-minimized.jpg)

### GPUI Always on top candidate A

- [Enabled](gpui/level-enabled.jpg)
- [Visible native Settings](gpui/level-visible.jpg)
- [Docked with retained draft](gpui/level-docked.jpg)

### Corrected relative topmost order

- [Switch to Settings](gpui/level-switch-settings.jpg)
- [Switch to Snippets](gpui/level-switch-snippets.jpg)
- [Dock with hidden launcher](gpui/level-hidden-dock.jpg)

## Query and List scale baseline

Stock Windows captures show default results, scaled Query, detached Settings, List and Grid Jump, and reversed scale extremes. [Replay](../../../VALIDATION_LOG.md#g06-p014-query-and-list-scale-baseline)

- [Default](egui/scale-default.jpg)
- [Query scale](egui/scale-query.jpg)
- [Detached Settings](egui/scale-detached.jpg)
- [List Jump](egui/scale-list-jump.jpg)
- [Grid Jump](egui/scale-grid-jump.jpg)
- [Reverse scales](egui/scale-reverse.jpg)

### Corrected GPUI scales

- [Default](gpui/scale-default.jpg)
- [Query scale](gpui/scale-query.jpg)
- [Attached Settings](gpui/scale-attached.jpg)
- [Detached Settings](gpui/scale-detached.jpg)
- [List Jump](gpui/scale-list-jump.jpg)
- [Grid Jump](gpui/scale-grid-jump.jpg)
- [Reverse scales](gpui/scale-reverse.jpg)
- [Invalid scale](gpui/scale-invalid.jpg)

## Calculation Pad draft recovery preference baseline

Stock captures show focused preference, staged draft, retained detached value, recovered source, saved Off and the resulting blank Pad. [Replay](../../../VALIDATION_LOG.md#g06-calculation-pad-draft-recovery-preference-baseline)

- [Focus](egui/pad-focus.jpg)
- [Draft](egui/pad-draft.jpg)
- [Detached](egui/pad-detached.jpg)
- [Restored](egui/pad-restored.jpg)
- [Off](egui/pad-off.jpg)
- [Blank](egui/pad-blank.jpg)

### GPUI recovery preference replay

- [Focus](gpui/pad-focus.jpg)
- [Draft](gpui/pad-draft.jpg)
- [Detached](gpui/pad-detached.jpg)
- [Restored](gpui/pad-restored.jpg)
- [Off](gpui/pad-off.jpg)
- [Blank](gpui/pad-blank.jpg)
- [Pad Config](gpui/pad-config.jpg)
- [Compact GPUI focus](gpui/pad-compact.jpg)
- [Compact GPUI saved](gpui/pad-compact-saved.jpg)

## Timer list refresh controls

Stock Windows captures show the focused rate, staged disabled state, saved value and cold readback. [Replay](../../../VALIDATION_LOG.md#g06-timer-list-refresh-controls-stock-baseline)

- [Rate, 1518 × 969](egui/timer-rate.jpg)
- [Disabled, 642 × 501](egui/timer-disabled.jpg)
- [Saved, 1518 × 969](egui/timer-saved.jpg)
- [Cold readback, 402 × 252](egui/timer-cold.jpg)

- [GPUI rate, 1518 × 969](gpui/timer-rate.jpg)
- [GPUI disabled, 642 × 501](gpui/timer-disabled.jpg)
- [GPUI invalid rate, 1518 × 969](gpui/timer-invalid.jpg)
- [GPUI saved, 1518 × 969](gpui/timer-saved.jpg)
