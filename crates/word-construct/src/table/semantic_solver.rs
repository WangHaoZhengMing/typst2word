//! Dedicated solver for `TableKindIr::SemanticTable` (data & three-line tables),
//! plus the shared single-line Word advance width guard against fullwidth punctuation wrapping.

use ir::{BlockNode, DocumentIr, InlineNode, TableCellIr, TableColTrackIr, TableIr, TableKindIr};

/// Solve `SemanticTable` Word layout adjustments, preserving Typst's solved column tracks
/// unless Word's single-line advance estimate genuinely exceeds a track's inner width.
pub(super) fn solve_semantic_table(tbl: &mut TableIr, ir: &DocumentIr, avail_content_w_pt: f64) {
    ensure_single_line_cell_word_widths(tbl, ir, avail_content_w_pt);
}

/// Enforce Word single-line width floor for narrow single-line columns whose Word advance
/// (e.g. `1.0em` fullwidth CJK punctuation vs Typst's `0.5em`) exceeds their current column width.
pub(super) fn ensure_single_line_cell_word_widths(
    tbl: &mut TableIr,
    ir: &DocumentIr,
    avail_content_w_pt: f64,
) {
    if tbl.kind == TableKindIr::StyledContainer || tbl.cols.is_empty() {
        return;
    }
    let n = tbl.cols.len();
    let num_rows = tbl.rows.len();
    let metrics = crate::WordFontMetricsProvider::new();

    let mut required_w = vec![0.0_f64; n];
    let mut has_multiline = vec![false; n];
    let mut is_empty_spacer = vec![true; n];

    for (row_idx, row) in tbl.rows.iter().enumerate() {
        for cell in &row.cells {
            if cell.x >= n {
                continue;
            }
            if !cell.blocks.is_empty() || cell.fill.is_some() || cell.borders.has_any() {
                for slot in is_empty_spacer
                    .iter_mut()
                    .take((cell.x + cell.colspan.max(1)).min(n))
                    .skip(cell.x)
                {
                    *slot = false;
                }
            }
            if cell.colspan != 1 {
                continue;
            }
            if !is_single_line_cell(cell, ir) {
                if !cell.blocks.is_empty() {
                    has_multiline[cell.x] = true;
                }
                continue;
            }
            let Some((word_w_pt, typst_w_pt)) =
                estimate_single_line_cell_word_width_pt(cell, ir, &metrics)
            else {
                continue;
            };
            let text_w_pt = word_w_pt.max(typst_w_pt);
            let cell_role = super::resolve_table_cell_role(tbl.kind, &cell.blocks);
            let margins = crate::WordCellMarginsDxa::solve_for_row(
                cell.inset.top,
                cell.inset.bottom,
                cell.inset.left,
                cell.inset.right,
                cell_role,
                false,
                row_idx + 1 == num_rows,
            );
            let horiz_mar_pt = (margins.left_dxa + margins.right_dxa) as f64 / 20.0;
            let has_cjk_or_bold = match &cell.blocks[0] {
                BlockNode::Paragraph { content, .. } | BlockNode::Heading { content, .. } => {
                    content.iter().any(|inl| match inl {
                        InlineNode::Text(r) => {
                            r.bold || r.text.chars().any(ir::is_cjk_char)
                        }
                        InlineNode::HorizontalSpace { .. } => true,
                        _ => false,
                    })
                }
                _ => false,
            };
            let dom_sz = match &cell.blocks[0] {
                BlockNode::Paragraph { content, style, .. } => {
                    ir::dominant_inline_font_size_pt(content, style.resolved_font_size_pt.unwrap_or(11.0))
                }
                BlockNode::Heading { content, .. } => {
                    ir::dominant_inline_font_size_pt(content, 11.0)
                }
                _ => 11.0,
            };
            let cushion_pt = if tbl.kind == TableKindIr::LayoutGrid && has_cjk_or_bold {
                (dom_sz * 0.35).clamp(3.0, 8.0)
            } else if word_w_pt > typst_w_pt + 0.5 {
                (text_w_pt * 0.02).clamp(2.0, 3.5)
            } else {
                0.5
            };
            required_w[cell.x] = required_w[cell.x].max(text_w_pt + horiz_mar_pt + cushion_pt);
        }
    }

    let max_table_w = (avail_content_w_pt - tbl.left_indent_pt.max(0.0)).max(24.0);
    let mut total_w: f64 = tbl.total_width_pt();

    for col in 0..n {
        let (cur_w, allow_page_slack_growth, max_fixed_grow) = match tbl.cols[col] {
            TableColTrackIr::Auto { width_pt } => (width_pt, true, f64::INFINITY),
            TableColTrackIr::Fixed { width_pt } => {
                if tbl.kind == TableKindIr::LayoutGrid && width_pt <= 130.0 && !has_multiline[col] {
                    (width_pt, true, 12.0)
                } else if tbl.kind == TableKindIr::SemanticTable
                    && width_pt <= 36.0
                    && !has_multiline[col]
                {
                    (width_pt, false, 6.0)
                } else {
                    continue;
                }
            }
            TableColTrackIr::Fraction { width_pt, .. } => (width_pt, false, f64::INFINITY),
        };
        let req_w = required_w[col];
        if req_w <= cur_w + 0.5 {
            continue;
        }
        let mut need = (req_w - cur_w)
            .min((cur_w * 0.45).max(16.0))
            .min(max_fixed_grow);

        if allow_page_slack_growth {
            let page_slack = (max_table_w - total_w).max(0.0);
            if page_slack > 0.5 {
                let grow = need.min(page_slack);
                *tbl.cols[col].width_pt_mut() += grow;
                total_w += grow;
                need -= grow;
            }
        }

        if need > 0.5 && n > 1 {
            let mut donors: Vec<(usize, u8, f64)> = (0..n)
                .filter(|&j| j != col)
                .filter_map(|j| {
                    let (wj, priority) = match tbl.cols[j] {
                        TableColTrackIr::Fraction { width_pt, .. } if is_empty_spacer[j] => {
                            (width_pt, 4)
                        }
                        TableColTrackIr::Auto { width_pt } if is_empty_spacer[j] => (width_pt, 3),
                        TableColTrackIr::Fraction { width_pt, .. } => (width_pt, 2),
                        TableColTrackIr::Auto { width_pt } => (width_pt, 1),
                        TableColTrackIr::Fixed { width_pt }
                            if tbl.kind == TableKindIr::LayoutGrid && width_pt >= 60.0 =>
                        {
                            (width_pt, 0)
                        }
                        TableColTrackIr::Fixed { .. } => return None,
                    };
                    let floor_j = if is_empty_spacer[j] {
                        24.0
                    } else if has_multiline[j] {
                        (wj * 0.75).max(48.0)
                    } else {
                        required_w[j].max(24.0) + 12.0
                    };
                    let spare = (wj - floor_j).max(0.0);
                    (spare > 2.0).then_some((j, priority, spare))
                })
                .collect();
            donors.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal))
            });
            for (j, _, spare) in donors {
                if need <= 0.5 {
                    break;
                }
                let take = need.min(spare);
                *tbl.cols[col].width_pt_mut() += take;
                *tbl.cols[j].width_pt_mut() -= take;
                need -= take;
            }
        }
    }
}

