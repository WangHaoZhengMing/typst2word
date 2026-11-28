//! Dedicated solver and lowering pass for `TableKindIr::StyledContainer` (1x1 decorative boxes,
//! promoted partial-border inline `#box(...)` containers, and split showybox headers/bodies).

use ir::{
    BlockNode, ContainerIr, ContainerStyleIr, DocumentIr, InlineNode, NodeId, TableCellIr,
    TableColTrackIr, TableIr, TableKindIr, TableRowIr, VAlignIr,
};

pub(super) fn solve_styled_container(tbl: &mut TableIr) {
    for row in &mut tbl.rows {
        for cell in &mut row.cells {
            deduplicate_styled_container_cell_indents(cell);
        }
    }
}

/// Promote standalone rectangular partial-border `InlineNode::ShapeInline` boxes into flow
/// `BlockNode::Container`s (`breakable: false`) because DrawingML `<a:ln>` cannot stroke
/// individual sides of a rectangle whereas Word 1x1 `<w:tbl>` (`<w:tcBorders>`) can.
pub(crate) fn promote_standalone_partial_border_inline_boxes(
    blocks: &mut Vec<BlockNode>,
    ir: &DocumentIr,
) {
    let mut i = 0;
    while i < blocks.len() {
        let split_idx = match &blocks[i] {
            BlockNode::Paragraph { content, .. } => content.iter().position(|inl| {
                if let InlineNode::ShapeInline(sh) = inl {
                    let has_partial_border = sh.stroke.is_none() && sh.borders.has_any();
                    let standalone = ir
                        .layout(sh.id)
                        .and_then(|l| l.inline_box_context.as_ref())
                        .is_none_or(|c| !c.shares_line_with_text);
                    sh.corner_radius_pt.is_none()
                        && has_partial_border
                        && standalone
                        && !sh.body.is_empty()
                } else {
                    false
                }
            }),
            _ => None,
        };

        let Some(pos) = split_idx else {
            i += 1;
            continue;
        };

        let BlockNode::Paragraph {
            id: orig_id,
            mut content,
            style,
            bookmark,
        } = blocks.remove(i)
        else {
            unreachable!()
        };

        let after_inlines = trim_edge_breaks(content.split_off(pos + 1));
        let Some(InlineNode::ShapeInline(sh)) = content.pop() else {
            unreachable!()
        };
        let before_inlines = trim_edge_breaks(content);

        let mut replacement = Vec::with_capacity(3);
        let mut used_orig_id = false;
        if !before_inlines.is_empty() {
            let mut b_style = style.clone();
            b_style.space_after_pt = style.resolved_par_leading_pt.unwrap_or(5.0).min(8.0);
            replacement.push(BlockNode::Paragraph {
                id: orig_id,
                content: before_inlines,
                style: b_style,
                bookmark: bookmark.clone(),
            });
            used_orig_id = true;
        }

        replacement.push(BlockNode::Container(ContainerIr {
            id: sh.id,
            width_pt: Some(sh.width_pt),
            height_pt: None,
            align: style.align,
            left_indent_pt: style.left_indent_pt,
            style: ContainerStyleIr {
                fill: sh.fill,
                borders: sh.borders,
                inset: sh.inset,
                corner_radius_pt: None,
            },
            breakable: false,
            sticky: false,
            body: sh.body,
        }));

        if !after_inlines.is_empty() {
            let mut a_style = style.clone();
            a_style.first_line_indent_pt = 0.0;
            replacement.push(BlockNode::Paragraph {
                id: if used_orig_id { NodeId::UNSET } else { orig_id },
                content: after_inlines,
                style: a_style,
                bookmark: if used_orig_id { None } else { bookmark },
            });
        }

        let added = replacement.len();
        blocks.splice(i..i, replacement);
        i += added.min(1);
    }
}

fn trim_edge_breaks(mut inlines: Vec<InlineNode>) -> Vec<InlineNode> {
    let is_blank = |inl: &InlineNode| match inl {
        InlineNode::LineBreak => true,
        InlineNode::Text(r) => {
            r.text.trim().is_empty() && r.underline.is_none() && r.highlight.is_none()
        }
        InlineNode::HorizontalSpace { .. } => true,
        _ => false,
    };
    while inlines.first().is_some_and(is_blank) {
        inlines.remove(0);
    }
    while inlines.last().is_some_and(is_blank) {
        inlines.pop();
    }
    inlines
}

