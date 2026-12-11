//! Pure geometry for the Dashboard editor's exact and nearest slot placement.
use super::config::{DashboardConfig, GridConfig, SlotConfig};
use super::widgets::WidgetRegistry;
use std::fmt::{self, Display, Formatter};

pub const GRID_DIMENSION_MAX: u8 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub row: i32,
    pub col: i32,
    pub row_span: u8,
    pub col_span: u8,
}

impl From<&SlotConfig> for Placement {
    fn from(slot: &SlotConfig) -> Self {
        Self {
            row: slot.row,
            col: slot.col,
            row_span: slot.row_span,
            col_span: slot.col_span,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementField {
    Row,
    Col,
    RowSpan,
    ColSpan,
}

impl PlacementField {
    pub fn bounds(self, grid: &GridConfig, placement: Placement) -> (i64, i64) {
        match self {
            Self::Row => (0, i64::from(grid.rows.max(1) - 1)),
            Self::Col => (0, i64::from(grid.cols.max(1) - 1)),
            Self::RowSpan => (1, i64::from(remaining(grid.rows, placement.row))),
            Self::ColSpan => (1, i64::from(remaining(grid.cols, placement.col))),
        }
    }
}

/// Commit the stock editor's proposal for a single numeric field.
pub fn propose_numeric_placement(
    grid: &GridConfig,
    mut placement: Placement,
    field: PlacementField,
    value: i64,
) -> Placement {
    let (min, max) = field.bounds(grid, placement);
    let value = value.clamp(min, max);
    match field {
        PlacementField::Row => placement.row = value as i32,
        PlacementField::Col => placement.col = value as i32,
        PlacementField::RowSpan => placement.row_span = value as u8,
        PlacementField::ColSpan => placement.col_span = value as u8,
    }
    match field {
        PlacementField::Row | PlacementField::Col => cap_placement(grid, placement),
        PlacementField::RowSpan | PlacementField::ColSpan => placement,
    }
}

fn remaining(dimension: u8, coordinate: i32) -> u8 {
    (i32::from(dimension.max(1)) - coordinate.max(0)).max(1) as u8
}

fn cap_placement(grid: &GridConfig, mut placement: Placement) -> Placement {
    placement.row = placement.row.clamp(0, i32::from(grid.rows.max(1) - 1));
    placement.col = placement.col.clamp(0, i32::from(grid.cols.max(1) - 1));
    placement.row_span = placement.row_span.min(remaining(grid.rows, placement.row));
    placement.col_span = placement.col_span.min(remaining(grid.cols, placement.col));
    placement
}

pub(crate) fn clamp_placement(grid: &GridConfig, mut placement: Placement) -> Placement {
    placement.row_span = placement.row_span.max(1);
    placement.col_span = placement.col_span.max(1);
    cap_placement(grid, placement)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementError {
    SlotChanged,
    EmptyGrid,
    OutsideGrid,
    Overlap,
    InvalidNeighbors,
    NoSpace,
}

impl Display for PlacementError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SlotChanged => "Dashboard slot changed",
            Self::EmptyGrid => "Dashboard grid must have rows and columns",
            Self::OutsideGrid => "Slot exceeds the configured grid bounds",
            Self::Overlap => "Slot overlaps another slot",
            Self::InvalidNeighbors => "layout has invalid slots",
            Self::NoSpace => "No free space for this span",
        })
    }
}

impl std::error::Error for PlacementError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementOutcome {
    Placed { changed: bool },
    Snapped { changed: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDirection {
    Horizontal,
    Vertical,
}

/// Greedily compact slots in configured order, trying each cell in row-major order.
pub(crate) fn compact_plan(
    config: &DashboardConfig,
    registry: &WidgetRegistry,
) -> Result<Vec<SlotConfig>, &'static str> {
    let rows = config.grid.rows.max(1);
    let cols = config.grid.cols.max(1);
    let mut planned = DashboardConfig {
        version: config.version,
        grid: config.grid.clone(),
        slots: Vec::with_capacity(config.slots.len()),
    };
    for slot in &config.slots {
        let mut candidate = slot.clone();
        let clamped = clamp_placement(&config.grid, Placement::from(slot));
        candidate.row_span = clamped.row_span;
        candidate.col_span = clamped.col_span;
        let mut found = false;
        'cells: for row in 0..rows {
            for col in 0..cols {
                candidate.row = i32::from(row);
                candidate.col = i32::from(col);
                planned.slots.push(candidate.clone());
                let (normalized, warnings) = super::layout::normalize_slots(&planned, registry);
                if normalized.len() == planned.slots.len()
                    && warnings.iter().all(|w| !w.contains("overlaps") && !w.contains("outside"))
                {
                    found = true;
                    break 'cells;
                }
                planned.slots.pop();
            }
        }
        if !found {
            return Err("Failed to compact layout without collisions");
        }
    }
    Ok(planned.slots)
}

