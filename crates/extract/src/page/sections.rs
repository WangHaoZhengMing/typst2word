//! Multi-page Word section consolidation (`consolidate_page_sections`).
//!
//! Groups consecutive pages sharing identical page geometry and `#set page(...)` rules into
//! Word sections, detecting uniform furniture, distinct first-page furniture (`<w:titlePg/>`),
//! and alternating odd/even furniture (`<w:evenAndOddHeaders/>`).

use typst::foundations::Styles;

use ir::{BlockNode, FieldKindIr, InlineNode, NodeId, PageSetupIr, SectionStartIr, TextRunIr};

use super::counters::normalize_dynamic_page_counters;
use super::running_headers::{PageActiveHeadings, normalize_running_heading_headers};

/// Compare two `PageSetupIr` headers/footers after stripping `NodeId`s and normalizing
/// cached display content inside dynamic `Field`s (`Page`, `NumPages`, `SectionPages`,
/// `StyleRef`) so per-page cached values do not cause spurious section breaks.
fn canonical_furniture_value(blocks: &[BlockNode]) -> Option<serde_json::Value> {
    let mut cloned = blocks.to_vec();
    strip_node_ids_recursive(&mut cloned);
    serde_json::to_value(&cloned).ok()
}

fn furniture_eq(a: &[BlockNode], b: &[BlockNode]) -> bool {
    canonical_furniture_value(a) == canonical_furniture_value(b)
}

fn canonicalize_inlines_for_furniture(inlines: &mut [InlineNode]) {
    for inl in inlines {
        match inl {
            InlineNode::Field { kind, content, .. } => {
                if matches!(
                    kind,
                    FieldKindIr::Page
                        | FieldKindIr::NumPages
                        | FieldKindIr::SectionPages
                        | FieldKindIr::StyleRef { .. }
                ) {
                    let tpl = content.iter().find_map(|c| match c {
                        InlineNode::Text(r) => Some(TextRunIr {
                            text: String::new(),
                            font_family: if matches!(kind, FieldKindIr::StyleRef { .. }) {
                                None
                            } else {
                                r.font_family.clone()
                            },
                            font_size_pt: r.font_size_pt,
                            bold: r.bold,
                            italic: r.italic,
                            underline: r.underline.clone(),
                            strike: r.strike.clone(),
                            color: r.color.clone(),
                            ..Default::default()
                        }),
                        _ => None,
                    });
                    *content = tpl.map(InlineNode::Text).into_iter().collect();
                } else {
                    canonicalize_inlines_for_furniture(content);
                }
            }
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. } => {
                canonicalize_inlines_for_furniture(content);
            }
            _ => {}
        }
    }
}

