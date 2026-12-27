# MultiManager visual evidence

GUI ID `multi-manager`. Captured November 29, 2026 local time on Windows, with the dark theme and the matched 1516 × 937 physical-pixel launcher baseline. The captures use the same display scaling and the same attached presentation.

## December 5 paired workspace chrome

Both frontends ran locked artifact `37D939CB193EA95A5FD6DAA5F48BE0151278E0A1C08DC76088806ADBEAF0813C` on the same display, with dark 1516 × 937 launcher windows and copies of the same three-member workspace and empty binding array. Runtime MultiManager, automatic reconnect, Auto-save, Save on launcher exit, and both Paste Sequence shortcuts were disabled. Search opened the same workspace in each frontend. Pointer activation expanded the workspace. Workspace and binding bytes matched across the two profiles after the replay.

The stock toolbar entered at (17, 47) in a 352 × 420 frame. The GPUI frame entered at (29, 157) at 430 × 420. Stock centered the title between disclosure and Close, included a workspace section description, displayed the workspace as a compact disclosure with a tone, and exposed the expanded authoring group under a Workspace heading. The stock bare query exposed nine MultiManager commands. The current GPUI bare query exposed Open and Restore, with the other commands still requiring more specific queries. [Stock toolbar](egui/dec05-toolbar.jpg) · [Stock expanded](egui/dec05-expanded.jpg) · [GPUI baseline toolbar](gpui/dec05-before-toolbar.jpg) · [GPUI baseline expanded](gpui/dec05-before-expanded.jpg)

Locked candidate `84A307C2F9B1C898AE9958E84601DAF9C237A0B7B206ABA2815F1C68EBC95812` centered the title in a 42-pixel active strip, moved the disclosure to the left, used a Close glyph, and restored the stock workspace guidance. A pointer click collapsed the frame, Enter expanded the same frame, the workspace disclosure opened the same row, and Close restored Search focus. Both fixture hashes matched the baseline. Frame placement and sizing, toolbar wraps and enablement styling, status and workspace-row presentation, and bare-query results remain open. [Corrected toolbar](gpui/gpui-corrected-toolbar.jpg) · [Corrected expanded](gpui/gpui-corrected-expanded.jpg)

### Search command list

Locked candidate `ED227FD0D27C91DDAC3352833C01D199EFF16CB9B3D6D02A13DD994E15FB2C97` uses the installed MultiManager provider shared with egui. Bare `mm` showed all nine commands in the stock order. Pointer activation opened Settings from the second row and Cancel returned to Search. Extending the query to `mm restore` left only Restore Bindings. Activating it reported zero restored and zero skipped. The fixture hashes matched the stock profile. The corrected Windows runner passed all 16 selected cases, run `24764dc0-deee-4ed4-a166-5c55ea297def`. [Stock bare list](egui/stock-search-bare.jpg) · [GPUI bare list](gpui/gpui-search-bare.jpg) · [Partial Restore result](gpui/gpui-search-restore.jpg)

### Workspace disclosure, scrolling and member edit

The shared workspace display label now supplies both frontends. GPUI shows the stock-style compact disclosure, status accent, save indicators and Workspace heading. In Windows candidate `26EA698AC305ADF0E627FB18CC99DD445C1554991B292BC7893FD93507BD5AAC`, clicking the workspace opened it, Enter collapsed it, and Space reopened it without changing focus. Dragging the grip brought the GPUI frame to 352 × 330 while the launcher stayed 1516 × 937. Both frontends scrolled their expanded content independently under a fixed title. Stock stayed at 368 × 420 during the attempted resize. Its inline member card and the GPUI member controls still differ in order and density. [Stock body after scrolling](egui/stock-workspace-scroll.jpg) · [GPUI disclosure](gpui/gpui-workspace-expanded.jpg) · [GPUI compact scrolling](gpui/gpui-workspace-scroll.jpg)

Opening Edit window 3 in the compact GPUI replay initially aborted with a duplicate accessibility node ID. Locked artifact `C9FB6CA4951C2E039C18FAE5981C2C93BAC5554240F3ABC513F19DED0D1935E3` scoped each field individually. The exact resize, scroll and opening sequence succeeded. Tab moved from Alias to Home X, typing changed 1070 to 10709, and Cancel returned to the saved workspace draft. The workspace and binding hashes matched the stock fixture after shutdown. The corrected runner passed 15 selected MultiManager tests before the field identity fix, run `252040ee-0284-4b0b-8027-08503c45006b`. The final artifact passed the locked build and native regression. [Edited field before Cancel](gpui/gpui-member-edit.jpg)

### Attached placement and toolbar

Locked candidate `C8C597244E723D6AFB57FA3D87B3978F22A10019D23976F58E562E61C5439CC9` used the existing launcher-client placement model. On the matched 1516 × 937 fixture both frontends opened at (17, 47), 352 × 420. Expanding the workspace brought both to approximately 368 × 420. GPUI's 28-pixel toolbar controls now wrap into the same main groups at both widths. In the compact state, stock wraps the last-hotkey value within its status and GPUI wraps the whole status to the next line. That leaves a visible vertical offset below the compact toolbar. The smaller GPUI Close glyph, disabled command appearance and different expanded member form remain visible. [Aligned toolbar](gpui/gpui-aligned-toolbar.jpg) · [Aligned expansion](gpui/gpui-aligned-expanded.jpg)

Dragging the GPUI grip added 55 pixels of width and 43 of height. Right added another 16 pixels without moving the frame, and collapsing the workspace row kept the manual dimensions. The fixture hashes matched after shutdown. The locked build passed and the corrected runner passed both selected MultiManager mount cases, `7df050f2-b22a-44de-9883-75ef4e406017`. [Manual size after collapse](gpui/gpui-aligned-resized.jpg)

### Numbered member cards

The locked member-card candidate `237F57C27C63A2AB0A36F04AB8B3D7DC5C11F0259F11CD4B6A0A861EEAAF47C2` grouped each saved member under the stock Window heading. Alias, HWND, metadata and Home and Target values replaced the previous debug string. The first implementation reproduced an accessibility crash because the two geometry labels shared a call-site ID. The corrected candidate passed Windows workspace expansion, scrolling to Window 1, opening the exact member's editor and Cancel. Workspace and binding hashes matched after exit. Inline field editing, detailed binding status and member action density remain open. [GPUI member card](gpui/dec05-member-card.jpg) · [Stock member card entry](egui/stock-workspace-scroll.jpg)

### Editing inside a member card

