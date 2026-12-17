# Downloads Triage visual evidence

## Paired directory Inspect to Folder Size

December 13, 2026, stable SHA-256 `8EFB8CCDEEF7E20E2D0978D7C4B263750D997E22F3342A7CFFD73B04EB95DCBF`. [Stock idle](egui/p209-triage-egui-idle.jpg) and [GPUI idle](gpui/p209-triage-gpui-idle.jpg) show the same selected Downloads directory staged in Folder Size. A separate Scan found `five.txt` and five bytes in [stock](egui/p209-triage-egui-five.jpg) and [GPUI](gpui/p209-triage-gpui-five.jpg).

GPUI kept the report when Inspect reused the [already open native host](gpui/p209-triage-gpui-reused-native.jpg). The [cold remembered native host](gpui/p209-triage-gpui-remembered-native-idle.jpg) opened at 902 × 652 with the directory staged and no report. A temporarily renamed disposable directory produced [source-changed refusal](gpui/p209-triage-gpui-stale-directory.jpg). The exact earlier report stayed visible. All fixture names and hashes were restored.

[Validation](../../../VALIDATION_LOG.md#p209-downloads-directory-inspect-to-folder-size)
