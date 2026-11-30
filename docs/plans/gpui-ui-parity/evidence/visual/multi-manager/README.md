# MultiManager visual evidence

GUI ID `multi-manager`. Captured November 29, 2026 local time on Windows, with the dark theme and the matched 1516 × 937 physical-pixel launcher baseline. The captures use the same display scaling and the same attached presentation.

## Empty workspaces

Bare `mm` opens **Open MultiManager** in Search. The disposable profile used isolated, initially absent workspace and binding stores, with automatic reconnect, runtime MultiManager, autosave, save on exit, and both Paste Sequence shortcuts disabled. No real workspace data or window identities were used.

- [egui reference](egui/empty-workspaces.jpg). The locked Windows artifact was built from `964c9bde4` with the Saved Pads fix `61205089` applied. SHA-256 `653768D8743ED907383D48644DE7CCD3B77DB1C992FEA2AAD7B35B2DF285DD9B`. The attached frame is approximately 352 × 420 physical pixels. The compact wrapping toolbar precedes the Workspaces heading and contains workspace, snapshot, reconnect, refresh, placement, recapture and expansion controls.
- GPUI at `0de3ce11` exited with a main-thread stack overflow after selecting the same stock Search result.
- [GPUI replay](gpui/empty-workspaces.jpg). The locked Windows artifact contains the render stack fix from this checkpoint. SHA-256 `97C2E08869C4CA8BB1B6109349E721C86D90EC42874569CBBD7C34EE28CAEAA9`. The attached frame measured 760 × 560 physical pixels. The Search result now opens the empty catalog. The title and Close action are duplicated, the toolbar differs in order and density, and several stock toolbar actions remain absent.
