# Text Case and Emoji Search

The paired Search fixtures use the built-in Text Case and Emoji providers with the Paste Sequence Next and Cancel shortcuts unset. The replay checks visible results and keyboard selection using synthetic query text. Clipboard publication has a separate checked-copy test path.

Explicit egui and GPUI on stable launcher `24204E0DCFA6E9477ECE25596126A2AA9040027342BE586DE73A86C5169B8FF8` showed the same initial transformation order for `case hello world` and the same first eight Emoji List entries. `emoji thumbs` showed the sole `👍` result in both modes. Down highlighted the result without running Copy. GPUI also showed the exact literal `clear` row for `case lower clear`. Neither profile created a History entry during passive replay. [Stock Text Case](egui/p217-case-egui-final-results.jpg) · [GPUI Text Case](gpui/p217-case-gpui-final-results.jpg) · [Stock Emoji List](egui/p217-emoji-egui-final-list.jpg) · [GPUI Emoji List](gpui/p217-emoji-gpui-final-list.jpg) · [Stock thumbs](egui/p217-emoji-egui-final-thumb.jpg) · [GPUI thumbs](gpui/p217-emoji-gpui-final-thumb.jpg) · [GPUI literal result](gpui/p217-case-gpui-final-literal.jpg)

Emoji glyph rendering differs with the frontend font. The GPUI thumbs glyph is colored. Stock displays a monochrome outline. Actual Windows clipboard publication remains open.