Locked Windows candidate `F74233DD4798BF6E25A33ABBA2198AC236F0768BE99A1F431EC9EBEA369BB988` keeps the checked member editor inside its numbered card. On the matched dark 1516 × 937 fixture, opening Window 1 preserved the scroll position and neighboring card. Typing an alias and choosing Cancel discarded the edit. Reopening and selecting Swap Home / Target and Apply updated the workspace draft, with the workspace file hash still matching the seed. Toolbar Save persisted only Window 1's two swapped rectangles. The binding file stayed byte-for-byte unchanged. All 18 selected tests passed in corrected Nextest run `c9d2b0d3-7d06-4a8c-87a7-a159048e0850`. Stock fields are directly editable, while entering GPUI's checked inline editor still requires an explicit action. [GPUI inline draft](gpui/dec05-inline-editor.jpg) · [Stock member card](egui/stock-workspace-scroll.jpg)

### Direct Alias and geometry activation

Locked Windows candidate `2AF6BB47CFF098C97FB6D128A8D2053EC4E771DDA35DFD66962C3E22A8882A0C` removes the separate Edit window button. On the matched dark 1516 × 937 launcher, clicking Home Y put focus in that field in place. Typing, Apply and toolbar Save persisted only Window 1's Home Y change from 450 to 4501. Window 2's Alias entered its own card editor and accepted Cancel. The bindings file was byte-identical. The 18 selected cases passed under corrected Nextest run `72768ab3-d5e4-41fc-ab6a-ec376ba2db69`. Stock applies edits to the workspace draft as the fields change and supports drag values. GPUI still presents Apply and Cancel for the member draft and uses text input for geometry. [Direct Home Y draft](gpui/dec05-direct-home-y.jpg)

### Member geometry drag

Locked candidate `3413D64CE3D935AAC55778F04CA413D29592F714E5FEA04D5D5BB8382A5F4AB2` reuses the stock-style integer drag behavior for in-card Home and Target coordinates. In the matched Windows fixture, dragging the idle Home width control 35 pixels changed 420 to 455. Clicking Home Y still selected the value for direct entry. Apply and toolbar Save persisted only Window 1's Home width, and the bindings file matched the seed byte for byte. All five focused member and numeric drag tests passed in corrected Nextest run `4fd846a0-bd9d-4a60-ae5a-5491f5736336`. GPUI still requires Apply to merge the member edit into the workspace draft. [GPUI Home width replay](gpui/dec05-home-width-drag.jpg)

### Live member edits before workspace Save

Typing into the checked member editor now updates the workspace draft immediately. Windows replay changed Home Y and used toolbar Save while the editor was still open. The first replay exposed that programmatic drag updates did not emit the text-change event. Locked candidate `3A02AE7EE6079D969BE1400D3E4ADE6F14E2A81E991ACBE12919A49B82C3E099` connects drag to the same checked draft path. A drag alone changed Home width from 420 to 455, marked the workspace dirty and enabled Save while the member editor was open. The workspace file retained its seed hash up to Save. After Save, only Window 1's Home width differed and bindings matched byte for byte. Corrected Nextest run `8ba60d6f-b9a7-4a48-87ea-34ce4c8b7d32` passed all 18 selected cases before the final drag wiring. The final artifact passed the locked build and exact Windows drag and Save replay. GPUI retains Done and defers automatic persistence while a member edit is active. [Dirty workspace before Save](gpui/dec05-live-drag-dirty.jpg)

### Auto-save with a member editor open

Locked Windows candidate `96DE9EDB896C7B7C42E5BFED44E625D79A6B03FE44B7D325D8EBF54176787E5C` used the matched 1516 × 937 fixture with Auto-save enabled and Save on launcher exit disabled. A 35-pixel width drag persisted Window 1's Home width as 455 while the editor remained open. A subsequent typed Home Y value of 456 persisted with that width, still before Done. Neither write used the toolbar Save. All other workspace data and the binding bytes matched the seed. The success message can move the scrolled card vertically. Overlapping worker acknowledgement and a later edit were handled in code and were not forced during this replay. All 18 selected tests passed in corrected Nextest run `b19e371e-b87f-4a04-bf50-b17be6e95c1c`. [Open editor after both writes](gpui/dec05-member-autosave.jpg)

## Empty workspaces

Bare `mm` opens **Open MultiManager** in Search. The disposable profile used isolated, initially absent workspace and binding stores, with automatic reconnect, runtime MultiManager, autosave, save on exit, and both Paste Sequence shortcuts disabled. No real workspace data or window identities were used.

- [egui reference](egui/empty-workspaces.jpg). The locked Windows artifact was built from `964c9bde4` with the Saved Pads fix `61205089` applied. SHA-256 `653768D8743ED907383D48644DE7CCD3B77DB1C992FEA2AAD7B35B2DF285DD9B`. The attached frame is approximately 352 × 420 physical pixels. The compact wrapping toolbar precedes the Workspaces heading and contains workspace, snapshot, reconnect, refresh, placement, recapture and expansion controls.
- GPUI at `0de3ce11` exited with a main-thread stack overflow after selecting the same stock Search result.
- [GPUI replay](gpui/empty-workspaces.jpg). The locked Windows artifact was built from `4b9481c49` with this checkpoint applied. SHA-256 `6F730BDBBFFF6A57E142B7A7A4DDA113E265F002310389A682DB8C9D3A6109E4`. The attached frame measures 352 × 420 physical pixels. Six compact toolbar controls wrap ahead of Workspaces, and the title bar owns Close. Restore HWND Snapshot is still a separate Search route. Refresh Titles, Refresh Desktops and Recapture All remain open in this capture.

The same candidate rendered a synthetic workspace after Add Workspace. Details and the title-bar Close remained reachable. Close requested confirmation and Discard retired the frame. No workspace or binding store was saved.

The November 30 Windows replay used the locked build from 518129b9a with the Expand All change applied (SHA-256 A53D9AE67E763CE02253A80E4E370CD2EE4C412055873B53182656C6A27C59F5). Two synthetic workspace cards exposed their details after Expand All and hid them after Collapse All. Both drafts were discarded.

## Empty snapshot restore

The November 30 Windows replay used the same matched launcher geometry and attached dark presentation. Both isolated stores contained empty arrays. The locked artifact built from `de9ef5a76` with the restore-toolbar change applied had SHA-256 `EFAA0C15A365778A404DC923010963418056A3B22E8380C7A5419C5DD755D24A`. Bare `mm` exposed Restore HWND Snapshot immediately after Save HWND Snapshot. Both the toolbar button and the original `mm restore bindings` Search result reported zero restored and zero skipped. Both fixture hashes were identical before and after. No HWNDs were inspected. [GPUI restore result](gpui/empty-snapshot-restore.jpg)

## Workspace save status

