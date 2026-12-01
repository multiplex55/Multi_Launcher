# File Search and Preview visual comparison

On December 1, 2026 the dark Windows fixture used separate disposable settings for each frontend on the same display. Both Paste Sequence shortcuts were unset. The corpus contained `chosen.txt` with three lines and exactly one `parityneedle` match at line 2, column 8. SHA-256 of the file was `73791BF77CF298C3024B230EFE85C48E8D3763C74945182D6163C045A65F15C1`.

## Stock reference

The locked egui executable from the `cf8f96077` checkpoint had SHA-256 `9931CBAD1438663013A8512019B2103899AA5E5FCCE47457236648324740369E`. The launcher action for `fs content "parityneedle" "<owned corpus>"` started Content Search in the attached frame. Pop Out preserved the exact match. Enter on the selected match opened the inherited native Preview with the exact file, all three lines and the matched line highlighted. Closing Preview left its parent open, and a repeated request with an active Preview reused its window.

- [Attached Content Search, 1516 × 937 launcher](egui/attached-content.jpg)
- [Native Content Search, 762 × 592](egui/native-content.jpg)
- [Inherited native match Preview, 862 × 652](egui/native-match-preview.jpg)

## GPUI regression observed

The locked GPUI executable with SHA-256 `636C6BF07086494D90EB87436FBBF63045494782390BBCDB2FA7815781A4CB41` exited on first pane mount after Enter on the same typed action and again on bare `fs` in a fresh process. Windows Application Error 1000 reported `0xc00000fd` both times. The first fault landed in the matching PE's stack-page probe. No result or Preview was rendered in either attempt.

The first correction split mode, action, and result render builders into separate stack frames. The locked build succeeded, but its executable (SHA-256 `21C3BCBB79B044A9DBFF0F2419A43E06B8635D4DC20E0C2D477CF9900B23C418`) still exited on bare `fs`. Windows Application Error 1000 at 14:58:54 reported `0xc00000fd` at RVA `0x0ac482a7`. Both attempts used the normal main-thread stack.

The matching PDB and Windows minidump resolved the fault to `__chkstk` during `AnyElement` construction for the Windows Inspect file users control. The caller's action toolbar frame allocated 414,536 bytes and its Windows closure allocated a further 58,232 bytes. The first correction moved the toolbar to its own frame but left the full per-control construction in that frame. A second reproduction under a debugger captured the same fault address within `__chkstk` on the exact owned candidate.

Splitting the toolbar into four smaller builders corrected the first mount in the locked executable with SHA-256 `8E4E96BADA997178742A23814E84FF00B8419CA21DE54C98CBA8AFA87C9BA6CF`. Bare `fs` stayed open. The quoted Content Search displayed `chosen.txt`, line 2, column 8, and completed with one matching file. The [native parent](gpui/native-before.jpg) retained the result but opened at 1906 × 1052 with no saved native geometry. Clicking the match selected it without moving focus from the Content input. Enter restarted the search and cleared the selection. Clicking the enabled Preview action after reselection then exited both GPUI windows. Application Error 1000 reported `0xc0000409` at RVA `0x0ac05a9b` at 15:06:23.

The Preview minidump identified a separate panic while the Windows window procedure requested a frame. The synchronous native show re-entered GPUI while the parent key or pointer callback held an active App borrow. The crash record identified the new Preview window and a conflicting mutable borrow.

With asynchronous native show and the row-focus correction, executable SHA-256 `09FC96AA3858DF1D0A5D2D0A8170B96D4CD20DE843C82B7709DD6F7AD533FA6E` opened the matched 762 × 592 native parent. Pointer selection followed by Enter produced the native Preview HWND while the launcher and File Search remained open. The process then exited before the Preview capture. Application Error 1000 at 15:13:46 reported `0xc0000409` at RVA `0x0ac0cb1b`.

A repeat on that exact executable with local standard-error capture showed a GPUI duplicate accessibility-node identity in the first Preview render after Windows accessibility activated. The new Preview HWND and the reentrancy correction reached a separate render-time defect.

