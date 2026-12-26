//! CeTZ canvases -> `<wpg:wgp>` group of path shapes and positioned text/formula labels.

use crate::drawingml::geometry::{build_cust_geom_xml, compute_segments_bbox};
use crate::drawingml::line::build_ln_xml;
use crate::drawingml::shape::build_wsp_xml;
use crate::drawingml::textbox::render_inline_nodes_as_txbx_para;
use crate::writer::DocxWriter;
use word_construct::cetz::CetzLabelConstruct;
use word_construct::model::{
    CetzCanvasIr, CetzLabelDrawableIr, CetzPathDrawableIr, HAlignIr, ShapeIr, ShapeKindIr,
    VAlignIr,
};
use word_construct::units::pt_to_emu;

/// Build a `<w:r><w:drawing>...</w:drawing></w:r>` XML fragment for a `CetzCanvasIr`
/// using a native WordprocessingGroup (`<wpg:wgp>`).
pub(crate) fn cetz_canvas_to_drawingml_run(
    writer: &mut DocxWriter<'_>,
    canvas: &CetzCanvasIr,
) -> String {
    let group_id = writer.alloc_drawing_id();
    let top_pad_pt = word_construct::cetz::canvas_top_pad_pt(canvas);
    let total_height_pt = canvas.height_pt + top_pad_pt;
    let cx = pt_to_emu(canvas.width_pt.max(10.0)).max(12700);
    let cy = pt_to_emu(total_height_pt.max(10.0)).max(12700);

    let mut children_xml = String::new();

    // 1. Optional canvas background rectangle
    if let Some(ref bg_hex) = canvas.background {
        let bg_shape = ShapeIr {
            id: Default::default(),
            kind: ShapeKindIr::Rect,
            width_pt: canvas.width_pt,
            height_pt: total_height_pt,
            fill: Some(bg_hex.clone()),
            fill_rule_even_odd: false,
            stroke: None,
            borders: Default::default(),
            corner_radius_pt: None,
            inset: Default::default(),
            rotation_deg: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            body: Vec::new(),
            align: HAlignIr::Left,
            placed_offset_pt: None,
            placed_page_relative: false,
            placed_behind_text: false,
            baseline_shift_pt: None,
        };
        children_xml.push_str(&build_wsp_xml(writer, &bg_shape, Some((0, 0)), cx, cy, None));
    }

    // 2. Vector path/curve drawables
    for path_drawable in &canvas.paths {
        children_xml.push_str(&build_cetz_path_wsp(writer, path_drawable, top_pad_pt));
    }

    // 3. Positioned text/formula label drawables
    for label_drawable in &canvas.labels {
        children_xml.push_str(&build_cetz_label_wsp(
            writer,
            label_drawable,
            canvas.height_pt,
            top_pad_pt,
        ));
    }

    // Ensure `<wpg:wgp>` has at least one child shape so Word never complains about an empty group
    if children_xml.is_empty() {
        let empty_shape = ShapeIr {
            id: Default::default(),
            kind: ShapeKindIr::Rect,
            width_pt: canvas.width_pt.max(1.0),
            height_pt: canvas.height_pt.max(1.0),
            fill: None,
            fill_rule_even_odd: false,
            stroke: None,
            borders: Default::default(),
            corner_radius_pt: None,
            inset: Default::default(),
            rotation_deg: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            body: Vec::new(),
            align: HAlignIr::Left,
            placed_offset_pt: None,
            placed_page_relative: false,
            placed_behind_text: false,
            baseline_shift_pt: None,
        };
        children_xml.push_str(&build_wsp_xml(
            writer,
            &empty_shape,
            Some((0, 0)),
            cx,
            cy,
            None,
        ));
    }

    format!(
        concat!(
            r#"<w:r>"#,
            r#"<w:drawing>"#,
            r#"<wp:inline distT="0" distB="0" distL="0" distR="0" "#,
            r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
            r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
            r#"xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" "#,
            r#"xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" "#,
            r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
            r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">"#,
            r#"<wp:extent cx="{cx}" cy="{cy}"/>"#,
            r#"<wp:effectExtent l="12700" t="0" r="12700" b="0"/>"#,
            r#"<wp:docPr id="{id}" name="CeTZCanvas_{id}"/>"#,
            r#"<wp:cNvGraphicFramePr/>"#,
            r#"<a:graphic>"#,
            r#"<a:graphicData uri="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup">"#,
            r#"<wpg:wgp>"#,
            r#"<wpg:cNvGrpSpPr/>"#,
            r#"<wpg:grpSpPr>"#,
            r#"<a:xfrm>"#,
            r#"<a:off x="0" y="0"/>"#,
            r#"<a:ext cx="{cx}" cy="{cy}"/>"#,
            r#"<a:chOff x="0" y="0"/>"#,
            r#"<a:chExt cx="{cx}" cy="{cy}"/>"#,
            r#"</a:xfrm>"#,
            r#"</wpg:grpSpPr>"#,
            r#"{children}"#,
            r#"</wpg:wgp>"#,
            r#"</a:graphicData>"#,
            r#"</a:graphic>"#,
            r#"</wp:inline>"#,
            r#"</w:drawing>"#,
            r#"</w:r>"#
        ),
        cx = cx,
        cy = cy,
        id = group_id,
        children = children_xml
    )
}

