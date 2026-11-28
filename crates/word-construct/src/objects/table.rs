//! Word Table & Cell Construct (`<w:tbl>`, `<w:tr>`, `<w:tc>`).
//!
//! Solves table indentation, column widths, row splitting policy (`RowSplitPolicy`),
//! Word `<w:vMerge/>` (`VMergeState`) and `<w:gridSpan/>` slot expansion (`TableCellSlotConstruct`),
//! `<w:tcMar>` cell padding via [`crate::WordCellMarginsDxa`], cell-internal
//! paragraph style overrides, and child table width/indent adjustments inside list items.

use crate::TableCellRole;
use crate::objects::paragraph::content_has_cjk_chars;
use crate::units::pt_to_dxa;
use ir::{
    BlockNode, BordersIr, ColorHex, HAlignIr, InlineNode, ParagraphStyleIr, SidesPtIr,
    TableCellIr, TableIr, TableKindIr, VAlignIr,
};

/// Vertical merge state for Word `<w:vMerge/>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VMergeState {
    Restart,
    Continue,
}

/// Solved `<w:tc>` slot in a Word table row (`Primary` cell or `VMergeContinue` placeholder).
#[derive(Debug, Clone)]
pub enum TableCellSlotConstruct<'a> {
    /// Primary Typst cell starting at `(cell.x, cell.y)`.
    Primary {
        cell: &'a TableCellIr,
        vmerge: Option<VMergeState>,
        width_dxa: i64,
        valign: VAlignIr,
    },
    /// Word `<w:vMerge/>` continuation placeholder for a cell spanning from an earlier row.
    VMergeContinue {
        x: usize,
        colspan: usize,
        width_dxa: i64,
        fill: Option<ColorHex>,
        borders: BordersIr,
        inset: SidesPtIr,
        valign: VAlignIr,
    },
}

/// Exhaustive table width specification for `<w:tblW>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableWidthConstruct {
    /// Exact width in `dxa` (`<w:tblW w:w="{0}" w:type="dxa"/>`).
    ExactDxa(i64),
    /// 100% page width (`<w:tblW w:w="5000" w:type="pct"/>`).
    FullWidthPct5000,
}

/// Exhaustive Word `<w:tblLayout>` mode derived from [`TableKindIr`] and [`ir::TableColTrackIr`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableLayoutMode {
    /// `<w:tblLayout w:type="fixed"/>` — grids, styled containers, or tables with any explicit
    /// `Fixed`/`Fraction` column tracks.
    Fixed,
    /// `<w:tblLayout w:type="autofit"/>` — semantic tables whose columns are all `Auto`, allowing
    /// Word graceful overflow protection on top of our solved `<w:tcW>` widths.
    Autofit,
}

/// Exhaustive row split policy for `<w:trPr>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowSplitPolicy {
    /// Omit `<w:cantSplit/>` so multi-block or styled-container rows can break across pages.
    AllowSplit,
    /// Emit `<w:cantSplit/>` to prevent splitting the row across a page boundary.
    CantSplit,
}

/// Solved construct for a table header/body/footer row (`<w:trPr>` + expanded `<w:tc>` slots).
#[derive(Debug, Clone)]
pub struct TableRowConstruct<'a> {
    pub split_policy: RowSplitPolicy,
    pub is_header: bool,
    pub is_footer: bool,
    pub min_height_dxa: Option<i64>,
    pub is_exact_height: bool,
    pub keep_rows_together: bool,
    pub cells: Vec<TableCellSlotConstruct<'a>>,
}

/// Solved top-level construct for a `<w:tbl>` element.
#[derive(Debug, Clone)]
pub struct TableConstruct<'a> {
    pub kind: TableKindIr,
    pub align: HAlignIr,
    pub indent_dxa: Option<i64>,
    pub width: TableWidthConstruct,
    pub layout_mode: TableLayoutMode,
    pub grid_cols_dxa: Vec<i64>,
    pub rows: Vec<TableRowConstruct<'a>>,
}

