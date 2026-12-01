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