fn deduplicate_styled_container_cell_indents(cell: &mut TableCellIr) {
    if cell.inset.left >= 1.0 {
        let mut min_left: Option<f64> = None;
        for block in &cell.blocks {
            let block_left = match block {
                BlockNode::Paragraph { style, .. } => Some(style.left_indent_pt),
                BlockNode::Heading { left_indent_pt, .. } => Some(*left_indent_pt),
                BlockNode::List { indent_pt, .. } | BlockNode::Enum { indent_pt, .. } => {
                    Some(*indent_pt)
                }
                BlockNode::Table(t) => Some(t.left_indent_pt),
                BlockNode::Container(c) => Some(c.left_indent_pt),
                _ => None,
            };
            if let Some(l) = block_left {
                min_left = Some(min_left.map_or(l, |cur| cur.min(l)));
            }
        }
        if let Some(shared_left) = min_left
            && shared_left >= 1.0
            && shared_left >= cell.inset.left - 1.5
        {
            let deduct = cell.inset.left.min(shared_left);
            for block in &mut cell.blocks {
                match block {
                    BlockNode::Paragraph { style, .. } => {
                        style.left_indent_pt = (style.left_indent_pt - deduct).max(0.0);
                    }
                    BlockNode::Heading { left_indent_pt, .. } => {
                        *left_indent_pt = (*left_indent_pt - deduct).max(0.0);
                    }
                    BlockNode::List { indent_pt, .. } | BlockNode::Enum { indent_pt, .. } => {
                        *indent_pt = (*indent_pt - deduct).max(0.0);
                    }
                    BlockNode::Table(t) => {
                        t.left_indent_pt = (t.left_indent_pt - deduct).max(0.0);
                    }
                    BlockNode::Container(c) => {
                        c.left_indent_pt = (c.left_indent_pt - deduct).max(0.0);
                    }
                    _ => {}
                }
            }
        }
    }

    if cell.inset.right >= 1.0 {
        let mut min_right: Option<f64> = None;
        for block in &cell.blocks {
            if let BlockNode::Paragraph { style, .. } = block {
                min_right = Some(min_right.map_or(style.right_indent_pt, |cur| {
                    cur.min(style.right_indent_pt)
                }));
            }
        }
        if let Some(shared_right) = min_right
            && shared_right >= 1.0
            && shared_right >= cell.inset.right - 1.5
        {
            let deduct = cell.inset.right.min(shared_right);
            for block in &mut cell.blocks {
                if let BlockNode::Paragraph { style, .. } = block {
                    style.right_indent_pt = (style.right_indent_pt - deduct).max(0.0);
                }
            }
        }
    }
}

/// Lower semantic [`BlockNode::Container`] nodes into Word 1x1 [`TableKindIr::StyledContainer`] tables.
pub fn lower_containers_in_blocks(blocks: &mut [BlockNode], fallback_width_pt: f64) {
    for block in blocks.iter_mut() {
        if let BlockNode::Container(_) = block {
            let BlockNode::Container(c) = std::mem::replace(block, BlockNode::PageBreak) else {
                unreachable!()
            };
            *block = BlockNode::Table(lower_container_to_table(c, fallback_width_pt));
        }
    }
}

