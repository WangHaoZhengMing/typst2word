//! SVG fill, gradient `<defs>`, stroke, arrowhead `<marker>`, and base64 image emission.

use std::fmt::Write;

use crate::ir::drawing::{
    ArrowHead, ArrowKind, DashStyle, EmbeddedImageNode, FillStyle, LineCap, LineJoin, StrokeStyle,
};

use super::SvgWriter;

#[derive(Clone)]
pub(crate) struct ResolvedPaint {
    pub value: String,
    pub opacity: Option<f32>,
}

impl ResolvedPaint {
    pub fn none() -> Self {
        Self {
            value: "none".to_string(),
            opacity: None,
        }
    }
}

pub(crate) struct ResolvedStroke {
    pub color: String,
    pub opacity: Option<f32>,
    pub width_pt: f32,
    pub linecap: &'static str,
    pub linejoin: &'static str,
    pub dasharray: Option<&'static str>,
    pub marker_start: Option<String>,
    pub marker_end: Option<String>,
}

pub(crate) fn resolve_fill_paint(w: &mut SvgWriter, fill: &FillStyle) -> ResolvedPaint {
    match fill {
        FillStyle::None => ResolvedPaint::none(),
        FillStyle::Solid { color, opacity } => ResolvedPaint {
            value: color.clone(),
            opacity: *opacity,
        },
        FillStyle::LinearGradient { angle_deg, stops } => {
            let rad = angle_deg.to_radians();
            let x1 = 50.0 - 50.0 * rad.cos();
            let y1 = 50.0 - 50.0 * rad.sin();
            let x2 = 50.0 + 50.0 * rad.cos();
            let y2 = 50.0 + 50.0 * rad.sin();

            let id = w.next_id("grad");
            let _ = writeln!(
                w.defs,
                "    <linearGradient id=\"{id}\" x1=\"{:.1}%\" y1=\"{:.1}%\" x2=\"{:.1}%\" y2=\"{:.1}%\">",
                x1, y1, x2, y2
            );
            for s in stops {
                if let Some(op) = s.opacity {
                    let _ = writeln!(
                        w.defs,
                        "      <stop offset=\"{:.1}%\" stop-color=\"{}\" stop-opacity=\"{:.3}\"/>",
                        s.pos_pct, s.color, op
                    );
                } else {
                    let _ = writeln!(
                        w.defs,
                        "      <stop offset=\"{:.1}%\" stop-color=\"{}\"/>",
                        s.pos_pct, s.color
                    );
                }
            }
            w.defs.push_str("    </linearGradient>\n");
            ResolvedPaint {
                value: format!("url(#{id})"),
                opacity: None,
            }
        }
    }
}

pub(crate) fn resolve_stroke_attrs(w: &mut SvgWriter, st: &StrokeStyle) -> ResolvedStroke {
    let linecap = match st.linecap {
        LineCap::Round => "round",
        LineCap::Square => "square",
        LineCap::Butt => "butt",
    };
    let linejoin = match st.linejoin {
        LineJoin::Round => "round",
        LineJoin::Bevel => "bevel",
        LineJoin::Miter => "miter",
    };
    let dasharray = match st.dash {
        DashStyle::Solid => None,
        DashStyle::Dot => Some("1.5,2"),
        DashStyle::Dash => Some("4,3"),
        DashStyle::LgDash => Some("7,3"),
        DashStyle::DashDot => Some("4,2,1.5,2"),
        DashStyle::LgDashDot => Some("7,2,1.5,2"),
        DashStyle::LgDashDotDot => Some("7,2,1.5,2,1.5,2"),
    };
    let marker_start = st
        .head
        .as_ref()
        .map(|h| register_arrow_marker(w, h, &st.color, true));
    let marker_end = st
        .tail
        .as_ref()
        .map(|t| register_arrow_marker(w, t, &st.color, false));

    ResolvedStroke {
        color: st.color.clone(),
        opacity: st.opacity,
        width_pt: st.width_pt,
        linecap,
        linejoin,
        dasharray,
        marker_start,
        marker_end,
    }
}

fn register_arrow_marker(
    w: &mut SvgWriter,
    arrow: &ArrowHead,
    color: &str,
    is_start: bool,
) -> String {
    let mw = 6.0 * arrow.scale;
    let mh = 6.0 * arrow.scale;
    let id = w.next_id(if is_start { "arrow-s" } else { "arrow-e" });
    let orient = if is_start {
        "auto-start-reverse"
    } else {
        "auto"
    };

    let shape = match arrow.kind {
        ArrowKind::Oval => format!("<circle cx=\"5\" cy=\"5\" r=\"3.5\" fill=\"{color}\"/>"),
        ArrowKind::Diamond => format!("<polygon points=\"1,5 5,1 9,5 5,9\" fill=\"{color}\"/>"),
        ArrowKind::Arrow => format!(
            "<path d=\"M 1 1.5 L 8.5 5 L 1 8.5\" fill=\"none\" stroke=\"{color}\" stroke-width=\"1.5\"/>"
        ),
        ArrowKind::Stealth => {
            format!("<polygon points=\"0.5,1 9.5,5 0.5,9 3,5\" fill=\"{color}\"/>")
        }
        ArrowKind::Triangle => {
            format!("<polygon points=\"0.5,1 9.5,5 0.5,9\" fill=\"{color}\"/>")
        }
    };

    let _ = writeln!(
        w.defs,
        "    <marker id=\"{id}\" viewBox=\"0 0 10 10\" refX=\"8.5\" refY=\"5\" markerWidth=\"{:.1}\" markerHeight=\"{:.1}\" orient=\"{orient}\">{shape}</marker>",
        mw, mh
    );
    format!("url(#{id})")
}

pub(crate) fn format_paint_attrs(fill: &ResolvedPaint, stroke: Option<&ResolvedStroke>) -> String {
    let mut out = format!("fill=\"{}\"", fill.value);
    if let Some(op) = fill.opacity {
        let _ = write!(out, " fill-opacity=\"{:.3}\"", op);
    }
    if let Some(st) = stroke {
        let _ = write!(
            out,
            " stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\"",
            st.color, st.width_pt, st.linecap, st.linejoin
        );
        if let Some(op) = st.opacity {
            let _ = write!(out, " stroke-opacity=\"{:.3}\"", op);
        }
        if let Some(dash) = st.dasharray {
            let _ = write!(out, " stroke-dasharray=\"{dash}\"");
        }
        if let Some(ms) = &st.marker_start {
            let _ = write!(out, " marker-start=\"{ms}\"");
        }
        if let Some(me) = &st.marker_end {
            let _ = write!(out, " marker-end=\"{me}\"");
        }
    } else {
        out.push_str(" stroke=\"none\"");
    }
    out
}

pub(crate) fn emit_embedded_image(w: &mut SvgWriter, img: &EmbeddedImageNode) {
    let b64 = encode_base64(&img.bytes);
    let _ = writeln!(
        w.body,
        "    <image x=\"{:.2}\" y=\"{:.2}\" width=\"{:.2}\" height=\"{:.2}\" href=\"data:{};base64,{b64}\"/>",
        img.x_pt, img.y_pt, img.w_pt, img.h_pt, img.mime
    );
}

/// Minimal zero-dependency RFC 4648 base64 encoder for embedding images inside SVG groups.
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_correctly() {
        assert_eq!(encode_base64(b"Man"), "TWFu");
        assert_eq!(encode_base64(b"Ma"), "TWE=");
        assert_eq!(encode_base64(b"M"), "TQ==");
    }
}
