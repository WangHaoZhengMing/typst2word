//! Typst `#table(...)`, three-line `table.hline(...)`, and 1x1 `#block(...)` emitter.

use std::fmt::Write;

use crate::core::units::round2;
use crate::ir::{
    BorderEdges, BorderSide, BorderStyleKind, CellMargins, HAlign, ParaStyle, TableBlock,
    TableBorderStyle, TableCell, TableRole, VAlign,
};

use super::TypstEmitter;
use super::block::emit_block;
use super::escape::format_num;

pub(crate) fn emit_table(
    e: &mut TypstEmitter<'_>,
    tbl: &TableBlock,
    body_para: &ParaStyle,
) {
    if tbl.table_role == TableRole::CalloutBox
        && tbl.rows.len() == 1
        && tbl.rows[0].cells.len() == 1
    {
        emit_callout_box_table(e, tbl, &tbl.rows[0].cells[0], body_para);
        return;
    }

    let col_count = tbl.col_widths_pt.len().max(1);
    let total_w: f32 = tbl.col_widths_pt.iter().copied().sum();
    let use_exact_pt = total_w > 1.0
        && tbl.col_widths_pt.iter().all(|&w| w > 0.0)
        && total_w < e.content_width_pt * 0.85;

    let columns_arg = if use_exact_pt {
        if col_count == 1 {
            format!("{}pt", format_num(tbl.col_widths_pt[0]))
        } else {
            let pts: Vec<String> = tbl
                .col_widths_pt
                .iter()
                .map(|&w| format!("{}pt", format_num(w)))
                .collect();
            format!("({})", pts.join(", "))
        }
    } else if col_count == 1 {
        "1fr".to_string()
    } else if total_w > 1.0 && tbl.col_widths_pt.iter().all(|&w| w > 0.0) {
        let min_w = tbl
            .col_widths_pt
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min)
            .max(1.0);
        let frs: Vec<String> = tbl
            .col_widths_pt
            .iter()
            .map(|&w| format!("{}fr", format_num(round2(w / min_w))))
            .collect();
        format!("({})", frs.join(", "))
    } else {
        col_count.to_string()
    };

    let widths_comment: Vec<String> = tbl
        .col_widths_pt
        .iter()
        .map(|w| format!("{}pt", format_num(*w)))
        .collect();
    let _ = writeln!(
        e.out,
        "// Word table ({}): {}x{}, borders={}, col_widths=[{}]",
        tbl.table_role,
        tbl.rows.len(),
        col_count,
        tbl.border_style,
        widths_comment.join(", ")
    );

    let dominant_border = tbl.layout_hints.dominant_border.as_ref();
    let dominant_stroke_str = dominant_border
        .map(format_border_side)
        .unwrap_or_else(|| "0.5pt + luma(150)".to_string());

    let stroke_arg = match tbl.border_style {
        TableBorderStyle::Borderless | TableBorderStyle::ThreeLine => "none".to_string(),
        TableBorderStyle::HorizontalOnly => format!("(x: none, y: {dominant_stroke_str})"),
        _ => dominant_stroke_str,
    };

    let inset_arg = tbl
        .layout_hints
        .resolved_margins
        .as_ref()
        .and_then(format_margins_arg)
        .unwrap_or_else(|| {
            if tbl.border_style == TableBorderStyle::Borderless {
                "2pt".to_string()
            } else {
                "5pt".to_string()
            }
        });

    let col_aligns: Vec<String> = tbl
        .layout_hints
        .col_aligns
        .iter()
        .map(|ca| format_cell_align(ca.h, ca.v))
        .collect();
    let align_arg = format_table_align_arg(&col_aligns);

    let wrap_align = use_exact_pt && matches!(tbl.align, Some(HAlign::Center | HAlign::Right));
    if let Some(a) = tbl.align.filter(|_| wrap_align) {
        let _ = writeln!(e.out, "#align({a})[");
        let _ = writeln!(e.out, "#table(");
    } else {
        let _ = writeln!(e.out, "#table(");
    }

    let _ = writeln!(e.out, "  columns: {columns_arg},");
    if let Some(al) = &align_arg {
        let _ = writeln!(e.out, "  align: {al},");
    }
    let _ = writeln!(e.out, "  stroke: {stroke_arg},");
    let _ = writeln!(e.out, "  inset: {inset_arg},");

    let safe_header_count = if tbl.header_row_count > 0 && tbl.header_row_count < tbl.rows.len() {
        let crosses = tbl.rows[..tbl.header_row_count]
            .iter()
            .enumerate()
            .any(|(r_idx, row)| {
                row.cells
                    .iter()
                    .any(|c| !c.covered && r_idx + c.rowspan > tbl.header_row_count)
            });
        if crosses { 0 } else { tbl.header_row_count }
    } else {
        0
    };

    let is_three_line = tbl.border_style == TableBorderStyle::ThreeLine;
    let (top_rule, mid_rule, bot_rule) = if is_three_line {
        extract_three_line_strokes(tbl)
    } else {
        (String::new(), String::new(), String::new())
    };

    if is_three_line {
        let _ = writeln!(e.out, "  table.hline(stroke: {top_rule}),");
    }

    if safe_header_count > 0 {
        let _ = writeln!(e.out, "  table.header(");
        for row in &tbl.rows[..safe_header_count] {
            emit_table_row(e, tbl, &row.cells, &col_aligns, body_para, "    ");
        }
        if is_three_line {
            let _ = writeln!(e.out, "    table.hline(stroke: {mid_rule}),");
        }
        let _ = writeln!(e.out, "  ),");
    }

    for (rel_idx, row) in tbl.rows[safe_header_count..].iter().enumerate() {
        let abs_row = safe_header_count + rel_idx;
        emit_table_row(e, tbl, &row.cells, &col_aligns, body_para, "  ");
        if is_three_line && safe_header_count == 0 && abs_row == 0 && tbl.rows.len() > 1 {
            let _ = writeln!(e.out, "  table.hline(stroke: {mid_rule}),");
        }
    }

    if is_three_line {
        let _ = writeln!(e.out, "  table.hline(stroke: {bot_rule}),");
    }

    let _ = writeln!(e.out, ")");
    if wrap_align {
        let _ = writeln!(e.out, "]");
    }
}

