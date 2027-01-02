/// Core Abstract Syntax Tree shared between the Typst-like DSL and OpenXML (WordprocessingML).
use serde::{Deserialize, Serialize};

pub const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const NS_WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
pub const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const NS_PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

/// Top-level AST root: either a complete `<w:document>` or a standalone fragment of blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AstRoot {
    Document(Document),
    Fragment(Vec<Block>),
}

/// Complete OpenXML WordprocessingML document (`word/document.xml`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Document {
    /// Custom or explicit XML namespace declarations `(prefix, uri)`.
    /// Empty means emit the default namespaces required by document contents.
    pub namespaces: Vec<(String, String)>,
    /// Additional attributes on `<w:document>` (e.g. `mc:Ignorable`).
    pub extra_attrs: Vec<(String, String)>,
    /// Body content blocks (`<w:body>` children).
    pub blocks: Vec<Block>,
}

/// Block-level element inside `<w:body>` or `<w:tc>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    Section(SectionProps),
    BookmarkStart { id: String, name: String },
    BookmarkEnd { id: String },
    RawXml(String),
}

// ============================================================================
// Paragraphs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Paragraph {
    pub props: ParagraphProps,
    pub attrs: Vec<(String, String)>,
    pub inlines: Vec<Inline>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParagraphProps {
    pub style: Option<String>,
    pub align: Option<Alignment>,
    pub spacing: Option<ParagraphSpacing>,
    pub indent: Option<ParagraphIndent>,
    pub num: Option<Numbering>,
    pub outline_lvl: Option<u8>,
    pub keep_next: Option<bool>,
    pub keep_lines: Option<bool>,
    pub page_break_before: Option<bool>,
    pub bidi: Option<bool>,
    pub shading: Option<Shading>,
    pub borders: Option<ParagraphBorders>,
    pub tabs: Vec<TabStop>,
    pub rpr: Option<Box<RunProps>>,
    pub sect: Option<Box<SectionProps>>,
    /// Unmodeled `<w:pPr>` child XML preserved verbatim for lossless round-tripping.
    pub raw: Vec<String>,
}

