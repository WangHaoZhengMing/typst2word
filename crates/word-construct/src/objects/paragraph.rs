//! Word Paragraph Construct (`<w:p>` / `<w:pPr>`).
//!
//! Solves `<w:spacing>`, `<w:ind>`, `<w:jc>`, `<w:tabs>`, paragraph-mark `<w:rPr>`,
//! `OS/2` line-box height (`w:line`), and inter-paragraph font-size transition spacing.

use std::collections::BTreeMap;

use ir::{
    BlockNode, FontFaceMetricsIr, HAlignIr, InlineNode, ParagraphLineMetricsIr, ParagraphStyleIr,
};
use crate::units::pt_to_dxa;

/// Exhaustive horizontal indentation construct for `<w:ind>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParagraphIndentationConstruct {
    /// No `<w:ind>` element needed (`left == 0 && right == 0 && first == 0 && hanging == 0`).
    None,
    /// Hanging indent (`<w:ind w:left="..." w:right="..." w:hanging="..."/>`).
    Hanging {
        left_dxa: i64,
        right_dxa: i64,
        hanging_dxa: i64,
    },
    /// First-line indent (`<w:ind w:left="..." w:right="..." w:firstLine="..."/>`).
    FirstLine {
        left_dxa: i64,
        right_dxa: i64,
        first_line_dxa: i64,
    },
    /// Left/right indentation only (`<w:ind w:left="..." w:right="..."/>`).
    LeftRightOnly { left_dxa: i64, right_dxa: i64 },
}

impl ParagraphIndentationConstruct {
    pub fn solve(style: &ParagraphStyleIr) -> Self {
        let left_dxa = pt_to_dxa(style.left_indent_pt);
        let right_dxa = pt_to_dxa(style.right_indent_pt);
        let first_dxa = pt_to_dxa(style.first_line_indent_pt).max(0);
        let hang_dxa = pt_to_dxa(style.hanging_indent_pt).max(0);

        match (left_dxa != 0 || right_dxa != 0, hang_dxa > 0, first_dxa > 0) {
            (_, true, _) => Self::Hanging {
                left_dxa: left_dxa + hang_dxa,
                right_dxa,
                hanging_dxa: hang_dxa,
            },
            (_, false, true) => Self::FirstLine {
                left_dxa,
                right_dxa,
                first_line_dxa: first_dxa,
            },
            (true, false, false) => Self::LeftRightOnly {
                left_dxa,
                right_dxa,
            },
            (false, false, false) => Self::None,
        }
    }
}

/// Complete solved construct for a Word `<w:p>` paragraph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParagraphConstruct {
    pub align: HAlignIr,
    pub before_dxa: i64,
    pub after_dxa: i64,
    pub line_dxa: i64,
    pub line_rule_exact: bool,
    pub indentation: ParagraphIndentationConstruct,
    pub right_tab_stop_dxa: Option<i64>,
    pub right_tab_leader: ir::TabLeaderIr,
    /// Whether wide non-weak `HorizontalSpace` (`>= 18pt`) should be rendered as `<w:tab/>`
    /// (true only for heuristic wide-spacer paragraphs without an explicit `Tab` / `LeaderTab`).
    pub convert_wide_hspace_to_tab: bool,
    pub keep_with_next: bool,
    pub keep_lines: bool,
    pub rtl: bool,
    pub mark_rpr_sz_half_pt: Option<u32>,
    pub needs_zwsp_for_inline_eq: bool,
}

impl ParagraphConstruct {
    /// Solve a [`ParagraphConstruct`] from `content`, `style`, and active column width.
    pub fn solve(
        content: &[InlineNode],
        style: &ParagraphStyleIr,
        content_width_dxa: i64,
        keep_with_next_override: bool,
    ) -> Self {
        let line_dxa = compute_line_spacing_dxa(content, style.line_spacing_pt);
        Self::solve_with_line_dxa(
            content,
            style,
            content_width_dxa,
            keep_with_next_override,
            line_dxa,
        )
    }