fn emit_callout_box_table(
    e: &mut TypstEmitter<'_>,
    tbl: &TableBlock,
    cell: &TableCell,
    body_para: &ParaStyle,
) {
    let _ = writeln!(e.out, "// Word 1x1 container table (callout_box)");
    let mut args = vec!["width: 100%".to_string()];
    if let Some(fill) = &cell.fill_hex {
        args.push(format!("fill: rgb(\"{fill}\")"));
    }
    if let Some(stroke_expr) = cell
        .borders
        .as_ref()
        .or(tbl.table_borders.as_ref())
        .and_then(format_border_edges_dict)
    {
        args.push(format!("stroke: {stroke_expr}"));
    }
    let inset = cell
        .margins
        .as_ref()
        .or(tbl.default_margins.as_ref())
        .and_then(format_margins_arg)
        .unwrap_or_else(|| "8pt".to_string());
    args.push(format!("inset: {inset}"));

    let width = e.content_width_pt;
    let inner = e.with_sub_buffer(|sub| {
        for (idx, b) in cell.blocks.iter().enumerate() {
            if idx > 0 {
                sub.out.push('\n');
            }
            emit_block(sub, b, body_para, true, width);
        }
    });
    let _ = writeln!(e.out, "#block({})[\n{}\n]", args.join(", "), inner.trim());
}

