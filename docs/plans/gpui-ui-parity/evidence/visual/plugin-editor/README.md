# Plugin Editor visual reference

## Stock Hash Generator membership

On December 1, 2026 stock egui used the locked Windows artifact `B8841E38D21460C61F01A54A5CDF9FF3028DE83BD62C10D1CDDDD1A346B61C8F`, a dark 1516 × 937 launcher and a disposable explicit plugin membership list. Both Paste Sequence shortcuts were unset. File → Apps → Edit Plugins opened the attached Plugin Settings form. Filter `hash` showed [Hash disabled](egui/hash-disabled.jpg), with its Search option still checked and unavailable. Clicking the membership checkbox immediately added `hash_generator` to the saved list and made the Search checkbox editable in the [enabled state](egui/hash-enabled.jpg). After closing Plugin Settings, launcher Search `hash` showed Open Hash Generator. No generated result was activated in the stock baseline.

## GPUI Hash Generator membership

The locked GPUI candidate over `9d268d293` (SHA-256 `AB873F66367096A6523A257B044A39727CD1F70B889A6D59FD6ADA3CEB4DDCE9`) used the equivalent disposable profile and display. File → Apps → Edit Plugins and Filter `hash` showed [Hash disabled](gpui/hash-disabled.jpg). Launcher Search `hash` had no provider row and Enter opened no utility. Checking Enabled acknowledged a canonical write and immediately projected Open Hash Generator under the unchanged launcher query. The [enabled capture](gpui/hash-enabled.jpg) shows the separate Enabled and Search controls. The file comparison showed only `enabled_plugins` changed. History, Temporary Files and Timers membership stayed present.

Disabling Search capability while Hash remained enabled removed the generated result and kept Ctrl+G usable. Restoring Search showed the provider row again. Selecting that row opened Hash Generator. Disabling Enabled removed the generated row without closing a still-open Hash window. The replay exposed an existing host difference. The retained Plugin Editor remains a full-width launcher scroll child. An attached Hash window can cover its controls until moved. Stock Plugin Editor has an independent window and Pop Out. GPUI floating and native hosting remain open.

After the final disable, explicit egui opened the same GPUI-written profile and showed the unchecked Hash membership and checked unavailable Search control.

Nextest run `46af0af8-5db5-4bd0-8ea1-0b6fd1f56f73` passed checked persistence, installed identity, disabled catalog retention and provisional Search projection within the six selected tests.

## Stock native Plugin Settings

The locked `AB1398ED2CB593C3226B5DBE97328324ABDC2C002304B5A0BFE2A0E11A639F65` artifact used the same dark 1516 × 937 launcher and a disposable profile with Hash enabled. Pop Out from the stock plugin frame opened a separate [542 × 472 native Plugin Settings window](egui/hash-enabled-native.jpg). It retained Filter `hash`, checked Hash membership and checked Search capability. Dock retired the native window and returned to the same filtered row in the attachment.

## GPUI floating Plugin Settings

On December 1, 2026 the first attachment candidate over `3d47f1c1c` built on Windows and passed four focused cases in Nextest `ac9b6fc4-bfe6-452b-b8de-578769d9927c`. The normal File → Apps → Edit Plugins action overflowed the main thread when the first attachment frame rendered. An isolated replay verified Search and the nested menus stayed healthy until Edit Plugins. Moving frame construction into a deferred render element corrected that native failure.

The locked stack-corrected artifact (SHA-256 `6FE803AC2B5CD7B711486ABE9A00B51E95B3B5DF4B94FCBBA95D19CE6BC1E666`) opened the [540 × 440 floating attachment](gpui/hash-enabled-attached-floating.jpg) in the same dark 1516 × 937 launcher. The [stock attached capture](egui/hash-enabled.jpg) uses the available launcher width. GPUI starts with the stock 540 × 440 utility descriptor to leave room for independently open tools. Filter took typed `hash` without changing launcher Search, and checked Enabled acknowledged the change. Dragging and resizing the frame with the pointer left Search anchored. Reopening via File raised the [same resized editor over the still-open Hash window](gpui/hash-enabled-attached-concurrent.jpg) with its filter and saved status intact. Escape closed only Plugin Settings. The next typed character went to launcher Search, and Hash stayed open.

The overlap replay also identified keyboard resize taking the active Plugin Settings shortcut to Hash and the shared resize handler missing Windows arrow names. The corrected locked artifact (SHA-256 `4E31A0922AAB36342F1E0EB36DA94C5723292D02FE387073D0E7AEA84EE4F1D2`) routed Ctrl+Shift+R from the actual Plugin Filter focus to its own grip. Right and Down grew Plugin Settings from 540 × 440 to 556 × 456 while Hash stayed 652 × 472 in the [keyboard overlap capture](gpui/plugin-keyboard-resize-overlap.jpg). Repeating the shortcut and arrows with Hash focus grew only Hash to 668 × 488. Nextest `5a118fc7-b0aa-4e6e-87e1-85f723618056` passed all three selected mount, save and focus cases after the frame and shortcut correction. Native hosting remains the next step.

