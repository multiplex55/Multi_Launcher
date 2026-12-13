# Layout Preview Search Windows reference

The stable stock launcher, SHA-256 `C2D689EAD8F2DDDE59EE37493D46A0B6E5D68605EF5A8C79CD9FA9E830802BCF`, ran in a disposable Layout-only profile with the Paste Sequences shortcuts unset. Its fixture `layouts.json` contained one saved layout, `LayoutOwnedFixture`, and one saved matcher, `title=LayoutOwnedWindow`, in group `Witness`, with the work-area-relative rectangle `[0.10, 0.20, 0.30, 0.40]`.

Search for `layout show LayoutOwnedFixture` displayed a single Window 1 row with the exact fixture matcher, rectangle, group, and default monitor and desktop labels. The row was observed without activating it. The owned launcher exited. The [stock Search capture](stock-owned-passive.jpg) is the passive reference for the later GPUI replay.
