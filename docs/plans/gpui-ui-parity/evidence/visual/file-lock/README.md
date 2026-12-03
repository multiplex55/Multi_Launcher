
# File Lock Inspector visual baseline

GUI ID File Lock Inspector, P2.02. December 3, 2026, Windows dark disposable profiles, matched 1516 × 937 physical launcher captures at the same display scaling. Candidate `315A5EA015210DE2F8DD36E743B2E36E402245B653959718311FBB757D280535` built from the source committed in `1e025c9e9`. All screenshots show the attached presentation. The fixture was `target/file-lock-parity-fixture/locked-parity.bin`, held by one owned PowerShell process.

- [Stock holder](egui/owned-holder.jpg) used `filelock`, native file picker, then explicit Inspect. A compact floating window contains the command row, selected file, inspection status and separately labeled process details.
- [GPUI File Search prefill](gpui/file-search-prefill.jpg) used the exact synthetic file result and Inspect file users. File Search covered the inline Inspector. [GPUI holder](gpui/owned-holder.jpg) shows the report after closing File Search and explicitly inspecting. The flat process button and full-width presentation switch differ from stock.

Both frontends reported the same PID and creation FILETIME. Stock refresh after release cleared the process. GPUI preserved selection in the completed report through Pop Out and Dock. [Validation](../../../VALIDATION_LOG.md#g10-p202-file-lock-baseline-and-prefill-obstruction)
