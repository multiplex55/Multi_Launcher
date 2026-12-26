use super::*;
use gpui_kit::component::input::{Input, NumberInput};
use multi_launcher::notes_markdown::print_layout::Margins;

// Kit reserves two 32 px steppers before laying out the editable value.
pub(super) const NUMBER_MIN_WIDTH: f32 = 144.;

pub(super) fn settings_width(viewport_width: f32) -> f32 {
    ((viewport_width - 16.) / 2.).clamp(210., 310.)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PaperChoice {
    Letter,
    A4,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum MarginChoice {
    Narrow,
    Standard,
    Wide,
    Custom,
}

impl MarginChoice {
    fn points(self) -> Option<f32> {
        match self {
            Self::Narrow => Some(36.),
            Self::Standard => Some(54.),
            Self::Wide => Some(72.),
            Self::Custom => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Width,
    Height,
    Top,
    Right,
    Bottom,
    Left,
    Body,
    Code,
    Title,
    Header,
    Footer,
}

impl Field {
    const ALL: [Self; 11] = [
        Self::Width,
        Self::Height,
        Self::Top,
        Self::Right,
        Self::Bottom,
        Self::Left,
        Self::Body,
        Self::Code,
        Self::Title,
        Self::Header,
        Self::Footer,
    ];
    const MARGINS: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    // Kit labels default to their call site. Scope each repeated label,
    // unit and input to the field, even when optional rows appear.
    fn row_id(self) -> (&'static str, usize) {
        ("print-layout-field", self as usize)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Width => "Width",
            Self::Height => "Height",
            Self::Top => "Top",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
            Self::Body => "Body",
            Self::Code => "Code",
            Self::Title => "Title (optional)",
            Self::Header => "Header",
            Self::Footer => "Footer",
        }
    }

    fn initial(self) -> &'static str {
        match self {
            Self::Width => "612",
            Self::Height => "792",
            Self::Top | Self::Right | Self::Bottom | Self::Left => "54",
            Self::Body => "11",
            Self::Code => "9",
            Self::Title | Self::Header | Self::Footer => "",
        }
    }

    fn range(self) -> Option<(f32, f32)> {
        match self {
            Self::Width | Self::Height => Some((72., 2880.)),
            Self::Top | Self::Right | Self::Bottom | Self::Left => Some((0., 1440.)),
            Self::Body | Self::Code => Some((6., 48.)),
            Self::Title | Self::Header | Self::Footer => None,
        }
    }
}

pub(super) struct LayoutControls {
    paper: PaperChoice,
    orientation: Orientation,
    margins: MarginChoice,
    inputs: [Entity<InputState>; 11],
    _subscriptions: Vec<Subscription>,
}

impl LayoutControls {
    pub(super) fn new(window: &mut Window, cx: &mut Context<PrintPreview>) -> Self {
        Self::with_values(window, cx, |field| field.initial().into())
    }

    pub(super) fn rebind(&self, window: &mut Window, cx: &mut Context<PrintPreview>) -> Self {
        let values = self.inputs.each_ref().map(|input| input.read(cx).value());
        let mut layout = Self::with_values(window, cx, |field| values[field as usize].clone());
        layout.paper = self.paper;
        layout.orientation = self.orientation;
        layout.margins = self.margins;
        layout
    }

    fn with_values(
        window: &mut Window,
        cx: &mut Context<PrintPreview>,
        text: impl Fn(Field) -> SharedString,
    ) -> Self {
        let inputs = Field::ALL.map(|field| {
            cx.new(|cx| {
                let input = InputState::new(window, cx).default_value(text(field));
                if let Some((min, max)) = field.range() {
                    input.min(min.into()).max(max.into()).step(1.)
                } else {
                    input
                }
            })
        });
        let subscriptions = inputs
            .iter()
            .map(|input| {
                cx.subscribe(input, |preview, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        preview.layout_changed(cx);
                    }
                })
            })
            .collect();
        Self {
            paper: PaperChoice::Letter,
            orientation: Orientation::Portrait,
            margins: MarginChoice::Standard,
            inputs,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn settings(&self, cx: &App) -> Result<PrintSettings, String> {
        Self::settings_from_input(self.paper, self.orientation, self.margins, |field| {
            self.inputs[field as usize].read(cx).value()
        })
    }

    fn settings_from_input(
        paper: PaperChoice,
        orientation: Orientation,
        margins: MarginChoice,
        text: impl Fn(Field) -> SharedString,
    ) -> Result<PrintSettings, String> {
        let points = |field: Field| {
            let value = text(field);
            let (min, max) = field.range().unwrap_or_default();
            value
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|value| (min..=max).contains(value))
                .ok_or_else(|| format!("{} must be between {min} and {max} points.", field.label()))
        };
        let paper = match paper {
            PaperChoice::Letter => Paper::Letter,
            PaperChoice::A4 => Paper::A4,
            PaperChoice::Custom => Paper::Custom {
                width: points(Field::Width)?,
                height: points(Field::Height)?,
            },
        };
        let margins = match margins.points() {
            Some(points) => Margins {
                top: points,
                right: points,
                bottom: points,
                left: points,
            },
            None => Margins {
                top: points(Field::Top)?,
                right: points(Field::Right)?,
                bottom: points(Field::Bottom)?,
                left: points(Field::Left)?,
            },
        };
        let settings = PrintSettings {
            paper,
            orientation,
            margins,
            body_size: points(Field::Body)?,
            code_size: points(Field::Code)?,
            title: text(Field::Title).to_string(),
            header: text(Field::Header).to_string(),
            footer: text(Field::Footer).to_string(),
        };
        settings.geometry().map_err(str::to_owned)?;
        Ok(settings)
    }

    fn number(&self, field: Field) -> impl IntoElement {
        div()
            .id(field.row_id())
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new(field.label()))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w(px(NUMBER_MIN_WIDTH + 24.))
                    .items_center()
                    .gap_1()
                    .child(
                        NumberInput::new(&self.inputs[field as usize])
                            .accessibility_label(field.label())
                            .min_w(px(NUMBER_MIN_WIDTH)),
                    )
                    .child(Label::new("pt")),
            )
    }

    pub(super) fn render(&self, width: f32, cx: &Context<PrintPreview>) -> impl IntoElement {
        div()
            .id("note-print-settings")
            .w(px(width))
            .flex_shrink_0()
            .min_h(px(0.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .pr_2()
            .child(Label::new("Paper"))
            .child(
                div().flex().flex_wrap().gap_1().children(
                    [
                        (PaperChoice::Letter, "Letter"),
                        (PaperChoice::A4, "A4"),
                        (PaperChoice::Custom, "Custom"),
                    ]
                    .map(|(paper, label)| {
                        Button::new(("print-paper", paper as usize))
                            .label(label)
                            .small()
                            .selected(self.paper == paper)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if paper == PaperChoice::Custom && view.layout.paper != paper {
                                    for field in [Field::Width, Field::Height] {
                                        view.layout.inputs[field as usize].update(
                                            cx,
                                            |input, cx| {
                                                input.set_value(field.initial(), window, cx)
                                            },
                                        );
                                    }
                                }
                                view.layout.paper = paper;
                                view.layout_changed(cx);
                            }))
                    }),
                ),
            )
            .when(self.paper == PaperChoice::Custom, |panel| {
                panel.child(self.number(Field::Width)).child(self.number(Field::Height))
            })
            .child(
                div().flex().gap_1().children(
                    [
                        (Orientation::Portrait, "Portrait"),
                        (Orientation::Landscape, "Landscape"),
                    ]
                    .map(|(orientation, label)| {
                        Button::new(("print-orientation", orientation as usize))
                            .label(label)
                            .small()
                            .selected(self.orientation == orientation)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.layout.orientation = orientation;
                                view.layout_changed(cx);
                            }))
                    }),
                ),
            )
            .child(Label::new("Margins"))
            .child(
                div().flex().flex_wrap().gap_1().children(
                    [
                        (MarginChoice::Narrow, "Narrow"),
                        (MarginChoice::Standard, "Standard"),
                        (MarginChoice::Wide, "Wide"),
                        (MarginChoice::Custom, "Custom"),
                    ]
                    .map(|(margins, label)| {
                        Button::new(("print-margins", margins as usize))
                            .label(label)
                            .small()
                            .selected(self.margins == margins)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let previous = view.layout.margins;
                                if margins == MarginChoice::Custom
                                    && let Some(points) = previous.points()
                                {
                                    for field in Field::MARGINS {
                                        view.layout.inputs[field as usize].update(
                                            cx,
                                            |input, cx| {
                                                input.set_value(points.to_string(), window, cx)
                                            },
                                        );
                                    }
                                }
                                view.layout.margins = margins;
                                view.layout_changed(cx);
                            }))
                    }),
                ),
            )
            .when(self.margins == MarginChoice::Custom, |panel| {
                panel.children(Field::MARGINS.map(|field| self.number(field)))
            })
            .child(Label::new("Text"))
            .child(self.number(Field::Body))
            .child(self.number(Field::Code))
            .children([Field::Title, Field::Header, Field::Footer].map(|field| {
                div()
                    .id(field.row_id())
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(Label::new(field.label()))
                    .child(Input::new(&self.inputs[field as usize]).aria_label(field.label()))
            }))
            .child(Label::new(
                "Header and footer tokens: {title}, {date}, {page}, {pages}",
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, LayoutControls, MarginChoice, Orientation, PaperChoice};

    #[test]
    fn print_numeric_rows_fit_the_stepper_value_and_unit_at_minimum_and_factory_sizes() {
        use super::{NUMBER_MIN_WIDTH, settings_width};
        use super::super::{DEFAULT_SIZE, MIN_SIZE};
        assert!(NUMBER_MIN_WIDTH - 2. * 32. >= 72.);
        for width in [MIN_SIZE.width, DEFAULT_SIZE.width, 920.] {
            let available = settings_width(width) - 8.;
            assert!(available >= 60. + NUMBER_MIN_WIDTH + 24.);
        }
        assert!(settings_width(320.) - 8. >= NUMBER_MIN_WIDTH + 24.);
    }

    #[test]
    fn print_layout_field_scopes_are_unique_with_custom_paper_and_margins() {
        let ids = Field::ALL.map(Field::row_id);
        assert_eq!(ids.into_iter().collect::<std::collections::HashSet<_>>().len(), Field::ALL.len());
        for field in [Field::Body, Field::Code, Field::Title, Field::Header, Field::Footer] {
            assert_eq!(ids[field as usize], field.row_id());
        }
    }

    #[test]
    fn print_layout_controls_apply_custom_values_and_reject_invalid_geometry() {
        let input = |field: Field| {
            match field {
                Field::Width => "500",
                Field::Height => "720",
                Field::Left => "36",
                Field::Body => "12",
                Field::Header => "{title} {page}",
                Field::Title => "Draft title",
                _ => field.initial(),
            }
            .into()
        };
        let settings = LayoutControls::settings_from_input(
            PaperChoice::Custom,
            Orientation::Landscape,
            MarginChoice::Custom,
            input,
        )
        .unwrap();
        let geometry = settings.geometry().unwrap();
        assert_eq!((geometry.width, geometry.height), (720., 500.));
        assert_eq!(settings.margins.left, 36.);
        assert_eq!(settings.body_size, 12.);
        assert_eq!(settings.header, "{title} {page}");
        assert_eq!(settings.title, "Draft title");

        let invalid = LayoutControls::settings_from_input(
            PaperChoice::Letter,
            Orientation::Portrait,
            MarginChoice::Custom,
            |field| {
                match field {
                    Field::Left | Field::Right => "450",
                    _ => field.initial(),
                }
                .into()
            },
        );
        assert!(invalid.is_err());
    }
}