Stable accessibility IDs and a named document role let the Preview render on executable SHA-256 `AA68FE817E7C21315A976A01ECFC064AB5861E2857B031A25810C09B806E17E2`. The native Preview loaded all three lines and highlighted `parityneedle` on line 2. A repeated matching request reused one native window. Titlebar Close, Return to Search and Escape each retired that exact child and left its parent available. Parent Dock retained both the selected match and the same native Preview. A subsequent [inline Preview](gpui/inline-match-preview.jpg) promoted to the stock-size native window with its loaded context intact. The corpus file stayed byte-identical.

Although the close actions completed visibly, the instrumented replay logged a conflicting mutable App borrow during each native Preview close. This matched the close and focus return risk found in review. The attached File Search frame and the Preview's own Dock action also remain separate open criteria.

Before the close correction, locked `fast-dev` Nextest run `6b092bc8-4819-4500-a92b-ba9b35275266` passed all ten selected launcher tests, including exact typed matches, load and mount retirement, promotion, native return admission, viewport size, and read-only navigation.

## Verified GPUI replay

The locked final executable (SHA-256 `978B9E8C0CB33E099B0D3C7B1E199718E781A56C1E0B2CE21ABA469BA6C2B20D`, over `2e7d8a812`) passed bare `fs`, the quoted Content route, exact pointer selection and Enter, native titlebar Close, in-pane Return, and Escape after parent Dock. Both explicit close routes restored the parent row so Enter reopened the exact match. Dock retired only the native parent and retained the same native child, then Escape retired that child. Captured standard error confirms accessibility activated in those windows and reported no borrow conflict, accessibility identity panic, or other panic. The corpus hash stayed unchanged.

Locked `fast-dev` Nextest run `31cfc24b-26be-4c6c-b6ae-391f51e2dfe4` passed all three affected launcher tests after the close correction. They cover exact child and foreground identity when returning focus, remount and rollback lifetime, and Preview loads across action-lease rotation and selection retirement.

- [Bare File Search, 1516 × 937 launcher](gpui/bare-open.jpg)
- [Inline Content Search before workspace attachment, 1516 × 937 launcher](gpui/inline-content-before.jpg)
- [Native Content Search, 762 × 592](gpui/native-content.jpg)
- [Inherited native match Preview, 862 × 652](gpui/native-match-preview.jpg)
- [Docked match with the existing native Preview retained, 1516 × 937 launcher](gpui/docked-selected-match.jpg)

The native screens match the reference first-show dimensions. GPUI's platform log still reports late active or hover notifications for retired windows and one invalid-handle message during the Dock and close sequence. The exact windows retired and the launcher stayed usable through ordinary close. Content Search still fills the launcher body while stock uses a compact attached frame. Native control grouping and the Preview's own Dock action remain open.

## Attached workspace reference

The same stock executable docked its native File Search into a 760 × 560 attached frame and retained the selected match. The [collapsed reference](egui/attached-collapsed.jpg) shows its title strip and launcher Search, with File Search still open.

The compact comparison used three disposable files with 20 `workspaceparity` matches each. A saved 560 × 420 preference produced an actual stock frame about 560 × 551 because its form needed additional height. The controller moved the pointer to the requested endpoints without moving or resizing the stock frame, so the compact sample uses the canonical saved size. Scrolling inside the result area changed which matches were visible while the launcher and form stayed in place. [Compact reference](egui/attached-compact.jpg) · [Scrolled results](egui/attached-compact-scrolled.jpg)

The initial GPUI attachment executable (SHA-256 `9905BB080C41B473B178706542B9BECD7E4899C54C6239ECDF665186225B658D`) placed the 760 × 560 frame below the independently focusable launcher Search. Native pointer drag moved it 356 pixels right and 62 down. Its grip reduced it to 560 × 420 and kept the exact match. Launcher Search opened Hash Generator while File Search stayed in place. Raising and collapsing File Search preserved the Hash text draft. Pop Out retained the exact selected match and parent Dock restored the previous attached location and size without retiring the native Preview. A restart loaded the canonical 560 × 420 size, the focused grip resized by the keyboard, and ordinary title Close returned to Search.

