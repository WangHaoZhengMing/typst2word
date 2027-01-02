//! Preserve a block's requested extent without fixing the height of its text.
//! A Word row cannot describe an arbitrarily tall, multi-page frame. Keep
//! the body flowing and bound only an independently positionable last page.

use std::collections::BTreeMap;

use crate::{SolvedNodeLayout, pt_to_dxa};
use ir::{BlockNode, ContainerIr, DocumentIr, NodeId, TableCellIr, TableIr, TableRowIr};

pub(super) struct FrameHeight {
    min_pt: f64,
    last_page: Option<usize>,
    fill_bottom_pt: Option<f64>,
    bottom_inset_pt: f64,
}

impl FrameHeight {
    pub(super) fn resolve(
        frame: &ContainerIr,
        ir: Option<&DocumentIr>,
        at_end: bool,
    ) -> Option<Self> {
        let fills = frame.trailing_space_fr.is_some_and(|fr| fr > 0.0);
        if !fills && frame.explicit_height_pt.is_none() {
            return None;
        }
        let fragments = ir
            .and_then(|doc| doc.layout(frame.id))
            .map(|l| &l.fragments);
        let (target, last_page) = match fragments.map(Vec::as_slice) {
            Some([first, .., last]) if last.page_idx > first.page_idx => {
                (last.height_pt, Some(last.page_idx))
            }
            Some([only]) if fills => (only.height_pt, None),
            _ => (frame.explicit_height_pt?, None),
        };
        // The final paragraph mark and the two outside strokes must fit
        // within the page too. Word accepts at most 22 inches per row.
        let borders = &frame.style.borders;
        let stroke_pt: f64 = borders
            .top
            .iter()
            .chain(&borders.bottom)
            .map(|s| s.thickness_pt)
            .sum();
        let end_mark = if fills && at_end { 1.0 } else { 0.0 };
        let min_pt = (target - stroke_pt - end_mark).min(22.0 * 72.0);
        let fill_bottom_pt = fragments
            .and_then(|fs| fs.last())
            .filter(|_| fills)
            .map(|f| f.bottom_y_pt() - end_mark);
        (min_pt > 0.5).then_some(Self {
            min_pt,
            last_page,
            fill_bottom_pt,
            bottom_inset_pt: frame.style.inset.bottom,
        })
    }

    pub(super) fn apply(
        self,
        table: &mut TableIr,
        ir: Option<&DocumentIr>,
        solved: &mut BTreeMap<NodeId, SolvedNodeLayout>,
    ) {
        let [row] = table.rows.as_mut_slice() else {
            // Multiple rows already model separate source rules. Assigning
            // the full frame height to one of them double-counts the rest.
            return;
        };
        if let Some(page) = self.last_page {
            let cell = &mut row.cells[0];
            let Some(ir) = ir else { return };
            let Some(blocks) = split_at_page(&mut cell.blocks, ir, page) else {
                if let Some(bottom) = self.fill_bottom_pt
                    && let Some((id, gap)) = resumed_tail_space(cell, ir, page, bottom)
                {
                    solved.entry(id).or_default().after_dxa = Some(pt_to_dxa(gap));
                }
                return;
            };
            let body = std::mem::take(&mut cell.blocks);
            let mut tail = cell.clone();
            cell.blocks = body;
            tail.y = 1;
            // A detached tail does not need the clearance at continuation
            // page breaks that may have been added to the flowing body.
            tail.inset.bottom = self.bottom_inset_pt;
            tail.blocks = blocks;
            table.rows.push(TableRowIr {
                height_pt: Some(self.min_pt),
                is_header: false,
                is_footer: false,
                cells: vec![tail],
            });
            table.row_heights_pt.push(self.min_pt);
        } else {
            if let (Some(ir), [cell]) = (ir, row.cells.as_mut_slice()) {
                fit_first_baseline(cell, ir);
            }
            row.height_pt = Some(self.min_pt);
            table.row_heights_pt[0] = self.min_pt;
        }
    }
}

