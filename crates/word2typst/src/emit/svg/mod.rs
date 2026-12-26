//! `ir::drawing::DrawingScene` -> standalone SVG renderer.

pub mod geometry;
pub mod paint;
pub mod text;

use std::fmt::Write;

use crate::ir::drawing::{
    DrawingNode, DrawingScene, GroupTransform, ShapeGeometry, ShapeNode, ShapeTransform,
};

use self::geometry::{emit_cust_geom, emit_prst_geom};
use self::paint::{emit_embedded_image, resolve_fill_paint, resolve_stroke_attrs};
use self::text::emit_shape_text_box;

pub(crate) struct SvgWriter {
    pub defs: String,
    pub body: String,
    def_counter: usize,
}

impl SvgWriter {
    fn new() -> Self {
        Self {
            defs: String::new(),
            body: String::new(),
            def_counter: 0,
        }
    }

    pub fn next_id(&mut self, prefix: &str) -> String {
        self.def_counter += 1;
        format!("{prefix}-{}", self.def_counter)
    }
}

pub fn render_scene_to_svg(scene: &DrawingScene) -> String {
    let mut w = SvgWriter::new();
    for node in &scene.nodes {
        emit_node(&mut w, node);
    }

    let (vb_x, vb_y, vb_w, vb_h) = scene.viewbox();
    let mut svg = String::with_capacity(w.defs.len() + w.body.len() + 256);
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"{:.2} {:.2} {:.2} {:.2}\" width=\"{:.2}pt\" height=\"{:.2}pt\">",
        vb_x, vb_y, vb_w, vb_h, vb_w, vb_h
    );
    if !w.defs.is_empty() {
        let _ = writeln!(svg, "  <defs>\n{}  </defs>", w.defs);
    }
    svg.push_str(&w.body);
    svg.push_str("</svg>\n");
    svg
}

fn emit_node(w: &mut SvgWriter, node: &DrawingNode) {
    match node {
        DrawingNode::Group {
            transform,
            children,
        } => {
            let tf = build_group_transform(transform);
            if tf.is_empty() {
                w.body.push_str("  <g>\n");
            } else {
                let _ = writeln!(w.body, "  <g transform=\"{tf}\">");
            }
            for c in children {
                emit_node(w, c);
            }
            w.body.push_str("  </g>\n");
        }
        DrawingNode::Shape(shape) => emit_shape(w, shape),
        DrawingNode::Image(img) => emit_embedded_image(w, img),
    }
}

fn emit_shape(w: &mut SvgWriter, shape: &ShapeNode) {
    let tf = build_shape_transform(&shape.transform);
    let fill = resolve_fill_paint(w, &shape.fill);
    let stroke = shape
        .stroke
        .as_ref()
        .map(|s| resolve_stroke_attrs(w, s));

    if tf.is_empty() {
        w.body.push_str("    <g>\n");
    } else {
        let _ = writeln!(w.body, "    <g transform=\"{tf}\">");
    }

    if let Some(geom) = &shape.geometry {
        match geom {
            ShapeGeometry::CustomPaths(paths) => emit_cust_geom(w, paths, &fill, stroke.as_ref()),
            ShapeGeometry::Preset { kind, adj } => emit_prst_geom(
                w,
                kind,
                *adj,
                shape.transform.w,
                shape.transform.h,
                &fill,
                stroke.as_ref(),
            ),
        }
    }

    if let Some(tb) = &shape.text_box {
        emit_shape_text_box(w, tb, shape.transform.w, shape.transform.h);
    }

    w.body.push_str("    </g>\n");
}

fn build_group_transform(t: &GroupTransform) -> String {
    let mut ops = Vec::new();
    if t.x.abs() > 0.001 || t.y.abs() > 0.001 {
        ops.push(format!("translate({:.2}, {:.2})", t.x, t.y));
    }
    push_rot_flip(&mut ops, t.rot_deg, t.flip_h, t.flip_v, t.cx, t.cy);
    if t.ch_cx > 0.001 && t.ch_cy > 0.001 && t.cx > 0.001 && t.cy > 0.001 {
        let sx = t.cx / t.ch_cx;
        let sy = t.cy / t.ch_cy;
        if (sx - 1.0).abs() > 0.001 || (sy - 1.0).abs() > 0.001 {
            ops.push(format!("scale({:.4}, {:.4})", sx, sy));
        }
    }
    if t.ch_x.abs() > 0.001 || t.ch_y.abs() > 0.001 {
        ops.push(format!("translate({:.2}, {:.2})", -t.ch_x, -t.ch_y));
    }
    ops.join(" ")
}

