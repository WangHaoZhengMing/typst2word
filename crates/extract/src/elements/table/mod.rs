//! `table` / `grid` -> `BlockNode::Table` (column/row sizing, spans, borders, fills, insets).

mod cells;
mod geometry;
mod props;

use std::collections::HashMap;

use typst::foundations::Content;
use typst::introspection::Location;
use typst::layout::grid::resolve::{CellGrid, Entry};
use typst::layout::{Point, Size, Sizing};
use typst::syntax::Span;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{HAlignIr, SemanticRoleIr, TableIr, TableKindIr, TableRowIr};

pub(crate) struct CellNodeEntry {
    pub(super) elem: Content,
    pub(super) loc: Location,
    #[allow(dead_code)]
    pub(super) pos: Point,
    pub(crate) children: Vec<TreeNode>,
    pub(super) size: Size,
}

pub(crate) type CellNodeMap = HashMap<(usize, usize), CellNodeEntry>;

impl<'a> ExtractorContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extract_table_or_grid(
        &mut self,
        cell_grid: Option<&CellGrid>,
        span: Span,
        loc_opt: Option<Location>,
        pos: Point,
        kind: TableKindIr,
        summary: Option<String>,
        children: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Option<TableIr> {
        let is_semantic_table = kind == TableKindIr::SemanticTable;
        let grid = cell_grid?;
        let num_cols = grid.non_gutter_column_count();
        let num_rows = grid.non_gutter_row_count();
        if num_cols == 0 || num_rows == 0 {
            return None;
        }

        let role = if is_semantic_table {
            SemanticRoleIr::Table
        } else {
            SemanticRoleIr::Grid
        };
        let in_quote = self.layout.parent_node_stack.iter().any(|pid| {
            self.layout
                .origins
                .get(pid)
                .is_some_and(|o| matches!(o.role, Some(SemanticRoleIr::Quote)))
        });
        let table_id = self.alloc_node_with_fragments(span, loc_opt, Some(role), children);
        self.layout.parent_node_stack.push(table_id);

        // 1. Collect laid-out non-repeated cell nodes keyed by `(x, y)` (non-gutter indices).
        let factor = if grid.has_gutter { 2 } else { 1 };
        let mut cell_nodes_map: CellNodeMap = HashMap::new();
        Self::collect_table_cell_nodes(children, &mut cell_nodes_map);

        let (bbox_x, _, bbox_w, _) = Self::estimate_nodes_bbox(children);
        let table_origin_x = match children {
            [TreeNode::Group { pos: gpos, .. }] => gpos.x.to_pt(),
            _ => pos.x.to_pt(),
        };
        let col_w = self.current_column_width_pt();
        let (col_count, col_gutter) = self.layout.active_columns;
        let ref_x = if bbox_w > 0.5 && bbox_x.is_finite() {
            bbox_x.min(table_origin_x)
        } else {
            table_origin_x
        };
        let (left_bound, right_bound) = if let Some((gl, gr)) = self.scope.active_group_bounds_pt {
            if col_count > 1 && ref_x >= gl - 4.0 && bbox_w <= col_w + 12.0 {
                let col_idx = (((ref_x - gl + 4.0).max(0.0)) / (col_w + col_gutter).max(1.0))
                    .floor() as usize;
                let cl = gl + (col_idx.min(col_count - 1) as f64) * (col_w + col_gutter);
                (cl, cl + col_w)
            } else {
                (gl, gr.max(gl + 40.0))
            }
        } else if col_count > 1 && ref_x >= self.layout.content_left_pt - 4.0 && bbox_w <= col_w + 12.0 {
            let col_idx = (((ref_x - self.layout.content_left_pt + 4.0).max(0.0))
                / (col_w + col_gutter).max(1.0))
            .floor() as usize;
            let cl = self.layout.content_left_pt
                + (col_idx.min(col_count - 1) as f64) * (col_w + col_gutter);
            (cl, cl + col_w)
        } else {
            (self.layout.content_left_pt, self.layout.content_right_pt)
        };

        // Block-level `#align(center/right)[#table(...)]` / `#set align(center)` realizes as a
        // style on the element's `StyleChain` (without an enclosing `AlignElem` tag), so honor
        // `AlignElem::alignment` when the caller only inherited `Left`.
        let eff_inherited_align = if inherited_align == HAlignIr::Left {
            let chain = self.scoped_style_chain(loc_opt);
            let (style_align, _) = Self::alignment_to_ir(typst::foundations::Smart::Custom(
                chain.get(typst::layout::AlignElem::alignment),
            ));
            if matches!(style_align, HAlignIr::Center | HAlignIr::Right) {
                style_align
            } else {
                inherited_align
            }
        } else {
            inherited_align
        };

        // Capture untagged soft `#pad(...)` horizontal offsets (e.g. full-bleed `#pad(x: -36pt)`
        // slide header/footer grids or `#pad(left: ...)` inside `#show` / `context`).
        let untagged_pad_offset_pt = if eff_inherited_align == HAlignIr::Left
            && self.scope.container_inset_pt <= 0.1
            && list_level == 0
            && !in_quote
        {
            let raw_off = table_origin_x - left_bound;
            if (-144.0..=-1.5).contains(&raw_off) || (2.0..=48.0).contains(&raw_off) {
                raw_off
            } else {
                0.0
            }
        } else {
            0.0
        };

        let left_indent_pt = if list_level > 0 && eff_inherited_align == HAlignIr::Left {
            15.0 * list_level as f64
        } else {
            untagged_pad_offset_pt
        };
        let base_avail_w = self.current_available_width_pt();
        let content_avail_w = (base_avail_w - left_indent_pt.max(0.0)).max(base_avail_w.min(36.0));
        let single_outer_group_w = match children {
            [TreeNode::Group { group, .. }] => group.frame.size().x.to_pt(),
            _ => 0.0,
        };
        let laid_out_span_w = if bbox_w > 0.5 && bbox_x.is_finite() {
            (bbox_x + bbox_w - table_origin_x.min(bbox_x)).max(bbox_w)
        } else {
            0.0
        };
        let avail_w_pt = if self.scope.container_inset_pt > 0.1 {
            if single_outer_group_w > 20.0 {
                single_outer_group_w.min(content_avail_w)
            } else {
                content_avail_w
            }
        } else if single_outer_group_w > 40.0 {
            single_outer_group_w
        } else if laid_out_span_w > content_avail_w + 1.0 {
            laid_out_span_w
        } else {
            content_avail_w
        };

        // 2. Resolve column widths and row heights from explicit sizings and laid-out frames.
        let base_font_pt = Self::resolve_length_pt(
            self.scoped_style_chain(loc_opt)
                .get(typst::text::TextElem::size)
                .0,
            11.0,
        );
        let mut dims = self.resolve_table_dimensions(
            grid,
            &cell_nodes_map,
            loc_opt,
            is_semantic_table,
            avail_w_pt,
            base_font_pt,
            factor,
        );

        let raw_header_rows = grid
            .headers
            .iter()
            .map(|h| h.range.end / factor)
            .max()
            .unwrap_or(0);
        let footer_range = grid
            .footer
            .as_ref()
            .map(|f| (f.start / factor)..((f.end + factor - 1) / factor));

        // Filter out rows that were not laid out in this fragment (e.g. a table split across
        // Word sections where trailing rows spilled onto the next section/page), while preserving
        // rows that either have at least one laid-out cell in `cell_nodes_map` OR are pure
        // `Entry::Merged` continuations of an already-kept row's `rowspan`.
        let kept_rows: Vec<usize> = if cell_nodes_map.is_empty() {
            (0..num_rows).collect()
        } else {
            let mut kept = Vec::with_capacity(num_rows);
            let mut row_present = vec![false; num_rows];
            for y in 0..num_rows {
                let has_laid_out_cell = (0..num_cols).any(|x| cell_nodes_map.contains_key(&(x, y)));
                if has_laid_out_cell {
                    row_present[y] = true;
                    kept.push(y);
                    continue;
                }
                let raw_y = y * factor;
                let has_own_cell = (0..num_cols).any(|x| {
                    matches!(grid.entry(x * factor, raw_y), Some(Entry::Cell(_)))
                });
                let covered_by_kept_rowspan = !has_own_cell
                    && (0..num_cols).any(|x| {
                        grid.parent_cell_position(x * factor, raw_y)
                            .is_some_and(|p| {
                                let py = p.y / factor;
                                py < y && row_present[py]
                            })
                    });
                if covered_by_kept_rowspan {
                    row_present[y] = true;
                    kept.push(y);
                }
            }
            kept
        };
        if kept_rows.is_empty() {
            self.layout.parent_node_stack.pop();
            return None;
        }

        let table_left_x = if table_origin_x.is_finite() && table_origin_x > 0.5 {
            table_origin_x
        } else if bbox_w > 0.5 && bbox_x.is_finite() {
            bbox_x
        } else {
            self.scope
                .active_group_bounds_pt
                .map(|(l, _)| l)
                .unwrap_or(self.layout.content_left_pt)
        };

        // 3. Extract rows and cells.
        let kept_len = kept_rows.len();
        let mut rows = Vec::with_capacity(kept_len);
        let mut row_heights_pt = Vec::with_capacity(kept_len);
        for (new_y, &y) in kept_rows.iter().enumerate() {
            let is_header = y < raw_header_rows;
            let is_footer = footer_range.as_ref().is_some_and(|r| r.contains(&y));
            let mut row_cells = self.extract_table_row_cells(
                grid,
                &cell_nodes_map,
                loc_opt,
                &dims.cols,
                table_left_x,
                avail_w_pt,
                base_font_pt,
                y,
                num_cols,
                num_rows,
                factor,
                is_header,
                is_semantic_table,
            );
            for cell in &mut row_cells {
                cell.y = new_y;
                cell.rowspan = cell.rowspan.min(kept_len - new_y).max(1);
            }
            row_heights_pt.push(dims.row_heights_pt[y]);
            rows.push(TableRowIr {
                height_pt: if dims.row_has_explicit_height[y] && dims.row_heights_pt[y] > 1.0 {
                    Some(dims.row_heights_pt[y])
                } else {
                    None
                },
                is_header,
                is_footer,
                cells: row_cells,
            });
        }
        let mut kept_orig_ys = kept_rows.clone();
        dims.row_heights_pt = row_heights_pt;

        // Prune collapsed zero-height empty rows (e.g. conditional `table.header` continuation
        // rows like `context if here().page() > start { [续表] }` that lay out at `<= 0.5pt`
        // height on page 1) while transferring their top/bottom borders to adjacent rows.
        let mut r_idx = 0;
        while r_idx < rows.len() && rows.len() > 1 {
            let orig_y = kept_orig_ys[r_idx];
            let explicit_h = dims.row_has_explicit_height[orig_y];
            let mut any_cell_in_map = false;
            let mut max_csize_y = 0.0_f64;
            for x in 0..num_cols {
                if let Some(entry) = cell_nodes_map.get(&(x, orig_y)) {
                    any_cell_in_map = true;
                    max_csize_y = max_csize_y.max(entry.size.y.to_pt());
                }
            }
            let measured_row_h = dims.measured_row_heights_pt[orig_y];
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
                dims.row_heights_pt.remove(r_idx);
                kept_orig_ys.remove(r_idx);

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
            } else {
                r_idx += 1;
            }
        }
        for (new_y, row) in rows.iter_mut().enumerate() {
            for cell in &mut row.cells {
                cell.y = new_y;
            }
        }
        let header_rows = rows.iter().take_while(|r| r.is_header).count();
        let footer_rows = rows.iter().filter(|r| r.is_footer).count();
        self.layout.parent_node_stack.pop();

        // Shift horizontal column gutter from a bottom-bordered field column `x` to the next column `x + 1`'s left inset.
        if !is_semantic_table && grid.has_gutter && num_cols > 1 {
            for x in 0..(num_cols - 1) {
                let col_has_bottom_border = rows.iter().any(|r| {
                    r.cells
                        .iter()
                        .any(|c| c.x == x && c.borders.bottom.is_some())
                });
                let next_col_has_bottom_border = rows.iter().any(|r| {
                    r.cells
                        .iter()
                        .any(|c| c.x == x + 1 && c.borders.bottom.is_some())
                });
                if let Some(Sizing::Rel(rel)) = grid.cols.get(x * 2 + 1)
                {
                    let col_gutter_pt = (Self::resolve_length_pt(rel.abs, base_font_pt)
                        + rel.rel.get() * avail_w_pt)
                        .max(0.0);
                    if col_has_bottom_border
                        && !next_col_has_bottom_border
                        && col_gutter_pt > 0.5
                        && dims.cols[x].width_pt() > col_gutter_pt + 20.0
                    {
                        *dims.cols[x].width_pt_mut() -= col_gutter_pt;
                        *dims.cols[x + 1].width_pt_mut() += col_gutter_pt;
                        for r in &mut rows {
                            for c in &mut r.cells {
                                if c.x == x + 1 {
                                    c.inset.left += col_gutter_pt;
                                }
                            }
                        }
                    } else if !col_has_bottom_border
                        && col_gutter_pt >= 4.0
                        && dims.cols[x].width_pt() > col_gutter_pt + 20.0
                    {
                        for r in &mut rows {
                            for c in &mut r.cells {
                                if c.x == x {
                                    c.inset.right = c.inset.right.max(col_gutter_pt);
                                }
                            }
                        }
                    }
                }
            }
        }

        let eff_table_origin_x = dims.solved_origin_x_pt.unwrap_or(table_origin_x);
        let total_table_w: f64 = dims
            .solved_total_width_pt
            .unwrap_or_else(|| dims.cols.iter().map(|c| c.width_pt()).sum());
        let left_gap = eff_table_origin_x - left_bound;
        let right_gap = right_bound - (eff_table_origin_x + total_table_w);
        let is_centered_narrow = eff_inherited_align == HAlignIr::Left
            && list_level == 0
            && left_indent_pt <= 0.5
            && total_table_w < (right_bound - left_bound) - 24.0
            && left_gap > 12.0
            && right_gap > 12.0
            && (left_gap - right_gap).abs() <= 12.0;
        let is_right_flushed_narrow = eff_inherited_align == HAlignIr::Left
            && list_level == 0
            && left_indent_pt <= 0.5
            && !dims.inferred_center_align
            && !is_centered_narrow
            && total_table_w < (right_bound - left_bound) - 24.0
            && left_gap > 12.0
            && right_gap.abs() <= 4.0;
        let align = if eff_inherited_align == HAlignIr::Left
            && (dims.inferred_center_align || is_centered_narrow)
        {
            HAlignIr::Center
        } else if is_right_flushed_narrow {
            HAlignIr::Right
        } else {
            eff_inherited_align
        };
        let eff_left_indent_pt = if align != HAlignIr::Left {
            0.0
        } else {
            left_indent_pt
        };

        Some(TableIr {
            id: table_id,
            kind,
            cols: dims.cols,
            row_heights_pt: dims.row_heights_pt,
            header_rows,
            footer_rows,
            rows,
            align,
            left_indent_pt: eff_left_indent_pt,
            summary,
        })
    }
}