fn strip_node_ids_recursive(blocks: &mut [BlockNode]) {
    for b in blocks {
        b.set_node_id(NodeId::UNSET);
        match b {
            BlockNode::Paragraph {
                content, bookmark, ..
            }
            | BlockNode::Heading {
                content, bookmark, ..
            } => {
                *bookmark = None;
                canonicalize_inlines_for_furniture(content);
            }
            BlockNode::Title { content, .. } => {
                canonicalize_inlines_for_furniture(content);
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

fn compute_logical_pages(setups: &[PageSetupIr]) -> Vec<u64> {
    let mut out = Vec::with_capacity(setups.len());
    let mut prev = 0u64;
    for (idx, s) in setups.iter().enumerate() {
        let num = if let Some(start) = s.page_number_start {
            start
        } else if idx == 0 {
            match s.section_start {
                SectionStartIr::EvenPage => 2,
                SectionStartIr::NextPage | SectionStartIr::OddPage => 1,
            }
        } else {
            let next = prev + 1;
            match s.section_start {
                SectionStartIr::OddPage if next.is_multiple_of(2) => next + 1,
                SectionStartIr::EvenPage if next % 2 == 1 => next + 1,
                _ => next,
            }
        };
        prev = num;
        out.push(num);
    }
    out
}

/// Consolidate per-page `PageSetupIr`s into `(page_range, consolidated_setup)` sections.
pub(crate) fn consolidate_page_sections(
    page_setups: &[PageSetupIr],
    page_styles: &[Styles],
    page_headings: &[PageActiveHeadings],
) -> Vec<(std::ops::Range<usize>, PageSetupIr)> {
    if page_setups.is_empty() {
        return vec![(0..0, PageSetupIr::default())];
    }

    let mut normalized_setups = page_setups.to_vec();
    normalize_dynamic_page_counters(&mut normalized_setups);
    let logical_pages = compute_logical_pages(&normalized_setups);
    normalize_running_heading_headers(&mut normalized_setups, &logical_pages, page_headings);

    let pass1 = consolidate_sections_pass(&normalized_setups, page_styles, &logical_pages, false);
    if pass1.iter().any(|(_, s)| s.different_odd_even) {
        consolidate_sections_pass(&normalized_setups, page_styles, &logical_pages, true)
    } else {
        pass1
    }
}

fn consolidate_sections_pass(
    page_setups: &[PageSetupIr],
    page_styles: &[Styles],
    logical_pages: &[u64],
    allow_two_page_odd_even: bool,
) -> Vec<(std::ops::Range<usize>, PageSetupIr)> {
    let mut raw: Vec<(std::ops::Range<usize>, PageSetupIr)> = Vec::new();
    let n = page_setups.len();
    let mut i = 0;

    while i < n {
        // Try dynamic consolidation across maximal run `i..dyn_end` sharing the page box &
        // `#set page` styles without an intervening `page_number_start`.
        // Identical `#set page` styles guarantee identical source header/footer distances, so the
        // measured `header_margin_pt` (which varies with furniture presence) is not compared here.
        let mut dyn_end = i + 1;
        while dyn_end < n
            && page_setups[dyn_end].page_number_start.is_none()
            && page_setups[dyn_end].section_start == SectionStartIr::NextPage
            && page_setups[dyn_end].has_same_page_box(&page_setups[i])
            && page_elem_styles_eq(page_styles.get(dyn_end), page_styles.get(i))
        {
            dyn_end += 1;
        }

        let mut consolidated_prefix = None;
        if dyn_end - i >= 2 {
            let mut k = dyn_end;
            while k >= i + 2 {
                if let Some(consolidated) = try_consolidate_dynamic_run(
                    &page_setups[i..k],
                    &logical_pages[i..k],
                    allow_two_page_odd_even,
                ) {
                    consolidated_prefix = Some((k, consolidated));
                    break;
                }
                k -= 1;
            }
        }
        if let Some((k, consolidated)) = consolidated_prefix {
            raw.push((i..k, consolidated));
            i = k;
            continue;
        }

        // Standard run: group pages whose resolved `PageSetupIr` (ignoring `NodeId`s) is equal.
        let mut std_end = i + 1;
        while std_end < n
            && page_setups[std_end].page_number_start.is_none()
            && page_setups[std_end].section_start == SectionStartIr::NextPage
            && setups_identical(&page_setups[std_end], &page_setups[i])
        {
            std_end += 1;
        }
        raw.push((i..std_end, page_setups[i].clone()));
        i = std_end;
    }

    // Coalesce adjacent sections whose geometry and headers/footers (including even slots when
    // `different_odd_even` is active) are identical, provided the following section neither
    // restarts numbering nor introduces a distinct first page or parity section break.
    let mut out: Vec<(std::ops::Range<usize>, PageSetupIr)> = Vec::with_capacity(raw.len());
    for (range, setup) in raw {
        if let Some((prev_range, prev_setup)) = out.last_mut()
            && prev_range.end == range.start
            && prev_setup.different_odd_even == setup.different_odd_even
            && !setup.different_first_page
            && setup.page_number_start.is_none()
            && setup.section_start == SectionStartIr::NextPage
            && setups_identical(prev_setup, &setup)
            && (!prev_setup.different_odd_even
                || (furniture_eq(
                    prev_setup.even_page_header.as_deref().unwrap_or(&[]),
                    setup.even_page_header.as_deref().unwrap_or(&[]),
                ) && furniture_eq(
                    prev_setup.even_page_footer.as_deref().unwrap_or(&[]),
                    setup.even_page_footer.as_deref().unwrap_or(&[]),
                )))
        {
            prev_range.end = range.end;
        } else {
            out.push((range, setup));
        }
    }

    out
}

fn try_consolidate_dynamic_run(
    run: &[PageSetupIr],
    logical_pages: &[u64],
    allow_two_page_odd_even: bool,
) -> Option<PageSetupIr> {
    if run.len() < 2 || run.len() != logical_pages.len() {
        return None;
    }

    // 1. All pages already identical.
    if run.iter().skip(1).all(|p| {
        p.page_number_start.is_none()
            && p.section_start == SectionStartIr::NextPage
            && furniture_eq(&p.header, &run[0].header)
            && furniture_eq(&p.footer, &run[0].footer)
    }) {
        return Some(run[0].clone());
    }

    // 2. First page differs (`different_first_page = true`), pages `1..` all share `(H_rest, F_rest)`.
    // If page `1` restarts page numbering (`page_number_start.is_some()`), it MUST start a separate
    // Word section (`<w:pgNumType w:start="..."/>` only applies at a section boundary).
    // When `allow_two_page_odd_even` is active on a 2-page run whose first page is non-blank, prefer
    // odd/even consolidation below if the two pages have opposite logical parity.
    let two_page_prefer_odd_even = run.len() == 2
        && allow_two_page_odd_even
        && !(run[0].header.is_empty() && run[0].footer.is_empty())
        && (logical_pages[0] % 2 != logical_pages[1] % 2);
    let rest_uniform = !two_page_prefer_odd_even
        && run[1].page_number_start.is_none()
        && run[1].section_start == SectionStartIr::NextPage
        && run.iter().skip(2).all(|p| {
            p.page_number_start.is_none()
                && p.section_start == SectionStartIr::NextPage
                && furniture_eq(&p.header, &run[1].header)
                && furniture_eq(&p.footer, &run[1].footer)
        });
    if rest_uniform {
        let mut merged = run[1].clone();
        merged.section_start = run[0].section_start;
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
    // Require at least one repeated parity page (`len >= 3` or `len >= 4` with distinct first page)
    // unless another section in the document already enables `<w:evenAndOddHeaders/>`.
    let min_odd_even_len = if allow_two_page_odd_even { 2 } else { 3 };
    if run.len() >= min_odd_even_len {
        let odd_ref = (0..run.len())
            .skip(1)
            .find(|&off| logical_pages[off] % 2 == 1)
            .or_else(|| (0..run.len()).find(|&off| logical_pages[off] % 2 == 1));
        let even_ref = (0..run.len())
            .skip(1)
            .find(|&off| logical_pages[off].is_multiple_of(2))
            .or_else(|| (0..run.len()).find(|&off| logical_pages[off].is_multiple_of(2)));

        if let (Some(oi), Some(ei)) = (odd_ref, even_ref) {
            let odd_even_distinct = !furniture_eq(&run[oi].header, &run[ei].header)
                || !furniture_eq(&run[oi].footer, &run[ei].footer);
            let tail_matches = odd_even_distinct
                && (1..run.len()).all(|off| {
                    let target = if logical_pages[off] % 2 == 1 {
                        &run[oi]
                    } else {
                        &run[ei]
                    };
                    run[off].page_number_start.is_none()
                        && run[off].section_start == SectionStartIr::NextPage
                        && furniture_eq(&run[off].header, &target.header)
                        && furniture_eq(&run[off].footer, &target.footer)
                });
            if tail_matches {
                let first_target = if logical_pages[0] % 2 == 1 {
                    &run[oi]
                } else {
                    &run[ei]
                };
                let first_matches = furniture_eq(&run[0].header, &first_target.header)
                    && furniture_eq(&run[0].footer, &first_target.footer);

                if (first_matches && (run.len() >= 3 || allow_two_page_odd_even)) || run.len() >= 4
                {
                    let mut merged = run[oi].clone();
                    merged.section_start = run[0].section_start;
                    merged.different_odd_even = true;
                    merged.even_page_header = Some(run[ei].header.clone());
                    merged.even_page_footer = Some(run[ei].footer.clone());
                    if merged.page_number_start.is_none() {
                        merged.page_number_start = run[0].page_number_start;
                    }
                    if merged.header.is_empty() && !run[ei].header.is_empty() {
                        merged.header_margin_pt = run[ei].header_margin_pt;
                    }
                    if merged.footer.is_empty() && !run[ei].footer.is_empty() {
                        merged.footer_margin_pt = run[ei].footer_margin_pt;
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
    use crate::page::running_headers::HeadingCandidate;
    use ir::{FieldKindIr, InlineNode, PageNumberFormatIr, ParagraphStyleIr, TextRunIr};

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

    fn page_with_header_footer(header: Option<&str>, footer: Option<&str>) -> PageSetupIr {
        let mut ps = page_with_footer(footer);
        if let Some(h) = header {
            ps.header = vec![BlockNode::Paragraph {
                id: NodeId::UNSET,
                content: vec![InlineNode::Text(TextRunIr {
                    text: h.to_string(),
                    ..Default::default()
                })],
                style: ParagraphStyleIr::default(),
                bookmark: None,
            }];
        }
        ps
    }

    fn paragraph_plain_text(blocks: &[BlockNode]) -> String {
        let mut out = String::new();
        for blk in blocks {
            if let BlockNode::Paragraph { content, .. } = blk {
                for inl in content {
                    match inl {
                        InlineNode::Text(r) => out.push_str(&r.text),
                        InlineNode::Field { content, .. } => {
                            for c in content {
                                if let InlineNode::Text(r) = c {
                                    out.push_str(&r.text);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        out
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

    fn header_field_kinds(setup: &PageSetupIr) -> Vec<FieldKindIr> {
        let mut out = Vec::new();
        for blk in &setup.header {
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
        let headings = vec![PageActiveHeadings::default(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles, &headings);
        assert_eq!(
            sections.len(),
            2,
            "cover + restarted body must split into 2 sections"
        );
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
        let headings = vec![PageActiveHeadings::default(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles, &headings);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].0, 0..5);
        assert_eq!(
            footer_field_kinds(&sections[0].1),
            vec![FieldKindIr::Page, FieldKindIr::NumPages]
        );
    }

    #[test]
    fn roman_frontmatter_and_restarted_arabic_body_consolidate_to_two_sections() {
        let mut setups = Vec::new();
        for r in [
            "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII",
        ] {
            setups.push(page_with_footer(Some(r)));
        }
        for n in 1..=10 {
            setups.push(page_with_footer(Some(&n.to_string())));
        }
        let styles = vec![Styles::new(); setups.len()];
        let headings = vec![PageActiveHeadings::default(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles, &headings);

        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].0, 0..13);
        assert_eq!(
            sections[0].1.page_number_format,
            Some(PageNumberFormatIr::UpperRoman)
        );
        assert_eq!(sections[0].1.page_number_start, None);
        assert_eq!(footer_field_kinds(&sections[0].1), vec![FieldKindIr::Page]);

        assert_eq!(sections[1].0, 13..23);
        assert_eq!(sections[1].1.page_number_start, Some(1));
        assert_eq!(footer_field_kinds(&sections[1].1), vec![FieldKindIr::Page]);
    }

    #[test]
    fn odd_count_frontmatter_resets_body_logical_parity() {
        let mut setups = Vec::new();
        // 15 frontmatter pages (physical pages 1..=15)
        for n in 1..=15 {
            setups.push(page_with_header_footer(
                Some("Frontmatter"),
                Some(&n.to_string()),
            ));
        }
        // Body restarts at 1 (physical page 16, logical page 1 = ODD!)
        for n in 1..=6 {
            let hdr = if n % 2 == 1 {
                "Odd Header"
            } else {
                "Even Header"
            };
            setups.push(page_with_header_footer(Some(hdr), Some(&n.to_string())));
        }
        let styles = vec![Styles::new(); setups.len()];
        let headings = vec![PageActiveHeadings::default(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles, &headings);

        assert_eq!(sections.len(), 2);
        assert_eq!(sections[0].0, 0..15);
        assert_eq!(sections[1].0, 15..21);
        assert_eq!(sections[1].1.page_number_start, Some(1));
        assert!(sections[1].1.different_odd_even);
        assert!(!sections[1].1.different_first_page);
        assert_eq!(
            paragraph_plain_text(&sections[1].1.header),
            "Odd Header",
            "logical page 1 after 15 frontmatter pages must go to default/odd header"
        );
        assert_eq!(
            paragraph_plain_text(sections[1].1.even_page_header.as_deref().unwrap()),
            "Even Header"
        );
    }

    #[test]
    fn multi_chapter_styleref_headers_consolidate_into_single_body_section() {
        let chapters = [
            ("摘要", false, 2),
            ("1 Typst 与本模板简介", true, 3),
            ("2 模板核心功能", true, 3),
        ];
        let mut setups = Vec::new();
        let mut headings = Vec::new();
        let mut page_num = 1u64;
        for (title, is_numbered, count) in chapters {
            for _ in 0..count {
                // Simulate mixed-font splitting on numbered chapters ("1 Typst " + "与本模板简介")
                let header_inlines = if is_numbered {
                    let mid = title.find(' ').unwrap() + 1;
                    vec![
                        InlineNode::Text(TextRunIr {
                            text: title[..mid].to_string(),
                            font_family: Some("Times New Roman".to_string()),
                            ..Default::default()
                        }),
                        InlineNode::Text(TextRunIr {
                            text: title[mid..].to_string(),
                            font_family: Some("SimSun".to_string()),
                            ..Default::default()
                        }),
                    ]
                } else {
                    vec![InlineNode::Text(TextRunIr {
                        text: "摘 要".to_string(),
                        font_family: Some("SimSun".to_string()),
                        ..Default::default()
                    })]
                };
                let mut ps = page_with_footer(Some(&page_num.to_string()));
                ps.header = vec![BlockNode::Paragraph {
                    id: NodeId::UNSET,
                    content: header_inlines,
                    style: ParagraphStyleIr::default(),
                    bookmark: None,
                }];
                setups.push(ps);
                headings.push(PageActiveHeadings {
                    h1: vec![HeadingCandidate {
                        text: title.to_string(),
                        is_numbered,
                    }],
                    h2: Vec::new(),
                });
                page_num += 1;
            }
        }
        let styles = vec![Styles::new(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles, &headings);

        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].0, 0..8);
        assert_eq!(
            header_field_kinds(&sections[0].1),
            vec![FieldKindIr::StyleRef {
                target: "1".to_string()
            }]
        );
    }

    #[test]
    fn multi_chapter_differing_alternating_headers_consolidate_per_chapter() {
        let mut setups = Vec::new();
        // Chapter 1: 3 pages odd/even
        for (idx, h) in ["Ch1 Odd", "Ch1 Even", "Ch1 Odd"].iter().enumerate() {
            setups.push(page_with_header_footer(
                Some(h),
                Some(&(idx + 1).to_string()),
            ));
        }
        // Chapter 2: 2 pages odd/even (even=4, odd=5)
        for (idx, h) in ["Ch2 Even", "Ch2 Odd"].iter().enumerate() {
            setups.push(page_with_header_footer(
                Some(h),
                Some(&(idx + 4).to_string()),
            ));
        }
        // Chapter 3: 4 pages odd/even (even=6, odd=7, even=8, odd=9)
        for (idx, h) in ["Ch3 Even", "Ch3 Odd", "Ch3 Even", "Ch3 Odd"]
            .iter()
            .enumerate()
        {
            setups.push(page_with_header_footer(
                Some(h),
                Some(&(idx + 6).to_string()),
            ));
        }

        let styles = vec![Styles::new(); setups.len()];
        let headings = vec![PageActiveHeadings::default(); setups.len()];
        let sections = consolidate_page_sections(&setups, &styles, &headings);

        assert_eq!(sections.len(), 3, "should consolidate into 3 chapter sections");
        assert_eq!(sections[0].0, 0..3);
        assert!(sections[0].1.different_odd_even);
        assert_eq!(paragraph_plain_text(&sections[0].1.header), "Ch1 Odd");
        assert_eq!(
            paragraph_plain_text(sections[0].1.even_page_header.as_deref().unwrap()),
            "Ch1 Even"
        );

        assert_eq!(sections[1].0, 3..5);
        assert!(sections[1].1.different_odd_even);
        assert_eq!(paragraph_plain_text(&sections[1].1.header), "Ch2 Odd");
        assert_eq!(
            paragraph_plain_text(sections[1].1.even_page_header.as_deref().unwrap()),
            "Ch2 Even"
        );

        assert_eq!(sections[2].0, 5..9);
        assert!(sections[2].1.different_odd_even);
        assert_eq!(paragraph_plain_text(&sections[2].1.header), "Ch3 Odd");
        assert_eq!(
            paragraph_plain_text(sections[2].1.even_page_header.as_deref().unwrap()),
            "Ch3 Even"
        );
    }

    #[test]
    fn odd_pagebreak_and_counter_reset_and_consecutive_pages() {
        use compiler::{TypstWorld, compile_world};
        use crate::extract_document_ir;

        let src = r#"
#page(margin: 2cm, numbering: none)[Cover]
#pagebreak(weak: true, to: "odd")
#page(margin: 3cm, numbering: none)[Title CN]
#pagebreak(weak: true, to: "odd")
#page(margin: 3cm, numbering: none)[Title EN]
#set page(margin: 2cm, numbering: "I")
#counter(page).update(1)
= 摘要
摘要内容。
#pagebreak(weak: true, to: "odd")
= ABSTRACT
Abstract content.
#set page(margin: 2cm, numbering: "1")
#counter(page).update(1)
= 第一章
正文内容。
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        let all_setups: Vec<&PageSetupIr> = std::iter::once(&doc.page_setup)
            .chain(doc.sections.iter().map(|s| &s.page_setup))
            .collect();
        let odd_sections = all_setups
            .iter()
            .filter(|ps| ps.section_start == SectionStartIr::OddPage)
            .count();
        assert!(
            odd_sections >= 3,
            "expected >= 3 OddPage sections from pagebreak(to: 'odd'), got {odd_sections}: {all_setups:?}"
        );
        assert!(
            all_setups.iter().any(|ps| ps.page_number_format == Some(PageNumberFormatIr::UpperRoman) && ps.page_number_start == Some(1)),
            "expected Roman frontmatter restart at 1: {all_setups:?}"
        );
        assert!(
            all_setups.iter().any(|ps| ps.page_number_format != Some(PageNumberFormatIr::UpperRoman) && ps.page_number_start == Some(1)),
            "expected Arabic body restart at 1: {all_setups:?}"
        );
        // Consecutive `#page(margin: 3cm)[Title CN]` and `#page(margin: 3cm)[Title EN]` must NOT appear together without a break.
        let cn_sec = doc
            .sections
            .iter()
            .find(|s| s.blocks.iter().any(|b| format!("{b:?}").contains("Title CN")))
            .expect("Title CN section");
        let en_sec = doc
            .sections
            .iter()
            .find(|s| s.blocks.iter().any(|b| format!("{b:?}").contains("Title EN")))
            .expect("Title EN section");
        assert!(
            !std::ptr::eq(cn_sec, en_sec)
                || cn_sec.blocks.iter().any(|b| matches!(b, BlockNode::PageBreak)),
            "Title CN and Title EN must be separated by a section or PageBreak"
        );
    }
}
