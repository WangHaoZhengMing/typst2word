//! Dedicated solver and lowering pass for `TableKindIr::StyledContainer` (1x1 decorative boxes,
//! promoted partial-border inline `#box(...)` containers, and split showybox headers/bodies).

use std::collections::BTreeMap;

use ir::{
    BlockLayoutSpanIr, BlockNode, ContainerIr, ContainerStyleIr, DocumentIr, InlineNode,
    NextBlockKindIr, NodeId, TableCellIr, TableColTrackIr, TableIr, TableKindIr, TableRowIr,
    VAlignIr,
};

use crate::document::SolvedNodeLayout;
use crate::units::pt_to_dxa;

/// Resolve pagination before lowering loses the frame's explicit breakability.
pub(crate) fn solve_frame_flow(
    frame: &mut ContainerIr,
    ir: &DocumentIr,
    solved: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) {
    if !frame.breakable || !frame.style.borders.has_any() || frame.body.len() < 2 {
        return;
    }
    let Some(BlockNode::Heading { id, box_style, .. }) = frame.body.first() else {
        return;
    };
    let span = ir.layout(frame.id).map(|l| l.span);
    let ruled = box_style
        .as_ref()
        .is_some_and(|s| s.borders.bottom.is_some());
    if id.is_unset() || (!ruled && !matches!(span, Some(BlockLayoutSpanIr::MultiPage { .. }))) {
        return;
    }

    // Word can push the entire row to a fresh page when its first paragraph
    // inherits keepNext from HeadingN, even if the row allows splitting.
    let heading = solved.entry(*id).or_default();
    heading.flow_frame_heading = true;
    if let (Some((page, top)), Some((p, y))) = (
        span.and_then(|s| s.start_page_and_top_y()),
        ir.layout(*id).and_then(|l| l.span.start_page_and_top_y()),
    ) && p == page
        && y >= top
    {
        heading.before_dxa = Some(pt_to_dxa((y - top - frame.style.inset.top).max(0.0)));
    }

    // The source measures paragraph insets from the frame edge. A Word
    // cell starts inside the stroke even when its padding is zero.
    let edge = |stroke: &Option<ir::StrokeIr>, inset: f64| {
        (stroke.as_ref().map_or(0.0, |s| s.thickness_pt) - inset).max(0.0)
    };
    let left = edge(&frame.style.borders.left, frame.style.inset.left);
    let right = edge(&frame.style.borders.right, frame.style.inset.right);
    for block in &mut frame.body {
        match block {
            BlockNode::Paragraph { id, style, .. } if style.justify => {
                // Opening punctuation can extend into the first-line indent.
                // Preserve the measured overhang without moving the whole paragraph.
                if let Some(layout) = ir.layout(*id)
                    && let [Some(first), Some(second), ..] = layout.line_origins.as_slice()
                    && first.text.starts_with(crate::linebreak::is_cjk_left_half_space_punct)
                    && style.first_line_indent_pt > 0.0
                {
                    let indent = (f64::from(first.first_x_centipt) - f64::from(second.first_x_centipt)) / 100.0;
                    let overhang = style.first_line_indent_pt - indent;
                    let em = style.resolved_font_size_pt.unwrap_or(11.0);
                    if indent >= 0.0 && overhang > 0.0 && overhang <= em * 0.55 {
                        style.first_line_indent_pt = indent;
                    }
                }
                style.left_indent_pt -= left.min(style.left_indent_pt.max(0.0));
                style.right_indent_pt -= right.min(style.right_indent_pt.max(0.0));
            }
            BlockNode::Heading { id, left_indent_pt, align: ir::HAlignIr::Left, .. } => {
                if let Some(layout) = ir.layout(*id)
                    && let Some(Some(line)) = layout.line_origins.first()
                    && let Some(parent) = ir.layout(frame.id).and_then(|l| l.fragments.first())
                {
                    let inset = f64::from(line.first_x_centipt) / 100.0 - parent.x_pt;
                    if inset > 0.0 && inset <= 36.0 {
                        *left_indent_pt = (inset - left).max(0.0);
                    }
                }
            }
            BlockNode::Enum { indent_pt, .. } | BlockNode::List { indent_pt, .. } => {
                *indent_pt -= left.min(indent_pt.max(0.0));
            }
            _ => {}
        }
    }
    solve_frame_text(&mut frame.body, ir);
    if frame.style.inset.bottom == 0.0
        && matches!(span, Some(BlockLayoutSpanIr::MultiPage { .. }))
        && let Some(bottom) = crate::pipeline::flow_spacing::split_frame_bottom_inset(frame, ir, solved)
    {
        frame.style.inset.bottom = bottom;
    }
}

