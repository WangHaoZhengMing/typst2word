//! Table border classification, semantic role detection, cell alignment inference,
//! and deterministic layout hint precomputation.

use std::collections::BTreeMap;

use crate::ir::{
    Block, BorderEdges, BorderSide, CellAlign, CellMargins, ExtractedDocument, HAlign,
    TableBlock, TableBorderStyle, TableLayoutHints, TableRole, TableRow, VAlign,
};

pub fn analyze_tables(doc: &mut ExtractedDocument) {
    analyze_block_tables(&mut doc.blocks);
    for sec in &mut doc.sections {
        for hf in &mut sec.headers {
            analyze_block_tables(&mut hf.blocks);
        }
        for hf in &mut sec.footers {
            analyze_block_tables(&mut hf.blocks);
        }
    }
}

fn analyze_block_tables(blocks: &mut [Block]) {
    for block in blocks.iter_mut() {
        if let Block::Table(tbl) = block {
            analyze_single_table(tbl);
        }
    }
}

fn analyze_single_table(tbl: &mut TableBlock) {
    for row in &mut tbl.rows {
        for cell in &mut row.cells {
            if !cell.covered {
                analyze_block_tables(&mut cell.blocks);
                cell.h_align = infer_cell_h_align(&cell.blocks);
            }
        }
    }

    tbl.border_style = classify_table_borders_rich(
        tbl.table_borders.as_ref(),
        &tbl.rows,
        tbl.has_tbl_style,
    );
    tbl.table_role = classify_table_role(&tbl.rows, tbl.border_style);
    tbl.layout_hints = TableLayoutHints {
        dominant_border: find_dominant_table_border(tbl),
        col_aligns: compute_column_alignments(tbl),
        resolved_margins: resolve_table_margins(tbl),
    };
}

fn infer_cell_h_align(blocks: &[Block]) -> Option<HAlign> {
    let mut found: Option<HAlign> = None;
    for b in blocks {
        let a = match b {
            Block::Paragraph { p_style, .. }
            | Block::Heading { p_style, .. }
            | Block::ListItem { p_style, .. } => p_style.align,
            Block::ImageBlock { align, .. } => *align,
            _ => None,
        };
        if let Some(al) = a {
            if let Some(prev) = found {
                if prev != al {
                    return None;
                }
            } else {
                found = Some(al);
            }
        }
    }
    found
}

fn classify_table_borders_rich(
    tbl_borders: Option<&BorderEdges>,
    rows: &[TableRow],
    has_tbl_style: bool,
) -> TableBorderStyle {
    if let Some(b) = tbl_borders {
        let top = b.top.as_ref().is_some_and(BorderSide::is_visible);
        let bottom = b.bottom.as_ref().is_some_and(BorderSide::is_visible);
        let left = b.left.as_ref().is_some_and(BorderSide::is_visible);
        let right = b.right.as_ref().is_some_and(BorderSide::is_visible);
        let inside_h = b.inside_h.as_ref().is_some_and(BorderSide::is_visible);
        let inside_v = b.inside_v.as_ref().is_some_and(BorderSide::is_visible);

        if !top && !bottom && !left && !right && !inside_h && !inside_v {
            if !any_visible_cell_border(rows) {
                return TableBorderStyle::Borderless;
            }
        } else if top && bottom && left && right && inside_h && inside_v {
            return TableBorderStyle::FullGrid;
        } else if top && bottom && !left && !right && !inside_v {
            return if inside_h {
                TableBorderStyle::HorizontalOnly
            } else {
                TableBorderStyle::ThreeLine
            };
        } else {
            return TableBorderStyle::Custom;
        }
    }

    let mut any_h = false;
    let mut any_v = false;
    let mut row0_top = false;
    let mut row0_bottom = false;
    let mut last_row_bottom = false;
    let mut mid_row_h = false;
    let mut total_cells = 0usize;
    let mut all_four_cells = 0usize;
    let last_idx = rows.len().saturating_sub(1);

    for (r_idx, row) in rows.iter().enumerate() {
        for cell in &row.cells {
            if cell.covered {
                continue;
            }
            total_cells += 1;
            if let Some(b) = &cell.borders {
                let t = b.top.as_ref().is_some_and(BorderSide::is_visible);
                let bo = b.bottom.as_ref().is_some_and(BorderSide::is_visible);
                let l = b.left.as_ref().is_some_and(BorderSide::is_visible);
                let r = b.right.as_ref().is_some_and(BorderSide::is_visible);
                if t || bo {
                    any_h = true;
                }
                if l || r {
                    any_v = true;
                }
                if t && bo && l && r {
                    all_four_cells += 1;
                }
                if r_idx == 0 {
                    if t {
                        row0_top = true;
                    }
                    if bo {
                        row0_bottom = true;
                    }
                }
                if r_idx == last_idx && bo {
                    last_row_bottom = true;
                }
                if r_idx > 0 && r_idx < last_idx && bo {
                    mid_row_h = true;
                }
            }
        }
    }

    if !any_h && !any_v {
        return if has_tbl_style {
            TableBorderStyle::Default
        } else {
            TableBorderStyle::Borderless
        };
    }
    if total_cells > 0 && all_four_cells * 2 >= total_cells {
        return TableBorderStyle::FullGrid;
    }
    if !any_v && row0_top && last_row_bottom {
        if row0_bottom && !mid_row_h && rows.len() >= 2 {
            return TableBorderStyle::ThreeLine;
        }
        return TableBorderStyle::HorizontalOnly;
    }
    TableBorderStyle::Custom
}