The compact query reported three files and 60 matches. Scrolling showed later matching lines without moving the launcher header. Opening Preview from that compact scrolled frame terminated the candidate with Windows exception `0xc00000fd`. The matching PDB and minidump identified a 432,984-byte Preview render frame plus a 57,784-byte action closure while GPUI constructed Copy Matching Line. The correction keeps the normal stack reserve and splits the Preview render into smaller builders.

- [Default attached Content Search](gpui/attached-content.jpg)
- [Moved and resized File Search](gpui/attached-moved-resized.jpg)
- [File Search raised over Hash Generator with both drafts retained](gpui/attached-with-hash.jpg)
- [Collapsed File Search with Hash still present](gpui/attached-collapsed.jpg)
- [Previous compact geometry and exact selection restored after native Dock](gpui/attached-after-dock.jpg)
- [Compact search before scrolling](gpui/attached-compact.jpg) · [After scrolling](gpui/attached-compact-scrolled.jpg)
- [Canonical compact size restored on restart](gpui/attached-persisted-size.jpg)

The final locked executable (SHA-256 `D22E6502ECDFB0DA68FB8471D9298D563015058FE33A121C55B0215D06B5A0BF`, over `65034c40e`) opened the exact scrolled `beta.txt` line 16. The [compact inline Preview](gpui/attached-compact-preview.jpg) showed the matching highlight and loaded lines 13–19. Its action footer was reachable by scrolling. [Return to Search](gpui/attached-compact-preview-return.jpg) restored the previous results scroll, and Enter reopened the same match without a pointer selection. Windows accessibility was active and the log showed no overflow, duplicate accessibility identity, borrow conflict or panic. All three corpus file hashes stayed unchanged. The initial visual difference that matters for the next checkpoint is Preview placement. Stock mounts it in a separate compact attached frame.

Locked `fast-dev` Nextest run `f924d54c-6b28-4d79-b3de-fdf24c68ad5d` passed all seven selected launcher tests, including stale pointer revocation, geometry retention, detached Preview root-slot ownership, exact remount and focus return, content-row identity, navigation and checked clipboard payload preservation.

## Independent Preview Dock reference

On the same stock executable and the three-line `chosen.txt` corpus, the child Dock control retired only the native Preview HWND. The original File Search HWND stayed native. The same launcher displayed an independent, 860 × 620 attached Preview with all three lines and the original highlighted match. Its own Pop Out created a new 862 × 652 native window with the same document while File Search kept its HWND. [Stock child Dock](egui/child-docked-preview.jpg)

A separate disposable profile enabled Window Search and Hide After Run, with both Paste Sequence shortcuts unset. The checked `win Character Map` Switch action foregrounded the owned target. The stock launcher remained registered but its window crop was outside the captured monitor. File Search and Preview stayed native. Dock on the exact Preview restored the same 1516 × 937 launcher, displayed the same document with its highlight, retired only the child and wrote `file-preview` as Docked while `file-search` remained Pop Out. The corpus hash stayed exact. [Stock hidden-launcher Dock](egui/child-docked-from-hidden.jpg)

The first GPUI candidate (SHA-256 `0D04D1082EC4C56D08608D16F01AE53EF2CD6FB8B6008E7FFBB84F9E0CDCFE60`) matched the independent 860 × 620 attached and 862 × 652 native Preview. From the visible and hidden launcher, Dock retired only the native child and kept the exact native File Search parent. The child's Pop Out returned the loaded document to a new native HWND. Docking the parent while Preview was attached retained both root frames, and the child's Pop Out still worked with the parent attached.

The same candidate lost the attached Preview on an unrelated launcher hide and reveal. The exact sequence attached Preview, popped out Hash, hid the launcher via the owned Character Map and revealed it by docking Hash. The old hide handler retired the former inline Preview instead of preserving the new independent document. [Before the visibility correction](gpui/child-visibility-before.jpg)

