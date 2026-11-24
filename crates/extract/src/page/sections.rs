//! Multi-page Word section consolidation (`consolidate_page_sections`).
//!
//! Groups consecutive pages sharing identical page geometry and `#set page(...)` rules into
//! Word sections, detecting uniform furniture, distinct first-page furniture (`<w:titlePg/>`),
//! and alternating odd/even furniture (`<w:evenAndOddHeaders/>`).

use typst::foundations::Styles;

use ir::{BlockNode, NodeId, PageSetupIr};

use super::counters::normalize_dynamic_page_counters;

/// Compare two `PageSetupIr` headers/footers after stripping `NodeId`s so dynamic
/// page fields and per-page node IDs do not cause spurious section breaks.
fn canonical_furniture_value(blocks: &[BlockNode]) -> Option<serde_json::Value> {
    let mut cloned = blocks.to_vec();
    strip_node_ids_recursive(&mut cloned);
    serde_json::to_value(&cloned).ok()
}

fn furniture_eq(a: &[BlockNode], b: &[BlockNode]) -> bool {
    canonical_furniture_value(a) == canonical_furniture_value(b)
}

fn strip_node_ids_recursive(blocks: &mut [BlockNode]) {
    for b in blocks {
        b.set_node_id(NodeId::UNSET);
        match b {
            BlockNode::Paragraph { bookmark, .. } | BlockNode::Heading { bookmark, .. } => {
                *bookmark = None;
            }
            BlockNode::List { items, .. } => {
                for item in items {
                    strip_node_ids_recursive(&mut item.blocks);
                }
            }
            BlockNode::Enum { items, .. } => {
                for item in items {
                    strip_node_ids_recursive(&mut item.blocks);
                }
            }
            BlockNode::Terms { items, .. } => {
                for item in items {
                    strip_node_ids_recursive(&mut item.description);
                }
            }
            BlockNode::Container(c) => strip_node_ids_recursive(&mut c.body),
            BlockNode::Table(t) => {
                for row in &mut t.rows {
                    for cell in &mut row.cells {
                        strip_node_ids_recursive(&mut cell.blocks);
                    }
                }
            }
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => strip_node_ids_recursive(body),
            BlockNode::ShapeBlock(s) => strip_node_ids_recursive(&mut s.body),
            _ => {}
        }
    }
}

fn setups_identical(a: &PageSetupIr, b: &PageSetupIr) -> bool {
    a.has_same_geometry(b)
        && a.page_number_format == b.page_number_format
        && furniture_eq(&a.header, &b.header)
        && furniture_eq(&a.footer, &b.footer)
}

/// Compare only `PageElem` `#set page(...)` rules so non-page liftable styles (such as
/// `#set enum(...)` or `#set par(...)`) do not split consecutive pages into separate Word sections.
fn page_elem_styles_eq(a: Option<&Styles>, b: Option<&Styles>) -> bool {
    use typst::foundations::NativeElement as _;
    match (a, b) {
        (Some(sa), Some(sb)) => sa
            .as_slice()
            .iter()
            .filter(|s| s.element() == Some(typst::layout::PageElem::ELEM))
            .eq(sb
                .as_slice()
                .iter()
                .filter(|s| s.element() == Some(typst::layout::PageElem::ELEM))),
        (None, None) => true,
        _ => false,
    }
}

