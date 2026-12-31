use super::*;
use super::super::action_draft::ClickTarget;
#[path = "condition_visual.rs"]
mod visual;
#[path = "condition_monitors.rs"]
mod monitors;
use multi_launcher::mkmacro::{
    DiagnosticSeverity, MkCompareOp, MkCondition, MkCoordinateTarget, MkImageRef, MkPoint, MkValue, MkWindowMatcher,
    validate_authored_condition,
};

pub(super) struct Tree {
    root: Node,
    next_id: u64,
    opening: Rc<std::cell::Cell<u64>>,
}

struct Node {
    id: u64,
    kind: NodeKind,
}

/// Numeric fields in a visual condition have different meanings across modes,
/// even when they share an input slot.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VisualScalar {
    RegionX,
    RegionY,
    RegionWidth,
    RegionHeight,
    PixelX,
    PixelY,
    PixelSearchId,
    PixelTolerance,
    ImageTolerance,
    OcrOccurrence,
}

impl VisualScalar {
    pub(super) fn integer_spec(self) -> super::numeric_fields::IntegerSpec {
        use super::numeric_fields::IntegerSpec;
        match self {
            Self::RegionWidth | Self::RegionHeight => IntegerSpec::new(1, u32::MAX.into()),
            Self::RegionX | Self::RegionY | Self::PixelX | Self::PixelY => IntegerSpec::new(i32::MIN.into(), i32::MAX.into()),
            Self::PixelSearchId => IntegerSpec::new(0, u64::MAX.into()),
            Self::PixelTolerance | Self::ImageTolerance => IntegerSpec::new(0, 255),
            Self::OcrOccurrence => IntegerSpec::new(1, u32::MAX.into()),
        }
    }

    fn index(self) -> usize {
        match self {
            Self::RegionX | Self::PixelX => 0,
            Self::RegionY | Self::PixelY => 1,
            Self::RegionWidth => 2,
            Self::RegionHeight => 3,
            Self::PixelSearchId => 3,
            Self::PixelTolerance => 8,
            Self::ImageTolerance => 11,
            Self::OcrOccurrence => 16,
        }
    }

    fn available(self, target: Option<ClickTarget>, image: bool, region: &str, occurrence: &str) -> bool {
        match self {
            Self::RegionX | Self::RegionY | Self::RegionWidth | Self::RegionHeight =>
                target.is_none() && region == "Rectangle",
            Self::PixelX | Self::PixelY => matches!(target,
                Some(ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow
                    | ClickTarget::Image | ClickTarget::Pixel)),
            Self::PixelSearchId => target == Some(ClickTarget::Pixel),
            Self::PixelTolerance => target.is_some(),
            Self::ImageTolerance => target.is_none() && image,
            Self::OcrOccurrence => target.is_none() && !image && occurrence == "Nth",
        }
    }

    fn bound_field<'a, T>(
        self, fields: &'a [T], target: Option<ClickTarget>, image: bool, region: &str, occurrence: &str,
    ) -> Option<&'a T> {
        self.available(target, image, region, occurrence).then(|| fields.get(self.index())).flatten()
    }
}

/// A flat presentation keeps GPUI layout depth independent of condition depth.
/// Controls still refer to their owning nodes by stable ID.
enum PresentationRow<'a> {
    Condition(&'a Node, usize),
    Add(&'a Node, usize),
    Remove(&'a Node, u64, usize),
}

fn presentation_rows(root: &Node) -> Vec<PresentationRow<'_>> {
    let mut pending = vec![PresentationRow::Condition(root, 0)];
    let mut rows = Vec::new();
    while let Some(row) = pending.pop() {
        if let PresentationRow::Condition(node, depth) = &row {
            let child_depth = depth.saturating_add(1);
            match &node.kind {
                NodeKind::Not(child) => pending.push(PresentationRow::Condition(child, child_depth)),
                NodeKind::All(children) | NodeKind::Any(children) => {
                    pending.push(PresentationRow::Add(node, child_depth));
                    for child in children.iter().rev() {
                        pending.push(PresentationRow::Remove(node, child.id, child_depth));
                        pending.push(PresentationRow::Condition(child, child_depth));
                    }
                }
                _ => {}
            }
        }
        rows.push(row);
    }
    rows
}

fn presentation_row(
    id: (&'static str, u64), depth: usize, content: AnyElement, border: gpui::Hsla,
) -> AnyElement {
    // Keep deep trees usable in a narrow window without limiting their depth.
    const MAX_INDENT: usize = 8;
    div().id(id).flex().flex_col().min_w(px(0.)).gap_1()
        .when(depth > 0, |row| row.ml(px(depth.min(MAX_INDENT) as f32 * 8.))
            .pl(px(8.)).border_l_1().border_color(border))
        .when(depth > MAX_INDENT, |row| row.child(
            Label::new(format!("Level {}", depth.saturating_add(1)))
                .id("condition-depth").text_size(px(12.)),
        ))
        .child(content).into_any_element()
}

enum NodeKind {
    All(Vec<Node>),
    Any(Vec<Node>),
    Not(Box<Node>),
    Variable {
        name: Entity<InputState>,
        comparison: MkCompareOp,
        value: Value,
    },
    Window {
        predicate: WindowPredicate,
        fields: [Entity<InputState>; 4],
        empty: EmptyCriteria,
        _observers: [Subscription; 4],
    },
    PreviousImage(PreviousImage),
    Visual {
        draft: visual::Draft,
        fields: Vec<Entity<InputState>>,
        regions: Option<super::visual_regions::Drafts>,
        title_edit: Rc<std::cell::Cell<Option<usize>>>,
        found: bool,
        revision: Rc<std::cell::Cell<u64>>,
        _observers: Vec<Subscription>,
    },
}

#[derive(Clone)]
struct PreviousImage {
    image: Option<MkImageRef>,
    found: bool,
    identity: Rc<()>,
}

impl PreviousImage {
    fn new(image: Option<MkImageRef>, found: bool) -> Self {
        Self { image, found, identity: Rc::new(()) }
    }

    fn apply(&mut self, issued: &Self, image: Option<MkImageRef>, found: bool) -> bool {
        if !Rc::ptr_eq(&self.identity, &issued.identity)
            || self.image != issued.image || self.found != issued.found
        {
            return false;
        }
        self.image = image;
        self.found = found;
        self.identity = Rc::new(());
        true
    }
}

enum Value {
    String(Entity<InputState>),
    Number(Entity<InputState>),
    Boolean(bool),
    Point([Entity<InputState>; 2]),
    Null,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Variable,
    Window(WindowPredicate),
    Image,
    PreviousImage,
    Ocr,
    Pixel,
    All,
    Any,
    Not,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowPredicate {
    Exists,
    Active,
}

impl WindowPredicate {
    fn condition(self, matcher: MkWindowMatcher) -> MkCondition {
        match self {
            Self::Exists => MkCondition::WindowExists { matcher },
            Self::Active => MkCondition::WindowActive { matcher },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    String,
    Number,
    Boolean,
    Point,
    Null,
}

#[derive(Clone, PartialEq)]
enum Setting {
    Kind(Kind),
    Comparison(MkCompareOp),
    ValueType(ValueKind),
}

const COMPARISONS: [(&str, MkCompareOp); 10] = [
    ("Equals", MkCompareOp::Eq),
    ("Not equal", MkCompareOp::NotEq),
    ("Less than", MkCompareOp::Less),
    ("Less than or equal", MkCompareOp::LessOrEq),
    ("Greater than", MkCompareOp::Greater),
    ("Greater than or equal", MkCompareOp::GreaterOrEq),
    ("Contains", MkCompareOp::Contains),
    ("Starts with", MkCompareOp::StartsWith),
    ("Ends with", MkCompareOp::EndsWith),
    ("Regex", MkCompareOp::Regex),
];

const KINDS: [(&str, Kind); 10] = [
    ("Variable comparison", Kind::Variable),
    ("Window exists", Kind::Window(WindowPredicate::Exists)),
    ("Window active", Kind::Window(WindowPredicate::Active)),
    ("Search image now", Kind::Image),
    ("Previous image result", Kind::PreviousImage),
    ("Search text now", Kind::Ocr),
    ("Pixel matches", Kind::Pixel),
    ("ALL", Kind::All),
    ("ANY", Kind::Any),
    ("NOT", Kind::Not),
];

const VALUE_KINDS: [(&str, ValueKind); 5] = [
    ("String", ValueKind::String),
    ("Number", ValueKind::Number),
    ("Boolean", ValueKind::Boolean),
    ("Point", ValueKind::Point),
    ("Null", ValueKind::Null),
];

impl Kind {
    fn group_description(self) -> Option<&'static str> {
        match self {
            Self::All => Some("All conditions must match"),
            Self::Any => Some("At least one condition must match"),
            Self::Not => Some("The nested condition must not match"),
            _ => None,
        }
    }

    fn default_condition(self) -> MkCondition {
        match self {
            Self::Variable => MkCondition::Variable {
                name: "value".into(),
                op: MkCompareOp::Eq,
                value: MkValue::String(String::new()),
            },
            Self::Window(predicate) => predicate.condition(MkWindowMatcher {
                title: Some("Window".into()),
                ..Default::default()
            }),
            Self::Image => MkCondition::ImageSearch {
                search: multi_launcher::mkmacro::MkImageSearchCondition {
                    image: Default::default(), region: Default::default(), tolerance: 0,
                    alpha: Default::default(), return_point: Default::default(),
                },
                found: true,
            },
            Self::PreviousImage => MkCondition::PreviousImageResult { image: None, found: true },
            Self::Ocr => MkCondition::OcrTextSearch {
                search: multi_launcher::mkmacro::MkOcrSearchCondition {
                    search: multi_launcher::mkmacro::MkOcrSearchSpec { text: "Text".into(), ..Default::default() },
                },
                found: true,
            },
            Self::Pixel => MkCondition::PixelResult {
                target: MkCoordinateTarget::Screen { point: MkPoint::default() },
                color: "#000000".into(), tolerance: 0,
            },
            Self::All => MkCondition::All { conditions: vec![] },
            Self::Any => MkCondition::Any { conditions: vec![] },
            Self::Not => MkCondition::Not {
                condition: Box::new(Self::Variable.default_condition()),
            },
        }
    }
}

impl ValueKind {
    fn default_value(self) -> MkValue {
        match self {
            Self::String => MkValue::String(String::new()),
            Self::Number => MkValue::Number(0.),
            Self::Boolean => MkValue::Boolean(false),
            Self::Point => MkValue::Point(MkPoint::default()),
            Self::Null => MkValue::Null,
        }
    }
}

fn input(value: String, window: &mut Window, cx: &mut Context<Pane>) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).default_value(value))
}

fn read_input(field: &Entity<InputState>, cx: &App) -> Result<String, String> {
    let state = field.read(cx);
    if state.has_active_composition() {
        return Err("Finish entering the condition before applying it.".into());
    }
    Ok(state.value().to_string())
}

impl Value {
    fn new(value: MkValue, window: &mut Window, cx: &mut Context<Pane>) -> Self {
        match value {
            MkValue::String(text) => Self::String(input(text, window, cx)),
            MkValue::Number(number) => Self::Number(input(number.to_string(), window, cx)),
            MkValue::Boolean(value) => Self::Boolean(value),
            MkValue::Point(point) => Self::Point([
                input(point.x.to_string(), window, cx),
                input(point.y.to_string(), window, cx),
            ]),
            MkValue::Null => Self::Null,
        }
    }

    fn kind(&self) -> ValueKind {
        match self {
            Self::String(_) => ValueKind::String,
            Self::Number(_) => ValueKind::Number,
            Self::Boolean(_) => ValueKind::Boolean,
            Self::Point(_) => ValueKind::Point,
            Self::Null => ValueKind::Null,
        }
    }

    fn compose(&self, cx: &App) -> Result<MkValue, String> {
        match self {
            Self::String(field) => Ok(MkValue::String(read_input(field, cx)?)),
            Self::Number(field) => {
                let value = parse_number(&read_input(field, cx)?)
                    .ok_or("Enter a finite comparison number.")?;
                Ok(MkValue::Number(value))
            }
            Self::Boolean(value) => Ok(MkValue::Boolean(*value)),
            Self::Point([x, y]) => {
                let coordinate = |field| -> Result<i32, String> {
                    read_input(field, cx)?.trim().parse().map_err(|_| {
                        "Enter a signed whole number for each point coordinate.".into()
                    })
                };
                Ok(MkValue::Point(MkPoint {
                    x: coordinate(x)?,
                    y: coordinate(y)?,
                }))
            }
            Self::Null => Ok(MkValue::Null),
        }
    }

    fn inputs(&self) -> &[Entity<InputState>] {
        match self {
            Self::String(field) | Self::Number(field) => std::slice::from_ref(field),
            Self::Point(fields) => fields,
            Self::Boolean(_) | Self::Null => &[],
        }
    }

    fn inputs_mut(&mut self) -> &mut [Entity<InputState>] {
        match self {
            Self::String(field) | Self::Number(field) => std::slice::from_mut(field),
            Self::Point(fields) => fields,
            Self::Boolean(_) | Self::Null => &mut [],
        }
    }
}

fn parse_number(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

// A blank input cannot distinguish an absent criterion from a persisted Some("").
// In particular, even an empty regex takes precedence over a title substring.
#[derive(Clone, Copy, Default)]
struct EmptyCriteria([bool; 4]);

impl EmptyCriteria {
    fn edited(&mut self, index: usize, nonempty: bool) -> Option<usize> {
        self.0[index] = false;
        let other = match (index, nonempty) {
            (1, true) => 2,
            (2, true) => 1,
            _ => return None,
        };
        self.0[other] = false;
        Some(other)
    }

    fn present(self, index: usize, text: &str) -> bool {
        self.0[index] || !text.is_empty()
    }
}

fn matcher_values(matcher: MkWindowMatcher) -> ([String; 4], EmptyCriteria) {
    let criteria = [
        matcher.process,
        matcher.title,
        matcher.title_regex,
        matcher.class,
    ];
    let empty = EmptyCriteria(criteria.each_ref().map(|value| value.as_deref() == Some("")));
    (criteria.map(Option::unwrap_or_default), empty)
}

fn compose_matcher(values: [String; 4], empty: EmptyCriteria) -> MkWindowMatcher {
    let [process, title, title_regex, class] = values;
    let criterion = |index, text: String| empty.present(index, &text).then_some(text);
    MkWindowMatcher {
        process: criterion(0, process),
        title: criterion(1, title),
        title_regex: criterion(2, title_regex),
        class: criterion(3, class),
    }
}

fn validate_leaf(condition: MkCondition) -> Result<MkCondition, String> {
    if let Some(error) = validate_authored_condition(&condition)
        .into_iter()
        .find(|diagnostic| diagnostic.severity == DiagnosticSeverity::Fatal)
    {
        return Err(error.message);
    }
    Ok(condition)
}

fn observe_matcher(
    id: u64,
    fields: &[Entity<InputState>; 4],
    window: &mut Window,
    cx: &mut Context<Pane>,
) -> [Subscription; 4] {
    std::array::from_fn(|index| {
        cx.subscribe_in(
            &fields[index],
            window,
            move |pane, source, event: &InputEvent, window, cx| {
                if !matches!(event, InputEvent::Change)
                    || !pane.in_host(window)
                    || !pane.interactive(cx)
                {
                    return;
                }
                let Some(NodeKind::Window { fields, empty, .. }) = pane
                    .editor
                    .as_mut()
                    .and_then(|editor| editor.condition.as_mut())
                    .and_then(|tree| tree.root.find_mut(id))
                    .map(|node| &mut node.kind)
                else {
                    return;
                };
                if fields[index].entity_id() != source.entity_id() {
                    return;
                }
                if let Some(other) = empty.edited(index, !source.read(cx).value().is_empty())
                    && !fields[other].read(cx).value().is_empty()
                {
                    fields[other].update(cx, |input, cx| input.set_value("", window, cx));
                }
                cx.notify();
            },
        )
    })
}

fn visual_matcher_peer(target: Option<ClickTarget>, region: &str, index: usize) -> Option<usize> {
    let (title, regex) = match target {
        Some(ClickTarget::MatchedWindow) => (4, 5),
        Some(_) => return None,
        None if matches!(region, "Window" | "Client Area") => (7, 8),
        None => return None,
    };
    match index {
        i if i == title => Some(regex),
        i if i == regex => Some(title),
        _ => None,
    }
}

fn observe_visual(
    id: u64, fields: &[Entity<InputState>], revision: &Rc<std::cell::Cell<u64>>,
    title_edit: &Rc<std::cell::Cell<Option<usize>>>,
    window: &mut Window, cx: &mut Context<Pane>,
) -> Vec<Subscription> {
    fields.iter().enumerate().map(|(index, field)| {
        let revision = revision.clone();
        let title_edit = title_edit.clone();
        cx.subscribe_in(field, window, move |pane, source, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                revision.set(revision.get().wrapping_add(1));
                if pane.in_host(window) && pane.interactive(cx)
                    && let Some(NodeKind::Visual { draft, fields, revision: current, .. }) = pane
                        .editor.as_ref().and_then(|editor| editor.condition.as_ref())
                        .and_then(|tree| tree.root.find(id)).map(|node| &node.kind)
                    && Rc::ptr_eq(&revision, current)
                    && fields.get(index).is_some_and(|field| field.entity_id() == source.entity_id())
                {
                    pane.region_capture_error = None;
                    let region = if draft.is_pixel() { String::new() } else {
                        fields.get(4).map_or_else(String::new, |field| field.read(cx).value().to_string())
                    };
                    if !draft.is_pixel() && matches!(region.as_str(), "Window" | "Client Area")
                        && matches!(index, 7 | 8)
                    {
                        title_edit.set(Some(index));
                    }
                    if !source.read(cx).value().is_empty()
                        && let Some(other) = visual_matcher_peer(draft.target(), &region, index)
                        && let Some(peer) = fields.get(other)
                        && !peer.read(cx).value().is_empty()
                    {
                        peer.update(cx, |input, cx| input.set_value("", window, cx));
                    }
                }
                cx.notify();
            }
        })
    }).collect()
}

