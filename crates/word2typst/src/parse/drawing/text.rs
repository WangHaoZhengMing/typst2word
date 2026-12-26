//! Shape inner text extractor (`<wps:txbx>/<w:txbxContent>` and `<a:txBody>`).

use roxmltree::Node;

use crate::core::units::emu_to_pt;
use crate::ir::HAlign;
use crate::ir::drawing::{ShapeTextBox, ShapeTextLine, TextVerticalAnchor};
use crate::ooxml::xml::{attr, child};
use crate::ooxml::{StyleResolver, resolve_drawing_color};

pub fn parse_shape_text(
    wsp: Node<'_, '_>,
    is_txbox: bool,
    resolver: &StyleResolver,
    labels: &mut Vec<String>,
) -> Option<ShapeTextBox> {
    if child(wsp, "txbx").is_none() && child(wsp, "txBody").is_none() {
        return None;
    }

    let body_pr = child(wsp, "bodyPr")
        .or_else(|| child(wsp, "txBody").and_then(|tb| child(tb, "bodyPr")));
    let l_ins = body_pr.and_then(|n| attr(n, "lIns")).and_then(emu_to_pt).unwrap_or(4.0);
    let r_ins = body_pr.and_then(|n| attr(n, "rIns")).and_then(emu_to_pt).unwrap_or(4.0);
    let t_ins = body_pr.and_then(|n| attr(n, "tIns")).and_then(emu_to_pt).unwrap_or(3.0);
    let b_ins = body_pr.and_then(|n| attr(n, "bIns")).and_then(emu_to_pt).unwrap_or(3.0);
    let v_anchor = match body_pr
        .and_then(|n| attr(n, "anchor"))
        .unwrap_or(if is_txbox { "t" } else { "ctr" })
    {
        "b" => TextVerticalAnchor::Bottom,
        "ctr" => TextVerticalAnchor::Center,
        _ => TextVerticalAnchor::Top,
    };

    let mut lines = Vec::new();
    if let Some(txbx_content) = child(wsp, "txbx").and_then(|t| child(t, "txbxContent")) {
        for p in txbx_content
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "p")
        {
            if let Some(line) = extract_w_paragraph_line(p, resolver) {
                lines.push(line);
            }
        }
    } else if let Some(tx_body) = child(wsp, "txBody") {
        for p in tx_body
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "p")
        {
            if let Some(line) = extract_a_paragraph_line(p, resolver) {
                lines.push(line);
            }
        }
    }

    if lines.is_empty() {
        return None;
    }

    for line in &lines {
        let trimmed = line.text.trim();
        if !trimmed.is_empty() {
            labels.push(trimmed.to_string());
        }
    }

    Some(ShapeTextBox {
        l_ins,
        r_ins,
        t_ins,
        b_ins,
        v_anchor,
        lines,
    })
}

fn parse_drawing_align(raw: &str) -> HAlign {
    match raw.trim() {
        "center" | "ctr" => HAlign::Center,
        "right" | "r" | "end" => HAlign::Right,
        "both" | "distribute" | "just" | "justify" => HAlign::Justify,
        _ => HAlign::Left,
    }
}

fn extract_w_paragraph_line(p: Node<'_, '_>, resolver: &StyleResolver) -> Option<ShapeTextLine> {
    let ppr = child(p, "pPr");
    let align_raw = ppr
        .and_then(|n| child(n, "jc"))
        .and_then(|n| attr(n, "val"))
        .unwrap_or("center");

    let mut text = String::new();
    let mut size_pt = 9.5f32;
    let mut bold = false;
    let mut italic = false;
    let mut color = "#111111".to_string();
    let mut font: Option<String> = None;
    let mut styled_captured = false;

    for node in p.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "r" if !styled_captured => {
                if let Some(rpr) = child(node, "rPr") {
                    let rs = resolver.parse_rpr(rpr);
                    if let Some(sz) = rs.size_pt {
                        size_pt = sz;
                    }
                    if rs.bold == Some(true) {
                        bold = true;
                    }
                    if rs.italic == Some(true) {
                        italic = true;
                    }
                    if let Some(c) = rs.color_hex {
                        color = c;
                    }
                    font = rs.font_east_asia.or(rs.font_ascii);
                    styled_captured = true;
                }
            }
            "t" => {
                if let Some(t) = node.text() {
                    text.push_str(t);
                }
            }
            "tab" => text.push(' '),
            _ => {}
        }
    }

    if text.trim().is_empty() {
        return None;
    }

    Some(ShapeTextLine {
        text,
        align: parse_drawing_align(align_raw),
        size_pt,
        bold,
        italic,
        color,
        font,
    })
}

fn extract_a_paragraph_line(p: Node<'_, '_>, resolver: &StyleResolver) -> Option<ShapeTextLine> {
    let align_raw = child(p, "pPr")
        .and_then(|n| attr(n, "algn"))
        .unwrap_or("ctr");

    let mut text = String::new();
    let mut size_pt = 9.5f32;
    let mut bold = false;
    let mut italic = false;
    let mut color = "#111111".to_string();
    let mut font: Option<String> = None;
    let mut styled_captured = false;

    for r in p
        .children()
        .filter(|n| n.is_element() && matches!(n.tag_name().name(), "r" | "fld"))
    {
        if !styled_captured
            && let Some(rpr) = child(r, "rPr")
        {
            if let Some(sz) = attr(rpr, "sz").and_then(|v| v.parse::<f32>().ok()) {
                size_pt = sz / 100.0;
            }
            if attr(rpr, "b") == Some("1") {
                bold = true;
            }
            if attr(rpr, "i") == Some("1") {
                italic = true;
            }
            if let Some(sf) = child(rpr, "solidFill")
                && let Some((c, _)) = resolve_drawing_color(sf, &resolver.theme)
            {
                color = c;
            }
            font = child(rpr, "ea")
                .or_else(|| child(rpr, "latin"))
                .and_then(|f| attr(f, "typeface"))
                .map(str::to_string);
            styled_captured = true;
        }
        if let Some(t) = child(r, "t").and_then(|n| n.text()) {
            text.push_str(t);
        }
    }

    if text.trim().is_empty() {
        return None;
    }

    Some(ShapeTextLine {
        text,
        align: parse_drawing_align(align_raw),
        size_pt,
        bold,
        italic,
        color,
        font,
    })
}
