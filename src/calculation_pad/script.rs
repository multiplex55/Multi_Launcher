//! Bounded, lazy expressions composed with the existing arithmetic evaluators.

use super::*;
use std::cmp::Ordering;
use std::sync::Arc;

pub(crate) const MAX_SEQUENCE_ELEMENTS: usize = 1024;
pub(crate) const MAX_WORK: usize = 50_000;
pub(crate) const MAX_VECTOR_COMPONENT_WORK: usize = 4_194_304;
pub(crate) const MAX_USER_FUNCTION_DEFINITIONS: usize = 64;
pub(crate) const MAX_USER_FUNCTION_PARAMETERS: usize = 16;
pub(crate) const MAX_USER_FUNCTION_CALL_DEPTH: usize = 16;

pub(super) fn validate_source(source: &str) -> Result<usize, DiagnosticKind> {
    let mut stack = Vec::new();
    let mut identifiers = 0usize;
    let mut chars = source.char_indices().peekable();
    while let Some((start, ch)) = chars.next() {
        match ch {
            '"' => {
                let mut escaped = false;
                let mut closed = false;
                for (_, character) in chars.by_ref() {
                    if escaped { escaped = false; }
                    else if character == '\\' { escaped = true; }
                    else if character == '"' { closed = true; break; }
                }
                if !closed { return Err(DiagnosticKind::InvalidExpression); }
            }
            '{' => {
                let mut length = 0;
                loop {
                    match chars.next() {
                        Some((_, '}')) => break,
                        Some((_, '{' | '\n' | '\r')) | None => {
                            return Err(DiagnosticKind::InvalidExpression);
                        }
                        Some((_, c)) => length += c.len_utf8(),
                    }
                }
                if length == 0 {
                    return Err(DiagnosticKind::InvalidExpression);
                }
                if length > MAX_NAME_BYTES {
                    return Err(DiagnosticKind::NameTooLong {
                        max_bytes: MAX_NAME_BYTES,
                    });
                }
                identifiers += 1;
            }
            '(' | '[' => {
                stack.push(ch);
                if stack.len() > MAX_EXPRESSION_NESTING {
                    return Err(DiagnosticKind::NestingTooDeep {
                        max_depth: MAX_EXPRESSION_NESTING,
                    });
                }
            }
            ')' | ']' => {
                if stack.pop() != Some(if ch == ')' { '(' } else { '[' }) {
                    return Err(DiagnosticKind::InvalidExpression);
                }
            }
            '}' | '@' => return Err(DiagnosticKind::InvalidExpression),
            c if is_identifier_start(c) => {
                let mut length = c.len_utf8();
                while let Some((_, next)) = chars.peek().copied() {
                    if !is_identifier_continue(next) {
                        break;
                    }
                    length += next.len_utf8();
                    chars.next();
                }
                if length > MAX_NAME_BYTES {
                    return Err(DiagnosticKind::NameTooLong {
                        max_bytes: MAX_NAME_BYTES,
                    });
                }
                if !source[..start]
                    .chars()
                    .next_back()
                    .is_some_and(is_identifier_continue)
                {
                    identifiers += 1;
                }
            }
            _ => {}
        }
        if identifiers > MAX_DEPENDENCIES_PER_LINE {
            return Err(DiagnosticKind::TooManyIdentifiers {
                max_identifiers: MAX_DEPENDENCIES_PER_LINE,
            });
        }
    }
    if !stack.is_empty() {
        return Err(DiagnosticKind::InvalidExpression);
    }
    Ok(identifiers)
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalculationSequence {
    values: Arc<[f64]>,
    source: String,
}

impl CalculationSequence {
    pub fn values(&self) -> &[f64] {
        &self.values
    }
    pub fn canonical_copy(&self) -> &str {
        &self.source
    }
    pub fn display(&self) -> String {
        if self.values.len() <= 12 {
            format!(
                "{} = [{}]",
                self.source,
                self.values
                    .iter()
                    .filter_map(|v| format_number(*v))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            format!("{} ({} values)", self.source, self.values.len())
        }
    }
}

#[derive(Default)]
pub(crate) struct WorkBudget {
    used: usize,
    vector_used: usize,
    cancellation: Option<Arc<std::sync::atomic::AtomicBool>>,
    aggregate: Option<Arc<AggregateWork>>,
    pub(super) runtime_line: Option<usize>,
    pub(super) runtime_definitions: Option<Arc<HashMap<String, Vec<usize>>>>,
    call_depth: usize,
    pub(super) called_definitions: Vec<usize>,
    collection_failure: bool,
}

pub(crate) struct AggregateWork {
    used: std::sync::atomic::AtomicUsize,
    exhausted: std::sync::atomic::AtomicBool,
    limit: usize,
}
impl AggregateWork {
    pub(crate) fn new(limit: usize) -> Self { Self { used: std::sync::atomic::AtomicUsize::new(0), exhausted: std::sync::atomic::AtomicBool::new(false), limit } }
    pub(crate) fn charge(&self, amount: usize) -> Result<(), DiagnosticKind> {
        use std::sync::atomic::Ordering;
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            let Some(next) = used.checked_add(amount).filter(|next| *next <= self.limit) else {
                self.exhausted.store(true, Ordering::Relaxed);
                return Err(DiagnosticKind::WorkLimit);
            };
            match self.used.compare_exchange_weak(used, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return Ok(()),
                Err(actual) => used = actual,
            }
        }
    }
    pub(crate) fn exhausted(&self) -> bool { self.exhausted.load(std::sync::atomic::Ordering::Relaxed) }
    pub(crate) fn used(&self) -> usize { self.used.load(std::sync::atomic::Ordering::Relaxed) }
}
impl WorkBudget {
    pub(crate) fn used(&self) -> usize { self.used }
    pub(crate) fn vector_used(&self) -> usize { self.vector_used }
    pub(super) fn clear_collection_failure(&mut self) { self.collection_failure = false; }
    pub(super) fn take_collection_failure(&mut self) -> bool { std::mem::take(&mut self.collection_failure) }
    // Vector components are tracked separately from scalar work. Sensitivity's
    // aggregate meter charges one unit for every 32 component operations.
    pub(crate) fn charge_vector(&mut self, amount: usize) -> Result<(), DiagnosticKind> {
        if self.cancellation.as_ref().is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed)) {
            return Err(DiagnosticKind::Canceled);
        }
        let next = self.vector_used.checked_add(amount).ok_or(DiagnosticKind::WorkLimit)?;
        if next > MAX_VECTOR_COMPONENT_WORK { return Err(DiagnosticKind::WorkLimit); }
        if let Some(aggregate) = &self.aggregate {
            let previous_units = self.vector_used.div_ceil(32);
            aggregate.charge(next.div_ceil(32) - previous_units)?;
        }
        self.vector_used = next;
        Ok(())
    }
    pub(crate) fn charge(&mut self, amount: usize) -> Result<(), DiagnosticKind> {
        if self
            .cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
        {
            return Err(DiagnosticKind::Canceled);
        }
        if let Some(aggregate) = &self.aggregate { aggregate.charge(amount)?; }
        self.used = self
            .used
            .checked_add(amount)
            .ok_or(DiagnosticKind::WorkLimit)?;
        if self.used > MAX_WORK {
            return Err(DiagnosticKind::WorkLimit);
        }
        Ok(())
    }

    pub(crate) fn with_cancellation(cancellation: Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self {
            used: 0,
            vector_used: 0,
            cancellation: Some(cancellation),
            aggregate: None,
            runtime_line: None,
            runtime_definitions: None,
            call_depth: 0,
            called_definitions: Vec::new(),
            collection_failure: false,
        }
    }
    pub(crate) fn with_analysis(cancellation: Arc<std::sync::atomic::AtomicBool>, aggregate: Arc<AggregateWork>) -> Self {
        let mut result = Self::with_cancellation(cancellation);
        result.aggregate = Some(aggregate);
        result
    }
}
fn error(message: &str) -> DiagnosticKind {
    DiagnosticKind::Script(message.to_owned())
}

#[derive(Debug)]
pub(super) enum ScriptExpression {
    Boolean {
        name: String,
        target: Option<usize>,
    },
    Legacy {
        line: Box<PreparedLine>,
        slots: Vec<(String, ScriptExpression)>,
        alias: Option<String>,
    },
    If(Box<Self>, Box<Self>, Box<Self>),
    And(Box<Self>, Box<Self>),
    Or(Box<Self>, Box<Self>),
    Not(Box<Self>),
    Compare(Compare, Box<Self>, Box<Self>),
    Call(Function, Vec<Self>),
    Decimal(String),
    CalendarLiteral(String, Vec<String>),
    CalendarCall(String, Vec<Self>, Option<String>),
    ExactInteger(String),
    UserCall(Arc<UserFunction>, Vec<Self>),
    VectorCallback(VectorCallback, Arc<UserFunction>, Vec<Self>),
    InvalidCallback(DiagnosticKind),
}

#[derive(Debug, Clone, Copy)]
pub(super) enum VectorCallback { Map, Filter, CountIf, FindIndices }

pub(crate) fn is_vector_callback(name: &str) -> bool {
    VectorCallback::from_name(name).is_some()
}

impl VectorCallback {
    fn from_name(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("map") { Some(Self::Map) }
        else if name.eq_ignore_ascii_case("filter") { Some(Self::Filter) }
        else if name.eq_ignore_ascii_case("count_if") { Some(Self::CountIf) }
        else if name.eq_ignore_ascii_case("find_indices") { Some(Self::FindIndices) }
        else { None }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Map => "map", Self::Filter => "filter",
            Self::CountIf => "count_if", Self::FindIndices => "find_indices",
        }
    }
}

/// Locate callback identifiers in logical source, respecting local functions
/// that shadow the built-in collection calls.
pub(super) fn callback_ranges(source: &str, functions: &[Arc<UserFunction>]) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut cursor = 0;
    while cursor < source.len() {
        let ch = source[cursor..].chars().next().unwrap();
        if ch == '"' || ch == '{' {
            let close = if ch == '"' { '"' } else { '}' };
            cursor += ch.len_utf8();
            let mut escaped = false;
            while cursor < source.len() {
                let next = source[cursor..].chars().next().unwrap();
                cursor += next.len_utf8();
                if escaped { escaped = false; }
                else if ch == '"' && next == '\\' { escaped = true; }
                else if next == close { break; }
            }
        } else if is_identifier_start(ch) {
            let start = cursor;
            cursor += ch.len_utf8();
            while cursor < source.len() {
                let next = source[cursor..].chars().next().unwrap();
                if !is_identifier_continue(next) { break; }
                cursor += next.len_utf8();
            }
            let name = &source[start..cursor];
            let open = cursor + source[cursor..].len() - source[cursor..].trim_start().len();
            if VectorCallback::from_name(name).is_none()
                || functions.iter().any(|function| function.name == name)
                || !source[open..].starts_with('(')
            { continue; }
            if let Ok(close) = matching(source, open)
                && let Ok(arguments) = split_arguments(&source[open + 1..close])
                && let Some(argument) = arguments.get(1)
            {
                let name = argument.trim();
                let mut chars = name.chars();
                if chars.next().is_some_and(is_identifier_start)
                    && chars.all(is_identifier_continue)
                {
                    let start = name.as_ptr() as usize - source.as_ptr() as usize;
                    ranges.push(start..start + name.len());
                }
            }
        } else {
            cursor += ch.len_utf8();
        }
    }
    ranges
}

#[derive(Debug)]
pub(super) struct UserFunction {
    pub(super) name: String,
    pub(super) line: usize,
    parameters: Vec<String>,
    body: ScriptExpression,
}

pub(super) type UserFunctions = Vec<Arc<UserFunction>>;

pub(super) fn contains_user_call(source: &str, functions: &[Arc<UserFunction>]) -> bool {
    contains_named_call(source, |name| functions.iter().any(|function| function.name == name))
}