impl ParagraphProps {
    pub fn is_empty(&self) -> bool {
        self.style.is_none()
            && self.align.is_none()
            && self.spacing.is_none()
            && self.indent.is_none()
            && self.num.is_none()
            && self.outline_lvl.is_none()
            && self.keep_next.is_none()
            && self.keep_lines.is_none()
            && self.page_break_before.is_none()
            && self.bidi.is_none()
            && self.shading.is_none()
            && self.borders.is_none()
            && self.tabs.is_empty()
            && self.rpr.is_none()
            && self.sect.is_none()
            && self.raw.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Alignment {
    Left,
    Center,
    Right,
    Both,
    Distribute,
    Start,
    End,
    Custom(String),
}

impl Alignment {
    pub fn from_ooxml(s: &str) -> Self {
        match s {
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            "both" | "justify" => Self::Both,
            "distribute" => Self::Distribute,
            "start" => Self::Start,
            "end" => Self::End,
            other => Self::Custom(other.to_string()),
        }
    }

    pub fn to_ooxml(&self) -> &str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Both => "both",
            Self::Distribute => "distribute",
            Self::Start => "start",
            Self::End => "end",
            Self::Custom(s) => s.as_str(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParagraphSpacing {
    /// Space before paragraph in twips (`w:before`).
    pub before: Option<i64>,
    /// Space after paragraph in twips (`w:after`).
    pub after: Option<i64>,
    /// Line spacing value (`w:line`): 240ths of a line when `auto`, or twips when `exact`/`atLeast`.
    pub line: Option<i64>,
    /// Line spacing rule (`w:lineRule`): `auto`, `exact`, `atLeast`.
    pub line_rule: Option<LineRule>,
    pub before_autospacing: Option<bool>,
    pub after_autospacing: Option<bool>,
}

impl ParagraphSpacing {
    pub fn is_empty(&self) -> bool {
        self.before.is_none()
            && self.after.is_none()
            && self.line.is_none()
            && self.line_rule.is_none()
            && self.before_autospacing.is_none()
            && self.after_autospacing.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineRule {
    Auto,
    Exact,
    AtLeast,
}

impl LineRule {
    pub fn from_ooxml(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "exact" => Some(Self::Exact),
            "atLeast" | "at_least" | "atleast" => Some(Self::AtLeast),
            _ => None,
        }
    }

    pub fn to_ooxml(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Exact => "exact",
            Self::AtLeast => "atLeast",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParagraphIndent {
    pub left: Option<i64>,
    pub right: Option<i64>,
    pub first_line: Option<i64>,
    pub hanging: Option<i64>,
}

impl ParagraphIndent {
    pub fn is_empty(&self) -> bool {
        self.left.is_none()
            && self.right.is_none()
            && self.first_line.is_none()
            && self.hanging.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Numbering {
    pub num_id: u32,
    pub level: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabStop {
    pub val: String,
    pub pos: i64,
    pub leader: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ParagraphBorders {
    pub top: Option<Border>,
    pub bottom: Option<Border>,
    pub left: Option<Border>,
    pub right: Option<Border>,
    pub between: Option<Border>,
    pub bar: Option<Border>,
}

impl ParagraphBorders {
    pub fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.bottom.is_none()
            && self.left.is_none()
            && self.right.is_none()
            && self.between.is_none()
            && self.bar.is_none()
    }
}

// ============================================================================
// Inline Elements & Runs
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[allow(clippy::large_enum_variant)]
pub enum Inline {
    Run(Run),
    Hyperlink(Hyperlink),
    SimpleField { instr: String, inlines: Vec<Inline> },
    BookmarkStart { id: String, name: String },
    BookmarkEnd { id: String },
    RawXml(String),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Hyperlink {
    pub id: Option<String>,
    pub anchor: Option<String>,
    pub tooltip: Option<String>,
    pub history: Option<bool>,
    pub inlines: Vec<Inline>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Run {
    pub props: RunProps,
    pub attrs: Vec<(String, String)>,
    pub items: Vec<RunItem>,
}

impl Run {
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            props: RunProps::default(),
            attrs: Vec::new(),
            items: vec![RunItem::Text(s.into())],
        }
    }

    pub fn with_props(props: RunProps, items: Vec<RunItem>) -> Self {
        Self {
            props,
            attrs: Vec::new(),
            items,
        }
    }

    /// Returns the single plain text if this run consists solely of one `RunItem::Text`.
    pub fn as_single_text(&self) -> Option<&str> {
        if self.items.len() == 1
            && let RunItem::Text(ref s) = self.items[0]
        {
            return Some(s.as_str());
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RunItem {
    Text(String),
    Break {
        break_type: Option<BreakType>,
        clear: Option<String>,
    },
    Tab,
    CarriageReturn,
    NoBreakHyphen,
    SoftHyphen,
    Symbol {
        font: String,
        char_code: String,
    },
    FieldChar {
        char_type: String,
        dirty: Option<bool>,
    },
    InstrText(String),
    FootnoteRef {
        id: String,
    },
    EndnoteRef {
        id: String,
    },
    Image(InlineImage),
    RawXml(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BreakType {
    Page,
    Column,
    TextWrapping,
}

impl BreakType {
    pub fn from_ooxml(s: &str) -> Option<Self> {
        match s {
            "page" => Some(Self::Page),
            "column" => Some(Self::Column),
            "textWrapping" | "text_wrapping" => Some(Self::TextWrapping),
            _ => None,
        }
    }

    pub fn to_ooxml(&self) -> &'static str {
        match self {
            Self::Page => "page",
            Self::Column => "column",
            Self::TextWrapping => "textWrapping",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InlineImage {
    pub rel_id: String,
    pub width_emu: i64,
    pub height_emu: i64,
    pub doc_pr_id: u32,
    pub name: String,
    pub descr: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunProps {
    pub style: Option<String>,
    pub fonts: Option<RunFonts>,
    pub bold: Option<bool>,
    pub bold_cs: Option<bool>,
    pub italic: Option<bool>,
    pub italic_cs: Option<bool>,
    pub underline: Option<Underline>,
    pub strike: Option<bool>,
    pub dstrike: Option<bool>,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub vanish: Option<bool>,
    pub color: Option<Color>,
    /// Font size in half-points (`w:sz`, e.g. `48` = `24pt`).
    pub size: Option<u32>,
    /// Complex-script font size in half-points (`w:szCs`).
    pub size_cs: Option<u32>,
    pub highlight: Option<String>,
    pub shading: Option<Shading>,
    pub vert_align: Option<VertAlign>,
    /// Character spacing in twips (`w:spacing`).
    pub spacing: Option<i64>,
    pub lang: Option<RunLang>,
    /// Unmodeled `<w:rPr>` child XML preserved verbatim.
    pub raw: Vec<String>,
}

impl RunProps {
    pub fn is_empty(&self) -> bool {
        self.style.is_none()
            && self.fonts.is_none()
            && self.bold.is_none()
            && self.bold_cs.is_none()
            && self.italic.is_none()
            && self.italic_cs.is_none()
            && self.underline.is_none()
            && self.strike.is_none()
            && self.dstrike.is_none()
            && self.caps.is_none()
            && self.small_caps.is_none()
            && self.vanish.is_none()
            && self.color.is_none()
            && self.size.is_none()
            && self.size_cs.is_none()
            && self.highlight.is_none()
            && self.shading.is_none()
            && self.vert_align.is_none()
            && self.spacing.is_none()
            && self.lang.is_none()
            && self.raw.is_empty()
    }

    /// Merge outer wrapper properties (such as `*...*` bold sugar) as defaults,
    /// without overriding properties already explicitly specified on `self`.
    pub fn merge_defaults(&mut self, defaults: &RunProps) {
        if self.style.is_none() {
            self.style = defaults.style.clone();
        }
        if self.fonts.is_none() {
            self.fonts = defaults.fonts.clone();
        }
        if self.bold.is_none() {
            self.bold = defaults.bold;
        }
        if self.bold_cs.is_none() {
            self.bold_cs = defaults.bold_cs;
        }
        if self.italic.is_none() {
            self.italic = defaults.italic;
        }
        if self.italic_cs.is_none() {
            self.italic_cs = defaults.italic_cs;
        }
        if self.underline.is_none() {
            self.underline = defaults.underline.clone();
        }
        if self.strike.is_none() {
            self.strike = defaults.strike;
        }
        if self.dstrike.is_none() {
            self.dstrike = defaults.dstrike;
        }
        if self.caps.is_none() {
            self.caps = defaults.caps;
        }
        if self.small_caps.is_none() {
            self.small_caps = defaults.small_caps;
        }
        if self.vanish.is_none() {
            self.vanish = defaults.vanish;
        }
        if self.color.is_none() {
            self.color = defaults.color.clone();
        }
        if self.size.is_none() {
            self.size = defaults.size;
        }
        if self.size_cs.is_none() {
            self.size_cs = defaults.size_cs;
        }
        if self.highlight.is_none() {
            self.highlight = defaults.highlight.clone();
        }
        if self.shading.is_none() {
            self.shading = defaults.shading.clone();
        }
        if self.vert_align.is_none() {
            self.vert_align = defaults.vert_align.clone();
        }
        if self.spacing.is_none() {
            self.spacing = defaults.spacing;
        }
        if self.lang.is_none() {
            self.lang = defaults.lang.clone();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunFonts {
    pub ascii: Option<String>,
    pub h_ansi: Option<String>,
    pub east_asia: Option<String>,
    pub cs: Option<String>,
    pub hint: Option<String>,
}

impl RunFonts {
    pub fn uniform(name: impl Into<String>) -> Self {
        let s = name.into();
        Self {
            ascii: Some(s.clone()),
            h_ansi: Some(s.clone()),
            east_asia: Some(s.clone()),
            cs: Some(s),
            hint: None,
        }
    }

    pub fn as_uniform(&self) -> Option<&str> {
        if self.hint.is_some() {
            return None;
        }
        let a = self.ascii.as_deref()?;
        if self.h_ansi.as_deref() == Some(a)
            && self.east_asia.as_deref() == Some(a)
            && self.cs.as_deref() == Some(a)
        {
            Some(a)
        } else {
            None
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ascii.is_none()
            && self.h_ansi.is_none()
            && self.east_asia.is_none()
            && self.cs.is_none()
            && self.hint.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunLang {
    pub val: Option<String>,
    pub east_asia: Option<String>,
    pub bidi: Option<String>,
}

impl RunLang {
    pub fn is_empty(&self) -> bool {
        self.val.is_none() && self.east_asia.is_none() && self.bidi.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Underline {
    pub val: String,
    pub color: Option<Color>,
}

impl Underline {
    pub fn single() -> Self {
        Self {
            val: "single".to_string(),
            color: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VertAlign {
    Baseline,
    Superscript,
    Subscript,
}

impl VertAlign {
    pub fn from_ooxml(s: &str) -> Option<Self> {
        match s {
            "baseline" => Some(Self::Baseline),
            "superscript" | "sup" | "super" => Some(Self::Superscript),
            "subscript" | "sub" => Some(Self::Subscript),
            _ => None,
        }
    }

    pub fn to_ooxml(&self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Superscript => "superscript",
            Self::Subscript => "subscript",
        }
    }
}

// ============================================================================
// Tables
// ============================================================================

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Table {
    pub props: TableProps,
    pub grid_cols: Vec<i64>,
    pub rows: Vec<TableRow>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableProps {
    pub style: Option<String>,
    pub width: Option<TableWidth>,
    pub align: Option<Alignment>,
    pub indent: Option<TableWidth>,
    pub layout: Option<String>,
    pub borders: Option<TableBorders>,
    pub shading: Option<Shading>,
    pub cell_margins: Option<CellMargins>,
    pub raw: Vec<String>,
}

impl TableProps {
    pub fn is_empty(&self) -> bool {
        self.style.is_none()
            && self.width.is_none()
            && self.align.is_none()
            && self.indent.is_none()
            && self.layout.is_none()
            && self.borders.is_none()
            && self.shading.is_none()
            && self.cell_margins.is_none()
            && self.raw.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableWidth {
    /// Width in twips (`type="dxa"`).
    Dxa(i64),
    /// Width in fiftieths of a percent (`type="pct"`, e.g. `5000` = `100%`).
    Pct(i64),
    /// Automatic width (`type="auto"`).
    Auto,
    /// Nil width (`type="nil"`).
    Nil,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableBorders {
    pub top: Option<Border>,
    pub bottom: Option<Border>,
    pub left: Option<Border>,
    pub right: Option<Border>,
    pub inside_h: Option<Border>,
    pub inside_v: Option<Border>,
}

impl TableBorders {
    pub fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.bottom.is_none()
            && self.left.is_none()
            && self.right.is_none()
            && self.inside_h.is_none()
            && self.inside_v.is_none()
    }

    pub fn all_same(&self) -> Option<&Border> {
        let top = self.top.as_ref()?;
        if self.bottom.as_ref() == Some(top)
            && self.left.as_ref() == Some(top)
            && self.right.as_ref() == Some(top)
            && self.inside_h.as_ref() == Some(top)
            && self.inside_v.as_ref() == Some(top)
        {
            Some(top)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableRow {
    pub props: TableRowProps,
    pub cells: Vec<TableCell>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableRowProps {
    pub height: Option<i64>,
    pub height_rule: Option<String>,
    pub header: Option<bool>,
    pub cant_split: Option<bool>,
    pub raw: Vec<String>,
}

impl TableRowProps {
    pub fn is_empty(&self) -> bool {
        self.height.is_none()
            && self.height_rule.is_none()
            && self.header.is_none()
            && self.cant_split.is_none()
            && self.raw.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableCell {
    pub props: TableCellProps,
    pub blocks: Vec<Block>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TableCellProps {
    pub width: Option<TableWidth>,
    pub grid_span: Option<u32>,
    pub v_merge: Option<VMerge>,
    pub valign: Option<String>,
    pub shading: Option<Shading>,
    pub borders: Option<CellBorders>,
    pub margins: Option<CellMargins>,
    pub no_wrap: Option<bool>,
    pub text_dir: Option<String>,
    pub raw: Vec<String>,
}

impl TableCellProps {
    pub fn is_empty(&self) -> bool {
        self.width.is_none()
            && self.grid_span.is_none()
            && self.v_merge.is_none()
            && self.valign.is_none()
            && self.shading.is_none()
            && self.borders.is_none()
            && self.margins.is_none()
            && self.no_wrap.is_none()
            && self.text_dir.is_none()
            && self.raw.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VMerge {
    Restart,
    Continue,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CellBorders {
    pub top: Option<Border>,
    pub bottom: Option<Border>,
    pub left: Option<Border>,
    pub right: Option<Border>,
    pub tl2br: Option<Border>,
    pub tr2bl: Option<Border>,
}

impl CellBorders {
    pub fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.bottom.is_none()
            && self.left.is_none()
            && self.right.is_none()
            && self.tl2br.is_none()
            && self.tr2bl.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CellMargins {
    pub top: Option<i64>,
    pub bottom: Option<i64>,
    pub left: Option<i64>,
    pub right: Option<i64>,
}

impl CellMargins {
    pub fn is_empty(&self) -> bool {
        self.top.is_none() && self.bottom.is_none() && self.left.is_none() && self.right.is_none()
    }
}

// ============================================================================
// Sections / Page Setup
// ============================================================================

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SectionProps {
    pub page_width: Option<i64>,
    pub page_height: Option<i64>,
    pub orient: Option<String>,
    pub margins: Option<PageMargins>,
    pub cols: Option<SectionCols>,
    pub section_type: Option<String>,
    pub title_page: Option<bool>,
    pub header_refs: Vec<HeaderFooterRef>,
    pub footer_refs: Vec<HeaderFooterRef>,
    pub raw: Vec<String>,
}

impl SectionProps {
    pub fn is_empty(&self) -> bool {
        self.page_width.is_none()
            && self.page_height.is_none()
            && self.orient.is_none()
            && self.margins.is_none()
            && self.cols.is_none()
            && self.section_type.is_none()
            && self.title_page.is_none()
            && self.header_refs.is_empty()
            && self.footer_refs.is_empty()
            && self.raw.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PageMargins {
    pub top: Option<i64>,
    pub right: Option<i64>,
    pub bottom: Option<i64>,
    pub left: Option<i64>,
    pub header: Option<i64>,
    pub footer: Option<i64>,
    pub gutter: Option<i64>,
}

impl PageMargins {
    pub fn is_empty(&self) -> bool {
        self.top.is_none()
            && self.right.is_none()
            && self.bottom.is_none()
            && self.left.is_none()
            && self.header.is_none()
            && self.footer.is_none()
            && self.gutter.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SectionCols {
    pub num: Option<u32>,
    pub space: Option<i64>,
    pub sep: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderFooterRef {
    pub ref_type: String,
    pub rel_id: String,
}

// ============================================================================
// Shared Visual Primitives: Borders, Shading, Colors, Units
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Border {
    /// Line style (`w:val`: `single`, `double`, `dotted`, `dashed`, `none`, `nil`, etc.).
    pub style: String,
    /// Border width in eighths of a point (`w:sz`, e.g. `4` = `0.5pt`, `8` = `1pt`).
    pub size: Option<u32>,
    /// Spacing offset in points (`w:space`).
    pub space: Option<u32>,
    pub color: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shading {
    /// Shading pattern (`w:val`, e.g. `"clear"`, `"solid"`, `"pct15"`).
    pub val: String,
    /// Foreground pattern color (`w:color`, usually `"auto"`).
    pub color: Option<Color>,
    /// Background fill color (`w:fill`, e.g. `"F2F2F2"`).
    pub fill: Option<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    Auto,
    /// 6-digit uppercase hex RGB string without `#`, e.g. `"FF0000"`.
    Hex(String),
}

impl Color {
    pub fn from_name(name: &str) -> Option<Self> {
        let hex = match name.to_ascii_lowercase().as_str() {
            "auto" => return Some(Self::Auto),
            "black" => "000000",
            "white" => "FFFFFF",
            "red" => "FF0000",
            "green" => "008000",
            "lime" => "00FF00",
            "blue" => "0000FF",
            "yellow" => "FFFF00",
            "cyan" | "aqua" => "00FFFF",
            "magenta" | "fuchsia" => "FF00FF",
            "gray" | "grey" => "808080",
            "silver" => "C0C0C0",
            "maroon" => "800000",
            "olive" => "808000",
            "navy" => "000080",
            "purple" => "800080",
            "teal" => "008080",
            "orange" => "FFA500",
            _ => return None,
        };
        Some(Self::Hex(hex.to_string()))
    }

    pub fn from_str_or_hex(s: &str) -> Option<Self> {
        if let Some(named) = Self::from_name(s) {
            return Some(named);
        }
        let trimmed = s.strip_prefix('#').unwrap_or(s);
        if trimmed.len() == 6 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return Some(Self::Hex(trimmed.to_ascii_uppercase()));
        }
        if trimmed.len() == 3 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            let mut expanded = String::with_capacity(6);
            for ch in trimmed.chars() {
                let up = ch.to_ascii_uppercase();
                expanded.push(up);
                expanded.push(up);
            }
            return Some(Self::Hex(expanded));
        }
        None
    }

    pub fn to_ooxml(&self) -> &str {
        match self {
            Self::Auto => "auto",
            Self::Hex(h) => h.as_str(),
        }
    }

    pub fn to_named(&self) -> Option<&'static str> {
        match self {
            Self::Auto => Some("auto"),
            Self::Hex(h) => match h.as_str() {
                "000000" => Some("black"),
                "FFFFFF" => Some("white"),
                "FF0000" => Some("red"),
                "008000" => Some("green"),
                "00FF00" => Some("lime"),
                "0000FF" => Some("blue"),
                "FFFF00" => Some("yellow"),
                "00FFFF" => Some("cyan"),
                "FF00FF" => Some("magenta"),
                "808080" => Some("gray"),
                "C0C0C0" => Some("silver"),
                "800000" => Some("maroon"),
                "808000" => Some("olive"),
                "000080" => Some("navy"),
                "800080" => Some("purple"),
                "008080" => Some("teal"),
                "FFA500" => Some("orange"),
                _ => None,
            },
        }
    }
}

// ============================================================================
// Unit Conversion Helpers
// ============================================================================

/// Format a number cleanly without trailing `.0`.
pub fn format_float(v: f64) -> String {
    let rounded = (v * 10000.0).round() / 10000.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{}", rounded.round() as i64)
    } else {
        let s = format!("{:.4}", rounded);
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// Format OpenXML twips losslessly as Typst `pt` (since `1 twip = 0.05pt`, every integer twip is exact).
pub fn format_twips(twips: i64) -> String {
    if twips == 0 {
        return "0pt".to_string();
    }
    format!("{}pt", format_float(twips as f64 / 20.0))
}

/// Format OpenXML half-points (`w:sz`) losslessly as `pt` (e.g. `48` -> `24pt`, `21` -> `10.5pt`).
pub fn format_half_points(hp: u32) -> String {
    if hp.is_multiple_of(2) {
        format!("{}pt", hp / 2)
    } else {
        format!("{}.5pt", hp / 2)
    }
}

/// Format OpenXML eighth-points (border `w:sz`) losslessly as `pt` (e.g. `4` -> `0.5pt`, `8` -> `1pt`).
pub fn format_eighth_points(ep: u32) -> String {
    format!("{}pt", format_float(ep as f64 / 8.0))
}

/// Format OpenXML EMUs losslessly as native Typst length (`in`/`cm`/`mm`/`pt`).
pub fn format_emu(emu: i64) -> String {
    if emu == 0 {
        return "0pt".to_string();
    }
    if emu % 914_400 == 0 {
        format!("{}in", emu / 914_400)
    } else if emu % 360_000 == 0 {
        format!("{}cm", emu / 360_000)
    } else if emu % 36_000 == 0 {
        format!("{}mm", emu / 36_000)
    } else if emu % 12_700 == 0 {
        format!("{}pt", emu / 12_700)
    } else {
        let pt = emu as f64 / 12_700.0;
        let s = format!("{:.6}", pt);
        format!("{}pt", s.trim_end_matches('0').trim_end_matches('.'))
    }
}

/// Format `TableWidth` as DSL value.
pub fn format_table_width(w: &TableWidth) -> String {
    match w {
        TableWidth::Dxa(d) => format_twips(*d),
        TableWidth::Pct(p) => format!("{}%", format_float(*p as f64 / 50.0)),
        TableWidth::Auto => "auto".to_string(),
        TableWidth::Nil => "nil".to_string(),
    }
}

/// Compute the minimal canonical XML namespace declarations needed by `blocks`.
pub fn default_namespaces_for_blocks(blocks: &[Block]) -> Vec<(String, String)> {
    let mut ns = vec![("w".to_string(), NS_W.to_string())];
    let has_img = blocks_have_image(blocks);
    let has_r = has_img || blocks_have_r_rel(blocks);
    if has_r {
        ns.push(("r".to_string(), NS_R.to_string()));
    }
    if has_img {
        ns.push(("wp".to_string(), NS_WP.to_string()));
        ns.push(("a".to_string(), NS_A.to_string()));
        ns.push(("pic".to_string(), NS_PIC.to_string()));
    }
    ns
}

fn blocks_have_image(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => inlines_have_image(&p.inlines),
        Block::Table(t) => t
            .rows
            .iter()
            .any(|r| r.cells.iter().any(|c| blocks_have_image(&c.blocks))),
        _ => false,
    })
}

fn inlines_have_image(inlines: &[Inline]) -> bool {
    inlines.iter().any(|i| match i {
        Inline::Run(r) => r.items.iter().any(|it| matches!(it, RunItem::Image(_))),
        Inline::Hyperlink(h) => inlines_have_image(&h.inlines),
        Inline::SimpleField { inlines, .. } => inlines_have_image(inlines),
        _ => false,
    })
}

fn blocks_have_r_rel(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::Paragraph(p) => {
            p.props
                .sect
                .as_ref()
                .map(|s| !s.header_refs.is_empty() || !s.footer_refs.is_empty())
                .unwrap_or(false)
                || inlines_have_r_rel(&p.inlines)
        }
        Block::Table(t) => t
            .rows
            .iter()
            .any(|r| r.cells.iter().any(|c| blocks_have_r_rel(&c.blocks))),
        Block::Section(s) => !s.header_refs.is_empty() || !s.footer_refs.is_empty(),
        Block::RawXml(raw) => raw.contains("r:"),
        _ => false,
    })
}

fn inlines_have_r_rel(inlines: &[Inline]) -> bool {
    inlines.iter().any(|i| match i {
        Inline::Hyperlink(h) => h.id.is_some() || inlines_have_r_rel(&h.inlines),
        Inline::SimpleField { inlines, .. } => inlines_have_r_rel(inlines),
        Inline::Run(r) => r.items.iter().any(|it| match it {
            RunItem::Image(_) => true,
            RunItem::RawXml(raw) => raw.contains("r:"),
            _ => false,
        }),
        Inline::RawXml(raw) => raw.contains("r:"),
        _ => false,
    })
}