/// Use the actual ascender to position the first line of a top-aligned,
/// sized text box. The table border also occupies part of the top inset.
fn fit_first_baseline(cell: &mut TableCellIr, ir: &DocumentIr) {
    use crate::objects::paragraph::{content_has_cjk_chars, line_box_font};
    let Some(BlockNode::Paragraph { content, style, .. }) = cell.blocks.first() else {
        return;
    };
    let Some(edge) = style.explicit_top_edge_pt else {
        return;
    };
    if cell.inset.top <= 0.0 || style.exact_line_height_pt.is_some() || content.is_empty() {
        return;
    }
    let (font, size) = line_box_font(content, &ir.font_metrics);
    let metrics = crate::FontMetricsResolver::new(&ir.font_metrics);
    let (ascent, _, _) =
        metrics.word_line_ascent_descent_total_pt(font, size, content_has_cjk_chars(content), 240);
    let border = cell.borders.top.as_ref().map_or(0.0, |s| s.thickness_pt);
    cell.inset.top = (cell.inset.top + edge - ascent - border).max(0.0);
}

/// The final page starts mid-paragraph. Setting a minimum height on the
/// whole row would push the frame away from its title. Only the fractional
/// space after the last measured flow box belongs in the last paragraph.
fn resumed_tail_space(
    cell: &TableCellIr,
    ir: &DocumentIr,
    page: usize,
    bottom: f64,
) -> Option<(NodeId, f64)> {
    let BlockNode::Paragraph { id, style, .. } = cell.blocks.last()? else {
        return None;
    };
    let layout = ir.layout(*id)?;
    let (p, end) = layout.flow.as_ref()?.self_span.end_page_and_bottom_y()?;
    // Relative Word line boxes depend on the installed fonts. A fixed
    // trailing gap there could carry a whole paragraph to an extra page.
    let gap = bottom - end - cell.inset.bottom;
    (p == page && style.exact_line_height_pt.is_some() && gap > 0.0).then_some((*id, gap))
}

/// Never cut text at an estimated character offset. A page starting in
/// the middle of a paragraph needs Word's native line breaking instead.
fn split_at_page(
    blocks: &mut Vec<BlockNode>,
    ir: &DocumentIr,
    page: usize,
) -> Option<Vec<BlockNode>> {
    let span = |b: &BlockNode| ir.layout(b.node_id()).map(|l| l.span);
    let starts_here = |b: &BlockNode| {
        span(b)
            .and_then(|s| s.start_page_and_top_y())
            .is_some_and(|(p, _)| p == page)
    };
    for i in 0..blocks.len() {
        if starts_here(&blocks[i]) {
            return (i > 0).then(|| blocks.split_off(i));
        }
        // Normalization can legitimately rejoin a list across a page
        // boundary. Retain its numbering and measured marker column.
        let continuation = match &mut blocks[i] {
            BlockNode::Enum {
                items,
                level,
                tight,
                spacing_pt,
                indent_pt,
                hanging_pt,
                ..
            } => items
                .iter()
                .position(|item| item.blocks.first().is_some_and(starts_here))
                .filter(|&n| n > 0)
                .map(|n| BlockNode::Enum {
                    id: NodeId::UNSET,
                    items: items.split_off(n),
                    level: *level,
                    tight: *tight,
                    spacing_pt: *spacing_pt,
                    indent_pt: *indent_pt,
                    hanging_pt: *hanging_pt,
                }),
            BlockNode::List {
                items,
                level,
                tight,
                spacing_pt,
                indent_pt,
                hanging_pt,
                ..
            } => items
                .iter()
                .position(|item| item.blocks.first().is_some_and(starts_here))
                .filter(|&n| n > 0)
                .map(|n| BlockNode::List {
                    id: NodeId::UNSET,
                    items: items.split_off(n),
                    level: *level,
                    tight: *tight,
                    spacing_pt: *spacing_pt,
                    indent_pt: *indent_pt,
                    hanging_pt: *hanging_pt,
                }),
            _ => None,
        };
        if let Some(continuation) = continuation {
            let mut tail = vec![continuation];
            tail.extend(blocks.drain(i + 1..));
            return Some(tail);
        }
        if span(&blocks[i])
            .and_then(|s| s.end_page_and_bottom_y())
            .is_some_and(|(p, _)| p >= page)
        {
            return None;
        }
    }
    None
}
