//! Shared Convert Panel draft and projections. No window, clipboard or persistence effects.
pub mod preferences;
use crate::unit_conversion::{self, Category, ConversionError, ConversionOutcome, Unit};
use preferences::{DisplayPreferences, NumberFormat};

pub const MAX_TARGETS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanelCategory {
    Physical(Category),
    Base,
}

impl PanelCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Physical(Category::Length) => "Distance",
            Self::Physical(category) => category.display_name(),
            Self::Base => "Base",
        }
    }
}

pub fn category_options() -> impl Iterator<Item = PanelCategory> {
    Category::ALL
        .iter()
        .copied()
        .map(PanelCategory::Physical)
        .chain(std::iter::once(PanelCategory::Base))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BaseUnit {
    Decimal,
    Hexadecimal,
    Binary,
    Octal,
}

impl BaseUnit {
    const ALL: &'static [Self] = &[Self::Decimal, Self::Hexadecimal, Self::Binary, Self::Octal];

    pub fn label(self) -> &'static str {
        match self {
            Self::Decimal => "dec",
            Self::Hexadecimal => "hex",
            Self::Binary => "bin",
            Self::Octal => "oct",
        }
    }

    fn radix(self) -> u32 {
        match self {
            Self::Decimal => 10,
            Self::Hexadecimal => 16,
            Self::Binary => 2,
            Self::Octal => 8,
        }
    }

    fn numeric_base(self) -> crate::common::numeric_base::NumericBase {
        use crate::common::numeric_base::NumericBase;
        match self {
            Self::Decimal => NumericBase::Decimal,
            Self::Hexadecimal => NumericBase::Hexadecimal,
            Self::Binary => NumericBase::Binary,
            Self::Octal => NumericBase::Octal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PanelUnit {
    Physical(Unit),
    Base(BaseUnit),
}

impl PanelUnit {
    pub fn label(self) -> &'static str {
        match self {
            Self::Physical(unit) => unit.symbol(),
            Self::Base(unit) => unit.label(),
        }
    }

    pub fn belongs_to(self, category: PanelCategory) -> bool {
        match (category, self) {
            (PanelCategory::Physical(category), Self::Physical(unit)) => {
                unit.category() == category
            }
            (PanelCategory::Base, Self::Base(_)) => true,
            _ => false,
        }
    }

    fn matches_filter(self, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        match self {
            Self::Physical(unit) => unit_conversion::catalog()
                .iter()
                .find(|definition| definition.unit == unit)
                .is_some_and(|definition| {
                    std::iter::once(definition.symbol)
                        .chain(definition.aliases.iter().copied())
                        .chain(definition.case_sensitive_aliases.iter().copied())
                        .any(|candidate| candidate.to_lowercase().contains(filter))
                }),
            Self::Base(unit) => unit.label().to_lowercase().contains(filter),
        }
    }
}

pub fn category_units(category: PanelCategory) -> Vec<PanelUnit> {
    match category {
        PanelCategory::Physical(category) => unit_conversion::units_in_category(category)
            .map(|definition| PanelUnit::Physical(definition.unit))
            .collect(),
        PanelCategory::Base => BaseUnit::ALL.iter().copied().map(PanelUnit::Base).collect(),
    }
}

pub fn filtered_units(category: PanelCategory, filter: &str) -> Vec<PanelUnit> {
    let filter = filter.trim().to_lowercase();
    category_units(category)
        .into_iter()
        .filter(|unit| unit.matches_filter(&filter))
        .collect()
}

pub fn filtered_favorites(preferences: &DisplayPreferences, category: PanelCategory) -> Vec<PanelUnit> {
    preferences
        .favorites
        .iter()
        .copied()
        .filter(|unit| unit.belongs_to(category))
        .collect()
}

pub fn reconcile_selection_values(
    category: PanelCategory,
    from_options: &[PanelUnit],
    to_options: &[PanelUnit],
    from: &mut Option<PanelUnit>,
    targets: &mut Vec<Option<PanelUnit>>,
) {
    let valid_options = category_units(category);
    let from_fallback = from_options
        .first()
        .copied()
        .or_else(|| valid_options.first().copied());
    let to_fallback = to_options
        .first()
        .copied()
        .or_else(|| valid_options.first().copied());

    if !from.is_some_and(|selected| valid_options.contains(&selected)) {
        *from = from_fallback;
    }
    if targets.is_empty() {
        targets.push(to_fallback);
    }
    for target in targets {
        if !target.is_some_and(|selected| valid_options.contains(&selected)) {
            *target = to_fallback;
        }
    }
}

pub fn next_target(category: PanelCategory, targets: &[Option<PanelUnit>]) -> Option<PanelUnit> {
    let options = category_units(category);
    options
        .iter()
        .copied()
        .find(|option| !targets.contains(&Some(*option)))
        .or_else(|| options.first().copied())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConversionFailure {
    Physical(ConversionError),
    InvalidBaseDigits { radix: u32 },
    BaseMagnitudeOutOfRange,
    IncompatibleUnitKinds,
}

impl std::fmt::Display for ConversionFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Physical(error) => std::fmt::Display::fmt(error, formatter),
            Self::InvalidBaseDigits { radix } => {
                write!(formatter, "Enter a valid base-{radix} integer")
            }
            Self::BaseMagnitudeOutOfRange => {
                formatter.write_str("Base conversion is limited to signed 64-bit values")
            }
            Self::IncompatibleUnitKinds => {
                write!(formatter, "Select units from the same conversion type")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum TargetValue {
    Physical {
        outcome: ConversionOutcome,
        display: String,
    },
    Base {
        display: String,
    },
}

impl TargetValue {
    pub fn display(&self) -> &str {
        match self {
            Self::Physical { display, .. } | Self::Base { display } => display,
        }
    }

    pub fn is_approximate(&self) -> bool {
        matches!(self, Self::Physical { outcome, .. } if outcome.is_approximate())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TargetResult {
    pub target: PanelUnit,
    pub value: Result<TargetValue, ConversionFailure>,
}

fn format_number(value: f64, preferences: &DisplayPreferences) -> Option<String> {
    if !value.is_finite() {
        return None;
    }
    match preferences.number_format {
        NumberFormat::Smart => crate::common::number_format::format_number(value),
        NumberFormat::Fixed => Some(format!("{:.*}", preferences.decimal_places as usize, value)),
        NumberFormat::Scientific => Some(format!(
            "{:.*e}",
            preferences.decimal_places as usize, value
        )),
    }
}

fn convert_base(input: &str, from: BaseUnit, to: BaseUnit) -> Result<String, ConversionFailure> {
    let trimmed = input.trim();
    let (outer_negative, remaining) = trimmed
        .strip_prefix('-')
        .map_or((false, trimmed), |rest| (true, rest));
    let parsed = match i64::from_str_radix(remaining, from.radix()) {
        Ok(parsed) => parsed,
        Err(error)
            if matches!(
                error.kind(),
                std::num::IntErrorKind::PosOverflow | std::num::IntErrorKind::NegOverflow
            ) =>
        {
            return Err(ConversionFailure::BaseMagnitudeOutOfRange);
        }
        Err(_) => {
            return Err(ConversionFailure::InvalidBaseDigits {
                radix: from.radix(),
            });
        }
    };
    let signed = if outer_negative {
        parsed
            .checked_neg()
            .ok_or(ConversionFailure::BaseMagnitudeOutOfRange)?
    } else {
        parsed
    };

    if signed < 0 {
        Ok(match to {
            BaseUnit::Decimal => signed.to_string(),
            BaseUnit::Hexadecimal => format!("{signed:x}"),
            BaseUnit::Binary => format!("{signed:b}"),
            BaseUnit::Octal => format!("{signed:o}"),
        })
    } else {
        Ok(crate::common::numeric_base::format_unsigned(
            signed as u128,
            to.numeric_base(),
        ))
    }
}

fn convert_target(
    input: &str,
    from: Option<PanelUnit>,
    target: PanelUnit,
    preferences: &DisplayPreferences,
) -> Result<TargetValue, ConversionFailure> {
    match (from, target) {
        (Some(PanelUnit::Physical(from)), PanelUnit::Physical(to)) => {
            let expression = format!("{} {} to {}", input.trim(), from.symbol(), to.symbol());
            let outcome = unit_conversion::evaluate_conversion(&expression)
                .map_err(ConversionFailure::Physical)?;
            let formatted = format_number(outcome.value, preferences).ok_or_else(|| {
                ConversionFailure::Physical(ConversionError::OutOfRange {
                    expression: expression.clone(),
                })
            })?;
            let display = if outcome.is_approximate() {
                format!("{formatted} {} (approx.)", to.symbol())
            } else {
                format!("{formatted} {}", to.symbol())
            };
            Ok(TargetValue::Physical { outcome, display })
        }
        (Some(PanelUnit::Base(from)), PanelUnit::Base(to)) => {
            let value = convert_base(input, from, to)?;
            let display = format!("{value} {}", to.label());
            Ok(TargetValue::Base { display })
        }
        _ => Err(ConversionFailure::IncompatibleUnitKinds),
    }
}

pub fn calculate_targets(
    input: &str,
    from: Option<PanelUnit>,
    targets: &[Option<PanelUnit>],
    preferences: &DisplayPreferences,
) -> Vec<TargetResult> {
    if input.trim().is_empty() {
        return Vec::new();
    }
    targets
        .iter()
        .flatten()
        .copied()
        .map(|target| TargetResult {
            target,
            value: convert_target(input, from, target, preferences),
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversionDraft {
    pub input: String,
    pub from_filter: String,
    pub to_filter: String,
    pub category: PanelCategory,
    pub from: Option<PanelUnit>,
    pub targets: Vec<Option<PanelUnit>>,
}

impl Default for ConversionDraft {
    fn default() -> Self {
        Self {
            input: String::new(),
            from_filter: String::new(),
            to_filter: String::new(),
            category: PanelCategory::Physical(Category::Length),
            from: None,
            targets: vec![None],
        }
    }
}

impl ConversionDraft {
    pub fn select_category(&mut self, category: PanelCategory) {
        if self.category != category {
            self.category = category;
            self.from = None;
            self.targets = vec![None];
            self.reconcile_selections();
        }
    }

    pub fn reconcile_selections(&mut self) {
        let from_options = filtered_units(self.category, &self.from_filter);
        let to_options = filtered_units(self.category, &self.to_filter);
        reconcile_selection_values(self.category, &from_options, &to_options, &mut self.from, &mut self.targets);
    }

    pub fn results(&self, preferences: &DisplayPreferences) -> Vec<TargetResult> {
        calculate_targets(&self.input, self.from, &self.targets, preferences)
    }

    pub fn add_target(&mut self) {
        if self.targets.len() < MAX_TARGETS {
            self.targets.push(next_target(self.category, &self.targets));
        }
    }

    pub fn remove_target(&mut self, index: usize) {
        if self.targets.len() > 1 && index < self.targets.len() {
            self.targets.remove(index);
        }
    }

    pub fn swap(&mut self, index: usize) {
        if let Some(target) = self.targets.get_mut(index) {
            std::mem::swap(&mut self.from, target);
        }
    }
}
