# Inline Calculator Settings and conversions

## Stock Save on Enter

Stock Settings shows Save on Enter in the Calculator plugin section, initially unchecked. After toggling it and canceling Settings, `= 723+19` still showed 742 in Search and created no calculator history before activation. The saved preference stayed false. The disposable launcher exited 0. [Stock checkbox](egui/settings-save-on-enter.jpg)

The existing GPUI launcher returned `710+20 = 730`, `1 MB = 8 Mb`, `255 dec = ff hex`, and the independent Calculation Pad opener. Default calculator mode created history during Search. Conversion and Calculation Pad rows were inspected without activation. [Existing Calculator evidence](../../../VALIDATION_LOG.md#g05-stock-inline-calculator-search) · [Unit Convert](../../../VALIDATION_LOG.md#g05-stock-inline-unit-convert-search) · [Base Convert](../../../VALIDATION_LOG.md#g05-stock-base-convert-search)

## GPUI Save on Enter

The common Settings Search result Save inline calculations on Enter revealed the checkbox in both egui and GPUI. In GPUI the checked draft survived native Pop Out and Dock. Cancel left `817+23 = 840` deferred while the persisted setting was false. Save then persisted true. After reopen, `913+24 = 937` stayed out of calculator history before activation. The off-mode baseline entry `710+20 = 730` remained the only history record. All owned processes exited 0. [GPUI checkbox](gpui/settings-save-on-enter.jpg)

## Paired current-request history admission

Both frontends used launcher SHA-256 `EBC6B69B8C11FBDD5DE8B31C1C480A764EFED9BA003C04E677F15111B83C2FF5`. With Save on Enter off, `149+284 = 433` appeared immediately above the seed in History. With the preference changed live and Settings canceled, `341+123 = 464` appeared without a history write. Both history files were byte-identical at `908382849AB1E2350B2022A30CE57C061E7F99720B9B799E7423C19A21A16E7B`. No result was activated.

- Stock [Automatic result](egui/p116-hist-egui-live.jpg) · [Live preference](egui/p116-hist-egui-preference.jpg) · [Deferred result](egui/p116-hist-egui-deferred.jpg)
- GPUI [Automatic result](gpui/p116-hist-gpui-live.jpg) · [Live preference](gpui/p116-hist-gpui-preference.jpg) · [Deferred result](gpui/p116-hist-gpui-deferred.jpg)