A hidden-launcher baseline on the locked `4E31A0922AAB36342F1E0EB36DA94C5723292D02FE387073D0E7AEA84EE4F1D2` artifact used a separate disposable profile with Hash disabled and Hide After Run enabled. Stock Window Switch to the owned Character Map window parked the launcher outside the captured monitor. Native Plugin Settings stayed visible with Filter `hash`. Checking Hash Enabled persisted the membership while the launcher stayed parked. Dock restored the same launcher and filtered Plugin Settings attachment, and the native Plugin Settings HWND retired.

## GPUI native Plugin Settings

On December 1, 2026 the locked `B375F611B00F2B972E03FE3BCDD9A3D6F1E5C45F7BD5A8140129B9A5623714C8` candidate opened the same 1516 × 937 dark launcher and delivered the matched [542 × 472 native Plugin Settings](gpui/hash-enabled-native.jpg). Pop Out retained Filter `hash`, its caret and input history. Typing in the popup without clicking yielded `haXsh`; Ctrl+Z returned to `hash`.

Checked Window Switch to an owned Character Map removed the launcher from the visible window list while its independent Plugin Settings HWND stayed open. Native Reload succeeded. Checking Hash Enabled changed only `enabled_plugins` and the launcher stayed hidden. The [stock hidden-launcher replay](#stock-native-plugin-settings) showed the equivalent save and Dock. GPUI Dock retired the same native HWND and restored the original launcher. The next typed letter produced `hYash` at the remembered filter caret and launcher Search stayed blank.

A second Pop Out and native Close retired the exact popup. File → Apps → Edit Plugins reopened the same filter in the remembered native mode. File → Restart in egui then retired both GPUI windows and started one stock process. The stock editor opened native and read the committed Hash membership and Search capability from the same profile.

The first candidate required Reload on a fresh attached open because the File menu was still closing during the initial read. The locked correction (SHA-256 `9931CBAD1438663013A8512019B2103899AA5E5FCCE47457236648324740369E`) scheduled the exact mounted read after menu closure. Fresh attached and fresh remembered native opens both supplied Enabled without Reload. Ordinary launcher Close with the final native popup open retired both HWNDs. Restart retirement also accepts a verified already-gone original HWND while refusing a live mismatch.

Nextest run 55ca8556-bb13-4824-be02-5ab0f79d23c1 passed all five selected exact host, Save receipt, Close and Dock acknowledgement cases.

## Checked Web membership and explicit Google Search

Both modes ran from SHA-256 `8BF7063C83C7673875C07A788B39FA1A280AAF3557DC2BA37087DAA918ED3462` in 1516 × 937 launchers, with identical disposable default-membership profiles, no plugin directories and both Paste Sequences shortcuts unset. Neither replay launched a website.

- Disabling Wikipedia suppressed a fresh query in stock and suppressed the existing query immediately in GPUI. Restoring membership restored a fresh typed result in both. [Stock disabled](egui/dec06-web-wiki-disabled.jpg) · [GPUI disabled](gpui/dec06-web-wiki-disabled.jpg) · [Stock restored](egui/dec06-web-wiki-restored-result.jpg) · [GPUI restored](gpui/dec06-web-wiki-restored-result.jpg)
- Disabling Google membership removed its bare `g` shortcut immediately in GPUI. The stock session kept its cached bare row. Explicit `g orbit` still returned the Google row while Search remained enabled. Re-enabling membership and disabling Search suppressed `g orbit B` in both. [Stock cached row](egui/dec06-web-google-shortcut-cached.jpg) · [GPUI shortcut absent](gpui/dec06-web-google-shortcut-absent.jpg) · [Stock explicit](egui/dec06-web-google-explicit.jpg) · [GPUI explicit](gpui/dec06-web-google-explicit.jpg) · [Stock Search off](egui/dec06-web-google-explicit-blocked.jpg) · [GPUI Search off](gpui/dec06-web-google-explicit-blocked.jpg)
- Stock egui opened disposable copies of the GPUI settings and read back both Wikipedia states. In the final profile, Google membership was enabled and Search unchecked. [Wikipedia off](egui/dec06-web-wiki-disabled-gpui-readback.jpg) · [Wikipedia restored](egui/dec06-web-wiki-restored-gpui-readback.jpg) · [Google Search off](egui/dec06-web-google-gpui-readback.jpg)

The stock run showed a save-conflict toast involving `enabled_plugins`; its final file retained earlier exclusions despite later live checkbox changes. GPUI's checked confirmation and immediate result refresh preserve its admitted state. The panes still differ in attached frame placement, title controls and row layout. The Google explanatory text clips in the GPUI default width and the membership acknowledgement does not indicate the new state.

In the follow-up candidate SHA-256 `3F635A201178EF3809A795154E0E12A4E4A40F9BB12A7D25AB07013C44CF028D`, the complete Google hint wrapped in the default 540-pixel frame. Confirmed membership saves reported Disabled and Enabled distinctly while the separate Search state remained unchecked. The grouped focused launcher run `dd4d0146-1a65-4977-b973-b6cf295317a4` returned exit status 0 with all 32 tests passed. [Wrapped hint](gpui/dec06-web-wrapped-hint.jpg) · [Disabled acknowledgement](gpui/dec06-web-disabled-ack.jpg) · [Enabled acknowledgement](gpui/dec06-web-enabled-ack.jpg)