#[cfg(test)]
mod tests {
    use compiler::{TypstWorld, compile_world};
    use ir::BlockNode;

    use crate::extract_document_ir;

    #[test]
    fn prunes_collapsed_zero_height_empty_row_and_transfers_hline() {
        let src = r#"
#set page(width: 400pt, height: 400pt)
#let tbl_start = state("tbl_start", 1)
#context tbl_start.update(here().page())
#table(
  columns: 2,
  stroke: none,
  table.header(
    table.cell(colspan: 2, inset: 0pt, context if here().page() > tbl_start.get() { [续表] }),
    table.hline(y: 1, stroke: 1.5pt),
    [Col A], [Col B],
  ),
  [Val 1], [Val 2],
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected table");
        assert_eq!(tbl.rows.len(), 2, "collapsed empty row 0 must be pruned");
        assert_eq!(tbl.header_rows, 1);
        assert_eq!(tbl.rows[0].cells[0].y, 0);
        assert_eq!(tbl.rows[1].cells[0].y, 1);
        let top_border = tbl.rows[0].cells[0]
            .borders
            .top
            .as_ref()
            .expect("transferred 1.5pt top border");
        assert!(
            (top_border.thickness_pt - 1.5).abs() < 0.05,
            "expected 1.5pt top border, got {}",
            top_border.thickness_pt
        );
    }