    /// Solve a [`ParagraphConstruct`] using a pre-calibrated `line_dxa` (`w:line` in 240ths)
    /// resolved from [`crate::WordDocument::resolve_paragraph_line_dxa`].
    pub fn solve_with_line_dxa(
        content: &[InlineNode],
        style: &ParagraphStyleIr,
        content_width_dxa: i64,
        keep_with_next_override: bool,
        line_dxa: i64,
    ) -> Self {
        let right_tab = solve_right_tab_stop(content, style, content_width_dxa);
        let has_right_tab = right_tab.is_some();
        let align = if has_right_tab && style.align == HAlignIr::Justify {
            HAlignIr::Left
        } else {
            style.align
        };
        let (right_tab_stop_dxa, right_tab_leader, convert_wide_hspace_to_tab) = match right_tab {
            Some((pos, leader, convert_hspace)) => (Some(pos), leader, convert_hspace),
            None => (None, ir::TabLeaderIr::None, false),
        };
        let before_dxa = pt_to_dxa(style.space_before_pt).max(0);
        let after_dxa = pt_to_dxa(style.space_after_pt).max(0);
        let indentation = ParagraphIndentationConstruct::solve(style);

        // Empty spacer paragraphs (`#block(height: ...)[ ]`) use an exact `1pt` (`20 dxa`) line
        // box with a `1pt` (`2` half-pt) paragraph mark so Word adds zero extra font descent.
        let is_empty_spacer = content.is_empty()
            && style.line_spacing_pt.is_some()
            && style.resolved_font_size_pt.is_none();
        let (eff_line_dxa, mark_rpr_sz_half_pt) = if is_empty_spacer {
            let exact_dxa = pt_to_dxa(style.line_spacing_pt.unwrap_or(1.0)).max(20);
            (exact_dxa, Some(2))
        } else if let Some(height) = style.exact_line_height_pt {
            (pt_to_dxa(height), paragraph_mark_rpr_sz_half_pt(content))
        } else {
            (line_dxa, paragraph_mark_rpr_sz_half_pt(content))
        };

        Self {
            align,
            before_dxa,
            after_dxa,
            line_dxa: eff_line_dxa,
            line_rule_exact: is_empty_spacer || style.exact_line_height_pt.is_some(),
            indentation,
            right_tab_stop_dxa,
            right_tab_leader,
            convert_wide_hspace_to_tab,
            keep_with_next: keep_with_next_override || style.sticky,
            keep_lines: !style.breakable,
            rtl: style.dir == Some(ir::TextDirIr::Rtl),
            mark_rpr_sz_half_pt,
            needs_zwsp_for_inline_eq: is_only_inline_equation(content),
        }
    }

    /// Solve effective [`ParagraphStyleIr`] when a paragraph is immediately followed by another
    /// paragraph of a different font size (`cur_sz != next_sz`).
    pub fn solve_adjacent_paragraph_style(
        content: &[InlineNode],
        style: &ParagraphStyleIr,
        next_block: Option<&BlockNode>,
    ) -> ParagraphStyleIr {
        // Empty exact-height spacer paragraphs (`#v(H)` / `#block(height: H)[ ]`) carry no text
        // runs and must never synthesize a bogus font-size-transition `w:after` against the next
        // paragraph's font size.
        if content.is_empty() && style.resolved_font_size_pt.is_none() {
            return style.clone();
        }
        let mut adj_style = style.clone();
        if style.space_after_pt <= 8.0
            && let Some(BlockNode::Paragraph {
                content: next_content,
                ..
            }) = next_block
        {
            let cur_sz = primary_font_size_pt(content);
            let next_sz = primary_font_size_pt(next_content);
            if cur_sz <= 13.5 && next_sz >= 15.0 && next_sz >= cur_sz + 2.0 {
                adj_style.space_after_pt =
                    (adj_style.space_after_pt - (next_sz - cur_sz) * 1.2).max(0.0);
            } else if cur_sz <= 14.5
                && next_sz <= 14.5
                && (next_sz - cur_sz).abs() >= 0.5
                && !matches!(
                    (style.resolved_par_spacing_pt, style.resolved_par_leading_pt),
                    (Some(par_spacing_pt), Some(par_leading_pt))
                        if (par_spacing_pt - par_leading_pt).abs() < 0.1
                )
            {
                let def_sz = style
                    .resolved_default_font_size_pt
                    .unwrap_or(cur_sz)
                    .max(6.0);
                let sp_em = style
                    .resolved_par_spacing_pt
                    .map_or(1.20, |sp| sp / def_sz);
                let ld_em = style
                    .resolved_par_leading_pt
                    .map_or(0.65, |ld| ld / def_sz);
                let max_sz = cur_sz.max(next_sz);
                adj_style.space_after_pt =
                    (sp_em * max_sz - ld_em * cur_sz - 0.229 * (next_sz - cur_sz)).max(0.0);
            }
        }
        adj_style
    }
}

