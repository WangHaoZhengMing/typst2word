//! Per-row / per-cell IR extraction and cell content unwrapping for tables and grids.

use std::collections::HashMap;

use typst::foundations::Packed;
use typst::introspection::Location;
use typst::layout::BoxElem;
use typst::layout::grid::resolve::{Cell, Entry};
use typst::visualize::Paint;

use super::grid_view::GridView;
use super::props::{ExtractedCellProps, ResolvedCellSpec};
use super::{CellNodeEntry, CellNodeMap};
use crate::ExtractorContext;
use crate::color::paint_to_hex;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, SidesPtIr, TableCellIr, TableColTrackIr, TableKindIr};

pub(super) struct RowExtractContext<'a> {
    pub(super) grid_view: &'a GridView<'a>,
    pub(super) cell_nodes_map: &'a CellNodeMap,
    pub(super) cell_props: &'a HashMap<(usize, usize), ExtractedCellProps>,
    pub(super) table_loc: Option<Location>,
    pub(super) cols: &'a [TableColTrackIr],
    pub(super) table_left_x: f64,
    pub(super) is_semantic_table: bool,
}

impl<'a> ExtractorContext<'a> {
    pub(super) fn extract_table_row_cells(
        &mut self,
        row_ctx: &RowExtractContext<'_>,
        y: usize,
        is_header: bool,
    ) -> Vec<TableCellIr> {
        let num_cols = row_ctx.grid_view.num_cols;
        let mut row_cells = Vec::with_capacity(num_cols);
        let row_min_y = if !row_ctx.is_semantic_table && num_cols > 1 {
            (0..num_cols)
                .filter_map(|cx| row_ctx.cell_nodes_map.get(&(cx, y)))
                .filter_map(|entry| first_figure_or_table_y(&entry.children))
                .fold(f64::INFINITY, f64::min)
        } else {
            f64::INFINITY
        };

        for x in 0..num_cols {
            let Some(Entry::Cell(resolved_cell)) = row_ctx.grid_view.entry(x, y) else {
                continue;
            };
            row_cells.push(self.extract_single_cell(
                row_ctx,
                resolved_cell,
                x,
                y,
                is_header,
                row_min_y,
            ));
        }

        if !row_ctx.is_semantic_table && row_ctx.grid_view.has_gutter() {
            apply_grid_row_gutters(row_ctx.grid_view, y, &mut row_cells);
        }

        row_cells
    }

    fn extract_single_cell(
        &mut self,
        row_ctx: &RowExtractContext<'_>,
        resolved_cell: &Cell,
        x: usize,
        y: usize,
        is_header: bool,
        row_min_y: f64,
    ) -> TableCellIr {
        if let Some(Paint::Tiling(_)) = &resolved_cell.fill {
            self.record_unsupported_paint("table.cell.fill", resolved_cell.body.span());
        }
        let fill = resolved_cell.fill.as_ref().and_then(paint_to_hex);
        let cell_entry = row_ctx.cell_nodes_map.get(&(x, y));
        let mut spec = self.resolve_cell_spec(
            row_ctx.grid_view.grid,
            resolved_cell,
            cell_entry,
            row_ctx.cell_props.get(&(x, y)).copied(),
            row_ctx.table_loc,
            x,
            y,
            row_ctx.grid_view.num_cols,
            row_ctx.grid_view.num_rows,
            is_header,
            row_ctx.is_semantic_table,
        );

        let (inset, cell_blocks) = if let Some(entry) = cell_entry {
            self.extract_cell_body(row_ctx, entry, x, &fill, &mut spec, row_min_y)
        } else {
            (spec.inset, Vec::new())
        };

        TableCellIr {
            x,
            y,
            colspan: spec.colspan,
            rowspan: spec.rowspan,
            fill,
            borders: spec.borders,
            inset,
            halign: spec.halign,
            valign: spec.valign,
            is_header_cell: spec.is_header,
            blocks: cell_blocks,
        }
    }

