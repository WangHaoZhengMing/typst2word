//! Dynamic page-counter normalization in headers & footers.

use ir::{BlockNode, FieldKindIr, InlineNode, PageNumberFormatIr, PageSetupIr, TextRunIr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CounterNumeralSystem {
    Arabic,
    UpperRoman,
    LowerRoman,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DenominatorFieldKind {
    /// Total pages across the entire document -> Word `NUMPAGES`.
    NumPages,
    /// Total pages within the current section/run (`run_len < total_doc_pages`) -> Word `SECTIONPAGES`.
    SectionPages,
}

#[derive(Debug, Clone)]
struct DynamicCounterPattern {
    prefix: String,
    start_val: u64,
    numeral_system: CounterNumeralSystem,
    /// Optional `(mid_sep, denom_val, field_kind, tail_suffix)` when the suffix carries a
    /// total-page count such as `" / 41"`, `" of 10"`, or `" 页 / 共 10 页"`.
    denominator: Option<(String, u64, DenominatorFieldKind, String)>,
    suffix: String,
}

/// Detect monotonically incrementing static page counters (e.g. Touying's `1 / 41`, `2 / 41`,
/// Polylux slide counters, Roman frontmatter `I..XIII`, or custom `context` footers) across
/// consecutive pages sharing the same page box and normalize them into dynamic Word `PAGE` /
/// `NUMPAGES` / `SECTIONPAGES` fields so consecutive pages consolidate into clean Word sections.
pub(super) fn normalize_dynamic_page_counters(setups: &mut [PageSetupIr]) {
    for is_header in [false, true] {
        normalize_slot_counters_across_doc(setups, is_header);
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

fn slot_leaf_count(setup: &PageSetupIr, is_header: bool) -> usize {
    let mut texts = Vec::new();
    collect_blocks_texts(slot_blocks(setup, is_header), &mut texts);
    texts.len()
}

fn advance_logical_tracking(
    setup: &PageSetupIr,
    expected_logical_page_num: &mut u64,
    prev_format: &mut Option<PageNumberFormatIr>,
) {
    let cur = setup.page_number_start.unwrap_or_else(|| {
        let mut p = *expected_logical_page_num;
        match setup.section_start {
            ir::SectionStartIr::OddPage if p.is_multiple_of(2) => p += 1,
            ir::SectionStartIr::EvenPage if p % 2 == 1 => p += 1,
            _ => {}
        }
        p
    });
    *expected_logical_page_num = cur + 1;
    *prev_format = setup.page_number_format;
}

fn normalize_slot_counters_across_doc(setups: &mut [PageSetupIr], is_header: bool) {
    let total_doc_pages = setups.len();
    let mut expected_logical_page_num: u64 = 1;
    let mut prev_format: Option<PageNumberFormatIr> = None;

    let mut box_start = 0;
    while box_start < total_doc_pages {
        let mut box_end = box_start + 1;
        while box_end < total_doc_pages && setups[box_end].has_same_page_box(&setups[box_start]) {
            box_end += 1;
        }

        let mut pos = box_start;
        while pos < box_end {
            if blocks_have_page_field(slot_blocks(&setups[pos], !is_header)) {
                advance_logical_tracking(
                    &setups[pos],
                    &mut expected_logical_page_num,
                    &mut prev_format,
                );
                pos += 1;
                continue;
            }
            if blocks_have_page_field(slot_blocks(&setups[pos], is_header)) {
                let mut sub_end = pos + 1;
                while sub_end < box_end
                    && setups[sub_end].page_number_start.is_none()
                    && blocks_have_page_field(slot_blocks(&setups[sub_end], is_header))
                {
                    sub_end += 1;
                }
                let _ = normalize_static_denominator_after_page_field(
                    &mut setups[pos..sub_end],
                    total_doc_pages,
                    is_header,
                );
                for s in &setups[pos..sub_end] {
                    advance_logical_tracking(s, &mut expected_logical_page_num, &mut prev_format);
                }
                pos = sub_end;
                continue;
            }

            let leaf_count = slot_leaf_count(&setups[pos], is_header);
            if leaf_count == 0 {
                advance_logical_tracking(
                    &setups[pos],
                    &mut expected_logical_page_num,
                    &mut prev_format,
                );
                pos += 1;
                continue;
            }

            let mut leaf_end = pos + 1;
            while leaf_end < box_end
                && setups[leaf_end].page_number_start.is_none()
                && !blocks_have_page_field(slot_blocks(&setups[leaf_end], !is_header))
                && !blocks_have_page_field(slot_blocks(&setups[leaf_end], is_header))
                && slot_leaf_count(&setups[leaf_end], is_header) == leaf_count
            {
                leaf_end += 1;
            }

            if leaf_end - pos < 2 {
                advance_logical_tracking(
                    &setups[pos],
                    &mut expected_logical_page_num,
                    &mut prev_format,
                );
                pos += 1;
                continue;
            }

            if let Some(run_len) = try_normalize_maximal_counter_prefix(
                &mut setups[pos..leaf_end],
                pos,
                total_doc_pages,
                is_header,
                expected_logical_page_num,
                prev_format,
            ) {
                let start_val = setups[pos]
                    .page_number_start
                    .unwrap_or(expected_logical_page_num);
                expected_logical_page_num = start_val + run_len as u64;
                prev_format = setups[pos + run_len - 1].page_number_format;
                pos += run_len;
            } else {
                advance_logical_tracking(
                    &setups[pos],
                    &mut expected_logical_page_num,
                    &mut prev_format,
                );
                pos += 1;
            }
        }

        box_start = box_end;
    }
}

fn try_normalize_maximal_counter_prefix(
    slice: &mut [PageSetupIr],
    start_page_idx: usize,
    total_doc_pages: usize,
    is_header: bool,
    expected_logical_page_num: u64,
    prev_format: Option<PageNumberFormatIr>,
) -> Option<usize> {
    if slice.len() < 2 {
        return None;
    }

    let per_page_texts: Vec<Vec<String>> = slice
        .iter()
        .map(|s| {
            let mut texts = Vec::new();
            collect_blocks_texts(slot_blocks(s, is_header), &mut texts);
            texts
        })
        .collect();

    let leaf_count = per_page_texts[0].len();
    if leaf_count == 0 || per_page_texts.iter().any(|t| t.len() != leaf_count) {
        return None;
    }

    let mut candidates: Vec<(usize, DynamicCounterPattern, usize)> = Vec::new();
    for leaf_idx in 0..leaf_count {
        let first_two = [
            per_page_texts[0][leaf_idx].as_str(),
            per_page_texts[1][leaf_idx].as_str(),
        ];
        if first_two[0] == first_two[1] {
            continue;
        }
        let Some(pat) =
            parse_dynamic_counter_sequence(&first_two, start_page_idx, total_doc_pages, 2)
        else {
            continue;
        };
        if is_followed_by_changing_sibling_text(slice, is_header, leaf_idx, &pat) {
            continue;
        }

        let mut run_len = 2;
        while run_len < slice.len() {
            let Some(expected_val) = pat.start_val.checked_add(run_len as u64) else {
                break;
            };
            let Some(expected_mid) = format_counter_val(expected_val, pat.numeral_system) else {
                break;
            };
            let actual = per_page_texts[run_len][leaf_idx].as_str();
            if actual.len() == pat.prefix.len() + expected_mid.len() + pat.suffix.len()
                && actual.starts_with(&pat.prefix)
                && actual.ends_with(&pat.suffix)
                && &actual[pat.prefix.len()..actual.len() - pat.suffix.len()] == expected_mid
            {
                run_len += 1;
            } else {
                break;
            }
        }
        candidates.push((leaf_idx, pat, run_len));
    }

    if candidates.is_empty() {
        return None;
    }

    let run_len = candidates.iter().map(|(_, _, len)| *len).min()?;
    let matched: Vec<(usize, DynamicCounterPattern)> = candidates
        .into_iter()
        .map(|(leaf_idx, mut pat, _)| {
            pat.denominator = if pat.numeral_system == CounterNumeralSystem::Arabic {
                parse_denominator_in_suffix(&pat.suffix, total_doc_pages, run_len)
            } else {
                None
            };
            (leaf_idx, pat)
        })
        .collect();

    let start_val = matched[0].1.start_val;
    let numeral_system = matched[0].1.numeral_system;
    let sub = &mut slice[..run_len];

    for setup in sub.iter_mut() {
        let mut cursor = 0usize;
        rewrite_blocks_counter_leaves(slot_blocks_mut(setup, is_header), &matched, &mut cursor);
    }

    if numeral_system == CounterNumeralSystem::Arabic {
        // Also normalize any static total-pages denominator split across 1..N subsequent `Text` runs
        // immediately following the newly inserted `Field(Page)` (e.g. `"1"` + `" "` + `"/"` + `" "` + `"37"`).
        let _ = normalize_static_denominator_after_page_field(sub, total_doc_pages, is_header);
    }

    reconcile_counter_table_col_widths(sub, is_header);

    if let Some(roman_fmt) = match numeral_system {
        CounterNumeralSystem::Arabic => None,
        CounterNumeralSystem::UpperRoman => Some(PageNumberFormatIr::UpperRoman),
        CounterNumeralSystem::LowerRoman => Some(PageNumberFormatIr::LowerRoman),
    } {
        for setup in sub.iter_mut() {
            if setup.page_number_format.is_none() {
                setup.page_number_format = Some(roman_fmt);
            }
        }
    }

    let cur_format = sub[0].page_number_format;
    let format_changed = start_page_idx > 0 && cur_format != prev_format;
    if (start_val != expected_logical_page_num || (format_changed && start_val == 1))
        && sub[0].page_number_start.is_none()
    {
        sub[0].page_number_start = Some(start_val);
    }

    Some(run_len)
}

fn is_followed_by_changing_sibling_text(
    slice: &[PageSetupIr],
    is_header: bool,
    leaf_idx: usize,
    pat: &DynamicCounterPattern,
) -> bool {
    if !pat.prefix.is_empty() || !pat.suffix.trim().is_empty() {
        return false;
    }
    let next0 = next_sibling_text_after_leaf(slot_blocks(&slice[0], is_header), leaf_idx);
    let next1 = next_sibling_text_after_leaf(slot_blocks(&slice[1], is_header), leaf_idx);
    matches!((next0, next1), (Some(a), Some(b)) if a != b)
}

fn next_sibling_text_after_leaf(blocks: &[BlockNode], target_leaf_idx: usize) -> Option<String> {
    let mut cursor = 0usize;
    next_sibling_text_in_blocks(blocks, target_leaf_idx, &mut cursor)
}

fn next_sibling_text_in_blocks(
    blocks: &[BlockNode],
    target_leaf_idx: usize,
    cursor: &mut usize,
) -> Option<String> {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => {
                if let Some(res) =
                    next_sibling_text_in_inlines(content, target_leaf_idx, cursor)
                {
                    return Some(res);
                }
                if *cursor > target_leaf_idx {
                    return None;
                }
            }
            BlockNode::Table(t) => {
                for r in &t.rows {
                    for c in &r.cells {
                        if let Some(res) =
                            next_sibling_text_in_blocks(&c.blocks, target_leaf_idx, cursor)
                        {
                            return Some(res);
                        }
                    }
                }
            }
            BlockNode::Container(c) => {
                if let Some(res) = next_sibling_text_in_blocks(&c.body, target_leaf_idx, cursor) {
                    return Some(res);
                }
            }
            BlockNode::ShapeBlock(s) => {
                if let Some(res) = next_sibling_text_in_blocks(&s.body, target_leaf_idx, cursor) {
                    return Some(res);
                }
            }
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => {
                if let Some(res) = next_sibling_text_in_blocks(body, target_leaf_idx, cursor) {
                    return Some(res);
                }
            }
            _ => {}
        }
    }
    None
}

fn next_sibling_text_in_inlines(
    inlines: &[InlineNode],
    target_leaf_idx: usize,
    cursor: &mut usize,
) -> Option<String> {
    for (idx, inl) in inlines.iter().enumerate() {
        match inl {
            InlineNode::Text(_) => {
                let leaf = *cursor;
                *cursor += 1;
                if leaf == target_leaf_idx {
                    if let Some(InlineNode::Text(next)) = inlines.get(idx + 1) {
                        return Some(next.text.clone());
                    }
                    return None;
                }
            }
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. }
            | InlineNode::Field { content, .. } => {
                if let Some(res) =
                    next_sibling_text_in_inlines(content, target_leaf_idx, cursor)
                {
                    return Some(res);
                }
                if *cursor > target_leaf_idx {
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

fn is_numeral_byte(b: u8, system: CounterNumeralSystem) -> bool {
    match system {
        CounterNumeralSystem::Arabic => b.is_ascii_digit(),
        CounterNumeralSystem::UpperRoman => {
            matches!(b, b'I' | b'V' | b'X' | b'L' | b'C' | b'D' | b'M')
        }
        CounterNumeralSystem::LowerRoman => {
            matches!(b, b'i' | b'v' | b'x' | b'l' | b'c' | b'd' | b'm')
        }
    }
}

fn roman_char_val(b: u8, uppercase: bool) -> Option<u64> {
    match (b, uppercase) {
        (b'I', true) | (b'i', false) => Some(1),
        (b'V', true) | (b'v', false) => Some(5),
        (b'X', true) | (b'x', false) => Some(10),
        (b'L', true) | (b'l', false) => Some(50),
        (b'C', true) | (b'c', false) => Some(100),
        (b'D', true) | (b'd', false) => Some(500),
        (b'M', true) | (b'm', false) => Some(1000),
        _ => None,
    }
}

fn format_roman(mut val: u64, uppercase: bool) -> Option<String> {
    if val == 0 || val > 3999 {
        return None;
    }
    const TABLE: &[(u64, &str, &str)] = &[
        (1000, "M", "m"),
        (900, "CM", "cm"),
        (500, "D", "d"),
        (400, "CD", "cd"),
        (100, "C", "c"),
        (90, "XC", "xc"),
        (50, "L", "l"),
        (40, "XL", "xl"),
        (10, "X", "x"),
        (9, "IX", "ix"),
        (5, "V", "v"),
        (4, "IV", "iv"),
        (1, "I", "i"),
    ];
    let mut out = String::new();
    for &(n, up, lo) in TABLE {
        while val >= n {
            out.push_str(if uppercase { up } else { lo });
            val -= n;
        }
    }
    Some(out)
}

fn parse_roman(s: &str, uppercase: bool) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut total = 0u64;
    let mut i = 0;
    while i < bytes.len() {
        let cur = roman_char_val(bytes[i], uppercase)?;
        if i + 1 < bytes.len() {
            let next = roman_char_val(bytes[i + 1], uppercase)?;
            if cur < next {
                total = total.checked_add(next - cur)?;
                i += 2;
                continue;
            }
        }
        total = total.checked_add(cur)?;
        i += 1;
    }
    if format_roman(total, uppercase).as_deref() == Some(s) {
        Some(total)
    } else {
        None
    }
}

fn parse_counter_val(s: &str, system: CounterNumeralSystem) -> Option<u64> {
    match system {
        CounterNumeralSystem::Arabic => {
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            s.parse().ok()
        }
        CounterNumeralSystem::UpperRoman => parse_roman(s, true),
        CounterNumeralSystem::LowerRoman => parse_roman(s, false),
    }
}

fn format_counter_val(val: u64, system: CounterNumeralSystem) -> Option<String> {
    match system {
        CounterNumeralSystem::Arabic => Some(val.to_string()),
        CounterNumeralSystem::UpperRoman => format_roman(val, true),
        CounterNumeralSystem::LowerRoman => format_roman(val, false),
    }
}

fn parse_dynamic_counter_sequence(
    texts: &[&str],
    start_page_idx: usize,
    total_doc_pages: usize,
    run_len: usize,
) -> Option<DynamicCounterPattern> {
    if texts.len() < 2 {
        return None;
    }
    for system in [
        CounterNumeralSystem::Arabic,
        CounterNumeralSystem::UpperRoman,
        CounterNumeralSystem::LowerRoman,
    ] {
        if let Some(pat) = parse_dynamic_counter_with_system(
            texts,
            start_page_idx,
            total_doc_pages,
            run_len,
            system,
        ) {
            return Some(pat);
        }
    }
    None
}

fn parse_dynamic_counter_with_system(
    texts: &[&str],
    start_page_idx: usize,
    total_doc_pages: usize,
    run_len: usize,
    system: CounterNumeralSystem,
) -> Option<DynamicCounterPattern> {
    if texts.len() < 2 {
        return None;
    }

    // 1. Longest common prefix (never splitting UTF-8 codepoints or counter numeral digits).
    let first = texts[0];
    let mut prefix_len = first.len();
    for &t in &texts[1..] {
        let common = first
            .bytes()
            .zip(t.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        prefix_len = prefix_len.min(common);
    }
    while prefix_len > 0 && !first.is_char_boundary(prefix_len) {
        prefix_len -= 1;
    }
    while prefix_len > 0 && is_numeral_byte(first.as_bytes()[prefix_len - 1], system) {
        prefix_len -= 1;
    }

    // 2. Longest common suffix on the remainder after `prefix_len` (never splitting codepoints or digits).
    let rem0 = &first[prefix_len..];
    let mut suffix_len = rem0.len();
    for &t in &texts[1..] {
        let rem = &t[prefix_len..];
        let common = rem0
            .bytes()
            .rev()
            .zip(rem.bytes().rev())
            .take_while(|(a, b)| a == b)
            .count();
        suffix_len = suffix_len.min(common);
    }
    let mut suffix_start = rem0.len() - suffix_len;
    while suffix_start < rem0.len() && !rem0.is_char_boundary(suffix_start) {
        suffix_start += 1;
    }
    while suffix_start < rem0.len() && is_numeral_byte(rem0.as_bytes()[suffix_start], system) {
        suffix_start += 1;
    }
    suffix_len = rem0.len() - suffix_start;

    // 3. Verify that every middle slice is a canonical counter incrementing by +1 per page.
    let mut start_val: Option<u64> = None;
    for (idx, &t) in texts.iter().enumerate() {
        if t.len() < prefix_len + suffix_len {
            return None;
        }
        let mid = &t[prefix_len..t.len() - suffix_len];
        let val = parse_counter_val(mid, system)?;
        match start_val {
            None => {
                // Guard against unrelated incrementing numbers (e.g. years like 2024, 2025)
                // and Roman-like words (e.g. "I", "M", "MIX").
                if val == 0 || val > (start_page_idx as u64).saturating_add(2) {
                    return None;
                }
                start_val = Some(val);
            }
            Some(v0) => {
                if val != v0.checked_add(idx as u64)? {
                    return None;
                }
            }
        }
    }

    let start_val = start_val?;
    let prefix = first[..prefix_len].to_string();
    let suffix = rem0[suffix_start..].to_string();
    let denominator = if system == CounterNumeralSystem::Arabic {
        parse_denominator_in_suffix(&suffix, total_doc_pages, run_len)
    } else {
        None
    };

    Some(DynamicCounterPattern {
        prefix,
        start_val,
        numeral_system: system,
        denominator,
        suffix,
    })
}

/// Detect a total-pages denominator inside a counter suffix (e.g. `" / 41"`, `"/41"`, `" of 10"`,
/// `" 页 / 共 10 页"`), distinguishing document-wide `NUMPAGES` from section-scoped `SECTIONPAGES`.
fn parse_denominator_in_suffix(
    suffix: &str,
    total_doc_pages: usize,
    run_len: usize,
) -> Option<(String, u64, DenominatorFieldKind, String)> {
    let bytes = suffix.as_bytes();
    let digit_start = bytes.iter().position(|b| b.is_ascii_digit())?;
    let mut digit_end = digit_start;
    while digit_end < bytes.len() && bytes[digit_end].is_ascii_digit() {
        digit_end += 1;
    }
    // Must have a separator before the denominator and no additional digit groups after.
    if digit_start == 0 || bytes[digit_end..].iter().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let denom: u64 = suffix[digit_start..digit_end].parse().ok()?;
    if denom < 2 {
        return None;
    }
    let field_kind = if denom == total_doc_pages as u64 {
        DenominatorFieldKind::NumPages
    } else if denom == run_len as u64 {
        DenominatorFieldKind::SectionPages
    } else {
        return None;
    };
    Some((
        suffix[..digit_start].to_string(),
        denom,
        field_kind,
        suffix[digit_end..].to_string(),
    ))
}

fn blocks_have_total_pages_field(blocks: &[BlockNode]) -> bool {
    blocks.iter().any(|b| match b {
        BlockNode::Paragraph { content, .. }
        | BlockNode::Heading { content, .. }
        | BlockNode::Title { content, .. } => inlines_have_total_pages_field(content),
        BlockNode::Table(t) => t
            .rows
            .iter()
            .any(|r| r.cells.iter().any(|c| blocks_have_total_pages_field(&c.blocks))),
        BlockNode::Container(c) => blocks_have_total_pages_field(&c.body),
        BlockNode::ShapeBlock(s) => blocks_have_total_pages_field(&s.body),
        BlockNode::Quote { body, .. }
        | BlockNode::Figure { body, .. }
        | BlockNode::Columns { body, .. } => blocks_have_total_pages_field(body),
        _ => false,
    })
}

fn inlines_have_total_pages_field(inlines: &[InlineNode]) -> bool {
    inlines.iter().any(|i| match i {
        InlineNode::Field { kind, .. } => {
            matches!(kind, FieldKindIr::NumPages | FieldKindIr::SectionPages)
        }
        InlineNode::Link { content, .. }
        | InlineNode::Ref { content, .. }
        | InlineNode::Citation { content, .. } => inlines_have_total_pages_field(content),
        _ => false,
    })
}

/// Convert a static total-pages denominator immediately following an existing `FieldKindIr::Page`
/// (e.g. Touying `dewdrop` emitting `Field(Page)` + `Text(" / 37")` via `counter(page).final()`)
/// into a dynamic `NUMPAGES` / `SECTIONPAGES` field.
fn normalize_static_denominator_after_page_field(
    slice: &mut [PageSetupIr],
    total_doc_pages: usize,
    is_header: bool,
) -> bool {
    if blocks_have_total_pages_field(slot_blocks(&slice[0], is_header)) {
        return false;
    }
    let run_len = slice.len();
    let mut changed_any = false;
    for setup in slice.iter_mut() {
        if rewrite_blocks_denominator_after_page_field(
            slot_blocks_mut(setup, is_header),
            total_doc_pages,
            run_len,
        ) {
            changed_any = true;
        }
    }
    if changed_any {
        reconcile_counter_table_col_widths(slice, is_header);
    }
    changed_any
}

fn rewrite_blocks_denominator_after_page_field(
    blocks: &mut [BlockNode],
    total_doc_pages: usize,
    run_len: usize,
) -> bool {
    let mut changed = false;
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => {
                if rewrite_inlines_denominator_after_page_field(content, total_doc_pages, run_len) {
                    changed = true;
                }
            }
            BlockNode::Table(t) => {
                for r in &mut t.rows {
                    for c in &mut r.cells {
                        if rewrite_blocks_denominator_after_page_field(
                            &mut c.blocks,
                            total_doc_pages,
                            run_len,
                        ) {
                            changed = true;
                        }
                    }
                }
            }
            BlockNode::Container(c) => {
                if rewrite_blocks_denominator_after_page_field(
                    &mut c.body,
                    total_doc_pages,
                    run_len,
                ) {
                    changed = true;
                }
            }
            BlockNode::ShapeBlock(s) => {
                if rewrite_blocks_denominator_after_page_field(
                    &mut s.body,
                    total_doc_pages,
                    run_len,
                ) {
                    changed = true;
                }
            }
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => {
                if rewrite_blocks_denominator_after_page_field(body, total_doc_pages, run_len) {
                    changed = true;
                }
            }
            _ => {}
        }
    }
    changed
}

fn rewrite_inlines_denominator_after_page_field(
    inlines: &mut Vec<InlineNode>,
    total_doc_pages: usize,
    run_len: usize,
) -> bool {
    let mut changed = false;
    let orig = std::mem::take(inlines);
    let mut out = Vec::with_capacity(orig.len() + 2);
    let mut i = 0;
    while i < orig.len() {
        let is_page_field = matches!(
            &orig[i],
            InlineNode::Field {
                kind: FieldKindIr::Page,
                ..
            }
        );
        out.push(orig[i].clone());
        if is_page_field {
            // Collect all consecutive `InlineNode::Text` runs immediately after `Field(Page)`
            // with their byte ranges so prefix, denominator (`NUMPAGES`), and suffix each keep
            // their own original font/run styling (e.g. `Songti SC` CJK text vs `Times New Roman`
            // digits in `"页（共"` + `"4"` + `"页）"`).
            let mut j = i + 1;
            let mut combined = String::new();
            let mut run_spans: Vec<(usize, usize, &TextRunIr)> = Vec::new();
            while let Some(InlineNode::Text(r)) = orig.get(j) {
                let start = combined.len();
                combined.push_str(&r.text);
                let end = combined.len();
                run_spans.push((start, end, r));
                j += 1;
            }
            if !run_spans.is_empty()
                && let Some((prefix, denom, field_kind, _suffix)) =
                    parse_denominator_in_suffix(&combined, total_doc_pages, run_len)
            {
                let digit_start = prefix.len();
                let digit_end = digit_start + denom.to_string().len();
                let denom_tpl = run_spans
                    .iter()
                    .find(|(s, e, _)| digit_start >= *s && digit_start < *e)
                    .map(|(_, _, r)| *r)
                    .unwrap_or(run_spans[0].2);
                push_sliced_text_runs(&run_spans, 0, digit_start, &mut out);
                push_denominator_nodes(denom_tpl, "", denom, field_kind, "", &mut out);
                push_sliced_text_runs(&run_spans, digit_end, combined.len(), &mut out);
                changed = true;
                i = j;
                continue;
            }
        }
        i += 1;
    }
    *inlines = out;
    changed
}

/// Emit the portion of `run_spans` intersecting byte range `[range_start, range_end)`,
/// preserving each source `TextRunIr`'s exact font and styling.
fn push_sliced_text_runs(
    run_spans: &[(usize, usize, &TextRunIr)],
    range_start: usize,
    range_end: usize,
    out: &mut Vec<InlineNode>,
) {
    if range_start >= range_end {
        return;
    }
    for &(s, e, run) in run_spans {
        let lo = range_start.max(s);
        let hi = range_end.min(e);
        if lo < hi {
            let mut sliced = run.clone();
            sliced.text = run.text[lo - s..hi - s].to_string();
            out.push(InlineNode::Text(sliced));
        }
    }
}

fn blocks_have_page_field(blocks: &[BlockNode]) -> bool {
    blocks.iter().any(|b| match b {
        BlockNode::Paragraph { content, .. }
        | BlockNode::Heading { content, .. }
        | BlockNode::Title { content, .. } => inlines_have_page_field(content),
        BlockNode::Table(t) => t
            .rows
            .iter()
            .any(|r| r.cells.iter().any(|c| blocks_have_page_field(&c.blocks))),
        BlockNode::Container(c) => blocks_have_page_field(&c.body),
        BlockNode::ShapeBlock(s) => blocks_have_page_field(&s.body),
        BlockNode::Quote { body, .. }
        | BlockNode::Figure { body, .. }
        | BlockNode::Columns { body, .. } => blocks_have_page_field(body),
        _ => false,
    })
}

fn inlines_have_page_field(inlines: &[InlineNode]) -> bool {
    inlines.iter().any(|inl| match inl {
        InlineNode::Field {
            kind: FieldKindIr::Page | FieldKindIr::NumPages | FieldKindIr::SectionPages,
            ..
        } => true,
        InlineNode::Link { content, .. }
        | InlineNode::Ref { content, .. }
        | InlineNode::Citation { content, .. }
        | InlineNode::Field { content, .. } => inlines_have_page_field(content),
        _ => false,
    })
}

fn collect_blocks_texts(blocks: &[BlockNode], out: &mut Vec<String>) {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => collect_inlines_texts(content, out),
            BlockNode::Table(t) => {
                for r in &t.rows {
                    for c in &r.cells {
                        collect_blocks_texts(&c.blocks, out);
                    }
                }
            }
            BlockNode::Container(c) => collect_blocks_texts(&c.body, out),
            BlockNode::ShapeBlock(s) => collect_blocks_texts(&s.body, out),
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => collect_blocks_texts(body, out),
            _ => {}
        }
    }
}

fn collect_inlines_texts(inlines: &[InlineNode], out: &mut Vec<String>) {
    for inl in inlines {
        match inl {
            InlineNode::Text(r) => out.push(r.text.clone()),
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. }
            | InlineNode::Field { content, .. } => collect_inlines_texts(content, out),
            _ => {}
        }
    }
}

fn rewrite_blocks_counter_leaves(
    blocks: &mut [BlockNode],
    matched: &[(usize, DynamicCounterPattern)],
    cursor: &mut usize,
) {
    for b in blocks {
        match b {
            BlockNode::Paragraph { content, .. }
            | BlockNode::Heading { content, .. }
            | BlockNode::Title { content, .. } => {
                rewrite_inlines_counter_leaves(content, matched, cursor);
            }
            BlockNode::Table(t) => {
                for r in &mut t.rows {
                    for c in &mut r.cells {
                        rewrite_blocks_counter_leaves(&mut c.blocks, matched, cursor);
                    }
                }
            }
            BlockNode::Container(c) => {
                rewrite_blocks_counter_leaves(&mut c.body, matched, cursor);
            }
            BlockNode::ShapeBlock(s) => {
                rewrite_blocks_counter_leaves(&mut s.body, matched, cursor);
            }
            BlockNode::Quote { body, .. }
            | BlockNode::Figure { body, .. }
            | BlockNode::Columns { body, .. } => {
                rewrite_blocks_counter_leaves(body, matched, cursor);
            }
            _ => {}
        }
    }
}

fn rewrite_inlines_counter_leaves(
    inlines: &mut Vec<InlineNode>,
    matched: &[(usize, DynamicCounterPattern)],
    cursor: &mut usize,
) {
    let mut new_inlines = Vec::with_capacity(inlines.len());
    for inl in std::mem::take(inlines) {
        match inl {
            InlineNode::Text(run) => {
                let idx = *cursor;
                *cursor += 1;
                if let Some((_, pat)) = matched.iter().find(|(i, _)| *i == idx) {
                    push_dynamic_counter_nodes(&run, pat, &mut new_inlines);
                } else {
                    new_inlines.push(InlineNode::Text(run));
                }
            }
            InlineNode::Link { target, mut content } => {
                rewrite_inlines_counter_leaves(&mut content, matched, cursor);
                new_inlines.push(InlineNode::Link { target, content });
            }
            InlineNode::Ref { target, mut content } => {
                rewrite_inlines_counter_leaves(&mut content, matched, cursor);
                new_inlines.push(InlineNode::Ref { target, content });
            }
            InlineNode::Citation { keys, mut content } => {
                rewrite_inlines_counter_leaves(&mut content, matched, cursor);
                new_inlines.push(InlineNode::Citation { keys, content });
            }
            InlineNode::Field {
                kind,
                format,
                mut content,
            } => {
                rewrite_inlines_counter_leaves(&mut content, matched, cursor);
                new_inlines.push(InlineNode::Field {
                    kind,
                    format,
                    content,
                });
            }
            other => new_inlines.push(other),
        }
    }
    *inlines = new_inlines;
}

fn push_dynamic_counter_nodes(
    template: &TextRunIr,
    pat: &DynamicCounterPattern,
    out: &mut Vec<InlineNode>,
) {
    if !pat.prefix.is_empty() {
        let mut r = template.clone();
        r.text = pat.prefix.clone();
        out.push(InlineNode::Text(r));
    }
    let mid_end = template.text.len().saturating_sub(pat.suffix.len());
    let mid_start = pat.prefix.len().min(mid_end);
    let orig_mid = &template.text[mid_start..mid_end];
    let mut page_run = template.clone();
    page_run.text = orig_mid.to_string();
    let format = match pat.numeral_system {
        CounterNumeralSystem::Arabic => Some("Arabic".into()),
        CounterNumeralSystem::UpperRoman | CounterNumeralSystem::LowerRoman => None,
    };
    out.push(InlineNode::Field {
        kind: FieldKindIr::Page,
        format,
        content: vec![InlineNode::Text(page_run)],
    });
    if let Some((mid_sep, denom, field_kind, tail_suffix)) = &pat.denominator {
        push_denominator_nodes(template, mid_sep, *denom, *field_kind, tail_suffix, out);
    } else if !pat.suffix.is_empty() {
        let mut r = template.clone();
        r.text = pat.suffix.clone();
        out.push(InlineNode::Text(r));
    }
}

fn push_denominator_nodes(
    template: &TextRunIr,
    prefix: &str,
    denom: u64,
    field_kind: DenominatorFieldKind,
    suffix: &str,
    out: &mut Vec<InlineNode>,
) {
    if !prefix.is_empty() {
        let mut r = template.clone();
        r.text = prefix.to_string();
        out.push(InlineNode::Text(r));
    }
    let mut total_run = template.clone();
    total_run.text = denom.to_string();
    out.push(InlineNode::Field {
        kind: match field_kind {
            DenominatorFieldKind::NumPages => FieldKindIr::NumPages,
            DenominatorFieldKind::SectionPages => FieldKindIr::SectionPages,
        },
        format: Some("Arabic".into()),
        content: vec![InlineNode::Text(total_run)],
    });
    if !suffix.is_empty() {
        let mut r = template.clone();
        r.text = suffix.to_string();
        out.push(InlineNode::Text(r));
    }
}

/// When a header/footer layout grid auto-sizes the column containing a dynamic page counter
/// (e.g. `"1 / 41"` -> 41.5pt vs `"20 / 41"` -> 59.9pt), unify `cols` across the run
/// using the widest counter column so `furniture_eq` matches and multi-digit page numbers never wrap.
fn reconcile_counter_table_col_widths(slice: &mut [PageSetupIr], is_header: bool) {
    let block_count = slot_blocks(&slice[0], is_header).len();
    if slice
        .iter()
        .any(|s| slot_blocks(s, is_header).len() != block_count)
    {
        return;
    }

    for bi in 0..block_count {
        let BlockNode::Table(ref t0) = slot_blocks(&slice[0], is_header)[bi] else {
            continue;
        };
        let ncols = t0.cols.len();
        if ncols == 0 {
            continue;
        }
        let total_w0: f64 = t0.total_width_pt();

        let counter_cols: Vec<usize> = (0..ncols)
            .filter(|&col_idx| {
                t0.rows.iter().any(|r| {
                    r.cells
                        .iter()
                        .any(|c| c.x == col_idx && blocks_have_page_field(&c.blocks))
                })
            })
            .collect();
        if counter_cols.is_empty() {
            continue;
        }

        let all_compatible = slice.iter().all(|s| {
            matches!(
                &slot_blocks(s, is_header)[bi],
                BlockNode::Table(t)
                    if t.cols.len() == ncols
                        && (t.total_width_pt() - total_w0).abs() <= 2.0
            )
        });
        if !all_compatible {
            continue;
        }

        let best_cols = slice
            .iter()
            .filter_map(|s| match &slot_blocks(s, is_header)[bi] {
                BlockNode::Table(t) => Some(&t.cols),
                _ => None,
            })
            .max_by(|a, b| {
                let wa: f64 = counter_cols.iter().map(|&c| a[c].width_pt()).sum();
                let wb: f64 = counter_cols.iter().map(|&c| b[c].width_pt()).sum();
                wa.total_cmp(&wb)
            })
            .cloned();

        if let Some(cols) = best_cols {
            for s in slice.iter_mut() {
                if let BlockNode::Table(t) = &mut slot_blocks_mut(s, is_header)[bi] {
                    t.cols = cols.clone();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ir::{NodeId, ParagraphStyleIr};

    fn setup_with_footer(text: Option<&str>) -> PageSetupIr {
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

    fn footer_fields(setup: &PageSetupIr) -> Vec<(FieldKindIr, Option<String>, String)> {
        let mut out = Vec::new();
        for blk in &setup.footer {
            if let BlockNode::Paragraph { content, .. } = blk {
                for inl in content {
                    if let InlineNode::Field {
                        kind,
                        format,
                        content,
                    } = inl
                    {
                        let txt = content
                            .iter()
                            .filter_map(|c| match c {
                                InlineNode::Text(r) => Some(r.text.as_str()),
                                _ => None,
                            })
                            .collect::<String>();
                        out.push((kind.clone(), format.clone(), txt));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn parse_roman_strict_round_trip_and_guards() {
        assert_eq!(parse_roman("I", true), Some(1));
        assert_eq!(parse_roman("IV", true), Some(4));
        assert_eq!(parse_roman("XIII", true), Some(13));
        assert_eq!(parse_roman("CMXLIV", true), Some(944));
        assert_eq!(parse_roman("i", false), Some(1));
        assert_eq!(parse_roman("xiii", false), Some(13));

        // Non-canonical or mixed-case forms are rejected.
        assert_eq!(parse_roman("", true), None);
        assert_eq!(parse_roman("IIII", true), None);
        assert_eq!(parse_roman("IIX", true), None);
        assert_eq!(parse_roman("IC", true), None);
        assert_eq!(parse_roman("VX", true), None);
        assert_eq!(parse_roman("iV", true), None);
        assert_eq!(parse_roman("I", false), None);

        // Ordinary Roman-like words ("M", "MIX") never false-match at small page indices.
        assert!(parse_dynamic_counter_sequence(&["M", "MI"], 0, 10, 2).is_none());
        assert!(parse_dynamic_counter_sequence(&["MIX", "MX"], 0, 10, 2).is_none());
    }

    #[test]
    fn upper_roman_and_arabic_restart_partitions_cleanly() {
        let mut setups = Vec::new();
        // Page 0: blank cover
        setups.push(setup_with_footer(None));
        // Pages 1..=13: UpperRoman I..XIII
        let romans = [
            "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII", "XIII",
        ];
        for r in romans {
            setups.push(setup_with_footer(Some(r)));
        }
        // Pages 14..=23: Arabic 1..10
        for n in 1..=10 {
            setups.push(setup_with_footer(Some(&n.to_string())));
        }

        normalize_dynamic_page_counters(&mut setups);

        assert_eq!(setups[0].page_number_format, None);
        assert_eq!(setups[0].page_number_start, None);

        // Frontmatter I..XIII
        assert_eq!(setups[1].page_number_start, Some(1));
        for (idx, r) in romans.iter().enumerate() {
            let p = 1 + idx;
            assert_eq!(setups[p].page_number_format, Some(PageNumberFormatIr::UpperRoman));
            assert_eq!(
                footer_fields(&setups[p]),
                vec![(FieldKindIr::Page, None, (*r).to_string())]
            );
        }

        // Body 1..10
        assert_eq!(setups[14].page_number_start, Some(1));
        for n in 1..=10 {
            let p = 13 + n;
            assert_eq!(setups[p].page_number_format, None);
            assert_eq!(
                footer_fields(&setups[p]),
                vec![(FieldKindIr::Page, Some("Arabic".into()), n.to_string())]
            );
        }
    }

    #[test]
    fn lower_roman_prefix_suffix_and_arabic_section_pages() {
        let mut setups = vec![
            setup_with_footer(Some("(i)")),
            setup_with_footer(Some("(ii)")),
            setup_with_footer(Some("(iii)")),
            setup_with_footer(Some("(iv)")),
            setup_with_footer(Some("1 / 5")),
            setup_with_footer(Some("2 / 5")),
            setup_with_footer(Some("3 / 5")),
            setup_with_footer(Some("4 / 5")),
            setup_with_footer(Some("5 / 5")),
        ];

        normalize_dynamic_page_counters(&mut setups);

        assert_eq!(setups[0].page_number_start, None);
        for (p, r) in ["i", "ii", "iii", "iv"].iter().enumerate() {
            assert_eq!(setups[p].page_number_format, Some(PageNumberFormatIr::LowerRoman));
            assert_eq!(
                footer_fields(&setups[p]),
                vec![(FieldKindIr::Page, None, (*r).to_string())]
            );
        }
        assert_eq!(setups[4].page_number_start, Some(1));
        for n in 1..=5 {
            let p = 3 + n;
            assert_eq!(
                footer_fields(&setups[p]),
                vec![
                    (FieldKindIr::Page, Some("Arabic".into()), n.to_string()),
                    (
                        FieldKindIr::SectionPages,
                        Some("Arabic".into()),
                        "5".to_string()
                    ),
                ]
            );
        }
    }
}