The November 30 Windows replay used the locked artifact built from `a29131491` with the toolbar status applied. SHA-256 `9A5ED0CBAB1B12669B8C5B25498A69C231D13C4F2BBB5D000101EA3EE6CEC361`. The isolated workspace catalog showed Saved at open and Unsaved changes after Add Workspace. Save persisted the one synthetic workspace and restored Saved.

## Virtual desktop binding

In a separate clean-close replay on the stock-width artifact, dragging MultiManager to 352 × 300 left the launcher root at 1516 × 937. The floating frame's Close retired it and returned focus to Search. Without clicking Search, End and typing changed `mm` to `mmx`. Backspace restored `mm`, and reopening MultiManager in the same launcher restored its compact frame rectangle.

The same stock-width GPUI artifact reached its 352 × 300 minimum by dragging the attached resize grip. Wheel scrolling reached both capture actions, member controls and the desktop row within the fixed title bar. The [minimum-size selector capture](gpui/minimum-desktop-selector.jpg) shows the saved Desktop 2 and all three choices in the dark 1516 × 937 root. Down and Enter staged Desktop 1. The floating frame's Close opened a discard review, and Discard preserved the exact previously saved workspace-file hash.

The current [GPUI selector capture](gpui/desktop-selector.jpg) uses the bound Desktop 2 fixture on the locked candidate over 8184a30f1 (SHA-256 9259E6651D325EB93B26EC06A5CE3F3814EB8FDAA67CE3B6DA447D5485622271). The 430 × 420 default attached frame matches the stock proportions on the dark 1516 × 937 Windows root. The wider frame keeps Rotate alongside workspace authoring, and both capture actions sit on the same row below the desktop controls. The existing compact resize floor remains 352 × 300. The locked build completed in 23.14 seconds.

The compact GPUI selector replay used the same saved Desktop 2 fixture as the stock screenshot. The locked candidate over c00340ca2 built in 30.21 seconds (SHA-256 2CD90B0A93D3DBB811C9C7AF75063AE00119CC4926C2E39981C4F0558873C590). At the default 352 × 420 attached size, Hotkey and Edit hotkey share one row. The current desktop, Clear, and Bind / rebind share the next row. The selected desktop is marked in the open menu. Escape closed the selector, and Edit hotkey opened the expected workspace editor and accepted Cancel without saving.

On the same locked artifact, a keyboard follow-up opened the selector, pressed Down twice and Enter, and produced an unsaved Desktop 2 binding. The workspace hash stayed unchanged until Save. Stock egui opened a separate copy of the saved workspace and resolved that same binding to Desktop 2 after Refresh Desktops. The [stock selector capture](egui/desktop-selector.jpg) shows the three choices with Desktop 2 already bound, alongside the matched GPUI capture below. Both use a dark 1516 × 937 launcher root at the same Windows display scale. The stock attached frame measured approximately 430 × 420. No desktop switch was issued.

The November 30 corrected GPUI candidate built over `eac0d15d2` with SHA-256 `4B0255C2FB641A7D6DF24FDC38696C5F4F8BCFEFD4138D66D2CB25587A483C7E`. The dark 1516 × 937 Windows root held the default 352 × 420 attached MultiManager frame. The `mm` route, Refresh Desktops and expanded synthetic workspace exposed the compact **Bind / rebind…** menu in the same control group as the [stock expanded workspace](egui/expanded-workspace.jpg). The selector showed three live desktop choices without resizing. Selecting Desktop 1 marked the draft unsaved and Save persisted an exact desktop ID. Escape dismissed the selector without changing the saved binding. Clear and Save restored the original workspace-file SHA-256. Both Paste Sequence shortcuts and MultiManager runtime were disabled in the fixture. The replay edited the saved binding without switching desktops.

The November 30 locked Windows artifact built from `0e348d427` with the virtual desktop authoring change had SHA-256 `BF96BAC9CA1A359FFB5B50C3827AE580A3F5C1B82A96374C94816BF983377315`. Refresh Desktops discovered three live desktop choices. In the resized attached frame, binding the synthetic workspace to Desktop 1 marked the draft unsaved. Save wrote a desktop ID to the isolated workspace store. Clear followed by Save removed the binding from the store. No desktop switch was issued. That earlier GPUI candidate exposed the desktop choices as buttons in the expanded workspace, where egui uses a selector. At the compact default size the initial replay needed a resize to reach the desktop choices. Compact scrolling remains open.

## Compact workspace scrolling

The locked Windows artifact built from `5b5d261b2` with the body sizing fix had SHA-256 `8F6248B4B9BAEB9472C3A6346A5ABC40123A6D23C652AB1AAE9B3CDBD67A1719`. At the default 352 × 420 attached size, the mouse wheel exposed the desktop choices, the Desktop 1 button updated the synthetic draft, and scrolling up returned to the toolbar. The fixed title bar opened the discard confirmation. The draft was discarded. [GPUI compact replay](gpui/compact-workspace-scroll.jpg)

## Owned window capture, reconnect, restore and placement

The November 30 Windows replay used the locked `194654e8f` artifact with SHA-256 `8F6248B4B9BAEB9472C3A6346A5ABC40123A6D23C652AB1AAE9B3CDBD67A1719` and the isolated workspace and binding stores. Capture Active Window reported readiness. A synthetic Enter was sent after verifying that the disposable Windows Forms target owned the foreground. GPUI added one draft member and the store remained empty of members until Save. Save persisted the fixture title and executable with 420 × 240 Home and Target rectangles.

Reconnect Windows matched one window. Save HWND Snapshot wrote exactly the fixture HWND, and Restore HWND Snapshot reported one restored and zero skipped. The fixture was moved away from Home with the native window API. Send All Home returned it to the exact saved native rectangle. Both owned processes were closed. The replay used one window on the current desktop. Physical key timing, multi-window queues, cross-desktop placement and failure cases remain open.

## Live window title refresh

The November 30 locked Windows artifact built from `bc26e4373` with Refresh Titles applied had SHA-256 `12E9D32892DE70D6F7B410CCFF4A6C33ECB5582C8FE5A2BCFD5F809AB690656B`. Reconnect matched the disposable Windows Forms window. After changing its native caption, Refresh Titles reported one live title and the expanded member showed the new caption. The toolbar stayed Saved and the workspace file hash was unchanged.

## Per-member recapture

The November 30 locked Windows artifact built from `35ccb7be7` with the per-member recapture change had SHA-256 `9D4703D6BB034C9DE89C6C8AEDC5E9FB0755D70F81564B49872387D3E3E1732C`. In the compact attached frame, Recapture window 1 armed the checked hook. Synthetic Enter was sent only after confirming the owned replacement window was foreground. The draft still contained exactly one member and the store retained the original title until Save. Save persisted the replacement title and preserved the original alias and Home and Target rectangles. Recapture All and queue skip and cancellation remain open.

