//! SVG geometry rendering for `CustomPath` and preset geometries (`prstGeom`).

use std::fmt::Write;

use crate::ir::drawing::{CustomPath, PathCmd};

use super::SvgWriter;
use super::paint::{ResolvedPaint, ResolvedStroke, format_paint_attrs};

pub(crate) fn emit_cust_geom(
    w: &mut SvgWriter,
    paths: &[CustomPath],
    fill: &ResolvedPaint,
    stroke: Option<&ResolvedStroke>,
) {
    for path in paths {
        let mut d = String::new();
        for cmd in &path.commands {
            match cmd {
                PathCmd::MoveTo(x, y) => {
                    let _ = write!(d, "M {:.2} {:.2} ", x, y);
                }
                PathCmd::LineTo(x, y) => {
                    let _ = write!(d, "L {:.2} {:.2} ", x, y);
                }
                PathCmd::CubicTo(p0, p1, p2) => {
                    let _ = write!(
                        d,
                        "C {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} ",
                        p0.0, p0.1, p1.0, p1.1, p2.0, p2.1
                    );
                }
                PathCmd::QuadTo(p0, p1) => {
                    let _ = write!(d, "Q {:.2} {:.2} {:.2} {:.2} ", p0.0, p0.1, p1.0, p1.1);
                }
                PathCmd::ArcTo {
                    rx,
                    ry,
                    large_arc,
                    sweep,
                    end_x,
                    end_y,
                } => {
                    let _ = write!(
                        d,
                        "A {:.2} {:.2} 0 {} {} {:.2} {:.2} ",
                        rx,
                        ry,
                        u8::from(*large_arc),
                        u8::from(*sweep),
                        end_x,
                        end_y
                    );
                }
                PathCmd::Close => d.push_str("Z "),
            }
        }

        let d_trimmed = d.trim();
        if d_trimmed.is_empty() {
            continue;
        }

        let eff_fill = if path.fill_none {
            ResolvedPaint::none()
        } else {
            fill.clone()
        };
        let eff_stroke = if path.stroke_disabled { None } else { stroke };
        let style_attrs = format_paint_attrs(&eff_fill, eff_stroke);
        let _ = writeln!(w.body, "      <path d=\"{d_trimmed}\" {style_attrs}/>");
    }
}

