
# Duplicate Finder matched baseline

GUI ID Duplicate Finder, P2.03. December 3, 2026, Windows dark disposable profiles, equivalent scaling, 1516 × 937 physical launcher captures. Both frontends ran candidate `4895A5478D45588741CEBE5604BC22BB5BA7B22B733832CD7148D33307EBC55C` from `15cba616e` with the `dff` entry. Stock used the native folder picker; GPUI entered the exact same root inline. The ignored fixture `target/duplicate-finder-parity-fixture` contains `a.txt` and `b.txt` with `same` and `c.txt` with `diff`. Adding the root did not scan. Explicit Start produced one group and four logical duplicate bytes without changing any file.

| Scenario | Stock egui | GPUI |
| --- | --- | --- |
| Ready to scan | [Attached draft](egui/ready.jpg) | [Inline draft](gpui/ready.jpg) |
| Verified group | [Attached report](egui/verified-group.jpg) | [Inline report](gpui/verified-group.jpg) |
| Native retained report | [Pop Out, 1042 × 732](egui/native-verified-group.jpg) | Pending |

Stock groups root entry horizontally and keeps Start Scan, Cancel and Close in a footer. Its results offer Copy Paths and member Open/Reveal. GPUI exposes the verified text report inline with scan actions at the top. [Validation](../../../VALIDATION_LOG.md#g10-p203-duplicate-finder-matched-baseline)

## GPUI retained windowing

December 3, 2026, GPUI Windows candidate `C1CD6B7776E80399CCFA263F13C976FEBE38CA2B6E07A8A00A10FFD5A66C5AE7` built atop `fc9d59fc1`, dark disposable profile, equivalent scale and 1516 × 937 attached launcher. The same `dff` route and three-file fixture produced the verified group. The [attached report](gpui/floating-verified-group.jpg) and [native report](gpui/native-verified-group.jpg) both show the completed group, root and unsubmitted path draft. GPUI now preserves the stock root toolbar and scan footer organization. Checked result controls remain pending. [Validation](../../../VALIDATION_LOG.md#g10-p203-duplicate-finder-retained-windowing)

The [moved and narrowed GPUI report](gpui/moved-resized-report.jpg) shows the same verified group and footer after a title drag and grip resize on the retained windowing candidate. [Active scan and geometry replay](../../../VALIDATION_LOG.md#duplicate-finder-active-scan-and-geometry)

## Checked result actions

December 3, 2026, dark disposable GPUI profile, 1516 × 937 launcher at the baseline scale. Candidate `2E77E0FBAD01F6B88ABD16F26B44D704A394CB0F88A1EA326F49AF05B02BAFF3` on the retained-windowing checkpoint. The separate three-file fixture was opened via `dff`, exact root entry, and explicit Start Scan. At the narrowed attached size, the [verified result](gpui/checked-report-actions.jpg) shows group Copy Paths and per-member Open/Reveal alongside names and sizes. The root list is clipped in this compact completed-report state. Native Reveal and stale rejection are recorded in [Validation](../../../VALIDATION_LOG.md#g10-p203-duplicate-finder-checked-report-actions).

## Compact completed report with roots

The corrected candidate `52D922A820FE8DE1C7DA8872A1094B18B35C005EC9C7B19F524C8B55E6711ABF` was replayed at the same saved 848 × 602 attached size on the dark Windows profile. The [compact report](gpui/compact-roots.jpg) shows the root, Remove, verified results and fixed footer together. Native Remove preserved the completed result. [Validation](../../../VALIDATION_LOG.md#g10-p203-duplicate-finder-compact-roots)

## Paired Diagnostics disclosure

December 13, 2026, candidate `49D09F267B1C63A29960C30C64C9D472D264DFDEC490495CF1F9F230EA51BF98`. [Stock collapsed](egui/p203-diag-egui-collapsed.jpg), [stock expanded](egui/p203-diag-egui-open.jpg), [GPUI collapsed](gpui/p203-diag-gpui-collapsed.jpg), and [GPUI expanded](gpui/p203-diag-gpui-open.jpg) show one overlapping-root diagnostic alongside one unchanged verified group. Both fresh native hosts opened collapsed and Dock restored the expanded attached state. The [compact GPUI disclosure](gpui/p203-diag-gpui-compact.jpg) and [scrolled member actions](gpui/p203-diag-gpui-compact-member-actions.jpg) preserve the footer and member actions. [Validation](../../../VALIDATION_LOG.md#p203-duplicate-finder-diagnostics-disclosure)
