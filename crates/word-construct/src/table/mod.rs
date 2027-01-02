//! Unified Word table construct solver, role-split refinement pipeline, and structural
//! invariants for `SemanticTable`, `LayoutGrid`, and `StyledContainer`.

pub mod construct;
mod frame_height;
pub mod grid_solver;
pub mod invariants;
pub mod margins;
mod repeat;
pub mod semantic_solver;
pub mod styled_box_solver;
pub(crate) use repeat::split_repeating_tables;

pub use construct::{
    RowSplitPolicy, TableCellSlotConstruct, TableConstruct, TableLayoutMode, TableRowConstruct,
    TableWidthConstruct, VMergeState, effective_table_cell_valign, resolve_table_cell_role,
    solve_list_item_child_table, solve_table_cell_paragraph_style,
};
pub use margins::{TableCellRole, WordCellMarginsDxa};
pub use styled_box_solver::lower_containers_in_blocks;
pub(crate) use styled_box_solver::{
    merge_split_styled_containers, promote_standalone_partial_border_inline_boxes,
};

use ir::{BlockNode, DocumentIr, TableIr, TableKindIr};

/// Lower Word-specific `<w:tbl>` layout edge cases across all blocks while keeping
/// `DocumentIr` immutable, dispatching each table by [`TableKindIr`] to its dedicated
/// role solver and enforcing structural/width invariants afterwards.
pub fn refine_word_tables_in_blocks(
    blocks: &mut [BlockNode],
    ir: &DocumentIr,
    avail_content_w_pt: f64,
) {
    refine_word_tables_in_blocks_inner(blocks, ir, avail_content_w_pt, false);
}

pub(crate) fn refine_word_tables_in_blocks_inner(
    blocks: &mut [BlockNode],
    ir: &DocumentIr,
    avail_content_w_pt: f64,
    constrain_to_avail_w: bool,
) {
    for block in blocks.iter_mut() {
        match block {
            BlockNode::Container(c) => {
                let inner_w = (c.width_pt.unwrap_or(avail_content_w_pt)
                    - c.style.inset.left
                    - c.style.inset.right)
                    .max(24.0);
                refine_word_tables_in_blocks_inner(&mut c.body, ir, inner_w, true);
            }
            BlockNode::Figure { body, .. }
            | BlockNode::Quote { body, .. }
            | BlockNode::Columns { body, .. } => {
                refine_word_tables_in_blocks_inner(
                    body,
                    ir,
                    avail_content_w_pt,
                    constrain_to_avail_w,
                );
            }
            BlockNode::List { items, .. } => {
                for item in items {
                    refine_word_tables_in_blocks_inner(
                        &mut item.blocks,
                        ir,
                        avail_content_w_pt,
                        constrain_to_avail_w,
                    );
                }
            }
            BlockNode::Enum { items, .. } => {
                for item in items {
                    refine_word_tables_in_blocks_inner(
                        &mut item.blocks,
                        ir,
                        avail_content_w_pt,
                        constrain_to_avail_w,
                    );
                }
            }
            BlockNode::Terms { items, .. } => {
                for item in items {
                    refine_word_tables_in_blocks_inner(
                        &mut item.description,
                        ir,
                        avail_content_w_pt,
                        constrain_to_avail_w,
                    );
                }
            }
            BlockNode::ShapeBlock(s) => {
                let inner_w = (s.width_pt - s.inset.left - s.inset.right).max(24.0);
                refine_word_tables_in_blocks_inner(&mut s.body, ir, inner_w, true);
            }
            BlockNode::Table(tbl) => {
                refine_single_table(tbl, ir, avail_content_w_pt, constrain_to_avail_w);
            }
            _ => {}
        }
    }
}

