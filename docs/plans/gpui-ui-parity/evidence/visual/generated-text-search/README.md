# ASCII Art and Lorem Ipsum Search

## Stock Windows reference

The stable launcher `75D978C6BE2A43D110C3F2E77927C4E6CAD207A166CE10D1EF42DBFA857497A4` ran in explicit egui mode with only ASCII Art and Lorem Ipsum enabled in a disposable profile. The Paste Sequence Next and Cancel shortcuts were unset. Captures are 1516 × 937.

- `ascii Parity` produces a centered multiline art block with spacing retained and the AsciiArt description below it. [Stock ASCII Art](egui/p217-ascii-egui-preflight.jpg)
- `lorem w 5` produces a single result with the Lorem description. `lorem s 2` and `lorem p 2` retain their stock separation and wrap at the row width. The paragraph result has a blank line between paragraphs. [Words](egui/p217-lorem-egui-words-preflight.jpg) · [Sentences](egui/p217-lorem-egui-sentences-preflight.jpg) · [Paragraphs](egui/p217-lorem-egui-paragraphs-preflight.jpg)

The baseline consists of passive Search captures.

## Final paired Windows comparison

Explicit egui and GPUI on `CC61CCCD6FF154D805522486382394B734A8AA627AC5685CFEEBE4CACAEF4E8B` displayed the same generated ASCII Art and Lorem content with matching disposable settings. After the presentation correction, the ASCII caption aligns with the left edge of the centered block. Short Lorem output centers with its caption, and paragraphs wrap with a blank line and an inline final caption. GPUI uses a single text size for the inline Lorem caption. [Stock ASCII](egui/p218-ascii-egui-final.jpg) · [GPUI ASCII](gpui/p218-ascii-gpui-final.jpg) · [Stock words](egui/p218-lorem-egui-final-words.jpg) · [GPUI words](gpui/p218-lorem-gpui-final-words.jpg) · [Stock sentences](egui/p218-lorem-egui-final-sentences.jpg) · [GPUI sentences](gpui/p218-lorem-gpui-final-sentences.jpg) · [Stock paragraphs](egui/p218-lorem-egui-final-paragraphs.jpg) · [GPUI paragraphs](gpui/p218-lorem-gpui-final-paragraphs.jpg)

The shared generator now bounds synchronous work at 10,000 generated words. The maximum complete inputs are 10,000 words, 833 sentences, or 166 paragraphs. Oversized, overflowing and malformed queries yield no generated row. Windows GPUI retained `lorem w 10001` without producing a Lorem result. Both compact launcher captures measured 712 × 452 and kept both paragraphs, the blank line and the wrapping caption. Actual Clipboard publication remains open. [Stock compact](egui/p218-lorem-egui-compact-paragraphs.jpg) · [GPUI compact](gpui/p218-lorem-gpui-compact-paragraphs.jpg)