pub(crate) fn build_cetz_path_wsp(
    writer: &mut DocxWriter<'_>,
    drawable: &CetzPathDrawableIr,
    top_pad_pt: f64,
) -> String {
    let sp_id = writer.alloc_drawing_id();

    // Compute exact bounding box of segments so negative relative coordinates inside
    // a CeTZ path are shifted into non-negative local path coordinates `[0..w_emu, 0..h_emu]`.
    let (min_x_pt, min_y_pt, max_x_pt, max_y_pt) = compute_segments_bbox(&drawable.segments);
    let local_origin_x_pt = min_x_pt.min(0.0);
    let local_origin_y_pt = min_y_pt.min(0.0);

    let eff_x_pt = drawable.x_pt + local_origin_x_pt;
    let eff_y_pt = drawable.y_pt + local_origin_y_pt + top_pad_pt;
    let eff_w_pt = (max_x_pt - local_origin_x_pt)
        .max(drawable.width_pt)
        .max(0.5);
    let eff_h_pt = (max_y_pt - local_origin_y_pt)
        .max(drawable.height_pt)
        .max(0.5);

    let off_x = pt_to_emu(eff_x_pt);
    let off_y = pt_to_emu(eff_y_pt);
    let cx = pt_to_emu(eff_w_pt).max(1270);
    let cy = pt_to_emu(eff_h_pt).max(1270);

    let geom_xml = build_cust_geom_xml(
        &drawable.segments,
        cx,
        cy,
        -local_origin_x_pt,
        -local_origin_y_pt,
    );

    let fill_xml = if let Some(ref hex) = drawable.fill {
        format!(r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#)
    } else {
        r#"<a:noFill/>"#.to_string()
    };

    let ln_xml = build_ln_xml(drawable.stroke.as_ref());

    format!(
        concat!(
            r#"<wps:wsp>"#,
            r#"<wps:cNvPr id="{id}" name="CeTZPath_{id}"/>"#,
            r#"<wps:cNvSpPr/>"#,
            r#"<wps:spPr>"#,
            r#"<a:xfrm>"#,
            r#"<a:off x="{off_x}" y="{off_y}"/>"#,
            r#"<a:ext cx="{cx}" cy="{cy}"/>"#,
            r#"</a:xfrm>"#,
            r#"{geom}"#,
            r#"{fill}"#,
            r#"{ln}"#,
            r#"</wps:spPr>"#,
            r#"<wps:bodyPr/>"#,
            r#"</wps:wsp>"#
        ),
        id = sp_id,
        off_x = off_x,
        off_y = off_y,
        cx = cx,
        cy = cy,
        geom = geom_xml,
        fill = fill_xml,
        ln = ln_xml,
    )
}

pub(crate) fn build_cetz_label_wsp(
    writer: &mut DocxWriter<'_>,
    label: &CetzLabelDrawableIr,
    canvas_height_pt: f64,
    top_pad_pt: f64,
) -> String {
    let sp_id = writer.alloc_drawing_id();
    let solved = CetzLabelConstruct::solve_with_top_pad(label, canvas_height_pt, top_pad_pt);
    let para_xml = if let Some(line_dxa) = solved.line_dxa_override {
        super::textbox::render_inline_nodes_as_txbx_para_with_line_dxa(
            &solved.nobreak_content,
            solved.halign,
            line_dxa,
            0,
            writer.doc.math_font_family.as_deref(),
        )
    } else {
        render_inline_nodes_as_txbx_para(
            &solved.nobreak_content,
            solved.halign,
            None,
            writer.doc.math_font_family.as_deref(),
        )
    };

    let xfrm_attrs = solved
        .rot_60000
        .map_or_else(String::new, |rot| format!(r#" rot="{rot}""#));
    let anchor = match solved.valign {
        VAlignIr::Top => "t",
        VAlignIr::Center => "ctr",
        VAlignIr::Bottom => "b",
    };
    let (wrap_mode, autofit_xml) = if solved.is_aligned_box {
        if solved.halign == HAlignIr::Left {
            ("none", "<a:noAutofit/>")
        } else {
            ("square", "<a:noAutofit/>")
        }
    } else {
        ("none", "<a:spAutoFit/>")
    };

    format!(
        concat!(
            r#"<wps:wsp>"#,
            r#"<wps:cNvPr id="{id}" name="CeTZLabel_{id}"/>"#,
            r#"<wps:cNvSpPr txBox="1"/>"#,
            r#"<wps:spPr>"#,
            r#"<a:xfrm{xfrm_attrs}>"#,
            r#"<a:off x="{off_x}" y="{off_y}"/>"#,
            r#"<a:ext cx="{cx}" cy="{cy}"/>"#,
            r#"</a:xfrm>"#,
            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#,
            r#"<a:noFill/>"#,
            r#"<a:ln><a:noFill/></a:ln>"#,
            r#"</wps:spPr>"#,
            r#"<wps:txbx><w:txbxContent>{para}</w:txbxContent></wps:txbx>"#,
            r#"<wps:bodyPr rot="0" vert="horz" wrap="{wrap}" lIns="0" tIns="0" rIns="0" bIns="0" anchor="{anchor}">"#,
            r#"{autofit}"#,
            r#"</wps:bodyPr>"#,
            r#"</wps:wsp>"#
        ),
        id = sp_id,
        xfrm_attrs = xfrm_attrs,
        off_x = solved.off_x_emu,
        off_y = solved.off_y_emu,
        cx = solved.cx_emu,
        cy = solved.cy_emu,
        para = para_xml,
        wrap = wrap_mode,
        anchor = anchor,
        autofit = autofit_xml,
    )
}