/// Merge adjacent lowered 1-column [`TableKindIr::StyledContainer`] tables into a single `<w:tbl>`.
pub(crate) fn merge_split_styled_containers(blocks: &mut Vec<BlockNode>) {
    let mut i = 1;
    while i < blocks.len() {
        let merge_mode = match (&blocks[i - 1], &blocks[i]) {
            (BlockNode::Table(a), BlockNode::Table(b))
                if a.kind == TableKindIr::StyledContainer
                    && b.kind == TableKindIr::StyledContainer
                    && (1..=2).contains(&a.rows.len())
                    && b.rows.len() == 1
                    && a.rows.iter().all(|r| r.cells.len() == 1)
                    && b.rows[0].cells.len() == 1 =>
            {
                let a_last = &a.rows.last().unwrap().cells[0];
                let b_cell = &b.rows[0].cells[0];
                if a_last.fill == b_cell.fill && a_last.borders == b_cell.borders {
                    Some(true)
                } else if a.rows.len() == 1
                    && a_last.borders.left == b_cell.borders.left
                    && a_last.borders.right == b_cell.borders.right
                    && a_last.blocks.len() == 1
                    && matches!(b_cell.blocks.first(), Some(BlockNode::CodeBlock { .. }))
                {
                    Some(false)
                } else {
                    None
                }
            }
            _ => None,
        };
        let Some(append_into_last_row) = merge_mode else {
            i += 1;
            continue;
        };

        let BlockNode::Table(mut b) = blocks.remove(i) else {
            unreachable!()
        };
        if let BlockNode::Table(a) = &mut blocks[i - 1] {
            if !append_into_last_row {
                let mut body_row = b.rows.remove(0);
                body_row.cells[0].y = 1;
                a.rows.push(body_row);
                a.row_heights_pt.push(0.0);
                continue;
            }
            let b_blocks = std::mem::take(&mut b.rows[0].cells[0].blocks);
            let a_blocks = &mut a.rows.last_mut().unwrap().cells[0].blocks;
            merge_styled_container_child_blocks(a_blocks, b_blocks);
        }
    }
}

fn merge_styled_container_child_blocks(
    a_blocks: &mut Vec<BlockNode>,
    mut b_blocks: Vec<BlockNode>,
) {
    if !b_blocks.is_empty() {
        if let (
            Some(BlockNode::Enum {
                items: a_items,
                level: a_lvl,
                ..
            }),
            Some(BlockNode::Enum { level: b_lvl, .. }),
        ) = (a_blocks.last_mut(), b_blocks.first())
            && *a_lvl == *b_lvl
        {
            if let BlockNode::Enum { items: b_items, .. } = b_blocks.remove(0) {
                a_items.extend(b_items);
            }
        } else if let (
            Some(BlockNode::List {
                items: a_items,
                level: a_lvl,
                ..
            }),
            Some(BlockNode::List { level: b_lvl, .. }),
        ) = (a_blocks.last_mut(), b_blocks.first())
            && *a_lvl == *b_lvl
        {
            if let BlockNode::List { items: b_items, .. } = b_blocks.remove(0) {
                a_items.extend(b_items);
            }
        } else if let (
            Some(BlockNode::CodeBlock {
                lines: a_lines,
                fill: a_fill,
                stroke: a_stroke,
                ..
            }),
            Some(BlockNode::CodeBlock {
                fill: b_fill,
                stroke: b_stroke,
                ..
            }),
        ) = (a_blocks.last_mut(), b_blocks.first())
            && *a_fill == *b_fill
            && *a_stroke == *b_stroke
        {
            if let BlockNode::CodeBlock { lines: b_lines, .. } = b_blocks.remove(0) {
                a_lines.extend(b_lines);
            }
        }
    }
    a_blocks.extend(b_blocks);
}

fn lower_container_to_table(mut c: ContainerIr, fallback_width_pt: f64) -> TableIr {
    if !c.breakable {
        let len = c.body.len();
        for (idx, child) in c.body.iter_mut().enumerate() {
            if let BlockNode::Paragraph { style, .. } = child {
                style.breakable = false;
                if idx + 1 < len {
                    style.sticky = true;
                }
            }
        }
    }
    if c.sticky
        && let Some(BlockNode::Paragraph { style, .. }) = c.body.last_mut()
    {
        style.sticky = true;
    }
    let width_pt = c.width_pt.unwrap_or(fallback_width_pt).max(36.0);
    TableIr {
        id: c.id,
        kind: TableKindIr::StyledContainer,
        cols: vec![TableColTrackIr::Fixed { width_pt }],
        row_heights_pt: vec![0.0],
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
                fill: c.style.fill,
                borders: c.style.borders,
                inset: c.style.inset,
                halign: c.align,
                valign: VAlignIr::Top,
                is_header_cell: false,
                blocks: c.body,
            }],
        }],
        align: c.align,
        left_indent_pt: c.left_indent_pt,
        summary: None,
    }
}