fn any_visible_cell_border(rows: &[TableRow]) -> bool {
    rows.iter().any(|r| {
        r.cells.iter().any(|c| {
            c.borders.as_ref().is_some_and(|b| {
                b.top.as_ref().is_some_and(BorderSide::is_visible)
                    || b.bottom.as_ref().is_some_and(BorderSide::is_visible)
                    || b.left.as_ref().is_some_and(BorderSide::is_visible)
                    || b.right.as_ref().is_some_and(BorderSide::is_visible)
            })
        })
    })
}

fn classify_table_role(rows: &[TableRow], border_style: TableBorderStyle) -> TableRole {
    if rows.len() == 1 && rows[0].cells.len() == 1 {
        let c = &rows[0].cells[0];
        if c.fill_hex.is_some() || border_style != TableBorderStyle::Borderless {
            return TableRole::CalloutBox;
        }
    }
    match border_style {
        TableBorderStyle::ThreeLine => TableRole::ThreeLineTable,
        TableBorderStyle::Borderless => TableRole::LayoutGrid,
        _ => TableRole::DataTable,
    }
}

fn find_dominant_table_border(tbl: &TableBlock) -> Option<BorderSide> {
    type BorderKey = (String, i32, Option<String>);
    let mut freq: BTreeMap<BorderKey, (usize, BorderSide)> = BTreeMap::new();
    let mut record = |side: &BorderSide| {
        if side.is_visible() {
            let key = (
                side.style.as_str().to_string(),
                (side.width_pt.max(0.25) * 100.0).round() as i32,
                side.color_hex.clone(),
            );
            freq.entry(key)
                .and_modify(|e| e.0 += 1)
                .or_insert_with(|| (1, side.clone()));
        }
    };

    if let Some(tb) = &tbl.table_borders {
        for s in [
            &tb.top,
            &tb.bottom,
            &tb.left,
            &tb.right,
            &tb.inside_h,
            &tb.inside_v,
        ]
        .into_iter()
        .flatten()
        {
            record(s);
        }
    }
    for row in &tbl.rows {
        for cell in &row.cells {
            if let Some(cb) = &cell.borders {
                for s in [&cb.top, &cb.bottom, &cb.left, &cb.right]
                    .into_iter()
                    .flatten()
                {
                    record(s);
                }
            }
        }
    }

    freq.into_iter()
        .max_by(|(k1, (c1, _)), (k2, (c2, _))| c1.cmp(c2).then_with(|| k2.cmp(k1)))
        .map(|(_, (_, side))| side)
}

pub fn normalize_cell_align(h: Option<HAlign>, v: Option<VAlign>) -> CellAlign {
    let norm_h = h.map(|x| match x {
        HAlign::Justify => HAlign::Left,
        other => other,
    });
    CellAlign { h: norm_h, v }
}

fn compute_column_alignments(tbl: &TableBlock) -> Vec<CellAlign> {
    let col_count = tbl.col_widths_pt.len().max(1);
    let mut per_col: Vec<BTreeMap<CellAlign, usize>> = vec![BTreeMap::new(); col_count];
    for row in &tbl.rows {
        let mut grid_col = 0usize;
        for cell in &row.cells {
            if !cell.covered && cell.colspan == 1 && grid_col < col_count {
                let al = normalize_cell_align(cell.h_align, cell.v_align);
                if al.h.is_some() || al.v.is_some() {
                    *per_col[grid_col].entry(al).or_insert(0) += 1;
                }
            }
            grid_col += cell.colspan;
        }
    }

    per_col
        .into_iter()
        .map(|counts| {
            counts
                .into_iter()
                .max_by(|(k1, c1), (k2, c2)| c1.cmp(c2).then_with(|| k2.cmp(k1)))
                .map(|(k, _)| k)
                .unwrap_or(CellAlign {
                    h: Some(HAlign::Left),
                    v: None,
                })
        })
        .collect()
}

