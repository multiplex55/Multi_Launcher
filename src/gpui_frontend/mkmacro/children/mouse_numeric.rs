//! Numeric controls for the mouse action drafts.
use super::*;
use action_draft::{CLICK_COUNT, CLICK_PROCESS, CLICK_X, CLICK_Y, ClickTarget, MoveMode, Payload};
use numeric_fields::{Field, IntegerSpec, Style};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MouseField {
    Coordinate {
        start: usize,
        target: ClickTarget,
        y: bool,
    },
    SearchId {
        start: usize,
    },
    ClickCount,
    MoveDuration,
    DragDuration,
    ScrollNotches,
}

impl MouseField {
    fn mouse_target(editor: &Editor, start: usize) -> Option<ClickTarget> {
        if !matches!(
            &editor.payload,
            Payload::MouseClick { .. }
                | Payload::MouseMove(_)
                | Payload::MouseDrag(_)
                | Payload::PixelCheck(_)
        ) {
            return None;
        }
        editor.payload.coordinate_target_at(start)
    }

    pub(super) fn index(self, editor: &Editor) -> Option<usize> {
        match self {
            Self::Coordinate { start, target, y } => {
                if !matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow
                    | ClickTarget::Image | ClickTarget::Pixel) || Self::mouse_target(editor, start) != Some(target)
                { return None; }
                Some(start + if y { CLICK_Y } else { CLICK_X })
            }
            Self::SearchId { start } => (Self::mouse_target(editor, start) == Some(ClickTarget::Pixel))
                .then_some(start + CLICK_PROCESS),
            Self::ClickCount => matches!(editor.payload, Payload::MouseClick { .. }).then_some(CLICK_COUNT),
            Self::MoveDuration => matches!(&editor.payload, Payload::MouseMove(draft) if draft.mode() == MoveMode::Smooth)
                .then_some(CLICK_COUNT),
            Self::DragDuration => matches!(editor.payload, Payload::MouseDrag(_)).then_some(CLICK_COUNT),
            Self::ScrollNotches => matches!(&editor.payload, Payload::MouseScroll { i32_delta, .. }
                if multi_launcher::mkmacro::editor_mutation::mouse_scroll_notches(*i32_delta).is_some()).then_some(0),
        }
    }

    pub(super) fn integer_spec(self) -> IntegerSpec {
        match self {
            Self::Coordinate { .. } => IntegerSpec::new(i128::from(i32::MIN), i128::from(i32::MAX)),
            // A newly selected pixel target starts at zero. Apply still requires a real ID.
            Self::SearchId { .. } | Self::DragDuration => IntegerSpec::new(0, i128::from(u64::MAX)),
            Self::ClickCount => IntegerSpec::new(1, 1_000_000),
            Self::MoveDuration => IntegerSpec::new(1, 86_400_000),
            Self::ScrollNotches => IntegerSpec::new(
                1,
                i128::from(multi_launcher::mkmacro::editor_mutation::MAX_MOUSE_SCROLL_NOTCHES),
            ),
        }
    }
}

impl Pane {
    #[inline(never)]
    pub(super) fn mouse_numeric_input(
        &self,
        field: MouseField,
        label: &'static str,
        width: f32,
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(index) = self.editor.as_ref().and_then(|editor| field.index(editor)) else {
            return Empty.into_any_element();
        };
        div()
            .id(("mkmacro-mouse-number", index as u64))
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new(label).id("label"))
            .child(self.scalar_input(
                Field::Mouse(field),
                label,
                width,
                Style::Normal,
                !enabled,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    pub(super) fn mouse_point_fields(
        &self,
        start: usize,
        target: ClickTarget,
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Position").id("mkmacro-click-position"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.mouse_numeric_input(
                        MouseField::Coordinate {
                            start,
                            target,
                            y: false,
                        },
                        "X",
                        100.,
                        enabled,
                        cx,
                    ))
                    .child(self.mouse_numeric_input(
                        MouseField::Coordinate {
                            start,
                            target,
                            y: true,
                        },
                        "Y",
                        100.,
                        enabled,
                        cx,
                    )),
            )
            .into_any_element()
    }
}
