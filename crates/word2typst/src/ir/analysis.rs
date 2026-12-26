//! Document-level design system analysis, pseudo-heading candidates, and LLM hints.

use std::collections::BTreeMap;

use serde::Serialize;

use super::style::{ParaStyle, RunStyle};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticSeverity {
    Info,
    Warn,
}

impl DiagnosticSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warn => "warn",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PseudoHeadingCandidate {
    pub font_signature: String,
    pub size_pt: f32,
    pub bold: bool,
    pub count: usize,
    pub samples: Vec<String>,
    pub suggested_level: u8,
}

#[derive(Debug, Clone, Serialize)]
pub struct StyleUsageEntry {
    pub style_id: String,
    pub name: String,
    pub count: usize,
    pub effective_run: RunStyle,
    pub effective_para: ParaStyle,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagnosticHint {
    pub category: String,
    pub severity: DiagnosticSeverity,
    pub location: Option<String>,
    pub message: String,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct DesignSystem {
    pub body_run: RunStyle,
    pub body_para: ParaStyle,
    pub heading_styles: BTreeMap<u8, HeadingStyleSummary>,
    pub fonts_used: Vec<FontUsage>,
    pub color_palette: Vec<ColorUsage>,
    pub theme_colors: BTreeMap<String, String>,
    pub named_styles_used: Vec<StyleUsageEntry>,
    pub pseudo_headings: Vec<PseudoHeadingCandidate>,
    pub stats: DocumentStats,
}

#[derive(Debug, Clone, Serialize)]
pub struct HeadingStyleSummary {
    pub level: u8,
    pub count: usize,
    pub sample_style_name: Option<String>,
    pub run_style: RunStyle,
    pub para_style: ParaStyle,
    pub numbering_pattern: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FontUsage {
    pub family: String,
    pub char_count: usize,
    pub substitution_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColorUsage {
    pub hex: String,
    pub usage_count: usize,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct DocumentStats {
    pub total_blocks: usize,
    pub paragraphs: usize,
    pub headings: usize,
    pub list_items: usize,
    pub tables: usize,
    pub equations: usize,
    pub images: usize,
    pub fallbacks: usize,
    pub footnotes: usize,
    pub comments: usize,
    pub tracked_insertions: usize,
    pub tracked_deletions: usize,
}