pub(super) fn is_single_line_cell(cell: &TableCellIr, ir: &DocumentIr) -> bool {
    if cell.blocks.len() != 1 {
        return false;
    }
    match &cell.blocks[0] {
        BlockNode::Paragraph { id, content, .. } => {
            if content.iter().any(|inl| matches!(inl, InlineNode::LineBreak)) {
                return false;
            }
            if !id.is_unset()
                && let Some(pl) = ir.layout(*id).and_then(|l| l.paragraph_lines.as_ref())
            {
                return pl.line_count == 1;
            }
            is_single_short_line_cell(cell)
        }
        BlockNode::Heading { id, content, .. } => {
            if content.iter().any(|inl| matches!(inl, InlineNode::LineBreak)) {
                return false;
            }
            !id.is_unset()
                && ir
                    .layout(*id)
                    .and_then(|l| l.paragraph_lines.as_ref())
                    .is_some_and(|pl| pl.line_count == 1)
        }
        _ => false,
    }
}

fn is_single_short_line_cell(cell: &TableCellIr) -> bool {
    if cell.blocks.len() != 1 {
        return false;
    }
    let BlockNode::Paragraph { content, .. } = &cell.blocks[0] else {
        return false;
    };
    let mut chars = 0usize;
    for inl in content {
        match inl {
            InlineNode::LineBreak => return false,
            InlineNode::Text(r) => chars += r.text.chars().count(),
            InlineNode::HorizontalSpace { .. } => chars += 1,
            _ => return false,
        }
    }
    (1..=24).contains(&chars)
}

fn estimate_single_line_cell_word_width_pt(
    cell: &TableCellIr,
    ir: &DocumentIr,
    metrics: &crate::WordFontMetricsProvider,
) -> Option<(f64, f64)> {
    if cell.blocks.len() != 1 {
        return None;
    }
    let (id, content, default_size_pt) = match &cell.blocks[0] {
        BlockNode::Paragraph {
            id, content, style, ..
        } => (
            *id,
            content.as_slice(),
            style.resolved_font_size_pt.unwrap_or(11.0),
        ),
        BlockNode::Heading { id, content, .. } => (*id, content.as_slice(), 11.0),
        _ => return None,
    };
    if content.is_empty() {
        return None;
    }
    let word_w = estimate_inlines_word_advance_pt(content, default_size_pt, ir, metrics)?;
    let typst_w = (!id.is_unset())
        .then(|| {
            ir.layout(id)
                .and_then(|l| l.fragments.first())
                .map(|f| f.width_pt)
        })
        .flatten()
        .unwrap_or(0.0);
    Some((word_w, typst_w))
}

fn estimate_inlines_word_advance_pt(
    inlines: &[InlineNode],
    default_size_pt: f64,
    ir: &DocumentIr,
    metrics: &crate::WordFontMetricsProvider,
) -> Option<f64> {
    let mut width_pt = 0.0;
    for inl in inlines {
        match inl {
            InlineNode::Text(r) => {
                let sz = r.font_size_pt.unwrap_or(default_size_pt);
                let face = r
                    .font_family
                    .as_deref()
                    .and_then(|fam| ir.font_metrics.get(fam));
                width_pt +=
                    metrics.text_advance_pt(r.font_family.as_deref(), face, sz, r.bold, &r.text);
                if let Some(tr) = r.tracking_pt {
                    let chars = r.text.chars().count();
                    if chars > 1 {
                        width_pt += tr * (chars - 1) as f64;
                    }
                }
            }
            InlineNode::HorizontalSpace { width_pt: w, .. } => width_pt += *w,
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. }
            | InlineNode::Field { content, .. } => {
                width_pt +=
                    estimate_inlines_word_advance_pt(content, default_size_pt, ir, metrics)?;
            }
            InlineNode::LineBreak | InlineNode::Tab | InlineNode::LeaderTab(_) => return None,
            _ => return None,
        }
    }
    (width_pt > 0.5).then_some(width_pt)
}
