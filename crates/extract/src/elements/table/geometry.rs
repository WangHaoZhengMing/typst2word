//! Exact Typst-telemetry-driven column width, row height, and alignment solver for
//! `TableElem` and `GridElem`, with clean pre-layout fallback for synthetic grids
//! (e.g. `BibliographyElem`).

use typst::introspection::Location;
use typst::layout::Sizing;
use typst::layout::grid::resolve::CellGrid;

use super::CellNodeMap;
use crate::ExtractorContext;
use ir::TableColTrackIr;

pub(super) struct ResolvedTableDimensions {
    pub(super) cols: Vec<TableColTrackIr>,
    pub(super) row_heights_pt: Vec<f64>,
    pub(super) row_has_explicit_height: Vec<bool>,
    pub(super) measured_row_heights_pt: Vec<f64>,
    pub(super) solved_origin_x_pt: Option<f64>,
    pub(super) solved_total_width_pt: Option<f64>,
    pub(super) inferred_center_align: bool,
}

impl<'a> ExtractorContext<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_table_dimensions(
        &self,
        grid: &CellGrid,
        cell_nodes_map: &CellNodeMap,
        table_loc: Option<Location>,
        is_semantic_table: bool,
        avail_w_pt: f64,
        base_font_pt: f64,
        factor: usize,
    ) -> ResolvedTableDimensions {
        let num_cols = grid.non_gutter_column_count();
        let num_rows = grid.non_gutter_row_count();
        let mut col_widths_pt = vec![0.0_f64; num_cols];
        let mut natural_col_w = vec![0.0_f64; num_cols];
        let mut content_col_w = vec![0.0_f64; num_cols];
        let mut list_col_floor_w = vec![0.0_f64; num_cols];
        let mut col_min_x = vec![f64::INFINITY; num_cols];
        let mut col_fr = vec![0.0_f64; num_cols];
        let mut row_heights_pt = vec![0.0_f64; num_rows];
        let mut row_has_explicit_height = vec![false; num_rows];
        let mut measured_row_csize_y = vec![0.0_f64; num_rows];
        let mut row_font_pt: Vec<Option<f64>> = vec![None; num_rows];
        let mut any_non_left_col = false;

        let has_fr_col = grid.cols.iter().any(|c| matches!(c, Sizing::Fr(_)));

        for (&(cx, cy), entry) in cell_nodes_map {
            let colspan = Self::get_cell_colspan(&entry.elem);
            let rowspan = Self::get_cell_rowspan(&entry.elem);
            let (bbox_x, _, bbox_w, bbox_h) = Self::estimate_nodes_bbox(&entry.children);
            let (ins, ha, _, _) = self.extract_cell_props(
                &entry.elem,
                entry.loc,
                table_loc,
                false,
                is_semantic_table,
            );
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
            if matches!(ha, ir::HAlignIr::Center | ir::HAlignIr::Right) {
                any_non_left_col = true;
            }
            let has_list = Self::nodes_contain_list(&entry.children);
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
                ins.left + ins.right + extra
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

        // Resolve horizontal gutters so negative-gutter floor clamping works identically
        // across both telemetry-backed and fallback sizing paths.
        let num_gutters = num_cols.saturating_sub(1);
        let mut gutter_abs_pt = vec![0.0_f64; num_gutters];
        let mut gutter_fr = vec![0.0_f64; num_gutters];
        if grid.has_gutter && num_gutters > 0 {
            for x in 0..num_gutters {
                let raw_g = x * 2 + 1;
                match grid.cols.get(raw_g) {
                    Some(Sizing::Rel(rel)) => {
                        let abs_pt = Self::resolve_length_pt(rel.abs, base_font_pt);
                        gutter_abs_pt[x] = abs_pt + rel.rel.get() * avail_w_pt;
                    }
                    Some(Sizing::Fr(fr)) => {
                        gutter_fr[x] = fr.get().max(0.0);
                    }
                    _ => {}
                }
            }
        }

        let telemetry = self.compiled.semantics.grid_geometry(table_loc);
        let telemetry_cols = telemetry.and_then(|geom| {
            geom.solved_col_widths_pt(num_cols, grid, avail_w_pt, base_font_pt)
        });
        let telemetry_rows = telemetry.map(|geom| geom.solved_row_heights_pt());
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
                if grid.has_gutter
                    && x < num_gutters
                    && gutter_abs_pt[x] < -0.5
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
            // Fallback path for synthetic `GridElem`s that bypass `GRID_RULE` (e.g. `BibliographyElem`).
            for x in 0..num_cols {
                let raw_x = x * factor;
                match grid.cols.get(raw_x) {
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
                let used_w: f64 =
                    col_widths_pt.iter().sum::<f64>() + gutter_abs_pt.iter().sum::<f64>();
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
                .any(|x| matches!(grid.cols.get(x * factor), Some(Sizing::Auto) | None));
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
                    let col_w = self.current_column_width_pt();
                    let (col_count, col_gutter) = self.layout.active_columns;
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
                    } else if col_count > 1 && col_min_x[0] >= self.layout.content_left_pt - 4.0 {
                        let cidx = (((col_min_x[0] - self.layout.content_left_pt).max(0.0))
                            / (col_w + col_gutter).max(1.0))
                        .floor() as usize;
                        self.layout.content_left_pt
                            + (cidx.min(col_count - 1) as f64) * (col_w + col_gutter)
                            + col_w
                    } else {
                        self.layout.content_right_pt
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

        let mut measured_row_heights_pt = vec![0.0_f64; num_rows];
        for y in 0..num_rows {
            let mut h = telemetry_rows
                .as_ref()
                .and_then(|m| m.get(&y).copied())
                .unwrap_or(measured_row_csize_y[y]);
            if grid.has_gutter
                && y + 1 < num_rows
                && let Some(Sizing::Rel(rel)) = grid.rows.get(y * 2 + 1)
                && rel.rel.is_zero()
            {
                let rg_pt = Self::resolve_length_pt(rel.abs, base_font_pt);
                if rg_pt > 0.0 && h > rg_pt + 0.5 {
                    h -= rg_pt;
                }
            }
            measured_row_heights_pt[y] = h;
        }

        for y in 0..num_rows {
            let raw_y = y * factor;
            if let Some(Sizing::Rel(rel)) = grid.rows.get(raw_y) {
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

        let total_fr_tracks = (0..num_cols)
            .filter(|&x| matches!(grid.cols.get(x * factor), Some(Sizing::Fr(_))))
            .count();
        let total_table_w = solved_total_width_pt.unwrap_or_else(|| col_widths_pt.iter().sum());
        let inferred_center_align = !is_semantic_table
            && total_fr_tracks == 0
            && col_min_x.first().is_some_and(|&x0| {
                let x_left = solved_origin_x_pt.unwrap_or(x0);
                if let Some((gl, gr)) = self.scope.active_group_bounds_pt {
                    let left_gap = x_left - gl;
                    let right_gap = gr - (x_left + total_table_w);
                    left_gap > 20.0
                        && right_gap > 20.0
                        && total_table_w < (gr - gl) - 40.0
                        && (left_gap - right_gap).abs() <= 18.0
                } else if x_left >= self.layout.content_left_pt - 4.0 {
                    let right_gap = self.layout.content_right_pt - (x_left + total_table_w);
                    let left_gap_page = x_left - self.layout.content_left_pt;
                    let left_gap_avail = x_left - (self.layout.content_right_pt - avail_w_pt);
                    right_gap > 20.0
                        && total_table_w < avail_w_pt - 40.0
                        && ((left_gap_page > 20.0 && (left_gap_page - right_gap).abs() <= 18.0)
                            || (left_gap_avail > 20.0
                                && (left_gap_avail - right_gap).abs() <= 18.0))
                } else {
                    x_left > 20.0
                        && total_table_w < avail_w_pt - 40.0
                        && ((avail_w_pt - (x_left + total_table_w)) - x_left).abs() <= 18.0
                }
            });

        let cols: Vec<TableColTrackIr> = (0..num_cols)
            .map(|x| {
                let width_pt = col_widths_pt[x];
                match grid.cols.get(x * factor) {
                    Some(Sizing::Rel(_)) => TableColTrackIr::Fixed { width_pt },
                    Some(Sizing::Fr(fr)) => TableColTrackIr::Fraction {
                        fr: fr.get().max(0.0),
                        width_pt,
                    },
                    Some(Sizing::Auto) | None => TableColTrackIr::Auto { width_pt },
                }
            })
            .collect();

        ResolvedTableDimensions {
            cols,
            row_heights_pt,
            row_has_explicit_height,
            measured_row_heights_pt,
            solved_origin_x_pt,
            solved_total_width_pt,
            inferred_center_align,
        }
    }
}
