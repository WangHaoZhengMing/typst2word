//! Cell node collection, border resolution, and cell property extraction for tables/grids.

use std::collections::HashMap;

use typst::foundations::{Content, Smart, StyleChain};
use typst::introspection::Location;
use typst::layout::grid::resolve::{Cell, CellGrid, Line, LinePosition};
use typst::layout::{AlignElem, Alignment, GridCell, GridElem, HAlignment, Point, VAlignment};
use typst::model::{EnumElem, ListElem, TableCell, TableElem};
use typst::pdf::TableCellKind;

use super::{CellNodeEntry, CellNodeMap};
use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BordersIr, HAlignIr, SidesPtIr, StrokeIr, VAlignIr};

#[derive(Debug, Clone, Copy)]
pub(super) struct ExtractedCellProps {
    pub(super) inset: SidesPtIr,
    pub(super) halign: HAlignIr,
    pub(super) valign: VAlignIr,
    pub(super) explicit_is_header: bool,
}

#[derive(Debug, Clone)]
pub(super) struct ResolvedCellSpec {
    pub(super) inset: SidesPtIr,
    pub(super) halign: HAlignIr,
    pub(super) valign: VAlignIr,
    pub(super) borders: BordersIr,
    pub(super) colspan: usize,
    pub(super) rowspan: usize,
    pub(super) is_header: bool,
}

pub(crate) fn collect_table_cell_nodes(nodes: &[TreeNode], out: &mut CellNodeMap) {
    for node in nodes {
        match node {
            TreeNode::Element {
                elem,
                loc,
                pos,
                children,
            } => {
                if let Some(tc) = elem.to_packed::<TableCell>() {
                    if tc.is_repeated.get(StyleChain::default()) {
                        continue;
                    }
                    if let (Smart::Custom(x), Smart::Custom(y)) = (
                        tc.x.get(StyleChain::default()),
                        tc.y.get(StyleChain::default()),
                    ) {
                        if matches!(
                            tc.kind.get(StyleChain::default()),
                            Smart::Custom(TableCellKind::Header(..))
                        ) && out.contains_key(&(x, y))
                        {
                            continue;
                        }
                        insert_cell_node(out, x, y, elem, *loc, *pos, children);
                    }
                    continue;
                }
                if let Some(gc) = elem.to_packed::<GridCell>() {
                    if gc.is_repeated.get(StyleChain::default()) {
                        continue;
                    }
                    if let (Smart::Custom(x), Smart::Custom(y)) = (
                        gc.x.get(StyleChain::default()),
                        gc.y.get(StyleChain::default()),
                    ) {
                        insert_cell_node(out, x, y, elem, *loc, *pos, children);
                    }
                    continue;
                }
                if elem.is::<TableElem>()
                    || elem.is::<GridElem>()
                    || elem.is::<ListElem>()
                    || elem.is::<EnumElem>()
                {
                    continue;
                }
                collect_table_cell_nodes(children, out);
            }
            TreeNode::Group {
                group, children, ..
            } => {
                if children.len() == 1
                    && let TreeNode::Element { elem, .. } = &children[0]
                    && (elem.is::<TableCell>() || elem.is::<GridCell>())
                {
                    let mut temp = HashMap::new();
                    collect_table_cell_nodes(children, &mut temp);
                    for ((x, y), mut entry) in temp {
                        if entry.size.x.to_pt() <= 0.0 {
                            entry.size = group.frame.size();
                        }
                        out.entry((x, y))
                            .and_modify(|existing| {
                                existing.children.extend(entry.children.iter().cloned());
                            })
                            .or_insert(entry);
                    }
                    continue;
                }
                collect_table_cell_nodes(children, out);
            }
            _ => {}
        }
    }
}

fn insert_cell_node(
    out: &mut CellNodeMap,
    x: usize,
    y: usize,
    elem: &Content,
    loc: Location,
    pos: Point,
    children: &[TreeNode],
) {
    let size = ExtractorContext::find_group_size(children);
    out.entry((x, y))
        .and_modify(|existing| {
            existing.children.extend(children.iter().cloned());
        })
        .or_insert_with(|| CellNodeEntry {
            elem: elem.clone(),
            loc,
            pos,
            children: children.to_vec(),
            size,
        });
}

pub(super) fn nodes_contain_list(nodes: &[TreeNode]) -> bool {
    nodes.iter().any(|n| match n {
        TreeNode::Element { elem, children, .. } => {
            elem.is::<ListElem>() || elem.is::<EnumElem>() || nodes_contain_list(children)
        }
        TreeNode::Group { children, .. } => nodes_contain_list(children),
        _ => false,
    })
}

pub(super) fn cell_colspan(elem: &Content) -> usize {
    elem.to_packed::<TableCell>()
        .map(|tc| tc.colspan.get(StyleChain::default()).get())
        .or_else(|| {
            elem.to_packed::<GridCell>()
                .map(|gc| gc.colspan.get(StyleChain::default()).get())
        })
        .unwrap_or(1)
}

