//! Pure vector scene intermediate representation for DrawingML graphics.
//!
//! Decouples OOXML DrawingML parsing from SVG (and future CeTZ) emission.

use super::style::HAlign;

#[derive(Debug, Clone)]
pub struct DrawingScene {
    pub width_pt: f32,
    pub height_pt: f32,
    pub pad_l: f32,
    pub pad_t: f32,
    pub pad_r: f32,
    pub pad_b: f32,
    pub nodes: Vec<DrawingNode>,
    pub extracted_labels: Vec<String>,
    pub has_geometry: bool,
}

impl DrawingScene {
    pub fn viewbox(&self) -> (f32, f32, f32, f32) {
        (
            -self.pad_l,
            -self.pad_t,
            self.viewbox_width(),
            self.viewbox_height(),
        )
    }

    pub fn viewbox_width(&self) -> f32 {
        self.width_pt + self.pad_l + self.pad_r
    }

    pub fn viewbox_height(&self) -> f32 {
        self.height_pt + self.pad_t + self.pad_b
    }
}

#[derive(Debug, Clone)]
pub enum DrawingNode {
    Group {
        transform: GroupTransform,
        children: Vec<DrawingNode>,
    },
    Shape(ShapeNode),
    Image(EmbeddedImageNode),
}

#[derive(Debug, Clone, Default)]
pub struct GroupTransform {
    pub x: f32,
    pub y: f32,
    pub cx: f32,
    pub cy: f32,
    pub ch_x: f32,
    pub ch_y: f32,
    pub ch_cx: f32,
    pub ch_cy: f32,
    pub rot_deg: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ShapeTransform {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rot_deg: f32,
    pub flip_h: bool,
    pub flip_v: bool,
}

#[derive(Debug, Clone)]
pub struct ShapeNode {
    pub transform: ShapeTransform,
    pub fill: FillStyle,
    pub stroke: Option<StrokeStyle>,
    pub geometry: Option<ShapeGeometry>,
    pub text_box: Option<ShapeTextBox>,
}

#[derive(Debug, Clone)]
pub enum ShapeGeometry {
    CustomPaths(Vec<CustomPath>),
    Preset { kind: String, adj: Option<f32> },
}

#[derive(Debug, Clone)]
pub struct CustomPath {
    pub commands: Vec<PathCmd>,
    pub fill_none: bool,
    pub stroke_disabled: bool,
}

#[derive(Debug, Clone)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo((f32, f32), (f32, f32), (f32, f32)),
    QuadTo((f32, f32), (f32, f32)),
    ArcTo {
        rx: f32,
        ry: f32,
        large_arc: bool,
        sweep: bool,
        end_x: f32,
        end_y: f32,
    },
    Close,
}

#[derive(Debug, Clone)]
pub enum FillStyle {
    None,
    Solid {
        color: String,
        opacity: Option<f32>,
    },
    LinearGradient {
        angle_deg: f32,
        stops: Vec<GradientStop>,
    },
}

#[derive(Debug, Clone)]
pub struct GradientStop {
    pub pos_pct: f32,
    pub color: String,
    pub opacity: Option<f32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashStyle {
    Solid,
    Dot,
    Dash,
    LgDash,
    DashDot,
    LgDashDot,
    LgDashDotDot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrowKind {
    Triangle,
    Stealth,
    Arrow,
    Oval,
    Diamond,
}

#[derive(Debug, Clone)]
pub struct ArrowHead {
    pub kind: ArrowKind,
    pub scale: f32,
}

#[derive(Debug, Clone)]
pub struct StrokeStyle {
    pub color: String,
    pub opacity: Option<f32>,
    pub width_pt: f32,
    pub linecap: LineCap,
    pub linejoin: LineJoin,
    pub dash: DashStyle,
    pub head: Option<ArrowHead>,
    pub tail: Option<ArrowHead>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextVerticalAnchor {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone)]
pub struct ShapeTextBox {
    pub l_ins: f32,
    pub r_ins: f32,
    pub t_ins: f32,
    pub b_ins: f32,
    pub v_anchor: TextVerticalAnchor,
    pub lines: Vec<ShapeTextLine>,
}

#[derive(Debug, Clone)]
pub struct ShapeTextLine {
    pub text: String,
    pub align: HAlign,
    pub size_pt: f32,
    pub bold: bool,
    pub italic: bool,
    pub color: String,
    pub font: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EmbeddedImageNode {
    pub x_pt: f32,
    pub y_pt: f32,
    pub w_pt: f32,
    pub h_pt: f32,
    pub mime: String,
    pub bytes: Vec<u8>,
}
