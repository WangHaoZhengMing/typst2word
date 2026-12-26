//! DrawingML fill, gradient, stroke, dash, and arrowhead parsers.

use roxmltree::Node;

use crate::core::units::emu_to_pt;
use crate::ir::drawing::{
    ArrowHead, ArrowKind, DashStyle, FillStyle, GradientStop, LineCap, LineJoin, StrokeStyle,
};
use crate::ooxml::xml::{attr, child};
use crate::ooxml::{StyleResolver, resolve_drawing_color};

pub fn parse_fill(sp_pr: Node<'_, '_>, wsp: Node<'_, '_>, resolver: &StyleResolver) -> FillStyle {
    if child(sp_pr, "noFill").is_some() {
        return FillStyle::None;
    }
    if let Some(sf) = child(sp_pr, "solidFill")
        && let Some((color, opacity)) = resolve_drawing_color(sf, &resolver.theme)
    {
        return FillStyle::Solid { color, opacity };
    }
    if let Some(gf) = child(sp_pr, "gradFill")
        && let Some(grad) = parse_linear_gradient(gf, resolver)
    {
        return grad;
    }
    if let Some(fill_ref) = child(wsp, "style").and_then(|st| child(st, "fillRef"))
        && attr(fill_ref, "idx") != Some("0")
        && let Some((color, opacity)) = resolve_drawing_color(fill_ref, &resolver.theme)
    {
        return FillStyle::Solid { color, opacity };
    }

    FillStyle::None
}

fn parse_linear_gradient(gf: Node<'_, '_>, resolver: &StyleResolver) -> Option<FillStyle> {
    let gs_lst = child(gf, "gsLst")?;
    let mut stops = Vec::new();
    for gs in gs_lst
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "gs")
    {
        let pos_pct = attr(gs, "pos")
            .and_then(|v| v.parse::<f32>().ok())
            .map(|p| (p / 1000.0).clamp(0.0, 100.0))
            .unwrap_or(0.0);
        if let Some((color, opacity)) = resolve_drawing_color(gs, &resolver.theme) {
            stops.push(GradientStop {
                pos_pct,
                color,
                opacity,
            });
        }
    }
    if stops.is_empty() {
        return None;
    }
    let angle_deg = child(gf, "lin")
        .and_then(|l| attr(l, "ang"))
        .and_then(|v| v.parse::<f32>().ok())
        .map(|a| a / 60000.0)
        .unwrap_or(0.0);

    Some(FillStyle::LinearGradient { angle_deg, stops })
}

pub fn parse_stroke(
    sp_pr: Node<'_, '_>,
    wsp: Node<'_, '_>,
    resolver: &StyleResolver,
) -> Option<StrokeStyle> {
    if let Some(ln_node) = child(sp_pr, "ln") {
        if child(ln_node, "noFill").is_some() {
            return None;
        }
        let color_alpha = child(ln_node, "solidFill")
            .and_then(|sf| resolve_drawing_color(sf, &resolver.theme))
            .or_else(|| {
                child(wsp, "style")
                    .and_then(|st| child(st, "lnRef"))
                    .filter(|r| attr(*r, "idx") != Some("0"))
                    .and_then(|r| resolve_drawing_color(r, &resolver.theme))
            });

        let (color, opacity) = color_alpha?;
        let width_pt = attr(ln_node, "w")
            .and_then(emu_to_pt)
            .unwrap_or(0.75)
            .max(0.25);

        let linecap = match attr(ln_node, "cap") {
            Some("rnd") => LineCap::Round,
            Some("sq") => LineCap::Square,
            _ => LineCap::Butt,
        };
        let linejoin = if child(ln_node, "round").is_some() {
            LineJoin::Round
        } else if child(ln_node, "bevel").is_some() {
            LineJoin::Bevel
        } else {
            LineJoin::Miter
        };

        let dash = child(ln_node, "prstDash")
            .and_then(|d| attr(d, "val"))
            .map(|v| match v {
                "dot" | "sysDot" => DashStyle::Dot,
                "dash" | "sysDash" => DashStyle::Dash,
                "lgDash" => DashStyle::LgDash,
                "dashDot" | "sysDashDot" => DashStyle::DashDot,
                "lgDashDot" => DashStyle::LgDashDot,
                "lgDashDotDot" | "sysDashDotDot" => DashStyle::LgDashDotDot,
                _ => DashStyle::Solid,
            })
            .unwrap_or(DashStyle::Solid);

        let head = child(ln_node, "headEnd").and_then(parse_arrow_head);
        let tail = child(ln_node, "tailEnd").and_then(parse_arrow_head);

        return Some(StrokeStyle {
            color,
            opacity,
            width_pt,
            linecap,
            linejoin,
            dash,
            head,
            tail,
        });
    }

    if let Some(ln_ref) = child(wsp, "style").and_then(|st| child(st, "lnRef"))
        && attr(ln_ref, "idx") != Some("0")
        && let Some((color, opacity)) = resolve_drawing_color(ln_ref, &resolver.theme)
    {
        return Some(StrokeStyle {
            color,
            opacity,
            width_pt: 0.75,
            linecap: LineCap::Butt,
            linejoin: LineJoin::Miter,
            dash: DashStyle::Solid,
            head: None,
            tail: None,
        });
    }

    None
}

fn parse_arrow_head(end_node: Node<'_, '_>) -> Option<ArrowHead> {
    let kind = match attr(end_node, "type").unwrap_or("none") {
        "none" => return None,
        "oval" => ArrowKind::Oval,
        "diamond" => ArrowKind::Diamond,
        "arrow" => ArrowKind::Arrow,
        "stealth" => ArrowKind::Stealth,
        _ => ArrowKind::Triangle,
    };
    let scale = match attr(end_node, "len").unwrap_or("med") {
        "sm" => 0.75,
        "lg" => 1.35,
        _ => 1.0,
    };
    Some(ArrowHead { kind, scale })
}