## Recapture All queue

The November 30 locked Windows artifact built from `afb63f34b` with Recapture All applied had SHA-256 `637E9E31A5377C86935D85151183A571826EEA029A06D6179596BEA4308B5E9C`. The disposable workspace contained two missing members. With the owned replacement window in the foreground, synthetic S skipped the first member and synthetic Enter recaptured the second. Saving persisted exactly two members. The first retained its original title, and the second kept its alias and gained the replacement title. A second queue ended on synthetic Escape and the workspace remained Saved. The queue displays the capture controls and key guidance. A per-member progress label and Capture Multiple Windows remain open.

## Capture Multiple Windows

The November 30 locked Windows artifact built from `ed243f97f` with multiple capture applied had SHA-256 `844428F10FD11B88AFA334D1B23E12CE751A16CAA7A5B92432C69230F49BA685`. The workspace card started a single multi-capture workflow. Synthetic Enter was delivered after verifying foreground ownership for each of two different disposable windows. Synthetic Escape finished the session and kept both accepted members in the draft. The on-disk store retained its original two members until Save. Save appended Alpha and Beta in capture order.

The locked Windows build from `e02b6f579` with queue progress applied had SHA-256 `44DB84576A59BDC976FE1BC2B5B692E1519A4ACAF72619AA6A3C2CE277273588`. With four disposable members, the queue identified the first workspace member and its position. Synthetic S advanced the visible prompt from 1 of 4 to 2 of 4 and displayed the second member alias. Escape removed the progress prompt and the workspace stayed Saved.

## Checked member deletion

The November 30 locked Windows build from `b70caa38d` with member deletion applied had SHA-256 `6A3C7A6907451F3CA21ABB7D043D13BC605B1A160871AEA96C9911D524D4EB37`. The four-member fixture expanded with four distinct accessibility actions. Delete window 2 named the second member and its workspace. Cancel preserved all four. Confirm removed only the named member in the draft. The isolated store still had four members until Save, which persisted exactly the other three in order.

## Workspace hotkey authoring

The locked Windows artifact built from `dd2dd5e93` with the workspace hotkey editor had SHA-256 `40E53B72286C4EDF8276302D341C0B262CA0DB69C2E22E8DD58B0FADF8A88D9B`. In the disposable workspace, Set remained disabled when the key field contained Ctrl+F10. Selecting the Ctrl modifier and entering F10 produced the valid Ctrl+F10 draft. Save persisted the typed hotkey. Reset and Save cleared it again. The workspace runtime was disabled for this authoring replay.

## Member ordering

The locked Windows artifact built from `1f14eecf0` with member ordering applied had SHA-256 `FACDCD3DF8CA1A42D65C1210F1786F075954428DE91284FAE32CD37FE005291F`. The three-member workspace exposed Move Up and Move Down with the outer boundaries disabled. Moving the first member down exchanged the first and second members in the draft. Save persisted the new order and preserved the third member.

## Capture exclusion settings

The locked Windows artifact built from `e72d1d018` with the capture exclusion checkbox and isolated frame render applied had SHA-256 `8FFE0C1D1E804F98F6790B9154D17BBF7A4DE894548256294EF29DC4A6526C8C`. The stock `mm settings` route opened the attached form. Unchecking Ignore launcher window on capture and saving persisted false while preserving the existing Auto-reconnect and runtime choices. Rechecking and saving persisted true. Bare `mm` opened the workspace from the settled form. This replay verified the setting and handoff. It did not arm a capture with the launcher as target.

A second Windows replay on the same artifact verified the capture behavior in both modes. With exclusion enabled, synthetic Enter on the foreground launcher added no member. After changing the setting and saving in the same process, synthetic Enter on that same foreground launcher added exactly one draft member. Discard restored the original three-member workspace, and the exclusion preference was saved back to enabled.

The same locked artifact also saved the option in a disposable profile with a legacy positional MultiManager settings array. The attached form acknowledged the save, and a comparison of all eleven slots showed that only slot 10 changed. The original disposable settings file was restored byte-for-byte after exit.

## Capture Home and Target

The locked Windows artifact built from `c9db6d1d1` with member geometry capture had SHA-256 `E89403A4FF76B98D2A35140B9695E5689BD7069F86E0066982B895CEF39B8087`. Reconnect found the owned Alpha window. Capture Home read its native rectangle at 780,450. After moving the fixture, Capture Target read 900,510 in the same draft. One Save persisted both 420 × 240 rectangles on the exact member. The unrelated members remained unbound.

The focused Nextest run for positional MultiManager capture exclusion and startup reconnect passed both tests.

## Per-member Move Home and Move Target

The locked Windows build from `ef43266a3` with per-member placement had SHA-256 `5E78703CB0FFCD10C10A36E75C52162693A6C567748B06BA24A4507900298277`. Reconnect matched the disposable Alpha and Beta windows on the current virtual desktop. Alpha's Move Home set its native rectangle to 780,450 at 420 × 240. Move Target set it to 900,510 at the same size. Beta stayed at 1070,600 throughout. Both operations used the canonical saved member rectangles.

A second locked Windows build from `c0db8bc7a` with the exact-member control correction had SHA-256 `9F1A8CA7EBC07E0762E4D4528F2DB29A14219959B7EB349D00E8BBDD15768765`. With Alpha and Beta reconnected, Alpha exposed both actions, the unbound member exposed neither, and Beta exposed only Move Target. Beta lacked a member Home rectangle while its workspace had one. Both controls exposed the member number and name in accessibility. The fixture was restored after closing the launcher.

## Matched MultiManager Settings

The November 30 matched 1516 × 937 Windows captures use the dark theme, the exact `mm settings` Search route, an attached presentation, and relative synthetic source filenames. The [stock egui form](egui/settings.jpg) measures approximately 340 × 420 and came from the locked `7067372a3` artifact with SHA-256 `9F1A8CA7EBC07E0762E4D4528F2DB29A14219959B7EB349D00E8BBDD15768765`. The [corrected GPUI form](gpui/settings.jpg) measures 360 × 360 and came from the locked artifact with the layout change applied, SHA-256 `77254D8A79D3F043D75D57CA14B9B8CA03E47C07790F5DAF9674EA08F4EF0157`. The narrower form uses the stock path labels. Both checkbox states are visibly distinguishable. An unsaved change was cancelled with the Cancel button and the file retained the original preference. The first Escape replay was inconclusive because Windows reported Shift held. After clearing the stuck modifier, plain Escape on the unmodified `753fd317a` locked build (SHA-256 `0A29B3CBB46178EF037CD20746B80208D18DA06AA3C1DB486E94DFF31B5FD9C8`) cancelled the unsaved checkbox change, closed only the form and preserved the exact Search result. Runtime enablement, polling, autosave, save on exit and remaining stock controls are still open.