The final locked executable (SHA-256 `0B6E56AF324E9660EF9E30753B5D0F6C635380A70E090FE1F8778E993B65C70F`, over `dcb762c1f`) verified the same visible and hidden Dock, new native child, single retained match, exact parent ownership, and unchanged corpus. Hidden child Dock recorded `file-preview` as Docked while `file-search` remained Pop Out. Separately docking File Search kept the attached Preview and its exact loaded document. [Visible Dock](gpui/child-docked-preview.jpg) · [Hidden-launcher Dock](gpui/child-docked-from-hidden.jpg) · [New native child](gpui/child-reopened-native.jpg) · [Both attached](gpui/child-and-search-attached.jpg)

The unrelated Hash reveal retained the attached Preview. The same frame moved and resized after reveal. It popped out with the exact three lines and highlight, then docked to its previous attached position and saved 668 × 448 size. Its own size was the only utility geometry written. Immediately pressing Escape retired only Preview and left File Search and Hash open. The trace showed accessibility active without a panic, overflow, duplicate identity or App borrow conflict. Two late invalid-window messages occurred during rehosts without preventing the verified transitions. [After the unrelated reveal](gpui/child-visibility-after.jpg) · [Moved frame](gpui/child-moved-after-reveal.jpg) · [Resized frame](gpui/child-resized-after-reveal.jpg)

Locked `fast-dev` Nextest run `372d6b41-3486-45eb-b046-91f9487ceba5` passed all eight selected launcher tests. They cover exact child Dock and action receipts, a single mounted projection, preserved loads across action rotation, current visibility admission, stale focus return and checked copy payloads.

## Global and Directory form reference

The same stock executable used a separate 1516 × 937 dark fixture. Both Paste Sequence shortcuts were unset, Everything was disabled and the only configured Global root was the disposable `Global Only` folder. That folder, `Directory Alpha`, `Directory Beta` and the unselected `Outside Decoy` each contained one `scopecommon` match. The four corpus file hashes stayed unchanged.

Bare `fs` opened Filename and Global. `fs content` changed only the kind. The configured roots disclosure showed one canonical folder. No-root `fs content scopecommon` found `GlobalNeedle.txt` only. Switching to Directory left the authored root list empty and marked the previous result as needing a new search. The real Add folder picker Cancel kept that exact draft and previous result. Two successive exact folder selections populated independently removable roots. The same no-root typed query used both Directory roots and found only Alpha and Beta. Scope changes retained both entries. Removing Alpha and using Search found only Beta. A quoted explicit Alpha folder then replaced Beta and found only Alpha. Restoring Beta and popping out kept both roots and results, and Dock retired the exact native parent.

- [Stock Global root disclosure and mode-only selection](egui/scope-global-roots.jpg)
- [Stock no-root Global result](egui/scope-global-result.jpg)
- [Stock empty Directory draft](egui/scope-directory-empty.jpg)
- [Stock two-root Directory result](egui/scope-directory-two-roots.jpg)
- [Stock two-root native form and results](egui/scope-directory-native.jpg)
- [Stock explicit-root replacement](egui/scope-directory-explicit.jpg)

The previous GPUI executable from `6cefeb568` (SHA-256 `0B6E56AF324E9660EF9E30753B5D0F6C635380A70E090FE1F8778E993B65C70F`) used the same Global-only configuration and launcher dimensions. Its [initial form](gpui/scope-before.jpg) displayed one Directory input and no scope, root-list or folder picker controls.

The first locked GPUI candidate (SHA-256 `4A295B102FC06FFD72BB327D5634CE575C121E237BBE7F17D4533838E74483C1`) opened Filename and Global and resolved the one configured root. An explicit Content command found Alpha. Cancelling the real attached picker preserved Alpha and its result. Selecting Beta appended it, and Search found exactly Alpha and Beta. Toggling Global and Directory kept both roots. Removing Alpha and searching found only Beta. The quoted explicit Alpha command then replaced Beta and found Alpha again. Accepted draft edits clear the result projection and its action authority in GPUI. Stock keeps the previous rows visible with a search-again indication.

Pop Out retained both drafts and both results in the 762 × 592 native parent. The native parent's own folder picker opened and Cancel preserved its state. Dock retired that HWND and restored the attached session. The trace contained no panic, stack overflow, accessibility identity error, or App borrow conflict.

