//! Lightweight normalized view over Typst's `CellGrid` (handling `has_gutter` coordinate
//! expansion, pre-resolved column/row gutters, header/footer ranges, and kept-row filtering).

use std::ops::Range;

use typst::layout::Sizing;
use typst::layout::grid::resolve::{CellGrid, Entry};

use super::CellNodeMap;
use crate::ExtractorContext;

pub(super) struct GridView<'a> {
    pub(super) grid: &'a CellGrid,
    pub(super) num_cols: usize,
    pub(super) num_rows: usize,
    pub(super) factor: usize,
    pub(super) col_gutters_abs_pt: Vec<f64>,
    pub(super) col_gutters_fr: Vec<f64>,
    pub(super) row_gutters_pt: Vec<f64>,
}

impl<'a> GridView<'a> {
    pub(super) fn new(
        grid: &'a CellGrid,
        avail_w_pt: f64,
        avail_h_pt: f64,
        base_font_pt: f64,
    ) -> Option<Self> {
        let num_cols = grid.non_gutter_column_count();
        let num_rows = grid.non_gutter_row_count();
        if num_cols == 0 || num_rows == 0 {
            return None;
        }
        let factor = if grid.has_gutter { 2 } else { 1 };

        let num_col_gutters = num_cols.saturating_sub(1);
        let mut col_gutters_abs_pt = vec![0.0_f64; num_col_gutters];
        let mut col_gutters_fr = vec![0.0_f64; num_col_gutters];
        if grid.has_gutter {
            for x in 0..num_col_gutters {
                match grid.cols.get(x * 2 + 1) {
                    Some(Sizing::Rel(rel)) => {
                        let abs_pt = ExtractorContext::resolve_length_pt(rel.abs, base_font_pt);
                        col_gutters_abs_pt[x] = abs_pt + rel.rel.get() * avail_w_pt;
                    }
                    Some(Sizing::Fr(fr)) => {
                        col_gutters_fr[x] = fr.get().max(0.0);
                    }
                    _ => {}
                }
            }
        }

        let num_row_gutters = num_rows.saturating_sub(1);
        let mut row_gutters_pt = vec![0.0_f64; num_row_gutters];
        if grid.has_gutter {
            for (y, slot) in row_gutters_pt.iter_mut().enumerate() {
                if let Some(Sizing::Rel(rel)) = grid.rows.get(y * 2 + 1) {
                    let abs_pt = ExtractorContext::resolve_length_pt(rel.abs, base_font_pt);
                    let pct_pt = if avail_h_pt.is_finite() && avail_h_pt > 0.0 {
                        rel.rel.get() * avail_h_pt
                    } else {
                        0.0
                    };
                    *slot = (abs_pt + pct_pt).max(0.0);
                }
            }
        }

        Some(Self {
            grid,
            num_cols,
            num_rows,
            factor,
            col_gutters_abs_pt,
            col_gutters_fr,
            row_gutters_pt,
        })
    }

    #[inline]
    pub(super) fn has_gutter(&self) -> bool {
        self.grid.has_gutter
    }

    #[inline]
    pub(super) fn col_track(&self, x: usize) -> Option<&Sizing> {
        self.grid.cols.get(x * self.factor)
    }

    #[inline]
    pub(super) fn row_track(&self, y: usize) -> Option<&Sizing> {
        self.grid.rows.get(y * self.factor)
    }

    #[inline]
    pub(super) fn entry(&self, x: usize, y: usize) -> Option<&Entry> {
        self.grid.entry(x * self.factor, y * self.factor)
    }

    /// Signed column gutter right after non-gutter column `x` (0.0 if `x` is the last column
    /// or the grid has no gutter).
    #[inline]
    pub(super) fn signed_col_gutter_after(&self, x: usize) -> f64 {
        self.col_gutters_abs_pt.get(x).copied().unwrap_or(0.0)
    }

    /// Non-negative column gutter right after non-gutter column `x`.
    #[inline]
    pub(super) fn positive_col_gutter_after(&self, x: usize) -> f64 {
        self.signed_col_gutter_after(x).max(0.0)
    }

    /// Non-negative row gutter right after non-gutter row `y`.
    #[inline]
    pub(super) fn row_gutter_after(&self, y: usize) -> f64 {
        self.row_gutters_pt.get(y).copied().unwrap_or(0.0)
    }

    /// Distinguish actual header ranges from data between two header groups.
    pub(super) fn header_at(&self, y: usize) -> Option<bool> {
        let raw_y = y * self.factor;
        let headers = &self.grid.headers;
        headers
            .get(headers.partition_point(|h| h.range.end <= raw_y))
            .filter(|h| h.range.contains(&raw_y))
            .map(|h| h.repeated && !h.short_lived)
    }

    pub(super) fn footer_row_range(&self) -> Option<Range<usize>> {
        self.grid
            .footer
            .as_ref()
            .map(|f| (f.start / self.factor)..f.end.div_ceil(self.factor))
    }

    /// Filter out rows that were not laid out in this fragment (e.g. a table split across
    /// Word sections where trailing rows spilled onto the next section/page), while preserving
    /// rows that either have at least one laid-out cell in `cell_nodes_map` OR are pure
    /// `Entry::Merged` continuations of an already-kept row's `rowspan`.
    pub(super) fn compute_kept_rows(&self, cell_nodes_map: &CellNodeMap) -> Vec<usize> {
        if cell_nodes_map.is_empty() {
            return (0..self.num_rows).collect();
        }
        let mut kept = Vec::with_capacity(self.num_rows);
        let mut row_present = vec![false; self.num_rows];
        for y in 0..self.num_rows {
            let has_laid_out_cell =
                (0..self.num_cols).any(|x| cell_nodes_map.contains_key(&(x, y)));
            if has_laid_out_cell {
                row_present[y] = true;
                kept.push(y);
                continue;
            }
            let raw_y = y * self.factor;
            let has_own_cell = (0..self.num_cols)
                .any(|x| matches!(self.grid.entry(x * self.factor, raw_y), Some(Entry::Cell(_))));
            let covered_by_kept_rowspan = !has_own_cell
                && (0..self.num_cols).any(|x| {
                    self.grid
                        .parent_cell_position(x * self.factor, raw_y)
                        .is_some_and(|p| {
                            let py = p.y / self.factor;
                            py < y && row_present[py]
                        })
                });
            if covered_by_kept_rowspan {
                row_present[y] = true;
                kept.push(y);
            }
        }
        kept
    }
}