impl Node {
    fn new(
        condition: MkCondition,
        next: &mut u64,
        window: &mut Window,
        cx: &mut Context<Pane>,
    ) -> Self {
        enum Task {
            Visit(MkCondition),
            Group { id: u64, count: usize, all: bool },
            Not { id: u64 },
        }
        let mut pending = vec![Task::Visit(condition)];
        let mut built: Vec<Node> = Vec::new();
        while let Some(task) = pending.pop() {
            let condition = match task {
                Task::Group { id, count, all } => {
                    // Each visited child contributes exactly one node, in source order.
                    let children = built.split_off(built.len() - count);
                    built.push(Self { id, kind: if all { NodeKind::All(children) } else { NodeKind::Any(children) } });
                    continue;
                }
                Task::Not { id } => {
                    let child = built.pop().expect("visited Not child");
                    built.push(Self { id, kind: NodeKind::Not(Box::new(child)) });
                    continue;
                }
                Task::Visit(condition) => condition,
            };
            let id = *next;
            *next += 1;
            let kind = match condition {
                MkCondition::All { conditions } => {
                    pending.push(Task::Group { id, count: conditions.len(), all: true });
                    pending.extend(conditions.into_iter().rev().map(Task::Visit));
                    continue;
                }
                MkCondition::Any { conditions } => {
                    pending.push(Task::Group { id, count: conditions.len(), all: false });
                    pending.extend(conditions.into_iter().rev().map(Task::Visit));
                    continue;
                }
                MkCondition::Not { condition } => {
                    pending.push(Task::Not { id });
                    pending.push(Task::Visit(*condition));
                    continue;
                }
                MkCondition::Variable { name, op, value } => NodeKind::Variable {
                    name: input(name, window, cx),
                    comparison: op,
                    value: Value::new(value, window, cx),
                },
                MkCondition::WindowExists { matcher } => {
                    Self::window_kind(id, WindowPredicate::Exists, matcher, window, cx)
                }
                MkCondition::WindowActive { matcher } => {
                    Self::window_kind(id, WindowPredicate::Active, matcher, window, cx)
                }
                MkCondition::PreviousImageResult { image, found } => {
                    NodeKind::PreviousImage(PreviousImage::new(image, found))
                }
                condition @ (MkCondition::ImageSearch { .. } | MkCondition::OcrTextSearch { .. } | MkCondition::PixelResult { .. }) => {
                    let found = match &condition {
                        MkCondition::ImageSearch { found, .. } | MkCondition::OcrTextSearch { found, .. } => *found,
                        _ => true,
                    };
                    Self::visual_kind(id, condition, found, window, cx)
                }
            };
            built.push(Self { id, kind });
        }
        built.pop().expect("visited root condition")
    }

    fn visual_kind(id: u64, condition: MkCondition, found: bool, window: &mut Window, cx: &mut Context<Pane>) -> NodeKind {
        let Some(draft) = visual::Draft::from_condition(condition) else { unreachable!("visual condition required") };
        let values = draft.values();
        let regions = (!draft.is_pixel()).then(|| super::visual_regions::Drafts::new(&values)).flatten();
        let fields: Vec<_> = values.into_iter().map(|value| input(value, window, cx)).collect();
        let revision = Rc::new(std::cell::Cell::new(0_u64));
        let title_edit = Rc::new(std::cell::Cell::new(None));
        let observers = observe_visual(id, &fields, &revision, &title_edit, window, cx);
        NodeKind::Visual { draft, fields, regions, title_edit, found, revision, _observers: observers }
    }

    fn window_kind(
        id: u64,
        predicate: WindowPredicate,
        matcher: MkWindowMatcher,
        window: &mut Window,
        cx: &mut Context<Pane>,
    ) -> NodeKind {
        let (values, empty) = matcher_values(matcher);
        let fields = values.map(|text| input(text, window, cx));
        NodeKind::Window {
            predicate,
            empty,
            _observers: observe_matcher(id, &fields, window, cx),
            fields,
        }
    }

    fn kind(&self) -> Option<Kind> {
        match &self.kind {
            NodeKind::All(_) => Some(Kind::All),
            NodeKind::Any(_) => Some(Kind::Any),
            NodeKind::Not(_) => Some(Kind::Not),
            NodeKind::Variable { .. } => Some(Kind::Variable),
            NodeKind::Window { predicate, .. } => Some(Kind::Window(*predicate)),
            NodeKind::PreviousImage(_) => Some(Kind::PreviousImage),
            NodeKind::Visual { draft, .. } => Some(if draft.is_pixel() { Kind::Pixel } else if draft.is_image() { Kind::Image } else { Kind::Ocr }),
        }
    }

    fn children(&self) -> &[Node] {
        match &self.kind {
            NodeKind::All(nodes) | NodeKind::Any(nodes) => nodes,
            NodeKind::Not(child) => std::slice::from_ref(child.as_ref()),
            _ => &[],
        }
    }

    fn children_mut(&mut self) -> &mut [Node] {
        match &mut self.kind {
            NodeKind::All(nodes) | NodeKind::Any(nodes) => nodes,
            NodeKind::Not(child) => std::slice::from_mut(child.as_mut()),
            _ => &mut [],
        }
    }

    fn find(&self, id: u64) -> Option<&Self> {
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            if node.id == id { return Some(node); }
            pending.extend(node.children().iter().rev());
        }
        None
    }

    fn find_mut(&mut self, id: u64) -> Option<&mut Self> {
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            if node.id == id { return Some(node); }
            pending.extend(node.children_mut().iter_mut().rev());
        }
        None
    }

    fn remove_child(&mut self, id: u64) -> bool {
        let (NodeKind::All(children) | NodeKind::Any(children)) = &mut self.kind else {
            return false;
        };
        let Some(index) = children
            .iter()
            .position(|node| node.id == id)
        else {
            return false;
        };
        children.remove(index);
        true
    }

    fn collect_inputs(&self, out: &mut Vec<Entity<InputState>>) {
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            if let NodeKind::Variable { name, value, .. } = &node.kind {
                out.push(name.clone());
                out.extend(value.inputs().iter().cloned());
            } else if let NodeKind::Window { fields, .. } = &node.kind {
                out.extend(fields.iter().cloned());
            } else if let NodeKind::Visual { fields, .. } = &node.kind {
                out.extend(fields.iter().cloned());
            }
            pending.extend(node.children().iter().rev());
        }
    }

    fn adopt_inputs(
        &mut self,
        inputs: &mut impl Iterator<Item = Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Pane>,
    ) {
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            if let NodeKind::Variable { name, value, .. } = &mut node.kind {
                for field in std::iter::once(name).chain(value.inputs_mut()) {
                    if let Some(adopted) = inputs.next() {
                        *field = adopted;
                    }
                }
            } else if let NodeKind::Window { fields, _observers, .. } = &mut node.kind {
                for (field, adopted) in fields.iter_mut().zip(inputs.by_ref()) {
                    *field = adopted;
                }
                *_observers = observe_matcher(node.id, fields, window, cx);
            } else if let NodeKind::Visual { fields, revision, title_edit, _observers, .. } = &mut node.kind {
                for (field, adopted) in fields.iter_mut().zip(inputs.by_ref()) {
                    *field = adopted;
                }
                revision.set(revision.get().wrapping_add(1));
                *_observers = observe_visual(node.id, fields, revision, title_edit, window, cx);
            }
            pending.extend(node.children_mut().iter_mut().rev());
        }
    }

    fn compose(&self, cx: &App) -> Result<MkCondition, String> {
        enum Task<'a> {
            Visit(&'a Node),
            Group { count: usize, all: bool },
            Not,
        }
        let mut pending = vec![Task::Visit(self)];
        let mut built = Vec::new();
        while let Some(task) = pending.pop() {
            match task {
                Task::Visit(node) => match &node.kind {
                    NodeKind::All(children) | NodeKind::Any(children) => {
                        pending.push(Task::Group { count: children.len(), all: matches!(&node.kind, NodeKind::All(_)) });
                        pending.extend(children.iter().rev().map(Task::Visit));
                    }
                    NodeKind::Not(child) => {
                        pending.push(Task::Not);
                        pending.push(Task::Visit(child));
                    }
                    _ => built.push(node.compose_leaf(cx)?),
                },
                Task::Group { count, all } => {
                    let children = built.split_off(built.len() - count);
                    built.push(if all { MkCondition::All { conditions: children } }
                        else { MkCondition::Any { conditions: children } });
                }
                Task::Not => {
                    let child = built.pop().ok_or("Condition child changed.")?;
                    built.push(MkCondition::Not { condition: Box::new(child) });
                }
            }
        }
        built.pop().ok_or_else(|| "Condition tree changed.".into())
    }

    fn compose_leaf(&self, cx: &App) -> Result<MkCondition, String> {
        match &self.kind {
            NodeKind::All(_) | NodeKind::Any(_) | NodeKind::Not(_) => Err("Expected a condition leaf.".into()),
            NodeKind::PreviousImage(previous) => validate_leaf(MkCondition::PreviousImageResult {
                image: previous.image.clone(),
                found: previous.found,
            }),
            NodeKind::Visual { draft, fields, title_edit, found, .. } => {
                let values = fields.iter().map(|field| read_input(field, cx)).collect::<Result<Vec<_>, _>>()?;
                let values = values.iter().map(String::as_str).collect::<Vec<_>>();
                let mut condition = draft.compose(&values, *found).map_err(str::to_owned)?;
                if let Some(edited) = title_edit.get() {
                    super::visual_regions::finish_condition_title(&mut condition, &values, edited);
                }
                validate_leaf(condition)
            }
            NodeKind::Window {
                predicate, fields, empty, ..
            } => {
                let [process, title, regex, class] = fields.each_ref().map(|f| read_input(f, cx));
                let matcher = compose_matcher([process?, title?, regex?, class?], *empty);
                validate_leaf(predicate.condition(matcher))
            }
            NodeKind::Variable {
                name,
                comparison,
                value,
            } => {
                validate_leaf(MkCondition::Variable {
                    name: read_input(name, cx)?,
                    op: comparison.clone(),
                    value: value.compose(cx)?,
                })
            }
        }
    }

    fn setting(&self, setting: &Setting) -> Option<Setting> {
        match setting {
            Setting::Kind(_) => self.kind().map(Setting::Kind),
            Setting::Comparison(_) => match &self.kind {
                NodeKind::Variable { comparison, .. } => {
                    Some(Setting::Comparison(comparison.clone()))
                }
                _ => None,
            },
            Setting::ValueType(_) => match &self.kind {
                NodeKind::Variable { value, .. } => Some(Setting::ValueType(value.kind())),
                _ => None,
            },
        }
    }
}