## Matched expanded workspace

The stock Windows capture uses the locked `753fd317a` launcher, SHA-256 `0A29B3CBB46178EF037CD20746B80208D18DA06AA3C1DB486E94DFF31B5FD9C8`. Both run at the same scaling in the 1516 × 937 physical-pixel launcher, dark theme. Bare `mm` followed by expanding the workspace opens the attached view of one saved synthetic workspace with three non-running test members and runtime disabled. No action changed the workspace.

- [egui expanded workspace](egui/expanded-workspace.jpg) at approximately 369 × 420. The summary acts as the disclosure control. Workspace authoring controls and the hotkey row appear first inside the expanded workspace.
- [GPUI expanded workspace](gpui/expanded-workspace.jpg) at 352 × 420. The locked build from `2da4c6112` with compact workspace cards applied had SHA-256 `123579CA90C624191A7229F7399F362DDA1BC78BD77847BDAB04F874EA227D59`. The workspace summary expands and collapses the card. The compact authoring controls, hotkey editor button, and desktop row now appear before capture and placement, within the default frame. Windows replay opened the hotkey editor without scrolling, cancelled the edit, and collapsed the card again. The image was refreshed with the Rotate authoring control in the locked build from `dc0399a7a` with the rotation change applied (SHA-256 `FD4DE1165C329BE5406E52230A807A52FEACFC2440A17AE459191E721794568E`). Windows replay toggled Rotate and verified Save persisted true, then toggled it off and verified Save persisted false. Live rotation and last-hotkey status remain open.

## Live workspace hotkey

The locked Windows artifact from `c57e5a809` with the hotkey poller applied had SHA-256 `51376DDCFE886910D7BA85673607E8E4822B0F51DDDC5BA373E7DC5167439467`. The owned profile enabled runtime with a 40 ms poll interval and a saved Ctrl+Alt+F10 chord. Two 120 ms synthetic chords with the workspace pane closed moved the owned window from 1070,600 to its saved Home at 780,450 and then Target at 900,510. With capture armed, the chord left the window in place. After cancelling capture, resetting the chord in an unsaved draft left the committed chord active. Save removed it and the next chord left the window in place. A new launcher process with runtime disabled also ignored the restored test chord. Both owned processes closed and the disposable workspace store was restored. Cross-desktop activation and live rotation remain unverified.

## Live rotation and last hotkey

With Rotate and the same timed chord saved, the `3a0e254eb` artifact rotated two owned windows between the exact 900,510 primary and 780,450 Home rectangles. The first chord placed Alpha in the primary slot and Beta at Home. The second exchanged them. Both remained 420 × 240.

The locked build with last-hotkey status applied had SHA-256 `679013AF773AF0D9278785940B3A27CA1B63EDA53BF6743899D1E04423C16257`. The toolbar initially displayed Last hotkey: none. After the next timed chord moved both fixtures, returning to the launcher showed Last hotkey: New Workspace. The replay inspected the refreshed UI after activation returned the launcher to the foreground. Both owned windows were closed and the profile restored.

## Live runtime enablement from Settings

The locked Windows artifact built from `e7c428c6f` with Enabled authoring applied had SHA-256 `4F024C247907F0E220B04FC2E01D8F0F0D374D15B1848D67F1CE8D82F543CC18`. The disposable profile initially had runtime disabled and a saved Ctrl+Alt+F10 chord. A 120 ms chord did not move Alpha. Checking Enabled and saving in the attached form activated the next chord in the same process and moved Alpha to its exact Home rectangle. Unchecking Enabled and saving again stopped the chord immediately. Capture exclusion and startup reconnect retained their prior values. The profile was restored after exit.

## Hotkey poll interval

The locked Windows build from `44f96d224` with interval authoring applied had SHA-256 `E97D88BD9F91C0B07061B9478698CAD779840EFB6462FFD7403E05B7324AEE69`. The attached Settings form rejected 9 ms with the stock 10–5000 ms range, then saved 75 ms without changing runtime enablement, startup reconnect, or capture exclusion. Saving 50 ms restored the disposable profile's original interval. The validation message pushed Save below the initial viewport, where scrolling exposed it. Runtime timing at the new interval was not measured.

The locked build from `0a782d2e6` with the fixed footer had SHA-256 `F6EAC66BCB95D650A35E6C6FA8ED5BAE48EC55C74B368A8EA8AC0EAC2D4B2CC8`. At 360 × 360, the validation message and both actions remained visible together. The form body scrolled independently to the interval field. After correction, the same visible Save position persisted 75 ms, and a subsequent save restored 50 ms.

## Recapture All from Search

The locked build from `d31544e43` with the Search route applied had SHA-256 `944D5855BCD450F61A6EFD412FA313DF69E8EEEDC39FD6D1442042AC09EB2374`. Selecting the exact stock `mm recapture all` result from a fresh launcher opened the retained workspace and armed the same queue used by the toolbar. The prompt identified the first of three synthetic members. Escape cancelled the queue and the workspace remained Saved.

## Save and Reload from Search

The locked Windows build from `d7dcc7158` with the Save and Reload Search routes had SHA-256 `AC5FED20304F234A2DA0770B6365E27EAA4511660128401DB5646251AD1A6336`. Adding a workspace and choosing exact `mm save` persisted a second workspace while preserving the original three members. Adding another workspace and choosing `mm reload` opened the checked discard prompt. Cancel preserved all three draft workspaces. Repeating Reload and confirming Discard returned to the two saved workspaces. The disposable workspace file was restored after exit.

## Save Bindings and Send All Home from Search

The locked build from `0acb606a8` with both Search routes applied had SHA-256 `D4B40D7C78DEFB56A7D1F29EFBD7E4ADDC6836B05D2E631108F8BF44032BF21D`. After Reconnect matched the owned Alpha window, exact `mm save bindings` persisted only its live HWND. Exact `mm send all home` moved Alpha to the saved 780,450 rectangle at 420 × 240 on the current desktop. The disposable binding file was restored and the fixture closed after the replay.

## Attached workspace collapse

The locked Windows artifact from `f65302284` with collapse applied had SHA-256 `6238D4BE7AD56A56D2171A1ED7B2AF6387E6EA0C772D1F03517DC77A4E707A0A`. MultiManager collapsed to a 352 × 36 title strip while retaining an unsaved workspace. Dragging the strip moved the frame from approximately (29,157) to (195,232). Expanding restored the 352 × 420 size at the new position and showed the same unsaved draft. Collapsing again and reopening through bare `mm` expanded the retained session. The normal Close and Discard flow retired it.

