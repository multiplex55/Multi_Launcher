# Screenshot Editor stock reference

Windows egui replay used candidate SHA-256 `125FFD6C006D6786A0DBFC6D81D28E18FF2BC9F92F12C3BBEE5A8E8AC6E21246`, a disposable profile, 1516 × 937 launcher bounds at 100% scaling, and both Paste Sequence shortcuts disabled. Screenshot Editor was enabled and auto-save and extra-file output were disabled.

Enter `ss` and activate **Screenshot active window** with the owned launcher in the foreground. The capture shows the owned Search window in the editor. The attached editor presents Save and Copy, Zoom and Text Size, the tool row, color swatches, thickness, Undo and Redo above the canvas. Rectangle is the initial tool. Selecting Redact inserts Solid, Blur and Pixelate controls below the tool row. Closing the editor discarded the capture, produced zero PNG files, and the launcher exited 0. Neither Copy nor the region route was invoked.

[Initial editor](egui/active-window-editor.jpg) · [Redaction controls](egui/redact-tools.jpg)

A follow-up run of stock egui from candidate `442434BA2402A33986E80674AE4709905E6BA9CD8754A1E837E42948ED5079E1` applied a black Solid redaction across the owned capture. Blur radius and Pixel block size each defaulted to 8 image pixels. The applied Solid layer remained as the operator switched between the effect controls. Close produced zero PNGs and the process exited 0.

[Applied Solid fill](egui/solid-redaction-applied.jpg) · [Blur radius](egui/blur-settings.jpg) · [Pixel block size](egui/pixelate-settings.jpg)

Stock Text replay used candidate `F33BFD551CBE374B29D23A6546C3CD16003F02C8C9DB1751783F5C112B2D629C`. Text Size defaulted to 18. Select Text, click the canvas, type `Text 42` with individual keystrokes, and press Enter. The red text remained in place after commit. The fixture only used the owned launcher as the captured source.

[Text draft](egui/text-draft.jpg) · [Text committed](egui/text-committed.jpg)

The stock Zoom control displayed the capture at 2.030× while the toolbar remained in view. The stock canvas uses source-pixel scale, so the enlarged image extends beyond the viewport. This isolated replay used candidate `C846C4549B444EF48348A70B034DA0EA05F06C0967A59D708A347C668257E726`. [Zoomed stock canvas](egui/zoomed-canvas.jpg)

The stock Save replays used candidate `73E3B025678ED81E8F8FD22CDBF35F800BCFB58DD3FF5C5E8FCC966D23AFD703`. With Screenshot auto-save enabled and its directory set to the disposable fixture, an explicit Save wrote exactly one 1530 × 944 PNG with the stock `multi_launcher_YYYYMMDD_HHMMSS.png` name. Close and exit added no files. In the separate picker profile, Escape cancelled Save As and left zero PNGs. Both fixtures exited 0. The clipboard route was untouched.

The same stock candidate located the Screenshot save directory in Plugin Settings through Settings Search for `screenshot`. The section grouped the directory, Browse, save-on-copy, editor and auto-save controls. Browse opened the owned Select Folder dialog. Escape kept the synthetic `FixtureScreenshots` draft, and Settings Cancel discarded it. The fixture exited 0 and produced zero PNGs. [Stock settings](egui/settings.jpg)

## GPUI active-window preview

Candidate SHA-256 `6D4F8F7C3EDD833E385916B09764D5E53153CA417A28154402E1FC9272E53F2F` used the same visible launcher bounds and output settings. Search `ss` offered the active-window editor entry. The protected route refused capture while the controller's two full-display cursor overlay windows were above the fixture. After raising only the disposable launcher above those windows and invoking the exact Search result through UI Automation, the attached frame displayed the owned launcher at the source's 1530 × 944 capture dimensions. That source includes the earlier refusal message. Close retired the frame, the fixture emitted zero PNG files, and the launcher exited 0.

[Retained preview](gpui/active-window-preview.jpg)

## GPUI basic markup

Candidate SHA-256 `442434BA2402A33986E80674AE4709905E6BA9CD8754A1E837E42948ED5079E1` used the same profile. The covered attempt reported a foreign window obstruction. After raising only the fixture, the owned capture opened with Rectangle and thickness 4. A canvas drag rendered the red outline, Ctrl+Z removed it, and Ctrl+Y restored it. Arrow and Pen added visible strokes in the same editor. Close retired the frame, produced zero PNGs, and the launcher exited 0.

[Rectangle](gpui/markup-rectangle.jpg) · [Undo](gpui/markup-undo.jpg) · [Redo](gpui/markup-redo.jpg) · [Three tools](gpui/markup-three-tools.jpg)

## GPUI Highlight, Marker and Redact

Candidate SHA-256 `F33BFD551CBE374B29D23A6546C3CD16003F02C8C9DB1751783F5C112B2D629C` used the same owned profile. Highlight and two single-click markers used the current image. Black Solid filled the rectangle, and Blur and Pixelate processed selected source pixels on release with their stock 8-pixel defaults. Ctrl+Z removed the last Pixelate operation and Ctrl+Y restored it. Close produced zero PNGs and the process exited 0.

