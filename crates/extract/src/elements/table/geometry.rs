//! Exact Typst-telemetry-driven column width, row height, and unified table alignment solver
//! for `TableElem` and `GridElem`, with clean pre-layout fallback for synthetic grids
//! (e.g. `BibliographyElem`).

use std::collections::HashMap;

use typst::introspection::Location;
use typst::layout::Sizing;

use super::CellNodeMap;
use super::grid_view::GridView;
use super::props::{ExtractedCellProps, cell_colspan, cell_rowspan, nodes_contain_list};
use crate::ExtractorContext;
use ir::{HAlignIr, TableColTrackIr};

pub(super) struct ResolvedTableDimensions {
    pub(super) cols: Vec<TableColTrackIr>,
    pub(super) row_heights_pt: Vec<f64>,
    pub(super) row_has_explicit_height: Vec<bool>,
    pub(super) measured_row_heights_pt: Vec<f64>,
    pub(super) solved_origin_x_pt: Option<f64>,
    pub(super) solved_total_width_pt: Option<f64>,
    pub(super) col0_min_x_pt: Option<f64>,
    pub(super) cell_props: HashMap<(usize, usize), ExtractedCellProps>,
}

pub(super) struct TableAlignmentInput {
    pub(super) is_semantic_table: bool,
    pub(super) total_fr_tracks: usize,
    pub(super) eff_inherited_align: HAlignIr,
    pub(super) list_level: usize,
    pub(super) left_indent_pt: f64,
    pub(super) left_bound: f64,
    pub(super) right_bound: f64,
    pub(super) avail_w_pt: f64,
    pub(super) active_group_bounds_pt: Option<(f64, f64)>,
    pub(super) content_left_pt: f64,
    pub(super) content_right_pt: f64,
    pub(super) table_origin_x: f64,
    pub(super) solved_origin_x_pt: Option<f64>,
    pub(super) col0_min_x_pt: Option<f64>,
    pub(super) total_table_w: f64,
}

/// Unified table horizontal alignment & indent resolver, combining explicit/inherited
/// alignment with narrow centered/right-flushed geometry inference.
pub(super) fn resolve_table_alignment(input: &TableAlignmentInput) -> (HAlignIr, f64) {
    if input.eff_inherited_align != HAlignIr::Left {
        return (input.eff_inherited_align, 0.0);
    }

    let eff_origin_x = input.solved_origin_x_pt.unwrap_or(input.table_origin_x);
    let left_gap = eff_origin_x - input.left_bound;
    let right_gap = input.right_bound - (eff_origin_x + input.total_table_w);
    let span_w = input.right_bound - input.left_bound;

    // 1. Standard narrow centered check (for tables & grids without explicit left indent).
    let is_centered_narrow = input.list_level == 0
        && input.left_indent_pt <= 0.5
        && input.total_table_w < span_w - 24.0
        && left_gap > 12.0
        && right_gap > 12.0
        && (left_gap - right_gap).abs() <= 12.0;

    // 2. Non-semantic layout grids without `fr` tracks can be centered even when their left gap
    //    fell inside `detect_untagged_pad_offset_pt`'s `2..=48pt` window or came from `col0_min_x`.
    let is_centered_layout_grid = !input.is_semantic_table
        && input.total_fr_tracks == 0
        && input.col0_min_x_pt.is_some_and(|x0| {
            let x_left = input.solved_origin_x_pt.unwrap_or(x0);
            if let Some((gl, gr)) = input.active_group_bounds_pt {
                let lg = x_left - gl;
                let rg = gr - (x_left + input.total_table_w);
                lg > 20.0
                    && rg > 20.0
                    && input.total_table_w < (gr - gl) - 40.0
                    && (lg - rg).abs() <= 18.0
            } else if x_left >= input.content_left_pt - 4.0 {
                let rg = input.content_right_pt - (x_left + input.total_table_w);
                let lg_page = x_left - input.content_left_pt;
                let lg_avail = x_left - (input.content_right_pt - input.avail_w_pt);
                rg > 20.0
                    && input.total_table_w < input.avail_w_pt - 40.0
                    && ((lg_page > 20.0 && (lg_page - rg).abs() <= 18.0)
                        || (lg_avail > 20.0 && (lg_avail - rg).abs() <= 18.0))
            } else {
                x_left > 20.0
                    && input.total_table_w < input.avail_w_pt - 40.0
                    && ((input.avail_w_pt - (x_left + input.total_table_w)) - x_left).abs() <= 18.0
            }
        });

    if is_centered_narrow || is_centered_layout_grid {
        return (HAlignIr::Center, 0.0);
    }

    let is_right_flushed_narrow = input.list_level == 0
        && input.left_indent_pt <= 0.5
        && input.total_table_w < span_w - 24.0
        && left_gap > 12.0
        && right_gap.abs() <= 4.0;
    if is_right_flushed_narrow {
        return (HAlignIr::Right, 0.0);
    }

    (HAlignIr::Left, input.left_indent_pt)
}