fn build_shape_transform(t: &ShapeTransform) -> String {
    let mut ops = Vec::new();
    if t.x.abs() > 0.001 || t.y.abs() > 0.001 {
        ops.push(format!("translate({:.2}, {:.2})", t.x, t.y));
    }
    push_rot_flip(&mut ops, t.rot_deg, t.flip_h, t.flip_v, t.w, t.h);
    ops.join(" ")
}

fn push_rot_flip(
    ops: &mut Vec<String>,
    rot_deg: f32,
    flip_h: bool,
    flip_v: bool,
    w: f32,
    h: f32,
) {
    if rot_deg.abs() > 0.01 {
        ops.push(format!(
            "rotate({:.2}, {:.2}, {:.2})",
            rot_deg,
            w / 2.0,
            h / 2.0
        ));
    }
    if flip_h || flip_v {
        let sx = if flip_h { -1.0 } else { 1.0 };
        let sy = if flip_v { -1.0 } else { 1.0 };
        let tx = if flip_h { w } else { 0.0 };
        let ty = if flip_v { h } else { 0.0 };
        ops.push(format!(
            "translate({:.2}, {:.2}) scale({:.0}, {:.0})",
            tx, ty, sx, sy
        ));
    }
}

pub(crate) fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HAlign;
    use crate::ir::drawing::{
        ArrowHead, ArrowKind, CustomPath, DashStyle, FillStyle, LineCap, LineJoin, PathCmd,
        ShapeTextBox, ShapeTextLine, StrokeStyle, TextVerticalAnchor,
    };

    #[test]
    fn renders_scene_shapes_and_markers_to_svg() {
        let scene = DrawingScene {
            width_pt: 200.0,
            height_pt: 50.0,
            pad_l: 2.0,
            pad_t: 2.0,
            pad_r: 2.0,
            pad_b: 2.0,
            extracted_labels: vec!["Flow".to_string()],
            has_geometry: true,
            nodes: vec![DrawingNode::Group {
                transform: GroupTransform::default(),
                children: vec![DrawingNode::Shape(ShapeNode {
                    transform: ShapeTransform {
                        w: 100.0,
                        h: 20.0,
                        ..ShapeTransform::default()
                    },
                    fill: FillStyle::Solid {
                        color: "#E3F2FD".to_string(),
                        opacity: None,
                    },
                    stroke: Some(StrokeStyle {
                        color: "#333333".to_string(),
                        opacity: None,
                        width_pt: 1.0,
                        linecap: LineCap::Butt,
                        linejoin: LineJoin::Miter,
                        dash: DashStyle::Solid,
                        head: None,
                        tail: Some(ArrowHead {
                            kind: ArrowKind::Triangle,
                            scale: 1.0,
                        }),
                    }),
                    geometry: Some(ShapeGeometry::CustomPaths(vec![CustomPath {
                        commands: vec![PathCmd::MoveTo(0.0, 10.0), PathCmd::LineTo(100.0, 10.0)],
                        fill_none: false,
                        stroke_disabled: false,
                    }])),
                    text_box: Some(ShapeTextBox {
                        l_ins: 4.0,
                        r_ins: 4.0,
                        t_ins: 2.0,
                        b_ins: 2.0,
                        v_anchor: TextVerticalAnchor::Center,
                        lines: vec![ShapeTextLine {
                            text: "Flow".to_string(),
                            align: HAlign::Center,
                            size_pt: 10.0,
                            bold: false,
                            italic: false,
                            color: "#111111".to_string(),
                            font: None,
                        }],
                    }),
                })],
            }],
        };

        let svg = render_scene_to_svg(&scene);
        assert!(svg.contains("<marker id=\"arrow-e-1\""));
        assert!(svg.contains("<path d=\"M 0.00 10.00 L 100.00 10.00\""));
        assert!(svg.contains("marker-end=\"url(#arrow-e-1)\""));
        assert!(svg.contains(">Flow</text>"));
    }
}