impl Tree {
    pub(super) fn new(condition: MkCondition, window: &mut Window, cx: &mut Context<Pane>) -> Self {
        let mut next_id = 1;
        let root = Node::new(condition, &mut next_id, window, cx);
        Self {
            root,
            next_id,
            opening: Default::default(),
        }
    }

    pub(super) fn inputs(&self) -> Vec<Entity<InputState>> {
        let mut inputs = vec![];
        self.root.collect_inputs(&mut inputs);
        inputs
    }

    pub(super) fn numeric_input(
        &self, node: u64, scalar: super::numeric_fields::ConditionScalar, cx: &App,
    ) -> Option<&Entity<InputState>> {
        use super::numeric_fields::ConditionScalar;
        match (&self.root.find(node)?.kind, scalar) {
            (NodeKind::Variable { value: Value::Number(field), .. }, ConditionScalar::Number) => Some(field),
            (NodeKind::Variable { value: Value::Point([x, _]), .. }, ConditionScalar::X) => Some(x),
            (NodeKind::Variable { value: Value::Point([_, y]), .. }, ConditionScalar::Y) => Some(y),
            (NodeKind::Visual { draft, fields, .. }, ConditionScalar::Visual(scalar)) => {
                let region = fields.get(4)?.read(cx).value().to_string();
                let occurrence = fields.get(15).map(|field| field.read(cx).value().to_string()).unwrap_or_default();
                scalar.bound_field(fields, draft.target(), draft.is_image(), &region, &occurrence)
            }
            _ => None,
        }
    }

    pub(super) fn contains_ocr(&self) -> bool {
        let mut pending = vec![&self.root];
        while let Some(node) = pending.pop() {
            if matches!(&node.kind, NodeKind::Visual { draft, .. } if !draft.is_image() && !draft.is_pixel()) {
                return true;
            }
            pending.extend(node.children());
        }
        false
    }

    pub(super) fn adopt_inputs(
        &mut self,
        mut inputs: impl Iterator<Item = Entity<InputState>>,
        window: &mut Window,
        cx: &mut Context<Pane>,
    ) {
        self.root.adopt_inputs(&mut inputs, window, cx);
    }

    pub(super) fn compose(&self, cx: &App) -> Result<MkCondition, String> {
        self.root.compose(cx)
    }
}

#[derive(Clone)]
struct Route {
    node: u64,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    draft: EntityId,
}

impl Route {
    fn resolve<'a>(
        &self,
        root: &'a Node,
        mount: &utility_mount::MountReceipt,
        receipt: Receipt,
        draft: EntityId,
    ) -> Option<&'a Node> {
        if !self.mount.is_current() || !self.mount.matches(mount)
            || self.receipt != receipt || self.draft != draft
        {
            return None;
        }
        root.find(self.node)
    }

    fn current(&self, pane: &Pane, window: &mut Window, cx: &mut Context<Pane>) -> bool {
        self.mount.matches(&pane.mount)
            && self.receipt == pane.receipt
            && pane.in_host(window)
            && pane.interactive(cx)
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && pane
                .editor
                .as_ref()
                .is_some_and(|editor| editor.comment.entity_id() == self.draft)
    }
}

#[derive(Clone)]
pub(super) struct WindowTarget {
    route: Route,
    offer: CatalogOffer,
}

// A picker owns one visual leaf and the complete authored field snapshot.
// Node IDs are never reused within a tree. Field identity also fences rebuilds.
#[derive(Clone)]
pub(super) struct VisualTarget {
    route: Route,
    fields: Vec<(Entity<InputState>, String)>,
    kind: VisualPickerKind,
    revision: Rc<std::cell::Cell<u64>>,
    issued_revision: u64,
    visibility_revision: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum VisualPickerKind { Region, Window, Point, Color }

fn condition_target_available(target: ClickTarget, has_images: bool) -> bool {
    target != ClickTarget::Image || has_images
}

fn visual_picker_field_range(
    kind: VisualPickerKind, pixel_target: Option<ClickTarget>, region_mode: &str,
) -> Option<std::ops::Range<usize>> {
    match (kind, pixel_target, region_mode) {
        (VisualPickerKind::Region, None, "Rectangle") => Some(0..4),
        (VisualPickerKind::Window, None, "Window" | "Client Area") => Some(6..10),
        (VisualPickerKind::Window, Some(ClickTarget::MatchedWindow), _) => Some(3..7),
        (VisualPickerKind::Point, Some(ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow), _) => Some(0..2),
        (VisualPickerKind::Color, Some(_), _) => Some(7..8),
        _ => None,
    }
}

fn visual_picker_revision_current(
    issued: &Rc<std::cell::Cell<u64>>, issued_revision: u64,
    current: &Rc<std::cell::Cell<u64>>, issued_visibility: Option<u64>, current_visibility: Option<u64>,
) -> bool {
    Rc::ptr_eq(issued, current) && current.get() == issued_revision
        && issued_visibility.is_some() && issued_visibility == current_visibility
}

impl VisualTarget {
    pub(super) fn record_title_edit(&self, editor: &mut Editor, regex: bool) {
        if let Some(NodeKind::Visual { title_edit, revision, .. }) = editor.condition.as_mut()
            .and_then(|tree| tree.root.find_mut(self.route.node))
            .map(|node| &mut node.kind)
            && Rc::ptr_eq(revision, &self.revision)
        {
            title_edit.set(Some(if regex { 8 } else { 7 }));
            revision.set(revision.get().wrapping_add(1));
        }
    }

    pub(super) fn same_target(&self, other: &Self) -> bool {
        self.route.node == other.route.node && self.route.draft == other.route.draft
            && Rc::ptr_eq(&self.revision, &other.revision)
            && self.issued_revision == other.issued_revision
    }
    pub(super) fn node_id(&self) -> u64 { self.route.node }

    fn capture(pane: &Pane, route: &Route, fields: &[Entity<InputState>], kind: VisualPickerKind,
        revision: &Rc<std::cell::Cell<u64>>, cx: &App) -> Self {
        Self {
            route: route.clone(),
            fields: fields.iter().map(|field| (field.clone(), field.read(cx).value().to_string())).collect(),
            kind,
            revision: revision.clone(),
            issued_revision: revision.get(),
            visibility_revision: pane.root.upgrade().and_then(|root| {
                let root = root.read(cx);
                (!root.restart_admission.is_fenced()).then(|| root.root_visibility.request_revision.load(
                    std::sync::atomic::Ordering::Acquire))
            }),
        }
    }

    fn leaf<'a>(&self, pane: &'a Pane, cx: &App) -> Option<(&'a visual::Draft, &'a [Entity<InputState>])> {
        let root = pane.root.upgrade()?;
        let root = root.read(cx);
        if root.restart_admission.is_fenced() || self.visibility_revision != Some(
            root.root_visibility.request_revision.load(std::sync::atomic::Ordering::Acquire))
        { return None; }
        let editor = pane.editor.as_ref()?;
        let node = self.route.resolve(&editor.condition.as_ref()?.root, &pane.mount,
            pane.receipt, editor.comment.entity_id())?;
        let NodeKind::Visual { draft, fields, revision, .. } = &node.kind else { return None; };
        if !visual_picker_revision_current(&self.revision, self.issued_revision, revision,
            self.visibility_revision, Some(root.root_visibility.request_revision.load(std::sync::atomic::Ordering::Acquire)))
        { return None; }
        if (matches!(self.kind, VisualPickerKind::Point | VisualPickerKind::Color) && !draft.is_pixel())
            || (self.kind == VisualPickerKind::Region && draft.is_pixel())
        {
            return None;
        }
        if fields.len() != self.fields.len() || !fields.iter().zip(&self.fields).all(|(field, (issued, value))| {
            field == issued && field.read(cx).value().as_str() == value && !field.read(cx).has_active_composition()
        }) {
            return None;
        }
        Some((draft, fields))
    }

    pub(super) fn test_condition(&self, pane: &Pane, cx: &App) -> Option<MkCondition> {
        let (draft, fields) = self.leaf(pane, cx)?;
        let editor = pane.editor.as_ref()?;
        let node = self.route.resolve(&editor.condition.as_ref()?.root, &pane.mount,
            pane.receipt, editor.comment.entity_id())?;
        let NodeKind::Visual { found, .. } = &node.kind else { return None; };
        let values: Vec<_> = fields.iter().map(|field| field.read(cx).value().to_string()).collect();
        draft.compose(&values.iter().map(String::as_str).collect::<Vec<_>>(), *found).ok()
    }

    pub(super) fn test_region(&self, pane: &Pane, cx: &App) -> Option<multi_launcher::mkmacro::SearchRegion> {
        let (draft, fields) = self.leaf(pane, cx)?;
        let values: Vec<_> = fields.iter().map(|field| field.read(cx).value().to_string()).collect();
        draft.region(&values.iter().map(String::as_str).collect::<Vec<_>>()).ok()
    }

    pub(super) fn current_ocr(&self, pane: &Pane, cx: &App) -> bool {
        matches!(self.leaf(pane, cx), Some((visual::Draft::Ocr(_), _)))
    }

    pub(super) fn set_ocr_language(&self, pane: &Pane, tag: &str, window: &mut Window, cx: &mut Context<Pane>) -> bool {
        let Some((draft, fields)) = self.leaf(pane, cx) else { return false; };
        let visual::Draft::Ocr(_) = draft else { return false; };
        let (Some(mode), Some(value)) = (fields.get(11).cloned(), fields.get(12).cloned()) else { return false; };
        mode.update(cx, |input, cx| input.set_value("Language tag", window, cx));
        value.update(cx, |input, cx| input.set_value(tag.to_owned(), window, cx));
        true
    }