impl<'a> TableConstruct<'a> {
    pub fn solve(table: &'a TableIr) -> Self {
        let kind = table.kind;

        // With `compatibilityMode=15` in `word/settings.xml`, Word aligns the leading
        // edge of `<w:tbl>` directly at `margin_left + tblInd` without legacy cell-margin
        // overhang, so `left_indent_pt` (including negative full-bleed `#pad(x: -2em)`) maps 1:1.
        let indent_dxa = (table.left_indent_pt.abs() > 0.5 && table.align == HAlignIr::Left)
            .then(|| pt_to_dxa(table.left_indent_pt));

        let total_w_dxa: i64 = table.cols.iter().map(|c| pt_to_dxa(c.width_pt())).sum();
        let width = if total_w_dxa > 0 {
            TableWidthConstruct::ExactDxa(total_w_dxa)
        } else {
            TableWidthConstruct::FullWidthPct5000
        };

        let layout_mode = match kind {
            TableKindIr::SemanticTable
                if !table.cols.is_empty() && table.cols.iter().all(|c| c.is_auto()) =>
            {
                TableLayoutMode::Autofit
            }
            TableKindIr::SemanticTable
            | TableKindIr::LayoutGrid
            | TableKindIr::StyledContainer => TableLayoutMode::Fixed,
        };

        let grid_cols_dxa = table
            .cols
            .iter()
            .map(|c| pt_to_dxa(c.width_pt()).max(144))
            .collect();

        let num_cols = table
            .cols
            .len()
            .max(
                table
                    .rows
                    .iter()
                    .flat_map(|r| r.cells.iter().map(|c| c.x + c.colspan.max(1)))
                    .max()
                    .unwrap_or(1),
            );
        let num_rows = table.rows.len();
        let rows = table
            .rows
            .iter()
            .enumerate()
            .map(|(row_idx, row)| {
                let next_row_is_complex_layout = kind != TableKindIr::SemanticTable
                    && table.rows.get(row_idx + 1).is_some_and(|next_r| {
                        next_r.cells.iter().any(|c| {
                            c.blocks.len() > 1
                                || c.blocks
                                    .iter()
                                    .any(|b| !matches!(b, BlockNode::Paragraph { .. }))
                        })
                    });
                let row_is_complex_layout = kind != TableKindIr::SemanticTable
                    && row.cells.iter().any(|c| {
                        c.blocks.len() > 2
                            || c.blocks.iter().any(|b| {
                                matches!(b, BlockNode::Table(_) | BlockNode::Figure { .. })
                            })
                    });
                let keep_rows_together = if kind == TableKindIr::StyledContainer {
                    num_rows == 2 && row_idx == 0 && row.cells.iter().all(|c| c.blocks.len() <= 1)
                } else {
                    // Only glue repeated header rows to the first data row; forcing `<w:keepNext/>`
                    // across all data rows of `<= 15`-row tables/grids turns breakable multi-row
                    // grids (e.g. 4-row multiple-choice `#grid`s) into unbreakable page blocks.
                    row.is_header && !next_row_is_complex_layout && row_idx + 1 < num_rows
                };
                let split_policy = if row.is_footer {
                    RowSplitPolicy::CantSplit
                } else if (kind == TableKindIr::StyledContainer && row.height_pt.is_none())
                    || row_is_complex_layout
                {
                    RowSplitPolicy::AllowSplit
                } else {
                    RowSplitPolicy::CantSplit
                };
                let is_exact_height = row
                    .height_pt
                    .is_some_and(|h| (0.5..=6.0).contains(&h))
                    && row.cells.iter().all(|c| c.blocks.is_empty());
                let min_height_dxa = if is_exact_height {
                    row.height_pt.map(|h| pt_to_dxa(h).max(10))
                } else {
                    row.height_pt.and_then(|h| {
                        let raw_dxa = pt_to_dxa(h);
                        if raw_dxa <= 40 {
                            return None;
                        }
                        let min_v_mar_dxa = row
                            .cells
                            .iter()
                            .filter(|c| effective_table_cell_valign(kind, row.height_pt, c) != VAlignIr::Center)
                            .map(|c| {
                                let eff_va = effective_table_cell_valign(kind, row.height_pt, c);
                                let role = resolve_table_cell_role(kind, &c.blocks);
                                let m = crate::WordCellMarginsDxa::solve_for_row_with_valign(
                                    c.inset.top,
                                    c.inset.bottom,
                                    c.inset.left,
                                    c.inset.right,
                                    role,
                                    false,
                                    true,
                                    eff_va,
                                    row_idx + 1 == num_rows,
                                );
                                m.top_dxa + m.bottom_dxa
                            })
                            .min()
                            .unwrap_or(0);
                        Some((raw_dxa - min_v_mar_dxa).max(40))
                    })
                };

                let cells = Self::expand_row_cell_slots(table, row_idx, num_cols);

                TableRowConstruct {
                    split_policy,
                    is_header: row.is_header,
                    is_footer: row.is_footer,
                    min_height_dxa,
                    is_exact_height,
                    keep_rows_together,
                    cells,
                }
            })
            .collect();

        Self {
            kind,
            align: table.align,
            indent_dxa,
            width,
            layout_mode,
            grid_cols_dxa,
            rows,
        }
    }