impl<'a> ExtractorContext<'a> {
    pub(super) fn resolve_table_dimensions(
        &self,
        grid_view: &GridView<'_>,
        cell_nodes_map: &CellNodeMap,
        table_loc: Option<Location>,
        is_semantic_table: bool,
        avail_w_pt: f64,
        base_font_pt: f64,
    ) -> ResolvedTableDimensions {
        let num_cols = grid_view.num_cols;
        let num_rows = grid_view.num_rows;
        let mut col_widths_pt = vec![0.0_f64; num_cols];
        let mut natural_col_w = vec![0.0_f64; num_cols];
        let mut content_col_w = vec![0.0_f64; num_cols];
        let mut list_col_floor_w = vec![0.0_f64; num_cols];
        let mut col_min_x = vec![f64::INFINITY; num_cols];
        let mut row_heights_pt = vec![0.0_f64; num_rows];
        let mut row_has_explicit_height = vec![false; num_rows];
        let mut measured_row_csize_y = vec![0.0_f64; num_rows];
        let mut row_font_pt: Vec<Option<f64>> = vec![None; num_rows];
        let mut any_non_left_col = false;
        let mut cell_props = HashMap::with_capacity(cell_nodes_map.len());

        let has_fr_col = grid_view
            .grid
            .cols
            .iter()
            .any(|c| matches!(c, Sizing::Fr(_)));

        // Single pass over laid-out cells: cache `ExtractedCellProps` (reused by `cells.rs`)
        // and collect natural widths, list floors, row fonts, and fallback cell measurements.
        for (&(cx, cy), entry) in cell_nodes_map {
            let colspan = cell_colspan(&entry.elem);
            let rowspan = cell_rowspan(&entry.elem);
            let (bbox_x, _, bbox_w, bbox_h) = Self::estimate_nodes_bbox(&entry.children);
            let props =
                self.extract_cell_props(&entry.elem, entry.loc, table_loc, is_semantic_table);
            cell_props.insert((cx, cy), props);

            if cy < num_rows && row_font_pt[cy].is_none() {
                let chain = if self.compiled.semantics.get(entry.loc).is_some() {
                    self.scoped_style_chain(Some(entry.loc))
                } else {
                    self.scoped_style_chain(table_loc)
                };
                let sz = Self::resolve_length_pt(
                    chain.get(typst::text::TextElem::size).0,
                    base_font_pt,
                );
                row_font_pt[cy] = Some(sz);
            }
            if matches!(props.halign, HAlignIr::Center | HAlignIr::Right) {
                any_non_left_col = true;
            }
            let has_list = nodes_contain_list(&entry.children);
            let pad_w = if is_semantic_table {
                let list_pad = if has_list { 15.0 } else { 0.0 };
                let extra = if has_fr_col {
                    5.0 + list_pad
                } else if list_pad > 0.0 {
                    list_pad + 3.5
                } else if bbox_w > 11.0 {
                    1.0
                } else {
                    0.5
                };
                props.inset.left + props.inset.right + extra
            } else if num_cols == 1 {
                28.0
            } else {
                6.0
            };
            let content_w = bbox_w + pad_w;
            let csize = entry.size;
            let w_pt = if is_semantic_table && !has_list && csize.x.to_pt() > bbox_w + 0.5 {
                csize.x.to_pt()
            } else {
                csize.x.to_pt().max(content_w)
            };
            let h_pt = csize.y.to_pt().max(bbox_h + 8.0);
            if colspan == 1 && cx < num_cols {
                natural_col_w[cx] = natural_col_w[cx].max(w_pt);
                content_col_w[cx] = content_col_w[cx].max(content_w);
                if has_list {
                    list_col_floor_w[cx] = list_col_floor_w[cx].max(content_w);
                }
                if bbox_w > 0.5 && bbox_x.is_finite() {
                    col_min_x[cx] = col_min_x[cx].min(bbox_x);
                }
            }
            if rowspan == 1 && cy < num_rows && !row_has_explicit_height[cy] {
                row_heights_pt[cy] = row_heights_pt[cy].max(h_pt);
                measured_row_csize_y[cy] = measured_row_csize_y[cy].max(csize.y.to_pt());
            }
        }

        let telemetry = self.compiled.semantics.grid_geometry(table_loc);
        let telemetry_cols = telemetry.and_then(|geom| {
            geom.solved_col_widths_pt(num_cols, grid_view.grid, avail_w_pt, base_font_pt)
        });
        let telemetry_rows = telemetry.map(|geom| geom.solved_row_heights_pt_for_grid(grid_view.grid));
        let solved_origin_x_pt = telemetry.and_then(|geom| {
            let slice = geom.first_slice()?;
            let mut ox = slice.origin_x_pt;
            if self.layout.mirror_margins && slice.page_idx % 2 == 1 {
                let right_margin_pt =
                    (self.layout.page_width_pt - self.layout.content_right_pt).max(0.0);
                ox += self.layout.content_left_pt - right_margin_pt;
            }
            Some(ox)
        });
        let solved_total_width_pt = telemetry.and_then(|geom| geom.table_width_pt());

        if let Some(solved) = telemetry_cols {
            for x in 0..num_cols {
                let mut w = solved[x];
                if grid_view.has_gutter()
                    && grid_view.signed_col_gutter_after(x) < -0.5
                    && content_col_w[x] > 1.0
                {
                    w = w.max(content_col_w[x].min(avail_w_pt).max(24.0));
                }
                if list_col_floor_w[x] > 1.0 {
                    w = w.max(list_col_floor_w[x]);
                }
                if w <= 1.0 {
                    w = natural_col_w[x].max(if num_cols >= 8 { 14.0 } else { 20.0 });
                }
                col_widths_pt[x] = w;
            }
        } else {
            self.solve_fallback_column_widths(
                grid_view,
                is_semantic_table,
                any_non_left_col,
                avail_w_pt,
                base_font_pt,
                &natural_col_w,
                &content_col_w,
                &col_min_x,
                &mut col_widths_pt,
            );
        }

        let mut measured_row_heights_pt = vec![0.0_f64; num_rows];
        for y in 0..num_rows {
            let mut h = telemetry_rows
                .as_ref()
                .and_then(|m| m.get(&y).copied())
                .unwrap_or(measured_row_csize_y[y]);
            let rg_pt = grid_view.row_gutter_after(y);
            if rg_pt > 0.0 && h > rg_pt + 0.5 {
                h -= rg_pt;
            }
            measured_row_heights_pt[y] = h;
        }

        for y in 0..num_rows {
            if let Some(Sizing::Rel(rel)) = grid_view.row_track(y) {
                let em_font_pt = row_font_pt[y].unwrap_or(base_font_pt);
                let abs_pt = if rel.abs.em.get().abs() > 1e-6 && measured_row_heights_pt[y] > 1.0 {
                    measured_row_heights_pt[y]
                } else {
                    Self::resolve_length_pt(rel.abs, em_font_pt)
                };
                if abs_pt > 1.0 && rel.rel.is_zero() {
                    row_heights_pt[y] = abs_pt;
                    row_has_explicit_height[y] = true;
                }
            }
        }

        let cols: Vec<TableColTrackIr> = (0..num_cols)
            .map(|x| {
                let width_pt = col_widths_pt[x];
                match grid_view.col_track(x) {
                    Some(Sizing::Rel(_)) => TableColTrackIr::Fixed { width_pt },
                    Some(Sizing::Fr(fr)) => TableColTrackIr::Fraction {
                        fr: fr.get().max(0.0),
                        width_pt,
                    },
                    Some(Sizing::Auto) | None => TableColTrackIr::Auto { width_pt },
                }
            })
            .collect();

        let col0_min_x_pt = col_min_x.first().copied().filter(|x| x.is_finite());

        ResolvedTableDimensions {
            cols,
            row_heights_pt,
            row_has_explicit_height,
            measured_row_heights_pt,
            solved_origin_x_pt,
            solved_total_width_pt,
            col0_min_x_pt,
            cell_props,
        }
    }

