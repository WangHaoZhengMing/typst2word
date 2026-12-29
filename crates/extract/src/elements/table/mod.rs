//! `table` / `grid` -> `BlockNode::Table` (column/row sizing, spans, borders, fills, insets).

mod cells;
mod fragments;
mod geometry;
mod grid_view;
mod postprocess;
mod props;

use std::collections::HashMap;

use typst::foundations::{Content, Smart};
use typst::introspection::Location;
use typst::layout::grid::resolve::CellGrid;
use typst::layout::{AlignElem, Point, Size, Sizing};
use typst::syntax::Span;

pub(crate) use fragments::coalesce_split_table_fragments;
pub(crate) use props::collect_table_cell_nodes;

use self::cells::RowExtractContext;
use self::geometry::{TableAlignmentInput, resolve_table_alignment};
use self::grid_view::GridView;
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
        if grid.non_gutter_column_count() == 0 || grid.non_gutter_row_count() == 0 {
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

        self.with_parent_node(table_id, |ctx| {
            // 1. Collect laid-out non-repeated cell nodes keyed by `(x, y)` (non-gutter indices).
            let mut cell_nodes_map: CellNodeMap = HashMap::new();
            collect_table_cell_nodes(children, &mut cell_nodes_map);

            let (bbox_x, _, bbox_w, _) = Self::estimate_nodes_bbox(children);
            let table_origin_x = match children {
                [TreeNode::Group { pos: gpos, .. }] => gpos.x.to_pt(),
                _ => pos.x.to_pt(),
            };
            let ref_x = if bbox_w > 0.5 && bbox_x.is_finite() {
                bbox_x.min(table_origin_x)
            } else {
                table_origin_x
            };
            let (left_bound, right_bound) = ctx.resolve_horizontal_bounds_pt(ref_x, bbox_w);

            // Block-level `#align(center/right)[#table(...)]` / `#set align(center)` realizes on
            // the element's `StyleChain` (without an enclosing `AlignElem` tag), so honor
            // `AlignElem::alignment` when the caller only inherited `Left`.
            let eff_inherited_align = if inherited_align == HAlignIr::Left {
                let chain = ctx.scoped_style_chain(loc_opt);
                let (style_align, _) =
                    Self::alignment_to_ir(Smart::Custom(chain.get(AlignElem::alignment)));
                if matches!(style_align, HAlignIr::Center | HAlignIr::Right) {
                    style_align
                } else {
                    inherited_align
                }
            } else {
                inherited_align
            };

            let untagged_pad_offset_pt = if eff_inherited_align == HAlignIr::Left
                && ctx.scope.container_inset_pt <= 0.1
                && list_level == 0
                && !in_quote
            {
                Self::detect_untagged_pad_offset_pt(table_origin_x, left_bound)
            } else {
                0.0
            };

            let left_indent_pt = if list_level > 0 && eff_inherited_align == HAlignIr::Left {
                15.0 * list_level as f64
            } else {
                untagged_pad_offset_pt
            };
            let avail_w_pt = ctx.compute_table_available_width_pt(
                children,
                left_indent_pt,
                table_origin_x,
                bbox_x,
                bbox_w,
            );
            let avail_h_pt = ctx.current_page_content_height_pt();
            let base_font_pt = Self::resolve_length_pt(
                ctx.scoped_style_chain(loc_opt)
                    .get(typst::text::TextElem::size)
                    .0,
                11.0,
            );

            // 2. Build normalized `GridView` and resolve column widths + row heights.
            let grid_view = GridView::new(grid, avail_w_pt, avail_h_pt, base_font_pt)?;
            let mut dims = ctx.resolve_table_dimensions(
                &grid_view,
                &cell_nodes_map,
                loc_opt,
                is_semantic_table,
                avail_w_pt,
                base_font_pt,
            );

            let kept_rows = grid_view.compute_kept_rows(&cell_nodes_map);
            if kept_rows.is_empty() {
                return None;
            }

            let table_left_x = if table_origin_x.is_finite() && table_origin_x > 0.5 {
                table_origin_x
            } else if bbox_w > 0.5 && bbox_x.is_finite() {
                bbox_x
            } else {
                ctx.scope
                    .active_group_bounds_pt
                    .map(|(l, _)| l)
                    .unwrap_or(ctx.layout.content_left_pt)
            };

            // 3. Extract rows and cells.
            let footer_range = grid_view.footer_row_range();
            let kept_len = kept_rows.len();
            let mut rows = Vec::with_capacity(kept_len);
            let mut row_heights_pt = Vec::with_capacity(kept_len);
            let row_ctx = RowExtractContext {
                grid_view: &grid_view,
                cell_nodes_map: &cell_nodes_map,
                cell_props: &dims.cell_props,
                table_loc: loc_opt,
                cols: &dims.cols,
                table_left_x,
                is_semantic_table,
            };
            for (new_y, &y) in kept_rows.iter().enumerate() {
                let header = grid_view.header_at(y);
                let is_header = header == Some(true);
                let is_footer = footer_range.as_ref().is_some_and(|r| r.contains(&y));
                let mut row_cells = ctx.extract_table_row_cells(&row_ctx, y, header.is_some());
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

            // 4. Pure structural post-passes on rows & columns.
            let mut kept_orig_ys = kept_rows;
            postprocess::prune_collapsed_empty_rows(
                &mut rows,
                &mut row_heights_pt,
                &mut kept_orig_ys,
                &dims.row_has_explicit_height,
                &dims.measured_row_heights_pt,
                &cell_nodes_map,
                grid_view.num_cols,
            );
            let header_rows = rows.iter().take_while(|r| r.is_header).count();
            let footer_rows = rows.iter().filter(|r| r.is_footer).count();

            if !is_semantic_table {
                postprocess::shift_bottom_bordered_grid_col_gutters(
                    &grid_view,
                    &mut dims.cols,
                    &mut rows,
                );
            }

            // 5. Unified table alignment & left-indent resolution.
            let total_fr_tracks = (0..grid_view.num_cols)
                .filter(|&x| matches!(grid_view.col_track(x), Some(Sizing::Fr(_))))
                .count();
            let total_table_w = dims
                .solved_total_width_pt
                .unwrap_or_else(|| dims.cols.iter().map(|c| c.width_pt()).sum());
            let (align, eff_left_indent_pt) = resolve_table_alignment(&TableAlignmentInput {
                is_semantic_table,
                total_fr_tracks,
                eff_inherited_align,
                list_level,
                left_indent_pt,
                left_bound,
                right_bound,
                avail_w_pt,
                active_group_bounds_pt: ctx.scope.active_group_bounds_pt,
                content_left_pt: ctx.layout.content_left_pt,
                content_right_pt: ctx.layout.content_right_pt,
                table_origin_x,
                solved_origin_x_pt: dims.solved_origin_x_pt,
                col0_min_x_pt: dims.col0_min_x_pt,
                total_table_w,
            });

            let table = TableIr {
                id: table_id,
                kind,
                cols: dims.cols,
                row_heights_pt,
                header_rows,
                footer_rows,
                rows,
                align,
                left_indent_pt: eff_left_indent_pt,
                summary,
            };
            if is_semantic_table
                && let Some(repetition) =
                    ctx.table_repetition(&table, &grid_view, &kept_orig_ys, &cell_nodes_map)
            {
                ctx.layout
                    .reference_layout
                    .entry(table_id)
                    .or_default()
                    .table_repetition = Some(Box::new(repetition));
            }
            Some(table)
        })
    }

    fn table_repetition(
        &self,
        table: &TableIr,
        grid_view: &GridView<'_>,
        kept_orig_ys: &[usize],
        cell_nodes_map: &CellNodeMap,
    ) -> Option<ir::TableRepetitionIr> {
        let grid = grid_view.grid;
        let (rows, header_rows, footer_rows) = (&table.rows, table.header_rows, table.footer_rows);
        let repeat_footer = footer_rows > 0 && grid.footer.as_ref().is_some_and(|f| f.repeated);
        let mut repetition = ir::TableRepetitionIr {
            repeat_footer,
            ..Default::default()
        };
        // Sequential header groups can become independent native Word tables.
        // Nested levels can also require an earlier, nonadjacent header on
        // continuation pages, so keep the actual boundaries in that case.
        let nested_headers = grid
            .headers
            .windows(2)
            .any(|pair| pair[0].level < pair[1].level && pair[0].repeated);
        if repeat_footer || nested_headers {
            let mut prev = None;
            let mut span_end = 0;
            for (idx, &y) in kept_orig_ys
                .iter()
                .enumerate()
                .take(rows.len() - footer_rows)
            {
                let page = rows[idx]
                    .cells
                    .iter()
                    .filter_map(|c| {
                        let entry = cell_nodes_map.get(&(c.x, y))?;
                        self.compiled.introspector().page(entry.loc)
                    })
                    .min();
                if let Some(page) = page {
                    if prev.is_some_and(|p| p < page) && idx >= span_end && idx >= header_rows {
                        repetition.page_starts.push(idx);
                    }
                    prev = Some(page);
                }
                for c in &rows[idx].cells {
                    span_end = span_end.max(idx + c.rowspan);
                }
            }
        }
        let changing_headers = (grid.headers.len() > 1 && header_rows > 0)
            || rows.iter().skip(header_rows).any(|r| r.is_header);
        if repetition.page_starts.is_empty() && !changing_headers {
            return None;
        }
        for header in &grid.headers {
            let start = kept_orig_ys.partition_point(|y| y * grid_view.factor < header.range.start);
            if kept_orig_ys
                .get(start)
                .is_some_and(|y| y * grid_view.factor < header.range.end)
            {
                repetition.header_levels.push((start, header.level.get()));
            }
        }
        Some(repetition)
    }

    fn compute_table_available_width_pt(
        &self,
        children: &[TreeNode],
        left_indent_pt: f64,
        table_origin_x: f64,
        bbox_x: f64,
        bbox_w: f64,
    ) -> f64 {
        let base_avail_w = self.current_available_width_pt();
        let content_avail_w =
            (base_avail_w - left_indent_pt.max(0.0)).max(base_avail_w.min(36.0));
        let single_outer_group_w = match children {
            [TreeNode::Group { group, .. }] => group.frame.size().x.to_pt(),
            _ => 0.0,
        };
        let laid_out_span_w = if bbox_w > 0.5 && bbox_x.is_finite() {
            (bbox_x + bbox_w - table_origin_x.min(bbox_x)).max(bbox_w)
        } else {
            0.0
        };
        if self.scope.container_inset_pt > 0.1 {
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
        }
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

    #[test]
    fn grid_em_row_gutter_honors_scoped_grid_font_size() {
        let src = r#"
#set page(paper: "a4", margin: 60pt)
#set text(size: 10pt)
#block[
  #set text(size: 20pt)
  #grid(
    columns: 2,
    row-gutter: 1em,
    [R0A], [R0B],
    [R1A], [R1B],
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
            .expect("expected LayoutGrid");
        // `1em` at scoped 20pt must be 20pt, not document-root 10pt.
        assert!(
            (tbl.rows[0].cells[0].inset.bottom - 20.0).abs() < 0.5,
            "expected scoped 1em = 20pt row gutter, got {}",
            tbl.rows[0].cells[0].inset.bottom
        );
    }

    #[test]
    fn colspan_cell_inherits_partial_hline_and_neighbor_stroke() {
        let src = r#"
#set page(paper: "a4", margin: 60pt)
#table(
  columns: 2,
  stroke: none,
  table.hline(y: 0, start: 1, end: 2, stroke: 1.5pt),
  table.cell(colspan: 2)[Merged Header],
  [Left], table.cell(stroke: (top: 2pt))[Right],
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
        let merged = &tbl.rows[0].cells[0];
        assert_eq!(merged.colspan, 2);
        let top = merged
            .borders
            .top
            .as_ref()
            .expect("colspan cell must pick up partial hline(start: 1, end: 2)");
        assert!((top.thickness_pt - 1.5).abs() < 0.05);
        let bot = merged
            .borders
            .bottom
            .as_ref()
            .expect("colspan cell must pick up col 1 neighbor top stroke override");
        assert!((bot.thickness_pt - 2.0).abs() < 0.05);
    }

    #[test]
    fn rowspan_covered_row_does_not_inflate_preceding_row_height() {
        let src = r#"
#set page(paper: "a4", margin: 60pt)
#set text(size: 10pt)
#table(
  columns: 2,
  rows: (1.5em, 2.0em, 1.5em),
  table.cell(rowspan: 2)[Span A], table.cell(rowspan: 2)[Span B],
  [Row 2A], [Row 2B],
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
        assert_eq!(tbl.rows.len(), 3);
        // Row 0 is explicitly 1.5em = 15pt, NOT 15 + 20 = 35pt.
        let r0_h = tbl.rows[0].height_pt.expect("row 0 explicit height");
        assert!(
            (r0_h - 15.0).abs() < 0.5,
            "row 0 height must stay ~15pt and not absorb rowspan-merged row 1, got {r0_h}"
        );
    }

    #[test]
    fn colspan_only_columns_with_gutter_preserve_exact_column_widths() {
        let src = r#"
#set page(paper: "a4", margin: 60pt)
#table(
  columns: (60pt, 80pt, 100pt),
  column-gutter: 12pt,
  table.cell(colspan: 2)[Span AB Only], [C0],
  table.cell(colspan: 2)[Span AB Row 2], [C1],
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
        // Col 0 = 60 + 12 = 72pt, Col 1 = 80 + 12 = 92pt, Col 2 = 100pt, total = 264pt.
        assert!(
            (tbl.cols[0].width_pt() - 72.0).abs() < 1.0,
            "col 0 (60pt + 12pt gutter) expected ~72pt, got {}",
            tbl.cols[0].width_pt()
        );
        assert!(
            (tbl.cols[1].width_pt() - 92.0).abs() < 1.0,
            "col 1 (80pt + 12pt gutter) expected ~92pt, got {}",
            tbl.cols[1].width_pt()
        );
        assert!(
            (tbl.cols[2].width_pt() - 100.0).abs() < 1.0,
            "col 2 expected ~100pt, got {}",
            tbl.cols[2].width_pt()
        );
    }
}