pub(super) fn cell_rowspan(elem: &Content) -> usize {
    elem.to_packed::<TableCell>()
        .map(|tc| tc.rowspan.get(StyleChain::default()).get())
        .or_else(|| {
            elem.to_packed::<GridCell>()
                .map(|gc| gc.rowspan.get(StyleChain::default()).get())
        })
        .unwrap_or(1)
}

pub(super) fn combine_cell_alignment(
    explicit: Smart<Alignment>,
    inherited: Alignment,
) -> (HAlignIr, VAlignIr) {
    let exp = match explicit {
        Smart::Custom(a) => Some(a),
        Smart::Auto => None,
    };
    let hx = exp.and_then(|a| a.x()).or_else(|| inherited.x());
    let vy = exp.and_then(|a| a.y()).or_else(|| inherited.y());
    let ha = match hx {
        Some(HAlignment::Center) => HAlignIr::Center,
        Some(HAlignment::Right | HAlignment::End) => HAlignIr::Right,
        _ => HAlignIr::Left,
    };
    let va = match vy {
        Some(VAlignment::Horizon) => VAlignIr::Center,
        Some(VAlignment::Bottom) => VAlignIr::Bottom,
        _ => VAlignIr::Top,
    };
    (ha, va)
}

/// Resolve all four borders for `(x, y)` with `(colspan, rowspan)` following Typst's 3-tier
/// precedence: `GridStroke < CellStroke (incl. shared-edge neighbor override) < hline / vline`.
#[allow(clippy::too_many_arguments)]
pub(super) fn extract_cell_borders(
    grid: &CellGrid,
    cell: &Cell,
    x: usize,
    y: usize,
    colspan: usize,
    rowspan: usize,
    num_cols: usize,
    num_rows: usize,
) -> BordersIr {
    let cs = colspan.max(1);
    let rs = rowspan.max(1);
    let x_end = (x + cs).min(num_cols);
    let y_end = (y + rs).min(num_rows);

    // Tier 1 & 2: GridStroke < CellStroke (including neighbor CellStroke across shared non-gutter edges).
    let mut borders = BordersIr {
        top: cell
            .stroke
            .top
            .as_deref()
            .map(ExtractorContext::abs_stroke_to_ir),
        bottom: cell
            .stroke
            .bottom
            .as_deref()
            .map(ExtractorContext::abs_stroke_to_ir),
        left: cell
            .stroke
            .left
            .as_deref()
            .map(ExtractorContext::abs_stroke_to_ir),
        right: cell
            .stroke
            .right
            .as_deref()
            .map(ExtractorContext::abs_stroke_to_ir),
    };

    if !grid.has_gutter {
        let neighbor_cell = |nx: usize, ny: usize| -> Option<&Cell> {
            grid.parent_cell_position(nx, ny)
                .and_then(|p| grid.cell(p.x, p.y))
        };
        if !cell.stroke_overridden.top && y > 0 {
            apply_neighbor_edge_override(
                (x..x_end).filter_map(|cx| neighbor_cell(cx, y - 1)),
                |nb| (nb.stroke_overridden.bottom, nb.stroke.bottom.as_deref()),
                &mut borders.top,
            );
        }
        if !cell.stroke_overridden.bottom && y_end < num_rows {
            apply_neighbor_edge_override(
                (x..x_end).filter_map(|cx| neighbor_cell(cx, y_end)),
                |nb| (nb.stroke_overridden.top, nb.stroke.top.as_deref()),
                &mut borders.bottom,
            );
        }
        if !cell.stroke_overridden.left && x > 0 {
            apply_neighbor_edge_override(
                (y..y_end).filter_map(|cy| neighbor_cell(x - 1, cy)),
                |nb| (nb.stroke_overridden.right, nb.stroke.right.as_deref()),
                &mut borders.left,
            );
        }
        if !cell.stroke_overridden.right && x_end < num_cols {
            apply_neighbor_edge_override(
                (y..y_end).filter_map(|cy| neighbor_cell(x_end, cy)),
                |nb| (nb.stroke_overridden.left, nb.stroke.left.as_deref()),
                &mut borders.right,
            );
        }
    }

    // Tier 3: Explicit `table.hline` / `table.vline` overrides BOTH GridStroke and CellStroke.
    apply_lines(
        grid.hlines.get(y),
        LinePosition::Before,
        x,
        x_end,
        num_cols,
        &mut borders.top,
    );
    if grid.has_gutter && y_end < num_rows {
        apply_lines(
            grid.hlines.get(y_end - 1),
            LinePosition::After,
            x,
            x_end,
            num_cols,
            &mut borders.bottom,
        );
    } else {
        apply_lines(
            grid.hlines.get(y_end),
            LinePosition::Before,
            x,
            x_end,
            num_cols,
            &mut borders.bottom,
        );
        if y_end > 0 {
            apply_lines(
                grid.hlines.get(y_end - 1),
                LinePosition::After,
                x,
                x_end,
                num_cols,
                &mut borders.bottom,
            );
        }
    }

    apply_lines(
        grid.vlines.get(x),
        LinePosition::Before,
        y,
        y_end,
        num_rows,
        &mut borders.left,
    );
    if grid.has_gutter && x_end < num_cols {
        apply_lines(
            grid.vlines.get(x_end - 1),
            LinePosition::After,
            y,
            y_end,
            num_rows,
            &mut borders.right,
        );
    } else {
        apply_lines(
            grid.vlines.get(x_end),
            LinePosition::Before,
            y,
            y_end,
            num_rows,
            &mut borders.right,
        );
        if x_end > 0 {
            apply_lines(
                grid.vlines.get(x_end - 1),
                LinePosition::After,
                y,
                y_end,
                num_rows,
                &mut borders.right,
            );
        }
    }

    borders
}

