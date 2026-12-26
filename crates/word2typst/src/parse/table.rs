//! OOXML `<w:tbl>` structural table extractor.
//!
//! Extracts grid column widths, `gridSpan`, `vMerge` spans, repeating `tblHeader`,
//! borders, cell margins, and cell blocks. Semantic classification & layout hints
//! are computed later in `analyze::table`.

use std::collections::HashMap;

use roxmltree::Node;

use crate::core::color::normalize_hex_color;
use crate::core::units::{eighth_pt_to_pt, round2, twips_to_pt};
use crate::ir::{
    BorderEdges, BorderSide, BorderStyleKind, CellMargins, HAlign, TableBlock, TableBorderStyle,
    TableCell, TableLayoutHints, TableRole, TableRow, VAlign,
};
use crate::ooxml::xml::{attr, child};
use crate::ooxml::{Relationship, StyleResolver};

use super::context::ParseContext;
use super::parse_block_container;

pub fn parse_table(
    tbl: Node<'_, '_>,
    rels: &HashMap<String, Relationship>,
    ctx: &mut ParseContext<'_>,
) -> Option<TableBlock> {
    let tbl_pr = child(tbl, "tblPr");

    let table_width_pt = tbl_pr
        .and_then(|p| child(p, "tblW"))
        .filter(|w| attr(*w, "type").unwrap_or("dxa") == "dxa")
        .and_then(|w| attr(w, "w"))
        .and_then(twips_to_pt)
        .filter(|&w| w > 0.0)
        .map(round2);

    let align = tbl_pr
        .and_then(|p| child(p, "jc"))
        .and_then(|j| attr(j, "val"))
        .and_then(HAlign::from_word_jc);

    let table_borders = tbl_pr
        .and_then(|p| child(p, "tblBorders"))
        .map(|b| parse_border_edges(b, ctx.resolver));

    let default_margins = tbl_pr
        .and_then(|p| child(p, "tblCellMar"))
        .map(parse_cell_margins);

    let has_tbl_style = tbl_pr.and_then(|p| child(p, "tblStyle")).is_some();

    let col_widths_pt: Vec<f32> = child(tbl, "tblGrid")
        .map(|g| {
            g.children()
                .filter(|n| n.is_element() && n.tag_name().name() == "gridCol")
                .filter_map(|c| attr(c, "w").and_then(twips_to_pt).map(round2))
                .collect()
        })
        .unwrap_or_default();

    let mut rows: Vec<TableRow> = Vec::new();
    let mut active_vmerge: Vec<Option<(usize, usize)>> = Vec::new();
    let mut header_row_count = 0usize;

    for tr in tbl
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "tr")
    {
        let tr_pr = child(tr, "trPr");
        let is_header = tr_pr.and_then(|p| child(p, "tblHeader")).is_some();
        if is_header && rows.len() == header_row_count {
            header_row_count += 1;
        }
        let height_pt = tr_pr
            .and_then(|p| child(p, "trHeight"))
            .and_then(|h| attr(h, "val"))
            .and_then(twips_to_pt)
            .filter(|&v| v > 0.0)
            .map(round2);

        let mut cells = Vec::new();
        let mut grid_col = 0usize;

        for tc in tr
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "tc")
        {
            let tc_pr = child(tc, "tcPr");
            let colspan = tc_pr
                .and_then(|p| child(p, "gridSpan"))
                .and_then(|g| attr(g, "val"))
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1)
                .max(1);

            let width_pt = tc_pr
                .and_then(|p| child(p, "tcW"))
                .filter(|w| attr(*w, "type").unwrap_or("dxa") == "dxa")
                .and_then(|w| attr(w, "w"))
                .and_then(twips_to_pt)
                .map(round2);

            let fill_hex = tc_pr
                .and_then(|p| child(p, "shd"))
                .and_then(|s| {
                    if let Some(tc_theme) = attr(s, "themeFill") {
                        ctx.resolver.theme.resolve_color(
                            tc_theme,
                            attr(s, "themeFillTint"),
                            attr(s, "themeFillShade"),
                        )
                    } else {
                        attr(s, "fill").and_then(normalize_hex_color)
                    }
                })
                .filter(|hex| hex != "#FFFFFF");

            let v_align = tc_pr
                .and_then(|p| child(p, "vAlign"))
                .and_then(|v| attr(v, "val"))
                .and_then(VAlign::from_word_valign);

            let borders = tc_pr
                .and_then(|p| child(p, "tcBorders"))
                .map(|b| parse_border_edges(b, ctx.resolver));

            let margins = tc_pr.and_then(|p| child(p, "tcMar")).map(parse_cell_margins);

            let vmerge_node = tc_pr.and_then(|p| child(p, "vMerge"));
            let is_vmerge_restart = vmerge_node
                .and_then(|m| attr(m, "val"))
                .map(|v| v == "restart")
                .unwrap_or(false);
            let is_vmerge_continue = vmerge_node.is_some() && !is_vmerge_restart;

            if active_vmerge.len() < grid_col + colspan {
                active_vmerge.resize(grid_col + colspan, None);
            }

            let row_idx = rows.len();
            let cell_idx = cells.len();

            if is_vmerge_continue {
                if let Some((start_r, start_c)) = active_vmerge[grid_col]
                    && let Some(target_row) = rows.get_mut(start_r)
                    && let Some(target_cell) = target_row.cells.get_mut(start_c)
                {
                    target_cell.rowspan += 1;
                }
                cells.push(TableCell {
                    colspan,
                    rowspan: 1,
                    covered: true,
                    width_pt,
                    fill_hex,
                    h_align: None,
                    v_align,
                    borders,
                    margins,
                    blocks: Vec::new(),
                });
            } else {
                let mut cell_blocks = Vec::new();
                let mut dummy_sections = Vec::new();
                parse_block_container(tc, rels, ctx, &mut cell_blocks, &mut dummy_sections);

                if is_vmerge_restart {
                    for slot in &mut active_vmerge[grid_col..grid_col + colspan] {
                        *slot = Some((row_idx, cell_idx));
                    }
                } else {
                    for slot in &mut active_vmerge[grid_col..grid_col + colspan] {
                        *slot = None;
                    }
                }

                cells.push(TableCell {
                    colspan,
                    rowspan: 1,
                    covered: false,
                    width_pt,
                    fill_hex,
                    h_align: None,
                    v_align,
                    borders,
                    margins,
                    blocks: cell_blocks,
                });
            }

            grid_col += colspan;
        }

        if !cells.is_empty() {
            rows.push(TableRow {
                is_header,
                height_pt,
                cells,
            });
        }
    }

    if rows.is_empty() {
        return None;
    }

    let final_col_widths = if col_widths_pt.is_empty() {
        let max_cols = rows
            .iter()
            .map(|r| r.cells.iter().map(|c| c.colspan).sum::<usize>())
            .max()
            .unwrap_or(1);
        vec![0.0; max_cols]
    } else {
        col_widths_pt
    };

    Some(TableBlock {
        col_widths_pt: final_col_widths,
        table_width_pt,
        align,
        header_row_count,
        border_style: TableBorderStyle::Default,
        table_role: TableRole::DataTable,
        table_borders,
        default_margins,
        has_tbl_style,
        layout_hints: TableLayoutHints::default(),
        rows,
    })
}