/// Divide the slot's chosen axis, giving the appended Weather Site the odd remainder.
pub(crate) fn split_plan(
    slot: &SlotConfig,
    direction: SplitDirection,
) -> Result<(SlotConfig, SlotConfig), &'static str> {
    let mut primary = slot.clone();
    let mut appended = SlotConfig::with_widget("weather_site", slot.row, slot.col);
    match direction {
        SplitDirection::Horizontal => {
            if slot.row_span <= 1 {
                return Err("Selected slot cannot be split horizontally.");
            }
            primary.row_span = slot.row_span / 2;
            appended.row = slot.row.checked_add(i32::from(primary.row_span))
                .ok_or("Slot exceeds the configured grid bounds")?;
            appended.row_span = slot.row_span - primary.row_span;
            appended.col_span = slot.col_span;
        }
        SplitDirection::Vertical => {
            if slot.col_span <= 1 {
                return Err("Selected slot cannot be split vertically.");
            }
            primary.col_span = slot.col_span / 2;
            appended.col = slot.col.checked_add(i32::from(primary.col_span))
                .ok_or("Slot exceeds the configured grid bounds")?;
            appended.col_span = slot.col_span - primary.col_span;
            appended.row_span = slot.row_span;
        }
    }
    Ok((primary, appended))
}

impl PlacementOutcome {
    pub fn changed(self) -> bool {
        match self {
            Self::Placed { changed } | Self::Snapped { changed } => changed,
        }
    }
}

impl Placement {
    pub(crate) fn write_to(self, slot: &mut SlotConfig) {
        slot.row = self.row;
        slot.col = self.col;
        slot.row_span = self.row_span;
        slot.col_span = self.col_span;
    }

    fn cells(self, rows: usize, cols: usize) -> Option<(usize, usize, usize, usize)> {
        let row = usize::try_from(self.row).ok()?;
        let col = usize::try_from(self.col).ok()?;
        let end_row = row.checked_add(self.row_span.into())?;
        let end_col = col.checked_add(self.col_span.into())?;
        (row < end_row && col < end_col && end_row <= rows && end_col <= cols)
            .then_some((row, col, end_row, end_col))
    }

    fn clipped_cells(self, rows: usize, cols: usize) -> Option<(usize, usize, usize, usize)> {
        let row = usize::try_from(self.row).ok()?;
        let col = usize::try_from(self.col).ok()?;
        if row >= rows || col >= cols {
            return None;
        }
        let end_row = row + usize::from(self.row_span.max(1)).min(rows - row);
        let end_col = col + usize::from(self.col_span.max(1)).min(cols - col);
        Some((row, col, end_row, end_col))
    }
}

fn occupied(
    rows: usize,
    cols: usize,
    neighbors: impl IntoIterator<Item = Placement>,
) -> Result<Vec<Vec<bool>>, PlacementError> {
    let mut occupied = vec![vec![false; cols]; rows];
    for mut other in neighbors {
        // A serialized zero span has always covered one cell in egui.
        other.row_span = other.row_span.max(1);
        other.col_span = other.col_span.max(1);
        let (r, c, end_r, end_c) = other
            .cells(rows, cols)
            .ok_or(PlacementError::InvalidNeighbors)?;
        for line in &mut occupied[r..end_r] {
            for cell in &mut line[c..end_c] {
                if *cell {
                    return Err(PlacementError::InvalidNeighbors);
                }
                *cell = true;
            }
        }
    }
    Ok(occupied)
}

fn free(occupied: &[Vec<bool>], row: usize, col: usize, end_row: usize, end_col: usize) -> bool {
    occupied[row..end_row]
        .iter()
        .all(|line| line[col..end_col].iter().all(|cell| !cell))
}

pub(crate) fn check_exact(
    grid: &GridConfig,
    proposed: Placement,
    neighbors: impl IntoIterator<Item = Placement>,
) -> Result<(), PlacementError> {
    let rows = usize::from(grid.rows);
    let cols = usize::from(grid.cols);
    let (row, col, end_row, end_col) = proposed
        .cells(rows, cols)
        .ok_or(PlacementError::OutsideGrid)?;
    // The stock exact phase only tests the proposed cells against the clipped
    // union. Unrelated neighbors are adjudicated by registry normalization.
    let overlaps = neighbors
        .into_iter()
        .filter_map(|other| other.clipped_cells(rows, cols))
        .any(|(other_row, other_col, other_end_row, other_end_col)| {
            row < other_end_row && other_row < end_row && col < other_end_col && other_col < end_col
        });
    if overlaps {
        Err(PlacementError::Overlap)
    } else {
        Ok(())
    }
}