fn emit_table_row(
    e: &mut TypstEmitter<'_>,
    tbl: &TableBlock,
    cells: &[TableCell],
    col_aligns: &[String],
    body_para: &ParaStyle,
    indent: &str,
) {
    let cell_width = e.content_width_pt / 2.0;
    let mut grid_col = 0usize;
    for cell in cells {
        let col_idx = grid_col;
        grid_col += cell.colspan;
        if cell.covered {
            continue;
        }

        let mut cell_body_para = body_para.clone();
        if let Some(ha) = cell.h_align {
            cell_body_para.align = Some(ha);
        }

        let cell_body = e.with_sub_buffer(|sub| {
            for (idx, b) in cell.blocks.iter().enumerate() {
                if idx > 0 {
                    sub.out.push_str("\n\n");
                }
                let frag = sub.with_sub_buffer(|inner| {
                    emit_block(inner, b, &cell_body_para, true, cell_width);
                });
                sub.out.push_str(frag.trim());
            }
        });
        let body_single = cell_body.trim();

        let mut cell_args = Vec::new();
        if cell.colspan > 1 {
            cell_args.push(format!("colspan: {}", cell.colspan));
        }
        if cell.rowspan > 1 {
            cell_args.push(format!("rowspan: {}", cell.rowspan));
        }
        if let Some(fill) = &cell.fill_hex {
            cell_args.push(format!("fill: rgb(\"{fill}\")"));
        }

        let cell_align = format_cell_align(cell.h_align, cell.v_align);
        let col_default = col_aligns.get(col_idx).map(String::as_str).unwrap_or("");
        if !cell_align.is_empty() && cell_align != col_default {
            cell_args.push(format!("align: {cell_align}"));
        }

        if !matches!(
            tbl.border_style,
            TableBorderStyle::ThreeLine | TableBorderStyle::Borderless
        ) && let Some(cb) = &cell.borders
            && let Some(override_stroke) =
                format_cell_border_override(cb, tbl.layout_hints.dominant_border.as_ref())
        {
            cell_args.push(format!("stroke: {override_stroke}"));
        }

        if cell_args.is_empty() {
            let _ = writeln!(e.out, "{indent}[{body_single}],");
        } else {
            let _ = writeln!(
                e.out,
                "{indent}table.cell({})[{body_single}],",
                cell_args.join(", ")
            );
        }
    }
}

fn extract_three_line_strokes(tbl: &TableBlock) -> (String, String, String) {
    let top = tbl
        .rows
        .first()
        .and_then(|r| r.cells.iter().find_map(|c| c.borders.as_ref()?.top.as_ref()))
        .or_else(|| tbl.table_borders.as_ref()?.top.as_ref())
        .filter(|s| s.is_visible())
        .map(format_border_side)
        .unwrap_or_else(|| "1.2pt".to_string());

    let mid = tbl
        .rows
        .first()
        .and_then(|r| r.cells.iter().find_map(|c| c.borders.as_ref()?.bottom.as_ref()))
        .filter(|s| s.is_visible())
        .map(format_border_side)
        .unwrap_or_else(|| "0.6pt".to_string());

    let bot = tbl
        .rows
        .last()
        .and_then(|r| r.cells.iter().find_map(|c| c.borders.as_ref()?.bottom.as_ref()))
        .or_else(|| tbl.table_borders.as_ref()?.bottom.as_ref())
        .filter(|s| s.is_visible())
        .map(format_border_side)
        .unwrap_or_else(|| top.clone());

    (top, mid, bot)
}

fn format_border_side(side: &BorderSide) -> String {
    if !side.is_visible() {
        return "none".to_string();
    }
    let w = format!("{}pt", format_num(side.width_pt.max(0.25)));
    let paint = side
        .color_hex
        .as_deref()
        .filter(|c| *c != "#000000")
        .map(|c| format!("rgb(\"{c}\")"));

    match side.style {
        BorderStyleKind::Dashed | BorderStyleKind::DashSmallGap => {
            if let Some(p) = paint {
                format!("(paint: {p}, thickness: {w}, dash: \"dashed\")")
            } else {
                format!("(thickness: {w}, dash: \"dashed\")")
            }
        }
        BorderStyleKind::Dotted => {
            if let Some(p) = paint {
                format!("(paint: {p}, thickness: {w}, dash: \"dotted\")")
            } else {
                format!("(thickness: {w}, dash: \"dotted\")")
            }
        }
        _ => {
            if let Some(p) = paint {
                format!("{w} + {p}")
            } else {
                w
            }
        }
    }
}