fn solve_frame_text(blocks: &mut [BlockNode], ir: &DocumentIr) {
    for block in blocks {
        let BlockNode::Paragraph { id, style, .. } = block else {
            match block {
                BlockNode::Enum { items, .. } => {
                    for item in items {
                        solve_frame_text(&mut item.blocks, ir);
                    }
                }
                BlockNode::List { items, .. } => {
                    for item in items {
                        solve_frame_text(&mut item.blocks, ir);
                    }
                }
                _ => {}
            }
            continue;
        };
        let Some(layout) = ir.layout(*id) else {
            continue;
        };
        // A physical page group may have inferred keepLines for a paragraph
        // that Typst actually split. Preserve indivisible blocks such as signatures.
        let split = matches!(layout.span, BlockLayoutSpanIr::MultiPage { .. });
        if split {
            style.breakable = true;
        }
        // Relative line spacing accumulates font-dependent drift in a full-page
        // frame. Only use a measured, uniform grid with room for the glyphs.
        if style.explicit_top_edge_pt.is_some()
            && let Some(lines) = layout.paragraph_lines
            && !lines.has_tall_inline_object
            && let (Some(step), Some(size)) =
                (lines.uniform_baseline_step_pt, style.resolved_font_size_pt)
            && step >= size * 1.2
        {
            style.exact_line_height_pt = Some(step);
            // The page fragment's bottom inset and group-tail spacing do not
            // belong between the resumed paragraph and its next sibling.
            if split
                && let Some(flow) = &layout.flow
                && flow.in_multi_block_group_tail
                && let Some(next) = flow.next
                && next.kind == NextBlockKindIr::Paragraph
                && let (Some((page, bottom)), Some((p, top))) = (
                    layout.span.end_page_and_bottom_y(),
                    next.span.start_page_and_top_y(),
                )
                && page == p
                && top >= bottom
            {
                style.space_after_pt = (top - bottom - (step - size)).max(0.0);
            }
        }
    }
}

pub(super) fn solve_styled_container(tbl: &mut TableIr, ir: &DocumentIr) {
    let framed = tbl.rows.iter().flat_map(|r| &r.cells).any(|cell| {
        let b = &cell.borders;
        b.top.iter().chain(&b.bottom).any(|s| s.double)
    });
    for row in &mut tbl.rows {
        for cell in &mut row.cells {
            deduplicate_styled_container_cell_indents(cell);
            if framed {
                solve_frame_paragraphs(&mut cell.blocks, ir);
            } else if let [BlockNode::Paragraph { id, style, .. }] = cell.blocks.as_mut_slice()
                && let Some(layout) = ir.layout(*id)
                && layout.fragments.len() >= 3
                && let Some(lines) = layout.paragraph_lines
                && !lines.has_tall_inline_object
                && let (Some(step), Some(size)) =
                    (lines.uniform_baseline_step_pt, style.resolved_font_size_pt)
            {
                // In a continuous multi-page row Word charges both cell
                // margins at each page edge. Budget for them on full pages.
                let height = layout
                    .fragments
                    .iter()
                    .map(|f| f.height_pt)
                    .fold(0.0, f64::max);
                let count = (height / step).ceil();
                let borders: f64 = cell
                    .borders
                    .top
                    .iter()
                    .chain(&cell.borders.bottom)
                    .map(|edge| edge.thickness_pt)
                    .sum();
                let pitch = (height - cell.inset.top - cell.inset.bottom - borders) / count;
                if pitch >= size * 1.2 && pitch < step {
                    style.exact_line_height_pt = Some(pitch);
                }
            }
        }
    }
}