pub(crate) fn normalization_rejection(
    config: &DashboardConfig,
    registry: &WidgetRegistry,
) -> Option<String> {
    let (_, warnings) = super::layout::normalize_slots(config, registry);
    warnings.into_iter().find(|warning| {
        warning.contains("overlaps")
            || warning.contains("outside")
            || warning.contains("negative position")
    })
}

/// Find the same fit chosen by the stock editor. Only the proposed slot is
/// clamped. An invalid neighbor prevents auto-placement instead of being
/// silently moved, clipped, or ignored.
pub fn nearest_fit(
    grid: &GridConfig,
    preferred: Placement,
    neighbors: impl IntoIterator<Item = Placement>,
) -> Result<Placement, PlacementError> {
    let rows = usize::from(grid.rows.max(1));
    let cols = usize::from(grid.cols.max(1));
    let preferred_row = preferred.row.clamp(0, rows as i32 - 1) as usize;
    let preferred_col = preferred.col.clamp(0, cols as i32 - 1) as usize;
    let row_span = usize::from(preferred.row_span.max(1)).min(rows - preferred_row);
    let col_span = usize::from(preferred.col_span.max(1)).min(cols - preferred_col);
    let occupied = occupied(rows, cols, neighbors)?;
    let mut best = None;
    for row in 0..=rows - row_span {
        for col in 0..=cols - col_span {
            if free(&occupied, row, col, row + row_span, col + col_span) {
                let candidate = (
                    preferred_row.abs_diff(row) + preferred_col.abs_diff(col),
                    row,
                    col,
                );
                if best.is_none_or(|current| candidate < current) {
                    best = Some(candidate);
                }
            }
        }
    }
    let (_, row, col) = best.ok_or(PlacementError::NoSpace)?;
    Ok(Placement {
        row: row as i32,
        col: col as i32,
        row_span: row_span as u8,
        col_span: col_span as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::{GridConfig, Placement, PlacementError, PlacementField, nearest_fit, propose_numeric_placement};

    fn cell(row: i32, col: i32) -> Placement {
        Placement {
            row,
            col,
            row_span: 1,
            col_span: 1,
        }
    }

    #[test]
    fn dashboard_numeric_placement_matches_stock_axis_and_span_constraints() {
        let grid = GridConfig { rows: 4, cols: 5 };
        let legacy = Placement { row: 1, col: 20, row_span: 3, col_span: 0 };
        assert_eq!(
            propose_numeric_placement(&grid, legacy, PlacementField::Row, i64::MAX),
            Placement { row: 3, col: 4, row_span: 1, col_span: 0 },
        );
        assert_eq!(
            propose_numeric_placement(&grid, legacy, PlacementField::Col, i64::MIN),
            Placement { col: 0, ..legacy },
        );
        assert_eq!(PlacementField::RowSpan.bounds(&grid, legacy), (1, 3));
        assert_eq!(
            propose_numeric_placement(&grid, legacy, PlacementField::RowSpan, 0),
            Placement { row_span: 1, ..legacy },
        );
        assert_eq!(
            propose_numeric_placement(&grid, legacy, PlacementField::ColSpan, 8),
            Placement { col_span: 1, ..legacy },
        );
    }

    #[test]
    fn dashboard_nearest_fit_keeps_stock_row_then_column_ties() {
        let grid = GridConfig { rows: 3, cols: 3 };
        assert_eq!(nearest_fit(&grid, cell(1, 1), [cell(1, 1)]), Ok(cell(0, 1)));
        assert_eq!(
            nearest_fit(&grid, cell(1, 1), [cell(1, 1), cell(0, 1)]),
            Ok(cell(1, 0))
        );
        let preferred_edge = Placement {
            row: 20,
            col: -4,
            row_span: 2,
            col_span: 2,
        };
        assert_eq!(
            nearest_fit(&grid, preferred_edge, [cell(2, 0)]),
            Ok(Placement {
                row: 1,
                col: 0,
                row_span: 1,
                col_span: 2
            }),
        );
    }

    #[test]
    fn dashboard_nearest_fit_neither_clips_nor_repairs_neighbors() {
        let grid = GridConfig { rows: 2, cols: 2 };
        let overlong = Placement {
            row_span: 2,
            ..cell(1, 0)
        };
        assert_eq!(
            nearest_fit(&grid, cell(0, 0), [overlong]),
            Err(PlacementError::InvalidNeighbors)
        );
        assert_eq!(
            nearest_fit(&grid, cell(0, 0), [cell(1, 1), cell(1, 1)]),
            Err(PlacementError::InvalidNeighbors)
        );
        let full = Placement {
            row_span: 2,
            col_span: 2,
            ..cell(0, 0)
        };
        assert_eq!(
            nearest_fit(&grid, full, [cell(1, 1)]),
            Err(PlacementError::NoSpace)
        );
    }
}