fn format_border_edges_dict(edges: &BorderEdges) -> Option<String> {
    let sides = [
        ("top", edges.top.as_ref()),
        ("bottom", edges.bottom.as_ref()),
        ("left", edges.left.as_ref()),
        ("right", edges.right.as_ref()),
    ];
    let visible_strs: Vec<(&str, String)> = sides
        .iter()
        .filter_map(|(k, s)| s.map(|b| (*k, format_border_side(b))))
        .collect();
    if visible_strs.is_empty() {
        return None;
    }
    if visible_strs.len() == 4
        && visible_strs.iter().all(|(_, v)| *v == visible_strs[0].1)
    {
        return Some(visible_strs[0].1.clone());
    }
    let entries: Vec<String> = visible_strs
        .into_iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    Some(format!("({})", entries.join(", ")))
}

fn format_cell_border_override(
    cb: &BorderEdges,
    dominant: Option<&BorderSide>,
) -> Option<String> {
    let dom_str = dominant
        .map(format_border_side)
        .unwrap_or_else(|| "0.5pt + luma(150)".to_string());
    let mut diffs = Vec::new();
    for (name, side_opt) in [
        ("top", cb.top.as_ref()),
        ("bottom", cb.bottom.as_ref()),
        ("left", cb.left.as_ref()),
        ("right", cb.right.as_ref()),
    ] {
        if let Some(side) = side_opt {
            let s = format_border_side(side);
            if s != dom_str {
                diffs.push(format!("{name}: {s}"));
            }
        }
    }
    if diffs.is_empty() {
        None
    } else {
        Some(format!("({})", diffs.join(", ")))
    }
}

fn format_margins_arg(m: &CellMargins) -> Option<String> {
    let t = m.top_pt?;
    let b = m.bottom_pt.unwrap_or(t);
    let l = m.left_pt.unwrap_or(t);
    let r = m.right_pt.unwrap_or(l);

    if (t - b).abs() < 0.2 && (l - r).abs() < 0.2 {
        if (t - l).abs() < 0.2 {
            Some(format!("{}pt", format_num(t)))
        } else {
            Some(format!("(x: {}pt, y: {}pt)", format_num(l), format_num(t)))
        }
    } else {
        Some(format!(
            "(top: {}pt, bottom: {}pt, left: {}pt, right: {}pt)",
            format_num(t),
            format_num(b),
            format_num(l),
            format_num(r)
        ))
    }
}

fn format_cell_align(h: Option<HAlign>, v: Option<VAlign>) -> String {
    let h_tok = h.map(|x| match x {
        HAlign::Center => "center",
        HAlign::Right => "right",
        HAlign::Left | HAlign::Justify => "left",
    });
    let v_tok = v.map(|x| match x {
        VAlign::Center => "horizon",
        VAlign::Bottom => "bottom",
        VAlign::Top => "top",
    });
    match (h_tok, v_tok) {
        (Some(hh), Some(vv)) => format!("{hh} + {vv}"),
        (Some(hh), None) => hh.to_string(),
        (None, Some(vv)) => vv.to_string(),
        (None, None) => String::new(),
    }
}

fn format_table_align_arg(col_aligns: &[String]) -> Option<String> {
    if col_aligns.is_empty() || col_aligns.iter().all(|a| a == "left") {
        return None;
    }
    if col_aligns.iter().all(|a| a == &col_aligns[0]) {
        return Some(col_aligns[0].clone());
    }
    Some(format!("({})", col_aligns.join(", ")))
}