    /// Fallback column width solver for synthetic `GridElem`s that bypass `GRID_RULE`
    /// (e.g. `BibliographyElem`).
    #[allow(clippy::too_many_arguments)]
    fn solve_fallback_column_widths(
        &self,
        grid_view: &GridView<'_>,
        is_semantic_table: bool,
        any_non_left_col: bool,
        avail_w_pt: f64,
        base_font_pt: f64,
        natural_col_w: &[f64],
        content_col_w: &[f64],
        col_min_x: &[f64],
        col_widths_pt: &mut [f64],
    ) {
        let num_cols = grid_view.num_cols;
        let num_gutters = num_cols.saturating_sub(1);
        let mut col_fr = vec![0.0_f64; num_cols];
        let mut gutter_abs_pt = grid_view.col_gutters_abs_pt.clone();
        let gutter_fr = &grid_view.col_gutters_fr;

        for x in 0..num_cols {
            match grid_view.col_track(x) {
                Some(Sizing::Rel(rel)) => {
                    let abs_pt = Self::resolve_length_pt(rel.abs, base_font_pt);
                    let w = abs_pt + rel.rel.get() * avail_w_pt;
                    if w > 1.0 {
                        col_widths_pt[x] = w;
                    }
                }
                Some(Sizing::Fr(fr)) => {
                    col_fr[x] = fr.get().max(0.0);
                }
                Some(Sizing::Auto) | None => {
                    let min_auto_w = if num_cols >= 8 { 14.0 } else { 20.0 };
                    col_widths_pt[x] = natural_col_w[x].max(min_auto_w);
                }
            }
        }

        let total_fr: f64 = col_fr.iter().sum::<f64>() + gutter_fr.iter().sum::<f64>();
        if total_fr > 0.0 {
            if !is_semantic_table
                && gutter_fr.iter().any(|&gf| gf > 0.0)
                && col_fr[num_cols - 1] == 0.0
            {
                col_widths_pt[num_cols - 1] += 4.0;
            }
            let used_w: f64 = col_widths_pt.iter().sum::<f64>() + gutter_abs_pt.iter().sum::<f64>();
            let rem_w = (avail_w_pt - used_w).max(0.0);
            for x in 0..num_cols {
                if col_fr[x] > 0.0 {
                    col_widths_pt[x] = ((col_fr[x] / total_fr) * rem_w).max(24.0);
                }
            }
            for x in 0..num_gutters {
                if gutter_fr[x] > 0.0 {
                    gutter_abs_pt[x] += (gutter_fr[x] / total_fr) * rem_w;
                }
            }
        }

        for x in 0..num_gutters {
            if gutter_abs_pt[x] > 0.0 {
                col_widths_pt[x] += gutter_abs_pt[x];
            } else if gutter_abs_pt[x] < 0.0 {
                let min_w = content_col_w[x].min(col_widths_pt[x]).max(24.0);
                col_widths_pt[x] = (col_widths_pt[x] + gutter_abs_pt[x]).max(min_w);
            }
        }

        let has_auto_col = (0..num_cols)
            .any(|x| matches!(grid_view.col_track(x), Some(Sizing::Auto) | None));
        if !is_semantic_table
            && !any_non_left_col
            && num_cols > 1
            && (total_fr > 0.0 || has_auto_col)
            && col_min_x.iter().all(|x| x.is_finite())
            && col_min_x.windows(2).all(|w| w[1] > w[0] + 12.0)
        {
            for x in 0..(num_cols - 1) {
                col_widths_pt[x] = col_min_x[x + 1] - col_min_x[x];
            }
            if total_fr > 0.0 {
                let mut inside_inset_container = false;
                let right_bound = if let Some((gl, gr)) = self.scope.active_group_bounds_pt {
                    if col_min_x[0] < 4.0 && avail_w_pt < gr - 2.0 {
                        inside_inset_container = true;
                        avail_w_pt
                    } else if self.scope.container_inset_pt > 0.1
                        && (gl + 2.0..=gl + 30.0).contains(&col_min_x[0])
                    {
                        inside_inset_container = true;
                        gr - (col_min_x[0] - gl)
                    } else {
                        gr
                    }
                } else if col_min_x[0] < self.layout.content_left_pt - 1.5 {
                    col_min_x[0].max(0.0) + avail_w_pt
                } else {
                    self.resolve_horizontal_bounds_pt(col_min_x[0], 0.0).1
                };
                let extra_pad = if col_fr[num_cols - 1] == 0.0 { 4.0 } else { 0.0 };
                col_widths_pt[num_cols - 1] =
                    (right_bound - col_min_x[num_cols - 1] + extra_pad).max(24.0);
                if inside_inset_container
                    && extra_pad > 0.0
                    && let Some(fr_idx) = (0..num_cols - 1)
                        .rev()
                        .find(|&i| col_fr[i] > 0.0 && col_widths_pt[i] > extra_pad + 36.0)
                {
                    col_widths_pt[fr_idx] -= extra_pad;
                }
            }
        }

        for (x, w) in col_widths_pt.iter_mut().enumerate() {
            if *w <= 1.0 {
                *w = natural_col_w[x].max(60.0);
            }
        }
    }
}