fn contains_named_call(source: &str, matches_name: impl Fn(&str) -> bool) -> bool {
    let mut index = 0;
    while index < source.len() {
        let ch = source[index..].chars().next().unwrap();
        if ch == '{' {
            index += source[index..].find('}').map_or(source.len() - index, |end| end + 1);
            continue;
        }
        if ch == '"' {
            index += 1;
            let mut escaped = false;
            while index < source.len() {
                let ch = source[index..].chars().next().unwrap();
                index += ch.len_utf8();
                if escaped { escaped = false; }
                else if ch == '\\' { escaped = true; }
                else if ch == '"' { break; }
            }
            continue;
        }
        if is_identifier_start(ch) {
            let start = index;
            index += ch.len_utf8();
            while index < source.len() {
                let next = source[index..].chars().next().unwrap();
                if !is_identifier_continue(next) { break; }
                index += next.len_utf8();
            }
            if source[index..].trim_start().starts_with('(')
                && matches_name(&source[start..index])
            { return true; }
        } else {
            index += ch.len_utf8();
        }
    }
    false
}

#[derive(Debug)]
pub(super) struct DeclarationParameter {
    pub(super) canonical: String,
    pub(super) range: std::ops::Range<usize>,
}

#[derive(Debug)]
pub(super) struct DeclarationHeader {
    pub(super) name: String,
    pub(super) keyword_range: std::ops::Range<usize>,
    pub(super) name_range: std::ops::Range<usize>,
    pub(super) parameters: Vec<DeclarationParameter>,
    pub(super) body_start: Option<usize>,
}

/// Parse the callable header even while its expression body is incomplete.
pub(super) fn declaration_header(source: &str) -> Option<Result<DeclarationHeader, DiagnosticKind>> {
    let leading = source.len() - source.trim_start().len();
    let trimmed = &source[leading..];
    let rest = trimmed.strip_prefix("fn")?;
    if !rest.starts_with(char::is_whitespace) { return None; }
    let rest = rest.trim_start();
    let name_start = source.len() - rest.len();
    let end = rest.char_indices().find_map(|(index, ch)| (!is_identifier_continue(ch)).then_some(index)).unwrap_or(rest.len());
    let name = &rest[..end];
    if !is_bare_identifier(name) { return None; }
    let after_name = rest[end..].trim_start();
    if !after_name.starts_with('(') { return None; }
    Some((|| {
        let close = matching(after_name, 0)?;
        let parameters = split_arguments(&after_name[1..close])?;
        if parameters.len() > MAX_USER_FUNCTION_PARAMETERS { return Err(error("function exceeds the 16-parameter limit")); }
        let mut result: Vec<DeclarationParameter> = Vec::with_capacity(parameters.len());
        let args_start = source.len() - after_name.len() + 1;
        let mut search_start = args_start;
        for parameter in parameters {
            let parsed = parse_assignment_name(parameter)?;
            if is_row_reference_name(&parsed.canonical)
                || (!parsed.braced && is_reserved_name(&parsed.canonical))
                || result.iter().any(|item| item.canonical == parsed.canonical)
            { return Err(error("function parameters must be unique valid names")); }
            let start = search_start + source[search_start..].find(parameter).ok_or(DiagnosticKind::InvalidExpression)?;
            let end = start + parameter.len();
            search_start = end;
            result.push(DeclarationParameter { canonical: parsed.canonical, range: start..end });
        }
        let after_close = after_name[close + 1..].trim_start();
        let body_start = after_close.strip_prefix('=').map(|body| source.len() - body.len());
        Ok(DeclarationHeader { name: name.to_owned(), keyword_range: leading..leading + 2,
            name_range: name_start..name_start + end, parameters: result, body_start })
    })())
}

/// Recognize only the full callable prefix so existing uses of `fn` remain valid.
pub(super) fn declaration(source: &str) -> Option<Result<(DeclarationHeader, &str), DiagnosticKind>> {
    declaration_header(source).map(|header| header.and_then(|header| {
        let body_start = header.body_start.ok_or_else(|| error("function declaration requires an expression body"))?;
        let body = source[body_start..].trim();
        if body.is_empty() { return Err(error("function declaration requires an expression body")); }
        if find_assignment_delimiter(body).is_some() {
            return Err(error("function body must be an expression without assignments"));
        }
        let limit = expression_size_limit(body, false);
        if body.len() > limit { return Err(DiagnosticKind::ExpressionTooLong { max_bytes: limit }); }
        Ok((header, body))
    }))
}