    pub(super) fn picker_fields<'a>(&self, pane: &'a Pane, cx: &App) -> Option<&'a [Entity<InputState>]> {
        let (draft, fields) = self.leaf(pane, cx)?;
        if self.kind == VisualPickerKind::Window { return None; }
        let mode = if draft.is_pixel() { String::new() } else { fields.get(4)?.read(cx).value().to_string() };
        fields.get(visual_picker_field_range(self.kind, draft.target(), &mode)?)
    }

    pub(super) fn window_fields<'a>(&self, pane: &'a Pane, cx: &App) -> Option<&'a [Entity<InputState>]> {
        let (draft, fields) = self.leaf(pane, cx)?;
        if self.kind != VisualPickerKind::Window { return None; }
        let mode = if draft.is_pixel() { String::new() } else { fields.get(4)?.read(cx).value().to_string() };
        fields.get(visual_picker_field_range(self.kind, draft.target(), &mode)?)
    }

    pub(super) fn kind(&self) -> VisualPickerKind { self.kind }

    pub(super) fn position_target(&self, pane: &Pane, cx: &App) -> Option<ClickTarget> {
        self.picker_fields(pane, cx)?;
        self.leaf(pane, cx)?.0.target()
    }

    pub(super) fn image_field<'a>(&self, pane: &'a Pane, cx: &App) -> Option<&'a Entity<InputState>> {
        let (draft, fields) = self.leaf(pane, cx)?;
        if !draft.is_image() { return None; }
        fields.get(10)
    }

    pub(super) fn apply_image(&self, pane: &mut Pane, filename: String, window: &mut Window, cx: &mut Context<Pane>) {
        let Some(field) = self.image_field(pane, cx) else { return; };
        let id = field.entity_id();
        let expected = field.read(cx).value().to_string();
        pane.edit_condition(&self.route, Edit::VisualField {
            index: 10, field: id, expected, value: filename,
        }, window, cx);
    }

    pub(super) fn all_fields<'a>(&self, pane: &'a Pane, cx: &App) -> Option<&'a [Entity<InputState>]> {
        self.leaf(pane, cx).map(|(_, fields)| fields)
    }
}

impl WindowTarget {
    pub(super) fn fields<'a>(&self, pane: &'a Pane, app: &App) -> Option<&'a [Entity<InputState>; 4]> {
        let editor = pane.editor.as_ref()?;
        let manager = pane.manager.upgrade()?;
        if !self.offer.current(manager.read(app)) {
            return None;
        }
        let node = self.route.resolve(
            &editor.condition.as_ref()?.root,
            &pane.mount,
            pane.receipt,
            editor.comment.entity_id(),
        )?;
        let NodeKind::Window { fields, .. } = &node.kind else {
            return None;
        };
        fields
            .iter()
            .all(|field| !field.read(app).has_active_composition())
            .then_some(fields)
    }

    pub(super) fn replace_criteria(&self, editor: &mut Editor) {
        // Use Target also replaces legacy Some("") criteria whose visible
        // text did not change, so input change events alone are insufficient.
        if let Some(NodeKind::Window { empty, .. }) = editor.condition.as_mut()
            .and_then(|tree| tree.root.find_mut(self.route.node))
            .map(|node| &mut node.kind)
        {
            *empty = EmptyCriteria::default();
            editor.error = None;
        }
    }
}

enum Edit {
    Setting {
        opening: u64,
        expected: Setting,
        value: Setting,
    },
    Append,
    Remove(u64),
    Boolean {
        expected: bool,
        selected: bool,
    },
    PreviousImage { issued: PreviousImage, image: Option<MkImageRef>, found: bool },
    VisualField { index: usize, field: EntityId, expected: String, value: String },
    VisualReference { field: EntityId, target: super::super::action_draft::ClickTarget, expected: String, value: String },
    VisualFound { field: EntityId, expected: bool, selected: bool },
    VisualTarget { field: EntityId, expected: super::super::action_draft::ClickTarget, selected: super::super::action_draft::ClickTarget },
}

impl Pane {
    #[inline(never)]
    fn condition_visual_number(
        &self, node: u64, scalar: VisualScalar, label: &'static str, enabled: bool, cx: &Context<Self>,
    ) -> AnyElement {
        use super::numeric_fields::{ConditionScalar, Field, Style};
        div().id(("condition-visual-field", scalar.index() as u64)).flex().flex_col().gap_1()
            .child(Label::new(label).id("condition-visual-label").text_size(px(13.)))
            .child(self.scalar_input(Field::Condition(node, ConditionScalar::Visual(scalar)),
                label, 280., Style::Small24, !enabled, cx))
            .into_any_element()
    }

