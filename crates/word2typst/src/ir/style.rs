//! Typed typography, paragraph, border, and style catalog models.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Serialize, Serializer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HAlign {
    Left,
    Center,
    Right,
    Justify,
}

impl HAlign {
    pub fn from_word_jc(raw: &str) -> Option<Self> {
        match raw.trim() {
            "left" | "start" => Some(Self::Left),
            "center" => Some(Self::Center),
            "right" | "end" => Some(Self::Right),
            "both" | "distribute" | "justify" => Some(Self::Justify),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "justify",
        }
    }
}

impl fmt::Display for HAlign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VAlign {
    Top,
    Center,
    Bottom,
}

impl VAlign {
    pub fn from_word_valign(raw: &str) -> Option<Self> {
        match raw.trim() {
            "top" => Some(Self::Top),
            "center" => Some(Self::Center),
            "bottom" => Some(Self::Bottom),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Center => "center",
            Self::Bottom => "bottom",
        }
    }
}

impl fmt::Display for VAlign {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VertAlign {
    Baseline,
    Superscript,
    Subscript,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct RunStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_ascii: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_east_asia: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub small_caps: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vert_align: Option<VertAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading_hex: Option<String>,
}

impl RunStyle {
    pub fn overlay(&mut self, other: &RunStyle) {
        if other.font_ascii.is_some() {
            self.font_ascii = other.font_ascii.clone();
        }
        if other.font_east_asia.is_some() {
            self.font_east_asia = other.font_east_asia.clone();
        }
        if other.size_pt.is_some() {
            self.size_pt = other.size_pt;
        }
        if other.bold.is_some() {
            self.bold = other.bold;
        }
        if other.italic.is_some() {
            self.italic = other.italic;
        }
        if other.underline.is_some() {
            self.underline = other.underline;
        }
        if other.strike.is_some() {
            self.strike = other.strike;
        }
        if other.small_caps.is_some() {
            self.small_caps = other.small_caps;
        }
        if other.vert_align.is_some() {
            self.vert_align = other.vert_align;
        }
        if other.color_hex.is_some() {
            self.color_hex = other.color_hex.clone();
        }
        if other.highlight.is_some() {
            self.highlight = other.highlight.clone();
        }
        if other.shading_hex.is_some() {
            self.shading_hex = other.shading_hex.clone();
        }
    }

    pub fn effective_fonts(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(a) = &self.font_ascii
            && !a.is_empty()
        {
            out.push(a.clone());
        }
        if let Some(ea) = &self.font_east_asia
            && !ea.is_empty()
            && !out.iter().any(|x| x.eq_ignore_ascii_case(ea))
        {
            out.push(ea.clone());
        }
        out
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct ParaStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<HAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_before_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub space_after_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_spacing_mult: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_spacing_exact_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_line_indent_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_line_chars: Option<f32>, // e.g., 2.0 chars (Word w:firstLineChars="200")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_indent_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_indent_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hanging_indent_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline_level: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_ilvl: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_next: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_break_before: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shading_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_bottom_border: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_box_border: Option<bool>,
}

impl ParaStyle {
    pub fn overlay(&mut self, other: &ParaStyle) {
        if other.align.is_some() {
            self.align = other.align;
        }
        if other.space_before_pt.is_some() {
            self.space_before_pt = other.space_before_pt;
        }
        if other.space_after_pt.is_some() {
            self.space_after_pt = other.space_after_pt;
        }
        if other.line_spacing_mult.is_some() {
            self.line_spacing_mult = other.line_spacing_mult;
        }
        if other.line_spacing_exact_pt.is_some() {
            self.line_spacing_exact_pt = other.line_spacing_exact_pt;
        }
        if other.first_line_indent_pt.is_some() {
            self.first_line_indent_pt = other.first_line_indent_pt;
        }
        if other.first_line_chars.is_some() {
            self.first_line_chars = other.first_line_chars;
        }
        if other.left_indent_pt.is_some() {
            self.left_indent_pt = other.left_indent_pt;
        }
        if other.right_indent_pt.is_some() {
            self.right_indent_pt = other.right_indent_pt;
        }
        if other.hanging_indent_pt.is_some() {
            self.hanging_indent_pt = other.hanging_indent_pt;
        }
        if other.outline_level.is_some() {
            self.outline_level = other.outline_level;
        }
        if other.num_id.is_some() {
            self.num_id = other.num_id.clone();
        }
        if other.num_ilvl.is_some() {
            self.num_ilvl = other.num_ilvl;
        }
        if other.keep_next.is_some() {
            self.keep_next = other.keep_next;
        }
        if other.page_break_before.is_some() {
            self.page_break_before = other.page_break_before;
        }
        if other.shading_hex.is_some() {
            self.shading_hex = other.shading_hex.clone();
        }
        if other.has_bottom_border.is_some() {
            self.has_bottom_border = other.has_bottom_border;
        }
        if other.has_box_border.is_some() {
            self.has_box_border = other.has_box_border;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BorderStyleKind {
    None,
    Single,
    Dashed,
    DashSmallGap,
    Dotted,
    Double,
    Other(String),
}

impl BorderStyleKind {
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim() {
            "" | "none" | "nil" => Self::None,
            "single" => Self::Single,
            "dashed" => Self::Dashed,
            "dashSmallGap" => Self::DashSmallGap,
            "dotted" => Self::Dotted,
            "double" => Self::Double,
            other => Self::Other(other.to_string()),
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::None => "none",
            Self::Single => "single",
            Self::Dashed => "dashed",
            Self::DashSmallGap => "dashSmallGap",
            Self::Dotted => "dotted",
            Self::Double => "double",
            Self::Other(s) => s.as_str(),
        }
    }
}

impl Serialize for BorderStyleKind {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BorderSide {
    pub style: BorderStyleKind,
    pub width_pt: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_hex: Option<String>,
}

impl BorderSide {
    pub fn is_visible(&self) -> bool {
        !matches!(self.style, BorderStyleKind::None) && self.width_pt > 0.0
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct BorderEdges {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top: Option<BorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom: Option<BorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<BorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<BorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inside_h: Option<BorderSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inside_v: Option<BorderSide>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct CellMargins {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bottom_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left_pt: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right_pt: Option<f32>,
}

/// Pre-resolved style summary exported by the OOXML layer so `analyze/` remains XML-free.
#[derive(Debug, Clone)]
pub struct ResolvedStyleDef {
    pub id: String,
    pub name: String,
    pub effective_run: RunStyle,
    pub effective_para: ParaStyle,
}

#[derive(Debug, Default, Clone)]
pub struct StyleCatalog {
    pub theme_colors: BTreeMap<String, String>,
    pub doc_default_run: RunStyle,
    pub named_styles: BTreeMap<String, ResolvedStyleDef>,
}
