//! Post-extraction structural passes on assembled table rows and columns (collapsed
//! zero-height row pruning with border transfer, and bottom-bordered form-grid gutter shift).

use super::CellNodeMap;
use super::grid_view::GridView;
use ir::{TableColTrackIr, TableRowIr};

/// Prune collapsed zero-height empty rows (e.g. conditional `table.header` continuation
/// rows like `context if here().page() > start { [续表] }` that lay out at `<= 0.5pt`
/// height on page 1) while transferring their top/bottom borders to adjacent rows.
pub(super) fn prune_collapsed_empty_rows(
    rows: &mut Vec<TableRowIr>,
    row_heights_pt: &mut Vec<f64>,
    kept_orig_ys: &mut Vec<usize>,
    row_has_explicit_height: &[bool],
    measured_row_heights_pt: &[f64],
    cell_nodes_map: &CellNodeMap,
    num_cols: usize,
) {
    let mut r_idx = 0;
    while r_idx < rows.len() && rows.len() > 1 {
        let orig_y = kept_orig_ys[r_idx];
        let explicit_h = row_has_explicit_height[orig_y];
        let mut any_cell_in_map = false;
        let mut max_csize_y = 0.0_f64;
        for x in 0..num_cols {
            if let Some(entry) = cell_nodes_map.get(&(x, orig_y)) {
                any_cell_in_map = true;
                max_csize_y = max_csize_y.max(entry.size.y.to_pt());
            }
        }
        let measured_row_h = measured_row_heights_pt[orig_y];
        let collapsed_height = max_csize_y <= 0.5 && measured_row_h <= 0.5;
        let all_cells_empty = rows[r_idx].cells.iter().all(|c| {
            c.blocks.is_empty()
                && c.rowspan == 1
                && c.fill.is_none()
                && c.inset.top + c.inset.bottom <= 0.5
        });
        let covered_by_earlier_rowspan = (0..r_idx).any(|prev_idx| {
            rows[prev_idx]
                .cells
                .iter()
                .any(|c| c.rowspan > 1 && prev_idx + c.rowspan > r_idx)
        });

        if !explicit_h
            && any_cell_in_map
            && collapsed_height
            && all_cells_empty
            && !covered_by_earlier_rowspan
        {
            let dropped = rows.remove(r_idx);
            row_heights_pt.remove(r_idx);
            kept_orig_ys.remove(r_idx);
            transfer_dropped_row_borders(&dropped, r_idx, rows);
        } else {
            r_idx += 1;
        }
    }

    for (new_y, row) in rows.iter_mut().enumerate() {
        for cell in &mut row.cells {
            cell.y = new_y;
        }
    }
}

fn transfer_dropped_row_borders(
    dropped: &TableRowIr,
    r_idx: usize,
    rows: &mut [TableRowIr],
) {
    for c in &dropped.cells {
        let c_start = c.x;
        let c_end = c.x + c.colspan.max(1);
        if r_idx < rows.len() {
            let next_stroke = c
                .borders
                .bottom
                .as_ref()
                .or_else(|| (r_idx == 0).then_some(c.borders.top.as_ref()).flatten());
            if let Some(b) = next_stroke {
                for next_c in &mut rows[r_idx].cells {
                    let n_start = next_c.x;
                    let n_end = next_c.x + next_c.colspan.max(1);
                    if c_start < n_end
                        && n_start < c_end
                        && next_c
                            .borders
                            .top
                            .as_ref()
                            .is_none_or(|e| e.thickness_pt < b.thickness_pt)
                    {
                        next_c.borders.top = Some(b.clone());
                    }
                }
            }
        }
        if r_idx > 0
            && let Some(ref t) = c.borders.top
        {
            for prev_c in &mut rows[r_idx - 1].cells {
                let p_start = prev_c.x;
                let p_end = prev_c.x + prev_c.colspan.max(1);
                if c_start < p_end
                    && p_start < c_end
                    && prev_c
                        .borders
                        .bottom
                        .as_ref()
                        .is_none_or(|e| e.thickness_pt < t.thickness_pt)
                {
                    prev_c.borders.bottom = Some(t.clone());
                }
            }
        }
    }
}

/// Shift horizontal column gutter from a bottom-bordered field column `x` onto the next
/// column `x + 1`'s left inset so Word's bottom border stops cleanly at the field edge
/// rather than extending across the column gutter.
pub(super) fn shift_bottom_bordered_grid_col_gutters(
    grid_view: &GridView<'_>,
    cols: &mut [TableColTrackIr],
    rows: &mut [TableRowIr],
) {
    if !grid_view.has_gutter() || grid_view.num_cols <= 1 {
        return;
    }
    for x in 0..(grid_view.num_cols - 1) {
        let col_gutter_pt = grid_view.positive_col_gutter_after(x);
        if col_gutter_pt <= 0.5 || cols[x].width_pt() <= col_gutter_pt + 20.0 {
            continue;
        }
        let col_has_bottom_border = rows
            .iter()
            .any(|r| r.cells.iter().any(|c| c.x == x && c.borders.bottom.is_some()));
        let next_col_has_bottom_border = rows.iter().any(|r| {
            r.cells
                .iter()
                .any(|c| c.x == x + 1 && c.borders.bottom.is_some())
        });

        if col_has_bottom_border && !next_col_has_bottom_border {
            *cols[x].width_pt_mut() -= col_gutter_pt;
            *cols[x + 1].width_pt_mut() += col_gutter_pt;
            for r in rows.iter_mut() {
                for c in &mut r.cells {
                    if c.x == x + 1 {
                        c.inset.left += col_gutter_pt;
                    }
                }
            }
        } else if !col_has_bottom_border && col_gutter_pt >= 4.0 {
            for r in rows.iter_mut() {
                for c in &mut r.cells {
                    if c.x == x {
                        c.inset.right = c.inset.right.max(col_gutter_pt);
                    }
                }
            }
        }
    }
}