fn resolve_table_margins(tbl: &TableBlock) -> Option<CellMargins> {
    if let Some(m) = &tbl.default_margins
        && m.top_pt.is_some()
    {
        return Some(m.clone());
    }

    type MarginKey = (i32, i32, i32, i32);
    let mut freq: BTreeMap<MarginKey, (usize, CellMargins)> = BTreeMap::new();
    for row in &tbl.rows {
        for cell in &row.cells {
            if let Some(m) = &cell.margins
                && let Some(t) = m.top_pt
            {
                let b = m.bottom_pt.unwrap_or(t);
                let l = m.left_pt.unwrap_or(t);
                let r = m.right_pt.unwrap_or(l);
                let key = (
                    (t * 100.0).round() as i32,
                    (b * 100.0).round() as i32,
                    (l * 100.0).round() as i32,
                    (r * 100.0).round() as i32,
                );
                freq.entry(key)
                    .and_modify(|e| e.0 += 1)
                    .or_insert_with(|| (1, m.clone()));
            }
        }
    }

    freq.into_iter()
        .max_by(|(k1, (c1, _)), (k2, (c2, _))| c1.cmp(c2).then_with(|| k2.cmp(k1)))
        .map(|(_, (_, m))| m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{BorderStyleKind, TableCell, TableRow};

    #[test]
    fn classifies_three_line_table_deterministically() {
        let top = Some(BorderSide {
            style: BorderStyleKind::Single,
            width_pt: 1.5,
            color_hex: None,
        });
        let mid = Some(BorderSide {
            style: BorderStyleKind::Single,
            width_pt: 0.75,
            color_hex: None,
        });
        let none = Some(BorderSide {
            style: BorderStyleKind::None,
            width_pt: 0.0,
            color_hex: None,
        });

        let mut tbl = TableBlock {
            col_widths_pt: vec![100.0, 100.0],
            table_width_pt: None,
            align: None,
            header_row_count: 1,
            border_style: TableBorderStyle::Default,
            table_role: TableRole::DataTable,
            table_borders: None,
            default_margins: None,
            has_tbl_style: false,
            layout_hints: TableLayoutHints::default(),
            rows: vec![
                TableRow {
                    is_header: true,
                    height_pt: None,
                    cells: vec![
                        TableCell {
                            colspan: 1,
                            rowspan: 1,
                            covered: false,
                            width_pt: None,
                            fill_hex: None,
                            h_align: None,
                            v_align: None,
                            borders: Some(BorderEdges {
                                top: top.clone(),
                                bottom: mid.clone(),
                                left: none.clone(),
                                right: none.clone(),
                                inside_h: None,
                                inside_v: None,
                            }),
                            margins: None,
                            blocks: vec![],
                        },
                        TableCell {
                            colspan: 1,
                            rowspan: 1,
                            covered: false,
                            width_pt: None,
                            fill_hex: None,
                            h_align: None,
                            v_align: None,
                            borders: Some(BorderEdges {
                                top: top.clone(),
                                bottom: mid,
                                left: none.clone(),
                                right: none.clone(),
                                inside_h: None,
                                inside_v: None,
                            }),
                            margins: None,
                            blocks: vec![],
                        },
                    ],
                },
                TableRow {
                    is_header: false,
                    height_pt: None,
                    cells: vec![
                        TableCell {
                            colspan: 1,
                            rowspan: 1,
                            covered: false,
                            width_pt: None,
                            fill_hex: None,
                            h_align: None,
                            v_align: None,
                            borders: Some(BorderEdges {
                                top: none.clone(),
                                bottom: top.clone(),
                                left: none.clone(),
                                right: none.clone(),
                                inside_h: None,
                                inside_v: None,
                            }),
                            margins: None,
                            blocks: vec![],
                        },
                        TableCell {
                            colspan: 1,
                            rowspan: 1,
                            covered: false,
                            width_pt: None,
                            fill_hex: None,
                            h_align: None,
                            v_align: None,
                            borders: Some(BorderEdges {
                                top: none.clone(),
                                bottom: top,
                                left: none.clone(),
                                right: none,
                                inside_h: None,
                                inside_v: None,
                            }),
                            margins: None,
                            blocks: vec![],
                        },
                    ],
                },
            ],
        };

        analyze_single_table(&mut tbl);
        assert_eq!(tbl.border_style, TableBorderStyle::ThreeLine);
        assert_eq!(tbl.table_role, TableRole::ThreeLineTable);
        assert!(tbl.layout_hints.dominant_border.is_some());
    }
}
