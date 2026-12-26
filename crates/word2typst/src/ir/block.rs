//! Block, Inline, Field, and Fallback IR elements.

use std::fmt;

use serde::Serialize;

use super::math::MathNode;
use super::style::{HAlign, ParaStyle, RunStyle};
use super::table::TableBlock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    PageNumber,
    TotalPages,
    CrossRef,
    PageRef,
    StyleRef,
    Toc,
    Hyperlink,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FallbackKind {
    #[serde(rename = "smartart")]
    SmartArt,
    Chart,
    Textbox,
    Shape,
    Ole,
    UnsupportedImage,
}

impl FallbackKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SmartArt => "smartart",
            Self::Chart => "chart",
            Self::Textbox => "textbox",
            Self::Shape => "shape",
            Self::Ole => "ole",
            Self::UnsupportedImage => "unsupported_image",
        }
    }
}

impl fmt::Display for FallbackKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FallbackObject {
    pub id: String, // e.g. "obj-01"
    pub object_type: FallbackKind,
    pub title: Option<String>,
    pub extracted_text: Vec<String>,
    pub data_preview: Option<String>,
    pub suggestion: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Inline {
    Text {
        text: String,
        style: RunStyle,
    },
    Link {
        target: String,
        internal: bool,
        runs: Vec<Inline>,
    },
    InlineMath {
        #[serde(skip_serializing)]
        ast: MathNode,
        typst_math: String,
    },
    Image {
        asset_path: String,
        typst_supported: bool,
        width_pt: Option<f32>,
        height_pt: Option<f32>,
        alt: Option<String>,
    },
    FootnoteRef {
        id: String,
        body_text: String,
    },
    Field {
        instruction: String,
        field_kind: FieldKind,
        display_text: String,
    },
    LineBreak,
    Tab,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Heading {
        level: u8,
        style_id: Option<String>,
        style_name: Option<String>,
        numbering_hint: Option<String>,
        p_style: ParaStyle,
        inlines: Vec<Inline>,
        bookmarks: Vec<String>,
    },
    Paragraph {
        style_id: Option<String>,
        style_name: Option<String>,
        p_style: ParaStyle,
        inlines: Vec<Inline>,
        bookmarks: Vec<String>,
    },
    ListItem {
        ordered: bool,
        level: u8,
        num_format: String,
        level_text: String,
        p_style: ParaStyle,
        inlines: Vec<Inline>,
    },
    Table(Box<TableBlock>),
    EquationBlock {
        #[serde(skip_serializing)]
        ast: MathNode,
        typst_math: String,
        bookmarks: Vec<String>,
    },
    ImageBlock {
        asset_path: String,
        typst_supported: bool,
        width_pt: Option<f32>,
        height_pt: Option<f32>,
        alt: Option<String>,
        align: Option<HAlign>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        extracted_labels: Vec<String>,
    },
    HorizontalRule,
    VerticalSpace {
        height_pt: f32,
        blank_lines: usize,
    },
    PageBreak,
    SectionBreak {
        section_index: usize,
    },
    /// Structured fallback for complex/non-trivial Word objects (SmartArt, Charts, TextBoxes, Shapes).
    Fallback(FallbackObject),
}

impl Block {
    /// Extract plain text from a block for summaries, heuristics, and previews.
    pub fn plain_text(&self) -> String {
        match self {
            Block::Heading { inlines, .. }
            | Block::Paragraph { inlines, .. }
            | Block::ListItem { inlines, .. } => inlines_plain_text(inlines),
            Block::EquationBlock {
                ast, typst_math, ..
            } => {
                let expr = if !typst_math.is_empty() {
                    typst_math.clone()
                } else {
                    ast.plain_summary()
                };
                format!("${expr}$")
            }
            Block::ImageBlock {
                alt, asset_path, ..
            } => alt
                .clone()
                .unwrap_or_else(|| format!("[image: {asset_path}]")),
            Block::Table(t) => format!(
                "[table: {} rows x {} cols]",
                t.rows.len(),
                t.col_widths_pt.len()
            ),
            Block::Fallback(f) => f.extracted_text.join(" / "),
            Block::HorizontalRule => "---".to_string(),
            Block::VerticalSpace { .. } | Block::PageBreak | Block::SectionBreak { .. } => {
                String::new()
            }
        }
    }
}

pub fn inlines_plain_text(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text { text, .. } => out.push_str(text),
            Inline::Link { runs, .. } => out.push_str(&inlines_plain_text(runs)),
            Inline::InlineMath { ast, typst_math } => {
                out.push('$');
                if !typst_math.is_empty() {
                    out.push_str(typst_math);
                } else {
                    out.push_str(&ast.plain_summary());
                }
                out.push('$');
            }
            Inline::Image { alt, .. } => {
                if let Some(a) = alt {
                    out.push_str(a);
                }
            }
            Inline::FootnoteRef { id, .. } => {
                out.push_str(&format!("[^{id}]"));
            }
            Inline::Field { display_text, .. } => out.push_str(display_text),
            Inline::LineBreak => out.push('\n'),
            Inline::Tab => out.push('\t'),
        }
    }
    out
}
