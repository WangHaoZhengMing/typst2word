//! Hard mathematical invariants enforced on every `TableIr` before serialization:
//! 1. Column track count covers all `cell.x + cell.colspan`, and `rowspan <= rows.len() - row_idx`.
//! 2. Nested/constrained table integer `dxa` sum never exceeds parent cell inner `dxa`.
//! 3. Child tables nested inside cells receive that cell's exact solved inner width budget.

use crate::units::pt_to_dxa;
use ir::{DocumentIr, TableColTrackIr, TableIr};

use super::{
    effective_table_cell_valign, refine_word_tables_in_blocks_inner, resolve_table_cell_role,
};

pub(super) fn enforce_table_invariants(
    tbl: &mut TableIr,
    ir: &DocumentIr,
    avail_content_w_pt: f64,
    constrain_to_avail_w: bool,
) {
    // 1. Track & span structural consistency.
    let needed_cols = tbl
        .rows
        .iter()
        .flat_map(|r| r.cells.iter().map(|c| c.x + c.colspan.max(1)))
        .max()
        .unwrap_or(0);
    while tbl.cols.len() < needed_cols {
        tbl.cols.push(TableColTrackIr::Auto { width_pt: 24.0 });
    }
    let num_rows = tbl.rows.len();
    for (row_idx, row) in tbl.rows.iter_mut().enumerate() {
        let max_rs = (num_rows - row_idx).max(1);
        for cell in &mut row.cells {
            cell.rowspan = cell.rowspan.clamp(1, max_rs);
        }
    }

    // 2. Parent width containment (exact to the `dxa`).
    if constrain_to_avail_w && !tbl.cols.is_empty() {
        let max_allowed_dxa =
            pt_to_dxa((avail_content_w_pt - tbl.left_indent_pt.max(0.0)).max(24.0)).max(144);
        let max_allowed_pt = max_allowed_dxa as f64 / 20.0;
        let total_w = tbl.total_width_pt();
        if total_w > max_allowed_pt + 0.01 && total_w > 0.0 {
            let scale = max_allowed_pt / total_w;
            for col in &mut tbl.cols {
                *col.width_pt_mut() *= scale;
            }
        }
        // Eliminate single-`dxa` rounding overflows across `pt_to_dxa` sums.
        for _ in 0..4 {
            let cur_dxa_sum: i64 = tbl
                .cols
                .iter()
                .map(|c| pt_to_dxa(c.width_pt()).max(144))
                .sum();
            let excess_dxa = cur_dxa_sum - max_allowed_dxa;
            if excess_dxa <= 0 {
                break;
            }
            if let Some((idx, _)) = tbl
                .cols
                .iter()
                .enumerate()
                .filter(|(_, c)| pt_to_dxa(c.width_pt()) > 144)
                .max_by(|(_, a), (_, b)| a.width_pt().total_cmp(&b.width_pt()))
            {
                let cur_col_dxa = pt_to_dxa(tbl.cols[idx].width_pt());
                let trim_dxa = excess_dxa.min(cur_col_dxa - 144).max(1);
                let new_w = ((cur_col_dxa - trim_dxa) as f64 / 20.0).max(7.2);
                *tbl.cols[idx].width_pt_mut() = new_w;
            } else {
                break;
            }
        }
    }

    // 3. Recursively enforce nested table invariants inside each cell's exact solved inner width.
    let grid_cols_dxa: Vec<i64> = tbl
        .cols
        .iter()
        .map(|c| pt_to_dxa(c.width_pt()).max(144))
        .collect();
    for (row_idx, row) in tbl.rows.iter_mut().enumerate() {
        let has_explicit_row_h = row.height_pt.is_some();
        for cell in &mut row.cells {
            let cell_span_dxa: i64 = grid_cols_dxa
                .iter()
                .skip(cell.x)
                .take(cell.colspan.max(1))
                .sum::<i64>()
                .max(144);
            let cell_role = resolve_table_cell_role(tbl.kind, &cell.blocks);
            let eff_va = effective_table_cell_valign(tbl.kind, row.height_pt, cell);
            let margins = crate::WordCellMarginsDxa::solve_for_row_with_valign(
                cell.inset.top,
                cell.inset.bottom,
                cell.inset.left,
                cell.inset.right,
                cell_role,
                false,
                has_explicit_row_h,
                eff_va,
                row_idx + 1 == num_rows,
            );
            let cell_inner_w =
                ((cell_span_dxa - margins.left_dxa - margins.right_dxa) as f64 / 20.0).max(24.0);
            refine_word_tables_in_blocks_inner(&mut cell.blocks, ir, cell_inner_w, true);
        }
    }
}