/// Dominant baseline font size (`pt`) across `content`.
pub fn primary_font_size_pt(content: &[InlineNode]) -> f64 {
    ir::dominant_inline_font_size_pt(content, 11.0)
}

fn count_explicit_tabs(content: &[InlineNode]) -> (usize, ir::TabLeaderIr) {
    let mut count = 0usize;
    let mut leader = ir::TabLeaderIr::None;
    for inl in content {
        match inl {
            InlineNode::Tab => count += 1,
            InlineNode::LeaderTab(l) => {
                count += 1;
                leader = *l;
            }
            InlineNode::Link { content, .. }
            | InlineNode::Ref { content, .. }
            | InlineNode::Citation { content, .. }
            | InlineNode::Field { content, .. } => {
                let (sub_count, sub_leader) = count_explicit_tabs(content);
                count += sub_count;
                if sub_leader != ir::TabLeaderIr::None {
                    leader = sub_leader;
                }
            }
            _ => {}
        }
    }
    (count, leader)
}

/// Solve an optional right-aligned tab stop `(pos_dxa, leader, convert_wide_hspace_to_tab)`,
/// honoring `style.right_indent_pt` (including negative right inset extensions) and scanning
/// inside `Link`/`Ref`/`Citation`/`Field` wrappers.
pub fn solve_right_tab_stop(
    content: &[InlineNode],
    style: &ParagraphStyleIr,
    content_width_dxa: i64,
) -> Option<(i64, ir::TabLeaderIr, bool)> {
    let tab_pos_dxa = (content_width_dxa - pt_to_dxa(style.right_indent_pt)).max(720);
    let (tab_count, leader) = count_explicit_tabs(content);
    if tab_count == 1 {
        return Some((tab_pos_dxa, leader, false));
    }
    if tab_count > 1 {
        return None;
    }
    if has_single_flush_right_wide_hspace(content, content_width_dxa) {
        return Some((tab_pos_dxa, ir::TabLeaderIr::None, true));
    }
    None
}

fn has_single_flush_right_wide_hspace(content: &[InlineNode], content_width_dxa: i64) -> bool {
    let mut wide_idx: Option<usize> = None;
    let mut wide_pt = 0.0_f64;
    for (idx, inl) in content.iter().enumerate() {
        if let InlineNode::HorizontalSpace {
            width_pt,
            weak: false,
        } = *inl
            && width_pt >= 18.0
        {
            if wide_idx.is_some() {
                return false;
            }
            wide_idx = Some(idx);
            wide_pt = width_pt;
        }
    }
    let Some(idx) = wide_idx else {
        return false;
    };
    // A flush-right fill (`#h(1fr)`) always separates non-empty left content from right content
    // and never sits at the start or end of a paragraph.
    if idx == 0 || idx + 1 >= content.len() {
        return false;
    }
    let content_w_pt = (content_width_dxa as f64 / 20.0).max(72.0);
    wide_pt >= content_w_pt * 0.35
}

/// Whether `content` contains a single `#h(1fr)` / `#repeat[...]` flush-right fill reaching the
/// right margin (as opposed to a leading `#h(2em)` indent or a fixed `#h(36pt)` mid-line spacer).
pub fn has_flush_right_horizontal_space(content: &[InlineNode], content_width_dxa: i64) -> bool {
    let (tab_count, _) = count_explicit_tabs(content);
    if tab_count == 1 {
        return true;
    }
    if tab_count > 1 {
        return false;
    }
    has_single_flush_right_wide_hspace(content, content_width_dxa)
}

/// Resolve the Word tab-stop leader (if any) carried by an explicit `LeaderTab` inside `content`.
pub fn resolve_right_tab_leader(content: &[InlineNode]) -> ir::TabLeaderIr {
    let (tab_count, leader) = count_explicit_tabs(content);
    if tab_count == 1 {
        leader
    } else {
        ir::TabLeaderIr::None
    }
}

/// Whether `content` contains a large `#h(...)` (`>= 18pt`).
pub fn has_large_horizontal_space(content: &[InlineNode]) -> bool {
    content.iter().any(|inl| {
        matches!(
            inl,
            InlineNode::HorizontalSpace {
                width_pt,
                weak: false
            } if *width_pt >= 18.0
        )
    })
}

