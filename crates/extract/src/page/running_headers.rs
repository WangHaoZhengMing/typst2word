//! Dynamic running-heading `STYLEREF` detection and normalization in headers & footers.

use std::collections::HashSet;

use typst::layout::{BlockElem, BoxElem};
use typst::model::HeadingElem;
use typst::pdf::ArtifactElem;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, FieldKindIr, InlineNode, PageSetupIr, TextRunIr, is_cjk_char};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeadingCandidate {
    pub(crate) text: String,
    pub(crate) is_numbered: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct PageActiveHeadings {
    /// Active Heading 1 candidates on this page (`[current_at_end, first_on_page]`).
    pub(crate) h1: Vec<HeadingCandidate>,
    /// Active Heading 2 candidates on this page (`[current_at_end, first_on_page]`).
    pub(crate) h2: Vec<HeadingCandidate>,
}

impl PageActiveHeadings {
    fn candidates_for_level(&self, level: usize) -> &[HeadingCandidate] {
        match level {
            1 => &self.h1,
            2 => &self.h2,
            _ => &[],
        }
    }
}

impl<'a> ExtractorContext<'a> {
    /// Collect the active Heading 1 and Heading 2 candidates for a single page from its
    /// `TreeNode` tree, updating `active_h1` and `active_h2` running state across pages.
    pub(crate) fn collect_page_active_headings(
        &mut self,
        page_nodes: &[TreeNode],
        active_h1: &mut Option<HeadingCandidate>,
        active_h2: &mut Option<HeadingCandidate>,
    ) -> PageActiveHeadings {
        let mut on_page_h1 = Vec::new();
        let mut on_page_h2 = Vec::new();
        self.collect_headings_from_nodes(page_nodes, &mut on_page_h1, &mut on_page_h2);

        let mut h1 = Vec::new();
        if !on_page_h1.is_empty() {
            let first = on_page_h1[0].clone();
            let last = on_page_h1.last().unwrap().clone();
            *active_h1 = Some(last.clone());
            h1.push(last.clone());
            if first != last {
                h1.push(first);
            }
        } else if let Some(prev) = active_h1.as_ref() {
            h1.push(prev.clone());
        }

        let mut h2 = Vec::new();
        if !on_page_h2.is_empty() {
            let first = on_page_h2[0].clone();
            let last = on_page_h2.last().unwrap().clone();
            *active_h2 = Some(last.clone());
            h2.push(last.clone());
            if first != last {
                h2.push(first);
            }
        } else if let Some(prev) = active_h2.as_ref() {
            h2.push(prev.clone());
        }

        PageActiveHeadings { h1, h2 }
    }

    fn collect_headings_from_nodes(
        &mut self,
        nodes: &[TreeNode],
        out_h1: &mut Vec<HeadingCandidate>,
        out_h2: &mut Vec<HeadingCandidate>,
    ) {
        for node in nodes {
            match node {
                TreeNode::Element {
                    elem,
                    loc,
                    children,
                    ..
                } => {
                    if Self::is_page_furniture_elem(elem) || elem.is::<typst::layout::HideElem>() {
                        continue;
                    }
                    if let Some(heading) = elem.to_packed::<HeadingElem>() {
                        let level = {
                            let chain = self.scoped_style_chain(Some(*loc));
                            heading.resolve_level(chain).get()
                        };
                        if level == 1 || level == 2 {
                            let content_nodes = unwrap_heading_content_nodes(children);
                            let saved_report = self.report.clone();
                            let (numbering, _, content) = self.extract_heading_numbering_and_body(
                                heading,
                                Some(*loc),
                                &content_nodes,
                            );
                            self.report = saved_report;
                            let body = Self::inlines_to_plain_text(&content);
                            let candidate = if let Some(num) = numbering {
                                let sep = if num.ends_with('、')
                                    || num.ends_with('．')
                                    || num.ends_with('）')
                                {
                                    ""
                                } else {
                                    " "
                                };
                                HeadingCandidate {
                                    text: format!("{num}{sep}{body}"),
                                    is_numbered: true,
                                }
                            } else {
                                HeadingCandidate {
                                    text: body,
                                    is_numbered: false,
                                }
                            };
                            if !candidate.text.trim().is_empty() {
                                if level == 1 {
                                    out_h1.push(candidate);
                                } else {
                                    out_h2.push(candidate);
                                }
                            }
                        }
                        continue;
                    }
                    self.collect_headings_from_nodes(children, out_h1, out_h2);
                }
                TreeNode::Group { children, .. } => {
                    self.collect_headings_from_nodes(children, out_h1, out_h2);
                }
                _ => {}
            }
        }
    }
}

fn unwrap_heading_content_nodes(children: &[TreeNode]) -> Vec<TreeNode> {
    let mut target = children;
    while target.len() == 1 {
        match &target[0] {
            TreeNode::Group {
                children: gchildren,
                ..
            } => target = gchildren,
            TreeNode::Element {
                elem,
                children: echildren,
                ..
            } if elem.is::<BlockElem>() || elem.is::<BoxElem>() => target = echildren,
            _ => break,
        }
    }
    let filtered: Vec<TreeNode> = target
        .iter()
        .filter(|child| match child {
            TreeNode::Shape { .. } => false,
            TreeNode::Element { elem, .. } if elem.is::<ArtifactElem>() => false,
            _ => true,
        })
        .cloned()
        .collect();
    if filtered.is_empty() {
        children.to_vec()
    } else {
        filtered
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParitySubset {
    All,
    EvenLogical,
    OddLogical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatchTarget {
    Leaf(usize, usize),
    Span(usize, usize, usize),
}

/// Normalize static running-heading strings in headers & footers (e.g. chapter titles produced by
/// `hydra` or `query(heading)`) into dynamic Word `STYLEREF 1` / `STYLEREF 2` fields so chapters
/// sharing page geometry consolidate into clean Word sections.
pub(super) fn normalize_running_heading_headers(
    setups: &mut [PageSetupIr],
    logical_pages: &[u64],
    page_headings: &[PageActiveHeadings],
) {
    if setups.len() < 2
        || setups.len() != logical_pages.len()
        || setups.len() != page_headings.len()
    {
        return;
    }

    let mut box_start = 0;
    while box_start < setups.len() {
        let mut box_end = box_start + 1;
        while box_end < setups.len() && setups[box_end].has_same_page_box(&setups[box_start]) {
            box_end += 1;
        }
        if box_end - box_start >= 2 {
            for is_header in [true, false] {
                normalize_slot_running_headings(
                    setups,
                    logical_pages,
                    page_headings,
                    box_start..box_end,
                    is_header,
                );
            }
        }
        box_start = box_end;
    }
}

fn normalize_slot_running_headings(
    setups: &mut [PageSetupIr],
    logical_pages: &[u64],
    page_headings: &[PageActiveHeadings],
    range: std::ops::Range<usize>,
    is_header: bool,
) {
    let mut established: Vec<(MatchTarget, Vec<usize>)> = Vec::new();

    for parity in [
        ParitySubset::All,
        ParitySubset::EvenLogical,
        ParitySubset::OddLogical,
    ] {
        let indices: Vec<usize> = range
            .clone()
            .filter(|&p| {
                !slot_blocks(&setups[p], is_header).is_empty()
                    && match parity {
                        ParitySubset::All => true,
                        ParitySubset::EvenLogical => logical_pages[p].is_multiple_of(2),
                        ParitySubset::OddLogical => logical_pages[p] % 2 == 1,
                    }
            })
            .collect();
        if indices.len() < 2 {
            continue;
        }

        if let Some(targets) = try_match_subset(setups, page_headings, &indices, is_header) {
            for t in targets {
                established.push((t, indices.clone()));
            }
            continue;
        }

        if indices.len() >= 3
            && let Some(targets) = try_match_subset(setups, page_headings, &indices[1..], is_header)
        {
            for t in targets {
                established.push((t, indices[1..].to_vec()));
            }
            continue;
        }

        // Also scan maximal contiguous sub-runs inside `indices` in case a cover/preface
        // prefix or suffix separates a multi-chapter running header run.
        let mut s = 0;
        while s + 1 < indices.len() {
            let mut matched_end = None;
            let mut e = indices.len();
            while e >= s + 2 {
                if let Some(targets) =
                    try_match_subset(setups, page_headings, &indices[s..e], is_header)
                {
                    for t in targets {
                        established.push((t, indices[s..e].to_vec()));
                    }
                    matched_end = Some(e);
                    break;
                }
                e -= 1;
            }
            if let Some(e) = matched_end {
                s = e;
            } else {
                s += 1;
            }
        }
    }

    // Handle single remaining matching pages adjacent in the same `has_same_page_box` run
    // when the `STYLEREF` pattern was already established on >= 2 pages.
    for (target, matched_pages) in established {
        let matched_set: HashSet<usize> = matched_pages.into_iter().collect();
        for p in range.clone() {
            if matched_set.contains(&p) || slot_blocks(&setups[p], is_header).is_empty() {
                continue;
            }
            let adjacent = (p > range.start && matched_set.contains(&(p - 1)))
                || (p + 1 < range.end && matched_set.contains(&(p + 1)));
            if !adjacent {
                continue;
            }
            match target {
                MatchTarget::Leaf(leaf_idx, level) => {
                    let mut texts = Vec::new();
                    collect_non_field_texts(slot_blocks(&setups[p], is_header), &mut texts);
                    if let Some(text) = texts.get(leaf_idx)
                        && !text.trim().is_empty()
                        && matches_page_heading(text, &page_headings[p], level)
                    {
                        let mut cursor = 0usize;
                        rewrite_non_field_leaf(
                            slot_blocks_mut(&mut setups[p], is_header),
                            leaf_idx,
                            level,
                            &mut cursor,
                        );
                    }
                }
                MatchTarget::Span(para_idx, span_idx, level) => {
                    let spans = collect_paragraph_spans(slot_blocks(&setups[p], is_header));
                    if let Some(para_spans) = spans.get(para_idx)
                        && let Some((start, end, text)) = para_spans.get(span_idx)
                        && !text.trim().is_empty()
                        && matches_page_heading(text, &page_headings[p], level)
                    {
                        let mut p_cursor = 0usize;
                        rewrite_paragraph_span(
                            slot_blocks_mut(&mut setups[p], is_header),
                            para_idx,
                            *start,
                            *end,
                            text,
                            level,
                            &mut p_cursor,
                        );
                    }
                }
            }
        }
    }
}

fn try_match_subset(
    setups: &mut [PageSetupIr],
    page_headings: &[PageActiveHeadings],
    indices: &[usize],
    is_header: bool,
) -> Option<Vec<MatchTarget>> {
    let mut targets = Vec::new();

    // Strategy A: uniform leaf count across the subset, matching individual non-field `Text` leaves.
    let per_page_leaves: Vec<Vec<String>> = indices
        .iter()
        .map(|&p| {
            let mut texts = Vec::new();
            collect_non_field_texts(slot_blocks(&setups[p], is_header), &mut texts);
            texts
        })
        .collect();
    let leaf_count = per_page_leaves[0].len();
    if leaf_count > 0 && per_page_leaves.iter().all(|t| t.len() == leaf_count) {
        for leaf_idx in 0..leaf_count {
            let col: Vec<&str> = per_page_leaves
                .iter()
                .map(|t| t[leaf_idx].as_str())
                .collect();
            if col.iter().any(|s| s.trim().is_empty()) || distinct_normalized_count(&col) < 2 {
                continue;
            }
            for level in [1usize, 2usize] {
                if indices
                    .iter()
                    .enumerate()
                    .all(|(i, &p)| matches_page_heading(col[i], &page_headings[p], level))
                {
                    for &p in indices {
                        let mut cursor = 0usize;
                        rewrite_non_field_leaf(
                            slot_blocks_mut(&mut setups[p], is_header),
                            leaf_idx,
                            level,
                            &mut cursor,
                        );
                    }
                    targets.push(MatchTarget::Leaf(leaf_idx, level));
                    break;
                }
            }
        }
    }

    // Strategy B: paragraph-span matching for mixed-font/CJK+Latin headers where a single
    // heading string was split into multiple `TextRunIr`s (e.g. `"1 Typst "` + `"与本模板简介"`).
    let per_page_spans: Vec<Vec<Vec<(usize, usize, String)>>> = indices
        .iter()
        .map(|&p| collect_paragraph_spans(slot_blocks(&setups[p], is_header)))
        .collect();
    let para_count = per_page_spans[0].len();
    if para_count > 0 && per_page_spans.iter().all(|ps| ps.len() == para_count) {
        for para_idx in 0..para_count {
            let span_count = per_page_spans[0][para_idx].len();
            if span_count == 0
                || per_page_spans
                    .iter()
                    .any(|ps| ps[para_idx].len() != span_count)
            {
                continue;
            }
            for span_idx in 0..span_count {
                let col: Vec<&str> = per_page_spans
                    .iter()
                    .map(|ps| ps[para_idx][span_idx].2.as_str())
                    .collect();
                if col.iter().any(|s| s.trim().is_empty()) || distinct_normalized_count(&col) < 2 {
                    continue;
                }
                for level in [1usize, 2usize] {
                    if indices
                        .iter()
                        .enumerate()
                        .all(|(i, &p)| matches_page_heading(col[i], &page_headings[p], level))
                    {
                        for (i, &p) in indices.iter().enumerate() {
                            let (start, end, ref text) = per_page_spans[i][para_idx][span_idx];
                            let mut p_cursor = 0usize;
                            rewrite_paragraph_span(
                                slot_blocks_mut(&mut setups[p], is_header),
                                para_idx,
                                start,
                                end,
                                text,
                                level,
                                &mut p_cursor,
                            );
                        }
                        targets.push(MatchTarget::Span(para_idx, span_idx, level));
                        break;
                    }
                }
            }
        }
    }

    if targets.is_empty() {
        None
    } else {
        Some(targets)
    }
}

fn slot_blocks(setup: &PageSetupIr, is_header: bool) -> &[BlockNode] {
    if is_header {
        &setup.header
    } else {
        &setup.footer
    }
}

fn slot_blocks_mut(setup: &mut PageSetupIr, is_header: bool) -> &mut [BlockNode] {
    if is_header {
        &mut setup.header
    } else {
        &mut setup.footer
    }
}

fn normalize_ws(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_ws = false;
    for ch in s.chars() {
        if ch == '\u{2060}' {
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() && !prev_ws {
                out.push(' ');
            }
            prev_ws = true;
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn strip_all_ws(s: &str) -> String {
    s.chars()
        .filter(|&ch| ch != '\u{2060}' && !ch.is_whitespace())
        .collect()
}

fn distinct_normalized_count(texts: &[&str]) -> usize {
    let distinct: HashSet<String> = texts.iter().map(|t| normalize_ws(t)).collect();
    distinct.len()
}

fn matches_page_heading(
    header_text: &str,
    page_headings: &PageActiveHeadings,
    level: usize,
) -> bool {
    let header_norm = normalize_ws(header_text);
    if header_norm.is_empty() {
        return false;
    }
    let header_has_cjk = header_norm.chars().any(is_cjk_char);

    page_headings
        .candidates_for_level(level)
        .iter()
        .any(|cand| {
            let cand_norm = normalize_ws(&cand.text);
            if cand_norm == header_norm {
                return true;
            }
            if !cand.is_numbered && (header_has_cjk || cand_norm.chars().any(is_cjk_char)) {
                return strip_all_ws(&header_norm) == strip_all_ws(&cand_norm);
            }
            false
        })
}

fn collect_non_field_texts(blocks: &[BlockNode], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => collect_non_field_inlines_texts(content, out),
            BlockNode::Table(t) => {
                for r in &t.rows {
                    for c in &r.cells {
                        collect_non_field_texts(&c.blocks, out);
                    }
                }
            }
            BlockNode::Container(c) => collect_non_field_texts(&c.body, out),
            BlockNode::ShapeBlock(s) => collect_non_field_texts(&s.body, out),
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => collect_non_field_texts(body, out),
            _ => {}
        }
    }
}

fn collect_non_field_inlines_texts(inlines: &[InlineNode], out: &mut Vec<String>) {
    for inl in inlines {
        match inl {
            InlineNode::Text(r) => out.push(r.text.clone()),
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. } => {
                collect_non_field_inlines_texts(content, out);
            }
            _ => {}
        }
    }
}

fn rewrite_non_field_leaf(
    blocks: &mut [BlockNode],
    target_idx: usize,
    level: usize,
    cursor: &mut usize,
) -> bool {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => {
                if rewrite_non_field_inlines_leaf(content, target_idx, level, cursor) {
                    return true;
                }
            }
            BlockNode::Table(t) => {
                for r in &mut t.rows {
                    for c in &mut r.cells {
                        if rewrite_non_field_leaf(&mut c.blocks, target_idx, level, cursor) {
                            return true;
                        }
                    }
                }
            }
            BlockNode::Container(c) => {
                if rewrite_non_field_leaf(&mut c.body, target_idx, level, cursor) {
                    return true;
                }
            }
            BlockNode::ShapeBlock(s) => {
                if rewrite_non_field_leaf(&mut s.body, target_idx, level, cursor) {
                    return true;
                }
            }
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => {
                if rewrite_non_field_leaf(body, target_idx, level, cursor) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn rewrite_non_field_inlines_leaf(
    inlines: &mut [InlineNode],
    target_idx: usize,
    level: usize,
    cursor: &mut usize,
) -> bool {
    for inl in inlines {
        match inl {
            InlineNode::Text(run) => {
                let idx = *cursor;
                *cursor += 1;
                if idx == target_idx {
                    let orig_run = run.clone();
                    *inl = InlineNode::Field {
                        kind: FieldKindIr::StyleRef {
                            target: level.to_string(),
                        },
                        format: None,
                        content: vec![InlineNode::Text(orig_run)],
                    };
                    return true;
                }
            }
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. } => {
                if rewrite_non_field_inlines_leaf(content, target_idx, level, cursor) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn collect_paragraph_spans(blocks: &[BlockNode]) -> Vec<Vec<(usize, usize, String)>> {
    let mut out = Vec::new();
    collect_paragraph_spans_rec(blocks, &mut out);
    out
}

fn collect_paragraph_spans_rec(
    blocks: &[BlockNode],
    out: &mut Vec<Vec<(usize, usize, String)>>,
) {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => {
                out.push(extract_inline_text_spans(content));
            }
            BlockNode::Table(t) => {
                for r in &t.rows {
                    for c in &r.cells {
                        collect_paragraph_spans_rec(&c.blocks, out);
                    }
                }
            }
            BlockNode::Container(c) => collect_paragraph_spans_rec(&c.body, out),
            BlockNode::ShapeBlock(s) => collect_paragraph_spans_rec(&s.body, out),
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => collect_paragraph_spans_rec(body, out),
            _ => {}
        }
    }
}

fn extract_inline_text_spans(inlines: &[InlineNode]) -> Vec<(usize, usize, String)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i < inlines.len() {
        if !is_span_inline(&inlines[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let mut text = String::new();
        let mut has_text_run = false;
        while i < inlines.len() && is_span_inline(&inlines[i]) {
            append_span_inline_text(&inlines[i], &mut text, &mut has_text_run);
            i += 1;
        }
        if has_text_run {
            spans.push((start, i, text));
        }
    }
    spans
}

fn is_span_inline(inl: &InlineNode) -> bool {
    matches!(
        inl,
        InlineNode::Text(_)
            | InlineNode::HorizontalSpace { .. }
            | InlineNode::Link { .. }
            | InlineNode::Ref { .. }
            | InlineNode::Citation { .. }
    )
}

fn append_span_inline_text(inl: &InlineNode, out: &mut String, has_text: &mut bool) {
    match inl {
        InlineNode::Text(r) => {
            *has_text = true;
            out.push_str(&r.text);
        }
        InlineNode::Link { content, .. }
        | InlineNode::Ref { content, .. }
        | InlineNode::Citation { content, .. } => {
            for c in content {
                append_span_inline_text(c, out, has_text);
            }
        }
        _ => {}
    }
}

fn first_text_run(inlines: &[InlineNode]) -> Option<TextRunIr> {
    for inl in inlines {
        match inl {
            InlineNode::Text(r) => return Some(r.clone()),
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. } => {
                if let Some(r) = first_text_run(content) {
                    return Some(r);
                }
            }
            _ => {}
        }
    }
    None
}

fn rewrite_paragraph_span(
    blocks: &mut [BlockNode],
    target_para_idx: usize,
    span_start: usize,
    span_end: usize,
    combined_text: &str,
    level: usize,
    para_cursor: &mut usize,
) -> bool {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => {
                let idx = *para_cursor;
                *para_cursor += 1;
                if idx == target_para_idx {
                    let mut tpl = first_text_run(&content[span_start..span_end]).unwrap_or_default();
                    tpl.text = combined_text.to_string();
                    let field = InlineNode::Field {
                        kind: FieldKindIr::StyleRef {
                            target: level.to_string(),
                        },
                        format: None,
                        content: vec![InlineNode::Text(tpl)],
                    };
                    content.splice(span_start..span_end, std::iter::once(field));
                    return true;
                }
            }
            BlockNode::Table(t) => {
                for r in &mut t.rows {
                    for c in &mut r.cells {
                        if rewrite_paragraph_span(
                            &mut c.blocks,
                            target_para_idx,
                            span_start,
                            span_end,
                            combined_text,
                            level,
                            para_cursor,
                        ) {
                            return true;
                        }
                    }
                }
            }
            BlockNode::Container(c) => {
                if rewrite_paragraph_span(
                    &mut c.body,
                    target_para_idx,
                    span_start,
                    span_end,
                    combined_text,
                    level,
                    para_cursor,
                ) {
                    return true;
                }
            }
            BlockNode::ShapeBlock(s) => {
                if rewrite_paragraph_span(
                    &mut s.body,
                    target_para_idx,
                    span_start,
                    span_end,
                    combined_text,
                    level,
                    para_cursor,
                ) {
                    return true;
                }
            }
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => {
                if rewrite_paragraph_span(
                    body,
                    target_para_idx,
                    span_start,
                    span_end,
                    combined_text,
                    level,
                    para_cursor,
                ) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}