The first candidate's typed mode-only and no-root results were dropped by the launcher projection. The explicit-root command and the form Search button remained available. Locked `fast-dev` Nextest run `2b695066-ae74-4cd6-a18c-2a74b48b8131` passed all eight selected cases on that source, including the worker projection and parser, but had no normal launcher composition case for the new actions.

The corrected locked candidate (SHA-256 `7062F44D15035BAC6379D3363229670A52134DA6DB23A698909740436EA13FE1`) passed the paired typed workflow. Bare `fs` began in Filename and Global. Typed `fs content` selected Content without changing the scope or starting a search. No-root `fs content scopecommon` first returned only GlobalNeedle. After switching to Directory, real picker Cancel left the draft empty, and two successive picker selections authored Alpha and Beta. The same no-root command returned those two results only. Picker Cancel preserved the completed rows in both hosts. Dock retired the exact native window and kept the form. Switching to Global and back retained both roots. Removing Alpha and submitting found only Beta. The quoted explicit command then replaced Beta and found only Alpha. In a new native host, selecting Beta and submitting found both files again before the second Dock. The diagnostic trace contained none of the crash, recursion, accessibility identity or borrow failures checked in the first candidate.

- [Bare Global Filename](gpui/scope-global-filename.jpg) · [Mode-only Content and Global disclosure](gpui/scope-global-roots.jpg) · [No-root Global result](gpui/scope-global-result.jpg)
- [Empty Directory draft](gpui/scope-directory-empty.jpg) · [No-root Directory result](gpui/scope-directory-two-roots.jpg) · [Attached picker Cancel](gpui/scope-picker-cancel.jpg)
- [Native Directory result after Cancel](gpui/scope-directory-native.jpg) · [Explicit-root replacement](gpui/scope-directory-explicit.jpg) · [Native picker acceptance and Search](gpui/scope-picker-native-accepted.jpg)

The corrected build completed in 2 min 07 s. Locked Nextest run `8ee475d7-de85-49a9-b0de-13fb89892411` passed all six targeted launcher cases, including Exact Match composition accepting the real stock rows and rejecting forged ones. Both late native-window retirement messages (`0x80070578`) occurred during successful Dock transitions. All four original corpus hashes matched at cleanup.

## Stock result refinement and common request flags

The stock executable and isolated scope fixture above supplied these references. The attached Content search first completed with two Directory matches. Alpha was selected, and then a third matching file was created in the already searched Alpha folder. Entering `BetaNeedle` in Filter hid Alpha and exposed Beta while the completed total stayed at two. Entering `DefinitelyAbsent` hid every row. Clear restored the original Alpha selection and left the completed total at two. Only submitting Search again found the third match. [Beta only](egui/refine-beta.jpg) · [All hidden](egui/refine-hidden.jpg) · [Clear restores Alpha](egui/refine-clear.jpg)

In the isolated Global scope the uppercase term `SCOPECOMMON` initially matched the single lowercase result. Toggling Case-sensitive marked the completed rows as needing Search again. Submitting gave zero results. With case sensitivity off, a new disposable `.HiddenScope/HiddenNeedle.txt` matched only while Include hidden was enabled and Search was explicitly submitted. The visible file appeared in both runs. The temporary fixtures were removed and the four original corpus hashes matched. [Case-sensitive draft](egui/option-case-draft.jpg) · [Case-sensitive result](egui/option-case-sensitive.jpg) · [Include hidden enabled](egui/option-hidden-on.jpg) · [Include hidden disabled](egui/option-hidden-off.jpg)

### GPUI refinement replay

The first locked refinement build took 7 min 42 s (SHA-256 `D434E461713912725F72AA1F13BA33F4163BE841C60755E1CFE91532DC2CCFE7`). The candidate selected Alpha from the completed two-root search and then used the same disposable late file. The Filter reduced the projection to Beta alone and then zero rows while keeping the backend total at two. Pop Out retained the zero-row projection. Refocusing Filter and pressing Ctrl+Z restored `BetaNeedle` and Beta without starting a search. Dock kept that projection, and Clear restored Alpha and its exact actions. A fresh Search then found LateNeedle as the third result. The candidate initially focused the Search field after each rehost. [Beta only](gpui/refine-beta.jpg) · [All hidden](gpui/refine-hidden.jpg) · [Native retained filter](gpui/refine-native-hidden.jpg) · [Native Undo](gpui/refine-native-undo.jpg) · [Clear restores Alpha](gpui/refine-clear.jpg) · [Explicit Search finds LateNeedle](gpui/refine-search-again.jpg)

