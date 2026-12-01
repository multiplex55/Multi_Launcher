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