pub(crate) fn emit_prst_geom(
    b: &mut SvgWriter,
    prst: &str,
    adj: Option<f32>,
    w: f32,
    h: f32,
    fill: &ResolvedPaint,
    stroke: Option<&ResolvedStroke>,
) {
    let style_attrs = format_paint_attrs(fill, stroke);
    let no_fill_attrs = format_paint_attrs(&ResolvedPaint::none(), stroke);

    match prst {
        "line" | "straightConnector1" => {
            let _ = writeln!(
                b.body,
                "      <line x1=\"0\" y1=\"0\" x2=\"{:.2}\" y2=\"{:.2}\" {no_fill_attrs}/>",
                w, h
            );
        }
        "bentConnector2" => {
            let _ = writeln!(
                b.body,
                "      <polyline points=\"0,0 {:.2},0 {:.2},{:.2}\" {no_fill_attrs}/>",
                w, w, h
            );
        }
        "bentConnector3" => {
            let mid = w * adj.unwrap_or(50000.0) / 100000.0;
            let _ = writeln!(
                b.body,
                "      <polyline points=\"0,0 {:.2},0 {:.2},{:.2} {:.2},{:.2}\" {no_fill_attrs}/>",
                mid, mid, h, w, h
            );
        }
        "ellipse" => {
            let _ = writeln!(
                b.body,
                "      <ellipse cx=\"{:.2}\" cy=\"{:.2}\" rx=\"{:.2}\" ry=\"{:.2}\" {style_attrs}/>",
                w / 2.0,
                h / 2.0,
                w / 2.0,
                h / 2.0
            );
        }
        "roundRect" | "flowChartTerminator" => {
            let ratio = if prst == "flowChartTerminator" {
                0.5
            } else {
                adj.unwrap_or(16667.0) / 100000.0
            };
            let r = (w.min(h) * ratio).clamp(0.0, w.min(h) / 2.0);
            let _ = writeln!(
                b.body,
                "      <rect x=\"0\" y=\"0\" width=\"{:.2}\" height=\"{:.2}\" rx=\"{:.2}\" ry=\"{:.2}\" {style_attrs}/>",
                w, h, r, r
            );
        }
        "triangle" => {
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                w / 2.0,
                w,
                h,
                h
            );
        }
        "rtTriangle" => {
            let _ = writeln!(
                b.body,
                "      <polygon points=\"0,0 {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                w, h, h
            );
        }
        "diamond" | "flowChartDecision" => {
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},{:.2} {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                w / 2.0,
                w,
                h / 2.0,
                w / 2.0,
                h,
                h / 2.0
            );
        }
        "parallelogram" | "flowChartInputOutput" => {
            let dx = (w * adj.unwrap_or(20000.0) / 100000.0).min(w * 0.45);
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},0 {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                dx,
                w,
                w - dx,
                h,
                h
            );
        }
        "trapezoid" => {
            let dx = (w * adj.unwrap_or(20000.0) / 100000.0).min(w * 0.45);
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},0 {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                dx,
                w - dx,
                w,
                h,
                h
            );
        }
        "hexagon" => {
            let dx = w * 0.25;
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},0 {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                dx,
                w - dx,
                w,
                h / 2.0,
                w - dx,
                h,
                dx,
                h,
                h / 2.0
            );
        }
        "pentagon" | "homePlate" => {
            let tip = w * 0.75;
            let _ = writeln!(
                b.body,
                "      <polygon points=\"0,0 {:.2},0 {:.2},{:.2} {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                tip,
                w,
                h / 2.0,
                tip,
                h,
                h
            );
        }
        "rightArrow" => {
            let head = (w * 0.35).min(h * 0.75);
            let shaft_x = (w - head).max(0.0);
            let y1 = h * 0.25;
            let y2 = h * 0.75;
            let _ = writeln!(
                b.body,
                "      <polygon points=\"0,{:.2} {:.2},{:.2} {:.2},0 {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                y1, shaft_x, y1, shaft_x, w, h / 2.0, shaft_x, h, shaft_x, y2, y2
            );
        }
        "leftArrow" => {
            let head = (w * 0.35).min(h * 0.75);
            let y1 = h * 0.25;
            let y2 = h * 0.75;
            let _ = writeln!(
                b.body,
                "      <polygon points=\"0,{:.2} {:.2},0 {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2}\" {style_attrs}/>",
                h / 2.0, head, head, y1, w, y1, w, y2, head, y2, head, h
            );
        }
        "downArrow" => {
            let head = (h * 0.35).min(w * 0.75);
            let shaft_y = (h - head).max(0.0);
            let x1 = w * 0.25;
            let x2 = w * 0.75;
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},0 {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} 0,{:.2} {:.2},{:.2}\" {style_attrs}/>",
                x1, x2, x2, shaft_y, w, shaft_y, w / 2.0, h, shaft_y, x1, shaft_y
            );
        }
        "upArrow" => {
            let head = (h * 0.35).min(w * 0.75);
            let x1 = w * 0.25;
            let x2 = w * 0.75;
            let _ = writeln!(
                b.body,
                "      <polygon points=\"{:.2},0 {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} {:.2},{:.2} 0,{:.2}\" {style_attrs}/>",
                w / 2.0, w, head, x2, head, x2, h, x1, h, x1, head, head
            );
        }
        _ => {
            if w > 0.0 && h > 0.0 {
                let _ = writeln!(
                    b.body,
                    "      <rect x=\"0\" y=\"0\" width=\"{:.2}\" height=\"{:.2}\" {style_attrs}/>",
                    w, h
                );
            }
        }
    }
}