fn refine_single_table(
    tbl: &mut TableIr,
    ir: &DocumentIr,
    avail_content_w_pt: f64,
    constrain_to_avail_w: bool,
) {
    match tbl.kind {
        TableKindIr::SemanticTable => {
            semantic_solver::solve_semantic_table(tbl, ir, avail_content_w_pt);
        }
        TableKindIr::LayoutGrid => {
            grid_solver::solve_layout_grid(tbl, ir, avail_content_w_pt);
        }
        TableKindIr::StyledContainer => {
            styled_box_solver::solve_styled_container(tbl, ir);
        }
    }

    invariants::enforce_table_invariants(tbl, ir, avail_content_w_pt, constrain_to_avail_w);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{
        CaptionPositionIr, FigureKindIr, HAlignIr, NodeId, SidesPtIr, TableCellIr,
        TableColTrackIr, TableRowIr, VAlignIr,
    };

    #[test]
    fn nested_table_inside_figure_and_cell_is_clamped_to_parent_cell_inner_width() {
        let nested_tbl = TableIr {
            id: NodeId::UNSET,
            kind: TableKindIr::SemanticTable,
            cols: vec![
                TableColTrackIr::Fraction {
                    fr: 1.0,
                    width_pt: 226.25,
                },
                TableColTrackIr::Fraction {
                    fr: 1.0,
                    width_pt: 226.25,
                },
            ],
            row_heights_pt: vec![16.0],
            header_rows: 0,
            footer_rows: 0,
            rows: vec![],
            align: HAlignIr::Center,
            left_indent_pt: 0.0,
            summary: None,
        };
        let mut outer_blocks = vec![BlockNode::Table(TableIr {
            id: NodeId::UNSET,
            kind: TableKindIr::LayoutGrid,
            cols: vec![
                TableColTrackIr::Fraction {
                    fr: 1.0,
                    width_pt: 235.75,
                },
                TableColTrackIr::Fraction {
                    fr: 1.0,
                    width_pt: 217.75,
                },
            ],
            row_heights_pt: vec![40.0],
            header_rows: 0,
            footer_rows: 0,
            rows: vec![TableRowIr {
                height_pt: None,
                is_header: false,
                is_footer: false,
                cells: vec![
                    TableCellIr {
                        x: 0,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: Default::default(),
                        inset: SidesPtIr {
                            top: 0.0,
                            bottom: 0.0,
                            left: 0.0,
                            right: 18.0,
                        },
                        halign: HAlignIr::Left,
                        valign: VAlignIr::Top,
                        is_header_cell: false,
                        blocks: vec![],
                    },
                    TableCellIr {
                        x: 1,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: Default::default(),
                        inset: SidesPtIr::zero(),
                        halign: HAlignIr::Left,
                        valign: VAlignIr::Top,
                        is_header_cell: false,
                        blocks: vec![BlockNode::Figure {
                            id: NodeId::UNSET,
                            kind: FigureKindIr::Table,
                            caption: None,
                            caption_pos: CaptionPositionIr::Top,
                            body: vec![BlockNode::Table(nested_tbl)],
                            bookmark: None,
                        }],
                    },
                ],
            }],
            align: HAlignIr::Left,
            left_indent_pt: 0.0,
            summary: None,
        })];

        let ir = DocumentIr::default();
        refine_word_tables_in_blocks(&mut outer_blocks, &ir, 453.5);

        let BlockNode::Table(outer) = &outer_blocks[0] else {
            panic!("expected outer table");
        };
        let BlockNode::Figure { body, .. } = &outer.rows[0].cells[1].blocks[0] else {
            panic!("expected Figure in cell 1");
        };
        let BlockNode::Table(solved_nested) = &body[0] else {
            panic!("expected nested Table inside Figure");
        };
        let nested_construct = TableConstruct::solve(solved_nested);
        let TableWidthConstruct::ExactDxa(nested_w_dxa) = nested_construct.width else {
            panic!("expected ExactDxa");
        };
        let outer_construct = TableConstruct::solve(outer);
        let parent_tc_dxa = match &outer_construct.rows[0].cells[1] {
            TableCellSlotConstruct::Primary { width_dxa, .. } => *width_dxa,
            _ => panic!("expected Primary cell"),
        };
        assert!(
            nested_w_dxa <= parent_tc_dxa,
            "nested tblW {nested_w_dxa} dxa must not exceed parent cell tcW {parent_tc_dxa} dxa"
        );
    }

    #[test]
    fn nested_table_dxa_sum_never_exceeds_parent_cell_inner_dxa_under_rounding() {
        let nested_tbl = TableIr {
            id: NodeId::UNSET,
            kind: TableKindIr::SemanticTable,
            cols: vec![
                TableColTrackIr::Fraction {
                    fr: 1.0,
                    width_pt: 108.88,
                },
                TableColTrackIr::Fraction {
                    fr: 1.0,
                    width_pt: 108.88,
                },
            ],
            row_heights_pt: vec![18.0],
            header_rows: 0,
            footer_rows: 0,
            rows: vec![],
            align: HAlignIr::Center,
            left_indent_pt: 0.0,
            summary: None,
        };
        let mut outer_blocks = vec![BlockNode::Table(TableIr {
            id: NodeId::UNSET,
            kind: TableKindIr::LayoutGrid,
            cols: vec![TableColTrackIr::Fixed { width_pt: 217.75 }],
            row_heights_pt: vec![40.0],
            header_rows: 0,
            footer_rows: 0,
            rows: vec![TableRowIr {
                height_pt: None,
                is_header: false,
                is_footer: false,
                cells: vec![TableCellIr {
                    x: 0,
                    y: 0,
                    colspan: 1,
                    rowspan: 1,
                    fill: None,
                    borders: Default::default(),
                    inset: SidesPtIr::zero(),
                    halign: HAlignIr::Left,
                    valign: VAlignIr::Top,
                    is_header_cell: false,
                    blocks: vec![BlockNode::Table(nested_tbl)],
                }],
            }],
            align: HAlignIr::Left,
            left_indent_pt: 0.0,
            summary: None,
        })];

        let ir = DocumentIr::default();
        refine_word_tables_in_blocks(&mut outer_blocks, &ir, 217.75);
        let BlockNode::Table(outer) = &outer_blocks[0] else {
            unreachable!()
        };
        let BlockNode::Table(nested) = &outer.rows[0].cells[0].blocks[0] else {
            unreachable!()
        };
        let parent_tc_dxa = crate::units::pt_to_dxa(217.75);
        let nested_construct = TableConstruct::solve(nested);
        let nested_sum: i64 = nested_construct.grid_cols_dxa.iter().sum();
        assert!(
            nested_sum <= parent_tc_dxa,
            "rounded nested grid sum {nested_sum} must be <= {parent_tc_dxa}"
        );
    }

    #[test]
    fn semantic_table_preserves_exact_typst_widths_without_unconditional_bloat() {
        let mut ir = DocumentIr::default();
        let make_cell_para = |text: &str, font: &str| BlockNode::Paragraph {
            id: NodeId::UNSET,
            content: vec![ir::InlineNode::Text(ir::TextRunIr {
                text: text.to_string(),
                font_family: Some(font.to_string()),
                font_size_pt: Some(10.5),
                ..Default::default()
            })],
            style: ir::ParagraphStyleIr {
                resolved_font_size_pt: Some(10.5),
                ..Default::default()
            },
            bookmark: None,
        };
        let mut blocks = vec![BlockNode::Table(TableIr {
            id: NodeId::UNSET,
            kind: TableKindIr::SemanticTable,
            cols: vec![
                TableColTrackIr::Auto { width_pt: 44.0 },
                TableColTrackIr::Auto { width_pt: 186.0 },
                TableColTrackIr::Auto { width_pt: 102.0 },
            ],
            row_heights_pt: vec![18.9],
            header_rows: 1,
            footer_rows: 0,
            rows: vec![TableRowIr {
                height_pt: Some(18.9),
                is_header: true,
                is_footer: false,
                cells: vec![
                    TableCellIr {
                        x: 0,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: Default::default(),
                        inset: SidesPtIr::default(),
                        halign: HAlignIr::Center,
                        valign: VAlignIr::Top,
                        is_header_cell: true,
                        blocks: vec![make_cell_para("CLI", "Times New Roman")],
                    },
                    TableCellIr {
                        x: 1,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: Default::default(),
                        inset: SidesPtIr::default(),
                        halign: HAlignIr::Center,
                        valign: VAlignIr::Top,
                        is_header_cell: true,
                        blocks: vec![make_cell_para("Command Line Interface", "Times New Roman")],
                    },
                    TableCellIr {
                        x: 2,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: Default::default(),
                        inset: SidesPtIr::default(),
                        halign: HAlignIr::Center,
                        valign: VAlignIr::Top,
                        is_header_cell: true,
                        blocks: vec![make_cell_para("命令行界面", "SimSun")],
                    },
                ],
            }],
            align: HAlignIr::Center,
            left_indent_pt: 0.0,
            summary: None,
        })];

        refine_word_tables_in_blocks(&mut blocks, &mut ir, 453.5);
        let BlockNode::Table(tbl) = &blocks[0] else {
            unreachable!()
        };
        assert!(
            (tbl.total_width_pt() - 332.0).abs() <= 0.1,
            "plain semantic table must keep exact Typst width 332.0pt without bloat, got {}",
            tbl.total_width_pt()
        );
    }
}
