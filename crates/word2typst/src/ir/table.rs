//! Table structure, classification enums, and precomputed layout hints.

use std::fmt;

use serde::Serialize;

use super::block::Block;
use super::style::{BorderEdges, BorderSide, CellMargins, HAlign, VAlign};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableBorderStyle {
    FullGrid,
    ThreeLine,
    HorizontalOnly,
    Borderless,
    Custom,
    Default,
}

impl TableBorderStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FullGrid => "full_grid",
            Self::ThreeLine => "three_line",
            Self::HorizontalOnly => "horizontal_only",
            Self::Borderless => "borderless",
            Self::Custom => "custom",
            Self::Default => "default",
        }
    }
}

impl fmt::Display for TableBorderStyle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TableRole {
    DataTable,
    ThreeLineTable,
    LayoutGrid,
    CalloutBox,
}

impl TableRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DataTable => "data_table",
            Self::ThreeLineTable => "three_line_table",
            Self::LayoutGrid => "layout_grid",
            Self::CalloutBox => "callout_box",
        }
    }
}

impl fmt::Display for TableRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CellAlign {
    pub h: Option<HAlign>,
    pub v: Option<VAlign>,
}

#[derive(Debug, Default, Clone)]
pub struct TableLayoutHints {
    pub dominant_border: Option<BorderSide>,
    pub col_aligns: Vec<CellAlign>,
    pub resolved_margins: Option<CellMargins>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableBlock {
    pub col_widths_pt: Vec<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_width_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<HAlign>,
    pub header_row_count: usize,
    pub border_style: TableBorderStyle,
    pub table_role: TableRole,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_borders: Option<BorderEdges>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_margins: Option<CellMargins>,
    #[serde(skip_serializing)]
    pub has_tbl_style: bool,
    #[serde(skip_serializing)]
    pub layout_hints: TableLayoutHints,
    pub rows: Vec<TableRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableRow {
    pub is_header: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_pt: Option<f32>,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableCell {
    pub colspan: usize,
    pub rowspan: usize,
    pub covered: bool, // true when absorbed by an upper cell's rowspan
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h_align: Option<HAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v_align: Option<VAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub borders: Option<BorderEdges>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margins: Option<CellMargins>,
    pub blocks: Vec<Block>,
}
