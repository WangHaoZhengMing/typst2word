//! Page section geometry, headers, and footers.

use std::fmt;

use serde::{Serialize, Serializer};

use super::block::Block;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    Portrait,
    Landscape,
}

impl Orientation {
    pub fn from_raw(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "portrait" => Some(Self::Portrait),
            "landscape" => Some(Self::Landscape),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Portrait => "portrait",
            Self::Landscape => "landscape",
        }
    }
}

impl fmt::Display for Orientation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeaderFooterVariant {
    Default,
    First,
    Even,
    Other(String),
}

impl HeaderFooterVariant {
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim() {
            "default" | "" => Self::Default,
            "first" => Self::First,
            "even" => Self::Even,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Default => "default",
            Self::First => "first",
            Self::Even => "even",
            Self::Other(s) => s.as_str(),
        }
    }
}

impl fmt::Display for HeaderFooterVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for HeaderFooterVariant {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SectionSetup {
    pub index: usize,
    pub width_pt: f32,
    pub height_pt: f32,
    pub orientation: Orientation,
    pub margin_top_pt: f32,
    pub margin_bottom_pt: f32,
    pub margin_left_pt: f32,
    pub margin_right_pt: f32,
    pub header_pt: f32,
    pub footer_pt: f32,
    pub columns: u32,
    pub column_space_pt: Option<f32>,
    pub different_first_page: bool,
    pub headers: Vec<HeaderFooter>,
    pub footers: Vec<HeaderFooter>,
}

impl Default for SectionSetup {
    fn default() -> Self {
        // Default A4 with Word standard margins (1 in top/bottom, 1.25 in left/right)
        Self {
            index: 1,
            width_pt: 595.3,
            height_pt: 841.9,
            orientation: Orientation::Portrait,
            margin_top_pt: 72.0,
            margin_bottom_pt: 72.0,
            margin_left_pt: 90.0,
            margin_right_pt: 90.0,
            header_pt: 42.55,
            footer_pt: 49.6,
            columns: 1,
            column_space_pt: None,
            different_first_page: false,
            headers: Vec::new(),
            footers: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct HeaderFooter {
    pub variant: HeaderFooterVariant,
    pub text_summary: String,
    pub has_page_number: bool,
    pub has_total_pages: bool,
    pub blocks: Vec<Block>,
}