In the same candidate the Case-sensitive and Include hidden session values applied on the next Search. Native Pop Out kept Include hidden enabled while the next Search found the hidden fixture. Dock and the no-root command with Include hidden off returned only the visible file. The first candidate rendered the two toggle labels without visible indicators. [Initial case-sensitive result](gpui/option-case-sensitive-before.jpg)

The corrected locked build took 49.21 seconds (SHA-256 `DB78D845DAB81CE9375CD08297D1F55F515D0418602E6E4463CBA45B041ADA29`). The checked and unchecked boxes were visible, and Tab showed the focus ring. Space toggled Include hidden. The visible Case-sensitive flag produced zero matches for the uppercase term, and the visible Include hidden flag survived Pop Out and produced both matches. Dock and the same typed command with the flag off found just the visible file. The File Search settings subtree stayed unchanged. [Case-sensitive draft](gpui/option-case-draft.jpg) · [Case-sensitive result](gpui/option-case-sensitive.jpg) · [Keyboard focus](gpui/option-keyboard-focus.jpg) · [Native Include hidden](gpui/option-hidden-on.jpg) · [Include hidden off after Dock](gpui/option-hidden-off.jpg)

The corrected status distinguishes results returned by the backend from rows shown by Filter. Refinement that kept the exact selected row also kept its independent Preview loaded. When the filter hid that row, GPUI retired its dependent Preview and revoked the row's actions. The trace recorded one late invalid-window message during the successful native Dock. All four original corpus hashes matched after removing the disposable fixtures. [Preview kept for a visible selection](gpui/refine-surviving-preview.jpg) · [Preview retired when the selection is hidden](gpui/refine-hidden-selection-preview.jpg)

Stock instead kept the loaded Preview when Filter hid the source row and disabled that row's toolbar actions. Stock Clear results then closed Preview and reset Filter while preserving the query and roots. The [ordinary result-actions checkpoint](#stock-ordinary-result-actions) resolved the Preview lifetime difference. [Stock Preview retained after hiding its source](egui/refine-hidden-selection-preview.jpg)

Locked Nextest run `ac3f7dc4-bb2a-4779-bc74-c5ae4a215b09` passed 14 cases for shared Filename and Content matching, streaming and pagination, hidden rows, selection restoration, stale row rejection and the ordinary typed launcher route.

## Stock ordinary result actions

The same owned stock fixture opened a completed Alpha Content match with the toolbar Open button. The attached Preview showed its exact path and the three source lines with line 2 selected. A right-click on that match displayed the stock Content row menu. Filter then hid the selected source row and left the loaded Preview open. Clear results closed Preview, cleared Filter and selection, and kept the query and root in File Search. [Content Open](egui/actions-content-open.jpg) · [Content row menu](egui/actions-content-menu.jpg) · [Cleared results](egui/actions-clear-results.jpg)

By Filename, `Needle` returned the same exact Alpha file. Right-click displayed the Filename menu. After dismissing the menu and selecting the row, Enter opened a new Explorer window in the disposable Alpha folder with `AlphaNeedle.txt` selected. The exact newly opened Explorer and the test launcher were closed. [Filename row menu](egui/actions-filename-menu.jpg)

The first GPUI candidate took 1 min 23 s to link (SHA-256 `1ACE39EB6AD3290744D57146F47819768EAF95833A4A98385369925A757C7A33`). Toolbar Open and a double-click on the restored Content row loaded the exact Alpha Preview. Filter hid the selected row and disabled its actions while the independent Preview remained open. The same loaded document popped out and docked, and Return to Search closed it and focused the parent term. Clear results closed a loaded Preview, removed the Filter, and returned File Search to Ready while keeping the query and Directory root. The ordinary Filename Enter action on a focused row selected the exact Alpha file in a new Explorer window. [Toolbar Content Open](gpui/actions-content-open.jpg) · [Preview remains attached](gpui/actions-preview-retained-while-refining.jpg) · [Native hidden-source Preview](gpui/actions-hidden-source-native-preview.jpg) · [Return to parent input](gpui/actions-hidden-source-return.jpg) · [Clear results](gpui/actions-clear-results.jpg)

