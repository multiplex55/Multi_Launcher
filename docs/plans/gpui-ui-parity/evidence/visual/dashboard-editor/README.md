# Dashboard Editor visual baseline

GUI ID: `dashboard-editor`. Captured November 29, 2026 on Windows. Both frontends used the same disposable default 3 × 3 layout, dark theme and 1516 × 937 physical-pixel launcher on the same display. The scaling percentage was not independently measured. The executable SHA-256 was `03463E150751F1D1A8C1AB5C0B430FD25C46C89C1F473F07FB0D24CFE18C9C8F`, built from the source changes committed in `2ef400fcb`.

- [egui attached editor](egui/default-attached.jpg) opened through Settings → Edit Settings → Search settings `dashboard` → Customize dashboard search result → Customize Dashboard. The attached frame measures approximately 509 × 420 in the launcher capture. Settings stays open alongside it.
- [GPUI current editor](gpui/default-attached.jpg) opened through the launcher home Customize Dashboard button. The inline editor consumes the lower part of the launcher, approximately 1486 × 532, and compresses the dashboard above it. The disposable profile had no dashboard file, so the visible warning accompanies the last-good default layout.

The stock editor groups dimensions, Preview options, and Add slot, Reload and Save into compact controls above collapsible slot rows. GPUI uses full-width slot and widget buttons and puts Reload and Save below both lists. Bring the ordinary controls and slot editing into a compact retained editor while preserving checked draft operations. The stock Pop Out created a distinct native editor window in this run. Its capture returned underlying launcher pixels, so this record includes the attached comparison only.