    fn extract_cell_body(
        &mut self,
        row_ctx: &RowExtractContext<'_>,
        entry: &CellNodeEntry,
        x: usize,
        fill: &Option<String>,
        spec: &mut ResolvedCellSpec,
        row_min_y: f64,
    ) -> (SidesPtIr, Vec<BlockNode>) {
        let cnodes = &entry.children;
        let mut ins = spec.inset;
        let ha = spec.halign;
        let eff_span = spec.colspan.max(1);
        let col_left: f64 =
            row_ctx.table_left_x + row_ctx.cols.iter().take(x).map(|c| c.width_pt()).sum::<f64>();
        let gutter_pt = if x + eff_span < row_ctx.grid_view.num_cols {
            row_ctx.grid_view.positive_col_gutter_after(x + eff_span - 1)
        } else {
            0.0
        };
        let span_w: f64 = row_ctx
            .cols
            .iter()
            .skip(x)
            .take(eff_span)
            .map(|c| c.width_pt())
            .sum::<f64>()
            - gutter_pt;
        let mut cell_inner_w = (span_w - ins.left - ins.right).max(12.0);

        let promoted_box_nodes = if !row_ctx.is_semantic_table
            && fill.is_none()
            && !spec.borders.has_any()
        {
            self.try_promote_sole_box_border(cnodes, span_w, &mut cell_inner_w, spec, &mut ins)
        } else {
            None
        };

        let mut blks = self.with_scope(|ctx| {
            ctx.scope.container_inset_pt += ins.left + ins.right + 1.0;
            if span_w > 12.0 {
                ctx.scope.active_group_bounds_pt = Some((col_left, col_left + span_w));
                ctx.scope.active_avail_width_pt = Some(cell_inner_w);
            }
            match promoted_box_nodes.as_deref() {
                Some(content_nodes) => ctx.extract_blocks_from_nodes(content_nodes, 0, ha),
                None => ctx.extract_blocks_from_nodes(cnodes, 0, ha),
            }
        });

        if !row_ctx.is_semantic_table && fill.is_none() && !spec.borders.has_any() {
            self.try_unwrap_cell_border_container(&mut blks, spec, &mut ins);
        }

        if !row_ctx.is_semantic_table
            && row_min_y.is_finite()
            && let Some(cell_fig_y) = first_figure_or_table_y(cnodes)
        {
            let top_offset = cell_fig_y - row_min_y;
            if (4.0..=60.0).contains(&top_offset) {
                ins.top += top_offset;
            }
        }

        (ins, blks)
    }

    /// Promote a sole full-width bottom-stroked `#box(width: 100%, stroke: (bottom: ...))`
    /// inside an unbordered layout grid cell directly onto the cell's bottom border + inset.
    fn try_promote_sole_box_border(
        &self,
        cnodes: &[TreeNode],
        span_w: f64,
        cell_inner_w: &mut f64,
        spec: &mut ResolvedCellSpec,
        ins: &mut SidesPtIr,
    ) -> Option<Vec<TreeNode>> {
        let (box_elem, box_loc, box_children) = try_find_sole_box_elem(cnodes)?;
        let group_entry = box_children.iter().find_map(|c| match c {
            TreeNode::Group {
                group,
                children: gchildren,
                ..
            } => Some((group, gchildren.as_slice())),
            _ => None,
        });
        let (box_w_pt, box_h_pt) = if let Some((group, _)) = group_entry {
            (group.frame.size().x.to_pt(), group.frame.size().y.to_pt())
        } else {
            let (_, _, w, h) = Self::estimate_nodes_bbox(box_children);
            (w.max(0.0), h.max(0.0))
        };
        let (has_tiling, props) =
            self.resolve_box_elem_props(box_elem, box_loc, box_w_pt, box_h_pt);
        if has_tiling
            || !props.is_bottom_line_only()
            || props.width_pt < (*cell_inner_w - 4.0).max(12.0)
            || props.text_baseline_shift_pt.is_some_and(|s| s.abs() > 0.1)
            || props.inset.left.abs() > 24.0
            || props.inset.right.abs() > 24.0
        {
            return None;
        }
        spec.borders = props.borders;
        *ins = SidesPtIr {
            top: ins.top + props.inset.top,
            bottom: ins.bottom + props.inset.bottom,
            left: ins.left + props.inset.left,
            right: ins.right + props.inset.right,
        };
        *cell_inner_w = (span_w - ins.left - ins.right).max(12.0);
        let raw_inner = group_entry.map_or(box_children, |(_, gc)| gc);
        let (content_children, _) = Self::split_box_bg_and_content(raw_inner);
        Some(content_children)
    }

