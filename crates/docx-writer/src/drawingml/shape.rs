//! Typst shapes -> `<wps:wsp>` (preset or custom geometry, fill, outline, text box body).

use crate::drawingml::geometry::build_cust_geom_xml;
use crate::drawingml::line::build_ln_xml;
use crate::drawingml::textbox::render_textbox_blocks_with_first_override;
use crate::writer::DocxWriter;
use word_construct::model::{
    BlockNode, CurveSegmentIr, InlineNode, ShapeIr, ShapeKindIr, SidesPtIr,
};
use word_construct::shape::SolvedShapeGeometry;
use word_construct::units::pt_to_emu;

/// Build a `<w:r><w:drawing>...</w:drawing></w:r>` XML fragment for a `BlockNode::ShapeBlock`.
pub(crate) fn shape_to_drawingml_run(writer: &mut DocxWriter<'_>, shape: &ShapeIr) -> String {
    shape_to_drawingml_run_inner(writer, shape, false)
}

/// Build an inline `<w:r>...<wp:inline>...</wp:inline>...</w:r>` for an `InlineNode::ShapeInline`,
/// consuming pre-solved `<wp:effectExtent>`, `<wps:bodyPr>`, and `<w:position>` geometry from `WordDocument`.
pub(crate) fn shape_to_inline_drawingml_run(
    writer: &mut DocxWriter<'_>,
    shape: &ShapeIr,
) -> String {
    shape_to_drawingml_run_inner(writer, shape, true)
}