/// Whether `content` contains at least one inline equation and zero non-empty text runs,
/// requiring a trailing zero-width space (`&#8203;`) so Word does not promote `<m:oMath>`
/// to centered Display Math (`<m:oMathPara>`).
pub fn is_only_inline_equation(content: &[InlineNode]) -> bool {
    let has_inline_eq = content
        .iter()
        .any(|inl| matches!(inl, InlineNode::EquationInline(_)));
    has_inline_eq
        && !content
            .iter()
            .any(|inl| matches!(inl, InlineNode::Text(r) if !r.text.is_empty()))
}

/// Optional `<w:rPr><w:sz/></w:rPr>` on `<w:pPr>` when the paragraph's dominant font size differs from 11pt (`22` half-pts).
pub fn paragraph_mark_rpr_sz_half_pt(content: &[InlineNode]) -> Option<u32> {
    let has_sized_inline = content.iter().any(|inl| {
        matches!(
            inl,
            InlineNode::Text(r) if r.font_size_pt.is_some()
        ) || matches!(
            inl,
            InlineNode::EquationInline(eq) if eq.font_size_pt.is_some()
        )
    });
    if !has_sized_inline {
        return None;
    }
    let sz_pt = ir::dominant_inline_font_size_pt(content, 11.0);
    let sz_val = (sz_pt.clamp(2.0, 200.0) * 2.0).round() as u32;
    (sz_val != 22).then_some(sz_val)
}

fn dominant_inline_font_family<'a>(
    content: &'a [InlineNode],
    base_font_pt: f64,
    font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
) -> Option<&'a str> {
    fn collect_fonts<'a>(
        nodes: &'a [InlineNode],
        base_font_pt: f64,
        match_base_size: bool,
        weights: &mut Vec<(&'a str, usize)>,
    ) {
        for inl in nodes {
            match inl {
                InlineNode::Text(r) => {
                    if r.script != ir::ScriptKindIr::Normal || r.text.is_empty() {
                        continue;
                    }
                    let sz = r.font_size_pt.unwrap_or(11.0);
                    if match_base_size && (sz - base_font_pt).abs() > 1.0 {
                        continue;
                    }
                    if let Some(fam) = r.font_family.as_deref() {
                        let w = r.text.chars().count().max(1);
                        if let Some(entry) = weights.iter_mut().find(|(f, _)| *f == fam) {
                            entry.1 += w;
                        } else {
                            weights.push((fam, w));
                        }
                    }
                }
                InlineNode::Field { content: inner, .. }
                | InlineNode::Link { content: inner, .. }
                | InlineNode::Ref { content: inner, .. }
                | InlineNode::Citation { content: inner, .. } => {
                    collect_fonts(inner, base_font_pt, match_base_size, weights);
                }
                _ => {}
            }
        }
    }

    let mut weights: Vec<(&'a str, usize)> = Vec::new();
    collect_fonts(content, base_font_pt, true, &mut weights);
    if weights.is_empty() {
        collect_fonts(content, base_font_pt, false, &mut weights);
    }
    if weights.is_empty() {
        return None;
    }

    let resolver = crate::font_metrics::FontMetricsResolver::new(font_metrics);
    if let Some((cjk_fam, _)) = weights
        .iter()
        .filter(|(f, _)| resolver.is_cjk_font(Some(*f)))
        .max_by_key(|(_, w)| *w)
    {
        return Some(*cjk_fam);
    }

    weights.into_iter().max_by_key(|(_, w)| *w).map(|(f, _)| f)
}

/// Solve Word `w:line` (`1/240` line units) for `content` via [`crate::WordLineBox`].
pub fn compute_line_spacing_dxa(content: &[InlineNode], line_spacing_pt: Option<f64>) -> i64 {
    compute_line_spacing_dxa_with_metrics(content, line_spacing_pt, &BTreeMap::new(), None)
}