    /// Unwrap a sole top/bottom-bordered `Container` (or legacy 1x1 `StyledContainer`) inside
    /// an unbordered layout grid cell onto the cell itself.
    fn try_unwrap_cell_border_container(
        &mut self,
        blks: &mut Vec<BlockNode>,
        spec: &mut ResolvedCellSpec,
        ins: &mut SidesPtIr,
    ) {
        if blks.len() != 1 {
            return;
        }
        if matches!(
            &blks[0],
            BlockNode::Container(inner)
                if inner.style.fill.is_none()
                    && inner.style.borders.left.is_none()
                    && inner.style.borders.right.is_none()
                    && inner.style.borders.has_any()
        ) {
            let Some(BlockNode::Container(inner)) = blks.pop() else {
                unreachable!()
            };
            spec.borders = inner.style.borders;
            *ins = inner.style.inset;
            *blks = inner.body;
        } else if matches!(
            &blks[0],
            BlockNode::Table(inner)
                if inner.kind == TableKindIr::StyledContainer
                    && inner.rows.len() == 1
                    && inner.rows[0].cells.len() == 1
                    && inner.rows[0].cells[0].fill.is_none()
                    && inner.rows[0].cells[0].borders.left.is_none()
                    && inner.rows[0].cells[0].borders.right.is_none()
                    && inner.rows[0].cells[0].borders.has_any()
        ) {
            let Some(BlockNode::Table(mut inner)) = blks.pop() else {
                unreachable!()
            };
            let inner_cell = inner.rows.remove(0).cells.remove(0);
            spec.borders = inner_cell.borders;
            *ins = inner_cell.inset;
            *blks = inner_cell.blocks;
            self.report.tables_count = self.report.tables_count.saturating_sub(1);
        }
    }
}

/// Preserve Typst's exact `grid(gutter: ...)` row gutter in IR using the grid's scoped font size;
/// Word line-box leading compensation belongs exclusively in `word-construct` (`WordCellMarginsDxa`).
fn apply_grid_row_gutters(grid_view: &GridView<'_>, y: usize, row_cells: &mut [TableCellIr]) {
    let row_has_bottom_border = row_cells.iter().any(|c| c.borders.bottom.is_some());
    if row_has_bottom_border {
        if y > 0 {
            let row_gutter_pt = grid_view.row_gutter_after(y - 1);
            if row_gutter_pt > 0.0 {
                for c in row_cells.iter_mut() {
                    c.inset.top += row_gutter_pt;
                }
            }
        }
    } else if y + 1 < grid_view.num_rows {
        let row_gutter_pt = grid_view.row_gutter_after(y);
        if row_gutter_pt > 0.0 {
            for c in row_cells.iter_mut() {
                c.inset.bottom += row_gutter_pt;
            }
        }
    }
}

fn try_find_sole_box_elem(
    nodes: &[TreeNode],
) -> Option<(&Packed<BoxElem>, Location, &[TreeNode])> {
    let significant: Vec<&TreeNode> = nodes
        .iter()
        .filter(|n| match n {
            TreeNode::Text { text, .. } => !text.text.trim().is_empty(),
            TreeNode::Shape { shape, .. } => {
                let sz = shape.geometry.bbox(None).size();
                sz.x.to_pt().abs() > 0.5 || sz.y.to_pt().abs() > 0.5
            }
            _ => true,
        })
        .collect();
    let [sole] = significant.as_slice() else {
        return None;
    };
    match sole {
        TreeNode::Element {
            elem,
            loc,
            children,
            ..
        } => {
            if let Some(box_elem) = elem.to_packed::<BoxElem>() {
                Some((box_elem, *loc, children.as_slice()))
            } else if elem.is::<typst::model::ParElem>()
                || elem.is::<typst::layout::AlignElem>()
                || elem.is::<typst::pdf::PdfMarkerTag>()
                || elem.elem().name() == "context"
            {
                try_find_sole_box_elem(children)
            } else {
                None
            }
        }
        TreeNode::Group { children, .. } => try_find_sole_box_elem(children),
        _ => None,
    }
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
                if elem.is::<typst::model::FigureElem>() || elem.is::<typst::model::TableElem>() {
                    let y = pos.y.to_pt();
                    if y > 0.0 {
                        return Some(y);
                    }
                }
                if let Some(y) = first_figure_or_table_y(children) {
                    return Some(y);
                }
            }
            TreeNode::Group { children, .. } => {
                if let Some(y) = first_figure_or_table_y(children) {
                    return Some(y);
                }
            }
            _ => {}
        }
    }
    None
}
