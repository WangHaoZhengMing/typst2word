//! Microsoft Word Table & Cell Padding Model (`TableCellRole`, `WordCellMarginsDxa`).
//!
//! Models `<w:tcMar>` cell padding compensations aligned to Word's line-box internal leading.

use serde::{Deserialize, Serialize};

use crate::units::pt_to_dxa;

/// Semantic role of a table cell in WordprocessingML, determining `<w:tcMar>` padding compensation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableCellRole {
    /// A single-cell `#block(fill: ..., stroke: ...)` styled container table.
    StyledContainer,
    /// Framed paragraphs with explicit line boxes already include their leading.
    FixedLineContainer,
    /// A semantic data table cell (`#table(...)`).
    ///
    /// When `has_explicit_text_edge` is true, the cell's text sets explicit `text(top-edge: ...)`
    /// whose calibrated `w:line` already matches Typst's exact line-box height, so `inset` must
    /// not be trimmed for uncalibrated Word single-line internal leading.
    SemanticTable {
        has_list: bool,
        has_explicit_text_edge: bool,
    },
    /// A layout grid cell (`#grid(...)`).
    LayoutGrid { has_list: bool },
}

impl TableCellRole {
    /// Vertical leading trim (`pt`) subtracted from `inset_top_pt` to compensate for Word's
    /// built-in line-box internal leading.
    #[inline]
    pub const fn vertical_top_trim_pt(self, inset_top_pt: f64) -> f64 {
        match self {
            Self::StyledContainer if inset_top_pt > 0.5 => -1.5,
            Self::StyledContainer | Self::FixedLineContainer => 0.0,
            Self::SemanticTable { has_list: true, .. } | Self::LayoutGrid { has_list: true } => 3.8,
            Self::SemanticTable {
                has_list: false,
                has_explicit_text_edge: true,
            } => 0.0,
            Self::SemanticTable {
                has_list: false,
                has_explicit_text_edge: false,
            } => 0.6,
            Self::LayoutGrid { has_list: false } => 2.1,
        }
    }

    /// Solved bottom cell margin in `dxa`.
    #[inline]
    pub fn resolve_bottom_dxa(self, inset_top_pt: f64, inset_bottom_pt: f64) -> i64 {
        match (self, inset_bottom_pt > 0.5) {
            (Self::StyledContainer, true) => pt_to_dxa((inset_bottom_pt - 1.0).max(0.0)),
            (Self::StyledContainer, false) => 0,
            (
                Self::SemanticTable {
                    has_list: false,
                    has_explicit_text_edge: true,
                },
                _,
            ) => pt_to_dxa(inset_bottom_pt.max(0.0)),
            (
                Self::SemanticTable {
                    has_list: false,
                    has_explicit_text_edge: false,
                },
                _,
            ) => pt_to_dxa((inset_bottom_pt - 5.4).max(0.0)),
            (Self::LayoutGrid { has_list: false }, _) => {
                let top_absorbed_pt = inset_top_pt.clamp(0.0, 2.1);
                let rem_trim_pt = 4.2 - top_absorbed_pt;
                pt_to_dxa((inset_bottom_pt - rem_trim_pt).max(0.0))
            }
            (role, _) => {
                let v_sub = role.vertical_top_trim_pt(inset_top_pt);
                pt_to_dxa((inset_bottom_pt - v_sub).max(0.0))
            }
        }
    }

    /// Solved `(left_pt, right_pt)` horizontal cell padding in points.
    #[inline]
    pub fn resolve_horizontal_pt(self, inset_left_pt: f64, inset_right_pt: f64) -> (f64, f64) {
        match self {
            Self::StyledContainer => (inset_left_pt.max(0.0), inset_right_pt + 3.0),
            Self::SemanticTable { .. } => (
                (inset_left_pt - 0.2).max(0.0),
                (inset_right_pt - 0.2).max(0.0),
            ),
            Self::LayoutGrid { .. } | Self::FixedLineContainer => {
                (inset_left_pt.max(0.0), inset_right_pt.max(0.0))
            }
        }
    }
}

/// Solved `<w:tcMar>` cell padding in `dxa`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WordCellMarginsDxa {
    pub top_dxa: i64,
    pub bottom_dxa: i64,
    pub left_dxa: i64,
    pub right_dxa: i64,
}

impl WordCellMarginsDxa {
    /// Declaratively solve `<w:tcMar>` from Typst's `inset` (in `pt`) and a [`TableCellRole`].
    #[inline]
    pub fn solve(
        inset_top_pt: f64,
        inset_bottom_pt: f64,
        inset_left_pt: f64,
        inset_right_pt: f64,
        role: TableCellRole,
    ) -> Self {
        let v_sub = role.vertical_top_trim_pt(inset_top_pt);
        let top_dxa = pt_to_dxa((inset_top_pt - v_sub).max(0.0));
        let bottom_dxa = role.resolve_bottom_dxa(inset_top_pt, inset_bottom_pt);
        let (left_pt, right_pt) = role.resolve_horizontal_pt(inset_left_pt, inset_right_pt);

        Self {
            top_dxa,
            bottom_dxa,
            left_dxa: pt_to_dxa(left_pt),
            right_dxa: pt_to_dxa(right_pt),
        }
    }

    /// Solve `<w:tcMar>` in row context, zeroing vertical padding on exact-height rows and on
    /// vertically-centered cells inside explicit-height rows, while restoring Word's visual
    /// bottom breathing room (`+70 dxa`) on unfixed final rows of semantic tables.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    pub fn solve_for_row_with_valign(
        inset_top_pt: f64,
        inset_bottom_pt: f64,
        inset_left_pt: f64,
        inset_right_pt: f64,
        role: TableCellRole,
        is_exact_height: bool,
        has_explicit_row_height: bool,
        valign: crate::model::VAlignIr,
        is_last_row: bool,
    ) -> Self {
        let mut margins = Self::solve(
            inset_top_pt,
            inset_bottom_pt,
            inset_left_pt,
            inset_right_pt,
            role,
        );
        if is_exact_height
            || (has_explicit_row_height && valign == crate::model::VAlignIr::Center)
        {
            margins.top_dxa = 0;
            margins.bottom_dxa = 0;
        } else if has_explicit_row_height && role == TableCellRole::StyledContainer {
            // A sized frame already accounts for the first baseline at lowering.
            margins.top_dxa = pt_to_dxa(inset_top_pt.max(0.0));
            margins.bottom_dxa = pt_to_dxa(inset_bottom_pt.max(0.0));
        } else if matches!(role, TableCellRole::SemanticTable { .. })
            && is_last_row
            && inset_bottom_pt >= 2.5
        {
            margins.bottom_dxa += 70;
        }
        margins
    }

    /// Solve `<w:tcMar>` in row context.
    #[inline]
    pub fn solve_for_row(
        inset_top_pt: f64,
        inset_bottom_pt: f64,
        inset_left_pt: f64,
        inset_right_pt: f64,
        role: TableCellRole,
        is_exact_height: bool,
        is_last_row: bool,
    ) -> Self {
        Self::solve_for_row_with_valign(
            inset_top_pt,
            inset_bottom_pt,
            inset_left_pt,
            inset_right_pt,
            role,
            is_exact_height,
            false,
            crate::model::VAlignIr::Top,
            is_last_row,
        )
    }
}