fn apply_neighbor_edge_override<'b>(
    neighbors: impl Iterator<Item = &'b Cell>,
    extract: impl Fn(&'b Cell) -> (bool, Option<&'b typst::visualize::Stroke<typst::layout::Abs>>),
    target: &mut Option<StrokeIr>,
) {
    let mut saw_override = false;
    let mut resolved: Option<StrokeIr> = None;
    for nb in neighbors {
        let (overridden, stroke_opt) = extract(nb);
        if !overridden {
            continue;
        }
        saw_override = true;
        if let Some(st) = stroke_opt {
            resolved = Some(ExtractorContext::abs_stroke_to_ir(st));
        }
    }
    if saw_override {
        *target = resolved;
    }
}

fn apply_lines(
    lines: Option<&Vec<Line>>,
    position: LinePosition,
    span_start: usize,
    span_end: usize,
    max_bound: usize,
    target: &mut Option<StrokeIr>,
) {
    let Some(lines) = lines else {
        return;
    };
    for line in lines {
        if line.position != position {
            continue;
        }
        let end = line.end.map_or(max_bound, |e| e.get());
        if line.start < span_end && span_start < end {
            *target = line.stroke.as_deref().map(ExtractorContext::abs_stroke_to_ir);
        }
    }
}

impl<'a> ExtractorContext<'a> {
    pub(super) fn extract_cell_props(
        &self,
        elem: &Content,
        cell_loc: Location,
        table_loc: Option<Location>,
        is_semantic_table: bool,
    ) -> ExtractedCellProps {
        let grid_def = SidesPtIr::zero();
        let cell_chain = if self.compiled.semantics.get(cell_loc).is_some() {
            self.scoped_style_chain(Some(cell_loc))
        } else {
            self.scoped_style_chain(table_loc)
        };
        let inherited_align = cell_chain.get(AlignElem::alignment);

        if let Some(tc) = elem.to_packed::<TableCell>() {
            let (halign, valign) =
                combine_cell_alignment(tc.align.get(cell_chain), inherited_align);
            let inset = Self::sides_rel_length_to_pt(&tc.inset.get(cell_chain));
            let explicit_is_header = matches!(
                tc.kind.get(cell_chain),
                Smart::Custom(TableCellKind::Header(..))
            );
            ExtractedCellProps {
                inset,
                halign,
                valign,
                explicit_is_header,
            }
        } else if let Some(gc) = elem.to_packed::<GridCell>() {
            let (halign, valign) =
                combine_cell_alignment(gc.align.get(cell_chain), inherited_align);
            let inset =
                Self::sides_rel_length_to_pt_with_default(&gc.inset.get(cell_chain), grid_def);
            ExtractedCellProps {
                inset,
                halign,
                valign,
                explicit_is_header: false,
            }
        } else {
            let inset = if is_semantic_table {
                SidesPtIr::default()
            } else {
                grid_def
            };
            ExtractedCellProps {
                inset,
                halign: HAlignIr::Left,
                valign: VAlignIr::Top,
                explicit_is_header: false,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_cell_spec(
        &self,
        grid: &CellGrid,
        resolved_cell: &Cell,
        cell_entry: Option<&CellNodeEntry>,
        cached_props: Option<ExtractedCellProps>,
        table_loc: Option<Location>,
        x: usize,
        y: usize,
        num_cols: usize,
        num_rows: usize,
        default_is_header: bool,
        is_semantic_table: bool,
    ) -> ResolvedCellSpec {
        let colspan = resolved_cell.colspan.get();
        let rowspan = resolved_cell.rowspan.get();
        let borders = extract_cell_borders(
            grid,
            resolved_cell,
            x,
            y,
            colspan,
            rowspan,
            num_cols,
            num_rows,
        );
        let props = cached_props.or_else(|| {
            cell_entry.map(|entry| {
                self.extract_cell_props(&entry.elem, entry.loc, table_loc, is_semantic_table)
            })
        });
        let (inset, halign, valign, is_header) = if let Some(p) = props {
            (
                p.inset,
                p.halign,
                p.valign,
                p.explicit_is_header || default_is_header,
            )
        } else {
            let inset = if is_semantic_table {
                SidesPtIr::default()
            } else {
                SidesPtIr::zero()
            };
            (inset, HAlignIr::Left, VAlignIr::Top, default_is_header)
        };
        ResolvedCellSpec {
            inset,
            halign,
            valign,
            borders,
            colspan,
            rowspan,
            is_header,
        }
    }
}