## Attached Settings collapse

The locked Windows artifact from `904ac8a7d` with Settings collapse applied had SHA-256 `8B5DC6534058A9A374CF5C468CDB85F3DB0B8912B7ED04B2FBE012F0AC2838CE`. In the disposable GPUI profile, changing the polling interval from 50 to 75 ms and collapsing the frame hid the form. Expand restored the field with the 75 ms draft. Collapsing again and selecting exact `mm settings` from Search expanded the same retained form. Cancel retired the form and the saved interval remained 50 ms. The frame's drag displacement was not measured.

## Checked workspace Auto-save

The locked Windows artifact from `83f6ebcd0` with workspace Auto-save applied had SHA-256 `5A03DC01653FB6005B7462D9FF8BDF87E30F7356753E70E78F260B89849C5628`. The disposable profile enabled the existing `auto_save` preference before launch. Add Workspace first showed Unsaved changes, then reported Workspaces saved without pressing Save. The canonical file gained one workspace and retained the original three members. Appending whitespace externally before another edit produced a reload-required conflict, retained the draft and preserved the external file's exact hash. The fixture was restored after exit.

The locked Windows artifact from `c4d74fe90` with GPUI Auto-save authoring applied had SHA-256 `E85D752533EBED5ABEEE32DCCF2D2D116A0385552AEA673B868B443BC9D86766`. Enabling the checkbox in Settings and saving persisted the preference. Add Workspace then saved automatically in the same process. Disabling the preference and reopening the retained workspace kept the next edit unsaved, with the file still containing two workspaces. A separate live replay confirmed only slot 3 changed in a positional MultiManager settings group. Both profiles were restored after exit. Binding Auto-save and Save on launcher exit remain open.

The standalone Nextest build for `positional_group_updates_only_auto_save_slot` was stopped during compilation to release the Cargo lock for native exit verification. The positional write was verified in the live replay above. The positional test subsequently passed under Nextest with the full `settings::store::multi_manager_paths` module path.

## Save on launcher exit

The locked Windows artifact from `cc93b2705` with workspace exit saving applied had SHA-256 `DB602034E516A8D87383B5738A8935C5B487E6A22B013696568B8A103409B93B`. In the disposable profile, enabling Save on launcher exit in GPUI Settings left Auto-save disabled. Add Workspace showed Unsaved changes. Alt+F4 saved the draft before closing the process. The canonical file contained two workspaces and retained the original three members. With an external edit on disk, Alt+F4 left the process and draft open, reported the conflict, and preserved the external hash. Disabling the preference restored the existing Save or discard guard and left the hash unchanged. The fixture was restored. Binding persistence on exit and frontend restart remain separate from this ordinary exit replay.

## Reconnect binding Auto-save

The locked Windows artifact from `a65a7f1f0` with checked Reconnect Auto-save applied had SHA-256 `9E641026CEC66D2D16E602EB4A89841B627561A7F38C231F87B2DF84ED7B2F1A`. With Auto-save enabled, exact `mm reconnect` matched one owned Alpha window and saved its exact HWND. A second workspace had no live match and its existing saved binding record was unchanged. After an external append to the bindings file, Reconnect reported that the file had changed and left the external hash intact. The disposable profile was restored after exit. The shared writer regression subsequently passed in the grouped Nextest build.

## Reconnect binding flush on exit

The locked Windows artifact from `e189a5fdf` with the exit flush applied had SHA-256 `6742DEE2C2AF837735C481F7DC6A4995E597471578336653A7B18AA2B491E30D`. With both Auto-save and workspace Save on launcher exit disabled, exact `mm reconnect` matched one owned Alpha window. Closing the MultiManager pane left the binding file empty. Alt+F4 then wrote the exact owned HWND before the launcher exited. On a second replay, an external append after closing the pane produced a binding conflict, retained the launcher, and preserved the external hash. Reopening the workspace adopted the external source and allowed normal exit. The disposable profile was restored.

The locked Windows artifact from `654c870d7` with binding evidence carried across committed catalog edits had SHA-256 `5EE21F9C4E909CD4BD9FBD4410FE2DE4D6EA50789696440F74DDC923C6425F96`. With Auto-save disabled, Reconnect matched the owned Alpha window. Add Workspace and Save produced a two-workspace catalog and left the binding file empty. Alt+F4 then persisted the exact Alpha HWND and exited. The fixture was restored. The grouped library run passed the checked writer regression, including reordering an unchanged workspace.

## Target bound to another desktop

The same locked Windows artifact was replayed with Alpha on the current desktop and its workspace bound to a different existing desktop. Reconnect matched exactly one window. The stock `mm send all home` moved Alpha from (1070,600) to its current-desktop Home at (780,450), retaining its 420 × 240 size. The expanded workspace's Move to Target reported zero moved and one skipped. Native rectangle readback confirmed that Alpha stayed at Home. The fixture was restored.

## Cross-desktop hotkey activation

The same locked Windows artifact replayed the owned Alpha window with a saved Ctrl+Alt+F10 chord and an adjacent desktop bound to the workspace. The first 120 ms chord moved Alpha to (780,450) on the original desktop. After refocusing the launcher, the second chord moved Alpha to the bound desktop, switched Windows to that desktop, and placed Alpha at (900,510). Native readback reported both rectangles at 420 × 240. The original desktop was made current again, both test processes closed, and the profile was restored.

## Reconnect binding flush on frontend restart

The locked Windows artifact from `62b4730a2` with the restart flush applied had SHA-256 `767FB0C22C78B8907245CA0F510D932C94C9EC624BE16CFF391347B4C33E092A`. With Auto-save disabled, exact `mm reconnect` matched one owned window. Confirming Restart in egui wrote the exact binding, exited GPUI, and displayed the egui launcher. A second confirmation after a competing external file edit reported the conflict, preserved the external hash and left GPUI running without launching egui. The disposable profile was restored. Restart with unsaved workspace edits still uses the workspace draft guard.

The locked Windows artifact from `6c55308f7` with workspace draft saving applied had SHA-256 `60D58E2206680958F32E87CB7C20A7FEFECDCCF1DC0A51AE123FE7A8FC51DFA9`. With Auto-save disabled and Save on launcher exit enabled, Add Workspace created a draft. Restart confirmation described the save. Cancel left the catalog unchanged. Confirming on the second attempt persisted two workspaces and retained the original three members before opening egui. The disposable profile was restored.

The same artifact verified the combined path. Reconnect matched one owned Alpha window, then Add Workspace staged an unrelated catalog edit. A single restart confirmation saved both workspaces and the exact Alpha HWND before the GPUI process exited and egui opened. The fixture and profile were restored.

