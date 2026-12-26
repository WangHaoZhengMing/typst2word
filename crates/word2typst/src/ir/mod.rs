//! Layer 1A: Strongly-typed, format-agnostic Intermediate Representation (IR).
//!
//! Zero dependencies on XML (`roxmltree`), ZIP (`zip`), or Typst/SVG serialization syntax.

pub mod analysis;
pub mod block;
pub mod drawing;
pub mod math;
pub mod section;
pub mod style;
pub mod table;

use serde::Serialize;

pub use analysis::{
    ColorUsage, DesignSystem, DiagnosticHint, DiagnosticSeverity, DocumentStats, FontUsage,
    HeadingStyleSummary, PseudoHeadingCandidate, StyleUsageEntry,
};
pub use block::{
    Block, FallbackKind, FallbackObject, FieldKind, Inline, inlines_plain_text,
};
pub use drawing::{
    ArrowHead, ArrowKind, CustomPath, DashStyle, DrawingNode, DrawingScene, EmbeddedImageNode,
    FillStyle, GradientStop, GroupTransform, LineCap, LineJoin, PathCmd, ShapeGeometry,
    ShapeNode, ShapeTextBox, ShapeTextLine, ShapeTransform, StrokeStyle,
};
pub use math::{BarPos, FractionKind, MathNode, MathRunStyle, MathScriptStyle};
pub use section::{HeaderFooter, HeaderFooterVariant, Orientation, SectionSetup};
pub use style::{
    BorderEdges, BorderSide, BorderStyleKind, CellMargins, HAlign, ParaStyle, ResolvedStyleDef,
    RunStyle, StyleCatalog, VAlign, VertAlign,
};
pub use table::{
    CellAlign, TableBlock, TableBorderStyle, TableCell, TableLayoutHints, TableRole, TableRow,
};

#[derive(Debug, Default, Clone, Serialize)]
pub struct DocumentMetadata {
    pub title: Option<String>,
    pub subject: Option<String>,
    pub creator: Option<String>,
    pub description: Option<String>,
    pub keywords: Option<String>,
    pub created: Option<String>,
    pub modified: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FootnoteItem {
    pub id: String,
    pub is_endnote: bool,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommentItem {
    pub id: String,
    pub author: Option<String>,
    pub date: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssetItem {
    pub rel_path: String, // e.g. "assets/fig-01.png" or "assets/draw-01.svg"
    pub source_part: String,
    pub ext: String,
    pub typst_supported: bool,
    pub is_generated_svg: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extracted_labels: Vec<String>,
    #[serde(skip_serializing)]
    pub bytes: Vec<u8>,
    #[serde(skip_serializing)]
    pub drawing: Option<DrawingScene>,
}

#[derive(Debug, Serialize)]
pub struct ExtractedDocument {
    pub source_name: String,
    pub metadata: DocumentMetadata,
    pub sections: Vec<SectionSetup>,
    pub design_system: DesignSystem,
    pub blocks: Vec<Block>,
    pub footnotes: Vec<FootnoteItem>,
    pub comments: Vec<CommentItem>,
    pub fallbacks: Vec<FallbackObject>,
    pub hints: Vec<DiagnosticHint>,
    pub assets: Vec<AssetItem>,
}
