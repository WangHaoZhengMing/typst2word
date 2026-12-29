//! Word can repeat only a contiguous prefix of a table. Start a new native
//! table for a later header group. Repeated footers and nested headings can
//! also require a physical boundary at each measured source page.
use ir::{BlockNode, DocumentIr, TableIr, TableKindIr, TableRowIr};

pub(crate) fn split_repeating_tables(blocks: &mut Vec<BlockNode>, ir: &DocumentIr) {
    let mut idx = 0;
    while idx < blocks.len() {
        if let BlockNode::Table(table) = &blocks[idx]
            && table.kind == TableKindIr::SemanticTable
            && let Some(parts) = split(table, ir)
        {
            let count = parts.len();
            blocks.splice(idx..=idx, parts);
            idx += count;
        } else {
            idx += 1;
        }
    }
}

fn split(table: &TableIr, ir: &DocumentIr) -> Option<Vec<BlockNode>> {
    let end = table.rows.len().checked_sub(table.footer_rows)?;
    let layout = ir.layout(table.id)?;
    let repetition = layout.table_repetition.as_deref()?;
    let starts = &repetition.page_starts;
    let groups = &repetition.header_levels;
    let mut boundaries = vec![0];
    let mut span_end = 0;
    for (y, row) in table.rows.iter().take(end).enumerate() {
        if y > 0
            && y >= span_end
            && (starts.binary_search(&y).is_ok()
                || (groups.binary_search_by_key(&y, |&(first, _)| first).is_ok()
                    && !(row.is_header && table.rows[y - 1].is_header)))
        {
            boundaries.push(y);
        }
        for cell in &row.cells {
            span_end = span_end.max(y + cell.rowspan);
        }
    }
    if boundaries.len() == 1 {
        return None;
    }
    boundaries.push(end);
    let mut result = Vec::new();
    let mut active_headers: Vec<(u32, std::ops::Range<usize>)> = Vec::new();
    let mut group_index = 0;
    let mut repeated_headers = 0;
    for pair in boundaries.windows(2) {
        let (start, stop) = (pair[0], pair[1]);
        let page_start = starts.binary_search(&start).is_ok();
        if page_start {
            result.push(BlockNode::PageBreak);
        }
        // A header, including one with repeat: false, retires its peers and
        // children. Keep ancestors when the new header belongs to a deeper level.
        while let Some(&(first, level)) = groups.get(group_index)
            && first < stop
        {
            group_index += 1;
            active_headers.retain(|(parent, _)| *parent < level);
            if table.rows[first].is_header {
                let limit = groups.get(group_index).map_or(stop, |g| g.0.min(stop));
                let len = table.rows[first..limit]
                    .iter()
                    .take_while(|r| r.is_header)
                    .count();
                active_headers.push((level, first..first + len));
            }
        }
        let mut part = TableIr {
            id: table.id,
            kind: table.kind,
            cols: table.cols.clone(),
            rows: Vec::new(),
            header_rows: 0,
            footer_rows: 0,
            row_heights_pt: Vec::new(),
            align: table.align,
            left_indent_pt: table.left_indent_pt,
            summary: table.summary.clone(),
        };
        let mut append = |index: usize, repeated: bool| {
            let mut row = table.rows[index].clone();
            if repeated {
                remove_duplicate_anchors(&mut row);
            }
            for cell in &mut row.cells {
                cell.y = part.rows.len();
            }
            part.row_heights_pt
                .push(table.row_heights_pt.get(index).copied().unwrap_or_default());
            part.rows.push(row);
        };
        if page_start {
            for (_, rows) in &active_headers {
                for y in rows.clone().take_while(|&y| y < start) {
                    append(y, true);
                }
            }
        }
        for y in start..stop {
            append(y, false);
        }
        if stop == end || (repetition.repeat_footer && starts.binary_search(&stop).is_ok()) {
            for y in end..table.rows.len() {
                append(y, stop != end);
            }
            part.footer_rows = table.footer_rows;
        }
        part.header_rows = part.rows.iter().take_while(|row| row.is_header).count();
        let page = starts.partition_point(|&bound| bound <= start);
        if !starts.is_empty()
            && let Some(fragment) = layout.fragments.get(page)
        {
            let first = page.checked_sub(1).map_or(0, |i| starts[i]);
            let last = starts.get(page).copied().unwrap_or(end);
            if start == first {
                repeated_headers = part.rows.len() - (stop - start) - part.footer_rows;
            }
            let footers = if repetition.repeat_footer || last == end {
                table.footer_rows
            } else {
                0
            };
            let pitch = fragment.height_pt / (last - first + repeated_headers + footers) as f64;
            fit_repeated_rows(&mut part, pitch);
        }
        result.push(BlockNode::Table(part));
    }
    Some(result)
}

// Budget for a normal line plus its border on simple text rows. Limit only
// padding so taller content and subsequent edits can still expand the row.
fn fit_repeated_rows(part: &mut TableIr, pitch: f64) {
    for cell in part.rows.iter_mut().flat_map(|row| &mut row.cells) {
        if let [BlockNode::Paragraph { style, .. }] = cell.blocks.as_slice()
            && let Some(size) = style.resolved_font_size_pt
            && style.explicit_top_edge_pt.is_none()
        {
            let top = (pitch - 1.3 * size - 1.0).max(0.0);
            cell.inset.top = cell.inset.top.min(top);
        }
    }
}

fn remove_duplicate_anchors(row: &mut TableRowIr) {
    for cell in &mut row.cells {
        ir::visit_block_list_mut(&mut cell.blocks, &mut |blocks| {
            for block in blocks {
                match block {
                    BlockNode::Paragraph {
                        content, bookmark, ..
                    }
                    | BlockNode::Heading {
                        content, bookmark, ..
                    } => {
                        *bookmark = None;
                        content.retain(|n| !matches!(n, ir::InlineNode::Bookmark(_)));
                    }
                    BlockNode::Figure { bookmark, .. } => *bookmark = None,
                    BlockNode::EquationBlock(eq) => eq.bookmark = None,
                    _ => {}
                }
            }
        });
    }
}