/// Consolidate per-page `PageSetupIr`s into `(page_range, consolidated_setup)` sections.
pub(crate) fn consolidate_page_sections(
    page_setups: &[PageSetupIr],
    page_styles: &[Styles],
) -> Vec<(std::ops::Range<usize>, PageSetupIr)> {
    if page_setups.is_empty() {
        return vec![(0..0, PageSetupIr::default())];
    }

    let mut normalized_setups = page_setups.to_vec();
    normalize_dynamic_page_counters(&mut normalized_setups);
    let page_setups = &normalized_setups;

    let mut raw: Vec<(std::ops::Range<usize>, PageSetupIr)> = Vec::new();
    let n = page_setups.len();
    let mut i = 0;

    while i < n {
        // Try dynamic consolidation across maximal run `i..end` sharing the page box & `#set page` styles.
        // Identical `#set page` styles guarantee identical source header/footer distances, so the
        // measured `header_margin_pt` (which varies with furniture presence) is not compared here.
        let mut dyn_end = i + 1;
        while dyn_end < n
            && page_setups[dyn_end].has_same_page_box(&page_setups[i])
            && page_elem_styles_eq(page_styles.get(dyn_end), page_styles.get(i))
        {
            dyn_end += 1;
        }

        if dyn_end - i >= 2
            && let Some(consolidated) = try_consolidate_dynamic_run(&page_setups[i..dyn_end], i)
        {
            raw.push((i..dyn_end, consolidated));
            i = dyn_end;
            continue;
        }

        // Standard run: group pages whose resolved `PageSetupIr` (ignoring `NodeId`s) is equal.
        let mut std_end = i + 1;
        while std_end < n
            && page_setups[std_end].page_number_start.is_none()
            && setups_identical(&page_setups[std_end], &page_setups[i])
        {
            std_end += 1;
        }
        raw.push((i..std_end, page_setups[i].clone()));
        i = std_end;
    }

    // Coalesce adjacent sections whose default geometry and furniture are identical.
    // A preceding `different_first_page` section may absorb a following uniform section with
    // matching default header/footer (as long as the following section does not restart numbering).
    let mut out: Vec<(std::ops::Range<usize>, PageSetupIr)> = Vec::with_capacity(raw.len());
    for (range, setup) in raw {
        if let Some((prev_range, prev_setup)) = out.last_mut()
            && prev_range.end == range.start
            && !prev_setup.different_odd_even
            && !setup.different_first_page
            && !setup.different_odd_even
            && setup.page_number_start.is_none()
            && setups_identical(prev_setup, &setup)
        {
            prev_range.end = range.end;
        } else {
            out.push((range, setup));
        }
    }

    out
}

