//! Per-row / per-cell IR extraction and cell content unwrapping for tables and grids.

use typst::introspection::Location;
use typst::layout::Sizing;
use typst::layout::grid::resolve::{CellGrid, Entry};
use typst::visualize::Paint;

use super::CellNodeMap;
use crate::ExtractorContext;
use crate::color::paint_to_hex;
use crate::frame_tree::TreeNode;
use ir::{HAlignIr, SidesPtIr, TableCellIr, TableColTrackIr, TableKindIr, VAlignIr};

impl<'a> ExtractorContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn extract_table_row_cells(
        &mut self,
        grid: &CellGrid,
        cell_nodes_map: &CellNodeMap,
        table_loc: Option<Location>,
        cols: &[TableColTrackIr],
        table_left_x: f64,
        avail_w_pt: f64,
        base_font_pt: f64,
        y: usize,
        num_cols: usize,
        num_rows: usize,
        factor: usize,
        is_header: bool,
        is_semantic_table: bool,
    ) -> Vec<TableCellIr> {
        let raw_y = y * factor;
        let mut row_cells = Vec::with_capacity(num_cols);
        let row_min_y = if !is_semantic_table && num_cols > 1 {
            (0..num_cols)
                .filter_map(|cx| cell_nodes_map.get(&(cx, y)))
                .filter_map(|(_, _, cnodes, _)| Self::first_figure_or_table_y(cnodes))
                .fold(f64::INFINITY, f64::min)
        } else {
            f64::INFINITY
        };

        for x in 0..num_cols {
            let raw_x = x * factor;
            let Some(entry) = grid.entry(raw_x, raw_y) else {
                continue;
            };

            match entry {
                Entry::Cell(resolved_cell) => {
                    let colspan = resolved_cell.colspan.get();
                    let rowspan = resolved_cell.rowspan.get();

                    if let Some(Paint::Tiling(_)) = &resolved_cell.fill {
                        self.record_unsupported_paint("table.cell.fill", resolved_cell.body.span());
                    }
                    let fill = resolved_cell.fill.as_ref().and_then(paint_to_hex);
                    let mut borders = Self::extract_cell_borders(
                        grid,
                        resolved_cell,
                        x,
                        y,
                        colspan,
                        rowspan,
                        num_cols,
                        num_rows,
                        is_semantic_table,
                    );

                    let (inset, halign, valign, is_header_cell, cell_blocks) =
                        if let Some((cell_elem, cell_loc, cnodes, _)) = cell_nodes_map.get(&(x, y))
                        {
                            let (mut ins, ha, va, ih) = self.extract_cell_props(
                                cell_elem,
                                *cell_loc,
                                table_loc,
                                is_header,
                                is_semantic_table,
                            );
                            let mut blks = self.with_scope(|ctx| {
                                let table_base_x = table_left_x;
                                ctx.scope.container_inset_pt += ins.left + ins.right + 1.0;
                                let col_left: f64 =
                                    table_base_x + cols.iter().take(x).map(|c| c.width_pt()).sum::<f64>();
                                let eff_span = colspan.max(1);
                                let gutter_pt = if grid.has_gutter && x + eff_span < num_cols {
                                    let raw_g = (x + eff_span - 1) * 2 + 1;
                                    match grid.cols.get(raw_g) {
                                        Some(Sizing::Rel(rel)) => {
                                            (Self::resolve_length_pt(rel.abs, base_font_pt)
                                                + rel.rel.get() * avail_w_pt)
                                                .max(0.0)
                                        }
                                        _ => 0.0,
                                    }
                                } else {
                                    0.0
                                };
                                let span_w: f64 = cols
                                    .iter()
                                    .skip(x)
                                    .take(eff_span)
                                    .map(|c| c.width_pt())
                                    .sum::<f64>()
                                    - gutter_pt;
                                let cell_inner_w = (span_w - ins.left - ins.right).max(12.0);
                                if span_w > 12.0 {
                                    ctx.scope.active_group_bounds_pt =
                                        Some((col_left, col_left + span_w));
                                    ctx.scope.active_avail_width_pt = Some(cell_inner_w);
                                }
                                ctx.extract_blocks_from_nodes(cnodes, 0, ha)
                            });
                            if !is_semantic_table
                                && fill.is_none()
                                && !borders.has_any()
                                && blks.len() == 1
                            {
                                if matches!(
                                    &blks[0],
                                    ir::BlockNode::Container(inner)
                                        if inner.style.fill.is_none()
                                            && inner.style.borders.left.is_none()
                                            && inner.style.borders.right.is_none()
                                            && inner.style.borders.has_any()
                                ) {
                                    let Some(ir::BlockNode::Container(inner)) = blks.pop() else {
                                        unreachable!()
                                    };
                                    borders = inner.style.borders;
                                    ins = inner.style.inset;
                                    blks = inner.body;
                                } else if matches!(
                                    &blks[0],
                                    ir::BlockNode::Table(inner)
                                        if inner.kind == TableKindIr::StyledContainer
                                            && inner.rows.len() == 1
                                            && inner.rows[0].cells.len() == 1
                                            && inner.rows[0].cells[0].fill.is_none()
                                            && inner.rows[0].cells[0].borders.left.is_none()
                                            && inner.rows[0].cells[0].borders.right.is_none()
                                            && inner.rows[0].cells[0].borders.has_any()
                                ) {
                                    let Some(ir::BlockNode::Table(mut inner)) = blks.pop() else {
                                        unreachable!()
                                    };
                                    let inner_cell = inner.rows.remove(0).cells.remove(0);
                                    borders = inner_cell.borders;
                                    ins = inner_cell.inset;
                                    blks = inner_cell.blocks;
                                    self.report.tables_count =
                                        self.report.tables_count.saturating_sub(1);
                                }
                            }
                            if !is_semantic_table
                                && row_min_y.is_finite()
                                && let Some(cell_fig_y) = Self::first_figure_or_table_y(cnodes)
                            {
                                let top_offset = cell_fig_y - row_min_y;
                                if (4.0..=60.0).contains(&top_offset) {
                                    ins.top += top_offset;
                                }
                            }
                            (ins, ha, va, ih, blks)
                        } else {
                            let ins = if is_semantic_table {
                                SidesPtIr::default()
                            } else {
                                SidesPtIr::zero()
                            };
                            (ins, HAlignIr::Left, VAlignIr::Top, is_header, Vec::new())
                        };

                    row_cells.push(TableCellIr {
                        x,
                        y,
                        colspan,
                        rowspan,
                        fill,
                        borders,
                        inset,
                        halign,
                        valign,
                        is_header_cell,
                        blocks: cell_blocks,
                    });
                }
                Entry::Merged { .. } => {}
            }
        }

        // Preserve Typst's exact `grid(gutter: ...)` row gutter in IR; Word line-box leading
        // compensation belongs exclusively in `word-construct` (`WordCellMarginsDxa`).
        if !is_semantic_table && grid.has_gutter {
            let base_font_pt = Self::resolve_length_pt(
                self.scoped_style_chain(None).get(typst::text::TextElem::size).0,
                11.0,
            );
            let row_has_bottom_border = row_cells.iter().any(|c| c.borders.bottom.is_some());
            if row_has_bottom_border {
                if y > 0
                    && let Some(Sizing::Rel(rel)) = grid.rows.get(raw_y - 1)
                    && rel.rel.is_zero()
                {
                    let row_gutter_pt = Self::resolve_length_pt(rel.abs, base_font_pt);
                    if row_gutter_pt > 0.0 {
                        for c in &mut row_cells {
                            c.inset.top += row_gutter_pt;
                        }
                    }
                }
            } else if y + 1 < num_rows
                && let Some(Sizing::Rel(rel)) = grid.rows.get(raw_y + 1)
                && rel.rel.is_zero()
            {
                let row_gutter_pt = Self::resolve_length_pt(rel.abs, base_font_pt);
                if row_gutter_pt > 0.0 {
                    for c in &mut row_cells {
                        c.inset.bottom += row_gutter_pt;
                    }
                }
            }
        }

        row_cells
    }

    fn first_figure_or_table_y(nodes: &[TreeNode]) -> Option<f64> {
        for node in nodes {
            match node {
                TreeNode::Element {
                    elem,
                    pos,
                    children,
                    ..
                } => {
                    if elem.is::<typst::model::FigureElem>() || elem.is::<typst::model::TableElem>()
                    {
                        let y = pos.y.to_pt();
                        if y > 0.0 {
                            return Some(y);
                        }
                    }
                    if let Some(y) = Self::first_figure_or_table_y(children) {
                        return Some(y);
                    }
                }
                TreeNode::Group { children, .. } => {
                    if let Some(y) = Self::first_figure_or_table_y(children) {
                        return Some(y);
                    }
                }
                _ => {}
            }
        }
        None
    }
}