fn shape_to_drawingml_run_inner(
    writer: &mut DocxWriter<'_>,
    shape: &ShapeIr,
    is_inline: bool,
) -> String {
    let solved = writer.doc.resolve_shape_geometry(shape, is_inline);
    let draw_id = writer.alloc_drawing_id();
    let (orig_w_pt, orig_h_pt) = effective_shape_dimensions(shape);
    let ins = solved.body_inset_pt;
    let min_table_w_pt = shape
        .body
        .iter()
        .filter_map(|b| match b {
            BlockNode::Table(tbl) => Some(tbl.total_width_pt()),
            _ => None,
        })
        .fold(0.0_f64, f64::max);
    let mut w_pt = orig_w_pt;
    if min_table_w_pt > 0.0 {
        w_pt = w_pt.max(min_table_w_pt + ins.left.max(0.0) + ins.right.max(0.0) + 2.0);
    }
    let is_borderless = shape.fill.is_none()
        && shape.stroke.is_none()
        && !shape.borders.has_any();
    let unwrapped_align = if is_borderless {
        writer.doc.textbox_unwrapped_text_align(shape)
    } else {
        None
    };
    // For borderless centered/right-aligned single-line textboxes we must keep `wrap="square"`
    // so Word preserves explicit `cx` for alignment; expand `w_pt` to cover Word's shaped
    // advance (1.0em CJK punctuation + `<w:spacing>` per char + bold) so it never wraps.
    if is_borderless && !solved.no_text_wrap && unwrapped_align.is_some() {
        let req_w = estimate_textbox_max_line_width_pt(shape, ins);
        if req_w > w_pt {
            w_pt = req_w;
        }
    }
    let min_body_h_pt = if shape.body.is_empty() {
        0.0
    } else {
        estimate_textbox_min_height_pt(writer, shape, w_pt, ins, solved.no_text_wrap)
    };
    let has_nested_table = min_table_w_pt > 0.0;
    let use_autofit =
        !shape.body.is_empty() && (has_nested_table || is_borderless || orig_h_pt <= min_body_h_pt + 4.0);
    let h_pt = if !shape.body.is_empty() && !use_autofit {
        orig_h_pt.max(min_body_h_pt)
    } else {
        orig_h_pt
    };
    let cx = pt_to_emu(w_pt * shape.scale_x.abs().max(0.05)).max(12700);
    let cy = pt_to_emu(h_pt * shape.scale_y.abs().max(0.05)).max(12700);

    // Pad extent margins slightly when stroke is present so borders aren't clipped
    let stroke_pad_emu = shape
        .stroke
        .as_ref()
        .or(shape.borders.top.as_ref())
        .map(|s| pt_to_emu(s.thickness_pt).max(6350))
        .unwrap_or(0);
    let top_pad_emu = stroke_pad_emu + pt_to_emu(solved.inline_extra_top_pt).max(0);
    let bot_pad_emu = stroke_pad_emu + pt_to_emu(solved.inline_extra_bottom_pt).max(0);
    let rpr_xml = solved
        .run_position_half_pt
        .map_or_else(String::new, |hp| {
            format!(r#"<w:rPr><w:position w:val="{hp}"/></w:rPr>"#)
        });

    let wsp_xml = build_wsp_xml(
        writer,
        shape,
        None,
        cx,
        cy,
        Some(solved),
    );

    if let Some((dx_pt, dy_pt)) = shape.placed_offset_pt {
        let extra_w = (w_pt - orig_w_pt).max(0.0);
        let eff_dx_pt = if extra_w > 0.1 {
            match unwrapped_align {
                Some(word_construct::model::HAlignIr::Left) => dx_pt,
                Some(word_construct::model::HAlignIr::Right) => (dx_pt - extra_w).max(0.0),
                _ => (dx_pt - 0.5 * extra_w).max(0.0),
            }
        } else {
            dx_pt
        };
        let dx_emu = pt_to_emu(eff_dx_pt);
        let dy_emu = pt_to_emu(dy_pt);
        let (rel_h, rel_v) = if shape.placed_page_relative {
            ("page", "page")
        } else {
            ("column", "paragraph")
        };
        let rel_h_z = 25165824u32.saturating_add(draw_id.saturating_mul(1024));
        let behind_doc = if shape.placed_behind_text { 1 } else { 0 };
        return format!(
            concat!(
                r#"<w:r>"#,
                r#"<w:drawing>"#,
                r#"<wp:anchor distT="0" distB="0" distL="0" distR="0" simplePos="0" relativeHeight="{rel_h_z}" behindDoc="{behind_doc}" locked="0" layoutInCell="1" allowOverlap="1" "#,
                r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
                r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
                r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" "#,
                r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
                r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">"#,
                r#"<wp:simplePos x="0" y="0"/>"#,
                r#"<wp:positionH relativeFrom="{rel_h}"><wp:posOffset>{dx_emu}</wp:posOffset></wp:positionH>"#,
                r#"<wp:positionV relativeFrom="{rel_v}"><wp:posOffset>{dy_emu}</wp:posOffset></wp:positionV>"#,
                r#"<wp:extent cx="{cx}" cy="{cy}"/>"#,
                r#"<wp:effectExtent l="{pad}" t="{pad}" r="{pad}" b="{pad}"/>"#,
                r#"<wp:wrapNone/>"#,
                r#"<wp:docPr id="{id}" name="TypstShape_{id}"/>"#,
                r#"<wp:cNvGraphicFramePr/>"#,
                r#"<a:graphic>"#,
                r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
                r#"{wsp}"#,
                r#"</a:graphicData>"#,
                r#"</a:graphic>"#,
                r#"</wp:anchor>"#,
                r#"</w:drawing>"#,
                r#"</w:r>"#
            ),
            rel_h_z = rel_h_z,
            behind_doc = behind_doc,
            rel_h = rel_h,
            rel_v = rel_v,
            dx_emu = dx_emu,
            dy_emu = dy_emu,
            cx = cx,
            cy = cy,
            pad = stroke_pad_emu,
            id = draw_id,
            wsp = wsp_xml
        );
    }

    format!(
        concat!(
            r#"<w:r>{rpr}"#,
            r#"<w:drawing>"#,
            r#"<wp:inline distT="0" distB="0" distL="0" distR="0" "#,
            r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
            r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
            r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" "#,
            r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
            r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">"#,
            r#"<wp:extent cx="{cx}" cy="{cy}"/>"#,
            r#"<wp:effectExtent l="{pad}" t="{tpad}" r="{pad}" b="{bpad}"/>"#,
            r#"<wp:docPr id="{id}" name="TypstShape_{id}"/>"#,
            r#"<wp:cNvGraphicFramePr/>"#,
            r#"<a:graphic>"#,
            r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingShape">"#,
            r#"{wsp}"#,
            r#"</a:graphicData>"#,
            r#"</a:graphic>"#,
            r#"</wp:inline>"#,
            r#"</w:drawing>"#,
            r#"</w:r>"#
        ),
        rpr = rpr_xml,
        cx = cx,
        cy = cy,
        pad = stroke_pad_emu,
        tpad = top_pad_emu,
        bpad = bot_pad_emu,
        id = draw_id,
        wsp = wsp_xml
    )
}

pub(crate) fn effective_shape_dimensions(shape: &ShapeIr) -> (f64, f64) {
    match &shape.kind {
        ShapeKindIr::Line {
            x1_pt,
            y1_pt,
            x2_pt,
            y2_pt,
        } => {
            let dx = (x2_pt - x1_pt).abs();
            let dy = (y2_pt - y1_pt).abs();
            (
                shape.width_pt.max(dx).max(1.0),
                shape.height_pt.max(dy).max(1.0),
            )
        }
        _ => (shape.width_pt.max(1.0), shape.height_pt.max(1.0)),
    }
}

pub(crate) fn build_wsp_xml(
    writer: &mut DocxWriter<'_>,
    shape: &ShapeIr,
    group_offset_emu: Option<(i64, i64)>,
    cx: i64,
    cy: i64,
    solved_geom: Option<SolvedShapeGeometry>,
) -> String {
    let sp_id = writer.alloc_drawing_id();
    let (off_x, off_y) = group_offset_emu.unwrap_or((0, 0));

    let mut xfrm_attrs = String::new();
    if shape.rotation_deg.abs() > 0.01 {
        let rot = (shape.rotation_deg * 60000.0).round() as i64;
        xfrm_attrs.push_str(&format!(r#" rot="{rot}""#));
    }

    let (flip_h, flip_v) = match &shape.kind {
        ShapeKindIr::Line {
            x1_pt,
            y1_pt,
            x2_pt,
            y2_pt,
        } => (x2_pt < x1_pt, y2_pt < y1_pt),
        _ => (shape.scale_x < 0.0, shape.scale_y < 0.0),
    };
    if flip_h {
        xfrm_attrs.push_str(r#" flipH="1""#);
    }
    if flip_v {
        xfrm_attrs.push_str(r#" flipV="1""#);
    }

    let is_line_connector = matches!(shape.kind, ShapeKindIr::Line { .. }) && shape.body.is_empty();
    let c_nv_tag = if is_line_connector {
        "<wps:cNvCnPr/>"
    } else if !shape.body.is_empty() {
        r#"<wps:cNvSpPr txBox="1"/>"#
    } else {
        r#"<wps:cNvSpPr/>"#
    };

    let geom_xml = match &shape.kind {
        ShapeKindIr::Rect => {
            if let Some(radius) = shape.corner_radius_pt
                && radius > 0.1
            {
                let min_side = shape.width_pt.min(shape.height_pt).max(1.0);
                let adj = ((radius / min_side) * 100000.0).clamp(0.0, 50000.0).round() as i64;
                format!(
                    r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val {adj}"/></a:avLst></a:prstGeom>"#
                )
            } else {
                r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#.to_string()
            }
        }
        ShapeKindIr::Ellipse => r#"<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom>"#.to_string(),
        ShapeKindIr::Line { .. } => {
            // For horizontal or vertical lines, ensure extent along the zero axis is at least 0
            r#"<a:prstGeom prst="line"><a:avLst/></a:prstGeom>"#.to_string()
        }
        ShapeKindIr::Polygon { points_pt } => {
            let mut segs = Vec::with_capacity(points_pt.len() + 1);
            for (idx, &(x_pt, y_pt)) in points_pt.iter().enumerate() {
                if idx == 0 {
                    segs.push(CurveSegmentIr::MoveTo { x_pt, y_pt });
                } else {
                    segs.push(CurveSegmentIr::LineTo { x_pt, y_pt });
                }
            }
            segs.push(CurveSegmentIr::Close);
            build_cust_geom_xml(&segs, cx, cy, 0.0, 0.0)
        }
        ShapeKindIr::CustomPath { segments } => build_cust_geom_xml(segments, cx, cy, 0.0, 0.0),
    };

    let fill_xml = if is_line_connector {
        String::new()
    } else if let Some(ref hex) = shape.fill {
        format!(r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#)
    } else {
        r#"<a:noFill/>"#.to_string()
    };

    let effective_stroke = shape
        .stroke
        .as_ref()
        .or(shape.borders.top.as_ref())
        .or(shape.borders.left.as_ref())
        .or(shape.borders.bottom.as_ref())
        .or(shape.borders.right.as_ref());
    let ln_xml = build_ln_xml(effective_stroke);

    let (line_cx, line_cy) = if matches!(shape.kind, ShapeKindIr::Line { .. }) {
        match &shape.kind {
            ShapeKindIr::Line {
                x1_pt,
                y1_pt,
                x2_pt,
                y2_pt,
            } => (
                pt_to_emu((x2_pt - x1_pt).abs()),
                pt_to_emu((y2_pt - y1_pt).abs()),
            ),
            _ => (cx, cy),
        }
    } else {
        (cx, cy)
    };

    let txbx_and_body_pr = if shape.body.is_empty() {
        r#"<wps:bodyPr/>"#.to_string()
    } else {
        let has_nested_table = shape
            .body
            .iter()
            .any(|b| matches!(b, BlockNode::Table(_)));
        let ins = solved_geom.map_or(shape.inset, |g| g.body_inset_pt);
        let first_para_exact = solved_geom.and_then(|g| g.first_para_exact);
        let l_ins = pt_to_emu(ins.left.max(0.0));
        let t_ins = pt_to_emu(ins.top.max(0.0));
        let r_ins = pt_to_emu(ins.right.max(0.0));
        let b_ins = pt_to_emu(ins.bottom.max(0.0));
        let anchor = if matches!(shape.kind, ShapeKindIr::Rect) {
            "t"
        } else {
            "ctr"
        };
        let wrap_mode = if solved_geom.is_some_and(|g| g.no_text_wrap) {
            "none"
        } else {
            "square"
        };
        let is_borderless = shape.fill.is_none()
            && shape.stroke.is_none()
            && !shape.borders.has_any();
        let cur_w_pt = (cx as f64 / 12700.0).max(24.0);
        let cur_h_pt = cy as f64 / 12700.0;
        let no_wrap = solved_geom.is_some_and(|g| g.no_text_wrap);
        let min_body_h_pt = estimate_textbox_min_height_pt(writer, shape, cur_w_pt, ins, no_wrap);
        let autofit_xml = if has_nested_table || is_borderless || cur_h_pt <= min_body_h_pt + 4.0 {
            "<a:spAutoFit/>"
        } else {
            "<a:noAutofit/>"
        };
        let inner_paras =
            render_textbox_blocks_with_first_override(writer, &shape.body, first_para_exact);
        format!(
            concat!(
                r#"<wps:txbx><w:txbxContent>{paras}</w:txbxContent></wps:txbx>"#,
                r#"<wps:bodyPr rot="0" vert="horz" wrap="{wrap}" "#,
                r#"lIns="{l}" tIns="{t}" rIns="{r}" bIns="{b}" anchor="{anchor}">"#,
                r#"{autofit}"#,
                r#"</wps:bodyPr>"#
            ),
            paras = inner_paras,
            wrap = wrap_mode,
            l = l_ins,
            t = t_ins,
            r = r_ins,
            b = b_ins,
            anchor = anchor,
            autofit = autofit_xml,
        )
    };

    format!(
        concat!(
            r#"<wps:wsp>"#,
            r#"<wps:cNvPr id="{id}" name="Shape_{id}"/>"#,
            r#"{cnv}"#,
            r#"<wps:spPr>"#,
            r#"<a:xfrm{xfrm_attrs}>"#,
            r#"<a:off x="{off_x}" y="{off_y}"/>"#,
            r#"<a:ext cx="{cx}" cy="{cy}"/>"#,
            r#"</a:xfrm>"#,
            r#"{geom}"#,
            r#"{fill}"#,
            r#"{ln}"#,
            r#"</wps:spPr>"#,
            r#"{body}"#,
            r#"</wps:wsp>"#
        ),
        id = sp_id,
        cnv = c_nv_tag,
        xfrm_attrs = xfrm_attrs,
        off_x = off_x,
        off_y = off_y,
        cx = line_cx,
        cy = line_cy,
        geom = geom_xml,
        fill = fill_xml,
        ln = ln_xml,
        body = txbx_and_body_pr,
    )
}

fn estimate_textbox_max_line_width_pt(shape: &ShapeIr, ins: SidesPtIr) -> f64 {
    let metrics = word_construct::WordFontMetricsProvider::new();
    let mut max_adv = 0.0_f64;
    for block in &shape.body {
        let (inlines, default_sz) = match block {
            BlockNode::Paragraph { content, style, .. } => (
                content.as_slice(),
                word_construct::model::dominant_inline_font_size_pt(
                    content,
                    style.resolved_font_size_pt.unwrap_or(11.0),
                )
                .max(6.0),
            ),
            BlockNode::Heading { content, .. } | BlockNode::Title { content, .. } => (
                content.as_slice(),
                word_construct::model::dominant_inline_font_size_pt(content, 14.0).max(6.0),
            ),
            _ => continue,
        };
        let mut cur_line = 0.0_f64;
        for inl in inlines {
            if matches!(inl, InlineNode::LineBreak) {
                max_adv = max_adv.max(cur_line);
                cur_line = 0.0;
            } else {
                cur_line +=
                    estimate_textbox_inlines_advance_pt(std::slice::from_ref(inl), default_sz, &metrics);
            }
        }
        max_adv = max_adv.max(cur_line);
    }
    if max_adv <= 0.5 {
        return 0.0;
    }
    max_adv + ins.left.max(0.0) + ins.right.max(0.0) + 4.0
}

fn estimate_textbox_min_height_pt(
    writer: &DocxWriter<'_>,
    shape: &ShapeIr,
    box_w_pt: f64,
    ins: SidesPtIr,
    no_text_wrap: bool,
) -> f64 {
    let avail_w = (box_w_pt - ins.left.max(0.0) - ins.right.max(0.0) - 2.0).max(24.0);
    let metrics = word_construct::WordFontMetricsProvider::new();
    let mut body_h = ins.top.max(0.0) + ins.bottom.max(0.0);
    for block in &shape.body {
        body_h += match block {
            BlockNode::Paragraph {
                id, content, style, ..
            } => {
                let sz = word_construct::model::dominant_inline_font_size_pt(
                    content,
                    style.resolved_font_size_pt.unwrap_or(11.0),
                )
                .max(6.0);
                let line_dxa = writer
                    .doc
                    .resolve_paragraph_line_dxa(*id, content, style.line_spacing_pt)
                    .max(240);
                let line_h = sz * 1.30 * (line_dxa as f64 / 240.0);
                let explicit_breaks = content
                    .iter()
                    .filter(|inl| matches!(inl, InlineNode::LineBreak))
                    .count();
                let wrap_lines = if no_text_wrap {
                    1
                } else {
                    let adv_pt = estimate_textbox_inlines_advance_pt(content, sz, &metrics);
                    ((adv_pt / avail_w).ceil() as usize).max(1)
                };
                let lines_cnt = wrap_lines.max(explicit_breaks + 1) as f64;
                lines_cnt * line_h + style.space_after_pt.max(0.0)
            }
            BlockNode::Heading { content, .. } | BlockNode::Title { content, .. } => {
                let sz =
                    word_construct::model::dominant_inline_font_size_pt(content, 14.0).max(6.0);
                sz * 1.35 + 4.0
            }
            BlockNode::CodeBlock { id, lines, .. } => {
                let (line_dxa, _) = writer.doc.resolve_code_block_line_spacing(*id, lines);
                let sz = lines
                    .iter()
                    .flatten()
                    .find_map(|r| r.font_size_pt)
                    .unwrap_or(9.6);
                let line_h = sz * 1.25 * (line_dxa.max(200) as f64 / 240.0);
                (lines.len().max(1) as f64) * line_h
            }
            BlockNode::Table(tbl) => tbl
                .rows
                .iter()
                .map(|r| r.height_pt.unwrap_or(16.0))
                .sum::<f64>(),
            _ => 14.0,
        };
    }
    body_h
}

fn estimate_textbox_inlines_advance_pt(
    inlines: &[InlineNode],
    default_sz: f64,
    metrics: &word_construct::WordFontMetricsProvider,
) -> f64 {
    let mut sum = 0.0_f64;
    for inl in inlines {
        match inl {
            InlineNode::Text(r) => {
                let sz = r.font_size_pt.unwrap_or(default_sz);
                let base =
                    metrics.text_advance_pt(r.font_family.as_deref(), None, sz, r.bold, &r.text);
                // Word applies `<w:spacing>` after every character including the final glyph.
                let tracking = r.tracking_pt.unwrap_or(0.0).max(0.0) * r.text.chars().count() as f64;
                sum += base + tracking;
            }
            InlineNode::HorizontalSpace { width_pt, .. } => sum += *width_pt,
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. }
            | InlineNode::Field { content, .. } => {
                sum += estimate_textbox_inlines_advance_pt(content, default_sz, metrics);
            }
            _ => {}
        }
    }
    sum
}