All nine focused tests passed in run `2a19ed44-3a87-4ef3-abee-ceb5057f46d1`. Native replay found that selecting an unselected Filename row moved it downward because the selected-path details appeared above it. The first click therefore relocated the row and the double-click did not reach Open. The corrective layout keeps the current rows at stable coordinates while still showing the selected path.

The final locked build (41.26 seconds, SHA-256 `AAB8A16A5FAB265671700F3F42EDA58E750B45041B433DC9A62D6E1EC99D8591`) passed double-click from an unselected Filename row and opened the exact disposable Explorer folder. Double-click from an unselected Content row loaded Alpha's exact Preview. In native File Search, toolbar Open launched the independent native Preview. Refining away the source kept that HWND alive. Clear results retired that exact child, reset Filter and retained the authored Directory search. The final trace showed accessibility activation and no panic, stack overflow, duplicate identity or App borrow failure. Nextest `31501328-92f7-4661-9dac-12a9c7e5db37` passed all five targeted launcher cases after the layout correction. [Stable Filename row](gpui/actions-filename-stable.jpg) · [Content double-click](gpui/actions-content-double-click.jpg) · [Native Open](gpui/actions-native-parent-open.jpg) · [Native Clear results](gpui/actions-native-clear.jpg)

## Stock row menu clipboard reference

The isolated Content fixture used two distinct files. Alpha was selected before right-clicking the second result, `Beta Ω Menu.txt`. Copy matching line, Copy filename and Copy full path all matched the second row's expected clipboard payload exactly, including the line's original tabs and trailing spaces, Unicode filename and original display path. The comparison emitted pass/fail only. The clipboard backup held a live OLE data object that became unusable after replacement. Its restore check failed and left the Windows clipboard empty. The user's previous text was not recorded. Future text replay must capture the original Unicode string by value and retain it in memory until a verified restoration, or leave the clipboard unchanged if the original format cannot be reproduced.

The first locked GPUI menu candidate (SHA-256 `A866E9993CF7254C9ECA4DC9626B1B227915ADD1B89941A8CED588C87ADEA76D`) matched Beta's complete line in the attached menu after Alpha had been selected. The native menu copied Beta's exact Unicode filename and original full path. Escape dismissed each menu without closing File Search. The replay started with the clipboard empty. Cleanup returned it to that exact starting state and verified it. The Filename menu opened Hash with the exact Beta path and produced its independently verified SHA-256 digest. An exposed row menu remained usable with Hash in front. Stock raises File Search when right-clicking an exposed background row, and this initial candidate left its parent behind Hash. [Attached Content row menu](gpui/row-menu-content-attached.jpg) · [Native Content row menu](gpui/row-menu-content-native.jpg) · [Filename row menu](gpui/row-menu-filename-attached.jpg) · [Checked Hash handoff](gpui/row-menu-exact-hash.jpg) · [Stock raises File Search](egui/row-menu-raises-frame.jpg)

All six focused tests passed in locked run `27087455-fb54-41a6-ba61-f99fe1f652eb`. The two row-menu cases passed again in `2d5bb72b-6526-4217-bbad-b5f0df4a3337` after removing an unnecessary mutable test binding.

The final locked executable linked in 52.55 seconds (SHA-256 `20AB87C2ECE1110A204B56769D87F20083120575F10071837E0BB44CD5F39361`). A right-click on Alpha's exposed row raised the exact attached File Search frame above Hash while the separate Hash session kept its Beta input. Clicking Filter dismissed the menu and left only Beta in the projection. The three focused menu and workspace cases passed in `ab11ec07-3a64-42c3-bcb9-dbd473c2c4e0`. Both disposable fixture files matched their original bytes before cleanup. [Final attached right-click stacking](gpui/row-menu-raises-frame.jpg)
