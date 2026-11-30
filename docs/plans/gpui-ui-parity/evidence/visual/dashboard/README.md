# Dashboard visual baseline

On November 29, 2026, both Windows frontends ran from the same candidate at source commit `e719105abfbe43123a4ff7875b01474395ca612c` and executable SHA-256 `04CDF9995442100A5696F06EB3C487DDEC14918BAAF3D68BB9D05047996AC8D9`. Each capture measures 1516 × 937 physical pixels. Both used the same display and dark theme. The scaling percentage was not independently recorded.

The Dashboard occupied the launcher root at startup with a blank Search field, default layout and no running timers. The disposable settings had both Paste Sequence shortcuts unset. Both candidates opened and closed cleanly.

- [egui default home](egui/default-home.jpg)
- [GPUI default home](gpui/default-home.jpg)

The egui grid fills the area beneath Search and places the compact New Timer button beside the tile heading in the third row. GPUI shows only the supported Active Timers tile, collapses the unused rows, stretches New Timer across its column, and adds a full-width Customize Dashboard action above it. The stock implementation sizes cells from the available viewport and configured grid, including row and column spans. Restore that geometry while retaining stable slot identity, the checked Timer and Quick Tools operations, and working Editor entry routes. The remaining widgets need real content from their existing owners. This pair covers the default blank Dashboard and does not establish Editor parity.