    fn expand_row_cell_slots(
        table: &'a TableIr,
        row_idx: usize,
        num_cols: usize,
    ) -> Vec<TableCellSlotConstruct<'a>> {
        let mut slots = Vec::new();
        let row = &table.rows[row_idx];
        let mut x = 0;
        while x < num_cols {
            if let Some(cell) = row.cells.iter().find(|c| c.x == x) {
                let span_cols = cell.colspan.max(1);
                let cell_w_pt: f64 = table
                    .cols
                    .iter()
                    .skip(x)
                    .take(span_cols)
                    .map(|c| c.width_pt())
                    .sum();
                let width_dxa = pt_to_dxa(cell_w_pt).max(144);
                let vmerge = (cell.rowspan > 1).then_some(VMergeState::Restart);
                let valign = effective_table_cell_valign(table.kind, row.height_pt, cell);
                slots.push(TableCellSlotConstruct::Primary {
                    cell,
                    vmerge,
                    width_dxa,
                    valign,
                });
                x += span_cols;
                continue;
            }

            // Check if a cell from an earlier row `parent_y < row_idx` vertically spans `(x, row_idx)`.
            let mut found_vmerge_parent = None;
            for parent_y in (0..row_idx).rev() {
                if let Some(parent_cell) = table.rows[parent_y].cells.iter().find(|c| {
                    c.x == x && parent_y + c.rowspan.max(1) > row_idx
                }) {
                    found_vmerge_parent = Some(parent_cell);
                    break;
                }
            }

            if let Some(parent_cell) = found_vmerge_parent {
                let span_cols = parent_cell.colspan.max(1);
                let cell_w_pt: f64 = table
                    .cols
                    .iter()
                    .skip(x)
                    .take(span_cols)
                    .map(|c| c.width_pt())
                    .sum();
                let width_dxa = pt_to_dxa(cell_w_pt).max(144);
                slots.push(TableCellSlotConstruct::VMergeContinue {
                    x,
                    colspan: span_cols,
                    width_dxa,
                    fill: parent_cell.fill.clone(),
                    borders: parent_cell.borders.clone(),
                    inset: SidesPtIr::default(),
                    valign: VAlignIr::Top,
                });
                x += span_cols;
            } else {
                x += 1;
            }
        }
        slots
    }
}

/// Promote symmetric-inset single-line cells inside an explicit-height `SemanticTable` row
/// from `VAlignIr::Top` to `VAlignIr::Center` so Word centers Latin and CJK ink uniformly within
/// the fixed `w:trHeight` band just as Typst's symmetric `5pt` top/bottom inset does.
pub fn effective_table_cell_valign(
    kind: TableKindIr,
    row_height_pt: Option<f64>,
    cell: &TableCellIr,
) -> VAlignIr {
    if kind != TableKindIr::SemanticTable || cell.valign != VAlignIr::Top {
        return cell.valign;
    }
    let Some(h) = row_height_pt else {
        return cell.valign;
    };
    if h < 12.0
        || cell.inset.top < 2.0
        || (cell.inset.top - cell.inset.bottom).abs() > 1.0
        || cell.blocks.len() != 1
    {
        return cell.valign;
    }
    if let BlockNode::Paragraph { content, style, .. } = &cell.blocks[0] {
        let has_linebreak = content.iter().any(|i| matches!(i, InlineNode::LineBreak));
        if has_linebreak || style.ends_with_explicit_linebreak {
            return cell.valign;
        }
        let dom_sz =
            ir::dominant_inline_font_size_pt(content, style.resolved_font_size_pt.unwrap_or(11.0));
        if (h - (cell.inset.top + cell.inset.bottom + dom_sz)).abs() <= 4.5 {
            return VAlignIr::Center;
        }
    }
    cell.valign
}

/// Map [`TableKindIr`] and cell content to [`TableCellRole`].
#[inline]
pub fn resolve_table_cell_role(kind: TableKindIr, cell_blocks: &[BlockNode]) -> TableCellRole {
    match kind {
        TableKindIr::StyledContainer => TableCellRole::StyledContainer,
        TableKindIr::SemanticTable => TableCellRole::SemanticTable {
            has_list: cell_blocks
                .iter()
                .any(|b| matches!(b, BlockNode::List { .. } | BlockNode::Enum { .. })),
        },
        TableKindIr::LayoutGrid => TableCellRole::LayoutGrid {
            has_list: cell_blocks
                .iter()
                .any(|b| matches!(b, BlockNode::List { .. } | BlockNode::Enum { .. })),
        },
    }
}