    #[inline(never)]
    fn condition_visual_fields(
        &self, draft: &visual::Draft, fields: &[Entity<InputState>], found: bool,
        revision: &Rc<std::cell::Cell<u64>>, route: &Route, enabled: bool, cx: &mut Context<Self>,
    ) -> AnyElement {
        use super::super::action_draft::ClickTarget;
        let fill = appearance::to_hsla(appearance::current(cx).palette.window_surface);
        let mut panel = div().id(("mkmacro-condition-visual", route.node)).flex().flex_col().gap_1();
        let field = |index: usize, label: &'static str| {
            div().id(("condition-visual-field", index as u64)).flex().flex_col().gap_1()
                .child(Label::new(label).id("condition-visual-label").text_size(px(13.)))
                .child(div().w(px(280.)).max_w_full()
                    .child(condition_input(&fields[index], label, enabled).bg(fill)))
        };
        if let Some(target) = draft.target() {
            let mut choices = div().flex().flex_wrap().gap_1();
            for choice in ClickTarget::STANDARD {
                let route = route.clone();
                let field = fields[0].entity_id();
                let available = condition_target_available(choice, !self.image_assets.is_empty());
                choices = choices.child(Button::new(("condition-pixel-target", choice as u64))
                    .label(choice.label()).small().disabled(!enabled || choice == target || !available)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        pane.edit_condition(&route, Edit::VisualTarget { field, expected: target, selected: choice }, window, cx);
                    })));
            }
            panel = panel.child(Label::new(format!("Target: {}", target.label())).id("condition-pixel-target-label"))
                .child(choices);
            if matches!(target, ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow) {
                panel = panel.child(self.condition_visual_number(route.node, VisualScalar::PixelX, "X", enabled, cx))
                    .child(self.condition_visual_number(route.node, VisualScalar::PixelY, "Y", enabled, cx));
                if target == ClickTarget::MatchedWindow {
                    for (index, label) in [(3, "Executable"), (4, "Title contains"), (5, "Title regex"), (6, "Class")] {
                        panel = panel.child(field(index, label));
                    }
                    let picker = VisualTarget::capture(self, route, fields, VisualPickerKind::Window, revision, cx);
                    panel = panel.child(Button::new(("condition-pixel-window-picker", route.node))
                        .label("Choose Window…").small().disabled(!enabled)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.open_condition_visual_window_picker(picker.clone(), window, cx);
                        })));
                }
            }
            if target == ClickTarget::Variable {
                panel = panel.child(field(3, "Point variable"));
            }
            if target == ClickTarget::Pixel {
                panel = panel.child(self.condition_visual_number(route.node, VisualScalar::PixelSearchId,
                    "Search ID", enabled, cx));
            }
            if target == ClickTarget::Image {
                let current = fields[3].read(cx).value().to_string();
                panel = panel.child(Label::new(if current.is_empty() {
                    "No reference image selected".to_owned()
                } else { current.clone() }).id("condition-coordinate-image-current"));
                if !current.is_empty() {
                    let reference = MkImageRef::from_filename(current.clone());
                    if !self.image_assets.contains(&reference) {
                        panel = panel.child(Label::new(format!("Missing reference image · {current}"))
                            .id("condition-coordinate-image-missing"));
                    }
                    panel = panel.child(self.image_reference_preview(&reference, cx));
                }
                panel = panel.child(Label::new("Uses the selected image-search result without running a new search.")
                    .id("condition-coordinate-image-description").text_size(px(13.)));
                for (index, image) in self.image_assets.iter().enumerate() {
                    let route = route.clone();
                    let image = image.clone();
                    let field = fields[3].entity_id();
                    let expected = current.clone();
                    let mount = self.mount.clone();
                    let generation = self.image_refresh.clone();
                    panel = panel.child(Button::new(("condition-coordinate-image", index as u64))
                        .label(image.filename().to_owned()).small().selected(current == image.filename())
                        .disabled(!enabled).on_click(cx.listener(move |pane, _, window, cx| {
                            if !visual_image_offer_current(&mount, &pane.mount, &generation, &pane.image_refresh)
                                || !pane.image_assets.contains(&image) { return; }
                            pane.edit_condition(&route, Edit::VisualReference {
                                field, target, expected: expected.clone(), value: image.filename().to_owned(),
                            }, window, cx);
                        })));
                }
            }
            if target == ClickTarget::Image || self.image_assets.is_empty() {
                let route = route.clone();
                panel = panel.child(Button::new(("condition-coordinate-image-refresh", route.node))
                    .label("Refresh reference images").small().disabled(!enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if route.current(pane, window, cx) { pane.refresh_image_assets(cx); }
                    })));
            }
            if self.image_assets.is_empty() {
                panel = panel.child(Label::new("No image results are available in this context.")
                    .id("condition-coordinate-image-unavailable").text_size(px(13.)));
            }
            if matches!(target, ClickTarget::Image | ClickTarget::Pixel) {
                panel = panel.child(Label::new("Offset").id("condition-coordinate-offset"))
                    .child(self.condition_visual_number(route.node, VisualScalar::PixelX, "X", enabled, cx))
                    .child(self.condition_visual_number(route.node, VisualScalar::PixelY, "Y", enabled, cx));
            }
            for (kind, label) in [
                (VisualPickerKind::Point, "Pick Position"),
                (VisualPickerKind::Color, "Pick Color"),
            ] {
                if kind == VisualPickerKind::Point && !matches!(target,
                    ClickTarget::Screen | ClickTarget::ActiveWindow | ClickTarget::MatchedWindow)
                { continue; }
                let picker = VisualTarget::capture(self, route, fields, kind, revision, cx);
                panel = panel.child(Button::new(("condition-pixel-picker", kind as u64))
                    .label(label).small().disabled(!enabled || !cfg!(windows))
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if picker.picker_fields(pane, cx).is_some() {
                            pane.start_condition_position_picker(picker.clone(), window, cx);
                        }
                    })));
            }
            return panel.child(field(7, "Color (#RRGGBB)"))
                .child(self.condition_visual_number(route.node, VisualScalar::PixelTolerance, "Tolerance (0–255)", enabled, cx))
                .into_any_element();
        }
        panel = panel.child(visual_choices(fields, 4, "Search region",
            &["Desktop", "Monitor", "Rectangle", "Window", "Client Area"], route, enabled, cx));
        match fields[4].read(cx).value().as_str() {
            "Monitor" => {
                let target = VisualTarget::capture(self, route, fields, VisualPickerKind::Region, revision, cx);
                panel = panel.child(self.condition_monitor_controls(target, enabled, cx));
            }
            "Rectangle" => {
                for (scalar, label) in [(VisualScalar::RegionX, "X"), (VisualScalar::RegionY, "Y"),
                    (VisualScalar::RegionWidth, "Width"), (VisualScalar::RegionHeight, "Height")]
                {
                    panel = panel.child(self.condition_visual_number(route.node, scalar, label, enabled, cx));
                }
                let picker = VisualTarget::capture(self, route, fields, VisualPickerKind::Region, revision, cx);
                panel = panel.child(Button::new(("condition-region-picker", route.node))
                    .label("Select Region…").small().disabled(!enabled || !cfg!(windows))
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        pane.begin_condition_region_picker(picker.clone(), window, cx);
                    })));
            }
            "Window" | "Client Area" => {
                for (index, label) in [(6, "Executable"), (7, "Title contains"), (8, "Title regex"), (9, "Class")] {
                    panel = panel.child(field(index, label));
                }
                let picker = VisualTarget::capture(self, route, fields, VisualPickerKind::Window, revision, cx);
                let activation = picker.clone();
                panel = panel.child(Button::new(("condition-visual-window-picker", route.node))
                    .label("Choose Window…").small().disabled(!enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        pane.open_condition_visual_window_picker(picker.clone(), window, cx);
                    })))
                    .when(!draft.is_image() && self.review.is_none(), |panel| panel.child(Button::new(("condition-activate-before", route.node))
                        .label("Add Activate Window Before").small().disabled(!enabled)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if let Some(region) = activation.test_region(pane, cx) {
                                pane.queue_activation_region(region, window, cx);
                            }
                        }))));
            }
            _ => {}
        }
        let test_target = VisualTarget::capture(self, route, fields, VisualPickerKind::Region, revision, cx);
        if !draft.is_pixel() {
            panel = panel.child(self.nested_visual_test_control(test_target.clone(), draft.is_image(), cx));
            if let Some(message) = self.visual_test_feedback_message(Some(&test_target), cx) {
                panel = panel.child(Label::new(message.to_owned())
                    .id(("condition-visual-test-feedback", route.node)).text_sm().whitespace_normal());
            }
            if matches!(fields[4].read(cx).value().as_str(), "Desktop" | "Monitor") {
                panel = panel.child(self.condition_monitor_preview_control(test_target.clone(), enabled, cx));
            } else {
                panel = panel.child(self.nested_region_preview_control(test_target.clone(), cx));
            }
        }
        if draft.is_image() {
            let target = VisualTarget::capture(self, route, fields, VisualPickerKind::Region, revision, cx);
            panel = panel.child(field(10, "Managed PNG filename"))
                .child(Button::new(("condition-import-image", route.node)).label("Import PNG")
                    .small().disabled(!enabled).on_click(cx.listener({
                        let target = target.clone();
                        move |pane, _, window, cx| pane.import_image_asset_for(Some(target.clone()), window, cx)
                    })))
                .child(Button::new(("condition-capture-image", route.node)).label("Capture Reference Image")
                    .small().disabled(!enabled).on_click(cx.listener(move |pane, _, window, cx| {
                        pane.begin_condition_image_capture(target.clone(), window, cx);
                    })))
                .child(Button::new(("condition-refresh-images", route.node)).label("Refresh reference images")
                    .small().disabled(!enabled).on_click(cx.listener({
                        let route = route.clone();
                        move |pane, _, window, cx| {
                            if route.current(pane, window, cx) { pane.refresh_image_assets(cx); }
                        }
                    })));
            if let Some(pending) = self.condition_image_pending(route.node, cx) {
                panel = panel.child(pending);
            }
            let image = MkImageRef::from_filename(fields[10].read(cx).value().to_string());
            panel = panel.child(self.image_reference_preview(&image, cx))
                .child(self.image_crop_button(Some(test_target.clone()), cx));
            for (index, image) in self.image_assets.iter().enumerate() {
                let selected = image.filename().to_owned();
                let route = route.clone();
                let mount = self.mount.clone();
                let generation = self.image_refresh.clone();
                let field = fields[10].entity_id();
                let expected = fields[10].read(cx).value().to_string();
                panel = panel.child(Button::new(("condition-reference-image", index as u64))
                    .label(selected.clone()).small().disabled(!enabled)
                    .on_click(cx.listener(move |pane, _, window, cx| {
                        if visual_image_offer_current(&mount, &pane.mount, &generation, &pane.image_refresh)
                            && pane.image_assets.iter().any(|image| image.filename() == selected) {
                            pane.edit_condition(&route, Edit::VisualField {
                                index: 10, field, expected: expected.clone(), value: selected.clone(),
                            }, window, cx);
                        }
                    })));
            }
            panel = panel.child(self.condition_visual_number(route.node, VisualScalar::ImageTolerance, "Color tolerance", enabled, cx))
                .child(visual_choices(fields, 12, "Alpha", &["Compare", "Ignore"], route, enabled, cx))
                .child(visual_choices(fields, 13, "Return point", &["Center", "Top Left"], route, enabled, cx));
        } else {
            panel = panel.child(self.nested_ocr_language_controls(test_target.clone(), cx));
            panel = panel.child(field(10, "Text or template"))
                .child(visual_choices(fields, 11, "OCR language", &["Auto", "Language tag"], route, enabled, cx));
            if fields[11].read(cx).value().as_str() == "Language tag" {
                panel = panel.child(field(12, "Language tag"));
            }
            panel = panel.child(visual_choices(fields, 13, "Match mode", &["Contains", "Whole word phrase", "Regex"], route, enabled, cx))
                .child(visual_choices(fields, 14, "Case sensitive", &["No", "Yes"], route, enabled, cx))
                .child(visual_choices(fields, 15, "Occurrence", &["First", "Nth"], route, enabled, cx));
            if fields[15].read(cx).value().as_str() == "Nth" {
                panel = panel.child(self.condition_visual_number(route.node, VisualScalar::OcrOccurrence,
                    "Occurrence number", enabled, cx));
            }
        }
        let field = fields[0].entity_id();
        let mut expected_choices = div().flex().gap_1();
        for (label, selected) in [("Found", true), ("Not found", false)] {
            let route = route.clone();
            expected_choices = expected_choices.child(Button::new(("condition-found", selected as u64))
                .label(label).small().disabled(!enabled || found == selected)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.edit_condition(&route, Edit::VisualFound { field, expected: found, selected }, window, cx);
                })));
        }
        panel.child(Label::new("Expected").id("condition-expected-label")).child(expected_choices).into_any_element()
    }
    pub(super) fn compact_block_form(&self) -> bool {
        self.compact_repeat_form()
            || self
                .editor
                .as_ref()
                .is_some_and(|editor| editor.condition.is_some())
    }

    fn edit_condition(
        &mut self,
        route: &Route,
        edit: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !route.current(self, window, cx) {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let Some(tree) = &mut editor.condition else {
            return;
        };
        let refresh_monitors = matches!(&edit, Edit::VisualField { index: 4, value, .. }
            if matches!(value.as_str(), "Desktop" | "Monitor"));
        let removing = matches!(edit, Edit::Remove(_));
        let mut reset_numeric = false;
        let Some(node) = tree.root.find_mut(route.node) else {
            return;
        };
        match edit {
            Edit::Setting {
                opening,
                expected,
                value,
            } => {
                if tree.opening.get() != opening || node.setting(&expected) != Some(expected) {
                    return;
                }
                match value {
                    Setting::Kind(kind) if node.kind() != Some(kind) => {
                        *node = Node::new(kind.default_condition(), &mut tree.next_id, window, cx);
                    }
                    Setting::Comparison(op) => {
                        if let NodeKind::Variable { comparison, .. } = &mut node.kind {
                            *comparison = op;
                        }
                    }
                    Setting::ValueType(kind) => {
                        if let NodeKind::Variable { value, .. } = &mut node.kind
                            && value.kind() != kind
                        {
                            *value = Value::new(kind.default_value(), window, cx);
                        }
                    }
                    _ => return,
                }
            }
            Edit::Append => {
                let (NodeKind::All(children) | NodeKind::Any(children)) = &mut node.kind else {
                    return;
                };
                children.push(Node::new(
                    Kind::Variable.default_condition(),
                    &mut tree.next_id,
                    window,
                    cx,
                ));
            }
            Edit::Remove(child) => {
                if !node.remove_child(child) {
                    return;
                }
            }
            Edit::Boolean { expected, selected } => {
                let NodeKind::Variable {
                    value: Value::Boolean(value),
                    ..
                } = &mut node.kind
                else {
                    return;
                };
                if *value != expected {
                    return;
                }
                *value = selected;
            }
            Edit::PreviousImage { issued, image, found } => {
                let NodeKind::PreviousImage(previous) = &mut node.kind else { return; };
                if !previous.apply(&issued, image, found) { return; }
            }
            Edit::VisualField { index, field, expected, value } => {
                let NodeKind::Visual { fields, regions, title_edit, revision, .. } = &mut node.kind else { return; };
                let Some(input) = fields.get(index) else { return; };
                if input.entity_id() != field || input.read(cx).value().as_str() != expected
                    || input.read(cx).has_active_composition() { return; }
                if index == 4 && regions.is_some() {
                    let Some(regions) = regions.as_mut() else { return; };
                    let Some(edited) = super::visual_regions::switch_fields(
                        regions, fields, &value, title_edit.get(), window, cx,
                    ) else { return; };
                    title_edit.set(edited);
                    revision.set(revision.get().wrapping_add(1));
                    reset_numeric = true;
                } else {
                    // The OCR occurrence selector hides or reuses the same numeric input.
                    reset_numeric = index == 15;
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                }
            }
            Edit::VisualReference { field, target, expected, value } => {
                let NodeKind::Visual { fields, draft, .. } = &node.kind else { return; };
                if draft.target() != Some(target) || fields[3].entity_id() != field
                    || fields[3].read(cx).value().as_str() != expected
                    || fields[3].read(cx).has_active_composition() { return; }
                fields[3].update(cx, |input, cx| input.set_value(value, window, cx));
            }
            Edit::VisualFound { field, expected, selected } => {
                let NodeKind::Visual { fields, found, draft, revision, .. } = &mut node.kind else { return; };
                if draft.is_pixel() || fields[0].entity_id() != field || *found != expected { return; }
                *found = selected;
                revision.set(revision.get().wrapping_add(1));
            }
            Edit::VisualTarget { field, expected, selected } => {
                let NodeKind::Visual { fields, draft, revision, .. } = &mut node.kind else { return; };
                if fields[0].entity_id() != field || draft.target() != Some(expected) || selected == expected
                    || !condition_target_available(selected, !self.image_assets.is_empty())
                    || fields.iter().any(|field| field.read(cx).has_active_composition()) { return; }
                draft.select_target(selected);
                for (index, value) in selected.initial_fields() {
                    let value = if selected == ClickTarget::Image && index == 3 {
                        self.image_assets.first().map_or(value, |image| image.filename())
                    } else { value };
                    fields[index].update(cx, |input, cx| input.set_value(value, window, cx));
                }
                revision.set(revision.get().wrapping_add(1));
                reset_numeric = true;
            }
        }
        if reset_numeric {
            self.mouse_numeric_epoch = Rc::new(());
            self.numeric_drag = None;
        }
        editor.error = None;
        self.region_capture_error = None;
        self.ensure_ocr_languages(cx);
        if refresh_monitors && self.visual_monitors.is_none() {
            self.refresh_visual_monitors(cx);
        }
        if removing {
            self.focus_field = None;
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn condition_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = self.editor.as_ref() else {
            return Empty.into_any_element();
        };
        let Some(tree) = editor.condition.as_ref() else {
            return Empty.into_any_element();
        };
        let draft = editor.comment.entity_id();
        let enabled = self.interactive(cx);
        let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
        let route = |node: &Node| Route {
            node: node.id, mount: self.mount.clone(), receipt: self.receipt, draft,
        };
        let mut conditions = div().id("mkmacro-condition-rows").flex().flex_col().min_w(px(0.)).gap_1();
        for row in presentation_rows(&tree.root) {
            let (id, depth, content) = match row {
                PresentationRow::Condition(node, depth) => (
                    ("condition-row", node.id), depth,
                    self.condition_node(node, draft, &tree.opening, enabled, cx),
                ),
                PresentationRow::Add(node, depth) => {
                    let route = route(node);
                    let button = Button::new("mkmacro-if-add-condition")
                        .label("+ Add Condition").small().h(px(28.)).self_start().disabled(!enabled)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.edit_condition(&route, Edit::Append, window, cx);
                        })).into_any_element();
                    (("condition-add-row", node.id), depth, button)
                }
                PresentationRow::Remove(node, child, depth) => {
                    let route = route(node);
                    let button = Button::new("mkmacro-if-remove-condition")
                        .label("Remove").small().h(px(28.)).self_start().disabled(!enabled)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.edit_condition(&route, Edit::Remove(child), window, cx);
                        })).into_any_element();
                    (("condition-remove-row", child), depth, button)
                }
            };
            conditions = conditions.child(presentation_row(id, depth, content, border));
        }
        let conditions = conditions.into_any_element();
        let Some(message) = self.region_capture_error.as_ref() else {
            return conditions;
        };
        div().flex().flex_col().gap_1()
            .child(conditions)
            .child(Label::new(message.clone()).id("mkmacro-condition-visual-status")
                .text_sm().whitespace_normal())
            .into_any_element()
    }

    #[inline(never)]
    fn condition_node(
        &self,
        node: &Node,
        draft: EntityId,
        opening: &Rc<std::cell::Cell<u64>>,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let route = Route {
            node: node.id,
            mount: self.mount.clone(),
            receipt: self.receipt,
            draft,
        };
        let palette = appearance::current(cx).palette;
        let border = appearance::to_hsla(palette.control_border);
        let text_fill = appearance::to_hsla(palette.window_surface);
        let mut panel = div()
            .id(("mkmacro-if-condition", node.id))
            .flex()
            .flex_col()
            .min_w(px(0.))
            .gap_1();
        if let Some(kind) = node.kind() {
            panel = panel
                .py(px(6.))
                .pl_1()
                .pr(px(7.))
                .border_1()
                .rounded(px(4.))
                .border_color(border)
                .child(condition_menu(
                    "mkmacro-if-condition-type",
                    "Condition type",
                    Setting::Kind(kind),
                    KINDS
                        .into_iter()
                        .map(|(label, kind)| (label, Setting::Kind(kind)))
                        .collect(),
                    &route,
                    opening,
                    enabled,
                    cx,
                ));
            if let Some(description) = kind.group_description() {
                panel = panel.child(Label::new(description).id("condition-group-description").text_size(px(13.)));
            }
        }
        match &node.kind {
            NodeKind::Visual { draft: visual, fields, found, revision, .. } => {
                panel = panel.child(self.condition_visual_fields(visual, fields, *found, revision, &route, enabled, cx));
            }
            NodeKind::PreviousImage(previous) => {
                let issued = previous.clone();
                let specific = previous.image.is_some();
                let toggle_image = if specific {
                    None
                } else {
                    Some(self.image_assets.first().cloned().unwrap_or_default())
                };
                let toggle_issued = issued.clone();
                let toggle_route = route.clone();
                let toggle_found = previous.found;
                let toggle_mount = self.mount.clone();
                let toggle_generation = self.image_refresh.clone();
                let owner = cx.weak_entity();
                panel = panel.child(Checkbox::new(("condition-previous-specific", node.id))
                    .checked(specific).disabled(!enabled)
                    .accessibility_label("Use a specific image's latest result")
                    .child(div().flex().items_center().gap_1()
                        .child(CheckboxIndicator::new().checked(specific).size(px(16.))
                            .border_1().border_color(border).rounded(px(3.))
                            .items_center().justify_center().child(if specific { "✓" } else { "" }))
                        .child(Label::new("Use a specific image's latest result")
                            .id("condition-previous-specific-label").text_size(px(13.))))
                    .on_change(move |state, _, window, app| {
                        if (state == CheckboxState::Checked) == specific { return; }
                        let _ = owner.update(app, |pane, cx| {
                            if !specific && !visual_image_offer_current(
                                &toggle_mount, &pane.mount, &toggle_generation, &pane.image_refresh,
                            ) { return; }
                            pane.edit_condition(&toggle_route, Edit::PreviousImage {
                                issued: toggle_issued.clone(), image: toggle_image.clone(), found: toggle_found,
                            }, window, cx);
                        });
                    }));
                if let Some(image) = &previous.image {
                    let selection = if image.filename().is_empty() {
                        "No reference image selected"
                    } else {
                        image.filename()
                    };
                    panel = panel.child(Label::new(format!("Reference image: {selection}"))
                        .id("condition-previous-reference-label").text_size(px(13.)));
                    for (index, asset) in self.image_assets.iter().enumerate() {
                        let asset = asset.clone();
                        let issued = issued.clone();
                        let route = route.clone();
                        let mount = self.mount.clone();
                        let generation = self.image_refresh.clone();
                        let found = previous.found;
                        panel = panel.child(Button::new(("condition-previous-reference", index as u64))
                            .label(asset.filename().to_owned()).small().disabled(!enabled || image == &asset)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if visual_image_offer_current(&mount, &pane.mount, &generation, &pane.image_refresh)
                                    && pane.image_assets.contains(&asset)
                                {
                                    pane.edit_condition(&route, Edit::PreviousImage {
                                        issued: issued.clone(), image: Some(asset.clone()), found,
                                    }, window, cx);
                                }
                            })));
                    }
                    let route = route.clone();
                    panel = panel.child(Button::new(("condition-previous-refresh", node.id))
                        .label("Refresh reference images").small().disabled(!enabled)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            if route.current(pane, window, cx) { pane.refresh_image_assets(cx); }
                        })));
                }
                panel = panel.child(Label::new("Result").id("condition-previous-result-label").text_size(px(13.)));
                for (label, found) in [("Found", true), ("Not found", false)] {
                    let issued = issued.clone();
                    let image = previous.image.clone();
                    let route = route.clone();
                    panel = panel.child(Button::new(("condition-previous-found", found as u64))
                        .label(label).small().disabled(!enabled || previous.found == found)
                        .on_click(cx.listener(move |pane, _, window, cx| {
                            pane.edit_condition(&route, Edit::PreviousImage {
                                issued: issued.clone(), image: image.clone(), found,
                            }, window, cx);
                        })));
                }
            }
            NodeKind::Window { fields, empty, .. } => {
                for (label, field) in ["Executable", "Title contains", "Title regex", "Class"]
                    .into_iter()
                    .zip(fields)
                {
                    panel = panel.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(Label::new(label).id(label).text_size(px(13.)))
                            .child(
                                div()
                                    .min_w(px(0.))
                                    .flex_1()
                                    .child(condition_input(field, label, enabled).bg(text_fill)),
                            ),
                    );
                }
                if empty.present(1, fields[1].read(cx).value().as_str())
                    && empty.present(2, fields[2].read(cx).value().as_str())
                {
                    panel = panel.child(
                        Label::new("Title regex takes precedence over Title contains.")
                            .id("mkmacro-condition-legacy-titles")
                            .text_size(px(12.)),
                    );
                }
                if let Receipt::Manager { macro_id, .. } = self.receipt
                    && let Some(manager) = self.manager.upgrade()
                {
                    let target = WindowTarget {
                        route: route.clone(),
                        offer: CatalogOffer::capture(manager.read(cx), macro_id),
                    };
                    panel = panel.child(
                        Button::new(("mkmacro-condition-choose-window", node.id))
                            .label("Choose Window…")
                            .accessibility_label("Choose Window")
                            .small()
                            .disabled(!enabled)
                            .on_click(cx.listener(move |pane, _, window, cx| {
                                if target.route.current(pane, window, cx) {
                                    pane.open_condition_window_picker(target.clone(), window, cx);
                                }
                            })),
                    );
                }
            }
            NodeKind::Variable {
                name,
                comparison,
                value,
            } => {
                panel = panel
                    .child(
                        div().flex().flex_col()
                            .child(Label::new("Variable name")
                                .id("mkmacro-if-variable-label")
                                .text_size(px(13.)))
                            .child(condition_input(name, "Variable name", enabled).bg(text_fill)),
                    )
                    .child(condition_menu(
                        "mkmacro-if-comparison",
                        "Comparison",
                        Setting::Comparison(comparison.clone()),
                        COMPARISONS
                            .into_iter()
                            .map(|(label, op)| (label, Setting::Comparison(op)))
                            .collect(),
                        &route,
                        opening,
                        enabled,
                        cx,
                    ))
                    .child(condition_menu(
                        "mkmacro-if-value-type",
                        "Type",
                        Setting::ValueType(value.kind()),
                        VALUE_KINDS
                            .into_iter()
                            .map(|(label, kind)| (label, Setting::ValueType(kind)))
                            .collect(),
                        &route,
                        opening,
                        enabled,
                        cx,
                    ))
                    .children(match value {
                        Value::String(field) => Some(condition_value_input(
                            condition_input(field, "Value", enabled).bg(text_fill), 280.,
                        )),
                        Value::Number(field) => {
                            let digits = field.read(cx).value().as_str().chars().take(15).count();
                            let width = 40. + 7. * digits.saturating_sub(3) as f32;
                            Some(condition_value_input(
                                self.scalar_input(super::numeric_fields::Field::Condition(node.id, super::numeric_fields::ConditionScalar::Number),
                                    "Value", width, super::numeric_fields::Style::Small28, !enabled, cx),
                                width,
                            ))
                        }
                        Value::Point(_) => Some(
                            div()
                                .id("mkmacro-if-point")
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(self.scalar_input(super::numeric_fields::Field::Condition(node.id, super::numeric_fields::ConditionScalar::X),
                                    "X", 88., super::numeric_fields::Style::Small24, !enabled, cx))
                                .child(self.scalar_input(super::numeric_fields::Field::Condition(node.id, super::numeric_fields::ConditionScalar::Y),
                                    "Y", 88., super::numeric_fields::Style::Small24, !enabled, cx))
                                .into_any_element(),
                        ),
                        Value::Boolean(value) => {
                            let expected = *value;
                            let owner = cx.weak_entity();
                            let route = route.clone();
                            Some(
                                Checkbox::new("mkmacro-if-boolean")
                                    .checked(expected)
                                    .accessibility_label("Value")
                                    .disabled(!enabled)
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                CheckboxIndicator::new()
                                                    .checked(expected)
                                                    .size(px(16.))
                                                    .border_1()
                                                    .border_color(border)
                                                    .rounded(px(3.))
                                                    .items_center()
                                                    .justify_center()
                                                    .child(if expected { "✓" } else { "" }),
                                            )
                                            .child(
                                                Label::new("Value")
                                                    .id("mkmacro-if-boolean-label")
                                                    .text_size(px(13.)),
                                            ),
                                    )
                                    .on_change(move |state, _, window, app| {
                                        let _ = owner.update(app, |pane, cx| {
                                            pane.edit_condition(
                                                &route,
                                                Edit::Boolean {
                                                    expected,
                                                    selected: state == CheckboxState::Checked,
                                                },
                                                window,
                                                cx,
                                            );
                                        });
                                    })
                                    .into_any_element(),
                            )
                        }
                        Value::Null => None,
                    });
            }
            NodeKind::Not(_) | NodeKind::All(_) | NodeKind::Any(_) => {}
        }
        panel.into_any_element()
    }
}

