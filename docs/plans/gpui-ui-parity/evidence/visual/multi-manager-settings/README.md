# MultiManager Settings

GUI ID `multi-manager-settings`. Windows captures from November 30, 2026 use the dark theme, 100% scaling and a 1516 × 937 physical-pixel launcher. Select the exact `mm settings` Search result and press Enter. Both Paste Sequence shortcuts and MultiManager runtime, autosave, save on exit and startup reconnect were disabled. The separate disposable profiles pointed to absent workspace and binding files.

- Stock attached form, approximately 340 × 420 physical pixels. [Default](egui/default-form.jpg) · [Scrolled](egui/scrolled-form.jpg)
- Corrected GPUI attached form, 360 × 420 physical pixels. [Default](gpui/default-form.jpg) · [Scrolled](gpui/scrolled-form.jpg)

Stock and the initial GPUI comparison used source `4cd8f9db1` and locked executable SHA-256 `C29B8E4ADC211BEF1901432CC8A66E3E3BA388F91D3F4123DA71A161AF15873D`. Corrected GPUI captures use the source in this checkpoint and locked executable SHA-256 `38E5B5A81B7EA2B35926AADB89D91BA3CA77BF60D0F42861EE3223AA73D321AB`.

The original GPUI form measured 360 × 360 and placed a full-width poll input after all toggles. The corrected form puts the interval and units on one line above the reconnect, capture and launcher visibility controls. Save MultiManager Settings and Cancel remain visible below the independent scroll region. GPUI uses the standard workspace title below Search and retains explicit Save. Stock places its Save action at the bottom of the scrolled content.

At approximately 360 × 292, Windows replay scrolled the settings body and saved a change from 50 to 75 ms. Both configured paths and the unrelated Settings payload were preserved. Neither workspace nor binding file was created. Cancel then discarded a 90 ms draft, restored Search and preserved the saved Settings bytes. Stock Force recapture prompt and Developer debugging are outside this layout checkpoint.
