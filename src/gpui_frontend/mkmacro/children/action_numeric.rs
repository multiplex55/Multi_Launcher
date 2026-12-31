use super::numeric_fields::{Field, IntegerSpec, Style};
use super::*;
use action_draft::Payload;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ActionField {
    WaitTimeout,
    WaitPoll,
    WindowTimeout,
    WindowPoll,
    WindowX,
    WindowY,
    WindowWidth,
    WindowHeight,
    Desktop,
    RegionX,
    RegionY,
    RegionWidth,
    RegionHeight,
    RegionClicks,
    RegionPadding,
    Visual(usize, VisualRole),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum VisualRole {
    Position,
    Dimension,
    Tolerance,
    SearchId,
    PixelTimeout,
    Timeout,
    Poll,
    OcrPoll,
    Occurrence,
    Clicks,
    Offset,
    Frames,
}

fn visual_role(payload: &Payload, count: usize, index: usize) -> Option<VisualRole> {
    use VisualRole::*;
    use action_draft::Kind;
    let expected = match payload {
        Payload::PixelCheck(_) => return (count == 9 && index == 8).then_some(Tolerance),
        Payload::PixelFind(_) | Payload::Screenshot(_) | Payload::VisualWait(_) => 20,
        Payload::Image { .. }
        | Payload::Ocr {
            kind: Kind::OcrRead,
            ..
        } => 21,
        Payload::Ocr { .. } => 30,
        _ => return None,
    };
    if count != expected {
        return None;
    }
    Some(match (payload, index) {
        (_, 0 | 1) => Position,
        (_, 2 | 3) => Dimension,
        (Payload::PixelFind(_), 11)
        | (Payload::Image { .. }, 13)
        | (Payload::VisualWait(_), 18) => Tolerance,
        (Payload::PixelFind(_), 12) => SearchId,
        (Payload::PixelFind(_), 13) => PixelTimeout,
        (Payload::Image { .. }, 11) | (Payload::VisualWait(_), 15) => Timeout,
        (Payload::PixelFind(_), 14)
        | (Payload::Image { .. }, 12)
        | (Payload::VisualWait(_), 16) => Poll,
        (Payload::VisualWait(_), 19) => Frames,
        (
            Payload::Ocr {
                kind: Kind::OcrRead,
                ..
            },
            _,
        ) => return None,
        (Payload::Ocr { .. }, 16) => Occurrence,
        (Payload::Ocr { .. }, 17) => Timeout,
        (Payload::Ocr { .. }, 18) => OcrPoll,
        (
            Payload::Ocr {
                kind: Kind::OcrClick,
                ..
            },
            27,
        ) => Clicks,
        (
            Payload::Ocr {
                kind: Kind::OcrClick,
                ..
            },
            28 | 29,
        ) => Offset,
        _ => return None,
    })
}

impl ActionField {
    pub(super) fn visible(self, editor: &Editor, cx: &App) -> bool {
        let value = |index: usize| editor.fields.get(index).map(|input| input.read(cx).value());
        let pair_enabled = |start| {
            [start, start + 1]
                .into_iter()
                .any(|index| value(index).is_some_and(|text| !text.is_empty()))
        };
        match self {
            Self::Visual(_, VisualRole::Position | VisualRole::Dimension) => {
                value(4).is_some_and(|text| text.as_str() == "Rectangle")
            }
            Self::Visual(_, VisualRole::Occurrence) => {
                value(15).is_some_and(|text| text.as_str() == "Nth")
            }
            Self::WindowX | Self::WindowY => pair_enabled(4),
            Self::WindowWidth | Self::WindowHeight => pair_enabled(6),
            _ => true,
        }
    }

    fn layout(payload: &Payload) -> &'static [Self] {
        use ActionField::*;
        match payload {
            Payload::WaitUntil { .. } => &[WaitTimeout, WaitPoll],
            Payload::Window { wait: Some(_), .. } => &[WindowTimeout, WindowPoll],
            Payload::WindowMoveResize(_) => &[WindowX, WindowY, WindowWidth, WindowHeight],
            Payload::DesktopGoTo(_) => &[Desktop],
            Payload::ClickWithinRegion(_) => &[
                RegionX,
                RegionY,
                RegionWidth,
                RegionHeight,
                RegionClicks,
                RegionPadding,
            ],
            _ => &[],
        }
    }

    // Window actions place their four matcher strings before the numeric fields.
    fn start(payload: &Payload) -> usize {
        match payload {
            Payload::Window { .. } | Payload::WindowMoveResize(_) => 4,
            _ => 0,
        }
    }

    pub(super) fn for_index(editor: &Editor, index: usize) -> Option<Self> {
        if let Some(role) = visual_role(&editor.payload, editor.payload_field_count, index) {
            return Some(Self::Visual(index, role));
        }
        let layout = Self::layout(&editor.payload);
        let start = Self::start(&editor.payload);
        if editor.payload_field_count != start + layout.len() {
            return None;
        }
        layout.get(index.checked_sub(start)?).copied()
    }

    pub(super) fn index(self, editor: &Editor) -> Option<usize> {
        if let Self::Visual(index, _) = self {
            return (Self::for_index(editor, index) == Some(self)).then_some(index);
        }
        let offset = Self::layout(&editor.payload)
            .iter()
            .position(|field| *field == self)?;
        let index = Self::start(&editor.payload) + offset;
        Self::for_index(editor, index).map(|_| index)
    }

    pub(super) fn integer_spec(self) -> IntegerSpec {
        use ActionField::*;
        use VisualRole::*;
        let (min, max) = match self {
            WaitTimeout | WindowTimeout | Visual(_, Timeout) => (0, 86_400_000),
            WaitPoll | WindowPoll | Visual(_, Poll) => (1, 86_400_000),
            WindowX | WindowY | Visual(_, Offset | Position) => {
                (i128::from(i32::MIN), i128::from(i32::MAX))
            }
            WindowWidth | WindowHeight | Desktop | Visual(_, Occurrence | Dimension) => {
                (1, i128::from(u32::MAX))
            }
            RegionX | RegionY => (-10_000_000, 10_000_000),
            RegionWidth | RegionHeight => (1, 100_000_000),
            RegionClicks | Visual(_, Clicks) => (1, 1_000_000),
            RegionPadding => (0, 100_000_000),
            Visual(_, Tolerance) => (0, 255),
            Visual(_, SearchId) => (1, i128::from(u64::MAX)),
            Visual(_, PixelTimeout) => (0, i128::from(u64::MAX)),
            Visual(_, OcrPoll) => (100, 86_400_000),
            Visual(_, Frames) => (1, 1000),
        };
        IntegerSpec::new(min, max)
    }
}