fn visual_image_offer_current(
    offered_mount: &utility_mount::MountReceipt, current_mount: &utility_mount::MountReceipt,
    offered_generation: &Rc<()>, current_generation: &Rc<()>,
) -> bool {
    offered_mount.is_current() && offered_mount.matches(current_mount)
        && Rc::ptr_eq(offered_generation, current_generation)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn previous_image_edits_preserve_missing_references_and_reject_stale_offers() {
    let missing = MkImageRef::from_filename("missing.png");
    let mut current = PreviousImage::new(Some(missing.clone()), false);
    let issued = current.clone();
    assert!(current.apply(&issued, Some(missing.clone()), true));
    assert!(!current.apply(&issued, None, false));
    assert_eq!(current.image, Some(missing.clone()));
    assert!(current.found);
    let replaced = PreviousImage::new(Some(missing), true);
    assert!(!current.apply(&replaced, None, true));
    let issued = current.clone();
    assert!(current.apply(&issued, None, true));
    assert_eq!(current.image, None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn previous_image_condition_is_an_authorable_kind() {
    assert!(KINDS.iter().any(|(_, kind)| *kind == Kind::PreviousImage));
    assert!(matches!(Kind::PreviousImage.default_condition(),
        MkCondition::PreviousImageResult { image: None, found: true }));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn nested_image_target_retains_managed_filename_as_field_ten() {
    let draft = visual::Draft::from_condition(MkCondition::ImageSearch {
        search: multi_launcher::mkmacro::MkImageSearchCondition {
            image: multi_launcher::mkmacro::MkImageRef::new("nested.png").unwrap(),
            region: multi_launcher::mkmacro::SearchRegion::Window {
                matcher: Default::default(),
            },
            tolerance: 0,
            alpha: multi_launcher::mkmacro::AlphaPolicy::Ignore,
            return_point: multi_launcher::mkmacro::ReturnPoint::TopLeft,
        },
        found: true,
    }).unwrap();
    assert!(draft.is_image());
    assert_eq!(draft.values()[10], "nested.png");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn visual_picker_receipt_rejects_replaced_edited_or_fenced_leaf() {
    let revision = Rc::new(std::cell::Cell::new(4));
    assert!(visual_picker_revision_current(&revision, 4, &revision, Some(9), Some(9)));
    assert!(!visual_picker_revision_current(&revision, 4, &Rc::new(std::cell::Cell::new(4)), Some(9), Some(9)));
    assert!(!visual_picker_revision_current(&revision, 4, &revision, Some(9), Some(10)));
    assert!(!visual_picker_revision_current(&revision, 4, &revision, None, None));
    revision.set(5);
    assert!(!visual_picker_revision_current(&revision, 4, &revision, Some(9), Some(9)));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn nested_pixel_picker_uses_typed_target_and_rejects_changed_mode() {
    use multi_launcher::mkmacro::{MkCoordinateTarget, MkPoint};
    let mut draft = visual::Draft::from_condition(MkCondition::PixelResult {
        target: MkCoordinateTarget::WindowClient {
            matcher: MkWindowMatcher { process: Some("app.exe".into()), ..Default::default() },
            point: MkPoint { x: -17, y: 42 },
        },
        color: "#123456".into(), tolerance: 8,
    }).unwrap();
    let fields = draft.values();
    assert_eq!(fields[0], "-17");
    assert_eq!(fields[3], "app.exe");
    assert_eq!(visual_picker_field_range(VisualPickerKind::Point, draft.target(), ""), Some(0..2));
    assert_eq!(visual_picker_field_range(VisualPickerKind::Color, draft.target(), ""), Some(7..8));
    assert_eq!(visual_picker_field_range(VisualPickerKind::Window, draft.target(), ""), Some(3..7));
    draft.select_target(ClickTarget::Screen);
    assert_eq!(visual_picker_field_range(VisualPickerKind::Window, draft.target(), ""), None);
    assert_eq!(visual_picker_field_range(VisualPickerKind::Region, draft.target(), "Rectangle"), None);
    assert_eq!(visual_picker_field_range(VisualPickerKind::Window, None, "Rectangle"), None);
    for target in [ClickTarget::Variable, ClickTarget::Image, ClickTarget::Pixel] {
        draft.select_target(target);
        assert_eq!(visual_picker_field_range(VisualPickerKind::Point, draft.target(), ""), None);
        assert_eq!(visual_picker_field_range(VisualPickerKind::Window, draft.target(), ""), None);
        assert_eq!(visual_picker_field_range(VisualPickerKind::Color, draft.target(), ""), Some(7..8));
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn visual_picker_route_survives_sibling_edits_and_retires_removed_subtree() {
    let owner = utility_mount::MountOwner::default();
    let mount = owner.attach();
    let receipt = Receipt::Manager { macro_id: 41, origin: Child::Editor { editor: 1, step: Some(51) } };
    let draft = EntityId::from(7);
    let route = Route { node: 5, mount: mount.clone(), receipt, draft };
    let leaf = |id| Node { id, kind: NodeKind::All(vec![]) };
    let mut root = Node { id: 1, kind: NodeKind::All(vec![
        leaf(2), Node { id: 3, kind: NodeKind::Not(Box::new(leaf(5))) },
    ]) };
    assert!(root.remove_child(2));
    assert_eq!(route.resolve(&root, &mount, receipt, draft).unwrap().id, 5);
    *root.find_mut(3).unwrap() = leaf(6);
    assert!(route.resolve(&root, &mount, receipt, draft).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn visual_image_offer_rejects_refresh_and_rehost() {
    let owner = utility_mount::MountOwner::default();
    let mount = owner.attach();
    let generation = Rc::new(());
    assert!(visual_image_offer_current(&mount, &mount, &generation, &generation));
    assert!(!visual_image_offer_current(&mount, &mount, &generation, &Rc::new(())));
    let replacement = owner.attach();
    assert!(!visual_image_offer_current(&mount, &replacement, &generation, &generation));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn visual_condition_validation_rejects_invalid_ocr_and_pixel_targets() {
    use multi_launcher::mkmacro::{MkOcrMatchMode, MkOcrOccurrence, MkOcrSearchCondition, MkOcrSearchSpec};
    let search = MkOcrSearchSpec {
        text: "[".into(), match_mode: MkOcrMatchMode::Regex,
        occurrence: MkOcrOccurrence::Nth(0), ..Default::default()
    };
    assert!(validate_leaf(MkCondition::OcrTextSearch {
        search: MkOcrSearchCondition { search }, found: true,
    }).is_err());
    assert!(validate_leaf(MkCondition::PixelResult {
        target: MkCoordinateTarget::WindowClient { matcher: Default::default(), point: Default::default() },
        color: "#000000".into(), tolerance: 0,
    }).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn visual_numeric_controls_bind_only_to_their_current_mode() {
    use self::VisualScalar as S;
    for (scalar, index, min, max) in [
        (S::RegionX, 0, i32::MIN as i128, i32::MAX as i128),
        (S::RegionY, 1, i32::MIN as i128, i32::MAX as i128),
        (S::RegionWidth, 2, 1, u32::MAX as i128),
        (S::RegionHeight, 3, 1, u32::MAX as i128),
        (S::PixelX, 0, i32::MIN as i128, i32::MAX as i128),
        (S::PixelY, 1, i32::MIN as i128, i32::MAX as i128),
        (S::PixelSearchId, 3, 0, u64::MAX as i128),
        (S::PixelTolerance, 8, 0, 255),
        (S::ImageTolerance, 11, 0, 255),
        (S::OcrOccurrence, 16, 1, u32::MAX as i128),
    ] {
        let spec = scalar.integer_spec();
        assert_eq!((scalar.index(), spec.min, spec.max, spec.speed), (index, min, max, 0.25));
    }
    for scalar in [S::RegionX, S::RegionY, S::RegionWidth, S::RegionHeight] {
        assert!(scalar.available(None, true, "Rectangle", "First"));
        assert!(scalar.available(None, false, "Rectangle", "Nth"));
        assert!(!scalar.available(None, true, "Desktop", "First"));
        assert!(!scalar.available(Some(ClickTarget::Screen), false, "Rectangle", "Nth"));
    }
    for target in [ClickTarget::Screen, ClickTarget::ActiveWindow, ClickTarget::MatchedWindow,
        ClickTarget::Image, ClickTarget::Pixel]
    {
        assert!(S::PixelX.available(Some(target), false, "", ""));
        assert!(S::PixelY.available(Some(target), false, "", ""));
    }
    assert!(!S::PixelX.available(Some(ClickTarget::Variable), false, "", ""));
    assert!(S::PixelSearchId.available(Some(ClickTarget::Pixel), false, "", ""));
    for target in [ClickTarget::Screen, ClickTarget::ActiveWindow, ClickTarget::MatchedWindow,
        ClickTarget::Variable, ClickTarget::Image]
    {
        assert!(!S::PixelSearchId.available(Some(target), false, "Rectangle", "Nth"));
    }
    assert!(!S::PixelSearchId.available(None, true, "Rectangle", "Nth"));
    assert!(S::PixelTolerance.available(Some(ClickTarget::Variable), false, "", ""));
    assert!(!S::PixelTolerance.available(None, false, "Rectangle", "Nth"));
    assert!(S::ImageTolerance.available(None, true, "Desktop", ""));
    assert!(!S::ImageTolerance.available(None, false, "Rectangle", "Nth"));
    assert!(S::OcrOccurrence.available(None, false, "Desktop", "Nth"));
    assert!(!S::OcrOccurrence.available(None, false, "Desktop", "First"));
    assert!(!S::OcrOccurrence.available(None, true, "Desktop", "Nth"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pixel_search_id_binding_rejects_other_targets_and_replaced_inputs() {
    let fields = [EntityId::from(1), EntityId::from(2), EntityId::from(3), EntityId::from(4)];
    let scalar = VisualScalar::PixelSearchId;
    let issued = *scalar.bound_field(&fields, Some(ClickTarget::Pixel), false, "", "").unwrap();
    assert_eq!(issued, fields[3]);
    assert!(scalar.bound_field(&fields, Some(ClickTarget::Variable), false, "", "").is_none());
    assert!(scalar.bound_field(&fields, Some(ClickTarget::MatchedWindow), false, "", "").is_none());
    let mut replacement = fields;
    replacement[3] = EntityId::from(5);
    let current = scalar.bound_field(&replacement, Some(ClickTarget::Pixel), false, "", "").unwrap();
    assert_ne!(issued, *current);
    assert!(scalar.bound_field(&fields[..3], Some(ClickTarget::Pixel), false, "", "").is_none());
}

fn visual_choices(
    fields: &[Entity<InputState>], index: usize, label: &'static str, options: &'static [&'static str],
    route: &Route, enabled: bool, cx: &mut Context<Pane>,
) -> AnyElement {
    let field = fields[index].entity_id();
    let expected = fields[index].read(cx).value().to_string();
    let mut choices = div().flex().flex_wrap().gap_1();
    for (option, &value) in options.iter().enumerate() {
        let route = route.clone();
        let expected = expected.clone();
        let selected = expected == value;
        choices = choices.child(Button::new(("condition-visual-option", option as u64))
            .label(value).small().disabled(!enabled || selected)
            .on_click(cx.listener(move |pane, _, window, cx| {
                pane.edit_condition(&route, Edit::VisualField {
                    index, field, expected: expected.clone(), value: value.into(),
                }, window, cx);
            })));
    }
    div().id(("condition-visual-choice", index as u64)).flex().flex_col().gap_1()
        .child(Label::new(label).id("condition-visual-choice-label").text_size(px(13.)))
        .child(choices).into_any_element()
}

fn condition_value_input(input: impl IntoElement, width: f32) -> AnyElement {
    div()
        .id("mkmacro-if-value")
        .flex()
        .items_center()
        .gap_2()
        .child(
            Label::new("Value")
                .id("mkmacro-if-value-label")
                .text_size(px(13.)),
        )
        .child(
            div()
                .w(px(width))
                .min_w(px(0.))
                .child(input),
        )
        .into_any_element()
}

fn condition_input(field: &Entity<InputState>, label: &'static str, enabled: bool) -> Input {
    Styled::h(
        Input::new(field)
            .small()
            .text_size(px(13.))
            .aria_label(label)
            .disabled(!enabled),
        px(24.),
    )
}

fn condition_menu(
    id: &'static str,
    label: &'static str,
    current: Setting,
    options: Vec<(&'static str, Setting)>,
    route: &Route,
    epoch: &Rc<std::cell::Cell<u64>>,
    enabled: bool,
    cx: &mut Context<Pane>,
) -> AnyElement {
    let selected = options
        .iter()
        .find_map(|(label, option)| (*option == current).then_some(*label))
        .unwrap_or_default();
    let route = route.clone();
    let epoch = epoch.clone();
    let owner = cx.weak_entity();
    div()
        .id((id, 0_u64))
        .flex()
        .items_center()
        .gap_1()
        .child(
            Button::new(id)
                .small()
                .h(px(28.))
                .min_w(px(104.))
                .px(px(6.))
                .label(format!("{selected}  ▼"))
                .accessibility_label(label)
                .disabled(!enabled)
                .tab_stop(enabled)
                .dropdown_menu(move |mut menu, _, _| {
                    let opening = epoch.get().wrapping_add(1);
                    epoch.set(opening);
                    for (label, setting) in &options {
                        let owner = owner.clone();
                        let route = route.clone();
                        let expected = current.clone();
                        let value = setting.clone();
                        menu = menu.item(
                            PopupMenuItem::new(*label)
                                .checked(value == expected)
                                .on_click(move |_, window, app| {
                                    let _ = owner.update(app, |pane, cx| {
                                        pane.edit_condition(
                                            &route,
                                            Edit::Setting {
                                                opening,
                                                expected: expected.clone(),
                                                value: value.clone(),
                                            },
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        );
                    }
                    menu
                }),
        )
        .child(
            Label::new(label)
                .id("condition-menu-label")
                .text_size(px(13.)),
        )
        .into_any_element()
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_window_condition_picker_resolves_exact_nested_leaf_and_rejects_retired_routes() {
    let owner = utility_mount::MountOwner::default();
    let mount = owner.attach();
    let receipt = Receipt::Manager {
        macro_id: 41,
        origin: Child::Editor { editor: 1, step: Some(51) },
    };
    let draft = EntityId::from(7);
    let route = Route { node: 5, mount: mount.clone(), receipt, draft };
    // Two identical leaves, one beneath NOT. Resolution must never fall
    // back to the first matcher or to a new leaf at the old index.
    let leaf = |id| Node {
        id,
        kind: NodeKind::PreviousImage(PreviousImage::new(None, true)),
    };
    let mut root = Node {
        id: 1,
        kind: NodeKind::All(vec![
            leaf(2),
            Node {
                id: 3,
                kind: NodeKind::Any(vec![Node {
                    id: 4,
                    kind: NodeKind::Not(Box::new(leaf(5))),
                }]),
            },
        ]),
    };
    assert_eq!(route.resolve(&root, &mount, receipt, draft).unwrap().id, 5);
    assert!(route.resolve(&root, &mount, receipt, EntityId::from(8)).is_none());
    let changed = Receipt::Manager {
        macro_id: 42,
        origin: Child::Editor { editor: 1, step: Some(51) },
    };
    assert!(route.resolve(&root, &mount, changed, draft).is_none());
    *root.find_mut(5).unwrap() = leaf(6);
    assert!(route.resolve(&root, &mount, receipt, draft).is_none());
    assert!(root.find(2).is_some());
    *root.find_mut(6).unwrap() = leaf(5);
    let replacement = owner.attach();
    assert!(route.resolve(&root, &mount, receipt, draft).is_none());
    assert!(route.resolve(&root, &replacement, receipt, draft).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_window_condition_defaults_and_legacy_matchers_round_trip() {
    let default = MkWindowMatcher {
        title: Some("Window".into()),
        ..Default::default()
    };
    assert_eq!(
        Kind::Window(WindowPredicate::Exists).default_condition(),
        MkCondition::WindowExists { matcher: default.clone() }
    );
    assert_eq!(
        Kind::Window(WindowPredicate::Active).default_condition(),
        MkCondition::WindowActive { matcher: default }
    );
    let legacy = MkWindowMatcher {
        process: Some("editor.exe".into()),
        title: Some(" Document ".into()),
        title_regex: Some("^Doc".into()),
        class: Some("Editor".into()),
    };
    let (values, empty) = matcher_values(legacy.clone());
    assert_eq!(values, ["editor.exe", " Document ", "^Doc", "Editor"]);
    for predicate in [WindowPredicate::Exists, WindowPredicate::Active] {
        let condition = predicate.condition(compose_matcher(values.clone(), empty));
        assert_eq!(validate_leaf(condition), Ok(predicate.condition(legacy.clone())));
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_window_condition_preserves_empty_criteria_across_sibling_edits() {
    let legacy = MkWindowMatcher {
        process: Some(String::new()),
        title: Some("Document".into()),
        title_regex: Some(String::new()),
        class: None,
    };
    let sibling = MkWindowMatcher {
        process: Some("editor.exe".into()),
        title: Some(String::new()),
        title_regex: None,
        class: Some(String::new()),
    };
    let (first, first_empty) = matcher_values(legacy.clone());
    let (mut second, mut second_empty) = matcher_values(sibling.clone());
    assert_eq!(compose_matcher(first.clone(), first_empty), legacy);
    assert_eq!(compose_matcher(second.clone(), second_empty), sibling);

    second[0] = "updated.exe".into();
    assert_eq!(second_empty.edited(0, true), None);
    let conditions = [
        WindowPredicate::Exists.condition(compose_matcher(first, first_empty)),
        WindowPredicate::Active.condition(compose_matcher(second, second_empty)),
    ];
    assert_eq!(
        conditions.map(validate_leaf),
        [
            Ok(MkCondition::WindowExists { matcher: legacy }),
            Ok(MkCondition::WindowActive {
                matcher: MkWindowMatcher {
                    process: Some("updated.exe".into()),
                    ..sibling
                },
            }),
        ]
    );
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_window_condition_title_edit_supersedes_empty_regex_and_clear_normalizes() {
    let (mut values, mut empty) = matcher_values(MkWindowMatcher {
        process: Some(String::new()),
        title: Some("Document".into()),
        title_regex: Some(String::new()),
        class: Some("Editor".into()),
    });
    values[1] = "New title".into();
    assert_eq!(empty.edited(1, true), Some(2));
    let edited = compose_matcher(values.clone(), empty);
    assert_eq!(edited.title_regex, None);
    assert_eq!(edited.title.as_deref(), Some("New title"));
    assert_eq!(edited.process.as_deref(), Some(""));

    values[1].clear();
    assert_eq!(empty.edited(1, false), None);
    assert_eq!(empty.edited(0, true), None);
    assert_eq!(empty.edited(0, false), None);
    assert_eq!(
        compose_matcher(values, empty),
        MkWindowMatcher {
            class: Some("Editor".into()),
            ..Default::default()
        }
    );
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn nested_visual_matcher_last_nonempty_edit_wins_without_changing_legacy_values() {
    use multi_launcher::mkmacro::{
        MkCoordinateTarget, MkImageRef, MkImageSearchCondition, MkOcrSearchCondition,
        MkOcrSearchSpec, SearchRegion,
    };
    let legacy = MkWindowMatcher {
        process: Some("fixture.exe".into()), title: Some("Old title".into()),
        title_regex: Some("^Old regex$".into()), class: Some("Fixture".into()),
    };
    let conditions = [
        MkCondition::ImageSearch {
            search: MkImageSearchCondition { image: MkImageRef::new("fixture.png").unwrap(),
                region: SearchRegion::Window { matcher: legacy.clone() }, tolerance: 0,
                alpha: Default::default(), return_point: Default::default() }, found: true,
        },
        MkCondition::OcrTextSearch {
            search: MkOcrSearchCondition { search: MkOcrSearchSpec {
                text: "fixture".into(), region: SearchRegion::ClientArea { matcher: legacy.clone() },
                ..Default::default()
            } }, found: false,
        },
        MkCondition::PixelResult {
            target: MkCoordinateTarget::WindowClient { matcher: legacy.clone(), point: Default::default() },
            color: "#123456".into(), tolerance: 0,
        },
    ];
    let matcher_of = |condition| match condition {
        MkCondition::ImageSearch { search: MkImageSearchCondition { region: SearchRegion::Window { matcher }, .. }, .. }
        | MkCondition::OcrTextSearch { search: MkOcrSearchCondition {
            search: MkOcrSearchSpec { region: SearchRegion::ClientArea { matcher }, .. },
        }, .. }
        | MkCondition::PixelResult { target: MkCoordinateTarget::WindowClient { matcher, .. }, .. } => matcher,
        _ => panic!("expected a window matcher"),
    };
    for condition in conditions {
        let found = matches!(&condition, MkCondition::ImageSearch { found: true, .. });
        let draft = visual::Draft::from_condition(condition).unwrap();
        let mut fields = draft.values();
        let pixel = draft.is_pixel();
        let (title, regex) = if pixel { (4, 5) } else { (7, 8) };
        let compose = |fields: &[String]| {
            draft.compose(&fields.iter().map(String::as_str).collect::<Vec<_>>(), found).unwrap()
        };
        assert_eq!(matcher_of(compose(&fields)), legacy);
        for (index, value, expected_title, expected_regex) in [
            (title, "New title", Some("New title"), None),
            (regex, "^New regex$", None, Some("^New regex$")),
            (title, "Final title", Some("Final title"), None),
        ] {
            fields[index] = value.into();
            if !fields[index].is_empty()
                && let Some(peer) = visual_matcher_peer(
                    pixel.then_some(ClickTarget::MatchedWindow),
                    if pixel { "" } else { "Window" }, index,
                )
            {
                fields[peer].clear();
            }
            let matcher = matcher_of(compose(&fields));
            assert_eq!(matcher.title.as_deref(), expected_title);
            assert_eq!(matcher.title_regex.as_deref(), expected_regex);
            assert_eq!(matcher.process, legacy.process);
            assert_eq!(matcher.class, legacy.class);
        }
    }
    assert_eq!(visual_matcher_peer(Some(ClickTarget::Screen), "", 4), None);
    assert_eq!(visual_matcher_peer(None, "Rectangle", 7), None);
    assert_eq!(visual_matcher_peer(None, "Client Area", 8), Some(7));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn window_predicate_title_and_regex_follow_the_last_nonempty_edit() {
    for predicate in [WindowPredicate::Exists, WindowPredicate::Active] {
        let original = MkWindowMatcher {
            process: Some("fixture.exe".into()), title: Some("Original".into()),
            title_regex: Some("^Legacy$".into()), ..Default::default()
        };
        let (mut fields, mut empty) = matcher_values(original.clone());
        assert_eq!(compose_matcher(fields.clone(), empty), original);
        for (index, value, title, regex) in [
            (1, "Title", Some("Title"), None),
            (2, "^Regex$", None, Some("^Regex$")),
            (1, "Last", Some("Last"), None),
        ] {
            fields[index] = value.into();
            if let Some(peer) = empty.edited(index, !fields[index].is_empty()) {
                fields[peer].clear();
            }
            let matcher = compose_matcher(fields.clone(), empty);
            assert_eq!(matcher.title.as_deref(), title);
            assert_eq!(matcher.title_regex.as_deref(), regex);
            assert!(validate_leaf(predicate.condition(matcher)).is_ok());
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn ocr_inventory_is_requested_for_nested_ocr_only() {
    use multi_launcher::mkmacro::{MkOcrSearchCondition, MkOcrSearchSpec};
    let ocr = MkCondition::OcrTextSearch {
        search: MkOcrSearchCondition { search: MkOcrSearchSpec::default() }, found: true,
    };
    let visual = Node { id: 3, kind: NodeKind::Visual {
        draft: visual::Draft::from_condition(ocr).unwrap(), fields: vec![], found: true,
        regions: None,
        title_edit: Rc::new(std::cell::Cell::new(None)),
        revision: Rc::new(std::cell::Cell::new(0)), _observers: vec![],
    } };
    let tree = Tree {
        root: Node { id: 1, kind: NodeKind::All(vec![
            Node { id: 2, kind: NodeKind::Not(Box::new(visual)) },
        ]) },
        next_id: 4, opening: Default::default(),
    };
    assert!(tree.contains_ocr());
    let without_ocr = Tree {
        root: Node { id: 1, kind: NodeKind::PreviousImage(PreviousImage::new(None, true)) },
        next_id: 2, opening: Default::default(),
    };
    assert!(!without_ocr.contains_ocr());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_window_condition_normalizes_empty_fields_and_rejects_invalid_criteria() {
    let matcher = compose_matcher(["", "", "", " Editor "].map(str::to_owned), Default::default());
    assert_eq!(matcher, MkWindowMatcher {
        class: Some(" Editor ".into()),
        ..Default::default()
    });
    for predicate in [WindowPredicate::Exists, WindowPredicate::Active] {
        assert!(validate_leaf(predicate.condition(matcher.clone())).is_ok());
        for invalid in [["", "  ", "", ""], ["editor.exe", "", "[", ""]] {
            let matcher = compose_matcher(invalid.map(str::to_owned), Default::default());
            assert!(validate_leaf(predicate.condition(matcher)).is_err());
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pixel_condition_image_target_requires_a_library_without_discarding_existing_values() {
    assert!(!condition_target_available(ClickTarget::Image, false));
    assert!(condition_target_available(ClickTarget::Image, true));
    for target in ClickTarget::STANDARD {
        if target != ClickTarget::Image {
            assert!(condition_target_available(target, false));
        }
    }
    let draft = visual::Draft::from_condition(MkCondition::PixelResult {
        target: MkCoordinateTarget::Image {
            image: MkImageRef::from_filename("missing.png"),
            offset: MkPoint::default(),
        },
        color: "#000000".into(),
        tolerance: 0,
    }).unwrap();
    assert!(draft.is_pixel());
    assert!(draft.target() == Some(ClickTarget::Image));
    assert_eq!(draft.values()[3], "missing.png");
    assert!(!condition_target_available(ClickTarget::Image, false));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn condition_rows_preserve_group_order_and_remove_owners() {
    fn leaf(id: u64) -> Node {
        Node { id, kind: NodeKind::PreviousImage(PreviousImage::new(None, true)) }
    }
    let root = Node { id: 1, kind: NodeKind::All(vec![
        Node { id: 2, kind: NodeKind::Not(Box::new(Node { id: 3, kind: NodeKind::Any(vec![leaf(4), leaf(5)]) })) },
        Node { id: 6, kind: NodeKind::Any(vec![]) },
    ]) };
    let rows = presentation_rows(&root).into_iter().map(|row| match row {
        PresentationRow::Condition(node, depth) => ("condition", node.id, 0, depth),
        PresentationRow::Add(node, depth) => ("add", node.id, 0, depth),
        PresentationRow::Remove(node, child, depth) => ("remove", node.id, child, depth),
    }).collect::<Vec<_>>();
    assert_eq!(rows, vec![
        ("condition", 1, 0, 0), ("condition", 2, 0, 1), ("condition", 3, 0, 2),
        ("condition", 4, 0, 3), ("remove", 3, 4, 3),
        ("condition", 5, 0, 3), ("remove", 3, 5, 3), ("add", 3, 0, 3),
        ("remove", 1, 2, 1), ("condition", 6, 0, 1), ("add", 6, 0, 2),
        ("remove", 1, 6, 1), ("add", 1, 0, 1),
    ]);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn condition_rows_and_lookup_support_deep_not_chains() {
    let mut root = Node { id: 65, kind: NodeKind::PreviousImage(PreviousImage::new(None, true)) };
    for id in (1..65).rev() {
        root = Node { id, kind: NodeKind::Not(Box::new(root)) };
    }
    let rows = presentation_rows(&root);
    assert_eq!(rows.len(), 65);
    assert!(matches!(rows.last(), Some(PresentationRow::Condition(node, 64)) if node.id == 65));
    assert_eq!(root.find(65).map(|node| node.id), Some(65));
    assert_eq!(root.find_mut(65).map(|node| node.id), Some(65));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_condition_groups_expose_types_and_allow_removing_root_children() {
    for kind in [Kind::All, Kind::Any, Kind::Not] {
        assert!(kind.group_description().is_some());
        assert!(KINDS.iter().any(|(_, option)| *option == kind));
    }
    assert!(Kind::Variable.group_description().is_none());
    let mut root = Node {
        id: 1,
        kind: NodeKind::Any(vec![Node {
            id: 2,
            kind: NodeKind::Not(Box::new(Node {
                id: 3,
                kind: NodeKind::All(vec![]),
            })),
        }]),
    };
    assert!(root.kind() == Some(Kind::Any));
    assert!(!root.remove_child(3));
    assert!(!root.find_mut(2).unwrap().remove_child(3));
    assert!(root.remove_child(2));
    assert!(root.children().is_empty());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_if_condition_preserves_stock_defaults_and_finite_numeric_authoring() {
    assert!(
        matches!(Kind::All.default_condition(), MkCondition::All { conditions } if conditions.is_empty())
    );
    assert!(
        matches!(Kind::Any.default_condition(), MkCondition::Any { conditions } if conditions.is_empty())
    );
    assert!(
        matches!(Kind::Not.default_condition(), MkCondition::Not { condition }
        if matches!(condition.as_ref(), MkCondition::Variable { name, op: MkCompareOp::Eq, value: MkValue::String(value) } if name == "value" && value.is_empty()))
    );
    assert_eq!(parse_number(" -12.25 "), Some(-12.25));
    for text in ["NaN", "-inf", "1e900", ""] {
        assert_eq!(parse_number(text), None);
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_if_nested_removal_targets_the_issued_parent_and_child() {
    fn group(id: u64, children: Vec<Node>) -> Node {
        Node {
            id,
            kind: NodeKind::All(children),
        }
    }
    let mut parent = group(
        1,
        vec![
            group(
                2,
                vec![
                    group(3, vec![]),
                    group(4, vec![group(5, vec![])]),
                    Node {
                        id: 8,
                        kind: NodeKind::PreviousImage(PreviousImage::new(None, true)),
                    },
                ],
            ),
            group(6, vec![]),
        ],
    );
    let issued_parent = parent.find_mut(2).unwrap();
    assert!(!issued_parent.remove_child(5));
    assert!(issued_parent.remove_child(3));
    assert!(!issued_parent.remove_child(3));
    assert_eq!(issued_parent.children()[0].id, 4);
    assert!(issued_parent.remove_child(8));
    assert!(!issued_parent.remove_child(8));
    assert!(parent.find_mut(4).unwrap().remove_child(5));
    assert!(parent.find_mut(5).is_none());
    assert!(!parent.find_mut(2).unwrap().remove_child(6));
    assert!(parent.find_mut(6).is_some());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn mkmacro_if_stale_removal_does_not_follow_a_child_to_another_parent() {
    let mut old = Node {
        id: 2,
        kind: NodeKind::All(vec![Node {
            id: 7,
            kind: NodeKind::All(vec![]),
        }]),
    };
    let mut destination = Node {
        id: 3,
        kind: NodeKind::Any(vec![]),
    };
    let moved = match &mut old.kind {
        NodeKind::All(children) => children.remove(0),
        _ => unreachable!(),
    };
    if let NodeKind::Any(children) = &mut destination.kind {
        children.push(moved);
    }
    assert!(!old.remove_child(7));
    assert_eq!(destination.children()[0].id, 7);
    assert!(destination.remove_child(7));
}