/// Determine the `(font_family, font_size_pt)` that governs Microsoft Word's `<w:spacing w:lineRule="auto"/>`
/// single-line box height for `content`.
///
/// In Word's `PTLS7` line-box model, a line's `1.0x` height is determined by the **tallest**
/// normal-script font box present (e.g., `11pt` body CJK dominates over `8.8pt` inline `raw` code
/// even when inline code has more ASCII characters).
fn tallest_line_box_run<'a>(
    content: &'a [InlineNode],
    font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
) -> Option<(Option<&'a str>, f64)> {
    fn visit<'a>(
        nodes: &'a [InlineNode],
        font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
        best: &mut Option<(f64, Option<&'a str>, f64)>,
    ) {
        for inl in nodes {
            match inl {
                InlineNode::Text(r) => {
                    if r.script != ir::ScriptKindIr::Normal
                        || r.text.is_empty()
                        || r.text.chars().all(char::is_whitespace)
                    {
                        continue;
                    }
                    let sz = r.font_size_pt.unwrap_or(11.0).max(6.0);
                    let fam = r.font_family.as_deref();
                    let resolver = crate::font_metrics::FontMetricsResolver::new(font_metrics);
                    let face = fam.and_then(|f| resolver.lookup_face(f));
                    let run_cjk = crate::objects::text_run::run_has_cjk(r);
                    let eff_fam = if run_cjk && fam.is_none() {
                        Some("PingFang SC")
                    } else {
                        fam
                    };
                    let single_h = crate::WordLineBox::from_paragraph_metrics(
                        eff_fam,
                        face,
                        None,
                        crate::objects::text_run::run_has_cjk_chars(r),
                        false,
                        false,
                        sz,
                        None,
                    )
                    .line_box_height_pt;
                    if best.is_none_or(|(best_h, _, _)| single_h > best_h + 0.05) {
                        *best = Some((single_h, eff_fam, sz));
                    }
                }
                InlineNode::Field { content: inner, .. }
                | InlineNode::Link { content: inner, .. }
                | InlineNode::Ref { content: inner, .. }
                | InlineNode::Citation { content: inner, .. } => {
                    visit(inner, font_metrics, best);
                }
                _ => {}
            }
        }
    }

    let mut best = None;
    visit(content, font_metrics, &mut best);
    best.map(|(_, fam, sz)| (fam, sz))
}

/// Use the same governing run for Word line spacing and adjacent baseline distances.
pub(crate) fn line_box_font<'a>(
    content: &'a [InlineNode],
    font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
) -> (Option<&'a str>, f64) {
    tallest_line_box_run(content, font_metrics).unwrap_or_else(|| {
        let sz = primary_font_size_pt(content).max(6.0);
        let family = dominant_inline_font_family(content, sz, font_metrics)
            .or_else(|| content_has_cjk(content).then_some("PingFang SC"));
        (family, sz)
    })
}

/// Solve Word `w:line` (`1/240` line units) for `content` using document-level OpenType binary
/// font metrics (`font_metrics`) and optional ground-truth Typst baseline step (`para_lines`).
pub fn compute_line_spacing_dxa_with_metrics(
    content: &[InlineNode],
    line_spacing_pt: Option<f64>,
    font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
    para_lines: Option<&ParagraphLineMetricsIr>,
) -> i64 {
    let has_cjk_chars = content_has_cjk_chars(content);
    let (eff_font, base_font_pt) = line_box_font(content, font_metrics);
    let has_inline_eq = content
        .iter()
        .any(|inl| matches!(inl, InlineNode::EquationInline(_)));
    let only_inline_eq =
        has_inline_eq && !content.iter().any(|inl| matches!(inl, InlineNode::Text(_)));
    let resolver = crate::font_metrics::FontMetricsResolver::new(font_metrics);
    let font_face = eff_font.and_then(|f| resolver.lookup_face(f));
    let w_line = crate::WordLineBox::from_paragraph_metrics(
        eff_font,
        font_face,
        para_lines,
        has_cjk_chars,
        has_inline_eq,
        only_inline_eq,
        base_font_pt,
        line_spacing_pt,
    )
    .w_line_240;
    // Sub-single `w:line < 240` under `w:lineRule="auto"` multiplies Word/WPS's OMML line box
    // below 100%, clipping vertical fractions (`<m:f>`), radicals (`<m:rad>`), and n-ary limits.
    if has_inline_eq && crate::objects::equation::inlines_require_full_line_box(content) {
        w_line.max(240)
    } else {
        w_line
    }
}

pub fn content_has_cjk_chars(content: &[InlineNode]) -> bool {
    content.iter().any(|inl| match inl {
        InlineNode::Text(r) => crate::objects::text_run::run_has_cjk_chars(r),
        _ => false,
    })
}

pub fn content_has_cjk(content: &[InlineNode]) -> bool {
    content.iter().any(|inl| match inl {
        InlineNode::Text(r) => crate::objects::text_run::run_has_cjk(r),
        _ => false,
    })
}

mod measure;
mod origins;
mod punctuation;
mod spacing;

pub use measure::continues_tracking;
pub use spacing::{InlineLayout, ParagraphInlineConstruct, ParagraphInlines};
