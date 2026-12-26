//! SVG shape inner text layout and `<text>` emission.

use std::fmt::Write;

use crate::ir::HAlign;
use crate::ir::drawing::{ShapeTextBox, TextVerticalAnchor};

use super::{SvgWriter, escape_xml};

pub(crate) fn emit_shape_text_box(w: &mut SvgWriter, tb: &ShapeTextBox, shape_w: f32, shape_h: f32) {
    if tb.lines.is_empty() {
        return;
    }

    let line_heights: Vec<f32> = tb.lines.iter().map(|l| (l.size_pt * 1.25).max(8.0)).collect();
    let total_h: f32 = line_heights.iter().sum();
    let inner_h = (shape_h - tb.t_ins - tb.b_ins).max(total_h);

    let mut cur_y = match tb.v_anchor {
        TextVerticalAnchor::Bottom => (shape_h - tb.b_ins - total_h).max(tb.t_ins),
        TextVerticalAnchor::Center => tb.t_ins + (inner_h - total_h) / 2.0,
        TextVerticalAnchor::Top => tb.t_ins,
    };

    for (line, lh) in tb.lines.iter().zip(line_heights.iter()) {
        let baseline_y = cur_y + line.size_pt * 0.85;
        let (x_pos, text_anchor) = match line.align {
            HAlign::Center => (shape_w / 2.0, "middle"),
            HAlign::Right => ((shape_w - tb.r_ins).max(tb.l_ins), "end"),
            HAlign::Left | HAlign::Justify => (tb.l_ins, "start"),
        };

        let mut attrs = format!(
            "x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"{text_anchor}\" font-size=\"{:.1}\" fill=\"{}\"",
            x_pos, baseline_y, line.size_pt, line.color
        );
        if let Some(font) = &line.font {
            let _ = write!(attrs, " font-family=\"{}\"", escape_xml(font));
        }
        if line.bold {
            attrs.push_str(" font-weight=\"bold\"");
        }
        if line.italic {
            attrs.push_str(" font-style=\"italic\"");
        }
        let _ = writeln!(
            w.body,
            "      <text {attrs}>{}</text>",
            escape_xml(&line.text)
        );
        cur_y += lh;
    }
}