## Member binding status and process disclosure

Paired 1516 × 937 Windows captures used matching dark settings and synthetic workspace and binding fixtures. The [egui reference](egui/dec05-member-diagnostics.jpg) and [GPUI replay](gpui/dec05-member-diagnostics.jpg) show the first member's red Missing status and the same expanded PowerShell path. The GPUI locked candidate SHA-256 was `98940B33662098A63E11A7F4359B971ECDC8CE66D5F17399B1D37C4333D3224A`. The GPUI disclosure opened and closed by pointer, and workspace and binding files matched their seeds after exit. Windows logged one clipboard access error during replay.

Egui indents the path and wraps it into two lines. The GPUI candidate wraps it into three lines and displays Home and Target geometry in taller rows. The duplicate HWND warning, metadata spacing, geometry density and remaining member actions stay open under G24.
The corrected Windows Nextest runner passed all 15 selected MultiManager cases in run 2e3a91ae-e07b-4aa0-947c-004b2bbfba2f.

## Compact member geometry

The [GPUI compact card](gpui/dec05-member-density.jpg) reuses the [stock comparison capture](egui/dec05-member-diagnostics.jpg). Alias, Home and Target each fit on one line at the default expanded width. The geometry controls show the stock coordinate prefixes when inactive. Expanded Process now has an indented label and path. The path still wraps onto three lines, and card inset and action grouping still differ.

The locked Windows candidate SHA-256 was `7D89C114353897152875C393CDD8A17E28EE1371955485FC9FA6F3974C460A9B`. Native replay caught a duplicate accessibility ID in the first candidate. The corrected candidate expanded the workspace, opened Process, dragged Home width from 420 to 440, and saved only that value. Binding bytes matched the fixture seed after exit. The corrected Nextest run passed all 18 selected MultiManager cases. The duplicate HWND warning uses effective member handles across workspaces; the unbound synthetic fixture exercised its absent state. Verification with two rows sharing a live HWND remains open.

## Member action grouping

The [egui reference](egui/dec05-member-actions.jpg) and [GPUI replay](gpui/dec05-member-actions.jpg) use the same 1516 × 937 dark Windows fixture. Both have two capture controls, a row with Move Home, Move Target and Recapture, and a row with Swap Home/Target, reorder arrows and Delete. GPUI retains a smaller button height, a different card inset and checked unavailable states for unbound members. Delete confirmation still replaces the GPUI card while egui displays it inline.

The first candidate saved a direct Home and Target swap on member 1, and Escape dismissed Delete. Only the two rectangles exchanged values and binding bytes matched the seed after exit. The corrected runner passed all 18 focused cases in run d81b9f02-d7a0-4b55-9d8e-ebfc2165f035 on that behavior candidate. The final row grouping was built and replayed on Windows with candidate SHA-256 `F9ADC6C66FFBEBC0CB5E3BA7060062FB9F6D73964A518CCA3B5ECBB28DBC16BE`.

## Inline member delete confirmation

The [egui Windows reference](egui/dec05-inline-delete.jpg) shows the warning, Delete and Cancel immediately after the selected member's action rows, with neighboring cards still rendered. GPUI now places the same controls in the selected member and uses its existing review receipt and keyboard cancellation path.

The locked Windows candidate SHA-256 was `BA51BA89FF08F459A46F193A85DCC0D74ABDCDE54F3DDE2DA0DCFF3B2E015C9A`. All 18 selected MultiManager Nextest cases passed. The controller repeatedly reported that the foreground window lacked a process ID, including after restarting the isolated candidate. Both disposable GPUI files matched their seeds in that attempt. The next grouped replay recovered foreground access and verified the confirmation.


After Windows controller reinitialization, the [paired GPUI capture](gpui/dec05-inline-delete.jpg) showed the confirmation within Window 1 above its visible neighbor. Pointer Cancel and Escape each dismissed the prompt and left the original member visible. Confirm and workspace Save subsequently removed only the selected synthetic member. Binding bytes matched the seed. The GPUI confirmation uses a solid danger button and a Cancel focus ring, while the stock warning uses a leading dot and a left accent on Delete. Windows logged one clipboard access error during the grouped replay.

## Saved bindings on Reload

Explicit GPUI Reload now checks saved bindings against the newly loaded workspace before starting optional catalog reconnect. It installs the existing Restore overlay only if the returned plan matches the binding bytes loaded by the editor. Missing binding files stay optional. An admitted explicit Restore still takes priority. Automatic reconnect now re-observes restored identities against the same checked source and reserves their native handles before matching the rest of the catalog. A newly matched member can share a row with a restored member without replacing its verified binding.

Corrected Windows Nextest run 2eadeedd-5713-4860-ad5b-f4a3a611e77d passed all 20 selected workspace and Settings cases, including stale binding-byte rejection. Native comparison of automatic and restore-only Reload remains open with the grouped Windows replay.

Corrected Windows Nextest run 5555bdf3-2378-4c61-80c9-c1a9cf20449c passed all 21 selected catalog and GPUI cases. The new regression verifies that an earlier unbound member cannot consume the later member's restored handle and that changed binding bytes invalidate the combined operation.

### Paired Windows Reload replay

Both frontends used the same locked Windows executable (SHA-256 `3452CDD553D3E97BCF6BE11152C303B4DB9CC8F59C9B97740E1E947D4093997A`), dark 1516 × 937 launcher and a saved binding for Beta only. With Auto-reconnect off, [stock Reload](egui/dec05-reload-off.jpg) showed Alpha Missing and Beta retained its exact bound handle. [GPUI Reload](gpui/dec05-reload-off.jpg) reported one of two restored. After enabling the checkbox without pressing Settings Save, [stock Reload](egui/dec05-reload-on.jpg) showed Alpha Reconnected and Beta remained Bound. [GPUI Reload](gpui/dec05-reload-on.jpg) reported two matches and zero missing.

Stock displays an inline confirmation on toolbar Reload even while the workspace reads saved. GPUI executes clean Reload immediately and displays a reconnect summary inside the pane. Stock was switched off again and reloaded before exit, while GPUI exited directly after its enabled reconnect. The parsed Settings and workspace documents agreed after exit. Stock retained only Beta in the binding file, and GPUI wrote both exact fixture handles on exit. Because the final in-memory states differed, the disk result does not establish binding writeback parity.

### Inline Reload confirmation

The [stock prompt](egui/dec05-reload-confirm.jpg) and [GPUI prompt](gpui/dec05-reload-confirm.jpg) are directly below the toolbar in the expanded attached workspace. Both ask for confirmation while the workspace reads saved. GPUI uses a filled danger button, a Cancel focus ring and a different title-bar focus color. The Search command still reloads a clean workspace directly and asks before discarding a dirty draft.

