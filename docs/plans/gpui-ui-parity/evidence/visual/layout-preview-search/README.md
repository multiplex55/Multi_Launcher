# Layout Preview Search Windows reference

The stable stock launcher, SHA-256 `C2D689EAD8F2DDDE59EE37493D46A0B6E5D68605EF5A8C79CD9FA9E830802BCF`, ran in a disposable Layout-only profile with the Paste Sequences shortcuts unset. Its fixture `layouts.json` contained one saved layout, `LayoutOwnedFixture`, and one saved matcher, `title=LayoutOwnedWindow`, in group `Witness`, with the work-area-relative rectangle `[0.10, 0.20, 0.30, 0.40]`.

Search for `layout show LayoutOwnedFixture` displayed a single Window 1 row with the exact fixture matcher, rectangle, group, and default monitor and desktop labels. The row was observed without activating it. The owned launcher exited. The [stock Search capture](stock-owned-passive.jpg) is the passive reference for the later GPUI replay.

A follow-up added `LayoutOwnedMulti` with two different saved window titles and rectangles in groups `Witness` and `Spare`. Stock Search displayed both rows in order. `layout show LayoutOwnedMulti --only Witness` retained just the first row. Both disposable stores have SHA-256 `5A719CDC4C062F64347D9F4C22EFF111EA2899599196A3B26266E02E0FA7642F`.

The positive viewer preflight found that the desktop test identity associates `.txt` with Notepad++. The replay stopped before launching a viewer. Exact output bytes and association behavior can be tested through the injected viewer. A native effect replay remains open for an isolated viewer profile.

## Paired Windows passive replay

Both frontends ran stable build `EF9F3196EA58B71FCA7107BA6630EB2E089608EA9388DDB987250942E2433B5D` with the matching fixture stores. Both showed the exact single saved row and showed both multi-layout rows in order. Each of `--only Witness` and `--only=Witness` returned only the first multi-layout row. The store hashes stayed unchanged, both owned launchers exited, and no viewer opened.

- [egui two saved rows](layout-preview-paired-egui.jpg)
- [GPUI two saved rows](layout-preview-paired-gpui.jpg)