impl Pane {
    pub(super) fn visual_input(
        &self,
        editor: &Editor,
        index: usize,
        label: &'static str,
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(field) = Field::for_index(editor, index) else {
            return Input::new(&editor.fields[index])
                .aria_label(label)
                .disabled(!enabled)
                .into_any_element();
        };
        self.scalar_input(field, label, 280., Style::Normal, !enabled, cx)
    }

    pub(super) fn window_number(
        &self,
        index: usize,
        label: &'static str,
        width: f32,
        enabled: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(field) = self
            .editor
            .as_ref()
            .and_then(|editor| ActionField::for_index(editor, index))
        else {
            return Empty.into_any_element();
        };
        div()
            .id(("mkmacro-click-field", index))
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new(label).id("mkmacro-click-field-label"))
            .child(self.scalar_input(
                Field::Action(field),
                label,
                width,
                Style::Normal,
                !enabled,
                cx,
            ))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{ActionField, Payload, action_draft::Kind};
    use ActionField::*;

    #[test]
    fn visual_numbers_do_not_capture_output_names_or_picker_text() {
        use super::{VisualRole::*, visual_role};
        for (kind, slots) in [
            (
                Kind::ImageFind,
                &[(11, Timeout), (12, Poll), (13, Tolerance)][..],
            ),
            (
                Kind::ImageClick,
                &[(11, Timeout), (12, Poll), (13, Tolerance)][..],
            ),
            (Kind::OcrRead, &[][..]),
            (
                Kind::OcrFind,
                &[(16, Occurrence), (17, Timeout), (18, OcrPoll)][..],
            ),
            (
                Kind::OcrClick,
                &[
                    (16, Occurrence),
                    (17, Timeout),
                    (18, OcrPoll),
                    (27, Clicks),
                    (28, Offset),
                    (29, Offset),
                ][..],
            ),
            (
                Kind::PixelFind,
                &[
                    (11, Tolerance),
                    (12, SearchId),
                    (13, PixelTimeout),
                    (14, Poll),
                ][..],
            ),
            (Kind::PixelCheck, &[(8, Tolerance)][..]),
            (
                Kind::WaitForVisualChange,
                &[(15, Timeout), (16, Poll), (18, Tolerance), (19, Frames)][..],
            ),
            (Kind::CaptureScreenshot, &[][..]),
        ] {
            let payload = Payload::from_action(kind.default_action()).unwrap();
            let count = payload.values().len();
            let actual: Vec<_> = (4..count)
                .filter_map(|index| visual_role(&payload, count, index).map(|role| (index, role)))
                .collect();
            assert_eq!(actual, slots, "{kind:?}");
            assert!(visual_role(&payload, count + 1, 0).is_none());
            if kind != Kind::PixelCheck {
                assert_eq!(visual_role(&payload, count, 0), Some(Position));
                assert_eq!(visual_role(&payload, count, 3), Some(Dimension));
            }
        }
    }

    #[test]
    fn numeric_layout_leaves_matchers_and_step_settings_alone() {
        for (kind, start, expected) in [
            (
                Kind::WindowMoveResize,
                4,
                &[WindowX, WindowY, WindowWidth, WindowHeight][..],
            ),
            (Kind::WindowWait, 4, &[WindowTimeout, WindowPoll][..]),
            (Kind::WaitUntil, 0, &[WaitTimeout, WaitPoll][..]),
            (Kind::DesktopGoTo, 0, &[Desktop][..]),
            (
                Kind::ClickWithinRegion,
                0,
                &[
                    RegionX,
                    RegionY,
                    RegionWidth,
                    RegionHeight,
                    RegionClicks,
                    RegionPadding,
                ][..],
            ),
        ] {
            let payload = Payload::from_action(kind.default_action()).unwrap();
            assert_eq!(payload.values().len(), start + expected.len());
            assert_eq!(ActionField::start(&payload), start);
            assert_eq!(ActionField::layout(&payload), expected);
        }
    }

    #[test]
    fn integer_limits_distinguish_optional_zero_and_signed_positions() {
        for field in [WindowTimeout, WaitTimeout, RegionPadding] {
            assert_eq!(field.integer_spec().min, 0);
        }
        for field in [
            WindowPoll,
            WaitPoll,
            RegionWidth,
            RegionHeight,
            Desktop,
            WindowWidth,
            WindowHeight,
            RegionClicks,
        ] {
            assert_eq!(field.integer_spec().min, 1);
        }
        assert_eq!(RegionX.integer_spec().min, -10_000_000);
        assert_eq!(WindowY.integer_spec().min, i128::from(i32::MIN));
        assert_eq!(RegionClicks.integer_spec().max, 1_000_000);
        assert_eq!(Desktop.integer_spec().max, i128::from(u32::MAX));
    }
}