pub(super) fn build_functions(analysis: &syntax::SourceAnalysis) -> (UserFunctions, Vec<Option<Result<(), DiagnosticKind>>>, usize) {
    let mut functions = Vec::new();
    let mut rows = vec![None; analysis.rows.len()];
    let mut identifiers = 0usize;
    for (line, row) in analysis.rows.iter().enumerate() {
        if row.owner.is_some() { continue; }
        let Some(declaration) = declaration(&row.text) else { continue; };
        let result = declaration.and_then(|(header, body)| {
            let name = header.name;
            let parameters = header.parameters.into_iter().map(|parameter| parameter.canonical).collect::<Vec<_>>();
            if let Some(diagnostic) = &row.diagnostic { return Err(diagnostic.clone()); }
            if row.text.len() != row.text.trim_start().len() {
                return Err(error("function declarations must be top-level"));
            }
            if functions.len() >= MAX_USER_FUNCTION_DEFINITIONS { return Err(error("document exceeds the 64-function limit")); }
            let new_collection_name = ["sort", "sort_desc", "unique", "map", "filter", "count_if", "find_indices",
                "cumsum", "cumprod", "diff", "percent_changes", "rolling_sum", "rolling_average", "rolling_min", "rolling_max",
                "quantile", "percentile", "variance_population", "variance_sample", "stdev_sample",
                "covariance_population", "covariance_sample", "correlation", "regression_slope",
                "regression_intercept", "regression_r2", "predict_linear"]
                .iter()
                .any(|builtin| builtin.eq_ignore_ascii_case(&name));
            if (signature(&name).is_some() && !new_collection_name)
                || functions.iter().any(|function: &Arc<UserFunction>| function.name == name)
            {
                return Err(error("function name collides with an existing function"));
            }
            if new_collection_name && contains_named_call(body, |called| called == name) {
                return Err(error("recursive function calls are not supported"));
            }
            let count = validate_source(body)?;
            if identifiers.saturating_add(count) > MAX_DEPENDENCIES {
                return Err(DiagnosticKind::TooManyIdentifiers { max_identifiers: MAX_DEPENDENCIES });
            }
            identifiers += count;
            let declared: HashSet<_> = parameters.iter().cloned().collect();
            let mut expression = prepare_with_functions(body, &declared, &functions)?;
            expression.validate_parameters(&declared)?;
            expression.resolve(SLOT_BASE, 0, |name| parameters.iter().position(|parameter| parameter == name));
            functions.push(Arc::new(UserFunction { name, line, parameters, body: expression }));
            Ok(())
        });
        rows[line] = Some(result);
    }
    (functions, rows, identifiers)
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Compare {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}
#[derive(Debug, Clone, Copy)]
pub(super) enum Function {
    Collection(super::super::vector::CollectionOperation),
    Statistic(super::super::statistics::VectorStatistic),
    Range,
    Sum,
    Average,
    Median,
    Min,
    Max,
    Stdev,
    Fraction,
    DecimalDivide,
    ToFloat,
    RoundTo,
    FloorTo,
    CeilTo,
    Clamp,
    PercentChange,
    PercentOf,
    Choose,
    Permutations,
    Lerp,
    MapRange,
}

/// Runtime arity and editor presentation share one function catalog.
#[derive(Clone, Copy)]
pub(crate) struct FunctionSignature {
    pub name: &'static str,
    pub help: &'static str,
    arities: &'static [usize],
    insensitive: bool,
}
#[cfg(test)]
impl FunctionSignature {
    pub(crate) fn arities(&self) -> &'static [usize] {
        self.arities
    }

    pub(crate) fn documented_example_arities(&self, source: &str) -> Vec<usize> {
        let token = format!("{}(", self.name);
        syntax::SourceAnalysis::new(source).rows.iter().flat_map(|row| {
            row.text.match_indices(&token).filter_map(|(start, _)| {
                if row.text[..start].chars().next_back().is_some_and(is_identifier_continue) {
                    return None;
                }
                let open = start + token.len() - 1;
                let close = matching(&row.text, open).ok()?;
                split_arguments(&row.text[open + 1..close]).ok().map(|args| args.len())
            }).collect::<Vec<_>>()
        }).collect()
    }
}
pub(crate) const FUNCTIONS: &[FunctionSignature] = &[
    FunctionSignature { name: "append", help: "append(vector, value)", arities: &[2], insensitive: true },
    FunctionSignature { name: "concat", help: "concat(left, right)", arities: &[2], insensitive: true },
    FunctionSignature { name: "insert", help: "insert(vector, index, value)", arities: &[3], insensitive: true },
    FunctionSignature { name: "set_at", help: "set_at(vector, index, value)", arities: &[3], insensitive: true },
    FunctionSignature { name: "remove_at", help: "remove_at(vector, index)", arities: &[2], insensitive: true },
    FunctionSignature { name: "pop", help: "pop(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "get", help: "get(vector, index)", arities: &[2], insensitive: true },
    FunctionSignature { name: "first", help: "first(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "last", help: "last(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "len", help: "len(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "slice", help: "slice(vector, start, end)", arities: &[3], insensitive: true },
    FunctionSignature { name: "reverse", help: "reverse(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "sort", help: "sort(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "sort_desc", help: "sort_desc(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "unique", help: "unique(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "cumsum", help: "cumsum(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "cumprod", help: "cumprod(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "diff", help: "diff(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "percent_changes", help: "percent_changes(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "rolling_sum", help: "rolling_sum(vector, window)", arities: &[2], insensitive: true },
    FunctionSignature { name: "rolling_average", help: "rolling_average(vector, window)", arities: &[2], insensitive: true },
    FunctionSignature { name: "rolling_min", help: "rolling_min(vector, window)", arities: &[2], insensitive: true },
    FunctionSignature { name: "rolling_max", help: "rolling_max(vector, window)", arities: &[2], insensitive: true },
    FunctionSignature { name: "quantile", help: "quantile(vector, q)", arities: &[2], insensitive: true },
    FunctionSignature { name: "percentile", help: "percentile(vector, p)", arities: &[2], insensitive: true },
    FunctionSignature { name: "variance_population", help: "variance_population(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "variance_sample", help: "variance_sample(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "stdev_sample", help: "stdev_sample(vector)", arities: &[1], insensitive: true },
    FunctionSignature { name: "covariance_population", help: "covariance_population(x, y)", arities: &[2], insensitive: true },
    FunctionSignature { name: "covariance_sample", help: "covariance_sample(x, y)", arities: &[2], insensitive: true },
    FunctionSignature { name: "correlation", help: "correlation(x, y)", arities: &[2], insensitive: true },
    FunctionSignature { name: "regression_slope", help: "regression_slope(x, y)", arities: &[2], insensitive: true },
    FunctionSignature { name: "regression_intercept", help: "regression_intercept(x, y)", arities: &[2], insensitive: true },
    FunctionSignature { name: "regression_r2", help: "regression_r2(x, y)", arities: &[2], insensitive: true },
    FunctionSignature { name: "predict_linear", help: "predict_linear(x, y, x_new)", arities: &[3], insensitive: true },
    FunctionSignature { name: "map", help: "map(vector, function, extra_args...)", arities: &[2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17], insensitive: true },
    FunctionSignature { name: "filter", help: "filter(vector, function, extra_args...)", arities: &[2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17], insensitive: true },
    FunctionSignature { name: "count_if", help: "count_if(vector, function, extra_args...)", arities: &[2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17], insensitive: true },
    FunctionSignature { name: "find_indices", help: "find_indices(vector, function, extra_args...)", arities: &[2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17], insensitive: true },
    FunctionSignature { name: "date", help: "date(\"YYYY-MM-DD\")", arities: &[1], insensitive: true },
    FunctionSignature { name: "time", help: "time(\"HH:MM[:SS]\")", arities: &[1], insensitive: true },
    FunctionSignature { name: "datetime", help: "datetime(\"RFC3339 timestamp\")", arities: &[1], insensitive: true },
    FunctionSignature { name: "zoned_datetime", help: "zoned_datetime(\"local\", \"zone\"[, \"earlier\" or \"later\"])", arities: &[2, 3], insensitive: true },
    FunctionSignature { name: "add_days", help: "add_days(value, days[, fold])", arities: &[2, 3], insensitive: true },
    FunctionSignature { name: "add_months", help: "add_months(value, months[, fold])", arities: &[2, 3], insensitive: true },
    FunctionSignature { name: "add_years", help: "add_years(value, years[, fold])", arities: &[2, 3], insensitive: true },
    FunctionSignature { name: "days_between", help: "days_between(start, end)", arities: &[2], insensitive: true },
    FunctionSignature { name: "weekday", help: "weekday(date)", arities: &[1], insensitive: true },
    FunctionSignature { name: "elapsed_between", help: "elapsed_between(start, end)", arities: &[2], insensitive: true },
    FunctionSignature { name: "add_duration", help: "add_duration(time, duration)", arities: &[2], insensitive: true },
    FunctionSignature { name: "round_to", help: "round_to(value, step)", arities: &[2], insensitive: true },
    FunctionSignature { name: "floor_to", help: "floor_to(value, step)", arities: &[2], insensitive: true },
    FunctionSignature { name: "ceil_to", help: "ceil_to(value, step)", arities: &[2], insensitive: true },
    FunctionSignature { name: "clamp", help: "clamp(value, min, max)", arities: &[3], insensitive: true },
    FunctionSignature { name: "percent_change", help: "percent_change(new, old)", arities: &[2], insensitive: true },
    FunctionSignature { name: "percent_of", help: "percent_of(part, total)", arities: &[2], insensitive: true },
    FunctionSignature { name: "choose", help: "choose(n, k)", arities: &[2], insensitive: true },
    FunctionSignature { name: "permutations", help: "permutations(n, k)", arities: &[2], insensitive: true },
    FunctionSignature { name: "lerp", help: "lerp(start, end, t)", arities: &[3], insensitive: true },
    FunctionSignature { name: "map_range", help: "map_range(value, a, b, c, d)", arities: &[5], insensitive: true },
    FunctionSignature { name: "decimal", help: "decimal(\"value\")", arities: &[1], insensitive: true },
    FunctionSignature { name: "fraction", help: "fraction(numerator, denominator)", arities: &[2], insensitive: true },
    FunctionSignature { name: "decimal_div", help: "decimal_div(numerator, denominator, places)", arities: &[3], insensitive: true },
    FunctionSignature { name: "to_float", help: "to_float(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "if", help: "if(condition, when_true, when_false)", arities: &[3], insensitive: true },
    FunctionSignature { name: "range", help: "range(stop)  ·  range(start, stop[, step])", arities: &[1, 2, 3], insensitive: true },
    FunctionSignature { name: "sum", help: "sum(values)", arities: &[1], insensitive: true },
    FunctionSignature { name: "average", help: "average(values)", arities: &[1], insensitive: true },
    FunctionSignature { name: "median", help: "median(values)", arities: &[1], insensitive: true },
    FunctionSignature { name: "stdev", help: "stdev(values)", arities: &[1], insensitive: true },
    FunctionSignature { name: "min", help: "min(values)  ·  min(left, right)", arities: &[1, 2], insensitive: true },
    FunctionSignature { name: "max", help: "max(values)  ·  max(left, right)", arities: &[1, 2], insensitive: true },
    FunctionSignature { name: "atan2", help: "atan2(y, x)", arities: &[2], insensitive: true },
    FunctionSignature { name: "mod", help: "mod(left, right)", arities: &[2], insensitive: true },
    FunctionSignature { name: "dot", help: "dot(left, right)", arities: &[2], insensitive: true },
    FunctionSignature { name: "cross", help: "cross(left, right)", arities: &[2], insensitive: true },
    FunctionSignature { name: "rotl", help: "rotl(value, count)", arities: &[2], insensitive: false },
    FunctionSignature { name: "rotr", help: "rotr(value, count)", arities: &[2], insensitive: false },
    FunctionSignature { name: "mask", help: "mask(value, start, count)", arities: &[3], insensitive: false },
    FunctionSignature { name: "extract", help: "extract(value, start, count)", arities: &[3], insensitive: false },
    FunctionSignature { name: "abs", help: "abs(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "signum", help: "signum(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "sin", help: "sin(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "cos", help: "cos(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "tan", help: "tan(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "asin", help: "asin(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "acos", help: "acos(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "atan", help: "atan(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "sinh", help: "sinh(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "cosh", help: "cosh(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "tanh", help: "tanh(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "asinh", help: "asinh(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "acosh", help: "acosh(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "atanh", help: "atanh(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "floor", help: "floor(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "round", help: "round(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "ceil", help: "ceil(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "trunc", help: "trunc(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "fract", help: "fract(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "exp", help: "exp(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "sqrt", help: "sqrt(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "cbrt", help: "cbrt(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "ln", help: "ln(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "log2", help: "log2(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "log10", help: "log10(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "log", help: "log(value)", arities: &[1], insensitive: true },
    FunctionSignature { name: "not", help: "not(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "popcount", help: "popcount(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "int", help: "int(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "i8", help: "i8(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "i16", help: "i16(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "i32", help: "i32(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "i64", help: "i64(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "i128", help: "i128(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "u8", help: "u8(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "u16", help: "u16(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "u32", help: "u32(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "u64", help: "u64(value)", arities: &[1], insensitive: false },
    FunctionSignature { name: "u128", help: "u128(value)", arities: &[1], insensitive: false },
];
pub(crate) fn function_signature_help(name: &str) -> Option<&'static str> {
    lookup_function(name).map(|function| function.help)
}
fn lookup_function(name: &str) -> Option<&'static FunctionSignature> {
    FUNCTIONS.iter().find(|function| function.name == name
        || (function.insensitive && function.name.eq_ignore_ascii_case(name)))
}
pub(super) fn signature(name: &str) -> Option<&'static [usize]> {
    lookup_function(name).map(|function| function.arities)
}

#[cfg(test)]
mod signature_catalog_tests {
    use super::*;
    #[test]
    fn structural_arity_uses_runtime_case_policy() {
        assert_eq!(signature("FLOOR"), Some(&[1][..]));
        assert_eq!(signature("DOT"), Some(&[2][..]));
        assert_eq!(signature("EXTRACT"), None);
        assert_eq!(signature("extract"), Some(&[3][..]));
    }
}

fn special(name: &str, arity: usize) -> Option<Function> {
    if let Some(operation) = super::super::vector::CollectionOperation::from_name(name) {
        return Some(Function::Collection(operation));
    }
    if let Some(statistic) = super::super::statistics::VectorStatistic::from_name(name) {
        return Some(Function::Statistic(statistic));
    }
    match name.to_ascii_lowercase().as_str() {
        "round_to" => Some(Function::RoundTo),
        "floor_to" => Some(Function::FloorTo),
        "ceil_to" => Some(Function::CeilTo),
        "clamp" => Some(Function::Clamp),
        "percent_change" => Some(Function::PercentChange),
        "percent_of" => Some(Function::PercentOf),
        "choose" => Some(Function::Choose),
        "permutations" => Some(Function::Permutations),
        "lerp" => Some(Function::Lerp),
        "map_range" => Some(Function::MapRange),
        "fraction" => Some(Function::Fraction),
        "decimal_div" => Some(Function::DecimalDivide),
        "to_float" => Some(Function::ToFloat),
        "range" => Some(Function::Range),
        "sum" => Some(Function::Sum),
        "average" => Some(Function::Average),
        "median" => Some(Function::Median),
        "stdev" => Some(Function::Stdev),
        "min" if arity == 1 => Some(Function::Min),
        "max" if arity == 1 => Some(Function::Max),
        _ => None,
    }
}

fn infix_word(source: &str, start: usize, name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "mod" | "and" | "or" | "xor"
    ) && source[..start]
        .trim_end()
        .chars()
        .next_back()
        .is_some_and(|ch| is_identifier_continue(ch) || matches!(ch, ')' | ']' | '}'))
}

pub(super) fn uses_script_syntax(source: &str) -> bool {
    let mut iter = source.char_indices().peekable();
    while let Some((start, ch)) = iter.next() {
        if ch == '{' {
            for (_, c) in iter.by_ref() {
                if c == '}' {
                    break;
                }
            }
            continue;
        }
        if matches!(ch, '<' | '>' | '=' | '!') {
            let before = source[..start].chars().next_back();
            let after = source[start + ch.len_utf8()..].chars().next();
            if !matches!(
                (ch, before, after),
                ('<', _, Some('<'))
                    | ('>', _, Some('>'))
                    | ('<', Some('<'), _)
                    | ('>', Some('>'), _)
            ) {
                return true;
            }
        }
        if matches!(ch, '&' | '|') && source[start + 1..].starts_with(ch) {
            return true;
        }
        if !is_identifier_start(ch) {
            continue;
        }
        if source[..start]
            .chars()
            .next_back()
            .is_some_and(is_identifier_continue)
        {
            continue;
        }
        let mut end = start + ch.len_utf8();
        while let Some((_, next)) = iter.peek().copied() {
            if !is_identifier_continue(next) {
                break;
            }
            end += next.len_utf8();
            iter.next();
        }
        let name = &source[start..end];
        if matches!(name, "true" | "false") {
            return true;
        }
        if source[end..].trim_start().starts_with('(')
            && (super::super::vector::CollectionOperation::from_name(name).is_some() || super::super::statistics::VectorStatistic::from_name(name).is_some() || VectorCallback::from_name(name).is_some() || matches!(
                name.to_ascii_lowercase().as_str(),
                "if" | "range" | "sum" | "average" | "median" | "stdev" | "decimal" | "fraction" | "decimal_div" | "to_float" |
                "round_to" | "floor_to" | "ceil_to" | "clamp" | "percent_change" | "percent_of" | "choose" | "permutations" | "lerp" | "map_range"
                | "date" | "time" | "datetime" | "zoned_datetime" | "add_days" | "add_months" | "add_years" | "days_between" | "weekday" | "elapsed_between" | "add_duration"
            ))
        {
            return true;
        }
        // Unary collection min/max must be routed through script parsing.
        if matches!(name.to_ascii_lowercase().as_str(), "min" | "max")
            && source[end..].trim_start().starts_with('(')
        {
            let open = end + source[end..].len() - source[end..].trim_start().len();
            if let Ok(close) = matching(source, open)
                && split_arguments(&source[open + 1..close]).is_ok_and(|args| args.len() == 1)
            {
                return true;
            }
        }
    }
    false
}

pub(super) fn prepare(
    source: &str,
    declared: &HashSet<String>,
) -> Result<ScriptExpression, DiagnosticKind> {
    prepare_with_functions(source, declared, &[])
}

pub(super) fn prepare_with_functions(
    source: &str,
    declared: &HashSet<String>,
    functions: &[Arc<UserFunction>],
) -> Result<ScriptExpression, DiagnosticKind> {
    parse(source.trim(), declared, functions, 0)
}

pub(super) fn matching(source: &str, open: usize) -> Result<usize, DiagnosticKind> {
    let mut stack = Vec::new();
    let mut braces = false;
    let mut quoted = false;
    let mut escaped = false;
    for (offset, ch) in source[open..].char_indices() {
        if quoted {
            if escaped { escaped = false; }
            else if ch == '\\' { escaped = true; }
            else if ch == '"' { quoted = false; }
            continue;
        }
        if braces {
            if ch == '}' {
                braces = false;
            }
            continue;
        }
        if ch == '{' {
            braces = true;
            continue;
        }
        if ch == '"' { quoted = true; continue; }
        match ch {
            '(' | '[' => stack.push(ch),
            ')' | ']' => {
                let expected = if ch == ')' { '(' } else { '[' };
                if stack.pop() != Some(expected) {
                    return Err(DiagnosticKind::InvalidExpression);
                }
                if stack.is_empty() {
                    return Ok(open + offset);
                }
            }
            _ => {}
        }
    }
    Err(DiagnosticKind::InvalidExpression)
}

pub(super) fn split_arguments(source: &str) -> Result<Vec<&str>, DiagnosticKind> {
    if source.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut output = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < source.len() {
        let ch = source[index..]
            .chars()
            .next()
            .ok_or(DiagnosticKind::InvalidExpression)?;
        if ch == '"' {
            let mut escaped = false;
            let mut end = None;
            for (offset, character) in source[index + 1..].char_indices() {
                if escaped { escaped = false; }
                else if character == '\\' { escaped = true; }
                else if character == '"' { end = Some(index + offset + 2); break; }
            }
            index = end.ok_or(DiagnosticKind::InvalidExpression)?;
            continue;
        }
        if matches!(ch, '(' | '[') {
            index = matching(source, index)? + 1;
            continue;
        }
        if ch == '{' {
            index += source[index..]
                .find('}')
                .ok_or(DiagnosticKind::InvalidExpression)?
                + 1;
            continue;
        }
        if matches!(ch, ')' | ']' | '}') {
            return Err(DiagnosticKind::InvalidExpression);
        }
        if ch == ',' {
            output.push(source[start..index].trim());
            start = index + 1;
        }
        index += ch.len_utf8();
    }
    output.push(source[start..].trim());
    if output.iter().any(|arg| arg.is_empty()) {
        return Err(DiagnosticKind::InvalidExpression);
    }
    Ok(output)
}

fn top_operator(
    source: &str,
    operators: &[&str],
) -> Result<Option<(usize, usize)>, DiagnosticKind> {
    let mut index = 0;
    let mut found = None;
    while index < source.len() {
        let ch = source[index..]
            .chars()
            .next()
            .ok_or(DiagnosticKind::InvalidExpression)?;
        if matches!(ch, '(' | '[') {
            index = matching(source, index)? + 1;
            continue;
        }
        if ch == '{' {
            index += source[index..]
                .find('}')
                .ok_or(DiagnosticKind::InvalidExpression)?
                + 1;
            continue;
        }
        if matches!(ch, ')' | ']' | '}') {
            return Err(DiagnosticKind::InvalidExpression);
        }
        if source[index..].starts_with("<<") || source[index..].starts_with(">>") {
            index += 2;
            continue;
        }
        if let Some((op_index, op)) = operators
            .iter()
            .enumerate()
            .find(|(_, op)| source[index..].starts_with(**op))
        {
            found = Some((index, op_index));
            index += op.len();
            continue;
        }
        index += ch.len_utf8();
    }
    Ok(found)
}

fn parse(
    source: &str,
    declared: &HashSet<String>,
    functions: &[Arc<UserFunction>],
    depth: usize,
) -> Result<ScriptExpression, DiagnosticKind> {
    if depth > MAX_EXPRESSION_NESTING {
        return Err(DiagnosticKind::NestingTooDeep {
            max_depth: MAX_EXPRESSION_NESTING,
        });
    }
    let source = source.trim();
    if source.is_empty() {
        return Err(DiagnosticKind::InvalidExpression);
    }
    if source.starts_with('(') && matching(source, 0)? == source.len() - 1 {
        return parse(&source[1..source.len() - 1], declared, functions, depth + 1);
    }
    for operators in [
        &["||"][..],
        &["&&"][..],
        &["==", "!=", "<=", ">=", "<", ">"][..],
    ] {
        if let Some((at, which)) = top_operator(source, operators)? {
            let left = Box::new(parse(&source[..at], declared, functions, depth + 1)?);
            let right = Box::new(parse(
                &source[at + operators[which].len()..],
                declared,
                functions,
                depth + 1,
            )?);
            return Ok(match operators[which] {
                "||" => ScriptExpression::Or(left, right),
                "&&" => ScriptExpression::And(left, right),
                "==" => ScriptExpression::Compare(Compare::Equal, left, right),
                "!=" => ScriptExpression::Compare(Compare::NotEqual, left, right),
                "<" => ScriptExpression::Compare(Compare::Less, left, right),
                "<=" => ScriptExpression::Compare(Compare::LessEqual, left, right),
                ">" => ScriptExpression::Compare(Compare::Greater, left, right),
                ">=" => ScriptExpression::Compare(Compare::GreaterEqual, left, right),
                _ => unreachable!(),
            });
        }
    }
    if let Some(rest) = source.strip_prefix('!') {
        return Ok(ScriptExpression::Not(Box::new(parse(
            rest,
            declared,
            functions,
            depth + 1,
        )?)));
    }
    if matches!(source, "true" | "false") {
        return Ok(ScriptExpression::Boolean {
            name: source.to_owned(),
            target: None,
        });
    }
    let mut template = String::with_capacity(source.len());
    let mut slots = Vec::new();
    let mut index = 0;
    while index < source.len() {
        let ch = source[index..]
            .chars()
            .next()
            .ok_or(DiagnosticKind::InvalidExpression)?;
        if ch == '{' {
            let end = index
                + source[index..]
                    .find('}')
                    .ok_or(DiagnosticKind::InvalidExpression)?
                + 1;
            template.push_str(&source[index..end]);
            index = end;
            continue;
        }
        if ch == '(' {
            let close = matching(source, index)?;
            let inner = &source[index + 1..close];
            if uses_script_syntax(inner) || contains_user_call(inner, functions) {
                let node = parse(inner, declared, functions, depth + 1)?;
                add_slot(&mut template, &mut slots, node, source, declared);
            } else {
                template.push_str(&source[index..=close]);
            }
            index = close + 1;
            continue;
        }
        if is_identifier_start(ch)
            && (index == 0
                || !source[..index]
                    .chars()
                    .next_back()
                    .is_some_and(is_identifier_continue))
        {
            let mut end = index + ch.len_utf8();
            while end < source.len() {
                let next = source[end..].chars().next().unwrap();
                if !is_identifier_continue(next) {
                    break;
                }
                end += next.len_utf8();
            }
            let name = &source[index..end];
            if matches!(name, "true" | "false") {
                add_slot(
                    &mut template,
                    &mut slots,
                    ScriptExpression::Boolean {
                        name: name.to_owned(),
                        target: None,
                    },
                    source,
                    declared,
                );
                index = end;
                continue;
            }
            let open = end + source[end..].len() - source[end..].trim_start().len();
            if infix_word(source, index, name) {
                template.push_str(name);
                index = end;
                continue;
            }
            if source[open..].starts_with('(') {
                let close = matching(source, open)?;
                let args = split_arguments(&source[open + 1..close])?;
                if let Some(function) = functions.iter().find(|function| function.name == name) {
                    if function.parameters.len() != args.len() {
                        return Err(error("incorrect number of function arguments"));
                    }
                    let children = args.into_iter().map(|arg| parse(arg, declared, functions, depth + 1)).collect::<Result<Vec<_>, _>>()?;
                    let node = ScriptExpression::UserCall(Arc::clone(function), children);
                    if index == 0 && close + 1 == source.len() { return Ok(node); }
                    add_slot(&mut template, &mut slots, node, source, declared);
                    index = close + 1;
                    continue;
                }
                if let Some(operation) = VectorCallback::from_name(name) {
                    let callback = (|| {
                        if !(2..=17).contains(&args.len()) {
                            return Err(error("callback operation requires a vector and formula name"));
                        }
                        let callback = args[1].trim();
                        let mut characters = callback.chars();
                        if !characters.next().is_some_and(is_identifier_start)
                            || !characters.all(is_identifier_continue)
                        {
                            return Err(error("callback must be a bare formula function name"));
                        }
                        let function = functions.iter().find(|function| function.name == callback)
                            .ok_or_else(|| error("callback must name a previously declared formula function"))?;
                        if function.parameters.len() != args.len() - 1 {
                            return Err(error("incorrect number of callback arguments"));
                        }
                        Ok(function)
                    })();
                    let node = match callback {
                        Ok(function) => {
                            let mut children = Vec::with_capacity(args.len() - 1);
                            children.push(parse(args[0], declared, functions, depth + 1)?);
                            for argument in &args[2..] {
                                children.push(parse(argument, declared, functions, depth + 1)?);
                            }
                            ScriptExpression::VectorCallback(operation, Arc::clone(function), children)
                        }
                        Err(kind) => ScriptExpression::InvalidCallback(kind),
                    };
                    if index == 0 && close + 1 == source.len() { return Ok(node); }
                    add_slot(&mut template, &mut slots, node, source, declared);
                    index = close + 1;
                    continue;
                }
                let allowed = signature(name).ok_or(DiagnosticKind::InvalidExpression)?;
                if !allowed.contains(&args.len()) {
                    return Err(DiagnosticKind::InvalidExpression);
                }
                let is_if = name.eq_ignore_ascii_case("if");
                let lower = name.to_ascii_lowercase();
                let constructor = matches!(lower.as_str(), "date" | "time" | "datetime" | "zoned_datetime");
                let calendar_call = matches!(lower.as_str(), "add_days" | "add_months" | "add_years" | "days_between" | "weekday" | "elapsed_between" | "add_duration");
                if constructor || calendar_call {
                    let literal = |arg: &str| -> Result<String, DiagnosticKind> {
                        let value = arg.trim().strip_prefix('"').and_then(|s| s.strip_suffix('"')).ok_or_else(|| error("calendar literal must be quoted"))?;
                        if value.len() > 128 || value.contains(['"', '\\']) { return Err(error("invalid calendar literal")); }
                        Ok(value.to_owned())
                    };
                    let node = if constructor {
                        ScriptExpression::CalendarLiteral(lower, args.iter().map(|arg| literal(arg)).collect::<Result<Vec<_>, _>>()?)
                    } else {
                        let has_fold = matches!(lower.as_str(), "add_days" | "add_months" | "add_years") && args.len() == 3;
                        let fold = if has_fold { Some(literal(args[2])?) } else { None };
                        let count = args.len() - usize::from(has_fold);
                        let children = args[..count].iter().map(|arg| parse(arg, declared, functions, depth + 1)).collect::<Result<Vec<_>, _>>()?;
                        ScriptExpression::CalendarCall(lower, children, fold)
                    };
                    if index == 0 && close + 1 == source.len() { return Ok(node); }
                    add_slot(&mut template, &mut slots, node, source, declared);
                    index = close + 1;
                    continue;
                }
                if name.eq_ignore_ascii_case("decimal") {
                    let literal = args[0].trim();
                    let Some(literal) = literal.strip_prefix('"').and_then(|value| value.strip_suffix('"')) else {
                        return Err(error("decimal requires a quoted decimal literal"));
                    };
                    let node = ScriptExpression::Decimal(literal.to_owned());
                    if index == 0 && close + 1 == source.len() { return Ok(node); }
                    add_slot(&mut template, &mut slots, node, source, declared);
                    index = close + 1;
                    continue;
                }
                if is_if || special(name, args.len()).is_some() {
                    let children = args
                        .into_iter()
                        .map(|arg| {
                            let digits = arg.trim().trim_start_matches(['+', '-']);
                            if name.eq_ignore_ascii_case("fraction") && !digits.is_empty()
                                && digits.bytes().all(|byte| byte.is_ascii_digit())
                            {
                                Ok(ScriptExpression::ExactInteger(arg.trim().to_owned()))
                            } else {
                                parse(arg, declared, functions, depth + 1)
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let node = if is_if {
                        let [first, second, third]: [ScriptExpression; 3] = children
                            .try_into()
                            .map_err(|_| DiagnosticKind::InvalidExpression)?;
                        ScriptExpression::If(Box::new(first), Box::new(second), Box::new(third))
                    } else {
                        let function = special(name, children.len())
                            .ok_or(DiagnosticKind::InvalidExpression)?;
                        ScriptExpression::Call(function, children)
                    };
                    if index == 0 && close + 1 == source.len() {
                        return Ok(node);
                    }
                    add_slot(&mut template, &mut slots, node, source, declared);
                    index = close + 1;
                    continue;
                }
                template.push_str(&source[index..=open]);
                let mut rendered = Vec::new();
                for arg in args {
                    if uses_script_syntax(arg) || contains_user_call(arg, functions) {
                        let mut slot = String::new();
                        add_slot(
                            &mut slot,
                            &mut slots,
                            parse(arg, declared, functions, depth + 1)?,
                            source,
                            declared,
                        );
                        rendered.push(slot);
                    } else {
                        validate_calls(arg)?;
                        rendered.push(arg.to_owned());
                    }
                }
                template.push_str(&rendered.join(", "));
                template.push(')');
                index = close + 1;
                continue;
            }
            template.push_str(name);
            index = end;
            continue;
        }
        template.push(ch);
        index += ch.len_utf8();
    }
    validate_calls(&template)?;
    let mut all_declared = declared.clone();
    all_declared.extend(slots.iter().map(|(name, _)| name.clone()));
    let mut count = 0;
    let line = prepare_line_internal(
        0..template.len(),
        &template,
        &mut count,
        &all_declared,
        true,
        functions,
    );
    if let Some(diagnostic) = &line.diagnostic {
        if !matches!(
            diagnostic.kind,
            DiagnosticKind::InvalidScientificLiteral
                | DiagnosticKind::ScientificLiteralOutOfRange
                | DiagnosticKind::PrefixedIntegerOverflow { .. }
                | DiagnosticKind::PrefixedIntegerTooLarge { .. }
                | DiagnosticKind::ScalarIntegerTooLarge { .. }
        ) {
            return Err(diagnostic.kind.clone());
        }
        if programmer::parse(&template).expression.is_none() {
            return Err(DiagnosticKind::InvalidExpression);
        }
    }
    let alias = parse_simple_reference(source).map(|reference| reference.name);
    Ok(ScriptExpression::Legacy {
        line: Box::new(line),
        slots,
        alias,
    })
}

pub(super) fn add_slot(
    template: &mut String,
    slots: &mut Vec<(String, ScriptExpression)>,
    node: ScriptExpression,
    source: &str,
    declared: &HashSet<String>,
) {
    let mut number = slots.len();
    let name = loop {
        let name = format!("__pad_script_slot_{number}");
        if !source.contains(&name)
            && !declared.contains(&name)
            && !slots.iter().any(|(existing, _)| existing == &name)
        {
            break name;
        }
        number += 1;
    };
    template.push_str(&name);
    slots.push((name, node));
}

fn validate_calls(source: &str) -> Result<(), DiagnosticKind> {
    let mut index = 0;
    while index < source.len() {
        let ch = source[index..]
            .chars()
            .next()
            .ok_or(DiagnosticKind::InvalidExpression)?;
        if ch == '{' {
            index += source[index..]
                .find('}')
                .ok_or(DiagnosticKind::InvalidExpression)?
                + 1;
            continue;
        }
        if is_identifier_start(ch)
            && (index == 0
                || !source[..index]
                    .chars()
                    .next_back()
                    .is_some_and(is_identifier_continue))
        {
            let mut end = index + ch.len_utf8();
            while end < source.len() {
                let next = source[end..].chars().next().unwrap();
                if !is_identifier_continue(next) {
                    break;
                }
                end += next.len_utf8();
            }
            let open = end + source[end..].len() - source[end..].trim_start().len();
            if infix_word(source, index, &source[index..end]) {
                index = end;
                continue;
            }
            if source[open..].starts_with('(') {
                let close = matching(source, open)?;
                let args = split_arguments(&source[open + 1..close])?;
                if !signature(&source[index..end])
                    .is_some_and(|arities| arities.contains(&args.len()))
                {
                    return Err(DiagnosticKind::InvalidExpression);
                }
                for arg in args {
                    validate_calls(arg)?;
                }
                index = close + 1;
                continue;
            }
            index = end;
            continue;
        }
        index += ch.len_utf8();
    }
    Ok(())
}

impl ScriptExpression {
    fn validate_parameters(&self, parameters: &HashSet<String>) -> Result<(), DiagnosticKind> {
        match self {
            Self::InvalidCallback(kind) => Err(kind.clone()),
            Self::Decimal(_) | Self::ExactInteger(_) | Self::Boolean { .. } | Self::CalendarLiteral(_, _) => Ok(()),
            Self::Legacy { line, slots, .. } => {
                for reference in &line.references {
                    if slots.iter().any(|(name, _)| *name == reference.name) { continue; }
                    if !matches!(reference.kind, ReferenceKind::Named) || !parameters.contains(&reference.name) {
                        return Err(error("function bodies may only reference parameters and constants"));
                    }
                }
                for (_, child) in slots { child.validate_parameters(parameters)?; }
                Ok(())
            }
            Self::If(a, b, c) => {
                a.validate_parameters(parameters)?;
                b.validate_parameters(parameters)?;
                c.validate_parameters(parameters)
            }
            Self::And(a, b) | Self::Or(a, b) | Self::Compare(_, a, b) => {
                a.validate_parameters(parameters)?;
                b.validate_parameters(parameters)
            }
            Self::Not(child) => child.validate_parameters(parameters),
            Self::Call(_, args) | Self::UserCall(_, args) | Self::CalendarCall(_, args, _) | Self::VectorCallback(_, _, args) => {
                for child in args { child.validate_parameters(parameters)?; }
                Ok(())
            }
        }
    }

    pub(super) fn resolve(
        &mut self,
        line_index: usize,
        row_count: usize,
        mut named_binding: impl FnMut(&str) -> Option<usize>,
    ) {
        self.resolve_inner(line_index, row_count, &mut named_binding);
    }

    fn resolve_inner(
        &mut self,
        line_index: usize,
        row_count: usize,
        named_binding: &mut impl FnMut(&str) -> Option<usize>,
    ) {
        match self {
            Self::Decimal(_) | Self::ExactInteger(_) | Self::CalendarLiteral(_, _) | Self::InvalidCallback(_) => {}
            Self::Boolean { name, target } => {
                *target = named_binding(name)
                    .filter(|target| *target < line_index || *target >= SLOT_BASE);
            }
            Self::Legacy { line, slots, .. } => {
                for (_, child) in slots.iter_mut() {
                    child.resolve_inner(line_index, row_count, named_binding);
                }
                for reference in &mut line.references {
                    if slots.iter().any(|(name, _)| name == &reference.name) {
                        continue;
                    }
                    reference.target_line = match reference.kind {
                        ReferenceKind::Named => named_binding(&reference.name),
                        ReferenceKind::Row => {
                            reference.target_line.filter(|target| *target < row_count)
                        }
                        ReferenceKind::InvalidRow => None,
                    };
                }
            }
            Self::If(a, b, c) => {
                a.resolve_inner(line_index, row_count, named_binding);
                b.resolve_inner(line_index, row_count, named_binding);
                c.resolve_inner(line_index, row_count, named_binding);
            }
            Self::And(a, b) | Self::Or(a, b) | Self::Compare(_, a, b) => {
                a.resolve_inner(line_index, row_count, named_binding);
                b.resolve_inner(line_index, row_count, named_binding);
            }
            Self::Not(child) => child.resolve_inner(line_index, row_count, named_binding),
            Self::Call(_, args) | Self::UserCall(_, args) | Self::CalendarCall(_, args, _) | Self::VectorCallback(_, _, args) => {
                for arg in args {
                    arg.resolve_inner(line_index, row_count, named_binding);
                }
            }
        }
    }

    pub(super) fn evaluate(
        &self,
        line_index: usize,
        outcomes: &[LineOutcome],
        values: &[Option<CalculationValue>],
        dependencies: &mut Vec<usize>,
        work: &mut WorkBudget,
    ) -> Result<CalculationValue, DiagnosticKind> {
        work.charge(1)?;
        match self {
            Self::InvalidCallback(kind) => {
                work.collection_failure = true;
                Err(kind.clone())
            }
            Self::CalendarLiteral(name, args) => super::super::calendar::construct(name, args),
            Self::CalendarCall(name, args, fold) => {
                let values = args.iter().map(|arg| arg.evaluate(line_index, outcomes, values, dependencies, work)).collect::<Result<Vec<_>, _>>()?;
                super::super::calendar::call(name, &values, fold.as_deref())
            }
            Self::Decimal(value) => Ok(CalculationValue::Exact(super::super::exact::ExactNumber::decimal(value, work)?)),
            Self::ExactInteger(value) => {
                let value = super::super::exact::ExactNumber::from_integer_text(value, work)?;
                Ok(CalculationValue::Exact(super::super::exact::ExactNumber::fraction(value, 1.into(), work)?))
            }
            Self::Boolean { name, target } => {
                if let Some(target) = target {
                    dependencies.push(*target);
                    return value_at(name, *target, line_index, outcomes, values, work, true);
                }
                Ok(CalculationValue::Boolean(name == "true"))
            }
            Self::Legacy { line, slots, alias } => {
                let bytes = line.source_range.len().max(1);
                if matches!(&line.statement, PreparedStatement::Expression(expression) if expression.explicit_vector) {
                    work.charge_vector(bytes)?;
                } else {
                    work.charge(bytes)?;
                }
                if let Some(diagnostic) = &line.diagnostic {
                    return Err(diagnostic.kind.clone());
                }
                let mut slot_values = Vec::with_capacity(slots.len());
                for (name, child) in slots {
                    slot_values.push((
                        name,
                        child.evaluate(line_index, outcomes, values, dependencies, work)?,
                    ));
                }
                let mut references = line.references.clone();
                let mut all_values = Vec::with_capacity(references.len());
                for reference in &mut references {
                    if let Some((_, value)) = slot_values
                        .iter()
                        .find(|(name, _)| **name == reference.name)
                    {
                        reference.target_line = Some(all_values.len());
                        all_values.push(Some(value.clone()));
                        continue;
                    }
                    let Some(target) = reference.target_line else {
                        return Err(match reference.kind {
                            ReferenceKind::Named => {
                                DiagnosticKind::UnknownName(reference.name.clone())
                            }
                            _ => DiagnosticKind::UnknownRowReference(reference.name.clone()),
                        });
                    };
                    dependencies.push(target);
                    let value = value_at(&reference.name, target, line_index, outcomes, values, work, false)?;
                    reference.target_line = Some(all_values.len());
                    all_values.push(Some(value));
                }
                if let Some(name) = alias
                    && let Some(reference) =
                        references.iter().find(|reference| &reference.name == name)
                    && let Some(value) = reference
                        .target_line
                        .and_then(|target| all_values.get(target))
                        .and_then(Option::as_ref)
                    && matches!(
                        value,
                        CalculationValue::Boolean(_) | CalculationValue::Sequence(_) | CalculationValue::Exact(_) | CalculationValue::Calendar(_)
                    )
                {
                    return Ok(value.clone());
                }
                let surrogate = PreparedLine {
                    compound: None,
                    source_range: line.source_range.clone(),
                    assignment_name: None,
                    statement: PreparedStatement::Invalid,
                    references,
                    dependencies: Vec::new(),
                    diagnostic: None,
                };
                evaluate_prepared_statement(&line.statement, &surrogate, &all_values, work)
            }
            Self::If(condition, yes, no) => {
                let condition = boolean(condition.evaluate(
                    line_index,
                    outcomes,
                    values,
                    dependencies,
                    work,
                )?)?;
                if condition {
                    yes.evaluate(line_index, outcomes, values, dependencies, work)
                } else {
                    no.evaluate(line_index, outcomes, values, dependencies, work)
                }
            }
            Self::And(left, right) => {
                let left =
                    boolean(left.evaluate(line_index, outcomes, values, dependencies, work)?)?;
                if !left {
                    return Ok(CalculationValue::Boolean(false));
                }
                Ok(CalculationValue::Boolean(boolean(right.evaluate(
                    line_index,
                    outcomes,
                    values,
                    dependencies,
                    work,
                )?)?))
            }
            Self::Or(left, right) => {
                let left =
                    boolean(left.evaluate(line_index, outcomes, values, dependencies, work)?)?;
                if left {
                    return Ok(CalculationValue::Boolean(true));
                }
                Ok(CalculationValue::Boolean(boolean(right.evaluate(
                    line_index,
                    outcomes,
                    values,
                    dependencies,
                    work,
                )?)?))
            }
            Self::Not(child) => Ok(CalculationValue::Boolean(!boolean(child.evaluate(
                line_index,
                outcomes,
                values,
                dependencies,
                work,
            )?)?)),
            Self::Compare(operator, left, right) => {
                let left = left.evaluate(line_index, outcomes, values, dependencies, work)?;
                let right = right.evaluate(line_index, outcomes, values, dependencies, work)?;
                let ordering = compare_values(&left, &right, work)?;
                let result = match operator {
                    Compare::Equal => ordering == Ordering::Equal,
                    Compare::NotEqual => ordering != Ordering::Equal,
                    Compare::Less => ordering == Ordering::Less,
                    Compare::LessEqual => ordering != Ordering::Greater,
                    Compare::Greater => ordering == Ordering::Greater,
                    Compare::GreaterEqual => ordering != Ordering::Less,
                };
                Ok(CalculationValue::Boolean(result))
            }
            Self::Call(function, args) => {
                let result = (|| {
                    let values = args
                        .iter()
                        .map(|arg| arg.evaluate(line_index, outcomes, values, dependencies, work))
                        .collect::<Result<Vec<_>, _>>()?;
                    call(*function, &values, work)
                })();
                if matches!(function, Function::Collection(_) | Function::Statistic(_))
                    && result.as_ref().is_err_and(|kind| !matches!(kind, DiagnosticKind::WorkLimit | DiagnosticKind::Canceled))
                {
                    work.collection_failure = true;
                }
                result
            }
            Self::UserCall(function, args) => {
                let arguments = args.iter().map(|arg| arg.evaluate(line_index, outcomes, values, dependencies, work)).collect::<Result<Vec<_>, _>>()?;
                invoke_user(function, arguments, work)
            }
            Self::VectorCallback(operation, function, args) => {
                let result = (|| {
                    let arguments = args.iter().map(|arg| arg.evaluate(line_index, outcomes, values, dependencies, work)).collect::<Result<Vec<_>, _>>()?;
                    let Some(CalculationValue::Vector(vector)) = arguments.first() else {
                        return Err(error("callback operation requires a vector"));
                    };
                    work.charge_vector(vector.components().len().saturating_mul(2))?;
                    record_definition(function.line, work);
                    let mut output = Vec::with_capacity(vector.components().len());
                    let mut count = 0usize;
                    for (index, &value) in vector.components().iter().enumerate() {
                        let mut callback_args = Vec::with_capacity(arguments.len());
                        callback_args.push(CalculationValue::Scalar(value));
                        callback_args.extend_from_slice(&arguments[1..]);
                        let mapped = invoke_user(function, callback_args, work).map_err(|cause| {
                            if matches!(cause, DiagnosticKind::WorkLimit | DiagnosticKind::Canceled) {
                                cause
                            } else {
                                error(&format!("{} callback at index {index}: {}", operation.name(), Diagnostic { kind: cause }))
                            }
                        })?;
                        match (operation, mapped) {
                            (VectorCallback::Map, CalculationValue::Scalar(value)) if value.is_finite() => output.push(value),
                            (VectorCallback::Map, _) => return Err(error(&format!("map callback at index {index} must return a finite dimensionless scalar"))),
                            (_, CalculationValue::Boolean(true)) => {
                                count += 1;
                                match operation {
                                    VectorCallback::Filter => output.push(value),
                                    VectorCallback::FindIndices => output.push(index as f64),
                                    _ => {}
                                }
                            }
                            (_, CalculationValue::Boolean(false)) => {}
                            _ => return Err(error(&format!("{} callback at index {index} must return a Boolean", operation.name()))),
                        }
                    }
                    if matches!(operation, VectorCallback::CountIf) {
                        Ok(CalculationValue::Scalar(count as f64))
                    } else {
                        Ok(CalculationValue::Vector(super::super::vector::CalculationVector::new(output)?))
                    }
                })();
                if result.as_ref().is_err_and(|kind| !matches!(kind, DiagnosticKind::WorkLimit | DiagnosticKind::Canceled)) {
                    work.collection_failure = true;
                }
                result
            }
        }
    }
}

fn record_definition(line: usize, work: &mut WorkBudget) {
    if !work.called_definitions.contains(&line) {
        work.called_definitions.push(line);
    }
}

fn invoke_user(function: &UserFunction, arguments: Vec<CalculationValue>, work: &mut WorkBudget) -> Result<CalculationValue, DiagnosticKind> {
    if work.call_depth >= MAX_USER_FUNCTION_CALL_DEPTH { return Err(error("function call depth exceeds 16")); }
    work.charge(1)?;
    work.call_depth += 1;
    record_definition(function.line, work);
    let local_outcomes = arguments.iter().cloned().map(LineOutcome::Value).collect::<Vec<_>>();
    let local_values = arguments.into_iter().map(Some).collect::<Vec<_>>();
    let runtime_line = work.runtime_line.take();
    let runtime_definitions = work.runtime_definitions.take();
    let result = function.body.evaluate(SLOT_BASE, &local_outcomes, &local_values, &mut Vec::new(), work);
    work.runtime_line = runtime_line;
    work.runtime_definitions = runtime_definitions;
    work.call_depth -= 1;
    result
}

fn value_at(
    name: &str,
    target: usize,
    line_index: usize,
    outcomes: &[LineOutcome],
    values: &[Option<CalculationValue>],
    work: &WorkBudget,
    boolean_literal: bool,
) -> Result<CalculationValue, DiagnosticKind> {
    let physical_line = work.runtime_line.unwrap_or(line_index);
    let runtime_binding = work.runtime_line.is_some() && target >= SLOT_BASE;
    if runtime_binding && matches!(
        outcomes.get(target),
        Some(LineOutcome::Error(Diagnostic { kind: DiagnosticKind::NotExecuted }))
    ) {
        if boolean_literal && (name == "true" || name == "false") {
            return Ok(CalculationValue::Boolean(name == "true"));
        }
        if let Some(location) = work.runtime_definitions.as_ref()
            .and_then(|definitions| definitions.get(name))
            .and_then(|locations| locations.iter().find(|&&location| location >= physical_line))
        {
            if *location == physical_line {
                return Err(DiagnosticKind::SelfReference(name.to_owned()));
            }
            return Err(DiagnosticKind::ForwardReference {
                reference: name.to_owned(),
                dependency_line: *location,
            });
        }
        return Err(DiagnosticKind::UnknownName(name.to_owned()));
    }
    if !runtime_binding && target == physical_line {
        return Err(DiagnosticKind::SelfReference(name.to_owned()));
    }
    if !runtime_binding && target > physical_line {
        return Err(DiagnosticKind::ForwardReference {
            reference: name.to_owned(),
            dependency_line: target,
        });
    }
    match outcomes.get(target) {
        Some(LineOutcome::Value(_)) => values.get(target).and_then(Option::as_ref).cloned().ok_or(
            DiagnosticKind::DependencyFailed {
                dependency_line: target,
            },
        ),
        Some(LineOutcome::Blank | LineOutcome::Comment) => {
            Err(DiagnosticKind::UnknownRowReference(name.to_owned()))
        }
        Some(LineOutcome::Definition) => Err(DiagnosticKind::DefinitionReference(name.to_owned())),
        Some(LineOutcome::Control) => Err(DiagnosticKind::ControlReference(name.to_owned())),
        Some(LineOutcome::Continuation { owner_line }) => Err(DiagnosticKind::ContinuationReference {
            reference: name.to_owned(), owner_line: *owner_line,
        }),
        _ => Err(DiagnosticKind::DependencyFailed {
            dependency_line: target,
        }),
    }
}
fn boolean(value: CalculationValue) -> Result<bool, DiagnosticKind> {
    match value {
        CalculationValue::Boolean(value) => Ok(value),
        _ => Err(error("condition requires a Boolean value")),
    }
}

fn compare_values(
    left: &CalculationValue,
    right: &CalculationValue,
    work: &mut WorkBudget,
) -> Result<Ordering, DiagnosticKind> {
    match (left, right) {
        (CalculationValue::Calendar(a), CalculationValue::Calendar(b)) => a.compare(b),
        (CalculationValue::Exact(_), _) | (_, CalculationValue::Exact(_)) => super::super::exact::ExactNumber::compare(left, right, work),
        (CalculationValue::Boolean(a), CalculationValue::Boolean(b)) => Ok(a.cmp(b)),
        (CalculationValue::Scalar(a), CalculationValue::Scalar(b)) => a
            .partial_cmp(b)
            .ok_or_else(|| error("values cannot be compared")),
        (CalculationValue::Scalar(a) | CalculationValue::ApproximateScalar(a),
         CalculationValue::Scalar(b) | CalculationValue::ApproximateScalar(b)) => a
            .partial_cmp(b)
            .ok_or_else(|| error("values cannot be compared")),
        (CalculationValue::Integer(a), CalculationValue::Integer(b)) if a.mode() == b.mode() => {
            if a.mode().is_signed() {
                Ok(a.as_i128().cmp(&b.as_i128()))
            } else {
                Ok(a.bit_pattern().cmp(&b.bit_pattern()))
            }
        }
        (
            CalculationValue::ExactBase { value: a, .. },
            CalculationValue::ExactBase { value: b, .. },
        ) => Ok(a.cmp(b)),
        (
            CalculationValue::PhysicalQuantity { .. } | CalculationValue::DimensionalQuantity(_),
            CalculationValue::PhysicalQuantity { .. } | CalculationValue::DimensionalQuantity(_),
        ) => quantity::compare_ordering(left, right).map_err(DiagnosticKind::Quantity),
        _ => Err(error("values have incompatible comparison types")),
    }
}

fn call(
    function: Function,
    arguments: &[CalculationValue],
    work: &mut WorkBudget,
) -> Result<CalculationValue, DiagnosticKind> {
    use super::super::exact::{EverydayFunction, ExactNumber};
    if let Function::Collection(operation) = function {
        return operation.call(arguments, work);
    }
    if let Function::Statistic(statistic) = function {
        return statistic.call(arguments, work);
    }
    let everyday = match function {
        Function::RoundTo => Some(EverydayFunction::RoundTo),
        Function::FloorTo => Some(EverydayFunction::FloorTo),
        Function::CeilTo => Some(EverydayFunction::CeilTo),
        Function::Clamp => Some(EverydayFunction::Clamp),
        Function::PercentChange => Some(EverydayFunction::PercentChange),
        Function::PercentOf => Some(EverydayFunction::PercentOf),
        Function::Choose => Some(EverydayFunction::Choose),
        Function::Permutations => Some(EverydayFunction::Permutations),
        Function::Lerp => Some(EverydayFunction::Lerp),
        Function::MapRange => Some(EverydayFunction::MapRange),
        _ => None,
    };
    if let Some(helper) = everyday {
        if matches!(helper, EverydayFunction::Choose | EverydayFunction::Permutations) {
            return ExactNumber::combinatorial(helper, arguments, work);
        }
        if arguments.iter().any(|argument| matches!(argument, CalculationValue::Exact(_) | CalculationValue::Integer(_) | CalculationValue::ExactBase { .. })) {
            return ExactNumber::everyday(helper, arguments, work);
        }
        let mut approximate = false;
        let values = arguments.iter().map(|argument| match argument {
            CalculationValue::Scalar(value) if value.is_finite() => Ok(*value),
            CalculationValue::ApproximateScalar(value) if value.is_finite() => { approximate = true; Ok(*value) }
            _ => Err(error("numeric helper requires finite numeric arguments")),
        }).collect::<Result<Vec<_>, _>>()?;
        work.charge(values.len())?;
        let result = match (helper, values.as_slice()) {
            (EverydayFunction::RoundTo | EverydayFunction::FloorTo | EverydayFunction::CeilTo, [value, step]) => {
                if *step <= 0.0 { return Err(error("step must be positive")); }
                let ratio = finite(value / step)?;
                let rounded = match helper {
                    EverydayFunction::RoundTo => ratio.round(),
                    EverydayFunction::FloorTo => ratio.floor(),
                    _ => ratio.ceil(),
                };
                finite(rounded * step)?
            }
            (EverydayFunction::Clamp, [value, min, max]) => {
                if min > max { return Err(error("clamp minimum must not exceed maximum")); }
                value.clamp(*min, *max)
            }
            (EverydayFunction::PercentChange, [new, old]) => {
                if *old == 0.0 { return Err(error("old value must not be zero")); }
                finite(finite(new - old)? / old)?
            }
            (EverydayFunction::PercentOf, [part, total]) => {
                if *total == 0.0 { return Err(error("total must not be zero")); }
                finite(part / total)?
            }
            (EverydayFunction::Lerp, [start, end, t]) => finite(start + finite(finite(end - start)? * t)?)?,
            (EverydayFunction::MapRange, [value, a, b, c, d]) => {
                if a == b { return Err(error("input range endpoints must differ")); }
                let offset = finite(value - a)?;
                let width = finite(b - a)?;
                let output = finite(d - c)?;
                finite(c + finite(finite(offset / width)? * output)?)?
            }
            _ => return Err(DiagnosticKind::InvalidExpression),
        };
        return Ok(if approximate { CalculationValue::ApproximateScalar(result) } else { CalculationValue::Scalar(result) });
    }
    match (function, arguments) {
        (Function::Fraction, [numerator, denominator]) => {
            return Ok(CalculationValue::Exact(ExactNumber::fraction(ExactNumber::integer(numerator)?, ExactNumber::integer(denominator)?, work)?));
        }
        (Function::DecimalDivide, [left, right, places]) => {
            use num_traits::ToPrimitive;
            let places = ExactNumber::integer(places)?.to_u32().ok_or_else(|| error("decimal precision must be a nonnegative integer"))?;
            return Ok(CalculationValue::Exact(ExactNumber::rounded_divide(left, right, places, work)?));
        }
        (Function::ToFloat, [CalculationValue::Exact(value)]) => return Ok(CalculationValue::ApproximateScalar(value.approximate()?)),
        (Function::ToFloat, _) => return Err(error("to_float requires an exact value")),
        _ => {}
    }
    if matches!(function, Function::Range) {
        let numbers = arguments
            .iter()
            .map(|argument| match argument {
                CalculationValue::Scalar(value) if value.is_finite() && value.fract() == 0.0 => {
                    Ok(*value)
                }
                _ => Err(error("range arguments must be finite integral scalars")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (start, stop, step) = match numbers.as_slice() {
            [stop] => (0.0, *stop, 1.0),
            [start, stop] => (*start, *stop, 1.0),
            [start, stop, step] => (*start, *stop, *step),
            _ => return Err(DiagnosticKind::InvalidExpression),
        };
        if step == 0.0 {
            return Err(error("range step cannot be zero"));
        }
        let mut current = start;
        let mut count = 0usize;
        while if step > 0.0 {
            current < stop
        } else {
            current > stop
        } {
            work.charge(1)?;
            count += 1;
            if count > MAX_SEQUENCE_ELEMENTS {
                return Err(error("range exceeds the 1024-element limit"));
            }
            let next = current + step;
            if !next.is_finite() {
                break;
            }
            let virtual_step = next - current;
            let residual = (current - (next - virtual_step)) + (step - virtual_step);
            if residual != 0.0 {
                let still_inside = if step > 0.0 {
                    next < stop || (next == stop && residual < 0.0)
                } else {
                    next > stop || (next == stop && residual > 0.0)
                };
                if still_inside {
                    return Err(error(
                        "range contains an integer that cannot be represented exactly",
                    ));
                }
                break;
            }
            current = next;
        }
        work.charge(count)?;
        let mut values = Vec::with_capacity(count);
        current = start;
        for _ in 0..count {
            values.push(current);
            current += step;
        }
        let source = format!("range({start:?}, {stop:?}, {step:?})");
        return Ok(CalculationValue::Sequence(CalculationSequence {
            values: values.into(),
            source,
        }));
    }
    let values: &[f64] = match arguments {
        [CalculationValue::Vector(value)] => value.components(),
        [CalculationValue::Sequence(value)] => value.values(),
        _ => {
            return Err(error(
                "collection function requires a scalar vector or sequence",
            ));
        }
    };
    let vector = matches!(arguments, [CalculationValue::Vector(_)]);
    if vector { work.charge_vector(values.len())?; } else { work.charge(values.len())?; }
    if values.is_empty() {
        return if matches!(function, Function::Sum) {
            Ok(CalculationValue::Scalar(0.0))
        } else {
            Err(error("collection must not be empty"))
        };
    }
    let result = match function {
        Function::Sum => values
            .iter()
            .try_fold(0.0, |sum, value| finite(sum + value))?,
        Function::Average => {
            let mut mean = 0.0;
            for (index, value) in values.iter().enumerate() {
                mean = finite(mean + (value - mean) / (index + 1) as f64)?;
            }
            mean
        }
        Function::Median => {
            let sort_work = values
                .len()
                .saturating_mul((usize::BITS - values.len().leading_zeros()) as usize);
            if vector { work.charge_vector(sort_work + values.len())?; } else { work.charge(sort_work)?; }
            let mut sorted = values.to_vec();
            sorted.sort_by(f64::total_cmp);
            let middle = sorted.len() / 2;
            if sorted.len() % 2 == 1 {
                sorted[middle]
            } else {
                finite(sorted[middle - 1].midpoint(sorted[middle]))?
            }
        }
        Function::Min => values.iter().copied().fold(f64::INFINITY, f64::min),
        Function::Max => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        Function::Stdev => {
            if vector { work.charge_vector(values.len())?; }
            let mut mean = 0.0;
            let mut variance_sum = 0.0;
            for (index, value) in values.iter().enumerate() {
                let delta = finite(*value - mean)?;
                mean = finite(mean + delta / (index + 1) as f64)?;
                variance_sum = finite(variance_sum + delta * (*value - mean))?;
            }
            finite((variance_sum / values.len() as f64).max(0.0).sqrt())?
        }
        Function::Collection(_) | Function::Statistic(_) | Function::Range | Function::Fraction | Function::DecimalDivide | Function::ToFloat
        | Function::RoundTo | Function::FloorTo | Function::CeilTo | Function::Clamp
        | Function::PercentChange | Function::PercentOf | Function::Choose | Function::Permutations
        | Function::Lerp | Function::MapRange => unreachable!(),
    };
    Ok(CalculationValue::Scalar(finite(result)?))
}
fn finite(value: f64) -> Result<f64, DiagnosticKind> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(DiagnosticKind::InvalidArithmetic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_callback_preserves_terminal_cancellation_and_budget() {
        let analysis = syntax::SourceAnalysis::new("fn double(v) = v * 2");
        let (functions, _, _) = build_functions(&analysis);
        let expression = prepare_with_functions("map([1, 2], double)", &HashSet::new(), &functions).unwrap();
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let mut work = WorkBudget::with_cancellation(cancelled);
        assert!(matches!(expression.evaluate(0, &[], &[], &mut Vec::new(), &mut work), Err(DiagnosticKind::Canceled)));
        assert!(!work.take_collection_failure());
        let mut work = WorkBudget::default();
        work.charge_vector(MAX_VECTOR_COMPONENT_WORK).unwrap();
        assert!(matches!(expression.evaluate(0, &[], &[], &mut Vec::new(), &mut work), Err(DiagnosticKind::WorkLimit)));
        assert!(!work.take_collection_failure());
    }

    fn evaluated(source: &str) -> Vec<LineOutcome> {
        CalculationDocument::new(source)
            .evaluate()
            .lines
            .into_iter()
            .map(|line| line.outcome)
            .collect()
    }
    fn scalar(value: &LineOutcome) -> f64 {
        match value {
            LineOutcome::Value(CalculationValue::Scalar(value)) => *value,
            other => panic!("expected scalar: {other:?}"),
        }
    }
    fn boolean_value(value: &LineOutcome) -> bool {
        match value {
            LineOutcome::Value(CalculationValue::Boolean(value)) => *value,
            other => panic!("expected Boolean: {other:?}"),
        }
    }

    #[test]
    fn calendar_dates_aliases_functions_and_clamping() {
        let rows = evaluated(concat!(
            "start = date(\"2026-11-15\")\n",
            "finish = add_days(start, 45)\n",
            "days_between(start, finish)\n",
            "weekday(start)\n",
            "add_months(date(\"2024-01-31\"), 1)\n",
            "add_years(date(\"2024-02-29\"), 1)\n",
            "alias = finish\n",
            "fn move_date(d) = add_days(d, 1)\n",
            "move_date(alias)\n",
            "date(\"2026-11-15\") < finish"
        ));
        for (index, expected) in [(1, "2026-12-30"), (3, "Sunday"), (4, "2024-02-29"), (5, "2025-02-28"), (6, "2026-12-30"), (8, "2026-12-31")] {
            let LineOutcome::Value(value) = &rows[index] else { panic!("{index}: {:?}", rows[index]); };
            assert_eq!(value.formatted_result().as_deref(), Some(expected));
        }
        assert_eq!(scalar(&rows[2]), 45.0);
        assert!(boolean_value(&rows[9]));
    }

    #[test]
    fn calendar_dst_duration_fold_gap_and_canonical_replay() {
        let rows = evaluated(concat!(
            "start = zoned_datetime(\"2026-03-07T12:00:00\", \"America/New_York\")\n",
            "calendar = add_days(start, 1)\n",
            "elapsed = add_duration(start, 24 h)\n",
            "elapsed_between(start, calendar)\n",
            "elapsed_between(start, elapsed)\n",
            "zoned_datetime(\"2026-11-01T01:30:00\", \"America/New_York\")\n",
            "zoned_datetime(\"2026-03-08T02:30:00\", \"America/New_York\")\n",
            "zoned_datetime(\"2026-11-01T01:30:00\", \"America/New_York\", \"later\")\n",
            "add_duration(time(\"23:30\"), 1 h)\n",
            "add_duration(start, 1 m)\n",
            "days_between(start, date(\"2026-03-07\"))\n",
            "datetime(\"2026-11-15T12:34:56.125-05:00\")\n",
            "add_duration(datetime(\"2000-01-01T00:00:00Z\"), 9460800000 s)\n",
            "add_days(date(\"9999-12-31\"), 1)\n",
            "add_days(date(\"2026-01-01\"), 1, \"later\")"
        ));
        for (index, expected) in [(3, 82800.0), (4, 86400.0)] {
            assert!(matches!(&rows[index], LineOutcome::Value(CalculationValue::PhysicalQuantity { value, .. }) if *value == expected), "{:?}", rows[index]);
        }
        for index in [5, 6, 8, 9, 10, 13, 14] { assert!(matches!(rows[index], LineOutcome::Error(_)), "{:?}", rows[index]); }
        for index in [1, 2, 7, 11, 12] {
            let LineOutcome::Value(value) = &rows[index] else { panic!("{:?}", rows[index]); };
            let replay = evaluated(&value.canonical_result().unwrap());
            assert_eq!(replay[0], rows[index]);
        }
    }

    #[test]
    fn calendar_duration_float_tolerance_and_clock_precision() {
        let rows = evaluated(concat!(
            "add_duration(time(\"00:00\"), 1000.123 s)\n",
            "time(\"12:00:00.123456789\")\n",
            "datetime(\"2026-11-15T12:00:00.123456789Z\")\n",
            "zoned_datetime(\"2026-11-15T12:00:00.123456789\", \"America/New_York\")\n",
            "time(\"12:00:00.1234567891\")\n",
            "datetime(\"2026-11-15T12:00:00.1234567891Z\")\n",
            "zoned_datetime(\"2026-11-15T12:00:00.1234567891\", \"America/New_York\")\n",
            "add_duration(time(\"00:00\"), 0.0000000001 s)"
        ));
        let LineOutcome::Value(value) = &rows[0] else { panic!("{:?}", rows[0]); };
        assert_eq!(value.formatted_result().as_deref(), Some("00:16:40.123"));
        for index in 1..=3 {
            let LineOutcome::Value(value) = &rows[index] else { panic!("{:?}", rows[index]); };
            let replay = evaluated(&value.canonical_result().unwrap());
            assert_eq!(replay[0], rows[index]);
        }
        for index in 4..=7 { assert!(matches!(rows[index], LineOutcome::Error(_)), "{:?}", rows[index]); }
    }

    #[test]
    fn everyday_helpers_evaluate_all_scalar_contracts_and_boundaries() {
        let source = concat!(
            "round_to(137,25)\nfloor_to(137,25)\nceil_to(137,25)\n",
            "clamp(125,0,100)\npercent_change(120,100)\npercent_of(25,100)\n",
            "choose(10,2)\npermutations(5,2)\nlerp(10,20,0.5)\nmap_range(50,0,100,0,10)\n",
            "round_to(-12.5,25)\nfloor_to(-1,25)\nceil_to(-1,25)\nlerp(10,20,2)\nmap_range(50,100,0,0,10)\n",
            "round_to(1,0)\nclamp(1,2,0)\npercent_change(1,0)\npercent_of(1,0)\n",
            "choose(3,4)\npermutations(5,1.5)\nmap_range(1,2,2,0,1)\nround_to(1 m, 1)"
        );
        let values = evaluated(source);
        let expected = [125.0, 125.0, 150.0, 100.0, 0.2, 0.25, 45.0, 20.0, 15.0, 5.0, -25.0, -25.0, 0.0, 30.0, 5.0];
        for (index, expected) in expected.into_iter().enumerate() {
            assert!((scalar(&values[index]) - expected).abs() < 1e-12, "line {index}");
        }
        assert!(values[15..].iter().all(|outcome| matches!(outcome, LineOutcome::Error(_))));
    }

    #[test]
    fn everyday_helpers_preserve_exactness_approximation_and_large_counts() {
        let source = concat!(
            "round_to(decimal(\"-0.15\"), decimal(\"0.1\"))\n",
            "round_to(decimal(\"1\"), decimal(\"0.3\"))\n",
            "map_range(decimal(\"1\"), decimal(\"0\"), decimal(\"3\"), decimal(\"0\"), decimal(\"3\"))\n",
            "percent_of(fraction(1,3), fraction(2,3))\n",
            "choose(60,30)\n",
            "lerp(to_float(fraction(1,2)), 1, 0.5)\n",
            "percent_of(decimal(\"1\"), decimal(\"3\"))\n",
            "lerp(decimal(\"1\"), decimal(\"2\"), 0.5)\n",
            "permutations(10000,10000)"
        );
        let values = evaluated(source);
        for (index, expected) in [(0, "decimal(\"-0.2\")"), (1, "decimal(\"0.9\")"), (2, "decimal(\"1\")"), (3, "fraction(1,2)"), (4, "fraction(118264581564861424,1)")] {
            let LineOutcome::Value(value) = &values[index] else { panic!("expected exact value at {index}: {:?}", values[index]); };
            assert_eq!(value.canonical_result().as_deref(), Some(expected));
        }
        assert!(matches!(values[5], LineOutcome::Value(CalculationValue::ApproximateScalar(value)) if value == 0.75));
        assert!(values[6..].iter().all(|outcome| matches!(outcome, LineOutcome::Error(_))));
    }

    #[test]
    fn everyday_helpers_work_in_loops_and_leave_names_assignable() {
        let source = "round_to = 9\ntotal = 0\nfor x in range(1,4):\n    total += clamp(x, 0, 2)\ntotal + round_to";
        let values = evaluated(source);
        assert_eq!(scalar(&values[4]), 14.0);
        assert_eq!(super::signature("MAP_RANGE"), Some(&[5][..]));
    }

    #[test]
    fn everyday_helpers_keep_fraction_and_decimal_types_through_each_operation() {
        let source = concat!(
            "floor_to(fraction(-7,4),fraction(1,2))\n",
            "ceil_to(fraction(-7,4),fraction(1,2))\n",
            "clamp(decimal(\"4\"),decimal(\"0\"),decimal(\"3\"))\n",
            "percent_change(decimal(\"120\"),decimal(\"100\"))\n",
            "lerp(decimal(\"10\"),decimal(\"20\"),decimal(\"0.5\"))\n",
            "permutations(u64(5),u64(2))"
        );
        let values = evaluated(source);
        let expected = ["fraction(-2,1)", "fraction(-3,2)", "decimal(\"3\")", "decimal(\"0.2\")", "decimal(\"15\")", "fraction(20,1)"];
        for (outcome, expected) in values.iter().zip(expected) {
            let LineOutcome::Value(value) = outcome else { panic!("expected exact value: {outcome:?}"); };
            assert_eq!(value.canonical_result().as_deref(), Some(expected));
        }
    }

    #[test]
    fn lazy_conditions_are_composable_and_track_only_executed_dependencies() {
        let document = CalculationDocument::new(concat!(
            "x = 3\n",
            "if(x > 0, 7, 1 / 0)\n",
            "false && (missing > 0)\n",
            "true || (1 / 0 > 0)\n",
            "round(if(x == 3, 2.6, 9))\n",
            "[if(x > 0, 2, 9), 4]\n",
            "u64(1) + if(x == 3, u64(2), u64(3))\n",
            "if(true, 7, round(1, 2))\n",
            "!(x > 0) == false\n",
        ));
        let result = document.evaluate();
        assert_eq!(scalar(&result.lines[1].outcome), 7.0);
        assert_eq!(result.lines[1].dependency_indices, vec![0]);
        assert!(!boolean_value(&result.lines[2].outcome));
        assert!(result.lines[2].dependency_indices.is_empty());
        assert!(boolean_value(&result.lines[3].outcome));
        assert_eq!(scalar(&result.lines[4].outcome), 3.0);
        assert!(
            matches!(&result.lines[5].outcome, LineOutcome::Value(CalculationValue::Vector(value)) if value.components() == [2.0, 4.0])
        );
        assert!(
            matches!(&result.lines[6].outcome, LineOutcome::Value(CalculationValue::Integer(value)) if value.bit_pattern() == 3)
        );
        assert!(matches!(result.lines[7].outcome, LineOutcome::Error(_)));
        assert!(boolean_value(&result.lines[8].outcome));
    }

    #[test]
    fn sequences_statistics_and_copy_are_bounded() {
        let values = evaluated(concat!(
            "values = range(1, 6)\n",
            "sum(values) / 3\n",
            "average([10,20,30])\n",
            "median([10,20,30])\n",
            "stdev([2,2])\n",
            "min([3,1])\n",
            "max([3,1])\n",
            "sum(range(0))\n",
            "average(range(0))\n",
            "range(3,0,-1)\n",
            "range(1024)\n",
            "range(1025)\n",
            "range(1,3,0)\n"
        ));
        assert_eq!(scalar(&values[1]), 5.0);
        assert_eq!(scalar(&values[2]), 20.0);
        assert_eq!(scalar(&values[3]), 20.0);
        assert_eq!(scalar(&values[4]), 0.0);
        assert_eq!(scalar(&values[5]), 1.0);
        assert_eq!(scalar(&values[6]), 3.0);
        assert_eq!(scalar(&values[7]), 0.0);
        assert!(matches!(values[8], LineOutcome::Error(_)));
        assert!(
            matches!(&values[9], LineOutcome::Value(CalculationValue::Sequence(value)) if value.values() == [3.0, 2.0, 1.0])
        );
        let LineOutcome::Value(sequence @ CalculationValue::Sequence(_)) = &values[10] else {
            panic!("expected sequence")
        };
        assert!(sequence.formatted_result().unwrap().contains("1024 values"));
        assert_eq!(
            scalar(&evaluated(&format!("sum({})", sequence.canonical_result().unwrap()))[0]),
            523776.0
        );
        assert!(matches!(values[11], LineOutcome::Error(_)));
        assert!(matches!(values[12], LineOutcome::Error(_)));
    }

    #[test]
    fn exact_types_contextual_names_and_nested_slots_remain_distinct() {
        let values = evaluated(concat!(
            "__pad_script_slot_0 = 0\n",
            "sum(range(2)) + sum(range(3))\n",
            "if(true, u64(0x20000000000001), u64(0))\n",
            "u64(9007199254740993) > u64(9007199254740992)\n",
            "if(true, 7, 1e999)\n",
            "if(true, 7 mod (3), 0)\n",
            "if(true, u8(3) and (u8(1)), u8(0))\n",
            "{PI} = 7\n",
            "PI\n",
            "{PI}\n",
            "true = 8\n",
            "if(1 < 2, true, 0)\n",
            "sum(range(3)) * 1 m to cm\n",
            "1 m < 200 cm\n",
            "1 m < 1 s\n",
            "if(1 < 2, 1 m, 2 m) to cm\n",
            "if(1 < 2, ff hex to dec, 0 hex to dec) to hex\n",
            "if(1 < 2, 7, 1e+)\n",
        ));
        assert_eq!(scalar(&values[1]), 4.0);
        assert!(
            matches!(&values[2], LineOutcome::Value(CalculationValue::Integer(value)) if value.bit_pattern() == 9007199254740993)
        );
        assert!(boolean_value(&values[3]));
        assert_eq!(scalar(&values[4]), 7.0);
        assert_eq!(scalar(&values[5]), 1.0);
        assert!(
            matches!(&values[6], LineOutcome::Value(CalculationValue::Integer(value)) if value.bit_pattern() == 1)
        );
        assert_eq!(scalar(&values[8]), std::f64::consts::PI);
        assert_eq!(scalar(&values[9]), 7.0);
        assert_eq!(scalar(&values[11]), 8.0);
        assert!(matches!(
            &values[12],
            LineOutcome::Value(CalculationValue::DimensionalQuantity(_))
        ));
        assert!(boolean_value(&values[13]));
        assert!(matches!(values[14], LineOutcome::Error(_)));
        assert!(
            matches!(&values[15], LineOutcome::Value(value @ (CalculationValue::DimensionalQuantity(_) | CalculationValue::PhysicalQuantity { .. })) if value.formatted_result().as_deref() == Some("100 cm")),
            "{:?}",
            values[15]
        );
        assert!(
            matches!(&values[16], LineOutcome::Value(CalculationValue::ExactBase { digits, .. }) if digits == "ff"),
            "{:?}",
            values[16]
        );
        assert!(matches!(values[17], LineOutcome::Error(_)));
    }

    #[test]
    fn work_budget_is_checked_and_range_inputs_are_not_saturated() {
        let mut work = WorkBudget::default();
        assert!(work.charge(MAX_WORK).is_ok());
        assert!(matches!(work.charge(1), Err(DiagnosticKind::WorkLimit)));
        let canceled = Arc::new(std::sync::atomic::AtomicBool::new(true));
        assert!(matches!(
            WorkBudget::with_cancellation(canceled).charge(1),
            Err(DiagnosticKind::Canceled)
        ));
        let values = evaluated("range(1e40, 1e40)\nrange(1e40, 1e41, 1)\n");
        assert!(
            matches!(&values[0], LineOutcome::Value(CalculationValue::Sequence(value)) if value.values().is_empty())
        );
        assert!(matches!(values[1], LineOutcome::Error(_)));
    }
}