fn try_consolidate_dynamic_run(run: &[PageSetupIr], start_page_idx: usize) -> Option<PageSetupIr> {
    if run.len() < 2 {
        return None;
    }

    // 1. All pages already identical.
    if run.iter().skip(1).all(|p| {
        p.page_number_start.is_none()
            && furniture_eq(&p.header, &run[0].header)
            && furniture_eq(&p.footer, &run[0].footer)
    }) {
        return Some(run[0].clone());
    }

    // 2. First page differs (`different_first_page = true`), pages `1..` all share `(H_rest, F_rest)`.
    // If page `1` restarts page numbering (`page_number_start.is_some()`), it MUST start a separate
    // Word section (`<w:pgNumType w:start="..."/>` only applies at a section boundary).
    let rest_uniform = run[1].page_number_start.is_none()
        && run.iter().skip(2).all(|p| {
            p.page_number_start.is_none()
                && furniture_eq(&p.header, &run[1].header)
                && furniture_eq(&p.footer, &run[1].footer)
        });
    if rest_uniform {
        let mut merged = run[1].clone();
        merged.different_first_page = true;
        merged.first_page_header = Some(run[0].header.clone());
        merged.first_page_footer = Some(run[0].footer.clone());
        if merged.page_number_start.is_none() {
            merged.page_number_start = run[0].page_number_start;
        }
        if merged.header.is_empty() && !run[0].header.is_empty() {
            merged.header_margin_pt = run[0].header_margin_pt;
        }
        if merged.footer.is_empty() && !run[0].footer.is_empty() {
            merged.footer_margin_pt = run[0].footer_margin_pt;
        }
        return Some(merged);
    }

    // 3. Odd/even alternation (`different_odd_even = true`), optionally with distinct first page.
    // Require at least one repeated parity page so arbitrary 3-page runs never falsely enable
    // document-wide `<w:evenAndOddHeaders/>` (which breaks even pages in other sections):
    // - without distinct first page: `run.len() >= 3` (`A, B, A`)
    // - with distinct first page:    `run.len() >= 4` (`First, A, B, A`)
    if run.len() >= 3 {
        let odd_ref = (0..run.len())
            .skip(1)
            .find(|&off| (start_page_idx + off + 1) % 2 == 1)
            .or_else(|| (0..run.len()).find(|&off| (start_page_idx + off + 1) % 2 == 1));
        let even_ref = (0..run.len())
            .skip(1)
            .find(|&off| (start_page_idx + off + 1) % 2 == 0)
            .or_else(|| (0..run.len()).find(|&off| (start_page_idx + off + 1) % 2 == 0));

        if let (Some(oi), Some(ei)) = (odd_ref, even_ref) {
            let odd_even_distinct = !furniture_eq(&run[oi].header, &run[ei].header)
                || !furniture_eq(&run[oi].footer, &run[ei].footer);
            let tail_matches = odd_even_distinct
                && (1..run.len()).all(|off| {
                    let target = if (start_page_idx + off + 1) % 2 == 1 {
                        &run[oi]
                    } else {
                        &run[ei]
                    };
                    run[off].page_number_start.is_none()
                        && furniture_eq(&run[off].header, &target.header)
                        && furniture_eq(&run[off].footer, &target.footer)
                });
            if tail_matches {
                let first_target = if (start_page_idx + 1) % 2 == 1 {
                    &run[oi]
                } else {
                    &run[ei]
                };
                let first_matches = furniture_eq(&run[0].header, &first_target.header)
                    && furniture_eq(&run[0].footer, &first_target.footer);

                if first_matches || run.len() >= 4 {
                    let mut merged = run[oi].clone();
                    merged.different_odd_even = true;
                    merged.even_page_header = Some(run[ei].header.clone());
                    merged.even_page_footer = Some(run[ei].footer.clone());
                    if merged.page_number_start.is_none() {
                        merged.page_number_start = run[0].page_number_start;
                    }
                    if !first_matches {
                        merged.different_first_page = true;
                        merged.first_page_header = Some(run[0].header.clone());
                        merged.first_page_footer = Some(run[0].footer.clone());
                    }
                    return Some(merged);
                }
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{FieldKindIr, InlineNode, ParagraphStyleIr, TextRunIr};

    fn page_with_footer(text: Option<&str>) -> PageSetupIr {
        let mut ps = PageSetupIr::default();
        if let Some(t) = text {
            ps.footer = vec![BlockNode::Paragraph {
                id: NodeId::UNSET,
                content: vec![InlineNode::Text(TextRunIr {
                    text: t.to_string(),
                    ..Default::default()
                })],
                style: ParagraphStyleIr::default(),
                bookmark: None,
            }];
        }
        ps
    }

    fn footer_field_kinds(setup: &PageSetupIr) -> Vec<FieldKindIr> {
        let mut out = Vec::new();
        for blk in &setup.footer {
            if let BlockNode::Paragraph { content, .. } = blk {
                for inl in content {
                    if let InlineNode::Field { kind, .. } = inl {
                        out.push(kind.clone());
                    }
                }
            }
        }
        out
    }

    #[test]
    fn cover_plus_restarted_body_uses_section_pages_in_separate_section() {
        let setups = vec![
            page_with_footer(None),
            page_with_footer(Some("1 / 4")),
            page_with_footer(Some("2 / 4")),
            page_with_footer(Some("3 / 4")),
            page_with_footer(Some("4 / 4")),
        ];
        let styles = vec![Styles::new(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles);
        assert_eq!(sections.len(), 2, "cover + restarted body must split into 2 sections");
        assert_eq!(sections[0].0, 0..1);
        assert_eq!(sections[1].0, 1..5);
        assert_eq!(sections[1].1.page_number_start, Some(1));
        assert_eq!(
            footer_field_kinds(&sections[1].1),
            vec![FieldKindIr::Page, FieldKindIr::SectionPages]
        );
    }

    #[test]
    fn uniform_document_counter_uses_numpages_in_single_section() {
        let setups = vec![
            page_with_footer(Some("1 / 5")),
            page_with_footer(Some("2 / 5")),
            page_with_footer(Some("3 / 5")),
            page_with_footer(Some("4 / 5")),
            page_with_footer(Some("5 / 5")),
        ];
        let styles = vec![Styles::new(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].0, 0..5);
        assert_eq!(
            footer_field_kinds(&sections[0].1),
            vec![FieldKindIr::Page, FieldKindIr::NumPages]
        );
    }
}