fn parse_border_edges(node: Node<'_, '_>, resolver: &StyleResolver) -> BorderEdges {
    let side = |name: &str| -> Option<BorderSide> {
        let el = child(node, name)?;
        let raw_style = attr(el, "val").unwrap_or("none");
        let style = BorderStyleKind::from_raw(raw_style);
        if matches!(style, BorderStyleKind::None) {
            return Some(BorderSide {
                style,
                width_pt: 0.0,
                color_hex: None,
            });
        }
        let width_pt = attr(el, "sz")
            .and_then(eighth_pt_to_pt)
            .map(round2)
            .unwrap_or(0.5);
        let color_hex = if let Some(tc) = attr(el, "themeColor") {
            resolver.theme.resolve_color(
                tc,
                attr(el, "themeTint"),
                attr(el, "themeShade"),
            )
        } else {
            attr(el, "color").and_then(normalize_hex_color)
        };
        Some(BorderSide {
            style,
            width_pt,
            color_hex,
        })
    };

    BorderEdges {
        top: side("top"),
        bottom: side("bottom"),
        left: side("left").or_else(|| side("start")),
        right: side("right").or_else(|| side("end")),
        inside_h: side("insideH"),
        inside_v: side("insideV"),
    }
}

fn parse_cell_margins(node: Node<'_, '_>) -> CellMargins {
    let read_side = |name: &str| {
        child(node, name)
            .filter(|n| attr(*n, "type").unwrap_or("dxa") == "dxa")
            .and_then(|n| attr(n, "w"))
            .and_then(twips_to_pt)
            .map(round2)
    };
    CellMargins {
        top_pt: read_side("top"),
        bottom_pt: read_side("bottom"),
        left_pt: read_side("left").or_else(|| read_side("start")),
        right_pt: read_side("right").or_else(|| read_side("end")),
    }
}
