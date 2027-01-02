//! List items for `list` / `enum` / `terms`.

use serde::{Deserialize, Serialize};

use super::{BlockNode, HAlignIr, InlineNode, TextRunIr};

/// Bullet list item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListItemIr {
    pub marker: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marker_runs: Vec<TextRunIr>,
    pub blocks: Vec<BlockNode>,
}

/// Numbered list item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumItemIr {
    pub number: Option<u64>,
    pub marker_text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marker_runs: Vec<TextRunIr>,
    /// Alignment of the label within the shared marker column.
    #[serde(default)]
    pub marker_align: HAlignIr,
    /// Extra leading space for a narrower label within the marker column.
    #[serde(default)]
    pub marker_offset_pt: f64,
    pub blocks: Vec<BlockNode>,
}

impl EnumItemIr {
    pub fn widen_marker_column(&mut self, extra_pt: f64) {
        self.marker_offset_pt += extra_pt
            * match self.marker_align {
                HAlignIr::Right => 1.0,
                HAlignIr::Center => 0.5,
                _ => 0.0,
            };
    }
}

/// Term / definition list item.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TermItemIr {
    pub term: Vec<InlineNode>,
    pub description: Vec<BlockNode>,
}