The locked GPUI candidate SHA-256 was `BD7E47277FFCC922214837E1DD8E4F672C441095778BE1C8B9286D669AE12220`. Windows replay dismissed the clean prompt by pointer Cancel and Escape. With an unsaved synthetic workspace added, Escape retained the dirty state. Pointer Confirm then restored the single committed workspace without changing any of the three fixture files. Corrected Nextest run 4361edac-d9bc-4eba-9e52-6432fb72ba6e passed all 20 selected cases.

### Paired Reload binding writeback

Repeated both Windows runs with the inline-confirmation candidate (SHA-256 `BD7E47277FFCC922214837E1DD8E4F672C441095778BE1C8B9286D669AE12220`). The profiles began with identical files and only Beta bound. Both enabled Auto-reconnect without saving Settings, confirmed toolbar Reload, and exited with both windows connected. Auto-save and Save on launcher exit were off. Before exit, both binding files still had the seed hash. After exit, the two binding files matched byte-for-byte and contained the exact Alpha and Beta handles in workspace order. Parsed settings matched the seed, and the workspace bytes agreed across frontends. Both disposable launchers and target windows closed.

## Workspace authoring controls

On December 5, both frontends ran the stable launcher with the same disposable fixture at 1516 × 937 in the dark theme. The SHA-256 was `1900EA1E8A9BE2466EE9C40D257B15F24ABA00026714E11B5E8319F0D4A88F8F`. Both modes used the existing Computer Use identity.

- Expanded workspace with unchecked Disabled and Rotate. [egui](egui/dec05-workspace-authoring.jpg) · [GPUI](gpui/dec05-workspace-authoring.jpg)
- Both checkboxes checked with the workspace saved. [egui](egui/dec05-workspace-authoring-saved.jpg) · [GPUI](gpui/dec05-workspace-authoring-saved.jpg)

Both modes saved byte-identical workspace JSON and preserved the binding bytes. GPUI preserved the settings bytes. Egui reformatted the existing window size on exit and preserved its values. The corrected Windows Nextest run passed all 18 selected MultiManager tests.

GPUI now follows the stock authoring order and removes the internal workspace ID and geometry summary. The comparison leaves expanded-row indentation, button dimensions, wrapping of Delete, desktop binding presentation, and Save acknowledgement placement open.

### Expanded workspace geometry

The next GPUI build (`AD73567EBEAFF474F5F23B6935E04027E145882A5E200C69B876E00B0FF4FA82`) indents the expanded body and sizes the workspace buttons to the stock row height. With the same fixture and matched expanded 368 × 420 panel, Delete wraps to the second row. Windows wheel input reached the indented member cards without changing workspace or binding bytes. The stock reference remains applicable. [egui reference](egui/dec05-workspace-authoring.jpg) · [GPUI replay](gpui/dec05-workspace-geometry.jpg)

### Desktop picker before refresh

Paired Windows replay used the stable launcher (SHA-256 `A530A2AB726CB1D85E89A43F153B5F38016275316C54FEFE1F82CE32AAE28436`), matched disposable settings and workspace files, and a dark 1516 × 937 launcher with an expanded 368 × 420 panel. Both frontends show **Virtual desktop**, the unbound status, and **Bind / rebind…** in one row. Before refresh, opening the picker reveals the refresh instruction. GPUI Escape dismisses it. After **Refresh Desktops**, GPUI lists all three live desktops. Both runs preserved the workspace and binding files byte-for-byte. The GPUI trigger still lacks the stock dropdown arrow, and menu dimensions and scroll distance differ. [egui before refresh](egui/dec05-desktop-before-refresh.jpg) · [GPUI before refresh](gpui/dec05-desktop-before-refresh.jpg) · [GPUI after refresh](gpui/dec05-desktop-after-refresh.jpg)

The follow-up build (`0AD112AABC744BEB0BE2B8FF19B02ABC28927E6E5E91728164BA805C4EFBFEFD`) adds the dropdown caret and matches the stock trigger width. The GPUI help row is slightly taller and lower contrast than stock. After refresh, Down and Enter bound Desktop 1, and Save persisted its ID while preserving the HWND binding bytes. At 368 px the bound GPUI trigger wraps under Clear. The stock bound-row comparison at this width remains open. [Help row](gpui/dec05-desktop-caret.jpg) · [Bound row](gpui/dec05-desktop-caret-bound.jpg)

## Manual workspace Save notification

A configured planner defined the checked completion handoff, a configured implementer changed the two owning GPUI modules, and an independent reviewer checked receipt and notification authority. The locked GPUI build and all 18 targeted Nextest cases passed. Both frontends ran through the stable launcher with matched disposable profiles at 1516 × 937 and an 8-second toast duration. The stock reference used SHA-256 `0AD112AABC744BEB0BE2B8FF19B02ABC28927E6E5E91728164BA805C4EFBFEFD`. The GPUI candidate used `D61E9EF642A190EFBE81AAF5BF2EBF4EE38F06808D8EDE642826FE0360607389`. Stock save rendering and routing were unchanged between builds.

- Enabled. Both modes showed **Saved MultiManager workspaces** at the upper right. The GPUI panel stayed stationary after successful Save and after expiry. [egui toast](egui/dec05-workspace-toast.jpg) · [GPUI toast](gpui/dec05-workspace-toast.jpg) · [egui expired](egui/dec05-workspace-toast-expired.jpg) · [GPUI expired](gpui/dec05-workspace-toast-expired.jpg)
- Disabled. Both modes saved and showed the saved state with no success toast. All four workspace files were byte-identical, and all four HWND binding files preserved the fixture bytes. [egui](egui/dec05-workspace-toast-disabled.jpg) · [GPUI](gpui/dec05-workspace-toast-disabled.jpg)

The shared GPUI toast still differs from stock in screen offset, width and progress decoration. Stock also records the success in the notification inbox. The GPUI root has no inbox service or view wiring, so inbox publication remains open under shared notification parity.

## Workspace authoring baseline

The baseline compares stock expanded disclosure after Move up with GPUI folded rows, and shows the stock Reload review. [Replay](../../../VALIDATION_LOG.md#g24-p010-multimanager-workspace-authoring-baseline)

- [Stock Move up](egui/workspace-move-up.jpg)
- [GPUI before disclosure correction](gpui/workspace-move-up-before.jpg)
- [Stock Reload review](egui/workspace-reload-review.jpg)
- [Corrected GPUI Move up](gpui/workspace-move-up.jpg)
- [GPUI Reload review](gpui/workspace-reload-review.jpg)
- [GPUI Reload feedback](gpui/workspace-reload-feedback.jpg)