/// Solve `<w:pPr>` style adjustments for a `Paragraph` at `idx` inside a table cell's `blocks` slice.
pub fn solve_table_cell_paragraph_style(
    content: &[InlineNode],
    style: &ParagraphStyleIr,
    idx: usize,
    len: usize,
    prev_block: Option<&BlockNode>,
    next_block: Option<&BlockNode>,
    table_kind: TableKindIr,
) -> ParagraphStyleIr {
    let mut cell_style = style.clone();
    if idx == 0 {
        cell_style.space_before_pt = 0.0;
    } else if matches!(prev_block, Some(BlockNode::Table(_))) {
        cell_style.space_before_pt = cell_style.space_before_pt.max(11.0);
    }
    if idx + 1 == len {
        cell_style.space_after_pt = 0.0;
    } else if table_kind != TableKindIr::StyledContainer {
        cell_style.space_after_pt = cell_style.space_after_pt.min(2.0);
    } else {
        match next_block {
            Some(BlockNode::List { tight: true, .. } | BlockNode::Enum { tight: true, .. }) => {
                cell_style.space_after_pt = cell_style.space_after_pt.min(0.5);
            }
            Some(BlockNode::HorizontalRule { .. }) => {
                cell_style.space_after_pt = cell_style.space_after_pt.min(2.0);
            }
            _ => {}
        }
    }
    match table_kind {
        TableKindIr::StyledContainer => {}
        TableKindIr::SemanticTable => {
            if content_has_cjk_chars(content) {
                let dom_sz = ir::dominant_inline_font_size_pt(content, 11.0).max(6.0);
                let cap_pt = (0.45 * dom_sz).max(4.5);
                cell_style.line_spacing_pt = Some(
                    cell_style
                        .line_spacing_pt
                        .map_or(cap_pt, |ls| ls.min(cap_pt)),
                );
            } else if let Some(ls) = cell_style.line_spacing_pt {
                cell_style.line_spacing_pt = Some(ls.min(6.5));
            } else {
                cell_style.line_spacing_pt = Some(6.0);
            }
        }
        TableKindIr::LayoutGrid => {
            cell_style.line_spacing_pt = Some(2.0);
        }
    }
    cell_style
}

/// Solve indentation, column widths, and bottom padding for a child `TableIr` nested inside a list/enum item.
pub fn solve_list_item_child_table(
    tbl: &TableIr,
    indent_left_dxa: usize,
    content_width_dxa: i64,
    bottom_pad_pt: f64,
) -> TableIr {
    let mut adjusted = tbl.clone();
    let target_left_pt = indent_left_dxa as f64 / 20.0;
    if adjusted.kind != TableKindIr::SemanticTable && adjusted.align == HAlignIr::Center {
        let avail_w_pt = ((content_width_dxa as f64 / 20.0) - target_left_pt).max(100.0);
        let total_col_w: f64 = adjusted.total_width_pt();
        adjusted.align = HAlignIr::Left;
        adjusted.left_indent_pt = target_left_pt + ((avail_w_pt - total_col_w).max(0.0) * 0.5);
    } else if adjusted.kind != TableKindIr::SemanticTable && adjusted.align == HAlignIr::Left {
        adjusted.left_indent_pt = target_left_pt;
        let avail_w_pt = ((content_width_dxa as f64 / 20.0) - target_left_pt).max(100.0);
        let total_col_w: f64 = adjusted.total_width_pt();
        if total_col_w > avail_w_pt + 6.0 {
            let excess = total_col_w - avail_w_pt;
            let ncols = adjusted.cols.len();
            if ncols > 1 {
                let head_sum: f64 = adjusted.cols[..ncols - 1]
                    .iter()
                    .map(|c| c.width_pt())
                    .sum();
                if head_sum > excess + 24.0 * (ncols - 1) as f64 {
                    for col in &mut adjusted.cols[..ncols - 1] {
                        let w = col.width_pt();
                        *col.width_pt_mut() = w - excess * (w / head_sum);
                    }
                } else {
                    let scale = avail_w_pt / total_col_w;
                    for col in &mut adjusted.cols {
                        *col.width_pt_mut() *= scale;
                    }
                }
            } else if let Some(first) = adjusted.cols.first_mut() {
                *first.width_pt_mut() = avail_w_pt;
            }
        }
    }
    if bottom_pad_pt > 0.0
        && let Some(last_row) = adjusted.rows.last_mut()
    {
        for cell in &mut last_row.cells {
            cell.inset.bottom += bottom_pad_pt;
        }
    }
    adjusted
}
