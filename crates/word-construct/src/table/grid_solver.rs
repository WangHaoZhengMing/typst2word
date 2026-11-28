//! Dedicated solver for `TableKindIr::LayoutGrid` (multi-column grids, thin divider/bar
//! grids, tall math option grids, and spacer slack redistribution).

use ir::{BlockNode, DocumentIr, InlineNode, ShapeKindIr, SidesPtIr, TableCellIr, TableIr};

use super::semantic_solver::{ensure_single_line_cell_word_widths, is_single_line_cell};

pub(super) fn solve_layout_grid(tbl: &mut TableIr, ir: &DocumentIr, avail_content_w_pt: f64) {
    // 1. Convert ultra-thin unbordered solid-bar rows (`0.5pt..=6.0pt`) to shaded empty cells.
    for row in &mut tbl.rows {
        let is_thin_row = row.height_pt.is_some_and(|h| (0.5..=6.0).contains(&h))
            && !row.cells.is_empty()
            && row.cells.iter().all(|c| {
                !c.borders.has_any()
                    && ((c.blocks.is_empty() && c.fill.is_some())
                        || extract_solid_bar_fill(&c.blocks).is_some())
            });
        if is_thin_row {
            for cell in &mut row.cells {
                if cell.fill.is_none() {
                    cell.fill = extract_solid_bar_fill(&cell.blocks);
                }
                cell.inset = SidesPtIr::zero();
                cell.blocks.clear();
            }
        }
    }

    // 2. Preserve Typst's measured minimum row height on single-row `LayoutGrid`s containing tall inline math.
    if tbl.rows.len() == 1
        && tbl.rows[0].height_pt.is_none()
        && !tbl.id.is_unset()
        && let Some(layout) = ir.layout(tbl.id)
        && let (Some((pa, top_y)), Some((pb, bottom_y))) = (
            layout.span.start_page_and_top_y(),
            layout.span.end_page_and_bottom_y(),
        )
        && pa == pb
    {
        let typst_h_pt = bottom_y - top_y;
        let has_tall_math = tbl.rows[0].cells.iter().any(|cell| {
            cell.blocks.iter().any(|b| match b {
                BlockNode::Paragraph { content, .. } => {
                    crate::objects::equation::inlines_require_full_line_box(content)
                }
                _ => false,
            })
        });
        if has_tall_math && (16.0..=64.0).contains(&typst_h_pt) {
            tbl.rows[0].height_pt = Some(typst_h_pt);
        }
    }

    // 3. Prune degenerate `<= 0.5pt` empty columns when no cell uses `colspan > 1`.
    let has_colspan = tbl
        .rows
        .iter()
        .any(|r| r.cells.iter().any(|c| c.colspan > 1));
    if !has_colspan && tbl.cols.len() > 1 {
        let mut col = tbl.cols.len();
        while col > 0 {
            col -= 1;
            if tbl.cols.len() <= 1 || tbl.cols[col].width_pt() > 0.5 {
                continue;
            }
            let all_empty = tbl.rows.iter().all(|r| {
                r.cells
                    .iter()
                    .filter(|c| c.x == col)
                    .all(|c| c.blocks.is_empty())
            });
            if all_empty {
                tbl.cols.remove(col);
                for r in &mut tbl.rows {
                    r.cells.retain(|c| c.x != col);
                    for c in &mut r.cells {
                        if c.x > col {
                            c.x -= 1;
                        }
                    }
                }
            }
        }
    }

    // 4. In 1-row `LayoutGrid`s, transfer slack from adjacent empty spacer cells to tight single-line `auto` cells.
    if tbl.rows.len() == 1 {
        let n = tbl.cols.len();
        let row = &mut tbl.rows[0];
        let simple_grid = n >= 2
            && row.cells.len() == n
            && row
                .cells
                .iter()
                .enumerate()
                .all(|(i, c)| c.x == i && c.colspan == 1);
        if simple_grid {
            let is_spacer = |c: &TableCellIr| {
                c.blocks.is_empty() && c.fill.is_none() && !c.borders.has_any()
            };
            for idx in 0..n {
                let cur_w = tbl.cols[idx].width_pt();
                if !is_single_line_cell(&row.cells[idx], ir) {
                    continue;
                }
                let want = (cur_w * 0.12).clamp(18.0, 48.0);
                if idx + 1 < n
                    && is_spacer(&row.cells[idx + 1])
                    && tbl.cols[idx + 1].width_pt() > 48.0
                {
                    let borrow = ((tbl.cols[idx + 1].width_pt() - 24.0) * 0.5).clamp(0.0, want);
                    if borrow > 1.0 {
                        *tbl.cols[idx].width_pt_mut() += borrow;
                        *tbl.cols[idx + 1].width_pt_mut() -= borrow;
                    }
                } else if idx > 0
                    && is_spacer(&row.cells[idx - 1])
                    && tbl.cols[idx - 1].width_pt() > 48.0
                {
                    let borrow = ((tbl.cols[idx - 1].width_pt() - 24.0) * 0.5).clamp(0.0, want);
                    if borrow > 1.0 {
                        *tbl.cols[idx - 1].width_pt_mut() -= borrow;
                        *tbl.cols[idx].width_pt_mut() += borrow;
                        row.cells[idx].halign = ir::HAlignIr::Right;
                        if let Some(BlockNode::Paragraph { style, .. }) =
                            row.cells[idx].blocks.first_mut()
                            && matches!(style.align, ir::HAlignIr::Left | ir::HAlignIr::Right)
                        {
                            style.align = ir::HAlignIr::Right;
                        }
                    }
                }
            }
        }
    }

    ensure_single_line_cell_word_widths(tbl, ir, avail_content_w_pt);
}

fn extract_solid_bar_fill(blocks: &[BlockNode]) -> Option<String> {
    if blocks.len() != 1 {
        return None;
    }
    let sh = match &blocks[0] {
        BlockNode::ShapeBlock(sh) => sh,
        BlockNode::Paragraph { content, .. } if content.len() == 1 => match &content[0] {
            InlineNode::ShapeInline(sh) => sh,
            _ => return None,
        },
        _ => return None,
    };
    (matches!(sh.kind, ShapeKindIr::Rect)
        && sh.body.is_empty()
        && sh.stroke.is_none()
        && !sh.borders.has_any()
        && sh.height_pt <= 6.5)
        .then(|| sh.fill.clone())
        .flatten()
}
