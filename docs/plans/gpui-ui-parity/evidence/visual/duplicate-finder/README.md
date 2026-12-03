
# Duplicate Finder matched baseline

GUI ID Duplicate Finder, P2.03. December 3, 2026, Windows dark disposable profiles, equivalent scaling, 1516 × 937 physical launcher captures. Both frontends ran candidate `4895A5478D45588741CEBE5604BC22BB5BA7B22B733832CD7148D33307EBC55C` from `15cba616e` with the `dff` entry. Stock used the native folder picker; GPUI entered the exact same root inline. The ignored fixture `target/duplicate-finder-parity-fixture` contains `a.txt` and `b.txt` with `same` and `c.txt` with `diff`. Adding the root did not scan. Explicit Start produced one group and four logical duplicate bytes without changing any file.

| Scenario | Stock egui | GPUI |
| --- | --- | --- |
| Ready to scan | [Attached draft](egui/ready.jpg) | [Inline draft](gpui/ready.jpg) |
| Verified group | [Attached report](egui/verified-group.jpg) | [Inline report](gpui/verified-group.jpg) |
| Native retained report | [Pop Out, 1042 × 732](egui/native-verified-group.jpg) | Pending |

Stock groups root entry horizontally and keeps Start Scan, Cancel and Close in a footer. Its results offer Copy Paths and member Open/Reveal. GPUI exposes the verified text report inline with scan actions at the top. [Validation](../../../VALIDATION_LOG.md#g10-p203-duplicate-finder-matched-baseline)
