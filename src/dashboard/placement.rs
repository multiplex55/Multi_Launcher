//! Pure geometry for the Dashboard editor's exact and nearest slot placement.
use super::config::{GridConfig, SlotConfig};
use std::fmt::{self, Display, Formatter};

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

impl PlacementOutcome {
    pub fn changed(self) -> bool {
        match self {
            Self::Placed { changed } | Self::Snapped { changed } => changed,
        }
    }
}

impl Placement {
    fn cells(self, rows: usize, cols: usize) -> Option<(usize, usize, usize, usize)> {
        let row = usize::try_from(self.row).ok()?;
        let col = usize::try_from(self.col).ok()?;
        let end_row = row.checked_add(self.row_span.into())?;
        let end_col = col.checked_add(self.col_span.into())?;
        (row < end_row && col < end_col && end_row <= rows && end_col <= cols)
            .then_some((row, col, end_row, end_col))
    }

    /// Saved untouched slots have a legacy clipped extent during normal
    /// layout validation. Stock auto-placement deliberately checks raw spans.
    pub(crate) fn clipped_legacy(self, grid: &GridConfig) -> Self {
        let max_rows = i32::from(grid.rows)
            .checked_sub(self.row)
            .filter(|rows| *rows > 0);
        let max_cols = i32::from(grid.cols)
            .checked_sub(self.col)
            .filter(|cols| *cols > 0);
        Self {
            row_span: max_rows.map_or(self.row_span, |size| {
                self.row_span.max(1).min(size.min(255) as u8)
            }),
            col_span: max_cols.map_or(self.col_span, |size| {
                self.col_span.max(1).min(size.min(255) as u8)
            }),
            ..self
        }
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
    let occupied = occupied(rows, cols, neighbors)?;
    if free(&occupied, row, col, end_row, end_col) {
        Ok(())
    } else {
        Err(PlacementError::Overlap)
    }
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
    use super::{GridConfig, Placement, PlacementError, nearest_fit};

    fn cell(row: i32, col: i32) -> Placement {
        Placement {
            row,
            col,
            row_span: 1,
            col_span: 1,
        }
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