    #[test]
    fn cross_page_figure_table_merges_trailing_rows_into_single_table() {
        let src = r#"
#set page(width: 300pt, height: 140pt, margin: 20pt)
#show figure: set block(breakable: true)
Spacer line 1

Spacer line 2

#figure(
  table(
    columns: 1,
    stroke: (top: 0.75pt, bottom: 0.75pt, x: none, y: none),
    [Input: A],
    [Output: x],
    [Step 1 \ Step 2 \ Step 3 \ Step 4],
  ),
  caption: [Algo],
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let fig_body = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Figure { body, .. } => Some(body),
                _ => None,
            })
            .expect("expected Figure block");
        assert_eq!(
            fig_body.len(),
            1,
            "split figure table must stay a single Table without stray rules or paragraphs: {:?}",
            fig_body
        );
        let BlockNode::Table(tbl) = &fig_body[0] else {
            panic!("expected Table inside Figure body, got {:?}", fig_body[0]);
        };
        assert_eq!(tbl.rows.len(), 3, "expected all 3 rows merged into one table");
    }

    #[test]
    fn nested_tables_inside_two_column_grid_stay_within_cell_width() {
        let src = r#"
#set page(width: 595.28pt, height: 841.89pt, margin: 70.87pt)
#set text(size: 12pt)
#grid(
  columns: (1fr, 1fr),
  gutter: 1.5em,
  figure(
    table(
      columns: (1fr, 1fr),
      stroke: (top: 0.75pt, bottom: 0.75pt, x: none, y: none),
      [Param], [Value],
      [LR], [0.01],
    ),
    caption: [Hyperparams],
  ),
  table(
    columns: (1fr,),
    stroke: (top: 0.75pt, bottom: 0.75pt, x: none, y: none),
    [Input: Array A],
    [Output: Result],
  ),
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let outer = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected outer grid table");
        assert_eq!(outer.cols.len(), 2);
        let col0_inner_w =
            outer.cols[0].width_pt() - outer.rows[0].cells[0].inset.left - outer.rows[0].cells[0].inset.right;
        let col1_inner_w =
            outer.cols[1].width_pt() - outer.rows[0].cells[1].inset.left - outer.rows[0].cells[1].inset.right;

        let nested0 = outer.rows[0].cells[0]
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Figure { body, .. } => body.iter().find_map(|fb| match fb {
                    BlockNode::Table(t) => Some(t),
                    _ => None,
                }),
                _ => None,
            })
            .expect("expected nested table inside Figure in cell 0");
        let nested1 = outer.rows[0].cells[1]
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected nested table in cell 1");

        let w0 = nested0.total_width_pt();
        let w1 = nested1.total_width_pt();
        assert!(
            w0 <= col0_inner_w + 1.0 && (180.0..=230.0).contains(&w0),
            "nested 2-col table width {w0} must fit inside col 0 inner width {col0_inner_w}"
        );
        assert!(
            w1 <= col1_inner_w + 1.0 && (180.0..=230.0).contains(&w1),
            "nested 1-col table width {w1} must fit inside col 1 inner width {col1_inner_w}"
        );
        assert!(
            (outer.rows[0].cells[0].inset.right - 18.0).abs() < 0.2,
            "1.5em gutter at 12pt should be 18.0pt, got {}",
            outer.rows[0].cells[0].inset.right
        );
    }

    #[test]
    fn semantic_table_cells_inherit_stylechain_alignment_and_cell_em_row_height() {
        let src = r#"
#set page(width: 400pt, height: 400pt)
#set text(size: 12pt)
#align(center)[
  #show table: set text(size: 10.5pt)
  #table(
    columns: 2,
    rows: (auto, 1.8em),
    align: horizon,
    [H1], [H2],
    [A], [B],
  )
]
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected table");
        assert_eq!(tbl.rows.len(), 2);
        assert_eq!(tbl.rows[1].cells[0].halign, ir::HAlignIr::Center);
        assert_eq!(tbl.rows[1].cells[0].valign, ir::VAlignIr::Center);
        let row1_h = tbl.rows[1].height_pt.expect("row 1 should keep explicit height");
        assert!(
            (row1_h - 18.9).abs() < 0.3,
            "1.8em at 10.5pt table font must resolve to ~18.9pt, got {row1_h}"
        );
    }

    #[test]
    fn table_cell_styles_do_not_leak_or_lag_across_cells() {
        let src = r#"
#set page(width: 400pt, height: 400pt)
#align(center)[
  #table(
    columns: 2,
    align: horizon,
    table.header(
      table.cell(colspan: 2, align: right, inset: 0pt, []),
      [H0], [H1],
    ),
    [A0], [A1],
  )
]