[Highlight and markers](gpui/highlight-markers.jpg) · [Solid](gpui/solid-redaction-applied.jpg) · [Blur](gpui/blur-applied.jpg) · [Pixelate](gpui/pixelate-applied.jpg) · [Pixelate undone](gpui/pixelate-undo.jpg)

## GPUI Screenshot Text

Candidate SHA-256 `C846C4549B444EF48348A70B034DA0EA05F06C0967A59D708A347C668257E726` placed a retained editor over the owned capture. Direct input of `Text 42!` showed `Text 42` and Enter committed it in the image. Ctrl+Z cleared a fresh draft without removing committed markup, Escape discarded that draft, and switching to Rectangle committed a separate `Next` draft. Text Size moved from 18 to 36 and retained 36 on Marker. Close yielded zero PNGs and the isolated launcher exited 0.

[Draft](gpui/text-draft.jpg) · [Enter commit](gpui/text-committed.jpg) · [Tool-switch commit](gpui/text-tool-switch-commit.jpg)

## GPUI Screenshot Settings

Windows replay used candidate `63F612350959F667AF34E60BAA23EC066FE6C22C546BCA26033A07B3981E7447`, the matched launcher size, and a synthetic directory. Settings Search focused the directory in the Screenshot section. Cancel in the owned Select Folder dialog preserved the edited draft, and section Discard restored the saved directory. Section Save persisted all four fields and applied the editor-disable choice without a restart. Stock egui loaded the same profile and displayed the GPUI-saved settings.

An unsaved directory retained its exact value through native Settings Pop Out and Dock. Common Settings Cancel left the prior four values on disk. The owned fixtures exited 0 with no PNG effects.

[GPUI settings](gpui/settings.jpg) · [Stock reopened after GPUI Save](egui/settings-after-gpui-save.jpg)

## Stock delayed-window route

The stock `ss delay 10` fixture exposed the typed active-window result. The controller did not list the passive countdown separately, but the owned launcher accessibility tree identified its native child, the 10-second status, and the Cancel screenshot control. Both that button and the typed `ss cancel` route were invoked before expiry in separate runs. Pressing the native button retired the countdown and opened no editor. The fixtures exited 0 and produced no PNGs.

## GPUI delayed-window cancellation

Candidate `8F5178C6C85B3BA956F3B770403BC695B8CE0E6D3D0FB3CDD3322010C1173C16` published the typed delayed-window rows. The owned launcher tree identified the native 10-second countdown and Cancel screenshot control. Native Cancel and typed `ss cancel` on a five-second request both retired the countdown without opening an editor. In a three-second replay with a second disposable launcher selected as foreground, the capture guard reported foreign-window coverage and the GPUI launcher returned. The GPUI fixture exited 0, emitted no PNGs, and did not create a history file.

## Stock Desktop Screenshot routes

The owned stock launcher exposed `Screenshot desktop` and the `in 3 seconds`, `in 5 seconds` and `in 10 seconds` forms through `ss`. The Desktop-to-Clipboard variants have separate labels and destinations. The reference run inspected the Search controls and exited 0 without activating a capture or writing a PNG.

GPUI candidate `7B61D1F1BB099B68E51C0080525A096CAC009C87E893921BA692D16AB1CAD38B` exposed the same Desktop Editor labels for immediate and all three delays. The exact ten-second search returned both Window and Desktop Editor rows. The fixture exited 0 without starting a capture, writing a PNG, or creating history. Desktop pixel delivery was verified using a synthetic worker source.

## Stock Region Screenshot routes

The owned GPUI fixture exposed Screenshot region and Screenshot region (markup pen) at immediate, 3, 5 and 10 second timings. Both five-second rows appeared with the exact `ss delay 5` query. Search rows were inspected without activation, and the fixture exited 0 with no PNG or history. [Validation](../../../VALIDATION_LOG.md#g18-p113-region-screenshot-editor-routes)

The stock `ss delay 5` results separately exposed Screenshot region, Screenshot region (markup pen), and Screenshot region to clipboard. Search inspection left the Windows Snipping Tool and the shared clipboard untouched.

## GPUI Screenshot clipboard destinations

The owned GPUI fixture exposed active window, Region and Desktop clipboard results under `ss`, `ss delay 3`, `ss delay 5` and `ss delay 10`. The fixture exited 0 without activating acquisition or output. Fake sinks verified the raw delivery effects. [Validation](../../../VALIDATION_LOG.md#g18-p113-screenshot-clipboard-and-file-destinations)

## Owned-window Save preflight

Both explicit frontends used launcher SHA-256 `5977843AFE313F4A5405A4F786BC153C0BFDE361C08527572E01EE287ABA2D3D`. The matched stock capture opened the owned launcher image, and explicit Save wrote one 1530 × 944 PNG. GPUI refused capture because a foreign window covered the requested target. Normal controller Raise did not change the result. The GPUI fixture produced zero PNGs and no History file. Positive GPUI editor and secondary-drag crop remain open. [Stock canvas](egui/p113-egui-owned-canvas.jpg) · [GPUI refusal](gpui/p113-gpui-owned-coverage-refusal.jpg)
