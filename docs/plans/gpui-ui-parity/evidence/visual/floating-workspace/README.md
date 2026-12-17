# Three-tool floating workspace

Windows replay used the locked GPUI executable SHA-256 `EB429D81B60DEF4BD0B429F88F388A8A4AB86E19DE9D3E7621A353B97781695D` and a 1516 × 937 launcher. A disposable profile enabled Hash, Notes, Omni Search and Timer with both Paste Sequence shortcuts disabled.

Hash moved right and a Note moved down through their own title bars. Timer opened in the space above the Note. Reopening Hash from Search raised the existing frame and routed typing to its retained Text draft. The query remained `hash`. Dragging Timer’s resize grip increased only its rectangle. The other two frames kept their positions and sizes.

- [Three independent attached tools](gpui/three-tools.jpg)
- [Earlier Timer Pop Out and Dock replay](../../../VALIDATION_LOG.md#p0-windows-three-tool-floating-workspace)

## Notes, Calculation Pad and Hash

On 2026-12-02 the matched dark fixtures used a 1516 × 937 Windows launcher at 100% scale, isolated synthetic notes, and both Paste Sequences shortcuts disabled. Stock opened **Active Review** alongside Calculation Pad and, separately, alongside Hash. The controller did not settle a third stock tool in the same session. The individually observed stock tools remain the layout reference. [Stock Note and Hash](egui/notes-hash-search.jpg)

GPUI artifact `17A52E0000EA54781E57BE717A2468B0F5D018F2DE0E21A0F568979D7188C1D0` opened the Note through `note open active`, Pad through `calc pad`, and Hash through `hash`. All three initially overlapped. Dragging the Hash and Note title bars moved their own frames. Bringing Pad forward and dragging its resize grip reduced only its rectangle. The launcher query stayed anchored. [Initial overlap](gpui/notes-pad-hash-overlap.jpg) · [Arranged tools](gpui/notes-pad-hash-search.jpg)

Pad evaluated the owned two-line draft to 12 and 36. Hash calculated the digest for `workspace witness` without writing the clipboard. The Note kept a separate unsaved line. Clearing Search restored the Dashboard while all three states stayed live. Pad Pop Out retained both source and results while the Note and Hash remained attached. Dock returned the same source to the workspace. [Dashboard](gpui/notes-pad-hash-dashboard.jpg) · [Native Pad](gpui/notes-pad-native.jpg)

The restored Search opened **Prior Review** in a separate frame. Reopening **Active Review** reused its single dirty draft. Closing Prior left the other sessions intact. Note and Pad Discard applied to their respective drafts, and both fixtures exited 0 with their original note bytes. [Two simultaneous Notes](gpui/notes-pad-two-note-instances.jpg)