#table(
  columns: 3,
  align: (left, center, right),
  [L], [C], [R],
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tables: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(tables.len(), 2);

        let t0 = tables[0];
        assert_eq!(t0.rows.len(), 2, "collapsed empty row 0 should be pruned");
        assert_eq!(
            t0.rows[0].cells[0].halign,
            ir::HAlignIr::Center,
            "col 0 in header must inherit Center, not leaked Right from collapsed colspan cell"
        );
        assert_eq!(t0.rows[1].cells[0].halign, ir::HAlignIr::Center);
        assert_eq!(t0.rows[1].cells[0].valign, ir::VAlignIr::Center);

        let t1 = tables[1];
        assert_eq!(t1.rows[0].cells[0].halign, ir::HAlignIr::Left);
        assert_eq!(t1.rows[0].cells[1].halign, ir::HAlignIr::Center);
        assert_eq!(t1.rows[0].cells[2].halign, ir::HAlignIr::Right);
    }

    #[test]
    fn centered_table_preserves_cell_center_alignment_in_wide_columns() {
        let src = r#"
#set page(paper: "a4", margin: 72pt)
#table(
  columns: 3,
  align: center,
  [Short], [Application Programming Interface Overview], [Desc],
  [GFL], [GUST Font License], [Desc Two],
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected Table");
        for (r_idx, row) in tbl.rows.iter().enumerate() {
            for (c_idx, cell) in row.cells.iter().enumerate() {
                assert_eq!(
                    cell.halign,
                    ir::HAlignIr::Center,
                    "row {r_idx} col {c_idx} cell halign must be Center"
                );
                for b in &cell.blocks {
                    if let BlockNode::Paragraph { style, .. } = b {
                        assert_eq!(
                            style.align,
                            ir::HAlignIr::Center,
                            "row {r_idx} col {c_idx} paragraph align must stay Center"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn exact_grid_telemetry_captures_mixed_tracks_and_em_row_heights() {
        let src = r#"
#set page(paper: "a4", margin: 72pt)
#set text(size: 10pt)
#align(center, table(
  columns: (auto, 30%, 1fr, 2fr),
  rows: (1.8em, auto),
  [ID], [Title], [Metric], [Description],
  [1], [Alpha], [0.95], [Balanced row],
))
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected Table");
        // Page content width = 595.2756 - 144 = 451.2756pt; fr columns fill remaining width.
        let total_w = tbl.total_width_pt();
        assert!(
            (total_w - 451.28).abs() < 1.5,
            "expected full content width ~451.3pt, got {total_w}"
        );
        assert!(
            (tbl.cols[1].width_pt() - 451.2756 * 0.30).abs() < 1.0,
            "30% column should equal ~135.4pt, got {}",
            tbl.cols[1].width_pt()
        );
        assert!(
            (tbl.cols[3].width_pt() / tbl.cols[2].width_pt() - 2.0).abs() < 0.05,
            "2fr vs 1fr ratio should be 2.0, got cols {:?}",
            tbl.cols
        );
        let row0_h = tbl.rows[0].height_pt.expect("1.8em row height");
        assert!(
            (row0_h - 18.0).abs() < 0.5,
            "expected 1.8em * 10pt = 18.0pt row height, got {row0_h}"
        );
    }

    #[test]
    fn exact_grid_telemetry_handles_colspan_only_columns_and_gutters() {
        let src = r#"
#set page(paper: "a4", margin: 72pt)
#table(
  columns: (60pt, 80pt, 100pt),
  column-gutter: 12pt,
  table.cell(colspan: 2)[Span AB], table.cell(rowspan: 2)[Tall C],
  [Only A], [Only B],
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected Table");
        assert_eq!(tbl.cols.len(), 3);
        let total_w = tbl.total_width_pt();
        // 60 + 12 + 80 + 12 + 100 = 264pt exact.
        assert!(
            (total_w - 264.0).abs() < 1.0,
            "expected total table width with gutters = 264pt, got {total_w}"
        );
    }

    #[test]
    fn exact_grid_telemetry_handles_cross_page_split_table() {
        let src = r#"
#set page(width: 280pt, height: 110pt, margin: 16pt)
#set text(size: 10pt)
#table(
  columns: (auto, 1fr),
  rows: (1.5em, 2.0em, 2.5em, 1.5em),
  [R0], [Row Zero],
  [R1], [Row One],
  [R2], [Row Two],
  [R3], [Row Three],
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected split Table");
        assert_eq!(tbl.rows.len(), 4);
        assert!((tbl.rows[0].height_pt.unwrap() - 15.0).abs() < 0.5);
        assert!((tbl.rows[2].height_pt.unwrap() - 25.0).abs() < 0.5);
        assert!((tbl.rows[3].height_pt.unwrap() - 15.0).abs() < 0.5);
    }

    #[test]
    fn distributed_label_box_collapses_tabs_and_fullwidth_bottom_box_promotes_to_cell_border() {
        let src = r#"
#set page(paper: "a4", margin: 60pt)
#set text(size: 15pt)
#let label(s) = {
  box(width: 6.1em)[#s.clusters().join(h(1fr))]
  [：]
}
#let val(v) = box(width: 100%, stroke: (bottom: 0.9pt + black), inset: (bottom: 3pt))[#v]
#grid(
  columns: (auto, 180pt),
  column-gutter: 10pt,
  row-gutter: 22pt,
  align: (left + bottom, center + bottom),
  label("专业班级"), val("计算机2301"),
  label("学号"), val("231040100116"),
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected LayoutGrid Table");
        assert_eq!(tbl.rows.len(), 2);

        // Label cell (`专业班级：`): zero `Tab`s, merged 4-char run with positive tracking + colon.
        let BlockNode::Paragraph { content, .. } = &tbl.rows[0].cells[0].blocks[0] else {
            panic!("expected paragraph in label cell 0");
        };
        assert!(
            !content.iter().any(|inl| matches!(inl, ir::InlineNode::Tab)),
            "distributed box should not emit InlineNode::Tab: {content:?}"
        );
        let ir::InlineNode::Text(first_run) = &content[0] else {
            panic!("expected merged Text run in label cell: {content:?}");
        };
        assert_eq!(first_run.text, "专业班级");
        assert!(
            first_run.tracking_pt.is_some_and(|t| t > 8.0),
            "expected positive tracking_pt ~ 10.5pt, got {:?}",
            first_run.tracking_pt
        );

        // Value cell (`计算机2301`): promoted to bottom border, zero NBSPs or underline runs.
        let val_cell0 = &tbl.rows[0].cells[1];
        assert!(val_cell0.borders.bottom.is_some(), "expected cell bottom border");
        assert!((val_cell0.inset.bottom - 3.0).abs() < 0.2);
        let BlockNode::Paragraph { content: v_content, .. } = &val_cell0.blocks[0] else {
            panic!("expected paragraph in value cell");
        };
        assert!(
            !v_content.iter().any(|inl| matches!(inl, ir::InlineNode::Text(r) if r.underline.is_some() || r.text.contains('\u{00A0}'))),
            "promoted bottom-border cell must not use NBSP underline runs: {v_content:?}"
        );

        // Row gutter (`22pt`) should move onto row 1 `inset.top` because row 0 has bottom borders.
        assert!(
            tbl.rows[1].cells[1].inset.top >= 21.5,
            "expected row 1 inset.top >= 22pt, got {}",
            tbl.rows[1].cells[1].inset.top
        );
    }
}
