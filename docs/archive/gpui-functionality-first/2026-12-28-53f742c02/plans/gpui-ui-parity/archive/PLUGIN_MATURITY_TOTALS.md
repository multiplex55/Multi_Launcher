# Historical plugin maturity totals

Archived from the reporting baseline at commit 28f2a258. Derive current totals from the registers.

## Reporting baseline

Count built-in rows once by registration identifier. Report Stage 1–5 separately, real GPUI functionality, Search admission only, and unstarted routes. Report P0 workflow readiness separately using its 19-row register. For tier counts, use built-in rows plus separately identified non-plugin workflow rows, tallying those two denominators explicitly where overlapping workflows would otherwise be double counted. A target met means the listed interim stage passed with applicable evidence. Pending means no active implementation, and blocked requires a concrete dependency. Original GUI and acceptance counts stay in [Progress](../PROGRESS.md) and the [parity matrix](../PARITY_MATRIX.md).

Windows snapshot after P0.16 checked Temporary Files Clear. **91 built-ins**, with **52 Stage 1, 32 Stage 2, 7 Stage 3, 0 Stage 4 and 0 Stage 5**. **39** have real GPUI functionality within the stated route. **0** have Search admission alone. **52** remain without a verified functional GPUI route. The separate P0 readiness denominator is **19 workflows**, with **16 at Stage 2** and **3 at Stage 3 or higher**.

December 13 Storage Health checkpoint. The current Windows rows count **91 built-ins**, with **13 Stage 1, 65 Stage 2, 13 Stage 3, 0 Stage 4 and 0 Stage 5**. The historical snapshot and tier table describe the earlier checkpoint.

| Priority tier · built-ins only | Assigned | Current target met | Started below target | Pending | Blocked by an external dependency |
| --- | --- | --- | --- | --- | --- |
| P0 | 21 | 2 | 18 | 1 | 0 |
| P1 | 16 | 4 | 6 | 6 | 0 |
| P2 | 27 | 7 | 0 | 20 | 0 |
| P3 | 25 | 1 | 0 | 24 | 0 |
| P4 | 2 | 0 | 1 | 1 | 0 |

The P2 interim floor is Stage 2. P4's existing functional Clipboard History is preserved below final target and further work is deferred. Native-only gaps stay visible in the readiness and checkpoint records. Application workflows are counted separately because several include registered routes.

| Priority tier · separate workflow view | Assigned | Current target met | Started below target | Pending | Blocked by an external dependency |
| --- | --- | --- | --- | --- | --- |
| P0 · readiness workflows | 19 | 3 | 16 | 0 | 0 |
| P1 · Dashboard, useful widgets and File Preview | 4 | 0 | 4 | 0 | 0 |
| P2 · represented by its built-ins | 0 | 0 | 0 | 0 | 0 |
| P3 · other workspace and companion groups above | 5 | 0 | 0 | 5 | 0 |
| P4 · Radial companion group | 1 | 0 | 0 | 1 | 0 |