/// Use the measured line grid for explicitly sized text boxes. Relative Word
/// line spacing varies with the fonts used by each line and accumulates drift
/// over a long row. Preserve deliberate vertical gaps between the line boxes.
fn solve_frame_paragraphs(blocks: &mut Vec<BlockNode>, ir: &DocumentIr) {
    let mut previous = None;
    for block in blocks.iter_mut() {
        let prev = previous.take();
        let BlockNode::Paragraph { id, style, .. } = block else {
            continue;
        };
        let Some(layout) = ir.layout(*id) else {
            continue;
        };
        let (Some(top), Some(lines)) = (style.explicit_top_edge_pt, layout.paragraph_lines) else {
            continue;
        };
        let Some(step) = lines.uniform_baseline_step_pt else {
            continue;
        };
        if lines.has_tall_inline_object
            || style.resolved_par_leading_pt != Some(0.0)
            || style.resolved_par_spacing_pt != Some(0.0)
            || step < style.resolved_font_size_pt.unwrap_or(0.0) * 1.2
        {
            continue;
        }
        style.exact_line_height_pt = Some(step);
        if let Some((page, bottom)) = prev
            && layout
                .span
                .start_page_and_top_y()
                .is_some_and(|(p, _)| p == page)
        {
            let gap: f64 = lines.first_baseline_y_pt - top - bottom;
            if gap > 0.1 {
                style.space_before_pt = gap;
            }
        }
        previous = layout
            .span
            .end_page_and_bottom_y()
            .map(|(p, _)| (p, lines.last_baseline_y_pt - top + step));
    }

    let Some((first, last)) = blocks.first().zip(blocks.last()) else {
        return;
    };
    let start = ir
        .layout(first.node_id())
        .and_then(|l| l.span.start_page_and_top_y());
    let end = ir
        .layout(last.node_id())
        .and_then(|l| l.span.end_page_and_bottom_y());
    if !matches!((start, end), (Some((a, _)), Some((b, _))) if b > a) {
        return;
    }
    // A keep-next on the first paragraph can move the entire multi-page row
    // away from its caption. Later headings retain their own keep-next.
    if let Some(BlockNode::Paragraph { style, .. }) = blocks.first_mut()
        && style.exact_line_height_pt.is_some()
        && style.breakable
    {
        style.sticky = false;
    }
    // A final empty line used to fill the remainder of the last page must not
    // generate an otherwise empty continuation page after Word reflows the text.
    if let [
        ..,
        BlockNode::Paragraph { style: text, .. },
        BlockNode::Paragraph {
            style: blank,
            content,
            bookmark: None,
            ..
        },
    ] = blocks.as_slice()
        && content.is_empty()
        && blank.breakable
        && blank.resolved_font_size_pt.is_none()
        && let (Some(step), Some(height)) = (text.exact_line_height_pt, blank.line_spacing_pt)
        && height + blank.space_after_pt <= step + 0.1
    {
        blocks.pop();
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
            explicit_height_pt: None,
            trailing_space_fr: None,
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

/// Lower semantic [`BlockNode::Container`] nodes into single-column [`TableKindIr::StyledContainer`] tables.
pub fn lower_containers_in_blocks(blocks: &mut [BlockNode], fallback_width_pt: f64) {
    lower_containers_with_layout(blocks, fallback_width_pt, None, &mut BTreeMap::new());
}

pub(crate) fn lower_containers_with_layout(
    blocks: &mut [BlockNode],
    fallback_width_pt: f64,
    ir: Option<&DocumentIr>,
    solved: &mut BTreeMap<NodeId, SolvedNodeLayout>,
) {
    let len = blocks.len();
    for (i, block) in blocks.iter_mut().enumerate() {
        if let BlockNode::Container(_) = block {
            let BlockNode::Container(mut c) = std::mem::replace(block, BlockNode::PageBreak) else {
                unreachable!()
            };
            let height = super::frame_height::FrameHeight::resolve(&c, ir, i + 1 == len);
            if let Some(ir) = ir {
                solve_frame_flow(&mut c, ir, solved);
            }
            let mut table = lower_container_to_table(c, fallback_width_pt);
            if let Some(height) = height {
                height.apply(&mut table, ir, solved);
            }
            *block = BlockNode::Table(table);
        }
    }
}

/// Merge adjacent lowered 1-column [`TableKindIr::StyledContainer`] tables into a single `<w:tbl>`.
pub(crate) fn merge_split_styled_containers(blocks: &mut Vec<BlockNode>, ir: &DocumentIr) {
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
                // Equal decoration alone does not imply a split. In particular, never
                // undo the extractor's decision to keep two different block tags.
                let loc = |id| ir.origin(id).and_then(|o| o.typst_location);
                if loc(a.id).is_some()
                    && loc(a.id) == loc(b.id)
                    && a_last.fill == b_cell.fill
                    && a_last.borders == b_cell.borders
                {
                    Some(true)
                } else if a.rows.len() == 1
                    && a_last.borders.left == b_cell.borders.left
                    && a_last.borders.right == b_cell.borders.right
                    && a_last.blocks.len() == 1
                    && (matches!(b_cell.blocks.first(), Some(BlockNode::CodeBlock { .. }))
                        || (a_last.borders.left.is_some()
                            && a_last.borders.right.is_some()
                            && a_last.borders.bottom.is_none()
                            && b_cell.borders.top.is_some()
                            && a_last.borders.top.as_ref().is_some_and(|s| s.double)
                            && a_last.borders.top == b_cell.borders.bottom
                            && a.align == b.align
                            && (a.left_indent_pt - b.left_indent_pt).abs() < 0.1
                            && (a.total_width_pt() - b.total_width_pt()).abs() < 0.1))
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
                let header = &mut a.rows[0].cells[0];
                if header.borders.bottom.is_none()
                    && header.borders.top.as_ref().is_some_and(|s| s.double)
                {
                    header.borders.bottom = body_row.cells[0].borders.top.clone();
                }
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
    let mut cell = TableCellIr {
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
        blocks: Vec::new(),
    };
    let row = |cell| TableRowIr {
        height_pt: None,
        is_header: false,
        is_footer: false,
        cells: vec![cell],
    };
    // A divider reaching both side borders belongs on the shared edge of
    // adjacent rows. A paragraph drawing would start inside the cell padding.
    let mut rows = Vec::new();
    let mut body = c.body.into_iter().peekable();
    while let Some(block) = body.next() {
        if let BlockNode::HorizontalRule {
            length_pt,
            stroke,
            left_indent_pt,
            ..
        } = &block
            && let (Some(left), Some(right)) = (&cell.borders.left, &cell.borders.right)
            && left_indent_pt.abs() < 0.1
            && (width_pt - length_pt).abs() <= left.thickness_pt + right.thickness_pt + 0.1
            && !cell.blocks.is_empty()
            && body.peek().is_some()
        {
            let blocks = std::mem::take(&mut cell.blocks);
            let mut prev = cell.clone();
            prev.blocks = blocks;
            prev.borders.bottom = Some(stroke.clone());
            prev.inset.bottom = 0.0;
            rows.push(row(prev));
            cell.y = rows.len();
            cell.borders.top = Some(stroke.clone());
            cell.inset.top = 0.0;
        } else {
            cell.blocks.push(block);
        }
    }
    rows.push(row(cell));
    TableIr {
        id: c.id,
        kind: TableKindIr::StyledContainer,
        cols: vec![TableColTrackIr::Fixed { width_pt }],
        row_heights_pt: vec![0.0; rows.len()],
        header_rows: 0,
        footer_rows: 0,
        rows,
        align: c.align,
        left_indent_pt: c.left_indent_pt,
        summary: None,
    }
}
